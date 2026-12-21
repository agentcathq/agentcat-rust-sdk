//! `handles`: the cases of `tests/vectors/handles.json` and `tests/vectors/handles_cases.json`,
//! property tests of the rules of each function, and tests of the IDs.
use std::collections::BTreeSet;
use std::time::{Duration, UNIX_EPOCH};

use proptest::prelude::*;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::{
    DERIVE_EPOCH_MS, HandleResolution, SessionSource, build_handle_tags, conversation_hash_input,
    day_of_timestamp, derive_conversation_session_id, derive_session_id,
    extract_conversation_value, extract_handle, ksuid, new_event_id, resolve_handles,
    session_from_hook_value, utc_day,
};
use crate::constants::{AGENT_ID_PARAM, SESSION_ID_PARAM, SESSION_START_SENTINEL};
use crate::test_support::rules::{base62_bytes, check_cut};
use crate::test_support::strategies::{edge_string, number};
use crate::test_support::{assert_same_json_text, config, vectors};
use crate::wire;

/// The case name prefixes of `handles.json`.
const KINDS: [&str; 8] = [
    "derive",
    "conversation",
    "extract",
    "conversation-value",
    "resolve",
    "tags",
    "hook-value",
    "lowercase",
];

/// The base62 digits of a KSUID.
const BASE62: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// Every session source.
const SOURCES: [SessionSource; 4] = [
    SessionSource::Hook,
    SessionSource::Supplied,
    SessionSource::Omitted,
    SessionSource::Foreign,
];

/// The source named `text`.
fn source_from_json(text: &str) -> SessionSource {
    SOURCES
        .into_iter()
        .find(|source| source.as_str() == text)
        .unwrap_or_else(|| panic!("no session source {text:?}"))
}

/// The resolution `value` holds in camelCase form. An `agentId` comes with `agentSource:
/// "supplied"`, the one agent source there is.
fn resolution_from_json(value: &Value) -> HandleResolution {
    let field = |name: &str| {
        value
            .get(name)
            .unwrap_or_else(|| panic!("resolution {value} has no {name}"))
    };
    let agent_id = value.get("agentId").map(|agent| {
        assert_eq!(
            value.get("agentSource"),
            Some(&json!("supplied")),
            "{value}"
        );
        agent.as_str().unwrap().to_owned()
    });
    HandleResolution {
        session_source: source_from_json(field("sessionSource").as_str().unwrap()),
        session_key: value
            .get("sessionKey")
            .map(|key| key.as_str().unwrap().to_owned()),
        hook_mode: field("hookMode").as_bool().unwrap(),
        agent_id,
    }
}

/// `res` in camelCase form, keys in the fixture's order.
fn resolution_to_json(res: &HandleResolution) -> Value {
    let mut fixture = Map::new();
    fixture.insert("sessionSource".into(), json!(res.session_source.as_str()));
    fixture.insert("hookMode".into(), json!(res.hook_mode));
    if let Some(key) = &res.session_key {
        fixture.insert("sessionKey".into(), json!(key));
    }
    if let Some(agent) = &res.agent_id {
        fixture.insert("agentId".into(), json!(agent));
        fixture.insert("agentSource".into(), json!("supplied"));
    }
    Value::Object(fixture)
}

/// The tool arguments of an `{args?, ...}` input: `None` when absent or not an object (rmcp's tool
/// arguments are an object or absent; nothing is read off any other value).
fn args_of(input: &Value) -> Option<&Map<String, Value>> {
    input.get("args").and_then(Value::as_object)
}

/// The string `field` of `input`: `None` when absent or `null`.
fn optional_str<'a>(input: &'a Value, field: &str) -> Option<&'a str> {
    match input.get(field) {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_str()
                .unwrap_or_else(|| panic!("{field} of {input} is not a string")),
        ),
    }
}

fn flag(input: &Value, field: &str) -> bool {
    input[field]
        .as_bool()
        .unwrap_or_else(|| panic!("{field} of {input} is not a boolean"))
}

