# Distime

A declarative Rust runtime for single-guild Discord bots. Define commands, views, Gateway observers, and jobs in self-contained SurrealQL feature files: each feature owns its helpers, API endpoints, and typed declaration. Keep shared schema and reusable application functions in migrations; Distime validates and runs one application against one database.

> **Status: prototype.** Distime is evolving and is not production-ready yet.

## Install

Requires a Rust toolchain. From the repository root, run:

```sh
cargo install --path cli
```

This installs the `distime` command in Cargo's binary directory (usually `~/.cargo/bin`). Make sure that directory is on your `PATH`.

## Get started

Create a project and connect it to the guild the bot will serve:

```sh
distime new my-bot
cd my-bot
distime login
```

Each feature lives in one file under `commands/`, `views/`, `events/`, or `jobs/`. For example, `commands/hello.surql` contains its helper functions, `DEFINE API OVERWRITE "/commands/hello"`, and a final `RETURN fn::distime::declare::command("hello", { ... })`. Event and job files use `declare::event` and `declare::job` with typed metadata; they do not put runtime filters or schedules in API comments.

Then validate the project and local setup before starting the runtime:

```sh
distime lint
distime doctor
distime test
distime run
```

Simulator fixtures live under `tests/commands/`, `tests/events/`, `tests/jobs/`, `tests/views/`, and `tests/functions/`. Each case runs against a fresh in-memory application and a mock Discord HTTP client; see the [simulator guide](SIMULATOR.md) for fixture inputs, expected outputs, mock responses, and test receipts.

## Learn and inspect

Distime includes three complementary documentation surfaces:

- `distime guide` is the interactive narrative manual. **The Lantern Guild** follows one fictional guild through connected story episodes while building a real Distime application.
- `distime explain` is the reference library for concepts, standard-library topics, CLI commands, and stable `DTM-xxxx` diagnostic explanations.
- Guide chapters are Markdown files discovered at build time. To edit the story or add an episode, see [GUIDE_AUTHORING.md](GUIDE_AUTHORING.md) and start with [GUIDE_CHAPTER_TEMPLATE.md](GUIDE_CHAPTER_TEMPLATE.md). Run `distime guide validate` to check chapter metadata and objectives.
- To learn how the separate `distime story` project campaign works, read [campaign authoring](cli/src/commands/story/CAMPAIGN_AUTHORING.md) and the [story engine architecture guide](cli/src/commands/story/ENGINE.md). The first explains the editable campaign format; the second explains engine invariants, validation, persistence, integration boundaries, and how to extend it.

Use `distime explain api`, `distime explain std effects`, or `distime explain DTM-5012` to open a reference. Use `distime search explain <phrase>` to search concepts and diagnostics; `distime search <phrase>` searches every documentation surface and the project. `distime overview` summarizes the application, routes, configuration, and interactive IDs. `distime colors` browses the shared Radix-inspired palette. `distime disasm` and `distime graph` inspect resolved routes and published-function dependencies.

Ratatui powers the interactive home screen, chapter picker, story reader, and shared widgets used by finite command output. Normal command output remains in terminal scrollback; streaming logs and prompts keep their own I/O path, and redirected output plus `--json` remain script-friendly. See [the terminal rendering notes](cli/src/components/tui/README.md) for the page modes and shared UI contract.

Documentation code fences support syntax highlighting for JSON, SurrealQL/SQL, shell, and other common languages. Diagnostics and source excerpts use the same semantic theme as the rest of the CLI. `distime set theme.mode light` switches the CLI's palette scheme; `distime colors` shows the available color scales.

For operations, `distime status` reads runtime health, Gateway state, and queue metrics, and distinguishes a running process from a healthy Gateway/scheduler state. `distime database status`, `migrations`, and `schema` inspect the application database; `distime database migrate` plans migration work and only applies it with the explicit `--apply --yes` flags, then verifies the migration ledger. `distime database backup` and `restore` provide portable exports and non-destructive restores into a new directory. Stop the bot before database inspection, migration, and backup commands. `distime run` and these maintenance commands share an OS-level project lock, held for the entire operation; it coordinates Distime processes on filesystems with advisory-lock support but does not constrain external programs that ignore the lock. `database restore` writes only to a separate destination and does not change the active database path.

Use `--json` on supported commands when a script, editor, or AI assistant needs structured output. Human terminal presentation is not intended to be a machine-readable interface.

## License

[Mozilla Public License 2.0](LICENSE). Radix-derived palette data is separately attributed under the MIT license in `colors/`.


My strongest recommendation is to make `distime explain` and the diagnostic registry part of the compiler from the beginning. A framework that is strict and unforgiving should be exceptionally good at explaining *why* something is wrong.

And that's an identity I really like for Distime: **it doesn't merely give you tools to build an application; it teaches you how the application works, verifies what you've built, and tells you exactly what to fix when you've made a mistake.**
