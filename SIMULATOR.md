# Project simulator

`distime test` executes top-level SurrealQL test scripts and, during migration, continues to support the older JSON fixture directories. Tests run through an isolated application runtime with a mocked Discord HTTP client. No test sends requests to Discord or opens the production database.

## Preferred format: top-level SurrealQL scripts

New tests belong directly inside `tests/`, in lexical file-name order:

```text
tests/
  010_challenges.create.surql
  020_challenges.catch.surql
  030_challenges.complete.surql
```

Each script runs against a fresh application database. Its top-level SurrealQL statements run first, so use ordinary `CREATE`, `LET`, `UPDATE`, helper functions, and other SurrealQL to arrange state. The script then defines two hooks:

- `fn::distime::test::next($ctx)` returns the next runtime invocation descriptor, or `NONE` when the test is ready to assert.
- `fn::distime::test::assert($ctx)` inspects the completed steps and performs assertions. It must explicitly `RETURN true` to pass; throwing an error or returning any other value fails the test.

The `next` context contains `name`, zero-based `index`, `previous` (the preceding step result or `NONE`), and `steps` (all completed steps). This makes multi-step flows possible: render a message, read the generated component custom ID from the previous step, then submit a component interaction. A script may perform up to 32 runtime steps.

Supported invocation descriptors:

```surql
-- Route an actual Discord interaction through the runtime.
RETURN {
    kind: "interaction",
    payload: { /* complete Discord interaction payload */ }
};

-- Dispatch a Gateway event handler.
RETURN { kind: "event", name: "message_create", payload: { /* event */ } };

-- Run a scheduled job handler.
RETURN { kind: "job", name: "finish_drop", params: { session_id: "..." } };

-- Call a database function.
RETURN { kind: "function", name: "vrsd::challenges::definition", ctx: { key: "successful_catches" } };

-- Render a view and persist its interactive component state.
RETURN { kind: "view", name: "challenges", rows: [] };
```

An invocation descriptor may include `http_responses`, an ordered array of mock Discord responses. Each step result contains `result` or `error`, plus `reply`, `outbound`, `http_requests`, `requests`, and `schedules`. The assertion hook receives `{ name, steps }` and can query the application database directly.

The simulator installs a test-only assertion library:

```surql
fn::distime::assert::that($condition, "message");
fn::distime::assert::equal($actual, $expected, "message");
fn::distime::assert::not_equal($actual, $expected, "message");
fn::distime::assert::is_true($actual, "message");
fn::distime::assert::is_false($actual, "message");
fn::distime::assert::is_none($actual, "message");
fn::distime::assert::not_none($actual, "message");
fn::distime::assert::count($array, $expected_count, "message");
fn::distime::assert::contains($array, $expected_value, "message");
fn::distime::expect::error($error, "expected fragment", "message");
fn::distime::expect::no_error($error, "message");
```

Example:

```surql
CREATE player:alice SET goals_quota = 0;

DEFINE FUNCTION OVERWRITE fn::distime::test::next($ctx: object) {
    IF $ctx.index = 0 {
        RETURN {
            kind: "function",
            name: "vrsd::challenges::definition",
            ctx: { key: "successful_catches" }
        };
    };
    RETURN NONE;
};

DEFINE FUNCTION OVERWRITE fn::distime::test::assert($ctx: object) {
    fn::distime::assert::equal(
        $ctx.steps[0].result.name,
        "Successful catches",
        "the challenge objective should have a human-readable name"
    );
};
```

The test hooks are reserved for simulator scripts and are not part of an application's production API. Every script gets its own fresh database, so files cannot depend on one another. Top-level `.surql` scripts are sorted by file name.

## Legacy JSON fixtures

Existing tests under `tests/commands/`, `tests/events/`, `tests/jobs/`, `tests/views/`, and `tests/functions/` remain supported while projects migrate. New coverage should use top-level `.surql` scripts; the JSON fixture format is retained for compatibility, not as the preferred format.

## Fixture layout

Fixtures live in flat, kind-specific directories:

```text
tests/
  commands/
    hello.json
    admin.close.json
  events/
    message_create.json
  jobs/
    daily-report.json
  views/
    shop.json
  functions/
    app::calculate.json
```

The file name identifies the route. Dots become slashes, so `admin.close.json` exercises the `admin/close` subcommand, while `admin.moderation.timeout.json` exercises a subcommand inside a Discord subcommand group. The latter is encoded using Discord's group option type (2) and subcommand option type (1). Routes deeper than command/group/subcommand are rejected because Discord does not support another nested level. Functions use their database function name as the file stem.

Fixture folder names are exact. Unknown folders, nested fixture directories, symlinks, unreadable files, malformed JSON, or files other than `.json` (except a conventional `.gitkeep`) inside a fixture-kind directory are errors rather than silently ignored input. Keep notes and documentation at the `tests/` root.

No `tests/` directory is a valid empty test suite. Running `distime test` with no fixtures reports zero cases and does not create a success receipt. Selecting a target with no matching fixture is an error.

## Inputs by kind

Every fixture is a JSON object. The optional `expect` member describes the result to assert.

### Commands

`tests/commands/hello.json`:

