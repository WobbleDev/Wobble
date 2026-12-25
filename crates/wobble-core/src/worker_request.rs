//! Worker domain validation: normalizes and checks typed Worker updates and changes.

use std::collections::HashSet;

use serde_json::Value;

use crate::attribute_migration::{WorkerAttributeDefinition, WorkerAttributeKind};
use crate::domain::attribute_text::{one_line, TEXT_ATTRIBUTE_MAX_CHARS};
use crate::domain::worker_text::is_worker_name;
pub use crate::domain::worker_text::WorkerTextField;
use crate::phone::{normalize_phone, phone_for_whole_record_update};
use crate::serialization::{
    is_worker_attribute_value, is_worker_attribute_values, is_worker_email, is_worker_notes,
};
use crate::service::WorkerUpdate;

/// Shared refusal for a whole-record create or save whose values fail domain checks.
pub const INVALID_WORKER_UPDATE_MESSAGE: &str =
    "Request must contain valid editable worker fields.";

/// Refusal for a Phone value the strict field edit cannot store.
const INVALID_PHONE_MESSAGE: &str = "Worker phone must be a 10-digit US or Canada number.";

/// True when every string is distinct.
fn has_unique_strings(items: &[String]) -> bool {
    let mut seen = HashSet::with_capacity(items.len());
    items.iter().all(|item| seen.insert(item.as_str()))
}

/// Validates and normalizes a whole-record Worker update against the Worksite's Attribute
/// definitions: checks Attributes, Agitations, Languages, Relationships and Notes, then trims
/// free-text fields and normalizes a clean Phone number while preserving legacy Phone text.
pub fn normalize_worker_update(
    mut update: WorkerUpdate,
    attributes: &[Value],
) -> Result<WorkerUpdate, &'static str> {
    if !is_worker_attribute_values(&update.attributes, attributes)
        || validate_agitation_ids(&update.agitations).is_err()
        || validate_language_ids(&update.languages).is_err()
        || !has_unique_strings(&update.relationships)
        || !is_worker_notes(&update.notes)
    {
        return Err(INVALID_WORKER_UPDATE_MESSAGE);
    }

    update.name = update.name.trim().to_owned();
    update.email = update.email.trim().to_owned();
    update.phone = phone_for_whole_record_update(&update.phone);
    Ok(update)
}

/// Makes one value of a save the line a text Attribute stores, and refuses one that is too
/// long. A value of another kind, or of the wrong shape, is left for the other checks.
pub fn tidy_attribute_text(
    attribute_id: &str,
    value: &mut Value,
    attributes: &[WorkerAttributeDefinition],
) -> crate::Result<()> {
    let is_text = attributes.iter().any(|attribute| {
        attribute.id == attribute_id && attribute.kind == WorkerAttributeKind::Text.as_str()
    });
    let Some(text) = value.as_str().filter(|_| is_text) else {
        return Ok(());
    };
    let line = one_line(text);
    if line.chars().count() > TEXT_ATTRIBUTE_MAX_CHARS {
        return Err(crate::Error::coded(
            "text_too_long",
            format!("A text field holds at most {TEXT_ATTRIBUTE_MAX_CHARS} characters."),
        ));
    }
    *value = Value::String(line);
    Ok(())
}

/// [`tidy_attribute_text`] over every value of a Worker.
pub fn tidy_attribute_texts(
    values: &mut Value,
    attributes: &[WorkerAttributeDefinition],
) -> crate::Result<()> {
    for (attribute_id, value) in values.as_object_mut().into_iter().flatten() {
        tidy_attribute_text(attribute_id, value, attributes)?;
    }
    Ok(())
}

/// Trims and validates one free-text field edit. Email may be emptied; Name may not be, and
/// Phone is empty or a 10-digit US/Canada number stored formatted.
pub fn validate_text_field(field: WorkerTextField, value: &str) -> Result<String, &'static str> {
    let text = value.trim();
    match field {
        WorkerTextField::Name if !is_worker_name(text) => Err("Worker name cannot be empty."),
        WorkerTextField::Email if !is_worker_email(text) => {
            Err("Worker email must look like an email address.")
        }
        WorkerTextField::Phone => normalize_phone(text).ok_or(INVALID_PHONE_MESSAGE),
        _ => Ok(text.to_owned()),
    }
}

/// Trims and validates Note text.
pub fn validate_note_text(text: &str) -> Result<String, &'static str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Err("A note needs text.")
    } else {
        Ok(trimmed.to_owned())
    }
}

/// Ensures an identifier carried by a field change is non-empty.
pub fn validate_non_empty_id<'a>(
    id: &'a str,
    message: &'static str,
) -> Result<&'a str, &'static str> {
    if id.is_empty() {
        Err(message)
    } else {
        Ok(id)
    }
}

/// Agitation ids must be non-empty and unique.
pub fn validate_agitation_ids(ids: &[String]) -> Result<(), &'static str> {
    if ids.iter().all(|id| !id.is_empty()) && has_unique_strings(ids) {
        Ok(())
    } else {
        Err("Invalid agitations value.")
    }
}

/// Language ids must be non-empty and unique.
pub fn validate_language_ids(ids: &[String]) -> Result<(), &'static str> {
    if ids.iter().all(|id| !id.is_empty()) && has_unique_strings(ids) {
        Ok(())
    } else {
        Err("Invalid languages value.")
    }
}

/// Validates a single Attribute value against the Worksite's Attribute definitions.
pub fn validate_attribute_value(
    attribute_id: &str,
    value: &Value,
    attributes: &[Value],
) -> Result<(), String> {
    let attribute = attributes
        .iter()
        .find(|candidate| candidate.get("id").and_then(Value::as_str) == Some(attribute_id));
    match attribute {
        Some(attribute) if is_worker_attribute_value(value, attribute) => Ok(()),
        _ => Err(format!(
            "Invalid value for worker attribute \"{attribute_id}\"."
        )),
    }
}

#[cfg(test)]
#[path = "worker_request_tests.rs"]
mod tests;
