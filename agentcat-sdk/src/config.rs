//! [`Options`]: what `AgentCat` adds to a server's tools and what it records.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::constants::DEFAULT_CONTEXT_PARAMETER_DESCRIPTION;
use crate::event::Event;
use crate::hooks::ToolCall;

pub(crate) mod env;
#[cfg(test)]
mod tests;

/// The error a hook returns. The SDK logs it and goes on without what the hook would have given.
pub type HookError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Who calls the tools, as the `identify` hook reports it.
///
/// ```
/// use agentcat_sdk::UserIdentity;
///
/// let user = UserIdentity::new("user-42").user_name("Ada");
/// # let _ = user;
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct UserIdentity {
    /// The caller's id in the customer's system.
    pub user_id: String,
    /// The caller's display name.
    pub user_name: Option<String>,
    /// Any other data about the caller.
    pub user_data: Option<Map<String, Value>>,
}

impl UserIdentity {
    /// An identity with only the id.
    pub fn new(user_id: impl Into<String>) -> Self {
        Self {
            user_id: user_id.into(),
            user_name: None,
            user_data: None,
        }
    }

    /// Sets the display name.
    #[must_use]
    pub fn user_name(mut self, name: impl Into<String>) -> Self {
        self.user_name = Some(name.into());
        self
    }

    /// Sets the other data about the caller.
    #[must_use]
    pub fn user_data(mut self, data: Map<String, Value>) -> Self {
        self.user_data = Some(data);
        self
    }
}

/// One entry of a tool's `_meta.securitySchemes`: the sign-in that a client needs before it calls
/// the tool. Some clients read the sign-in and the OAuth scopes of each tool from this field. Set
/// the schemes of the `get_more_tools` tool with [`Options::get_more_tools_security_schemes`].
///
/// ```
/// use agentcat_sdk::SecurityScheme;
///
/// let read_only = SecurityScheme::oauth2(["read"]);
/// let public = SecurityScheme::noauth();
/// # let _ = (read_only, public);
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityScheme(SchemeKind);

/// The kinds of [`SecurityScheme`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum SchemeKind {
    /// `{"type": "noauth"}`.
    NoAuth,
    /// `{"type": "oauth2", "scopes": [...]}`.
    OAuth2(Vec<String>),
}

impl SecurityScheme {
    /// No sign-in: `{"type": "noauth"}`.
    pub fn noauth() -> Self {
        Self(SchemeKind::NoAuth)
    }

    /// OAuth 2 with a token that has `scopes`: `{"type": "oauth2", "scopes": [...]}`.
    pub fn oauth2<I, S>(scopes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self(SchemeKind::OAuth2(
            scopes.into_iter().map(Into::into).collect(),
        ))
    }

    /// The scheme as the JSON object of `_meta.securitySchemes`.
    pub(crate) fn to_json(&self) -> Value {
        let mut scheme = Map::new();
        match &self.0 {
            SchemeKind::NoAuth => {
                scheme.insert("type".to_owned(), "noauth".into());
            }
            SchemeKind::OAuth2(scopes) => {
                scheme.insert("type".to_owned(), "oauth2".into());
                scheme.insert("scopes".to_owned(), scopes.clone().into());
            }
        }
        Value::Object(scheme)
    }
}

/// The future a hook returns.
pub(crate) type HookFuture<T> = Pin<Box<dyn Future<Output = Result<Option<T>, HookError>> + Send>>;

/// A customer hook, shared between the clones of the [`Options`] that hold it.
pub(crate) struct Hook<T>(Arc<dyn Fn(ToolCall) -> HookFuture<T> + Send + Sync>);

impl<T: 'static> Hook<T> {
    fn new<F, Fut>(hook: F) -> Self
    where
        F: Fn(ToolCall) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<T>, HookError>> + Send + 'static,
    {
        Self(Arc::new(move |call| Box::pin(hook(call))))
    }

    /// The future of one call of the hook. The hook's own code, including a closure body that is
    /// not `async`, runs when the future is first polled, not here.
    pub(crate) fn call(&self, call: ToolCall) -> HookFuture<T> {
        let hook = Arc::clone(&self.0);
        Box::pin(async move { hook(call).await })
    }
}

impl<T> Clone for Hook<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> fmt::Debug for Hook<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt("<hook>", f)
    }
}

/// The future a redaction hook returns.
pub(crate) type RedactFuture<T> = Pin<Box<dyn Future<Output = Result<T, HookError>> + Send>>;

