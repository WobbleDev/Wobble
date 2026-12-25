//! The Worker actions: create (one, named, or an imported batch), save, edit one field,
//! change several at once, and delete.

use std::collections::HashSet;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::actions::{Answer, Ctx, Failure};
use crate::assembly::{Worker, WorkerNote};
use crate::attribute_persistence::{default_attribute_values, get_worker_attributes};
use crate::domain::assessment::AssessmentOption;
use crate::domain::worker_text::{is_worker_name, WorkerTextField};
use crate::edits;
use crate::id::IdSource;
use crate::operations::workers::edit::{edit_worker as apply_worker_edit, WorkerEdit};
use crate::schema::Worksite;
use crate::service::{
    self, attribute_definition_values, ImportOutcome, ImportRow, WorkerAgitationResult,
    WorkerCreateResult, WorkerImportContact, WorkerLanguageResult, WorkerRelationshipResult,
    WorkerUpdate, WorkerUpdateResult,
};
use crate::worker_request::{
    normalize_worker_update, validate_agitation_ids, validate_attribute_value,
    validate_language_ids, validate_non_empty_id, validate_note_text, validate_text_field,
};

const CONTACT_NAME_REQUIRED_MESSAGE: &str = "Contact name is required.";
const INVALID_IMPORT_MESSAGE: &str =
    "Import must include at least one contact, and every contact must have a name.";
const INVALID_RELATIONSHIPS_MESSAGE: &str =
    "Relationships must reference existing workers and cannot include this worker.";
const INVALID_UPDATED_RELATIONSHIPS_MESSAGE: &str =
    "Relationships must reference other existing workers and cannot include this worker.";
const RELATIONSHIP_EXISTS_MESSAGE: &str = "These workers are already related.";
const RELATIONSHIP_NOT_FOUND_MESSAGE: &str = "These workers are not related.";
const INVALID_NOTE_CHANGE_MESSAGE: &str = "Request must include a valid note change.";
const INVALID_AGITATION_CHANGE_MESSAGE: &str = "Request must include a valid agitation change.";
const INVALID_RELATIONSHIP_CHANGE_MESSAGE: &str =
    "Request must include a valid relationship change.";
const WORKER_NOT_FOUND_MESSAGE: &str = "Worker not found.";

fn invalid_worker(message: &str) -> Failure {
    Failure::new("invalid_worker", message)
}

fn worker_not_found() -> Failure {
    Failure::new("worker_not_found", WORKER_NOT_FOUND_MESSAGE)
}

fn no_active_worksite() -> Failure {
    Failure::new("no_active_worksite", "There is no Active Worksite.")
}

/// The Worksite a save works on; `actions.rs` has already refused a save without one.
fn active<'a>(ctx: &'a Ctx) -> Answer<&'a Worksite> {
    ctx.worksite.as_ref().ok_or_else(no_active_worksite)
}

/// Input for `createWorker`. When all optional fields are omitted, creates an Unassessed
/// Worker with empty defaults for every configured Attribute.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct CreateWorker {
    pub name: String,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub email: Option<String>,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub phone: Option<String>,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub assessment: Option<AssessmentOption>,
    #[serde(default)]
    #[cfg_attr(
        feature = "ts",
        ts(optional, type = "Record<string, string | Array<string>>")
    )]
    pub attributes: Option<Map<String, Value>>,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub agitations: Option<Vec<String>>,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub languages: Option<Vec<String>>,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub relationships: Option<Vec<String>>,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub notes: Option<Vec<WorkerNote>>,
}

/// Input for `saveWorker`: replaces one Worker whole. No field is defaulted so leaving out
/// any text field is refused.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct SaveWorker {
    pub id: String,
    pub name: String,
    pub email: String,
    pub phone: String,
    pub assessment: AssessmentOption,
    #[cfg_attr(feature = "ts", ts(type = "Record<string, string | Array<string>>"))]
    pub attributes: Map<String, Value>,
    pub agitations: Vec<String>,
    pub languages: Vec<String>,
    pub relationships: Vec<String>,
    pub notes: Vec<WorkerNote>,
}

