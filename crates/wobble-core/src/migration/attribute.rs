//! Worker attribute definitions and answers, and the plan that migrates stored answers to answer ids.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};

use crate::configuration_resolution::attribute_moves::detect_attribute_moves;
use crate::error::{Error, Result};
use crate::serialization::is_worker_attribute_value;

/// The Rust shape of `WorkerAttributeDefinition`. `kind` stays a string because the
/// guard `is_worker_attribute_definition` has already pinned it to a
/// [`WorkerAttributeKind`] by the time one of these exists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct WorkerAttributeDefinition {
    pub id: String,
    pub name: String,
    #[cfg_attr(
        feature = "ts",
        ts(as = "crate::attribute_migration::WorkerAttributeKind")
    )]
    pub kind: String,
    #[serde(deserialize_with = "known_answers")]
    pub options: Vec<StoredAnswer>,
}

/// `PositionedWorkerAttributeDefinition`: a definition plus its stored column position.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionedWorkerAttributeDefinition {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub options: Vec<StoredAnswer>,
    pub position: i64,
}

/// One `worker_attribute_values` upsert of a plan: a category string or a tag array.
#[derive(Debug, Clone, PartialEq)]
pub struct AttributeValueWrite {
    pub worker_id: String,
    pub attribute_id: String,
    pub value: Value,
}

/// `AttributeMigrationPlan`: every write one replace needs, in the order it applies them.
#[derive(Debug, Clone, PartialEq)]
pub struct AttributeMigrationPlan {
    pub delete_definition_ids: Vec<String>,
    pub blank_name_ids: Vec<String>,
    pub upsert_definitions: Vec<PositionedWorkerAttributeDefinition>,
    pub value_writes: Vec<AttributeValueWrite>,
}

/// `emptyValue(kind)`: `[]` for a tag, `''` for a category or a text.
pub fn empty_attribute_value(kind: &str) -> Value {
    if kind == WorkerAttributeKind::Tag.as_str() {
        Value::Array(Vec::new())
    } else {
        Value::String(String::new())
    }
}

/// One answer of an Attribute: `{id, value}` (ADR 0030). A Worker's stored answer refers to
/// it by `id`; `value` is only the text the organizer sees. On a Save request, `mergedInto`
/// marks an answer being folded into the surviving answer with that id; it is never stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct StoredAnswer {
    pub id: String,
    pub value: String,
    #[serde(default, rename = "parentId", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub parent_id: Option<String>,
    /// The select mode (`single` or `multi`) for this answer's own sub-values (ADR 0043).
    /// Absent means it follows the Attribute's kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "ts",
        ts(optional, as = "Option<crate::attribute_migration::SelectMode>")
    )]
    pub mode: Option<String>,
    /// The Abbreviation of this value (ADR 0046): at most 10 graphemes. Every stored value has
    /// one; a Save request may omit it, and the core then generates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub abbreviation: Option<String>,
    /// How `abbreviation` came to be: `generated` or `edited`.
    #[serde(
        default,
        rename = "abbreviationOrigin",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "ts",
        ts(
            optional,
            as = "Option<crate::attribute_migration::AbbreviationOrigin>"
        )
    )]
    pub abbreviation_origin: Option<String>,
    #[serde(
        default,
        rename = "mergedInto",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub merged_into: Option<String>,
}

/// How a stored Abbreviation came to be: `generated` or `edited`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum AbbreviationOrigin {
    Generated,
    Edited,
}

impl AbbreviationOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Generated => "generated",
            Self::Edited => "edited",
        }
    }
}

/// The select mode (`single` or `multi`) for an answer's own sub-values (ADR 0043).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum SelectMode {
    Single,
    Multi,
}

impl SelectMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Multi => "multi",
        }
    }
}

/// Whether an Attribute is a Single-Select (`category`), a Multi-Select (`tag`), or one line of
/// text per Worker (`text`), which has no answers. This is the one list of kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum WorkerAttributeKind {
    Category,
    Tag,
    Text,
}

impl WorkerAttributeKind {
    const ALL: [Self; 3] = [Self::Category, Self::Tag, Self::Text];

    pub fn parse(kind: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == kind)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Category => "category",
            Self::Tag => "tag",
            Self::Text => "text",
        }
    }
}

/// Parses a stored `options` JSON array of `{id, value}` objects. `None` when any item
/// is not that shape, including the pre-v14 array of plain strings.
pub fn answers_from_json(options: &Value) -> Option<Vec<StoredAnswer>> {
    options
        .as_array()?
        .iter()
        .map(|item| serde_json::from_value::<StoredAnswer>(item.clone()).ok())
        .collect()
}

