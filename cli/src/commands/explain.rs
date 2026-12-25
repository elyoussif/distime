//! The command surface, as data. `distime` and `distime explain` read this
//! table, and `distime search cli` greps it — help cannot drift from what
//! exists, because it is generated from the same list.

use crate::components::ui;
use anstyle::Style;
use diagnostics::{Error, Result};

pub mod library;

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
        detail: r##"Reads the latest runtime snapshot through the private local management socket. It reports the process phase, Gateway state, the loaded application, Gateway event drops, queue depth and capacity, configured worker slots, dropped work, scheduler heartbeat freshness, and recurring and one-shot counts. It does not open the database or infer Discord state from a local process marker.

The runtime acquires an OS-level project lock before opening the database and holds it for its lifetime. Database maintenance commands acquire the same lock for their complete operation. The lock coordinates Distime processes on filesystems that support advisory locking; it does not coordinate with external programs that ignore it.

Use `--json` for a machine-readable snapshot. Use `--watch` to refresh every two seconds until Ctrl-C. Combining `--json --watch` emits newline-delimited JSON, with one compact snapshot per line. A snapshot older than fifteen seconds is reported as stale and degrades health; a fresh process snapshot alone is not enough to call the bot healthy: the Gateway must be ready, and the snapshot must not show dropped work or a stale scheduler."##,
        examples: &[
            "distime status",
            "distime status --json",
            "distime status --watch",
            "distime status --watch --json",
        ],
        related: &["run", "doctor", "jobs list", "database status"],
    },
    Cmd {
        name: "jobs",
        args: "[list] [--json]",
        group: "operate",
        summary: "list jobs registered with the live scheduler",
        detail: r##"Reads the scheduler's in-memory registrations from the runtime management snapshot. Each row identifies the application, job name, whether it is recurring or one-shot, and the number of seconds until it is due. The management snapshot includes at most 500 sorted job summaries and reports the total count plus a truncation flag, keeping status responses bounded even when many one-shot jobs are registered.

The command requires a live management snapshot. It does not open the database, execute jobs, expose one-shot parameters, or show completed-job history. A stale snapshot is labelled as such because the list may reflect the last published scheduler state rather than the current one."##,
        examples: &["distime jobs list", "distime jobs list --json"],
        related: &["run", "status", "database status"],
    },
    Cmd {
        name: "tail",
        args: "[-n|--lines N] [--no-follow]",
        group: "operate",
        summary: "inspect and follow the live runtime log buffer",
        detail: r##"Reads the latest formatted log entries from the running process. By default, it prints the last fifty retained lines and follows new entries until Ctrl-C. Use `--lines N` to choose the initial history size (the buffer retains at most 500 lines), or `--no-follow` to print the initial history and exit.

The runtime keeps a bounded in-memory history (at most 500 entries and 128 KiB) and a bounded live stream. Logs are not persisted and are lost when the runtime exits. If a client cannot keep up with the stream, Distime replays entries still in the ring and explicitly reports any gap it cannot recover. The command does not read log files or open the database."##,
        examples: &[
            "distime tail",
            "distime tail --lines 100",
            "distime tail --no-follow",
        ],
        related: &["run", "status", "jobs list"],
    },
    Cmd {
        name: "database",
        args: "[migrate|status|migrations|schema|backup|restore]",
        group: "operate",
        summary: "inspect, migrate, back up, and restore the application database",
        detail: r##"Inspects the configured SurrealKV store for the one application database. `distime database status` summarizes its tables and migration health; `distime database migrations` compares root migration files with the database ledger; `distime database schema` shows tables, fields, and indexes.

`distime database migrate` prints a plan by default. It compares the application's migration files with its ledger, flags edited versioned migrations, and does not modify the database. To apply the plan without starting the Discord Gateway, stop the bot and explicitly run `distime database migrate --apply --yes`. Applied versioned files are immutable; repeatable files beginning with `R__` are re-applied when their contents change. Make a backup before applying changes to data you care about.

`distime database backup <directory>` exports the application database into a portable SurrealQL backup with a manifest. `distime database restore <backup> --into <new-directory>` restores into a destination that does not already exist and refuses to overwrite the currently configured store. Inspect the result before switching the project with `distime set database <path>`.

Stop the bot before `database status`, `migrations`, `schema`, `migrate`, or `backup`, which open the configured embedded store; these commands hold an exclusive project lock and refuse to proceed while `distime run` owns it. The lock is advisory at the operating-system level, so external programs that ignore `.distime/runtime.lock` can still access the store; stop the bot first. `restore` only creates a separate destination, so it does not read or replace the active store; do not switch to that destination until the bot is stopped. Backups use SurrealDB's portable export format, not raw engine-file copies."##,
        examples: &[
            "distime database",
            "distime database status",
            "distime database migrations",
            "distime database migrate",
            "distime database schema",
            "distime database backup backups/before-migration",
            "distime database restore backups/before-migration --into data-restored",
        ],
        related: &["status", "run", "doctor", "set"],
    },
    Cmd {
        name: "run",
        args: "",
        group: "run",
        summary: "run the bot",
        detail: r##"Starts the long-running Distime application. It reads the project configuration, opens the local SurrealDB database, loads and validates the application, applies migrations, registers recurring and persisted one-shot jobs, starts bounded work queues, and connects to the Discord Gateway.

The process then dispatches interactions and events to the application worker. Gateway reconnects use Discord session resume when possible. Press Ctrl-C once to request a graceful drain; a second signal requests immediate exit.

Run `distime doctor`, `distime lint`, and `distime test` before starting a bot you rely on."##,

        examples: &["distime doctor", "distime test", "distime run"],
        related: &["doctor", "test", "overview", "trace"],
    },
    Cmd {
        name: "new",
        args: "<name>",
        group: "build",
        summary: "scaffold a project",
        detail: r##"Creates a new Distime project with root-level `commands/`, `views/`, `events/`, `jobs/`, `migrations/`, `assets/`, and `tests/` folders, plus one self-contained starter command and one SurrealQL function migration.

Each command, view, event, and job keeps its helper functions, DEFINE API OVERWRITE handler, and final typed declaration in one `.surql` feature file. Shared schema and reusable application functions belong in migrations. It does not create or configure a Discord application for you.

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
        related: &["set", "guide", "overview"],
    },
    Cmd {
        name: "explain",
        args: "[topic...]",
        group: "understand",
        summary: "the knowledge library: concepts, stdlib topics, and diagnostic codes",
        detail: r##"Looks up a CLI command, a Distime concept, a standard-library topic, or a stable DTM diagnostic code. Concept pages explain behavior and design; standard-library pages document signatures and edge cases; diagnostic pages explain why a failure occurred and how to fix it.

The code families are stable and versioned with Distime. Add --json to retrieve structured entries for editors and tooling."##,

        examples: &[
            "distime explain api",
            "distime explain std pagination",
            "distime explain DTM-1024",
            "distime explain DTM-5012 --json",
        ],
        related: &["guide", "search"],
    },
    Cmd {
        name: "guide",
        args: "[chapter]",
        group: "understand",
        summary: "the narrative manual",
        detail: r##"Opens the narrative documentation bundled with the CLI. The guide follows the Lantern Guild as its application grows from a first command into a reliable bot.

When attached to a terminal, `distime guide` opens an interactive chapter picker and `distime guide <slug>` opens the selected story episode. Chapters are Markdown files; choice objectives pause the story until the reader selects the correct answer. Run `distime guide validate` to check chapter slugs, titles, summaries, code fences, and objective blocks. Without a TTY, the guide uses the readable text renderer. Add `--json` for structured chapter data.

See GUIDE_AUTHORING.md in the repository for the chapter format, authoring workflow, and template."##,

        examples: &[
            "distime guide",
            "distime guide lantern-01-place-to-gather",
            "distime guide validate",
        ],
        related: &["explain", "search"],
    },
    Cmd {
        name: "search",
        args: "[domain] <phrase>",
        group: "understand",
        summary: "search the guide, reference library, CLI commands, and project files",
        detail: r##"Searches Distime's knowledge sources with a case-insensitive phrase. The default searches the narrative guide, the `distime explain` knowledge library, CLI command descriptions, and project files.

Choose a domain (`guide`, `explain`, `cli`, or `project`) to narrow the search. Project search reads SurrealQL feature sources from the root-level `commands/`, `views/`, `events/`, `jobs/`, and `migrations/` folders; it deliberately skips assets, credentials, test fixtures, and oversized files.

Use search to discover a reference page or locate where a route, function, or setting is described."##,

        examples: &[
            "distime search finally",
            "distime search explain component",
            "distime search project ticket",
        ],
        related: &["guide", "explain"],
    },
    Cmd {
        name: "overview",
        args: "",
        group: "understand",
        summary: "the project at a glance, and the distime version",
        detail: r##"Inspects the single application rooted at the project directory. It summarizes routes, function counts, jobs, assets, the interactive ID namespace, derived Gateway intents, local configuration, and manifest health.

The overview is a static project inspection, not a live runtime monitor; it does not claim that the bot is connected to Discord or that scheduled work is currently executing.

The human-readable report is designed to be useful when debugging or asking for help. Add `--json` for a redacted machine-readable summary; the bot token is represented only as a configured/not-configured state."##,

        examples: &["distime overview", "distime overview --json"],
        related: &["lint", "doctor", "graph", "disasm"],
    },
    Cmd {
        name: "disasm",
        args: "[kind/name]",
        group: "understand",
        summary: "inspect the resolved API route table",
        detail: r##"Shows the API route table resolved from the project's Discord declarations and DEFINE API sources. Inspect command, component, modal, autocomplete, event, and job routes, including the API endpoint each declaration resolves to, command render associations, event bot filtering, and job cadence/parameter metadata.

Use it when you want to verify which handlers Distime found and where each route is directed. Add `--json` for machine-readable output."##,

        examples: &["distime disasm", "distime disasm commands/hello"],
        related: &["overview", "trace", "lint"],
    },
    Cmd {
        name: "graph",
        args: "",
        group: "understand",
        summary: "map executable routes to their API endpoints",
        detail: r##"Builds a static map of the application's executable API routes. Each route is connected to the SurrealDB API endpoint that handles it, covering commands, components, modals, autocomplete, events, and jobs.

The report includes unresolved-route and project validation errors alongside the mappings. Use it to check whether every Discord declaration is connected to the intended API source.

This is a route map, not a published-function call graph or runtime trace."##,

        examples: &["distime graph", "distime graph --json"],
        related: &["overview", "lint", "disasm"],
    },
    Cmd {
        name: "lint",
        args: "",
        group: "verify",
        summary: "validate the application, all problems at once",
        detail: r##"Validates the application before it reaches the live runtime. Distime installs and checks self-contained typed SurrealQL feature declarations, resolves each executable route to its owning API definition, checks project-wide collisions, and validates migrations without starting the bot.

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
        detail: r##"Runs the project's simulator cases without sending real Discord traffic. Each case gets a fresh application database and mock Discord HTTP client. Fixtures are discovered deterministically from tests/commands/, events/, jobs/, views/, and functions/; malformed JSON, unreadable files, unsupported folders, and missing selected cases are reported instead of silently skipped.

Expectations can inspect replies, outbound messages, HTTP request methods/paths/headers/bodies, recurring and one-shot scheduler operations, database rows, and expected load or runtime errors. Fixtures can queue ordered mock HTTP responses. Database rows and scheduler observations are normalized for deterministic comparisons. See SIMULATOR.md for the fixture contract and examples.

A successful, unfiltered suite writes an atomic receipt fingerprinting commands/, views/, events/, jobs/, migrations/, assets/, and tests/. `distime run` checks that receipt and warns when it is missing or stale."##,

        examples: &["distime test", "distime test commands/hello"],
        related: &["trace", "lint", "run"],
    },
    Cmd {
        name: "lsp",
        args: "",
        group: "edit",
        summary: "language server over stdio",
        detail: r##"Starts Distime's Language Server Protocol implementation over standard input and output. Configure your editor to launch `distime lsp` with the project root as its working directory.

For feature and migration SurrealQL sources, the language server provides function-aware completion, hover information, and route-context diagnostics. Feature declarations are SurrealQL values, not separate JSON manifest files.

The LSP process is a stdio server; it is not a bot runtime and does not connect to Discord."##,

        examples: &["distime lsp"],
        related: &["guide", "explain", "lint"],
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
pub fn surface() -> Result<()> {
    if crate::components::tui::available() {
        let mut page = crate::components::tui::HomePage::new();
        crate::components::tui::run(&mut page)
            .map_err(|error| Error::internal(format!("home terminal UI failed: {error}")))?;
        match page.action() {
            Some(crate::components::tui::HomeAction::Guide) => {
                crate::commands::guide::run(None, None, false)?;
                return Ok(());
            }
            Some(crate::components::tui::HomeAction::Reference) => {
                one(&["api".to_owned()], false)?;
                return Ok(());
            }
            None => return Ok(()),
        }
    }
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
        "Knowledge library: `distime explain` · Narrative guide: `distime guide` · Search: `distime search`",
    );
    ui::note(&format!("Distime {}", env!("CARGO_PKG_VERSION")));
    Ok(())
}

