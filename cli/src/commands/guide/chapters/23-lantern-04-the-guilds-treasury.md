# Chapter 4 — The Guild's Treasury

## The story

The treasurer discovers that several adventurers were charged twice for the same sword. A courier retried a request after a slow connection, and the ledger was updated again.

The guild cannot treat a network retry as a second purchase. It needs reusable operations, clear transaction boundaries, and a plan for idempotency.

## Objective

Move business logic into a SurrealQL function, call it from an API handler, and understand how the shared database transaction works.

## Workshop

Add a balance function to migrations/R__functions.surql:

~~~surql
DEFINE FUNCTION OVERWRITE fn::guild::balance($user_id: distime_user_id) -> int {
    LET $member = (SELECT gold FROM guild_member WHERE user_id = $user_id)[0];
    RETURN $member.gold ?? 0;
};
~~~

The function accepts a typed user ID and returns an integer. It does not need to know whether its caller is a slash command, event, or job.

Update api/commands/balance.surql:

~~~surql
DEFINE API OVERWRITE "/commands/balance"
    FOR post
    PERMISSIONS NONE
    THEN {
        LET $gold = fn::guild::balance($request.body.ctx.user_id);
        fn::distime::reply({
            content: "Your guild balance is " + <string>$gold + " gold.",
            ephemeral: true
        })
    };
~~~

There is one project database. Member records, function definitions, migration history, and outbox effects all belong to that database. The API invocation defines the transaction boundary.

A thrown database error rolls back the call. A tagged Distime response determines whether the API invocation commits or rolls back. A later Discord network failure cannot undo a database commit.

Idempotency is a business rule. Use stable operation identities and unique database constraints where retries must not repeat a purchase. Do not assume every new interaction is the same logical operation as a previous one.

## Working result

Run distime lint, then invoke /balance. The API now calls a reusable typed function instead of embedding its database query in the route body.

## Challenge

Design a purchase record with a unique operation key. Work out which writes must happen together when a member buys an item, and what a repeated request with the same key should do.

## Next chapter

The treasury's operations are clearer, but a number in a reply is not a marketplace. The guild commissions a board that turns its data into a readable view.
