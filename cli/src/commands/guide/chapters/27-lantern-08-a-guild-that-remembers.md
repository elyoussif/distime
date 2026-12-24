# Chapter 8 — A Guild That Remembers

The festival announcement is written into the guild ledger, but the courier slips on the wet road. The announcement never reaches the members. The ledger says the work happened; the town square says otherwise.

Mira realizes that a database commit and a Discord network request cannot be one atomic operation. She asks `distime explain std effects` how the outbox bridges that gap. The answer is simple: record the intention to send a message in the same database transaction as the business change, then let the runtime deliver it after commit.

The treasurer gives Mira a real announcement to deliver. She adds this to the API handler that records the festival opening:

~~~surql
LET $announcement = fn::distime::emit(
    "discord.message.create",
    {
        channel: "12345678901234567",
        content: "The Lantern Guild Festival begins at sunset."
    },
    "guild:festival-announcement:v1"
);
RETURN $announcement;
~~~

The outbox row is written in the caller's transaction. If that transaction rolls back, there is no announcement to send. If it commits, the dispatcher leases the pending row, performs the Discord operation, and records the result. If Discord is temporarily unavailable, the durable row remains available for retry.

Mira underlines the third argument. It is an idempotency key: a stable identity for this logical announcement. The outbox key has a unique index. Reusing a key does not create a second row; the uniqueness failure rolls back the caller's transaction. A different key means a different logical effect.

The steward asks whether this guarantees a message can never be duplicated. Mira refuses to promise that. Delivery is at-least-once: the process could crash after Discord accepts the message but before Distime records success. The runtime uses message nonce deduplication as a best-effort mitigation, but business operations still need stable identities and retry-safe behavior.

The courier returns with a receipt. This time, the guild ledger and the town square agree. The steward looks toward the festival gates: “We have a guild that remembers its promises. Now prove it can keep them when nobody is watching.”
