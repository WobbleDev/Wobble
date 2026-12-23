//! The one place a record becomes Sync operations.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use serde_json::Value;

use super::record::{Fold, Row};
use crate::assembly::read_worker;
use crate::error::{Error, Result};
use crate::sync::capture::{capture_worksite_mutation, worker_to_update};
use crate::sync::crdt::WorksiteCrdt;
use crate::worksite_persistence::find_worksite;

/// Tells Sync what `rows` changed and `folds` merged, in the caller's transaction: one capture
/// per Worksite. An edit belongs to one Worksite, so its merges do too.
pub(super) fn tell_sync(conn: &Connection, rows: &[Row], folds: &[Fold]) -> Result<()> {
    let mut by_worksite: BTreeMap<String, Vec<&Row>> = BTreeMap::new();
    for row in rows {
        let worksite = match row.table() {
            "agitations" | "languages" | "workers" => row.id(1).to_owned(),
            // A link belongs to the Worksite of its Worker.
            _ => worksite_of(conn, row.id(0))?,
        };
        by_worksite.entry(worksite).or_default().push(row);
    }
    for (worksite, rows) in by_worksite {
        capture_worksite_mutation(conn, &worksite, |crdt| {
            tell_folds(crdt, folds)?;
            tell(conn, crdt, &worksite, &rows)
        })?;
    }
    Ok(())
}

fn tell_folds(crdt: &WorksiteCrdt, folds: &[Fold]) -> Result<()> {
    for fold in folds {
        let merges = match fold.kind.as_str() {
            "agitation" => "agitation_merges",
            "language" => "language_merges",
            kind => return Err(not_sent(kind)),
        };
        crdt.record_fold(merges, &fold.folded, &fold.kept)?;
    }
    Ok(())
}

fn tell(conn: &Connection, crdt: &WorksiteCrdt, worksite: &str, rows: &[&Row]) -> Result<()> {
    // A Worker the document has never held is sent whole: its changed fields alone would
    // leave a partial Worker there.
    let edited: BTreeSet<&str> = rows
        .iter()
        .filter(|row| {
            matches!(
                row.table(),
                "workers" | "worker_attribute_values" | "worker_agitations" | "worker_languages"
            )
        })
        .map(|row| row.id(0))
        .collect();
    let mut sent_whole = BTreeSet::new();
    for id in edited {
        if crdt.extract_raw_worker(id).is_none() {
            let scope = find_worksite(conn, worksite)?;
            let worker = read_worker(conn, &scope, id)?.ok_or_else(|| not_sent("workers"))?;
            crdt.upsert_worker(id, &worker_to_update(&worker))?;
            sent_whole.insert(id);
        }
    }

    for row in rows {
        let present = row.new.is_some();
        match row.table() {
            "agitations" => match &row.new {
                Some(new) => crdt.upsert_agitation(row.id(0), text(&new[2]))?,
                None => crdt.delete_agitation(row.id(0))?,
            },
            "languages" => match &row.new {
                Some(new) => crdt.upsert_language(row.id(0), text(&new[2]))?,
                None => crdt.delete_language(row.id(0))?,
            },
            "worker_relationships" => crdt.set_relationship(row.id(0), row.id(1), present)?,
            _ if sent_whole.contains(row.id(0)) => {}
            "workers" => tell_worker(crdt, row)?,
            "worker_attribute_values" => tell_attribute_value(crdt, row)?,
            "worker_agitations" => {
                crdt.set_worker_member(row.id(0), "agitations", row.id(1), present)?
            }
            "worker_languages" => {
                crdt.set_worker_member(row.id(0), "languages", row.id(1), present)?
            }
            table => return Err(not_sent(table)),
        }
    }
    Ok(())
}

fn tell_worker(crdt: &WorksiteCrdt, row: &Row) -> Result<()> {
    // Creating and deleting a Worker do not come through `save` yet.
    if row.old.is_none() || row.new.is_none() {
        return Err(not_sent(row.table()));
    }
    let id = row.id(0);
    for (column, old, new) in row.changed() {
        match column {
            "name" | "email" | "phone" | "assessment" => {
                crdt.set_worker_field(id, column, text(new))?
            }
            "notes" => crdt.set_worker_notes(id, &parse(old)?, &parse(new)?)?,
            _ => return Err(not_sent(row.table())),
        }
    }
    Ok(())
}

/// A removed value is not sent: only an Attribute that is gone takes one away.
fn tell_attribute_value(crdt: &WorksiteCrdt, row: &Row) -> Result<()> {
    let Some(new) = &row.new else {
        return Ok(());
    };
    let value = parse(&new[2])?;
    // The same value written another way is not a change.
    if let Some(old) = &row.old {
        if parse(&old[2])? == value {
            return Ok(());
        }
    }
    crdt.set_worker_attribute_value(row.id(0), row.id(1), &value)
}

fn worksite_of(conn: &Connection, worker_id: &str) -> Result<String> {
    Ok(conn
        .prepare_cached("SELECT worksite_id FROM workers WHERE id = ?1")?
        .query_row([worker_id], |row| row.get(0))?)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// The JSON a text column holds.
fn parse(value: &Value) -> Result<Value> {
    Ok(serde_json::from_str(text(value))?)
}

/// A change this feed has no operation for. Refusing it keeps the devices from drifting apart.
fn not_sent(table: &str) -> Error {
    Error::Message(format!("This change to {table} cannot be sent to Sync."))
}
