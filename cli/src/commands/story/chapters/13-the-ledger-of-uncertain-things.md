# Chapter 13 — The Ledger of Uncertain Things

:::scene id=the-bellharbor-case title="Three Records on One Table"

The next report from Bellharbor arrives with three attachments. The Audit Chronicle shows that a guild setting changed during the same watch. The AutoMod Observatory records an action from a rule that had been in place for weeks. The Invitation Watch marks an invitation's deletion, while the harbour's paper log says a public notice was removed before the evening ferry.

The times overlap. The sources do not explain one another.

Tavi thinks the records belong in one investigation because they concern the same night. Orin worries that placing them together will make the Guild read them as one chain of cause and effect. Edda points out that a chronology can be accurate and still mislead when its labels are careless.

:::dialogue speaker=trader mood=thoughtful

If we keep the pages in separate rooms, nobody will notice that they describe the same evening. If we bind them too tightly, someone will think one page proves the next. There must be a way to keep the connection visible without pretending it is settled.

:::

:::dialogue speaker=orin mood=careful

A shared file is not a shared cause. We need to remember which record came from which observer, and what we added when we brought it here.

:::

Sera asks how the Guild should begin. Edda offers to start with the source records and their timestamps. Ilyan would rather write down the question the investigation is trying to answer before the first page is attached.

:::when flag=began_with_public_trail value=true

Tavi places the harbour's posting record beside the Discord observations. It gives the Guild context for the report, but it still cannot identify who used an invitation or connect a newcomer to a particular code.

:::

:::when flag=began_with_privacy_boundary value=true

Joren opens the privacy ledger before anyone links a source. The rules the Guild agreed to are written beside the case file: no copied member identities, no redeemable codes, and no guess presented as a record.

:::

:::choice id=begin-with-source-records target=follow-the-provenance

Begin with what each observer actually recorded.

:::

:::choice id=begin-with-the-open-question target=name-the-question

Write the unanswered question first, then gather records that may help answer it.

:::

:::

:::scene id=follow-the-provenance title="The Shape of the Original Record"

Edda lays out the three observer entries and gives each one its own source label. The Audit Chronicle keeps the Discord audit entry identity. The AutoMod Observatory keeps Distime's durable delivery receipt. The Invitation Watch keeps its own lifecycle receipt. Their identifiers are not interchangeable, and none should be replaced with a newly invented incident number.

Orin suggests that the case file store a reference to each source, not another copy of its payload. The original observer remains the authority for its own evidence. The case file records why the Guild brought that evidence into the same investigation.

:::dialogue speaker=steward mood=focused

A second copy can drift while the first remains unchanged. Keep the address of the record, the time it describes, and the reason we linked it. Let the source remain where it belongs.

:::

:::choice id=carry-the-source-labels target=design-the-incident-ledger effect=set_flag:began_with_provenance:true

Keep every source label and timestamp visible in the new case file.

:::

:::

:::scene id=name-the-question title="A Question Is Not an Accusation"

Ilyan writes one sentence at the top of a blank page: "What changed in Bellharbor during the evening watch, and which records genuinely help explain it?"

He refuses to write a person's name beneath it. None of the three observers establishes that the events were coordinated, and the missing invitation-use signal cannot be filled with the harbour's passenger count.

Joren proposes that the Guild label every connection. A record can be context. It can corroborate another observation. It can contradict an interpretation. It can support a hypothesis that still needs testing. The case file must preserve those distinctions instead of quietly turning every link into confirmation.

:::dialogue speaker=chronicler mood=earnest

A good question leaves room for the answer to surprise us. A conclusion written too early only teaches the records to agree with it.

:::

:::choice id=keep-the-question-open target=design-the-incident-ledger effect=set_flag:began_with_hypothesis:true

Keep the question visible and mark every unproven connection as a hypothesis.

:::

:::

:::scene id=design-the-incident-ledger title="A Ledger That Keeps Its Margins"

Mira brings the group back to the table. The Incident Ledger will hold cases and references to evidence. A case has a title, an open/review/closed state, and the times it was created and last updated. Each evidence link identifies its source kind and source record, preserves the source's observation time, and records when the Guild linked it.

The link also records a relationship: context, corroborates, contradicts, or hypothesis. Confidence is assessed separately and may remain unassessed. A short note can explain why the source matters or what remains unresolved.

The source payload is not copied into the case. The Ledger must not become another member directory, invite archive, or raw event store. It is a human-curated index over evidence the Watch already preserves.