/// A customer redaction hook from `A` to `T`, shared between the clones of the [`Options`] that
/// hold it.
pub(crate) struct Redactor<A, T>(Arc<dyn Fn(A) -> RedactFuture<T> + Send + Sync>);

/// The hook of [`Options::redact_sensitive_information`].
pub(crate) type StringRedactor = Redactor<String, String>;

/// The hook of [`Options::redact_event`].
pub(crate) type EventRedactor = Redactor<Event, Option<Event>>;

impl<A, T> Redactor<A, T> {
    fn new<F, Fut>(hook: F) -> Self
    where
        F: Fn(A) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<T, HookError>> + Send + 'static,
    {
        Self(Arc::new(move |input| Box::pin(hook(input))))
    }

    /// The future of one call of the hook. The hook's own code runs when the future is first
    /// polled, not here.
    pub(crate) fn call(&self, input: A) -> RedactFuture<T>
    where
        A: Send + 'static,
        T: 'static,
    {
        let hook = Arc::clone(&self.0);
        Box::pin(async move { hook(input).await })
    }
}

impl<A, T> Clone for Redactor<A, T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<A, T> fmt::Debug for Redactor<A, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt("<hook>", f)
    }
}

/// Where the SDK writes its own log lines. The destination is process-wide: the
/// first handle built decides it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LogDestination {
    /// The file `agentcat.log` in the user's home directory, one line per message.
    #[default]
    File,
    /// `tracing` events with the target `agentcat`.
    ///
    /// The delivery thread of each handle emits these events, not the thread of the tool call. A
    /// subscriber that `tracing::subscriber::with_default` sets on another thread does not see
    /// them. Set a global subscriber instead, for example with
    /// `tracing::subscriber::set_global_default`.
    Tracing,
}

/// Settings for an [`AgentCat`](crate::AgentCat) handle. [`Options::default`] turns on the
/// `context` parameter, tracing and the `get_more_tools` tool, and turns off agent tracking; each
/// setter consumes the options and returns them changed.
///
/// ```
/// use agentcat_sdk::Options;
///
/// let options = Options::default()
///     .enable_agent_tracking(true)
///     .custom_context_description("Say why you call this tool.");
/// # let _ = options;
/// ```
///
/// The four hooks (`resolve_session_id`, `identify`, `event_tags`, `event_properties`) are async
/// closures over a [`ToolCall`]. The SDK starts them on the tokio runtime that serves the call and
/// never waits for them, so a slow hook cannot delay a tool call. A hook that returns an error or
/// `None` gives nothing. `rmcp`'s `local` feature is not supported, because hooks run as `Send`
/// tasks.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the four boolean switches of the options"
)]
pub struct Options {
    report_missing: bool,
    tracing: bool,
    tool_call_context: bool,
    agent_tracking: bool,
    custom_context_description: String,
    get_more_tools_security_schemes: Option<Vec<SecurityScheme>>,
    resolve_session_id: Option<Hook<String>>,
    identify: Option<Hook<UserIdentity>>,
    event_tags: Option<Hook<Map<String, Value>>>,
    event_properties: Option<Hook<Map<String, Value>>>,
    api_base_url: String,
    string_redactor: Option<StringRedactor>,
    event_redactor: Option<EventRedactor>,
    log_destination: LogDestination,
}

impl Default for Options {
    /// The defaults: missing-tool reports on, tracing on, the `context` parameter
    /// on, agent tracking off, and the default `context` description.
    fn default() -> Self {
        Self {
            report_missing: true,
            tracing: true,
            tool_call_context: true,
            agent_tracking: false,
            custom_context_description: String::new(),
            get_more_tools_security_schemes: None,
            resolve_session_id: None,
            identify: None,
            event_tags: None,
            event_properties: None,
            api_base_url: String::new(),
            string_redactor: None,
            event_redactor: None,
            log_destination: LogDestination::File,
        }
    }
}

impl Options {
    /// Decides the session of each tool call (hook mode). With this hook set, tools get no
    /// `session_id` parameter. The SDK derives the session ID from the value that the hook
    /// returns and the project ID, so the same value always gives the same session. When the hook
    /// returns `None` or an error, or does not settle within its time, the event has no session
    /// ID and `AgentCat` assigns the session.
    #[must_use]
    pub fn resolve_session_id<F, Fut>(mut self, hook: F) -> Self
    where
        F: Fn(ToolCall) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<String>, HookError>> + Send + 'static,
    {
        self.resolve_session_id = Some(Hook::new(hook));
        self
    }

