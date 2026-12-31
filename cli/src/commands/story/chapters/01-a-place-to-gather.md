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

:::choice id=inspect-the-ledger-room target=the-ledger-room

Ask Edda to show you the pages the Guild cannot reconcile.

:::

:::choice id=ask-ilyan-to-compare-histories target=the-crown-fragment

Ask the chronicler to compare the Crown account with the village copies.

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

:::choice id=study-the-signal-ledger target=the-signal-ledger

Ask Orin to open the ledger of the last signal keepers.

:::

:::

:::scene id=the-ledger-room title="The Ledger Room"

Edda takes you to a narrow room behind the hall. Its shelves hold duplicate account books, road notices, and scraps that were never entered into the official ledger. She has marked a page where a name was crossed out so carefully that the paper is almost torn.

:::dialogue speaker=steward mood=guarded

I can copy the page exactly as it is, or I can make the missing entry impossible to mistake for a complete record. What I will not do is guess at the name and make the guess look old.

:::

One option preserves the surviving page without interpretation. The other makes the absence itself visible to whoever reads the copy later. Neither choice can restore what was removed.

:::choice id=copy-the-page-as-found target=the-first-light effect=set_flag:copied_ledger_page:true

Copy the page as it survives, including the crossed-out line.

:::

:::choice id=mark-the-ledger-gap target=the-first-light effect=set_flag:marked_ledger_gap:true

Mark the missing entry clearly and leave the name unresolved.

:::

:::

:::scene id=the-crown-fragment title="The Chronicler's Table"

Ilyan Rook has spread two damaged copies across a table near the old archive wall. The Crown Chronicle blames distant border lords for withholding warnings. A fragment copied by a market clerk says the capital had already stopped paying the road stations that were expected to carry those warnings.

The pages do not settle the argument. One was written after the court left Asterhold; the other has no date at all.

:::dialogue speaker=chronicler mood=curious

A source can be useful without being right about everything. Keep the claim, keep who made it, and keep the reason we doubt it. Then the next person can disagree with the evidence instead of arguing with our memory.

:::

Ilyan is willing to make a careful copy of either account. The choice will decide which question he follows first, not which version the Guild must believe.

:::choice id=copy-the-crown-account target=the-first-light effect=set_flag:read_crown_account:true

Copy the Crown Chronicle and preserve its accusation with its source.

:::

:::choice id=seek-the-market-copy target=the-first-light effect=set_flag:sought_market_account:true

Ask Ilyan to trace the older market copy before accepting the Crown's explanation.

:::

:::

:::scene id=the-signal-ledger title="The Last Signal Ledger"

Orin opens the cabinet with his mother's brass key. The ledger is not a list of victories or names. It is a record of road conditions, signal changes, and the times each tower acknowledged a message. Two entries contradict each other. A third has been rubbed nearly flat.

:::dialogue speaker=orin mood=troubled

I used to think the answer was hidden in the missing line. Now I think the missing line is only one part of it. If we make the rest look certain, we will lose the chance to understand what failed.

:::

The surviving entries can be copied with their disagreement intact, or marked as unreliable until another station's record can be found. The choice is not whether the past deserves to be remembered. It is how honestly the Guild should describe what it has.

:::choice id=preserve-conflicting-signal-times target=the-first-light effect=set_flag:preserved_signal_times:true

Preserve both signal times and make the contradiction visible.

:::

:::choice id=mark-signal-times-unverified target=the-first-light effect=set_flag:marked_signal_uncertain:true

Mark the times as unverified until another station can confirm them.

:::

:::

:::scene id=the-first-light title="A Village Waking Up"

Morning finds Hearthvale under a pale gold sky. The repaired lantern, if it was repaired, catches the first light. Sella has pinned a fresh notice to the board: several invitations arrived overnight, some bearing the same mark and some bearing none. Tavi Rill has brought a bundle of copies from the market. Nobody agrees on whether the notices are ordinary festival business or something that deserves attention.

:::when flag=met_mira value=true

Mira remembers that your first step into Hearthvale was through the Guild hall. She says the hall felt less like a home before someone arrived willing to lend a hand.

:::

:::when flag=met_orin value=true

Orin remembers that you climbed to the watchtower before you knew anyone in the hall. He says the view looks different once you know the people whose roads meet below it.

:::

:::when flag=trusted_mira value=true

Mira brings you the half-written ledger from the hall. She has left room beside each entry for a source and a correction, something she says she has been meaning to do for months. She looks relieved that the work no longer belongs to her alone.

:::

:::when flag=helped_orin value=true

Orin leaves a small brass key beside your cup. It opens the watchtower's old record cabinet. He trusts you with it after you helped repair the lantern, but asks you not to treat every old entry as an answer.

:::

:::when flag=asked_about_history value=true

Mira and Orin agree on one thing: the old kingdom did not fall in a single battle. Its records were scattered over years of conflict, and the valley slowly forgot the part it once played. They disagree about when the warning network stopped serving the people who depended on it.

:::

:::when flag=copied_ledger_page value=true

Edda keeps an exact copy of the damaged page. The crossed-out line remains visible, but the surviving copy does not explain who removed it.

:::

:::when flag=marked_ledger_gap value=true

The Guild's copy now labels the missing entry as missing. It is less satisfying than a recovered name, but nobody can mistake an empty space for proof.

:::

:::when flag=read_crown_account value=true

Ilyan's copy preserves the Crown Chronicle's claim that border lords withheld the warnings. He adds that the account was written after the court had already retreated.

:::

:::when flag=sought_market_account value=true

Ilyan begins tracing the market copy through Bellharbor's old books. Its earlier date may matter, but the fragment still does not explain who stopped the messages.

:::

:::when flag=preserved_signal_times value=true

Orin keeps both contradictory signal times in the record. The disagreement is now something another keeper can investigate, not a detail that must be silently corrected.

:::

:::when flag=marked_signal_uncertain value=true

The signal times are marked unverified rather than discarded. Orin leaves space for a second station's record if one can be found.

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