/// Resolve CLI commands, concepts, stdlib pages, and DTM diagnostics.
pub fn one(args: &[String], json: bool) -> Result<()> {
    if !json
        && args.len() == 1
        && let Some((title, summary, body)) = document(args[0].as_str())
    {
        if crate::components::ui::session_active() {
            crate::components::ui::header("reference", &title, &summary);
            crate::commands::guide::render::markdown(&body);
            return Ok(());
        }
        let mut page = crate::components::tui::DocumentPage::new(title, summary, &body);
        if crate::components::tui::run(&mut page)
            .map_err(|error| Error::internal(format!("reference terminal UI failed: {error}")))?
        {
            return Ok(());
        }
    }
    if args.len() == 1
        && let Some(command) = COMMANDS.iter().find(|entry| entry.name == args[0])
    {
        return command_page(command, json);
    }
    library::run(args, json)
}

fn document(topic: &str) -> Option<(String, String, String)> {
    if let Some(command) = COMMANDS.iter().find(|entry| entry.name == topic) {
        let usage = if command.args.is_empty() {
            format!("distime {}", command.name)
        } else {
            format!("distime {} {}", command.name, command.args)
        };
        let mut body = format!("# Usage\n\n{usage}\n\n# Behavior\n\n{}", command.detail);
        if !command.examples.is_empty() {
            body.push_str("\n\n# Examples");
            for example in command.examples {
                body.push_str(&format!("\n\n    {example}"));
            }
        }
        if !command.related.is_empty() {
            body.push_str("\n\n# Related topics\n\n");
            body.push_str(&command.related.join("  ·  "));
        }
        return Some((format!("distime {topic}"), command.summary.to_owned(), body));
    }
    if let Some(topic) = library::TOPICS.iter().find(|entry| entry.slug == topic) {
        return Some((
            topic.title.to_owned(),
            topic.summary.to_owned(),
            topic.body.to_owned(),
        ));
    }
    if let Some(diagnostic) = library::DIAGNOSTICS
        .iter()
        .find(|entry| entry.code.eq_ignore_ascii_case(topic))
    {
        return Some((
            format!("{} · {}", diagnostic.code, diagnostic.title),
            diagnostic.summary.to_owned(),
            diagnostic.body.to_owned(),
        ));
    }
    None
}

fn command_page(c: &Cmd, json: bool) -> Result<()> {
    let usage = if c.args.is_empty() {
        vec![format!("distime {}", c.name)]
    } else {
        vec![format!("distime {} {}", c.name, c.args)]
    };
    if json {
        let body = serde_json::json!({
            "kind": "cli-command",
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
    ui::code_block(&usage[0]);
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
                .map(|v| format!("distime {v}"))
                .collect::<Vec<_>>()
                .join("  ·  "),
        );
    }
    ui::blank();
    ui::callout(
        "info",
        "Use distime explain <command> --json to consume this documentation from scripts and tooling.",
    );
    Ok(())
}
