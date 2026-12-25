# Chapter 4 — The Guild's Treasury

The treasurer is right. By the end of the week, the balance query has been copied into three handlers. One copy has already been changed to include a bonus; the others have not. Two members are now receiving different answers to the same question.

Mira returns to the reference library. `distime explain function` describes how SurrealQL functions provide reusable, typed behavior. She moves the query into the function the guild created earlier in `migrations/R__functions.surql`:

~~~surql
DEFINE FUNCTION OVERWRITE fn::guild::balance($user_id: distime_user_id) -> int {
    LET $member = (SELECT gold FROM guild_member WHERE user_id = $user_id)[0];
    RETURN $member.gold ?? 0;
};
~~~

The feature's API handler can now ask the function for the answer instead of knowing how the ledger is shaped. Update the handler in `commands/balance.surql` and keep the final command declaration in the same file:

~~~surql
DEFINE API OVERWRITE "/commands/balance"
    FOR post
    PERMISSIONS NONE
    THEN {
        LET $gold = fn::guild::balance($request.body.ctx.user_id);
        fn::distime::reply({
            content: "Your guild balance is " + <string>$gold + " gold.",
            ephemeral: true
        });
    };

RETURN fn::distime::declare::command("balance", {
    description: "Show the guild balance",
    options: []
});
~~~

The treasurer is relieved, but Mira notices a more serious problem in the purchase records. A courier retried a request after a slow connection, and the same sword was charged twice. She asks `distime explain execute` why this matters.

An API invocation is a database transaction. Its database work commits or rolls back according to the tagged response contract. A thrown database error rolls it back; helpers such as `fn::distime::deny()` and `fn::distime::refuse()` let a handler choose whether refusal-related writes should disappear or persist. But a Discord network request that happens after the transaction commits cannot be undone by rolling back the database.

That last distinction changes how Mira designs purchases. She gives each logical purchase a stable business key and protects it with a unique index. A retry with the same key must find or reject the existing purchase, not create another one. Messages that must be sent after the database commit will need a durable outbox record; the next courier problem will teach her why.

Run `distime lint` again, then invoke `/balance`. The same function now answers every caller, and the treasury has a rule for preventing duplicate purchases.
