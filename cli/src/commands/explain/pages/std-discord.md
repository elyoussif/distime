# Discord action helpers

The standard library provides typed helpers for common Discord operations. These helpers do not send network requests inside your SurrealQL function. They create durable outbox records that Distime's runtime dispatcher delivers after the surrounding transaction commits.

| Helper | Effect |
|---|---|
| fn::distime::discord::send(channel, content) | Create a channel message. |
| fn::distime::discord::edit(channel, message, content) | Edit a message. |
| fn::distime::discord::delete(channel, message) | Delete a message. |
| fn::distime::discord::react(channel, message, emoji) | Add a reaction. |
| fn::distime::discord::role_add(member, role, reason) | Add a role. |
| fn::distime::discord::role_remove(member, role, reason) | Remove a role. |
| fn::distime::discord::timeout(member, until, reason) | Time out a member. |
| fn::distime::discord::kick(member, reason) | Kick a member. |
| fn::distime::discord::ban(member, reason) | Ban a member. |

Arguments use semantic Discord ID types such as distime_channel_id, distime_message_id, and distime_user_id. Message content is constrained to 2,000 characters.

~~~surql
LET $effect = fn::distime::discord::send(
    "12345678901234567",
    "The Lantern Guild is now open."
);
RETURN $effect;
~~~

The returned value identifies the outbox record. It is not a Discord message object or a delivery receipt. Delivery can happen after the handler transaction commits.

Outgoing messages suppress mention parsing by default. An explicit allowed_mentions policy is required when an application intentionally wants to notify users or roles.

Related: distime explain std effects and distime explain execute.