/// One change to a Worker, used by `editWorker` and `changeWorkers`.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) enum WorkerChange {
    Text {
        field: WorkerTextField,
        value: String,
    },
    Assessment {
        value: AssessmentOption,
    },
    Attribute {
        #[serde(rename = "attributeId")]
        attribute_id: String,
        #[cfg_attr(feature = "ts", ts(type = "string | Array<string>"))]
        value: Value,
    },
    Languages {
        value: Vec<String>,
    },
    Agitations {
        value: Vec<String>,
    },
    AssignAgitation {
        #[serde(rename = "agitationId")]
        agitation_id: String,
    },
    UnassignAgitation {
        #[serde(rename = "agitationId")]
        agitation_id: String,
    },
    AddNote {
        text: String,
    },
    EditNote {
        #[serde(rename = "noteId")]
        note_id: String,
        text: String,
    },
    DeleteNote {
        #[serde(rename = "noteId")]
        note_id: String,
    },
    AddRelationship {
        #[serde(rename = "otherWorkerId")]
        other_worker_id: String,
    },
    RemoveRelationship {
        #[serde(rename = "otherWorkerId")]
        other_worker_id: String,
    },
}

/// Input for `editWorker`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct EditWorker {
    pub id: String,
    pub change: WorkerChange,
}

/// One item of a `changeWorkers` batch.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) enum WorkerBatchChange {
    Edit { id: String, change: WorkerChange },
    Delete { id: String },
}

/// Input for `changeWorkers`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ChangeWorkers {
    pub changes: Vec<WorkerBatchChange>,
}

/// Input for `deleteWorker`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct DeleteWorker {
    pub id: String,
}

/// One contact row of an `importWorkers` batch.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ImportWorkerRow {
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub row: Option<u32>,
    pub name: String,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub email: Option<String>,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub phone: Option<String>,
    #[serde(default)]
    #[cfg_attr(
        feature = "ts",
        ts(optional, type = "Record<string, string | Array<string>>")
    )]
    pub attributes: Option<Map<String, Value>>,
}

/// Input for `importWorkers`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ImportWorkers {
    pub contacts: Vec<ImportWorkerRow>,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub attribute_ids: Option<Vec<String>>,
}

/// One created Worker of an import, against the CSV row it came from.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ImportedRow {
    row: u32,
    id: String,
}

/// `{imported, created}` for a finished contact import: the count, and every created id
/// with its source row number, in request order.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ImportReply {
    imported: usize,
    created: Vec<ImportedRow>,
}

fn create_result(result: WorkerCreateResult) -> Answer<Worker> {
    match result {
        WorkerCreateResult::Created { worker } => Ok(*worker),
        WorkerCreateResult::NoActiveWorksite => Err(no_active_worksite()),
        WorkerCreateResult::InvalidRelationships => Err(Failure::new(
            "relationship_unknown_worker",
            INVALID_RELATIONSHIPS_MESSAGE,
        )),
        WorkerCreateResult::InvalidAgitations { message }
        | WorkerCreateResult::InvalidLanguages { message } => {
            Err(Failure::new("vocabulary_other_worksite", &message))
        }
    }
}

