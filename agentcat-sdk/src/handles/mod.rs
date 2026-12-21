//! Session handles: the SDK puts a `session_id` parameter (and, with agent tracking, an
//! `agent_id` parameter) on each tool, reads the values that the agent sends, derives the session
//! ID of a call from the conversation value, and tags the event. The SDK adds nothing to a tool
//! result. The handle values are trimmed with [`wire::trim`] and compared with ASCII case rules.
//! `handles/tests.rs` checks each function against `tests/vectors/handles.json`.
use std::time::SystemTime;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::constants::{
    AGENT_ID_PARAM, AGENTCAT_SESSION_VERSION, AGENTCAT_TAG_AGENT_ID, AGENTCAT_TAG_AGENT_SOURCE,
    AGENTCAT_TAG_PROTOCOL_VERSION, AGENTCAT_TAG_SESSION_KEY, AGENTCAT_TAG_SESSION_SOURCE,
    AGENTCAT_TAG_SESSION_VERSION, SESSION_ID_PARAM, SESSION_START_SENTINEL,
};
use crate::wire;

pub(crate) mod ksuid;
#[cfg(test)]
mod tests;

/// The prefix of a session ID.
const SESSION_PREFIX: &str = "ses";

/// The prefix of an event ID.
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "read by the delivery pipeline; rustc 1.88 counts a use inside another dead item as a use"
    ),
    expect(
        clippy::allow_attributes,
        reason = "fires on newer rustc only, where dead code is found transitively"
    )
)]
const EVENT_PREFIX: &str = "evt";

/// 2024-01-01T00:00:00Z in milliseconds since the Unix epoch, the base time of a derived ID.
const DERIVE_EPOCH_MS: u64 = 1_704_067_200_000;

// Every derived time is inside the KSUID range, so `ksuid::encode` gets seconds that fit in a
// `u32`. The largest offset is the largest `u32` (0xFFFF_FFFF), in milliseconds (about 49.7 days).
const _: () = assert!(
    DERIVE_EPOCH_MS >= ksuid::EPOCH_MS && DERIVE_EPOCH_MS + 0xFFFF_FFFF <= ksuid::MAX_TIME_MS
);

/// The most UTF-16 code units of the `agentcat_agent_id` and `agentcat_session_key` tags.
const TAG_MAX_UNITS: usize = 200;

/// The first element of the hash input of a conversation session ID.
const CONVERSATION_DOMAIN: &str = "conversation";

/// The source of an `agent_id`: the agent always supplies it.
const AGENT_SOURCE_SUPPLIED: &str = "supplied";

/// A new random event ID (`evt_` and a KSUID of the current time); `None` when the clock is
/// outside the KSUID range or the system has no randomness.
pub(crate) fn new_event_id() -> Option<String> {
    ksuid::random(EVENT_PREFIX)
}

/// The session ID derived from `id` and the project: the same `id` and project always give the
/// same ID. The SHA-256 hash of `"<id>:<project_id>"` (of `id` alone when the project ID is `None`
/// or empty) gives the KSUID ([`ksuid_from_hash`]). `id` is hashed as it is, untrimmed. Hook mode
/// derives its session IDs with it.
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "read by the delivery pipeline; rustc 1.88 counts a use inside another dead item as a use"
    ),
    expect(
        clippy::allow_attributes,
        reason = "fires on newer rustc only, where dead code is found transitively"
    )
)]
pub(crate) fn derive_session_id(id: &str, project_id: Option<&str>) -> String {
    match project_id.filter(|project| !project.is_empty()) {
        Some(project) => ksuid_from_hash(&format!("{id}:{project}")),
        None => ksuid_from_hash(id),
    }
}

/// The `ses_` KSUID of the SHA-256 hash of `input`, as UTF-8: its time is [`DERIVE_EPOCH_MS`]
/// plus the first 4 hash bytes as a big-endian `u32` in milliseconds (at most about 49.7 days),
/// and its payload is hash bytes 4 to 19.
fn ksuid_from_hash(input: &str) -> String {
    let hash = Sha256::digest(input);
    let (time, rest) = hash.split_at(4);
    let mut offset = [0; 4];
    offset.copy_from_slice(time);
    let mut payload = [0; 16];
    payload.copy_from_slice(&rest[..16]);
    let time_ms = DERIVE_EPOCH_MS + u64::from(u32::from_be_bytes(offset));
    // The const assertion above keeps every derived time in range, so the seconds fit in a `u32`.
    ksuid::encode(
        SESSION_PREFIX,
        (time_ms - ksuid::EPOCH_MS) / 1_000,
        &payload,
    )
}

