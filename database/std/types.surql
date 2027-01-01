-- Standard types are loaded before the functions that use them.

DEFINE TYPE OVERWRITE distime_snowflake AS string
    CONSTRAINT looks_like_snowflake
    ASSERT string::len($value) >= 17 AND string::len($value) <= 20
       AND string::is_numeric($value)
    COMMENT 'A Discord ID.';

-- Semantic aliases: inner checks run first, zero extra cost.
DEFINE TYPE OVERWRITE distime_user_id    AS distime_snowflake;
DEFINE TYPE OVERWRITE distime_guild_id   AS distime_snowflake;
DEFINE TYPE OVERWRITE distime_channel_id AS distime_snowflake;
DEFINE TYPE OVERWRITE distime_role_id    AS distime_snowflake;
DEFINE TYPE OVERWRITE distime_message_id AS distime_snowflake;

DEFINE TYPE OVERWRITE distime_message_content AS string
    CONSTRAINT discord_limit ASSERT string::len($value) <= 2000
    COMMENT "Discord's own limit.";

DEFINE TYPE OVERWRITE distime_http_status AS int
    CONSTRAINT valid_range ASSERT $value >= 100 AND $value <= 599;

-- Union members are schema migrations: use ALTER TYPE ADD VALUE or RENAME VALUE.
-- OVERWRITE cannot change a string union while fields or functions use it.
DEFINE TYPE IF NOT EXISTS distime_verdict AS 'commit' | 'rollback'
    COMMENT 'Whether the runtime commits or cancels the invocation transaction.';
DEFINE TYPE IF NOT EXISTS distime_defer   AS 'ephemeral' | 'public' | 'update';
DEFINE TYPE IF NOT EXISTS distime_scope AS 'user' | 'channel' | 'guild';
DEFINE TYPE IF NOT EXISTS distime_effect_state AS 'pending' | 'running' | 'retry_wait' | 'done' | 'dead';
DEFINE TYPE IF NOT EXISTS distime_schedule_state AS 'pending' | 'done' | 'dead';
ALTER TYPE distime_schedule_state ADD VALUE IF NOT EXISTS 'running';
DEFINE TYPE IF NOT EXISTS distime_route_kind AS 'commands' | 'components' | 'modals' | 'autocomplete' | 'events' | 'jobs';

DEFINE TYPE IF NOT EXISTS distime_effect_kind AS
    'discord.message.create' | 'discord.message.edit' | 'discord.message.delete'
    | 'discord.reaction.add' | 'discord.member.role.add' | 'discord.member.role.remove'
    | 'discord.member.timeout' | 'discord.member.kick' | 'discord.member.ban'
    | 'distime.job.schedule';


DEFINE TYPE OVERWRITE distime_choices AS array
    CONSTRAINT discord_limit ASSERT array::len($value) <= 25;

DEFINE TYPE IF NOT EXISTS distime_tx           AS 'commit' | 'rollback';
DEFINE TYPE IF NOT EXISTS distime_response_kind AS 'none' | 'data' | 'reply' | 'render' | 'deny' | 'choices';
DEFINE TYPE IF NOT EXISTS distime_outbox_state AS 'pending' | 'running' | 'retry_wait' | 'done' | 'dead';
DEFINE TYPE IF NOT EXISTS distime_cooldown_scope AS 'user' | 'channel' | 'guild';

DEFINE TYPE OVERWRITE distime_identifier AS string
    CONSTRAINT three_unicode_scalars
    ASSERT string::len($value) = 3;

DEFINE TYPE OVERWRITE distime_event_declaration AS {
    id: distime_identifier,
    ignore_bots: option<bool>,
    channels: option<array<distime_snowflake>>
};

DEFINE TYPE OVERWRITE distime_cron AS string
    CONSTRAINT not_empty ASSERT string::len(string::trim($value)) > 0
    COMMENT 'Five-field cron, minute granularity, UTC.';

DEFINE TYPE IF NOT EXISTS distime_job_capability AS
    'discord.guild_invites.read';

DEFINE TYPE OVERWRITE distime_job_declaration AS {
    id: distime_identifier,
    cron: option<distime_cron>,
    capabilities: option<array<distime_job_capability>>
};

DEFINE TYPE OVERWRITE distime_job_meta AS {
    cron: option<distime_cron>,
    capabilities: option<array<distime_job_capability>>
};

DEFINE TYPE OVERWRITE distime_cooldown_definition AS {
    mode: distime_cooldown_scope,
    time: int
};

DEFINE TYPE OVERWRITE distime_middleware AS {
    defer: option<distime_defer>,
    cooldown: option<distime_cooldown_definition>,
    limit: option<int>,
    ttl: option<int>
};


DEFINE TYPE OVERWRITE distime_count AS int
    CONSTRAINT not_negative ASSERT $value >= 0 DEFAULT 0;
