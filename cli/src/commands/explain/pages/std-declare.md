# Declaration values

Distime's declaration helpers are pure SurrealQL value constructors. They do not write registry rows or install API routes. Each helper takes exactly one object, and the object contains the concept's application-wide ID.

Every feature file returns exactly one declaration as its final statement. The file name is the human-facing name; the declaration ID is the stable execution identity. Those are deliberately different things.

## IDs

Every Distime ID contains exactly three Unicode scalar values (Rust `char` values). It is not a UTF-8 byte count and not a grapheme-cluster count: a combining mark counts separately, and a joined emoji sequence can contain several ID characters.

IDs are unique across the entire application: commands, views, events, jobs, command subcommands, autocomplete handlers, components, and modals all share the same namespace. A collision is a compiler error.

The route delimiters `/`, `:`, `?`, `#`, `{`, and `}`, plus control characters, are reserved. Slash separates API path segments; colon separates Distime's component token; the other characters are reserved by route syntax.

## Commands

`commands/buy.surql` registers a Discord command named `buy`. Its ID can be any valid three-scalar value:

```surql
DEFINE API OVERWRITE "/🦊a!"
    FOR post
    PERMISSIONS NONE
    THEN {
        { status: 200, body: { "$distime": "none", "tx": "commit" } };
    };

RETURN fn::distime::declare::command({
    id: "🦊a!",
    description: "Buy an item",
    options: []
});
```

The API ID is not derived from the Discord command name. Renaming `buy.surql` changes the public command name; it does not inherently change the execution ID.

For a command with subcommands, each executable subcommand has its own `id` field. An autocomplete-enabled option sets `autocomplete` to its own three-scalar ID rather than `true`; Distime still emits Discord's required boolean marker in the registered payload.

## Route middleware

Route middleware is part of the declaration value, not API COMMENT text. Create it with the typed standard-library helper:

```surql
RETURN fn::distime::declare::command({
    id: "buy",
    description: "Buy an item",
    middleware: fn::distime::declare::middleware({
        defer: "ephemeral",
        cooldown: { mode: "user", time: 5 }
    }),
    options: []
});
```

Commands and executable subcommands support `defer` (`ephemeral` or `public`) and `cooldown` (`user`, `channel`, or `guild` scope with a positive `time` in seconds). They cannot use `defer: "update"`; that acknowledgement is reserved for message-component interactions. A command tree puts middleware on each executable subcommand, not on the command group.

Interactive components can additionally use `defer: "update"`, `limit` (positive click count), `ttl` (positive state lifetime in seconds), and `params` (named schemas bound from the row/state passed to the handler). Modal submissions support `defer` (`ephemeral` or `public`), `limit`, `ttl`, and `params`, but reject `defer: "update"` because they may be opened from command interactions:

```surql
{
    type: "button",
    style: "primary",
    label: "Next",
    id: "nxt",
    middleware: fn::distime::declare::middleware({
        defer: "update",
        limit: 1,
        ttl: 3600,
        params: {
            page: { type: "integer", default: 1, min: 1 }
        }
    })
}
```

Put that object inside the component tree in its owning `views/*.surql` file. A regular view is layout-only and cannot own route middleware itself; a modal can put middleware on its modal declaration. The compiler removes the Distime middleware value before building Discord's payload.


## Views

`views/cameras_dashboard.surql` defines a view whose human-facing name is `cameras_dashboard`:

```surql
RETURN fn::distime::declare::view({
    id: "vïe",
    type: "container",
    components: [
        {
            type: "button",
            style: "primary",
            label: "Refresh",
            id: "rfr"
        }
    ]
});
```

The view has its own ID, and every interactive component or modal has a separate ID. A component API in this file uses `DEFINE API OVERWRITE "/rfr"`; there are no `/components/` or `/modals/` prefixes.

## Gateway events

`events/message_create.surql` names the Gateway event handler. Its declaration ID is separate:

```surql
DEFINE API OVERWRITE "/evt"
    FOR post
    PERMISSIONS NONE
    THEN {
        { status: 200, body: { "$distime": "none", "tx": "commit" } };
    };

RETURN fn::distime::declare::event({
    id: "evt",
    ignore_bots: true,
    channels: ["12345678901234567"]
});
```

The object is typed as `distime_event_declaration`. Its channel IDs use `distime_snowflake`; the manifest validates the event name from the file name and derives the required Gateway intents.

## Jobs

`jobs/schedule_date.surql` declares the job's public name, while the ID identifies its handler:

```surql
DEFINE API OVERWRITE "/job"
    FOR post
    PERMISSIONS NONE
    THEN {
        { status: 200, body: { "$distime": "none", "tx": "commit" } };
    };

RETURN fn::distime::declare::job({
    id: "job",
    cron: "0 8 * * *",
    params: {
        channel: { type: "string", default: "general" }
    }
});
```

The object is typed as `distime_job_declaration`. It contains an optional five-field UTC cron expression and a named parameter-schema object. The manifest validates cron syntax, parameter kinds, defaults, and the rule that recurring jobs must have defaults for every parameter.

A one-shot job sets `cron: NONE`. Its parameters may require values when the job is scheduled.

## API path convention

SurrealDB API paths are absolute, so the leading slash remains required. The path after that slash is exactly the Distime ID:

- Command handler: `DEFINE API OVERWRITE "/<command-id>"`
- Subcommand handler: `DEFINE API OVERWRITE "/<subcommand-id>"`
- Autocomplete handler: `DEFINE API OVERWRITE "/<autocomplete-id>"`
- Component or modal handler: `DEFINE API OVERWRITE "/<component-or-modal-id>"`
- Event handler: `DEFINE API OVERWRITE "/<event-id>"`
- Job handler: `DEFINE API OVERWRITE "/<job-id>"`

There are no category prefixes, and the compiler rejects duplicate IDs and APIs that do not belong to the declaration that owns them.

API definitions stay beside their owning feature and must use `FOR post PERMISSIONS NONE`. API `COMMENT` is human documentation only; JSON policy comments are rejected.
