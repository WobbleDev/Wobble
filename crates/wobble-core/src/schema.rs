//! Database schema: DDL, the current schema version (`CURRENT_SCHEMA_VERSION`), upgrades from
//! each version in `UPGRADABLE_SCHEMA_VERSIONS`, and default worksite seeding.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::id::IdSource;

pub const CURRENT_SCHEMA_VERSION: i64 = 33;
/// The versions this app upgrades from. v28 is the last version without the sync tables. v29
/// and the two v30 layouts were experimental sync versions. Migrations from v12 through v27
/// were squashed into the bootstrap, so databases at those versions are refused.
/// v31 is the last version without text Attributes, v32 the last without `sync_doc_changes`.
/// Whoever raises `CURRENT_SCHEMA_VERSION` must add 33 here, which also brings it under the
/// pre-upgrade backup.
const UPGRADABLE_SCHEMA_VERSIONS: [i64; 5] = [28, 29, 30, 31, 32];

/// Whether an existing database at this version is upgraded in place. The upgrade entry point
/// backs a file-backed database up before handing it to `apply_migrations`; adding a version
/// here also brings it under that backup.
pub(crate) fn is_upgradable_source(version: i64) -> bool {
    UPGRADABLE_SCHEMA_VERSIONS.contains(&version)
}

pub const DEFAULT_WORKSITE_NAME: &str = "My Worksite";
const DEFAULT_COMMITTEE_GOAL: i64 = 5;

/// Stock attributes ship with no options: the names and kinds are defaults, the values belong
/// to each organizer.
const DEFAULT_WORKER_ATTRIBUTES: &[(&str, &str, &[&str])] = &[
    ("Department", "category", &[]),
    ("Role", "category", &[]),
    ("Shifts", "tag", &[]),
];

/// The Spanish creation template. Only the editable default labels differ; kinds, empty
/// answers, target and identity generation are shared with English.
const DEFAULT_SPANISH_WORKSITE_NAME: &str = "Mi lugar de trabajo";
const DEFAULT_SPANISH_WORKER_ATTRIBUTES: &[(&str, &str, &[&str])] = &[
    ("Departamento", "category", &[]),
    ("Puesto", "category", &[]),
    ("Turnos", "tag", &[]),
];

/// The creation-time template locale a caller may request. It affects only the new
/// Worksite's editable default labels; it is not stored on the Worksite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum WorksiteTemplateLocale {
    #[serde(rename = "en")]
    En,
    #[serde(rename = "es-419")]
    Es419,
}

impl WorksiteTemplateLocale {
    pub(crate) fn default_name(self) -> &'static str {
        match self {
            Self::En => DEFAULT_WORKSITE_NAME,
            Self::Es419 => DEFAULT_SPANISH_WORKSITE_NAME,
        }
    }

    fn default_worker_attributes(
        self,
    ) -> &'static [(&'static str, &'static str, &'static [&'static str])] {
        match self {
            Self::En => DEFAULT_WORKER_ATTRIBUTES,
            Self::Es419 => DEFAULT_SPANISH_WORKER_ATTRIBUTES,
        }
    }
}

/// A Worksite as the handlers surface it. Serializes as the TS shape
/// (`{id, name, committeeGoal}`) as the page reads it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Worksite {
    pub id: String,
    pub name: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub committee_goal: i64,
}

impl Worksite {
    pub fn new(id: String, name: String, committee_goal: i64) -> Self {
        Self {
            id,
            name,
            committee_goal,
        }
    }
}

/// Kept apart so that the v32 upgrade recreates the table with exactly this text. `kind` has no
/// CHECK: `WorkerAttributeKind` is the one list of kinds, so a new one needs no rebuild.
const ATTRIBUTES_DDL: &str = r#"
CREATE TABLE worker_attributes (
  id TEXT PRIMARY KEY NOT NULL,
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  name TEXT NOT NULL COLLATE NOCASE,
  kind TEXT NOT NULL,
  options TEXT NOT NULL CHECK (json_valid(options)),
  position INTEGER NOT NULL,
  UNIQUE (worksite_id, name)
);
"#;

