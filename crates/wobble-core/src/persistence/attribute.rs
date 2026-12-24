//! Worker attribute values: read, replace, and save them, including applying a migration plan.

use std::collections::HashMap;

use rusqlite::types::ValueRef;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use crate::attribute_migration::{
    answers_from_json, answers_to_json, compute_attribute_migration_plan_in, empty_attribute_value,
    AttributeMigrationPlan, PositionedWorkerAttributeDefinition, WorkerAttributeDefinition,
};
use crate::configuration_resolution::attribute_moves::{
    detect_attribute_moves, move_strips_a_saved_value, strip_moved_worker_drafts,
};
use crate::error::{Error, Result};
use crate::id::IdSource;
use crate::schema::Worksite;
use crate::serialization::{is_worker_attribute_configuration, is_worker_attribute_definition};
use crate::utils::{has_unique_values, parse_stored_json};

/// `findWorksiteAttributes`: one Worksite's attributes in stored column order.
const FIND_WORKSITE_ATTRIBUTES: &str = "SELECT id, name, kind, options, position \
     FROM worker_attributes WHERE worksite_id = ?1 ORDER BY position, rowid";

/// The one error for a stored position that is not a non-negative integer, or that
/// is not unique across the Worksite's attributes.
fn invalid_positions() -> Error {
    Error::Message("Invalid column positions stored for worker attributes.".to_owned())
}

/// `defaultAttributeValues`: every attribute's empty value, keyed by attribute id.
pub fn default_attribute_values(attributes: &[WorkerAttributeDefinition]) -> Value {
    let mut values = serde_json::Map::new();
    for attribute in attributes {
        values.insert(attribute.id.clone(), empty_attribute_value(&attribute.kind));
    }

    Value::Object(values)
}

/// `insertWorkerAttributeValues`: one row per attribute, `null` when the update carries
/// no value for it.
pub fn insert_worker_attribute_values(
    conn: &Connection,
    worker_id: &str,
    values: &Value,
    attributes: &[WorkerAttributeDefinition],
) -> Result<()> {
    let mut insert = conn.prepare_cached(
        "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) VALUES (?1, ?2, ?3)",
    )?;
    for attribute in attributes {
        // The values are answer ids already: the request decode has checked each one.
        let value = values.get(&attribute.id).cloned().unwrap_or(Value::Null);
        insert.execute(params![
            worker_id,
            attribute.id,
            serde_json::to_string(&value)?,
        ])?;
    }

    Ok(())
}

/// A `worker_attributes` row before its `options` column is parsed and validated.
struct StoredAttribute {
    id: String,
    name: String,
    kind: String,
    options: String,
    position: i64,
}

/// `getStoredWorkerAttributes`: reads and validates the Worksite's stored attribute
/// rows, positions included. No Worksite reads nothing.
pub(crate) fn get_stored_worker_attributes(
    conn: &Connection,
    worksite: &Option<Worksite>,
) -> Result<Vec<PositionedWorkerAttributeDefinition>> {
    let Some(worksite) = worksite else {
        return Ok(Vec::new());
    };

    let mut statement = conn.prepare(FIND_WORKSITE_ATTRIBUTES)?;
    let mut rows = statement.query([&worksite.id])?;

    let mut stored: Vec<StoredAttribute> = Vec::new();
    let mut positions: Vec<i64> = Vec::new();
    while let Some(row) = rows.next()? {
        let position = match row.get_ref(4)? {
            // `Number.isInteger(row.position)`: a text or real position is invalid
            // rather than coerced, so only a SQLite integer is accepted.
            ValueRef::Integer(position) => position,
            _ => return Err(invalid_positions()),
        };
        positions.push(position);
        stored.push(StoredAttribute {
            id: row.get(0)?,
            name: row.get(1)?,
            kind: row.get(2)?,
            options: row.get(3)?,
            position,
        });
    }

    if positions.iter().any(|position| *position < 0) || !has_unique_values(&positions) {
        return Err(invalid_positions());
    }

    stored
        .into_iter()
        .map(|row| {
            let answers = answers_from_json(&parse_stored_json(
                &row.options,
                &format!("Invalid options JSON for worker attribute {}.", row.id),
            )?)
            .ok_or_else(|| {
                Error::Message(format!(
                    "Invalid options JSON for worker attribute {}.",
                    row.id
                ))
            })?;
            let definition = json!({
                "id": &row.id,
                "name": &row.name,
                "kind": &row.kind,
                "options": answers_to_json(&answers),
            });

            if !is_worker_attribute_definition(&definition) {
                return Err(Error::Message(format!(
                    "Invalid worker attribute stored for {}.",
                    row.id
                )));
            }

            Ok(PositionedWorkerAttributeDefinition {
                id: row.id,
                name: row.name,
                kind: row.kind,
                options: answers,
                position: row.position,
            })
        })
        .collect()
}

