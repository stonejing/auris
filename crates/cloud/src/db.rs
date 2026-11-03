//! The cloud's PostgreSQL tables. Everything a user has (books, positions,
//! notes, rates, settings, devices) carries `owner`, their id; no query reads
//! across owners. Every synced row carries `version`, taken from one sequence
//! when it is written: a pull asks for what is newer than the last version it
//! saw. Times are RFC 3339 text in UTC, as the clients write them, so they
//! compare as strings.

use anyhow::Result;
use deadpool_postgres::GenericClient;

const SCHEMA: &str = "
CREATE SEQUENCE IF NOT EXISTS change_seq;
CREATE TABLE IF NOT EXISTS users(
  id BIGSERIAL PRIMARY KEY, name TEXT NOT NULL, password_hash TEXT NOT NULL,
  admin BOOLEAN NOT NULL DEFAULT false, created_at TEXT NOT NULL);
CREATE UNIQUE INDEX IF NOT EXISTS users_name ON users(lower(name));
CREATE TABLE IF NOT EXISTS devices(
  id TEXT PRIMARY KEY, owner BIGINT NOT NULL REFERENCES users ON DELETE CASCADE, name TEXT NOT NULL,
  token_hash TEXT NOT NULL UNIQUE, created_at TEXT NOT NULL, last_seen TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS books(
  id BIGSERIAL UNIQUE, owner BIGINT NOT NULL REFERENCES users ON DELETE CASCADE, uid TEXT NOT NULL,
  rev TEXT NOT NULL, title TEXT NOT NULL, meta JSONB NOT NULL, total BIGINT NOT NULL,
  has_cover BOOLEAN NOT NULL DEFAULT false, removed BOOLEAN NOT NULL DEFAULT false,
  published_at TEXT NOT NULL, version BIGINT NOT NULL, PRIMARY KEY(owner, uid));
CREATE TABLE IF NOT EXISTS chapters(
  owner BIGINT NOT NULL, uid TEXT NOT NULL, idx BIGINT NOT NULL, title TEXT NOT NULL, first_seq BIGINT NOT NULL,
  count BIGINT NOT NULL, level BIGINT NOT NULL, view JSONB NOT NULL, PRIMARY KEY(owner, uid, idx),
  FOREIGN KEY(owner, uid) REFERENCES books ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS segments(
  owner BIGINT NOT NULL, uid TEXT NOT NULL, seq BIGINT NOT NULL, chapter BIGINT NOT NULL, raw TEXT NOT NULL,
  tts TEXT NOT NULL, lang TEXT NOT NULL, PRIMARY KEY(owner, uid, seq),
  FOREIGN KEY(owner, uid) REFERENCES books ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS progress(
  owner BIGINT NOT NULL REFERENCES users ON DELETE CASCADE, uid TEXT NOT NULL, rev TEXT NOT NULL,
  seq BIGINT NOT NULL, anchor TEXT NOT NULL, device TEXT NOT NULL, at TEXT NOT NULL, version BIGINT NOT NULL,
  PRIMARY KEY(owner, uid));
CREATE TABLE IF NOT EXISTS progress_by_device(
  owner BIGINT NOT NULL REFERENCES users ON DELETE CASCADE, uid TEXT NOT NULL, device TEXT NOT NULL,
  rev TEXT NOT NULL, seq BIGINT NOT NULL, anchor TEXT NOT NULL, at TEXT NOT NULL, PRIMARY KEY(owner, uid, device));
CREATE TABLE IF NOT EXISTS notes(
  id TEXT PRIMARY KEY, owner BIGINT NOT NULL REFERENCES users ON DELETE CASCADE, uid TEXT NOT NULL,
  rev TEXT NOT NULL, seq BIGINT NOT NULL, anchor TEXT NOT NULL, quote TEXT NOT NULL, note TEXT NOT NULL,
  created_at TEXT NOT NULL, at TEXT NOT NULL, deleted BOOLEAN NOT NULL DEFAULT false, version BIGINT NOT NULL);
CREATE TABLE IF NOT EXISTS rates(
  owner BIGINT NOT NULL REFERENCES users ON DELETE CASCADE, uid TEXT NOT NULL, rate DOUBLE PRECISION,
  at TEXT NOT NULL, version BIGINT NOT NULL, PRIMARY KEY(owner, uid));
CREATE TABLE IF NOT EXISTS settings(
  owner BIGINT NOT NULL REFERENCES users ON DELETE CASCADE, key TEXT NOT NULL, value JSONB NOT NULL,
  at TEXT NOT NULL, version BIGINT NOT NULL, PRIMARY KEY(owner, key));
CREATE INDEX IF NOT EXISTS books_version ON books(owner, version);
CREATE INDEX IF NOT EXISTS progress_version ON progress(owner, version);
CREATE INDEX IF NOT EXISTS notes_version ON notes(owner, version);
CREATE INDEX IF NOT EXISTS notes_book ON notes(owner, uid, seq);
CREATE INDEX IF NOT EXISTS rates_version ON rates(owner, version);
CREATE INDEX IF NOT EXISTS settings_version ON settings(owner, version);
";

/// The tables of the first version, when the cloud had one password and no
/// users. It never held real data, so they are dropped rather than migrated.
const DROP_SINGLE_USER: &str = "
DROP TABLE IF EXISTS devices, books, chapters, segments, progress, progress_by_device, notes, rates, settings;
";

pub async fn migrate(db: &tokio_postgres::Client) -> Result<()> {
    let has_users: bool = db.query_one("SELECT to_regclass('users') IS NOT NULL", &[]).await?.get(0);
    if !has_users {
        db.batch_execute(DROP_SINGLE_USER).await?;
    }
    db.batch_execute(SCHEMA).await?;
    Ok(())
}

/// Now, as the clients write times.
pub fn now() -> String {
    auris_core::store::timestamp()
}

/// A client's time, unless its clock is ahead: a change "from the future"
/// would win against every later one.
pub fn clamp(at: &str) -> String {
    let now = now();
    if at > now.as_str() && minutes_ahead(at, &now) > 5 { now } else { at.to_string() }
}

/// Roughly how many minutes `later` is past `earlier` (both `YYYY-MM-DDTHH:MM:SSZ`).
fn minutes_ahead(later: &str, earlier: &str) -> i64 {
    let mins = |t: &str| -> Option<i64> {
        let date: Vec<i64> = t.get(..10)?.split('-').map(|p| p.parse().ok()).collect::<Option<_>>()?;
        let time: Vec<i64> = t.get(11..16)?.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
        Some(((date[0] * 372 + date[1] * 31 + date[2]) * 24 + time[0]) * 60 + time[1])
    };
    match (mins(later), mins(earlier)) {
        (Some(a), Some(b)) => a - b,
        _ => i64::MAX,
    }
}

/// The next version number; call with [`crate::Cloud::write`] held.
pub async fn next_version(tx: &impl GenericClient) -> Result<i64> {
    Ok(tx.query_one("SELECT nextval('change_seq')", &[]).await?.get(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_ahead() {
        assert_eq!(minutes_ahead("2026-11-03T05:10:00Z", "2026-11-03T05:00:00Z"), 10);
        assert_eq!(clamp("2000-01-01T00:00:00Z"), "2000-01-01T00:00:00Z");
        assert_eq!(clamp("2999-01-01T00:00:00Z"), now());
        assert_eq!(clamp("garbage"), now());
    }
}
