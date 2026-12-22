use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Key {
    pub name: &'static str,
    pub kind: &'static str,
    pub summary: &'static str,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Primitive {
    pub topic: &'static str,
    pub title: &'static str,
    pub blurb: &'static str,
    /// The user-facing purpose of this construct.
    pub purpose: &'static str,
    /// What Distime does with it during loading or execution.
    pub behavior: &'static str,
    /// Constraints and easy-to-miss operational details.
    pub constraints: &'static str,
    pub example_language: &'static str,
    pub example: &'static str,
    pub related: &'static [&'static str],
    pub keys: &'static [Key],
}

pub const PRIMITIVES: &[Primitive] = &[
    Primitive {
        topic: "command",
        title: "commands/<name>.json — a slash command",
        blurb: "The file IS the Discord registration payload plus distime sugar. Sugar is harvested and removed; unknown-to-distime keys pass through raw, so nsfw / default_member_permissions already work with Discord's own values.",
        purpose: "Declare one Discord chat-input slash command. The filename supplies the command name, while the JSON body supplies its Discord description, options, and Distime execution behavior.",
        behavior: "At project load, Distime transforms the declaration into a Discord registration payload and a route table. When the interaction arrives, the selected route runs its steps in order; a configured view can render the final data thread.",
        constraints: "A command file is not a generic event listener. Subcommand trees cannot mix plain parameters with subcommands at the same level, and execution settings belong on the subcommand that actually runs. Guild-scoped commands are registered for the one selected guild.",
        example_language: "json",
        example: r##"{
  "description": "Open a support ticket",
  "options": [],
  "steps": [{ "name": "create_ticket" }],
  "defer": "ephemeral"
}"##,
        related: &["option", "step", "view", "ctx command", "returns"],
        keys: &[
            Key {
                name: "description",
                kind: "string",
                summary: "1–100 chars, shown in Discord's picker",
            },
            Key {
                name: "options",
                kind: "array",
                summary: "parameters, or a subcommand/group tree",
            },
            Key {
                name: "steps",
                kind: "sugar",
                summary: "handlers to run; forbidden on a subcommand root",
            },
            Key {
                name: "render",
                kind: "sugar",
                summary: "view name; the final thread becomes view rows",
            },
            Key {
                name: "defer",
                kind: "sugar",
                summary: "ack before handlers run: ephemeral | public",
            },
            Key {
                name: "cooldown",
                kind: "sugar",
                summary: "{ mode, time } per user / channel / guild",
            },
            Key {
                name: "default_member_permissions",
                kind: "passthrough",
                summary: "Discord permission bitfield; supported but discouraged — prefer integrations",
            },
            Key {
                name: "nsfw",
                kind: "passthrough",
                summary: "Discord age-restricted flag",
            },
        ],
    },
    Primitive {
        topic: "option",
        title: "a command option (inside \"options\")",
        blurb: "Type strings are replaced by Discord integers at load time. Subcommands and groups carry the same sugar as the root (steps/render/defer/cooldown).",
        purpose: "Describe an input accepted by a slash command, including primitive values and Discord-resolved entities such as users, roles, and channels.",
        behavior: "Distime converts readable type names to Discord's numeric option types. At invocation time, values are exposed under $ctx.options; resolved entity payloads are exposed separately under $ctx.resolved.",
        constraints: "Names and descriptions must satisfy Discord's limits. Required options are sorted before optional ones. Autocomplete is supported for string, integer, and number options; a subcommand tree cannot be mixed with normal options at the same level.",
        example_language: "json",
        example: r##"{
  "name": "member",
  "description": "The member to inspect",
  "type": "user",
  "required": true
}"##,
        related: &["command", "ctx command", "step"],
        keys: &[
            Key {
                name: "name",
                kind: "string",
                summary: "1–32 lowercase letters, numbers, _ or -",
            },
            Key {
                name: "type",
                kind: "string",
                summary: "string integer boolean user channel role mentionable number attachment | subcommand | subcommand_group",
            },
            Key {
                name: "description",
                kind: "string",
                summary: "1–100 chars",
            },
            Key {
                name: "required",
                kind: "bool",
                summary: "distime sorts required options first",
            },
            Key {
                name: "autocomplete",
                kind: "sugar",
                summary: "function name; string/integer/number only; becomes true in the payload",
            },
            Key {
                name: "steps",
                kind: "sugar",
                summary: "subcommand only: handlers to run",
            },
            Key {
                name: "render",
                kind: "sugar",
                summary: "subcommand only: view name",
            },
            Key {
                name: "defer",
                kind: "sugar",
                summary: "subcommand/group: inherits down the tree",
            },
            Key {
                name: "cooldown",
                kind: "sugar",
                summary: "subcommand only",
            },
        ],
    },
    Primitive {
        topic: "view",
        title: "views/<name>.json — a Components v2 message or modal",
        blurb: "The file IS the Discord payload. Distime replaces type/style/spacing/accent_color strings with integers, harvests routing sugar, and validates asset references at load time. accent_color accepts the shared 31-family Radix palette registry or a solid #RRGGBB value.",
        purpose: "Describe a Discord Components v2 message or modal. Views keep the component tree separate from the functions that produce the data shown inside it.",
        behavior: "Distime transforms readable component names, styles, spacing, and color tokens into Discord payload values. It resolves whitelisted assets and interpolation markers at render time, and extracts interactive routes into the runtime registry.",
        constraints: "A repeated component must be a direct child of the root components array. `each: true` repeats over rows returned by the pipeline; nested repetition is not supported by the current renderer. Asset names resolve only inside the application's root-level assets directory.",
        example_language: "json",
        example: r##"{
  "type": "container",
  "accent_color": "violet.9",
  "components": [
    { "type": "text_display", "content": "Ticket created." }
  ]
}"##,
        related: &["component", "render", "message", "param"],
        keys: &[
            Key {
                name: "type",
                kind: "string",
                summary: "container section row button text_display separator thumbnail string_select user_select role_select mentionable_select channel_select file media_gallery | modal",
            },
            Key {
                name: "components",
                kind: "array",
                summary: "children; rows hold buttons/selects only",
            },
            Key {
                name: "empty",
                kind: "string",
                summary: "fallback text when a render produces zero rows",
            },
            Key {
                name: "id",
                kind: "sugar",
                summary: "modal views only: exactly 3 grapheme clusters; emoji sequences count as one",
            },
            Key {
                name: "title",
                kind: "string",
                summary: "modal views only",
            },
            Key {
                name: "each",
                kind: "marker",
                summary: "duplicate this component once per returned row",
            },
            Key {
                name: "asset",
                kind: "sugar",
                summary: "file/thumbnail/gallery-item: whitelisted asset name → attachment:// URL",
            },
            Key {
                name: "accent_color",
                kind: "string",
                summary: "Radix token (e.g. violet, violet.9, violet.dark.11, violet.light.11) or #RRGGBB; bare family resolves to step 9",
            },
        ],
    },
    Primitive {
        topic: "component",
        title: "an interactive component (inside a view)",
        blurb: "Interactive = button or any select. Its id becomes custom_id = \"id:token\" at render time; the token points at server-side state, so params survive reloads and restarts.",
        purpose: "Attach executable behavior and server-side state to a button or select menu inside a view.",
        behavior: "At render time, Distime converts the three-grapheme route ID into a custom_id containing a generated token. The token points to stored parameters and policy state, allowing the click to be routed after reloads and restarts.",
        constraints: "IDs are unique across the application and cannot contain the reserved colon. `owner_only`, `limit`, and `ttl` are enforced from stored component state. Old messages can outlive the route that created them, so handlers should account for expired controls.",
        example_language: "json",
        example: r##"{
  "type": "button",
  "style": "primary",
  "label": "Close ticket",
  "id": "🎟️💰✨",
  "steps": [{ "name": "close_ticket" }],
  "owner_only": true
}"##,
        related: &["view", "param", "cooldown", "ctx component"],
        keys: &[
            Key {
                name: "id",
                kind: "sugar",
                summary: "exactly 3 grapheme clusters, no ':'; emoji sequences count as one; unique across the application",
            },
            Key {
                name: "steps",
                kind: "sugar",
                summary: "handlers to run on click/submit",
            },
            Key {
                name: "params",
                kind: "sugar",
                summary: "schema bound per row at render, re-validated at click",
            },
            Key {
                name: "defer",
                kind: "sugar",
                summary: "ephemeral | public | update (components only)",
            },
            Key {
                name: "cooldown",
                kind: "sugar",
                summary: "{ mode, time }",
            },
            Key {
                name: "owner_only",
                kind: "sugar",
                summary: "only the invoking user can use it",
            },
            Key {
                name: "limit",
                kind: "sugar",
                summary: "max total uses; enforced atomically at click time",
            },
            Key {
                name: "ttl",
                kind: "sugar",
                summary: "seconds until the state expires (default 30 days)",
            },
        ],
    },
    Primitive {
        topic: "render",
        title: "{ render: \"view\" } — one response control, every kind",
        blurb: "Halts the pipeline and renders a view. Message views reply to an interaction, or post to `channel` from an event/job. Modal views open a form. A component with defer:update edits the message it came from.",
        purpose: "Return a rendering control from a function when the response should be generated from a named view rather than a hand-written message payload.",
        behavior: "A render control halts the normal pipeline. The remaining data thread becomes the view's rows unless an explicit rows value is supplied. Message views answer interactions, or post to a channel from event/job routes; modal views open forms.",
        constraints: "A modal is an interaction response and cannot be posted as an outbound channel message. Events and jobs have no interaction to answer; message views from those routes need a destination channel.",
        example_language: "surql",
        example: r##"RETURN {
  render: "ticket-list",
  rows: $ctx.data
};"##,
        related: &["view", "message", "returns", "ctx command", "ctx event"],
        keys: &[
            Key {
                name: "render",
                kind: "string",
                summary: "the view name; required",
            },
            Key {
                name: "rows",
                kind: "array|object",
                summary: "view rows; defaults to the pipeline thread",
            },
            Key {
                name: "params",
                kind: "object",
                summary: "modal state params, bound against the view's schema",
            },
            Key {
                name: "channel",
                kind: "string",
                summary: "event/job only: where to post",
            },
            Key {
                name: "ephemeral",
                kind: "bool",
                summary: "message sugar, carried onto the rendered payload",
            },
        ],
    },
    Primitive {
        topic: "event",
        title: "api/events/<name>.surql — Gateway event routes",
        blurb: "An API definition under api/events/ handles one Discord Gateway event. The route name determines which event is subscribed to; COMMENT holds event-specific options such as ignore_bots and channel filters.",
        purpose: "Define the application handler for a Discord Gateway event using the same API system as commands and scheduled jobs.",
        behavior: "Distime discovers event APIs under api/events/, derives Gateway intents from their /events/<name> paths, and passes event data to the handler as $ctx.payload. Event options are declared in the API COMMENT JSON object.",
        constraints: "An event is not an interaction: it cannot reply or open a modal. Outbound messages need a channel ID. Payload fields vary by event and may omit user, guild, or channel IDs. Privileged intents must also be enabled in the Discord Developer Portal.",
        example_language: "surql",
        example: r##"DEFINE API OVERWRITE "/events/message_create"
    FOR post
    MIDDLEWARE fn::distime::audit()
    PERMISSIONS NONE
    THEN {
        fn::distime::none()
    }
    COMMENT '{"ignore_bots": true}';"##,
        related: &["step", "message", "ctx event", "returns"],
        keys: &[
            Key {
                name: "route",
                kind: "string",
                summary: "the event name after /events/, e.g. message_create",
            },
            Key {
                name: "COMMENT",
                kind: "JSON object",
                summary: "ignore_bots and optional channel filters",
            },
        ],
    },
    Primitive {
        topic: "job",
        title: "api/jobs/<name>.surql — recurring and one-shot work",
        blurb: "A job API with cron metadata is armed at boot and re-armed on reload. Without cron, the API is a one-shot template that fires only when a handler registers an instance.",
        purpose: "Define scheduled work in the same root-level API directory as commands and events.",
        behavior: "Recurring jobs are armed at startup and resynchronized on reload. One-shot instances are persisted in the application's database, then dispatched through the same API handler when due.",
        constraints: "Cron expressions have five fields and use UTC. Every recurring parameter needs a default. One-shot execution is at-least-once across crashes, so functions that make external changes should be idempotent.",
        example_language: "surql",
        example: r##"DEFINE API OVERWRITE "/jobs/daily-report"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::none()
    }
    COMMENT '{"cron": "0 9 * * *"}';

