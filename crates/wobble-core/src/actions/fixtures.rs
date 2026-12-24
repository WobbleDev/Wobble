//! For tests that build their data through `router::dispatch`: the same request, with the
//! Agitation and Language addresses answered by their actions.

use serde_json::{json, Value};

use super::{call, Call, Reply};
use crate::db::Db;
use crate::handle::{Request, Response};
use crate::id::IdSource;
use crate::request_worksite::ACTIVE_WORKSITE_HEADER_NAME;
use crate::router;

pub fn dispatch(db: &Db, request: &Request, ids: &impl IdSource) -> Response {
    let (list, one, add, save, get) = match request.path.as_str() {
        "/api/agitations" => (
            "agitations",
            "agitation",
            "addAgitation",
            "saveAgitations",
            "listAgitations",
        ),
        "/api/languages" => (
            "languages",
            "language",
            "addLanguage",
            "saveLanguages",
            "listLanguages",
        ),
        _ => return router::dispatch(db, request, ids),
    };
    let body: Value = request
        .body
        .as_deref()
        .and_then(|body| serde_json::from_str(body).ok())
        .unwrap_or_default();
    let worksite = request
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(ACTIVE_WORKSITE_HEADER_NAME))
        .map(|(_, value)| value.clone());
    let run = |action: &str, input: Value| {
        let call_it = Call {
            action: action.to_owned(),
            input,
            worksite: worksite.clone(),
            locale: None,
        };
        call(db, call_it, ids)
    };
    let count = || match run(get, Value::Null) {
        Reply::Done { value, .. } => value.as_array().map_or(0, Vec::len),
        Reply::Failed(_) => 0,
    };
    let before = count();
    let (key, reply) = match request.method.as_str() {
        "POST" => (one, run(add, body)),
        "PUT" => (list, run(save, json!({ list: body }))),
        _ => (list, run(get, Value::Null)),
    };
    match reply {
        Reply::Done { value, edit } => {
            let mut body = json!({ key: value });
            if key == one {
                body["created"] = json!(count() > before);
            }
            Response {
                status: 200,
                headers: edit
                    .map(|edit| ("x-wobble-edit".to_owned(), edit.to_string()))
                    .into_iter()
                    .collect(),
                body,
            }
        }
        Reply::Failed(failure) => Response {
            status: match failure.code {
                "no_active_worksite" => 409,
                "database" | "stored_data_invalid" | "unexpected" => 500,
                "vocabulary_other_worksite" => 500,
                _ => 400,
            },
            headers: Vec::new(),
            body: json!({ "message": failure.message, "code": failure.code }),
        },
    }
}
