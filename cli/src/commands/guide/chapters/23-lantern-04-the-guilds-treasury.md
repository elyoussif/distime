# Chapter 4 — The Guild's Treasury

## The story

The treasurer has discovered that several adventurers were charged twice for the same sword. A courier retried a request after a slow connection, and the ledger was updated again.

The guild cannot treat a network retry as a second purchase. It needs a clear boundary for its business operations and a plan for idempotency.

## Objective

Move database logic into a SurrealQL function, call it from an API handler, and understand why a function call is transactional while a multi-route workflow is not one giant transaction.

## Workshop

Keep the balance operation in R__functions.surql:

~~~surql
DEFINE FUNCTION OVERWRITE fn::guild::balance($user_id: distime_user_id) -> int {
    LET $member = (SELECT gold FROM guild_member WHERE user_id = $user_id)[0];
    RETURN $member.gold ?? 0;
};
~~~

The function accepts a typed user ID and returns an integer. It does not need to know whether the caller is a slash command, event, or job. That makes it useful as a reusable business operation.

Update the command API:

~~~surql
DEFINE API OVERWRITE "/guild/commands/balance"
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

The interaction request body contains ctx and interaction. The common ctx includes user_id, guild_id, channel_id, route, roles, and permissions. Route-specific data is nested under ctx.options, ctx.params, ctx.fields, or the corresponding event/job fields.

A normal function return commits that function call. A thrown error rolls it back. The API invocation's tagged response determines whether the invocation transaction commits or rolls back. A later Discord network failure cannot undo a database commit.

Idempotency is a separate business rule. Use stable operation identities and unique database constraints or stable outbox keys where retries must not repeat a side effect. Do not assume every new interaction is automatically the same logical operation as a previous one.

## Working result

Run distime lint, then invoke /balance. The API now calls a reusable typed function instead of embedding its database query in the route body.

## Challenge

Design a purchase record with a unique business operation key. Work out which writes must happen together when a member buys an item, and what a repeated request with the same key should do. Do not use an arbitrary user-supplied string as proof that a request is trusted.

## Next chapter

The treasury's operations are clearer, but a number in a reply is not a marketplace. The guild commissions a board that turns data into a readable view.
