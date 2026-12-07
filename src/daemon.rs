use anyhow::Result;
use log::{error, info, warn};
use notify::{RecursiveMode, Watcher};
use std::path::PathBuf;
use tokio::signal;
use tokio::sync::mpsc;

use crate::config::Config;
use crate::events::{EventNormalizer, UmbraEvent};
use crate::plugins::{event_stream_loop, PluginManager};
use crate::umbriel::{UmbrielClient, UmbrielEvent};
use crate::utils::{send_notification, Debounce};

pub struct Daemon {
    pub client: UmbrielClient,
    pub config_path: PathBuf,
    pub config: Config,
}

/// Messages into the plugin-manager actor.
pub enum PluginMsg {
    /// Semantic event to distribute to interested plugins.
    Event(UmbraEvent),
    /// Hot-reloaded configuration.
    NewConfig(Config),
}

/// The plugin manager actor: owns the PluginManager, processes messages
/// serially — no mutexes anywhere. Plugin state mutations and event handling
/// can never race with config reloads.
async fn plugin_actor(
    mut pm: PluginManager,
    client: UmbrielClient,
    mut rx: mpsc::UnboundedReceiver<PluginMsg>,
) {
    while let Some(msg) = rx.recv().await {
        match msg {
            PluginMsg::Event(event) => {
                pm.distribute_event(&event, &client).await;
            }
            PluginMsg::NewConfig(config) => {
                pm.update_configs(&config).await;
                if let Err(e) = pm.init(client.clone(), &config).await {
                    error!("failed to reinitialize plugins after reload: {}", e);
                    send_notification("umbra", &format!("plugin reinit failed: {}", e));
                } else {
                    info!("config hot-reloaded successfully");
                    send_notification("umbra", "configuration hot-reloaded");
                }
            }
        }
    }
    info!("plugin actor stopped");
}

/// Start a config file watcher that forwards reloads into the actor channel.
async fn start_config_watcher(
    config_path: PathBuf,
    plugin_tx: mpsc::UnboundedSender<PluginMsg>,
) -> Result<()> {
    let (tx, mut rx) = mpsc::channel::<()>(1);

    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(event) = res {
            if event.kind.is_modify() {
                let _ = tx.blocking_send(());
            }
        }
    })?;

    watcher.watch(&config_path, RecursiveMode::NonRecursive)?;

    tokio::spawn(async move {
        let _watcher = watcher; // keep alive
        let mut debouncer = Debounce::new();

        while rx.recv().await.is_some() {
            let config_path = config_path.clone();
            let plugin_tx = plugin_tx.clone();

            debouncer.debounce(
                tokio::time::Duration::from_millis(300),
                move || async move {
                    info!("config file modified, reloading...");

                    match Config::load(&config_path) {
                        Ok(new_config) => {
                            if plugin_tx.send(PluginMsg::NewConfig(new_config)).is_err() {
                                warn!("plugin actor gone, dropping config reload");
                            }
                        }
                        Err(e) => {
                            error!("failed to reload config: {}", e);
                            send_notification("umbra", &format!("config reload failed: {}", e));
                        }
                    }
                },
            );
        }
    });

    Ok(())
}

pub async fn run(daemon: Daemon) -> Result<()> {
    info!("starting umbra daemon");

    let Daemon {
        client,
        config_path,
        config,
    } = daemon;

    // Initialize plugins, then hand the manager to its actor task.
    let mut plugin_manager = PluginManager::new();
    if let Err(e) = plugin_manager.init(client.clone(), &config).await {
        warn!("failed to initialize plugins: {}", e);
    }

    let (plugin_tx, plugin_rx) = mpsc::unbounded_channel::<PluginMsg>();
    {
        let client = client.clone();
        tokio::spawn(async move {
            plugin_actor(plugin_manager, client, plugin_rx).await;
        });
    }

    // Start config watcher (best-effort)
    if let Err(e) = start_config_watcher(config_path.clone(), plugin_tx.clone()).await {
        warn!("failed to start config watcher: {}", e);
    }

    // Event channel: stream loop → daemon
    let (event_tx, mut event_rx) = mpsc::unbounded_channel::<UmbrielEvent>();

    // Spawn the reconnecting event stream
    {
        let client = client.clone();
        tokio::spawn(async move {
            event_stream_loop(client, &["windows", "workspaces"], move |line| {
                let event_tx = event_tx.clone();
                async move {
                    match UmbrielEvent::parse(&line) {
                        Ok(event) => {
                            if event_tx.send(event).is_err() {
                                warn!("event channel closed");
                            }
                        }
                        Err(e) => {
                            warn!("failed to parse umbriel event: {}", e);
                        }
                    }
                }
            })
            .await;
        });
    }

    // Signal handlers
    let mut sigterm = signal::unix::signal(signal::unix::SignalKind::terminate())?;
    let mut sigint = signal::unix::signal(signal::unix::SignalKind::interrupt())?;

    // Normalizer lives in the main loop (single owner)
    let mut normalizer = EventNormalizer::new();

    // Seed with current state so startup doesn't emit a bogus focus event
    match (client.get_windows().await, client.get_workspaces().await) {
        (Ok(windows), Ok(workspaces)) => {
            normalizer.seed(windows, workspaces);
        }
        _ => {
            warn!("failed to seed initial state; first events may be noisy");
        }
    }

    info!("umbra daemon running");

    loop {
        tokio::select! {
            _ = sigterm.recv() => {
                info!("received SIGTERM, shutting down");
                break;
            }
            _ = sigint.recv() => {
                info!("received SIGINT, shutting down");
                break;
            }
            event = event_rx.recv() => {
                match event {
                    Some(raw) => {
                        for umbra_event in normalizer.normalize(&raw) {
                            log::debug!("umbra event: {:?}", umbra_event);
                            if plugin_tx.send(PluginMsg::Event(umbra_event)).is_err() {
                                warn!("plugin actor gone, dropping event");
                            }
                        }
                    }
                    None => {
                        warn!("event channel closed, stopping daemon");
                        break;
                    }
                }
            }
        }
    }

    info!("umbra daemon stopped");
    Ok(())
}