/// The UTC day of the ISO-8601 `timestamp` of a `conversation` case, through [`utc_day`]: the
/// day of the time that the timestamp names, as the pipeline takes it from a call's start.
fn day_of_case_timestamp(timestamp: &str, name: &str) -> String {
    let time = wire::parse_iso_millis(timestamp)
        .unwrap_or_else(|| panic!("{name}: timestamp {timestamp:?} is not ISO-8601"));
    let day = utc_day(time);
    assert_eq!(
        day,
        day_of_timestamp(timestamp),
        "{name}: the day of the timestamp text"
    );
    day
}

/// Checks one `handles.json` case against its output; returns its kind (the name prefix).
fn check_case(case: &Map<String, Value>) -> &'static str {
    let name = vectors::name(case);
    // The longest prefix first: `conversation-value` before `conversation`.
    let mut kinds = KINDS;
    kinds.sort_by_key(|kind| std::cmp::Reverse(kind.len()));
    let kind = kinds
        .into_iter()
        .find(|kind| {
            name.strip_prefix(kind)
                .is_some_and(|rest| rest.starts_with(':'))
        })
        .unwrap_or_else(|| panic!("{name}: unknown kind"));
    // The `lowercase` case has no input.
    let input = case.get("input").unwrap_or(&Value::Null);
    let output = &case["output"];
    match kind {
        "derive" => {
            let id = input["id"].as_str().unwrap();
            let actual = derive_session_id(id, optional_str(input, "projectId"));
            assert_same_json_text(&json!(actual), output, name);
        }
        "conversation" => {
            let value = input["value"].as_str().unwrap();
            let project = optional_str(input, "projectId");
            let actor = optional_str(input, "actorId");
            let day = day_of_case_timestamp(input["timestamp"].as_str().unwrap(), name);
            let actual = json!({
                "hashInput": conversation_hash_input(value, project, actor, &day),
                "sessionId": derive_conversation_session_id(value, project, actor, &day),
            });
            assert_same_json_text(&actual, output, name);
        }
        "extract" => {
            let param = input["name"].as_str().unwrap();
            let actual = extract_handle(args_of(input), param);
            assert_same_json_text(&json!(actual), output, name);
        }
        "conversation-value" => {
            let actual = extract_conversation_value(args_of(input));
            assert_same_json_text(&json!(actual), output, name);
        }
        "resolve" => {
            let res = resolve_handles(
                args_of(input),
                flag(input, "hookMode"),
                flag(input, "agentTracking"),
                flag(input, "sessionParamIsOurs"),
            );
            assert_same_json_text(&resolution_to_json(&res), output, name);
        }
        "tags" => {
            let res = resolution_from_json(&input["res"]);
            let actual = build_handle_tags(&res, optional_str(input, "protocolVersion"));
            assert_same_json_text(&Value::Object(actual), output, name);
        }
        "hook-value" => {
            let (session_id, source) = session_from_hook_value(
                optional_str(input, "value"),
                optional_str(input, "projectId"),
            );
            let actual = json!({
                "sessionId": session_id,
                "sessionSource": source.as_str(),
            });
            assert_same_json_text(&actual, output, name);
        }
        "lowercase" => check_lowercase(case),
        _ => unreachable!("{name}: kind {kind:?} has no check"),
    }
    kind
}

