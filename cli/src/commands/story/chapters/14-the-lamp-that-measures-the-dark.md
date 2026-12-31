# Chapter 14 — The Lamp That Measures the Dark

:::scene id=the-unanswered-bell title="Silence Has More Than One Cause"

A bell rings in the lower hall, but no one comes to answer it. Sera checks the Audit Chronicle and finds that the last recorded action is older than the report on her desk. Tamsin checks the work board: several effects are waiting to be delivered, and one observer receipt has exhausted its retries. Orin looks toward the old tower and asks the question nobody has been able to answer from the records alone.

:::dialogue speaker=orin mood=uneasy

If the lamp is dark, is the road quiet? Or did we simply stop seeing the road?

:::

The Watch has learned how to preserve an event and how to keep a case file. It has not yet learned to explain whether its own observers are delayed, exhausted, or missing a signal altogether. Mira asks for a panel that makes those differences visible without turning internal errors into another public archive.

:::dialogue speaker=captain mood=focused

Show the work that is waiting, the work that failed, and the time of the last successful sample. If we cannot see a thing, say so. Do not write a zero where we have no measurement.

:::

:::choice id=trace-the-incoming-signals target=follow-the-inbox effect=set_flag:watchtower_focused_inbox:true

Begin with the receipts arriving from Discord and the handlers that must process them.

:::

:::choice id=trace-the-outgoing-effects target=follow-the-outbox effect=set_flag:watchtower_focused_outbox:true

Begin with the messages and scheduled work the Guild has promised to deliver.

:::

:::

:::scene id=follow-the-inbox title="The Work Waiting at the Gate"

Tamsin lays out the durable event receipts. Some are waiting for a worker, some are running under a lease, some are waiting for a retry, and some have reached the dead-letter state. Completed receipts have already discarded their original event payload. The count can show where work is stuck without bringing the message or member data back into view.

:::dialogue speaker=quartermaster mood=practical

A pile waiting at the gate is not the same as a pile already carried inside. Count each one by its real state, or the morning rota will be wrong.

:::

:::when flag=watchtower_focused_inbox value=true

You chose to begin at the gate. Tamsin asks you to keep the difference between pending, running, retrying, and dead visible in the report.

:::

:::choice id=carry-the-inbox-counts target=the-watchtower-workshop

Bring the receipt counts and the last observed event time to Orin's tower.

:::

:::

:::scene id=follow-the-outbox title="The Promises on the Other Side"

Orin checks the transactional outbox. An effect can be pending, leased by a worker, waiting for a retry, delivered, or dead. The last successful delivery time matters, but an error message may contain internal details the Watch has no reason to publish. The Guild needs a count and a timestamp, not a wall of stack traces.

The durable one-shot scheduler has its own story: pending instances may have been retried, dead instances need attention, and completed jobs have a last completion time. Recurring schedules are kept by the in-memory scheduler and are not fully represented in the durable one-shot table.

:::dialogue speaker=orin mood=careful

The promise is still ours when delivery fails. But do not call an in-memory schedule healthy just because the durable ledger has no row for it.

:::

:::when flag=watchtower_focused_outbox value=true

You chose to begin with the Guild's promises. Orin asks you to keep delivery state separate from scheduled one-shot state, and to mark recurring scheduler visibility as incomplete.

:::

:::choice id=carry-the-outbox-counts target=the-watchtower-workshop

Bring the outbox and one-shot schedule summary to the tower.

:::

:::

:::scene id=the-watchtower-workshop title="A Sample, Not a Promise"

Mira gathers the counts on one page. The Watchtower will take a sample every five minutes. It will preserve the sample time, inbox counts, outbox counts, one-shot schedule counts, and the latest successful timestamps. It will not copy payloads, error strings, invite fingerprints, or member identities.

The operator command will show the most recent sample and how old it is. If no sample exists, the panel must say that it has no measurement. If the sample is stale, it must say so. The command cannot inspect the live Discord Gateway session, prove that a privileged intent was granted, or expose the runtime scheduler's full recurring next-run state. Those remain explicit coverage gaps.

:::dialogue speaker=steward mood=resolved

A count is useful when we know what it counts. A timestamp is useful when we know what it does not prove. Put both beside the gaps.

:::

:::objective id=build-watchtower-operational-view title="Give the Guild an honest operational picture" kind=watchtower_operational_view config.migration=V6__watchtower.surql config.table=watchtower_sample config.job=watchtower_snapshot config.job_id=wts config.command=watchtower config.command_id=wtr config.view=watchtower

Create migrations/V6__watchtower.surql with a SCHEMAFULL watchtower_sample table. Store a sample ID, guild ID, sample time, inbox pending/running/retrying/dead counts and last event receipt time, outbox pending/running/retrying/dead counts and last delivered time, and durable one-shot pending/retrying/dead counts and last completion time. Retain only seven days of Watchtower samples. The outbox is application-wide in this one-guild product; inbox and one-shot counts are scoped to the current application. Do not store event payloads, effect payloads, member IDs, invite fingerprints, or last_error strings.

