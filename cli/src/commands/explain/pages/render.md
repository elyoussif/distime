# Rendering views

A view is a Discord component tree returned by a self-contained feature source under `views/`. Distime transforms readable component names into Discord payload values, resolves assets against the application's discovered assets, and produces the interaction or channel message.

A view file can define its interactive component and modal APIs in the same source, then return its view tree:

~~~surql
DEFINE API OVERWRITE "/components/abc"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::reply({ content: "The button was pressed." });
    };

RETURN fn::distime::declare::view("notice-board", {
    type: "container",
    accent_color: "violet.9",
    components: [
        { type: "text_display", content: "The guild notice board" },
        {
            type: "button",
            id: "abc",
            style: "primary",
            label: "Acknowledge"
        }
    ]
});
~~~

The `declare::view` helper returns a typed declaration value. The existing view transformer validates the component tree, turns readable component types/styles into Discord payload values, checks the component IDs, and resolves any `attachment://` assets. A view API path must match an interactive component or modal ID harvested from its returned spec.

An API handler can return the standard render response from a command route:

~~~surql
DEFINE API OVERWRITE "/commands/board"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::render("guild-board", [
            { title: "Treasury", detail: "The ledger is balanced." },
            { title: "Marketplace", detail: "The stalls are open." }
        ]);
    };

RETURN fn::distime::declare::command("board", {
    description: "Open the guild board",
    options: []
});
~~~

The array returned as rows is available to the view's `each` components. String interpolation reads fields from the current row. Keep row shaping in SurrealQL functions and presentation structure in the view.

Buttons and selects use component IDs to resolve follow-up API routes. Component IDs are project-wide and must meet the view transform's length and uniqueness rules. Their stored parameters and expiry policy are checked when a click arrives.

A modal is an interaction response; it cannot be posted as an ordinary channel message. View state is persisted before the runtime sends the message so that a button is not exposed before its route state exists.

Use `distime explain api` to understand the route contract and `distime overview` to inspect the resolved application.
