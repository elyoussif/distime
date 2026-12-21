DEFINE TABLE OVERWRITE distime_outbox SCHEMAFULL;
DEFINE FIELD OVERWRITE kind       ON distime_outbox TYPE string;
DEFINE FIELD OVERWRITE payload    ON distime_outbox TYPE object;
DEFINE FIELD OVERWRITE key        ON distime_outbox TYPE string DEFAULT rand::uuid::v4();
DEFINE FIELD OVERWRITE state      ON distime_outbox TYPE string DEFAULT 'pending'
    ASSERT $value IN ['pending','running','done','retry_wait','dead'];
DEFINE FIELD OVERWRITE attempts   ON distime_outbox TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE created_at ON distime_outbox TYPE datetime DEFAULT time::now();
DEFINE FIELD OVERWRITE last_error ON distime_outbox TYPE option<string>;
DEFINE INDEX OVERWRITE distime_outbox_key ON distime_outbox FIELDS key UNIQUE;

DEFINE FUNCTION OVERWRITE fn::distime::emit($kind: string, $payload: object, $key: option<string>) -> record<distime_outbox> {
    LET $row = CREATE distime_outbox SET kind = $kind, payload = $payload, key = $key ?? rand::uuid::v4();
    RETURN $row.id;
} COMMENT "Record an effect inside the caller's transaction. Returns a record id, NOT a result.";

DEFINE FUNCTION OVERWRITE fn::distime::discord::send($channel: string, $content: string) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.message.create', { channel: $channel, content: $content }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::edit($channel: string, $message: string, $content: string) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.message.edit', { channel: $channel, message: $message, content: $content }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::delete($channel: string, $message: string) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.message.delete', { channel: $channel, message: $message }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::react($channel: string, $message: string, $emoji: string) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.reaction.add', { channel: $channel, message: $message, emoji: $emoji }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::role_add($member: string, $role: string, $reason: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.member.role.add', { member: $member, role: $role, reason: $reason }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::role_remove($member: string, $role: string, $reason: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.member.role.remove', { member: $member, role: $role, reason: $reason }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::timeout($member: string, $until: datetime, $reason: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.member.timeout', { member: $member, until: $until, reason: $reason }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::kick($member: string, $reason: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.member.kick', { member: $member, reason: $reason }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::ban($member: string, $reason: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.member.ban', { member: $member, reason: $reason }, NONE);
};

DEFINE FUNCTION OVERWRITE fn::distime::schedule($job: string, $at: datetime, $params: object, $key: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('distime.job.schedule', { job: $job, at: $at, params: $params }, $key);
} COMMENT "Schedule inside the transaction. Pass a stable key for idempotency.";

DEFINE FUNCTION OVERWRITE fn::distime::schedule_in($job: string, $delay: duration, $params: object, $key: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::schedule($job, time::now() + $delay, $params, $key);
};
