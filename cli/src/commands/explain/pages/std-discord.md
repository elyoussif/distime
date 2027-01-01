# Discord action helpers

The standard library provides typed helpers for common Discord operations. These functions create durable outbox rows; they do not send network requests inside the SurrealQL function.

| Helper signature | Effect kind |
|---|---|
| discord::send(channel: distime_channel_id, content: distime_message_content) | discord.message.create |
| discord::edit(channel: distime_channel_id, message: distime_message_id, content: distime_message_content) | discord.message.edit |
| discord::delete(channel: distime_channel_id, message: distime_message_id) | discord.message.delete |
| discord::react(channel: distime_channel_id, message: distime_message_id, emoji: string) | discord.reaction.add |
| discord::role_add(member: distime_user_id, role: distime_role_id, reason: option<string>) | discord.member.role.add |
| discord::role_remove(member: distime_user_id, role: distime_role_id, reason: option<string>) | discord.member.role.remove |
| discord::timeout(member: distime_user_id, until: datetime, reason: option<string>) | discord.member.timeout |
| discord::kick(member: distime_user_id, reason: option<string>) | discord.member.kick |
| discord::ban(member: distime_user_id, reason: option<string>) | discord.member.ban |

All helpers return record<distime_outbox>. Their result identifies the outbox row; it is not a Discord message object or delivery receipt. The convenience helpers use a generated key. Use fn::distime::emit when your application needs to provide a stable idempotency key.

~~~surql
LET $effect = fn::distime::discord::send(
    "12345678901234567",
    "The Lantern Guild is now open."
);
RETURN $effect;
~~~

Outgoing messages suppress mention parsing by default. An explicit allowed_mentions policy is required when an application intentionally wants to notify users or roles.

Related: distime explain std effects and distime explain std audit.

## Receipts for event and job messages

The event/job outbound renderer can persist the Discord id of a newly-created channel message. Add a globally unique `receipt_key` to the outbound directive:

~~~surql
RETURN {
    channel: $channel,
    receipt_key: <string>$session_id,
    render: "drop",
    rows: $first_round
};
~~~

After Discord accepts the send, Distime stores the returned message id. A later job can read it with `fn::distime::discord::receipt($key)` and pass it as `message` to edit that same message:

~~~surql
LET $message = fn::distime::discord::receipt(<string>$session_id);
RETURN {
    channel: $channel,
    message: $message,
    render: "drop",
    rows: $next_round
};
~~~

The `message` field selects PATCH instead of POST. Do not provide `receipt_key` and `message` together. Receipt keys must be stable and unique per logical message; Distime uses a stable Discord nonce to reduce duplicate creation during retries, then persists the returned id. Delivery remains at-least-once, so this is not an exactly-once guarantee.
