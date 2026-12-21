# Your first bot

This walkthrough creates the smallest useful Distime project: one system, one slash command, and one function that replies to the person who invoked it.

## 1. Scaffold the project

Run these commands in the directory where you keep your projects:

```sh
distime new my-bot
cd my-bot
```

The project name must contain 1–32 lowercase ASCII letters, numbers, `_`, or `-`. The starter layout is intentionally small:

```text
my-bot/
└── systems/
    └── example/
        ├── commands/
        │   └── example.json
        └── migrations/
            └── R__functions.surql
```

A system does not need every possible directory. Add `views/`, `events.json`, `jobs.json`, or `assets/` when the system needs them.

## 2. Connect the bot to a guild

Create a bot application in Discord's Developer Portal, add the bot to the guild you intend to serve, and invite it with the `bot` and `applications.commands` scopes.

Then run:

```sh
distime login
```

Distime prompts for the bot token without echoing it, validates the token against Discord, derives the application ID, and lets you select one guild from the guilds the bot belongs to. Run `login` again when you intentionally want to point this project at another bot or guild.

Keep the token private. Distime stores it in `.distime/config.json`; do not commit that directory or paste its contents into issues, chats, or bug reports.

## 3. Read the command declaration

Open `systems/example/commands/example.json`:

```json
{
  "description": "A small example command",
  "steps": [
    { "name": "example" }
  ]
}
```

The filename supplies the command name, so this file declares `/example`. The `description` is shown in Discord's command picker. `steps` tells Distime which local function to execute when the command is invoked.

The step name `example` resolves to `fn::example` in the same system. A local function takes exactly one argument: `$ctx: object`.

## 4. Read the function

Open `systems/example/migrations/R__functions.surql`:

```surql
DEFINE FUNCTION OVERWRITE fn::example($ctx: object) {
    RETURN {
        reply: {
            content: "Hello from Distime!",
            ephemeral: true
        }
    };
};
```

This function returns a pipeline control object. `reply` tells Distime to answer the interaction and stop the normal pipeline. `ephemeral: true` makes the response visible only to the invoking user.

The `R__` prefix marks the file as a repeatable migration. Distime re-runs it when its contents change. `DEFINE FUNCTION OVERWRITE` replaces the previous function definition, which is what you want while iterating on function code.

## 5. Validate before connecting

Run:

```sh
distime lint
distime doctor
distime test
```

`lint` parses every system, checks project-wide references, applies migrations to a temporary in-memory database, and verifies pipeline steps against real function signatures. It does not connect to Discord or modify your live data.

`doctor` checks credentials, project paths, database accessibility, manifests, and the intents implied by event declarations. `test` runs any simulator cases you have added. A new scaffold may not have test cases yet; that's fine while learning the shape of the project.

## 6. Start the runtime

```sh
distime run
```

The runtime opens the configured database, loads systems, applies migrations, registers guild-scoped commands, starts workers and the scheduler, and connects to the Gateway.

A bare `distime` command prints the CLI overview; it does not start the bot. Stop the running process with Ctrl-C to request graceful shutdown.

## If the first run does not work

- **The token is rejected:** confirm that you copied the bot token, not the application client secret, then run `distime login` again.
- **The bot is not in the selected guild:** invite it with the `bot` and `applications.commands` scopes, then repeat login.
- **The command does not appear:** verify the selected guild and run `distime run` again so the runtime can register guild-scoped commands.
- **A function is missing:** the step name must match a local `fn::<name>` function that accepts exactly `$ctx: object`.
- **Message content is empty:** see the events chapter. The setting and the privileged intent must both be enabled.

You've now seen the declaration/function split. The next chapter explains where the rest of the project belongs.