pub(crate) fn create_worker(ctx: &Ctx, input: CreateWorker) -> Answer<Worker> {
    let worksite = active(ctx)?;
    let name_only = input.email.is_none()
        && input.phone.is_none()
        && input.assessment.is_none()
        && input.attributes.is_none()
        && input.agitations.is_none()
        && input.languages.is_none()
        && input.relationships.is_none()
        && input.notes.is_none();

    if name_only {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(invalid_worker(CONTACT_NAME_REQUIRED_MESSAGE));
        }
        return create_result(service::create_named_worker(
            ctx.db.conn(),
            worksite,
            name,
            &ctx.ids,
        )?);
    }

    let attributes = get_worker_attributes(ctx.db.conn(), &Some(worksite.clone()))?;
    let definition_values = attribute_definition_values(&attributes)?;
    let attributes_value = match input.attributes {
        Some(map) => Value::Object(map),
        None => default_attribute_values(&attributes),
    };
    let notes =
        serde_json::to_value(input.notes.unwrap_or_default()).map_err(crate::Error::from)?;
    let update = WorkerUpdate {
        name: input.name,
        email: input.email.unwrap_or_default(),
        phone: input.phone.unwrap_or_default(),
        assessment: input
            .assessment
            .unwrap_or(AssessmentOption::Unassessed)
            .as_str()
            .to_owned(),
        attributes: attributes_value,
        agitations: input.agitations.unwrap_or_default(),
        languages: input.languages.unwrap_or_default(),
        relationships: input.relationships.unwrap_or_default(),
        notes,
    };
    let update = normalize_worker_update(update, &definition_values).map_err(invalid_worker)?;
    if update.name.is_empty() {
        return Err(invalid_worker(CONTACT_NAME_REQUIRED_MESSAGE));
    }

    create_result(service::create_worker(
        ctx.db.conn(),
        Some(worksite),
        &update,
        &attributes,
        &ctx.ids,
    )?)
}

pub(crate) fn save_worker(ctx: &Ctx, input: SaveWorker) -> Answer<Worker> {
    let worksite = active(ctx)?;
    let attributes = get_worker_attributes(ctx.db.conn(), &Some(worksite.clone()))?;
    let definition_values = attribute_definition_values(&attributes)?;
    let notes = serde_json::to_value(input.notes).map_err(crate::Error::from)?;
    let update = WorkerUpdate {
        name: input.name,
        email: input.email,
        phone: input.phone,
        assessment: input.assessment.as_str().to_owned(),
        attributes: Value::Object(input.attributes),
        agitations: input.agitations,
        languages: input.languages,
        relationships: input.relationships,
        notes,
    };
    let update = normalize_worker_update(update, &definition_values).map_err(invalid_worker)?;

    match service::update_worker(
        ctx.db.conn(),
        Some(worksite),
        &input.id,
        &update,
        &attributes,
    )? {
        WorkerUpdateResult::Updated { worker } => Ok(*worker),
        WorkerUpdateResult::NotFound => Err(worker_not_found()),
        WorkerUpdateResult::InvalidRelationships => Err(Failure::new(
            "relationship_unknown_worker",
            INVALID_UPDATED_RELATIONSHIPS_MESSAGE,
        )),
        WorkerUpdateResult::InvalidAgitations { message }
        | WorkerUpdateResult::InvalidLanguages { message } => {
            Err(Failure::new("vocabulary_other_worksite", &message))
        }
    }
}

fn agitation_result(result: WorkerAgitationResult) -> Answer<Worker> {
    match result {
        WorkerAgitationResult::Updated { worker } => Ok(*worker),
        WorkerAgitationResult::NotFound => Err(worker_not_found()),
        WorkerAgitationResult::InvalidAgitations { message } => {
            Err(Failure::new("vocabulary_other_worksite", &message))
        }
    }
}

fn language_result(result: WorkerLanguageResult) -> Answer<Worker> {
    match result {
        WorkerLanguageResult::Updated { worker } => Ok(*worker),
        WorkerLanguageResult::NotFound => Err(worker_not_found()),
        WorkerLanguageResult::InvalidLanguages { message } => {
            Err(Failure::new("vocabulary_other_worksite", &message))
        }
    }
}