const DDL: &str = r#"
CREATE TABLE worksites (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  committee_goal INTEGER NOT NULL DEFAULT 5
);
CREATE TABLE workers (
  id TEXT PRIMARY KEY NOT NULL,
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  email TEXT NOT NULL,
  phone TEXT NOT NULL,
  assessment TEXT NOT NULL,
  notes TEXT NOT NULL CHECK (json_valid(notes))
);
CREATE INDEX IF NOT EXISTS idx_workers_worksite_id ON workers(worksite_id);
CREATE TABLE worker_relationships (
  worker_a_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  worker_b_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  CHECK (worker_a_id <> worker_b_id),
  PRIMARY KEY (worker_a_id, worker_b_id)
);
CREATE INDEX IF NOT EXISTS idx_worker_relationships_worker_b_id ON worker_relationships(worker_b_id, worker_a_id);
CREATE TABLE worker_attribute_values (
  worker_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  attribute_id TEXT NOT NULL REFERENCES worker_attributes(id) ON DELETE CASCADE,
  value TEXT NOT NULL CHECK (json_valid(value)),
  PRIMARY KEY (worker_id, attribute_id)
);
CREATE TABLE agitations (
  id TEXT PRIMARY KEY NOT NULL,
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  text TEXT NOT NULL COLLATE NOCASE,
  UNIQUE (worksite_id, text)
);
CREATE TABLE worker_agitations (
  worker_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  agitation_id TEXT NOT NULL REFERENCES agitations(id) ON DELETE CASCADE,
  PRIMARY KEY (worker_id, agitation_id)
);
CREATE TABLE languages (
  id TEXT PRIMARY KEY NOT NULL,
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  name TEXT NOT NULL COLLATE NOCASE,
  UNIQUE (worksite_id, name)
);
CREATE TABLE worker_languages (
  worker_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  language_id TEXT NOT NULL REFERENCES languages(id) ON DELETE CASCADE,
  PRIMARY KEY (worker_id, language_id)
);
CREATE TABLE schema_migrations (
  version INTEGER PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TRIGGER worker_relationships_same_worksite
BEFORE INSERT ON worker_relationships
WHEN (SELECT worksite_id FROM workers WHERE id = NEW.worker_a_id)
  <> (SELECT worksite_id FROM workers WHERE id = NEW.worker_b_id)
BEGIN
  SELECT RAISE(ABORT, 'Relationships must connect workers in the same worksite.');
END;
"#;

/// One typed key/value row per installation setting (the registry in `app_settings.rs` owns
/// the types, allowed values and defaults).
const APP_SETTINGS_DDL: &str = r#"
CREATE TABLE app_settings (
  key TEXT PRIMARY KEY NOT NULL,
  value TEXT NOT NULL
);
"#;

/// One Worker draft per (Worksite, worker id), where the sentinel worker id 'new' holds the
/// not-yet-created Worker's draft (ADR-0023).
const DRAFT_DDL: &str = r#"
CREATE TABLE worker_drafts (
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  worker_id TEXT NOT NULL,
  payload TEXT NOT NULL CHECK (json_valid(payload)),
  updated_at TEXT NOT NULL,
  PRIMARY KEY (worksite_id, worker_id)
);
CREATE TRIGGER worker_drafts_cascade_worker
AFTER DELETE ON workers
BEGIN
  DELETE FROM worker_drafts WHERE worker_id = OLD.id;
END;
"#;

/// A Worksite's named, versioned saved views. The name is unique per Worksite regardless of
/// case; the snapshot is validated JSON that the core decodes strictly on every read.
const SAVED_VIEW_DDL: &str = r#"
CREATE TABLE saved_views (
  id TEXT PRIMARY KEY NOT NULL,
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  name TEXT NOT NULL COLLATE NOCASE,
  kind TEXT NOT NULL CHECK (kind IN ('workers', 'mapping')),
  snapshot TEXT NOT NULL CHECK (json_valid(snapshot)),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE (worksite_id, name)
);
"#;

fn has_table(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![name],
        |_| Ok(()),
    )
    .is_ok()
}

