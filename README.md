# Distime

A small, declarative Rust runtime for single-guild Discord bots. Define commands, views, events, and jobs in JSON; write behavior and data operations in SurrealQL; let Distime validate, connect, and run the application.

> **Status: prototype.** Distime is evolving and is not production-ready yet.

## Install

Requires a Rust toolchain. From the repository root, run:

```sh
cargo install --path cli
```

This installs the `distime` command in Cargo's binary directory (usually `~/.cargo/bin`). Make sure that directory is on your `PATH`.

## Get started

Create a project and connect it to the guild the bot will serve:

```sh
distime new my-bot
cd my-bot
distime login
```

Then validate the project and local setup before starting the runtime:

```sh
distime lint
distime doctor
distime test
distime run
```

## Learn and inspect

Distime includes three complementary documentation surfaces:

- `distime guide` walks through concepts and complete workflows, from the first bot to operations and troubleshooting.
- `distime spec` is the language reference for declarations, functions, `$ctx`, and return controls.
- `distime explain <command>` documents the CLI with usage, behavior, examples, and related commands.

Use `distime search <phrase>` to search the guide, language reference, CLI documentation, and project declarations. `distime overview` summarizes systems, routes, configuration, and interactive IDs. `distime colors` browses the shared Radix-inspired palette. `distime disasm` and `distime graph` help inspect the compiled project and its cross-system dependencies.

Documentation code fences support syntax highlighting for JSON, SurrealQL/SQL, shell, and other common languages. Diagnostics and source excerpts use the same semantic theme as the rest of the CLI. `distime set theme.mode light` switches the CLI's palette scheme; `distime colors` shows the available color scales.

For operations, `distime status` reads runtime health, Gateway state, and queue metrics, and distinguishes a running process from a healthy Gateway/scheduler state. `distime db status`, `migrations`, and `schema` inspect local SurrealDB scopes; `distime db migrate` plans migration work and only applies it with the explicit `--apply --yes` flags, then verifies the migration ledger. `distime db backup` and `restore` provide portable exports and non-destructive restores into a new directory. Stop the bot before database inspection, migration, and backup commands. `distime run` and these maintenance commands share an OS-level project lock, held for the entire operation; it coordinates Distime processes on filesystems with advisory-lock support but does not constrain external programs that ignore the lock. `db restore` writes only to a separate destination and does not change the active database path.

Use `--json` on supported commands when a script, editor, or AI assistant needs structured output. Human terminal presentation is not intended to be a machine-readable interface.

## License

[Mozilla Public License 2.0](LICENSE). Radix-derived palette data is separately attributed under the MIT license in `colors/`.










I think these ideas fit together extremely well. And I particularly like the possibility that **commands, Discord events, jobs, and rendering all become different ways of entering the same application API system.**

That gives Distime a much simpler conceptual model:

- An API is an operation the application exposes internally.
- A function is reusable logic used by those operations.
- A type describes the data those operations accept and return.
- A trigger determines when an operation is invoked.
- The Rust runtime connects Discord and time-based triggers to the database.

That's a coherent system. You're not building four different handler architectures anymore.

There are two details I'd distinguish, though, before designing it.

## **1. Events and jobs can share the API execution model**

Your proposed paths make sense:

```
/economy/events/message_create
/economy/jobs/calculate_market_prices
```

For example:

```
DEFINE API "/economy/events/message_create"
    FOR post
    THEN {
        -- Process the Discord message event.
        RETURN {
            status: 200,
            body: {
                processed: true
            }
        };
    };

DEFINE API "/economy/jobs/calculate_market_prices"
    FOR post
    THEN {
        -- Calculate and store updated market prices.
        RETURN {
            status: 200,
            body: {
                completed: true
            }
        };
    };
```

These are illustrative handler shapes. The important part is that both are ordinary SurrealDB API definitions.

The Rust SDK supports invoking API endpoints with `.api().post(path, body)`. The call uses `api::invoke` internally, works with the embedded engine, and can also run through a transaction. No HTTP listener is needed.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://surrealdb.com\&sz=32)

SurrealDB Docs



I'd use `POST` for both of these trigger types. They represent incoming work, potentially with side effects.

The runtime could then follow naming conventions:

