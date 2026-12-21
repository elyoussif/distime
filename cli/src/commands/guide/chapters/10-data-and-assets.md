# Data, migrations, and assets

Distime uses SurrealDB with the local SurrealKV engine for project persistence. Each system receives its own database scope inside the `distime` namespace, named for the system. That gives each system a clear place to own its tables and the functions that operate on them.

## Query from a function

A local function receives its route context as `$ctx`. Use it to read input, perform a query, and return data to the next pipeline step:

```surql
DEFINE FUNCTION OVERWRITE fn::read_member($ctx: object) {
    LET $member_id = $ctx.user_id;

    RETURN {
        member_id: $member_id,
        active: true
    };
};
```

A normal returned value can become `$ctx.data` for the next step. A published function is different: it receives typed arguments from its signature rather than the local route context.

## Versioned migrations

Put schema changes in `systems/<system>/migrations/` as `.surql` files. Versioned files have names such as `001_create_members.surql` and `002_add_member_status.surql`. Distime sorts them by filename and applies each versioned migration once.

```text
migrations/
├── 001_create_members.surql
├── 002_add_member_status.surql
└── R__functions.surql
```

Distime records the applied migration together with its SQL text. Once a versioned migration has run, do not edit it in place: a changed applied migration is treated as an error. Add a new versioned file for the next schema change.

Migrations that do not manage their own transaction are wrapped in a transaction when applied. A migration that contains its own transaction control runs as written and is recorded afterward.

## Repeatable migrations

A filename beginning with `R__` is repeatable. Distime runs it again when its SQL text changes, after versioned migrations. Repeatable files are useful for function definitions that you expect to edit while developing:

```surql
DEFINE FUNCTION OVERWRITE fn::welcome_member($ctx: object) {
    RETURN { reply: { content: "Welcome!", ephemeral: true } };
};
```

Use `DEFINE FUNCTION OVERWRITE` in a repeatable file so the stored definition is replaced. If a function is removed from the file, the stored database function is not automatically removed. Retire it explicitly in a new versioned migration using `REMOVE FUNCTION fn::<name>;`.

## Database boundaries

A function in `tickets` and a function in `economy` use different default database scopes. A system should own the tables it creates and migrates. If another system needs an operation over that data, expose a published function and call it through a remote step.

Separate database scopes help keep a project understandable, but they are not independent security sandboxes. All systems run in the same application process and use the shared Distime database connection.

## Assets are named, not arbitrary paths

Place uploadable files in the system's `assets/` directory. A view can refer to an asset by its literal name using the `asset` field. A message result can request attachments by asset name:

```surql
DEFINE FUNCTION OVERWRITE fn::send_guide_asset($ctx: object) {
    RETURN {
        reply: {
            content: "Here is the guide image.",
            attachments: ["guide.png"]
        }
    };
};
```

The asset must exist in that system's discovered `assets/` directory. Distime resolves the name against the asset list; a function cannot provide an arbitrary filesystem path. Asset references in views are literal names and are not interpolated dynamically.

## Backups are part of schema work

A successful local migration is not a backup strategy. Before applying schema changes to a bot with important data, take a backup and keep a tested restore path. Test migration behavior on a disposable database with `distime lint` and simulator cases before relying on it in the live project.

Use the database operations surface to inspect the live store:

```sh
distime db status
distime db migrations
distime db schema tickets
distime db backup backups/before-schema-change
```

`db status` summarizes every database under the `distime` namespace, including tables and migration health. `db migrations [system]` compares the files under `systems/<system>/migrations/` with the recorded ledger; a changed versioned migration is reported as drifted, a changed repeatable migration as pending, and a ledger row without a matching file as orphaned. `db schema <system>` lists the stored tables, fields, and indexes.

The backup is a portable SurrealQL export for each database plus a manifest. It includes database scopes even when their source system directory no longer exists. Stop the bot before `db status`, `migrations`, `schema`, `migrate`, or `backup`, which open the configured embedded store. `distime run` holds an exclusive advisory lock at `.distime/runtime.lock` from the start of boot; those maintenance commands acquire the same lock for their full operation. This coordinates Distime processes on supported local filesystems, but not external programs that ignore the lock. `restore` only creates a separate destination and does not modify the active store. Restore into a directory that does not exist yet:

```sh
distime db restore backups/before-schema-change --into data-restored
DATABASE=data-restored distime db status # inspect the restored store without switching config
```

Restore deliberately does not replace the configured store or rewrite configuration. Inspect the destination first, then switch explicitly with `distime set database data-restored` (or set `DATABASE` in the environment). A partial restore remains in its new destination for inspection; it never overwrites the current data directory.
