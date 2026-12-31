# Chapter 08 — A Guild That Remembers

:::scene id=a-guild-that-remembers title="A Guild That Remembers"

The festival announcement is written into the Guild ledger, but the courier slips on the wet road. The database says the work happened; the town square says otherwise. A second courier takes the same message, unaware that the first one reached the bridge and turned back.

Edda refuses to mark the announcement as delivered merely because the ledger contains an intention. Mira refuses to erase the record and start again, because that would hide the fact that the first attempt happened. Tamsin wants the message sent before the festival committee meets.

:::dialogue speaker=steward mood=firm

The ledger can tell us what we committed to do. It cannot tell us that the world received it. Those are two different facts, and we need to keep them different.

:::

A database commit and a Discord network request cannot be one atomic operation. Record the intention to send a message in the same transaction as the business change, then let the runtime deliver it after commit through the durable outbox.

Give each logical announcement a stable idempotency key. The outbox can retry delivery, but delivery is at-least-once: a crash after Discord accepts a message and before Distime records success can still create ambiguity. Never promise exactly-once delivery.

The Guild's decision is not whether to make retries safe; that is part of the reliability of every route. The decision is what to tell people while delivery is pending, how to group the report, and who will follow up on an exhausted or ambiguous attempt.

:::dialogue speaker=mira mood=determined

Then we keep the promise where it belongs, and we tell the truth about the part we cannot control. If it needs another attempt, the Guild should be able to see that.

:::

The story verifier checks that the project resolves. It does not prove the handler's business behaviour or the live delivery path. Those guarantees need explicit tests against retries, duplicate effects, restarts, and failures.

:::objective id=make-announcements-durable title="Give the courier a ledger of promises" kind=project_valid

When the Guild records a business change that must send a Discord message, write a fn::distime::emit outbox effect in the same database transaction and give the logical announcement a stable idempotency key. Then run distime story verify. This check confirms the whole project resolves; it does not prove delivery behaviour, exactly-once delivery, or retry safety. Those require explicit tests of the real effect path.

:::

:::hint level=1

Create the business change and its outbox effect in the same database transaction. Sending afterward is not durable if the commit succeeds but the process crashes.

:::

:::hint level=2

Build the idempotency key from the logical announcement identity, not from a random value generated on each retry.

:::

Tamsin adds a column to the morning report for pending work and another for attempts that need a human review. The Guild has not made the road less muddy. It has made the promise easier to follow when the road is.

:::choice id=inspect-before-festival target=preparing-for-the-festival

Inspect the application before opening the festival gates.

:::

:::