:::when flag=began_with_provenance value=true

Edda asks for the original source labels to stay at the front of every entry. You chose to begin with the records, and she wants the case file to preserve that discipline.

:::

:::when flag=began_with_hypothesis value=true

Ilyan asks for the unanswered question to remain visible beside the evidence. You chose to begin with the question, and he wants the case file to show where a hypothesis still needs support.

:::

:::dialogue speaker=mira mood=determined

Then the file must remember two things: what the source said, and what we thought when we linked it. Those are both worth keeping. They are not the same thing.

:::

:::objective id=create-incident-ledger-schema title="Give investigations a place to preserve provenance" kind=incident_ledger_schema config.migration=V5__incident_ledger.surql config.case_table=watch_incident config.evidence_table=incident_evidence config.case_index=watch_incident_case_id config.evidence_index=incident_evidence_source_unique

Create migrations/V5__incident_ledger.surql with two SCHEMAFULL tables.

watch_incident stores case_id (string, UNIQUE), guild_id (distime_snowflake), title (string), status (string restricted to open, review, or closed), created_at (datetime DEFAULT time::now()), and updated_at (datetime DEFAULT time::now()). The command may only open, link, review, or update cases belonging to the current guild.

incident_evidence stores case_id, source_kind (audit, automod, or invite), source_record_id, relationship (context, corroborates, contradicts, or hypothesis), confidence (unassessed, low, medium, or high), note, source_observed_at, and linked_at (datetime DEFAULT time::now()). Add a UNIQUE index across case_id, source_kind, and source_record_id so the same source cannot be attached twice to one case.

The case file must point to source records rather than copy them. Do not add raw payload, message content, invite code/URL, member object, user ID, or username fields. Run distime story verify; it checks the live schema, uniqueness, allowed labels, and strict field boundaries against an isolated database.

:::

:::hint level=1

Keep the two tables separate: one describes the investigation, the other records a source reference and the reason it was linked. Use a composite unique index for the source reference within a case.

:::

:::hint level=2

Use ASSERT constraints for the allowed status, source_kind, relationship, and confidence values. A note is an operator interpretation, not a replacement for the observer's original payload.

:::

:::choice id=review-the-ledger-structure target=the-ledger-keeps-its-margins

Review the new schema with Edda before anyone starts attaching records.

:::

:::

:::scene id=the-ledger-keeps-its-margins title="A Case, Not a Verdict"

The structure passes its first review. There is a place for the investigation, a place for each source reference, and a place to explain how the Guild thinks the pieces relate. A contradiction can remain a contradiction. A hypothesis can stay open. Closing a case will not erase the evidence or rewrite the note that was made when it was linked.

The Ledger still has no operator desk. The next work will give the Watch a careful way to open a case, attach existing records, and read the timeline without copying the underlying evidence into a new store.

:::dialogue speaker=skeptic mood=relieved

The file can hold the question without naming a culprit. That is enough for tonight. Tomorrow we can decide how people should use it.

:::

:::dialogue speaker=captain mood=steady

And when we do, the person linking a record must choose what the link means. The Ledger will not decide that for them.

:::

The Watch has learned to keep three kinds of evidence apart. Now it has a place to ask what they might mean together, without changing what any of them originally said.

Sera asks the Guild to build a desk where an authorised operator can open a case, attach a real source record, and review the timeline without copying the underlying evidence into a new store.

:::choice id=build-the-incident-desk target=the-incident-desk

Give the Guild an operator's desk for the new case ledger.

:::

:::

:::scene id=the-incident-desk title="A Door for the People on Watch"

Sera wants one place for the work, not four unrelated commands with four different rules. The desk will use a single /incident command with four actions: open a case, link an existing source, review its timeline, and change its state.

Discord's Manage Server permission is the default command gate. Every response is ephemeral. The command is still only a doorway: each handler must independently check the current guild, and a source from another guild must never be attached by guessing its identifier.

:::dialogue speaker=captain mood=practical

An operator should be able to do the work without announcing a case to the whole hall. The authority stays in Discord, the evidence stays with its observer, and the case file keeps only the connection.

:::

Create views/incident_ledger.surql as a container view. Its first text display should render the case title and status from the first row. Its repeated evidence text display should show source kind, source record ID, relationship, confidence, note, source observation time, and link time. Do not render observer payloads, member IDs, invite fingerprints, or raw event data.

