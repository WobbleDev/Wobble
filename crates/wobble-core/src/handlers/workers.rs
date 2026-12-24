//! The Worker routes: create (one, named, or an imported batch), replace, patch and delete,
//! one Worker or several at once.
//! Each handler reads the body, hands it to the service, and maps the outcome to a response.

use serde::Serialize;
use serde_json::{json, Value};

use crate::assembly::Worker;
use crate::db::Db;
use crate::edits;
use crate::error::Result;
use crate::handle::{Request, Response};
use crate::id::IdSource;
use crate::request_worksite::{no_active_worksite_response, resolve_request_worksite};
use crate::router::{coded_message_response, json_response, read_payload};
use crate::schema::Worksite;
use crate::service::{
    create_named_worker, create_worker_from_payload, delete_worker, import_workers_from_payload,
    patch_worker_from_payload, update_worker_from_payload, ImportOutcome, PayloadOutcome,
    WorkerCreateResult, WorkerPatchOutcome, WorkerUpdateResult,
};

const CONTACT_NAME_REQUIRED_MESSAGE: &str = "Contact name is required.";
/// `POST /api/workers` (src/routes/api/workers/+server.ts:30-35).
const INVALID_RELATIONSHIPS_MESSAGE: &str =
    "Relationships must reference existing workers and cannot include this worker.";
/// `PUT /api/workers/{id}` (src/routes/api/workers/[id]/+server.ts:91-99) — the two
/// routes' messages differ by this "other", and the fixtures pin both.
const INVALID_UPDATED_RELATIONSHIPS_MESSAGE: &str =
    "Relationships must reference other existing workers and cannot include this worker.";
/// `PATCH /api/workers/{id}` with `field: "relationships"` — the per-pair add and remove
/// actions. The route's error copy belongs to the UI (ADR-0024), so these are diagnostic.
const RELATIONSHIP_EXISTS_MESSAGE: &str = "These workers are already related.";
const RELATIONSHIP_NOT_FOUND_MESSAGE: &str = "These workers are not related.";
const INVALID_BATCH_MESSAGE: &str = "Request must include patches, each with a Worker id.";
const WORKER_NOT_FOUND_MESSAGE: &str = "Worker not found.";

/// The 400 a refused Worker body answers.
fn invalid_worker_response(message: &str) -> Response {
    coded_message_response(400, "invalid_worker", message)
}

/// `{worker}` for a Worker that was just changed.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct WorkerReply {
    worker: Worker,
}

/// `{workerId}` for a Worker that was just deleted.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkerDeletedReply {
    worker_id: String,
}

/// One created Worker of an import, against the CSV row it came from.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct ImportedRow {
    row: u32,
    id: String,
}

/// `{imported, created}` for a finished contact import: the count, and every created id
/// with its source row number, in request order.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct ImportReply {
    imported: usize,
    created: Vec<ImportedRow>,
}

/// `{worker}` for a Worker that was just changed.
fn worker_response(status: u16, worker: Worker) -> Result<Response> {
    Ok(json_response(
        status,
        serde_json::to_value(WorkerReply { worker })?,
    ))
}

fn worker_not_found_response() -> Response {
    coded_message_response(404, "worker_not_found", WORKER_NOT_FOUND_MESSAGE)
}

/// `POST /api/workers` (src/routes/api/workers/+server.ts:61-74). The Active Worksite is
/// resolved before the body is read; an array body is a contact import, anything else is
/// one worker.
pub(crate) fn post_worker(
    db: &Db,
    request: &Request,
    id_source: &impl IdSource,
) -> Result<Response> {
    let Some(active) = resolve_request_worksite(db.conn(), request)? else {
        return Ok(no_active_worksite_response());
    };

    let payload = match read_payload(request) {
        Ok(payload) => payload,
        Err(response) => return Ok(response),
    };

    if payload.is_array() || is_reviewed_import(&payload) {
        return import_contact_batch(db, &active, &payload, id_source);
    }

    if is_name_only(&payload) {
        return create_named_worker_route(db, &active, &payload, id_source);
    }

    create_single_worker(db, &active, &payload, id_source)
}

/// True when the body is `{ "contacts": [...], ... }`: a reviewed import.
fn is_reviewed_import(payload: &Value) -> bool {
    payload.get("contacts").is_some_and(Value::is_array)
}

