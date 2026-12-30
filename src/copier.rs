use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use crate::discord_api::DiscordClient;
use crate::models::{
    CopyOptions, DiscordChannel, DiscordRole, LogEntry, LogLevel, RateStatus, StoatCategory,
    WorkerEvent,
};
use crate::permissions::{map_discord_permissions, parse_discord_bits};
use crate::stoat_api::StoatClient;

pub struct CopyJobParams {
    pub discord_api_key: String,
    pub discord_is_bot: bool,
    pub discord_guild_id: String,
    pub stoat_api_base: String,
    pub stoat_api_key: String,
    pub stoat_is_bot: bool,
    pub stoat_server_id: String,
    pub options: CopyOptions,
}

fn send_log(tx: &Sender<WorkerEvent>, level: LogLevel, msg: impl Into<String>) {
    let _ = tx.send(WorkerEvent::Log(LogEntry {
        level,
        message: msg.into(),
    }));
}

fn send_progress(tx: &Sender<WorkerEvent>, completed: usize, total: usize, stage: impl Into<String>) {
    let _ = tx.send(WorkerEvent::Progress {
        completed,
        total: total.max(1),
        stage: stage.into(),
    });
}

pub fn spawn_load_discord_servers(
    api_key: String,
    is_bot: bool,
    tx: Sender<WorkerEvent>,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let mut client = DiscordClient::new(&api_key, is_bot);
        let on_log = |msg: &str| send_log(&tx, LogLevel::Warn, msg);
        let on_status = |st: RateStatus| {
            let _ = tx.send(WorkerEvent::DiscordRateStatus(st));
        };
        let res = client.fetch_guilds(&cancel, &on_log, &on_status);
        match &res {
            Ok(list) => send_log(
                &tx,
                LogLevel::Success,
                format!("Connected to Discord — loaded {} server(s).", list.len()),
            ),
            Err(e) => send_log(&tx, LogLevel::Error, format!("Discord connection failed: {e}")),
        }
        let _ = tx.send(WorkerEvent::DiscordServersLoaded(res));
    });
}

pub fn spawn_load_stoat_servers(
    base_url: String,
    api_key: String,
    is_bot: bool,
    tx: Sender<WorkerEvent>,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let mut client = StoatClient::new(&base_url, &api_key, is_bot);
        let on_log = |msg: &str| send_log(&tx, LogLevel::Info, msg);
        let on_status = |st: RateStatus| {
            let _ = tx.send(WorkerEvent::StoatRateStatus(st));
        };
        let res = client.fetch_servers(&cancel, &on_log, &on_status);
        match &res {
            Ok(list) => send_log(
                &tx,
                LogLevel::Success,
                format!("Connected to Stoat.chat — loaded {} server(s).", list.len()),
            ),
            Err(e) => send_log(&tx, LogLevel::Error, format!("Stoat connection failed: {e}")),
        }
        let _ = tx.send(WorkerEvent::StoatServersLoaded(res));
    });
}

pub fn spawn_copy_job(
    params: CopyJobParams,
    tx: Sender<WorkerEvent>,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let result = run_copy_job(&params, &tx, &cancel);
        match &result {
            Ok(summary) => send_log(&tx, LogLevel::Success, summary.clone()),
            Err(err) => send_log(&tx, LogLevel::Error, err.clone()),
        }
        let _ = tx.send(WorkerEvent::CopyFinished(result));
    });
}

