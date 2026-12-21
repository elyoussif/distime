# CLI and editor support

The `distime` command is both the runtime and the developer toolkit. Its commands are organized around the work an operator does: create a project, learn the model, inspect what Distime compiled, validate changes, and run the application.

## Start with the command overview

A bare `distime` introduces the CLI and lists its command groups. It does not start the bot.

```sh
distime
```

Use `distime explain <command>` for a full command page with purpose, usage, behavior, examples, and related commands. Add `--json` to retrieve the structured documentation. Use `distime spec` for the manifest and runtime language, `distime guide` for the narrative manual, and `distime colors` to browse the shared palette.

## Build and operate

```sh
distime new <name>
distime login
distime set <key> <value>
distime run
```

`new` scaffolds a starter project. `login` validates the bot token and selects the serving guild. `set` changes project settings. `run` starts the application runtime.

## Learn the language

```sh
distime spec
distime spec command
distime spec ctx command
distime spec returns
distime spec view --json
```

`spec` documents declarations, function roles, `$ctx`, and return controls. Each topic explains its purpose, behavior, constraints, accepted fields, example, and related topics. `guide` explains the concepts through workflows and longer examples.

## Search and inspect

```sh
distime search finally
distime search guide migrations
distime overview
distime overview moderation
distime colors violet
distime disasm example
distime graph
```

`search` supports the domains `guide`, `spec`, `cli`, and `project`. Project search walks JSON and SurrealQL files under `systems/`; it does not read credentials. `overview` summarizes the project and is the canonical place to inspect the global component/modal ID namespace. `colors` browses the shared color scales. `disasm` shows what Distime compiled from declarations. `graph` shows published-function dependencies.

## Verify and debug

```sh
distime lint
distime doctor
distime test [target]
distime trace <system>/<kind>/<route>
```

`lint` validates declarations and function contracts without touching the live database. `doctor` checks environment and configuration. `test` runs simulator cases. `trace` dry-runs a pipeline so you can inspect its execution path.

Commands that support `--json` provide machine-readable output. The human renderer and JSON representation are separate: changing the CLI's visual presentation should not require parsing terminal text from scripts.

## Language server

`distime lsp` starts Distime's Language Server Protocol server over standard input and output. Configure your editor to launch that command from the project root.

The language server understands both sides of the project:

- In `migrations/*.surql`, it provides per-function `$ctx` completion, hover information, and diagnostics based on the function's route and signature.
- In JSON declarations, it uses the same manifest specification as the validator for key completion and diagnostics.

Keep the LSP process attached to the project root so it can inspect `systems/` and build the same project model as `lint`.