| API route convention                    | Invoker                    |
| --------------------------------------- | -------------------------- |
| `/economy/events/message_create`        | Discord Gateway dispatcher |
| `/economy/events/member_join`           | Discord Gateway dispatcher |
| `/economy/jobs/calculate_market_prices` | Scheduler                  |
| `/economy/jobs/daily_rewards`           | Scheduler                  |

This is particularly elegant because several systems can subscribe to the same Discord event without any system knowing about the others.

For instance, a `message_create` event could invoke:

```
/economy/events/message_create
/community/events/message_create
/moderation/events/message_create
```

Each handler gets its own invocation and failure boundary.

**One important distinction:** a Discord Gateway event is not the same as SurrealDB's `DEFINE EVENT`. SurrealDB's event mechanism reacts to database record changes. It can execute synchronously in the transaction that changed the record, or use its asynchronous event processing mechanism.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://surrealdb.com\&sz=32)

SurrealDB+1



I would preserve both capabilities:

- Distime API routes for application entry points.
- Native `DEFINE EVENT` for database-level reactions.

They solve different problems, and Distime doesn't need to wrap the latter unnecessarily.

There is one caveat with jobs that I would preserve in the design.

An API endpoint describes **what executes**, but not necessarily **when it executes**.

For Gateway events, you can infer the subscription from the endpoint path. The runtime sees an API under `/economy/events/message_create` and registers economy as a `message_create` consumer.

Jobs need a little more information:

```
/economy/jobs/calculate_market_prices
```

tells the scheduler what to invoke, but not whether it should run every hour, every day, on a particular date, or only when manually requested.

I would separate the handler from its scheduling policy. Perhaps a small `jobs.toml` declaration or a scheduler section in `.distime`:

```
[jobs.economy.calculate_market_prices]
schedule = "0 * * * *"
timezone = "UTC"
overlap = "skip"
```

The scheduler invokes the API path. The API is the only handler implementation.

That means you can remove the duplicated JSON handler declaration and SurrealQL handler function without pretending that scheduling metadata doesn't need to exist.

I'd also give each invocation a standard context:

```
{
  "kind": "job",
  "name": "calculate_market_prices",
  "scheduled_for": "...",
  "fired_at": "...",
  "run_id": "...",
  "attempt": 1,
  "params": {}
}
```

For Discord events, the context would contain the event name, payload, receipt time, and available shard information.

Each consumer should have its own delivery/retry state. One failed event handler should not prevent the other systems from handling the same Gateway event.

## **2.&#x20;**`DEFINE TYPE`**&#x20;might eliminate a surprisingly large amount of Distime code**

This is probably the most important discovery in your message.

SurrealDB 4's `DEFINE TYPE` supports named types built from:

- Primitive types.
- String unions.
- Object types.
- Other named types.
- Assertions and defaults.

Named types can be used in field definitions, function arguments, function return types, and explicit casts.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://surrealdb.com\&sz=32)

SurrealDB Docs

