-- Test-only SurrealQL assertion helpers. Installed only by the simulator.

DEFINE FUNCTION OVERWRITE fn::distime::assert::that($condition: any, $message: string) -> bool {
    IF $condition != true { THROW $message; };
    RETURN true;
};
DEFINE FUNCTION OVERWRITE fn::distime::assert::equal($actual: any, $expected: any, $message: string) -> bool {
    IF $actual != $expected { THROW $message; };
    RETURN true;
};
DEFINE FUNCTION OVERWRITE fn::distime::assert::not_equal($actual: any, $expected: any, $message: string) -> bool {
    IF $actual = $expected { THROW $message; };
    RETURN true;
};
DEFINE FUNCTION OVERWRITE fn::distime::assert::is_true($actual: any, $message: string) -> bool {
    IF $actual != true { THROW $message; };
    RETURN true;
};
DEFINE FUNCTION OVERWRITE fn::distime::assert::is_false($actual: any, $message: string) -> bool {
    IF $actual != false { THROW $message; };
    RETURN true;
};
DEFINE FUNCTION OVERWRITE fn::distime::assert::is_none($actual: any, $message: string) -> bool {
    IF $actual != NONE { THROW $message; };
    RETURN true;
};
DEFINE FUNCTION OVERWRITE fn::distime::assert::not_none($actual: any, $message: string) -> bool {
    IF $actual = NONE { THROW $message; };
    RETURN true;
};
DEFINE FUNCTION OVERWRITE fn::distime::assert::count($actual: array<any>, $expected: int, $message: string) -> bool {
    IF array::len($actual) != $expected { THROW $message; };
    RETURN true;
};
DEFINE FUNCTION OVERWRITE fn::distime::assert::contains($actual: array<any>, $expected: any, $message: string) -> bool {
    IF array::contains($actual, $expected) = false { THROW $message; };
    RETURN true;
};
DEFINE FUNCTION OVERWRITE fn::distime::expect::error($actual: any, $fragment: string, $message: string) -> bool {
    IF $actual = NONE { THROW $message; };
    IF string::contains(<string>$actual, $fragment) = false { THROW $message; };
    RETURN true;
};
DEFINE FUNCTION OVERWRITE fn::distime::expect::no_error($actual: any, $message: string) -> bool {
    IF $actual != NONE { THROW $message; };
    RETURN true;
};
