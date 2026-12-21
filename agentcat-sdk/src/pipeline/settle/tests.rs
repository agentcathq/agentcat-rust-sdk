//! The settling of the call hooks and the application of their results: each `hooks:*` case of
//! `tests/vectors/queue.json` against the fixture, and the Rust-only paths (the abort after the
//! budget; a panicking hook). Each hook is a task on the test runtime that has finished (`returns`,
//! `throws`) or never finishes (`hangs`), and every wait uses a 50 ms budget; the timeout text
//! keeps the fixed `30000` whatever the budget is.
use std::future::pending;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;

use super::{HookResults, PendingSession, apply, settle};
use crate::config::{HookError, UserIdentity};
use crate::handles::{derive_conversation_session_id, derive_session_id};
use crate::hooks::PendingHooks;
use crate::pipeline::EventObject;
use crate::test_support::json::object;
use crate::test_support::queue::{self, Task, returns, throws};
use crate::test_support::{assert_same_json_text, vectors};
use crate::wire;

/// The hook budget of every test.
const BUDGET: Duration = Duration::from_millis(50);

/// Sets its flag when it is dropped.
struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A hook task that never finishes and sets `dropped` when its future is dropped.
fn hangs_watched<T: Send + 'static>(dropped: &Arc<AtomicBool>) -> Task<T> {
    let flag = DropFlag(Arc::clone(dropped));
    tokio::spawn(async move {
        let _flag = flag;
        pending::<Result<Option<T>, HookError>>().await
    })
}

/// A tool-call event as `from_call` leaves it, in key order, with the session `session` (`""` in
/// hook mode) and the SDK tags `tags`.
fn call_event(session: &str, tags: Value) -> EventObject {
    let mut event = object(json!({
        "id": "",
        "sessionId": session,
        "projectId": "proj_1",
        "eventType": "mcp:tools/call",
        "timestamp": "2026-10-23T11:59:59.250Z",
        "duration": 750,
        "sdkLanguage": "Rust",
        "serverName": "server",
        "clientName": "client",
        "identifyActorData": {},
        "resourceName": "echo",
        "parameters": {"request": {}, "extra": {}},
        "response": {"content": []},
    }));
    event.insert("tags".to_owned(), tags);
    event
}

/// The keys of `event`, in order.
fn keys(event: &EventObject) -> Vec<&str> {
    event.keys().map(String::as_str).collect()
}

/// The order in which the hooks' results apply: the hook-mode session first, then the identity in
/// its places, then the customer tags under the SDK tags, then the properties.
#[tokio::test]
async fn settled_hooks_apply_in_the_documented_order() {
    let user = UserIdentity::new("user-42")
        .user_name("Ada")
        .user_data(object(json!({"plan": "pro"})));
    let hooks = PendingHooks {
        resolve_session_id: Some(returns(Some("  customer-abc ".to_owned()))),
        identify: Some(returns(Some(user))),
        event_tags: Some(returns(Some(object(
            json!({"env": "test", "agentcat_session_id_source": "customer"}),
        )))),
        event_properties: Some(returns(Some(object(json!({"device": "mobile"}))))),
    };
    let mut log = Vec::new();
    let results = settle(hooks, BUDGET, &mut log).await;
    assert_eq!(log, Vec::<String>::new());

    let mut event = call_event("", json!({"agentcat_session_id_source": "hook"}));
    apply(&mut event, results, &PendingSession::Hook);
    let expected = json!({
        "id": "",
        "sessionId": derive_session_id("customer-abc", Some("proj_1")),
        "projectId": "proj_1",
        "eventType": "mcp:tools/call",
        "timestamp": "2026-10-23T11:59:59.250Z",
        "duration": 750,
        "sdkLanguage": "Rust",
        "serverName": "server",
        "clientName": "client",
        "identifyActorGivenId": "user-42",
        "identifyActorName": "Ada",
        "identifyActorData": {"plan": "pro"},
        "resourceName": "echo",
        "parameters": {"request": {}, "extra": {}},
        "response": {"content": []},
        "tags": {"env": "test", "agentcat_session_id_source": "hook"},
        "properties": {"device": "mobile"},
    });
    assert_eq!(
        wire::stringify(&Value::Object(event)),
        wire::stringify(&expected)
    );
}

