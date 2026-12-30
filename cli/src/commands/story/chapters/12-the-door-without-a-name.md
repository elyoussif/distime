# Chapter 12 — The Door Without a Name

:::scene id=the-unmarked-invitation title="The Door Without a Name"

A second report arrives from Bellharbor. Someone says an invitation was posted where passing traders could see it. The post is gone now. Around the same time, several unfamiliar people arrived in the harbour's Discord community. The stories have already started to outrun the records: one says the invitation was stolen, another says it was shared deliberately, and a third insists the newcomers must have known one another.

Tavi lays two copies of the report on the table. Neither names the person who posted the invitation. Neither proves that the people who arrived used it. Sera asks the Guild not to turn a coincidence into an accusation.

:::dialogue speaker=trader mood=thoughtful

The ferry board tells us what was written there and when someone noticed it was gone. It does not tell us who read it, who copied it, or which boat brought each passenger.

:::

:::dialogue speaker=captain mood=firm

Then we start with what the Watch can actually receive. No names to satisfy a rumour. No certainty borrowed from a missing page.

:::

Mira asks whether the Guild should begin with the public trail or with the rules that will govern its own records.

:::choice id=compare-the-ferry-postings target=the-ferry-postings effect=set_flag:began_with_public_trail:true

Ask Tavi to compare the public posting reports and the harbour's written account.

:::

:::choice id=review-the-privacy-ledger target=the-privacy-ledger effect=set_flag:began_with_privacy_boundary:true

Ask Joren to write down what the Watch must never collect just to make a pattern look complete.

:::

:::

:::scene id=the-ferry-postings title="What the Harbour Posted"

Tavi spreads the ferry notices beside the Bellharbor toll book. The papers confirm that an invitation was discussed publicly and later removed. The toll book records traffic through the harbour, but its entries cannot identify Discord members or connect a particular person to an invitation.

:::dialogue speaker=trader mood=measured

Two records can agree about the day and still be silent about the person. I would rather leave a blank than write a name into it.

:::

The public trail is useful context, not a roster. Tavi recommends preserving the observation and its source, then letting the Watch count only what Discord itself reports.

:::choice id=take-the-public-trail-to-the-watch target=build-invitation-evidence

Bring the posting history to Sera and build a Watch that distinguishes a record from a rumour.

:::

:::

:::scene id=the-privacy-ledger title="The Names We Leave Out"

Joren opens the Guild's own ledger and draws a line beneath the heading. He does not want a second book of members: the Guild already has Discord's membership list, and a join notification is not permission to create a dossier. A count can show that arrivals increased. It cannot tell the Guild which invitation each person used.

:::dialogue speaker=skeptic mood=serious

An empty space is sometimes the most honest part of a record. We should not fill it with a guess merely because someone asks us to.

:::

Sera agrees. The Watch will preserve invite lifecycle events and aggregate join timing. It will not copy member IDs, usernames, redeemable links, or raw event payloads into its own evidence tables.

:::choice id=keep-the-record-aggregate target=build-invitation-evidence

Set the boundary in the ledger, then build the smallest useful observer.

:::

:::

:::scene id=build-invitation-evidence title="Three Signals, Not One Story"

Orin brings the technical record while Sera keeps the reports separate. Discord has no Gateway event that says an invitation was used. The Watch must not invent one.

Invite creation and deletion arrive as two lifecycle events. They require the GUILD_INVITES intent, and Discord sends them only when the bot has MANAGE_CHANNELS in the invitation's channel. A create event contains a redeemable code, so Distime removes that raw code before the event enters its durable inbox. The project receives only a guild-scoped HMAC fingerprint named code_fingerprint. The fingerprint is for internal correlation; it is not a URL, and it must never appear in the operator view.

Member arrivals are a different signal. GUILD_MEMBER_ADD requires the privileged GUILD_MEMBERS intent and carries no invitation code. The project should count its receipts without storing the member object or user identity. The durable receipt ID is the idempotency key, not a Discord-wide identity for the event.

:::dialogue speaker=orin mood=careful

Three signals may help us ask a better question. They do not become one fact just because we place them on the same board.

:::

:::dialogue speaker=captain mood=steady

Keep the source event and the time we received it. Keep the invite fingerprint out of public view. And let a join remain a join until stronger evidence says more.

:::

:::objective id=persist-invitation-observations title="Preserve invitation lifecycle and aggregate join evidence" kind=observer_invites config.create_event=invite_create config.delete_event=invite_delete config.join_event=guild_member_add config.migration=V4__invitation_watch.surql config.invite_table=invite_observation config.join_table=join_observation config.delivery_field=delivery_id config.guild_field=guild_id config.channel_field=channel_id config.fingerprint_field=code_fingerprint config.source_field=source_event config.created_field=created_at config.expires_field=expires_at config.max_age_field=max_age config.max_uses_field=max_uses config.temporary_field=temporary config.received_field=received_at config.joined_field=joined_at config.invite_unique_index=invite_observation_delivery config.join_unique_index=join_observation_delivery

