# Chapter 7 — The Adventurers' Desk

The quartermaster falls asleep over a stack of supply reports. Every morning, someone must count the provisions, check the treasury, and remind the guild which quests remain open. The work is predictable, but it cannot depend on a member remembering to ask for it.

Mira opens `distime explain std effects`. The scheduler helpers can record a job request as a durable effect, while recurring jobs are discovered from typed job declarations. The quartermaster only needs a report at the same time each morning, so Mira creates `jobs/daily-report.surql`:

~~~surql
DEFINE API OVERWRITE "/jobs/daily-report"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::none();
    };

RETURN fn::distime::declare::job("daily-report", {
    cron: "0 9 * * *",
    params: {}
});
~~~

The five cron fields are minute, hour, day, month, and weekday. This schedule asks for a run at 09:00 UTC each day. The job has no Discord interaction attached to it: no initiating user, no interaction token, and no reason to pretend it is a slash command. Its API can query the guild's records and enqueue any Discord messages it needs through the outbox.

Mira runs `distime lint`. The resolver checks the conventional API path, its POST and internal `PERMISSIONS NONE` invocation contract, and the typed cron expression before the runtime can register it. After starting the bot, she asks the steward to inspect the scheduler:

~~~sh
distime jobs list
distime status
distime tail
~~~

The live scheduler now shows the recurring job. The first report can be prepared without a person standing at the desk.

The quartermaster is not finished, though. “What happens if a report is due while the bot is offline? And what if the courier fails after the database has already recorded the result?” Mira turns back to `distime explain std effects`. A schedule can survive a restart, but the announcement itself needs a durable promise too.

The next morning, she will give the guild's courier a ledger of its own.
