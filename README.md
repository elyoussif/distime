# Distime

A declarative Rust runtime for single-guild Discord bots. Define commands, views, Gateway observers, and jobs in self-contained SurrealQL feature files: each feature owns its helpers, API endpoints, and typed declaration. Keep shared schema and reusable application functions in migrations; Distime validates and runs one application against one database.

> **Status: prototype.** Distime is evolving and is not production-ready yet.

## Install

Requires a Rust toolchain. From the repository root, run:

```sh
cargo install --path cli
```

This installs the `distime` command in Cargo's binary directory (usually `~/.cargo/bin`). Make sure that directory is on your `PATH`.

## Binary releases

Prebuilt binaries are attached to GitHub Releases for Linux, Windows, and macOS. Each release contains native archives for:

| Platform | Architecture | Target |
|---|---|---|
| Linux | x64 | `x86_64-unknown-linux-gnu` |
| Linux | ARM64 | `aarch64-unknown-linux-gnu` |
| Windows | x64 | `x86_64-pc-windows-msvc` |
| Windows | ARM64 | `aarch64-pc-windows-msvc` |
| macOS | Intel | `x86_64-apple-darwin` |
| macOS | Apple Silicon | `aarch64-apple-darwin` |

Every archive includes the `distime` executable, this README, and the MPL-2.0 license. Releases also include a `SHA256SUMS` file. The macOS binaries are not code-signed or notarized.

After a successful Rust CI run for a push to `main`, the cross-platform workflow builds all six targets and publishes a development pre-release for that exact commit. These releases use a `nightly-<commit-sha>` tag and do not replace the latest stable release.

Push a version tag to build and publish a stable or versioned pre-release:

```sh
git tag v1.0.0
git push origin v1.0.0
```

Pull requests that touch the Rust workspace, CLI, or release workflow compile all six targets and upload temporary workflow artifacts without publishing a release. Manual workflow runs do the same. A main-branch development release is published only after the separate `Rust CI` workflow succeeds.

## Get started

Create a project and connect it to the guild the bot will serve:

```sh
distime new my-bot
cd my-bot
distime login
```

Each feature lives in one file under `commands/`, `views/`, `events/`, or `jobs/`. The file name supplies its human-facing name; its one-object declaration supplies a globally unique three-Unicode-scalar ID. The matching API is `DEFINE API OVERWRITE "/<id>"`—no feature-kind prefix. Event and job files use typed declaration objects for their filters and schedules.

Then validate the project and local setup before starting the runtime:

```sh
distime lint
distime doctor
distime test
distime run
```

The preferred test format is a set of top-level SurrealQL scripts under `tests/*.surql`, executed in lexical filename order. Each script gets a fresh in-memory application, can seed its own database state, and can drive real command, component, modal, event, job, function, and view execution through Distime's simulator hooks and test assertion library. The older JSON fixtures under `tests/commands/`, `tests/events/`, `tests/jobs/`, `tests/views/`, and `tests/functions/` remain supported during migration. See the [simulator guide](SIMULATOR.md) for script structure, assertions, invocation steps, mock HTTP, legacy fixture details, and test receipts.

## Learn and inspect

Distime's learning and reference surfaces have different jobs:

- `distime story` is the interactive, branching Lantern Guild campaign. It follows one continuing playthrough, with project objectives that can be verified against the application you're building.
- `distime explain` is the authoritative reference for concepts, standard-library topics, CLI commands, and stable `DTM-xxxx` diagnostic explanations.
- The [core syntax reference](CORE_SYNTAX.md) explains feature declarations, typed API routes, request values, builders, and middleware. `distime explain api` and `distime explain std declare` provide the command-level reference.
- The Lantern Guild story is bundled with Distime; `.distime/story/` stores playthrough saves only. See the [story authoring grammar](cli/src/commands/story/STORY_AUTHORING.md) and [story engine architecture](cli/src/commands/story/ENGINE.md).

Use `distime explain api`, `distime explain std effects`, or `distime explain DTM-5012` to open a reference. Use `distime search explain <phrase>` to search concepts and diagnostics; `distime search <phrase>` searches the reference library, CLI command descriptions, and project files. `distime overview` summarizes the application, routes, configuration, and interactive IDs. `distime colors` browses the shared Radix-inspired palette. `distime disasm` and `distime graph` inspect resolved routes and published-function dependencies.

Ratatui powers the interactive home screen, story experience, and shared widgets used by finite command output. Normal command output remains in terminal scrollback; streaming logs and prompts keep their own I/O path, and redirected output plus `--json` remain script-friendly. See [the terminal rendering notes](cli/src/components/tui/README.md) for the page modes and shared UI contract.

Documentation code fences support syntax highlighting for JSON, SurrealQL/SQL, shell, and other common languages. Diagnostics and source excerpts use the same semantic theme as the rest of the CLI. `distime set theme.mode light` switches the CLI's palette scheme; `distime colors` shows the available color scales.

For operations, `distime status` reads runtime health, Gateway state, and queue metrics, and distinguishes a running process from a healthy Gateway/scheduler state. `distime database status`, `migrations`, and `schema` inspect the application database; `distime database migrate` plans migration work and only applies it with the explicit `--apply --yes` flags, then verifies the migration ledger. `distime database backup` and `restore` provide portable exports and non-destructive restores into a new directory. Stop the bot before database inspection, migration, and backup commands. `distime run` and these maintenance commands share an OS-level project lock, held for the entire operation; it coordinates Distime processes on filesystems with advisory-lock support but does not constrain external programs that ignore the lock. `database restore` writes only to a separate destination and does not change the active database path.

Use `--json` on supported commands when a script, editor, or AI assistant needs structured output. Human terminal presentation is not intended to be a machine-readable interface.

## License

[Mozilla Public License 2.0](LICENSE). Radix-derived palette data is separately attributed under the MIT license in `colors/`.

