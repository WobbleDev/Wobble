//! The reviewed merge of two Workers in one Worksite.
//!
//! A merge is one edit, saved through `edits::save`. Before it writes, the whole read-set is
//! read again and compared with the digest the preview carried (both Worker rows and their
//! children, their drafts, every incident Relationship, the third-party endpoints of surviving
//! Relationships, the vocabulary the merged values reference, and the Worksite row); any
//! difference refuses the merge.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::attribute_migration::WorkerAttributeDefinition;
use crate::attribute_persistence::get_worker_attributes;
use crate::error::{Error, Result};
use crate::id::IdSource;
use crate::schema::Worksite;
use crate::select_mode::{held_ids, resolve_ids, shape_value};

/// The scalar fields a merge may have to decide, in display order.
const SCALAR_FIELDS: [&str; 4] = ["name", "email", "phone", "assessment"];
const SURVIVOR: &str = "survivor";
const ABSORBED: &str = "absorbed";

/// One Worker's stored rows exactly as SQLite holds them.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct WorkerRows {
    worksite_id: String,
    name: String,
    email: String,
    phone: String,
    assessment: String,
    notes: String,
    values: BTreeMap<String, String>,
    agitations: BTreeSet<String>,
    languages: BTreeSet<String>,
}

/// Everything a merge reads or writes. Preview digests it, and commit reads it again and
/// compares.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct AffectedState {
    worksite: Option<String>,
    workers: BTreeMap<String, Option<WorkerRows>>,
    drafts: BTreeMap<String, Option<(String, String)>>,
    edges: BTreeSet<(String, String)>,
    /// Endpoints of the edges that are not one of the merged Workers: id to its Worksite.
    third: BTreeMap<String, Option<String>>,
    attributes: Vec<(String, String, String, String)>,
    agitations: BTreeMap<String, String>,
    languages: BTreeMap<String, String>,
}

