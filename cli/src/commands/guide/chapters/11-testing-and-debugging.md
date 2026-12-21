# Testing and debugging

Distime includes several tools for answering different questions. Use the one that matches the failure: `lint` validates the project model, `doctor` checks the local setup, `test` runs simulator cases, and `trace` shows a pipeline's execution path.

## Validate the project with lint

```sh
distime lint
distime lint --json
```

`lint` parses every system, checks project-wide constraints such as duplicate routes and cross-system contracts, applies migrations to a throwaway in-memory database, and verifies pipeline steps against real function signatures. It does not connect to Discord or touch the live database.

Treat lint as part of the edit loop. Run it after changing a declaration, function signature, published endpoint, migration, component ID, or cross-system call.

## Check the local environment with doctor

```sh
distime doctor
distime doctor --json
```

`doctor` checks credentials, IDs, project paths, database accessibility, manifests, and the intents implied by event declarations. It reports whether a token is configured; it does not print the token.

## Write simulator cases

Place JSON cases under a system's `tests/` directory:

```text
systems/example/tests/
├── commands/
│   └── greet.json
├── events/
│   └── message_create.json
├── jobs/
│   └── daily-summary.json
├── views/
│   └── ticket-list.json
└── functions/
    └── format_profile.json
```

The case filename identifies the route or view being exercised. Function cases live under `functions/`. Supported case kinds are commands, events, jobs, views, and functions.

The simulator uses an in-memory database and a mock Discord client. Each case gets a fresh harness, so writes from one case do not leak into another. Expectations can inspect reply payloads, outbound messages, scheduled instances, request paths, database tables, and expected load or runtime errors.

Run the suite with:

```sh
distime test
distime test example
distime test example/command/greet
distime test --json
```

A full, unfiltered test run writes a receipt containing a fingerprint of project inputs and the Distime version. Filtered or targeted runs do not write that receipt. `distime run` warns when there is no fresh receipt; this is a reminder to test the current project, not a guarantee that production behavior has been proven.

## Trace one execution

```sh
distime trace example/command/greet
distime trace example/job/daily-summary
distime trace example/command/greet path/to/case.json
```

Trace runs the pipeline engine without sending Discord traffic or applying router-level gates such as cooldown and defer. It is useful for seeing which steps ran, how `$ctx.data` changed, and what response candidate was produced. Because it does not exercise the router, it cannot prove that a real interaction will pass every routing and acknowledgement check.

## Inspect what Distime understood

```sh
distime overview
distime disasm example
distime graph
distime search project finally
```

- `overview` summarizes systems, routes, functions, jobs, assets, intents, configuration, project health, and interactive IDs.
- `disasm` shows transformed Discord payloads and compiled routes.
- `graph` shows cross-system published-function calls.
- `search` looks through the guide, language reference, CLI documentation, and project declarations.

Use `--json` where supported when another tool needs structured output.

## Debug by narrowing the boundary

When something fails, work outward from the smallest reproducible unit:

1. Run `distime lint` to catch invalid declarations and unresolved functions.
2. Run the relevant simulator case with `distime test <target>`.
3. Run `distime trace <target>` to inspect the pipeline thread.
4. Use `distime disasm` to inspect the transformed Discord payload.
5. Use `distime doctor` for configuration, database, or intent problems.

For live-only problems, capture the relevant log output and the sanitized project summary from `distime overview --json`. Never include `.distime/config.json`, bot tokens, or webhook tokens in a bug report.
