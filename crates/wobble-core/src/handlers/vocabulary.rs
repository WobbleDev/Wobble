//! The Agitation and Language routes: list, add one, and save the whole list with its
//! renames and merges.

use serde::Serialize;
use serde_json::Value;

use crate::agitation_persistence::{
    create_agitation, get_agitations, replace_agitations_with_merges, Agitation, AgitationMerge,
};
use crate::db::Db;
use crate::error::Result;
use crate::handle::{Request, Response};
use crate::id::IdSource;
use crate::language_persistence::{
    create_language, get_languages, replace_languages_with_merges, Language, LanguageMerge,
};
use crate::request_worksite::{no_active_worksite_response, resolve_request_worksite};
use crate::router::{json_response, message_response, read_payload};
use crate::serialization::{
    is_agitation_list, is_agitation_text, is_language_list, is_language_name,
};

const NON_EMPTY_AGITATION_MESSAGE: &str = "Request must contain a non-empty agitation.";
const INVALID_AGITATION_LIST_MESSAGE: &str =
    "Request must contain valid agitations with unique text.";
const NON_EMPTY_LANGUAGE_MESSAGE: &str = "Request must contain a non-empty language.";
const INVALID_LANGUAGE_LIST_MESSAGE: &str =
    "Request must contain valid languages with unique names.";

/// Success body for `GET` and `PUT /api/agitations`: the Worksite's agitations.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AgitationsReply {
    agitations: Vec<Agitation>,
}

/// Success body for `POST /api/agitations`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct AgitationCreatedReply {
    agitation: Agitation,
    created: bool,
}

/// Success body for `GET` and `PUT /api/languages`: the Worksite's languages.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LanguagesReply {
    languages: Vec<Language>,
}

/// Success body for `POST /api/languages`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct LanguageCreatedReply {
    language: Language,
    created: bool,
}

/// `GET /api/agitations` (src/routes/api/agitations/+server.ts:60-61). No 409: a
/// missing Active Worksite simply reads an empty list.
pub(crate) fn get_agitations_route(db: &Db, request: &Request) -> Result<Response> {
    let worksite = resolve_request_worksite(db.conn(), request)?;

    Ok(json_response(
        200,
        serde_json::to_value(AgitationsReply {
            agitations: get_agitations(db.conn(), &worksite)?,
        })?,
    ))
}

/// `POST /api/agitations` (src/routes/api/agitations/+server.ts:14-33). The Active
/// Worksite is resolved before the body is read, and a text the Worksite already
/// lists is a 200 with `created: false` rather than a conflict.
pub(crate) fn post_agitation(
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

    // `typeof payload === 'object' && payload !== null && 'text' in payload ? payload.text : null`
    // — `Value::get` is that test for objects, arrays and scalars alike.
    let Some(text) = payload
        .get("text")
        .filter(|text| is_agitation_text(text))
        .and_then(Value::as_str)
    else {
        return Ok(message_response(400, NON_EMPTY_AGITATION_MESSAGE));
    };

    let result = create_agitation(db.conn(), &active, text.trim(), id_source)?;

    Ok(json_response(
        200,
        serde_json::to_value(AgitationCreatedReply {
            agitation: result.agitation,
            created: result.created,
        })?,
    ))
}

/// `PUT /api/agitations` (src/routes/api/agitations/+server.ts:35-58).
pub(crate) fn put_agitations(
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

    if !is_agitation_list(&payload) {
        return Ok(message_response(400, INVALID_AGITATION_LIST_MESSAGE));
    }

    // The guard proved every field's shape; the fallbacks only keep this total. An entry
    // with `mergedInto` is folded into that kept survivor rather than kept itself.
    let mut agitations: Vec<Agitation> = Vec::new();
    let mut merges: Vec<AgitationMerge> = Vec::new();
    for agitation in payload.as_array().map(Vec::as_slice).unwrap_or_default() {
        let id = agitation
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        match agitation.get("mergedInto").and_then(Value::as_str) {
            Some(survivor_id) => merges.push(AgitationMerge {
                folded_id: id,
                survivor_id: survivor_id.to_owned(),
            }),
            None => agitations.push(Agitation {
                id,
                text: agitation
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
            }),
        }
    }

    let saved =
        replace_agitations_with_merges(db.conn(), &active, &agitations, &merges, id_source)?;

    Ok(json_response(
        200,
        serde_json::to_value(AgitationsReply { agitations: saved })?,
    ))
}

/// `GET /api/languages` (src/routes/api/languages/+server.ts:60-61). As with
/// agitations, no Active Worksite reads an empty list rather than 409.
pub(crate) fn get_languages_route(db: &Db, request: &Request) -> Result<Response> {
    let worksite = resolve_request_worksite(db.conn(), request)?;

    Ok(json_response(
        200,
        serde_json::to_value(LanguagesReply {
            languages: get_languages(db.conn(), &worksite)?,
        })?,
    ))
}

/// `POST /api/languages` (src/routes/api/languages/+server.ts:14-33).
pub(crate) fn post_language(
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

    let Some(name) = payload
        .get("name")
        .filter(|name| is_language_name(name))
        .and_then(Value::as_str)
    else {
        return Ok(message_response(400, NON_EMPTY_LANGUAGE_MESSAGE));
    };

    let result = create_language(db.conn(), &active, name.trim(), id_source)?;

    Ok(json_response(
        200,
        serde_json::to_value(LanguageCreatedReply {
            language: result.language,
            created: result.created,
        })?,
    ))
}

/// `PUT /api/languages` (src/routes/api/languages/+server.ts:35-58).
pub(crate) fn put_languages(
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

    if !is_language_list(&payload) {
        return Ok(message_response(400, INVALID_LANGUAGE_LIST_MESSAGE));
    }

    // As for agitations: an entry with `mergedInto` folds into that kept survivor.
    let mut languages: Vec<Language> = Vec::new();
    let mut merges: Vec<LanguageMerge> = Vec::new();
    for language in payload.as_array().map(Vec::as_slice).unwrap_or_default() {
        let id = language
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        match language.get("mergedInto").and_then(Value::as_str) {
            Some(survivor_id) => merges.push(LanguageMerge {
                folded_id: id,
                survivor_id: survivor_id.to_owned(),
            }),
            None => languages.push(Language {
                id,
                name: language
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
            }),
        }
    }

    let saved = replace_languages_with_merges(db.conn(), &active, &languages, &merges, id_source)?;

    Ok(json_response(
        200,
        serde_json::to_value(LanguagesReply { languages: saved })?,
    ))
}

#[cfg(test)]
#[path = "vocabulary_tests.rs"]
mod tests;
