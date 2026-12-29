# Chapter 07 — The Adventurers' Desk

:::scene id=the-adventurers-desk title="The Adventurers' Desk"

The quartermaster falls asleep over a stack of supply reports. Every morning, someone must count provisions, check the treasury, and remind the Guild which quests remain open. The work is predictable, but it cannot depend on a member remembering to ask for it.

Create jobs/daily-report.surql with a typed job declaration. The five cron fields are minute, hour, day, month, and weekday; 0 9 * * * asks for a run at 09:00 UTC every day.

A job has no Discord interaction attached to it: no initiating user and no interaction token. Inspect it with distime jobs list, distime status, and distime tail.

:::objective id=schedule-the-daily-report title="Give the quartermaster a reliable morning routine" kind=job config.name="daily-report"

Create jobs/daily-report.surql with an internal POST API at /job and a typed fn::distime::declare::job declaration. A cron value of 0 9 * * * requests a daily run at 09:00 UTC. Jobs have no interaction token or initiating user. Run distime story verify after the scheduler declaration resolves.

:::

:::choice id=give-courier-ledger target=a-guild-that-remembers

Make every announcement a durable promise.

:::

:::