Create jobs/watchtower_snapshot.surql with API POST /wts and a typed job declaration using ID wts and a five-minute cron schedule. The job reads the existing Distime event inbox, transactional outbox, and durable one-shot scheduler tables. It records aggregate counts and latest successful timestamps for the current system and guild, then returns fn::distime::none(). It must never rewrite queue rows or change retry state.

Create views/watchtower.surql as a read-only container view. Display snapshot freshness, the event inbox, outbox, durable one-shot schedules, and a separate coverage-gaps row. Do not render payloads, error strings, or internal IDs.

Create commands/watchtower.surql with API POST /wtr and a typed command declaration using ID wtr. Set default_member_permissions to "32" (Discord Manage Server) and defer ephemerally. Show the most recent sample; label it stale when it is older than fifteen minutes and say "not sampled yet" when no sample exists. The report must clearly state that the current project SQL cannot prove Discord Gateway connectivity/intent permissions or inspect the full in-memory recurring scheduler state. Use those limits as coverage gaps, never as zero counts.

Run distime story verify. It seeds pending/running/retrying/dead/done examples in all three durable work tables, executes the actual snapshot job and report command, checks their counts and freshness, and renders the result through the real component renderer. The verifier also checks that no queue payload, effect payload, error string, member identity, or invitation fingerprint is shown.

:::

:::hint level=1

Keep the three durable sources separate. The event inbox and outbox each have pending, running, retrying, and dead states; durable one-shots have pending, retried-pending, and dead states, but do not persist a running state.

:::

:::hint level=2

The snapshot job runs as the current system and guild. Use a five-minute cron, count rows by state, and store only aggregates and last-success timestamps. The report can judge snapshot freshness from sampled_at; it cannot infer live Gateway permissions or other recurring job health.

:::

:::choice id=review-the-watchtower target=the-watchtower-ready

Review the Watchtower with Sera, Tamsin, and Orin.

:::

:::

:::scene id=the-watchtower-ready title="A Lamp That Shows Its Edges"

The Watchtower now shows how much work waits at the gate, how much is being retried, how much has reached a dead letter, and when the Watch last sampled its durable queues. A stale sample is visible as stale. A missing sample is visible as missing. The private command gives the operator a bounded report without exposing the original payloads or internal error strings.

Sera asks whether the panel can prove that every signal arrived. Orin answers that it cannot. The bot's current Gateway connection and the permissions that control which events Discord sends are outside this database view. Recurring scheduler next-run and completion state are also not fully persisted. The Watchtower names those gaps instead of hiding them behind a reassuring green light.

:::dialogue speaker=captain mood=steady

We can see the work we have recorded. We can see where it is waiting. We can see when our own sample went quiet. That is enough to ask a better question, not enough to declare every road safe.

:::

:::dialogue speaker=orin mood=hopeful

Then the lamp is doing its job. It does not pretend the dark is empty. It shows us where to look next.

:::

The Lantern Watch now has its four observer and investigation surfaces and an operational tower. It can preserve records, connect them without declaring guilt, and explain the parts of its own work that remain unmeasured. The Guild has learned not only to watch the road, but to watch the limits of its own sight.

The Guild has finished the application it promised to build. What remains is not another feature. Mira brings the oldest copy of the Lantern Compact into the hall. It promises that roads stay open, warnings stay honest, and records remain open to challenge. It says nothing about restoring a crown.

:::choice id=hold-the-last-council target=the-valley-remembers

Gather the Guild and its neighbours. Decide what the valley should remember together, and what it should leave in the care of the people who lived it.

:::

:::

:::scene id=the-valley-remembers title="What We Keep Together"

The hall is crowded, but nobody stands at the head of the table. Morrowfen has sent Anwen. Bellharbor has sent a clerk with the public toll books. Maelin and Neri have come from Kestrel March. Sella sets the old Compact in the centre, beside the new Watchtower report.

The Watch can preserve what Discord sends and show what it cannot know. It cannot decide who owns a memory, whether a song should be published, or whether the valley should rebuild the old relay network. Those are promises the people must make to one another.

Mira and Orin stand on opposite sides of the table. For years they mistook disagreement for betrayal: Mira feared that caution would leave people alone, while Orin feared that urgency would turn uncertainty into an order. They look at the same ledger now and recognise that neither was wrong to ask the other to slow down.

:::dialogue speaker=mira mood=quiet

We have built a place that can keep a promise. That does not mean we get to decide every promise for everyone else.

:::

:::dialogue speaker=orin mood=warm

A tower can carry a signal. It cannot make the people at the other end trust it. That part has to be chosen again, every time.

:::

:::when flag=trusted_mira value=true

Mira remembers the first day you offered to help her with the Guild's records. She tells you that somewhere between the first ledger and this crowded hall, you became her best friend. She does not say it as a reward. She says it because she trusts you to disagree with her and stay.

:::

:::when flag=helped_orin value=true

