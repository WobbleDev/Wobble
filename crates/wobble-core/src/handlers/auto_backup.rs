//! Automatic backup: a scheduled safety copy of the database, written beside it.
//!
//! The person turns it on and picks daily or weekly. While the app is open the page asks
//! `runAutoBackup` now and then; the core decides whether a copy is due, so a second window or
//! a restart never doubles up. Each copy is `<database>.pre-auto-<stamp>.sqlite`, made the same
//! way the manual export and the safety copies are (a verified, keyed copy), and the newest
//! [`crate::safety_copies::KEEP_PER_KIND`] survive. A failed copy is remembered and reported
//! with fixed copy: no path, no operating-system text. The failure clears on the next copy that
//! works.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::actions::{Answer, Ctx};
use crate::db::Db;
use crate::error::Result;
use crate::safety_copies::{self, AUTO_KIND};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum AutoBackupFrequency {
    Daily,
    Weekly,
}

impl AutoBackupFrequency {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "daily" => Some(Self::Daily),
            "weekly" => Some(Self::Weekly),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct AutoBackupFailure {
    pub at: String,
    pub code: &'static str,
    pub message: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct AutoBackupStatus {
    pub available: bool,
    pub enabled: bool,
    pub frequency: AutoBackupFrequency,
    pub last_backup_at: Option<String>,
    pub failure: Option<AutoBackupFailure>,
}

/// Reply of `runAutoBackup`: the current status and whether a copy was attempted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct AutoBackupRun {
    pub auto_backup: AutoBackupStatus,
    pub ran: bool,
}

/// Input of `changeAutoBackup`: `enabled` and/or `frequency`, with no nulls or extra keys.
#[derive(Debug, Deserialize)]
#[serde(try_from = "Map<String, Value>")]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, rename_all = "camelCase")
)]
pub(crate) struct ChangeAutoBackup {
    #[cfg_attr(feature = "ts", ts(optional))]
    enabled: Option<bool>,
    #[cfg_attr(feature = "ts", ts(optional))]
    frequency: Option<AutoBackupFrequency>,
}

impl TryFrom<Map<String, Value>> for ChangeAutoBackup {
    type Error = &'static str;

    fn try_from(fields: Map<String, Value>) -> std::result::Result<Self, Self::Error> {
        if fields.is_empty() {
            return Err(INVALID_MESSAGE);
        }
        let mut enabled = None;
        let mut frequency = None;
        for (key, value) in fields {
            match key.as_str() {
                "enabled" => enabled = Some(value.as_bool().ok_or(INVALID_MESSAGE)?),
                "frequency" => {
                    frequency = Some(
                        value
                            .as_str()
                            .and_then(AutoBackupFrequency::parse)
                            .ok_or(INVALID_MESSAGE)?,
                    );
                }
                _ => return Err(INVALID_MESSAGE),
            }
        }
        Ok(Self { enabled, frequency })
    }
}

/// Input of `runAutoBackup`: optional `{ force?: boolean }`, with no nulls or extra keys.
#[derive(Debug, Default, Deserialize)]
#[serde(try_from = "Map<String, Value>")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct RunAutoBackup {
    #[cfg_attr(feature = "ts", ts(optional))]
    force: Option<bool>,
}

impl TryFrom<Map<String, Value>> for RunAutoBackup {
    type Error = &'static str;

    fn try_from(fields: Map<String, Value>) -> std::result::Result<Self, Self::Error> {
        let mut force = None;
        for (key, value) in fields {
            match key.as_str() {
                "force" => force = Some(value.as_bool().ok_or(INVALID_MESSAGE)?),
                _ => return Err(INVALID_MESSAGE),
            }
        }
        Ok(Self { force })
    }
}

const ENABLED_KEY: &str = "autoBackup";
const FREQUENCY_KEY: &str = "autoBackupFrequency";
/// The epoch second of the last failed copy. Not part of the settings registry: it is
/// internal state, never accepted from `saveSettings` and never put on its wire.
const FAILED_AT_KEY: &str = "autoBackupFailedAt";

const FREQUENCIES: [&str; 2] = ["daily", "weekly"];
const DEFAULT_FREQUENCY: &str = "daily";
/// After a failure the copy is not retried on its own for this long, so a full disk or a
/// missing folder does not make the app write and fail every minute. "Back up now" ignores it.
const RETRY_AFTER_FAILURE_SECS: i64 = 3600;

