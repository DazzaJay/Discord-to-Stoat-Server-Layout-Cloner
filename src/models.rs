use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CopyOptions {
    pub categories: bool,
    pub roles: bool,
    pub role_colors: bool,
    pub role_permissions: bool,
    pub role_hoist_rank: bool,
    pub channels: bool,
    pub channel_descriptions: bool,
    pub channel_nsfw: bool,
    pub channel_permissions: bool,
    pub category_grouping: bool,
    pub server_name: bool,
    pub server_description: bool,
    pub server_icon: bool,
    pub server_banner: bool,
    pub custom_emojis: bool,
}

impl Default for CopyOptions {
    fn default() -> Self {
        Self {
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
            server_name: false,
            server_description: false,
            server_icon: false,
            server_banner: false,
            custom_emojis: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordGuildSummary {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordGuildDetail {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub banner: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordRole {
    pub id: String,
    pub name: String,
    pub color: u32,
    pub hoist: bool,
    pub position: i64,
    pub permissions: String,
    #[serde(default)]
    pub managed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordPermissionOverwrite {
    pub id: String,
    #[serde(rename = "type")]
    pub overwrite_type: u8, // 0 = role, 1 = member
    pub allow: String,
    pub deny: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordChannel {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: u8, // 0=text, 2=voice, 4=category, 5=announcement, 13=stage, 15=forum
    pub name: Option<String>,
    pub topic: Option<String>,
    #[serde(default)]
    pub nsfw: bool,
    #[serde(default)]
    pub position: i64,
    pub parent_id: Option<String>,
    #[serde(default)]
    pub permission_overwrites: Vec<DiscordPermissionOverwrite>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscordEmoji {
    pub id: Option<String>,
    pub name: Option<String>,
    #[serde(default)]
    pub animated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoatServerSummary {
    #[serde(rename = "_id")]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub channels: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoatCategory {
    pub id: String,
    pub title: String,
    pub channels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected(String),
    Error(String),
}

#[derive(Debug, Clone)]
pub enum LogLevel {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub level: LogLevel,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct RateStatus {
    pub waiting: bool,
    pub label: String,
}

impl Default for RateStatus {
    fn default() -> Self {
        Self {
            waiting: false,
            label: "Ready".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum WorkerEvent {
    DiscordServersLoaded(Result<Vec<DiscordGuildSummary>, String>),
    StoatServersLoaded(Result<Vec<StoatServerSummary>, String>),
    DiscordRateStatus(RateStatus),
    StoatRateStatus(RateStatus),
    Log(LogEntry),
    Progress {
        completed: usize,
        total: usize,
        stage: String,
    },
    CopyFinished(Result<String, String>),
}
