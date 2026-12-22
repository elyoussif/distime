# Chapter 1 — A Place to Gather

## The story

The rain has finally stopped over the old road. At the edge of town, a weathered sign swings above a dark doorway: **The Lantern Guild**. Adventurers have started arriving, but there is no clerk, no ledger, and no one to answer the bell.

The guild does not need a grand system yet. It needs a place where its members can gather—and a reliable way for its keeper to open the doors.

## Objective

Create one Distime application, connect one Discord bot to the guild, and validate the starter project.

## Workshop

Create the project:

~~~sh
distime new lantern-guild
cd lantern-guild
~~~

A Distime application has one project root and one database. Its files live together:

~~~text
lantern-guild/
  commands/
  views/
  api/
  migrations/
  assets/
  tests/
  .distime/
~~~

The starter includes a /hello command, its executable API route, and a repeatable migration defining the greeting function. There are no per-feature databases to create or connect.

Create a Discord application in the Developer Portal, add its bot to the server with the bot and applications.commands scopes, then connect the project:

~~~sh
distime login
distime lint
distime doctor
~~~

The bot token is stored in the project-local .distime/ directory. Keep it out of version control and never paste it into a guide, issue, or chat.

## Working result

The project contains one /hello command. Its JSON declaration describes the Discord command, its API handles the request, and its SurrealQL function supplies reusable behavior. Lint validates the application against an isolated in-memory database.

## Challenge

Change the greeting in migrations/R__functions.surql. Run distime lint again and confirm that the command still resolves to /commands/hello.

## Next chapter

The guild can welcome adventurers, but it cannot remember them without a ledger. The steward discovers why a database needs structure—and why changes to that structure need a history.
