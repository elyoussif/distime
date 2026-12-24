# Data helpers

The data module provides small helpers for common data operations. They are deliberately not a query builder: the caller remains responsible for selecting, sorting, validating, and authorizing its data.

## fn::distime::page

~~~surql
fn::distime::page($rows: array, $cursor: option<int>, $size: int) -> object
~~~

This slices an array already loaded by the caller and returns rows, cursor, next, prev, and total. It uses offset pagination. It does not issue a database query, provide stable sorting, or enforce an application-specific maximum page size. Use a non-negative cursor and positive size.

## fn::distime::counter

~~~surql
fn::distime::counter($table: string, $id: string, $field: string, $by: int) -> any
~~~

The helper constructs a record ID, UPSERTs the record, and increments the selected field. It creates the record if absent and returns the updated field value. Use a trusted table, record ID, and field name; do not pass these identifiers directly from untrusted user input.

## fn::distime::snowflake

~~~surql
fn::distime::snowflake($id: string) -> bool
~~~

Returns whether a string has the shape of a Discord snowflake: 17 to 20 numeric characters. This is a shape check, not proof that the ID exists or that the bot can access the referenced Discord resource.

Related: distime explain std pagination and distime explain type.
