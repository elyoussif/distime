# Execution and transactions

Distime resolves a Discord-facing route to a SurrealDB API endpoint, then invokes that endpoint inside a database transaction. The API response—not its HTTP status—determines the Distime transaction verdict.

## Tagged response envelopes

The standard library provides helpers such as fn::distime::reply(payload), fn::distime::render(view, rows), fn::distime::modal(view, values), fn::distime::choices(choices), and fn::distime::none(). The deny(status, message) helper refuses and rolls back; refuse(status, message) refuses but commits refusal-related state.

The modal helper's object is concrete route values for the modal API, not a parameter schema. These helpers produce tagged $distime response envelopes. A tagged envelope must include an explicit tx verdict of commit or rollback. An invalid or incomplete tagged envelope is an error and the invocation transaction is cancelled.

## Business refusal versus exceptional failure

Use deny() when the refusal should leave no writes from the handler. Use refuse() when the refusal itself is meaningful state—for example, a cooldown bucket or an attempt counter that should persist.

An ordinary untagged API body remains ordinary data and commits implicitly. A business field named tx in that untagged data is not interpreted as a transaction instruction. HTTP 4xx and 5xx statuses alone do not force a rollback.

The invocation transaction covers database work performed by that API call. It does not make a later Discord network operation part of the same atomic commit. For durable Discord actions, record an outbox effect in the transaction and let the runtime deliver it after commit.

Related: distime explain api, distime explain std effects, and distime explain DTM-2001.
