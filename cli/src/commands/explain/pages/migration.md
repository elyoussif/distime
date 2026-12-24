# Migrations

Migrations are the durable history of the application's database schema and SurrealQL function definitions. Distime applies migration files from the project's top-level migrations/ directory and records the applied source in one migration ledger in the same database.

## Versioned migrations

A regular .surql migration runs once. After it has been applied, its stored SQL is compared with the local source. Editing an applied versioned migration is rejected: write a new migration instead.

~~~text
migrations/
  V1__guild_ledger.surql
  V2__add_inventory.surql
  R__functions.surql
~~~

Files beginning with R__ are repeatable. Other .surql files are versioned and sorted before application.

## Repeatable migrations

A repeatable migration runs again when its source changes. It is useful for definitions that are intentionally replaced during development, especially functions.

~~~surql
DEFINE FUNCTION OVERWRITE fn::guild::balance($user_id: string) -> int {
    LET $member = (SELECT gold FROM guild_member WHERE user_id = $user_id)[0];
    RETURN $member.gold ?? 0;
};
~~~

Removing a definition from a repeatable file does not automatically remove the stored database object. Retire it explicitly with the appropriate REMOVE statement in a new migration.

distime lint uses an isolated in-memory database to validate standard-library bootstrap, project migrations, API definitions, and route resolution. distime run applies project migrations to the one configured application database at startup.

See distime explain DTM-5012 for the immutable-migration diagnostic.
