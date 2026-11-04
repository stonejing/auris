//! Auris Cloud: the shared shelf, positions, notes and settings of every
//! device, the Edge voices for devices that cannot reach them themselves, and
//! the web interface for any browser (docs/sync-design.md).
//!
//! Configured from the environment (`/etc/auris.env` on oracle-test):
//!
//! | variable | |
//! |---|---|
//! | `DATABASE_URL` | PostgreSQL, e.g. `postgres://auris:…@127.0.0.1/auris` |
//! | `AURIS_WEB_ORIGINS` | where the web interface is served from, comma-separated (`https://auris.forgotway.com`): those pages may call the API with their login cookie |
//! | `AURIS_BIND` | `127.0.0.1:18097` |
//! | `AURIS_MEDIA_DIR` | `/var/lib/auris/media`: covers and audio |
//! | `AURIS_WEB_DIR` | a built web interface to serve too (for trying it locally) |
//! | `AURIS_ACCEL` | nginx's internal location for the media folder (e.g. `/_media/`): files are then sent by nginx |
//!
//! Accounts are made by an admin in the web interface's settings; the first
//! one with `echo <password> | auris-cloud add-user <name>`.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use auris_core::tts::{LarkConfig, Tts};
use axum::extract::DefaultBodyLimit;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router, middleware};
use deadpool_postgres::Pool;

mod auth;
mod books;
mod db;
mod sync;

pub struct Cloud {
    db: Pool,
    media: PathBuf,
    accel: Option<String>,
    tts: Tts,
    /// Writes that take a version number go one at a time, so versions are
    /// committed in order and a pull never skips one still being written.
    write: tokio::sync::Mutex<()>,
    /// `(user, version)` of each commit, for `/sync/events`.
    changed: tokio::sync::broadcast::Sender<(i64, i64)>,
}

type S = axum::extract::State<Arc<Cloud>>;

impl Cloud {
    async fn client(&self) -> Result<deadpool_postgres::Object, ApiError> {
        self.db.get().await.map_err(|e| ApiError::from(anyhow::anyhow!("PostgreSQL: {e}")))
    }