pub(crate) fn read_schema_version(conn: &Connection) -> Result<Option<i64>> {
    if !has_table(conn, "schema_migrations") {
        return Ok(None);
    }
    let version = conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
        row.get(0)
    })?;
    Ok(version)
}

fn record_migration(conn: &Connection, version: i64, name: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO schema_migrations (version, name) VALUES (?1, ?2)",
        params![version, name],
    )?;
    Ok(())
}

fn bootstrap(conn: &Connection) -> Result<()> {
    conn.execute_batch(DDL)?;
    conn.execute_batch(ATTRIBUTES_DDL)?;
    conn.execute_batch(APP_SETTINGS_DDL)?;
    conn.execute_batch(DRAFT_DDL)?;
    conn.execute_batch(SAVED_VIEW_DDL)?;
    conn.execute_batch(crate::sync::lifecycle::SYNC_DDL)?;
    crate::app_settings::seed_default_settings(conn)?;
    record_migration(conn, CURRENT_SCHEMA_VERSION, "current-schema-bootstrap")?;
    Ok(())
}

/// One upgrade step. `version` is the schema version the step produces; `apply` is handed the
/// version the database had before the upgrade began.
struct Migration {
    version: i64,
    name: &'static str,
    apply: fn(&Connection, i64) -> Result<()>,
}

/// The upgrade steps, oldest first. A step runs only on a database older than its version.
const MIGRATIONS: [Migration; 5] = [
    Migration {
        version: 29,
        name: "worksite-sync-tables",
        apply: |conn, _| Ok(conn.execute_batch(crate::sync::lifecycle::SYNC_DDL)?),
    },
    Migration {
        version: 30,
        name: "worksite-sync-metadata",
        apply: |_, _| Ok(()),
    },
    Migration {
        version: 31,
        name: "sync-reconciliation",
        // Unifies the experimental v29 and v30 Sync layouts by disconnecting their groups and
        // emptying their Sync state, so it must never run on any other source.
        apply: |conn, source| {
            if matches!(source, 29 | 30) {
                crate::sync::lifecycle::retire_experimental_groups(conn)?;
            }
            Ok(())
        },
    },
    Migration {
        version: 32,
        name: "text-attributes",
        apply: |conn, _| {
            allow_text_attributes(conn)?;
            // An older build may have skipped newer changes and moved past them, so read the
            // whole folder again. A change already applied does nothing.
            conn.execute("UPDATE sync_worksite_state SET dropbox_cursor = NULL", [])?;
            Ok(())
        },
    },
    Migration {
        version: 33,
        name: "sync-document-changes",
        // Every statement in it keeps what is already there. The stored documents stay as
        // they are, each with no changes since.
        apply: |conn, _| Ok(conn.execute_batch(crate::sync::lifecycle::SYNC_DDL)?),
    },
];

/// SQLite can only drop a CHECK by recreating the table. Dropping it would cascade into the
/// values, so both are set aside and put back.
fn allow_text_attributes(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TEMP TABLE kept_attributes AS SELECT * FROM worker_attributes;
         CREATE TEMP TABLE kept_values AS SELECT * FROM worker_attribute_values;
         DELETE FROM worker_attribute_values;
         DROP TABLE worker_attributes;",
    )?;
    conn.execute_batch(ATTRIBUTES_DDL)?;
    conn.execute_batch(
        "INSERT INTO worker_attributes (id, worksite_id, name, kind, options, position)
           SELECT id, worksite_id, name, kind, options, position FROM kept_attributes;
         INSERT INTO worker_attribute_values (worker_id, attribute_id, value)
           SELECT worker_id, attribute_id, value FROM kept_values;
         DROP TABLE temp.kept_attributes;
         DROP TABLE temp.kept_values;",
    )?;
    Ok(())
}

/// Runs and records every step newer than `source`, all in one transaction.
fn upgrade(conn: &Connection, source: i64, migrations: &[Migration]) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    for migration in migrations.iter().filter(|step| step.version > source) {
        (migration.apply)(&tx, source)?;
        record_migration(&tx, migration.version, migration.name)?;
    }
    tx.commit()?;
    Ok(())
}

