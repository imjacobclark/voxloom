//! `voxloom`: command-line entry point.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use voxloom_server::{ApiDoc, Config};

#[derive(Parser)]
#[command(
    name = "voxloom",
    version,
    about = "Self-hosted ebook to audiobook and podcast platform"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the API server and worker.
    Serve {
        /// Path to the TOML configuration (or set VOXLOOM_CONFIG).
        #[arg(short, long, env = "VOXLOOM_CONFIG")]
        config: PathBuf,
    },
    /// Validate a configuration file and exit.
    CheckConfig {
        #[arg(short, long, env = "VOXLOOM_CONFIG")]
        config: PathBuf,
    },
    /// Print the OpenAPI document as JSON.
    Openapi,
}

#[tokio::main]
async fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Openapi => match ApiDoc::openapi_json() {
            Ok(s) => {
                println!("{s}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        Command::CheckConfig { config } => match Config::load(&config) {
            Ok(_) => {
                println!("configuration OK");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("invalid configuration:\n{e}");
                ExitCode::from(2)
            }
        },
        Command::Serve { config } => {
            let cfg = match Config::load(&config) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("invalid configuration:\n{e}");
                    return ExitCode::from(2);
                }
            };
            let _guard = match voxloom_server::telemetry::init(&cfg.telemetry) {
                Ok(g) => g,
                Err(e) => {
                    eprintln!("telemetry: {e}");
                    return ExitCode::from(2);
                }
            };
            match voxloom_server::run(cfg).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    tracing::error!(error = %e, "fatal");
                    ExitCode::FAILURE
                }
            }
        }
    }
}