/// The answers of a save. One with a field that [`StoredAnswer`] does not have is refused, not
/// saved without it. Stored answers load through [`answers_from_json`], which ignores the field.
fn known_answers<'de, D: Deserializer<'de>>(
    input: D,
) -> std::result::Result<Vec<StoredAnswer>, D::Error> {
    let options = Value::deserialize(input)?;
    answers_from_json(&options)
        .filter(|answers| answers_to_json(answers) == options)
        .ok_or_else(|| serde::de::Error::custom("an answer has a missing or unknown field"))
}

/// The answers as the stored `options` JSON array.
pub fn answers_to_json(answers: &[StoredAnswer]) -> Value {
    serde_json::to_value(answers).unwrap_or_else(|_| Value::Array(Vec::new()))
}

/// The text to id map of one Attribute's answers. Only the v13 to v14 upgrade reads text;
/// the Save and read paths work on ids alone (ADR 0030).
pub fn ids_by_text(answers: &[StoredAnswer]) -> HashMap<String, String> {
    answers
        .iter()
        .map(|answer| (answer.value.clone(), answer.id.clone()))
        .collect()
}

/// Rewrites a stored Worker answer value through `map`: a category is one string, a tag is
/// an array of strings, and the empty category `''` and `null` pass through. `None` when a
/// string is not in the map.
pub fn map_answer_value(value: &Value, map: &HashMap<String, String>) -> Option<Value> {
    let map_text = |text: &str| -> Option<String> {
        if text.is_empty() {
            Some(String::new())
        } else {
            map.get(text).cloned()
        }
    };
    match value {
        Value::Null => Some(Value::Null),
        Value::String(text) => map_text(text).map(Value::String),
        Value::Array(items) => items
            .iter()
            .map(|item| item.as_str().and_then(map_text).map(Value::String))
            .collect::<Option<Vec<Value>>>()
            .map(Value::Array),
        _ => None,
    }
}

/// The corrupt-stored-value error both conversion checks report.
fn invalid_stored_value(attribute_id: &str) -> Error {
    Error::Message(format!(
        "Invalid value stored for worker attribute {attribute_id}."
    ))
}

/// `convertAttributeValue`, by id: validates the stored value against the *previous*
/// definition, then maps each held answer id through the merge pair (a folded id becomes
/// its survivor), keeps the ids that still exist in the next definition, and dedupes in
/// first-seen order, so a Worker holding both merged answers ends with the survivor once.
/// A category keeps only the first survivor and falls back to `''`; a tag keeps them all.
fn convert_attribute_value(
    raw: &Value,
    previous: &PositionedWorkerAttributeDefinition,
    next: &[StoredAnswer],
    folds: &HashMap<String, String>,
    kind: &str,
) -> Result<Value> {
    let previous_definition = json!({
        "id": previous.id,
        "name": previous.name,
        "kind": previous.kind,
        "options": answers_to_json(&previous.options),
    });
    if !is_worker_attribute_value(raw, &previous_definition) {
        return Err(invalid_stored_value(&previous.id));
    }
    // A text is not an answer id, so there is nothing to map. Its kind never changes.
    if previous.kind == WorkerAttributeKind::Text.as_str() {
        return Ok(raw.clone());
    }

    // The guard above pins the shape to a string (category) or an array of strings
    // (tag). Any other shape is unreachable; it is reported as corruption, never
    // as a panic and never as `unreachable!`.
    let mut candidates: Vec<&str> = Vec::new();
    match raw {
        Value::String(text) => candidates.push(text),
        Value::Array(items) => {
            for item in items {
                match item.as_str() {
                    Some(text) => candidates.push(text),
                    None => return Err(invalid_stored_value(&previous.id)),
                }
            }
        }
        _ => return Err(invalid_stored_value(&previous.id)),
    }

    let mut seen = HashSet::new();
    let surviving: Vec<String> = candidates
        .into_iter()
        .map(|candidate| folds.get(candidate).map_or(candidate, String::as_str))
        .filter(|target| next.iter().any(|answer| answer.id == *target))
        .filter(|target| seen.insert(*target))
        .map(str::to_owned)
        .collect();

    // The shape follows the next definition (ADR 0043): a Single-Select Attribute with no
    // Multi-Select group keeps its first survivor as a string, and any other Attribute keeps
    // what its group modes allow, in recorded order.
    let (kept, _dropped) = crate::select_mode::resolve_ids(kind, next, &surviving);
    Ok(crate::select_mode::shape_value(kind, next, &kept))
}

