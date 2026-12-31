# Chapter 07 — The Adventurers' Desk

:::scene id=the-adventurers-desk title="The Adventurers' Desk"

The quartermaster falls asleep over a stack of supply reports. Every morning, someone must count provisions, check the treasury, and remind the Guild which quests remain open. The work is predictable, but it cannot depend on a member remembering to ask for it.

Neri arrives from the eastern road with a message that should have reached the Guild before the market opened. The courier waited for a person to be available, then waited again when the person was called away. The information is still useful, but the delay has already changed the day's plans.

:::dialogue speaker=quartermaster mood=weary

I don't need another promise that someone will remember. I need the work to happen when nobody is standing here to remember it.

:::

:::dialogue speaker=scout mood=concerned

Morrowfen sent the road report before sunrise. By the time I found someone to carry it, the first grain cart had already taken the long route.

:::

Create jobs/daily-report.surql with a typed job declaration. The five cron fields are minute, hour, day, month, and weekday; 0 9 * * * asks for a run at 09:00 UTC every day.

A job has no Discord interaction attached to it: no initiating user and no interaction token. Inspect it with distime jobs list, distime status, and distime tail. A scheduled attempt is not proof that every downstream message was delivered; the report should make failures visible rather than quietly claiming success.

:::objective id=schedule-the-daily-report title="Give the quartermaster a reliable morning routine" kind=job config.name="daily-report"

Create jobs/daily-report.surql with an internal POST API at /job and a typed fn::distime::build::job declaration. A cron value of 0 9 * * * requests a daily run at 09:00 UTC. Jobs have no interaction token or initiating user. Run distime story verify after the scheduler declaration resolves.

:::

:::hint level=1

A job is a scheduled internal entry point, not an interaction command: it has no initiating user or interaction token.

:::

:::hint level=2

Keep the declaration in `jobs/daily-report.surql` and express the 09:00 UTC schedule as cron. The verifier checks declaration resolution, not whether a human reads the report.

:::

Tamsin puts the new schedule beside the rota. She assigns someone to read the report and someone else to follow up on missing information. For the first time in weeks, she leaves the hall before everyone else.

:::dialogue speaker=quartermaster mood=relieved

A routine is not reliable because it runs on a clock. It is reliable when someone can tell whether it ran, what it did, and what still needs a person.

:::

:::choice id=give-courier-ledger target=a-guild-that-remembers

Make every announcement a durable promise.

:::

:::