fn run_copy_job(
    params: &CopyJobParams,
    tx: &Sender<WorkerEvent>,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let mut discord = DiscordClient::new(&params.discord_api_key, params.discord_is_bot);
    let mut stoat = StoatClient::new(
        &params.stoat_api_base,
        &params.stoat_api_key,
        params.stoat_is_bot,
    );

    let d_log = |msg: &str| send_log(tx, LogLevel::Warn, msg);
    let s_log = |msg: &str| send_log(tx, LogLevel::Warn, msg);
    let d_status = |st: RateStatus| {
        let _ = tx.send(WorkerEvent::DiscordRateStatus(st));
    };
    let s_status = |st: RateStatus| {
        let _ = tx.send(WorkerEvent::StoatRateStatus(st));
    };

    let opts = &params.options;
    let guild_id = &params.discord_guild_id;
    let stoat_id = &params.stoat_server_id;

    send_log(
        tx,
        LogLevel::Info,
        format!("Starting copy from Discord server {guild_id} to Stoat server {stoat_id}..."),
    );
    send_progress(tx, 0, 10, "Verifying destination Stoat server...");
    let target_stoat = stoat.fetch_server_by_id(stoat_id, cancel, &s_log, &s_status)?;
    send_log(
        tx,
        LogLevel::Info,
        format!("Target Stoat server verified: '{}'", target_stoat.name),
    );
    send_progress(tx, 0, 10, "Fetching Discord server structure...");

    let need_guild_detail =
        opts.server_name || opts.server_description || opts.server_icon || opts.server_banner;
    let guild_detail = if need_guild_detail {
        Some(discord.fetch_guild_detail(guild_id, cancel, &d_log, &d_status)?)
    } else {
        None
    };

    let need_roles = opts.roles || opts.role_permissions || opts.channel_permissions;
    let mut discord_roles: Vec<DiscordRole> = if need_roles {
        discord.fetch_roles(guild_id, cancel, &d_log, &d_status)?
    } else {
        Vec::new()
    };

    let need_channels = opts.categories || opts.channels;
    let discord_channels: Vec<DiscordChannel> = if need_channels {
        discord.fetch_channels(guild_id, cancel, &d_log, &d_status)?
    } else {
        Vec::new()
    };

    let discord_emojis = if opts.custom_emojis {
        discord.fetch_emojis(guild_id, cancel, &d_log, &d_status)?
    } else {
        Vec::new()
    };

    let need_autumn = opts.server_icon || opts.server_banner || opts.custom_emojis;
    let autumn_url = if need_autumn {
        let node = stoat.fetch_node_info(cancel, &s_log, &s_status)?;
        if node.autumn_url.is_none() {
            send_log(
                tx,
                LogLevel::Warn,
                "Stoat node did not advertise an Autumn CDN URL — icon, banner, and emoji uploads may be skipped.",
            );
        }
        node.autumn_url
    } else {
        None
    };

    // Separate Discord categories and copyable channels
    let mut category_channels: Vec<&DiscordChannel> = discord_channels
        .iter()
        .filter(|c| c.kind == 4)
        .collect();
    category_channels.sort_by_key(|c| c.position);

    let mut copyable_channels: Vec<&DiscordChannel> = discord_channels
        .iter()
        .filter(|c| matches!(c.kind, 0 | 2 | 5 | 13 | 15))
        .collect();
    copyable_channels.sort_by_key(|c| c.position);

    // Estimate total steps for progress bar
    let role_count = if opts.roles {
        discord_roles.iter().filter(|r| r.id != *guild_id).count()
    } else {
        0
    };
    let channel_count = if opts.channels {
        copyable_channels.len()
    } else {
        0
    };
    let emoji_count = if opts.custom_emojis {
        discord_emojis.len()
    } else {
        0
    };
    let total_steps = (role_count + channel_count + emoji_count + 3).max(1);
    let mut done_steps = 1usize;

    // 1. Copy @everyone server default permissions & Roles
    let mut role_id_map: HashMap<String, String> = HashMap::new();
    let mut roles_created = 0usize;

    if opts.role_permissions {
        if let Some(everyone_role) = discord_roles.iter().find(|r| r.id == *guild_id) {
            let d_bits = parse_discord_bits(&everyone_role.permissions);
            let s_bits = map_discord_permissions(d_bits);
            send_progress(
                tx,
                done_steps,
                total_steps,
                "Applying @everyone default server permissions...",
            );
            match stoat.set_server_default_permissions(stoat_id, s_bits, cancel, &s_log, &s_status) {
                Ok(_) => send_log(
                    tx,
                    LogLevel::Info,
                    format!("Applied @everyone default permissions (Stoat bitfield {s_bits})."),
                ),
                Err(e) => send_log(
                    tx,
                    LogLevel::Warn,
                    format!("Could not set @everyone default permissions: {e}"),
                ),
            }
        }
    }

    if opts.roles {
        // Sort highest position to lowest so ranks map nicely
        discord_roles.sort_by(|a, b| b.position.cmp(&a.position));
        for role in discord_roles.iter().filter(|r| r.id != *guild_id) {
            if cancel.load(Ordering::Relaxed) {
                return Err("Copy cancelled by user.".to_string());
            }
            done_steps += 1;
            send_progress(
                tx,
                done_steps.min(total_steps),
                total_steps,
                format!("Creating role: {}", role.name),
            );

            let rank = if opts.role_hoist_rank {
                Some(role.position)
            } else {
                None
            };

            match stoat.create_role(stoat_id, &role.name, rank, cancel, &s_log, &s_status) {
                Ok(new_role_id) => {
                    roles_created += 1;
                    role_id_map.insert(role.id.clone(), new_role_id.clone());

                    let colour_str = if opts.role_colors && role.color != 0 {
                        Some(format!("#{:06X}", role.color & 0xFFFFFF))
                    } else {
                        None
                    };
                    let hoist = if opts.role_hoist_rank {
                        Some(role.hoist)
                    } else {
                        None
                    };
                    let perms = if opts.role_permissions {
                        let d_bits = parse_discord_bits(&role.permissions);
                        let allow = map_discord_permissions(d_bits);
                        Some((allow, 0u64))
                    } else {
                        None
                    };

                    if colour_str.is_some() || hoist.is_some() || perms.is_some() {
                        if let Err(e) = stoat.patch_role(
                            stoat_id,
                            &new_role_id,
                            colour_str.as_deref(),
                            hoist,
                            rank,
                            perms,
                            cancel,
                            &s_log,
                            &s_status,
                        ) {
                            send_log(
                                tx,
                                LogLevel::Warn,
                                format!("Created role '{}' but failed updating attributes: {e}", role.name),
                            );
                        }
                    }

                    send_log(
                        tx,
                        LogLevel::Info,
                        format!("Cloned role '{}' -> {}", role.name, new_role_id),
                    );
                }
                Err(e) => {
                    send_log(
                        tx,
                        LogLevel::Warn,
                        format!("Skipped role '{}': {e}", role.name),
                    );
                }
            }
        }
    }

    // 2. Copy Channels & Channel Permission Overwrites
    let mut channels_created = 0usize;
    let mut category_children_map: HashMap<String, Vec<String>> = HashMap::new();

    if opts.channels {
        for ch in &copyable_channels {
            if cancel.load(Ordering::Relaxed) {
                return Err("Copy cancelled by user.".to_string());
            }
            done_steps += 1;
            let ch_name = ch.name.as_deref().unwrap_or("unnamed-channel");
            let stoat_kind = match ch.kind {
                2 | 13 => "Voice",
                _ => "Text",
            };
            send_progress(
                tx,
                done_steps.min(total_steps),
                total_steps,
                format!("Creating {stoat_kind} channel: #{ch_name}"),
            );

            let desc = if opts.channel_descriptions {
                ch.topic.as_deref()
            } else {
                None
            };
            let nsfw = if opts.channel_nsfw { ch.nsfw } else { false };

            match stoat.create_channel(
                stoat_id,
                stoat_kind,
                ch_name,
                desc,
                nsfw,
                cancel,
                &s_log,
                &s_status,
            ) {
                Ok(new_ch_id) => {
                    channels_created += 1;
                    if let Some(parent_id) = &ch.parent_id {
                        category_children_map
                            .entry(parent_id.clone())
                            .or_default()
                            .push(new_ch_id.clone());
                    }

                    if opts.channel_permissions && !ch.permission_overwrites.is_empty() {
                        for ov in &ch.permission_overwrites {
                            if ov.overwrite_type != 0 {
                                // Skip individual user overrides (focus on roles/@everyone)
                                continue;
                            }
                            let allow = map_discord_permissions(parse_discord_bits(&ov.allow));
                            let deny = map_discord_permissions(parse_discord_bits(&ov.deny));
                            if allow == 0 && deny == 0 {
                                continue;
                            }

                            if ov.id == *guild_id {
                                if let Err(e) = stoat.set_channel_default_permissions(
                                    &new_ch_id,
                                    allow,
                                    deny,
                                    cancel,
                                    &s_log,
                                    &s_status,
                                ) {
                                    send_log(
                                        tx,
                                        LogLevel::Warn,
                                        format!(
                                            "Failed @everyone permission override on #{ch_name}: {e}"
                                        ),
                                    );
                                }
                            } else if let Some(target_role_id) = role_id_map.get(&ov.id) {
                                if let Err(e) = stoat.set_channel_role_permissions(
                                    &new_ch_id,
                                    target_role_id,
                                    allow,
                                    deny,
                                    cancel,
                                    &s_log,
                                    &s_status,
                                ) {
                                    send_log(
                                        tx,
                                        LogLevel::Warn,
                                        format!(
                                            "Failed role permission override on #{ch_name}: {e}"
                                        ),
                                    );
                                }
                            }
                        }
                    }

                    send_log(
                        tx,
                        LogLevel::Info,
                        format!("Cloned {stoat_kind} channel '#{ch_name}' -> {new_ch_id}"),
                    );
                }
                Err(e) => {
                    send_log(
                        tx,
                        LogLevel::Warn,
                        format!("Skipped channel '#{ch_name}': {e}"),
                    );
                }
            }
        }
    }

    // 3. Categories & Server Name/Description/Icon/Banner
    let categories_payload: Option<Vec<StoatCategory>> = if opts.categories && !category_channels.is_empty() {
        let cats: Vec<StoatCategory> = category_channels
            .iter()
            .enumerate()
            .map(|(idx, cat)| {
                let channels = if opts.category_grouping {
                    category_children_map
                        .get(&cat.id)
                        .cloned()
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                StoatCategory {
                    id: format!("cat_{idx:03}_{}", &cat.id[..cat.id.len().min(8)]),
                    title: cat
                        .name
                        .clone()
                        .unwrap_or_else(|| format!("Category {}", idx + 1))
                        .chars()
                        .take(32)
                        .collect(),
                    channels,
                }
            })
            .collect();
        Some(cats)
    } else {
        None
    };

    let mut uploaded_icon_id: Option<String> = None;
    let mut uploaded_banner_id: Option<String> = None;

    if let (Some(detail), Some(autumn)) = (&guild_detail, &autumn_url) {
        if opts.server_icon {
            if let Some(icon_hash) = &detail.icon {
                let ext = if icon_hash.starts_with("a_") { "gif" } else { "png" };
                let cdn = format!(
                    "https://cdn.discordapp.com/icons/{}/{icon_hash}.{ext}?size=512",
                    detail.id
                );
                send_progress(tx, done_steps.min(total_steps), total_steps, "Uploading server icon...");
                match discord.download_cdn_bytes(&cdn).and_then(|(bytes, ctype)| {
                    stoat.upload_autumn(
                        autumn,
                        "icons",
                        &format!("icon.{ext}"),
                        &bytes,
                        &ctype,
                        cancel,
                        &s_status,
                    )
                }) {
                    Ok(id) => {
                        uploaded_icon_id = Some(id);
                        send_log(tx, LogLevel::Info, "Uploaded server icon to Stoat CDN.");
                    }
                    Err(e) => send_log(tx, LogLevel::Warn, format!("Server icon copy skipped: {e}")),
                }
            }
        }

        if opts.server_banner {
            if let Some(banner_hash) = &detail.banner {
                let ext = if banner_hash.starts_with("a_") { "gif" } else { "png" };
                let cdn = format!(
                    "https://cdn.discordapp.com/banners/{}/{banner_hash}.{ext}?size=1024",
                    detail.id
                );
                send_progress(tx, done_steps.min(total_steps), total_steps, "Uploading server banner...");
                match discord.download_cdn_bytes(&cdn).and_then(|(bytes, ctype)| {
                    stoat.upload_autumn(
                        autumn,
                        "banners",
                        &format!("banner.{ext}"),
                        &bytes,
                        &ctype,
                        cancel,
                        &s_status,
                    )
                }) {
                    Ok(id) => {
                        uploaded_banner_id = Some(id);
                        send_log(tx, LogLevel::Info, "Uploaded server banner to Stoat CDN.");
                    }
                    Err(e) => send_log(tx, LogLevel::Warn, format!("Server banner copy skipped: {e}")),
                }
            }
        }
    }

    let server_name = if opts.server_name {
        guild_detail.as_ref().map(|d| d.name.as_str())
    } else {
        None
    };
    let server_desc = if opts.server_description {
        guild_detail
            .as_ref()
            .and_then(|d| d.description.as_deref())
    } else {
        None
    };

    if server_name.is_some()
        || server_desc.is_some()
        || uploaded_icon_id.is_some()
        || uploaded_banner_id.is_some()
        || categories_payload.is_some()
    {
        done_steps += 1;
        send_progress(
            tx,
            done_steps.min(total_steps),
            total_steps,
            "Applying categories & server details...",
        );
        stoat.patch_server(
            stoat_id,
            server_name,
            server_desc,
            uploaded_icon_id.as_deref(),
            uploaded_banner_id.as_deref(),
            categories_payload.as_deref(),
            cancel,
            &s_log,
            &s_status,
        )?;
        if let Some(cats) = &categories_payload {
            send_log(
                tx,
                LogLevel::Info,
                format!("Applied {} category group(s) to Stoat server.", cats.len()),
            );
        }
    }

    // 4. Custom Emojis
    let mut emojis_created = 0usize;
    if opts.custom_emojis {
        if let Some(autumn) = &autumn_url {
            for emoji in &discord_emojis {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Copy cancelled by user.".to_string());
                }
                done_steps += 1;
                let (Some(eid), Some(ename)) = (&emoji.id, &emoji.name) else {
                    continue;
                };
                send_progress(
                    tx,
                    done_steps.min(total_steps),
                    total_steps,
                    format!("Copying custom emoji :{ename}:..."),
                );
                let ext = if emoji.animated { "gif" } else { "png" };
                let cdn = format!("https://cdn.discordapp.com/emojis/{eid}.{ext}?size=128");
                match discord.download_cdn_bytes(&cdn).and_then(|(bytes, ctype)| {
                    stoat.upload_autumn(
                        autumn,
                        "emojis",
                        &format!("{ename}.{ext}"),
                        &bytes,
                        &ctype,
                        cancel,
                        &s_status,
                    )
                }) {
                    Ok(autumn_id) => {
                        match stoat.create_emoji(&autumn_id, ename, stoat_id, cancel, &s_log, &s_status) {
                            Ok(_) => {
                                emojis_created += 1;
                                send_log(tx, LogLevel::Info, format!("Copied emoji :{ename}:"));
                            }
                            Err(e) => send_log(
                                tx,
                                LogLevel::Warn,
                                format!("Failed registering emoji :{ename}:: {e}"),
                            ),
                        }
                    }
                    Err(e) => send_log(
                        tx,
                        LogLevel::Warn,
                        format!("Failed uploading emoji :{ename}:: {e}"),
                    ),
                }
            }
        }
    }

    send_progress(tx, total_steps, total_steps, "Copy complete!");
    let cat_count = categories_payload.as_ref().map(|c| c.len()).unwrap_or(0);
    Ok(format!(
        "Finished! Cloned {roles_created} role(s), {channels_created} channel(s), {cat_count} category group(s), and {emojis_created} custom emoji(s)."
    ))
}
