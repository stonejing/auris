//! Users and their devices. A user logs a device in with their name and
//! password once; the device gets a token of its own, sent as
//! `Authorization: Bearer …` (the web interface keeps it in an HttpOnly
//! cookie). Only the token's hash is stored, and a device can be logged out
//! from any other. There is no signing up: an admin makes accounts (the first
//! one with `auris-cloud add-user`).

use std::sync::Arc;

use anyhow::{Context, Result};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use auris_proto::{Login, LoginReply};
use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{ApiError, ApiResult, Cloud, S, db};

const COOKIE: &str = "auris";
const MIN_PASSWORD: usize = 8;

/// Who a request comes from (an extension set by [`require_device`]).
#[derive(Debug, Clone)]
pub struct Device {
    pub id: String,
    /// The user it belongs to; everything it reads and writes is theirs.
    pub owner: i64,
    pub admin: bool,
}

pub fn random_hex(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(hex::encode(buf))
}

fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Argon2 is slow on purpose; kept off the async threads.
async fn hash_password(password: String) -> Result<String> {
    tokio::task::spawn_blocking(move || {
        Argon2::default().hash_password(password.as_bytes()).map(|h| h.to_string()).map_err(|e| anyhow::anyhow!("{e}"))
    })
    .await?
}

async fn password_matches(hash: String, password: String) -> Result<bool> {
    Ok(tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
    })
    .await?)
}

fn check_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
        return Err(ApiError::unprocessable("用户名要 1 到 40 个字"));
    }
    Ok(name.to_string())
}

fn check_password(password: &str) -> Result<(), ApiError> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(ApiError::unprocessable(format!("密码至少 {MIN_PASSWORD} 位")));
    }
    Ok(())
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
    let Some(row) = db
        .query_opt(
            "SELECT d.id, d.owner, u.admin, d.last_seen FROM devices d JOIN users u ON u.id = d.owner WHERE d.token_hash = $1",
            &[&token_hash(token)],
        )
        .await?
    else {
        return Ok(None);
    };
    let device = Device { id: row.get(0), owner: row.get(1), admin: row.get(2) };
    let last_seen: String = row.get(3);
    let now = db::now();
    // Within the same minute is close enough for "last seen".
    if last_seen.get(..16) != now.get(..16) {
        db.execute("UPDATE devices SET last_seen = $2 WHERE id = $1", &[&device.id, &now]).await?;
    }
    Ok(Some(device))
}

