-- Declaration helpers are pure value constructors. Each concept owns one
-- object argument, including its globally unique three-scalar identifier.
-- Distime consumes the returned tagged value; these helpers do not install routes.

DEFINE FUNCTION OVERWRITE fn::distime::declare::command($spec: object) -> object {
    RETURN {
        "$distime": "declaration",
        "kind": "command",
        "id": $spec.id,
        "spec": $spec
    };
} COMMENT "Return a command declaration value.";

DEFINE FUNCTION OVERWRITE fn::distime::declare::view($spec: object) -> object {
    RETURN {
        "$distime": "declaration",
        "kind": "view",
        "id": $spec.id,
        "spec": $spec
    };
} COMMENT "Return a view declaration value.";

DEFINE FUNCTION OVERWRITE fn::distime::declare::event($spec: distime_event_declaration) -> object {
    RETURN {
        "$distime": "declaration",
        "kind": "event",
        "id": $spec.id,
        "spec": $spec
    };
} COMMENT "Return a typed Gateway event declaration.";

DEFINE FUNCTION OVERWRITE fn::distime::declare::job($spec: distime_job_declaration) -> object {
    RETURN {
        "$distime": "declaration",
        "kind": "job",
        "id": $spec.id,
        "spec": $spec
    };
} COMMENT "Return a typed job declaration.";

DEFINE FUNCTION OVERWRITE fn::distime::declare::middleware($spec: distime_middleware) -> object {
    RETURN {
        "$distime": "middleware",
        "spec": $spec
    };
} COMMENT "Return a typed interaction middleware configuration value.";