/// A hook that has not settled within the budget is aborted after the timeout line, which names 30
/// 000 ms whatever the budget is, and the event goes on without it.
#[tokio::test]
async fn hanging_hook_is_aborted_after_budget() {
    let dropped = Arc::new(AtomicBool::new(false));
    let mut hooks = PendingHooks::default();
    hooks.identify = Some(hangs_watched(&dropped));
    hooks.event_tags = Some(returns(Some(object(json!({"env": "test"})))));
    let mut log = Vec::new();
    let started = Instant::now();
    let results = settle(hooks, BUDGET, &mut log).await;
    let waited = started.elapsed();
    assert!(waited >= BUDGET, "settled after {waited:?}");
    assert!(waited < Duration::from_secs(2), "settled after {waited:?}");
    assert_eq!(
        log,
        ["Warning: identify hook did not settle within 30000ms; publishing event without it"]
    );
    assert_eq!(results.identity, None);
    assert_eq!(results.tags, Some(object(json!({"env": "test"}))));

    let observed = tokio::time::timeout(Duration::from_secs(1), async {
        while !dropped.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(
        observed.is_ok(),
        "the hook's future was not dropped: no abort"
    );
}

/// A hook that panics gives the background-failure line with the panic's message and no value; the
/// other hooks still apply. A panicking `resolve_session_id` (a panic anywhere in the hook's code
/// happens inside its task, since the code runs when the task is first polled) leaves the event
/// without a session ID and with the source `omitted`, as a contained failure does. The panic also prints through the process panic
/// hook.
#[tokio::test]
async fn panicking_hook_logs_and_publishes_without_it() {
    let session: Task<String> = tokio::spawn(async { panic!("sync hook boom") });
    let identify: Task<UserIdentity> = tokio::spawn(async { panic!("identify exploded") });
    let mut hooks = PendingHooks::default();
    hooks.resolve_session_id = Some(session);
    hooks.identify = Some(identify);
    hooks.event_properties = Some(returns(Some(object(json!({"device": "mobile"})))));
    let mut log = Vec::new();
    let results = settle(hooks, BUDGET, &mut log).await;
    assert_eq!(
        log,
        [
            "Warning: resolve_session_id hook failed in background - sync hook boom",
            "Warning: identify hook failed in background - identify exploded",
        ]
    );
    assert_eq!(results.session_value, None);
    assert_eq!(results.identity, None);

    let mut event = call_event("", json!({"agentcat_session_id_source": "hook"}));
    apply(&mut event, results, &PendingSession::Hook);
    assert_eq!(event["sessionId"], json!(""));
    assert_eq!(
        event["tags"],
        json!({"agentcat_session_id_source": "omitted"})
    );
    assert_eq!(event.get("identifyActorGivenId"), None);
    assert_eq!(event["identifyActorData"], json!({}));
    assert_eq!(event["properties"], json!({"device": "mobile"}));
}

/// A hook that is not set and a hook that gives nothing (`None`) give no result and no log line,
/// and the event keeps what the call gave it: no identity, the SDK tags only, no properties.
#[tokio::test]
async fn unset_and_null_hooks_change_nothing() {
    let mut log = Vec::new();
    let results = settle(PendingHooks::default(), BUDGET, &mut log).await;
    assert!(results.identity.is_none() && results.tags.is_none());
    assert!(results.session_value.is_none() && results.properties.is_none());

    let mut hooks = PendingHooks::default();
    hooks.identify = Some(returns(None));
    hooks.event_tags = Some(returns(None));
    hooks.event_properties = Some(returns(None));
    let results = settle(hooks, BUDGET, &mut log).await;
    assert_eq!(log, Vec::<String>::new());
    let mut event = call_event("ses_1", json!({"agentcat_session_id_source": "supplied"}));
    let before = event.clone();
    apply(&mut event, results, &PendingSession::Settled);
    assert_eq!(
        wire::stringify(&Value::Object(event)),
        wire::stringify(&Value::Object(before))
    );
}

/// A hook's own error gives the per-hook text followed by the error's `Display`, in the order the
/// hooks settle together.
#[tokio::test]
async fn hook_errors_use_the_pinned_texts() {
    let hooks = PendingHooks {
        resolve_session_id: Some(throws("no session")),
        identify: Some(throws("no identity")),
        event_tags: Some(throws("no tags")),
        event_properties: Some(throws("no properties")),
    };
    let mut log = Vec::new();
    let results = settle(hooks, BUDGET, &mut log).await;
    assert_eq!(
        log,
        [
            "resolve_session_id hook error: no session",
            "Error: identify hook returned an error - no identity",
            "event_tags callback error: no tags",
            "event_properties callback error: no properties",
        ]
    );
    assert_eq!(results.session_value, None);
    assert_eq!(results.identity, None);
    assert_eq!(results.tags, None);
    assert_eq!(results.properties, None);
}

/// The `event_tags` result goes through `validate_tags` when it settles; each dropped tag gives the
/// pinned line, and only the valid tags remain.
#[tokio::test]
async fn invalid_tags_are_dropped_with_the_pinned_logs() {
    let raw = object(json!({"bad/key": "x", "count": 5, "env": "prod"}));
    let mut hooks = PendingHooks::default();
    hooks.event_tags = Some(returns(Some(raw)));
    let mut log = Vec::new();
    let results = settle(hooks, BUDGET, &mut log).await;
    assert_eq!(
        log,
        [
            "Dropping invalid tag: \"bad/key\" \u{2014} key contains invalid characters or is empty",
            "Dropping invalid tag: \"count\" \u{2014} non-string value (got number)",
        ]
    );
    assert_eq!(results.tags, Some(object(json!({"env": "prod"}))));
}

/// Customer tags merge under the SDK tags: an SDK tag keeps its value on a name collision, at the
/// customer's place in the key order.
#[test]
fn sdk_tags_win_collisions() {
    let mut event = call_event("ses_1", json!({"agentcat_session_id_source": "supplied"}));
    let results = HookResults {
        tags: Some(object(
            json!({"agentcat_session_id_source": "customer", "env": "test"}),
        )),
        ..HookResults::default()
    };
    apply(&mut event, results, &PendingSession::Settled);
    assert_eq!(
        wire::stringify(&event["tags"]),
        r#"{"agentcat_session_id_source":"supplied","env":"test"}"#
    );
}

/// In hook mode a missing hook value gives no session ID and the `omitted` source, and nothing is
/// random; outside hook mode the session stays as the call resolved it.
#[test]
fn hook_mode_without_value_omits_the_session() {
    let mut event = call_event("", json!({"agentcat_session_id_source": "hook"}));
    apply(&mut event, HookResults::default(), &PendingSession::Hook);
    assert_eq!(event["sessionId"], json!(""));
    assert_eq!(
        event["tags"],
        json!({"agentcat_session_id_source": "omitted"})
    );
    assert_eq!(
        keys(&event),
        keys(&call_event("", json!({}))),
        "no key moves"
    );

    let mut untouched = call_event("", json!({"agentcat_session_id_source": "omitted"}));
    apply(
        &mut untouched,
        HookResults::default(),
        &PendingSession::Settled,
    );
    assert_eq!(untouched["sessionId"], json!(""));
    assert_eq!(
        untouched["tags"],
        json!({"agentcat_session_id_source": "omitted"})
    );
}

/// A conversation value becomes the session ID once the identity settles: the hash of the value,
/// the event's project, the identified user's given ID and the UTC day of the event's timestamp.
/// The tags stay as the call wrote them.
#[test]
fn conversation_session_uses_the_settled_actor_and_the_event_day() {
    let tags = json!({"agentcat_session_id_source": "supplied", "agentcat_session_version": "2"});
    let pending = PendingSession::Conversation("fix-login-bug".to_owned());

    let mut anonymous = call_event("", tags.clone());
    apply(&mut anonymous, HookResults::default(), &pending);
    assert_eq!(
        anonymous["sessionId"],
        json!(derive_conversation_session_id(
            "fix-login-bug",
            Some("proj_1"),
            None,
            "2026-10-23"
        ))
    );
    assert_eq!(anonymous["tags"], tags);

    let mut identified = call_event("", tags.clone());
    let results = HookResults {
        identity: Some(UserIdentity::new("user-1")),
        ..HookResults::default()
    };
    apply(&mut identified, results, &pending);
    assert_eq!(
        identified["sessionId"],
        json!(derive_conversation_session_id(
            "fix-login-bug",
            Some("proj_1"),
            Some("user-1"),
            "2026-10-23"
        ))
    );
    assert_ne!(identified["sessionId"], anonymous["sessionId"]);
    assert_eq!(identified["identifyActorGivenId"], json!("user-1"));

    // An empty given ID and an empty project count as none; the day is the UTC date of the
    // timestamp, so the last millisecond of a day and the first of the next one differ.
    let mut late = call_event("", tags.clone());
    late.insert("projectId".to_owned(), json!(""));
    late.insert("timestamp".to_owned(), json!("2026-12-21T23:59:59.999Z"));
    let results = HookResults {
        identity: Some(UserIdentity::new("")),
        ..HookResults::default()
    };
    apply(&mut late, results, &pending);
    assert_eq!(late["sessionId"], json!("ses_2bTpVmIFpy1xoPHmjaKvUicFz9r"));
    let mut early = call_event("", tags);
    early.insert("projectId".to_owned(), json!(""));
    early.insert("timestamp".to_owned(), json!("2026-12-22T00:00:00.000Z"));
    apply(&mut early, HookResults::default(), &pending);
    assert_ne!(early["sessionId"], late["sessionId"]);
}

// ------------------------------------------------------------------- queue.json hooks:* cases

/// The request fields `apply` decides, each with the event key it comes from.
const APPLIED: [(&str, &str); 6] = [
    ("sessionId", "sessionId"),
    ("identifyActorGivenId", "identifyActorGivenId"),
    ("identifyActorName", "identifyActorName"),
    ("identifyData", "identifyActorData"),
    ("tags", "tags"),
    ("properties", "properties"),
];

/// Runs the `queue.json` case `name`: its hook outcomes settle under [`BUDGET`] and apply to its
/// event. The log lines must be the fixture's, as `queue::expected_logs` gives them, and each field
/// of [`APPLIED`] must be the one of the fixture's first request. A case without a request checks
/// only the logs.
async fn check_hook_case(name: &str) {
    let case = queue::case(name);
    let hooks = case["hooks"].as_object().expect("hooks");
    let hook_mode = case.get("hook_mode").and_then(Value::as_bool) == Some(true);
    let mut event = object(case["event"].clone());

    let mut log = Vec::new();
    let results = settle(queue::pending_of(name, hooks), BUDGET, &mut log).await;
    assert_eq!(log, queue::expected_logs(&case), "{name}: logs");

    let session = if hook_mode {
        PendingSession::Hook
    } else {
        PendingSession::Settled
    };
    apply(&mut event, results, &session);
    let Some(request) = case["requests"]
        .as_array()
        .and_then(|requests| requests.first())
    else {
        return;
    };
    for (wire, key) in APPLIED {
        let context = format!("{name}: {wire}");
        match (event.get(key), request.get(wire)) {
            (Some(Value::String(session)), Some(Value::Null)) if key == "sessionId" => {
                assert_eq!(session, "", "{context}");
            }
            (Some(actual), Some(expected)) => assert_same_json_text(actual, expected, &context),
            (None, None) => {}
            (actual, expected) => {
                panic!("{context}: {actual:?} where the fixture has {expected:?}")
            }
        }
    }
}

/// Generates one test per `queue.json` `hooks:*` case, and [`HOOK_CASES`], their names.
macro_rules! hook_cases {
    ($($test:ident => $case:literal,)*) => {
        $(
            #[tokio::test]
            async fn $test() {
                check_hook_case($case).await;
            }
        )*

        /// The `hooks:*` cases that have a test.
        const HOOK_CASES: &[&str] = &[$($case),*];
    };
}

hook_cases! {
    queue_hooks_identify => "hooks:identify",
    queue_hooks_identify_no_data => "hooks:identify-no-data",
    queue_hooks_identify_null => "hooks:identify-null",
    queue_hooks_identify_throws => "hooks:identify-throws",
    queue_hooks_identify_hangs => "hooks:identify-hangs",
    queue_hooks_tags_invalid_mixed => "hooks:tags-invalid:mixed",
    queue_hooks_tags_invalid_51_valid => "hooks:tags-invalid:51-valid",
    queue_hooks_tags_invalid_none_valid => "hooks:tags-invalid:none-valid",
    queue_hooks_tags_invalid_bang_key => "hooks:tags-invalid:bang-key",
    queue_hooks_tags_collide => "hooks:tags-collide",
    queue_hooks_tags_throws => "hooks:tags-throws",
    queue_hooks_properties => "hooks:properties",
    queue_hooks_properties_empty => "hooks:properties-empty",
    queue_hooks_properties_throws => "hooks:properties-throws",
    queue_hooks_session_hook => "hooks:session-hook",
    queue_hooks_session_hook_telemetry_only => "hooks:session-hook-telemetry-only",
    queue_hooks_session_hook_null => "hooks:session-hook-null",
    queue_hooks_session_hook_throws => "hooks:session-hook-throws",
    queue_hooks_all_hang => "hooks:all-hang",
    queue_hooks_all_settle => "hooks:all-settle",
}

/// Every `hooks:*` case of `queue.json` has its test above.
#[test]
fn every_hook_case_has_a_test() {
    let cases = queue::cases();
    let names: Vec<&str> = cases
        .iter()
        .map(vectors::name)
        .filter(|name| name.starts_with("hooks:"))
        .collect();
    assert_eq!(names, HOOK_CASES);
}
