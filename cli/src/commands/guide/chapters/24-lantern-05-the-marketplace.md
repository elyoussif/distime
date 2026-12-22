# Chapter 5 — The Marketplace

## The story

The guild's marketplace opens with a handwritten list taped to a barrel. Members can read it, but they cannot compare wares at a glance, and the smallest potion is hidden beneath a stack of notices.

The steward asks for a proper board: one layout, many rows, and interactive controls that lead back to executable handlers.

## Objective

Create a Discord view, return data for it from an API route, and learn how component IDs connect visible controls to executable routes.

## Workshop

Create views/marketplace.json:

~~~json
{
  "type": "container",
  "accent_color": "violet.9",
  "components": [
    { "type": "text_display", "content": "The Lantern Guild Marketplace" },
    { "type": "text_display", "content": "{name} — {price} gold", "each": true }
  ],
  "empty": "The stalls are quiet today."
}
~~~

A view is presentation. Its each component is repeated for every returned row. Keep query results and business calculations in SurrealQL; keep the component tree in JSON.

Create commands/marketplace.json:

~~~json
{
  "description": "Browse the guild marketplace",
  "render": "marketplace"
}
~~~

Create api/commands/marketplace.surql:

~~~surql
DEFINE API OVERWRITE "/commands/marketplace"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::render("marketplace", [
            { name: "Lantern oil", price: 5 },
            { name: "Traveler's map", price: 12 },
            { name: "Healing tonic", price: 20 }
        ])
    };
~~~

Buttons and selects use component IDs to resolve follow-up API routes. IDs occupy one application-wide namespace; they are not partitioned by feature folder. Inspect them with distime overview.

A modal is an interaction response. It cannot be posted as an ordinary channel message.

## Working result

Run distime lint, start the runtime, and invoke /marketplace. The guild sees one layout populated from the rows returned by the API handler.

## Challenge

Add an interactive component with a unique ID and define its matching route in api/components/. Make it refresh the marketplace. Then consider what should happen when an old message contains a component whose stored state has expired.

## Next chapter

The market is busy, but not every visitor is honest. Someone has been trying to enter the treasury after closing. The guild appoints a Town Watch.