const FAILURE_CODE: &str = "auto_backup_failed";
const FAILURE_MESSAGE: &str = "The automatic backup could not be written.";
const INVALID_MESSAGE: &str =
    "Send enabled (true or false) and/or frequency (daily or weekly) to change the automatic backup.";

fn interval_secs(frequency: &str) -> i64 {
    match frequency {
        "weekly" => 7 * 24 * 60 * 60,
        _ => 24 * 60 * 60,
    }
}

fn read_key(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()?)
}

fn write_key(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO app_settings (key, value) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn enabled(conn: &Connection) -> Result<bool> {
    Ok(read_key(conn, ENABLED_KEY)?.as_deref() == Some("true"))
}

fn frequency(conn: &Connection) -> Result<String> {
    Ok(read_key(conn, FREQUENCY_KEY)?
        .filter(|value| FREQUENCIES.contains(&value.as_str()))
        .unwrap_or_else(|| DEFAULT_FREQUENCY.to_owned()))
}

/// The stamp of the newest automatic copy beside `path`. A second copy in the same second is
/// named `<stamp>-2`, `<stamp>-3`, so only the first 15 characters are the instant.
fn newest_copy_stamp(path: &std::path::Path) -> Option<String> {
    let tail = safety_copies::newest_stamp(path, AUTO_KIND)?;
    tail.get(..15).map(str::to_owned)
}

/// A name for a copy made at `stamp` that nothing already uses: `<stamp>`, then `<stamp>-2`
/// and on. "Back up now" twice in one second must not read as a failure.
fn free_stamp(path: &std::path::Path, stamp: &str) -> String {
    let taken =
        |candidate: &str| super::data::safety_copy_path(path, "pre-auto", candidate).exists();
    if !taken(stamp) {
        return stamp.to_owned();
    }
    (2..100)
        .map(|attempt| format!("{stamp}-{attempt}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| stamp.to_owned())
}

/// `20261122T160014` as `2026-11-22T16:00:14Z`, or `None` for anything else.
fn stamp_to_iso(stamp: &str) -> Option<String> {
    let bytes = stamp.as_bytes();
    let shaped = bytes.len() == 15
        && bytes[8] == b'T'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 8 || byte.is_ascii_digit());
    shaped.then(|| {
        format!(
            "{}-{}-{}T{}:{}:{}Z",
            &stamp[0..4],
            &stamp[4..6],
            &stamp[6..8],
            &stamp[9..11],
            &stamp[11..13],
            &stamp[13..15]
        )
    })
}

/// Seconds between a copy's stamp and now, by SQLite's own clock, or `None` for a stamp
/// that does not parse.
fn age_secs(conn: &Connection, stamp: &str) -> Result<Option<i64>> {
    let Some(iso) = stamp_to_iso(stamp) else {
        return Ok(None);
    };
    Ok(conn.query_row(
        "SELECT CAST(strftime('%s', 'now') AS INTEGER) - CAST(strftime('%s', ?1) AS INTEGER)",
        [iso.replace('T', " ").trim_end_matches('Z')],
        |row| row.get(0),
    )?)
}

fn failed_at(conn: &Connection) -> Result<Option<i64>> {
    Ok(read_key(conn, FAILED_AT_KEY)?.and_then(|value| value.parse().ok()))
}

fn epoch_to_iso(conn: &Connection, epoch: i64) -> Result<Option<String>> {
    Ok(conn.query_row(
        "SELECT strftime('%Y-%m-%dT%H:%M:%SZ', ?1, 'unixepoch')",
        [epoch],
        |row| row.get(0),
    )?)
}

fn now_epoch(conn: &Connection) -> Result<i64> {
    Ok(
        conn.query_row("SELECT CAST(strftime('%s', 'now') AS INTEGER)", [], |row| {
            row.get(0)
        })?,
    )
}

/// The status the page shows. `available` is false for a database with no file, which has
/// nowhere to put a copy.
fn status(db: &Db) -> Result<AutoBackupStatus> {
    let conn = db.conn();
    let newest = db.path().and_then(newest_copy_stamp);
    let failure = match failed_at(conn)? {
        Some(epoch) => Some(AutoBackupFailure {
            at: epoch_to_iso(conn, epoch)?.unwrap_or_default(),
            code: FAILURE_CODE,
            message: FAILURE_MESSAGE,
        }),
        None => None,
    };
    let freq = AutoBackupFrequency::parse(&frequency(conn)?).unwrap_or(AutoBackupFrequency::Daily);
    Ok(AutoBackupStatus {
        available: db.path().is_some(),
        enabled: enabled(conn)?,
        frequency: freq,
        last_backup_at: newest.as_deref().and_then(stamp_to_iso),
        failure,
    })
}

/// Reads the current automatic backup status.
pub(crate) fn read_auto_backup(ctx: &Ctx, _: ()) -> Answer<AutoBackupStatus> {
    Ok(status(ctx.db)?)
}

/// Updates `enabled` and/or `frequency` and returns the fresh status.
pub(crate) fn change_auto_backup(ctx: &Ctx, input: ChangeAutoBackup) -> Answer<AutoBackupStatus> {
    if let Some(value) = input.enabled {
        write_key(ctx.db.conn(), ENABLED_KEY, &value.to_string())?;
    }
    if let Some(value) = input.frequency {
        let text = match value {
            AutoBackupFrequency::Daily => "daily",
            AutoBackupFrequency::Weekly => "weekly",
        };
        write_key(ctx.db.conn(), FREQUENCY_KEY, text)?;
    }
    Ok(status(ctx.db)?)
}

/// Whether a copy is due now: enabled, nothing newer than the interval, and not just failed.
fn due(db: &Db, path: &std::path::Path) -> Result<bool> {
    let conn = db.conn();
    if !enabled(conn)? {
        return Ok(false);
    }
    if let Some(epoch) = failed_at(conn)? {
        if now_epoch(conn)? - epoch < RETRY_AFTER_FAILURE_SECS {
            return Ok(false);
        }
    }
    let Some(stamp) = newest_copy_stamp(path) else {
        return Ok(true);
    };
    Ok(match age_secs(conn, &stamp)? {
        Some(age) => age >= interval_secs(&frequency(conn)?),
        None => true,
    })
}

/// Writes one copy named by `stamp`, prunes, and records the outcome. A failure is stored and
/// answered as a Done status carrying it: the page shows it, the action did its job.
fn write_copy(
    db: &Db,
    path: &std::path::Path,
    stamp: &str,
    secret: Option<&crate::key::Secret>,
) -> Result<()> {
    let destination = super::data::safety_copy_path(path, "pre-auto", &free_stamp(path, stamp));
    match crate::replacement::export_connection(db.conn(), &destination, secret, false) {
        Ok(()) => {
            db.conn()
                .execute("DELETE FROM app_settings WHERE key = ?1", [FAILED_AT_KEY])?;
            safety_copies::prune(path);
        }
        Err(_) => {
            write_key(db.conn(), FAILED_AT_KEY, &now_epoch(db.conn())?.to_string())?;
        }
    }
    Ok(())
}

fn run_at(
    db: &Db,
    force: bool,
    secret: Option<&crate::key::Secret>,
    stamp: Option<&str>,
) -> Result<AutoBackupRun> {
    let Some(path) = db.path() else {
        return Ok(AutoBackupRun {
            auto_backup: status(db)?,
            ran: false,
        });
    };
    if !force && !due(db, path)? {
        return Ok(AutoBackupRun {
            auto_backup: status(db)?,
            ran: false,
        });
    }
    let stamp = match stamp {
        Some(stamp) => stamp.to_owned(),
        None => super::data::timestamp(db.conn())?,
    };
    write_copy(db, path, &stamp, secret)?;
    Ok(AutoBackupRun {
        auto_backup: status(db)?,
        ran: true,
    })
}

/// Runs an automatic backup when due, or unconditionally when `force` is true.
pub(crate) fn run_auto_backup(ctx: &Ctx, input: Option<RunAutoBackup>) -> Answer<AutoBackupRun> {
    let force = input.and_then(|input| input.force).unwrap_or(false);
    Ok(run_at(ctx.db, force, ctx.secret, None)?)
}

#[cfg(test)]
#[path = "auto_backup_tests.rs"]
mod tests;
