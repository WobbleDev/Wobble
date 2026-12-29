//! The one place a record becomes Sync operations.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use serde_json::Value;

use super::record::{Fold, Row};
use crate::assembly::{read_worker, read_workers};
use crate::attribute_migration::{answers_from_json, PositionedWorkerAttributeDefinition};
use crate::error::{Error, Result};
use crate::saved_view_persistence::get_view;
use crate::sync::canonicalize::{canonicalize, CanonicalWorker};
use crate::sync::capture::{
    capture_worksite_mutation, merged_into, project_document_workers, worker_to_update,
};
use crate::sync::crdt::WorksiteCrdt;
use crate::worksite_persistence::find_worksite;

/// Tells Sync what `rows` changed and `folds` merged, in the caller's transaction: one capture
/// per Worksite. An edit belongs to one Worksite, so its merges do too. `unmerged` is the Worker
/// whose merge an Undo takes back.
pub(super) fn tell_sync(
    conn: &Connection,
    locale: &str,
    rows: &[Row],
    folds: &[Fold],
    unmerged: Option<&str>,
) -> Result<()> {
    // A deleted Worker can no longer say which Worksite its links belonged to.
    let gone: BTreeMap<&str, &str> = rows
        .iter()
        .filter(|row| row.table() == "workers" && row.new.is_none())
        .map(|row| (row.id(0), row.id(1)))
        .collect();
    let mut by_worksite: BTreeMap<String, Vec<&Row>> = BTreeMap::new();
    for row in rows {
        let worksite = match row.table() {
            "worksites" => row.id(0).to_owned(),
            "workers" | "worker_attributes" | "agitations" | "languages" | "saved_views" => {
                row.id(1).to_owned()
            }
            // A link belongs to the Worksite of its Worker.
            _ => match gone.get(row.id(0)) {
                Some(worksite) => (*worksite).to_owned(),
                None => worksite_of(conn, row.id(0))?,
            },
        };
        by_worksite.entry(worksite).or_default().push(row);
    }
    for (worksite, rows) in by_worksite {
        let mut brought_back = BTreeSet::new();
        capture_worksite_mutation(conn, &worksite, |crdt| {
            // Before the folds: a merged answer is taken out of its Attribute first.
            tell_attributes(conn, crdt, &worksite, locale, &rows)?;
            tell_folds(crdt, folds)?;
            brought_back = tell(conn, crdt, &worksite, &rows, folds, unmerged)?;
            Ok(())
        })?;
        // Another device may have edited a Worker while it was deleted or merged away here, so
        // what is stored becomes what the document holds, not what the Undo wrote.
        if !brought_back.is_empty() {
            project_document_workers(conn, &worksite, &brought_back)?;
        }
    }
    Ok(())
}

/// Whether these rows remove a Worker that another device merged someone into. Only the Sync
/// document knows: a Worker who took nothing over is stored as they were added.
pub(super) fn takes_a_merged_worker(conn: &Connection, rows: &[Row]) -> Result<bool> {
    let gone = |row: &&Row| row.table() == "workers" && row.new.is_none();
    let Some(first) = rows.iter().find(gone) else {
        return Ok(false);
    };
    let kept = merged_into(conn, first.id(1))?;
    Ok(rows.iter().filter(gone).any(|row| kept.contains(row.id(0))))
}

/// The changed Attributes go as one configuration before and after. An Attribute the edit did
/// not change is in neither.
fn tell_attributes(
    conn: &Connection,
    crdt: &WorksiteCrdt,
    worksite: &str,
    locale: &str,
    rows: &[&Row],
) -> Result<()> {
    let changed = rows.iter().filter(|row| row.table() == "worker_attributes");
    let previous = definitions(changed.clone().filter_map(|row| row.old.as_deref()))?;
    let next = definitions(changed.filter_map(|row| row.new.as_deref()))?;
    if previous.is_empty() && next.is_empty() {
        return Ok(());
    }
    crdt.set_locale(locale)?;
    crdt.apply_attributes_configuration(&previous, &next)?;
    let stays = |attr: &PositionedWorkerAttributeDefinition| {
        previous
            .iter()
            .any(|old| old.id == attr.id && old.position == attr.position)
    };
    if next.iter().all(stays) {
        return Ok(());
    }
    // Every one, because stored Attributes are numbered without gaps and the document's may
    // have some, so one that stays where it is here can still have another number there.
    let mut stored =
        conn.prepare("SELECT id, position FROM worker_attributes WHERE worksite_id = ?1")?;
    let mut stored = stored.query([worksite])?;
    while let Some(attr) = stored.next()? {
        crdt.place_attribute(&attr.get::<_, String>(0)?, attr.get(1)?)?;
    }
    Ok(())
}

