# Chapter 3 — The First Requests

## The story

A queue forms outside the guild hall. Every adventurer asks the same question: “How much gold do I have?” The clerk answers patiently until the ink runs out.

The guild needs one clear request that every member can make for themselves.

## Objective

Declare a slash command and connect it to its executable API route.

## Workshop

Create systems/guild/commands/balance.json:

~~~json
{
  "description": "Show the guild balance"
}
~~~

The filename becomes the slash-command name: /balance. JSON describes the Discord-facing command. The executable behavior is a SurrealDB API definition under the system's api/ directory.

Create systems/guild/api/commands/balance.surql:

~~~surql
DEFINE API OVERWRITE "/guild/commands/balance"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::reply({
            content: "The guild ledger is open.",
            ephemeral: true
        })
    };
~~~

Every Distime executable API route uses POST and PERMISSIONS NONE. Distime calls the API internally in a database transaction; it is not an arbitrary public HTTP endpoint.

Run the validator and start the runtime:

~~~sh
distime lint
distime doctor
distime run
~~~

## Working result

After the runtime registers the command with Discord, invoking /balance produces the guild's first private response. The request travels through a Discord command declaration, a resolved API path, a database transaction, and a typed Distime reply.

## Challenge

Add a required string option called note to the command definition. Inspect distime spec command and distime spec option for accepted fields. Then update the API handler to use the option from $request.body.ctx.options.note.

## Next chapter

The balance command works, but the treasurer still changes totals by hand. The guild needs a reusable operation that reads the ledger, validates its result, and makes the database transaction boundary clear.
