-- std/types.surql  (must load BEFORE functions: no forward references)

DEFINE TYPE IF NOT EXISTS distime_event_filters AS {
    ignore_bots: option<bool>,
    channels: option<array<distime_snowflake>>
};

DEFINE TYPE IF NOT EXISTS distime_snowflake AS string
    CONSTRAINT looks_like_snowflake
    ASSERT string::len($value) >= 17 AND string::len($value) <= 20
       AND string::is_numeric($value)
    COMMENT 'A Discord ID.';

-- Semantic aliases: inner checks run first, zero extra cost.
DEFINE TYPE IF NOT EXISTS distime_user_id    AS distime_snowflake;
DEFINE TYPE IF NOT EXISTS distime_channel_id AS distime_snowflake;
DEFINE TYPE IF NOT EXISTS distime_role_id    AS distime_snowflake;

DEFINE TYPE IF NOT EXISTS distime_message_content AS string
    CONSTRAINT discord_limit ASSERT string::len($value) <= 2000
    COMMENT "Discord's own limit.";

DEFINE TYPE IF NOT EXISTS distime_http_status AS int
    CONSTRAINT valid_range ASSERT $value >= 100 AND $value <= 599;

DEFINE TYPE IF NOT EXISTS distime_verdict AS 'commit' | 'rollback'
    COMMENT 'Whether the runtime commits or cancels the invocation transaction.';
DEFINE TYPE IF NOT EXISTS distime_defer   AS 'ephemeral' | 'public' | 'update';
DEFINE TYPE IF NOT EXISTS distime_scope AS 'user' | 'channel' | 'guild';
DEFINE TYPE IF NOT EXISTS distime_effect_state AS 'pending' | 'running' | 'done' | 'retry_wait' | 'dead';
DEFINE TYPE IF NOT EXISTS distime_route_kind AS 'commands' | 'components' | 'modals' | 'autocomplete' | 'events' | 'jobs';

-- Declaration order IS lifecycle order: ORDER BY state sorts correctly for free.
DEFINE TYPE IF NOT EXISTS distime_effect_state AS
    'pending' | 'running' | 'retry_wait' | 'done' | 'dead'
    DEFAULT 'pending';

DEFINE TYPE IF NOT EXISTS distime_effect_kind AS
    'discord.message.create' | 'discord.message.edit' | 'discord.message.delete'
    | 'discord.reaction.add' | 'discord.member.role.add' | 'discord.member.role.remove'
    | 'discord.member.timeout' | 'discord.member.kick' | 'discord.member.ban'
    | 'distime.job.schedule';


DEFINE TYPE IF NOT EXISTS distime_choices AS array
    CONSTRAINT discord_limit ASSERT array::len($value) <= 25;

-- The no-merge invariant, enforced structurally. Object types are EXACT:
-- an extra key or a missing key is refused. A merged body cannot coerce.
DEFINE TYPE IF NOT EXISTS distime_request_body AS {
    ctx: object,
    params: object,
    options: object
};

DEFINE TYPE IF NOT EXISTS distime_job_meta AS {
    cron: option<string>,
    params: object
};

DEFINE TYPE IF NOT EXISTS distime_tx           AS 'commit' | 'rollback';
DEFINE TYPE IF NOT EXISTS distime_response_kind AS 'none' | 'data' | 'reply' | 'render' | 'deny' | 'choices';
DEFINE TYPE IF NOT EXISTS distime_route_kind   AS 'command' | 'component' | 'modal' | 'autocomplete' | 'event' | 'job';
DEFINE TYPE IF NOT EXISTS distime_outbox_state AS 'pending' | 'running' | 'retry_wait' | 'done' | 'dead';
DEFINE TYPE IF NOT EXISTS distime_cooldown_scope AS 'user' | 'channel' | 'guild';

DEFINE TYPE IF NOT EXISTS distime_identifier AS string
    CONSTRAINT lowercase_identifier
    ASSERT string::len($value) >= 1 AND string::len($value) <= 32
       AND $value = string::lowercase($value);

DEFINE TYPE IF NOT EXISTS distime_cron AS string
    CONSTRAINT not_empty ASSERT string::len(string::trim($value)) > 0
    COMMENT 'Five-field cron, minute granularity, UTC.';

DEFINE TYPE IF NOT EXISTS distime_message_content AS string
    CONSTRAINT within_discord_limit ASSERT string::len($value) <= 2000;

DEFINE TYPE IF NOT EXISTS distime_count AS int
    CONSTRAINT not_negative ASSERT $value >= 0 DEFAULT 0;
