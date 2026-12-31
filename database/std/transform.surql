-- Transformers accept existing component objects and return modified
-- objects. They do not mutate the caller's value or bypass compiler checks.

DEFINE FUNCTION OVERWRITE fn::distime::transform::each($component: object) -> object {
    RETURN object::extend($component, { each: true });
} COMMENT "Mark a root component for one rendered copy per result row.";
