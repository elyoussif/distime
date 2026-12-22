//! The command surface, as data. `distime` and `distime explain` read this
//! table, and `distime search cli` greps it — help cannot drift from what
//! exists, because it is generated from the same list.

use crate::components::ui;
use anstyle::Style;
use diagnostics::{Error, Result};

pub struct Cmd {
    pub name: &'static str,
    pub args: &'static str,
    pub group: &'static str,
    pub summary: &'static str,
    pub detail: &'static str,
    pub examples: &'static [&'static str],
    pub related: &'static [&'static str],
}

pub const COMMANDS: &[Cmd] = &[
    Cmd {
        name: "status",
        args: "[--json] [--watch]",
        group: "operate",
        summary: "inspect the live runtime and bounded worker queues",
        detail: r##"Reads the latest runtime snapshot through the private local management socket. It reports the process phase, Gateway state, loaded systems, Gateway event drops, per-system queue depth and capacity, configured worker slots, dropped work, scheduler heartbeat freshness, and recurring and one-shot counts. It does not open the database or infer Discord state from a local process marker.

The runtime acquires an OS-level project lock before opening the database and holds it for its lifetime. Database maintenance commands acquire the same lock for their complete operation. The lock coordinates Distime processes on filesystems that support advisory locking; it does not coordinate with external programs that ignore it.

Use `--json` for a machine-readable snapshot. Use `--watch` to refresh every two seconds until Ctrl-C. Combining `--json --watch` emits newline-delimited JSON, with one compact snapshot per line. A snapshot older than fifteen seconds is reported as stale and degrades health; a fresh process snapshot alone is not enough to call the bot healthy: the Gateway must be ready, and the snapshot must not show dropped work or a stale scheduler."##,
        examples: &[
            "distime status",
            "distime status --json",
            "distime status --watch",
            "distime status --watch --json",
        ],
        related: &["run", "doctor", "jobs list", "db status"],
    },
    Cmd {
        name: "jobs",
        args: "[list] [--json]",
        group: "operate",
        summary: "list jobs registered with the live scheduler",
        detail: r##"Reads the scheduler's in-memory registrations from the runtime management snapshot. Each row identifies the owning system, job name, whether it is recurring or one-shot, and the number of seconds until it is due. The management snapshot includes at most 500 sorted job summaries and reports the total count plus a truncation flag, keeping status responses bounded even when many one-shot jobs are registered.

The command requires a live management snapshot. It does not open the database, execute jobs, expose one-shot parameters, or show completed-job history. A stale snapshot is labelled as such because the list may reflect the last published scheduler state rather than the current one."##,
        examples: &["distime jobs list", "distime jobs list --json"],
        related: &["run", "status", "db status"],
    },
    Cmd {
        name: "tail",
        args: "[-n|--lines N] [--no-follow]",
        group: "operate",
        summary: "inspect and follow the live runtime log buffer",
        detail: r##"Reads the latest formatted log entries from the running process. By default, it prints the last fifty retained lines and follows new entries until Ctrl-C. Use `--lines N` to choose the initial history size (the buffer retains at most 500 lines), or `--no-follow` to print the initial history and exit.

The runtime keeps a bounded in-memory history (at most 500 entries and 128 KiB) and a bounded live stream. Logs are not persisted and are lost when the runtime exits. If a client cannot keep up with the stream, Distime replays entries still in the ring and explicitly reports any gap it cannot recover. The command does not read log files or open the database."##,
        examples: &["distime tail", "distime tail --lines 100", "distime tail --no-follow"],
        related: &["run", "status", "jobs list"],
    },
    Cmd {
        name: "db",
        args: "[migrate|status|migrations|schema|backup|restore]",
        group: "operate",
        summary: "inspect, migrate, back up, and restore local system databases",
        detail: r##"Inspects the configured SurrealKV store and every database in Distime's namespace. `distime db status` summarizes scopes, tables, and migration health; `distime db migrations [system]` compares migration files with the database ledger; `distime db schema <system>` shows tables, fields, and indexes.

`distime db migrate [system]` prints a plan by default. It compares local migration files with each system's migration ledger, flags edited versioned migrations, and does not modify the database. To apply the plan without starting the Discord Gateway, stop the bot and explicitly run `distime db migrate --apply --yes` (or add a system name to limit the operation). Applied versioned files are immutable; repeatable files beginning with `R__` are re-applied when their contents change. Make a backup before applying changes to data you care about.

`distime db backup <directory>` exports every namespace database into a portable SurrealQL backup with a manifest, including scopes whose source system directory has been removed. `distime db restore <backup> --into <new-directory>` restores into a destination that does not already exist and refuses to overwrite the currently configured store. Inspect the result before switching the project with `distime set database <path>`.

Stop the bot before `db status`, `migrations`, `schema`, `migrate`, or `backup`, which open the configured embedded store; these commands hold an exclusive project lock and refuse to proceed while `distime run` owns it. The lock is advisory at the operating-system level, so external programs that ignore `.distime/runtime.lock` can still access the store; stop the bot first. `restore` only creates a separate destination, so it does not read or replace the active store; do not switch to that destination until the bot is stopped. Backups use SurrealDB's portable export format, not raw engine-file copies."##,
        examples: &[
            "distime db",
            "distime db status",
            "distime db migrations economy",
            "distime db migrate",
            "distime db migrate economy --apply --yes",
            "distime db schema economy",
            "distime db backup backups/before-migration",
            "distime db restore backups/before-migration --into data-restored",
        ],
        related: &["status", "run", "doctor", "set"],
    },
    Cmd {
        name: "run",
        args: "",
        group: "run",
        summary: "run the bot",
        detail: r##"Starts the long-running Distime application. It reads the project configuration, opens the local SurrealDB database, loads and validates every system, applies migrations, registers recurring and persisted one-shot jobs, starts bounded work queues, and connects to the Discord Gateway.

The process then dispatches interactions and events to the owning system workers. Gateway reconnects use Discord session resume when possible. Press Ctrl-C once to request a graceful drain; a second signal requests immediate exit.

Run `distime doctor`, `distime lint`, and `distime test` before starting a bot you rely on."##,

        examples: &["distime doctor", "distime test", "distime run"],
        related: &["doctor", "test", "overview", "trace"],
    },
    Cmd {
        name: "new",
        args: "<name>",
        group: "build",
        summary: "scaffold a project",
        detail: r##"Creates a new Distime project with a minimal `systems/example` system, one starter slash command, and one SurrealQL function migration.

The scaffold intentionally starts small. Add `views/`, `events.json`, `jobs.json`, `assets/`, and additional systems as the bot grows. It does not create or configure a Discord application for you.

After scaffolding, enter the directory, run `distime login`, and inspect the generated files before adding behavior."##,

        examples: &["distime new my-bot", "cd my-bot", "distime login"],
        related: &["login", "doctor", "guide"],
    },
    Cmd {
        name: "login",
        args: "",
        group: "build",
        summary: "validate the token and pick the serving guild",
        detail: r##"Authenticates with Discord using a bot token, derives the application ID, and selects the single guild this Distime project will serve.

The token prompt does not echo the secret. Distime validates the token before saving it in `.distime/config.json`; when the bot belongs to multiple servers, choose the intended one from the interactive list.

Run `distime login` again to change the bot or serving guild. Never commit or share `.distime/`."##,

        examples: &["distime login"],
        related: &["doctor", "set", "overview"],
    },
    Cmd {
        name: "set",
        args: "<key> <value>",
        group: "build",
        summary: "change one project setting",
        detail: r##"Changes one value in `.distime/config.json`. Configuration is project-local, so run the command from the project root.

Common settings include `message_content`, `database`, `guild_id`, `app_id`, `color`, `log`, `presence`, and `status`. The token is managed by `distime login`, not by `set`.

The terminal theme uses `theme.mode` (`dark` or `light`) and semantic roles such as `theme.accent`, `theme.value`, and `theme.fail`. Role values accept the shared color tokens: a family name, `family.step`, `family.dark.step`, `family.light.step`, or `#RRGGBB`. Browse the available scales with `distime colors`."##,

        examples: &[
            "distime set database data",
            "distime set message_content true",
            "distime set color auto",
            "distime set theme.accent violet.11",
            "distime set theme.mode dark",
        ],
        related: &["login", "overview", "doctor", "colors"],
    },
    Cmd {
        name: "colors",
        args: "[palette]",
        group: "understand",
        summary: "browse the shared 31-family color library",
        detail: r##"Browses Distime's shared color registry. The registry contains 31 Radix Colors families, each with twelve light and twelve dark steps.

Use a family name for its solid step 9, `family.step` for a particular step, or `family.dark.step` / `family.light.step` to choose a scheme explicitly. Hex RGB values are also accepted. The same resolver powers CLI theme roles and Discord view `accent_color` values.

This command is a reference and preview tool; it does not change the active theme. Use `distime set theme.mode` and `distime set theme.<role>` to configure the terminal."##,

        examples: &[
            "distime colors",
            "distime colors violet",
            "distime colors --json",
        ],
        related: &["set", "spec view", "overview"],
    },
    Cmd {
        name: "explain",
        args: "<command>",
        group: "understand",
        summary: "one command in depth",
        detail: r##"Looks up one entry from Distime's command reference. Each page provides the command's purpose, usage, behavior, examples, and related commands or topics.

The command catalog is shared with the bare `distime` overview and the CLI search index, so the displayed command names and summaries come from one source. Add `--json` to retrieve the structured documentation instead of terminal formatting."##,

        examples: &[
            "distime explain run",
            "distime explain set",
            "distime explain spec --json",
        ],
        related: &["spec", "guide", "search"],
    },
    Cmd {
        name: "spec",
        args: "[topic]",
        group: "understand",
        summary: "the language: primitives, $ctx, returns",
        detail: r##"Explains the language Distime understands: JSON declarations, SurrealQL function roles, route steps, view components, context fields, and pipeline return controls.

Each manifest topic documents its purpose, runtime behavior, constraints, accepted fields, and an example. The reference is generated from the same specification data used by manifest validation and editor diagnostics.

Use `distime spec ctx <kind>` for the context shape supplied to a route, and `distime spec returns` for pipeline control behavior. Add `--json` to retrieve the structured definition."##,

        examples: &[
            "distime spec command",
            "distime spec ctx component",
            "distime spec returns",
        ],
        related: &["guide", "search", "lint"],
    },
    Cmd {
        name: "guide",
        args: "[chapter]",
        group: "understand",
        summary: "the narrative manual",
        detail: r##"Opens the narrative documentation bundled with the CLI. The guide explains the project model and walks through building a bot, organizing systems, writing functions, defining routes, scheduling jobs, and operating the runtime.

Run `distime guide` to browse the chapter index, or pass a chapter slug to read it. The terminal renderer supports headings, lists, tables, links, quotations, task lists, and labelled code blocks."##,

        examples: &["distime guide", "distime guide first-bot"],
        related: &["spec", "search", "explain"],
    },
    Cmd {
        name: "search",
        args: "[domain] <phrase>",
        group: "understand",
        summary: "one needle across the manual, the language, the commands, and your project",
        detail: r##"Searches one or more Distime knowledge sources with a case-insensitive phrase. The default searches the guide, language specification, CLI command descriptions, and project files.

Choose a domain (`guide`, `spec`, `cli`, or `project`) to narrow the search. Project search reads JSON declarations and SurrealQL migrations under `systems/`; it deliberately skips assets, credentials, and oversized files.

Use search to discover the right reference page or locate where a route, function, or setting is described."##,

        examples: &[
            "distime search finally",
            "distime search spec component",
            "distime search project ticket",
        ],
        related: &["guide", "spec", "explain"],
    },
    Cmd {
        name: "overview",
        args: "[system]",
        group: "understand",
        summary: "the project at a glance, and the distime version",
        detail: r##"Inspects the project model Distime discovers under `systems/`. It summarizes systems and their routes, function counts, jobs, assets, the global interactive ID namespace, derived Gateway intents, local configuration, and manifest health.

Pass a system name to focus the report. The overview is a static project inspection, not a live runtime monitor; it does not claim that the bot is connected to Discord or that scheduled work is currently executing.

The human-readable report is designed to be useful when debugging or asking for help. Add `--json` for a redacted machine-readable summary; the bot token is represented only as a configured/not-configured state."##,

        examples: &[
            "distime overview",
            "distime overview moderation",
            "distime overview --json",
        ],
        related: &["lint", "doctor", "graph", "disasm"],
    },
    Cmd {
        name: "disasm",
        args: "[system[/route]]",
        group: "understand",
        summary: "what actually got compiled",
        detail: r##"Shows the transformed representation Distime builds from your declarations. It is the closest view of what the runtime will register and route after Distime-specific fields have been harvested.

Inspect command payloads to understand the Discord registration body, or inspect route entries to see how steps, cooldowns, defer behavior, component IDs, and other execution settings were compiled.

Use it when a declaration looks correct but you want to verify what Distime actually understood. Add `--json` for machine-readable output."##,

        examples: &[
            "distime disasm",
            "distime disasm moderation",
            "distime disasm moderation/command/warn",
        ],
        related: &["overview", "trace", "lint"],
    },
    Cmd {
        name: "graph",
        args: "",
        group: "understand",
        summary: "cross-system pub calls",
        detail: r##"Builds the cross-system dependency graph from published-function calls. Each edge shows which system invokes a published function owned by another system.

The report also identifies unresolved calls and published functions that no other system currently references. Use it to understand system coupling, find misspelled remote targets, and decide where a shared capability should live.

This graph describes declared pipeline dependencies; it is not a runtime call trace."##,

        examples: &["distime graph", "distime graph --json"],
        related: &["overview", "lint", "spec"],
    },
    Cmd {
        name: "lint",
        args: "",
        group: "verify",
        summary: "validate every system, all problems at once",
        detail: r##"Validates the project before it reaches the live runtime. Distime parses system declarations, resolves cross-system references, checks project-wide constraints, applies migrations to a throwaway in-memory database, and verifies that every pipeline step points to a function with the expected signature.

Lint does not connect to Discord or modify the configured on-disk database. It reports multiple problems together so you can fix a batch of issues in one pass.

Warnings such as unused functions and repeatable migrations without `OVERWRITE` are useful cleanup signals, even when the project has no blocking errors."##,

        examples: &["distime lint", "distime lint --json"],
        related: &["test", "doctor", "trace"],
    },
    Cmd {
        name: "doctor",
        args: "",
        group: "verify",
        summary: "check the setup before running",
        detail: r##"Checks whether the local environment is ready to run the project. It inspects credentials, application and guild IDs, project paths, database accessibility, manifests, and the Gateway intents implied by declared events.

Doctor reports whether a token is configured, but never prints the token itself. It also points out privileged intents that must be enabled in the Discord Developer Portal.

Use `distime login` to configure a bot token and serving guild, then run doctor again before starting the runtime."##,

        examples: &["distime doctor", "distime doctor --json"],
        related: &["login", "lint", "overview"],
    },
    Cmd {
        name: "test",
        args: "[target]",
        group: "verify",
        summary: "run simulator cases",
        detail: r##"Runs the project's simulator cases without sending real Discord traffic. Each case gets a fresh harness with an in-memory database and a mock Discord client, so writes from one case do not leak into another.

Expectations can inspect replies, outbound messages, scheduled instances, request paths, database tables, and expected load or runtime errors. Run the full suite or narrow it to a system, route kind, or individual route.

A successful, unfiltered suite writes a project fingerprint receipt. `distime run` checks that receipt and warns when it is missing or stale."##,

        examples: &["distime test", "distime test moderation/command/warn"],
        related: &["trace", "lint", "run"],
    },
    Cmd {
        name: "trace",
        args: "<target> [fixture]",
        group: "verify",
        summary: "dry-run a pipeline step by step",
        detail: r##"Executes a route's function pipeline in a dry-run harness and records how each step changes the data thread and response candidate.

Trace runs the pipeline engine, not the full interaction router: it does not apply router-level cooldown gates, perform Discord acknowledgement/defer, or send messages to Discord. Component and modal routes that require stored render state should be inspected through their tests or simulator cases.

Pass a test case file as the fixture to reproduce the route with controlled input. Add `--json` when another tool needs the trace events."##,

        examples: &[
            "distime trace moderation/command/warn",
            "distime trace moderation/command/warn systems/moderation/tests/commands/warn.json",
        ],
        related: &["test", "disasm", "lint"],
    },
    Cmd {
        name: "lsp",
        args: "",
        group: "edit",
        summary: "language server over stdio",
        detail: r##"Starts Distime's Language Server Protocol implementation over standard input and output. Configure your editor to launch `distime lsp` with the project root as its working directory.

For SurrealQL migrations, the language server provides function-aware `$ctx` completion, hover information, and diagnostics based on the route or published-function signature. For JSON declarations, it uses the same manifest specification as the validator for key completion and diagnostics.

The LSP process is a stdio server; it is not a bot runtime and does not connect to Discord."##,

        examples: &["distime lsp"],
        related: &["spec", "guide", "lint"],
    },
];