fn relationship_result(result: WorkerRelationshipResult) -> Answer<Worker> {
    match result {
        WorkerRelationshipResult::Updated { worker } => Ok(*worker),
        WorkerRelationshipResult::NotFound => Err(worker_not_found()),
        WorkerRelationshipResult::InvalidOtherWorker => Err(Failure::new(
            "relationship_unknown_worker",
            INVALID_UPDATED_RELATIONSHIPS_MESSAGE,
        )),
        WorkerRelationshipResult::AlreadyRelated => Err(Failure::new(
            "relationship_already_exists",
            RELATIONSHIP_EXISTS_MESSAGE,
        )),
        WorkerRelationshipResult::NotRelated => Err(Failure::new(
            "relationship_not_found",
            RELATIONSHIP_NOT_FOUND_MESSAGE,
        )),
    }
}

fn apply_change(
    conn: &Connection,
    worksite: &Worksite,
    worker_id: &str,
    change: WorkerChange,
    ids: &impl IdSource,
) -> Answer<Worker> {
    match change {
        WorkerChange::Text { field, value } => {
            let value = validate_text_field(field, &value).map_err(invalid_worker)?;
            let edit = WorkerEdit::Text { field, value };
            apply_worker_edit(conn, worksite, worker_id, &edit)?.ok_or_else(worker_not_found)
        }
        WorkerChange::Assessment { value } => {
            let edit = WorkerEdit::Assessment(value);
            apply_worker_edit(conn, worksite, worker_id, &edit)?.ok_or_else(worker_not_found)
        }
        WorkerChange::Attribute {
            attribute_id,
            value,
        } => {
            let attributes = get_worker_attributes(conn, &Some(worksite.clone()))?;
            let definition_values = attribute_definition_values(&attributes)?;
            validate_attribute_value(&attribute_id, &value, &definition_values)
                .map_err(|message| invalid_worker(&message))?;
            service::update_worker_attribute(
                conn,
                Some(worksite),
                worker_id,
                &attribute_id,
                &value,
            )?
            .ok_or_else(worker_not_found)
        }
        WorkerChange::Languages { value } => {
            validate_language_ids(&value).map_err(invalid_worker)?;
            language_result(service::update_worker_languages(
                conn,
                Some(worksite),
                worker_id,
                &value,
            )?)
        }
        WorkerChange::Agitations { value } => {
            validate_agitation_ids(&value).map_err(invalid_worker)?;
            agitation_result(service::update_worker_agitations(
                conn,
                Some(worksite),
                worker_id,
                &value,
            )?)
        }
        WorkerChange::AssignAgitation { agitation_id } => {
            let agitation_id =
                validate_non_empty_id(&agitation_id, INVALID_AGITATION_CHANGE_MESSAGE)
                    .map_err(invalid_worker)?;
            agitation_result(service::assign_worker_agitation(
                conn,
                Some(worksite),
                worker_id,
                agitation_id,
            )?)
        }
        WorkerChange::UnassignAgitation { agitation_id } => {
            let agitation_id =
                validate_non_empty_id(&agitation_id, INVALID_AGITATION_CHANGE_MESSAGE)
                    .map_err(invalid_worker)?;
            agitation_result(service::unassign_worker_agitation(
                conn,
                Some(worksite),
                worker_id,
                agitation_id,
            )?)
        }
        WorkerChange::AddNote { text } => {
            let text = validate_note_text(&text).map_err(invalid_worker)?;
            service::add_worker_note(conn, Some(worksite), worker_id, &text, ids)?
                .ok_or_else(worker_not_found)
        }
        WorkerChange::EditNote { note_id, text } => {
            let note_id = validate_non_empty_id(&note_id, INVALID_NOTE_CHANGE_MESSAGE)
                .map_err(invalid_worker)?;
            let text = validate_note_text(&text).map_err(invalid_worker)?;
            service::edit_worker_note(
                conn,
                Some(worksite),
                worker_id,
                &json!({ "id": note_id, "text": text }),
            )?
            .ok_or_else(worker_not_found)
        }
        WorkerChange::DeleteNote { note_id } => {
            let note_id = validate_non_empty_id(&note_id, INVALID_NOTE_CHANGE_MESSAGE)
                .map_err(invalid_worker)?;
            service::delete_worker_note(conn, Some(worksite), worker_id, note_id)?
                .ok_or_else(worker_not_found)
        }
        WorkerChange::AddRelationship { other_worker_id } => {
            let other_worker_id =
                validate_non_empty_id(&other_worker_id, INVALID_RELATIONSHIP_CHANGE_MESSAGE)
                    .map_err(invalid_worker)?;
            relationship_result(service::add_worker_relationship(
                conn,
                Some(worksite),
                worker_id,
                other_worker_id,
            )?)
        }
        WorkerChange::RemoveRelationship { other_worker_id } => {
            let other_worker_id =
                validate_non_empty_id(&other_worker_id, INVALID_RELATIONSHIP_CHANGE_MESSAGE)
                    .map_err(invalid_worker)?;
            relationship_result(service::remove_worker_relationship(
                conn,
                Some(worksite),
                worker_id,
                other_worker_id,
            )?)
        }
    }
}

