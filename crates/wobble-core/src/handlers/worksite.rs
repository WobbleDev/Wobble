//! The worksite routes: read, create, delete, rename or retarget the Active Worksite, and
//! switch which Worksite is active.

use rusqlite::{Transaction, TransactionBehavior};
use serde::Serialize;
use serde_json::Value;

use crate::db::Db;
use crate::error::{Error, Result};
use crate::handle::Request;
use crate::handle::Response;
use crate::id::IdSource;
use crate::read_json_request::read_json_request;
use crate::request_worksite::{no_active_worksite_response, resolve_request_worksite};
use crate::router::{json_response, message_response, read_payload};
use crate::schema::{Worksite, WorksiteTemplateLocale};
use crate::serialization::is_committee_goal;
use crate::worksite_persistence::{
    count_worksite_workers, create_worksite_with_template, delete_worksite,
    resolve_active_worksite, save_worksite_committee_goal, save_worksite_name, select_worksite,
};

const PROVIDE_WORKSITE_FIELD_MESSAGE: &str =
    "Provide a worksite name or a committee coverage target.";
const WORKSITE_NAME_REQUIRED_MESSAGE: &str = "Worksite name is required.";
const COMMITTEE_TARGET_RETIRED_MESSAGE: &str =
    "committeeTarget is no longer accepted; send committeeGoal.";
const COMMITTEE_GOAL_MESSAGE: &str =
    "Committee coverage target must be a whole number from 1 to 100.";
const WORKSITE_ID_REQUIRED_MESSAGE: &str = "Worksite ID is required.";

/// Success body for `GET` and `DELETE /api/worksite`: the surviving Worksite, or null.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct WorksiteReply {
    worksite: Option<Worksite>,
}

/// Success body for `POST`, `PUT` and `PUT /api/worksite/active`: the saved Worksite.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct SavedWorksiteReply {
    worksite: Worksite,
}

/// One Worksite's Worker count.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct WorksiteCount {
    worksite_id: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    workers: i64,
}

/// Success body for `GET /api/worksite/counts`: one entry per Worksite, in list order.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WorksiteCountsReply {
    counts: Vec<WorksiteCount>,
}

/// `GET /api/worksite/counts`: every Worksite's Worker count from one grouped query.
pub(crate) fn get_worksite_counts(db: &Db) -> Result<Response> {
    let counts = count_worksite_workers(db.conn())?
        .into_iter()
        .map(|count| WorksiteCount {
            worksite_id: count.worksite_id,
            workers: count.workers,
        })
        .collect();

    Ok(json_response(
        200,
        serde_json::to_value(WorksiteCountsReply { counts })?,
    ))
}

/// `GET /api/worksite` (src/routes/api/worksite/+server.ts:14-15).
pub(crate) fn get_worksite(db: &Db, request: &Request) -> Result<Response> {
    let worksite = resolve_request_worksite(db.conn(), request)?;

    Ok(json_response(
        200,
        serde_json::to_value(WorksiteReply { worksite })?,
    ))
}

/// The creation template a POST may request. A bodyless or empty-object request keeps
/// the legacy English template; malformed JSON, a non-object body, an unsupported value
/// or an unknown member is a 400 that creates nothing.
fn creation_template(request: &Request) -> std::result::Result<WorksiteTemplateLocale, Response> {
    let Some(body) = request.body.as_deref() else {
        return Ok(WorksiteTemplateLocale::En);
    };
    if body.trim().is_empty() {
        return Ok(WorksiteTemplateLocale::En);
    }

    let payload = match read_json_request(body) {
        Ok(payload) => payload,
        Err(Error::Message(message)) => return Err(message_response(400, &message)),
        Err(error) => return Err(message_response(500, &error.to_string())),
    };
    let Value::Object(fields) = &payload else {
        return Err(message_response(
            400,
            "The worksite request body must be an object.",
        ));
    };

    let mut locale = WorksiteTemplateLocale::En;
    for (key, value) in fields {
        if key != "templateLocale" {
            return Err(message_response(
                400,
                &format!("Unknown worksite creation field \"{key}\"."),
            ));
        }
        locale = value
            .as_str()
            .and_then(WorksiteTemplateLocale::parse)
            .ok_or_else(|| message_response(400, "templateLocale must be \"en\" or \"es-419\"."))?;
    }

    Ok(locale)
}

/// `POST /api/worksite` (src/routes/api/worksite/+server.ts:17), now with the optional
/// creation template. Validation happens before the transaction, so a bad payload cannot
/// leave a partial Worksite.
pub(crate) fn post_worksite(
    db: &Db,
    request: &Request,
    id_source: &impl IdSource,
) -> Result<Response> {
    let locale = match creation_template(request) {
        Ok(locale) => locale,
        Err(response) => return Ok(response),
    };
    let worksite = create_worksite_with_template(db.conn(), id_source, locale)?;

    Ok(json_response(
        201,
        serde_json::to_value(SavedWorksiteReply { worksite })?,
    ))
}