/// True when the body is exactly `{ "name": "…" }`: New Worker, which names a Worker and
/// nothing else.
fn is_name_only(payload: &Value) -> bool {
    let Some(object) = payload.as_object() else {
        return false;
    };

    object.len() == 1 && object.get("name").is_some_and(Value::is_string)
}

/// The create answers both create routes share.
fn create_result_response(result: WorkerCreateResult) -> Result<Response> {
    match result {
        WorkerCreateResult::Created { worker } => worker_response(201, *worker),
        // Unreachable through these routes (the Worksite was resolved above), and still
        // answered exactly as the TS branch does.
        WorkerCreateResult::NoActiveWorksite => Ok(no_active_worksite_response()),
        WorkerCreateResult::InvalidRelationships => Ok(coded_message_response(
            400,
            "relationship_unknown_worker",
            INVALID_RELATIONSHIPS_MESSAGE,
        )),
        WorkerCreateResult::InvalidAgitations { message }
        | WorkerCreateResult::InvalidLanguages { message } => Ok(coded_message_response(
            400,
            "vocabulary_other_worksite",
            &message,
        )),
    }
}

/// `POST /api/workers` with a name alone.
fn create_named_worker_route(
    db: &Db,
    active: &Worksite,
    payload: &Value,
    id_source: &impl IdSource,
) -> Result<Response> {
    let name = payload
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if name.is_empty() {
        return Ok(invalid_worker_response(CONTACT_NAME_REQUIRED_MESSAGE));
    }

    create_result_response(create_named_worker(db.conn(), active, name, id_source)?)
}

/// `createSingleWorker` (src/routes/api/workers/+server.ts:14-45).
fn create_single_worker(
    db: &Db,
    active: &Worksite,
    payload: &Value,
    id_source: &impl IdSource,
) -> Result<Response> {
    Ok(
        match create_worker_from_payload(db.conn(), active, payload, id_source)? {
            PayloadOutcome::Invalid { message } => invalid_worker_response(&message),
            PayloadOutcome::Done(result) => create_result_response(result)?,
        },
    )
}

/// `importContactBatch` (src/routes/api/workers/+server.ts:47-59).
fn import_contact_batch(
    db: &Db,
    active: &Worksite,
    payload: &Value,
    id_source: &impl IdSource,
) -> Result<Response> {
    Ok(
        match import_workers_from_payload(db.conn(), active, payload, id_source)? {
            PayloadOutcome::Invalid { message } => invalid_worker_response(&message),
            PayloadOutcome::Done(ImportOutcome::Created(created)) => json_response(
                200,
                serde_json::to_value(ImportReply {
                    imported: created.len(),
                    created: created
                        .into_iter()
                        .map(|(row, id)| ImportedRow { row, id })
                        .collect(),
                })?,
            ),
            PayloadOutcome::Done(ImportOutcome::StaleVocabulary) => coded_message_response(
                409,
                "import_stale_vocabulary",
                "The Attributes changed after the review.",
            ),
            PayloadOutcome::Done(ImportOutcome::NoWorksite) => no_active_worksite_response(),
        },
    )
}

/// `PUT /api/workers/{id}` (src/routes/api/workers/[id]/+server.ts:76-108). The body is
/// read before the Worksite is resolved, unlike the POST.
pub(crate) fn put_worker(db: &Db, request: &Request, worker_id: &str) -> Result<Response> {
    let payload = match read_payload(request) {
        Ok(payload) => payload,
        Err(response) => return Ok(response),
    };

    let worksite = resolve_request_worksite(db.conn(), request)?;

    Ok(
        match update_worker_from_payload(db.conn(), worksite.as_ref(), worker_id, &payload)? {
            PayloadOutcome::Invalid { message } => invalid_worker_response(&message),
            PayloadOutcome::Done(WorkerUpdateResult::Updated { worker }) => {
                worker_response(200, *worker)?
            }
            PayloadOutcome::Done(WorkerUpdateResult::NotFound) => worker_not_found_response(),
            PayloadOutcome::Done(WorkerUpdateResult::InvalidRelationships) => {
                coded_message_response(
                    400,
                    "relationship_unknown_worker",
                    INVALID_UPDATED_RELATIONSHIPS_MESSAGE,
                )
            }
            PayloadOutcome::Done(
                WorkerUpdateResult::InvalidAgitations { message }
                | WorkerUpdateResult::InvalidLanguages { message },
            ) => coded_message_response(400, "vocabulary_other_worksite", &message),
        },
    )
}