DEFINE API OVERWRITE "/jobs/reminder"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::none()
    }
    COMMENT '{"params": {"member_id": {"type": "string"}}}';"##,
        related: &["param", "step", "migration", "ctx job", "returns"],
        keys: &[
            Key {
                name: "cron",
                kind: "string",
                summary: "5-field cron (minute granularity); validated at load time",
            },
            Key {
                name: "params",
                kind: "object",
                summary: "recurring jobs: every param needs a default; one-shot templates: the instance contract",
            },
        ],
    },
    Primitive {
        topic: "function",
        title: "DEFINE FUNCTION — behavior lives in migrations",
        blurb: "The application's behavior is stored in functions defined in migrations/*.surql. Two roles: fn::name($ctx: object) is a pipeline step; fn::pub::name(...) is a typed published function callable by handlers in the application. A function body runs as ONE transaction — it commits on completion and rolls back on any failure, including THROW.",
        purpose: "Implement the behavior behind commands, views, events, and jobs in SurrealQL. Local functions are pipeline steps; published functions form typed interfaces within the application.",
        behavior: "A local fn::<name> receives one $ctx object. A published fn::pub::<name> receives its declared typed arguments. Each function body runs in its own database transaction: normal return commits, while THROW rolls that function's work back.",
        constraints: "Local step functions must use exactly one $ctx: object argument. A published function cannot be used as a local step. The application has one database; use published functions when a handler needs a typed function boundary.",
        example_language: "surql",
        example: r##"DEFINE FUNCTION OVERWRITE fn::create_ticket($ctx: object) {
  RETURN {
    reply: {
      content: "Ticket created.",
      ephemeral: true
    }
  };
};"##,
        related: &["step", "migration", "returns", "ctx command"],
        keys: &[
            Key {
                name: "fn::<name>",
                kind: "step",
                summary: "private; exactly one argument ($ctx: object); target of a local step",
            },
            Key {
                name: "fn::pub::<name>",
                kind: "endpoint",
                summary: "published; typed arguments; invoked explicitly by local handlers; cannot be a local step",
            },
            Key {
                name: "OVERWRITE",
                kind: "clause",
                summary: "required in R__ files — a plain re-DEFINE errors, IF NOT EXISTS silently keeps the old body",
            },
            Key {
                name: "-> <type>",
                kind: "clause",
                summary: "optional return type; the engine coerces and reports a mismatch",
            },
            Key {
                name: "COMMENT",
                kind: "clause",
                summary: "documentation the editor shows on hover",
            },
            Key {
                name: "option<T>",
                kind: "arg type",
                summary: "trailing arguments may be omitted; distime binds NONE when nothing supplies them",
            },
        ],
    },
    Primitive {
        topic: "migration",
        title: "migrations/*.surql — schema and behavior, ordered",
        blurb: "Versioned files apply once, in filename order; editing one after it ran is an error. R__ files are REPEATABLE: they re-run whenever their text changes, after every versioned file. Both are recorded with their SQL text in the migrations table.",
        purpose: "Version and apply the application's database schema and SurrealQL function definitions as part of the project lifecycle.",
        behavior: "Versioned migration files run once in filename order. Repeatable R__ files run after versioned migrations whenever their SQL text changes. Distime records the applied SQL so it can detect edited versioned files and changed repeatable files.",
        constraints: "Do not edit a versioned migration after it has been applied. Use DEFINE FUNCTION OVERWRITE in repeatable function files. Removing a function from a repeatable file does not delete the stored database function; remove it explicitly in a new versioned migration.",
        example_language: "surql",
        example: r##"-- 001_create_tickets.surql
DEFINE TABLE tickets SCHEMAFULL;
DEFINE FIELD title ON tickets TYPE string;

-- R__functions.surql
DEFINE FUNCTION OVERWRITE fn::ticket_count($ctx: object) {
  RETURN (SELECT count() FROM tickets GROUP ALL)[0].count;
};"##,
        related: &["function", "job", "step"],
        keys: &[
            Key {
                name: "NNN-name.surql",
                kind: "versioned",
                summary: "applied once; immutable after it runs; add a new file to change it",
            },
            Key {
                name: "R__name.surql",
                kind: "repeatable",
                summary: "re-runs on any text change; use DEFINE FUNCTION OVERWRITE inside",
            },
            Key {
                name: "BEGIN TRANSACTION",
                kind: "control",
                summary: "a file that manages its own transaction is run as written, unwrapped",
            },
        ],
    },
    Primitive {
        topic: "step",
        title: "a steps[] entry — one handler invocation",
        blurb: "Steps run in declaration order; the last normal step's return is the response candidate. A step marked finally runs after the normal flow ends — on success, on done, and on error — with $ctx.error set. Its return never becomes the response.",
        purpose: "Reference one function invocation in an ordered route pipeline. Each step transforms or controls the data thread passed to the next step.",
        behavior: "Distime executes normal steps in declaration order. Ordinary returns update $ctx.data and append to $ctx.results; control returns can reply, render, stop, skip, or report an error. Steps marked finally run after normal execution ends.",
        constraints: "Local steps resolve to fn::<name> in the application database. Published functions use fn::pub::<name> and are called within the same application. A finally step's return never replaces the response candidate; its failures are logged without changing the decided outcome.",
        example_language: "json",
        example: r##"{
  "steps": [
    { "name": "load_ticket" },
    { "name": "format_ticket", "params": { "private": false } },
    { "name": "write_audit", "finally": true }
  ]
}"##,
        related: &["function", "param", "returns", "ctx command"],
        keys: &[
            Key {
                name: "name",
                kind: "string",
                summary: "function name: lowercase letters, numbers, '_' — no hyphens",
            },
            Key {
                name: "params",
                kind: "sugar",
                summary: "static values pinned here; merged over route params, never replacing them",
            },
            Key {
                name: "finally",
                kind: "bool",
                summary: "run after the normal flow, even on error; never sets the response",
            },
        ],
    },
    Primitive {
        topic: "param",
        title: "a params schema entry",
        blurb: "Used by components and jobs. Endpoint parameter types come from the function signature instead, and are validated by the engine.",
        purpose: "Describe a validated value stored with an interactive component or a scheduled job instance.",
        behavior: "Distime binds declared parameters when rendering a component or registering a job, then validates them again when the stored component or scheduled job is used. A default fills a missing value.",
        constraints: "Endpoint argument types come from the published SurrealQL function signature instead of this schema. Every recurring job parameter requires a default because there is no caller to provide values at fire time.",
        example_language: "json",
        example: r##"{
  "type": "integer",
  "default": 1,
  "min": 1,
  "max": 10
}"##,
        related: &["component", "job", "step"],
        keys: &[
            Key {
                name: "type",
                kind: "string",
                summary: "string | integer/int | number/float | boolean/bool",
            },
            Key {
                name: "default",
                kind: "any",
                summary: "fills when absent; required for recurring job params",
            },
            Key {
                name: "min",
                kind: "number",
                summary: "inclusive lower bound",
            },
            Key {
                name: "max",
                kind: "number",
                summary: "inclusive upper bound",
            },
        ],
    },
    Primitive {
        topic: "cooldown",
        title: "a cooldown definition",
        blurb: "In-memory per worker; survives hot-reload, not restart. Expired entries are evicted opportunistically on each check.",
        purpose: "Limit how frequently the same user, channel, or guild can invoke a command or interactive component.",
        behavior: "The runtime checks the cooldown key before executing the route. Cooldown state is in memory and is shared by the running system workers; it survives hot reload but is cleared when the process restarts.",
        constraints: "The duration is measured in seconds and must be positive. Because state is in memory, cooldowns are not a durable rate limit and are not shared between separate Distime processes.",
        example_language: "json",
        example: r##"{
  "mode": "user",
  "time": 10
}"##,
        related: &["command", "component", "step"],
        keys: &[
            Key {
                name: "mode",
                kind: "string",
                summary: "user | channel | guild",
            },
            Key {
                name: "time",
                kind: "int",
                summary: "seconds, must be positive",
            },
        ],
    },
    Primitive {
        topic: "message",
        title: "a message object (reply / outbound / render result)",
        blurb: "A string is shorthand for { content }. flags are folded from the sugar keys into Discord's bitfield.",
        purpose: "Describe a Discord message sent as an interaction reply, an outbound event/job message, or part of a rendered view response.",
        behavior: "Distime normalizes message sugar such as ephemeral and components_v2 into Discord flags. Attachment names are resolved against the application's asset whitelist, and outbound event/job messages use channel to select their destination.",
        constraints: "A reply control requires an interaction. Events and jobs must return an outbound message with a channel, or render a message view with a channel. An asset name is not an arbitrary filesystem path.",
        example_language: "surql",
        example: r##"RETURN {
  reply: {
    content: "Hello from Distime!",
    ephemeral: true,
    attachments: ["guide.png"]
  }
};"##,
        related: &["view", "render", "event", "job", "returns"],
        keys: &[
            Key {
                name: "content",
                kind: "string",
                summary: "plain text",
            },
            Key {
                name: "ephemeral",
                kind: "bool",
                summary: "sugar for flags bit 6",
            },
            Key {
                name: "components_v2",
                kind: "bool",
                summary: "sugar for flags bit 15",
            },
            Key {
                name: "flags",
                kind: "int|array",
                summary: "raw bits, or names to fold",
            },
            Key {
                name: "attachments",
                kind: "sugar",
                summary: "asset names; resolved against the load-time whitelist",
            },
            Key {
                name: "channel",
                kind: "string",
                summary: "outbound only (events/jobs): destination channel id",
            },
        ],
    },
];

