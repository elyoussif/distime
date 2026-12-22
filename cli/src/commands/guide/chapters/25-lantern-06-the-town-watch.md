# Chapter 6 — The Town Watch

## The story

A bell rings after midnight. The watch finds a trail of suspicious messages and a member who has been removed from the guild's records. The treasurer wants a record of important decisions, while the watch captain wants dangerous operations blocked before they begin.

## Objective

Declare a Gateway event API, understand how event metadata and intents are resolved, and use middleware for transactional business auditing and access control.

## Workshop

Events are discovered from API definitions under systems/guild/api/events/. A message-create handler uses the conventional path /guild/events/message_create.

~~~surql
DEFINE API OVERWRITE "/guild/events/message_create"
    FOR post
    MIDDLEWARE fn::distime::audit()
    PERMISSIONS NONE
    THEN {
        fn::distime::none()
    }
    COMMENT '{"ignore_bots": true}';
~~~

The JSON COMMENT metadata tells the resolver to ignore bot-authored messages. Event APIs receive ctx and event in the request body. The common ctx also contains route, system, user_id when the payload supplies an actor, roles, and permissions.

Distime derives Gateway intents from the event routes. Some intents are privileged and must also be enabled in the Discord Developer Portal. Message content additionally depends on the project's message_content setting.

The standard library provides permissions_any, permissions_all, roles_any, roles_all, owner_only, cooldown, and once middleware. Use permissions_any when one requested permission bit is enough and permissions_all when every bit is required. Missing actor or owner context must never be treated as authorization.

The audit middleware writes a business audit row inside the API transaction. If the handler transaction rolls back, that row rolls back too. It is not a separate, rollback-surviving invocation log.

## Working result

Run distime lint. The resolver recognizes the event API and its metadata, and the runtime derives the Gateway intent bitset from the event declaration. With the appropriate intent enabled in the Developer Portal, message-create events reach the handler.

## Challenge

Add a moderator-only API route using permissions_all. Decide which permission bits are necessary, and record successful business decisions through the transactional audit middleware. Test that a rejected operation leaves no business write behind.

## Next chapter

The watch can react when something happens, but the quartermaster still sends the daily inventory report by hand. The guild needs work that happens while everyone is asleep.
