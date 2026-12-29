-- Authoring builders. Feature builders return the same tagged declaration
-- values consumed by the manifest compiler; nested builders return ordinary
-- Discord component objects. The compiler remains the validation authority.

DEFINE FUNCTION OVERWRITE fn::distime::build::command($spec: object) -> object {
    RETURN fn::distime::declare::command($spec);
} COMMENT "Build a tagged command declaration value.";

DEFINE FUNCTION OVERWRITE fn::distime::build::view($spec: object) -> object {
    RETURN fn::distime::declare::view($spec);
} COMMENT "Build a tagged view declaration value.";

DEFINE FUNCTION OVERWRITE fn::distime::build::event($spec: distime_event_declaration) -> object {
    RETURN fn::distime::declare::event($spec);
} COMMENT "Build a typed Gateway event declaration value.";

DEFINE FUNCTION OVERWRITE fn::distime::build::job($spec: distime_job_declaration) -> object {
    RETURN fn::distime::declare::job($spec);
} COMMENT "Build a typed job declaration value.";

DEFINE FUNCTION OVERWRITE fn::distime::build::middleware($spec: distime_middleware) -> object {
    RETURN fn::distime::declare::middleware($spec);
} COMMENT "Build one typed route-middleware configuration value.";

DEFINE FUNCTION OVERWRITE fn::distime::build::text($content: string) -> object {
    RETURN { type: "text_display", content: $content };
} COMMENT "Build a text-display component.";

DEFINE FUNCTION OVERWRITE fn::distime::build::buttons($buttons: array) -> object {
    RETURN { type: "row", components: $buttons };
} COMMENT "Wrap button objects in their required action row.";

DEFINE FUNCTION OVERWRITE fn::distime::build::select($menu: object) -> object {
    RETURN { type: "row", components: [$menu] };
} COMMENT "Wrap a select menu in its required action row.";

DEFINE FUNCTION OVERWRITE fn::distime::build::raw($object: object) -> object {
    RETURN $object;
} COMMENT "Return a raw component object unchanged as an escape hatch.";
