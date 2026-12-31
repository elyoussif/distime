# Chapter 10 — The Roads Remember

:::scene id=after-the-festival title="After the Last Lantern"

The festival is over, but the valley has not gone quiet. The stalls are being packed away, the last Morrowfen cart is waiting for a dry road, and a Bellharbor trader has left a book of toll disputes on the Guild steps. The Watch has made Hearthvale easier to understand. It has not yet repaired the relationships that the old kingdom left behind.

Mira has asked the Guild to choose one road to reopen first. Sella reminds her that a road is not only stone: it is the agreement between the people who use it. Orin brings the conflicting tower entries, while Tavi has two local records that may explain what the Crown Chronicle leaves out.

:::when flag=opened_carefully value=true

The Guild remembers that it opened after checking the work it could verify. The Watch's known gaps were named before the gates opened, and the people who arrived knew what the Guild could promise.

:::

:::dialogue speaker=mira mood=determined

We can build a board and call the valley connected. Or we can go and listen to the people who stopped trusting the road. I want us to do the second, even if it takes longer.

:::

:::dialogue speaker=gatekeeper mood=warm

A road remembers every cart that crossed it, but people remember who was waiting at the other end. Don't go looking for a kingdom to restore. Find out what the neighbours need from us now.

:::

Morrowfen remembers the storehouses. Bellharbor remembers the tolls and the ferries. Neither place has the same account of the Ash Years, and neither owes Hearthvale a clean answer.

:::choice id=visit-morrowfen target=the-granary-book

Take the eastern road and ask Morrowfen what the granary records remember.

:::

:::choice id=visit-bellharbor target=the-ferry-ledger

Follow the Edrin downstream and compare Bellharbor's ferry and toll books.

:::

:::

:::scene id=the-granary-book title="The Storehouse That Stayed Open"

The Morrowfen granary stands on raised stone above the marsh. Its outer wall is patched with different shades of brick, and a row of flood marks climbs the doorframe. Anwen Pell has kept its keys since her mother could no longer climb the stairs. She does not greet the Guild as an enemy, but she does not move aside for its insignia either.

Tavi recognises the old tally marks. During the Ash Years, Crown shipments were recorded in one book while village withdrawals were recorded in another. The books show that grain left the storehouse for the western road, but they do not say who decided which carts would leave first or what the order was meant to protect.

:::dialogue speaker=anwen mood=guarded

The Crown's book counted every sack that left. My mother's book counted the neighbours who came back with empty hands. If you copy only one, you can make the other disappear without burning a page.

:::

Anwen offers two kinds of evidence. A copy of the totals will help compare the shipments against Bellharbor's trade records, but it will not preserve the voices of the families who waited. A set of named testimonies would carry those memories, but some families do not want their names carried back to Asterhold.

:::choice id=copy-morrowfen-totals target=the-road-ledger effect=set_flag:preserved_morrowfen_totals:true

Copy the storehouse totals and keep the source book's dates beside them.

:::

:::choice id=record-morrowfen-testimony target=the-road-ledger effect=set_flag:preserved_morrowfen_testimony:true

Record the families' testimony only with their consent, leaving names out where they ask.

:::

:::

:::scene id=the-ferry-ledger title="The Ferry with Two Ledgers"

Bellharbor's lower quay is busy even in the rain. Tavi takes you to a narrow office above the ferry steps, where old toll books are kept in a chest that smells of river water. The clerk has already separated the public toll tables from the private merchant accounts.

The public ledger shows when tolls changed and which crossings were closed. A second book records cargo moved under Crown seals. The entries match some of the Morrowfen dates, but the destination column is missing from several pages. It is tempting to call that proof of a diversion. It is not proof of who ordered it or where every load went.

:::dialogue speaker=trader mood=serious

A toll book tells you what a crossing cost. A cargo book tells you what passed through. Neither one tells you who was hungry on the far bank. We have to put them beside each other, not pretend one can speak for all three.

:::

Tavi can copy the public toll schedule or ask the clerk to prepare a redacted comparison of the cargo totals. The private merchant names stay in Bellharbor unless their owners agree to share them.

:::choice id=preserve-ferry-tolls target=the-road-ledger effect=set_flag:preserved_bellharbor_tolls:true

Preserve the public toll changes and the dates of each crossing closure.

:::

:::choice id=preserve-cargo-ledger target=the-road-ledger effect=set_flag:preserved_bellharbor_cargo:true

Ask for a redacted cargo comparison without copying private merchant names.

:::

:::

:::scene id=the-road-ledger title="Two Accounts, One Road"

Back in Hearthvale, Edda lays the Morrowfen and Bellharbor copies beside the Crown Chronicle. The dates overlap. Some shipments match. Others do not. The books give the Guild a better sequence of events, but no single page explains why the signal towers received contradictory orders.

