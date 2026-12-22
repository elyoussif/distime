# Chapter 9 — Preparing for the Festival

## The story

At last, the festival lanterns are ready. The guild hall is full, the marketplace is stocked, and the watch has taken its place at the gates. The steward gathers the team for one final review.

A working bot is not yet a reliable service. The guild must know what it is running, test what it can, protect its data, and understand what happens when a process restarts.

## Objective

Run the complete validation workflow, inspect the project and live runtime, and prepare a database backup and deployment checklist.

## Workshop

Start with project validation:

~~~sh
distime lint
distime test
distime doctor
distime overview
distime disasm
~~~

Lint validates declarations, migrations, API definitions, and route resolution using an isolated in-memory database. Test runs simulator cases without sending real Discord traffic. Doctor checks local configuration and setup. Overview summarizes the project, and disasm shows the transformed representation Distime compiled.

Before database maintenance, stop the runtime. Then create a portable backup:

~~~sh
distime db backup backups/before-festival
~~~

Keep the bot token and .distime/ configuration private. Confirm required Discord intents in the Developer Portal. Make sure the host has persistent storage for the configured database path and a restart policy appropriate for your deployment.

Start the runtime only after the checks pass:

~~~sh
distime run
~~~

While it is running, use distime status, distime jobs list, and distime tail to inspect health, scheduling, and recent logs.

**Artifact boundary:** this Distime version does not yet provide immutable application-artifact packaging or promotion commands. The validation and database backup workflow above is real and usable today; artifact creation and deployment promotion remain future product capabilities rather than something this guide pretends already exists.

## Working result

The Lantern Guild has a validated project, simulator checks, a known configuration, a portable database backup, and an operator checklist for watching the live runtime.

## Challenge

Write a release checklist for your own host. Include the database path, secret handling, enabled intents, backup location, restart behavior, and exact commands you will run after deployment.

## Next chapter

The story ends here, but the guild does not. Return to the chapters as the application grows, use distime explain when you need a precise answer, and treat every change as an opportunity to make the guild more dependable.
