use std::fs;
use std::path::PathBuf;

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::models::CopyOptions;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub discord_api_key: String,
    pub discord_is_bot: bool,
    pub selected_discord_guild_id: String,

    pub stoat_api_key: String,
    pub stoat_is_bot: bool,
    pub stoat_api_base: String,
    pub selected_stoat_server_id: String,

    pub options: CopyOptions,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            discord_api_key: String::new(),
            discord_is_bot: true,
            selected_discord_guild_id: String::new(),
            stoat_api_key: String::new(),
            stoat_is_bot: true,
            stoat_api_base: "https://api.stoat.chat".to_string(),
            selected_stoat_server_id: String::new(),
            options: CopyOptions::default(),
        }
    }
}

pub fn config_file_path() -> PathBuf {
    if let Some(proj) = ProjectDirs::from("com", "CraftAnything", "DiscordToStoatCopier") {
        let dir = proj.config_dir();
        let _ = fs::create_dir_all(dir);
        return dir.join("config.json");
    }
    PathBuf::from("discord-to-stoat-config.json")
}

pub fn load_config() -> AppConfig {
    let path = config_file_path();
    match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str::<AppConfig>(&raw).unwrap_or_default(),
        Err(_) => AppConfig::default(),
    }
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    let path = config_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create config folder: {e}"))?;
    }
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("Failed to serialize config: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("Failed to write config: {e}"))
}
