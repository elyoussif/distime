# Chapter 1 — A Place to Gather

## The story

The rain has finally stopped over the old road. At the edge of town, a weathered sign swings above a dark doorway: **The Lantern Guild**. Adventurers have started arriving, but there is no clerk, no ledger, and no one to answer the bell.

The guild does not need a grand system yet. It needs a place where its members can gather—and a reliable way for its keeper to open the doors.

## Objective

Create a Distime project, connect one Discord application to the guild's Discord server, and verify that the generated starter application is valid.

## Workshop

Create the project:

~~~sh
distime new lantern-guild
cd lantern-guild
~~~

The scaffold creates a starter system under systems/example/: a slash-command declaration, a matching executable API route, and a repeatable migration that defines the greeting function. The generated command is API-first and should pass the project validator without any manual edits.

Create a Discord application in the Developer Portal, add its bot to the server with the bot and applications.commands scopes, then connect the project:

~~~sh
distime login
distime doctor
distime lint
~~~

The bot token is stored in the project-local .distime/ directory. Keep that directory out of version control and never paste the token into a guide, issue, or chat.

A Distime project serves one Discord guild at a time. Systems organize related behavior inside the project; they are not separate bot applications.

## Working result

The new project contains a working /example command. Its JSON file describes the Discord command, its API file handles the request, and its SurrealQL function provides reusable behavior. Lint validates the project against an isolated in-memory database; it does not modify your live database.

## Challenge

Make the sample system belong to the Lantern Guild:

1. Rename systems/example/ to systems/guild/.
2. Rename the function namespace from fn::example::greet to fn::guild::greet in R__functions.surql and the API file.
3. Change the API path from /example/commands/example to /guild/commands/example.

Run distime lint again. The system directory, function namespace, and route path should all tell the same story.

## Next chapter

A guild can welcome people, but it cannot remember them without a ledger. In the next chapter, the steward discovers why a database schema needs rules—and why changes to those rules need a history.