/// The Short form and origin the core would store for each of `kept` (the surviving answers
/// of one proposed Attribute, in order): the one resolution a Save and a preview share.
/// `worksite_values` is every surviving value's name across every proposed Attribute, for
/// the sourced acronym step's worksite conflict check (ADR 0046). `lists_current` is
/// whether this Worksite's generated Short forms already match the bundled lists' revision
/// (ticket 05): when it does not, every generated value regenerates once and an edited one
/// stays untouched.
fn resolved_abbreviations(
    locale: &str,
    previous: Option<&PositionedWorkerAttributeDefinition>,
    kept: &[&StoredAnswer],
    worksite_values: &[&str],
    lists_current: bool,
) -> Vec<(String, String)> {
    let entries: Vec<crate::abbreviation::Entry> = kept
        .iter()
        .map(|answer| crate::abbreviation::Entry {
            name: answer.value.trim(),
            form: answer.abbreviation.as_deref(),
            origin: answer.abbreviation_origin.as_deref(),
            stored: previous
                .and_then(|previous| previous.options.iter().find(|old| old.id == answer.id))
                .and_then(|old| {
                    Some((
                        old.value.as_str(),
                        old.abbreviation.as_deref()?,
                        old.abbreviation_origin.as_deref()?,
                    ))
                }),
        })
        .collect();
    crate::abbreviation::resolve_attribute(locale, &entries, worksite_values, lists_current)
}

/// Every surviving value's trimmed name across every Attribute of `proposed`: the worksite
/// the sourced acronym step's conflict check (ADR 0046) is judged against. A folded answer
/// has already left the worksite, so it never counts.
fn worksite_value_names(proposed: &[WorkerAttributeDefinition]) -> Vec<&str> {
    proposed
        .iter()
        .flat_map(|attribute| attribute.options.iter())
        .filter(|answer| answer.merged_into.is_none())
        .map(|answer| answer.value.trim())
        .collect()
}

/// The Short form each surviving answer of every proposed Attribute would be stored with,
/// as `(attribute id, answer id, form, origin)`. A preview reports these so the frontend
/// never generates a form itself. `lists_current` is whether this Worksite's generated
/// Short forms already match the bundled lists' revision (ticket 05).
pub fn proposed_abbreviations(
    locale: &str,
    stored: &[PositionedWorkerAttributeDefinition],
    proposed: &[WorkerAttributeDefinition],
    lists_current: bool,
) -> Vec<(String, String, String, String)> {
    let worksite_values = worksite_value_names(proposed);
    let mut forms = Vec::new();
    for attribute in proposed {
        let previous = stored.iter().find(|stored| stored.id == attribute.id);
        let kept: Vec<&StoredAnswer> = attribute
            .options
            .iter()
            .filter(|answer| answer.merged_into.is_none())
            .collect();
        for (answer, (form, origin)) in kept.iter().zip(resolved_abbreviations(
            locale,
            previous,
            &kept,
            &worksite_values,
            lists_current,
        )) {
            forms.push((attribute.id.clone(), answer.id.clone(), form, origin));
        }
    }
    forms
}

