use anyhow::Result;
use clap::{Parser, Subcommand};
use log::info;
use std::path::PathBuf;

mod config;
mod daemon;
mod events;
mod plugins;
mod umbriel;
mod utils;

use config::Config;
use umbriel::UmbrielClient;

#[derive(Parser)]
#[command(name = "umbra")]
#[command(about = "A state-driven plugin daemon for the Umbriel compositor", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,

    /// Configuration file path
    #[arg(short, long, default_value = "~/.config/umbriel/umbra.toml")]
    config: String,

    /// Enable debug logging
    #[arg(short, long)]
    debug: bool,
}

#[derive(Subcommand)]
enum Commands {
    /// Run the umbra daemon in the foreground (use under systemd)
    Daemon,
    /// Validate the configuration file and exit
    ValidateConfig,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    let log_level = if cli.debug { "debug" } else { "info" };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(log_level)).init();

    let config_path = shellexpand::tilde(&cli.config).to_string();
    let config_path = PathBuf::from(config_path);

    match cli.command {
        Commands::ValidateConfig => match Config::load(&config_path) {
            Ok(_) => {
                println!("config ok: {}", config_path.display());
                Ok(())
            }
            Err(e) => {
                eprintln!("config invalid: {}", e);
                std::process::exit(1);
            }
        },
        Commands::Daemon => {
            let config = Config::load(&config_path)?;
            let client = UmbrielClient::new()?;
            info!(
                "umbra starting (socket: {}, config: {})",
                client.socket_path().display(),
                config_path.display()
            );
            daemon::run(daemon::Daemon {
                client,
                config_path,
                config,
            })
            .await
        }
    }
}
