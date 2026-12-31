# Chapter 02 — The Guild Ledger

:::scene id=the-watchhouse title="The Watchhouse"

The watchhouse is a narrow room beneath the tower. Its walls still carry old signal diagrams, but someone has covered the royal crest with a plain piece of wood. Captain Sera Venn is sorting a handful of reports into three piles: what was seen, what someone believes it means, and what nobody can confirm.

Mira places a blank ledger on the desk. She suggests keeping a record before anyone makes a public announcement. Orin checks the time written on each report and finds that two copies disagree by several minutes.

:::dialogue speaker=orin mood=firm

A warning without a record is only a rumour. A record without context is only a pile of ink. We need to know who saw what, and when.

:::

:::dialogue speaker=captain mood=resolute

And we need to remember that a record is not a verdict. The Watch is here to keep people informed and safe. It does not get to decide who deserves punishment.

:::

The invitations could be harmless festival notices. The repeated mark could be a printing mistake. No one has reported a threat, and no source has confirmed that the notices came from the same person. Sera will support a measured watch, but she will not endorse an accusation dressed as a warning.

The Watch should observe and explain. It is not a replacement for Discord's permissions or AutoMod, and it does not get to punish people simply because an event looks suspicious.

:::when flag=trusted_mira value=true

Mira remembers that you offered to help her. She asks you to keep the first account readable by someone who was not in the room.

:::

:::when flag=helped_orin value=true

Orin trusts you with the tower's record key. He shows you how the older ledgers mark an uncertain time rather than silently rounding it into a fact.

:::

:::when flag=copied_ledger_page value=true

Edda has brought the exact copy of the damaged ledger. The crossed-out name remains visible, and she refuses to let anyone fill the gap with a guess.

:::

:::when flag=marked_ledger_gap value=true

Edda has marked the missing ledger entry as missing. Joren approves of the distinction: an empty space should not quietly become evidence against whoever used to be written there.

:::

:::when flag=read_crown_account value=true

Ilyan's copy of the Crown Chronicle has reached the Watchhouse. Its accusation against the border lords is preserved, but so is the date showing it was written after the court left Asterhold.

:::

:::when flag=sought_market_account value=true

Ilyan has sent word that the market fragment may predate the Crown Chronicle. It does not settle the truth, but it gives the Guild another account to test.

:::

:::when flag=preserved_signal_times value=true

Orin has preserved both signal times. The contradiction is now part of the record, rather than a mistake hidden by choosing whichever time looks neater.

:::

:::when flag=marked_signal_uncertain value=true

Orin has marked the signal times unverified. He intends to ask the other towers for corroboration before the Guild treats either time as reliable.

:::

There is enough information to preserve an observation. There is not enough to justify sending the whole village running. The choice is whether the Watch can bear the discomfort of waiting for a clearer picture.

:::choice id=keep-a-chronicle target=the-first-record effect=set_flag:kept_chronicle:true

Start a careful chronicle before sounding an alarm.

:::

:::choice id=raise-alarm-too-soon target=the-false-alarm

Sound the old warning bell before gathering evidence.

:::

:::

:::scene id=the-market title="The Market of Stories"

The market is already busy. Tavi Rill has laid several invitations across a clean board and weighted their corners with stones. Shopkeepers have seen notices arrive in sudden bursts, disappear, and return under different names. A few copies carry the same printer's mark. None carries a clear sender.

A rumour has started that one stall is responsible. Tavi has moved the stallholder's name off the public board before the crowd can turn a guess into a target. The trader is willing to share the notices, but not a list of everyone who received one.

:::dialogue speaker=trader mood=practical

Keep these. If the same pattern returns, you will have something to compare. But don't copy every name just because the paper has room. A useful record is not the same thing as a complete collection.

:::

:::when flag=sought_market_account value=true

Tavi recognises the description of the market copy Ilyan is tracing. The trader remembers a book from Bellharbor that listed the road tolls before the Crown Chronicle was written. Tavi offers to compare the dates, but will not claim that an earlier record is automatically a truer one.

:::

:::when flag=read_crown_account value=true

Tavi has heard the Crown's accusation before. A trader's account of the same season points to redirected grain shipments, though Tavi warns that trade books cannot explain every decision made at court.

:::

The invitation records may one day become part of the Invitation Watch. For now, the Guild needs a clear distinction between a rumour, an observation, and a conclusion. Tavi suggests keeping the invitation text, the visible mark, and the time it appeared, while leaving private recipients out of the shared note.

:::choice id=preserve-invitation-notices target=the-first-record effect=set_flag:tracked_invites:true

Preserve the notices and record the invitation pattern without publishing private recipients.

:::

:::choice id=leave-rumors-unwritten target=the-quiet-ending

Leave the rumours alone until clearer evidence appears.

:::

:::

:::scene id=the-first-record title="The First Record"

By evening, the Watch has its first reliable record. It is not a list of suspects. It is a small account with sources, timestamps, and a space for later corrections. The record says what was observed, what remains uncertain, and what would make the next report more useful.

:::when flag=joined_watch value=true

Sera remembers that you joined the Watch before the market opened. She asks you to keep the difference between an observation and an accusation visible in every report that follows.

:::

:::when flag=visited_market value=true

Tavi remembers that you began by listening to the people who used the market board. The Guild's record should answer their questions without turning their names into evidence.

:::

:::when flag=kept_chronicle value=true

