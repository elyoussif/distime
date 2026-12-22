# Chapter 2 — The Guild Ledger

## The story

On the first morning, the steward finds three notes pinned to the door: one adventurer paid twice for a room, another has two different gold totals, and a third insists their name was never written down at all.

The guild has learned its first lesson: memory without structure becomes rumor.

## Objective

Create the first durable table in the application's shared database and learn the difference between versioned and repeatable migrations.

## Workshop

Create migrations/V1__guild_ledger.surql:

~~~surql
DEFINE TABLE OVERWRITE guild_member SCHEMAFULL;
DEFINE FIELD OVERWRITE user_id ON guild_member TYPE distime_user_id;
DEFINE FIELD OVERWRITE gold ON guild_member TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE joined_at ON guild_member TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE guild_member_user ON guild_member FIELDS user_id UNIQUE;
~~~

The table stores one row per member. Its unique index prevents duplicate rows for the same Discord user ID. Distime provides distime_user_id, a semantic type based on a constrained Discord snowflake string.

A regular migration such as V1__guild_ledger.surql is versioned. It runs once and becomes immutable after application. To evolve the schema later, add V2__...; do not rewrite a versioned file that already ran.

A repeatable migration begins with R__. It is useful for definitions that should be replaced when their source changes, such as functions:

~~~surql
DEFINE FUNCTION OVERWRITE fn::guild::balance($user_id: distime_user_id) -> int {
    LET $member = (SELECT gold FROM guild_member WHERE user_id = $user_id)[0];
    RETURN $member.gold ?? 0;
};
~~~

Save the function in migrations/R__functions.surql. Distime reapplies it when the file changes. Removing a definition from a repeatable migration does not automatically delete the stored database object; retire it explicitly in a later migration.

## Working result

Run distime lint. It executes the standard-library bootstrap and all application migrations against an isolated in-memory database. It does not modify the configured database.

## Challenge

Add a display_name field in a new versioned migration. Then update the balance function to return the value you need. Run lint before starting the bot.

## Next chapter

The ledger can remember a balance, but members need a way to ask for it. The guild hangs its first request board, and a slash command becomes the doorway into the application.
