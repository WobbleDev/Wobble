//! The attributes route: save a Worksite's whole Worker Attribute configuration.

use serde::Serialize;
use serde_json::Value;

use crate::attribute_migration::{StoredAnswer, WorkerAttributeDefinition};
use crate::attribute_persistence::replace_worker_attributes_in;
use crate::configuration_resolution::{
    decode_configuration_resolutions, save_attributes_with_resolutions, ResolutionSaveOutcome,
};
use crate::db::Db;
use crate::error::Result;
use crate::handle::{Request, Response};
use crate::handlers::configuration::coded_configuration_refusal;
use crate::id::IdSource;
use crate::request_worksite::{
    no_active_worksite_response, request_locale, resolve_request_worksite,
};
use crate::router::{json_response, message_response, read_payload};
use crate::serialization::{diagnose_attribute_hierarchy, is_worker_attribute_configuration};

const INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE: &str =
    "Request must contain valid attribute definitions.";

/// `PUT /api/attributes` success body: the stored Attribute configuration.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AttributesReply {
    attributes: Vec<WorkerAttributeDefinition>,
}

/// `PUT /api/attributes` (src/routes/api/attributes/+server.ts:7-31). The Active
/// Worksite is resolved *before* the body is read, unlike the worksite and settings
/// PUTs; a failed replace is an uncaught throw, so `dispatch` answers 500.
pub(crate) fn put_attributes(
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

    // Two Save shapes share this route. The definitions array alone is the current path
    // for ordinary Configuration edits (a rename, reorder or added answer) and cannot
    // resolve a lossy change, so it keeps every refusal. A change that needs explicit
    // resolutions instead sends the preview base and one resolution per affected holder;
    // that Save is atomic and rechecks the base before writing. Removing the array shape
    // would force every ordinary edit through a preview first, so ticket 28 retains it.
    if payload.is_array() {
        if !is_worker_attribute_configuration(&payload) {
            // The legacy array Save keeps its recorded generic refusal for a repeated name
            // (frozen replay fixture); the preview and resolution Save name it with a code.
            if diagnose_attribute_hierarchy(&payload)
                .is_some_and(|diagnosis| diagnosis.code == "configuration_attribute_name_exists")
            {
                return Ok(message_response(400, INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE));
            }
            return Ok(hierarchy_refusal(&payload));
        }

        let definitions = decode_attribute_definitions(&payload);

        let attributes = match replace_worker_attributes_in(
            request_locale(request),
            db.conn(),
            &active,
            &definitions,
            id_source,
        ) {
            Ok(attributes) => attributes,
            Err(error) => match coded_configuration_refusal(&error) {
                Some(response) => return Ok(response),
                None => return Err(error),
            },
        };

        return Ok(json_response(
            200,
            serde_json::to_value(AttributesReply { attributes })?,
        ));
    }

    let Some(object) = payload.as_object() else {
        return Ok(message_response(400, INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE));
    };
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "attributes" | "base" | "resolutions"))
    {
        return Ok(message_response(400, INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE));
    }
    let (Some(attributes), Some(base), Some(resolutions)) = (
        object.get("attributes"),
        object.get("base").and_then(Value::as_str),
        object.get("resolutions"),
    ) else {
        return Ok(message_response(400, INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE));
    };
    if !is_worker_attribute_configuration(attributes) {
        return Ok(hierarchy_refusal(attributes));
    }
    if base.trim().is_empty() || decode_configuration_resolutions(resolutions).is_none() {
        return Ok(message_response(400, INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE));
    }

    let definitions = decode_attribute_definitions(attributes);
    let resolutions = decode_configuration_resolutions(resolutions)
        .expect("the resolutions body was just proved decodable");
    match save_attributes_with_resolutions(
        request_locale(request),
        db.conn(),
        &active,
        &definitions,
        &resolutions,
        base,
        id_source,
    )? {
        ResolutionSaveOutcome::Saved { attributes } => Ok(json_response(
            200,
            serde_json::to_value(AttributesReply { attributes })?,
        )),
        ResolutionSaveOutcome::Refused(refusal) => Ok(crate::router::coded_message_response(
            refusal.status,
            refusal.code,
            &refusal.message,
        )),
    }
}

/// A refused definition list: a diagnosable hierarchy problem answers its own stable
/// code, so the client can tell a sibling clash from malformed JSON; every other shape
/// problem keeps the shared generic 400.
fn hierarchy_refusal(payload: &Value) -> Response {
    match diagnose_attribute_hierarchy(payload) {
        Some(diagnosis) => {
            crate::router::coded_message_response(400, diagnosis.code, &diagnosis.message)
        }
        None => message_response(400, INVALID_ATTRIBUTE_DEFINITIONS_MESSAGE),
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
