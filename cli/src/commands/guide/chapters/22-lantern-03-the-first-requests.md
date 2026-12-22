# Chapter 3 — The First Requests

## The story

A queue forms outside the guild hall. Every adventurer asks the same question: “How much gold do I have?” The clerk answers patiently until the ink runs out.

The guild needs one clear request that every member can make for themselves.

## Objective

Declare a slash command and connect it to its executable API route.

## Workshop

Create commands/balance.json:

~~~json
{
  "description": "Show the guild balance"
}
~~~

The filename becomes the slash-command name: /balance. JSON describes the Discord-facing command. Its executable behavior lives in a SurrealDB API definition.

Create api/commands/balance.surql:

~~~surql
DEFINE API OVERWRITE "/commands/balance"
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

Validate and start the application:

~~~sh
distime lint
distime run
~~~

The runtime registers slash commands with the selected Discord guild.

## Working result

Invoking /balance produces the guild's first private response. The request travels through a Discord command declaration, a resolved API path, the shared database transaction, and a typed Distime reply.

## Challenge

Add a required string option called note to commands/balance.json. Inspect distime spec command and distime spec option for accepted fields. Then include ctx.options.note in the API response.

## Next chapter

The balance command works, but the treasurer still changes totals by hand. The guild needs reusable business logic and a clear transaction boundary.
