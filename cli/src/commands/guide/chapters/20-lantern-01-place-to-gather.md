# Chapter 1 — A Place to Gather

The rain has finally stopped over the old road. At the edge of town, a weathered sign swings above a dark doorway: **The Lantern Guild**. Adventurers are already arriving, but there is no clerk, no ledger, and no one to answer the bell.

Mira, the guild's new apprentice, finds the steward trying to keep track of everyone with a handful of damp scraps of paper. “We don't need a grand system tonight,” he says. “We need a door that opens, and a voice that answers when someone knocks.”

:::objective
prompt: Which Distime command creates the new project for the guild?
answer: 2
hint: The scaffold command takes the project name as its argument.
option: distime lint
option: distime new lantern-guild
option: distime run
:::

Start by giving the guild a home. In your terminal, create the application and step into it:

~~~sh
distime new lantern-guild
cd lantern-guild
~~~

Distime gives the guild one application root and one database. A command is self-contained: `commands/hello.surql` keeps feature-local helpers, its `/commands/hello` API, and the final typed command declaration together. `views/`, `events/`, and `jobs/` follow the same pattern for their feature kinds. Shared schema and reusable behavior belong in `migrations/`, while presentation assets live in `assets/`. Open the generated `commands/hello.surql` and notice the helper, handler, and `declare::command` return in one file.

Mira asks how those pieces fit together. Rather than guessing, ask the reference library:

~~~sh
distime explain api
distime explain migration
~~~

The typed declaration describes what Discord displays; the API body describes what happens when a request arrives; and migrations own shared schema and reusable behavior. The declaration and its handler stay together in their feature file, while shared database changes remain versioned separately.

Now connect the project to the guild's Discord application. Create the application and bot in the Discord Developer Portal, invite the bot to the intended server with the bot and `applications.commands` scopes, then run:

~~~sh
distime login
distime lint
distime doctor
~~~

Keep the token inside the project-local `.distime/` directory. Never commit it or paste it into a guide, issue, or chat.

The steward rings the bell. Start the runtime with `distime run` and ask Discord to invoke `/hello`. A reply appears. The guild finally has a door that opens.

Mira pins the first successful response above the desk. “Good,” she says, “but a guild that cannot remember its members is only a meeting place.” 