/// `getWorkerAttributes`: the stored definitions with their positions dropped, guarded
/// as one configuration. A configuration the guards reject is a corrupt database.
pub fn get_worker_attributes(
    conn: &Connection,
    worksite: &Option<Worksite>,
) -> Result<Vec<WorkerAttributeDefinition>> {
    let stored = get_stored_worker_attributes(conn, worksite)?;
    let attributes: Vec<WorkerAttributeDefinition> = stored
        .into_iter()
        .map(|definition| WorkerAttributeDefinition {
            id: definition.id,
            name: definition.name,
            kind: definition.kind,
            options: definition.options,
        })
        .collect();

    if !is_worker_attribute_configuration(&serde_json::to_value(&attributes)?) {
        return Err(Error::Message(
            "Invalid worker attribute configuration stored in the database.".to_owned(),
        ));
    }

    Ok(attributes)
}

/// `replaceWorkerAttributes`'s foreign-id check: a definition already owned by another
/// Worksite is not this Worksite's to save, and the read-only preview refuses it the same
/// way rather than reconciling a foreign id as if it were new.
pub(crate) fn reject_foreign_attribute_ids(
    conn: &Connection,
    worksite: &Worksite,
    definitions: &[WorkerAttributeDefinition],
) -> Result<()> {
    let mut find_owner = conn.prepare("SELECT worksite_id FROM worker_attributes WHERE id = ?1")?;
    for definition in definitions {
        let owner: Option<String> = find_owner
            .query_row([&definition.id], |row| row.get(0))
            .optional()?;
        if let Some(owner) = owner {
            if owner != worksite.id {
                return Err(Error::Message(format!(
                    "Worker attribute \"{}\" belongs to another Worksite.",
                    definition.id
                )));
            }
        }
    }

    Ok(())
}

/// What a Configuration Save or preview has proved it can resolve explicitly. The legacy
/// array Save carries no resolutions, so it passes [`AllowedEdits::NONE`] and keeps every
/// refusal; the preview and the resolution-aware Save pass the intents their envelope
/// proves. Tickets 12, 13 and 15 reuse the same shape rather than growing private guards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AllowedEdits {
    /// Remove or fold a leaf answer a saved Worker value holds (tickets 09 and 10).
    pub leaf_answers: bool,
    /// Remove an answer that still has children (ticket 12).
    #[allow(dead_code)]
    pub branch_removal: bool,
    /// Fold an answer that still has children (ticket 13).
    #[allow(dead_code)]
    pub parent_fold: bool,
    /// Remove a whole Attribute with its answers (ticket 14).
    pub definition_removal: bool,
    /// Resolve a lossy Worker cardinality change (ticket 15).
    pub cardinality: bool,
    /// Move a branch or promote an answer out of its Attribute when a saved Worker value
    /// loses an answer; the resolution names each such move.
    pub attribute_moves: bool,
    /// Trim the answers a changed select mode no longer allows (ADR 0043); the resolution
    /// names each Attribute that does.
    pub mode_changes: bool,
}