The chronicle begins with a careful account of the day's events. Orin adds the conflicting times rather than choosing the one that makes the report look neat.

:::

:::when flag=tracked_invites value=true

The preserved invitations give the Guild a comparison point. The public note omits private recipients, but keeps enough context to test whether the same printing mark and timing return.

:::

:::when flag=copied_ledger_page value=true

The damaged page is copied beside the new record. Its missing name is not reconstructed, and the Guild can still inspect the original mark.

:::

:::when flag=marked_ledger_gap value=true

The ledger now records that an entry was removed without inventing who it named. Joren asks that the correction remain visible in every later copy.

:::

:::when flag=preserved_signal_times value=true

The chronicle includes both signal times and notes that they conflict. Orin asks the next keeper to preserve the contradiction until another source can be found.

:::

:::when flag=marked_signal_uncertain value=true

The chronicle records the signal times as unverified. The Guild has not lost the evidence; it has made its confidence level clear.

:::

:::dialogue speaker=steward mood=measured

A ledger should make it possible to correct a mistake without pretending the mistake never happened. Otherwise it is only a cleaner way to forget.

:::

Edda Marr takes the first copy to the Guild hall. She says the record has to survive a change of shift, a damaged noticeboard, and the memory of the person who wrote it. A useful chronicle needs a place to keep its promises.

:::dialogue speaker=mira mood=hopeful

The story says we need to remember. Now let's give the Guild a real place to keep its promises.

:::

:::choice id=begin-guild-ledger target=the-guild-ledger

Build the Guild's first durable ledger.

:::

:::

:::scene id=the-false-alarm title="The Alarm Without Evidence" ending=true

The warning bell rolls through Hearthvale. The market closes, the river crossing is blocked, and Sera sends people away from the road before anyone knows what they are running from. A cart carrying Morrowfen grain turns back. A family waiting for the ferry spends the night outside Bellharbor.

By morning, the invitations are recognised as ordinary festival notices printed in a batch by a supplier who reused an old mark. The alarm did not merely make noise; it spent the village's trust and interrupted work that mattered to people who had no part in the rumour.

Orin does not tell you never to warn anyone. He asks what the Watch should say the next time the evidence is incomplete. The village can recover, but trust will have to be rebuilt. The lesson is not that uncertainty means silence. It is that a warning must say what is known, what is suspected, and what people can safely do.

:::

:::scene id=the-quiet-ending title="A Rumour Left Unwritten" ending=true

The market settles into its usual rhythm. The notices are taken down, and the argument over the unnamed stallholder fades when no one can prove the rumour. Nothing bad is confirmed. Nothing useful is preserved either.

Weeks later, when a similar printing mark appears on a new invitation, the Guild cannot compare it with the earlier batch. Tavi remembers the shape of the paper but not the exact mark or time. The stallholder is blamed again because the loudest story has survived longer than the evidence.

The village is peaceful for now, but its people have learned how easily an unrecorded rumour can become a person's reputation. Some questions deserve patience; they also deserve a fair record.

:::

:::scene id=the-guild-ledger title="The Guild Ledger"

The next morning, Edda has three disputes waiting on her desk. One adventurer paid twice for a room. Another has two different gold totals. A third insists their name was never written down. Tamsin Reed has brought a fourth problem: the same supply crate appears in two separate lists, and nobody can tell which one is current.

The Guild has a voice now, but its memory is still made of loose paper. Edda wants one ledger that can reject contradictions before they spread. Joren Ash, listening from the window, asks who will be allowed to read it. Edda answers that a reliable record must also have an honest purpose.

:::dialogue speaker=steward mood=focused

A record is not trustworthy because it is old, and it is not trustworthy because it is tidy. We need to know what each field means and prevent the same member from being written twice.

:::

Mira explains the difference between a historical change and a replaceable definition. A versioned migration records a change that must not be rewritten after it has been applied; a repeatable migration is the right home for definitions that should follow their source.

Give the Guild a SCHEMAFULL member table, a typed Discord user ID, a default gold balance, a join timestamp, and a unique index. The database should refuse to keep two rows for the same member.

:::objective id=create-guild-ledger title="Give the Guild a ledger that cannot contradict itself" kind=migration_file config.path="V1__guild_ledger.surql" config.table="guild_member" config.user_id_field="user_id" config.balance_field="gold" config.timestamp_field="joined_at" config.unique_index="guild_member_user"

Create migrations/V1__guild_ledger.surql. Define a SCHEMAFULL guild_member table, user_id as distime_user_id, gold as int with default 0, joined_at as datetime with default time::now(), and a unique index named guild_member_user on user_id. Keep this versioned migration immutable after it has been applied. Run distime story verify when the migration resolves. The verifier applies the real migrations in an isolated database and checks the schema's behavior: Discord snowflake constraints, field types and defaults, strict fields, and duplicate-member rejection.

:::

:::hint level=1

Start with the durable contract: `DEFINE TABLE guild_member SCHEMAFULL`. A flexible table would let misspelled or unexpected fields slip into the ledger.

:::

:::hint level=2

Define each field explicitly, then add the unique index on `user_id`. Put the default balance and join timestamp in the schema rather than relying on handler code.

:::

:::choice id=protect-member-balances target=the-first-requests effect=set_flag:private_balances:true

Keep each member's balance private by default.

:::

:::choice id=share-balance-openly target=the-first-requests effect=set_flag:public_balances:true

Make the Guild's balance policy transparent and public.

:::

:::
