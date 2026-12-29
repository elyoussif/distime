# Declarations and builders

Distime feature builders are pure SurrealQL value constructors. They do not write registry rows or install API routes. Each feature source owns its helper functions, API definitions, and one final feature declaration. The file name is the human-facing name; the declaration ID is the stable execution identity.

New feature sources should use `fn::distime::build::*`. The older `fn::distime::declare::*` functions remain compatibility aliases to the same tagged values during this authoring migration; they do not use a second parser or compiler.

## IDs

Every Distime ID contains exactly three Unicode scalar values (Rust `char` values). It is not a UTF-8 byte count or grapheme-cluster count: a combining mark counts separately, and a joined emoji sequence can contain several ID characters.

IDs are unique across the entire application: commands, views, events, jobs, command subcommands, autocomplete handlers, components, and modals all share the same namespace. A collision is a compiler error. Route delimiters `/`, `:`, `?`, `#`, `{`, and `}`, plus control characters, are reserved.

## Commands

`commands/buy.surql` registers a Discord command named `buy`. The API route owns its handler input schema:

~~~surql
DEFINE API OVERWRITE "/buy/:sku<string>"
    FOR post
    PERMISSIONS NONE
    THEN {
        LET $sku = $request.params.sku;
        fn::distime::reply({ content: "Purchase request received." });
    };

RETURN fn::distime::build::command({
    id: "buy",
    description: "Buy an item",
    options: [
        {
            name: "sku",
            description: "Item to buy",
            type: "string",
            required: true
        }
    ]
});
~~~

The API ID is the first route segment. Each executable leaf option must match one typed route parameter by name, compatible type, and requiredness. Extra options and missing route parameters fail project resolution.

For command trees, each executable subcommand has its own three-scalar `id` and matching API route. A command group cannot own a handler, render target, or route middleware. An autocomplete-enabled option sets `autocomplete` to its own three-scalar ID rather than `true`; Distime emits Discord's required boolean marker in the registration payload.

## Views and components

A view has one feature ID. Every interactive component and modal has its own separate global ID and API route. Component route parameters are captured from the row used to render the view. Distime persists those concrete values in component state and exposes them as native `$request.params` when the user interacts. It does not persist another parameter schema. When opening a modal with `fn::distime::modal(view, values)`, the supplied object contains concrete values for the modal's typed API route. On submission, the route values return as `$request.params`, parsed text-input fields are available in `$request.context.fields`, and the raw Discord interaction is in `$request.body.interaction`.

Use `build::text`, `build::buttons`, and `build::select` for common Discord layouts. They return ordinary Discord component objects. `build::raw(object)` is an unchanged escape hatch; all objects still pass through compiler validation.

~~~surql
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
~~~

`transform::each(component)` marks an existing component for one rendered copy per result row. The compiler only permits `each` on direct children of the root `components` array.

## Gateway events

`events/message_create.surql` names the Gateway event handler. Its declaration ID is separate:

~~~surql
DEFINE API OVERWRITE "/evt"
    FOR post
    PERMISSIONS NONE
    THEN {
        LET $event = $request.body.event;
        -- Durable inbox-managed events also expose $request.context.delivery_id.
        fn::distime::none();
    };

RETURN fn::distime::build::event({
    id: "evt",
    ignore_bots: true,
    channels: ["12345678901234567"]
});
~~~

The object is typed as `distime_event_declaration`. Channel IDs use `distime_snowflake`. The manifest validates the Gateway event name from the file name and derives the required intents. Event payload fields stay in `$request.body.event`; runtime metadata stays in `$request.context`.

## Jobs

A job declaration contains only an ID and optional five-field UTC cron expression:

~~~surql
DEFINE API OVERWRITE "/job/:channel<string>"
    FOR post
    PERMISSIONS NONE
    THEN {
        LET $channel = $request.params.channel;
        fn::distime::none();
    };

RETURN fn::distime::build::job({
    id: "job"
});
~~~

One-shot scheduling supplies concrete route values, for example `fn::distime::schedule($system, "daily-report", $at, { channel: "general" }, $key)`. That `params` argument is a values object, not a schema. A recurring cron job has no invocation payload and therefore cannot require dynamic route values; use a static route for recurring jobs.

## Middleware

Middleware is one typed route configuration built with `fn::distime::build::middleware({ ... })`. Commands/subcommands support ephemeral/public defer and cooldown. Components additionally support update defer, limit, and TTL. Modals support ephemeral/public defer, cooldown, limit, and TTL, but not update defer. See `distime explain std middleware` for exact combinations and lifecycle guarantees.

## API path convention

SurrealDB API paths are absolute, so the leading slash remains required. The first segment is exactly the Distime declaration ID; later segments may be static or typed dynamic values:

- `/<id>`
- `/<id>/:name<string>`
- `/<id>/:page<int>`
- `/<id>/:ratio<float>`
- `/<id>/:enabled<bool>`

Every executable Distime API accepts POST and declares `PERMISSIONS NONE`; Distime invokes it internally inside the application database transaction. API `COMMENT` is documentation only, never execution policy.

All route inputs arrive at native `$request.params`; event/input payloads arrive at `$request.body`; runtime identity and lifecycle metadata arrive at `$request.context`. No parallel `input.*` or merged `body.ctx/params/options` wrapper is part of the contract.
