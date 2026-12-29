# Chapter 01 — A Place to Gather

:::scene id=the-old-road title="The Road Beneath the Lantern"

By late afternoon, the old Crown Road descends into the Edrin valley. Its milestones are worn smooth by rain, but each still bears the shallow outline of a crown. The road is wider than the village needs. Grass grows through its centre, and the stone gutters that once carried stormwater are choked with leaves.

Ahead, Hearthvale has gathered itself among the lower terraces of a city that no longer exists. A workshop uses the walls of an old tax office. A house stands inside the shell of a public fountain. Beyond the rooftops, a signal tower watches over the valley with a dark lantern at its crown.

At the entrance, Sella Fen is mending a length of rope beside the gate. She looks at your boots, then at the road behind you. She does not ask which banner you served.

:::dialogue speaker=gatekeeper mood=welcoming

We were told someone might come. What should we call you, {player}? I'm Sella. The Guild has been waiting for a hand willing to help, though it has learned not to expect rescuers.

:::

Sella points out the Guild hall, the old tower, and the road that continues toward Bellharbor. The village is small enough that everyone knows when a stranger arrives, but not so small that everyone agrees about what should happen next.

The Lantern Guild is more than a fantasy name: it is a model of a Discord guild, the community that gathers in one server. The hall is where people meet, the ledger remembers them, the market presents shared information, and the Watch observes what happens. A playthrough belongs to a real Distime project. From a parent directory, create it with distime new lantern-guild, enter it, then begin with distime story begin --name <name>. The project root is where the Guild's features and local story save live.

:::choice id=walk-to-the-hall target=the-guild-hall effect=set_flag:met_mira:true

Follow the lantern toward the Guild hall.

:::

:::choice id=climb-to-watchtower target=the-watchtower effect=set_flag:met_orin:true

Take the steep path to the old watchtower.

:::

:::

:::scene id=the-guild-hall title="A Place to Gather"

The hall was built into a public wayhouse long before the Guild had a name. Its beams are newer than its foundations. One lintel carries a worn inscription from the Lantern Compact:

> Keep the road open. Keep the warning honest. Keep a copy where the people can question it.

Mira Vale is trying to organise three open ledgers while scraps of paper slide across the table. A volunteer is waiting for a roof repair, the market wants a place to post notices, and two neighbours have arrived with different accounts of the same missing supply crate. Mira listens to both, but she has not slept enough to make the disagreement easier.

:::dialogue speaker=mira mood=earnest

We don't need a grand system tonight. We need a door that opens, a voice that answers when someone knocks, and somewhere to remember who came through the gate. If we cannot keep a small promise, we have no business making a bigger one.

:::

The generated Distime project gives the Guild one application root and one database. Commands, views, Gateway events, and jobs own their behaviour in commands/, views/, events/, and jobs/; shared schema and reusable functions belong in migrations/. A feature keeps its declaration and API handler together.

Mira admits that she has been trying to keep every record herself. Edda Marr has offered to help, but Mira worries that asking for help will turn the hall into another office with rules no one understands. Sella says nothing from the doorway; she has heard that worry before.

:::choice id=offer-mira-help target=the-first-light effect=set_flag:trusted_mira:true

Offer to help Mira organise the Guild's records.

:::

:::choice id=ask-about-old-kingdom target=the-first-light effect=set_flag:asked_about_history:true

Ask Mira why the old kingdom abandoned the valley.

:::

:::

:::scene id=the-watchtower title="The Watch Above the Village"

The watchtower leans over the valley, its upper stairs worn into shallow bowls by generations of boots. Orin Hale is repairing a lantern whose glass has gone cloudy. Three brass shutters sit open around the flame, but one is bent inward. He has laid the mechanism's pieces in a neat row.

:::dialogue speaker=orin mood=reflective

The watch used to see everything from up here. That was never the same as understanding everything. These days, we notice trouble only after it has already passed through the village.

:::

An old map on the wall shows roads leading from Asterhold to Morrowfen, Bellharbor, and Kestrel March. Small circles mark the relay towers. Some routes have been crossed out, but the tower itself is marked as a place where duplicate records were once kept.

Orin shows you two entries copied into the same ledger. One says the north road was closed before the river rose. The other says a courier crossed it after the closure. The marks are genuine; the times cannot both be right. He has not decided whether the mistake was made by a tired keeper, a broken clock, or someone who wanted the road remembered differently.

:::choice id=repair-watchtower-lantern target=the-first-light effect=set_flag:helped_orin:true

Help Orin repair the watchtower lantern.

:::

:::choice id=question-orin-history target=the-first-light effect=set_flag:asked_about_history:true

Ask Orin what happened to the old kingdom.

:::

:::

:::scene id=the-first-light title="A Village Waking Up"

Morning finds Hearthvale under a pale gold sky. The repaired lantern, if it was repaired, catches the first light. Sella has pinned a fresh notice to the board: several invitations arrived overnight, some bearing the same mark and some bearing none. Tavi Rill has brought a bundle of copies from the market. Nobody agrees on whether the notices are ordinary festival business or something that deserves attention.

:::when flag=trusted_mira value=true

Mira brings you the half-written ledger from the hall. She has left room beside each entry for a source and a correction, something she says she has been meaning to do for months. She looks relieved that the work no longer belongs to her alone.

:::

:::when flag=helped_orin value=true

Orin leaves a small brass key beside your cup. It opens the watchtower's old record cabinet. He trusts you with it after you helped repair the lantern, but asks you not to treat every old entry as an answer.

:::

:::when flag=asked_about_history value=true

Mira and Orin agree on one thing: the old kingdom did not fall in a single battle. Its records were scattered over years of conflict, and the valley slowly forgot the part it once played. They disagree about when the warning network stopped serving the people who depended on it.

:::

:::dialogue speaker=mira mood=thoughtful

We could guess what these notices mean, or we could start by noticing what is actually happening. The Guild needs both courage and a memory that can be questioned.

:::

The Town Watch is gathering below the tower. The market is gathering around the noticeboard. Neither group has the whole picture, and the village cannot afford to mistake a loud voice for a reliable one.

:::choice id=join-the-watch target=the-watchhouse effect=set_flag:joined_watch:true

Join the Watch and begin with evidence.

:::

:::choice id=visit-the-market target=the-market effect=set_flag:visited_market:true

Visit the market and trace the invitations.

:::

:::