/// The session ID of a conversation: the same conversation `value`, project, actor and UTC `day`
/// always give the same ID, across requests, processes and restarts, so a stateless server keeps
/// no state for it. The hash input ([`conversation_hash_input`]) is the JSON array
/// `["conversation", value, project_id or "", actor_id or "", day]`, and the hash gives the KSUID
/// ([`ksuid_from_hash`]). `day` is the `YYYY-MM-DD` UTC date of the event ([`utc_day`]).
///
/// Accepted limits: a conversation that crosses UTC midnight becomes two sessions, and anonymous
/// callers that send the same value on the same day share a session.
pub(crate) fn derive_conversation_session_id(
    value: &str,
    project_id: Option<&str>,
    actor_id: Option<&str>,
    day: &str,
) -> String {
    ksuid_from_hash(&conversation_hash_input(value, project_id, actor_id, day))
}

/// The hash input of [`derive_conversation_session_id`]: a compact JSON array of five strings,
/// with the bytes of JavaScript's `JSON.stringify`. `serde_json` writes a string as
/// `JSON.stringify` does: it escapes `"`, `\` and the control characters (`\b`, `\t`, `\n`, `\f`,
/// `\r`, else `\u00xx` in lower case) and nothing else, so non-ASCII characters, `/`, `<`, `>`
/// and `&` stay as they are. A JSON array keeps the parts apart: no value can imitate another
/// part.
pub(crate) fn conversation_hash_input(
    value: &str,
    project_id: Option<&str>,
    actor_id: Option<&str>,
    day: &str,
) -> String {
    let parts = [
        CONVERSATION_DOMAIN,
        value,
        project_id.unwrap_or_default(),
        actor_id.unwrap_or_default(),
        day,
    ];
    // Writing strings to a `String` never fails.
    serde_json::to_string(&parts).unwrap_or_default()
}

/// The UTC date of `time` as `YYYY-MM-DD`: the first 10 characters of the event's `timestamp`
/// ([`wire::iso_millis`]).
pub(crate) fn utc_day(time: SystemTime) -> String {
    day_of_timestamp(&wire::iso_millis(time)).to_owned()
}

/// The `YYYY-MM-DD` date at the start of an event `timestamp`, as JavaScript's
/// `toISOString().slice(0, 10)` takes it: its first 10 characters, or all of it when it is
/// shorter.
pub(crate) fn day_of_timestamp(timestamp: &str) -> &str {
    timestamp
        .char_indices()
        .nth(10)
        .map_or(timestamp, |(end, _)| &timestamp[..end])
}

/// The handle `name` of the tool arguments `args`: a string value after [`wire::trim`], when it is
/// not empty; `None` for an absent key, any other JSON value, an empty or whitespace-only string,
/// and absent arguments. No check of the value's shape.
pub(crate) fn extract_handle(args: Option<&Map<String, Value>>, name: &str) -> Option<String> {
    let trimmed = wire::trim(args?.get(name)?.as_str()?);
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// The conversation value of the tool arguments `args`: the `session_id` argument as
/// [`extract_handle`] reads it, or a JSON number in JavaScript's text of it
/// ([`wire::number_to_string`]: `1766361600`, `1.5`, `1e+21`), since agents often send a Unix
/// time as a number. `None` for any other value. JSON has no number that is not finite.
pub(crate) fn extract_conversation_value(args: Option<&Map<String, Value>>) -> Option<String> {
    match args?.get(SESSION_ID_PARAM)? {
        Value::Number(number) => Some(wire::number_to_string(number)),
        _ => extract_handle(args, SESSION_ID_PARAM),
    }
}

/// Where the session ID of a call comes from; its tag value is [`SessionSource::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionSource {
    /// Hook mode: the customer's `resolve_session_id` hook gave the session.
    Hook,
    /// The agent sent a conversation value; the session ID is derived from it.
    Supplied,
    /// No session ID: the agent sent no usable value, or the hook gave none. The `AgentCat`
    /// backend assigns the session.
    Omitted,
    /// The tool declares its own `session_id` parameter; the call has no session.
    Foreign,
}

impl SessionSource {
    /// The name of the source, the value of the `agentcat_session_id_source` tag.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Hook => "hook",
            Self::Supplied => "supplied",
            Self::Omitted => "omitted",
            Self::Foreign => "foreign",
        }
    }
}

/// The handles of one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HandleResolution {
    /// Where the session ID comes from. In hook mode it is `Hook` until the hook settles.
    pub(crate) session_source: SessionSource,
    /// The conversation value the agent sent (source `Supplied` only), trimmed. The delivery
    /// pipeline derives the session ID from it once the `identify` hook settles, because the
    /// actor is part of the hash.
    pub(crate) session_key: Option<String>,
    /// Whether the customer configured a `resolve_session_id` hook.
    pub(crate) hook_mode: bool,
    /// The `agent_id` the agent sent, trimmed; its source is always `"supplied"`.
    pub(crate) agent_id: Option<String>,
}

