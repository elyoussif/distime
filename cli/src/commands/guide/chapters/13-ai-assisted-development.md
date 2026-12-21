# Using Distime with an AI assistant

Distime has a deliberately specific programming model: JSON declarations, SurrealQL functions in migrations, ordered pipelines, `finally` steps, system-scoped databases, and one serving guild. An assistant will be much more useful when it can inspect those actual files and the Distime reference instead of guessing from another Discord framework.

## Share the smallest useful project slice

For a command change, provide:

- The command JSON file.
- The migration that defines the functions named by its steps.
- The relevant view, event, or job declaration when the command interacts with one.
- The exact diagnostic from `distime lint`, `distime test`, or `distime trace`.

For cross-system work, include the published function definition and the remote step that calls it. For a schema change, include the versioned migration that owns the table.

Do not paste `.distime/`, bot tokens, webhook tokens, private config files, or database files. For a useful project summary, run:

```sh
distime overview --json
```

The overview intentionally reports whether a token is set rather than printing the token. Still review output before sharing it; project names, guild IDs, route names, and other operational details may be sensitive in your context.

## Give the assistant the actual language reference

Use the generated reference so an assistant can verify keys and behavior instead of inventing them:

```sh
distime spec --json
distime spec command --json
distime spec ctx command --json
distime spec returns --json
distime explain run --json
```

The reference vocabulary is generated from the same specification data used by Distime's validator and editor tooling. Ask the assistant to check unfamiliar fields against `distime spec` and, when behavior is subtle, against the actual implementation or a simulator case.

## A useful task brief

```text
I am working on a Distime project.
Use the current Distime format, not another Discord framework.
Inspect the relevant command JSON, migrations, functions, and views first.
Explain the execution path before proposing a change.
Use fn::<name> for local steps and fn::pub::<name> for cross-system calls.
Do not invent manifest keys or SurrealQL functions.
Keep database operations within the owning system.
After the change, list the lint, test, and trace commands to run.
```

## Ask for source-grounded changes

For a bug report, include the exact command or interaction, the fixture if one exists, expected behavior, actual behavior, and the diagnostic output. A reproducible simulator case is better than a screenshot of an unexplained failure.

When the answer depends on a runtime guarantee—such as retry behavior, transaction boundaries, response acknowledgement, or scheduler recovery—ask the assistant to cite the relevant Distime source or demonstrate it with a test. The guide describes the intended model; the implementation and tests decide what actually happens.
