# Chapter 05 — The Marketplace

:::scene id=the-marketplace title="The Marketplace"

The marketplace opens in the courtyard. Its first notice is a handwritten list taped to a barrel: three wares, three prices, and a crowd of adventurers trying to read the same sheet at once.

Create views/marketplace.surql as a typed component tree. The view is presentation, not a query. A command can return rows to the named view, while the view controls how those rows are displayed.

The board can eventually become interactive with buttons, selects, and modals. Each interactive identifier must resolve to a real API route, and stored component state must be treated as expiring state rather than permanent truth.

:::objective id=open-the-marketplace-view title="Open a marketplace the whole Guild can read" kind=view config.name="marketplace"

Create views/marketplace.surql and return a typed fn::distime::declare::view declaration. Use the stable view name marketplace and give it a component tree that can render rows supplied by a command. Keep the view as presentation, not as a database query. Run distime story verify after the view resolves.

:::

:::choice id=start-town-watch target=the-town-watch effect=set_flag:marketplace_open:true

Give the Watch a reliable source of observed events.

:::

:::
