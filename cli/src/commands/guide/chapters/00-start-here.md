# Start here — the Distime mental model

Distime is a single-guild Discord application runtime. You describe Discord-facing routes in JSON, implement their behavior in SurrealQL, and let Distime assemble those pieces into a running application.

The goal is not to hide Discord behind a pile of callbacks. It is to give one operator a coherent place to define behavior, inspect what will run, validate changes, and operate the bot.

## The project in three parts

A project is made of **systems**. Each directory immediately inside `systems/` is one system, and each system owns a related part of the bot: its commands, views, events, jobs, functions, assets, and database scope.

There are two main authoring formats:

- **JSON declarations** describe commands, views, events, jobs, parameters, and the pipelines attached to them.
- **SurrealQL migrations** define database schema and functions. Local functions implement route behavior; published functions expose typed operations to other systems.

The runtime connects the two. It loads and validates the project, derives Gateway intents from declared events, registers guild-scoped commands, routes interactions and events, executes function pipelines, renders views, and schedules jobs.

A useful way to think about the boundary is: **declarations decide when behavior runs; functions decide what that behavior does.**

## How a request travels

A slash command is a good example of the whole system:

1. A command JSON file describes the command Discord should show and names its function steps.
2. Distime loads the declaration and resolves each step against the functions in its system.
3. Discord sends an interaction to the Gateway.
4. Distime routes it to the owning system and builds the route context.
5. The pipeline calls each function in order, passing the evolving data thread through `$ctx.data`.
6. A return value either becomes data for the next step or a control instruction such as `reply`, `render`, or `error`.
7. Distime turns the final outcome into a Discord response.

Components, modals, Gateway events, and jobs use the same pipeline engine, but receive different route context and have different response capabilities.

## Your first workflow

Start with a small project and let it grow from a working command:

```sh
distime new my-bot
cd my-bot
distime login
distime lint
distime doctor
distime test
distime run
```

`new` creates a starter system. `login` validates the bot token and selects the one guild this project serves. `lint` checks declarations, migrations, and function signatures without touching the live database. `doctor` checks the local setup. `test` runs simulator cases. `run` starts the real runtime.

## Know which reference to open

Distime has three complementary learning surfaces:

- `distime guide` explains concepts and complete workflows.
- `distime spec` is the language reference: accepted declaration fields, `$ctx`, and return controls.
- `distime explain <command>` documents the CLI itself, including usage, behavior, examples, and related commands.

Use `distime search <phrase>` to search all documentation and the project. Add a domain such as `guide`, `spec`, `cli`, or `project` to narrow the search. Use `--json` on supported commands when another tool needs structured output.

## One guild, deliberately

A Distime project serves one Discord guild at a time. `distime login` records the bot and guild selection; the runtime registers guild-scoped commands and keeps event routing within that scope. This is a product boundary, not an unfinished multi-guild switch.

That focus keeps the operating model straightforward: one project, one bot application, one serving guild, and systems that organize the behavior inside it.

## What Distime does not promise

A predictable toolkit should be clear about its boundaries. A function body is a transaction, but an entire multi-step pipeline is not one transaction. Database commits cannot be rolled back because a later Discord request fails. One-shot jobs are delivered at least once across crashes, so side effects should be idempotent. Runtime queues are bounded and can shed work under saturation; watch the logs rather than assuming every event is durable.

Those details are covered in the relevant chapters. They are worth understanding before relying on a bot unattended.
