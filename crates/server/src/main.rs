use auris_core::config::Config;
use auris_server::{AppState, serve};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())).init();
    let cfg = Config::from_env()?;
    let addr = std::net::SocketAddr::new(cfg.bind, cfg.port);
    for lib in &cfg.libraries {
        tracing::info!("library {}: {}", lib.id, lib.path.display());
    }
    let state = AppState::new(cfg)?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("listening on http://{addr}");
    serve(state, listener).await
}
