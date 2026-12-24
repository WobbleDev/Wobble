//! `POST /api/undo {"edit": n}`: puts back what one saved edit changed. The reply counts the
//! parts restored and kept: one part for each Worker of a bulk change, one for any other edit.

use serde_json::{json, Value};

use crate::db::Db;
use crate::edits::{self, Undone};
use crate::error::Result;
use crate::handle::{Request, Response};
use crate::request_worksite::request_locale;
use crate::router::{coded_message_response, json_response, message_response, read_payload};

pub(crate) fn post_undo(db: &Db, request: &Request) -> Result<Response> {
    let payload = match read_payload(request) {
        Ok(payload) => payload,
        Err(response) => return Ok(response),
    };
    let Some(id) = payload.get("edit").and_then(Value::as_u64) else {
        return Ok(message_response(
            400,
            "Request must include an edit number.",
        ));
    };
    Ok(match edits::undo(db, request_locale(request), id)? {
        Some(Undone { restored, kept }) => {
            json_response(200, json!({ "restored": restored, "kept": kept }))
        }
        None => coded_message_response(409, "undo_expired", "This edit can no longer be undone."),
    })
}