Orin places the old brass cabinet key in your hand. He remembers how you helped repair the tower without asking him to pretend its records were certain. He calls you his best friend, not because you always agree, but because he no longer has to guard every uncertainty alone.

:::

:::when flag=published_provisional_timeline value=true

The provisional timeline has already travelled beyond Hearthvale. The replies from Bellharbor and Morrowfen corrected dates but did not settle the cause of the old retreat. The Guild can publish a careful next edition, or let the record rest while the neighbours decide what more they are willing to share.

:::

:::when flag=heard_kestrel_song value=true

Maelin has brought both verses of the signal-keeper song. She will let the Guild preserve them as testimony with their source and place attached, but not turn either verse into an official timestamp.

:::

:::when flag=kept_kestrel_song_local value=true

Maelin has not brought the song. Kestrel's choice to keep it local remains part of the record. The Guild can say that another account exists without claiming the right to repeat it.

:::

:::when flag=preserved_morrowfen_testimony value=true

Anwen confirms that the family testimony remains anonymised where people requested it. She will not let a public chronology restore names from another book.

:::

:::when flag=preserved_bellharbor_cargo value=true

The redacted cargo comparison is available for the chronology, but the private merchant names remain in Bellharbor's own ledger.

:::

Sella asks the final question: should the Guild make one shared public account, keep sensitive testimony with the communities that entrusted it, or rebuild the roads as a compact of many independent lights? None of those choices can restore the old kingdom. Each can decide what replaces it.

:::choice id=publish-the-open-chronicle target=the-open-chronicle-ending

Publish a shared provisional chronicle. Show the sources, disagreements, corrections, and gaps where everyone can challenge them.

:::

:::choice id=keep-the-quiet-archive target=the-quiet-archive-ending

Keep the archive in the care of its communities. Share only what each keeper has agreed to place in common.

:::

:::choice id=build-the-many-lamps target=the-many-lamps-ending

Reopen the roads as a compact of many lights. Let every settlement keep its own tower and challenge the shared signal record.

:::

:::

:::scene id=the-open-chronicle-ending title="Many Hands on One Page" ending=true

The Guild publishes the valley's chronology with every source named and every uncertainty visible. The Crown Chronicle remains in the record, but no longer stands alone. Morrowfen's figures sit beside Bellharbor's tolls. Kestrel's song appears only where Maelin agreed to share it. Contradictions are not erased to make the page look complete.

The first corrections arrive before the ink has dried. One ferry date is changed. A shipment total gains a note from Anwen. Ilyan leaves space for the next account rather than closing the book.

Mira and Orin carry the chronicle to the old gate together. For the first time, the Guild's public record does not ask people to accept its authority. It invites them to question, challenge, and correct it.

The village does not become the old kingdom again. It becomes a community whose history can be read, challenged, and continued by the people who live there. The Lantern Watch remains at the hall: useful, careful, and honest about what it cannot know.

:::

:::scene id=the-quiet-archive-ending title="The Pages We Keep" ending=true

The Guild keeps a shared index of the sources, but not every source becomes public. Morrowfen retains its family testimony. Kestrel keeps the song with the people who still sing it. Bellharbor decides which cargo summaries can travel beyond its own books. The public chronicle explains where evidence exists and why some pages remain closed.

Ilyan is disappointed that the archive will not be complete. Joren reminds him that a record can be honest without being available to everyone. Anwen says the families entrusted their testimony to Morrowfen, not to Hearthvale, and the Guild will preserve that boundary. Maelin leaves a copy of the song's title, not its verses, and asks that the Guild remember who has the right to tell it.

Mira and Orin agree that trust cannot be demanded in the name of history. The neighbours may share more later, or they may not. The Guild has kept the promise that mattered most: no one will have their story taken merely because the tower can preserve it.

The old kingdom's archive once gathered every road beneath one seal. The new archive leaves room for the people at the end of each road to decide what is theirs to share. The Lantern Watch remains a tool for the Guild, not an authority over its neighbours.

:::

:::scene id=the-many-lamps-ending title="The Compact of Many Lights" ending=true

The settlements agree to repair the relay stations, but no single tower becomes their master. Hearthvale keeps one lamp, Morrowfen another, Bellharbor a third, and Kestrel keeps the right to decide which of its songs travel along the road. Each station records what it sends and what it receives. A disagreement stays visible until the people involved can resolve it.

Orin gives Mira the old tower key. She returns it to him, then asks him to stand beside her when the first signal is sent. Their friendship does not erase the years they disagreed; it gives them a reason to keep disagreeing honestly.

Neri carries the compact between the settlements. Anwen sends the granary's public totals. Bellharbor contributes the toll schedule. Maelin decides which parts of the signal song can be shared and which remain local.

The valley does not restore the Crown's network. It builds a new one: slower, answerable to the people who maintain it, and able to admit when a message has not arrived. The many lights share a record, but no lamp can issue orders to its neighbours. The Lantern Watch remains the Guild's local observer, while the roads belong to everyone who keeps them open.

:::

