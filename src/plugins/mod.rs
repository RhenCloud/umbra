pub mod fcitx5;
pub mod sleepy;
pub mod window_utils;

use anyhow::Result;
use async_trait::async_trait;
use log::{debug, info, warn};
use tokio::time::Duration;

use crate::config::Config;
use crate::events::UmbraEvent;
use crate::umbriel::UmbrielClient;
use crate::utils::send_notification;

/// Plugin trait that all plugins must implement.
#[async_trait]
pub trait Plugin: Send + Sync {
    type Config: Clone + Send + Sync + FromConfig;

    fn new(client: UmbrielClient, config: Self::Config) -> Self
    where
        Self: Sized;

    async fn handle_event(&mut self, _event: &UmbraEvent, _client: &UmbrielClient) -> Result<()> {
        Ok(())
    }

    /// Only events passing this filter reach handle_event().
    fn is_interested_in_event(&self, _event: &UmbraEvent) -> bool {
        false
    }

    async fn update_config(&mut self, _config: Self::Config) -> Result<()> {
        Ok(())
    }
}

pub trait FromConfig {
    fn from_config(config: &Config) -> Option<Self>
    where
        Self: Sized;
}

macro_rules! register_plugins {
    ($($name:expr => $variant:ident($module:ident::$struct:ident)),* $(,)?) => {
        #[allow(clippy::large_enum_variant)]
        pub enum PluginEnum {
            $($variant($module::$struct),)*
        }

        impl PluginEnum {
            pub fn name(&self) -> &str {
                match self {
                    $(PluginEnum::$variant(_) => $name,)*
                }
            }

            async fn handle_event(&mut self, event: &UmbraEvent, client: &UmbrielClient) -> Result<()> {
                match self {
                    $(PluginEnum::$variant(p) => p.handle_event(event, client).await,)*
                }
            }

            fn is_interested_in_event(&self, event: &UmbraEvent) -> bool {
                match self {
                    $(PluginEnum::$variant(p) => p.is_interested_in_event(event),)*
                }
            }

            async fn update_config(&mut self, config: &Config) -> Result<()> {
                match self {
                    $(PluginEnum::$variant(p) => {
                        if let Some(plugin_config) = <<$module::$struct as Plugin>::Config as FromConfig>::from_config(config) {
                            p.update_config(plugin_config).await
                        } else {
                            // Plugin disabled in new config; removal handled by init.
                            Ok(())
                        }
                    },)*
                }
            }
        }

        impl PluginManager {
            pub async fn init(&mut self, client: UmbrielClient, config: &Config) -> Result<()> {
                let toggles = &config.umbra.plugins;
                $(
                    let plugin_config = <<$module::$struct as Plugin>::Config as FromConfig>::from_config(config);
                    let enabled = toggles.is_enabled($name) && plugin_config.is_some();

                    self.init_or_update_plugin($name, enabled, || {
                        PluginEnum::$variant(<$module::$struct as Plugin>::new(
                            client.clone(),
                            plugin_config.unwrap(),
                        ))
                    }).await?;
                )*
                Ok(())
            }
        }
    };
}

register_plugins! {
    "fcitx5" => Fcitx5(fcitx5::Fcitx5Plugin),
    "sleepy" => Sleepy(sleepy::SleepyPlugin),
}

pub struct PluginManager {
    plugins: Vec<PluginEnum>,
}

impl Default for PluginManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginManager {
    pub fn new() -> Self {
        Self {
            plugins: Vec::new(),
        }
    }

    /// Distribute one semantic event to interested plugins.
    pub async fn distribute_event(&mut self, event: &UmbraEvent, client: &UmbrielClient) {
        for plugin in &mut self.plugins {
            if plugin.is_interested_in_event(event) {
                if let Err(e) = plugin.handle_event(event, client).await {
                    warn!("Plugin {} error: {}", plugin.name(), e);
                    send_notification("umbra", &format!("Plugin {} error", plugin.name()));
                }
            }
        }
    }

    async fn init_or_update_plugin<F>(
        &mut self,
        name: &str,
        enabled: bool,
        create_plugin: F,
    ) -> Result<()>
    where
        F: FnOnce() -> PluginEnum,
    {
        let existing = self.plugins.iter().position(|p| p.name() == name);

        if enabled {
            if let Some(idx) = existing {
                debug!(
                    "plugin {} exists, keeping (config updates happen separately)",
                    name
                );
                let _ = idx;
            } else {
                info!("initializing plugin: {}", name);
                self.plugins.push(create_plugin());
            }
        } else if existing.is_some() {
            info!("disabling plugin: {}", name);
            self.plugins.retain(|p| p.name() != name);
        }
        Ok(())
    }

    /// Push updated config into all live plugins (hot reload path).
    pub async fn update_configs(&mut self, config: &Config) {
        for plugin in &mut self.plugins {
            if let Err(e) = plugin.update_config(config).await {
                warn!("failed to update plugin {} config: {}", plugin.name(), e);
            }
        }
    }
}

/// Reconnecting event-stream loop shared by the daemon.
///
/// Connects to umbriel, subscribes to `events`, forwards each raw line to
/// `on_line`, reconnects forever with a 1s backoff.
pub async fn event_stream_loop<F, Fut>(
    client: UmbrielClient,
    events: &'static [&'static str],
    mut on_line: F,
) where
    F: FnMut(String) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let mut first = true;
    loop {
        match client.subscribe(events).await {
            Ok(mut sub) => {
                if first {
                    send_notification("umbra", "started, umbriel event stream connected");
                    first = false;
                }
                info!("umbriel event stream connected");
                loop {
                    match sub.lines.next_line().await {
                        Ok(Some(line)) => {
                            if line.trim().is_empty() {
                                continue;
                            }
                            on_line(line).await;
                        }
                        Ok(None) => {
                            warn!("umbriel event stream closed, reconnecting...");
                            break;
                        }
                        Err(e) => {
                            warn!("umbriel event stream error: {}, reconnecting...", e);
                            break;
                        }
                    }
                }
            }
            Err(e) => {
                warn!("failed to subscribe to umbriel: {}, retrying in 1s", e);
            }
        }
        tokio::time::sleep(Duration::from_millis(1000)).await;
    }
}