/// `computeAttributeMigrationPlan`: compares the stored definitions and values with
/// the incoming configuration and returns every write needed to reconcile them.
///
/// Traps this mirrors from the TS:
/// - `options` compare as ordered arrays (`JSON.stringify`), so a reorder is a change;
/// - a renamed survivor is blanked first, because `UNIQUE (worksite_id, name)` would
///   otherwise reject a name swap;
/// - `??` is nullish: a stored JSON `null` falls back to the *previous* kind's empty
///   value, while the write condition still compares against the raw stored value;
/// - the action's trim is repeated here (idempotent).
///
/// `lists_current` is whether this Worksite's generated Short forms already match the
/// bundled lists' revision (ADR 0046, ticket 05): when it does not, this regenerates
/// every still-generated Short form once, across every Attribute, and never touches an
/// edited one. The caller persists the new revision once the plan is applied.
pub fn compute_attribute_migration_plan_in(
    locale: &str,
    existing_definitions: &[PositionedWorkerAttributeDefinition],
    worker_ids: &[String],
    existing_values_by_worker: &HashMap<String, HashMap<String, Value>>,
    definitions: &[WorkerAttributeDefinition],
    lists_current: bool,
) -> Result<AttributeMigrationPlan> {
    let existing_by_id: HashMap<&str, &PositionedWorkerAttributeDefinition> = existing_definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let definition_ids: HashSet<&str> = definitions
        .iter()
        .map(|definition| definition.id.as_str())
        .collect();
    // A promoted answer's new Attribute takes its holders' values from the stored Attribute
    // that held the answer, so the descendants a Worker held stay with the Worker.
    let promotion_sources: HashMap<String, &PositionedWorkerAttributeDefinition> =
        detect_attribute_moves(existing_definitions, definitions)
            .into_iter()
            .filter(|detected| detected.promoted)
            .filter_map(|detected| {
                existing_by_id
                    .get(detected.source_attribute_id.as_str())
                    .map(|source| (detected.target_attribute_id, *source))
            })
            .collect();

    let mut plan = AttributeMigrationPlan {
        delete_definition_ids: existing_definitions
            .iter()
            .filter(|definition| !definition_ids.contains(definition.id.as_str()))
            .map(|definition| definition.id.clone())
            .collect(),
        blank_name_ids: Vec::new(),
        upsert_definitions: Vec::new(),
        value_writes: Vec::new(),
    };

    let worksite_values = worksite_value_names(definitions);
    for (position, attribute) in definitions.iter().enumerate() {
        // The TS trims again here even though the action already trimmed (idempotent).
        let name = attribute.name.trim().to_owned();
        // A folded answer (one carrying `mergedInto`) leaves the list: the definition keeps
        // only the survivors, and every holder of a folded id is remapped to its survivor.
        let folds: HashMap<String, String> = attribute
            .options
            .iter()
            .filter_map(|answer| {
                answer
                    .merged_into
                    .as_ref()
                    .map(|target| (answer.id.clone(), target.clone()))
            })
            .collect();
        // A mode only means something while the answer has sub-values, so a childless answer
        // is stored without one and a later child starts from the Attribute's default.
        let parents: HashSet<&str> = attribute
            .options
            .iter()
            .filter(|answer| answer.merged_into.is_none())
            .filter_map(|answer| answer.parent_id.as_deref())
            .collect();
        let previous = existing_by_id.get(attribute.id.as_str()).copied();
        let kept: Vec<&StoredAnswer> = attribute
            .options
            .iter()
            .filter(|answer| answer.merged_into.is_none())
            .collect();
        // Edited forms and unchanged generated ones stay put; only the rest is generated.
        let forms =
            resolved_abbreviations(locale, previous, &kept, &worksite_values, lists_current);
        let survivors: Vec<StoredAnswer> = kept
            .iter()
            .zip(forms)
            .map(|(answer, (form, origin))| StoredAnswer {
                id: answer.id.clone(),
                value: answer.value.trim().to_owned(),
                parent_id: answer.parent_id.clone(),
                mode: answer
                    .mode
                    .clone()
                    .filter(|_| parents.contains(answer.id.as_str())),
                abbreviation: Some(form),
                abbreviation_origin: Some(origin),
                merged_into: None,
            })
            .collect();

        let definition_changed = previous.is_none_or(|previous| {
            previous.name != name
                || previous.kind != attribute.kind
                || previous.options != survivors
                || previous.position != position as i64
        });
        if !definition_changed {
            continue;
        }

        if previous.is_some_and(|previous| previous.name != name) {
            plan.blank_name_ids.push(attribute.id.clone());
        }

        plan.upsert_definitions
            .push(PositionedWorkerAttributeDefinition {
                id: attribute.id.clone(),
                name: name.clone(),
                kind: attribute.kind.clone(),
                options: survivors.clone(),
                position: position as i64,
            });

        let values_need_migration = previous.is_none_or(|previous| {
            previous.kind != attribute.kind || previous.options != survivors || !folds.is_empty()
        });
        if !values_need_migration {
            continue;
        }

        for worker_id in worker_ids {
            let stored = existing_values_by_worker
                .get(worker_id)
                .and_then(|values| values.get(&attribute.id));
            let value = match previous {
                Some(previous) => {
                    // `??`: a null or absent stored value is the empty value of the
                    // previous kind; `previous` exists, so that fallback always exists.
                    let prior = stored
                        .filter(|value| !value.is_null())
                        .cloned()
                        .unwrap_or_else(|| empty_attribute_value(&previous.kind));
                    convert_attribute_value(&prior, previous, &survivors, &folds, &attribute.kind)?
                }
                None => match promotion_sources.get(attribute.id.as_str()) {
                    Some(source) => {
                        let prior = existing_values_by_worker
                            .get(worker_id)
                            .and_then(|values| values.get(&source.id))
                            .filter(|value| !value.is_null())
                            .cloned()
                            .unwrap_or_else(|| empty_attribute_value(&source.kind));
                        convert_attribute_value(
                            &prior,
                            source,
                            &survivors,
                            &folds,
                            &attribute.kind,
                        )?
                    }
                    None => empty_attribute_value(&attribute.kind),
                },
            };

            // `storedValue === undefined || JSON.stringify(storedValue) !== JSON.stringify(value)`,
            // compared against the *raw* stored value, so a stored null still writes.
            let should_write = stored.is_none_or(|stored| *stored != value);
            if should_write {
                plan.value_writes.push(AttributeValueWrite {
                    worker_id: worker_id.clone(),
                    attribute_id: attribute.id.clone(),
                    value,
                });
            }
        }
    }

    Ok(plan)
}

#[cfg(test)]
#[path = "attribute_tests.rs"]
mod tests;
