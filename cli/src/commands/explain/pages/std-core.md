# Response helpers

The response helpers in database/std/core.surql create the tagged result envelopes that the runtime understands. They return API response objects; they do not send Discord network requests from inside SurrealQL.

## Available helpers

| Helper | Behavior |
|---|---|
| fn::distime::reply($payload: any) -> object | Return a Discord message payload. |
| fn::distime::render($view: string, $rows: any) -> object | Render a named view with data rows. |
| fn::distime::modal($view: string, $values: object) -> object | Open a modal with concrete values for the modal's typed API route. |
| fn::distime::choices($choices: distime_choices) -> object | Return autocomplete choices (maximum 25). |
| fn::distime::none() -> object | Complete without a Discord message. |
| fn::distime::deny($status: distime_http_status, $message: string) -> object | Refuse and roll back the handler transaction. |
| fn::distime::refuse($status: distime_http_status, $message: string) -> object | Refuse while committing refusal-related state. |

The modal values are concrete route values, not a schema. Distime validates them against the modal API's typed path, stores them with the modal's state token, and later exposes them through native `$request.params`. Submitted text-input fields are parsed into `$request.context.fields`; the original Discord interaction is available at `$request.body.interaction`.

## Transaction verdict

Every tagged response includes tx: commit or tx: rollback. The runtime validates this marker. A missing or invalid verdict on a tagged response is an error and the invocation transaction is cancelled.

An ordinary untagged response body remains business data and commits implicitly. A business property named tx in untagged data is not a Distime transaction instruction. HTTP status codes alone do not decide commit or rollback.

Use deny() when writes made by the handler should disappear. Use refuse() when the refusal itself must persist, such as a cooldown bucket or attempt counter.

## Example

~~~surql
DEFINE API OVERWRITE "/ntc"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::reply({
            content: "The notice board is open.",
            ephemeral: true
        });
    };
~~~

This API belongs in a feature source that returns a declaration with `id: "ntc"`; API IDs are global and are never inferred from the feature folder.

Related: distime explain execute and distime explain api.
