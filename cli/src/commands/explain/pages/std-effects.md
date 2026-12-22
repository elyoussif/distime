# Durable effects and the outbox

The effects standard library connects database transactions to work that must happen outside the database, such as Discord API calls and scheduled jobs.

fn::distime::emit(kind, payload, key) creates a distime_outbox row in the caller's transaction. Convenience functions such as fn::distime::discord::send() call emit() for you.

~~~surql
LET $effect = fn::distime::emit(
    "discord.message.create",
    { channel: "12345678901234567", content: "A reward was recorded." },
    "reward-notice:member-123"
);
RETURN $effect;
~~~

Pass a stable key when the business operation may be retried and the notification should have a stable identity. Omitting the key generates a random UUID; that is appropriate for intentionally distinct effects, not for deduplicating retries of the same logical operation.

The outbox row is committed atomically with the database work that created it. The dispatcher later leases pending work, attempts delivery, and records success or retry state. A process crash after commit does not erase the pending effect. Delivery is asynchronous and should be treated as at-least-once; handlers and receiving operations should be idempotent.

fn::distime::schedule(system, job, at, params, key) and fn::distime::schedule_in(system, job, delay, params, key) enqueue a job-scheduling effect. Supply a stable key when the same business operation may request the schedule more than once.

Related: distime explain std discord, distime explain std guards, and distime explain DTM-7003.
