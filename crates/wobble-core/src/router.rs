//! What is left of the web-style layer. Every action goes through [`crate::actions`], so no
//! address answers anything.

use serde_json::{json, Value};

use crate::handle::Response;

/// The answer to every address.
pub(crate) fn not_implemented() -> Response {
    json_response(501, json!({ "message": "Not implemented." }))
}

/// A status plus a canonical JSON body, with no headers.
pub(crate) fn json_response(status: u16, body: Value) -> Response {
    Response {
        status,
        headers: Vec::new(),
        body,
    }
}

/// An error body with the stable code the UI maps to its own words.
pub(crate) fn coded_message_response(status: u16, code: &str, message: &str) -> Response {
    json_response(status, json!({ "message": message, "code": code }))
}
