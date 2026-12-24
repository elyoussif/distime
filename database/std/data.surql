DEFINE FUNCTION OVERWRITE fn::distime::page($rows: array, $cursor: option<int>, $size: int) -> object {
    LET $at = $cursor ?? 0;
    LET $slice = array::slice($rows, $at, $size);
    RETURN {
        rows: $slice,
        cursor: $at,
        next: IF $at + $size < array::len($rows) THEN $at + $size ELSE NONE END,
        prev: IF $at > 0 THEN math::max([0, $at - $size]) ELSE NONE END,
        total: array::len($rows)
    };
} COMMENT "Offset pagination. Feed next/prev into component params.";

DEFINE FUNCTION OVERWRITE fn::distime::counter($table: string, $id: string, $field: string, $by: int) -> any {
    LET $rec = type::record($table, $id);
    LET $row = UPSERT $rec SET [$field] = ([$field] ?? 0) + $by RETURN AFTER;
    RETURN $row[$field];
} COMMENT "Atomic increment; creates the row if absent.";

DEFINE FUNCTION OVERWRITE fn::distime::snowflake($id: string) -> bool {
    RETURN string::len($id) >= 17 AND string::len($id) <= 20
        AND string::is_numeric($id);
} COMMENT "Validate an ID before it reaches a URL path.";
