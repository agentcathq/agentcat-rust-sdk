# Changelog

This file lists the notable changes of each release of `agentcat-sdk`.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crate follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.2.0] - 2026-12-21

### Behavior changes

- **Sessions take one step.** The agent sends one `session_id` value for the whole
  conversation. The SDK derives the `ses_` session ID from that value, your project ID, the
  identified user (when `identify` resolves one) and the UTC date. The agent no longer
  sends `start` and waits for an issued ID.
- **Tool results are unchanged.** The SDK adds nothing to `content` or `structuredContent`
  and does not edit a declared `outputSchema`. The `[session_id issued …]` text block and
  the `mcp_session` field are gone.
- A call with no usable `session_id` publishes its event without a session ID, and AgentCat
  assigns the session. The SDK no longer creates a random session ID.
- The same applies when the `resolve_session_id` hook returns `None` or an error, or does not
  settle in time.
- The injected `session_id` input has `minLength: 8` and no `pattern`.
- New event tags: `agentcat_session_version` and `agentcat_session_key`. The tag
  `agentcat_session_id_source` is now `supplied`, `omitted`, `hook` or `foreign`.
- `CallContext::session_id` returns the derived session ID when the agent sent a value and no
  `identify` hook is set. With an `identify` hook, or in hook mode, it returns `None`.

### Added

- `get_more_tools` has a `title`.
- The `Options::get_more_tools_security_schemes` option and the `SecurityScheme` type
  (`SecurityScheme::noauth()`, `SecurityScheme::oauth2(scopes)`) set `_meta.securitySchemes`
  on `get_more_tools`. Submitting your server for an app directory review? Set `Options::get_more_tools_security_schemes` so that `get_more_tools` declares the same sign-in as your other tools. Without the option, the SDK copies the
  schemes when all of your tools declare the same ones.

### Changed

- The descriptions of the injected inputs and of `get_more_tools` have new text.

### Removed

- The `[session_id unrecognized …]` text block.
- The `minted` and `invalid` values of the tag `agentcat_session_id_source`.

### Migration

- If your code or tests read `mcp_session` or the issued-ID text block from a result,
  remove that code.
- If your tests compare tool input schemas or descriptions, update them.
- A conversation that crosses UTC midnight becomes two sessions.

## [1.1.1] - 2026-11-26

### Security

