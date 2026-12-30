use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

use crate::config::{load_config, save_config, AppConfig};
use crate::copier::{
    spawn_copy_job, spawn_load_discord_servers, spawn_load_stoat_servers, CopyJobParams,
};
use crate::models::{
    ConnectionState, CopyOptions, DiscordGuildSummary, LogEntry, LogLevel, RateStatus,
    StoatServerSummary, WorkerEvent,
};

pub struct CopierApp {
    config: AppConfig,
    show_discord_key: bool,
    show_stoat_key: bool,
    config_dirty: bool,
    save_error: Option<String>,

    discord_state: ConnectionState,
    stoat_state: ConnectionState,
    discord_servers: Vec<DiscordGuildSummary>,
    stoat_servers: Vec<StoatServerSummary>,

    discord_rate: RateStatus,
    stoat_rate: RateStatus,

    is_copying: bool,
    progress_done: usize,
    progress_total: usize,
    progress_stage: String,
    logs: Vec<LogEntry>,

    tx: Sender<WorkerEvent>,
    rx: Receiver<WorkerEvent>,
    cancel_flag: Arc<AtomicBool>,

    // Screenshot automation mode (--screenshot <path>)
    screenshot_path: Option<PathBuf>,
    screenshot_frames: u32,
    screenshot_requested: bool,
    screenshot_saved: bool,
}

impl CopierApp {
    pub fn new(cc: &eframe::CreationContext<'_>, screenshot_path: Option<PathBuf>) -> Self {
        apply_theme(&cc.egui_ctx);
        let config = load_config();
        let (tx, rx) = mpsc::channel();

        let mut logs = Vec::new();
        logs.push(LogEntry {
            level: LogLevel::Info,
            message: "Ready. Enter your Discord and Stoat.chat API keys, load servers, pick what to copy, and press Start Copy.".to_string(),
        });

        Self {
            config,
            show_discord_key: false,
            show_stoat_key: false,
            config_dirty: false,
            save_error: None,
            discord_state: ConnectionState::Disconnected,
            stoat_state: ConnectionState::Disconnected,
            discord_servers: Vec::new(),
            stoat_servers: Vec::new(),
            discord_rate: RateStatus::default(),
            stoat_rate: RateStatus::default(),
            is_copying: false,
            progress_done: 0,
            progress_total: 1,
            progress_stage: "Idle".to_string(),
            logs,
            tx,
            rx,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            screenshot_path,
            screenshot_frames: 0,
            screenshot_requested: false,
            screenshot_saved: false,
        }
    }

    fn persist_if_dirty(&mut self) {
        if self.config_dirty {
            match save_config(&self.config) {
                Ok(_) => {
                    self.save_error = None;
                    self.config_dirty = false;
                }
                Err(e) => {
                    self.save_error = Some(e);
                }
            }
        }
    }

