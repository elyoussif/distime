# Chapter 6 — The Town Watch

A bell rings after midnight. The Town Watch finds a trail of suspicious messages and a member who has been removed from the guild's records. The captain wants important events recorded, but he does not want the bot reacting to every message written by another bot.

Mira knows the application can listen to Discord Gateway events. She asks `distime explain api` how event routes are discovered, then creates `api/events/message_create.surql`:

~~~surql
DEFINE API OVERWRITE "/events/message_create"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::none()
    }
    COMMENT '{"ignore_bots": true}';
~~~

Unlike a slash command, this event does not need a JSON command declaration. The API path and its location under `api/events/` tell Distime which Gateway event it handles. The JSON COMMENT is route metadata; here it tells the runtime to ignore bot-authored messages.

The captain asks whether the bot can read message text. Mira explains that Discord Gateway intents control which events and fields are available, and some intents are privileged. Distime derives the required intent set from the declared event routes, while the project's configuration and the Discord Developer Portal determine whether the bot is allowed to receive the privileged data. She runs `distime doctor` after connecting the bot and follows its guidance for any missing intent or setting.

The handler currently returns `fn::distime::none()`: the event is received, but no Discord response is sent. That is deliberate. The captain wants the route installed and understood before it is allowed to take action. For the next step, Mira studies `distime explain std guards` and learns to place permission and role checks on executable API routes rather than trusting a user-supplied field.

After `distime lint` succeeds and the required intent is enabled, the Town Watch can receive message-create events while ignoring bots. The captain finally puts away his notebook.

Then the quartermaster arrives, carrying a stack of reports. “The watch can react when something happens,” he says, “but who is going to prepare the morning inventory while we're asleep?”