impl AllowedEdits {
    /// The legacy array Save: no explicit-resolution envelope, so no edit is proved.
    pub(crate) const NONE: Self = Self {
        leaf_answers: false,
        branch_removal: false,
        parent_fold: false,
        definition_removal: false,
        cardinality: false,
        attribute_moves: false,
        mode_changes: false,
    };

    /// The preview and the resolution-aware Save: every answer removal, branch removal,
    /// parent fold, whole Attribute removal, lossy Worker cardinality change and lossy
    /// cross-Attribute move has a resolution path.
    pub(crate) const RESOLVED: Self = Self {
        leaf_answers: true,
        branch_removal: true,
        parent_fold: true,
        definition_removal: true,
        cardinality: true,
        attribute_moves: true,
        mode_changes: true,
    };
}

/// Removing an answer or definition that a saved Worker value or draft holds cannot
/// reinterpret that saved context. Both preview and save call this guard before planning
/// any writes. `allowed` admits only the edits the caller's envelope can resolve
/// explicitly: leaf answer removal and merge (tickets 09/10), whole Attribute removal
/// (ticket 14), parent removal, parent merge and cardinality. Everything else keeps its
/// refusal.
pub(crate) fn validate_attribute_changes(
    conn: &Connection,
    worksite: &Worksite,
    existing: &[PositionedWorkerAttributeDefinition],
    definitions: &[WorkerAttributeDefinition],
    values: &StoredAttributeValues,
    allowed: AllowedEdits,
) -> Result<()> {
    // A cross-Attribute move carries its whole subtree out of the Attribute together, so
    // its branch root is not an orphaned branch even though its children leave too.
    let moves = detect_attribute_moves(existing, definitions);
    let moved: std::collections::HashSet<&str> = moves
        .iter()
        .flat_map(|detected| detected.subtree_answer_ids.iter().map(String::as_str))
        .collect();

    // An answer that still has children is a branch, not a leaf. Removing it needs the
    // explicit child handling of the parent-removal workflow, so no Save may prune it here.
    for previous in existing {
        let Some(next) = definitions
            .iter()
            .find(|definition| definition.id == previous.id)
        else {
            continue;
        };
        let proposed: std::collections::HashSet<&str> = next
            .options
            .iter()
            .map(|answer| answer.id.as_str())
            .collect();
        for answer in &previous.options {
            if proposed.contains(answer.id.as_str()) || moved.contains(answer.id.as_str()) {
                continue;
            }
            if !allowed.branch_removal
                && previous
                    .options
                    .iter()
                    .any(|candidate| candidate.parent_id.as_deref() == Some(answer.id.as_str()))
            {
                return Err(Error::coded(
                    "configuration_answer_has_children",
                    format!(
                        "An answer with children cannot be removed alone: '{}' still has children.",
                        answer.id
                    ),
                ));
            }
        }
    }

    // A move that would strip a saved Worker value needs its explicit acknowledgement, which
    // only the resolution envelope can carry. A lossless move stays allowed.
    if !allowed.attribute_moves {
        if let Some(detected) = moves
            .iter()
            .find(|detected| move_strips_a_saved_value(detected, values))
        {
            return Err(Error::coded(
                "configuration_resolution_required",
                format!(
                    "Answer \"{}\" moves out of Worker Attribute \"{}\" and would remove a saved Worker value. Resolve it through the Configuration preview.",
                    detected.answer_id, detected.source_attribute_id
                ),
            ));
        }
    }

    // A lossy Worker Multi-Select to Single-Select change needs an explicit retained answer
    // for every surface that holds several answers. The preview and resolution-aware Save
    // prove that in their envelope; the legacy array Save cannot, so it refuses instead of
    // keeping the first surviving answer silently. Single-Select to Multi-Select is
    // lossless and stays allowed.
    if !allowed.cardinality {
        for definition in definitions {
            let Some(previous) = existing.iter().find(|stored| stored.id == definition.id) else {
                continue;
            };
            if previous.kind == "category" || definition.kind != "category" {
                continue;
            }
            let lossy_value = values.values().any(|attributes| {
                attributes
                    .get(&definition.id)
                    .is_some_and(|value| recorded_answer_count(value) > 1)
            });
            if lossy_value || worker_draft_holds_several(conn, worksite, &definition.id)? {
                return Err(Error::coded(
                    "configuration_resolution_required",
                    format!("Worker Attribute cardinality cannot change while a Worker or draft records several answers: \"{}\". Resolve each answer through the Configuration preview.", definition.id),
                ));
            }
        }
    }

    // A select-mode change that trims held answers needs its explicit acknowledgement, which
    // only the resolution envelope can carry (ADR 0043).
    if !allowed.mode_changes {
        let impacts = crate::configuration_resolution::compute_mode_impacts(
            conn,
            worksite,
            existing,
            definitions,
        )?;
        if let Some(impact) = impacts.first() {
            return Err(Error::coded(
                "configuration_resolution_required",
                format!(
                    "A select-mode change in Worker Attribute \"{}\" would remove held values. Resolve it through the Configuration preview.",
                    impact.attribute_id
                ),
            ));
        }
    }

    Ok(())
}