    fn poll_worker_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                WorkerEvent::DiscordServersLoaded(Ok(list)) => {
                    let count = list.len();
                    self.discord_servers = list;
                    if !self
                        .discord_servers
                        .iter()
                        .any(|g| g.id == self.config.selected_discord_guild_id)
                    {
                        if let Some(first) = self.discord_servers.first() {
                            self.config.selected_discord_guild_id = first.id.clone();
                            self.config_dirty = true;
                        }
                    }
                    self.discord_state =
                        ConnectionState::Connected(format!("{count} server(s)"));
                }
                WorkerEvent::DiscordServersLoaded(Err(e)) => {
                    self.discord_state = ConnectionState::Error(e);
                }
                WorkerEvent::StoatServersLoaded(Ok(list)) => {
                    let count = list.len();
                    self.stoat_servers = list;
                    if !self
                        .stoat_servers
                        .iter()
                        .any(|s| s.id == self.config.selected_stoat_server_id)
                    {
                        if let Some(first) = self.stoat_servers.first() {
                            self.config.selected_stoat_server_id = first.id.clone();
                            self.config_dirty = true;
                        }
                    }
                    self.stoat_state = ConnectionState::Connected(format!("{count} server(s)"));
                }
                WorkerEvent::StoatServersLoaded(Err(e)) => {
                    self.stoat_state = ConnectionState::Error(e);
                }
                WorkerEvent::DiscordRateStatus(st) => {
                    self.discord_rate = st;
                }
                WorkerEvent::StoatRateStatus(st) => {
                    self.stoat_rate = st;
                }
                WorkerEvent::Log(entry) => {
                    self.logs.push(entry);
                    if self.logs.len() > 500 {
                        let excess = self.logs.len() - 500;
                        self.logs.drain(0..excess);
                    }
                }
                WorkerEvent::Progress {
                    completed,
                    total,
                    stage,
                } => {
                    self.progress_done = completed;
                    self.progress_total = total.max(1);
                    self.progress_stage = stage;
                }
                WorkerEvent::CopyFinished(res) => {
                    self.is_copying = false;
                    self.discord_rate = RateStatus::default();
                    self.stoat_rate = RateStatus::default();
                    match res {
                        Ok(msg) => self.progress_stage = msg,
                        Err(err) => self.progress_stage = format!("Stopped: {err}"),
                    }
                }
            }
        }
    }

    fn connect_discord(&mut self) {
        if self.config.discord_api_key.trim().is_empty() {
            self.discord_state = ConnectionState::Error("Enter a Discord API key first".to_string());
            return;
        }
        self.config_dirty = true;
        self.persist_if_dirty();
        self.cancel_flag.store(false, Ordering::Relaxed);
        self.discord_state = ConnectionState::Connecting;
        spawn_load_discord_servers(
            self.config.discord_api_key.clone(),
            self.config.discord_is_bot,
            self.tx.clone(),
            self.cancel_flag.clone(),
        );
    }

    fn connect_stoat(&mut self) {
        if self.config.stoat_api_key.trim().is_empty() {
            self.stoat_state = ConnectionState::Error("Enter a Stoat API key first".to_string());
            return;
        }
        self.config_dirty = true;
        self.persist_if_dirty();
        self.cancel_flag.store(false, Ordering::Relaxed);
        self.stoat_state = ConnectionState::Connecting;
        spawn_load_stoat_servers(
            self.config.stoat_api_base.clone(),
            self.config.stoat_api_key.clone(),
            self.config.stoat_is_bot,
            self.tx.clone(),
            self.cancel_flag.clone(),
        );
    }

    fn start_copy(&mut self) {
        if self.is_copying {
            return;
        }
        self.config_dirty = true;
        self.persist_if_dirty();

        self.cancel_flag.store(false, Ordering::Relaxed);
        self.is_copying = true;
        self.progress_done = 0;
        self.progress_total = 1;
        self.progress_stage = "Starting copy job...".to_string();

        let params = CopyJobParams {
            discord_api_key: self.config.discord_api_key.clone(),
            discord_is_bot: self.config.discord_is_bot,
            discord_guild_id: self.config.selected_discord_guild_id.clone(),
            stoat_api_base: self.config.stoat_api_base.clone(),
            stoat_api_key: self.config.stoat_api_key.clone(),
            stoat_is_bot: self.config.stoat_is_bot,
            stoat_server_id: self.config.selected_stoat_server_id.clone(),
            options: self.config.options.clone(),
        };
        spawn_copy_job(params, self.tx.clone(), self.cancel_flag.clone());
    }

    fn handle_screenshot_mode(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot_path.clone() else {
            return;
        };

        // Keep rendering continuously even when unfocused
        ctx.request_repaint();

        if !self.screenshot_saved {
            let captured = ctx.input(|i| {
                i.raw.events.iter().find_map(|ev| {
                    if let egui::Event::Screenshot { image, .. } = ev {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            });

            if let Some(img) = captured {
                if let Some(parent) = path.parent() {
                    if !parent.as_os_str().is_empty() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                }
                let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                let _ = image::save_buffer(
                    &path,
                    &rgba,
                    img.width() as u32,
                    img.height() as u32,
                    image::ColorType::Rgba8,
                );
                self.screenshot_saved = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
        }

        self.screenshot_frames += 1;
        if self.screenshot_frames >= 120 && !self.screenshot_requested {
            self.screenshot_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
    }
}

impl eframe::App for CopierApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.config_dirty = true;
        self.persist_if_dirty();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_worker_events();
        if self.is_copying
            || matches!(self.discord_state, ConnectionState::Connecting)
            || matches!(self.stoat_state, ConnectionState::Connecting)
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }

        // Top Header Bar
        egui::TopBottomPanel::top("header_panel")
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(17, 22, 33))
                    .inner_margin(egui::Margin::symmetric(18, 12))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(38, 47, 68))),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Discord to Stoat Server Copier")
                                .size(20.0)
                                .strong()
                                .color(Color32::from_rgb(240, 244, 252)),
                        );
                        ui.label(
                            RichText::new(
                                "Clone categories, channels, roles, and permissions — posts & messages are never copied",
                            )
                            .size(12.0)
                            .color(Color32::from_rgb(154, 166, 192)),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        render_rate_pill(ui, "Stoat", &self.stoat_rate);
                        ui.add_space(6.0);
                        render_rate_pill(ui, "Discord", &self.discord_rate);
                    });
                });
            });

        // Bottom Action Bar & Activity Log
        egui::TopBottomPanel::bottom("footer_panel")
            .resizable(true)
            .default_height(190.0)
            .min_height(145.0)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(17, 22, 33))
                    .inner_margin(egui::Margin::symmetric(18, 12))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(38, 47, 68))),
            )
            .show(ctx, |ui| {
                let can_start = !self.is_copying
                    && !self.config.discord_api_key.trim().is_empty()
                    && !self.config.stoat_api_key.trim().is_empty()
                    && !self.config.selected_discord_guild_id.trim().is_empty()
                    && !self.config.selected_stoat_server_id.trim().is_empty();

                ui.horizontal(|ui| {
                    if self.is_copying {
                        let cancel_btn = egui::Button::new(
                            RichText::new("Stop / Cancel Copy")
                                .strong()
                                .size(14.0)
                                .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(185, 55, 65))
                        .min_size(Vec2::new(175.0, 34.0));
                        if ui.add(cancel_btn).clicked() {
                            self.cancel_flag.store(true, Ordering::Relaxed);
                            self.logs.push(LogEntry {
                                level: LogLevel::Warn,
                                message: "Cancellation requested — waiting for active step to stop...".to_string(),
                            });
                        }
                    } else {
                        let start_btn = egui::Button::new(
                            RichText::new("Start Copy")
                                .strong()
                                .size(14.0)
                                .color(Color32::WHITE),
                        )
                        .fill(if can_start {
                            Color32::from_rgb(76, 110, 245)
                        } else {
                            Color32::from_rgb(52, 60, 82)
                        })
                        .min_size(Vec2::new(175.0, 34.0));
                        if ui
                            .add_enabled(can_start, start_btn)
                            .on_disabled_hover_text(
                                "Connect both Discord and Stoat.chat and select source & destination servers first.",
                            )
                            .clicked()
                        {
                            self.start_copy();
                        }
                    }

                    ui.add_space(12.0);
                    let frac = (self.progress_done as f32 / self.progress_total.max(1) as f32)
                        .clamp(0.0, 1.0);
                    let bar = egui::ProgressBar::new(frac)
                        .text(format!("{} ({}/{})", self.progress_stage, self.progress_done, self.progress_total))
                        .desired_height(24.0);
                    ui.add(bar);
                });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Activity & Rate-Limit Log")
                            .strong()
                            .size(12.5)
                            .color(Color32::from_rgb(190, 200, 222)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Clear Log").clicked() {
                            self.logs.clear();
                        }
                        if let Some(err) = &self.save_error {
                            ui.label(
                                RichText::new(format!("Config save warning: {err}"))
                                    .size(11.5)
                                    .color(Color32::from_rgb(245, 160, 80)),
                            );
                        } else {
                            ui.label(
                                RichText::new("API keys & tickboxes auto-save between runs")
                                    .size(11.5)
                                    .color(Color32::from_rgb(125, 140, 168)),
                            );
                        }
                    });
                });

                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(Color32::from_rgb(12, 15, 24))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(35, 43, 62)))
                    .corner_radius(6.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .stick_to_bottom(true)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for entry in &self.logs {
                                    let (prefix, color) = match entry.level {
                                        LogLevel::Info => {
                                            ("[INFO]", Color32::from_rgb(176, 190, 218))
                                        }
                                        LogLevel::Success => {
                                            ("[OK]", Color32::from_rgb(86, 211, 145))
                                        }
                                        LogLevel::Warn => {
                                            ("[WARN]", Color32::from_rgb(245, 190, 85))
                                        }
                                        LogLevel::Error => {
                                            ("[ERR]", Color32::from_rgb(242, 102, 112))
                                        }
                                    };
                                    ui.label(
                                        RichText::new(format!("{prefix} {}", entry.message))
                                            .size(12.0)
                                            .color(color),
                                    );
                                }
                            });
                    });
            });

        // Main Two-Column Workspace
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(22, 27, 40))
                    .inner_margin(egui::Margin::symmetric(16, 14)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.columns(2, |cols| {
                            // LEFT COLUMN: Discord API key + Server dropdown + Tickboxes
                            self.render_left_column(&mut cols[0]);
                            // RIGHT COLUMN: Stoat API key + Server dropdown + Summary
                            self.render_right_column(&mut cols[1]);
                        });
                    });
            });

        self.persist_if_dirty();
        self.handle_screenshot_mode(ctx);
    }
}