const GROUPS: &[(&str, &str)] = &[
    ("run", "run it"),
    ("operate", "operate it"),
    ("build", "build it"),
    ("understand", "understand it"),
    ("verify", "verify it"),
    ("edit", "edit it"),
];

fn tint(group: &str) -> Style {
    let t = ui::theme();
    match group {
        "build" => t.path,
        "understand" => t.value,
        "verify" => t.ok,
        "operate" => t.warn,
        _ => t.accent,
    }
}

/// A bare `distime` introduces the product and groups commands by the
/// operator's workflow rather than presenting an undifferentiated list.
pub fn surface() {
    ui::header(
        "discord application runtime",
        "Distime",
        "A batteries-included runtime for building and operating a single-server Discord bot.",
    );
    for (i, (key, title)) in GROUPS.iter().enumerate() {
        if i > 0 {
            ui::blank();
        }
        ui::section(title);
        let rows: Vec<(&str, &str, &str)> = COMMANDS
            .iter()
            .filter(|c| c.group == *key)
            .map(|c| (c.name, c.args, c.summary))
            .collect();
        ui::rows_tinted(&rows, tint(key));
    }
    ui::blank();
    ui::callout(
        "info",
        "Run `distime explain <command>` for purpose, usage, examples, behavior, and related commands.",
    );
    ui::note(
        "Language reference: `distime spec` · Narrative guide: `distime guide` · Search: `distime search`",
    );
    ui::note(&format!("Distime {}", env!("CARGO_PKG_VERSION")));
}

