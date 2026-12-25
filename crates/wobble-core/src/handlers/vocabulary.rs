//! The Agitation and Language actions: list, add one, and save the whole list with its
//! renames and merges.

use serde::{Deserialize, Serialize};

use crate::actions::{Answer, Ctx, Failure};
use crate::agitation_persistence::{
    create_agitation, get_agitations, replace_agitations_with_merges, Agitation, AgitationMerge,
};
use crate::handlers::attributes::refuse_stale;
use crate::language_persistence::{
    create_language, get_languages, replace_languages_with_merges, Language, LanguageMerge,
};
use crate::serialization::{is_agitation_list, is_language_list};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct AddAgitation {
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct AddLanguage {
    name: String,
}

/// An Agitation as a save carries it; `mergedInto` folds it into that kept Agitation.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct AgitationWrite {
    pub(crate) id: String,
    pub(crate) text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub(crate) merged_into: Option<String>,
}

/// A Language as a save carries it; `mergedInto` folds it into that kept Language.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct LanguageWrite {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub(crate) merged_into: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct SaveAgitations {
    agitations: Vec<AgitationWrite>,
    /// The stored Agitations the page last read. If another device has changed them since, the
    /// save is refused as stale instead of undoing that change.
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    known: Option<Vec<Agitation>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct SaveLanguages {
    languages: Vec<LanguageWrite>,
    /// The stored Languages the page last read. If another device has changed them since, the
    /// save is refused as stale instead of undoing that change.
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    known: Option<Vec<Language>>,
}

pub(crate) fn list_agitations(ctx: &Ctx, _: ()) -> Answer<Vec<Agitation>> {
    Ok(get_agitations(ctx.db.conn(), &ctx.worksite)?)
}

pub(crate) fn list_languages(ctx: &Ctx, _: ()) -> Answer<Vec<Language>> {
    Ok(get_languages(ctx.db.conn(), &ctx.worksite)?)
}

/// A text the Worksite already lists answers the stored Agitation.
pub(crate) fn add_agitation(ctx: &Ctx, input: AddAgitation) -> Answer<Agitation> {
    let text = input.text.trim();
    if text.is_empty() {
        return Err(Failure::new(
            "agitation_empty",
            "Request must contain a non-empty agitation.",
        ));
    }
    Ok(create_agitation(ctx.db.conn(), ctx.active()?, text, &ctx.ids)?.agitation)
}

/// A name the Worksite already lists answers the stored Language.
pub(crate) fn add_language(ctx: &Ctx, input: AddLanguage) -> Answer<Language> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(Failure::new(
            "language_empty",
            "Request must contain a non-empty language.",
        ));
    }
    Ok(create_language(ctx.db.conn(), ctx.active()?, name, &ctx.ids)?.language)
}

pub(crate) fn save_agitations(ctx: &Ctx, input: SaveAgitations) -> Answer<Vec<Agitation>> {
    let valid = serde_json::to_value(&input.agitations).is_ok_and(|list| is_agitation_list(&list));
    if !valid {
        return Err(Failure::new(
            "agitation_list_invalid",
            "Request must contain valid agitations with unique text.",
        ));
    }
    let mut agitations = Vec::new();
    let mut merges = Vec::new();
    for write in input.agitations {
        match write.merged_into {
            Some(survivor_id) => merges.push(AgitationMerge {
                folded_id: write.id,
                survivor_id,
            }),
            None => agitations.push(Agitation {
                id: write.id,
                text: write.text.trim().to_owned(),
            }),
        }
    }
    let (conn, worksite) = (ctx.db.conn(), ctx.active()?);
    refuse_stale(input.known, &get_agitations(conn, &ctx.worksite)?)?;
    Ok(replace_agitations_with_merges(
        conn,
        worksite,
        &agitations,
        &merges,
        &ctx.ids,
    )?)
}

pub(crate) fn save_languages(ctx: &Ctx, input: SaveLanguages) -> Answer<Vec<Language>> {
    let valid = serde_json::to_value(&input.languages).is_ok_and(|list| is_language_list(&list));
    if !valid {
        return Err(Failure::new(
            "language_list_invalid",
            "Request must contain valid languages with unique names.",
        ));
    }
    let mut languages = Vec::new();
    let mut merges = Vec::new();
    for write in input.languages {
        match write.merged_into {
            Some(survivor_id) => merges.push(LanguageMerge {
                folded_id: write.id,
                survivor_id,
            }),
            None => languages.push(Language {
                id: write.id,
                name: write.name.trim().to_owned(),
            }),
        }
    }
    let (conn, worksite) = (ctx.db.conn(), ctx.active()?);
    refuse_stale(input.known, &get_languages(conn, &ctx.worksite)?)?;
    Ok(replace_languages_with_merges(
        conn, worksite, &languages, &merges, &ctx.ids,
    )?)
}

#[cfg(test)]
#[path = "vocabulary_tests.rs"]
mod tests;