/// The sentinel test of `resolve_handles` is `eq_ignore_ascii_case` against `start`, which stands
/// in for lower-casing the value and comparing it with `start`. The two agree when no character but
/// the letter in its two ASCII cases has that letter as its lowercase, and no character lowercases
/// to a part of the sentinel. The case lists them for every character of the BMP, from the Unicode
/// tables of this build.
fn check_lowercase(case: &Map<String, Value>) {
    let name = vectors::name(case);
    let letters = case["output"]["letters"]
        .as_object()
        .unwrap_or_else(|| panic!("{name}: output.letters is not an object"));
    let sentinel: BTreeSet<char> = SESSION_START_SENTINEL.chars().collect();
    assert_eq!(
        letters.keys().cloned().collect::<BTreeSet<_>>(),
        sentinel.iter().map(char::to_string).collect(),
        "{name}: one entry per letter of the sentinel"
    );
    for (letter, chars) in letters {
        let upper = letter.to_ascii_uppercase();
        let listed: BTreeSet<String> = chars
            .as_array()
            .unwrap_or_else(|| panic!("{name}: letters.{letter} is not an array"))
            .iter()
            .map(|c| {
                c.as_str()
                    .unwrap_or_else(|| panic!("{name}: {c} is not a string"))
                    .to_owned()
            })
            .collect();
        assert_eq!(
            listed,
            BTreeSet::from([letter.clone(), upper]),
            "{name}: only the ASCII cases of {letter} lowercase to it"
        );
        for unit in (0_u32..=0xFFFF).filter_map(char::from_u32) {
            let text = unit.to_string();
            assert_eq!(
                text.eq_ignore_ascii_case(letter),
                listed.contains(&text),
                "{name}: U+{:04X} against {letter}",
                u32::from(unit)
            );
        }
    }
    for (character, lower) in case["output"]["expanding"]
        .as_object()
        .unwrap_or_else(|| panic!("{name}: output.expanding is not an object"))
    {
        let lower = lower
            .as_str()
            .unwrap_or_else(|| panic!("{name}: expanding.{character} is not a string"));
        assert!(
            !SESSION_START_SENTINEL.contains(lower),
            "{name}: {character:?} lowercases to {lower:?}, a part of the sentinel"
        );
    }
}

#[test]
fn fixture_cases_hold() {
    let seen: BTreeSet<&str> = vectors::cases("handles").iter().map(check_case).collect();
    assert_eq!(
        seen,
        BTreeSet::from(KINDS),
        "handles.json must have cases of every kind"
    );
}

/// The seven vectors of the cross-SDK brief (Appendix B), named `conversation:appendix-b-<n>`,
/// and the hook-mode vector, are all in `handles.json`, so [`fixture_cases_hold`] checks them.
#[test]
fn the_cross_sdk_vectors_are_present() {
    let cases = vectors::cases("handles");
    let names: BTreeSet<&str> = cases.iter().map(vectors::name).collect();
    for n in 1..=7 {
        let name = format!("conversation:appendix-b-{n}");
        assert!(names.contains(name.as_str()), "{name}");
    }
    assert!(names.contains("hook-value:appendix-b-hook"));
}

/// A session ID's shape: `ses_` and 27 base62 digits.
fn has_session_shape(id: &str) -> bool {
    id.strip_prefix("ses_")
        .is_some_and(|body| body.chars().count() == 27 && body.chars().all(|c| BASE62.contains(c)))
}

#[test]
fn ids_have_the_shape() {
    let derived = derive_session_id("anything", Some("proj_1"));
    assert!(has_session_shape(&derived), "{derived}");
    let conversation =
        derive_conversation_session_id("fix-login-bug", Some("proj_1"), None, "2026-12-21");
    assert!(has_session_shape(&conversation), "{conversation}");
    let event = new_event_id().unwrap();
    let body = event.strip_prefix("evt_").unwrap();
    assert_eq!(body.chars().count(), 27, "{event}");
    assert!(body.chars().all(|c| BASE62.contains(c)), "{event}");
    assert_ne!(event, new_event_id().unwrap());
}

/// The day is the UTC date: the last millisecond of a day and the first of the next one differ.
#[test]
fn utc_day_is_the_utc_date() {
    let last = UNIX_EPOCH + Duration::from_millis(1_797_897_599_999);
    assert_eq!(utc_day(last), "2026-12-21");
    assert_eq!(utc_day(last + Duration::from_millis(1)), "2026-12-22");
    assert_eq!(utc_day(UNIX_EPOCH), "1970-01-01");
    assert_eq!(day_of_timestamp("2026"), "2026");
}

/// White space that `wire::trim` removes and its neighbors that it keeps, 0 to 2 of them.
fn padding() -> impl Strategy<Value = String> + Clone {
    let c = prop::sample::select(vec![
        ' ', '\t', '\n', '\r', '\u{A0}', '\u{3000}', '\u{FEFF}', '\u{85}', '\u{180E}', '\u{200B}',
    ]);
    prop::collection::vec(c, 0..=2).prop_map(String::from_iter)
}