impl AffectedState {
    fn digest(&self) -> Result<String> {
        let mut hash = Sha256::new();
        hash.update(serde_json::to_string(self)?.as_bytes());
        Ok(hash
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }
}

fn column_set(conn: &Connection, sql: &str, id: &str) -> Result<BTreeSet<String>> {
    let mut statement = conn.prepare(sql)?;
    let mut set = BTreeSet::new();
    for item in statement.query_map(params![id], |row| row.get::<_, String>(0))? {
        set.insert(item?);
    }
    Ok(set)
}

fn vocabulary_rows(
    conn: &Connection,
    table: &str,
    column: &str,
    ids: &BTreeSet<String>,
) -> Result<BTreeMap<String, String>> {
    let mut rows = BTreeMap::new();
    for id in ids {
        let text: Option<String> = conn
            .query_row(
                &format!("SELECT {column} FROM {table} WHERE id = ?1"),
                params![id],
                |row| row.get(0),
            )
            .optional()?;
        rows.insert(id.clone(), text.unwrap_or_default());
    }
    Ok(rows)
}

fn read_rows(conn: &Connection, id: &str) -> Result<Option<WorkerRows>> {
    let row: Option<(String, String, String, String, String, String)> = conn
        .query_row(
            "SELECT worksite_id, name, email, phone, assessment, notes FROM workers WHERE id = ?1",
            params![id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .optional()?;
    let Some((worksite_id, name, email, phone, assessment, notes)) = row else {
        return Ok(None);
    };
    let mut values = BTreeMap::new();
    let mut statement = conn
        .prepare("SELECT attribute_id, value FROM worker_attribute_values WHERE worker_id = ?1")?;
    for pair in statement.query_map(params![id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })? {
        let (attribute_id, value) = pair?;
        values.insert(attribute_id, value);
    }
    Ok(Some(WorkerRows {
        worksite_id,
        name,
        email,
        phone,
        assessment,
        notes,
        values,
        agitations: column_set(
            conn,
            "SELECT agitation_id FROM worker_agitations WHERE worker_id = ?1",
            id,
        )?,
        languages: column_set(
            conn,
            "SELECT language_id FROM worker_languages WHERE worker_id = ?1",
            id,
        )?,
    }))
}

fn capture(conn: &Connection, worksite: &Worksite, ids: [&str; 2]) -> Result<AffectedState> {
    let worksite_row: Option<String> = conn
        .query_row(
            "SELECT id FROM worksites WHERE id = ?1",
            params![worksite.id],
            |row| row.get(0),
        )
        .optional()?;

    let mut workers = BTreeMap::new();
    let mut drafts = BTreeMap::new();
    let mut agitation_ids = BTreeSet::new();
    let mut language_ids = BTreeSet::new();
    for id in ids {
        let rows = read_rows(conn, id)?;
        if let Some(rows) = &rows {
            agitation_ids.extend(rows.agitations.iter().cloned());
            language_ids.extend(rows.languages.iter().cloned());
        }
        workers.insert(id.to_owned(), rows);
        let draft: Option<(String, String)> = conn
            .query_row(
                "SELECT payload, updated_at FROM worker_drafts WHERE worker_id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        drafts.insert(id.to_owned(), draft);
    }

    let mut edges = BTreeSet::new();
    let mut statement = conn.prepare(
        "SELECT worker_a_id, worker_b_id FROM worker_relationships \
         WHERE worker_a_id IN (?1, ?2) OR worker_b_id IN (?1, ?2)",
    )?;
    for pair in statement.query_map(params![ids[0], ids[1]], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })? {
        edges.insert(pair?);
    }

    let mut third = BTreeMap::new();
    for (a, b) in &edges {
        for endpoint in [a, b] {
            if ids.contains(&endpoint.as_str()) {
                continue;
            }
            let found: Option<String> = conn
                .query_row(
                    "SELECT worksite_id FROM workers WHERE id = ?1",
                    params![endpoint],
                    |row| row.get(0),
                )
                .optional()?;
            third.insert(endpoint.clone(), found);
        }
    }

    let mut attributes = Vec::new();
    for attribute in get_worker_attributes(conn, &Some(worksite.clone()))? {
        attributes.push((
            attribute.id,
            attribute.name,
            attribute.kind,
            serde_json::to_string(&attribute.options)?,
        ));
    }
    attributes.sort();

    Ok(AffectedState {
        worksite: worksite_row,
        workers,
        drafts,
        edges,
        third,
        attributes,
        agitations: vocabulary_rows(conn, "agitations", "text", &agitation_ids)?,
        languages: vocabulary_rows(conn, "languages", "name", &language_ids)?,
    })
}

/// A scalar both Workers hold with different content.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct ScalarConflict {
    pub field: String,
    pub survivor: String,
    pub absorbed: String,
}

/// An Attribute whose two values cannot be held together.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct AttributeConflict {
    pub attribute_id: String,
    #[cfg_attr(feature = "ts", ts(type = "string | Array<string>"))]
    pub survivor: Value,
    #[cfg_attr(feature = "ts", ts(type = "string | Array<string>"))]
    pub absorbed: Value,
}

/// What the preview shows: the conflicts that need a decision and what will be unioned.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct MergePreview {
    /// Opaque digest of the read-set; commit refuses when it no longer matches.
    pub read_set: String,
    /// Workers holding a draft, which blocks the merge.
    pub blocked_drafts: Vec<String>,
    pub scalar_conflicts: Vec<ScalarConflict>,
    pub attribute_conflicts: Vec<AttributeConflict>,
    pub agitation_ids: Vec<String>,
    pub language_ids: Vec<String>,
    pub relationship_ids: Vec<String>,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub note_count: usize,
    /// Absorbed Notes whose id the survivor already uses; they are re-identified.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub note_collisions: usize,
}

/// Which Worker's value a merge keeps for one conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum MergeChoice {
    Survivor,
    Absorbed,
}

/// The decision for each conflict: true keeps the surviving Worker's value, false the
/// absorbed Worker's.
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct MergeDecisions {
    #[cfg_attr(feature = "ts", ts(type = "Record<string, 'survivor' | 'absorbed'>"))]
    pub scalars: BTreeMap<String, bool>,
    #[cfg_attr(feature = "ts", ts(type = "Record<string, 'survivor' | 'absorbed'>"))]
    pub attributes: BTreeMap<String, bool>,
}

impl MergeDecisions {
    /// Parses `{scalars: {field: "survivor"|"absorbed"}, attributes: {id: ...}}`.
    pub fn parse(value: &Value) -> Option<Self> {
        fn side(value: &Value) -> Option<BTreeMap<String, bool>> {
            let mut map = BTreeMap::new();
            for (key, choice) in value.as_object()? {
                map.insert(
                    key.clone(),
                    match choice.as_str()? {
                        SURVIVOR => true,
                        ABSORBED => false,
                        _ => return None,
                    },
                );
            }
            Some(map)
        }
        let object = value.as_object()?;
        Some(Self {
            scalars: side(object.get("scalars")?)?,
            attributes: side(object.get("attributes")?)?,
        })
    }
}