/// `DELETE /api/worksite` (src/routes/api/worksite/+server.ts:19-26). The reply
/// carries the surviving Worksite, or null when the last one went away.
pub(crate) fn delete_worksite_route(db: &Db, request: &Request) -> Result<Response> {
    let Some(active) = resolve_request_worksite(db.conn(), request)? else {
        return Ok(no_active_worksite_response());
    };
    if !delete_worksite(db.conn(), &active.id)? {
        return Ok(no_active_worksite_response());
    }

    let survivor = resolve_active_worksite(db.conn(), None)?;
    Ok(json_response(
        200,
        serde_json::to_value(WorksiteReply { worksite: survivor })?,
    ))
}

/// `PUT /api/worksite` (src/routes/api/worksite/+server.ts:28-73).
pub(crate) fn put_worksite(db: &Db, request: &Request) -> Result<Response> {
    let payload = match read_payload(request) {
        Ok(payload) => payload,
        Err(response) => return Ok(response),
    };

    let Some(active) = resolve_request_worksite(db.conn(), request)? else {
        return Ok(no_active_worksite_response());
    };

    // JS `typeof payload === 'object' && payload !== null` lets an array through;
    // the field checks below then find no keys and reject it the same way.
    if !payload.is_object() && !payload.is_array() {
        return Ok(message_response(400, PROVIDE_WORKSITE_FIELD_MESSAGE));
    }

    let has_name = payload.get("name").is_some();
    // The old wire name was retired with schema v27; a request that still carries it is refused
    // rather than read as the goal.
    if payload.get("committeeTarget").is_some() {
        return Ok(message_response(400, COMMITTEE_TARGET_RETIRED_MESSAGE));
    }
    let committee_goal = payload.get("committeeGoal");
    if !has_name && committee_goal.is_none() {
        return Ok(message_response(400, PROVIDE_WORKSITE_FIELD_MESSAGE));
    }

    // A missing or non-string name counts as empty, so one message covers all three.
    let name = if has_name {
        payload
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
    } else {
        ""
    };
    if has_name && name.is_empty() {
        return Ok(message_response(400, WORKSITE_NAME_REQUIRED_MESSAGE));
    }

    // Both fields are validated before either is written, exactly as the TS does.
    let target = match committee_goal {
        Some(target) => {
            if !is_committee_goal(target) {
                return Ok(message_response(400, COMMITTEE_GOAL_MESSAGE));
            }
            // D-g: an integer binds directly; an integer-valued float such as 5.0
            // converts to 5, which SQLite's INTEGER affinity then stores as 5.
            match target
                .as_i64()
                .or_else(|| target.as_f64().map(|number| number as i64))
            {
                Some(target) => Some(target),
                None => return Ok(message_response(400, COMMITTEE_GOAL_MESSAGE)),
            }
        }
        None => None,
    };

    // Name and goal are written together or not at all: a failure on the second must not leave
    // the first saved behind a 500.
    let transaction = Transaction::new_unchecked(db.conn(), TransactionBehavior::Deferred)?;
    let mut updated = active.clone();
    if has_name {
        updated = save_worksite_name(&transaction, &updated, name)?;
    }
    if let Some(target) = target {
        updated = save_worksite_committee_goal(&transaction, &updated, target)?;
    }
    crate::sync::capture::capture_worksite_mutation(&transaction, &updated.id, |crdt| {
        if updated.name != active.name {
            crdt.set_worksite_name(&updated.name)?;
        }
        if updated.committee_goal != active.committee_goal {
            crdt.set_committee_goal(updated.committee_goal)?;
        }
        Ok(())
    })?;
    transaction.commit()?;

    Ok(json_response(
        200,
        serde_json::to_value(SavedWorksiteReply { worksite: updated })?,
    ))
}

/// `PUT /api/worksite/active` (src/routes/api/worksite/active/+server.ts:7-24).
pub(crate) fn put_active_worksite(db: &Db, request: &Request) -> Result<Response> {
    let payload = match read_payload(request) {
        Ok(payload) => payload,
        Err(response) => return Ok(response),
    };

    let requested = payload
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty());
    let Some(id) = requested else {
        return Ok(message_response(400, WORKSITE_ID_REQUIRED_MESSAGE));
    };

    let Some(worksite) = select_worksite(db.conn(), id)? else {
        return Ok(message_response(
            404,
            &format!("Worksite \"{id}\" does not exist."),
        ));
    };

    // Switching Worksites ends the remembered merge; naming the current one does not.
    if db
        .merge_snapshot()
        .is_some_and(|snapshot| snapshot.worksite_id() != worksite.id)
    {
        db.set_merge_snapshot(None);
    }

    Ok(json_response(
        200,
        serde_json::to_value(SavedWorksiteReply { worksite })?,
    ))
}

#[cfg(test)]
#[path = "worksite_tests.rs"]
mod tests;