/// Bootstraps an empty database, keeps an already-current one, upgrades any version listed in
/// `UPGRADABLE_SCHEMA_VERSIONS` to `CURRENT_SCHEMA_VERSION` in one transaction, and refuses the
/// rest.
pub fn apply_migrations(conn: &Connection) -> Result<()> {
    let version = read_schema_version(conn)?;
    if version == Some(CURRENT_SCHEMA_VERSION) {
        return Ok(());
    }

    if let Some(version) = version.filter(|version| is_upgradable_source(*version)) {
        return upgrade(conn, version, &MIGRATIONS);
    }

    refuse_unsupported(conn)?;
    bootstrap(conn)
}

/// Refuses a database this app can neither open nor upgrade. It only reads, so callers run it
/// before anything that writes and the app that owns the file can still open it.
pub(crate) fn refuse_unsupported(conn: &Connection) -> Result<()> {
    let version = read_schema_version(conn)?;
    if version.is_some_and(|v| v == CURRENT_SCHEMA_VERSION || is_upgradable_source(v)) {
        return Ok(());
    }
    let worker_tables_exist = has_table(conn, "workers")
        || has_table(conn, "worker_relationships")
        || has_table(conn, "worker_attributes");
    if !worker_tables_exist && version.is_none() {
        return Ok(());
    }
    let version_text = version
        .map(|v| v.to_string())
        .unwrap_or_else(|| "unknown".to_owned());
    let code = if version.is_some_and(|v| v > CURRENT_SCHEMA_VERSION) {
        "database_version_too_new"
    } else {
        "database_version_too_old"
    };
    Err(Error::coded(
        code,
        format!(
            "Worker database schema version {version_text} is unsupported. This app supports schema version {CURRENT_SCHEMA_VERSION} and upgrades version 28, version 29, version 30, version 31 and version 32 databases."
        ),
    ))
}

/// Inserts a Worksite with the default committee goal and returns it.
pub fn insert_worksite(
    conn: &Connection,
    name: &str,
    id_source: &impl IdSource,
) -> Result<Worksite> {
    let worksite = Worksite::new(id_source.next_id(), name.to_owned(), DEFAULT_COMMITTEE_GOAL);
    conn.execute(
        "INSERT INTO worksites (id, name, committee_goal) VALUES (?1, ?2, ?3)",
        params![worksite.id, worksite.name, worksite.committee_goal],
    )?;
    Ok(worksite)
}

/// Seeds the three stock Worker-scoped attributes for an English Worksite. This is the
/// fixture seeding `db::open_seeded` keeps for tests; new Worksites use
/// `seed_default_worker_attributes_for`.
pub fn seed_default_worker_attributes(
    conn: &Connection,
    worksite_id: &str,
    id_source: &impl IdSource,
) -> Result<()> {
    seed_default_worker_attributes_for(conn, worksite_id, id_source, WorksiteTemplateLocale::En)
}

/// Seeds the starter questions a new Worksite gets: the creation template's localized labels
/// and the original template cardinalities (Department and Role Single-Select, Shifts
/// Multi-Select). The v21 assignment scope has left the current product, so a fresh Worksite
/// keeps no scope metadata; the v22 cardinality inference applies only to upgraded Attributes.
pub fn seed_default_worker_attributes_for(
    conn: &Connection,
    worksite_id: &str,
    id_source: &impl IdSource,
    locale: WorksiteTemplateLocale,
) -> Result<()> {
    for (position, attribute) in locale.default_worker_attributes().iter().enumerate() {
        conn.execute(
            "INSERT INTO worker_attributes (id, worksite_id, name, kind, options, position) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id_source.next_id(),
                worksite_id,
                attribute.0,
                attribute.1,
                serde_json::to_string(attribute.2)?,
                position as i64,
            ],
        )?;
    }
    // Stock attributes ship with no options, so there is nothing to resolve: record the
    // bundled lists revision now and a first save takes the steady-state path.
    crate::abbreviation_revision::mark_lists_current(conn, worksite_id)?;
    Ok(())
}

#[cfg(test)]
#[path = "schema_tests.rs"]
mod tests;
