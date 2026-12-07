use anyhow::{Context, Result};
use serde::{Deserialize, Deserializer, Serialize};
use std::fs;
use std::path::Path;

use crate::plugins::fcitx5::Fcitx5WindowRule;
use crate::plugins::sleepy::SleepyConfig;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub umbra: UmbraConfig,
    /// fcitx5 window rules: `[[fcitx5]]` array of tables
    #[serde(default)]
    pub fcitx5: Vec<Fcitx5WindowRule>,
    #[serde(default)]
    pub sleepy: Option<SleepyConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UmbraConfig {
    #[serde(default)]
    pub plugins: PluginsConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PluginsConfig {
    #[serde(default)]
    pub fcitx5: bool,
    #[serde(default)]
    pub sleepy: bool,
}

impl PluginsConfig {
    pub fn is_enabled(&self, name: &str) -> bool {
        match name {
            "fcitx5" => self.fcitx5,
            "sleepy" => self.sleepy,
            _ => false,
        }
    }
}

impl Config {
    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self> {
        let path = path.as_ref();

        // Create default config if file doesn't exist (piri behavior)
        if !path.exists() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).context("failed to create config directory")?;
            }
            let default_content = include_str!("../config.example.toml");
            fs::write(path, default_content)
                .with_context(|| format!("failed to write default config: {}", path.display()))?;
            log::info!("created default config at {}", path.display());
        }

        let content = fs::read_to_string(path)
            .with_context(|| format!("failed to read config file: {}", path.display()))?;
        // NOTE: no env expansion of content — `$` appears in regex patterns.
        let config: Config = toml::from_str(&content)
            .with_context(|| format!("failed to parse config file: {}", path.display()))?;
        Ok(config)
    }
}

/// Deserialize either a single string or a list of strings into Vec<String>.
/// (Shared by fcitx5 rules and future plugins.)
pub(crate) fn deserialize_string_or_vec<'de, D>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    use serde::de::Error;
    let value: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    match value {
        None => Ok(None),
        Some(serde_json::Value::String(s)) => Ok(Some(vec![s])),
        Some(serde_json::Value::Array(arr)) => {
            let mut out = Vec::new();
            for v in arr {
                match v {
                    serde_json::Value::String(s) => out.push(s),
                    other => return Err(Error::custom(format!("expected string, got {}", other))),
                }
            }
            Ok(Some(out))
        }
        Some(other) => Err(Error::custom(format!(
            "expected string or list, got {}",
            other
        ))),
    }
}

/// Default config path: ~/.config/umbriel/umbra.toml
#[allow(dead_code)]
pub fn default_config_path() -> String {
    "~/.config/umbriel/umbra.toml".to_string()
}

#[allow(dead_code)]
pub fn expand_path(path: &str) -> std::path::PathBuf {
    let expanded = shellexpand::tilde(path);
    std::path::PathBuf::from(expanded.as_ref())
}