:::objective id=build-incident-ledger-view title="Give operators a readable case timeline" kind=incident_ledger_view config.name=incident_ledger

Create the typed incident_ledger container view. It receives rows from the review API; keep it presentational. The first row is a case overview, and later rows are source references with human-selected relationship/confidence labels. Run distime story verify; it renders synthetic private sentinels through the actual component renderer.

:::

:::hint level=1

The case header can use the first row without each:true. Use each:true only for the source-reference list.

:::

:::hint level=2

The source reference is the observer kind and record ID. Do not interpolate any raw observer fields; the review API returns only the case metadata and the curated link.

:::

:::choice id=build-the-case-command target=the-case-command

Add the private command that opens, links, reviews, and updates cases.

:::

:::

:::scene id=the-case-command title="Four Actions, One Ledger"

The operator's command should not become a second moderation system. It opens and maintains case files, but it cannot ban, kick, timeout, revoke an invitation, or change an AutoMod rule. When a source is linked, the handler looks it up in its original observer table and confirms the source belongs to the current guild. The original record remains untouched.

The link records four things the observer did not decide for the investigator: the relationship, confidence, a short note, and when the link was added. The source observation timestamp is copied from the observer record so a case chronology does not confuse when an event was seen with when it was attached.

:::objective id=build-incident-ledger-command title="Open and investigate cases through one private command" kind=incident_ledger_command config.command_name=incident config.view=incident_ledger config.case_table=watch_incident config.evidence_table=incident_evidence

Create commands/incident.surql with one command named incident and four executable subcommands: open, link, review, and status. Use separate stable three-character IDs and typed API route parameters for each leaf. Set default_member_permissions to "32" (Discord Manage Server), and set every subcommand to defer ephemerally.

- open: create a UUID case ID, bind the case to $request.context.guild_id, and start it with status open.
- link: accept case ID, source kind (audit/automod/invite), source record ID, relationship (context/corroborates/contradicts/hypothesis), confidence (unassessed/low/medium/high), and a short note. Resolve the source against its owning observer table, require the source's guild_id to match the current guild, and preserve its received_at as source_observed_at. Never copy its payload or identity fields. A duplicate link must leave the first note and assessment unchanged.
- review: scope the case by case ID and current guild, then render one case overview row followed by the attached source-reference rows through incident_ledger.
- status: allow only open, review, or closed and update updated_at. A case status is not a verdict about a person.

Run distime story verify. It executes the real API handlers against synthetic Audit Chronicle, AutoMod, and Invitation Watch records, tests duplicate and cross-guild rejection, renders the real view, and verifies that changing status leaves the source evidence count unchanged.

:::

:::hint level=1

One command file can declare a top-level command and four subcommands, each with its own ID, typed route, middleware, and API handler. Discord's default_member_permissions belongs on the root command.

:::

:::hint level=2

The audit source ID is its Discord audit-entry ID. AutoMod and Invitation Watch source IDs are Distime delivery IDs. Query received_at from the correct source table; never accept an operator-supplied timestamp.

:::

:::choice id=review-the-incident-ledger target=the-incident-ledger-in-use

Review a case from the operator desk and confirm that its evidence remains separate.

:::

:::

:::scene id=the-incident-ledger-in-use title="The Record and the Margin"

The command opens a case and gives it an identity. It can attach the Audit Chronicle entry, the AutoMod execution, and the invitation lifecycle record without rewriting any of them. A second attempt to attach the same source leaves the first note untouched. A source from another server is refused, and the case itself cannot be reviewed from outside its guild.

When the operator opens the timeline, the case title and state appear above the source references. Each reference keeps its observer, record ID, relationship, confidence, note, observation time, and link time. The member who joined is not copied into this file. Neither is the invite fingerprint. The Guild can see why the records were brought together without pretending they prove one another.

:::dialogue speaker=steward mood=content

A ledger can preserve a disagreement as carefully as it preserves an agreement. Now the next keeper can see what we linked, when we linked it, and why we thought it mattered.

:::

:::dialogue speaker=orin mood=hopeful

The sources still speak in their own voices. The case file only tells us which pages we should read beside one another.

:::

The Incident Ledger is now useful as an investigation tool, not an automatic verdict. The Watch still needs its final operational surface: a place where the people responsible can see whether the observers themselves are healthy, delayed, or missing signals.

:::choice id=measure-the-watchtower target=the-unanswered-bell

Turn to the Watchtower and ask what the system can truthfully say about its own health.

:::

:::

