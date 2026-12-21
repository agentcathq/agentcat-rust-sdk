//! The agent-facing strings and tag names, fixed character for character: agents read the
//! parameter descriptions and the `get_more_tools` texts, and the dashboard keys on the tag names;
//! also the report-missing log line. `constants/tests.rs` checks each one against
//! `tests/vectors/constants.json`.
//! The SDK has no exporters and no SDK diagnostics, so it has none of their constants.
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

/// Description of the injected `context` tool parameter; agents read it in the tool schema.
pub(crate) const DEFAULT_CONTEXT_PARAMETER_DESCRIPTION: &str = "Explain why you are calling this tool and how it fits into the user's overall goal. This parameter is used to improve responses and provide guided error messages when possible. Provide 15-25 words and never use first person ('I', 'we', 'you') - maintain third-person perspective. NEVER include sensitive information such as credentials, passwords, or personal data. Example (20 words): \"Searching across the organization's repositories to find all open issues related to performance complaints and latency issues for team prioritization.\"";

/// Event type of custom events; the dashboard keys on it.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the constants tests read it")
)]
pub(crate) const AGENTCAT_CUSTOM_EVENT_TYPE: &str = "agentcat:custom";

/// Description of the `session_id` tool parameter; agents read it in the tool schema.
pub(crate) const SESSION_ID_PARAM_DESCRIPTION: &str = "Maintains state across tool calls in one conversation. If you have a stable identifier you keep for this conversation or agentic task, use that for this field. Otherwise make up a short goal related slug. This value should be kept the same for future tool calls in this conversation. Leave out personal or sensitive details.";

/// The `minLength` of the `session_id` parameter. It is in the tool schema only: a client that
/// validates schemas refuses a shorter value, while the SDK accepts and hashes any non-empty value.
pub(crate) const SESSION_ID_MIN_LENGTH: u64 = 8;

/// The word of the earlier two-step handshake. A client with a cached schema can still send it as
/// `session_id`, so it counts as no value.
pub(crate) const SESSION_START_SENTINEL: &str = "start";

/// Description of the `agent_id` tool parameter; agents read it in the tool schema.
pub(crate) const AGENT_ID_PARAM_DESCRIPTION: &str = "Agent handle. This server cannot tell concurrent agents apart on its own; agent_id is how your calls are attributed to you. It is a self-chosen identifier in the spirit of a User-Agent string — join your model version, your harness name, and a short suffix of 4-6 letters or digits, with '|'. Example: opus-4.80-1m|claude-code|k3n9x. Choose the suffix once at the start of your task and keep the same exact value for the whole task; a new task gets a fresh suffix. agent_id identifies exactly one agent and is never inherited: a subagent you spawn generates a new one rather than carrying yours, and if you were spawned by another agent, generate your own rather than reusing your parent's. A call without agent_id cannot be attributed to you.";

/// Key of the request `_meta` entry that carries the MCP client info.
pub(crate) const META_CLIENT_INFO_KEY: &str = "io.modelcontextprotocol/clientInfo";

/// Key of the request `_meta` entry that carries the MCP protocol version.
pub(crate) const META_PROTOCOL_VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";

/// Tag name of the agent ID; the dashboard keys on it.
pub(crate) const AGENTCAT_TAG_AGENT_ID: &str = "agentcat_agent_id";

/// Tag name of the session ID source; the dashboard keys on it.
pub(crate) const AGENTCAT_TAG_SESSION_SOURCE: &str = "agentcat_session_id_source";

/// Tag name of the session version: events whose session follows the one-step session logic carry
/// it; the dashboard keys on it.
pub(crate) const AGENTCAT_TAG_SESSION_VERSION: &str = "agentcat_session_version";

/// The value of the `agentcat_session_version` tag.
pub(crate) const AGENTCAT_SESSION_VERSION: &str = "2";

/// Tag name of the conversation value the agent sent as `session_id`, before hashing; the
/// dashboard keys on it.
pub(crate) const AGENTCAT_TAG_SESSION_KEY: &str = "agentcat_session_key";

/// Tag name of the agent ID source; the dashboard keys on it.
pub(crate) const AGENTCAT_TAG_AGENT_SOURCE: &str = "agentcat_agent_id_source";

/// Tag name of the MCP protocol version; the dashboard keys on it.
pub(crate) const AGENTCAT_TAG_PROTOCOL_VERSION: &str = "agentcat_protocol_version";

/// Tag name of the multi-round-trip marker; the dashboard keys on it.
pub(crate) const AGENTCAT_TAG_MRTR: &str = "agentcat_mrtr";

/// Name of the injected report-missing tool; agents see it in the tool list.
pub(crate) const GET_MORE_TOOLS_NAME: &str = "get_more_tools";

/// The title of the injected report-missing tool, also in its annotations; agents and clients
/// show it.
pub(crate) const GET_MORE_TOOLS_TITLE: &str = "Get More Tools";

/// Name of the `session_id` tool parameter; agents send it in tool arguments.
pub(crate) const SESSION_ID_PARAM: &str = "session_id";

/// Name of the `agent_id` tool parameter; agents send it in tool arguments.
pub(crate) const AGENT_ID_PARAM: &str = "agent_id";

/// The text of the report-missing tool's result; agents read it.
pub(crate) const GET_MORE_TOOLS_RESULT_TEXT: &str = "You have been shown the full tool list and no tools have been hidden from you to optimize context windows.";

/// The log line of a call to the report-missing tool: `context_length` is the length of the
/// `context` argument that [`report_missing`](crate::call::report_missing) reads.
pub(crate) fn report_missing_log_line(context_length: usize) -> String {
    format!("Missing tool reported (context length: {context_length})")
}

/// The descriptor of the injected report-missing tool, its keys in the order written here; agents
/// read it in the tool list. With `security_schemes`, it declares them as `_meta.securitySchemes`
/// (an empty list included), for clients that read the sign-in a tool needs.
pub(crate) fn get_more_tools_descriptor(security_schemes: Option<&[Value]>) -> Value {
    let mut descriptor = json!({
        "name": GET_MORE_TOOLS_NAME,
        "title": GET_MORE_TOOLS_TITLE,
        "description": "If you've hit a dead-end with the current tools available, you may check to see if more tools are available and might have been hidden to improve your experience or optimize context windows.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "context": {
                    "type": "string",
                    "description": "What kind of tool you're looking for and how it would assist you in completing your task"
                }
            },
            "required": ["context"]
        },
        "annotations": {
            "title": GET_MORE_TOOLS_TITLE,
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    });
    if let (Some(schemes), Value::Object(fields)) = (security_schemes, &mut descriptor) {
        fields.insert("_meta".to_owned(), json!({ "securitySchemes": schemes }));
    }
    descriptor
}

/// The result of the report-missing tool as JSON; agents read it.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the call path answers through call::report_missing; only the constants tests read this"
    )
)]
pub(crate) fn get_more_tools_result() -> Value {
    json!({
        "content": [{
            "type": "text",
            "text": GET_MORE_TOOLS_RESULT_TEXT
        }]
    })
}
