# Project layout

A Distime project is a directory containing `systems/` and the project-level `.distime/` configuration directory. Each immediate child of `systems/` is a system. The directory name is the system name and is used when another system calls one of its published functions.

## A project as it grows

```text
my-bot/
├── .distime/
│   └── config.json
├── data/
└── systems/
    ├── moderation/
    │   ├── commands/
    │   │   ├── warn.json
    │   │   └── admin/
    │   ├── views/
    │   │   └── warning-list.json
    │   ├── events.json
    │   ├── jobs.json
    │   ├── assets/
    │   │   └── logo.png
    │   └── migrations/
    │       ├── 001_create_warnings.surql
    │       ├── 002_add_reason.surql
    │       └── R__functions.surql
    └── economy/
        ├── commands/
        └── migrations/
            ├── 001_create_accounts.surql
            └── R__functions.surql
```

This is an example, not a required template. A one-command bot can stay small. Split behavior into systems when the separation gives you clear ownership of data and functions, not merely to create more folders.

## Project-level files

- **`.distime/config.json`** stores the bot token, application ID, selected guild, database path, runtime preferences, and terminal theme settings. Let `distime login` and `distime set` manage it. It contains secrets and belongs in `.gitignore`.
- **`data/`** is the default local database directory. The actual path is configurable with `distime set database <path>`. Keep database files out of source control unless you have deliberately designed a backup workflow.
- **`systems/`** contains the application's authored behavior. Project-wide validation and inspection operate on these systems.

## Inside a system

| Path | Responsibility |
|---|---|
| `commands/*.json` | Slash-command declarations; the relative filename supplies the command name. |
| `views/*.json` | Message views and modal definitions. |
| `events.json` | Gateway event names mapped to pipelines. |
| `jobs.json` | Recurring jobs and one-shot job templates. |
| `migrations/*.surql` | Database schema and local/published functions. |
| `assets/` | Files that views and message results may attach. |
| `tests/` | Simulator cases for routes, views, and functions. |

Distime resolves attachment names against the system's discovered asset list. A function does not get to turn an arbitrary filesystem path into an upload.

## Naming rules

Command, option, and view names use 1–32 lowercase ASCII letters, numbers, `_`, or `-`. Function names use lowercase letters, numbers, and underscores; they do not use hyphens. For example, `ticket-list` can be a command name while `list_tickets` is a function name.

Interactive component and modal route IDs are different: they are three Unicode grapheme clusters, cannot contain `:`, cannot contain interpolation braces, and must be unique across the entire project. The three-character namespace is global, not per system. `distime overview` shows the registry.

## Local and remote steps

A local step names a function in the same system:

```json
{
  "steps": [
    { "name": "list_tickets" }
  ]
}
```

A remote step names the system that owns a published function:

```json
{
  "steps": [
    { "system": "economy", "name": "get_balance" }
  ]
}
```

The first resolves to `fn::list_tickets` in the current system. The second resolves to `fn::pub::get_balance` in `economy`. Remote calls are explicit so ownership and dependencies can be inspected with `distime graph`.

## Settings

Use `distime login` for credentials and guild selection. Use `distime set <key> <value>` for other settings:

```sh
distime set database data
distime set message_content true
distime set theme.mode dark
distime set theme.accent violet.11
```

The complete settings list and accepted values live in `distime explain set`. Do not hand-edit the config file unless you are deliberately repairing it; Distime validates its accepted keys.

## Why declarations and migrations are separate

JSON is the route-facing surface. SurrealQL is where data models and function behavior live. Keeping those responsibilities distinct makes the project easier to inspect: `distime overview` summarizes the project, `distime disasm` shows compiled declarations, `distime spec` explains the language, and `distime graph` exposes cross-system calls.