[image](https://www.google.com/s2/favicons?domain=https://surrealdb.com\&sz=32)

SurrealDB Docs



For example:

```
DEFINE TYPE economy_purchase_request AS {
    item_id: string,
    quantity: int,
    request_id: string
};

DEFINE TYPE economy_purchase_result AS {
    success: bool,
    transaction_id: option<string>,
    message: string
};
```

Then:

```
DEFINE FUNCTION OVERWRITE fn::economy::purchase(
    $input: economy_purchase_request
) -> economy_purchase_result {
    -- Purchase implementation.
};
```

And your API can explicitly validate its incoming body:

```
DEFINE API "/economy/purchase"
    FOR post
    THEN {
        LET $input = <economy_purchase_request>$request.body;

        RETURN {
            status: 200,
            body: fn::economy::purchase($input)
        };
    };
```

The cast is important. An API request body is not automatically converted into your named type merely because that type exists. You need to actually use the type at the boundary.

Also, object types are strict: missing fields and extra fields are rejected. That's very much in line with the unforgiving design you want.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://surrealdb.com\&sz=32)

SurrealDB Docs



### **What this changes for Distime**

I would reconsider every custom type/schema system you planned to create.

| Distime responsibility          | Better source of truth                        |
| ------------------------------- | --------------------------------------------- |
| Database record structure       | `DEFINE TABLE`, `DEFINE FIELD`, `DEFINE TYPE` |
| Reusable application data types | `DEFINE TYPE`                                 |
| Function parameters and results | SurrealQL function signatures                 |
| API request contracts           | Named types + explicit casts                  |
| API responses                   | Named return types                            |
| Distime route metadata          | Distime declarations                          |
| Discord payload validation      | Distime compiler                              |

In particular, I would avoid maintaining a JSON schema for something that already has a SurrealDB named type.

Your compiler can execute the migrations against an in-memory database, inspect the real definitions, and use the database engine to validate type behavior. Distime then adds the cross-boundary checks that SurrealDB cannot know about.

One warning: types are not disposable aliases. Changing a type that's already used by fields or functions can be a breaking schema operation. SurrealDB checks existing values when a type is overwritten, and changing a string union in use has additional restrictions. These changes need to be treated as migrations, not casual edits.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://surrealdb.com\&sz=32)

SurrealDB Docs



## **3. The standard library: I'd make it a first-class part of Distime**

I agree that this could be one of Distime's biggest selling points.

I'd organize it into three layers.

**Database standard library**

Reusable SurrealQL utilities, types, and database patterns.

```
fn::std::validation::...
fn::std::format::...
fn::std::pagination::...
fn::std::time::...
fn::std::snowflake::...
```

**Discord standard library**

Typed Discord operations, permission helpers, interaction handling, message construction, attachments, and durable effects.

```
fn::distime::discord::...
fn::distime::interaction::...
fn::distime::components::...
fn::distime::effects::...
```

**Developer standard library**

Compiler utilities, testing facilities, diagnostics, tracing, formatting, and project inspection.

```
distime trace
distime test
distime explain
distime inspect
```

I would prioritize the boring-but-essential things first:

- Snowflake validation and conversion.
- Discord permission and role helpers.
- Safe message construction and chunking.
- Pagination.
- Time and duration helpers.
- Input validation.
- Common embeds and Components V2 patterns.
- Interaction response helpers.
- Durable Discord effects.
- Job scheduling and idempotency helpers.

And I'd make the built-ins discoverable.

For example:

```
distime explain std
distime explain std pagination
distime explain std discord
distime explain std effects
```

Every standard-library feature should have a documented contract, examples, constraints, and tests.

I would also make the built-ins versioned alongside Distime's compiler and runtime. An artifact should know which standard-library version it expects. That prevents an application from silently changing behavior because the framework was updated.

## **4.&#x20;**`distime explain`**: I really want you to pursue the rustc model**

This is an excellent idea, and I think it should become much more ambitious than a normal documentation command.

You specifically mentioned `rustc --explain`. That's the right inspiration.

Imagine receiving:

```
error[DTM-E1024]: API target does not exist

  --> systems/economy/commands/purchase.json:8:14
   |
 8 |   "execute": "economy.purchase"
   |              ^^^^^^^^^^^^^^^^^

The API target 'economy.purchase' could not be resolved.
```

Then:

```
distime explain DTM-E1024
```

And Distime explains:

1. What the error means.
2. Why it occurs.
3. How API targets are resolved.
4. Common causes.
5. Incorrect and correct examples.
6. How to fix the current project.

I'd give stable codes to all Distime-owned diagnostics.

For example, the following are illustrative code groups:

| Code family | Subject                      |
| ----------- | ---------------------------- |
| `DTM-1xxx`  | Project and source structure |
| `DTM-2xxx`  | API and function resolution  |
| `DTM-3xxx`  | Types and contracts          |
| `DTM-4xxx`  | Discord declarations         |
| `DTM-5xxx`  | Migrations and database      |
| `DTM-6xxx`  | Compilation and artifacts    |
| `DTM-7xxx`  | Deployment and runtime       |

And `explain` should support both concepts and errors:

```
distime explain api
distime explain function
distime explain type
distime explain migration
distime explain execute
distime explain render

distime explain DTM-1024
distime explain DTM-5012
```

One architectural recommendation: have a single diagnostic registry generate the CLI explanations, LSP diagnostic metadata, error links, and reference documentation.

Don't maintain one description in the compiler, another in the CLI, and another in the website.

Also, distinguish Distime errors from underlying SurrealDB errors. Preserve SurrealDB's original message, but add Distime context and an explanation when possible. Don't obscure the database's own diagnostics.

## **5. The story guide: this could genuinely be special**

I love the idea of making the guide entertaining rather than treating it as a reference manual.

I'd build one continuous fictional setting.

For example, **The Lantern Guild**.

It starts as a tiny Discord community. It gradually grows, and the reader builds the systems that allow it to operate.

[Chat, roleplay, and learn more about Violet on Spellbound](https://images.openai.com/static-rsc-4/y63D0XsbTanyc8Gb4mL2Y_tkr1PW9YzhLwtHM58eMzcpOfjhY3Mosxi-EAJ4S4VxPavMoM3B-spBI42jw9_LCtyJcBkAu3j-B5Ufn0S0fKE_qWE3Oe48_uUazq676M-m9N-65MD8W2euDythEalAfNhpngFnG5rhkYxH9ubzmd4?purpose=inline)

[tryspellbound.com](https://www.tryspellbound.com/app/characters/879/violet?utm_source=chatgpt.com)

# **The Lantern Guild**

A fictional guild. A growing community. One Discord application.

1. **Chapter 1 — A Place to Gather**

   Create the guild, configure its application, and welcome its first members.
2. **Chapter 2 — The Guild Ledger**

   Introduce SurrealDB, tables, fields, named types, and migrations.
3. **Chapter 3 — The First Requests**

   Create commands and learn how Discord interactions enter the application.
4. **Chapter 4 — The Guild's Treasury**

   Build reusable functions, APIs, transactions, balances, and rewards.
5. **Chapter 5 — The Marketplace**

   Create purchases, inventories, views, and components.
6. **Chapter 6 — The Town Watch**

   Build moderation, Gateway event handlers, permission checks, and audit records.
7. **Chapter 7 — The Adventurers' Desk**

   Introduce jobs, recurring work, retries, and scheduling.
8. **Chapter 8 — A Guild That Remembers**

   Add signals, durable effects, and independent event reactions.
9. **Chapter 9 — Preparing for the Festival**

   Build, test, inspect, and deploy an immutable application artifact.

The trick is to make the narrative actually matter.

Don't just put a fantasy paragraph before a normal technical tutorial.

For example:

> The guild treasurer has discovered that several adventurers have been charged twice for the same sword. The guild needs a proper transaction system.

Then you introduce database transactions, idempotency, and typed purchase APIs through the actual problem.

Every chapter should have:

- A narrative introduction.
- A concrete objective.
- The implementation.
- A working result.
- A small challenge.
- A transition into the next chapter.

And the examples should be executable and tested. A story that teaches invalid syntax is still a bad reference.

## **6. One design decision I'd make now**

I would define the authoritative language model before developing all these features.

Something like this:

| Distime concept            | Native implementation               |
| -------------------------- | ----------------------------------- |
| Application entry point    | `DEFINE API`                        |
| Reusable utility           | `DEFINE FUNCTION`                   |
| Data model                 | `DEFINE TABLE` / `DEFINE FIELD`     |
| Shared type                | `DEFINE TYPE`                       |
| Database reaction          | `DEFINE EVENT`                      |
| Schema evolution           | Versioned SurrealQL migrations      |
| Discord event trigger      | Conventional API route              |
| Scheduled job trigger      | Scheduler metadata targeting an API |
| Rendering                  | Distime view system                 |
| External Discord operation | Distime effect system               |
| Application lifecycle      | Build / deploy / run                |

This is the contract everything else should follow.

The compiler, standard library, guide, LSP, simulator, and explain system should all be built around the same definitions.

And one more thing: don't rush to make every feature available in the first standard-library release. Start with the things every application needs, then expand based on actual gaps.

## **Where I'd start working together**

I'm genuinely enthusiastic about helping develop this, including the Rust implementation, SurrealQL standard library, formal language reference, diagnostics, and the Lantern Guild guide.

I would start with a small **Distime language foundation**:

1. Finalize the API route conventions for commands, Gateway events, and jobs.
2. Define how `DEFINE TYPE` is used for application contracts.
3. Define the standard request context and response contract.
4. Specify rendering and external-effect semantics.
5. Establish the diagnostic registry.

Then the standard library and documentation can grow on top of a stable foundation rather than forcing us to rewrite them every time the language changes.

My strongest recommendation is to make `distime explain` and the diagnostic registry part of the compiler from the beginning. A framework that is strict and unforgiving should be exceptionally good at explaining *why* something is wrong.

And that's an identity I really like for Distime: **it doesn't merely give you tools to build an application; it teaches you how the application works, verifies what you've built, and tells you exactly what to fix when you've made a mistake.**