/// How a merge or its preview ended.
#[derive(Debug, Clone, PartialEq)]
pub enum MergeOutcome<T> {
    Done(T),
    /// Not the same Worksite, not two different Workers, or a Worker that is not there.
    NotFound,
    /// A Worker holds an unresolved draft.
    DraftsUnresolved(Vec<String>),
    /// The read-set changed since the preview.
    Stale,
    /// A conflict has no decision, or a decision names no conflict.
    DecisionsRequired,
}

/// The committed merge's reply.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct MergeCommitted {
    pub survivor_id: String,
    pub absorbed_id: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub remapped_notes: usize,
}

struct Plan {
    survivor: WorkerRows,
    neighbours: BTreeSet<String>,
    scalar_conflicts: Vec<ScalarConflict>,
    attribute_conflicts: Vec<AttributeConflict>,
    note_count: usize,
    note_collisions: usize,
}

fn scalar<'a>(rows: &'a WorkerRows, field: &str) -> &'a str {
    match field {
        "name" => &rows.name,
        "email" => &rows.email,
        "phone" => &rows.phone,
        _ => &rows.assessment,
    }
}

fn blank(field: &str, value: &str) -> bool {
    let value = value.trim();
    value.is_empty() || (field == "assessment" && value == "Unassessed")
}

fn same_scalar(field: &str, a: &str, b: &str) -> bool {
    if field == "email" {
        a.trim().eq_ignore_ascii_case(b.trim())
    } else {
        a.trim() == b.trim()
    }
}

fn parse_value(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or(Value::Null)
}

fn parse_notes(raw: &str) -> Vec<Value> {
    parse_value(raw).as_array().cloned().unwrap_or_default()
}

