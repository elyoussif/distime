# Operating a Distime bot

A bot that works locally is not automatically ready to run unattended. Before relying on it, review access, data, function behavior, scheduled work, and the failure paths that matter to your guild.

## Protect access and data

- Set the bot token with `distime login`. The token is stored in `.distime/config.json`; never share that file or paste the token into a chat, issue, or bug report.
- Keep `.distime/` and the configured database directory out of source control.
- Back up the database before important schema changes and keep a restore path you have actually tested. Use `distime db backup <directory>` for a portable export of every database in the Distime namespace.
- Review migration state with `distime db migrations` or the plan from `distime db migrate`. The plan is read-only; applying migrations requires the explicit `distime db migrate --apply --yes` flags. You can target one system by adding its name.
- Run `distime status` to inspect runtime liveness and health, Gateway and scheduler state, worker queue depth/capacity, configured worker slots, and dropped work. A stale heartbeat means the process stopped refreshing its marker; it does not prove the process is still alive.
- Stop the bot before `distime db status`, `migrations`, `schema`, `migrate`, or `backup`, because those commands open the configured embedded store. `distime run` holds an OS-level project lock from the start of boot, and those DB commands acquire the same lock for their full operation. It coordinates Distime processes on filesystems with advisory-lock support, not external programs that ignore the lock. `restore` writes to a separate new directory and leaves the active store alone; inspect it first, then switch with `distime set database <path>` after stopping the bot.
- Review public and ephemeral responses so private or administrative data is not exposed to the wrong audience.
- Validate values received from command options, components, modals, events, jobs, and published-function calls.

## Review Discord access

- Invite the application only to the intended guild and grant it the permissions it needs.
- Enable privileged Gateway intents only when the event declarations require them.
- For message content, set `message_content` with `distime set message_content true` and enable the matching privileged intent in the Developer Portal.
- Use component `owner_only`, limits, TTLs, and cooldowns where they match the interaction's intended audience and lifetime.
- Choose a defer mode for interaction routes that may take longer than a quick response. The initial Discord acknowledgement deadline is much shorter than the worker's overall execution budget.

## Review database changes

- Add new versioned migration files rather than editing migrations that have already run.
- Use `R__` repeatable migrations for function definitions that need to be updated, and use `OVERWRITE` in those definitions.
- Test migrations against a disposable database and back up important live data before applying them.
- Keep each system's tables owned by that system; expose published functions for cross-system operations.
- Remember that a normal function return commits the function's transaction, while `THROW` rolls that function's transaction back.
- Remember that a complete pipeline is not one transaction. A later step or Discord response failure does not undo earlier committed functions.

## Review scheduled and event-driven work

- Use UTC deliberately for recurring cron expressions.
- Give every recurring-job parameter a default.
- One-shot jobs are persisted and provide at-least-once behavior across crashes, not exactly-once execution.
- Make scheduled operations idempotent when repeating them would be harmful.
- Runtime work queues are bounded. When a lane is saturated, Distime may shed work and log dropped-item counts. Do not treat the in-memory Gateway path as a durable event log.

## Before depending on a release

Run:

```sh
distime lint
distime doctor
distime test
distime status
distime db status
distime db migrations
distime db migrate
```

Inspect important routes with `distime trace` and compiled declarations with `distime disasm`. Verify the real bot in a test guild. Exercise reconnects, interaction timeouts, stale components, migration failures, scheduled-job retries, hot reloads, and shutdown while work is active.

Keep backups and a way to roll back the bot binary and project files. A fresh test receipt is a useful reminder that the current source was tested, not a certification that the bot is safe or production-ready.

This checklist is a starting point. The operational guarantees of a particular project depend on its functions, permissions, data, and deployment environment.