/// Spellings of the start sentinel: each letter in either ASCII case or a non-ASCII look-alike
/// (`ſ`, fullwidth letters, small capital S), padded, sometimes inside a longer word.
fn start_spelling() -> impl Strategy<Value = String> + Clone {
    let letter = |options: &[char]| prop::sample::select(options.to_vec());
    let word = (
        letter(&['s', 'S', 's', 'S', 'ſ', '\u{FF33}', '\u{A731}']),
        letter(&['t', 'T', 't', 'T', '\u{FF54}']),
        letter(&['a', 'A', 'a', 'A', '\u{FF21}']),
        letter(&['r', 'R']),
        letter(&['t', 'T']),
    )
        .prop_map(|(s, t, a, r, t2)| String::from_iter([s, t, a, r, t2]));
    let affix = prop::sample::select(vec!["", "", "", "", "re", "s", " now"]);
    (padding(), affix.clone(), word, affix, padding())
        .prop_map(|(head, before, word, after, tail)| format!("{head}{before}{word}{after}{tail}"))
}

/// A valid session ID, sometimes padded.
fn padded_valid_id() -> impl Strategy<Value = String> + Clone {
    let digit = prop::sample::select(BASE62.chars().collect::<Vec<_>>());
    let body = prop::collection::vec(digit, 27).prop_map(String::from_iter);
    (padding(), body, padding()).prop_map(|(head, body, tail)| format!("{head}ses_{body}{tail}"))
}

/// A `session_id` or `agent_id` argument (`None`: the key is absent).
fn handle_value() -> impl Strategy<Value = Option<Value>> + Clone {
    let other = prop::sample::select(vec![
        json!(null),
        json!(true),
        json!(["start"]),
        json!({"a": "start"}),
    ]);
    prop_oneof![
        1 => Just(None),
        3 => edge_string(8).prop_map(|s| Some(json!(s))),
        3 => start_spelling().prop_map(|s| Some(json!(s))),
        2 => padded_valid_id().prop_map(|s| Some(json!(s))),
        1 => number().prop_map(|n| Some(Value::Number(n))),
        1 => other.prop_map(Some),
    ]
}

/// Tool arguments: absent, or an object with `session_id`, `agent_id` and another key, each
/// sometimes absent.
fn handle_args() -> impl Strategy<Value = Option<Map<String, Value>>> + Clone {
    let args = (
        handle_value(),
        handle_value(),
        proptest::option::of(edge_string(4)),
    )
        .prop_map(|(session, agent, other)| {
            let mut args = Map::new();
            if let Some(other) = other {
                args.insert("other".into(), json!(other));
            }
            if let Some(agent) = agent {
                args.insert(AGENT_ID_PARAM.into(), agent);
            }
            if let Some(session) = session {
                args.insert(SESSION_ID_PARAM.into(), session);
            }
            args
        });
    prop_oneof![1 => Just(None), 9 => args.prop_map(Some)]
}

/// An agent ID for the tags: any [`edge_string`], or one whose 200th UTF-16 unit is near its end.
fn tag_agent_id() -> impl Strategy<Value = String> + Clone {
    prop_oneof![
        edge_string(260),
        (197_usize..=201, edge_string(3)).prop_map(|(n, tail)| "a".repeat(n) + &tail),
    ]
}

/// The cases of `handles_cases.json`: random IDs and projects for `derive`, random tool arguments
/// for `extract` and `resolve` (with every hook mode, agent tracking and parameter owner), and
/// random resolutions and protocol versions for `tags`.
#[test]
fn every_kind_matches_handles_cases() {
    let seen: BTreeSet<&str> = vectors::cases("handles_cases")
        .iter()
        .map(check_case)
        .collect();
    assert_eq!(
        seen,
        BTreeSet::from(["derive", "extract", "resolve", "tags"]),
        "handles_cases.json has cases of each kind"
    );
}

