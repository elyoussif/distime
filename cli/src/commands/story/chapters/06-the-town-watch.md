# Chapter 06 — The Town Watch

:::scene id=the-town-watch title="The Town Watch"

A bell rings after midnight. The Town Watch has a trail of suspicious activity and a member who has been removed from the Guild's records. The captain wants important events recorded, but he does not want the application to turn suspicion into punishment.

Create an observer for guild_audit_log_entry_create. Its event payload is available as $request.body.event. Distime derives the required Gateway intent from the declared event; Discord still controls whether the bot has the permission and configuration needed to receive it.

A message-create observer can use ignore_bots: true when bot messages should be excluded. The audit chronicle has a different purpose: preserve the audit evidence as it arrives, then interpret it with context.

:::dialogue speaker=captain mood=resolute

The Watch records what happened. It does not decide who deserves punishment.

:::

:::objective id=open-the-audit-chronicle title="Open the Guild's audit listening post" kind=gateway_event config.event="guild_audit_log_entry_create"

Create events/guild_audit_log_entry_create.surql. Use a globally unique three-scalar ID such as aud, define API OVERWRITE "/aud" FOR post PERMISSIONS NONE in the same feature file, and return fn::distime::declare::event({ id: "aud", ignore_bots: false, channels: [] }). Read the incoming payload from $request.body.event. Distime derives the GUILD_MODERATION Gateway intent; the bot also needs VIEW_AUDIT_LOG in Discord. Run distime story verify after the event route resolves.

:::

:::choice id=prepare-morning-report target=the-adventurers-desk

Give the quartermaster a way to summarize the records.

:::

:::
