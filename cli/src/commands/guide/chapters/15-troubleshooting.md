# Troubleshooting common problems

When something goes wrong, identify which boundary failed before changing code. A command can be valid JSON but reference a missing function; a route can run correctly in a trace but fail at the interaction router; a scheduled job can be registered but need an idempotent retry path.

## The bot cannot connect

Run:

```sh
distime doctor
```

Check that `distime login` has been completed, the token is a bot token, and the selected guild is still the guild you intend to serve. If Discord rejects the token, login again with the token from the Developer Portal. Do not try to repair the token by editing it into a shell command or sharing it in a diagnostic report.

## The slash command does not appear

Confirm that the bot was invited with the `applications.commands` scope and that you selected the intended guild during login. Distime registers guild-scoped commands when the runtime starts. A changed command definition is not fully re-registered by hot reload; restart Distime after changing command registration data.

Use `distime disasm <system>` to inspect the transformed command payload and route table. Use `distime overview` to confirm the system and command are part of the project Distime loaded.

## A message event has empty content

Message content requires both the project setting and Discord's privileged intent:

```sh
distime set message_content true
```

Then enable Message Content for the application in the Discord Developer Portal and restart Distime so the Gateway session connects with the required intent. Also confirm that your event declaration is `message_create` or `message_update` in the system you expect.

## Lint reports a missing function

A local step such as `{ "name": "inspect_message" }` resolves to `fn::inspect_message` in the same system. Check the function name and its signature: local functions take exactly one `$ctx: object` argument.

A remote step includes `system` and must resolve to a published function under `fn::pub::<name>` in that system. Use `distime graph` to inspect dependencies and `distime spec function` to review function roles.

## A component reports that it expired or is from an older version

Interactive controls contain a generated token that points to server-side component state. That state can expire according to the component's TTL, and a message can outlive the route that originally created it. Ask the user to run the command again or refresh the message rather than assuming every old button remains valid forever.

If an ID is duplicated or malformed, use `distime overview` to inspect the global component/modal namespace. IDs are three grapheme clusters, cannot contain `:`, and are unique across all systems.

## A scheduled job runs more than once

One-shot jobs provide at-least-once behavior across crashes. A process can stop after the job's side effect but before its completion is retired, causing the instance to fire again after restart. Make important operations idempotent and record a stable operation identity so a retry can recognize completed work.

A normal pipeline `error` control is not the same as a hard function failure. Review the job handler's return and error path when deciding whether a job should be considered complete or retried.

## A migration changed but Distime refuses it

Versioned migrations are immutable after application. Do not edit a migration that has already run; add a new versioned migration for the next schema change. Repeatable files beginning with `R__` are intended for definitions that should be re-applied when their SQL text changes. Use `DEFINE FUNCTION OVERWRITE` for functions in those files.

If a repeatable file no longer contains a function definition, the existing database function is not automatically removed. Remove it explicitly in a new versioned migration.

## Hot reload does not update everything

Hot reload rebuilds the changed system state and synchronizes its recurring jobs. It does not change the Gateway intents already subscribed at boot, and changed slash-command registration definitions require a restart. If a new event requires an intent not subscribed at boot, restart Distime.

If a reload fails, inspect the diagnostic and run `distime lint`. Remember that migration side effects and runtime-state activation are separate concerns; take backups before schema changes that can affect existing data.

## The interaction timed out

Interactions have a short initial acknowledgement deadline. A route that performs slow work before responding may miss it, even when its overall worker budget has not expired. Configure an appropriate `defer` mode on the command or component route and keep autocomplete handlers especially small.

Use `distime trace` to inspect the function pipeline, but remember that trace bypasses router-level gates such as defer and cooldown. A trace does not prove that the live interaction acknowledgement path succeeds.

## The project behaves differently under load

Distime uses bounded queues to prevent unlimited memory growth. If a system lane is full, new work can be dropped; the runtime logs saturation and dropped counts. Reduce handler work, inspect repeated slow queries, and avoid doing expensive jobs in the interaction/autocomplete lanes.

For debugging, combine `distime overview`, `distime doctor`, `distime lint`, targeted `distime test`, and `distime trace`. Include the relevant sanitized output when asking for help, but never include `.distime/config.json`, database files, or credentials.


## The runtime seems stuck or disappeared

Run:

```sh
distime status
distime status --json
```

The status marker is created at the beginning of boot and refreshed while the process is running. A fresh marker reports the Gateway's last known state, loaded systems, Gateway event drops, and per-system worker queue depth and drops. A stale marker means heartbeats stopped; the process may have crashed, been killed, or lost the ability to update `.distime/runtime.json`. It is not proof that the process exited. Database maintenance commands also acquire the OS-level lock at `.distime/runtime.lock`, which Distime keeps for the whole runtime. If the marker is stale but a Distime process still holds the lock, maintenance remains blocked. Check the runtime's stderr logs and confirm that the process has stopped before manually removing a malformed marker; do not delete the lock file while a Distime process may still be using it.

## A database scope or migration looks wrong

Stop the bot, then inspect the stored database separately:

```sh
distime db status
distime db migrations
distime db schema <system>
```

A `pending` migration has not been recorded as applied. A `drifted` versioned migration differs from the SQL stored in the ledger and should not be edited back into place casually; add a new versioned migration. A changed `R__` migration is pending because repeatables are designed to rerun. An `orphaned` ledger entry has no matching local migration file; do not delete it without understanding why the file disappeared.

Before risky changes, use `distime db backup <directory>`. To test recovery, restore it into a new directory with `distime db restore <directory> --into <new-directory>`, inspect it, and only then point Distime at the restored path. Restore never replaces the currently configured store.