#[derive(Clone, Copy, Debug, Serialize)]
pub struct CtxField {
    pub name: &'static str,
    pub kind: &'static str,
    pub note: &'static str,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct CtxShape {
    pub kind: &'static str,
    pub blurb: &'static str,
    pub fields: &'static [CtxField],
}

/// Every step, in every kind, also sees these four.
pub const STEP_FIELDS: &[CtxField] = &[
    CtxField {
        name: "step",
        kind: "string",
        note: "the running step's handler name",
    },
    CtxField {
        name: "data",
        kind: "any",
        note: "the previous stage's return (the thread)",
    },
    CtxField {
        name: "results",
        kind: "array",
        note: "every stage return so far, in order",
    },
    CtxField {
        name: "params",
        kind: "object",
        note: "only when THIS step pins static params",
    },
    CtxField {
        name: "error",
        kind: "string?",
        note: "finally steps only: the message when the flow errored or a step failed",
    },
];

pub const CTX: &[CtxShape] = &[
    CtxShape {
        kind: "command",
        blurb: "slash command invocation",
        fields: &[
            CtxField {
                name: "kind",
                kind: "string",
                note: "\"command\"",
            },
            CtxField {
                name: "user_id",
                kind: "string?",
                note: "member in guild, bare user in DM-shaped payloads",
            },
            CtxField {
                name: "guild_id",
                kind: "string?",
                note: "the home guild",
            },
            CtxField {
                name: "channel_id",
                kind: "string?",
                note: "where it was invoked",
            },
            CtxField {
                name: "options",
                kind: "object",
                note: "resolved option name → value",
            },
            CtxField {
                name: "resolved",
                kind: "object",
                note: "Discord's resolved users/roles/channels/attachments behind id-valued options",
            },
        ],
    },
    CtxShape {
        kind: "component",
        blurb: "button or select click",
        fields: &[
            CtxField {
                name: "kind",
                kind: "string",
                note: "\"component\"",
            },
            CtxField {
                name: "user_id",
                kind: "string?",
                note: "who clicked",
            },
            CtxField {
                name: "guild_id",
                kind: "string?",
                note: "",
            },
            CtxField {
                name: "channel_id",
                kind: "string?",
                note: "",
            },
            CtxField {
                name: "params",
                kind: "object",
                note: "bound from the clicked component's server-side state",
            },
            CtxField {
                name: "resolved",
                kind: "object",
                note: "",
            },
            CtxField {
                name: "values",
                kind: "array",
                note: "selected values for select menus; empty for buttons",
            },
        ],
    },
    CtxShape {
        kind: "modal",
        blurb: "modal submit",
        fields: &[
            CtxField {
                name: "kind",
                kind: "string",
                note: "\"modal\"",
            },
            CtxField {
                name: "user_id",
                kind: "string?",
                note: "",
            },
            CtxField {
                name: "guild_id",
                kind: "string?",
                note: "",
            },
            CtxField {
                name: "channel_id",
                kind: "string?",
                note: "",
            },
            CtxField {
                name: "params",
                kind: "object",
                note: "bound from the modal's stored state",
            },
            CtxField {
                name: "fields",
                kind: "object",
                note: "text_input custom_id → submitted value",
            },
            CtxField {
                name: "resolved",
                kind: "object",
                note: "",
            },
        ],
    },
    CtxShape {
        kind: "autocomplete",
        blurb: "keystroke in an autocompleted option",
        fields: &[
            CtxField {
                name: "kind",
                kind: "string",
                note: "\"autocomplete\"",
            },
            CtxField {
                name: "input",
                kind: "string",
                note: "what the user typed so far",
            },
            CtxField {
                name: "user_id",
                kind: "string?",
                note: "",
            },
            CtxField {
                name: "guild_id",
                kind: "string?",
                note: "",
            },
            CtxField {
                name: "channel_id",
                kind: "string?",
                note: "",
            },
        ],
    },
    CtxShape {
        kind: "event",
        blurb: "gateway event; there is NO interaction to answer",
        fields: &[
            CtxField {
                name: "kind",
                kind: "string",
                note: "\"event\"",
            },
            CtxField {
                name: "event",
                kind: "string",
                note: "the gateway event name",
            },
            CtxField {
                name: "payload",
                kind: "object",
                note: "the raw event payload",
            },
            CtxField {
                name: "user_id",
                kind: "string?",
                note: "when the payload carries an author",
            },
            CtxField {
                name: "guild_id",
                kind: "string?",
                note: "",
            },
            CtxField {
                name: "channel_id",
                kind: "string?",
                note: "",
            },
        ],
    },
    CtxShape {
        kind: "job",
        blurb: "recurring fire or registered one-shot instance",
        fields: &[
            CtxField {
                name: "kind",
                kind: "string",
                note: "\"job\"",
            },
            CtxField {
                name: "job",
                kind: "string",
                note: "the name after /jobs/ in the API route",
            },
            CtxField {
                name: "params",
                kind: "object",
                note: "instance params, re-bound against the live template schema",
            },
            CtxField {
                name: "fired_at",
                kind: "string",
                note: "RFC3339 timestamp",
            },
        ],
    },
    CtxShape {
        kind: "endpoint",
        blurb: "a pub function receives TYPED ARGUMENTS, not $ctx. These names are bound from the caller and matched against the signature; anything else must be pinned or supplied as a caller option.",
        fields: &[
            CtxField {
                name: "user_id",
                kind: "string?",
                note: "the invoking user — always wins over a caller option of the same name",
            },
            CtxField {
                name: "guild_id",
                kind: "string?",
                note: "the home guild, when the caller had one",
            },
            CtxField {
                name: "channel_id",
                kind: "string?",
                note: "where the caller was invoked",
            },
            CtxField {
                name: "data",
                kind: "any",
                note: "the caller's pipeline thread at this step",
            },
            CtxField {
                name: "caller",
                kind: "string",
                note: "the calling application name ('app')",
            },
        ],
    },
];

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ReturnKey {
    pub name: &'static str,
    pub effect: &'static str,
}

