# SurrealDB APIs

A Distime API is a SurrealDB API definition that the runtime invokes inside the application's single database transaction. It is the executable handler for a resolved Discord route. JSON command and view files describe what Discord should display; API definitions describe what happens when those routes are invoked.

## The route convention

API source lives under the project root:

- api/commands/balance.surql → /commands/balance
- api/components/abc.surql → /components/abc
- api/modals/tkt.surql → /modals/tkt
- api/events/message_create.surql → /events/message_create
- api/jobs/daily-report.surql → /jobs/daily-report

The first directory beneath api/ determines the route kind. The API URL and source path must agree.

## The invocation contract

Every executable Distime API route must accept POST and declare PERMISSIONS NONE. Distime invokes the API internally through the application's database transaction; it is not a public HTTP endpoint exposed to arbitrary callers.

~~~surql
DEFINE API OVERWRITE "/commands/balance"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::reply({
            content: "The guild ledger is open.",
            ephemeral: true
        })
    };
~~~

OVERWRITE makes source installation repeatable. A route with no matching API definition is rejected during project resolution rather than silently becoming a no-op.

## Initial interaction acknowledgements

Discord requires an interaction's initial callback within three seconds. A command, component, or modal route may opt into an early acknowledgement through its API COMMENT metadata:

- `{"defer":"ephemeral"}` acknowledges with a private loading response.
- `{"defer":"public"}` acknowledges with a public loading response.
- `{"defer":"update"}` acknowledges a component interaction without creating a new message, so the handler can update the existing message.

Distime sends a configured defer before route state lookups and API execution. The setting is optional because Distime cannot infer whether the application intends a private response, a public response, or an update to an existing component message. Without a defer, the route itself must send its first response within the three-second deadline.

Autocomplete is different: Discord expects a choices callback, not a message or defer callback. Its handler has a two-second runtime budget to leave time for that response, and a timeout or overload returns an empty choices list.

## Metadata and execution are separate

The API body performs work and returns a response object. Distime uses its tagged response contract to decide whether to reply, render, deny, return autocomplete choices, or complete without a message. Runtime policy such as event filters and job metadata is currently read from API COMMENT metadata where supported.

A declaration helper such as fn::distime::declare::command(...) is not part of the installed standard library yet. Do not write project code against a proposed declaration API until that feature lands.

Run distime lint to validate migrations, API sources, conventional route paths, and the invocation contract. Use distime disasm and distime overview to inspect the application's resolved routes.

Related: distime explain execute, distime explain function, and distime explain DTM-2024.
