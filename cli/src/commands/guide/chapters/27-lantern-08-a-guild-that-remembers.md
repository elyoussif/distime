# Chapter 8 — A Guild That Remembers

## The story

A festival announcement is written into the guild ledger, but the courier carrying it slips on the wet road. The announcement never reaches the members. The ledger says the event happened; the town square says otherwise.

The guild needs a reliable bridge between committed database work and actions in Discord.

## Objective

Use the transactional outbox to record durable effects and understand why delivery happens after commit.

## Workshop

The standard library function fn::distime::emit(kind, payload, key) creates a distime_outbox row in the caller's transaction. Convenience functions such as fn::distime::discord::send() build common message effects for you, but emit() is the helper that accepts an explicit idempotency key.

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

The outbox row is written in the caller's transaction. If the API transaction rolls back, the effect is not delivered. If the transaction commits, the dispatcher leases the pending row, performs the Discord operation, and records the delivery state.

Use a stable key when multiple attempts represent the same logical effect. The outbox key has a unique index, so a duplicate key cannot create a second logical row. A new key means a new effect.

Delivery is at-least-once, not exactly-once. A process can crash after Discord accepts a request but before Distime records delivery. The runtime uses message nonce deduplication as a best-effort mitigation, but business handlers should still be idempotent.

This is deliberately different from sending a Discord request while a database transaction is open. The database cannot roll back a message that has already been sent.

## Working result

After the handler transaction commits, the outbox contains a pending effect. The runtime dispatcher eventually delivers it and records its status. If Discord is temporarily unavailable, the durable row remains available for retry.

## Challenge

Create a purchase confirmation effect using a stable key derived from the purchase record's ID. Trigger the same business operation twice and verify that your application does not create two purchase records or two distinct announcement rows.

## Next chapter

The guild has a ledger, treasury, marketplace, watch, scheduler, and durable courier. The festival is ready—but before the gates open, the guild must prepare for a real deployment.