pub async fn login(State(c): S, Json(b): Json<Login>) -> Result<Response, ApiError> {
    let db = c.client().await?;
    let user = db.query_opt("SELECT id, password_hash FROM users WHERE lower(name) = lower($1)", &[&b.username.trim()]).await?;
    // A missing user is checked against a dummy hash, so both take as long.
    let (owner, hash): (Option<i64>, String) = match &user {
        Some(r) => (Some(r.get(0)), r.get(1)),
        None => (None, "$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into()),
    };
    let ok = password_matches(hash, b.password).await?;
    let Some(owner) = owner.filter(|_| ok) else {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        return Err(ApiError(StatusCode::UNAUTHORIZED, "用户名或密码不对".into()));
    };
    let token = random_hex(32)?;
    let id = random_hex(8)?;
    let name = match b.device.trim() {
        "" => "未命名设备".to_string(),
        d => d.chars().take(60).collect(),
    };
    let now = db::now();
    db.execute("INSERT INTO devices VALUES ($1, $2, $3, $4, $5, $5)", &[&id, &owner, &name, &token_hash(&token), &now]).await?;
    tracing::info!("user {owner}: device {name} ({id}) logged in");
    let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=34560000");
    Ok(([(header::SET_COOKIE, cookie)], Json(LoginReply { token, device_id: id })).into_response())
}

pub async fn logout(State(c): S, axum::Extension(d): axum::Extension<Device>) -> Result<Response, ApiError> {
    c.client().await?.execute("DELETE FROM devices WHERE id = $1", &[&d.id]).await?;
    let cookie = format!("{COOKIE}=; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=0");
    Ok(([(header::SET_COOKIE, cookie)], StatusCode::NO_CONTENT).into_response())
}

#[derive(Serialize)]
pub struct Me {
    id: i64,
    name: String,
    admin: bool,
}

pub async fn me(State(c): S, axum::Extension(d): axum::Extension<Device>) -> ApiResult<Me> {
    let r = c.client().await?.query_one("SELECT id, name, admin FROM users WHERE id = $1", &[&d.owner]).await?;
    Ok(Json(Me { id: r.get(0), name: r.get(1), admin: r.get(2) }))
}

#[derive(Deserialize)]
pub struct PasswordChange {
    old: String,
    new: String,
}

/// Changes one's own password; the other devices stay logged in.
pub async fn change_password(State(c): S, axum::Extension(d): axum::Extension<Device>, Json(b): Json<PasswordChange>) -> Result<StatusCode, ApiError> {
    check_password(&b.new)?;
    let db = c.client().await?;
    let hash: String = db.query_one("SELECT password_hash FROM users WHERE id = $1", &[&d.owner]).await?.get(0);
    if !password_matches(hash, b.old).await? {
        return Err(ApiError::unprocessable("原密码不对"));
    }
    let hash = hash_password(b.new).await?;
    db.execute("UPDATE users SET password_hash = $2 WHERE id = $1", &[&d.owner, &hash]).await?;
    Ok(StatusCode::NO_CONTENT)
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
    let rows = c
        .client()
        .await?
        .query("SELECT id, name, created_at, last_seen FROM devices WHERE owner = $1 ORDER BY last_seen DESC", &[&d.owner])
        .await?;
    Ok(Json(
        rows.iter()
            .map(|r| DeviceView { id: r.get(0), name: r.get(1), created_at: r.get(2), last_seen: r.get(3), this: r.get::<_, String>(0) == d.id })
            .collect(),
    ))
}

pub async fn remove_device(State(c): S, axum::Extension(d): axum::Extension<Device>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let gone = c.client().await?.execute("DELETE FROM devices WHERE id = $1 AND owner = $2", &[&id, &d.owner]).await?;
    if gone == 0 {
        return Err(ApiError::not_found("no such device"));
    }
    Ok(StatusCode::NO_CONTENT)
}

// --- Managing users (admins only) ---

fn require_admin(d: &Device) -> Result<(), ApiError> {
    if d.admin { Ok(()) } else { Err(ApiError(StatusCode::FORBIDDEN, "只有管理员能管理用户".into())) }
}

#[derive(Serialize)]
pub struct UserView {
    id: i64,
    name: String,
    admin: bool,
    created_at: String,
    books: i64,
    devices: i64,
}

pub async fn users(State(c): S, axum::Extension(d): axum::Extension<Device>) -> ApiResult<Vec<UserView>> {
    require_admin(&d)?;
    let rows = c
        .client()
        .await?
        .query(
            "SELECT u.id, u.name, u.admin, u.created_at,
               (SELECT count(*) FROM books b WHERE b.owner = u.id AND NOT b.removed),
               (SELECT count(*) FROM devices v WHERE v.owner = u.id)
             FROM users u ORDER BY u.id",
            &[],
        )
        .await?;
    Ok(Json(
        rows.iter()
            .map(|r| UserView { id: r.get(0), name: r.get(1), admin: r.get(2), created_at: r.get(3), books: r.get(4), devices: r.get(5) })
            .collect(),
    ))
}

#[derive(Deserialize)]
pub struct NewUser {
    username: String,
    password: String,
    #[serde(default)]
    admin: bool,
}

pub async fn add_user(State(c): S, axum::Extension(d): axum::Extension<Device>, Json(b): Json<NewUser>) -> Result<StatusCode, ApiError> {
    require_admin(&d)?;
    create_user(&*c.client().await?, &b.username, b.password, b.admin).await?;
    Ok(StatusCode::CREATED)
}

async fn create_user(db: &tokio_postgres::Client, name: &str, password: String, admin: bool) -> Result<i64, ApiError> {
    let name = check_name(name)?;
    check_password(&password)?;
    let taken: bool = db.query_one("SELECT EXISTS(SELECT 1 FROM users WHERE lower(name) = lower($1))", &[&name]).await?.get(0);
    if taken {
        return Err(ApiError::unprocessable(format!("已经有用户叫 {name}")));
    }
    let hash = hash_password(password).await?;
    let row = db
        .query_one("INSERT INTO users (name, password_hash, admin, created_at) VALUES ($1, $2, $3, $4) RETURNING id", &[&name, &hash, &admin, &db::now()])
        .await?;
    Ok(row.get(0))
}

#[derive(Deserialize)]
pub struct UserEdit {
    password: Option<String>,
    admin: Option<bool>,
}

/// Resets a user's password (logging out all their devices) or makes them an admin or not.
pub async fn edit_user(State(c): S, axum::Extension(d): axum::Extension<Device>, Path(id): Path<i64>, Json(b): Json<UserEdit>) -> Result<StatusCode, ApiError> {
    require_admin(&d)?;
    let db = c.client().await?;
    if let Some(admin) = b.admin {
        if !admin && id == d.owner {
            return Err(ApiError::unprocessable("不能取消自己的管理员身份"));
        }
        db.execute("UPDATE users SET admin = $2 WHERE id = $1", &[&id, &admin]).await?;
    }
    if let Some(password) = b.password {
        check_password(&password)?;
        let hash = hash_password(password).await?;
        db.execute("UPDATE users SET password_hash = $2 WHERE id = $1", &[&id, &hash]).await?;
        db.execute("DELETE FROM devices WHERE owner = $1 AND id <> $2", &[&id, &d.id]).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes a user with everything they have.
pub async fn remove_user(State(c): S, axum::Extension(d): axum::Extension<Device>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    require_admin(&d)?;
    if id == d.owner {
        return Err(ApiError::unprocessable("不能删除自己"));
    }
    let _w = c.write.lock().await;
    let gone = c.client().await?.execute("DELETE FROM users WHERE id = $1", &[&id]).await?;
    if gone == 0 {
        return Err(ApiError::not_found("no such user"));
    }
    let covers = c.media.join("covers").join(id.to_string());
    let _ = tokio::fs::remove_dir_all(covers).await;
    Ok(StatusCode::NO_CONTENT)
}

/// `auris-cloud add-user <name> [--admin]`: makes an account, reading its
/// password from stdin. The first account is always an admin.
pub async fn add_user_cli(db: &tokio_postgres::Client, args: &[String]) -> Result<()> {
    let name = args.first().context("usage: auris-cloud add-user <name> [--admin]  (password on stdin)")?;
    let mut password = String::new();
    std::io::stdin().read_line(&mut password)?;
    let password = password.trim_end_matches(['\r', '\n']).to_string();
    let first: bool = db.query_one("SELECT NOT EXISTS(SELECT 1 FROM users)", &[]).await?.get(0);
    let admin = first || args.iter().any(|a| a == "--admin");
    let id = create_user(db, name, password, admin).await.map_err(|e| anyhow::anyhow!(e.1))?;
    println!("user {name} (id {id}){}", if admin { ", admin" } else { "" });
    Ok(())
}
