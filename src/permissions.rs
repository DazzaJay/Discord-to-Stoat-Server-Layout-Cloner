/// Maps Discord 64-bit permission bitflags to Stoat/Revolt 64-bit permission bitflags.
///
/// Discord permission bits (API v10):
/// - CREATE_INSTANT_INVITE: 1 << 0
/// - KICK_MEMBERS: 1 << 1
/// - BAN_MEMBERS: 1 << 2
/// - ADMINISTRATOR: 1 << 3
/// - MANAGE_CHANNELS: 1 << 4
/// - MANAGE_GUILD: 1 << 5
/// - ADD_REACTIONS: 1 << 6
/// - STREAM: 1 << 9
/// - VIEW_CHANNEL: 1 << 10
/// - SEND_MESSAGES: 1 << 11
/// - MANAGE_MESSAGES: 1 << 13
/// - EMBED_LINKS: 1 << 14
/// - ATTACH_FILES: 1 << 15
/// - READ_MESSAGE_HISTORY: 1 << 16
/// - CONNECT: 1 << 20
/// - SPEAK: 1 << 21
/// - MUTE_MEMBERS: 1 << 22
/// - DEAFEN_MEMBERS: 1 << 23
/// - MOVE_MEMBERS: 1 << 24
/// - CHANGE_NICKNAME: 1 << 26
/// - MANAGE_NICKNAMES: 1 << 27
/// - MANAGE_ROLES: 1 << 28
/// - MANAGE_WEBHOOKS: 1 << 29
/// - MANAGE_GUILD_EXPRESSIONS: 1 << 30
/// - MODERATE_MEMBERS: 1 << 40
pub fn map_discord_permissions(discord_bits: u64) -> u64 {
    // Stoat / Revolt permission bit positions
    const STOAT_MANAGE_CHANNEL: u64 = 1 << 0;
    const STOAT_MANAGE_SERVER: u64 = 1 << 1;
    const STOAT_MANAGE_PERMISSIONS: u64 = 1 << 2;
    const STOAT_MANAGE_ROLE: u64 = 1 << 3;
    const STOAT_MANAGE_CUSTOMISATION: u64 = 1 << 4;
    const STOAT_KICK_MEMBERS: u64 = 1 << 6;
    const STOAT_BAN_MEMBERS: u64 = 1 << 7;
    const STOAT_TIMEOUT_MEMBERS: u64 = 1 << 8;
    const STOAT_ASSIGN_ROLES: u64 = 1 << 9;
    const STOAT_CHANGE_NICKNAME: u64 = 1 << 10;
    const STOAT_MANAGE_NICKNAMES: u64 = 1 << 11;
    const STOAT_VIEW_CHANNEL: u64 = 1 << 20;
    const STOAT_READ_MESSAGE_HISTORY: u64 = 1 << 21;
    const STOAT_SEND_MESSAGE: u64 = 1 << 22;
    const STOAT_MANAGE_MESSAGES: u64 = 1 << 23;
    const STOAT_MANAGE_WEBHOOKS: u64 = 1 << 24;
    const STOAT_INVITE_OTHERS: u64 = 1 << 25;
    const STOAT_SEND_EMBEDS: u64 = 1 << 26;
    const STOAT_UPLOAD_FILES: u64 = 1 << 27;
    const STOAT_MASQUERADE: u64 = 1 << 28;
    const STOAT_REACT: u64 = 1 << 29;
    const STOAT_CONNECT: u64 = 1 << 30;
    const STOAT_SPEAK: u64 = 1 << 31;
    const STOAT_VIDEO: u64 = 1 << 32;
    const STOAT_MUTE_MEMBERS: u64 = 1 << 33;
    const STOAT_DEAFEN_MEMBERS: u64 = 1 << 34;
    const STOAT_MOVE_MEMBERS: u64 = 1 << 35;

    const STOAT_ALL_GRANTABLE: u64 = STOAT_MANAGE_CHANNEL
        | STOAT_MANAGE_SERVER
        | STOAT_MANAGE_PERMISSIONS
        | STOAT_MANAGE_ROLE
        | STOAT_MANAGE_CUSTOMISATION
        | STOAT_KICK_MEMBERS
        | STOAT_BAN_MEMBERS
        | STOAT_TIMEOUT_MEMBERS
        | STOAT_ASSIGN_ROLES
        | STOAT_CHANGE_NICKNAME
        | STOAT_MANAGE_NICKNAMES
        | STOAT_VIEW_CHANNEL
        | STOAT_READ_MESSAGE_HISTORY
        | STOAT_SEND_MESSAGE
        | STOAT_MANAGE_MESSAGES
        | STOAT_MANAGE_WEBHOOKS
        | STOAT_INVITE_OTHERS
        | STOAT_SEND_EMBEDS
        | STOAT_UPLOAD_FILES
        | STOAT_MASQUERADE
        | STOAT_REACT
        | STOAT_CONNECT
        | STOAT_SPEAK
        | STOAT_VIDEO
        | STOAT_MUTE_MEMBERS
        | STOAT_DEAFEN_MEMBERS
        | STOAT_MOVE_MEMBERS;

    // Discord ADMINISTRATOR (1 << 3) grants all permissions
    if (discord_bits & (1 << 3)) != 0 {
        return STOAT_ALL_GRANTABLE;
    }

    let mut out = 0u64;

    if (discord_bits & (1 << 0)) != 0 {
        out |= STOAT_INVITE_OTHERS;
    }
    if (discord_bits & (1 << 1)) != 0 {
        out |= STOAT_KICK_MEMBERS;
    }
    if (discord_bits & (1 << 2)) != 0 {
        out |= STOAT_BAN_MEMBERS;
    }
    if (discord_bits & (1 << 4)) != 0 {
        out |= STOAT_MANAGE_CHANNEL;
    }
    if (discord_bits & (1 << 5)) != 0 {
        out |= STOAT_MANAGE_SERVER;
    }
    if (discord_bits & (1 << 6)) != 0 {
        out |= STOAT_REACT;
    }
    if (discord_bits & (1 << 9)) != 0 {
        out |= STOAT_VIDEO;
    }
    if (discord_bits & (1 << 10)) != 0 {
        out |= STOAT_VIEW_CHANNEL;
    }
    if (discord_bits & (1 << 11)) != 0 {
        out |= STOAT_SEND_MESSAGE;
    }
    if (discord_bits & (1 << 13)) != 0 {
        out |= STOAT_MANAGE_MESSAGES;
    }
    if (discord_bits & (1 << 14)) != 0 {
        out |= STOAT_SEND_EMBEDS;
    }
    if (discord_bits & (1 << 15)) != 0 {
        out |= STOAT_UPLOAD_FILES;
    }
    if (discord_bits & (1 << 16)) != 0 {
        out |= STOAT_READ_MESSAGE_HISTORY;
    }
    if (discord_bits & (1 << 20)) != 0 {
        out |= STOAT_CONNECT;
    }
    if (discord_bits & (1 << 21)) != 0 {
        out |= STOAT_SPEAK;
    }
    if (discord_bits & (1 << 22)) != 0 {
        out |= STOAT_MUTE_MEMBERS;
    }
    if (discord_bits & (1 << 23)) != 0 {
        out |= STOAT_DEAFEN_MEMBERS;
    }
    if (discord_bits & (1 << 24)) != 0 {
        out |= STOAT_MOVE_MEMBERS;
    }
    if (discord_bits & (1 << 26)) != 0 {
        out |= STOAT_CHANGE_NICKNAME;
    }
    if (discord_bits & (1 << 27)) != 0 {
        out |= STOAT_MANAGE_NICKNAMES;
    }
    if (discord_bits & (1 << 28)) != 0 {
        out |= STOAT_MANAGE_ROLE | STOAT_ASSIGN_ROLES | STOAT_MANAGE_PERMISSIONS;
    }
    if (discord_bits & (1 << 29)) != 0 {
        out |= STOAT_MANAGE_WEBHOOKS;
    }
    if (discord_bits & (1 << 30)) != 0 {
        out |= STOAT_MANAGE_CUSTOMISATION;
    }
    if (discord_bits & (1 << 40)) != 0 {
        out |= STOAT_TIMEOUT_MEMBERS;
    }

    out
}

pub fn parse_discord_bits(raw: &str) -> u64 {
    raw.trim().parse::<u64>().unwrap_or(0)
}