proptest! {
    #![proptest_config(config())]

    /// A derived session ID holds the SHA-256 hash of `"<id>:<project>"`, or of the ID alone
    /// without a project or with an empty one: its seconds are those of 2024-01-01T00:00:00Z plus
    /// the first 4 hash bytes (big-endian) in milliseconds, and its payload is hash bytes 4 to 19.
    #[test]
    fn derive_holds_the_hash_of_the_id_and_the_project(
        id in edge_string(40),
        project in prop_oneof![
            1 => Just(None),
            1 => Just(Some(String::new())),
            3 => edge_string(10).prop_map(Some),
        ],
    ) {
        let derived = derive_session_id(&id, project.as_deref());
        prop_assert!(has_session_shape(&derived), "{}", derived);
        let hashed = match project.as_deref() {
            Some(project) if !project.is_empty() => format!("{id}:{project}"),
            _ => id.clone(),
        };
        let hash = Sha256::digest(hashed.as_bytes());
        let offset = u64::from(u32::from_be_bytes(hash[..4].try_into().unwrap()));
        let seconds = u32::try_from((DERIVE_EPOCH_MS + offset - ksuid::EPOCH_MS) / 1_000).unwrap();
        let bytes = base62_bytes(&derived["ses_".len()..]);
        prop_assert_eq!(&bytes[..4], &seconds.to_be_bytes()[..]);
        prop_assert_eq!(&bytes[4..], &hash[4..20]);
    }

    /// The hash input of a conversation is the JSON text that the SDK writes for the five strings
    /// ([`wire::stringify`], JavaScript's `JSON.stringify` text), with `""` for a part that is
    /// absent, and the conversation session ID holds its SHA-256 hash as a derived ID does.
    #[test]
    fn conversation_id_holds_the_hash_of_the_javascript_json_text(
        value in edge_string(40),
        project in proptest::option::of(edge_string(10)),
        actor in proptest::option::of(edge_string(10)),
        millis in 0_u64..4_102_444_800_000,
    ) {
        let day = utc_day(UNIX_EPOCH + Duration::from_millis(millis));
        let input = conversation_hash_input(&value, project.as_deref(), actor.as_deref(), &day);
        let parts = json!([
            "conversation",
            value,
            project.clone().unwrap_or_default(),
            actor.clone().unwrap_or_default(),
            day,
        ]);
        prop_assert_eq!(&input, &wire::stringify(&parts));
        let derived =
            derive_conversation_session_id(&value, project.as_deref(), actor.as_deref(), &day);
        prop_assert!(has_session_shape(&derived), "{}", derived);
        let hash = Sha256::digest(input.as_bytes());
        let offset = u64::from(u32::from_be_bytes(hash[..4].try_into().unwrap()));
        let seconds = u32::try_from((DERIVE_EPOCH_MS + offset - ksuid::EPOCH_MS) / 1_000).unwrap();
        let bytes = base62_bytes(&derived["ses_".len()..]);
        prop_assert_eq!(&bytes[..4], &seconds.to_be_bytes()[..]);
        prop_assert_eq!(&bytes[4..], &hash[4..20]);
    }

    /// A handle is a trimmed, non-empty string value; a conversation value is that or a number
    /// in its JavaScript text. The session is the hook's in hook mode, foreign when the tool owns
    /// `session_id`, omitted when there is no conversation value or it is `start` in any ASCII
    /// case, and otherwise supplied, with the value as its key, whatever its shape. The agent ID is
    /// its handle with agent tracking, and absent without.
    #[test]
    fn extract_and_resolve_follow_the_session_rules(
        args in handle_args(),
        hook_mode in any::<bool>(),
        agent_tracking in any::<bool>(),
        session_param_is_ours in any::<bool>(),
    ) {
        let handle = |param: &str| {
            args.as_ref()
                .and_then(|args| args.get(param))
                .and_then(Value::as_str)
                .map(wire::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        for param in [SESSION_ID_PARAM, AGENT_ID_PARAM] {
            prop_assert_eq!(extract_handle(args.as_ref(), param), handle(param), "{}", param);
        }
        let conversation = match args.as_ref().and_then(|args| args.get(SESSION_ID_PARAM)) {
            Some(Value::Number(number)) => Some(wire::stringify(&Value::Number(number.clone()))),
            _ => handle(SESSION_ID_PARAM),
        };
        prop_assert_eq!(extract_conversation_value(args.as_ref()), conversation.clone());
        let res = resolve_handles(args.as_ref(), hook_mode, agent_tracking, session_param_is_ours);
        prop_assert_eq!(res.hook_mode, hook_mode);
        prop_assert_eq!(res.agent_id.clone(), handle(AGENT_ID_PARAM).filter(|_| agent_tracking));
        let expected = if hook_mode {
            (SessionSource::Hook, None)
        } else if !session_param_is_ours {
            (SessionSource::Foreign, None)
        } else {
            match conversation {
                Some(value) if !value.eq_ignore_ascii_case("start") => {
                    (SessionSource::Supplied, Some(value))
                }
                _ => (SessionSource::Omitted, None),
            }
        };
        prop_assert_eq!((res.session_source, res.session_key), expected);
    }

    /// The tags are the session source; the session version `2` for the sources `supplied` and
    /// `omitted`; with a session key, that key and with a non-empty agent ID, that ID, each with
    /// CR and LF written as spaces and cut to its longest prefix of at most 200 UTF-16 units, and
    /// the agent source `supplied`; and a non-empty protocol version. They come in that order.
    #[test]
    fn handle_tags_hold_the_source_the_version_the_cut_key_and_agent_and_the_protocol(
        agent_id in proptest::option::of(tag_agent_id()),
        session_key in proptest::option::of(tag_agent_id()),
        source in prop::sample::select(SOURCES.to_vec()),
        hook_mode in any::<bool>(),
        protocol_version in proptest::option::of(prop_oneof![
            Just(String::new()),
            Just("2025-11-25".to_owned()),
            edge_string(6),
        ]),
    ) {
        let res = HandleResolution {
            session_source: source,
            session_key: session_key.clone(),
            hook_mode,
            agent_id: agent_id.clone(),
        };
        let tags = build_handle_tags(&res, protocol_version.as_deref());
        prop_assert_eq!(&tags["agentcat_session_id_source"], source.as_str());
        let mut keys = vec!["agentcat_session_id_source"];
        if matches!(source, SessionSource::Supplied | SessionSource::Omitted) {
            prop_assert_eq!(tags.get("agentcat_session_version").cloned(), Some(json!("2")));
            keys.push("agentcat_session_version");
        }
        let flat = |text: &str| -> String {
            text.chars().map(|c| if c == '\r' || c == '\n' { ' ' } else { c }).collect()
        };
        if let Some(key) = session_key {
            let tag = tags.get("agentcat_session_key").and_then(Value::as_str);
            check_cut(&flat(&key), tag.unwrap_or_default(), 200)?;
            keys.push("agentcat_session_key");
        }
        if let Some(agent) = agent_id.filter(|agent| !agent.is_empty()) {
            let tag = tags.get("agentcat_agent_id").and_then(Value::as_str);
            check_cut(&flat(&agent), tag.unwrap_or_default(), 200)?;
            prop_assert_eq!(tags.get("agentcat_agent_id_source").cloned(), Some(json!("supplied")));
            keys.extend(["agentcat_agent_id", "agentcat_agent_id_source"]);
        }
        if let Some(version) = protocol_version.filter(|version| !version.is_empty()) {
            prop_assert_eq!(tags.get("agentcat_protocol_version").cloned(), Some(json!(version)));
            keys.push("agentcat_protocol_version");
        }
        prop_assert_eq!(tags.keys().map(String::as_str).collect::<Vec<_>>(), keys);
    }

    /// A hook value derives the session from its trimmed text; no value or a blank one gives no
    /// session ID and the source `omitted`. Nothing is random.
    #[test]
    fn hook_value_derives_or_omits(
        value in proptest::option::of(prop_oneof![edge_string(12), padding()]),
        project in proptest::option::of(edge_string(6)),
    ) {
        let (session_id, source) = session_from_hook_value(value.as_deref(), project.as_deref());
        if let Some(trimmed) = value.as_deref().map(wire::trim).filter(|value| !value.is_empty()) {
            prop_assert_eq!(source, SessionSource::Hook);
            prop_assert_eq!(session_id, derive_session_id(trimmed, project.as_deref()));
        } else {
            prop_assert_eq!(source, SessionSource::Omitted);
            prop_assert_eq!(session_id, String::new());
        }
    }
}
