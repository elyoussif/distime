# Chapter 09 — Preparing for the Festival

:::scene id=preparing-for-the-festival title="Preparing for the Festival"

The festival lanterns are ready. The guild hall is full, the marketplace is stocked, the Town Watch has taken its place, and the courier knows which promises still need delivering.

Run distime lint, distime test, and distime doctor. Use distime overview to inspect the application and distime disasm to inspect resolved routes and handlers.

Before maintenance, stop the runtime and create a backup with distime database backup backups/before-festival. Keep the token and .distime/ configuration private, confirm required Discord intents and permissions, and use persistent storage for the configured database path.

Start the application with distime run. While the festival is underway, inspect distime status, distime jobs list, and distime tail. This version does not provide immutable artifact packaging or deployment promotion; do not build a release process around commands that do not exist.

:::choice id=open-the-gates target=the-kingdom-remembers effect=set_flag:opened_carefully:true

Open the gates with the checks and records you have prepared.

:::

:::choice id=rush-the-festival target=the-festival-with-blind-spots effect=set_flag:rushed_festival:true

Open immediately and accept the gaps in the Watch's readiness.

:::

:::

:::scene id=the-kingdom-remembers title="The Watch That Remembers" ending=true

The festival opens beneath a line of steady lanterns. The Guild has more than a hall and a name now: it has a durable ledger, a command members can use, shared database behavior, a marketplace view, an audit observer, scheduled work, and a durable path for announcements.

:::when flag=kept_chronicle value=true

The chronicle you chose to keep gives the Watch an evidence trail it can revisit.

:::

:::when flag=tracked_invites value=true

The invitations you preserved give the future Invitation Watch a second evidence trail to compare.

:::

:::when flag=private_balances value=true

You chose privacy as the default for member balances.

:::

:::when flag=public_balances value=true

You chose a more public and transparent balance policy.

:::

The Audit Chronicle is the first working foundation of the Lantern Watch. The AutoMod Observatory, fuller Invitation Watch, Incident Ledger, and Watchtower can grow from here. They observe, correlate, explain, and notify; Discord's own moderation and permission controls remain authoritative.

Mira looks toward the old road. "We have not rebuilt the whole kingdom," she says. "But we have built something that can remember what happened—and help us decide what to learn from it."

:::

:::scene id=the-festival-with-blind-spots title="A Festival with Blind Spots" ending=true

The gates open before the Guild is ready. Some reports are missing, and the watchtower cannot explain every warning it receives. The ledger still remembers what was committed, but the people know that a working application is not the same as a reliable service.

Mira does not throw away the work. She asks you to return to the checks, test the retry paths, and make the Watch's gaps visible before the next festival.

:::