pub(crate) fn edit_worker(ctx: &Ctx, input: EditWorker) -> Answer<Worker> {
    let worksite = active(ctx)?;
    apply_change(ctx.db.conn(), worksite, &input.id, input.change, &ctx.ids)
}

pub(crate) fn delete_worker(ctx: &Ctx, input: DeleteWorker) -> Answer<String> {
    let worksite = active(ctx)?;
    if !service::delete_worker(ctx.db.conn(), Some(worksite), &input.id)? {
        return Err(worker_not_found());
    }
    Ok(input.id)
}

pub(crate) fn change_workers(ctx: &Ctx, input: ChangeWorkers) -> Answer<()> {
    let worksite = active(ctx)?;
    for entry in input.changes {
        // Undo restores or keeps each Worker on its own.
        edits::part(ctx.db.conn())?;
        match entry {
            WorkerBatchChange::Delete { id } => {
                if !service::delete_worker(ctx.db.conn(), Some(worksite), &id)? {
                    return Err(worker_not_found());
                }
            }
            WorkerBatchChange::Edit { id, change } => {
                apply_change(ctx.db.conn(), worksite, &id, change, &ctx.ids)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn import_workers(ctx: &Ctx, input: ImportWorkers) -> Answer<ImportReply> {
    let worksite = active(ctx)?;
    if input.contacts.is_empty() {
        return Err(invalid_worker(INVALID_IMPORT_MESSAGE));
    }

    let mut seen_rows = HashSet::with_capacity(input.contacts.len());
    let mut rows = Vec::with_capacity(input.contacts.len());
    for (index, contact) in input.contacts.into_iter().enumerate() {
        if !is_worker_name(&contact.name) {
            return Err(invalid_worker(INVALID_IMPORT_MESSAGE));
        }
        let row = match contact.row {
            None => u32::try_from(index + 1).unwrap_or(u32::MAX),
            Some(n) if n >= 1 => n,
            Some(_) => return Err(invalid_worker(INVALID_IMPORT_MESSAGE)),
        };
        if !seen_rows.insert(row) {
            return Err(invalid_worker(INVALID_IMPORT_MESSAGE));
        }
        rows.push(ImportRow {
            row,
            attributes: contact.attributes.unwrap_or_default(),
            contact: WorkerImportContact {
                name: contact.name,
                email: contact.email,
                phone: contact.phone,
            },
        });
    }

    match service::import_reviewed_rows(
        ctx.db.conn(),
        worksite,
        &rows,
        input.attribute_ids.as_deref(),
        &ctx.ids,
    )? {
        ImportOutcome::Created(created) => Ok(ImportReply {
            imported: created.len(),
            created: created
                .into_iter()
                .map(|(row, id)| ImportedRow { row, id })
                .collect(),
        }),
        ImportOutcome::StaleVocabulary => Err(Failure::new(
            "import_stale_vocabulary",
            "The Attributes changed after the review.",
        )),
        ImportOutcome::NoWorksite => Err(no_active_worksite()),
    }
}

#[cfg(test)]
#[path = "workers_tests.rs"]
mod tests;
