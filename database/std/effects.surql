DEFINE TABLE OVERWRITE distime_scheduled SCHEMAFULL;
DEFINE FIELD OVERWRITE system       ON distime_scheduled TYPE string;
DEFINE FIELD OVERWRITE job          ON distime_scheduled TYPE string;
DEFINE FIELD OVERWRITE at           ON distime_scheduled TYPE datetime;
DEFINE FIELD OVERWRITE params       ON distime_scheduled TYPE object FLEXIBLE DEFAULT {};
DEFINE FIELD OVERWRITE state        ON distime_scheduled TYPE distime_schedule_state DEFAULT 'pending';
DEFINE FIELD OVERWRITE available_at ON distime_scheduled TYPE datetime DEFAULT time::now();
DEFINE FIELD OVERWRITE attempts     ON distime_scheduled TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE claim_generation ON distime_scheduled TYPE int DEFAULT 0
    MIGRATE EXISTING ROWS AS distime_scheduled_claim_generation_v1 USING 0;
DEFINE FIELD OVERWRITE lease_until  ON distime_scheduled TYPE option<datetime>;
DEFINE FIELD OVERWRITE created_at   ON distime_scheduled TYPE datetime DEFAULT time::now();
DEFINE FIELD OVERWRITE completed_at ON distime_scheduled TYPE option<datetime>;
DEFINE FIELD OVERWRITE last_error   ON distime_scheduled TYPE option<string>;

DEFINE TYPE OVERWRITE distime_event_state AS string
    ASSERT $value IN ['pending', 'running', 'retry_wait', 'done', 'dead'];
DEFINE TABLE OVERWRITE distime_event_deliveries SCHEMAFULL;
DEFINE FIELD OVERWRITE system       ON distime_event_deliveries TYPE string;
DEFINE FIELD OVERWRITE event        ON distime_event_deliveries TYPE string;
DEFINE FIELD OVERWRITE payload      ON distime_event_deliveries TYPE object FLEXIBLE;
DEFINE FIELD OVERWRITE session_id   ON distime_event_deliveries TYPE string;
DEFINE FIELD OVERWRITE sequence     ON distime_event_deliveries TYPE int;
DEFINE FIELD OVERWRITE state        ON distime_event_deliveries TYPE distime_event_state DEFAULT 'pending';
DEFINE FIELD OVERWRITE attempts     ON distime_event_deliveries TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE claim_generation ON distime_event_deliveries TYPE int DEFAULT 0
    MIGRATE EXISTING ROWS AS distime_event_claim_generation_v2 USING 0;
DEFINE FIELD OVERWRITE created_at   ON distime_event_deliveries TYPE datetime DEFAULT time::now();
DEFINE FIELD OVERWRITE available_at ON distime_event_deliveries TYPE datetime DEFAULT time::now();
DEFINE FIELD OVERWRITE lease_until  ON distime_event_deliveries TYPE option<datetime>;
DEFINE FIELD OVERWRITE completed_at ON distime_event_deliveries TYPE option<datetime>;
DEFINE FIELD OVERWRITE last_error   ON distime_event_deliveries TYPE option<string>;

DEFINE TABLE OVERWRITE distime_outbox SCHEMAFULL;
DEFINE FIELD OVERWRITE kind         ON distime_outbox TYPE distime_effect_kind;
DEFINE FIELD OVERWRITE payload      ON distime_outbox TYPE object FLEXIBLE;
DEFINE FIELD OVERWRITE key          ON distime_outbox TYPE string DEFAULT <string>rand::uuid::v4();
DEFINE FIELD OVERWRITE state        ON distime_outbox TYPE distime_effect_state DEFAULT 'pending';
DEFINE FIELD OVERWRITE attempts     ON distime_outbox TYPE int DEFAULT 0;
DEFINE FIELD OVERWRITE created_at   ON distime_outbox TYPE datetime DEFAULT time::now();
DEFINE FIELD OVERWRITE available_at ON distime_outbox TYPE datetime DEFAULT time::now();
DEFINE FIELD OVERWRITE lease_until  ON distime_outbox TYPE option<datetime>;
DEFINE FIELD OVERWRITE locked_by    ON distime_outbox TYPE option<string>;
DEFINE FIELD OVERWRITE delivered_at ON distime_outbox TYPE option<datetime>;
DEFINE FIELD OVERWRITE last_error   ON distime_outbox TYPE option<string>;
DEFINE INDEX OVERWRITE distime_outbox_key ON distime_outbox FIELDS key UNIQUE;
DEFINE INDEX OVERWRITE distime_outbox_due ON distime_outbox FIELDS state, available_at;
DEFINE INDEX OVERWRITE distime_outbox_lease ON distime_outbox FIELDS state, lease_until;

