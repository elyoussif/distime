# Chapter 02 — The Guild Ledger

:::scene id=the-watchhouse title="The Watchhouse"

The watchhouse is little more than a room beneath the tower. Mira places a blank ledger on the desk. "We are not here to decide who is guilty. First, we need to understand what happened and keep enough evidence to explain what we find."

:::dialogue speaker=orin mood=firm

A warning without a record is only a rumor. A record without context is only a pile of ink.

:::

The Watch should observe and explain. It is not a replacement for Discord's permissions or AutoMod, and it does not get to punish people simply because an event looks suspicious.

:::when flag=trusted_mira value=true

Mira remembers that you offered to help her.

:::

:::when flag=helped_orin value=true

Orin trusts you with the tower's record key.

:::

:::choice id=keep-a-chronicle target=the-first-record effect=set_flag:kept_chronicle:true

Start a careful chronicle before sounding an alarm.

:::

:::choice id=raise-alarm-too-soon target=the-false-alarm effect=set_flag:raised_alarm:true

Sound the alarm before gathering evidence.

:::

:::

:::scene id=the-market title="The Market of Stories"

The market is already busy. Shopkeepers have seen invitations arrive in sudden bursts, disappear, and return under different names. Nobody agrees on what it means. Their stories are useful clues, but none of them is evidence yet.

:::dialogue speaker=trader mood=practical

Keep these. If the same pattern returns, you will have something to compare.

:::

The invitation records may one day become part of the Invitation Watch. For now, the Guild needs a clear distinction between a rumor, an observation, and a conclusion.

:::choice id=preserve-invitation-notices target=the-first-record effect=set_flag:tracked_invites:true

Preserve the notices and record the invitation pattern.

:::

:::choice id=leave-rumors-unwritten target=the-quiet-ending effect=set_flag:ignored_rumor:true

Leave the rumors alone until clearer evidence appears.

:::

:::

:::scene id=the-first-record title="The First Record"

By evening, the Watch has its first reliable record. No one has been accused, and no one has been punished. The village has something better than a guess: a memory it can revisit, question, and build upon.

:::when flag=kept_chronicle value=true

The chronicle begins with a careful account of the day's events.

:::

:::when flag=tracked_invites value=true

The preserved invitations give the Guild a comparison point. A pattern can now be tested instead of merely suspected.

:::

:::dialogue speaker=mira mood=hopeful

The story says we need to remember. Now let's give the Guild a real place to keep its promises.

:::

:::choice id=begin-guild-ledger target=the-guild-ledger

Build the Guild's first durable ledger.

:::

:::

:::scene id=the-false-alarm title="The Alarm Without Evidence" ending=true

The alarm sends the village running. Doors close, traders abandon their stalls, and the watchtower fills with frightened voices. But the Watch has no record to explain what happened, and the invitations turn out to be ordinary festival notices.

Orin does not scold you. He only asks that next time, the Watch learn to observe before it warns. The village can recover, but trust will have to be rebuilt.

:::

:::scene id=the-quiet-ending title="A Rumor Left Unwritten" ending=true

The market settles into its usual rhythm. The invitations are forgotten by the next morning, and nobody can say whether they were harmless or the beginning of something important.

The village is peaceful for now. Yet when the same pattern returns, the Watch will have nothing to compare it with. Some opportunities disappear simply because nobody thought to write them down.

:::

:::scene id=the-guild-ledger title="The Guild Ledger"

The steward finds three more scraps on his desk. One adventurer paid twice for a room, another has two different gold totals, and a third insists their name was never written down. The Guild has a voice now, but its memory is still made of paper.

Mira explains the difference between a historical change and a replaceable definition. A versioned migration records a change that must not be rewritten after it has been applied; a repeatable migration is the right home for definitions that should follow their source.

Give the Guild a SCHEMAFULL member table, a typed Discord user ID, a default gold balance, a join timestamp, and a unique index. The database should refuse to keep two rows for the same member.

:::objective id=create-guild-ledger title="Give the Guild a ledger that cannot contradict itself" kind=migration_file config.path="V1__guild_ledger.surql"

Create migrations/V1__guild_ledger.surql. Define a SCHEMAFULL guild_member table, a typed Discord user ID field, a gold field with a default, a joined_at timestamp, and a unique index on user_id. Keep this versioned migration immutable after it has been applied. Run distime story verify when the migration resolves.

:::

:::choice id=protect-member-balances target=the-first-requests effect=set_flag:private_balances:true

Keep each member's balance private by default.

:::

:::choice id=share-balance-openly target=the-first-requests effect=set_flag:public_balances:true

Make the Guild's balance policy transparent and public.

:::

:::
