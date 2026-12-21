# Cross-system calls

Systems can call published functions owned by other systems. This is Distime's explicit reuse mechanism: the caller names the target system and function, and the SurrealQL signature defines the contract.

The owner keeps its tables and business rules. A caller asks for an operation and receives its result; it does not need to know the owner's internal schema.

## Publish a typed function

Suppose `economy` owns this function in `migrations/R__functions.surql`:

```surql
DEFINE FUNCTION OVERWRITE fn::pub::get_balance(
    $user_id: string,
    $include_pending: option<bool>
) -> int {
    RETURN 125;
};
```

The `fn::pub::` namespace makes the function available to other systems. Its arguments are typed in the SurrealQL signature; there is no separate Distime parameter schema to keep synchronized. The optional `include_pending` argument may be omitted.

## Call it from another system

A route in `shop` can call it with a remote step:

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

`system` identifies the owner. `name` is the function name without the `fn::pub::` prefix. `params` pins static values at this call site.

## How Distime binds arguments

Distime assembles the endpoint's available values in this order:

1. **Step statics:** values in the remote step's `params`.
2. **Caller options:** command option values with names matching declared function arguments override pinned values.
3. **Context bindings:** available `user_id`, `guild_id`, and `channel_id` values are applied last, so the invoking identity wins over caller-supplied values.

The pipeline's current data and caller system are also available as reserved endpoint context values when declared by the function. The endpoint signature decides which arguments are required and what types they have. If an optional argument is missing, Distime binds `NONE`; if a required argument is missing, the call fails with a diagnostic.

Published functions receive their typed arguments directly. They do not receive the caller's local `$ctx` object, `$ctx.params`, or the local step fields.

## The owner controls its database scope

The called function runs against the database scope of the system that owns it. `economy` controls how its balance data is read and changed; `shop` receives the endpoint's result. This keeps business rules close to the data they protect.

This is logical ownership and API design, not a security boundary between separate processes. Systems share the Distime runtime and its database connection. Keep published functions narrow and validate their inputs as carefully as local route inputs.

## Inspect the dependency graph

Use:

```sh
distime graph
distime graph --json
distime spec function
```

The graph reports cross-system calls, unresolved edges, and published functions that no other system currently calls. Run it after renaming a system or published function to find callers that need updating.
