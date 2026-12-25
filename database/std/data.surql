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

DEFINE TABLE OVERWRITE distime_counter SCHEMAFULL;
DEFINE FIELD OVERWRITE identity   ON distime_counter TYPE string;
DEFINE FIELD OVERWRITE table_name ON distime_counter TYPE string;
DEFINE FIELD OVERWRITE record_id  ON distime_counter TYPE string;
DEFINE FIELD OVERWRITE field_name ON distime_counter TYPE string;
DEFINE FIELD OVERWRITE value      ON distime_counter TYPE int DEFAULT 0;
DEFINE INDEX OVERWRITE distime_counter_identity ON distime_counter FIELDS identity UNIQUE;
DEFINE INDEX OVERWRITE distime_counter_target ON distime_counter FIELDS table_name, record_id, field_name UNIQUE;

DEFINE FUNCTION OVERWRITE fn::distime::counter(
    $table: string,
    $id: string,
    $field: string,
    $by: int
) -> int {
    LET $identity = crypto::md5($table + ":" + $id + ":" + $field);
    LET $row = UPSERT type::record("distime_counter", $identity)
        SET identity = $identity,
            table_name = $table,
            record_id = $id,
            field_name = $field,
            value = (value ?? 0) + $by
        RETURN AFTER;
    RETURN $row[0].value;
} COMMENT "Durable atomic counter keyed by application table, record ID, and logical field name; stored separately from application records.";

DEFINE FUNCTION OVERWRITE fn::distime::snowflake($id: string) -> bool {
    RETURN string::len($id) >= 17 AND string::len($id) <= 20
        AND string::is_numeric($id);
} COMMENT "Validate an ID before it reaches a URL path.";
