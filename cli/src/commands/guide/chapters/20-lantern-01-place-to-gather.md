# Chapter 1 — A Place to Gather

## The story

The rain has finally stopped over the old road. At the edge of town, a weathered sign swings above a dark doorway: **The Lantern Guild**. Adventurers have started arriving, but there is no clerk, no ledger, and no one to answer the bell.

The guild does not need a grand system yet. It needs a place where its members can gather—and a reliable way for its keeper to open the doors.

## Objective

Create a Distime project, connect one Discord application to the guild's Discord server, and verify that the local setup is ready.

## Workshop

Create the project:

~~~sh
distime new lantern-guild
cd lantern-guild
~~~

Distime scaffolds a starter system under systems/example/, with a sample command and a repeatable migration for its function. Rename that system directory to guild when you are ready to make the project yours.

Create a Discord application in the Developer Portal, add its bot to the server with the bot and applications.commands scopes, then connect the project:

~~~sh
distime login
distime doctor
~~~

The bot token is stored in the project-local .distime/ directory. Keep that directory out of version control and never paste the token into a guide, issue, or chat.

A Distime project serves one Discord guild at a time. Systems organize related behavior inside the project; they are not separate bot applications.

## Working result

The guild now has a project directory, a selected bot and server, and a local environment that passes the doctor's checks. The starter files are ordinary JSON declarations and SurrealQL migrations you can inspect and change.

Run the initial validator:

~~~sh
distime lint
~~~

## Challenge

Rename the starter system directory from example to guild. Update its references, then run distime lint again. Give the project and system names that make sense for the application you intend to build.

## Next chapter

A guild can welcome people, but it cannot remember them without a ledger. In the next chapter, the steward discovers why a database schema needs rules—and why changes to those rules need a history.