- The SDK now masks sensitive values in every event before the event leaves your server. It
  tests each key in `parameters`, `response` and `error`, at any depth. When the key names a
  secret, the SDK keeps the key and replaces the value with `[redacted]`. A key names a secret
  when it is a known credential header (`authorization`, `cookie`, `x-api-key` and others) or
  has a word such as `token`, `secret`, `password`, `signature` or `api-key`, in any spelling
  (`X-Api-Key`, `HTTP_X_API_KEY`, `xApiKey`). Before, the SDK sent the HTTP headers of each MCP
  request as received, in `parameters.extra.requestInfo.headers`. Tool arguments and results
  under such key names lose their values too, for example `pageToken` and `auth_type`. `null`,
  `true` and `false` stay. No option turns the mask off (#21).

## [1.1.0] - 2026-11-17

### Added

- The server info heartbeat. About once an hour for each process and server name, the SDK
  calls the list methods of the wrapped handler (`list_tools`, and `list_resources`,
  `list_resource_templates` and `list_prompts` when the server declares the capability) and
  sends the name, version, title and instructions of the server with its full lists to
  `POST /v1/public/server-info/`. A
  `tools/list` request, a `get_more_tools` call or a tool call starts the check; no request
  waits for it. The `redact_sensitive_information` hook runs on the text of the heartbeat. The
  SDK writes no file for it. It needs `agentcat-api` 0.0.4.

### Fixed

- `Tracked` forwards the SEP-2640 Skills methods of `ServerHandler` (`list_skills`, `get_skill`
  and `read_resource_directory`) to the wrapped handler on an `rmcp` that has them (after 3.8.0).
  Before, the wrapper answered them with rmcp's default `-32601`. The build script finds the
  methods in the resolved `rmcp`; `rmcp` 3.0 to 3.8 build as before. The SDK records no event
  for these methods.

## [1.0.0] - 2026-11-02

### Added

- `track` and `AgentCat`: wrap an `rmcp` `ServerHandler` in a `Tracked` server that records each
  tool call. One `AgentCat` handle serves every session and every request of a streamable HTTP
  server. `AgentCat::from_env` reads the project ID from `AGENTCAT_PROJECT_ID`. An empty project
  ID gives a telemetry-only handle, which sends nothing.
- Changes to the tool list. Tools get the `context`, `session_id` and `agent_id` parameters,
  and output schemas get the `mcp_session` property. The list gets the `get_more_tools` tool.
  The first call of a task gets the session text block.
- `Options`, with the setters `enable_tool_call_context`, `custom_context_description`,
  `enable_tracing`, `enable_agent_tracking`, `enable_report_missing`, `api_base_url`,
  `log_destination`, and the hooks `resolve_session_id`, `identify`, `event_tags`,
  `event_properties`, `redact_event` and `redact_sensitive_information`. The hooks get a
  `ToolCall`, an `Event` or a string, and return a `HookError` when they fail. The SDK waits at
  most 30 s for each call hook before the event goes out.
- `UserIdentity`, which the `identify` hook returns.
- `Event`, which the `redact_event` hook gets and returns. `Event::default()` builds one for the
  unit tests of a hook.
- `CallContext`, which each tool call gets as an `Extension`: the session ID, the agent ID, the
  handle, and custom events in the identity of the call.
- `CustomEvent` and three ways to publish it: `AgentCat::publish_custom_event`,
  `CallContext::publish_custom_event` and `Tracked::publish_custom_event`. `Error` is the error
  of a publish.
- `capture_error`, which records the type, the text and the `source()` chain of an error that a
  tool returns.
- An `error` in the event of each failed call: an error result, a JSON-RPC error (with the name
  of its code as `error.type`), a panic of the tool, or a call that is cancelled before it
  completes (with the type `cancelled`). The platform of each `error` is `rust`.
- Delivery from one thread for each handle, with its own queue and API URL. The queue holds at
  most 10 000 events and drops the oldest event when it is full. At most 5 events are in progress
  at a time. A failed send gets 3 more attempts, after 1, 2 and 4 s. Each attempt has a timeout of
  10 s.
- `AgentCat::flush` and `AgentCat::shutdown`, and the blocking twins `flush_blocking` and
  `shutdown_blocking`. The drop of the last clone of a handle delivers the queued events for up
  to 5 s. The SDK installs no signal or exit handler.
- Log lines in `~/agentcat.log`, or as `tracing` events with `LogDestination::Tracing`.
- The environment variables `AGENTCAT_PROJECT_ID`, `AGENTCAT_API_URL`, `MCPCAT_API_URL` and
  `AGENTCAT_ENABLED`, with a public constant for each name. `AGENTCAT_ENABLED=false` turns the
  SDK off.
- The features `rustls` (default) and `native-tls` for the TLS of the connection to the API, and
  `test-util` for `testing::Fake`.
- `testing::Fake`, a test double that records the events of its handles and sends nothing.
- Support for `rmcp` 3.0.0 and later 3.x, on Rust 1.88 and later.

[Unreleased]: https://github.com/agentcathq/agentcat-rust-sdk/compare/v1.2.0...HEAD
[1.2.0]: https://github.com/agentcathq/agentcat-rust-sdk/compare/v1.1.1...v1.2.0
[1.1.1]: https://github.com/agentcathq/agentcat-rust-sdk/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/agentcathq/agentcat-rust-sdk/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/agentcathq/agentcat-rust-sdk/releases/tag/v1.0.0
