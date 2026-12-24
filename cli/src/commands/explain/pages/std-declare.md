# Declaration values

Distime provides two pure SurrealQL constructors:

- `fn::distime::declare::command($id, $spec)`
- `fn::distime::declare::view($id, $spec)`

Each returns a tagged object with four fields:

```surql
{
    "$distime": "declaration",
    kind: "command", -- or "view"
    id: $id,
    spec: $spec
}
```

For example:

```surql
RETURN fn::distime::declare::command("hello", {
    description: "Say hello",
    options: []
});
```

These helpers only construct values. They do not create database records, install API endpoints, or register Discord resources. The feature source remains responsible for defining its executable `DEFINE API OVERWRITE` endpoint. The project loader will consume these tagged return values when the unified feature-source pipeline is enabled. Until then, existing JSON declarations and the `api/` source layout remain the active project input; adding a `RETURN` statement alone does not register a command or view.

The identifier and specification are deliberately passed through unchanged. The manifest layer owns command/view schema validation, identifier rules, route matching, and transformation into Discord payloads. This keeps the SurrealQL helper small and makes it impossible for a stale registry row to outlive the source file that declared it.
