# Durable effects and the outbox

The effects standard library connects database transactions to work that must happen outside the database, such as Discord API calls and scheduled jobs.

## Record an effect

~~~surql
fn::distime::emit($kind: distime_effect_kind, $payload: object, $key: option<string>) -> record<distime_outbox>
~~~

The helper creates a distime_outbox row in the caller's transaction. Convenience functions such as fn::distime::discord::send() create common message effects but use a generated key.

~~~surql
LET $effect = fn::distime::emit(
    "discord.message.create",
    { channel: "12345678901234567", content: "A reward was recorded." },
    "reward-notice:member-123"
);
RETURN $effect;
~~~

Pass a stable key when repeated attempts represent the same logical effect. The outbox key has a unique index. Reusing a key cannot create a second logical row; it causes a uniqueness failure that rolls back the caller's transaction.

The outbox row commits atomically with the database work that created it. The dispatcher leases pending work, attempts delivery, and records success or retry state. Delivery is asynchronous and at-least-once; design business operations to tolerate retries.

## Schedule a job

~~~surql
fn::distime::schedule($system: string, $job: string, $at: datetime, $values: object, $key: option<string>) -> record<distime_outbox>
fn::distime::schedule_in($system: string, $job: string, $delay: duration, $values: object, $key: option<string>) -> record<distime_outbox>
~~~

These helpers enqueue a scheduling effect inside the caller's transaction. They do not execute the job immediately. The named job API must exist in the target system. `$values` is a concrete object whose keys and types must match the job API's typed route segments; it is not a parameter schema. Recurring jobs have no invocation payload, so they must use a static API route.

Related: distime explain std discord, distime explain std middleware, and distime explain DTM-7003.