/// The answers one stored surface records, counted without validating the shape: a value
/// the planner rejects is its own error later. Duplicates collapse, as the planner's
/// conversion does.
fn recorded_answer_count(value: &Value) -> usize {
    match value {
        Value::String(text) => usize::from(!text.is_empty()),
        Value::Array(items) => {
            let mut seen = std::collections::HashSet::new();
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|answer_id| !answer_id.is_empty())
                .filter(|answer_id| seen.insert(*answer_id))
                .count()
        }
        _ => 0,
    }
}

/// Whether a Worker draft's unfinished value for one Attribute holds several answers.
fn worker_draft_holds_several(
    conn: &Connection,
    worksite: &Worksite,
    attribute_id: &str,
) -> Result<bool> {
    let mut statement = conn.prepare("SELECT payload FROM worker_drafts WHERE worksite_id = ?1")?;
    let payloads = statement
        .query_map([&worksite.id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for payload in payloads {
        let draft: Value = serde_json::from_str(&payload)?;
        if draft
            .get("update")
            .and_then(|update| update.get("attributes"))
            .and_then(|attributes| attributes.get(attribute_id))
            .is_some_and(|value| recorded_answer_count(value) > 1)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// One Worksite's stored answer values, keyed by Worker and then by Attribute.
pub(crate) type StoredAttributeValues = HashMap<String, HashMap<String, Value>>;

/// The Workers and stored answer values the migration planner reconciles, in the order
/// the save and the preview both read them.
pub(crate) fn read_attribute_migration_inputs(
    conn: &Connection,
    worksite: &Worksite,
) -> Result<(Vec<String>, StoredAttributeValues)> {
    let worker_ids = {
        let mut statement =
            conn.prepare("SELECT id FROM workers WHERE worksite_id = ?1 ORDER BY rowid")?;
        let ids = statement
            .query_map([&worksite.id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        ids
    };
    let existing_values = {
        let mut statement = conn.prepare(
            "SELECT attribute_values.worker_id, attribute_values.attribute_id, attribute_values.value \
             FROM worker_attribute_values AS attribute_values \
             JOIN workers ON workers.id = attribute_values.worker_id \
             JOIN worker_attributes ON worker_attributes.id = attribute_values.attribute_id \
             WHERE workers.worksite_id = ?1 \
               AND worker_attributes.worksite_id = workers.worksite_id",
        )?;
        let mut rows = statement.query([&worksite.id])?;
        let mut values = StoredAttributeValues::new();
        while let Some(row) = rows.next()? {
            let worker_id: String = row.get(0)?;
            let attribute_id: String = row.get(1)?;
            let raw: String = row.get(2)?;
            let stored = parse_stored_json(
                &raw,
                &format!(
                    "Invalid attribute value JSON for worker {worker_id}, attribute {attribute_id}."
                ),
            )?;
            values
                .entry(worker_id)
                .or_default()
                .insert(attribute_id, stored);
        }
        values
    };

    Ok((worker_ids, existing_values))
}

/// `replaceWorkerAttributes`: rejects a foreign id, then reconciles the Worksite's
/// attributes and their values with `definitions`, and returns the stored configuration the
/// replace left behind. The caller holds the transaction: the route runs this in
/// `edits::save`.
pub fn replace_worker_attributes(
    conn: &Connection,
    worksite: &Worksite,
    definitions: &[WorkerAttributeDefinition],
    id_source: &impl IdSource,
) -> Result<Vec<WorkerAttributeDefinition>> {
    replace_worker_attributes_in("en", conn, worksite, definitions, id_source)
}

/// `replace_worker_attributes` generating Short forms under the lists of `locale`.
pub fn replace_worker_attributes_in(
    locale: &str,
    conn: &Connection,
    worksite: &Worksite,
    definitions: &[WorkerAttributeDefinition],
    id_source: &impl IdSource,
) -> Result<Vec<WorkerAttributeDefinition>> {
    reject_foreign_attribute_ids(conn, worksite, definitions)?;

    let existing = get_stored_worker_attributes(conn, &Some(worksite.clone()))?;
    let (worker_ids, existing_values) = read_attribute_migration_inputs(conn, worksite)?;

    validate_attribute_changes(
        conn,
        worksite,
        &existing,
        definitions,
        &existing_values,
        AllowedEdits::NONE,
    )?;
    // A bundled lists revision newer than the Worksite's stored one regenerates
    // every still-generated Short form once (ADR 0046, ticket 05); the revision is
    // recorded once the plan below is applied.
    let lists_current = crate::abbreviation_revision::lists_current(conn, &worksite.id)?;
    let plan = compute_attribute_migration_plan_in(
        locale,
        &existing,
        &worker_ids,
        &existing_values,
        definitions,
        lists_current,
    )?;
    apply_attribute_migration_plan(conn, worksite, &plan, id_source)?;
    name_merged_answers(conn, definitions)?;
    strip_moved_worker_drafts(
        conn,
        worksite,
        &detect_attribute_moves(&existing, definitions),
    )?;
    crate::configuration_resolution::rewrite_worker_drafts_for_kind_changes(
        conn,
        worksite,
        &existing,
        definitions,
    )?;
    crate::configuration_resolution::rewrite_worker_drafts_for_modes(
        conn,
        worksite,
        &existing,
        definitions,
    )?;
    // Only the save that observes a stale revision records the new one, so a steady-state
    // save writes nothing it does not have to (a no-op UPDATE would still count as a write).
    if !lists_current {
        crate::abbreviation_revision::mark_lists_current(conn, &worksite.id)?;
    }

    get_worker_attributes(conn, &Some(worksite.clone()))
}

/// Tells the edit being saved which answers it merges into another. The stored rows alone
/// cannot tell a merge from a removal, and Sync needs the difference.
pub(crate) fn name_merged_answers(
    conn: &Connection,
    definitions: &[WorkerAttributeDefinition],
) -> Result<()> {
    for answer in definitions
        .iter()
        .flat_map(|definition| &definition.options)
    {
        if let Some(kept) = &answer.merged_into {
            crate::edits::fold(conn, "answer", &answer.id, kept)?;
        }
    }
    Ok(())
}

/// `saveWorkerAttributeValues`: the worker's rows go, then the whole object is written
/// back. The `IN (SELECT …)` halves are the same-Worksite guards; the callers already
/// hold a transaction.
pub fn save_worker_attribute_values(
    conn: &Connection,
    worksite: &Worksite,
    worker_id: &str,
    values: &Value,
    attributes: &[WorkerAttributeDefinition],
) -> Result<()> {
    conn.execute(
        "DELETE FROM worker_attribute_values \
         WHERE worker_id = ?1 \
           AND worker_id IN (SELECT id FROM workers WHERE worksite_id = ?2) \
           AND attribute_id IN (
             SELECT id FROM worker_attributes WHERE worksite_id = ?2
           )",
        params![worker_id, worksite.id],
    )?;

    insert_worker_attribute_values(conn, worker_id, values, attributes)
}

/// `saveWorkerAttributeValue`: one value, written only when the worker and the attribute
/// both belong to this Worksite. The TS wraps this one in its own transaction.
pub fn save_worker_attribute_value(
    conn: &Connection,
    worksite: &Worksite,
    worker_id: &str,
    attribute_id: &str,
    value: &Value,
) -> Result<()> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred)?;
    tx.execute(
        "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) \
         SELECT ?1, ?2, ?3 \
         WHERE EXISTS (SELECT 1 FROM workers WHERE id = ?4 AND worksite_id = ?5) \
           AND EXISTS (SELECT 1 FROM worker_attributes WHERE id = ?6 AND worksite_id = ?7) \
         ON CONFLICT(worker_id, attribute_id) DO UPDATE SET value = excluded.value",
        params![
            worker_id,
            attribute_id,
            serde_json::to_string(value)?,
            worker_id,
            worksite.id,
            attribute_id,
            worksite.id,
        ],
    )?;

    tx.commit()?;

    Ok(())
}

/// `applyAttributeMigrationPlan`: deletes, blanks the renamed survivors, upserts the
/// definitions, then upserts the values — in that order, in the caller's transaction.
pub(crate) fn apply_attribute_migration_plan(
    conn: &Connection,
    worksite: &Worksite,
    plan: &AttributeMigrationPlan,
    id_source: &impl IdSource,
) -> Result<()> {
    {
        let mut delete =
            conn.prepare("DELETE FROM worker_attributes WHERE id = ?1 AND worksite_id = ?2")?;
        for id in &plan.delete_definition_ids {
            delete.execute(params![id, worksite.id])?;
        }
    }

    {
        let mut blank = conn
            .prepare("UPDATE worker_attributes SET name = ?1 WHERE id = ?2 AND worksite_id = ?3")?;
        for id in &plan.blank_name_ids {
            // `__updating_${randomUUID()}`: the parking name is thrown away by the
            // upsert below, but the id is still minted so the counter the recorder
            // stubbed stays in lock-step with this port.
            let parking_name = format!("__updating_{}", id_source.next_id());
            blank.execute(params![parking_name, id, worksite.id])?;
        }
    }

    {
        let mut upsert = conn.prepare(
            "INSERT INTO worker_attributes (id, worksite_id, name, kind, options, position) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT(id) DO UPDATE SET \
               name = excluded.name, \
               kind = excluded.kind, \
               options = excluded.options, \
               position = excluded.position \
             WHERE worker_attributes.worksite_id = excluded.worksite_id",
        )?;
        for attribute in &plan.upsert_definitions {
            upsert.execute(params![
                attribute.id,
                worksite.id,
                attribute.name,
                attribute.kind,
                answers_to_json(&attribute.options).to_string(),
                attribute.position,
            ])?;
        }
    }

    {
        let mut upsert = conn.prepare(
            "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) \
             VALUES (?1, ?2, ?3) \
             ON CONFLICT(worker_id, attribute_id) DO UPDATE SET value = excluded.value",
        )?;
        for write in &plan.value_writes {
            upsert.execute(params![
                write.worker_id,
                write.attribute_id,
                serde_json::to_string(&write.value)?,
            ])?;
        }
    }

    Ok(())
}

#[cfg(test)]
#[path = "attribute_tests.rs"]
mod tests;