/// The definitions that recorded Attribute rows hold, in column order.
fn definitions<'a>(
    rows: impl Iterator<Item = &'a [Value]>,
) -> Result<Vec<PositionedWorkerAttributeDefinition>> {
    let mut definitions = rows
        .map(|row| {
            Ok(PositionedWorkerAttributeDefinition {
                id: text(&row[0]).to_owned(),
                name: text(&row[2]).to_owned(),
                kind: text(&row[3]).to_owned(),
                options: answers_from_json(&parse(&row[4])?)
                    .ok_or_else(|| not_sent("worker_attributes"))?,
                position: row[5]
                    .as_i64()
                    .ok_or_else(|| not_sent("worker_attributes"))?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    definitions.sort_by_key(|definition| definition.position);
    Ok(definitions)
}

fn tell_folds(crdt: &WorksiteCrdt, folds: &[Fold]) -> Result<()> {
    for fold in folds {
        match fold.kind.as_str() {
            "worker" => {
                // Merging into a Worker that came back settles that they stay.
                keep_apart(crdt, &fold.kept)?;
                settle_merged_both_ways(crdt, &fold.folded)?;
                crdt.record_merge_copy(&fold.folded)?;
                crdt.set_worker_field(&fold.folded, "merged_into", &fold.kept)?
            }
            "agitation" => crdt.record_fold("agitation_merges", &fold.folded, &fold.kept)?,
            "language" => crdt.record_fold("language_merges", &fold.folded, &fold.kept)?,
            "answer" => crdt.delete_answer(&fold.folded, Some(&fold.kept))?,
            kind => return Err(not_sent(kind)),
        }
    }
    Ok(())
}

/// Clears the pointer of a shown Worker who is edited or merged into. One that came back from a
/// merge would otherwise be hidden again if an edit made them read as they were merged, or join
/// them by mistake to a Worker merged into them. One of two merged into each other first keeps
/// what they show of the other's, so that what is removed from them later stays removed.
fn keep_apart(crdt: &WorksiteCrdt, id: &str) -> Result<()> {
    if merge_target(crdt, id).is_none() {
        return Ok(());
    }
    if !merged_both_ways(crdt, id, merge_target(crdt, id)).is_empty() {
        take_over(crdt, id)?;
        settle_merged_both_ways(crdt, id)?;
    }
    crdt.set_worker_field(id, "merged_into", "")
}

/// Writes into the document everything `id` is shown with that only the Workers merged into each
/// other with them hold.
fn take_over(crdt: &WorksiteCrdt, id: &str) -> Result<()> {
    let mut raw = crdt.extract_raw_state_around(&BTreeSet::from([id.to_owned()]))?;
    let read = canonicalize(&raw)?;
    for tie in read.relationships.difference(&raw.relationships) {
        if tie.0 == id || tie.1 == id {
            crdt.set_relationship(&tie.0, &tie.1, true)?;
        }
    }
    // The same Worker as if they had not been merged, so without what the others give them.
    let alone = raw.workers.iter_mut().filter(|worker| worker.id == id);
    alone.for_each(|worker| worker.merged_into = None);
    let own = canonicalize(&raw)?.workers;
    let find = |workers: Vec<CanonicalWorker>| workers.into_iter().find(|w| w.id == id);
    let (Some(shown), Some(own)) = (find(read.workers), find(own)) else {
        return Ok(());
    };
    for (field, shown, own) in [
        ("email", &shown.email, &own.email),
        ("phone", &shown.phone, &own.phone),
        ("assessment", &shown.assessment, &own.assessment),
    ] {
        if shown != own {
            crdt.set_worker_field(id, field, shown)?;
        }
    }
    for (attribute, value) in &shown.attributes {
        if own.attributes.get(attribute) != Some(value) {
            crdt.set_worker_attribute_value(id, attribute, value)?;
        }
    }
    for (part, shown, own) in [
        ("agitations", &shown.agitations, &own.agitations),
        ("languages", &shown.languages, &own.languages),
    ] {
        for entry in shown.iter().filter(|entry| !own.contains(entry)) {
            crdt.set_worker_member(id, part, entry, true)?;
        }
    }
    crdt.set_worker_notes(id, &own.notes, &shown.notes)
}

/// Before a Worker is deleted or merged on: whoever was merged into each other with them no
/// longer is, so each gets a copy as they are now, or the values the merges gave them would bring
/// them back.
fn settle_merged_both_ways(crdt: &WorksiteCrdt, id: &str) -> Result<()> {
    for other in merged_both_ways(crdt, id, merge_target(crdt, id)) {
        crdt.record_merge_copy(&other)?;
    }
    Ok(())
}

/// The other Workers in a loop of merges that leaves `id` through `next` and comes back to them.
/// None if it does not come back.
fn merged_both_ways(crdt: &WorksiteCrdt, id: &str, mut next: Option<String>) -> Vec<String> {
    let mut others = Vec::new();
    while let Some(at) = next {
        if at == id {
            return others;
        }
        if others.contains(&at) {
            break;
        }
        next = merge_target(crdt, &at);
        others.push(at);
    }
    Vec::new()
}

fn merge_target(crdt: &WorksiteCrdt, id: &str) -> Option<String> {
    let held = crdt.extract_raw_worker(id)?;
    held.merged_into.filter(|_| !held.deleted)
}

/// Answers the Workers this brought back from being deleted or merged away in the document.
fn tell(
    conn: &Connection,
    crdt: &WorksiteCrdt,
    worksite: &str,
    rows: &[&Row],
    folds: &[Fold],
    unmerged: Option<&str>,
) -> Result<BTreeSet<String>> {
    let (mut edited, mut added) = (BTreeSet::new(), BTreeSet::new());
    // The Workers whose values and lists stay as the document holds them: a deleted or merged
    // one keeps them there, and one that comes back may have had them changed by another device
    // since.
    let mut as_held = BTreeSet::new();
    // Those of them whose Relationships stay too. A merge moves them, so it sends them.
    let mut links_held = BTreeSet::new();
    for row in rows {
        if belongs_to_worker(row.table())? {
            edited.insert(row.id(0));
        }
        if row.table() == "workers" && row.new.is_none() {
            let merged = folds
                .iter()
                .any(|fold| fold.kind == "worker" && fold.folded == row.id(0));
            if !merged {
                settle_merged_both_ways(crdt, row.id(0))?;
                crdt.delete_worker(row.id(0))?;
                links_held.insert(row.id(0));
            }
            as_held.insert(row.id(0));
        } else if row.table() == "workers" && row.old.is_none() {
            added.insert(row.id(0));
        }
    }
    // A Worker the document has never held is sent whole: its changed fields alone would
    // leave a partial Worker there.
    let mut sent_whole = BTreeSet::new();
    let mut brought_back = BTreeSet::new();
    for id in edited {
        if as_held.contains(id) {
            continue;
        }
        let Some(held) = crdt.extract_raw_worker(id) else {
            sent_whole.insert(id);
            continue;
        };
        if unmerged == Some(id) {
            // The merge may have taken them out of a loop, which their copy still names.
            let mut earlier = held.merges_before().into_iter();
            let earlier =
                earlier.find(|to| !merged_both_ways(crdt, id, Some(to.clone())).is_empty());
            // The copy goes with the merge it was made for. It would match an edit that only they
            // still hold, and another device's merge would then hide it.
            crdt.drop_merge_copy(id)?;
            if let Some(to) = &earlier {
                crdt.record_merge_copy(id)?;
                crdt.set_worker_field(id, "merged_into", to)?;
            } else {
                crdt.set_worker_field(id, "merged_into", "")?;
            }
            as_held.insert(id);
            brought_back.insert(id.to_owned());
        } else if added.contains(id) {
            crdt.restore_worker(id)?;
            as_held.insert(id);
            links_held.insert(id);
            brought_back.insert(id.to_owned());
        } else if held.merged_into.is_some() {
            // Shown here, so it came back.
            keep_apart(crdt, id)?;
        }
    }
    send_whole(conn, crdt, worksite, &sent_whole)?;

    let untied = rows
        .iter()
        .filter(|row| row.table() == "worker_relationships" && row.new.is_none())
        .map(|row| (row.id(0), row.id(1)))
        .filter(|(a, b)| !links_held.contains(a) && !links_held.contains(b))
        .collect();
    for (a, b) in held_as(crdt, &untied)? {
        crdt.set_relationship(&a, &b, false)?;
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
            "worksites" => tell_worksite(crdt, row)?,
            "saved_views" => tell_saved_view(conn, crdt, worksite, row)?,
            "worker_relationships" => {
                if !links_held.contains(row.id(0)) && !links_held.contains(row.id(1)) {
                    crdt.set_relationship(row.id(0), row.id(1), present)?
                }
            }
            // Sent above, all together.
            "worker_attributes" => {}
            _ if sent_whole.contains(row.id(0)) || as_held.contains(row.id(0)) => {}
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
    for (table, column) in [
        ("agitations", "text"),
        ("languages", "name"),
        ("worker_attributes", "name"),
        ("saved_views", "name"),
    ] {
        let frees_a_name = |row: &&Row| {
            let renamed = || row.changed().any(|(changed, ..)| changed == column);
            row.table() == table && row.old.is_some() && (row.new.is_none() || renamed())
        };
        if rows.iter().any(frees_a_name) {
            tell_shown_names(conn, crdt, worksite, table, column)?;
        }
    }
    Ok(brought_back)
}

/// Two entries that devices gave the same name are stored as "Name" and "Name (2)", though the
/// document holds "Name" for both. Once either is removed or renamed, only what is stored here
/// says which name the other one goes by.
fn tell_shown_names(
    conn: &Connection,
    crdt: &WorksiteCrdt,
    worksite: &str,
    table: &str,
    column: &str,
) -> Result<()> {
    let mut stored = conn.prepare(&format!(
        "SELECT id, {column} FROM {table} WHERE worksite_id = ?1"
    ))?;
    let mut stored = stored.query([worksite])?;
    while let Some(entry) = stored.next()? {
        let (id, name): (String, String) = (entry.get(0)?, entry.get(1)?);
        crdt.set_shown_name(table, &id, column, &name)?;
    }
    Ok(())
}

/// The Relationships the document shows as one of `shown`: it keeps the one of a merged Worker
/// under that Worker, and shows it under whoever took them over.
fn held_as(crdt: &WorksiteCrdt, shown: &BTreeSet<(&str, &str)>) -> Result<Vec<(String, String)>> {
    if shown.is_empty() || crdt.worker_merges().is_empty() {
        return Ok(Vec::new());
    }
    let ends = shown.iter().flat_map(|(a, b)| [*a, *b].map(str::to_owned));
    let raw = crdt.extract_raw_state_around(&ends.collect())?;
    let merges = canonicalize(&raw)?.worker_merge_map;
    let shown_id = |id: &String| merges.get(id).unwrap_or(id).clone();
    let mut held = raw.relationships;
    held.retain(|(a, b)| {
        let (a, b) = (shown_id(a), shown_id(b));
        shown.contains(&(a.as_str(), b.as_str())) || shown.contains(&(b.as_str(), a.as_str()))
    });
    Ok(held.into_iter().collect())
}

/// Sends these Workers as they are stored. For an import, one read of the whole Worksite is far
/// quicker than one read for each of them.
fn send_whole(
    conn: &Connection,
    crdt: &WorksiteCrdt,
    worksite: &str,
    ids: &BTreeSet<&str>,
) -> Result<()> {
    let Some(first) = ids.first() else {
        return Ok(());
    };
    let scope = find_worksite(conn, worksite)?;
    let workers = if ids.len() == 1 {
        read_worker(conn, &scope, first)?.into_iter().collect()
    } else {
        read_workers(conn, &scope)?
    };
    let mut left = ids.len();
    for worker in workers.iter().filter(|w| ids.contains(w.id.as_str())) {
        crdt.upsert_worker(&worker.id, &worker_to_update(worker))?;
        left -= 1;
    }
    if left > 0 {
        return Err(not_sent("workers"));
    }
    Ok(())
}

/// Whether a table holds part of a Worker. A table this does not name is refused, so a new one
/// has to be placed here before any change to it can be saved with Sync on.
fn belongs_to_worker(table: &str) -> Result<bool> {
    match table {
        "workers" | "worker_attribute_values" | "worker_agitations" | "worker_languages" => {
            Ok(true)
        }
        "worker_relationships"
        | "worksites"
        | "worker_attributes"
        | "saved_views"
        | "agitations"
        | "languages" => Ok(false),
        _ => Err(not_sent(table)),
    }
}

/// Creating and deleting a Worksite are not edits of one, so they do not come through `save`.
fn tell_worksite(crdt: &WorksiteCrdt, row: &Row) -> Result<()> {
    if row.old.is_none() || row.new.is_none() {
        return Err(not_sent(row.table()));
    }
    for (column, _, new) in row.changed() {
        match column {
            "name" => crdt.set_worksite_name(text(new))?,
            "committee_goal" => {
                let goal = new.as_i64().ok_or_else(|| not_sent(row.table()))?;
                crdt.set_committee_goal(goal)?
            }
            _ => return Err(not_sent(row.table())),
        }
    }
    Ok(())
}

/// A new view is sent whole. Of a changed one only what differs is sent, so that another
/// device's change to the rest of it survives.
fn tell_saved_view(
    conn: &Connection,
    crdt: &WorksiteCrdt,
    worksite: &str,
    row: &Row,
) -> Result<()> {
    let id = row.id(0);
    if row.new.is_none() {
        return crdt.delete_saved_view(id);
    }
    if row.old.is_none() {
        let view = get_view(conn, worksite, id)?.ok_or_else(|| not_sent(row.table()))?;
        return crdt.upsert_saved_view(&view);
    }
    for (column, _, new) in row.changed() {
        let key = match column {
            "name" | "updated_at" => column,
            "snapshot" => "snapshot_json",
            _ => return Err(not_sent(row.table())),
        };
        crdt.set_saved_view_field(id, key, text(new))?;
    }
    Ok(())
}

fn tell_worker(crdt: &WorksiteCrdt, row: &Row) -> Result<()> {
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

pub(super) fn worksite_of(conn: &Connection, worker_id: &str) -> Result<String> {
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