/// Explain one command as a compact documentation page, not as a raw detail
/// string. The same command table still drives the top-level command index
/// and CLI search, keeping names and summaries in sync.
pub fn one(name: &str, json: bool) -> Result<()> {
    let Some(c) = COMMANDS.iter().find(|c| c.name == name) else {
        let names: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
        let hint = diagnostics::suggest(name, &names)
            .map(|s| format!(" — did you mean '{s}'?"))
            .unwrap_or_default();
        return Err(Error::project(
            format!("unknown command '{name}'{hint}"),
            "run `distime` to browse commands, or `distime search cli <phrase>` to find one",
        ));
    };

    let usage = if c.args.is_empty() {
        vec![format!("distime {}", c.name)]
    } else {
        vec![format!("distime {} {}", c.name, c.args)]
    };
    if json {
        let body = serde_json::json!({
            "name": c.name,
            "group": c.group,
            "summary": c.summary,
            "description": c.detail,
            "usage": usage,
            "examples": c.examples,
            "related": c.related,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&body).unwrap_or_default()
        );
        return Ok(());
    }

    let title = if c.args.is_empty() {
        format!("distime {}", c.name)
    } else {
        format!("distime {} {}", c.name, c.args)
    };
    ui::header("command reference", &title, c.summary);

    ui::section("usage");
    let usage = if c.args.is_empty() {
        format!("distime {}", c.name)
    } else {
        format!("distime {} {}", c.name, c.args)
    };
    ui::code_block(&usage);

    ui::section("behavior");
    crate::commands::guide::render::markdown(c.detail);

    if !c.examples.is_empty() {
        ui::section("examples");
        for sample in c.examples {
            ui::code_block(sample);
        }
    }

    if !c.related.is_empty() {
        ui::section("related commands and topics");
        ui::prose(
            &c.related
                .iter()
                .map(|v| format!("`distime {v}`"))
                .collect::<Vec<_>>()
                .join("  ·  "),
        );
    }

    ui::blank();
    ui::callout(
        "info",
        "Use `distime explain <command> --json` to consume this documentation from scripts and tooling.",
    );
    Ok(())
}
