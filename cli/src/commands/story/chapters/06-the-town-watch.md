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

Create an observer for guild_audit_log_entry_create. The raw Audit Log Entry arrives as $request.body.event; its Discord entry ID is the stable identity, while guild, actor, target, action type, reason, and changes explain what was recorded. Discord sends this Gateway event only when the bot has VIEW_AUDIT_LOG, and Distime derives the GUILD_MODERATION intent from the declared event.

The Audit Chronicle is not the transactional API audit middleware. It preserves Discord's audit evidence, the source event, and the received time so a later investigation can distinguish the original event from the Guild's interpretation. The record must be idempotent by Discord entry ID: a replay must not create a second row or rewrite the original evidence.

:::objective id=open-the-audit-chronicle title="Open the Guild's audit listening post" kind=observer_event config.event="guild_audit_log_entry_create" config.migration="V2__audit_chronicle.surql" config.table="guild_audit_entry" config.id_field="discord_id" config.guild_field="guild_id" config.actor_field="actor_id" config.target_field="target_id" config.action_field="action_type" config.reason_field="reason" config.source_field="source_event" config.payload_field="payload" config.received_field="received_at" config.unique_index="guild_audit_entry_discord_id"

Create migrations/V2__audit_chronicle.surql with a SCHEMAFULL guild_audit_entry table. Store discord_id and guild_id as distime_snowflake; actor_id as option<distime_user_id>; target_id as option<distime_snowflake>; action_type as int; reason as option<string>; source_event as string; payload as object FLEXIBLE; and received_at as datetime with a time::now() default. Add a UNIQUE index named guild_audit_entry_discord_id on discord_id.

Create events/guild_audit_log_entry_create.surql with ID aud and API POST /aud PERMISSIONS NONE. Declare the event with ignore_bots false and no channel filter. Read $request.body.event and preserve the raw payload and source event. Use the Discord entry ID as a stable record identity and make repeated delivery idempotent; do not overwrite the first evidence with a later interpretation. Run distime story verify: it invokes a synthetic audit event twice and checks that one provenance-backed row remains, the unique ID constraint works, and the schema is strict.

The verifier does not contact Discord or prove that VIEW_AUDIT_LOG is granted. Confirm that permission and the Gateway connection in the real application. Discord remains the authority for the audit log; the Chronicle is an observer, not a moderator.

:::

The first entry reaches the chronicle. Edda asks for the source and timestamp to remain attached. Joren asks for a note that the entry alone does not establish motive. Sera approves both requests. The Watch has a job to do, but no authority to turn its findings into a sentence.

:::dialogue speaker=steward mood=careful

Keep the event as it arrived. Add our interpretation beside it, never on top of it. If we learn more tomorrow, today's evidence should still be recognisable.

:::

:::choice id=prepare-morning-report target=the-adventurers-desk

Give the quartermaster a way to summarise the records.

:::

:::
