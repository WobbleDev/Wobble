//! What one edit changed: each row before and after, and what was merged into what. Temporary
//! triggers write every change to a recorded table into a temporary table, only while an edit is
//! open.
//!
//! The record holds names and notes, and the database file is encrypted, so the temporary table
//! is kept in memory.

use std::collections::{BTreeSet, HashMap, HashSet};

use rusqlite::{params_from_iter, types::Value as Sql, Connection, ErrorCode, OptionalExtension};
use serde_json::Value;

use crate::error::{Error, Result};

struct Table {
    name: &'static str,
    /// How many of the leading columns are the primary key.
    keys: usize,
    columns: &'static [&'static str],
    /// The columns that name the Worker a row is part of; none if it is part of no Worker.
    worker: &'static [&'static str],
}

/// The recorded tables, with every column each one has. Parents come before their children.
const TABLES: [Table; 10] = [
    Table {
        name: "worksites",
        keys: 1,
        columns: &["id", "name", "committee_goal"],
        worker: &[],
    },
    Table {
        name: "worker_attributes",
        keys: 1,
        columns: &["id", "worksite_id", "name", "kind", "options", "position"],
        worker: &[],
    },
    Table {
        name: "saved_views",
        keys: 1,
        columns: &[
            "id",
            "worksite_id",
            "name",
            "kind",
            "snapshot",
            "created_at",
            "updated_at",
        ],
        worker: &[],
    },
    Table {
        name: "agitations",
        keys: 1,
        columns: &["id", "worksite_id", "text"],
        worker: &[],
    },
    Table {
        name: "languages",
        keys: 1,
        columns: &["id", "worksite_id", "name"],
        worker: &[],
    },
    Table {
        name: "workers",
        keys: 1,
        columns: &[
            "id",
            "worksite_id",
            "name",
            "email",
            "phone",
            "assessment",
            "notes",
        ],
        worker: &["id"],
    },
    Table {
        name: "worker_attribute_values",
        keys: 2,
        columns: &["worker_id", "attribute_id", "value"],
        worker: &["worker_id"],
    },
    Table {
        name: "worker_agitations",
        keys: 2,
        columns: &["worker_id", "agitation_id"],
        worker: &["worker_id"],
    },
    Table {
        name: "worker_languages",
        keys: 2,
        columns: &["worker_id", "language_id"],
        worker: &["worker_id"],
    },
    Table {
        name: "worker_relationships",
        keys: 2,
        columns: &["worker_a_id", "worker_b_id"],
        worker: &["worker_a_id", "worker_b_id"],
    },
];

/// An entry merged into another. The rows alone cannot tell this from a delete.
pub(super) struct Fold {
    /// What the entry is: `"worker"`, `"agitation"`, `"language"` or `"answer"`.
    pub(super) kind: String,
    pub(super) folded: String,
    pub(super) kept: String,
}

/// One row's net change. `old` is `None` for a new row, `new` for a deleted one.
pub(super) struct Row {
    table: &'static Table,
    /// Which [`part`] of the edit changed it. The rows of one part lie together.
    pub(super) part: u32,
    pub(super) old: Option<Vec<Value>>,
    pub(super) new: Option<Vec<Value>>,
}

