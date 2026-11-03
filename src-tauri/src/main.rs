//! Desktop shell: starts the Auris server in-process and opens a window on it.
//! The same server is reachable from a phone browser when `AURIS_BIND` allows it.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::net::{SocketAddr, TcpListener};

use auris_core::config::Config;
use auris_server::{AppState, serve};
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::{WebviewUrl, WebviewWindowBuilder};

fn main() {
    let cfg = Config::from_env().expect("Auris configuration");
    let port = cfg.port;
    // `AURIS_DEV_URL` points the window at the Vite dev server instead, for hot
    // reload while developing (see dev.ps1 -Desktop); `cargo watch` runs the
    // server then. Starting one here too, in a moment while it is restarting,
    // would leave this build answering long after the code changed.
    let dev_url = std::env::var("AURIS_DEV_URL").ok();
    // If the port is taken, another Auris (or `auris-serve`) is already running:
    // just open a window on it.
    let listener = match dev_url {
        Some(_) => None,
        None => TcpListener::bind(SocketAddr::new(cfg.bind, port)).ok(),
    };

    tauri::Builder::default()
        .setup(move |app| {
            if let Some(listener) = listener {
                listener.set_nonblocking(true)?;
                let state = AppState::new(cfg)?;
                tauri::async_runtime::spawn(async move {
                    match tokio::net::TcpListener::from_std(listener) {
                        Ok(l) => {
                            if let Err(e) = serve(state, l).await {
                                eprintln!("auris server stopped: {e:#}");
                            }
                        }
                        Err(e) => eprintln!("auris listener: {e}"),
                    }
                });
            }
            let url = dev_url.unwrap_or_else(|| format!("http://127.0.0.1:{port}/")).parse()?;
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("Auris")
                .inner_size(1200.0, 820.0)
                .min_inner_size(420.0, 560.0)
                // Keep moving to the next sentence while minimized or hidden.
                .background_throttling(BackgroundThrottlingPolicy::Disabled)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Auris");
}
