use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, path::PathBuf, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CooldownMode {
    User,
    Channel,
    Guild,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CooldownDef {
    pub mode: CooldownMode,
    pub time: u64,
}

impl CooldownDef {
    pub fn duration(&self) -> Duration {
        Duration::from_secs(self.time)
    }
}

/// Optional initial acknowledgement for a command, component, or modal route.
///
/// Distime sends this callback before route state lookups and API execution. It is
/// optional because the application must choose the response visibility or whether
/// a component message should be updated. Without a defer, the route must send its
/// own initial callback within Discord's three-second deadline. Autocomplete has
/// its own choices callback and cannot use these defer modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Defer {
    Ephemeral,
    Public,
    Update,
}

/// Distime-managed behavior attached to one executable command, component, or modal route.
/// Database middleware functions remain attached through SurrealDB's DEFINE API MIDDLEWARE clause.
#[derive(Clone, Debug, Default)]
pub struct RouteMiddleware {
    pub defer: Option<Defer>,
    pub cooldown: Option<CooldownDef>,
    pub limit: Option<u64>,
    /// Expiration window for component/modal state, in seconds.
    pub ttl_secs: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct CommandRoute {
    /// Global Distime execution ID; the public command name comes from its file name.
    pub id: String,
    pub render: Option<String>,
    pub middleware: RouteMiddleware,
}

/// Routing metadata harvested from an interactive view component.
#[derive(Clone, Debug, Default)]
pub struct ComponentRoute {
    pub middleware: RouteMiddleware,
}

/// A Discord option's autocomplete handler ID. Its public key remains the
/// command/option route; this ID resolves the executable API endpoint.
#[derive(Clone, Debug)]
pub struct AutocompleteRef {
    pub id: String,
}

/// The feature source that owns a resolved route.
#[derive(Clone, Debug)]
pub struct FeatureLocation {
    pub path: PathBuf,
    pub span: (usize, usize),
}

/// Source ownership for each executable route family. Keys match the
/// corresponding route maps in Routes.
#[derive(Clone, Debug, Default)]
pub struct RouteLocations {
    pub commands: HashMap<String, FeatureLocation>,
    pub components: HashMap<String, FeatureLocation>,
    pub modals: HashMap<String, FeatureLocation>,
    pub autocomplete: HashMap<String, FeatureLocation>,
}

#[derive(Default, Clone, Debug)]
pub struct Routes {
    pub commands: HashMap<String, CommandRoute>,
    pub components: HashMap<String, ComponentRoute>,
    pub modals: HashMap<String, ComponentRoute>,
    pub autocomplete: HashMap<String, AutocompleteRef>,
    pub views: HashMap<String, TransformedView>,
    pub locations: RouteLocations,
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

/// Narrow host-owned capabilities a project job may explicitly request.
/// These are not HTTP methods or arbitrary API access.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JobCapability {
    DiscordGuildInvitesRead,
}

impl JobCapability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DiscordGuildInvitesRead => "discord.guild_invites.read",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "discord.guild_invites.read" => Some(Self::DiscordGuildInvitesRead),
            _ => None,
        }
    }
}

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
    /// Global Distime identity, independent of the human-readable file name.
    pub id: String,
    /// The Discord-ready component tree. Still has `id` and `each` markers.
    pub payload: Value,
    /// Whether this is a modal (affects rendering path).
    pub is_modal: bool,
    /// Harvested component routes: three-scalar id → ComponentRoute.
    pub component_routes: HashMap<String, ComponentRoute>,
    /// The modal's routing id (if is_modal).
    pub modal_route: Option<(String, ComponentRoute)>,
    /// Zero-row fallback text.
    pub empty: Option<String>,
    /// The view name (for error messages).
    pub name: String,
    pub required_assets: Vec<String>,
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
