# Chapter 11 — The AutoMod Observatory

:::scene id=the-automod-observatory title="A Signal, Not a Sentence"

The first Audit Chronicle entry has made it easier to find what Discord recorded. Sera now wants the Watch to observe another kind of signal: when one of Discord's own AutoMod rules executes an action. A blocked message, an alert, or another configured action should be visible to the people responsible for the community, but the Watch must not repeat the action or decide what should happen next.

Joren asks what the new observer intends to keep. Discord's event can contain the user's message content and matched text when the Message Content intent is enabled. The Guild has not chosen to collect that material. For this first Observatory, the event is reduced to execution metadata: which guild, user, rule, trigger type, and action; optional channel/message references; the source event; and when the Guild received it.

:::dialogue speaker=captain mood=focused

Discord's AutoMod made the decision. Our job is to make the event understandable and traceable, not to make a second decision after the fact.

:::

:::dialogue speaker=skeptic mood=firm

Then don't bring the message itself into this archive. The rule, action, and source are enough to begin an investigation. If the Guild ever wants more, it needs to explain why and ask for that permission openly.

:::

Discord sends Auto Moderation Action Execution only to bots with MANAGE_GUILD. Distime derives the AUTO_MODERATION_EXECUTION Gateway intent from the event declaration. MESSAGE_CONTENT is a separate privileged intent and is not needed for this metadata-only observer. The event itself has no Discord event ID, so the project must use the durable inbox receipt in $request.context.delivery_id as its idempotency key. That ID is Distime's durable receipt identity, not a Discord-provided request ID.

:::objective id=persist-automod-execution title="Preserve AutoMod executions without collecting message content" kind=observer_automod config.event="auto_moderation_action_execution" config.migration="V3__automod_observatory.surql" config.table="automod_execution" config.delivery_field="delivery_id" config.guild_field="guild_id" config.user_field="user_id" config.rule_field="rule_id" config.trigger_field="rule_trigger_type" config.action_field="action_type" config.channel_field="channel_id" config.message_field="message_id" config.alert_message_field="alert_system_message_id" config.source_field="source_event" config.received_field="received_at" config.unique_index="automod_execution_delivery"

Create migrations/V3__automod_observatory.surql with a SCHEMAFULL automod_execution table. Store delivery_id as string and make it UNIQUE; define guild_id and rule_id as distime_snowflake, user_id as distime_user_id, rule_trigger_type and action_type as int, optional channel_id/message_id/alert_system_message_id as optional distime_snowflake, source_event as string, and received_at as datetime DEFAULT time::now().

Create events/auto_moderation_action_execution.surql with API POST /amo PERMISSIONS NONE and typed event declaration ID amo. Read the source from $request.body.event and the stable receipt identity from $request.context.delivery_id. Use the receipt ID as the record identity and INSERT IGNORE so replay cannot duplicate or rewrite the first observation. Keep only the execution metadata listed above. Do not store content, matched_keyword, matched_content, or the full raw event payload. Run distime story verify: it invokes the observer twice with the same delivery ID and checks first-write preservation, uniqueness, typed IDs, strict schema, and minimal storage.

The bot needs MANAGE_GUILD to receive this Discord event. Distime requests AUTO_MODERATION_EXECUTION, not GUILD_MODERATION. No MESSAGE_CONTENT intent is required for the metadata-only design. Confirm the bot's Discord permission and actual Gateway delivery in the real application; the isolated verifier does not contact Discord. The Watch must not edit AutoMod rules or carry out moderation actions.

:::

:::hint level=1

Use the durable inbox receipt at `$request.context.delivery_id` as the record identity. Discord's message ID is optional and may be absent.

:::

:::hint level=2

Keep the schema metadata-only. Do not store matched content or the full raw event; use insert-ignore so a retry cannot overwrite the first observation.

:::

:::choice id=build-automod-observatory-view target=automod-observatory-view

Give the Guild a clear board for the executions it has preserved.

:::

:::

:::scene id=automod-observatory-view title="The Observatory Board"

The first executions appear in the Watch's database. Sera asks for a view that can be read during a busy shift, not a raw dump of every field. Orin suggests grouping the display around the rule and action, with the user and any available message reference beside it. If Discord did not provide a message ID, the view must say so rather than inventing one.

Ilyan reminds the Guild that an action execution is not the whole story of a conversation. A blocked message may have no message ID at all. The Observatory should make missing fields visible as missing, and the source and received time should remain close to the event details.

:::dialogue speaker=orin mood=careful

Show exactly what arrived. When a field is absent, leave the gap visible. We should never fill it with what we expected to see.

:::

Create views/automod_observatory.surql as a typed container view with a root components array and a text display row using each: true. Render rule_id, user_id, rule_trigger_type, action_type, channel_id, message_id, alert_system_message_id, source_event, and received_at. Include an empty state for a new Observatory. Keep it presentational and do not query or mutate the database from the view.

