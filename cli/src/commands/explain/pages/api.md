# SurrealDB APIs

A Distime API is a SurrealDB API definition that the runtime invokes inside a database transaction. It is the executable handler for a resolved Discord route. The command or view declaration describes what Discord should display; the API describes what happens when that route is invoked.

## The route convention

A route belongs to one system and one kind. Examples include /guild/commands/balance, /guild/components/abc, /guild/modals/tkt, /guild/events/message_create, and /guild/jobs/daily-report. The API source belongs under the matching system's api directory.

## The invocation contract

Every executable Distime API route must accept POST and declare PERMISSIONS NONE. Distime invokes the API internally through the selected database transaction; it is not a public HTTP server exposed to arbitrary callers.

~~~surql
DEFINE API OVERWRITE "/guild/commands/balance"
    FOR post
    PERMISSIONS NONE
    THEN {
        RETURN fn::distime::reply({
            content: "The guild ledger is open.",
            ephemeral: true
        });
    };
~~~

OVERWRITE makes source installation repeatable. A route with no matching API definition is rejected during project resolution rather than silently becoming a no-op.

## Metadata and execution are separate

The API body performs work and returns a response object. Distime uses its tagged response contract to decide whether to reply, render, deny, return autocomplete choices, or complete without a message. Runtime policy such as event filters and job metadata is currently read from API COMMENT metadata where supported.

A declaration helper such as fn::distime::declare::command(...) is not part of the installed standard library yet. Do not write project code against a proposed declaration API until that feature lands.

Run distime lint to validate migrations, API sources, conventional route paths, and the invocation contract. Use distime disasm and distime overview to inspect what the resolver found.

Related: distime explain execute, distime explain function, distime explain DTM-2024.
