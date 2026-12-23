# Rendering views

A view is a JSON component tree under views/. Distime transforms readable component names into Discord payload values, resolves assets against the application's discovered assets, and produces the interaction or channel message.

An API handler can return the standard render response:

~~~surql
DEFINE API OVERWRITE "/commands/board"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::render("guild-board", [
            { title: "Treasury", detail: "The ledger is balanced." },
            { title: "Marketplace", detail: "The stalls are open." }
        ])
    };
~~~

A minimal view file could be:

~~~json
{
  "type": "container",
  "accent_color": "violet.9",
  "components": [
    { "type": "text_display", "content": "The guild notice board" },
    { "type": "text_display", "content": "{title}: {detail}", "each": true }
  ],
  "empty": "The notice board is quiet."
}
~~~

The array returned as rows is available to the view's each components. String interpolation reads fields from the current row. Keep row shaping in SurrealQL functions and presentation structure in the view.

Buttons and selects use component IDs to resolve follow-up API routes. Component IDs are project-wide and must meet the view transform's length and uniqueness rules. Their stored parameters and expiry policy are checked when a click arrives.

A modal is an interaction response; it cannot be posted as an ordinary channel message. View state is persisted before the runtime sends the message so that a button is not exposed before its route state exists.

Use `distime explain api` to understand the route contract and `distime overview` to inspect the resolved application.
