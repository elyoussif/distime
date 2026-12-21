use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CooldownMode {
    User,
    Channel,
    Guild,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct CooldownDef {
    pub mode: CooldownMode,
    pub time: u64,
}

impl CooldownDef {
    pub fn duration(&self) -> Duration {
        Duration::from_secs(self.time)
    }
}

/// One entry of a route's steps array-of-objects: a handler invocation. `system` makes
/// it a remote call into another system's pub handler.
///
/// those re-resolve from the live registry on every call, so a
/// serving system's reload re-composes its callers.
#[derive(Clone, Debug, Deserialize)]
pub struct StepRef {
    pub name: String,
    #[serde(default)]
    pub system: Option<String>,
    #[serde(default)]
    pub params: serde_json::Map<String, Value>,
    #[serde(default)]
    pub finally: bool,
}

/// Declarative defer: `defer = "ephemeral" | "public"` on a command with the addition of
/// `"update"` for a component. Rust acks the interaction before the handler runs, so the
/// handler gets Discord's full response window instead of racing the
/// 3-second deadline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Defer {
    Ephemeral,
    Public,
    Update,
}

#[derive(Clone, Debug)]
pub struct CommandRoute {
    pub defer: Option<Defer>,
    pub steps: Vec<StepRef>,
    pub render: Option<String>,
    pub cooldown: Option<CooldownDef>,
}

#[derive(Clone, Debug)]
pub struct ComponentRoute {
    pub defer: Option<Defer>,
    pub steps: Vec<StepRef>,
    pub params: HashMap<String, ParamSchema>,
    pub cooldown: Option<CooldownDef>,
    pub owner_only: bool,
    pub limit: Option<u64>,
    pub ttl_secs: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct EventRoute {
    pub name: String,
    pub steps: Vec<StepRef>,
}

/// One jobs.json entry. `schedule = None` marks a ONE-SHOT TEMPLATE: it
/// never fires on its own; handlers register instances at runtime via
/// `RETURN { schedule: { job, at, params } }`. Recurring jobs are armed
/// at boot and re-armed on hot-reload.
#[derive(Clone, Debug)]
pub struct JobRoute {
    pub steps: Vec<StepRef>,
    /// Parsed at load time; a bad cron is a boot error with a span.
    pub schedule: Option<cron::Schedule>,
    /// The param contract. Recurring fires fill defaults; one-shot
    /// instances are validated at registration and re-bound at fire time.
    pub params: HashMap<String, ParamSchema>,
}

/// A one-shot instance request, emitted by a handler's
/// `RETURN { schedule: { job, at, params } }` and collected into the
/// PipelineOutcome for the caller to register.
#[derive(Clone, Debug)]
pub struct ScheduleRequest {
    pub job: String,
    /// RFC3339 datetime; parsed, future-checked and bound at registration.
    pub at: String,
    pub params: Value,
}

/// A declarative autocomplete: run this handler with $ctx.input on every keystroke.
#[derive(Clone, Debug)]
pub struct AutocompleteRef {
    pub handler: String,
}

#[derive(Default, Clone, Debug)]
pub struct Routes {
    pub commands: HashMap<String, CommandRoute>,
    pub components: HashMap<String, ComponentRoute>,
    pub modals: HashMap<String, ComponentRoute>,
    pub autocomplete: HashMap<String, AutocompleteRef>,
    pub events: Vec<EventRoute>,
    pub jobs: HashMap<String, JobRoute>,
    pub views: HashMap<String, TransformedView>,
}

/// A call to an endpoint, wired where a `query = {}` would be today.
#[derive(Clone, Debug)]
pub struct EndpointCall {
    /// The system that serves the endpoint.
    pub system: String,
    /// The endpoint's name in that system's public handler.
    pub name: String,
    pub params: serde_json::Map<String, Value>,
}

/// Bindings the runtime fills from the interaction context.
pub const CONTEXT_BINDINGS: &[&str] = &["user_id", "guild_id", "channel_id"];

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub path: std::path::PathBuf,
    pub size: u64,
    pub mime: String,
}

/// A fully transformed command. The `payload` is the Discord registration
/// body (types replaced, sugar removed). Routes and autocomplete refs are
/// harvested separately.
#[derive(Clone, Debug)]
pub struct TransformedCommand {
    /// The Discord registration payload.
    pub payload: Value,
    /// Routes keyed by their full path ("goals", "goals/list", "admin/close").
    pub routes: HashMap<String, CommandRoute>,
    /// Autocomplete refs keyed by "command_path/option_name".
    pub autocomplete: HashMap<String, AutocompleteRef>,
}

/// A fully transformed view. The `payload` is Discord-shaped (types are ints)
/// but still contains render-time markers (`id`, `each`) that `render_payload`
/// resolves into concrete values.
#[derive(Clone, Debug)]
pub struct TransformedView {
    /// The Discord-ready component tree. Still has `id` and `each` markers.
    pub payload: Value,
    /// Whether this is a modal (affects rendering path).
    pub is_modal: bool,
    /// Harvested component routes: three-grapheme id → ComponentRoute.
    pub component_routes: HashMap<String, ComponentRoute>,
    /// The modal's routing id (if is_modal).
    pub modal_route: Option<(String, ComponentRoute)>,
    /// Zero-row fallback text.
    pub empty: Option<String>,
    /// The view name (for error messages).
    pub name: String,
    pub required_assets: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind {
    String,
    Integer,
    Number,
    Boolean,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ParamSchema {
    #[serde(alias = "type")]
    pub kind: ParamKind,
    pub default: Option<Value>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

pub fn component_type_to_int(t: &str) -> Option<u8> {
    match t {
        "row" => Some(1),
        "button" => Some(2),
        "string_select" => Some(3),
        "text_input" => Some(4),
        "user_select" => Some(5),
        "role_select" => Some(6),
        "mentionable_select" => Some(7),
        "channel_select" => Some(8),
        "section" => Some(9),
        "text_display" => Some(10),
        "thumbnail" => Some(11),
        "media_gallery" => Some(12),
        "file" => Some(13),
        "separator" => Some(14),
        "container" => Some(17),
        _ => None,
    }
}

pub fn button_style_to_int(s: &str) -> Option<u8> {
    match s {
        "primary" => Some(1),
        "secondary" => Some(2),
        "success" => Some(3),
        "danger" => Some(4),
        "link" => Some(5),
        _ => None,
    }
}

pub fn input_style_to_int(s: &str) -> Option<u8> {
    match s {
        "short" => Some(1),
        "paragraph" => Some(2),
        _ => None,
    }
}

pub fn spacing_to_int(s: &str) -> Option<u8> {
    match s {
        "small" => Some(1),
        "large" => Some(2),
        _ => None,
    }
}

pub fn accent_color_to_int(s: &str) -> Option<u32> {
    // Discord accent_color is a solid RGB24 value. Use the shared palette
    // registry so manifests and terminal themes understand the same tokens.
    colors::resolve(s, colors::Scheme::Light).map(colors::Rgb::to_u24)
}
pub fn option_type_to_int(t: &str) -> Option<u8> {
    match t {
        "subcommand" => Some(1),
        "subcommand_group" => Some(2),
        "string" => Some(3),
        "integer" => Some(4),
        "boolean" => Some(5),
        "user" => Some(6),
        "channel" => Some(7),
        "role" => Some(8),
        "mentionable" => Some(9),
        "number" => Some(10),
        "attachment" => Some(11),
        _ => None,
    }
}