/// Works out the merged survivor from the read state. Without `decisions` only the
/// conflicts are collected; with them, every conflict must be decided and no decision may
/// name anything else, or the plan is `None`.
fn plan(
    state: &AffectedState,
    ids: [&str; 2],
    attributes: &[WorkerAttributeDefinition],
    decisions: Option<&MergeDecisions>,
    mint: Option<&dyn IdSource>,
) -> Result<Option<Plan>> {
    let (Some(Some(survivor)), Some(Some(absorbed))) =
        (state.workers.get(ids[0]), state.workers.get(ids[1]))
    else {
        return Err(Error::Message("Merge Workers are missing.".to_owned()));
    };
    let mut merged = survivor.clone();
    let mut scalar_conflicts = Vec::new();
    let mut attribute_conflicts = Vec::new();
    let mut undecided = false;

    for field in SCALAR_FIELDS {
        let (mine, theirs) = (scalar(survivor, field), scalar(absorbed, field));
        let value = if blank(field, mine) {
            theirs.to_owned()
        } else if blank(field, theirs) || same_scalar(field, mine, theirs) {
            mine.to_owned()
        } else {
            scalar_conflicts.push(ScalarConflict {
                field: field.to_owned(),
                survivor: mine.to_owned(),
                absorbed: theirs.to_owned(),
            });
            match decisions.and_then(|d| d.scalars.get(field)) {
                Some(false) => theirs.to_owned(),
                Some(true) => mine.to_owned(),
                None => {
                    undecided = true;
                    mine.to_owned()
                }
            }
        };
        match field {
            "name" => merged.name = value,
            "email" => merged.email = value,
            "phone" => merged.phone = value,
            _ => merged.assessment = value,
        }
    }

    for attribute in attributes {
        let value_of = |rows: &WorkerRows| {
            rows.values
                .get(&attribute.id)
                .map_or(Value::Null, |raw| parse_value(raw))
        };
        let (mine, theirs) = (value_of(survivor), value_of(absorbed));
        let (mine_ids, their_ids) = (held_ids(&mine), held_ids(&theirs));
        let mut union = mine_ids.clone();
        for id in &their_ids {
            if !union.contains(id) {
                union.push(id.clone());
            }
        }
        let chosen = if their_ids.iter().all(|id| mine_ids.contains(id)) {
            None
        } else if mine_ids.is_empty() {
            Some(theirs.clone())
        } else if resolve_ids(&attribute.kind, &attribute.options, &union)
            .1
            .is_empty()
        {
            Some(shape_value(&attribute.kind, &attribute.options, &union))
        } else {
            attribute_conflicts.push(AttributeConflict {
                attribute_id: attribute.id.clone(),
                survivor: mine.clone(),
                absorbed: theirs.clone(),
            });
            match decisions.and_then(|d| d.attributes.get(&attribute.id)) {
                Some(false) => Some(theirs.clone()),
                Some(true) => None,
                None => {
                    undecided = true;
                    None
                }
            }
        };
        if let Some(value) = chosen {
            merged
                .values
                .insert(attribute.id.clone(), serde_json::to_string(&value)?);
        }
    }
    if let Some(decisions) = decisions {
        let scalars_known = decisions
            .scalars
            .keys()
            .all(|field| scalar_conflicts.iter().any(|c| &c.field == field));
        let attributes_known = decisions
            .attributes
            .keys()
            .all(|id| attribute_conflicts.iter().any(|c| &c.attribute_id == id));
        if undecided || !scalars_known || !attributes_known {
            return Ok(None);
        }
    }

    merged
        .agitations
        .extend(absorbed.agitations.iter().cloned());
    merged.languages.extend(absorbed.languages.iter().cloned());

    let mut notes = parse_notes(&survivor.notes);
    let mut used: BTreeSet<String> = notes
        .iter()
        .filter_map(|note| note.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let mut note_collisions = 0;
    for mut note in parse_notes(&absorbed.notes) {
        // A duplicate that came back still holds what the first merge copied.
        if notes.contains(&note) {
            continue;
        }
        let id = note
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if used.contains(&id) {
            note_collisions += 1;
            if let (Some(source), Some(object)) = (mint, note.as_object_mut()) {
                let fresh = source.next_id();
                object.insert("id".to_owned(), Value::String(fresh.clone()));
                used.insert(fresh);
            }
        } else {
            used.insert(id);
        }
        notes.push(note);
    }
    // In the order Sync writes Notes. Another order would be rewritten by a change that arrives,
    // and Undo would take that for an edit.
    let order = |note: &Value, key: &str| note.get(key).and_then(Value::as_str).map(str::to_owned);
    notes.sort_by_cached_key(|note| (order(note, "timestamp"), order(note, "id")));
    let note_count = notes.len();
    merged.notes = serde_json::to_string(&notes)?;

    let neighbours = state
        .edges
        .iter()
        .flat_map(|(a, b)| [a, b])
        .filter(|id| !ids.contains(&id.as_str()))
        .cloned()
        .collect();

    Ok(Some(Plan {
        survivor: merged,
        neighbours,
        scalar_conflicts,
        attribute_conflicts,
        note_count,
        note_collisions,
    }))
}

fn is_mergeable_pair(state: &AffectedState, worksite: &Worksite, ids: [&str; 2]) -> bool {
    ids[0] != ids[1]
        && state.worksite.as_deref() == Some(worksite.id.as_str())
        && ids.iter().all(|id| {
            state
                .workers
                .get(*id)
                .and_then(Option::as_ref)
                .is_some_and(|rows| rows.worksite_id == worksite.id)
        })
}

fn unresolved_drafts(state: &AffectedState) -> Vec<String> {
    state
        .drafts
        .iter()
        .filter(|(_, draft)| draft.is_some())
        .map(|(id, _)| id.clone())
        .collect()
}

/// Reads the two Workers and answers what a merge would decide and union. Writes nothing.
pub fn preview_merge(
    conn: &Connection,
    worksite: &Worksite,
    survivor_id: &str,
    absorbed_id: &str,
) -> Result<MergeOutcome<MergePreview>> {
    let ids = [survivor_id, absorbed_id];
    let state = capture(conn, worksite, ids)?;
    if !is_mergeable_pair(&state, worksite, ids) {
        return Ok(MergeOutcome::NotFound);
    }
    let attributes = get_worker_attributes(conn, &Some(worksite.clone()))?;
    let Some(plan) = plan(&state, ids, &attributes, None, None)? else {
        return Err(Error::Message("Merge plan unavailable.".to_owned()));
    };
    Ok(MergeOutcome::Done(MergePreview {
        read_set: state.digest()?,
        blocked_drafts: unresolved_drafts(&state),
        scalar_conflicts: plan.scalar_conflicts,
        attribute_conflicts: plan.attribute_conflicts,
        agitation_ids: plan.survivor.agitations.iter().cloned().collect(),
        language_ids: plan.survivor.languages.iter().cloned().collect(),
        relationship_ids: plan.neighbours.iter().cloned().collect(),
        note_count: plan.note_count,
        note_collisions: plan.note_collisions,
    }))
}

fn write_children(tx: &Connection, worker_id: &str, rows: &WorkerRows) -> Result<()> {
    for table in [
        "worker_attribute_values",
        "worker_agitations",
        "worker_languages",
    ] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE worker_id = ?1"),
            params![worker_id],
        )?;
    }
    for (attribute_id, value) in &rows.values {
        tx.execute(
            "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) \
             VALUES (?1, ?2, ?3)",
            params![worker_id, attribute_id, value],
        )?;
    }
    for agitation_id in &rows.agitations {
        tx.execute(
            "INSERT INTO worker_agitations (worker_id, agitation_id) VALUES (?1, ?2)",
            params![worker_id, agitation_id],
        )?;
    }
    for language_id in &rows.languages {
        tx.execute(
            "INSERT INTO worker_languages (worker_id, language_id) VALUES (?1, ?2)",
            params![worker_id, language_id],
        )?;
    }
    Ok(())
}

