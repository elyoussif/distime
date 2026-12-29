# Chapter 06 — The Town Watch

:::scene id=the-town-watch title="The Town Watch"

A bell rings after midnight. The Town Watch has a trail of administrative activity and a member whose place in the Guild's records has changed. The captain wants important events recorded, but she does not want the application to turn suspicion into punishment.

Sera lays the report on the table without reading a name aloud. Orin recognises the shape of an audit entry: it says that an action happened, but it does not explain every reason behind it. Joren asks how long the Guild intends to keep the record and who will be allowed to read it.

:::dialogue speaker=captain mood=resolute

The Watch records what happened. It does not decide who deserves punishment. We can explain an event without pretending we know the whole story behind it.

:::

:::dialogue speaker=skeptic mood=challenging

And who watches the Watch? A record that cannot be questioned is just an order wearing the clothes of evidence.

:::

Sera does not dismiss the question. She wants the Guild to preserve useful context, show where a record came from, and make its limits visible. Joren agrees to help review the plan, but only if uncertainty and access boundaries are part of the design rather than an afterthought.

Create an observer for guild_audit_log_entry_create. Its event payload is available as $request.body.event. Distime derives the required Gateway intent from the declared event; Discord still controls whether the bot has the permission and configuration needed to receive it.

A message-create observer can use ignore_bots: true when bot messages should be excluded. The audit chronicle has a different purpose: preserve the audit evidence as it arrives, then interpret it with context. It complements Discord's own audit history; it does not replace that history or guarantee that Discord will deliver every event.

:::objective id=open-the-audit-chronicle title="Open the Guild's audit listening post" kind=gateway_event config.event="guild_audit_log_entry_create"

Create events/guild_audit_log_entry_create.surql. Use a globally unique three-scalar ID such as aud, define API OVERWRITE "/aud" FOR post PERMISSIONS NONE in the same feature file, and return fn::distime::declare::event({ id: "aud", ignore_bots: false, channels: [] }). Read the incoming payload from $request.body.event. Distime derives the GUILD_MODERATION Gateway intent; the bot also needs VIEW_AUDIT_LOG in Discord. Run distime story verify after the event route resolves.

:::

The first entry reaches the chronicle. Edda asks for the source and timestamp to remain attached. Joren asks for a note that the entry alone does not establish motive. Sera approves both requests. The Watch has a job to do, but no authority to turn its findings into a sentence.

:::dialogue speaker=steward mood=careful

Keep the event as it arrived. Add our interpretation beside it, never on top of it. If we learn more tomorrow, today's evidence should still be recognisable.

:::

:::choice id=prepare-morning-report target=the-adventurers-desk

Give the quartermaster a way to summarise the records.

:::

:::