Create migrations/V4__invitation_watch.surql with two SCHEMAFULL tables. invite_observation must store delivery_id, guild_id, channel_id, optional code_fingerprint, source_event, optional created_at, expires_at, max_age, max_uses, temporary, and received_at. join_observation must store delivery_id, guild_id, source_event, optional joined_at, and received_at. Give each table a UNIQUE index on delivery_id. Use distime_snowflake for Discord IDs, datetime for timestamps, option types for fields that Discord may omit, and time::now() for received_at.

Create events/invite_create.surql and events/invite_delete.surql. Read the event from $request.body.event and the receipt from $request.context.delivery_id. Store code_fingerprint, never code. Preserve the available lifecycle metadata on create; delete may contain only guild, channel, and fingerprint. Use INSERT IGNORE with type::record('invite_observation', $delivery_id) so a replay cannot overwrite the first observation.

Create events/guild_member_add.surql. Store only the receipt, guild, source event, optional member joined_at timestamp, and received_at in join_observation. Do not store user.id, username, the member object, or the raw payload. Use INSERT IGNORE with the delivery receipt as the record identity. Do not infer which invite caused a join.

:::

The lifecycle ledger is only the first half of the question. The Guild wants a point-in-time list of currently visible invitations and their usage metadata, but the report must distinguish access from measurement. Orin proposes one specific host capability, not a general HTTP interface.

:::choice id=build-the-invite-snapshot target=the-invite-snapshot

Give Invitation Watch a permission-aware snapshot job.

:::

:::

:::scene id=the-invite-snapshot title="The Difference Between Hidden and Empty"

The Guild's bot can ask Discord for the current invite list through GET /guilds/{guild.id}/invites. Discord allows that list request with MANAGE_GUILD or VIEW_AUDIT_LOG, but the richer Invite Metadata—including usage counts—is only included with MANAGE_GUILD. If the endpoint is forbidden, the report must say permission missing. If the list is empty, it may say zero invites. If the list is visible but metadata is absent, usage remains unknown.

Distime will expose exactly one job capability: discord.guild_invites.read. The host performs the fixed, authenticated request and removes raw codes, inviter identities, URLs, and unrelated payload fields before the job receives anything. The feature language still has no arbitrary HTTP helper.

:::dialogue speaker=orin mood=precise

A locked cabinet and an empty cabinet are different facts. A cabinet with a label but no inventory card is different again. Record which one we saw.

:::

:::objective id=build-invitation-snapshot-job title="Measure invite metadata without inventing certainty" kind=invitation_snapshot_job config.migration=V7__invitation_snapshots.surql config.snapshot_table=invite_snapshot config.entry_table=invite_use_snapshot config.job=invitation_watch_snapshot config.capability=discord.guild_invites.read

Create migrations/V7__invitation_snapshots.surql with SCHEMAFULL snapshot-header and per-invite tables. Keep each snapshot's guild, observation time, access state, invite count, and metadata completeness. Store each visible invite under its per-snapshot HMAC fingerprint with only channel, usage/limit/age/temporary metadata and timestamps. Do not store invite codes, URLs, inviter IDs, member identities, or raw HTTP payloads. Use a fifteen-minute recurring jobs/invitation_watch_snapshot.surql job that declares capabilities: ["discord.guild_invites.read"].

The job reads only $request.context.discord.guild_invites, writes one header for every run (including permission_missing, guild_unavailable, empty, and metadata_partial), and inserts one sanitized entry for each returned invite. Missing use counters stay NONE; a measured uses: 0 stays zero. Retain thirty days of snapshots. It must not request arbitrary URLs or call HTTP itself. Run distime story verify; the objective executes the actual job handler against complete, permission-missing, and partial synthetic host snapshots and checks the stored results.

:::

:::hint level=1

The runtime supplies a sanitized object at $request.context.discord.guild_invites. It contains access_state, invite_count, metadata_complete, and invites. Only entries in invites may become per-invite snapshot rows.

:::

:::hint level=2

Declare the capability on the typed job. For each run, create one header and insert invite entries with a key derived from snapshot_id plus code_fingerprint. Use ?? NONE for absent metadata; never replace a missing value with numeric zero.

:::

:::choice id=open-the-invitation-watch target=the-invitation-watch-window

Build the private operator window so the Guild can inspect lifecycle evidence and snapshot coverage together.

:::

:::

:::scene id=the-invitation-watch-window title="A Window for the Watch"

The first records are now in the Guild's ledger. Sera wants an operator to inspect the latest lifecycle observations and a rolling count of joins, without exposing the internal fingerprint or the people who arrived. Joren insists that the result be private, bounded, and governed by Discord's own command availability controls.

:::dialogue speaker=captain mood=focused

A useful report should fit in one glance. It should show the source and the time, not invite everyone in the hall to guess who is responsible.

:::

