# Distime core syntax

This is the accepted authoring contract for Distime applications. Project files are SurrealQL, not a second configuration language. Builders create ordinary SurrealQL values; the manifest/compiler remains authoritative for declaration validation, IDs, routes, Discord payload shaping, and type compatibility.

For the command-level usage reference, see `distime explain api`, `distime explain std declare`, and `distime explain std middleware`.

## Feature ownership

A project has one application database and four feature directories:

- `commands/`: Discord application commands and subcommands.
- `views/`: message layouts, interactive components, and modals.
- `events/`: Gateway observers.
- `jobs/`: recurring and one-shot work.
- `migrations/`: shared schema and reusable application functions.

A feature source owns its helper functions, API definitions, and one final feature declaration. The filename is the human-facing name; the declaration ID is the stable execution identity.

## IDs and API paths

Every Distime ID is exactly three Unicode scalar values (Rust `char` count, not bytes or grapheme clusters) and is globally unique across commands, subcommands, autocomplete handlers, views, components, modals, events, and jobs.

The first segment of every API route is its declaration ID. There are no feature-kind prefixes:

- `/<command-id>` or `/<subcommand-id>`
- `/<autocomplete-id>`
- `/<component-id>` or `/<modal-id>`
- `/<event-id>`
- `/<job-id>`

A path may add static suffixes and typed dynamic segments after the ID. Supported parameter types are `string`, `int`, `float`, and `bool`. Parameter names use lowercase ASCII letters, digits, and underscores, beginning with a letter or underscore; names must be unique within a route.

```surql
DEFINE API OVERWRITE "/buy/:sku<string>/:quantity<int>"
    FOR post
    PERMISSIONS NONE
    THEN {
        LET $sku = $request.params.sku;
        LET $quantity = $request.params.quantity;
        fn::distime::reply({ content: "The request was received." });
    };
```

## One input schema: the route

**The typed API route is the only source of handler input names and types.** Do not define another parameter schema in command declarations, component middleware/state, job declarations, or event wrappers.

| Feature | How values reach the route |
|---|---|
| Command/subcommand | Discord leaf options map by name and compatible type to typed route segments. The compiler checks names, type compatibility, and requiredness. |
| View component | Route values are read from the rendered row, persisted as concrete values in component state, and reconstructed on interaction. State stores values, not another schema. |
| Modal | The values passed when opening a modal are matched to its typed API route and restored as `$request.params`. Submitted text-input fields are parsed into `$request.context.fields`; the raw interaction is at `$request.body.interaction`. |
| Job | One-shot scheduling supplies concrete values matching the job route. Recurring cron jobs have no invocation payload, so they cannot require dynamic route values. |
| Gateway event | Event fields remain in the event body, not route segments. Event APIs may use a static path (including static suffixes) but cannot declare typed dynamic segments. |

The `params` argument accepted by `fn::distime::schedule(...)` is a **concrete values object**, not a schema. It must match the scheduled job's typed route.

## Native request object

Handlers and SurrealDB API middleware receive SurrealDB's native request contract:

- `$request.params`: values materialized from the typed route.
- `$request.body`: the native payload wrapper. Gateway observers receive the event at `$request.body.event`; Discord interaction handlers receive the original interaction at `$request.body.interaction`.
- `$request.context`: runtime metadata such as `system`, `route`, `request_id`, `user_id`, `guild_id`, `channel_id`, roles, permission snapshots, durable `delivery_id`, and feature-specific values such as `fields` for modal submissions or `input` for autocomplete.

Do not merge these into `body.ctx/params/options`, or wrap them in `input.options`, `input.fields`, or `input.event`. A durable event's `delivery_id` is Distime's inbox receipt identity, not a Discord event ID.

## Feature and component builders

New feature sources use `fn::distime::build::*`:

| Builder | Result |
|---|---|
| `build::command($spec)` | Tagged command declaration value. |
| `build::view($spec)` | Tagged view/modal declaration value. |
| `build::event($spec)` | Typed event declaration using `distime_event_declaration`. |
| `build::job($spec)` | Typed job declaration using `distime_job_declaration`. |
| `build::middleware($spec)` | Tagged route-middleware configuration. |
| `build::text($content)` | Ordinary `text_display` component object. |
| `build::buttons([$button, ...])` | Ordinary row object wrapping buttons in their required action row. |
| `build::select($menu)` | Ordinary row object wrapping one select menu. |
| `build::raw($object)` | The supplied object unchanged. |

Feature builders return the tagged values consumed by the existing compiler; they do not install APIs or bypass validation. Nested component builders return ordinary Discord component objects.

```surql
RETURN fn::distime::build::view({
    id: "vie",
    type: "container",
    components: [
        fn::distime::build::text("Recent activity"),
        fn::distime::build::buttons([
            { type: "button", style: "primary", label: "Refresh", id: "rfr" }
        ])
    ]
});
```

`fn::distime::transform::each($component)` accepts an existing component object and returns it with the root-level `each: true` marker. The compiler only permits this marker on direct children of the root `components` array. `build::raw` is an escape hatch, not a validation bypass.

The older `fn::distime::declare::*` constructors remain compatibility aliases to the same tagged declaration values during this authoring migration. They do not use a separate parser or compiler; new application source should use `build::*`.

## One route-middleware configuration

Attach `build::middleware({ ... })` to an executable command, subcommand, interactive component, or modal. Its supported fields are:

- `defer`: `ephemeral`, `public`, or `update` where supported.
- `cooldown`: `{ mode: "user" | "channel" | "guild", time: <positive seconds> }`.
- `limit`: positive successful-use limit for component/modal state.
- `ttl`: positive component/modal state lifetime in seconds.

Commands/subcommands support ephemeral/public defer and cooldown. Components additionally support update defer, limit, and TTL. Modals support ephemeral/public defer, cooldown, limit, and TTL, but not update defer. Unsupported combinations fail during project resolution. Regular views are layout-only; attach middleware to their interactive components. Command groups cannot own middleware; attach it to executable subcommands.

Distime lowers this one author-facing config into acknowledgement, runtime admission, and component-state lifecycle phases. SurrealDB's native `DEFINE API ... MIDDLEWARE` clause remains available for database middleware that belongs inside the API transaction, such as audit and durable idempotency. It uses the same native `$request` object; identity is read from `$request.context`, never a body wrapper.

## Responses and transaction verdicts

Core response helpers such as `fn::distime::reply($payload)`, `fn::distime::render($view, $rows)`, `fn::distime::modal($view, $values)`, `fn::distime::choices($choices)`, `fn::distime::none()`, `fn::distime::deny($status, $message)`, and `fn::distime::refuse($status, $message)` are pure response constructors. They do not need a request argument unless a helper genuinely consumes request context.

The Distime response verdict decides whether handler writes commit or roll back. HTTP status alone is not the transaction verdict. `deny` rolls back; `refuse` commits refusal state such as a durable cooldown.

## Deliberate non-goals

- No duplicate command/job/event/component parameter schemas.
- No JSON-in-COMMENT execution policy.
- No arbitrary scripting language in declarations or component helpers.
- No Distime-owned roles, permissions, or moderation-policy system.
- No category-prefixed routes, hidden ID generation, or implicit route values.
- No builders that silently repair invalid Discord payloads.

The intended surface is small: ordinary SurrealQL, one tagged feature declaration, typed API paths, the native request object, a few useful layout builders, and one route-middleware configuration.
