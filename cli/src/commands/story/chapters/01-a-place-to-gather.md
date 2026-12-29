# Chapter 01 — A Place to Gather

:::scene id=the-old-road title="The Road Beneath the Lantern"

By late afternoon, the old king's road descends into a quiet valley. Weathered milestones still bear a crown that ruled here generations ago. At the end of the road sits a small village gathered around a hall with a single lantern burning in daylight.

:::dialogue speaker=gatekeeper mood=welcoming

We were told someone might come. What should we call you, {player}? The Guild has been waiting for a hand willing to help.

:::

The Lantern Guild is more than a fantasy name: it is a model of a Discord guild, the community that gathers in one server. The hall is where people meet, the ledger remembers them, the market presents shared information, and the Watch observes what happens.

A playthrough belongs to a real Distime project. From a parent directory, create it with distime new lantern-guild, enter it, then begin with distime story begin --name <name>. The project root is where the Guild's features and local story save live.

:::choice id=walk-to-the-hall target=the-guild-hall effect=set_flag:met_mira:true

Follow the lantern toward the Guild hall.

:::

:::choice id=climb-to-watchtower target=the-watchtower effect=set_flag:met_orin:true

Take the steep path to the old watchtower.

:::

:::

:::scene id=the-guild-hall title="A Place to Gather"

The hall smells of rain-soaked timber and lamp oil. Mira, the Guild's young keeper, is trying to organize three open ledgers while scraps of paper slide across the table.

:::dialogue speaker=mira mood=earnest

We don't need a grand system tonight. We need a door that opens, a voice that answers when someone knocks, and somewhere to remember who came through the gate.

:::

The generated Distime project gives the Guild one application root and one database. Commands, views, Gateway events, and jobs own their behavior in commands/, views/, events/, and jobs/; shared schema and reusable functions belong in migrations/. A feature keeps its declaration and API handler together.

:::choice id=offer-mira-help target=the-first-light effect=set_flag:trusted_mira:true

Offer to help Mira organize the Guild's records.

:::

:::choice id=ask-about-old-kingdom target=the-first-light effect=set_flag:asked_about_history:true

Ask Mira why the old kingdom abandoned the valley.

:::

:::

:::scene id=the-watchtower title="The Watch Above the Village"

The watchtower leans over the valley. Orin, its last keeper, is repairing a lantern whose glass has gone cloudy. He looks surprised to see anyone make the climb.

:::dialogue speaker=orin mood=reflective

The watch used to see everything from up here. These days, we notice trouble only after it has already passed through the village.

:::

An old map on the wall shows roads leading from the village to the capital. Several routes have been crossed out, but the tower itself is still marked as a place where records were kept.

:::choice id=repair-watchtower-lantern target=the-first-light effect=set_flag:helped_orin:true

Help Orin repair the watchtower lantern.

:::

:::choice id=question-orin-history target=the-first-light effect=set_flag:asked_about_history:true

Ask Orin what happened to the old kingdom.

:::

:::

:::scene id=the-first-light title="A Village Waking Up"

Morning finds the village under a pale gold sky. People you met yesterday have gathered outside the hall. A cluster of unfamiliar invitations has appeared on the noticeboard overnight.

:::when flag=trusted_mira value=true

Mira brings you a half-written ledger. She seems relieved that someone finally offered to help.

:::

:::when flag=helped_orin value=true

Orin leaves a small brass key beside your cup. It opens the watchtower's old record cabinet; he trusts you with it after you helped repair the lantern.

:::

:::when flag=asked_about_history value=true

Mira and Orin agree on one thing: the old kingdom did not fall in a single battle. Its records were scattered over years of conflict, and the valley slowly forgot the part it once played.

:::

:::dialogue speaker=mira mood=thoughtful

We could guess what they mean, or we could start by noticing what is actually happening.

:::

:::choice id=join-the-watch target=the-watchhouse effect=set_flag:joined_watch:true

Join the Watch and begin with evidence.

:::

:::choice id=visit-the-market target=the-market effect=set_flag:visited_market:true

Visit the market and trace the invitations.

:::

:::
