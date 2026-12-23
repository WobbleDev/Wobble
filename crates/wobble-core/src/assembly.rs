//! Worker read model: the one-query worker projection and validate-on-read decoding of stored columns.

use rusqlite::{params, Connection, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::attribute_migration::WorkerAttributeDefinition;
use crate::attribute_persistence::get_worker_attributes;
use crate::error::{Error, Result};
use crate::schema::Worksite;
use crate::serialization::{is_assessment_option, is_worker_notes, AttributeValueRules};
use crate::utils::parse_stored_json;

/// A Worker as the handlers and pages surface it. Every field name is one word, so no
/// serde rename is needed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Worker {
    pub id: String,
    pub name: String,
    pub email: String,
    pub phone: String,
    #[cfg_attr(feature = "ts", ts(as = "crate::domain::assessment::AssessmentOption"))]
    pub assessment: String,
    /// Object: attribute id → string (category) or array (tag).
    #[cfg_attr(feature = "ts", ts(type = "Record<string, string | Array<string>>"))]
    pub attributes: Value,
    pub agitations: Vec<String>,
    pub languages: Vec<String>,
    pub relationships: Vec<String>,
    /// Array of `{id, text, timestamp[, editedAt]}` notes.
    #[cfg_attr(feature = "ts", ts(as = "Vec<crate::assembly::WorkerNote>"))]
    pub notes: Value,
}

/// One worker note, matching `WorkerNote` in `src/lib/domain-vocabulary.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct WorkerNote {
    pub id: String,
    pub text: String,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub edited_at: Option<String>,
}

/// `workerProjection`: the Worker row plus its Relationships, Agitations, Languages and
/// attribute values, aggregated in SQLite so no join happens in Rust. The SQL is the
/// contract — the UNION ALL relationship arms, the two `COALESCE` defaults, and
/// `json_group_object(..., json(value))` all have to match the TS byte for byte.
const WORKER_PROJECTION: &str = r#"
  workers.*,
  COALESCE((
    SELECT json_group_array(related.related_id)
    FROM (
      SELECT worker_relationships.worker_b_id AS related_id
      FROM worker_relationships
      JOIN workers AS other ON other.id = worker_relationships.worker_b_id
      WHERE worker_relationships.worker_a_id = workers.id
        AND other.worksite_id = workers.worksite_id
      UNION ALL
      SELECT worker_relationships.worker_a_id AS related_id
      FROM worker_relationships
      JOIN workers AS other ON other.id = worker_relationships.worker_a_id
      WHERE worker_relationships.worker_b_id = workers.id
        AND other.worksite_id = workers.worksite_id
    ) AS related
  ), '[]') AS relationships,
  COALESCE((
    SELECT json_group_array(worker_agitations.agitation_id)
    FROM worker_agitations
    JOIN agitations ON agitations.id = worker_agitations.agitation_id
    WHERE worker_agitations.worker_id = workers.id
      AND agitations.worksite_id = workers.worksite_id
  ), '[]') AS agitations,
  COALESCE((
    SELECT json_group_array(worker_languages.language_id)
    FROM worker_languages
    JOIN languages ON languages.id = worker_languages.language_id
    WHERE worker_languages.worker_id = workers.id
      AND languages.worksite_id = workers.worksite_id
  ), '[]') AS languages,
  COALESCE((
    SELECT json_group_object(attribute_values.attribute_id, json(attribute_values.value))
    FROM worker_attribute_values AS attribute_values
    JOIN worker_attributes ON worker_attributes.id = attribute_values.attribute_id
    WHERE attribute_values.worker_id = workers.id
      AND worker_attributes.worksite_id = workers.worksite_id
  ), '{}') AS attributes
"#;

/// `decodeNotes`: the JSON column parses, then passes the notes guard. Two distinct
/// messages, unlike the other decoders.
fn decode_notes(value: &str, worker_id: &str) -> Result<Value> {
    let parsed = parse_stored_json(
        value,
        &format!("Invalid notes JSON for worker {worker_id}."),
    )?;

    if !is_worker_notes(&parsed) {
        return Err(Error::Message(format!(
            "Invalid notes stored for worker {worker_id}."
        )));
    }

    Ok(parsed)
}

/// `decodeAssessment`: the stored text is one of the assessment options.
fn decode_assessment(value: &str, worker_id: &str) -> Result<String> {
    if !is_assessment_option(&Value::String(value.to_owned())) {
        return Err(Error::Message(format!(
            "Invalid assessment stored for worker {worker_id}."
        )));
    }

    Ok(value.to_owned())
}