impl CopierApp {
    fn render_left_column(&mut self, ui: &mut egui::Ui) {
        card_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Discord (Source)")
                        .size(16.0)
                        .strong()
                        .color(Color32::from_rgb(142, 165, 255)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    render_connection_badge(ui, &self.discord_state);
                });
            });
            ui.add_space(8.0);

            // Discord API Key
            ui.label(RichText::new("Discord API Key").strong().size(13.0));
            ui.horizontal(|ui| {
                let edit = egui::TextEdit::singleline(&mut self.config.discord_api_key)
                    .password(!self.show_discord_key)
                    .hint_text("Paste Discord bot token...")
                    .desired_width(ui.available_width() - 62.0);
                if ui.add(edit).changed() {
                    self.config_dirty = true;
                }
                let eye_label = if self.show_discord_key { "Hide" } else { "Show" };
                if ui.button(eye_label).clicked() {
                    self.show_discord_key = !self.show_discord_key;
                }
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .radio_value(&mut self.config.discord_is_bot, true, "Bot Token")
                    .changed()
                {
                    self.config_dirty = true;
                }
                if ui
                    .radio_value(&mut self.config.discord_is_bot, false, "User Token")
                    .changed()
                {
                    self.config_dirty = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let busy = matches!(self.discord_state, ConnectionState::Connecting)
                        || self.is_copying;
                    if ui
                        .add_enabled(!busy, egui::Button::new("Connect & Load Servers"))
                        .clicked()
                    {
                        self.connect_discord();
                    }
                });
            });

            ui.add_space(10.0);
            ui.label(RichText::new("Source Discord Server").strong().size(13.0));
            ui.horizontal(|ui| {
                let selected_label = self
                    .discord_servers
                    .iter()
                    .find(|g| g.id == self.config.selected_discord_guild_id)
                    .map(|g| format!("{} ({})", g.name, g.id))
                    .unwrap_or_else(|| {
                        if self.config.selected_discord_guild_id.is_empty() {
                            "Select a Discord server...".to_string()
                        } else {
                            format!("Saved ID: {}", self.config.selected_discord_guild_id)
                        }
                    });

                egui::ComboBox::from_id_salt("discord_server_combo")
                    .selected_text(selected_label)
                    .width(ui.available_width() - 72.0)
                    .show_ui(ui, |ui| {
                        if self.discord_servers.is_empty() {
                            ui.label(
                                RichText::new("Click 'Connect & Load Servers' first")
                                    .italics()
                                    .color(Color32::GRAY),
                            );
                        }
                        for guild in &self.discord_servers {
                            let label = format!("{} ({})", guild.name, guild.id);
                            if ui
                                .selectable_value(
                                    &mut self.config.selected_discord_guild_id,
                                    guild.id.clone(),
                                    label,
                                )
                                .changed()
                            {
                                self.config_dirty = true;
                            }
                        }
                    });

                if ui.button("Refresh").clicked() && !self.is_copying {
                    self.connect_discord();
                }
            });

            ui.add_space(12.0);
            ui.separator();
            ui.add_space(8.0);

            // Tickboxes Header + Quick Presets
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("What to Copy to Stoat")
                        .strong()
                        .size(14.0)
                        .color(Color32::from_rgb(230, 236, 248)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("None").clicked() {
                        self.config.options = CopyOptions {
                            categories: false,
                            roles: false,
                            role_colors: false,
                            role_permissions: false,
                            role_hoist_rank: false,
                            channels: false,
                            channel_descriptions: false,
                            channel_nsfw: false,
                            channel_permissions: false,
                            category_grouping: false,
                            server_name: false,
                            server_description: false,
                            server_icon: false,
                            server_banner: false,
                            custom_emojis: false,
                        };
                        self.config_dirty = true;
                    }
                    if ui.small_button("Layout").clicked() {
                        self.config.options = CopyOptions::default();
                        self.config_dirty = true;
                    }
                    if ui.small_button("All").clicked() {
                        self.config.options = CopyOptions {
                            categories: true,
                            roles: true,
                            role_colors: true,
                            role_permissions: true,
                            role_hoist_rank: true,
                            channels: true,
                            channel_descriptions: true,
                            channel_nsfw: true,
                            channel_permissions: true,
                            category_grouping: true,
                            server_name: true,
                            server_description: true,
                            server_icon: true,
                            server_banner: true,
                            custom_emojis: true,
                        };
                        self.config_dirty = true;
                    }
                });
            });

            ui.add_space(6.0);
            let opts = &mut self.config.options;
            let mut changed = false;

            ui.columns(2, |tick_cols| {
                tick_cols[0].label(
                    RichText::new("Layout & Channels")
                        .size(12.0)
                        .strong()
                        .color(Color32::from_rgb(154, 172, 210)),
                );
                changed |= tick_cols[0].checkbox(&mut opts.categories, "Categories").changed();
                changed |= tick_cols[0]
                    .checkbox(&mut opts.category_grouping, "Category Grouping")
                    .on_hover_text("Keep channels organized under their cloned categories")
                    .changed();
                changed |= tick_cols[0]
                    .checkbox(&mut opts.channels, "Channels (Text & Voice)")
                    .changed();
                changed |= tick_cols[0]
                    .checkbox(&mut opts.channel_descriptions, "Channel Descriptions")
                    .changed();
                changed |= tick_cols[0]
                    .checkbox(&mut opts.channel_nsfw, "Channel NSFW Flag")
                    .changed();
                changed |= tick_cols[0]
                    .checkbox(&mut opts.channel_permissions, "Channel Permissions")
                    .changed();

                tick_cols[1].label(
                    RichText::new("Roles & Server Extras")
                        .size(12.0)
                        .strong()
                        .color(Color32::from_rgb(154, 172, 210)),
                );
                changed |= tick_cols[1].checkbox(&mut opts.roles, "Roles").changed();
                changed |= tick_cols[1]
                    .checkbox(&mut opts.role_colors, "Role Colors")
                    .changed();
                changed |= tick_cols[1]
                    .checkbox(&mut opts.role_permissions, "Role Permissions")
                    .changed();
                changed |= tick_cols[1]
                    .checkbox(&mut opts.role_hoist_rank, "Role Hoist & Rank")
                    .changed();
                changed |= tick_cols[1]
                    .checkbox(&mut opts.server_name, "Server Name")
                    .changed();
                changed |= tick_cols[1]
                    .checkbox(&mut opts.server_description, "Server Description")
                    .changed();
                changed |= tick_cols[1]
                    .checkbox(&mut opts.server_icon, "Server Icon")
                    .changed();
                changed |= tick_cols[1]
                    .checkbox(&mut opts.server_banner, "Server Banner")
                    .changed();
                changed |= tick_cols[1]
                    .checkbox(&mut opts.custom_emojis, "Custom Emojis")
                    .changed();
            });

            if changed {
                self.config_dirty = true;
            }
        });
    }

    fn render_right_column(&mut self, ui: &mut egui::Ui) {
        card_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Stoat.chat (Destination)")
                        .size(16.0)
                        .strong()
                        .color(Color32::from_rgb(92, 214, 185)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    render_connection_badge(ui, &self.stoat_state);
                });
            });
            ui.add_space(8.0);

            // Stoat API Key
            ui.label(RichText::new("Stoat API Key").strong().size(13.0));
            ui.horizontal(|ui| {
                let edit = egui::TextEdit::singleline(&mut self.config.stoat_api_key)
                    .password(!self.show_stoat_key)
                    .hint_text("Paste Stoat bot or session token...")
                    .desired_width(ui.available_width() - 62.0);
                if ui.add(edit).changed() {
                    self.config_dirty = true;
                }
                let eye_label = if self.show_stoat_key { "Hide" } else { "Show" };
                if ui.button(eye_label).clicked() {
                    self.show_stoat_key = !self.show_stoat_key;
                }
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .radio_value(&mut self.config.stoat_is_bot, true, "Bot Token")
                    .changed()
                {
                    self.config_dirty = true;
                }
                if ui
                    .radio_value(&mut self.config.stoat_is_bot, false, "Session Token")
                    .changed()
                {
                    self.config_dirty = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let busy = matches!(self.stoat_state, ConnectionState::Connecting)
                        || self.is_copying;
                    if ui
                        .add_enabled(!busy, egui::Button::new("Connect & Load Servers"))
                        .clicked()
                    {
                        self.connect_stoat();
                    }
                });
            });

            ui.add_space(10.0);
            // Server Selection Dropdown right below Stoat API key
            ui.label(RichText::new("Destination Stoat Server").strong().size(13.0));
            ui.horizontal(|ui| {
                let selected_label = self
                    .stoat_servers
                    .iter()
                    .find(|s| s.id == self.config.selected_stoat_server_id)
                    .map(|s| format!("{} ({})", s.name, s.id))
                    .unwrap_or_else(|| {
                        if self.config.selected_stoat_server_id.is_empty() {
                            "Select a Stoat server...".to_string()
                        } else {
                            format!("Server ID: {}", self.config.selected_stoat_server_id)
                        }
                    });

                egui::ComboBox::from_id_salt("stoat_server_combo")
                    .selected_text(selected_label)
                    .width(ui.available_width() - 72.0)
                    .show_ui(ui, |ui| {
                        if self.stoat_servers.is_empty() {
                            ui.label(
                                RichText::new("Click 'Connect & Load Servers' first")
                                    .italics()
                                    .color(Color32::GRAY),
                            );
                        }
                        for srv in &self.stoat_servers {
                            let label = format!("{} ({})", srv.name, srv.id);
                            if ui
                                .selectable_value(
                                    &mut self.config.selected_stoat_server_id,
                                    srv.id.clone(),
                                    label,
                                )
                                .changed()
                            {
                                self.config_dirty = true;
                            }
                        }
                    });

                if ui.button("Refresh").clicked() && !self.is_copying {
                    self.connect_stoat();
                }
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Stoat Server ID:").size(12.0).color(Color32::from_rgb(165, 178, 204)));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.config.selected_stoat_server_id)
                            .hint_text("Optional manual server ID...")
                            .desired_width(ui.available_width()),
                    )
                    .changed()
                {
                    self.config_dirty = true;
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Stoat API URL:").size(12.0).color(Color32::from_rgb(165, 178, 204)));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.config.stoat_api_base)
                            .hint_text("https://api.stoat.chat")
                            .desired_width(ui.available_width()),
                    )
                    .changed()
                {
                    self.config_dirty = true;
                }
            });

            ui.add_space(12.0);
            ui.separator();
            ui.add_space(8.0);

            // Copy Plan & Rate Limit Summary Card
            egui::Frame::new()
                .fill(Color32::from_rgb(19, 24, 36))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(44, 54, 78)))
                .corner_radius(6.0)
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Copy Plan & Safety")
                            .strong()
                            .size(13.5)
                            .color(Color32::from_rgb(228, 235, 248)),
                    );
                    ui.add_space(6.0);

                    let discord_name = self
                        .discord_servers
                        .iter()
                        .find(|g| g.id == self.config.selected_discord_guild_id)
                        .map(|g| g.name.as_str())
                        .unwrap_or("(none selected)");
                    let stoat_name = self
                        .stoat_servers
                        .iter()
                        .find(|s| s.id == self.config.selected_stoat_server_id)
                        .map(|s| s.name.as_str())
                        .unwrap_or(if self.config.selected_stoat_server_id.is_empty() {
                            "(none selected)"
                        } else {
                            self.config.selected_stoat_server_id.as_str()
                        });

                    ui.label(format!("Source: {discord_name}"));
                    ui.label(format!("Target: {stoat_name}"));
                    ui.add_space(4.0);

                    let enabled_count = count_enabled_options(&self.config.options);
                    ui.label(
                        RichText::new(format!(
                            "Selected items: {enabled_count} / 15 options enabled"
                        ))
                        .color(Color32::from_rgb(138, 210, 185)),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "• Message history and user posts are skipped.\n\
                             • Discord & Stoat rate-limit headers and 429 retries are handled automatically.\n\
                             • Both API keys save automatically between app runs.",
                        )
                        .size(12.0)
                        .color(Color32::from_rgb(160, 172, 198)),
                    );
                });
        });
    }
}

fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgb(28, 34, 50))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(48, 59, 86)))
        .corner_radius(8.0)
        .inner_margin(14.0)
}

fn render_connection_badge(ui: &mut egui::Ui, state: &ConnectionState) {
    let (text, bg, fg) = match state {
        ConnectionState::Disconnected => (
            "Disconnected".to_string(),
            Color32::from_rgb(44, 50, 66),
            Color32::from_rgb(180, 190, 210),
        ),
        ConnectionState::Connecting => (
            "Connecting...".to_string(),
            Color32::from_rgb(70, 62, 28),
            Color32::from_rgb(250, 212, 100),
        ),
        ConnectionState::Connected(info) => (
            format!("Connected ({info})"),
            Color32::from_rgb(26, 70, 56),
            Color32::from_rgb(110, 232, 175),
        ),
        ConnectionState::Error(err) => {
            let short = if err.chars().count() > 28 {
                let s: String = err.chars().take(28).collect();
                format!("Error: {s}...")
            } else {
                format!("Error: {err}")
            };
            (
                short,
                Color32::from_rgb(82, 30, 38),
                Color32::from_rgb(252, 130, 140),
            )
        }
    };

    let resp = egui::Frame::new()
        .fill(bg)
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).strong().color(fg));
        });

    if let ConnectionState::Error(full) = state {
        resp.response.on_hover_text(full);
    }
}

