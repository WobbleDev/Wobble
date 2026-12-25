//! The Attributes actions: save a Worksite's whole Worker Attribute configuration, with or
//! without explicit resolutions for a lossy change.

use serde::Deserialize;

use crate::actions::{Answer, Ctx, Failure};
use crate::attribute_migration::WorkerAttributeDefinition;
use crate::attribute_persistence::{get_stored_worker_attributes, replace_worker_attributes_in};
use crate::configuration_resolution::{save_attributes_with_resolutions, ConfigurationResolutions};
use crate::serialization::{diagnose_attribute_hierarchy, is_worker_attribute_configuration};

/// An ordinary save, which cannot resolve a lossy change and refuses one.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct SaveAttributes {
    attributes: Vec<WorkerAttributeDefinition>,
    /// The stored Attributes the page last read. If another device has changed them since, the
    /// save is refused as stale instead of undoing that change.
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    known: Option<Vec<WorkerAttributeDefinition>>,
}

/// A save with the preview's base and one resolution per affected holder.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct SaveConfiguration {
    attributes: Vec<WorkerAttributeDefinition>,
    base: String,
    resolutions: ConfigurationResolutions,
    /// As in [`SaveAttributes`]. The preview's base cannot tell that the page had not yet read
    /// what the preview was computed against.
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    known: Option<Vec<WorkerAttributeDefinition>>,
}

/// Saves ordinary Configuration edits (renames, reorders, added answers) without a preview.
pub(crate) fn save_attributes(
    ctx: &Ctx,
    input: SaveAttributes,
) -> Answer<Vec<WorkerAttributeDefinition>> {
    let definitions = checked_definitions(input.attributes, invalid_definitions)?;
    let (conn, worksite) = (ctx.db.conn(), ctx.active()?);
    refuse_unread_changes(ctx, input.known)?;
    Ok(replace_worker_attributes_in(
        &ctx.locale,
        conn,
        worksite,
        &definitions,
        &ctx.ids,
    )?)
}

/// Saves the Attributes together with explicit resolutions for every affected Worker value
/// and draft surface. The preview base is rechecked before writing.
pub(crate) fn save_configuration(
    ctx: &Ctx,
    input: SaveConfiguration,
) -> Answer<Vec<WorkerAttributeDefinition>> {
    let definitions = checked_definitions(input.attributes, invalid_definitions)?;
    refuse_unread_changes(ctx, input.known)?;
    Ok(save_attributes_with_resolutions(
        &ctx.locale,
        ctx.db.conn(),
        ctx.active()?,
        &definitions,
        &input.resolutions,
        &input.base,
        &ctx.ids,
    )?)
}

fn refuse_unread_changes(ctx: &Ctx, known: Option<Vec<WorkerAttributeDefinition>>) -> Answer<()> {
    let stored = get_stored_worker_attributes(ctx.db.conn(), &ctx.worksite)?;
    let stored = stored
        .into_iter()
        .map(|attribute| WorkerAttributeDefinition {
            id: attribute.id,
            name: attribute.name,
            kind: attribute.kind,
            options: attribute.options,
        })
        .collect::<Vec<_>>();
    refuse_stale(known, &stored)
}

/// Refuses a whole-list save when `known`, the list the page last read, is not the stored one.
/// The page then reads the list again, and the person's edits are kept for the next save.
pub(crate) fn refuse_stale<T: PartialEq>(known: Option<Vec<T>>, stored: &[T]) -> Answer<()> {
    if known.is_none_or(|known| known == stored) {
        return Ok(());
    }
    Err(Failure::new(
        "stale_configuration_preview",
        "The list changed since it was opened; nothing was saved.",
    ))
}

fn invalid_definitions() -> Failure {
    Failure::new(
        "invalid_attribute_definitions",
        "Request must contain valid attribute definitions.",
    )
}

/// The proposed definitions with their names and answers trimmed. A hierarchy problem answers
/// its own stable code, so the client can tell a sibling clash from any other bad list, which
/// answers `invalid`. The preview checks its Attributes here too.
pub(crate) fn checked_definitions(
    mut definitions: Vec<WorkerAttributeDefinition>,
    invalid: fn() -> Failure,
) -> Answer<Vec<WorkerAttributeDefinition>> {
    let list = serde_json::to_value(&definitions).map_err(crate::Error::from)?;
    if !is_worker_attribute_configuration(&list) {
        return Err(match diagnose_attribute_hierarchy(&list) {
            Some(diagnosis) => Failure::new(diagnosis.code, &diagnosis.message),
            None => invalid(),
        });
    }
    for definition in &mut definitions {
        definition.name = definition.name.trim().to_owned();
        for answer in &mut definition.options {
            answer.value = answer.value.trim().to_owned();
        }
    }
    Ok(definitions)
}

#[cfg(test)]
#[path = "attributes_tests.rs"]
mod tests;
