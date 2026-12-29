# Chapter 08 — A Guild That Remembers

:::scene id=a-guild-that-remembers title="A Guild That Remembers"

The festival announcement is written into the Guild ledger, but the courier slips on the wet road. The database says the work happened; the town square says otherwise.

A database commit and a Discord network request cannot be one atomic operation. Record the intention to send a message in the same transaction as the business change, then let the runtime deliver it after commit through the durable outbox.

Give each logical announcement a stable idempotency key. The outbox can retry delivery, but delivery is at-least-once: a crash after Discord accepts a message and before Distime records success can still create ambiguity. Never promise exactly-once delivery.

The story verifier checks that the project resolves. It does not prove the handler's business behavior or the live delivery path. Those guarantees need explicit tests against retries, duplicate effects, restarts, and failures.

:::objective id=make-announcements-durable title="Give the courier a ledger of promises" kind=project_valid

When the Guild records a business change that must send a Discord message, write a fn::distime::emit outbox effect in the same database transaction and give the logical announcement a stable idempotency key. Then run distime story verify. This check confirms the whole project resolves; it does not prove delivery behavior, exactly-once delivery, or retry safety. Those require explicit tests of the real effect path.

:::

:::choice id=inspect-before-festival target=preparing-for-the-festival

Inspect the application before opening the festival gates.

:::

:::
