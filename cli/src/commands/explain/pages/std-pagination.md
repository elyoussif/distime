# fn::distime::page

~~~surql
fn::distime::page($rows: array, $cursor: option<int>, $size: int) -> object
~~~

The helper slices an array already loaded by the caller. Its result contains rows, cursor, next, prev, and total.

| Field | Meaning |
|---|---|
| rows | The slice for this page. |
| cursor | The offset used for this page. |
| next | The next offset, or NONE when there is no next page. |
| prev | The previous offset, or NONE on the first page. |
| total | The total number of supplied rows. |

It uses offset pagination, not an opaque cursor token. Feed next or prev into the next call. It does not query the database, sort records, or choose a stable ordering for you; do those operations before calling it.

The current helper does not enforce an application-specific maximum page size. Use a non-negative offset and a positive size, and bound the size in your own API contract.

Related: distime explain std data and distime explain render.