    /// Tells listeners something of a user's was committed.
    fn notify(&self, owner: i64, version: i64) {
        let _ = self.changed.send((owner, version));
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let url = std::env::var("DATABASE_URL").context("DATABASE_URL is not set")?;
    let pg: tokio_postgres::Config = url.parse().context("DATABASE_URL")?;
    let manager = deadpool_postgres::Manager::new(pg, tokio_postgres::NoTls);
    let db = Pool::builder(manager).max_size(5).build()?;
    db::migrate(&*db.get().await.context("connect to PostgreSQL")?).await?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("add-user") {
        return auth::add_user_cli(&*db.get().await?, &args[1..]).await;
    }
    let media = PathBuf::from(std::env::var("AURIS_MEDIA_DIR").unwrap_or_else(|_| "/var/lib/auris/media".into()));
    std::fs::create_dir_all(media.join("covers"))?;
    let tts = Tts::new(media.join("clips"), LarkConfig::default())?;
    let cloud = Arc::new(Cloud {
        db,
        media,
        accel: std::env::var("AURIS_ACCEL").ok().filter(|s| !s.is_empty()),
        tts,
        write: tokio::sync::Mutex::new(()),
        changed: tokio::sync::broadcast::channel(16).0,
    });
    let bind = std::env::var("AURIS_BIND").unwrap_or_else(|_| "127.0.0.1:18097".into());
    let listener = tokio::net::TcpListener::bind(&bind).await.with_context(|| format!("bind {bind}"))?;
    tracing::info!("Auris Cloud on http://{bind}");
    axum::serve(listener, router(cloud)).await.context("server stopped")
}

fn router(cloud: Arc<Cloud>) -> Router {
    // What any logged-in device may do. The routes the web interface uses
    // match the desktop app's, with every book in the library `cloud`.
    let private = Router::new()
        .route("/books", get(books::list))
        .route("/books/{lib}/{id}", get(books::detail))
        .route("/books/{lib}/{id}/cover", get(books::cover))
        .route("/books/{lib}/{id}/image", get(books::image))
        .route("/books/{lib}/{id}/outline", get(books::outline))
        .route("/books/{lib}/{id}/chapters/{idx}", get(books::chapter))
        .route("/books/{lib}/{id}/tts/{seq}", get(books::tts_clip))
        .route("/books/{lib}/{id}/progress", get(books::get_progress).put(books::put_progress))
        .route("/books/{lib}/{id}/rate", put(books::put_rate))
        .route("/books/{lib}/{id}/notes", get(books::list_notes).post(books::add_note))
        .route("/notes/{id}", patch(books::update_note).delete(books::delete_note))
        .route("/audio/{file}", get(books::audio))
        .route("/narration/{file}", get(books::narration))
        .route("/settings", get(books::get_settings).put(books::put_settings))
        .route("/hp/status", get(books::hp_status))
        .route("/tts/preview", post(books::preview_voice))
        .route("/auth/devices", get(auth::devices))
        .route("/auth/devices/{id}", delete(auth::remove_device))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/auth/password", post(auth::change_password))
        .route("/users", get(auth::users).post(auth::add_user))
        .route("/users/{id}", patch(auth::edit_user).delete(auth::remove_user))
        .route("/sync/books", get(sync::shelf))
        .route("/sync/books/{uid}", put(sync::publish).delete(sync::unpublish))
        .route("/sync/books/{uid}/cover", put(sync::put_cover))
        .route("/sync/clips/missing", post(sync::missing_clips))
        .route("/sync/clips/{file}", put(sync::put_clip))
        .route("/sync/push", post(sync::push))
        .route("/sync/changes", get(sync::changes))
        .route("/sync/events", get(sync::events))
        // A big book with its readings is tens of MB before gzip; Cloudflare stops at 100.
        .layer(DefaultBodyLimit::max(100 << 20))
        .layer(tower_http::decompression::RequestDecompressionLayer::new())
        .route_layer(middleware::from_fn_with_state(cloud.clone(), auth::require_device));
    let api = Router::new()
        .route("/auth/login", post(auth::login))
        .route("/capabilities", get(capabilities))
        .merge(private)
        .fallback(|| async { ApiError::not_found("no such API") })
        .with_state(cloud);
    let mut app = Router::new().nest("/api", api).route("/health", get(|| async { "ok" })).layer(cors());
    if let Ok(dir) = std::env::var("AURIS_WEB_DIR") {
        let index = PathBuf::from(&dir).join("index.html");
        app = app.fallback_service(tower_http::services::ServeDir::new(dir).fallback(tower_http::services::ServeFile::new(index)));
    }
    app
}

/// The web interface lives on another origin (Cloudflare Pages) and calls
/// the API with credentials; only the origins named in `AURIS_WEB_ORIGINS` may.
fn cors() -> tower_http::cors::CorsLayer {
    use axum::http::{HeaderValue, Method};
    let origins: Vec<HeaderValue> = std::env::var("AURIS_WEB_ORIGINS")
        .unwrap_or_default()
        .split(',')
        .map(|o| o.trim().trim_end_matches('/'))
        .filter(|o| !o.is_empty())
        .filter_map(|o| HeaderValue::from_str(o).ok())
        .collect();
    tower_http::cors::CorsLayer::new()
        .allow_origin(origins)
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE])
        .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION])
        .max_age(std::time::Duration::from_secs(3600))
}

async fn capabilities() -> Json<auris_proto::Capabilities> {
    Json(auris_proto::Capabilities { kind: "cloud".into(), desktop: false, login: true })
}

pub struct ApiError(StatusCode, String);

impl ApiError {
    fn not_found(msg: &str) -> Self {
        Self(StatusCode::NOT_FOUND, msg.into())
    }
    fn unprocessable(msg: impl ToString) -> Self {
        Self(StatusCode::UNPROCESSABLE_ENTITY, msg.to_string())
    }
    fn unauthorized() -> Self {
        Self(StatusCode::UNAUTHORIZED, "请先登录".into())
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        Self(StatusCode::INTERNAL_SERVER_ERROR, format!("{:#}", e.into()))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if self.0.is_server_error() {
            tracing::error!("{}", self.1);
        }
        (self.0, [(header::CACHE_CONTROL, "no-store")], Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;
