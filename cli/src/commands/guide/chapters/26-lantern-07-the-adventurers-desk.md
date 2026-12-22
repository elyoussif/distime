# Chapter 7 — The Adventurers' Desk

## The story

The quartermaster falls asleep over a stack of supply reports. Every morning, someone must count the provisions, check the treasury, and remind the guild which quests remain open.

The work is predictable. It should not depend on a member remembering to ask for it.

## Objective

Declare a recurring job through API metadata and learn how a one-shot scheduled job is enqueued through the durable effects system.

## Workshop

Jobs are discovered from API definitions under api/jobs/. A recurring job uses a conventional API path such as /jobs/daily-report and supplies cron metadata in its COMMENT:

~~~surql
DEFINE API OVERWRITE "/jobs/daily-report"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::none()
    }
    COMMENT '{"cron": "0 9 * * *"}';
~~~

Distime expects exactly five cron fields: minute, hour, day, month, and weekday. The scheduler interprets them in UTC. A recurring job's parameters must have defaults because no user is present to supply them when it fires.

A job request contains ctx and params. Its ctx identifies the job and configured guild, but there is no initiating user or interaction token. Return a non-interaction response or enqueue durable effects.

For a one-shot reminder, define a separate job API without a cron field. Declare its parameter contract in the JSON COMMENT:

~~~surql
DEFINE API OVERWRITE "/jobs/reminder"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::none()
    }
    COMMENT '{"params": {"member_id": {"type": "string"}}}';
~~~

A SurrealQL function can enqueue a future run:

~~~surql
LET $scheduled = fn::distime::schedule_in(
    "app",
    "reminder",
    1h,
    { member_id: "12345678901234567" },
    "guild:reminder:festival-member-123"
);
RETURN $scheduled;
~~~

The job name is global within the application route table. The scheduling helper records an effect; it does not execute the job immediately. The target API must exist before the scheduling effect is delivered.

Inspect the live scheduler with:

~~~sh
distime jobs list
distime status
distime tail
~~~

## Working result

After the recurring and one-shot job APIs are installed, the runtime can register the cron schedule and deliver the one-shot scheduling effect. Job retries use persisted state; make job operations idempotent.

## Challenge

Build a reminder handler that is safe to retry. Decide which database write needs a unique business key and which messages should be sent through the durable outbox.

## Next chapter

The report can now be prepared automatically, but a failed courier can still leave the town square without an announcement. The guild needs durable messages that remember their promise to be delivered.
