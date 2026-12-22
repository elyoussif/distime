# Standard semantic types

The standard library installs semantic types for Discord IDs and common runtime contracts before project migrations run.

## Discord identifiers

- distime_snowflake is a string constrained to 17–20 numeric characters.
- distime_user_id is an alias of distime_snowflake.
- distime_channel_id is an alias of distime_snowflake.
- distime_role_id is an alias of distime_snowflake.
- distime_message_id is an alias of distime_snowflake.
- distime_message_content is a string constrained to Discord's 2,000-character message content limit.

These types validate shape. They do not prove that a Discord object exists or that the bot has permission to use it.

## Other standard types

The standard library also defines types for HTTP status ranges, autocomplete choice arrays (maximum 25), identifiers, non-negative counts, cron expressions, effect kinds, effect delivery state, schedule state, defer mode, and transaction verdicts.

Scalar and object types are re-applied by the standard-library bootstrap. String union types are intentionally not blindly overwritten: changing union members is a schema migration and must preserve existing field/function contracts.

Related: distime explain type and distime explain std core.