DEFINE FUNCTION OVERWRITE fn::distime::emit($kind: distime_effect_kind, $payload: object, $key: option<string>) -> record<distime_outbox> {
    LET $resolved_key = $key ?? <string>rand::uuid::v4();
    LET $row = INSERT INTO distime_outbox (kind, payload, key)
        VALUES ($kind, $payload, $resolved_key)
        ON DUPLICATE KEY UPDATE key = $input.key
        RETURN AFTER;
    IF $row[0].kind != $kind OR $row[0].payload != $payload {
        THROW "outbox idempotency key is already used for a different effect";
    };
    // A matching replay returns the original row without changing its payload
    // or delivery state. The unique key also fences concurrent inserts.
    RETURN $row[0].id;
} COMMENT "Record an effect inside the caller's transaction. A stable key returns its original record only when kind and payload match; mismatched reuse throws. Returns a record id, NOT a result.";

DEFINE FUNCTION OVERWRITE fn::distime::discord::send($channel: distime_channel_id, $content: distime_message_content) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.message.create', { channel: $channel, content: $content }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::edit($channel: distime_channel_id, $message: distime_message_id, $content: distime_message_content) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.message.edit', { channel: $channel, message: $message, content: $content }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::delete($channel: distime_channel_id, $message: distime_message_id) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.message.delete', { channel: $channel, message: $message }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::react($channel: distime_channel_id, $message: distime_message_id, $emoji: string) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.reaction.add', { channel: $channel, message: $message, emoji: $emoji }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::role_add($member: distime_user_id, $role: distime_role_id, $reason: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.member.role.add', { member: $member, role: $role, reason: $reason }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::role_remove($member: distime_user_id, $role: distime_role_id, $reason: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.member.role.remove', { member: $member, role: $role, reason: $reason }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::timeout($member: distime_user_id, $until: datetime, $reason: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.member.timeout', { member: $member, until: $until, reason: $reason }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::kick($member: distime_user_id, $reason: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.member.kick', { member: $member, reason: $reason }, NONE);
};
DEFINE FUNCTION OVERWRITE fn::distime::discord::ban($member: distime_user_id, $reason: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('discord.member.ban', { member: $member, reason: $reason }, NONE);
};

DEFINE FUNCTION OVERWRITE fn::distime::schedule($system: string, $job: string, $at: datetime, $values: object, $key: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::emit('distime.job.schedule', { system: $system, job: $job, at: $at, params: $values }, $key);
} COMMENT "Schedule a namespaced job inside the caller's transaction. Pass a stable key for idempotency.";

DEFINE FUNCTION OVERWRITE fn::distime::schedule_in($system: string, $job: string, $delay: duration, $values: object, $key: option<string>) -> record<distime_outbox> {
    RETURN fn::distime::schedule($system, $job, time::now() + $delay, $values, $key);
};


-- Receipts for channel messages posted by the event/job outbound pipeline.
-- A stable receipt key lets later jobs edit the exact message that was created.
DEFINE TABLE OVERWRITE distime_message_receipts SCHEMAFULL;
DEFINE FIELD OVERWRITE channel ON distime_message_receipts TYPE distime_channel_id;
DEFINE FIELD OVERWRITE message ON distime_message_receipts TYPE distime_message_id;
DEFINE FIELD OVERWRITE created_at ON distime_message_receipts TYPE datetime DEFAULT time::now();

DEFINE FUNCTION OVERWRITE fn::distime::discord::receipt($key: string) -> option<distime_message_id> {
    LET $receipts = SELECT VALUE message
        FROM distime_message_receipts
        WHERE id = type::record('distime_message_receipts', $key)
        LIMIT 1;
    RETURN $receipts[0] ?? NONE;
} COMMENT "Read the Discord message id persisted for an outbound message receipt_key.";
