# Chapter 6 — The Town Watch

A bell rings after midnight. The Town Watch finds a trail of suspicious messages and a member who has been removed from the guild's records. The captain wants important events recorded, but he does not want the bot reacting to every message written by another bot.

Mira knows the application can listen to Discord Gateway events. She asks `distime explain api` how observers are declared, then creates `events/message_create.surql`:

~~~surql
DEFINE API OVERWRITE "/events/message_create"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::none();
    };

RETURN fn::distime::declare::event("message_create", {
    ignore_bots: true
});
~~~

The event API and its typed declaration live together in `events/message_create.surql`. The declaration tells Distime which Gateway event to observe and carries its filters as typed data. The API COMMENT is documentation only; it does not hide runtime configuration in JSON.

The captain asks whether the bot can read message text. Mira explains that Discord Gateway intents control which events and fields are available, and some intents are privileged. Distime derives the required intent set from the declared event routes, while the project's configuration and the Discord Developer Portal determine whether the bot is allowed to receive the privileged data. She runs `distime doctor` after connecting the bot and follows its guidance for any missing intent or setting.

The handler currently returns `fn::distime::none()`: the event is received, but no Discord response is sent. That is deliberate. The captain wants the observer installed and understood before it is allowed to take action. Mira also explains that Discord remains the authority for permissions and AutoMod; Distime observes native events and records context rather than replacing Discord's controls.

After `distime lint` succeeds and the required intent is enabled, the Town Watch can receive message-create events while ignoring bots. The captain finally puts away his notebook.

Then the quartermaster arrives, carrying a stack of reports. “The watch can react when something happens,” he says, “but who is going to prepare the morning inventory while we're asleep?”
