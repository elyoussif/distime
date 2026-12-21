# Systems and functions

A **system** is Distime's main unit of ownership. It groups commands, views, events, jobs, functions, assets, and a database scope. A bot might have `moderation`, `tickets`, and `economy` systems, but the right boundaries depend on the behavior you want to keep together.

A useful rule is to let a system own the data it creates and the operations that modify that data. Other systems should ask it to perform an operation through a published function rather than reaching into its tables directly.

## Local functions: route behavior

A local function is private to its system and takes exactly one argument: `$ctx: object`.

```surql
DEFINE FUNCTION OVERWRITE fn::welcome_member($ctx: object) {
    RETURN {
        reply: {
            content: "Welcome, " + $ctx.user_id + "!",
            ephemeral: true
        }
    };
};
```

A command, component, modal, event, or job step can call `fn::welcome_member` from the system that defines it:

```json
{
  "steps": [
    { "name": "welcome_member" }
  ]
}
```

Distime builds `$ctx` for the route kind and the current step. Common step fields include `$ctx.step`, `$ctx.data`, `$ctx.results`, and `$ctx.params`. Route-specific values such as `$ctx.user_id`, `$ctx.options`, `$ctx.fields`, or `$ctx.payload` depend on the trigger. The pipeline chapter explains the context and data flow in detail.

Local functions are a good place to validate input, query system-owned tables, perform a domain operation, prepare view rows, or return a response control. Prefer focused functions with names that describe the operation.

## Published functions: typed system interfaces

A published function is a function that another system is allowed to call. It lives under `fn::pub::` and declares its argument types in the SurrealQL signature:

```surql
DEFINE FUNCTION OVERWRITE fn::pub::get_balance(
    $user_id: string,
    $include_pending: option<bool>
) -> int {
    RETURN 125;
};
```

A route in another system calls it with a remote step:

```json
{
  "steps": [
    {
      "system": "economy",
      "name": "get_balance",
      "params": {
        "include_pending": true
      }
    }
  ]
}
```

The `system` field selects the owner. The step `name` omits the `fn::pub::` prefix. The function signature is the contract: argument names, types, and optionality come from that signature rather than a second JSON schema.

Published functions receive their declared typed arguments directly. They do not receive the local route's `$ctx` object. The remote-call chapter covers how Distime binds step parameters, caller options, and context values.

## Transactions belong to one function call

Each function body executes as one transaction. A normal return commits the work performed by that function. `THROW` rolls back that function's work.

That makes these two patterns intentionally different:

```surql
-- A user-facing business outcome. The function returned normally,
-- so writes already made by this function commit.
RETURN { error: "You already have an open ticket." };
```

```surql
-- An exceptional failure. Roll back this function's transaction.
THROW "ticket operation failed";
```

`RETURN { error: ... }` is a pipeline control result, not a database exception. Distime halts the normal pipeline and reports the message, but the function transaction has already committed. Use `THROW` when the function's own writes must be undone.

A pipeline containing several functions is **not** one transaction. If an early function commits and a later function fails, the earlier commit remains. Design operations that may be retried to be idempotent.

## Keep functions in migrations

Functions are stored in `systems/<system>/migrations/` alongside the schema they depend on. A repeatable file such as `R__functions.surql` is a convenient home for function definitions that change during development. Use `DEFINE FUNCTION OVERWRITE` so an updated definition replaces the previous one.

Removing a definition from a repeatable file does not remove the stored database function. Add an explicit `REMOVE FUNCTION` statement in a new versioned migration when retiring it.

## Data ownership is an architectural boundary

Each system uses a database scope named for that system. This is an organizational ownership boundary, not a promise of a separate security sandbox: systems run inside the same Distime process and share the runtime's database connection. Keep cross-system dependencies explicit with published functions and inspect them with:

```sh
distime graph
distime graph --json
```