:::objective id=build-automod-observatory-view title="Give the Observatory a readable board" kind=view config.name="automod_observatory"

Create views/automod_observatory.surql and return fn::distime::build::view({ id: "amv", type: "container", components: [...] }). Include a heading, a text_display component with each: true, and an empty message. Render the rule, user, trigger/action types, optional channel/message/alert references, source event, and received time using {field} interpolation. The view must not store or rewrite evidence. Run distime story verify to confirm the view resolves.

:::

:::hint level=1

Treat the Observatory as a read-only board. It receives rows from a command; it must not query the database or rewrite execution evidence.

:::

:::hint level=2

Render optional channel, message, and alert references as optional values. A missing message ID can be a legitimate AutoMod execution, not a malformed row.

:::

Tavi checks the board and points out that the last entry has a channel but no message reference. Sera confirms that Discord can send an AutoMod execution when a message was blocked before it became a normal posted message. The empty field is a useful fact, not a broken record.

:::choice id=open-automod-command target=automod-observatory-command

Give the on-duty operator a private way to inspect the latest executions.

:::

:::

:::scene id=automod-observatory-command title="The Observatory at the Desk"

The board is useful, but Sera wants an operator to inspect the latest executions while answering a report. The command should return a small, bounded result, not the entire history. Joren asks that the response be ephemeral so details are not broadcast into the public hall. He also insists that the Guild use Discord's own command availability controls: an ephemeral response hides the answer from bystanders, but it does not authorize the person who asked.

The Watch can tell the operator that AutoMod blocked a message or performed another configured action. It cannot infer motive, identify the full conversation from a missing message ID, or override Discord's rule configuration.

:::dialogue speaker=captain mood=calm

Let the operator inspect what happened. Keep the answer small, keep the source close, and leave the decision with the people who own the community.

:::

Create commands/automod.surql with command ID amc and API POST /amc PERMISSIONS NONE. Query the latest ten executions ordered by received_at DESC and render them with fn::distime::render("automod_observatory", $rows). Defer ephemerally. Use Discord's native default_member_permissions or server command permissions for command availability; do not implement a Distime permissions system.

:::objective id=add-automod-observatory-command title="Let an operator inspect recent AutoMod executions" kind=command config.id="amc"

Create commands/automod.surql with API POST /amc PERMISSIONS NONE. Select delivery_id, guild_id, user_id, rule_id, rule_trigger_type, action_type, channel_id, message_id, alert_system_message_id, source_event, and received_at from automod_execution, ordered by received_at DESC and limited to ten rows. Return fn::distime::render("automod_observatory", $rows). Return fn::distime::build::command with id "amc", a useful description, options [], and middleware fn::distime::build::middleware({ defer: "ephemeral" }). Apply Discord's native command availability controls for authorised operators; ephemeral delivery is not authorization. Run distime story verify after the feature resolves.

:::

:::hint level=1

Select only the metadata columns in the objective, order by `received_at DESC`, and limit the result to ten records.

:::

:::hint level=2

Render those rows through `fn::distime::render`. Use Discord's native command availability controls for operator authorization; ephemeral delivery is not authorization.

:::

:::choice id=finish-observatory target=the-observatory-ready

Review the Observatory's coverage and finish this part of the Watch.

:::

:::

:::scene id=the-observatory-ready title="A Clearer Signal"

The Observatory board now shows which AutoMod rule executed, what kind of action Discord recorded, who and which channel were involved when those fields were supplied, and when Distime received the event. The command gives an operator a private, bounded view. The full message content was never collected for this slice.

Sera checks the Watch's coverage. The bot still needs MANAGE_GUILD, and Discord must send the event for the configured guild. A missing permission or unavailable Gateway signal is a coverage gap, not evidence that no AutoMod action occurred. The durable inbox will retry delivery; the project records one row per durable receipt and does not claim that two separate Discord events can be identified by a universal event ID.

:::when flag=heard_kestrel_song value=true

The Kestrel song remains beside the tower logs as testimony, not a verified execution record. The Guild has learned to keep different kinds of evidence without forcing them into one shape.

:::

:::when flag=kept_kestrel_song_local value=true

Kestrel's song remains with its community. The Watch records that a local account exists without claiming the right to publish it.

:::

:::dialogue speaker=mira mood=hopeful

We are getting better at seeing what happened without pretending we know everything that happened around it. That is a kind of trust worth building.

:::

The Lantern Watch now has two connected observer surfaces: the Audit Chronicle and the AutoMod Observatory. It still does not punish, ban, timeout, or moderate. Discord's native systems remain in control; the Guild is responsible for explaining what its observers can and cannot see.

:::choice id=continue-to-invitation-watch target=the-unmarked-invitation

Follow the new report from Bellharbor and begin the Invitation Watch.

:::

:::
