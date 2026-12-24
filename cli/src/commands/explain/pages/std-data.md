# Data helpers

The data module provides small helpers for common data operations. They are deliberately not a query builder: the caller remains responsible for selecting, sorting, validating, and authorizing its data.

## fn::distime::page

~~~surql
fn::distime::page($rows: array, $cursor: option<int>, $size: int) -> object
~~~

This slices an array already loaded by the caller and returns rows, cursor, next, prev, and total. It uses offset pagination. It does not issue a database query, provide stable sorting, or enforce an application-specific maximum page size. Use a non-negative cursor and positive size.

## fn::distime::counter

~~~surql
fn::distime::counter($table: string, $id: string, $field: string, $by: int) -> int
~~~

This is a durable counter registry keyed by the application table name, record ID, and a logical counter name. The counter value is stored in Distime's `distime_counter` table; it does **not** mutate the application record named by the first three arguments. Calls to the same key increment the same value, while different keys remain independent. The UPSERT uses a fixed schema field, so the operation remains atomic without dynamically constructing SurrealQL field identifiers.

Use trusted, stable key components. Treat the `field` argument as a counter name (for example, `views` or `attempts`), not as a request-controlled database field path.

## fn::distime::snowflake

~~~surql
fn::distime::snowflake($id: string) -> bool
~~~

Returns whether a string has the shape of a Discord snowflake: 17 to 20 numeric characters. This is a shape check, not proof that the ID exists or that the bot can access the referenced Discord resource.

Related: distime explain std pagination and distime explain type.
