# Gateway events and intents

Use `events.json` when a system should react to Discord Gateway events rather than a person invoking a slash command. The file maps event names to objects containing a `steps` array.

## Declare the events you need

`systems/moderation/events.json`:

```json
{
  "message_create": {
    "steps": [
      { "name": "inspect_message" }
    ]
  },
  "guild_member_add": {
    "steps": [
      { "name": "welcome_member" }
    ]
  }
}
```

Each declared event is routed through the same pipeline engine used by commands. Its function receives the event name in `$ctx.event` and the event payload in `$ctx.payload`. IDs such as `$ctx.user_id`, `$ctx.guild_id`, and `$ctx.channel_id` are available only when the event payload contains them.

Gateway payloads are event-specific. Do not write every event handler as though it has a member, message, or channel. Check the fields the particular event provides and treat absent values as optional.

## Intents are derived from event declarations

Distime derives the Gateway intent bitset from the event names declared by all loaded systems. You do not maintain an intent mask beside each event. During validation and startup, Distime can identify events that require privileged intents and warn when those permissions need to be enabled in the Discord Developer Portal.

Some intents require two steps: declaring the event in Distime and enabling the corresponding privileged intent for the Discord application. For message content, set the project option:

```sh
distime set message_content true
```

Then enable the Message Content intent for the application in the Developer Portal. Without both settings, message payload content may be empty.

## Events do not have interactions to answer

An event handler cannot use `reply` to answer an interaction, because Discord did not send an interaction. To send a message, return an outbound message object with a destination `channel`:

```surql
DEFINE FUNCTION OVERWRITE fn::announce_member_join($ctx: object) {
    RETURN {
        channel: $ctx.channel_id,
        content: "A new member joined."
    };
};
```

A pipeline may return an array of outbound message objects, each with its own channel. It can also render a message view with a `channel` destination. A modal is for an interaction and cannot be posted as an event response.

## Scope and load

Distime routes events within the one guild selected by `distime login`. Design event handlers around that guild rather than assuming this process is a general-purpose multi-guild event service.

The runtime uses bounded work queues. If a system's event lane is saturated, the runtime can shed queued work and log the number of dropped items. That is an overload signal, not a durable retry mechanism. Keep handlers efficient, watch the logs, and do not use the in-memory event path as the sole record of business-critical activity.

## Hot reload and privileged intents

Hot reload can update event handlers, but it cannot retroactively change the intent bitset of an already established Gateway session. If a newly declared event requires an intent that was not subscribed at boot, restart Distime so it can connect with the expanded intent set.
