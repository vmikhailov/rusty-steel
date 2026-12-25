use crate::ipc::ChannelEffects;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChannelConfig {
    pub enabled: bool,
    pub volume: f32,
    pub muted: bool,
    pub eq_preset: String,
    #[serde(default)]
    pub effects: ChannelEffects,
    pub target_endpoint_id: Option<String>,
    pub source_endpoint_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    pub chatmix: f32,
    #[serde(default = "default_kb_target")]
    pub kb_target: String,
    pub channels: HashMap<String, ChannelConfig>,
}

fn default_kb_target() -> String {
    "master".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            chatmix: 0.0,
            kb_target: default_kb_target(),
            channels: HashMap::new(),
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("RustySteel").join("config.json"))
}

pub fn load_config() -> AppConfig {
    let Some(path) = config_path() else {
        return AppConfig::default();
    };
    let raw = fs::read_to_string(&path).or_else(|_| {
        let legacy = std::env::var_os("APPDATA")
            .map(|a| PathBuf::from(a).join("RustSteelSeries").join("config.json"))
            .unwrap_or_default();
        fs::read_to_string(legacy)
    });
    let Ok(raw) = raw else {
        return AppConfig::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_config(cfg: &AppConfig) {
    let Some(path) = config_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(path, json);
    }
}
