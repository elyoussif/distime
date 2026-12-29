const GUILDS: u64 = 1 << 0;
const GUILD_MEMBERS: u64 = 1 << 1; // privileged
const GUILD_MODERATION: u64 = 1 << 2;
const GUILD_EMOJIS_AND_STICKERS: u64 = 1 << 3;
const GUILD_INTEGRATIONS: u64 = 1 << 4;
const GUILD_WEBHOOKS: u64 = 1 << 5;
const GUILD_INVITES: u64 = 1 << 6;
const GUILD_VOICE_STATES: u64 = 1 << 7;
const GUILD_PRESENCES: u64 = 1 << 8; // privileged
const GUILD_MESSAGES: u64 = 1 << 9;
const GUILD_MESSAGE_REACTIONS: u64 = 1 << 10;
const GUILD_MESSAGE_TYPING: u64 = 1 << 11;
pub const MESSAGE_CONTENT: u64 = 1 << 15; // privileged
const GUILD_SCHEDULED_EVENTS: u64 = 1 << 16;
const AUTO_MODERATION_CONFIGURATION: u64 = 1 << 20;
const AUTO_MODERATION_EXECUTION: u64 = 1 << 21;

/// Intents that must be manually enabled in the developer portal. If the
/// derived set contains one, boot warns -- otherwise the gateway closes
/// with 4014 (disallowed intents), which run_session already reports as fatal.
pub const PRIVILEGED: [(u64, &str); 3] = [
    (GUILD_MEMBERS, "Server Members"),
    (GUILD_PRESENCES, "Presence"),
    (MESSAGE_CONTENT, "Message Content"),
];

/// The intents an event needs. `Some(0)` = known event that needs no intent
/// (ready, interactions); `None` = not a gateway event name.
pub fn event_intents(event: &str) -> Option<u64> {
    Some(match event {
        "ready" | "resumed" | "interaction_create" => 0,

        "guild_create"
        | "guild_update"
        | "guild_delete"
        | "role_create"
        | "role_update"
        | "role_delete"
        | "channel_create"
        | "channel_update"
        | "channel_delete"
        | "channel_pins_update"
        | "thread_create"
        | "thread_update"
        | "thread_delete"
        | "thread_list_sync"
        | "thread_member_update"
        | "thread_members_update"
        | "stage_instance_create"
        | "stage_instance_update"
        | "stage_instance_delete" => GUILDS,

        "guild_member_add"
        | "guild_member_remove"
        | "guild_member_update"
        | "guild_members_chunk" => GUILD_MEMBERS,

        "guild_ban_add" | "guild_ban_remove" | "guild_audit_log_entry_create" => GUILD_MODERATION,

        "guild_emojis_update" | "guild_stickers_update" => GUILD_EMOJIS_AND_STICKERS,

        "guild_integrations_update"
        | "integration_create"
        | "integration_update"
        | "integration_delete" => GUILD_INTEGRATIONS,

        "webhooks_update" => GUILD_WEBHOOKS,
        "invite_create" | "invite_delete" => GUILD_INVITES,
        "voice_state_update" => GUILD_VOICE_STATES,
        "presence_update" => GUILD_PRESENCES,

        "message_create" | "message_update" | "message_delete" | "message_delete_bulk" => {
            GUILD_MESSAGES
        }

        "message_reaction_add"
        | "message_reaction_remove"
        | "message_reaction_remove_all"
        | "message_reaction_remove_emoji" => GUILD_MESSAGE_REACTIONS,

        "typing_start" => GUILD_MESSAGE_TYPING,

        "guild_scheduled_event_create"
        | "guild_scheduled_event_update"
        | "guild_scheduled_event_delete"
        | "guild_scheduled_event_user_add"
        | "guild_scheduled_event_user_remove" => GUILD_SCHEDULED_EVENTS,

        "auto_moderation_rule_create"
        | "auto_moderation_rule_update"
        | "auto_moderation_rule_delete" => AUTO_MODERATION_CONFIGURATION,
        "auto_moderation_action_execution" => AUTO_MODERATION_EXECUTION,

        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::event_intents;

    #[test]
    fn intents_derive_from_event_names() {
        assert_eq!(event_intents("message_create"), Some(512));
        assert_eq!(event_intents("guild_member_add"), Some(2));
        assert_eq!(event_intents("message_reaction_add"), Some(1024));
        assert_eq!(event_intents("ready"), Some(0));
        assert_eq!(event_intents("guild_audit_log_entry_create"), Some(4));
        assert_eq!(
            event_intents("auto_moderation_action_execution"),
            Some(1 << 21)
        );
        assert_eq!(event_intents("invite_create"), Some(1 << 6));
        assert_eq!(event_intents("invite_delete"), Some(1 << 6));
        assert_eq!(event_intents("guild_member_add"), Some(1 << 1));
        assert_eq!(event_intents("message_crate"), None); // typo → load error
    }
}
