//! Standalone server binary; the `voxloom` CLI offers the same plus helper commands.

#[tokio::main]
async fn main() {
    let Some(path) = voxloom_server::config_path_from_env()
        .or_else(|| std::env::args_os().nth(1).map(Into::into))
    else {
        eprintln!("usage: voxloom-server <config.toml>   (or set VOXLOOM_CONFIG)");
        std::process::exit(2);
    };
    let config = match voxloom_server::Config::load(&path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("invalid configuration:\n{e}");
            std::process::exit(2);
        }
    };
    let _guard = match voxloom_server::telemetry::init(&config.telemetry) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("telemetry: {e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = voxloom_server::run(config).await {
        tracing::error!(error = %e, "fatal");
        std::process::exit(1);
    }
}
