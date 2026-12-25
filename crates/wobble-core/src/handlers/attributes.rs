//! The Attributes actions: save a Worksite's whole Worker Attribute configuration, with or
//! without explicit resolutions for a lossy change.

use serde::Deserialize;
use serde_json::Value;

use crate::actions::{Answer, Ctx, Failure};
use crate::attribute_migration::{StoredAnswer, WorkerAttributeDefinition};
use crate::attribute_persistence::replace_worker_attributes_in;
use crate::configuration_resolution::{
    decode_configuration_resolutions, save_attributes_with_resolutions, ResolutionSaveOutcome,
};
use crate::schema::Worksite;
use crate::serialization::{diagnose_attribute_hierarchy, is_worker_attribute_configuration};

const INVALID_ATTRIBUTE_DEFINITIONS_CODE: &str = "invalid_attribute_definitions";
const INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE: &str =
    "Request must contain valid attribute definitions.";

/// Ordinary Attribute save: the definitions list alone, without lossy resolutions.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct SaveAttributes {
    #[cfg_attr(
        feature = "ts",
        ts(as = "Vec<crate::attribute_migration::WorkerAttributeDefinition>")
    )]
    pub attributes: Value,
}

/// Resolution-aware Attribute save: carries the preview base and one resolution per
/// affected holder.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct SaveConfiguration {
    #[cfg_attr(
        feature = "ts",
        ts(as = "Vec<crate::attribute_migration::WorkerAttributeDefinition>")
    )]
    pub attributes: Value,
    pub base: String,
    #[cfg_attr(
        feature = "ts",
        ts(as = "crate::configuration_resolution::ConfigurationResolutions")
    )]
    pub resolutions: Value,
}

fn active<'a>(ctx: &'a Ctx) -> Answer<&'a Worksite> {
    ctx.worksite
        .as_ref()
        .ok_or_else(|| Failure::new("no_active_worksite", "There is no Active Worksite."))
}

/// Saves ordinary Configuration edits (renames, reorders, added answers) without a preview.
pub(crate) fn save_attributes(
    ctx: &Ctx,
    input: SaveAttributes,
) -> Answer<Vec<WorkerAttributeDefinition>> {
    let active = active(ctx)?;
    if !is_worker_attribute_configuration(&input.attributes) {
        // The legacy array Save keeps its generic refusal for a repeated name; the preview
        // and resolution Save name it with `configuration_attribute_name_exists`.
        if diagnose_attribute_hierarchy(&input.attributes)
            .is_some_and(|diagnosis| diagnosis.code == "configuration_attribute_name_exists")
        {
            return Err(Failure::new(
                INVALID_ATTRIBUTE_DEFINITIONS_CODE,
                INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE,
            ));
        }
        return Err(hierarchy_failure(&input.attributes));
    }

    let definitions = decode_attribute_definitions(&input.attributes);
    match replace_worker_attributes_in(&ctx.locale, ctx.db.conn(), active, &definitions, &ctx.ids) {
        Ok(attributes) => Ok(attributes),
        Err(error) => match coded_configuration_failure(&error) {
            Some(failure) => Err(failure),
            None => Err(error.into()),
        },
    }
}

/// Saves the Attributes together with explicit resolutions for every affected Worker value
/// and draft surface. One transaction: the preview base is rechecked before writing.
pub(crate) fn save_configuration(
    ctx: &Ctx,
    input: SaveConfiguration,
) -> Answer<Vec<WorkerAttributeDefinition>> {
    let active = active(ctx)?;
    if !is_worker_attribute_configuration(&input.attributes) {
        return Err(hierarchy_failure(&input.attributes));
    }
    if input.base.trim().is_empty() {
        return Err(Failure::new(
            INVALID_ATTRIBUTE_DEFINITIONS_CODE,
            INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE,
        ));
    }
    let Some(resolutions) = decode_configuration_resolutions(&input.resolutions) else {
        return Err(Failure::new(
            INVALID_ATTRIBUTE_DEFINITIONS_CODE,
            INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE,
        ));
    };

    let definitions = decode_attribute_definitions(&input.attributes);
    match save_attributes_with_resolutions(
        &ctx.locale,
        ctx.db.conn(),
        active,
        &definitions,
        &resolutions,
        &input.base,
        &ctx.ids,
    )? {
        ResolutionSaveOutcome::Saved { attributes } => Ok(attributes),
        ResolutionSaveOutcome::Refused(refusal) => {
            Err(Failure::new(refusal.code, &refusal.message))
        }
    }
}

/// A Configuration change the action boundary can explain to the organizer answers a coded
/// failure. This is the one mapping both the preview and the Save use; an uncoded error is
/// a real failure and stays one.
pub(crate) fn coded_configuration_failure(error: &crate::Error) -> Option<Failure> {
    let code = error.code()?;
    if matches!(
        code,
        "configuration_answer_has_children"
            | "configuration_merge_invalid"
            | "configuration_resolution_required"
    ) {
        Some(Failure::new(code, &error.to_string()))
    } else {
        None
    }
}

/// A refused definition list: a diagnosable hierarchy problem answers its own stable
/// code, so the client can tell a sibling clash from malformed JSON; every other shape
/// problem keeps the shared generic refusal.
fn hierarchy_failure(payload: &Value) -> Failure {
    match diagnose_attribute_hierarchy(payload) {
        Some(diagnosis) => Failure::new(diagnosis.code, &diagnosis.message),
        None => Failure::new(
            INVALID_ATTRIBUTE_DEFINITIONS_CODE,
            INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE,
        ),
    }
}

/// The Save body's definitions as the core takes them. The caller has already proved the
/// shape with `is_worker_attribute_configuration`, so the fallbacks only keep the
/// extraction total. The preview reads its request through this same decode.
pub(crate) fn decode_attribute_definitions(payload: &Value) -> Vec<WorkerAttributeDefinition> {
    payload
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|definition| WorkerAttributeDefinition {
            id: definition
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            name: definition
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned(),
            kind: definition
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            options: definition
                .get("options")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(wire_answer)
                .collect(),
        })
        .collect()
}

/// One answer of a Save request as the typed definition takes it: `{id, value}` with the
/// value trimmed, plus the `mergedInto` marker when present. The guard has already proved
/// the shape, so a missing field reads as `None` and the answer is dropped.
fn wire_answer(answer: &Value) -> Option<StoredAnswer> {
    let text = |key: &str| answer.get(key).and_then(Value::as_str).map(str::to_owned);
    Some(StoredAnswer {
        id: answer.get("id")?.as_str()?.to_owned(),
        value: answer.get("value")?.as_str()?.trim().to_owned(),
        parent_id: text("parentId"),
        mode: text("mode"),
        abbreviation: text("abbreviation"),
        abbreviation_origin: text("abbreviationOrigin"),
        merged_into: text("mergedInto"),
    })
}

#[cfg(test)]
#[path = "attributes_tests.rs"]
mod tests;
