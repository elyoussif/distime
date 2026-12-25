# Chapter 5 — The Marketplace

The Lantern Guild's marketplace opens in the courtyard. Its first notice is a handwritten list taped to a barrel: three wares, three prices, and a crowd of adventurers trying to read the same sheet at once.

The steward wants something clearer. Mira asks `distime explain render` how Distime separates presentation from the data that fills it. Then she creates `views/marketplace.surql`, returning the typed view declaration:

~~~surql
RETURN fn::distime::declare::view("marketplace", {
    type: "container",
    accent_color: "violet.9",
    components: [
        { type: "text_display", content: "The Lantern Guild Marketplace" },
        { type: "text_display", content: "{name} — {price} gold", each: true }
    ],
    empty: "The stalls are quiet today."
});
~~~

The view is a component tree, not a query. The first text component is shown once; the second is repeated for each row the API returns. Mira can change the layout without rewriting the database query, and the treasurer can change the query without rearranging the board.

Next create `commands/marketplace.surql`. It holds the command's API and its final declaration:

~~~surql
DEFINE API OVERWRITE "/commands/marketplace"
    FOR post
    PERMISSIONS NONE
    THEN {
        fn::distime::render("marketplace", [
            { name: "Lantern oil", price: 5 },
            { name: "Traveler's map", price: 12 },
            { name: "Healing tonic", price: 20 }
        ]);
    };

RETURN fn::distime::declare::command("marketplace", {
    description: "Browse the guild marketplace",
    options: []
});
~~~

The handler returns rows to the named view. Distime turns the view into the Discord component payload and sends the response. Run `distime lint`, start the runtime, and invoke `/marketplace`; the courtyard now has a board everyone can read.

A young adventurer points at the empty space beneath the wares. “Could I reserve one of these without asking the steward?” Mira sees the next problem. Buttons, selects, and modals can make the board interactive, but every interactive identifier must resolve to a real API route, and stored component state can expire.

She writes **buy** in her notebook and opens `distime explain api` again. The board is no longer just a list; soon it will become a doorway.