:::when flag=preserved_morrowfen_totals value=true

The Morrowfen totals show when the storehouse released grain toward the western road. They are useful for comparing the shipment dates, but they do not identify the people who chose the order.

:::

:::when flag=preserved_morrowfen_testimony value=true

The Morrowfen testimony records what families remember waiting for. Anwen has kept their names out of the shared copy where they asked, and the Guild must not restore those names from another source.

:::

:::when flag=preserved_bellharbor_tolls value=true

Bellharbor's public toll tables show when the crossings changed price or closed. They reveal the pressure on trade without exposing the private accounts of individual merchants.

:::

:::when flag=preserved_bellharbor_cargo value=true

The redacted cargo comparison lets the Guild test shipment dates against Morrowfen's totals. The merchant names remain with the people who own those accounts.

:::

:::dialogue speaker=chronicler mood=thoughtful

We have more than one account now, and that is not the same as having one answer. The Crown Chronicle was written after the retreat. The local books were kept by people who had to live with the decisions. Both deserve questions.

:::

Joren asks whether the Guild should publish a provisional timeline now or wait for Kestrel March's songs about the last signal keepers. Publishing will let the neighbours challenge the chronology in daylight, but a rushed summary may travel farther than its caveats. Waiting may preserve nuance, but it also leaves the Crown's version as the only account many people have heard.

:::choice id=publish-open-chronology target=the-watchtower-assembly effect=set_flag:published_provisional_timeline:true

Publish a provisional timeline with every source and uncertainty clearly labelled.

:::

:::choice id=ask-kestrel-for-song target=the-lamp-song

Ask Kestrel March what its signal-keeper songs remember before publishing.

:::

:::

:::scene id=the-lamp-song title="The Song Beneath the Tower"

Neri leads you west to Kestrel March. The quarry road climbs between dark pines and old stone markers. Maelin Thorne waits beside a low watch platform, where a small group has gathered for the evening song. She is one of the keepers of Kestrel's oral histories, though she insists that a song is not a ledger and should never be used as one.

Maelin sings of lamps going dark while a column crossed the ridge. One verse says the keepers hid the travellers from the road below. Another says the towers had already lost contact and the keepers were simply refusing orders they could no longer verify. The verses change from valley to valley.

:::dialogue speaker=maelin mood=solemn

My grandmother sang that the lamps went dark so the road could stay open. My neighbour's grandmother said the lamps were already broken. We sing both verses. The song kept the disagreement when the court's book did not.

:::

Orin asks which version is true. Maelin answers that the song is testimony to what the people needed to remember, not a timestamped report. She will let the Guild preserve the verse with its place and teller attached, but she will not let it be renamed an official signal record.

:::choice id=preserve-kestrel-song target=the-watchtower-assembly effect=set_flag:heard_kestrel_song:true

Preserve both verses as oral testimony, with Kestrel's source and uncertainty attached.

:::

:::choice id=leave-song-with-kestrel target=the-watchtower-assembly effect=set_flag:kept_kestrel_song_local:true

Leave the song with Kestrel and record only that a local account exists.

:::

:::

:::scene id=the-watchtower-assembly title="What the Lamps Can Tell Us"

The old watchtower is open late. Orin has laid the surviving signal entries across the table. Ilyan has placed the Crown Chronicle at one end and the local accounts at the other. Edda keeps the dates visible. Joren has written a question in the margin: who is allowed to tell this history, and who gets to correct it?

:::when flag=published_provisional_timeline value=true

The provisional timeline has already reached the neighbouring settlements. Two replies have arrived: one corrects a ferry closure date, and another disputes the Crown's description of the western road. Publishing did not settle the past. It gave people a record they could challenge.

:::

:::when flag=heard_kestrel_song value=true

The Guild preserves both Kestrel verses as testimony, not as a confirmed signal log. Maelin's name and the song's place remain attached, so no one can turn the words into an order she never gave.

:::

:::when flag=kept_kestrel_song_local value=true

Kestrel keeps its song within the community. The Guild records that another account exists, but does not claim ownership over a story its neighbours chose not to publish.

:::

:::dialogue speaker=orin mood=resolved

The tower can tell us when a message was written down and whether another station answered. It cannot tell us what a keeper feared, or what a family carried through the dark. We need more than one kind of record.

:::

:::dialogue speaker=mira mood=hopeful

Then the Guild has work to do beyond this room. We can keep the evidence honest and still make space for people to disagree about what it means.

:::

The old kingdom's history is no longer a single story told from Asterhold. The Guild has a shared chronology, private accounts that remain private, and a local song whose disagreement has been preserved. The Watch is beginning to remember the valley without claiming to own it.

:::choice id=prepare-automod-observatory target=the-automod-observatory

Turn to the signals raised by Discord's AutoMod, without turning observations into punishment.

:::

:::