:::objective id=add-invitation-watch-view title="Give the Watch a clear evidence display" kind=invitation_watch_view config.name=invitation_watch

Create views/invitation_watch.surql and return fn::distime::declare::view with ID iv1 and type container. Show a heading with the 24-hour aggregate join count and a snapshot status line: access state, freshness (not sampled yet/recent/stale), listed invite count (or unknown), usage-metadata completeness, and the latest snapshot time. A snapshot older than thirty minutes is stale. Explain that MANAGE_GUILD or VIEW_AUDIT_LOG is needed to list invites, while MANAGE_GUILD includes Invite Metadata such as uses. Then show repeated lifecycle rows containing only source_event, channel_id, and received_at. The snapshot count is a current point-in-time list, not a usage history. Label the aggregate summary row clearly so it cannot be mistaken for an invite lifecycle event. Never render code_fingerprint, code, inviter details, or a redeemable URL.

:::

:::hint level=1

The view name is invitation_watch. Its repeated row should display only source_event, channel_id, and received_at.

:::

:::hint level=2

The summary row keeps the view renderable when no invite lifecycle rows exist. The normal renderer can interpolate joins_24h from the first row without a second output surface.

:::

:::choice id=wire-the-invitation-watch-command target=the-invitation-watch-command

Connect the evidence display to a private operator command with Discord-native availability controls.

:::

:::

:::scene id=the-invitation-watch-command title="A Private Window"

The display is ready. Now the Guild needs one bounded command that gathers the current server's invitation evidence and delivers it privately to authorised operators.

:::dialogue speaker=skeptic mood=careful

The view should not decide who gets to see it. Discord's command availability controls decide that; the private response only keeps the report from becoming public conversation.

:::

:::objective id=add-invitation-watch-command title="Let an authorised operator inspect invitation signals" kind=invitation_watch_command config.id=ivw config.command_name=invitation_watch config.view=invitation_watch config.invite_table=invite_observation config.join_table=join_observation config.snapshot_table=invite_snapshot

Create commands/invitation_watch.surql with API POST /ivw and a typed command declaration using ID ivw. Count current-guild join_observation receipts received in the last 24 hours. Select the latest ten current-guild invite_observation rows, projecting only source_event, channel_id, received_at, and the aggregate as joins_24h. Read the latest current-guild invite_snapshot header and add its access_state, freshness (stale after thirty minutes), invite_count (unknown when permission is missing), metadata completeness, and observed_at to the summary row. Do not turn a missing invite count or usage counter into zero. Create a one-row summary array with source_event set to "24-hour join summary", blank channel_id/received_at, and the aggregate/snapshot status. Combine the selected rows and summary row with array::concat, then return fn::distime::render("invitation_watch", $rows). Set a nonzero default_member_permissions mask so Discord's native command controls restrict this operator report, then defer ephemerally. Ephemeral delivery is not authorisation.

:::

:::hint level=1

Order lifecycle records by received_at DESC and limit them to ten. Count joins by received_at, not by member identity.

:::

:::hint level=2

Select only the display fields, add the aggregate count as joins_24h, and render the result through invitation_watch. Keep the command response ephemeral and use Discord's native command permissions for access.

:::

:::choice id=review-the-first-invitation-watch target=invitation-watch-ready

Review the finished signal board with Sera and decide what the Guild can responsibly say.

:::

:::

:::scene id=invitation-watch-ready title="A Signal Without an Accusation"

The Invitation Watch can now preserve when an invitation was created or deleted, which channel it belonged to, and the limited lifecycle metadata Discord supplied. It can also count member-join receipts over a recent window. Replayed deliveries leave one observation, and the project tables do not contain redeemable codes, invite URLs, inviter identities, member IDs, or raw event payloads.

The board still cannot say which invitation brought a particular person into the server. Discord did not send that relationship. The create event's initial uses value is not a history of later uses, and no invite-used Gateway event fills the gap.

The snapshot panel now reports the latest permission-aware response. MANAGE_GUILD can provide Invite Metadata; VIEW_AUDIT_LOG may permit the list without those usage fields. A missing permission is not an empty server, and an absent uses value is not zero. Consecutive snapshots may reveal that a still-visible invite's count changed, but they do not form a complete usage history and cannot attribute any member join to a specific invitation.

:::dialogue speaker=skeptic mood=relieved

We have a count without a list of names, and a record without a secret that can open the door. That is more useful than a confident story built from missing pages.

:::

:::dialogue speaker=mira mood=hopeful

Then keep the question open. The Guild can investigate without deciding the answer before the evidence arrives.

:::

The Lantern Watch now has three observer surfaces: the Audit Chronicle, the AutoMod Observatory, and the Invitation Watch with a permission-aware, sanitized invite snapshot job. It still does not punish or moderate. The next challenge is to bring separate records together without making their gaps disappear.

:::choice id=begin-incident-ledger target=the-bellharbor-case

Bring the three observers' records together without treating their overlapping timestamps as a single explanation.

:::

:::