```json
{
  "guild_id": "GUILD_ID",
  "channel_id": "CHANNEL_ID",
  "user_id": "USER_ID",
  "options": {
    "name": "Ada"
  },
  "resolved": {},
  "expect": {
    "reply": {
      "content": "Hello, Ada!"
    }
  }
}
```

The command route is derived from the filename. `options` and `resolved` must be objects. Omitted guild, channel, and user IDs use stable test placeholders; supplied values must be strings.

### Gateway events

`tests/events/message_create.json`:

```json
{
  "payload": {
    "id": "MESSAGE_ID",
    "guild_id": "GUILD_ID",
    "channel_id": "CHANNEL_ID",
    "content": "hello"
  },
  "expect": {
    "db": {
      "observed_messages": [
        { "message_id": "MESSAGE_ID" }
      ]
    }
  }
}
```

The event payload is passed through as written. The harness does not invent a `guild_id` or `channel_id`, because not every Discord event carries those fields. For convenience, `guild_id` and `channel_id` may instead be provided at the fixture's top level; a field must not appear in both places.

Event fixtures invoke the resolved event handler directly. They exercise the declared `ignore_bots` and channel filters, the feature API, database effects, and outbound HTTP behavior. They do **not** exercise the Gateway dispatcher boundary: home-guild rejection, session/sequence deduplication, durable inbox persistence and acknowledgement, queue admission, or replay after a disconnected session. Those guarantees require dispatcher/Gateway integration tests.

### Jobs

`tests/jobs/daily-report.json`:

```json
{
  "params": {
    "period": "daily"
  },
  "expect": {
    "reply": {
      "content": "Report prepared."
    }
  }
}
```

Job `params` must be an object of concrete values for the job API's typed route segments. Its keys and value types must match that route; it is not a parameter schema. Recurring jobs cannot require route values because cron invocations have no payload.

### Views

`tests/views/shop.json`:

```json
{
  "rows": [
    { "name": "Lantern", "price": 12 }
  ],
  "expect": {
    "render": {
      "content": "Available items"
    }
  }
}
```

The named view is rendered with the supplied `rows`. The rows member must be an array.

### Database functions

`tests/functions/app::calculate.json`:

```json
{
  "ctx": {
    "amount": 12
  },
  "expect": {
    "return": 24
  }
}
```

The function is called against the fresh application's database. `ctx` supplies the named argument values passed to the function and must be an object. This simulator fixture field is unrelated to the native API `$request.context` object.

## Mocking Discord HTTP

The mock client records every HTTP request and responds from an ordered queue:

```json
{
  "http_responses": [
    {
      "status": 200,
      "body": {
        "id": "CREATED_MESSAGE_ID"
      }
    },
    {
      "status": 204
    }
  ],
  "expect": {
    "http_requests": [
      {
        "method": "POST",
        "path": "/channels/CHANNEL_ID/messages"
      }
    ]
  }
}
```

Each response requires an integer `status` from 100 through 599. `body` is optional and defaults to null; no other response fields are accepted. Responses are consumed in request-arrival order. Requests without a queued response receive an empty 204 response. This mock never sends requests to Discord.

The `http_requests` expectation can inspect method, path, headers, and JSON body. The older `requests` expectation remains available as a simple array of paths. `outbound` contains channel message requests, and `reply` contains the final interaction response (including edits made after a defer).

## Expectations

`expect` is a partial JSON match:

- An expected object may name only the keys that matter; additional actual keys are allowed.
- Arrays must have the same length and order. Each expected array item may still be a partial object.
- The string `"<any>"` matches any value at that location.
- `db` maps table names to expected row arrays. Rows are sorted deterministically before comparison. Asking for a table that does not exist is an error, not an empty result.

A runtime failure can be asserted with `"expect": { "error": "substring" }`. A project that is expected to fail validation can use `"expect": { "load_error": "substring" }`. These two expectations are different: `error` checks the fixture invocation, while `load_error` checks project inspection and feature resolution before an application is built.

The harness also reports a `schedules` array. It includes recurring jobs registered at boot, one-shot jobs queued by a handler, and scheduler lifecycle messages. A background collector continuously drains the bounded scheduler channel; each snapshot sends an internal barrier and waits until all earlier messages have been collected. Scheduler observations are normalized and sorted for stable comparisons. The harness does not advance the clock or execute scheduled jobs.

## Reliability and receipts

The harness follows the production load sequence: inspect the project, resolve all feature sources against an isolated database, check collisions, install project migrations and the same captured `.surql` feature sources into the test database, build the application, and register recurring and persisted one-shot jobs.

Fixture discovery and project fingerprinting are deterministic. A malformed fixture or filesystem read error stops the run instead of silently dropping a case. The receipt fingerprint includes `commands/`, `views/`, `events/`, `jobs/`, `migrations/`, `assets/`, and `tests/` (and detects the retired `api/` path). Symbolic links and special files in these project inputs are rejected.

A complete successful unfiltered run writes `.distime/receipt.json` using a temporary file and atomic replacement. Partial runs do not write a receipt. `distime run` checks whether the receipt still matches the project inputs and warns when it is missing or stale; the receipt is evidence of the last complete test run, not a guarantee that Discord or the external environment is healthy.

## Running tests

```sh
distime test
distime test commands/hello
distime test events/message_create
cargo test -p sim
cargo test -p cli
cargo clippy --workspace --all-targets
cargo fmt --all -- --check
```
