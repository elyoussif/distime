# Chapter 2 — The Guild Ledger

## The story

On the first morning, the steward finds three notes pinned to the door: one adventurer paid twice for a room, another has two different gold totals, and a third insists their name was never written down at all.

The guild has learned its first lesson: memory without structure becomes rumor.

## Objective

Create the guild's first durable table, use a semantic type for Discord user IDs, and understand how versioned and repeatable migrations differ.

## Workshop

Create systems/guild/migrations/V1__guild_ledger.surql:

~~~surql
DEFINE TABLE OVERWRITE guild_member SCHEMAFULL;
DEFINE FIELD OVERWRITE user_id ON guild_member TYPE distime_user_id;
DEFINE FIELD OVERWRITE gold ON guild_member TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE joined_at ON guild_member TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE guild_member_user ON guild_member FIELDS user_id UNIQUE;
~~~

The table stores one row for each member. The unique index prevents duplicate rows for the same Discord user ID. The standard library provides distime_user_id, a semantic type based on a constrained Discord snowflake string.

A regular migration such as V1__guild_ledger.surql is versioned. It runs once and becomes immutable after application. To evolve the schema later, add V2__...; do not rewrite the already-applied V1 file.

A repeatable migration begins with R__. It is intended for definitions that should be replaced when the file changes, such as functions:

~~~surql
DEFINE FUNCTION OVERWRITE fn::guild::balance($user_id: distime_user_id) -> int {
    LET $member = (SELECT gold FROM guild_member WHERE user_id = $user_id)[0];
    RETURN $member.gold ?? 0;
};
~~~

Save that function in R__functions.surql. Distime re-applies it when its contents change. Removing a function from the file does not remove the stored function; retire it explicitly in a later migration.

## Working result

Validate the schema and function against a throwaway in-memory SurrealDB instance:

~~~sh
distime lint
~~~

Lint does not modify the live database. The runtime applies migrations to the configured project database at startup.

## Challenge

Add a display_name field in a new versioned migration. Then add a helper function that returns a member's gold balance. Run lint before starting the bot.

## Next chapter

The ledger can remember a balance, but members need a way to ask for it. The guild hangs its first request board, and a slash command becomes the first doorway into the application.
