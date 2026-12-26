# Chapter 3 — The First Requests

By noon, the guild hall is full. Every adventurer wants to know their balance, and the steward is answering the same question over and over. Mira suggests giving members a command they can use themselves.

“Make it simple,” the steward says. “One command, one answer. And don't let the command itself become the place where all the database logic lives.”

Create `commands/balance.surql`. The filename supplies the command name, so Discord will show `/balance`. Its three-scalar ID supplies the handler identity, independently of that public name:

~~~surql
DEFINE API OVERWRITE "/bal"
    FOR post
    PERMISSIONS NONE
    THEN {
        LET $member = (
            SELECT gold FROM guild_member
            WHERE user_id = $request.body.ctx.user_id
        )[0];
        LET $gold = $member.gold ?? 0;
        fn::distime::reply({
            content: "Your guild balance is " + <string>$gold + " gold.",
            ephemeral: true
        });
    };

RETURN fn::distime::declare::command({
    id: "bal",
    description: "Show the guild balance",
    options: []
});
~~~

Every executable Distime API accepts POST and declares `PERMISSIONS NONE`. It is invoked internally by the runtime inside the application's database transaction; it is not an open HTTP endpoint for strangers. The request context includes the interaction's `user_id`, so the handler can look up the caller without trusting a user ID typed into a command option.

Mira asks the steward to test the route before announcing it. Run `distime lint`; if the declaration and API path do not match, Distime reports the missing handler before the bot is started. Then run `distime run` and invoke `/balance` in Discord.

A private answer appears. The line outside the guild hall begins to shrink.

“Now,” says the treasurer, watching the steward celebrate, “we need this same balance calculation in the marketplace, the nightly report, and every other place that asks about gold. Let's not copy it three times.”