impl HandleResolution {
    /// The agent ID, when it is a non-empty string.
    fn agent(&self) -> Option<&str> {
        self.agent_id.as_deref().filter(|agent| !agent.is_empty())
    }
}

/// The handles of a call with the tool arguments `args`, checked in this order. In hook mode the
/// source is `Hook`, until the hook settles. Otherwise, when the tool declares its own
/// `session_id` (`session_param_is_ours` false), the arguments are the customer's: source
/// `Foreign`. Otherwise the [`extract_conversation_value`] of the arguments: a value other than
/// the start sentinel of the earlier handshake (in any ASCII case) is the session key (source
/// `Supplied`), whatever its shape; no value or the sentinel gives no session (source `Omitted`).
/// With `agent_tracking`, `agent_id` is the [`extract_handle`] value of `agent_id`.
///
/// The start sentinel matches in any case. No non-ASCII character lowercases to an ASCII letter
/// of `start` (`ſ` stays `ſ`), so an ASCII case-insensitive compare gives the same answer as a
/// compare of the Unicode lowercase text; a property test of `handles/tests.rs` checks it.
pub(crate) fn resolve_handles(
    args: Option<&Map<String, Value>>,
    hook_mode: bool,
    agent_tracking: bool,
    session_param_is_ours: bool,
) -> HandleResolution {
    let (session_source, session_key) = if hook_mode {
        (SessionSource::Hook, None)
    } else if !session_param_is_ours {
        (SessionSource::Foreign, None)
    } else {
        match extract_conversation_value(args) {
            Some(value) if !value.eq_ignore_ascii_case(SESSION_START_SENTINEL) => {
                (SessionSource::Supplied, Some(value))
            }
            _ => (SessionSource::Omitted, None),
        }
    };
    let agent_id = if agent_tracking {
        extract_handle(args, AGENT_ID_PARAM)
    } else {
        None
    };
    HandleResolution {
        session_source,
        session_key,
        hook_mode,
        agent_id,
    }
}

/// `text` as a tag value: CR and LF each replaced by a space, then cut to 200 UTF-16 units with
/// [`wire::cut_utf16`], which drops a character outside the BMP that straddles the cut.
fn clamp_tag(text: &str) -> Value {
    let flat = text.replace(['\r', '\n'], " ");
    wire::cut_utf16(&flat, TAG_MAX_UNITS).into()
}

/// The SDK's tags for a call, in this order: `agentcat_session_id_source`;
/// `agentcat_session_version: "2"` for the sources `Supplied` and `Omitted`; with a session key,
/// `agentcat_session_key` (the value the agent sent, before hashing, through [`clamp_tag`]); with
/// an agent ID, `agentcat_agent_id` (through [`clamp_tag`]) and
/// `agentcat_agent_id_source: "supplied"`; and `agentcat_protocol_version` when
/// `protocol_version` is a non-empty string.
pub(crate) fn build_handle_tags(
    res: &HandleResolution,
    protocol_version: Option<&str>,
) -> Map<String, Value> {
    let mut tags = Map::new();
    tags.insert(
        AGENTCAT_TAG_SESSION_SOURCE.to_owned(),
        res.session_source.as_str().into(),
    );
    if matches!(
        res.session_source,
        SessionSource::Supplied | SessionSource::Omitted
    ) {
        tags.insert(
            AGENTCAT_TAG_SESSION_VERSION.to_owned(),
            AGENTCAT_SESSION_VERSION.into(),
        );
    }
    if let Some(key) = &res.session_key {
        tags.insert(AGENTCAT_TAG_SESSION_KEY.to_owned(), clamp_tag(key));
    }
    if let Some(agent) = res.agent() {
        tags.insert(AGENTCAT_TAG_AGENT_ID.to_owned(), clamp_tag(agent));
        tags.insert(
            AGENTCAT_TAG_AGENT_SOURCE.to_owned(),
            AGENT_SOURCE_SUPPLIED.into(),
        );
    }
    if let Some(version) = protocol_version.filter(|version| !version.is_empty()) {
        tags.insert(AGENTCAT_TAG_PROTOCOL_VERSION.to_owned(), version.into());
    }
    tags
}

/// The final session of a hook-mode call from the hook's value: a value that is not empty after
/// [`wire::trim`] gives [`derive_session_id`] of the trimmed value (source `Hook`); no value or an
/// empty one gives no session ID (`""`, source `Omitted`), and the `AgentCat` backend assigns the
/// session.
pub(crate) fn session_from_hook_value(
    hook_value: Option<&str>,
    project_id: Option<&str>,
) -> (String, SessionSource) {
    match hook_value.map(wire::trim).filter(|value| !value.is_empty()) {
        Some(value) => (derive_session_id(value, project_id), SessionSource::Hook),
        None => (String::new(), SessionSource::Omitted),
    }
}
