# Chapter 09 — Preparing for the Festival

:::scene id=preparing-for-the-festival title="Preparing for the Festival"

The festival lanterns are ready. The Guild hall is full, the marketplace is stocked, the Town Watch has taken its place, and the courier knows which promises still need delivering. Beyond the bridge, people from Morrowfen are beginning to arrive. A few traders from Bellharbor have brought questions about the old road tolls.

The village is not waiting for a perfect application. It is waiting for a Guild that knows what it can safely promise. Sera wants the Watch to show its coverage honestly. Tamsin wants the morning report to name unfinished work. Joren wants the Guild to explain what it keeps and why. Bram wants the gates open before the weather turns.

:::dialogue speaker=captain mood=focused

Before we open the gates, tell me what we can see, what we cannot see, and what we do when something fails. I would rather have an honest gap than a confident report that hides one.

:::

Run distime lint, distime test, and distime doctor. Use distime overview to inspect the application and distime disasm to inspect resolved routes and handlers.

Before maintenance, stop the runtime and create a backup with distime database backup backups/before-festival. Keep the token and .distime/ configuration private, confirm required Discord intents and permissions, and use persistent storage for the configured database path.

Start the application with distime run. While the festival is underway, inspect distime status, distime jobs list, and distime tail. Check the runtime's reported coverage and backlog rather than assuming that a successful process start means every Discord signal is available.

This version does not provide immutable artifact packaging or deployment promotion; do not build a release process around commands that do not exist. A careful operator should know what the current tool can verify and what still needs a separate operational process.

:::choice id=open-the-gates target=the-kingdom-remembers effect=set_flag:opened_carefully:true

Open the gates with the checks and records you have prepared.

:::

:::choice id=rush-the-festival target=the-festival-with-blind-spots effect=set_flag:rushed_festival:true

Open immediately and accept the gaps in the Watch's readiness.

:::

:::choice id=stay-after-the-festival target=after-the-festival effect=set_flag:opened_carefully:true

Open with the checks complete, then stay to reconnect the roads beyond Hearthvale.

:::

:::

:::scene id=the-kingdom-remembers title="The Watch That Remembers"

The festival opens beneath a line of steady lanterns. Morrowfen's carts reach the square before the rain. Bellharbor's traders find the new board and leave their toll questions for the Guild to answer in daylight. The Watch does not solve every mystery, but it can show where its information came from and where its view is incomplete.

The Guild has more than a hall and a name now: it has a durable ledger, a command members can use, shared database behaviour, a marketplace view, an audit observer, scheduled work, and a durable path for announcements. The Audit Chronicle is the first working foundation of the Lantern Watch. The AutoMod Observatory, fuller Invitation Watch, Incident Ledger, and Watchtower are the next connected surfaces to assemble.

:::when flag=kept_chronicle value=true

The chronicle you chose to keep gives the Watch an evidence trail it can revisit. Orin leaves the conflicting timestamps in the record, with a note that the source has not yet been found.

:::

:::when flag=tracked_invites value=true

The invitations you preserved give the future Invitation Watch a second evidence trail to compare. Tavi keeps the public note free of private recipients and offers to help compare the next batch.

:::

:::when flag=private_balances value=true

You chose privacy as the default for member balances. Joren asks that the same care guide the Guild's other records.

:::

:::when flag=public_balances value=true

You chose a more public and transparent balance policy. Edda records the decision and its reason, so the policy remains visible rather than becoming an accidental default.

:::

:::when flag=centralized_balance value=true

The treasury now has one authoritative balance calculation. Tamsin says that the Guild can finally change a rule without chasing it through three forgotten copies.

:::

The Lantern Watch observes, records, correlates, explains, and notifies. It does not autonomously punish, ban, kick, timeout, or moderate. Discord's native controls remain authoritative. Every route keeps the same durable intake, deduplication, idempotency, recovery, provenance, and truthful health reporting; the story changes what the Guild chooses to emphasise, not whether its records can be trusted.

Mira looks toward the old road. "We have not rebuilt the whole kingdom," she says. "Maybe we shouldn't try to. We have built something that can remember what happened—and help us decide what to learn from it."

The festival has not solved the valley's history. It has given the Guild enough trust, tools, and honest records to ask the neighbours what they remember. Before the last lantern is lowered, a Bellharbor trader leaves a toll book on the Guild steps. The first page is marked with the same week as the final contradictory tower entries.

:::choice id=continue-to-the-roads target=after-the-festival

Carry the Watch beyond Hearthvale and compare the neighbours' records before the trail goes cold.

:::

:::

:::scene id=the-festival-with-blind-spots title="A Festival with Blind Spots" ending=true

The gates open before the Guild is ready. The festival still begins, and the people still arrive, but the Watch's own report cannot answer basic questions about coverage and pending work. One announcement remains unconfirmed, and the morning summary gives no clear indication of which tasks still need a person.

No one is blamed for a Discord outage or information the Guild was never allowed to receive. The gap is more ordinary: the Guild chose to skip checks that were available and opened without making its known limitations visible.

Mira does not throw away the work. She asks you to return to the checks, test the retry paths, and make the Watch's gaps visible before the next festival. The village can celebrate tonight and still admit that it was not ready to promise more.

:::
