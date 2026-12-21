# Jobs and scheduling

Jobs let a system run a function pipeline without a live user interaction. Distime supports recurring cron jobs and one-shot job templates. Both use the same step pipeline model as commands and events, but their scheduling and recovery behavior differ.

## Recurring jobs

A job with a `cron` field is armed when Distime starts and re-armed when its system is hot-reloaded.

```json
{
  "daily-summary": {
    "cron": "0 9 * * *",
    "steps": [
      { "name": "build_summary" }
    ],
    "params": {
      "audience": {
        "type": "string",
        "default": "staff"
      }
    }
  }
}
```

Cron expressions use five fields and have minute-level granularity. The scheduler calculates upcoming times against UTC. A recurring job has no caller supplying parameters at fire time, so every declared parameter needs a default.

Use UTC deliberately. If the intended schedule follows a local clock that observes daylight-saving changes, define how you want those changes handled rather than assuming a UTC cron expression will follow them.

## One-shot templates

A job without `cron` is a template. It does not fire on its own; a function schedules an instance by returning a `schedule` object.

```json
{
  "remind-member": {
    "steps": [
      { "name": "send_reminder" }
    ],
    "params": {
      "user_id": { "type": "string" },
      "message": { "type": "string" }
    }
  }
}
```

A function can schedule it:

```surql
DEFINE FUNCTION OVERWRITE fn::schedule_member_reminder($ctx: object) {
    RETURN {
        schedule: {
            job: "remind-member",
            at: time::now() + 2h,
            params: {
                user_id: $ctx.user_id,
                message: "Your event starts soon."
            }
        },
        reply: {
            content: "Reminder scheduled.",
            ephemeral: true
        }
    };
};
```

The `at` value must be a future RFC3339 datetime. Distime checks that the named template exists and validates its parameters when the schedule is registered. The parameters are bound again when the job fires, because a template may have changed between scheduling and execution.

Only a template—a job without `cron`—accepts one-shot instances. Job names are unique across the project.

## Persistence and delivery semantics

One-shot instances are persisted in the owning system's database. When the runtime starts, pending instances are loaded and overdue instances are scheduled immediately.

The scheduler provides **at-least-once behavior across crashes, not exactly-once execution**. If the process stops before a completed pipeline is recorded and the scheduled row is retired, the instance can run again after restart. A hard failure leaves the pending row available for another attempt. A pipeline that returns a normal error control is treated as a completed run by the job handler, so distinguish business outcomes from failures that should be retried.

Any job that sends a message, changes an external service, or performs an irreversible action should be idempotent. Give the operation a stable identity and record enough state to recognize a retry.

## Job context

A job function receives:

- `$ctx.kind`, which is `job`.
- `$ctx.job`, the job name.
- `$ctx.params`, the bound instance parameters.
- `$ctx.fired_at`, an RFC3339 timestamp.

Jobs have no interaction to answer. Return an outbound message with a `channel` field, return a message view with `render` and `channel`, or return data for the next function in the pipeline.

## Reload behavior

A system reload replaces its recurring schedule entries from the new job declarations. One-shot instances are persisted promises and survive ordinary reloads. If a template is removed before a pending instance fires, the runtime logs that the template no longer exists and drops that instance.
