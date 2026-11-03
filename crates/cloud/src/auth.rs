//! One user, many devices. A device logs in once with the password and gets a
//! token of its own, which it sends as `Authorization: Bearer …` (the web
//! interface keeps it in an HttpOnly cookie). Only the token's hash is stored,
//! and a device can be logged out from any other.

use std::sync::Arc;

use anyhow::{Context, Result};
use argon2::{Argon2, PasswordHash, PasswordVerifier};
use auris_proto::{Login, LoginReply};
use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{ApiError, ApiResult, Cloud, S, db};

const COOKIE: &str = "auris";

/// The device a request comes from (an extension set by [`require_device`]).
#[derive(Debug, Clone)]
pub struct Device {
    pub id: String,
}

pub fn random_hex(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(hex::encode(buf))
}

fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn token_of(headers: &HeaderMap) -> Option<String> {
    if let Some(bearer) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")) {
        return Some(bearer.trim().to_string());
    }
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(COOKIE).and_then(|r| r.strip_prefix('=')))
        .map(str::to_string)
}

pub async fn require_device(State(c): State<Arc<Cloud>>, mut req: Request, next: Next) -> Response {
    let Some(token) = token_of(req.headers()) else { return ApiError::unauthorized().into_response() };
    match find_device(&c, &token).await {
        Ok(Some(device)) => {
            req.extensions_mut().insert(device);
            next.run(req).await
        }
        Ok(None) => ApiError::unauthorized().into_response(),
        Err(e) => e.into_response(),
    }
}

async fn find_device(c: &Cloud, token: &str) -> Result<Option<Device>, ApiError> {
    let db = c.client().await?;
    let Some(row) = db.query_opt("SELECT id, last_seen FROM devices WHERE token_hash = $1", &[&token_hash(token)]).await? else {
        return Ok(None);
    };
    let (id, last_seen): (String, String) = (row.get(0), row.get(1));
    let now = db::now();
    // Within the same minute is close enough for "last seen".
    if last_seen.get(..16) != now.get(..16) {
        db.execute("UPDATE devices SET last_seen = $2 WHERE id = $1", &[&id, &now]).await?;
    }
    Ok(Some(Device { id }))
}

pub async fn login(State(c): S, Json(b): Json<Login>) -> Result<Response, ApiError> {
    let hash = PasswordHash::new(&c.password_hash).context("AURIS_PASSWORD_HASH is not an argon2 hash")?;
    // Argon2 is slow on purpose; keep it off the async threads.
    let password = b.password;
    let ok = tokio::task::spawn_blocking(move || Argon2::default().verify_password(password.as_bytes(), &hash).is_ok()).await?;
    if !ok {
        // Slows down guessing; the password is the only way in.
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        return Err(ApiError(StatusCode::UNAUTHORIZED, "密码不对".into()));
    }
    let token = random_hex(32)?;
    let id = random_hex(8)?;
    let name = match b.device.trim() {
        "" => "未命名设备".to_string(),
        d => d.chars().take(60).collect(),
    };
    let now = db::now();
    c.client().await?.execute("INSERT INTO devices VALUES ($1, $2, $3, $4, $4)", &[&id, &name, &token_hash(&token), &now]).await?;
    tracing::info!("device {name} ({id}) logged in");
    let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=34560000");
    Ok(([(header::SET_COOKIE, cookie)], Json(LoginReply { token, device_id: id })).into_response())
}

pub async fn logout(State(c): S, axum::Extension(d): axum::Extension<Device>) -> Result<Response, ApiError> {
    c.client().await?.execute("DELETE FROM devices WHERE id = $1", &[&d.id]).await?;
    let cookie = format!("{COOKIE}=; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=0");
    Ok(([(header::SET_COOKIE, cookie)], StatusCode::NO_CONTENT).into_response())
}

#[derive(Serialize)]
pub struct DeviceView {
    id: String,
    name: String,
    created_at: String,
    last_seen: String,
    /// The device asking.
    this: bool,
}

pub async fn devices(State(c): S, axum::Extension(d): axum::Extension<Device>) -> ApiResult<Vec<DeviceView>> {
    let rows = c.client().await?.query("SELECT id, name, created_at, last_seen FROM devices ORDER BY last_seen DESC", &[]).await?;
    Ok(Json(
        rows.iter()
            .map(|r| DeviceView { id: r.get(0), name: r.get(1), created_at: r.get(2), last_seen: r.get(3), this: r.get::<_, String>(0) == d.id })
            .collect(),
    ))
}

pub async fn remove_device(State(c): S, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let gone = c.client().await?.execute("DELETE FROM devices WHERE id = $1", &[&id]).await?;
    if gone == 0 {
        return Err(ApiError::not_found("no such device"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `auris-cloud hash-password`: reads a password from stdin and prints the
/// value for `AURIS_PASSWORD_HASH`.
pub fn hash_password_cli() -> Result<()> {
    use argon2::PasswordHasher;
    let mut password = String::new();
    std::io::stdin().read_line(&mut password)?;
    let password = password.trim_end_matches(['\r', '\n']);
    anyhow::ensure!(password.chars().count() >= 8, "use at least 8 characters");
    let hash = Argon2::default().hash_password(password.as_bytes()).map_err(|e| anyhow::anyhow!("{e}"))?;
    println!("{hash}");
    Ok(())
}
