# Chapter 2 — The Guild Ledger

The next morning, the steward finds three more scraps on his desk. One adventurer paid twice for a room, another has two different gold totals, and a third insists their name was never written down. Mira recognizes the problem: the guild has a voice now, but its memory is still made of paper.

“Give us a ledger that refuses to contradict itself,” the steward says.

Before changing the database, Mira runs `distime explain migration`. It explains the rule she must follow: a versioned migration is a historical change and must not be rewritten after it has been applied; a repeatable migration is for definitions that should be replaced when their source changes.

Create `migrations/V1__guild_ledger.surql`:

~~~surql
DEFINE TABLE OVERWRITE guild_member SCHEMAFULL;
DEFINE FIELD OVERWRITE user_id ON guild_member TYPE distime_user_id;
DEFINE FIELD OVERWRITE gold ON guild_member TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE joined_at ON guild_member TYPE datetime DEFAULT time::now();
DEFINE INDEX OVERWRITE guild_member_user ON guild_member FIELDS user_id UNIQUE;
~~~

The unique index makes the promise concrete: one row per Discord user ID. The `distime_user_id` type also tells the database that this field stores a Discord user identifier, not an arbitrary string.

The steward asks for one reusable operation before the ledger is opened. Add this to `migrations/R__functions.surql`:

~~~surql
DEFINE FUNCTION OVERWRITE fn::guild::balance($user_id: distime_user_id) -> int {
    LET $member = (SELECT gold FROM guild_member WHERE user_id = $user_id)[0];
    RETURN $member.gold ?? 0;
};
~~~

A repeatable migration is a good home for a function like this. Distime reapplies it when its source changes. If the guild later needs a new column, however, add a new file such as `V2__member_display_name.surql`; do not edit V1 after it has run. Removing a function from a repeatable file also does not automatically delete the stored database definition, so retire definitions deliberately.

Before the steward trusts the ledger, run `distime lint`. Distime bootstraps its standard library and applies the project's migrations to an isolated in-memory database. It can catch a broken schema without touching the configured store.

The scraps are replaced by a real ledger. Mira smiles—until a queue of adventurers appears at the door asking the same question: “How much gold do I have?”
