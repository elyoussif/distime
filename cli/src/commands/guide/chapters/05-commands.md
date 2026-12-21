# Slash commands

A file in `systems/<system>/commands/` declares one chat-input slash command. The filename without `.json` becomes the command name. The JSON is mostly Discord's command registration payload, with a small set of Distime fields that describe how the interaction is handled.

## A command with an option and a handler

`commands/greet.json`:

```json
{
  "description": "Greet a member",
  "options": [
    {
      "name": "member",
      "description": "The member to greet",
      "type": "user",
      "required": true
    }
  ],
  "steps": [
    { "name": "greet_member" }
  ],
  "defer": "ephemeral"
}
```

The `description` and `options` become part of the Discord command definition. `steps` is Distime routing metadata: it tells the runtime which functions to execute. `defer` asks Distime to acknowledge the interaction before running the handler pipeline.

## Option values and resolved objects

Command option values are available under `$ctx.options`. A user option is represented by its Discord ID in `options`; resolved Discord entities are available under `$ctx.resolved` when the invocation includes them.

```surql
DEFINE FUNCTION OVERWRITE fn::greet_member($ctx: object) {
    LET $member_id = $ctx.options.member;
    RETURN {
        reply: {
            content: "Selected member: " + $member_id,
            ephemeral: true
        }
    };
};
```

Use the resolved object when you need details beyond the ID. Do not assume that every possible resolved field is present; its contents depend on the option types and the interaction payload.

Supported option type names include `string`, `integer`, `boolean`, `user`, `channel`, `role`, `mentionable`, `number`, and `attachment`. Distime converts these readable names to Discord's numeric values when it builds the registration payload. Required options are sorted before optional options.

## Subcommands and groups

A command can contain plain parameters or a subcommand tree at a given level; it cannot mix the two at that level. Put `steps`, `render`, and execution settings on the subcommand that actually runs. A root command containing subcommands should not also define root `steps`.

```json
{
  "description": "Administrative tools",
  "options": [
    {
      "name": "member",
      "description": "Member management",
      "type": "subcommand_group",
      "options": [
        {
          "name": "inspect",
          "description": "Inspect a member",
          "type": "subcommand",
          "options": [
            {
              "name": "user",
              "description": "The member to inspect",
              "type": "user",
              "required": true
            }
          ],
          "steps": [
            { "name": "inspect_member" }
          ]
        }
      ]
    }
  ]
}
```

If the file is `admin.json`, the route path is `admin/member/inspect`. Command and option names can contain hyphens; function names cannot.

## Defer and cooldown

A defer acknowledges an interaction before its functions run. Commands accept `ephemeral` or `public`. A subcommand group can provide a defer value inherited by its descendants; a subcommand can override it.

A cooldown is an object with a mode and duration in seconds:

```json
{
  "mode": "user",
  "time": 10
}
```

The supported modes are `user`, `channel`, and `guild`. Cooldowns live in runtime memory: they survive hot reload but not a process restart. They are useful for rate-shaping casual interactions, not as durable abuse-prevention state.

## Autocomplete

For `string`, `integer`, and `number` options, set `autocomplete` to a local function name:

```json
{
  "name": "query",
  "description": "Search for an item",
  "type": "string",
  "autocomplete": "search_items"
}
```

The function receives the text typed so far in `$ctx.input`. Return an array of `{ name, value }` objects. Values must be strings or numbers, and Distime sends at most 25 choices.

Autocomplete runs on a latency-sensitive interaction path. Keep it small: query efficiently, return only useful matches, and avoid doing work that belongs in the final command pipeline.

## Discord fields and Distime fields

Recognized Discord command fields pass through into the registration payload. Distime-specific fields such as `steps`, `render`, `defer`, and `cooldown` are extracted for runtime use and removed from the payload sent to Discord. This means Discord-native fields such as `nsfw` and `default_member_permissions` can still be used with Discord's expected values.

For the exact accepted keys, use `distime spec command` and `distime spec option`. For the compiled registration payload and route table, use `distime disasm`.
