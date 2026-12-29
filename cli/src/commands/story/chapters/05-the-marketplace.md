# Chapter 05 — The Marketplace

:::scene id=the-marketplace title="The Marketplace"

The marketplace opens in the courtyard. Tavi has arranged a dozen notices on a barrel, but the crowd has made a wall of shoulders around the board. Someone at the back asks whether the ferry is running. Someone near the front wants the price of lamp oil. Three people are trying to read the same list at once.

Bram offers to build a larger board. Tavi points out that a larger board will not help if the information is still arranged for the person who wrote it rather than the person who needs it. Neri returns from the river road with an updated crossing report and nowhere to put it.

:::dialogue speaker=trader mood=practical

A market board is a promise: if someone walks over here, they should be able to find the thing they came to ask. We can make it pretty after we make it useful.

:::

:::dialogue speaker=builder mood=impatient

I can build a board that reaches the well. I cannot build one that tells a traveller which road is open. That part needs someone to decide what belongs on it.

:::

Create views/marketplace.surql as a typed component tree. The view is presentation, not a query. A command can return rows to the named view, while the view controls how those rows are displayed.

The first design has to serve more than one kind of visitor. A trader needs prices; a traveller needs route notices; a new member needs to know where to ask for help. The view should make shared information legible without pretending that it owns the data or the policy behind it.

The board can eventually become interactive with buttons, selects, and modals. Each interactive identifier must resolve to a real API route, and stored component state must be treated as expiring state rather than permanent truth.

:::objective id=open-the-marketplace-view title="Open a marketplace the whole Guild can read" kind=view config.name="marketplace"

Create views/marketplace.surql and return a typed fn::distime::build::view declaration. Use the stable view name marketplace and give it a component tree that can render rows supplied by a command. Keep the view as presentation, not as a database query. Run distime story verify after the view resolves.

:::

:::hint level=1

The view is a display tree, not the place to query `guild_member`. Have a command load the rows and pass them to `fn::distime::render`.

:::

:::hint level=2

Start with a `container` and a repeated text-display component. Use `{field}` interpolation for row values and provide a useful empty state.

:::

Tavi tests the board with someone who has never visited the courtyard before. Neri watches the visitor find the ferry notice without asking for help. Bram measures the space for the larger frame, but waits until the Guild has agreed what it should show.

:::dialogue speaker=scout mood=hopeful

The lower road is open until the next rain. Put that where people can see it, and I won't have to run back here every time a cart leaves.

:::

:::choice id=start-town-watch target=the-town-watch effect=set_flag:marketplace_open:true

Give the Watch a reliable source of observed events.

:::

:::