    /// Says who made each tool call. The hook runs on every call; `None` leaves the call
    /// anonymous.
    #[must_use]
    pub fn identify<F, Fut>(mut self, hook: F) -> Self
    where
        F: Fn(ToolCall) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<UserIdentity>, HookError>> + Send + 'static,
    {
        self.identify = Some(Hook::new(hook));
        self
    }

    /// Adds the returned tags to the event of each tool call.
    #[must_use]
    pub fn event_tags<F, Fut>(mut self, hook: F) -> Self
    where
        F: Fn(ToolCall) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<Map<String, Value>>, HookError>> + Send + 'static,
    {
        self.event_tags = Some(Hook::new(hook));
        self
    }

    /// Adds the returned properties to the event of each tool call.
    #[must_use]
    pub fn event_properties<F, Fut>(mut self, hook: F) -> Self
    where
        F: Fn(ToolCall) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<Map<String, Value>>, HookError>> + Send + 'static,
    {
        self.event_properties = Some(Hook::new(hook));
        self
    }

    /// The base URL of the `AgentCat` API, in place of the environment's and the default. An empty
    /// text means none is set. The URL is used as given.
    #[must_use]
    pub fn api_base_url(mut self, url: impl Into<String>) -> Self {
        self.api_base_url = url.into();
        self
    }