/// `decodeIdList`: a JSON array of strings, returned sorted. The shape check is
/// array-of-strings only — no uniqueness, no non-empty rule. `Vec::sort()` is the JS
/// `Array.prototype.sort()` for the ASCII ids this app stores.
fn decode_id_list(value: &str, worker_id: &str) -> Result<Vec<String>> {
    let parsed = parse_stored_json(
        value,
        &format!("Invalid stored id list for worker {worker_id}."),
    )?;

    let Some(items) = parsed.as_array() else {
        return Err(Error::Message(format!(
            "Invalid stored id list for worker {worker_id}."
        )));
    };

    let mut ids: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        match item.as_str() {
            Some(id) => ids.push(id.to_owned()),
            None => {
                return Err(Error::Message(format!(
                    "Invalid stored id list for worker {worker_id}."
                )))
            }
        }
    }

    ids.sort();

    Ok(ids)
}

/// The Worksite's attribute configuration as value rules, built once for a whole read.
fn attribute_rules(attributes: &[WorkerAttributeDefinition]) -> Result<AttributeValueRules> {
    let definition_values: Vec<Value> = attributes
        .iter()
        .map(serde_json::to_value)
        .collect::<serde_json::Result<Vec<Value>>>()?;

    Ok(AttributeValueRules::new(&definition_values))
}

/// `decodeAttributes`: the JSON object parses and fits the Worksite's whole attribute
/// configuration — every attribute id present, each value inside its kind's vocabulary.
/// Parse and shape share one message.
fn decode_attributes(value: &str, worker_id: &str, rules: &AttributeValueRules) -> Result<Value> {
    let parsed = parse_stored_json(
        value,
        &format!("Invalid attribute values stored for worker {worker_id}."),
    )?;

    if !rules.accepts(&parsed) {
        return Err(Error::Message(format!(
            "Invalid attribute values stored for worker {worker_id}."
        )));
    }

    Ok(parsed)
}

/// `toWorker`: the 11 projected columns decoded into a Worker. Index 1 is
/// `workers.worksite_id`, selected by `workers.*` and deliberately unused.
fn to_worker(row: &Row, rules: &AttributeValueRules) -> Result<Worker> {
    let id: String = row.get(0)?;
    let name: String = row.get(2)?;
    let email: String = row.get(3)?;
    let phone: String = row.get(4)?;
    let assessment: String = row.get(5)?;
    let notes: String = row.get(6)?;
    let relationships: String = row.get(7)?;
    let agitations: String = row.get(8)?;
    let languages: String = row.get(9)?;
    let stored_attributes: String = row.get(10)?;

    Ok(Worker {
        assessment: decode_assessment(&assessment, &id)?,
        attributes: decode_attributes(&stored_attributes, &id, rules)?,
        agitations: decode_id_list(&agitations, &id)?,
        languages: decode_id_list(&languages, &id)?,
        relationships: decode_id_list(&relationships, &id)?,
        notes: decode_notes(&notes, &id)?,
        id,
        name,
        email,
        phone,
    })
}

/// `readWorker`: one worker, or nothing. The attribute configuration is read only once
/// a row exists, so a missing worker never trips a corrupt-configuration error. No
/// Worksite reads nothing.
pub fn read_worker(
    conn: &Connection,
    worksite: &Option<Worksite>,
    worker_id: &str,
) -> Result<Option<Worker>> {
    let Some(worksite) = worksite else {
        return Ok(None);
    };

    let mut statement = conn.prepare(&format!(
        "SELECT {WORKER_PROJECTION} FROM workers WHERE workers.id = ?1 AND workers.worksite_id = ?2"
    ))?;
    let mut rows = statement.query(params![worker_id, worksite.id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };

    let rules = attribute_rules(&get_worker_attributes(conn, &Some(worksite.clone()))?)?;

    Ok(Some(to_worker(row, &rules)?))
}

/// `readWorkers`: every worker of the Worksite in rowid order, decoded against one
/// shared attribute configuration read. No Worksite reads nothing.
pub fn read_workers(conn: &Connection, worksite: &Option<Worksite>) -> Result<Vec<Worker>> {
    let Some(worksite) = worksite else {
        return Ok(Vec::new());
    };

    let rules = attribute_rules(&get_worker_attributes(conn, &Some(worksite.clone()))?)?;
    let mut statement = conn.prepare(&format!(
        "SELECT {WORKER_PROJECTION} FROM workers WHERE workers.worksite_id = ?1 ORDER BY workers.rowid"
    ))?;
    let mut rows = statement.query([&worksite.id])?;

    let mut workers = Vec::new();
    while let Some(row) = rows.next()? {
        workers.push(to_worker(row, &rules)?);
    }

    Ok(workers)
}

#[cfg(test)]
#[path = "assembly_tests.rs"]
mod tests;