fn render_rate_pill(ui: &mut egui::Ui, name: &str, status: &RateStatus) {
    let (bg, fg) = if status.waiting {
        (
            Color32::from_rgb(84, 58, 22),
            Color32::from_rgb(255, 206, 110),
        )
    } else {
        (
            Color32::from_rgb(28, 40, 58),
            Color32::from_rgb(148, 184, 232),
        )
    };
    egui::Frame::new()
        .fill(bg)
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.label(
                RichText::new(format!("{name}: {}", status.label))
                    .size(11.5)
                    .color(fg),
            );
        });
}

fn count_enabled_options(opts: &CopyOptions) -> usize {
    [
        opts.categories,
        opts.roles,
        opts.role_colors,
        opts.role_permissions,
        opts.role_hoist_rank,
        opts.channels,
        opts.channel_descriptions,
        opts.channel_nsfw,
        opts.channel_permissions,
        opts.category_grouping,
        opts.server_name,
        opts.server_description,
        opts.server_icon,
        opts.server_banner,
        opts.custom_emojis,
    ]
    .into_iter()
    .filter(|&v| v)
    .count()
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Color32::from_rgb(22, 27, 40);
    visuals.panel_fill = Color32::from_rgb(22, 27, 40);
    visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(28, 34, 50);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(40, 49, 72);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(56, 68, 98);
    visuals.widgets.active.bg_fill = Color32::from_rgb(76, 110, 245);
    visuals.selection.bg_fill = Color32::from_rgb(76, 110, 245);
    ctx.set_visuals(visuals);
}