/// Checked in this order; the first match wins. `schedule` is extracted
/// BEFORE control evaluation, so it composes with any of them.
pub const RETURNS: &[ReturnKey] = &[
    ReturnKey {
        name: "schedule",
        effect: "side-channel: register a one-shot job instance; stripped, then the rest is evaluated normally",
    },
    ReturnKey {
        name: "reply",
        effect: "answer the interaction now and halt (ignored with a warning in events/jobs)",
    },
    ReturnKey {
        name: "error",
        effect: "halt; the caller reports it (ephemeral reply, or log-only for events/jobs)",
    },
    ReturnKey {
        name: "done",
        effect: "halt; the response candidate becomes empty",
    },
    ReturnKey {
        name: "skip",
        effect: "continue; keeps the previous candidate and thread",
    },
    ReturnKey {
        name: "render",
        effect: "halt; render a view as the response — a message view replies (or posts, with `channel`), a modal view opens the form",
    },
    ReturnKey {
        name: "attachments",
        effect: "uploads whitelisted assets",
    },
    ReturnKey {
        name: "(anything else)",
        effect: "becomes $ctx.data and the response candidate; NONE clears the candidate",
    },
];

pub const RETURNS_NOTE: &str = "A function body is one transaction: returning normally commits the work it did, THROW rolls all of it back. Use RETURN { error } for a user-facing halt that keeps its writes, THROW for 'undo everything and report'. a render route turns the final thread into view rows.";
pub fn primitive(topic: &str) -> Option<&'static Primitive> {
    PRIMITIVES.iter().find(|p| p.topic == topic)
}

pub fn topics() -> impl Iterator<Item = &'static str> {
    PRIMITIVES.iter().map(|p| p.topic)
}

pub fn key_names(topic: &str) -> Vec<&'static str> {
    primitive(topic)
        .map(|p| p.keys.iter().map(|k| k.name).collect())
        .unwrap_or_default()
}

pub fn ctx(kind: &str) -> Option<&'static CtxShape> {
    CTX.iter().find(|c| c.kind == kind)
}

pub fn ctx_kinds() -> impl Iterator<Item = &'static str> {
    CTX.iter().map(|c| c.kind)
}
