# Pipelines and function context

A route's `steps` array is an ordered pipeline. Distime executes normal steps in declaration order. Each local function receives the current route context plus the evolving data thread, and its return value determines what happens next.

A pipeline is deliberately small: it is a sequence of function calls and a set of explicit return controls. You can keep each operation focused, then compose those operations in the route declaration.

## The data thread

Consider a command that loads a member and formats a profile:

```json
{
  "description": "Show a member profile",
  "steps": [
    { "name": "load_member" },
    { "name": "format_profile" }
  ]
}
```

The first function can return a record. Distime makes that value available to the next step as `$ctx.data`. The second function can shape it for a response or a view.

Every local step sees these common fields:

| Field | Meaning |
|---|---|
| `$ctx.step` | Name of the function running now. |
| `$ctx.data` | Previous data value in the pipeline. |
| `$ctx.results` | Data-valued results accumulated so far, in order. |
| `$ctx.params` | Parameters supplied by the route and/or pinned by this step, when present. Pinned values merge over route values. |
| `$ctx.error` | Available to `finally` steps when normal execution failed or returned an error. |

A step can pin values for itself. The `params` object is not guaranteed on every route; it exists when the route supplies parameters or the current step pins them:

```json
{
  "name": "format_profile",
  "params": {
    "show_private": false,
    "source": "slash-command"
  }
}
```

Pinned values merge over the route's existing params; they do not replace the whole object.

## Return values are instructions

A function can return ordinary data or a control object. Distime checks the recognized control keys before treating an object as data.

| Return | Pipeline effect |
|---|---|
| `reply` | Answers an interaction and stops normal execution. Events and jobs have no interaction to answer. |
| `render` | Stops normal execution and renders a view. |
| `error` | Stops normal execution with a user-facing or logged error outcome. |
| `done: true` | Stops and clears the response candidate. |
| `skip: true` | Continues without replacing the previous candidate or data thread. |
| `null` / `NONE` | Clears the response candidate. |
| Any other non-null value | Becomes the new `$ctx.data` and response candidate. |

For example, return a row collection from one function and let the route render it:

```surql
DEFINE FUNCTION OVERWRITE fn::load_ticket_rows($ctx: object) {
    RETURN {
        rows: [
            { title: "Printer is offline", status: "open" },
            { title: "VPN access", status: "waiting" }
        ]
    };
};
```

```json
{
  "description": "List open tickets",
  "steps": [
    { "name": "load_ticket_rows" }
  ],
  "render": "ticket-list"
}
```

A render directive returned by a function can also provide `params`, `channel`, and message options. A message view can reply to an interaction or post to a channel for event/job work. A modal is an interaction response and cannot be posted to a channel.

## Finally steps

A step marked `"finally": true` is held until the normal pipeline has ended. Finally steps run after success, `done`, a returned `error`, or a function failure. When the flow ended with an error, `$ctx.error` contains the message.

```json
{
  "steps": [
    { "name": "perform_action" },
    { "name": "write_audit_record", "finally": true }
  ]
}
```

A finally step is useful for audit records, cleanup, and recording an outcome. Its return value never replaces the response candidate. If it fails, Distime logs the failure and preserves the outcome that was already decided.

The current model is declaration order plus `finally`. There are no separate `before`, `main`, or `after` phases.

## Context depends on the trigger

The common fields are added to route-specific fields:

- **Command:** `kind`, `user_id`, `guild_id`, `channel_id`, `options`, and `resolved`.
- **Component:** `kind`, `user_id`, `guild_id`, `channel_id`, `params`, `resolved`, and `values`.
- **Modal:** `kind`, `user_id`, `guild_id`, `channel_id`, `params`, `fields`, and `resolved`.
- **Autocomplete:** `kind`, `input`, `user_id`, `guild_id`, and `channel_id`.
- **Event:** `kind`, `event`, `payload`, and any IDs available in that event.
- **Job:** `kind`, `job`, `params`, and `fired_at`.

Not every event contains a user or channel. Treat optional fields as optional and inspect the payload shape for the event you subscribed to. Published functions are different: they receive typed arguments from their function signature, not the local step context.

## Scheduling is a side effect of a return

A function can return a `schedule` object alongside another control or data result. Distime extracts and validates that request, then the caller registers the one-shot job instance. A malformed schedule halts the pipeline like a step error. See the jobs chapter for the template and persistence rules.

## Important transaction boundary

Each function has its own database transaction; the pipeline does not wrap every step in one transaction. If `charge_account` commits and a later Discord response fails, Distime cannot undo that committed database change. Use stable operation IDs and idempotent functions for important operations that may be retried.
