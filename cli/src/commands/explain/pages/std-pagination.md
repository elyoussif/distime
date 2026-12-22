# fn::distime::page

fn::distime::page($rows, $cursor, $size) returns an offset-pagination object for an array already loaded by the caller.

~~~surql
LET $page = fn::distime::page($rows, $cursor, $size);
RETURN $page;
~~~

The result contains rows (the current slice), cursor (the offset used), next (the next offset or NONE), prev (the previous offset or NONE), and total (the length of the supplied array).

The helper uses an offset, not an opaque cursor token. Feed next or prev into the next call. It does not query the database, sort records, or choose a stable ordering for you; perform those operations before calling it.

Use a non-negative offset and a positive page size. The current helper is intentionally small and does not enforce application-specific maximum page sizes, permissions, or stable ordering.

Related: distime explain render and distime explain std guards.
