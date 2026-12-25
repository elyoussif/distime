-- Declaration helpers are pure value constructors. They do not write a registry
-- row or install a route; Distime consumes the returned tagged value.
DEFINE FUNCTION OVERWRITE fn::distime::declare::command(
    $id: distime_identifier,
    $spec: object
) -> object {
    RETURN {
        "$distime": "declaration",
        "kind": "command",
        "id": $id,
        "spec": $spec
    };
} COMMENT "Return a command declaration value.";

DEFINE FUNCTION OVERWRITE fn::distime::declare::view(
    $id: distime_identifier,
    $spec: object
) -> object {
    RETURN {
        "$distime": "declaration",
        "kind": "view",
        "id": $id,
        "spec": $spec
    };
} COMMENT "Return a view declaration value.";

DEFINE FUNCTION OVERWRITE fn::distime::declare::event(
    $id: distime_identifier,
    $filters: distime_event_filters
) -> object {
    RETURN {
        "$distime": "declaration",
        "kind": "event",
        "id": $id,
        "spec": $filters
    };
} COMMENT "Return a typed Gateway event declaration.";

DEFINE FUNCTION OVERWRITE fn::distime::declare::job(
    $id: distime_identifier,
    $meta: distime_job_meta
) -> object {
    RETURN {
        "$distime": "declaration",
        "kind": "job",
        "id": $id,
        "spec": $meta
    };
} COMMENT "Return a typed job declaration.";