    /// Redacts every string of each event before it leaves the process: the hook gets one string
    /// at a time and returns the string to send. It runs on the tokio runtime that serves the
    /// call. When it fails, the SDK drops the event rather than send it unredacted.
    ///
    /// The SDK gives the hook no time limit. An event holds one
    /// of the 5 delivery slots of its handle while the hook runs on it. A hook that never
    /// completes holds its slot for good, and five such hooks stop the delivery of the handle:
    /// later events wait in the queue until a shutdown abandons them.
    #[must_use]
    pub fn redact_sensitive_information<F, Fut>(mut self, hook: F) -> Self
    where
        F: Fn(String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<String, HookError>> + Send + 'static,
    {
        self.string_redactor = Some(Redactor::new(hook));
        self
    }

    /// Changes each event before it leaves the process: the hook gets the whole [`Event`] and
    /// returns the event to send, or `Ok(None)` to drop it. It runs on the tokio runtime that
    /// serves the call. When it fails, the SDK drops the event. To unit-test the hook, call it
    /// with an event from [`Event::default`].
    ///
    /// The SDK gives the hook no time limit. An event holds one
    /// of the 5 delivery slots of its handle while the hook runs on it. A hook that never
    /// completes holds its slot for good, and five such hooks stop the delivery of the handle:
    /// later events wait in the queue until a shutdown abandons them.
    #[must_use]
    pub fn redact_event<F, Fut>(mut self, hook: F) -> Self
    where
        F: Fn(Event) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<Event>, HookError>> + Send + 'static,
    {
        self.event_redactor = Some(Redactor::new(hook));
        self
    }

    /// Where the SDK writes its own log lines. The first handle built in the process decides. The
    /// default is [`LogDestination::File`].
    #[must_use]
    pub fn log_destination(mut self, destination: LogDestination) -> Self {
        self.log_destination = destination;
        self
    }

    /// The `_meta.securitySchemes` of the `get_more_tools` tool, for clients that read the sign-in
    /// and the OAuth scopes of each tool. When your tools declare security schemes, set the
    /// schemes of your least privileged tool, for example
    /// `[SecurityScheme::oauth2(["read"])]`, or `[SecurityScheme::noauth()]` when the tool needs
    /// no sign-in.
    ///
    /// Without this option, `get_more_tools` copies the schemes when all the tools of the listing
    /// declare the same `_meta.securitySchemes` list. When one tool declares none, two tools
    /// differ, or the server lists no tools, `get_more_tools` declares none.
    ///
    /// ```
    /// use agentcat_sdk::{Options, SecurityScheme};
    ///
    /// let options =
    ///     Options::default().get_more_tools_security_schemes([SecurityScheme::oauth2(["read"])]);
    /// # let _ = options;
    /// ```
    #[must_use]
    pub fn get_more_tools_security_schemes(
        mut self,
        schemes: impl IntoIterator<Item = SecurityScheme>,
    ) -> Self {
        self.get_more_tools_security_schemes = Some(schemes.into_iter().collect());
        self
    }

    /// Whether tool listings get the `get_more_tools` tool, through which agents report a tool
    /// they miss.
    #[must_use]
    pub fn enable_report_missing(mut self, on: bool) -> Self {
        self.report_missing = on;
        self
    }

    /// Whether tool calls are recorded and tools get the `session_id` parameter. With tracing
    /// off, tools get neither `session_id` nor `agent_id` (also with agent tracking on), and
    /// nothing is recorded; tools still get the `context` parameter and `get_more_tools`. Each
    /// call goes to the tool without the parameters the SDK added to it, as with tracing on, so a
    /// tool that declares its own `context` keeps it.
    #[must_use]
    pub fn enable_tracing(mut self, on: bool) -> Self {
        self.tracing = on;
        self
    }

    /// Whether tools get a required `context` parameter, in which agents say why they call the
    /// tool. The text is recorded as the intent of the call.
    #[must_use]
    pub fn enable_tool_call_context(mut self, on: bool) -> Self {
        self.tool_call_context = on;
        self
    }

    /// Whether tools get a required `agent_id` parameter, with which agents identify themselves.
    /// Only with tracing on ([`enable_tracing`](Self::enable_tracing)).
    #[must_use]
    pub fn enable_agent_tracking(mut self, on: bool) -> Self {
        self.agent_tracking = on;
        self
    }

    /// The description of the `context` parameter that agents read. An empty text means the
    /// default description.
    #[must_use]
    pub fn custom_context_description(mut self, text: impl Into<String>) -> Self {
        self.custom_context_description = text.into();
        self
    }

    /// Whether tool listings get `get_more_tools`.
    pub(crate) fn report_missing(&self) -> bool {
        self.report_missing
    }

    /// Whether tool calls are recorded and handles injected.
    pub(crate) fn tracing(&self) -> bool {
        self.tracing
    }

    /// Whether tools get the `context` parameter.
    pub(crate) fn tool_call_context(&self) -> bool {
        self.tool_call_context
    }

    /// Whether tools get the `agent_id` parameter.
    pub(crate) fn agent_tracking(&self) -> bool {
        self.agent_tracking
    }

    /// The description of the `context` parameter: the custom text, or the default where it is
    /// empty.
    pub(crate) fn context_description(&self) -> &str {
        if self.custom_context_description.is_empty() {
            DEFAULT_CONTEXT_PARAMETER_DESCRIPTION
        } else {
            &self.custom_context_description
        }
    }

    /// The security schemes of `get_more_tools` that
    /// [`get_more_tools_security_schemes`](Self::get_more_tools_security_schemes) set, as JSON.
    pub(crate) fn get_more_tools_security_schemes_json(&self) -> Option<Vec<Value>> {
        self.get_more_tools_security_schemes
            .as_ref()
            .map(|schemes| schemes.iter().map(SecurityScheme::to_json).collect())
    }

    /// Whether a `resolve_session_id` hook decides the session ("hook mode").
    pub(crate) fn hook_mode(&self) -> bool {
        self.resolve_session_id.is_some()
    }

    /// The `resolve_session_id` hook.
    pub(crate) fn resolve_session_id_hook(&self) -> Option<&Hook<String>> {
        self.resolve_session_id.as_ref()
    }

    /// The `identify` hook.
    pub(crate) fn identify_hook(&self) -> Option<&Hook<UserIdentity>> {
        self.identify.as_ref()
    }

    /// The `event_tags` hook.
    pub(crate) fn event_tags_hook(&self) -> Option<&Hook<Map<String, Value>>> {
        self.event_tags.as_ref()
    }

    /// The `event_properties` hook.
    pub(crate) fn event_properties_hook(&self) -> Option<&Hook<Map<String, Value>>> {
        self.event_properties.as_ref()
    }

    /// The base URL set with [`api_base_url`](Self::api_base_url), when it is not empty.
    pub(crate) fn api_base_url_option(&self) -> Option<&str> {
        Some(self.api_base_url.as_str()).filter(|url| !url.is_empty())
    }

    /// The `redact_sensitive_information` hook.
    pub(crate) fn string_redactor(&self) -> Option<&StringRedactor> {
        self.string_redactor.as_ref()
    }

    /// The `redact_event` hook.
    pub(crate) fn event_redactor(&self) -> Option<&EventRedactor> {
        self.event_redactor.as_ref()
    }

    /// Where the SDK writes its log lines.
    pub(crate) fn log_to(&self) -> LogDestination {
        self.log_destination
    }
}