impl Row {
    pub(super) fn table(&self) -> &'static str {
        self.table.name
    }

    /// A text column of the row as it is now, or as it was if it is gone. Meant for the key
    /// columns and `worksite_id`, which are never null.
    pub(super) fn id(&self, column: usize) -> &str {
        self.new
            .as_ref()
            .or(self.old.as_ref())
            .and_then(|values| values[column].as_str())
            .unwrap_or_default()
    }

    /// The columns of an updated row that differ, each with its name, old and new value.
    pub(super) fn changed(&self) -> impl Iterator<Item = (&'static str, &Value, &Value)> {
        let both = self.old.iter().zip(&self.new);
        both.flat_map(|(old, new)| self.table.columns.iter().zip(old.iter().zip(new)))
            .filter(|(_, (old, new))| old != new)
            .map(|(column, (old, new))| (*column, old, new))
    }

    fn key(&self) -> (&'static str, Vec<String>) {
        let key = (0..self.table.keys).map(|column| self.id(column).to_owned());
        (self.table.name, key.collect())
    }

    /// Puts this row back as the edit found it. `false`: it no longer holds what the edit left,
    /// or what it held no longer fits (its Agitation or other Worker is gone).
    fn put_back(&self, conn: &Connection) -> Result<bool> {
        let Table {
            name,
            keys,
            columns,
            ..
        } = self.table;
        let mut values = Vec::new();
        let mut is = |column: &str, value: &Value| {
            values.push(sql(value));
            format!("{column} IS ?{}", values.len())
        };
        let statement = match (&self.old, &self.new) {
            (Some(old), None) => {
                let marks: Vec<String> = (1..=columns.len()).map(|n| format!("?{n}")).collect();
                values.extend(old.iter().map(sql));
                format!(
                    "INSERT INTO {name} ({}) VALUES ({})",
                    columns.join(", "),
                    marks.join(", ")
                )
            }
            (None, Some(new)) => {
                let same: Vec<String> = columns.iter().zip(new).map(|(c, v)| is(c, v)).collect();
                format!("DELETE FROM {name} WHERE {}", same.join(" AND "))
            }
            (Some(old), Some(new)) => {
                // The key, and only the columns the edit changed: a newer value in any other
                // column stays and does not stop the Undo.
                let (mut set, mut same) = (Vec::new(), Vec::new());
                for (n, column) in columns.iter().enumerate() {
                    if n < *keys || old[n] != new[n] {
                        same.push(is(column, &new[n]));
                    }
                }
                for (n, column) in columns.iter().enumerate() {
                    if old[n] != new[n] {
                        values.push(sql(&old[n]));
                        set.push(format!("{column} = ?{}", values.len()));
                    }
                }
                format!(
                    "UPDATE {name} SET {} WHERE {}",
                    set.join(", "),
                    same.join(" AND ")
                )
            }
            (None, None) => return Ok(true),
        };
        let done = conn
            .prepare_cached(&statement)?
            .execute(params_from_iter(values));
        match done {
            Ok(1) => Ok(true),
            // A row the edit added that is already gone needs nothing. A Worker, Agitation or
            // Language may be gone because it was merged into another, which keeps what it
            // held, so of those Undo cannot say that it took the addition back.
            Ok(_) => Ok(self.old.is_none() && !self.can_merge() && !self.exists(conn)?),
            Err(error) if error.sqlite_error_code() == Some(ErrorCode::ConstraintViolation) => {
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }

    fn can_merge(&self) -> bool {
        matches!(self.table.name, "workers" | "agitations" | "languages")
    }

    fn exists(&self, conn: &Connection) -> Result<bool> {
        let Table {
            name,
            keys,
            columns,
            ..
        } = self.table;
        let is: Vec<String> = (0..*keys)
            .map(|n| format!("{} = ?{}", columns[n], n + 1))
            .collect();
        let key = (0..*keys).map(|n| self.id(n));
        Ok(conn
            .prepare_cached(&format!("SELECT 1 FROM {name} WHERE {}", is.join(" AND ")))?
            .exists(params_from_iter(key))?)
    }
}

/// A recorded column as SQLite takes it back. Every recorded column is text, a number or null.
pub(super) fn sql(value: &Value) -> Sql {
    match value {
        Value::String(text) => Sql::Text(text.clone()),
        Value::Number(number) => match number.as_i64() {
            Some(whole) => Sql::Integer(whole),
            None => number.as_f64().map_or(Sql::Null, Sql::Real),
        },
        _ => Sql::Null,
    }
}

/// Applies an edit's rows backwards, last first. `false` as soon as one cannot go back; the
/// caller then rolls back. A Relationship with one of the `lost` Workers stays gone.
pub(super) fn apply_backwards(
    conn: &Connection,
    rows: &[Row],
    lost: &HashSet<&str>,
) -> Result<bool> {
    for row in rows.iter().rev() {
        let tie = row.table() == "worker_relationships";
        if tie && (lost.contains(row.id(0)) || lost.contains(row.id(1))) {
            continue;
        }
        if !row.put_back(conn)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `done` touches nothing that `edit` did not: removing a row the edit added must not
/// take along what has been linked to it since.
pub(super) fn only_these(done: &[Row], edit: &[Row]) -> bool {
    let known: HashSet<_> = edit.iter().map(Row::key).collect();
    done.iter().all(|row| known.contains(&row.key()))
}

/// Every recorded row that is part of one Worker, as stored now. Answers and Notes are read as
/// JSON, so that the same value written another way is equal.
pub(super) fn of_worker(conn: &Connection, id: &str) -> Result<Vec<Value>> {
    let mut found = Vec::new();
    for table in TABLES.iter().filter(|table| !table.worker.is_empty()) {
        let Table { name, columns, .. } = table;
        let is: Vec<String> = table.worker.iter().map(|c| format!("{c} = ?1")).collect();
        let mut statement = conn.prepare_cached(&format!(
            "SELECT json_array({}) FROM {name} WHERE {} ORDER BY 1",
            columns.join(", "),
            is.join(" OR ")
        ))?;
        for row in statement.query_map([id], |row| row.get::<_, String>(0))? {
            let mut values: Vec<Value> = serde_json::from_str(&row?)?;
            for (column, value) in columns.iter().zip(&mut values) {
                if matches!(*column, "value" | "notes") {
                    *value = serde_json::from_str(value.as_str().unwrap_or_default())?;
                }
            }
            found.push(Value::Array(values));
        }
    }
    Ok(found)
}

/// The Workers these rows belong to that are still there, each with its Worksite.
pub(super) fn touched_workers(conn: &Connection, rows: &[Row]) -> Result<Vec<(String, String)>> {
    let mut ids = BTreeSet::new();
    for row in rows {
        ids.insert(row.id(0));
        if row.table() == "worker_relationships" {
            ids.insert(row.id(1));
        }
    }
    let mut statement = conn.prepare_cached("SELECT worksite_id FROM workers WHERE id = ?1")?;
    let mut found = Vec::new();
    for id in ids {
        let worksite: Option<String> = statement.query_row([id], |row| row.get(0)).optional()?;
        if let Some(worksite) = worksite {
            found.push((id.to_owned(), worksite));
        }
    }
    Ok(found)
}

/// The only operations allowed to change a recorded table outside [`super::save`] and
/// [`super::undo`].
#[derive(Clone, Copy)]
#[allow(dead_code)] // Release builds do not inspect the reason.
pub(crate) enum Exempt {
    /// Creating a Worksite and seeding its default Attributes.
    CreateWorksite,
    /// Deleting a Worksite and cascading its rows.
    DeleteWorksite,
    /// Replacing the open database with a backup, or relinking one after Restore.
    Restore,
    /// Erasing every Worksite in the database.
    Erase,
    /// Upgrading the database schema.
    DatabaseUpgrade,
    /// Applying changes that arrive from Sync (including projection, join and detach).
    SyncApply,
}

#[cfg(any(debug_assertions, test))]
struct FlagGuard<'a> {
    conn: &'a Connection,
    view: &'static str,
}

#[cfg(any(debug_assertions, test))]
impl Drop for FlagGuard<'_> {
    fn drop(&mut self) {
        if let Ok(depth) =
            self.conn
                .query_row(&format!("SELECT on_ FROM temp.{}", self.view), [], |row| {
                    row.get::<_, i64>(0)
                })
        {
            if depth > 0 {
                let _ = self.conn.execute_batch(&format!(
                    "DROP VIEW temp.{view}; CREATE TEMP VIEW {view} AS SELECT {next} AS on_;",
                    view = self.view,
                    next = depth - 1,
                ));
            }
        }
    }
}

#[cfg(any(debug_assertions, test))]
fn push_flag<'a>(conn: &'a Connection, view: &'static str) -> Option<FlagGuard<'a>> {
    let depth: i64 = conn
        .query_row(&format!("SELECT on_ FROM temp.{view}"), [], |row| {
            row.get(0)
        })
        .ok()?;
    conn.execute_batch(&format!(
        "DROP VIEW temp.{view}; CREATE TEMP VIEW {view} AS SELECT {next} AS on_;",
        next = depth + 1,
    ))
    .ok()?;
    Some(FlagGuard { conn, view })
}

/// Arms the debug/test write guard for `body`. Outside debug and test builds this is a no-op.
#[cfg(any(debug_assertions, test))]
pub(crate) fn guard<T>(conn: &Connection, body: impl FnOnce() -> T) -> T {
    let _g = push_flag(conn, "edit_guard");
    body()
}

/// Arms the debug/test write guard for `body`. Outside debug and test builds this is a no-op.
#[cfg(not(any(debug_assertions, test)))]
#[inline(always)]
pub(crate) fn guard<T>(_conn: &Connection, body: impl FnOnce() -> T) -> T {
    body()
}

/// Allows `body` to change recorded tables outside [`super::save`] and [`super::undo`].
/// Outside debug and test builds this is a no-op.
#[cfg(any(debug_assertions, test))]
pub(crate) fn exempt<T>(conn: &Connection, _why: Exempt, body: impl FnOnce() -> T) -> T {
    let _g = push_flag(conn, "edit_exempt");
    body()
}

/// Allows `body` to change recorded tables outside [`super::save`] and [`super::undo`].
/// Outside debug and test builds this is a no-op.
#[cfg(not(any(debug_assertions, test)))]
#[inline(always)]
pub(crate) fn exempt<T>(_conn: &Connection, _why: Exempt, body: impl FnOnce() -> T) -> T {
    body()
}

/// Adds the recording triggers to a connection that has the current schema. They write only
/// between [`start`] and [`finish`].
pub(crate) fn install(conn: &Connection) -> Result<()> {
    // Set before the temporary tables exist: changing it later would drop them.
    let mut sql = String::from(
        "PRAGMA temp_store = MEMORY;
         CREATE TEMP TABLE edit_open (yes INTEGER);
         CREATE TEMP TABLE edit_rows (n INTEGER PRIMARY KEY, t INTEGER NOT NULL, old TEXT, new TEXT);
         CREATE TEMP TABLE edit_folds (kind TEXT NOT NULL, folded TEXT NOT NULL, kept TEXT NOT NULL);
        ",
    );
    for (t, table) in TABLES.iter().enumerate() {
        let name = table.name;
        let row = |of: &str| {
            let columns = table.columns.iter().map(|column| format!("{of}.{column}"));
            format!("json_array({})", columns.collect::<Vec<_>>().join(", "))
        };
        let differs = table
            .columns
            .iter()
            // A name column compares without case, and a change of case is still a change.
            .map(|column| format!("OLD.{column} IS NOT NEW.{column} COLLATE BINARY"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let open = "EXISTS (SELECT 1 FROM temp.edit_open)";
        let null = || "NULL".to_owned();
        for (event, when, old, new) in [
            ("INSERT", open.to_owned(), null(), row("NEW")),
            ("DELETE", open.to_owned(), row("OLD"), null()),
            (
                "UPDATE",
                format!("{open} AND ({differs})"),
                row("OLD"),
                row("NEW"),
            ),
        ] {
            sql.push_str(&format!(
                "CREATE TEMP TRIGGER edit_{name}_{event} AFTER {event} ON main.{name} \
                 WHEN {when} BEGIN \
                 INSERT INTO edit_rows (t, old, new) VALUES ({t}, {old}, {new}); END;\n"
            ));
        }
    }
    #[cfg(any(debug_assertions, test))]
    {
        // Use TEMP VIEWs instead of tables so arming/disarming the guard is DDL and never
        // increments SQLite's `total_changes()`.
        sql.push_str(
            "CREATE TEMP VIEW edit_guard AS SELECT 0 AS on_;\n\
             CREATE TEMP VIEW edit_exempt AS SELECT 0 AS on_;\n",
        );
        for table in &TABLES {
            let name = table.name;
            for event in ["INSERT", "DELETE", "UPDATE"] {
                sql.push_str(&format!(
                    "CREATE TEMP TRIGGER edit_{name}_{event}_guard BEFORE {event} ON main.{name} \
                     WHEN (SELECT on_ FROM temp.edit_guard) > 0 \
                      AND NOT EXISTS (SELECT 1 FROM temp.edit_open) \
                      AND (SELECT on_ FROM temp.edit_exempt) = 0 \
                     BEGIN \
                       SELECT RAISE(ABORT, 'Table {name} changed outside edits::save'); \
                     END;\n"
                ));
            }
        }
    }
    conn.execute_batch(&sql)?;
    Ok(())
}

/// Starts recording. The caller holds the edit's transaction, so rolling it back also empties
/// the record.
pub(super) fn start(conn: &Connection) -> Result<()> {
    conn.prepare_cached("INSERT INTO temp.edit_open VALUES (1)")?
        .execute([])?;
    Ok(())
}

/// Starts a new part of the edit being saved, one that [`super::undo`] can leave alone and
/// still put the others back. Outside an edit it does nothing.
pub(super) fn part(conn: &Connection) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO temp.edit_rows (t) SELECT -1 WHERE EXISTS (SELECT 1 FROM temp.edit_open)",
    )?
    .execute([])?;
    Ok(())
}

/// Says that the edit being saved merges `folded` into `kept`. Outside an edit it does nothing,
/// as the triggers do.
pub(crate) fn fold(conn: &Connection, kind: &str, folded: &str, kept: &str) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO temp.edit_folds SELECT ?1, ?2, ?3 \
         WHERE EXISTS (SELECT 1 FROM temp.edit_open)",
    )?
    .execute([kind, folded, kept])?;
    Ok(())
}