fn delete_incident_edges(tx: &Connection, ids: [&str; 2]) -> Result<()> {
    tx.execute(
        "DELETE FROM worker_relationships \
         WHERE worker_a_id IN (?1, ?2) OR worker_b_id IN (?1, ?2)",
        params![ids[0], ids[1]],
    )?;
    Ok(())
}

fn update_survivor(tx: &Connection, id: &str, rows: &WorkerRows) -> Result<()> {
    tx.execute(
        "UPDATE workers SET name = ?1, email = ?2, phone = ?3, assessment = ?4, notes = ?5 \
         WHERE id = ?6",
        params![
            rows.name,
            rows.email,
            rows.phone,
            rows.assessment,
            rows.notes,
            id
        ],
    )?;
    Ok(())
}

/// Writes the merge. The caller is `edits::save`, which holds the transaction.
pub(crate) fn commit_merge(
    conn: &Connection,
    worksite: &Worksite,
    survivor_id: &str,
    absorbed_id: &str,
    read_set: &str,
    decisions: &MergeDecisions,
    id_source: &impl IdSource,
) -> Result<MergeOutcome<MergeCommitted>> {
    let ids = [survivor_id, absorbed_id];
    let state = capture(conn, worksite, ids)?;
    if !is_mergeable_pair(&state, worksite, ids) {
        return Ok(MergeOutcome::NotFound);
    }
    let unresolved = unresolved_drafts(&state);
    if !unresolved.is_empty() {
        return Ok(MergeOutcome::DraftsUnresolved(unresolved));
    }
    if state.digest()? != read_set {
        return Ok(MergeOutcome::Stale);
    }
    let attributes = get_worker_attributes(conn, &Some(worksite.clone()))?;
    let Some(plan) = plan(&state, ids, &attributes, Some(decisions), Some(id_source))? else {
        return Ok(MergeOutcome::DecisionsRequired);
    };

    update_survivor(conn, survivor_id, &plan.survivor)?;
    write_children(conn, survivor_id, &plan.survivor)?;
    delete_incident_edges(conn, ids)?;
    conn.execute("DELETE FROM workers WHERE id = ?1", params![absorbed_id])?;
    for neighbour in &plan.neighbours {
        let (a, b) = if survivor_id < neighbour.as_str() {
            (survivor_id, neighbour.as_str())
        } else {
            (neighbour.as_str(), survivor_id)
        };
        conn.execute(
            "INSERT INTO worker_relationships (worker_a_id, worker_b_id) VALUES (?1, ?2)",
            params![a, b],
        )?;
    }
    // The rows alone would read as a delete of the absorbed Worker.
    crate::edits::fold(conn, "worker", absorbed_id, survivor_id)?;

    Ok(MergeOutcome::Done(MergeCommitted {
        survivor_id: survivor_id.to_owned(),
        absorbed_id: absorbed_id.to_owned(),
        remapped_notes: plan.note_collisions,
    }))
}

#[cfg(test)]
#[path = "worker_merge_tests.rs"]
mod tests;
