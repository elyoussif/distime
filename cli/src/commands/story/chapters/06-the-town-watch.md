# Chapter 06 — The Town Watch

:::scene id=the-town-watch title="The Town Watch"

A bell rings after midnight. The Town Watch has a trail of administrative activity and a member whose place in the Guild's records has changed. The captain wants important events recorded, but she does not want the application to turn suspicion into punishment.

Sera lays the report on the table without reading a name aloud. Orin recognises the shape of an audit entry: it says that an action happened, but it does not explain every reason behind it. Joren asks how long the Guild intends to keep the record and who will be allowed to read it.

:::when flag=marketplace_open value=true

The new marketplace board has already given the Watch a place to publish useful notices. Sera wants the audit record to explain administrative events without turning the public board into a list of suspects.

:::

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

:::hint level=1

Separate the evidence store from the event declaration: define the V2 migration first, then route the event through its API handler.

:::

:::hint level=2

Use the Discord audit-entry ID as the stable record identity and first-write semantics such as `INSERT IGNORE`. Repeated delivery must not rewrite the original evidence.

:::

The first entry reaches the chronicle. Edda asks for the source and timestamp to remain attached. Joren asks for a note that the entry alone does not establish motive. Sera approves both requests. The Watch has a job to do, but no authority to turn its findings into a sentence.

:::dialogue speaker=steward mood=careful

Keep the event as it arrived. Add our interpretation beside it, never on top of it. If we learn more tomorrow, today's evidence should still be recognisable.

:::

:::choice id=open-chronicle-view target=the-chronicle-view

Give the Guild a clear way to read the records it has preserved.

:::

:::

:::scene id=the-chronicle-view title="A Window into the Chronicle"

The first audit entries are safely stored, but a locked archive is not yet a useful tool. Sera wants the Watch to answer a simple question without asking Edda to search the database by hand: what has the Guild actually recorded?

Ilyan suggests a view that puts the action, actor, target, reason, source, and received time in one readable place. Joren asks that the raw event remain available for careful review, but not be dumped into a crowded channel as an undifferentiated wall of data. The view should show the fields a person needs to orient themselves; it should not replace the original evidence.

:::dialogue speaker=chronicler mood=careful

A record should be legible before it is interpreted. Show where it came from, what it says, and when we received it. Then let the reader decide what question to ask next.

:::

Create views/audit_chronicle.surql as a typed container view. Use the each: true marker on a direct child of the root components array so each returned row becomes one entry. The view's {field} markers are filled from that row; {index} is the one-based position in the returned list. Include a useful empty message for a new Guild with no audit entries yet.

:::objective id=build-audit-chronicle-view title="Give the Chronicle a readable window" kind=view config.name="audit_chronicle"

Create views/audit_chronicle.surql and return fn::distime::build::view({ id: "avw", type: "container", components: [...] }). Add a heading that explains the panel, then a text_display component with each: true. Render each row's action_type, discord_id, actor_id, target_id, reason, source_event, and received_at using {field} interpolation. Add an empty message for a Chronicle with no rows. Keep the view presentational; it must not query the database or rewrite evidence. Run distime story verify to confirm the view resolves.

:::

:::hint level=1

Treat each stored row as evidence, not as a conclusion. Render the selected fields as supplied and include an empty-state message.

:::

:::hint level=2

A view receives rows; it should not query the database. Put sorting and the limit in the command, and preserve optional actor, target, and reason fields.

:::

Tavi reads the panel from the market doorway. It is no longer a pile of paper, but she can tell which entries were received recently and which details came from the source event. Joren approves of the small label at the bottom: "An audit entry records an action; it does not establish motive."

:::dialogue speaker=skeptic mood=measured

Better. The view tells me where to look without telling me what I must think. Now make sure the person asking for it is supposed to see it.

:::

:::choice id=add-private-chronicle-command target=the-chronicle-command

Give the Watch a command that opens the Chronicle without broadcasting its contents.

:::

:::

:::scene id=the-chronicle-command title="The Chronicle at a Desk"

Sera wants an operator to be able to inspect the most recent entries while responding to a report. The Guild does not need a command that copies the entire archive into a public channel. It needs a bounded, readable answer that points to the underlying source-backed records.

Joren makes one condition clear: an ephemeral response is private presentation, not authorization. The Guild must use Discord's native command availability controls for who can invoke the audit view. Distime's API route is internal to the runtime; it is not a Distime permissions framework, and it must not be treated as one.

:::dialogue speaker=captain mood=practical

The person asking should receive the answer without turning the whole hall into an audience. But privacy of delivery is not proof that the person was entitled to ask. Keep those questions separate.

:::

Create commands/audit.surql. The human-facing command name comes from the file; use the distinct execution ID ach and API route /ach. Query only the latest ten entries, ordered by received time descending, and pass those rows to fn::distime::render("audit_chronicle", $rows). Defer ephemerally so the rendered entries are visible only to the invoking user. Use Discord's native default_member_permissions or server command permissions to restrict command availability as the Guild requires; do not invent a Distime permission layer.

:::objective id=add-audit-chronicle-command title="Let an operator inspect recent audit entries" kind=command config.id="ach"

Create commands/audit.surql with API POST /ach PERMISSIONS NONE. Select discord_id, guild_id, actor_id, target_id, action_type, reason, source_event, and received_at from guild_audit_entry, ordered by received_at DESC and limited to ten rows. Return fn::distime::render("audit_chronicle", $rows). Return fn::distime::build::command with id "ach", a useful description, options [], and middleware fn::distime::build::middleware({ defer: "ephemeral" }). Apply Discord's native command availability controls for authorised operators; an ephemeral response is not an authorization check. Run distime story verify after the feature resolves.

:::

:::hint level=1

Select only the columns the Chronicle displays, order newest-first, and put a hard limit of ten rows on the query.

:::

:::hint level=2

Pass the fetched rows to `fn::distime::render`. Use Discord's native command availability controls for operator authorization; an ephemeral response is not an access-control check.

:::

Orin checks the result against the raw event. The action, actor, target, reason, and source match. The Chronicle is now something the Watch can use without changing the evidence it preserves.

:::dialogue speaker=orin mood=quiet

There it is. A record we can find again, and a view that does not pretend to know more than the record says. That's a good beginning.

:::

:::choice id=prepare-morning-report target=the-adventurers-desk

Give the quartermaster a way to summarise the records.

:::

:::