/// `PATCH /api/workers/{id}` (src/routes/api/workers/[id]/+server.ts:110-121), then
/// `dispatchWorkerPatch` (:22-66).
pub(crate) fn patch_worker(
    db: &Db,
    request: &Request,
    worker_id: &str,
    id_source: &impl IdSource,
) -> Result<Response> {
    let payload = match read_payload(request) {
        Ok(payload) => payload,
        Err(response) => return Ok(response),
    };

    let worksite = resolve_request_worksite(db.conn(), request)?;

    patch_reply(db, worksite.as_ref(), worker_id, &payload, id_source)
}

/// One Worker's patch and its reply, for [`patch_worker`] and [`post_batch`].
fn patch_reply(
    db: &Db,
    worksite: Option<&Worksite>,
    worker_id: &str,
    payload: &Value,
    id_source: &impl IdSource,
) -> Result<Response> {
    let outcome =
        match patch_worker_from_payload(db.conn(), worksite, worker_id, payload, id_source)? {
            PayloadOutcome::Invalid { message } => return Ok(invalid_worker_response(&message)),
            PayloadOutcome::Done(outcome) => outcome,
        };

    Ok(match outcome {
        WorkerPatchOutcome::Updated { worker } => worker_response(200, *worker)?,
        WorkerPatchOutcome::NotFound => worker_not_found_response(),
        WorkerPatchOutcome::InvalidVocabulary { message } => {
            coded_message_response(400, "vocabulary_other_worksite", &message)
        }
        WorkerPatchOutcome::InvalidOtherWorker => coded_message_response(
            400,
            "relationship_unknown_worker",
            INVALID_UPDATED_RELATIONSHIPS_MESSAGE,
        ),
        WorkerPatchOutcome::AlreadyRelated => coded_message_response(
            400,
            "relationship_already_exists",
            RELATIONSHIP_EXISTS_MESSAGE,
        ),
        WorkerPatchOutcome::NotRelated => coded_message_response(
            400,
            "relationship_not_found",
            RELATIONSHIP_NOT_FOUND_MESSAGE,
        ),
    })
}

/// `DELETE /api/workers/{id}` (src/routes/api/workers/[id]/+server.ts:68-74). No body is
/// read, and a missing Active Worksite is a 404 rather than a 409.
pub(crate) fn delete_worker_route(db: &Db, request: &Request, worker_id: &str) -> Result<Response> {
    let worksite = resolve_request_worksite(db.conn(), request)?;

    delete_reply(db, worksite.as_ref(), worker_id)
}

/// One Worker's deletion and its reply, for [`delete_worker_route`] and [`post_batch`].
fn delete_reply(db: &Db, worksite: Option<&Worksite>, worker_id: &str) -> Result<Response> {
    if !delete_worker(db.conn(), worksite, worker_id)? {
        return Ok(worker_not_found_response());
    }

    Ok(json_response(
        200,
        serde_json::to_value(WorkerDeletedReply {
            worker_id: worker_id.to_owned(),
        })?,
    ))
}

/// `POST /api/workers/batch {"patches": [...]}`: one change to each of several Workers. An
/// entry is what `PATCH` takes plus the Worker's `id`, or `{"id", "delete": true}`. The first
/// refused entry answers, and [`edits::save`] then saves none of them.
pub(crate) fn post_batch(
    db: &Db,
    request: &Request,
    id_source: &impl IdSource,
) -> Result<Response> {
    let mut payload = match read_payload(request) {
        Ok(payload) => payload,
        Err(response) => return Ok(response),
    };
    let Some(entries) = payload.get_mut("patches").and_then(Value::as_array_mut) else {
        return Ok(invalid_worker_response(INVALID_BATCH_MESSAGE));
    };

    let worksite = resolve_request_worksite(db.conn(), request)?;

    for entry in entries {
        let Some(Value::String(id)) = entry.as_object_mut().and_then(|e| e.remove("id")) else {
            return Ok(invalid_worker_response(INVALID_BATCH_MESSAGE));
        };
        // Undo restores or keeps each Worker on its own.
        edits::part(db.conn())?;
        let response = if entry.get("delete") == Some(&Value::Bool(true)) {
            delete_reply(db, worksite.as_ref(), &id)?
        } else {
            patch_reply(db, worksite.as_ref(), &id, entry, id_source)?
        };
        if response.status >= 300 {
            return Ok(response);
        }
    }

    Ok(json_response(200, json!({})))
}

#[cfg(test)]
#[path = "workers_tests.rs"]
mod tests;
