use anyhow::Result;
use log::{debug, info, warn};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::{deserialize_string_or_vec, Config};
use crate::events::UmbraEvent;
use crate::plugins::window_utils::{WindowMatcher, WindowMatcherCache};
use crate::plugins::{FromConfig, Plugin};
use crate::umbriel::UmbrielClient;
use crate::utils::Throttle;

/// Fcitx5 input mode
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fcitx5InputMode {
    /// English mode (inactive = 1)
    English,
    /// Chinese mode (active = 2)
    Chinese,
}

impl Fcitx5InputMode {
    /// fcitx5-remote: 0=closed, 1=inactive(English), 2=active(Chinese)
    pub fn from_status(status: i32) -> Option<Self> {
        match status {
            0 | 1 => Some(Fcitx5InputMode::English),
            2 => Some(Fcitx5InputMode::Chinese),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fcitx5PluginConfig {
    pub rules: Vec<Fcitx5WindowRule>,
}

impl FromConfig for Fcitx5PluginConfig {
    fn from_config(config: &Config) -> Option<Self> {
        if config.fcitx5.is_empty() {
            None
        } else {
            Some(Self {
                rules: config.fcitx5.clone(),
            })
        }
    }
}

/// `[[fcitx5]]` rule in umbra.toml
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fcitx5WindowRule {
    /// Regex pattern(s) to match app_id (string or list of strings)
    #[serde(default, deserialize_with = "deserialize_string_or_vec")]
    pub app_id: Option<Vec<String>>,
    /// Regex pattern(s) to match title (string or list of strings)
    #[serde(default, deserialize_with = "deserialize_string_or_vec")]
    pub title: Option<Vec<String>>,
    /// "english" or "chinese"
    pub input_mode: String,
}

pub struct Fcitx5Plugin {
    #[allow(dead_code)]
    client: UmbrielClient,
    config: Fcitx5PluginConfig,
    matcher_cache: Arc<WindowMatcherCache>,
    switch_throttle: Throttle,
    handle_throttle: Throttle,
}

impl Fcitx5Plugin {
    fn get_current_input_mode() -> Result<Option<Fcitx5InputMode>> {
        let output = Command::new("fcitx5-remote")
            .output()
            .map_err(|e| anyhow::anyhow!("failed to execute fcitx5-remote: {}", e))?;

        if output.status.success() {
            let status_str = String::from_utf8_lossy(&output.stdout);
            let status = status_str.trim().parse::<i32>().ok();
            Ok(status.and_then(Fcitx5InputMode::from_status))
        } else {
            warn!("fcitx5-remote failed with status: {}", output.status);
            Ok(None)
        }
    }

    fn set_input_mode(mode: Fcitx5InputMode) -> Result<()> {
        let arg = match mode {
            Fcitx5InputMode::English => "-c",
            Fcitx5InputMode::Chinese => "-o",
        };
        let output = Command::new("fcitx5-remote")
            .arg(arg)
            .output()
            .map_err(|e| anyhow::anyhow!("failed to execute fcitx5-remote: {}", e))?;

        if output.status.success() {
            debug!("set fcitx5 input mode to: {:?}", mode);
            Ok(())
        } else {
            warn!("fcitx5-remote failed with status: {}", output.status);
            Err(anyhow::anyhow!("fcitx5-remote command failed"))
        }
    }

    async fn handle_focused_window(&mut self, window: &crate::umbriel::Window) -> Result<()> {
        if !self
            .handle_throttle
            .check_and_update(Duration::from_millis(200))
        {
            return Ok(());
        }

        let rules = self.config.rules.clone();
        for rule in rules.iter() {
            let matcher = WindowMatcher::new(rule.app_id.as_deref(), rule.title.as_deref());
            if self
                .matcher_cache
                .matches(window.app_id.as_ref(), Some(&window.title), &matcher)?
            {
                let target_mode = match rule.input_mode.to_lowercase().as_str() {
                    "english" | "en" => Fcitx5InputMode::English,
                    "chinese" | "cn" | "zh" => Fcitx5InputMode::Chinese,
                    _ => {
                        warn!("invalid input mode in rule: {}", rule.input_mode);
                        continue;
                    }
                };

                if let Some(current_mode) = Self::get_current_input_mode()? {
                    if current_mode != target_mode
                        && self
                            .switch_throttle
                            .check_and_update(Duration::from_millis(200))
                    {
                        info!(
                            "switching fcitx5 input mode {:?} → {:?} for window {} ({:?})",
                            current_mode, target_mode, window.id, window.app_id
                        );
                        Self::set_input_mode(target_mode)?;
                    }
                }
                return Ok(());
            }
        }

        Ok(())
    }
}

#[async_trait::async_trait]
impl Plugin for Fcitx5Plugin {
    type Config = Fcitx5PluginConfig;

    fn new(client: UmbrielClient, config: Fcitx5PluginConfig) -> Self {
        info!(
            "fcitx5 plugin initialized with {} rules",
            config.rules.len()
        );
        Self {
            client,
            config,
            matcher_cache: Arc::new(WindowMatcherCache::new()),
            switch_throttle: Throttle::new(),
            handle_throttle: Throttle::new(),
        }
    }

    async fn handle_event(&mut self, event: &UmbraEvent, _client: &UmbrielClient) -> Result<()> {
        if let UmbraEvent::FocusChanged {
            window: Some(window),
        } = event
        {
            // Small settle delay (same as piri) so rapid focus sequences collapse.
            tokio::time::sleep(Duration::from_millis(10)).await;
            let window = window.clone();
            self.handle_focused_window(&window).await?;
        }
        Ok(())
    }

    fn is_interested_in_event(&self, event: &UmbraEvent) -> bool {
        matches!(event, UmbraEvent::FocusChanged { .. })
    }

    async fn update_config(&mut self, config: Fcitx5PluginConfig) -> Result<()> {
        info!("updating fcitx5 config: {} rules", config.rules.len());
        self.config = config;
        self.matcher_cache.clear_cache();
        Ok(())
    }
}
