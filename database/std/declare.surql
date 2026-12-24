-- Declaration helpers are pure value constructors. They do not write a registry
-- row or install a route; Distime consumes the returned tagged value.
DEFINE FUNCTION OVERWRITE fn::distime::declare::command(
    $id: string,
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
    $id: string,
    $spec: object
) -> object {
    RETURN {
        "$distime": "declaration",
        "kind": "view",
        "id": $id,
        "spec": $spec
    };
} COMMENT "Return a view declaration value.";
