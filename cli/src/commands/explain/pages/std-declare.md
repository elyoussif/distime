# Declaration values

Distime's declaration helpers are pure SurrealQL value constructors. They do not write a registry row or install an API route. The project loader consumes the returned value from each feature source.

Every feature file returns exactly one declaration as its final statement. The declaration kind and identifier must match its directory and file name.

## Commands

```surql
RETURN fn::distime::declare::command("buy", {
    description: "Buy an item",
    options: []
});
```

The command specification is validated and transformed by the manifest layer into the Discord application-command payload.

## Views

```surql
RETURN fn::distime::declare::view("shop", {
    type: "container",
    components: []
});
```

The view specification is validated by the view transformer. Component and modal API definitions may live in the same file.

## Gateway events

```surql
DEFINE API OVERWRITE "/events/message_create"
    FOR post
    PERMISSIONS NONE
    THEN {
        { status: 200, body: { "$distime": "none", "tx": "commit" } };
    };

RETURN fn::distime::declare::event("message_create", {
    ignore_bots: true,
    channels: ["12345678901234567"]
});
```

The second argument is typed as `distime_event_filters`. It defines `ignore_bots` and a list of Discord channel IDs. Invalid channel IDs are rejected by the standard-library type before the event can be installed.

## Jobs

```surql
DEFINE API OVERWRITE "/jobs/daily-report"
    FOR post
    PERMISSIONS NONE
    THEN {
        { status: 200, body: { "$distime": "none", "tx": "commit" } };
    };

RETURN fn::distime::declare::job("daily-report", {
    cron: "0 8 * * *",
    params: {
        channel: { type: "string", default: "general" }
    }
});
```

The second argument is typed as `distime_job_meta`. It contains an optional five-field UTC cron expression and a named parameter-schema object. The manifest layer validates cron syntax, parameter kinds, defaults, and the rule that recurring jobs must have defaults for every parameter.

A one-shot job sets `cron: NONE`. Its parameters may require values when the job is scheduled.

## File contract

- `commands/<name>.surql` returns a `command` declaration with ID `<name>`.
- `views/<name>.surql` returns a `view` declaration with ID `<name>`.
- `events/<event>.surql` returns an `event` declaration with ID `<event>` and defines exactly `/events/<event>`.
- `jobs/<job>.surql` returns a `job` declaration with ID `<job>` and defines exactly `/jobs/<job>`.

The API definitions remain in the feature source alongside their helper functions. Their `COMMENT` is documentation only; event filters and job scheduling metadata no longer need to be encoded as JSON inside a comment.

The command and view specs are passed through to their existing validators. Event and job declarations use explicit standard-library types at their SurrealQL function boundaries.