/// The merges the edit named, in the order it named them. Read once, after [`finish`].
pub(super) fn take_folds(conn: &Connection) -> Result<Vec<Fold>> {
    let folds = conn
        .prepare_cached("SELECT kind, folded, kept FROM temp.edit_folds ORDER BY rowid")?
        .query_map([], |row| {
            Ok(Fold {
                kind: row.get(0)?,
                folded: row.get(1)?,
                kept: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    conn.prepare_cached("DELETE FROM temp.edit_folds")?
        .execute([])?;
    Ok(folds)
}

/// Stops recording and answers one net change per row of each part, in the order the rows were
/// first touched. A row that ends a part as it began it is left out.
pub(super) fn finish(conn: &Connection) -> Result<Vec<Row>> {
    let mut net = Net::default();
    {
        let mut statement =
            conn.prepare_cached("SELECT t, old, new FROM temp.edit_rows ORDER BY n")?;
        let mut found = statement.query([])?;
        while let Some(row) = found.next()? {
            let t: i64 = row.get(0)?;
            if t < 0 {
                net.next_part();
                continue;
            }
            let table = usize::try_from(t)
                .ok()
                .and_then(|t| TABLES.get(t))
                .ok_or_else(|| Error::Message(format!("Unknown recorded table {t}.")))?;
            let values = |column: usize| -> Result<Option<Vec<Value>>> {
                let json: Option<String> = row.get(column)?;
                Ok(json.map(|json| serde_json::from_str(&json)).transpose()?)
            };
            net.add(Row {
                table,
                part: net.part,
                old: values(1)?,
                new: values(2)?,
            });
        }
    }
    conn.prepare_cached("DELETE FROM temp.edit_rows")?
        .execute([])?;
    conn.prepare_cached("DELETE FROM temp.edit_open")?
        .execute([])?;
    Ok(net.rows())
}

/// Reduces the changes to one per row and part: what it was at first and what it is at last.
#[derive(Default)]
struct Net {
    part: u32,
    at: HashMap<(&'static str, Vec<String>), usize>,
    rows: Vec<Row>,
}

impl Net {
    fn next_part(&mut self) {
        self.part += 1;
        self.at.clear();
    }

    fn add(&mut self, row: Row) {
        // An update that changes the key is one row gone and another there.
        if let (Some(old), Some(new)) = (&row.old, &row.new) {
            if old[..row.table.keys] != new[..row.table.keys] {
                let (table, part) = (row.table, row.part);
                self.add(Row {
                    table,
                    part,
                    old: row.old,
                    new: None,
                });
                self.add(Row {
                    table,
                    part,
                    old: None,
                    new: row.new,
                });
                return;
            }
        }
        match self.at.get(&row.key()) {
            Some(&index) => self.rows[index].new = row.new,
            None => {
                self.at.insert(row.key(), self.rows.len());
                self.rows.push(row);
            }
        }
    }

    fn rows(self) -> Vec<Row> {
        self.rows
            .into_iter()
            .filter(|row| row.old != row.new)
            .collect()
    }
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
