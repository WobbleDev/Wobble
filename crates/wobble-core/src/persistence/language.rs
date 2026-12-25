//! Worksite Languages: list, create, replace, and assign them to workers.
//!
//! ADR-0015 keeps this deliberately parallel to agitation.rs: two tables,
//! two modules, no shared code.

use std::collections::HashSet;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::id::IdSource;
use crate::schema::Worksite;

/// A Language as the handlers surface it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Language {
    pub id: String,
    pub name: String,
}

/// `LanguageCreateResult`: whether a row was inserted, plus the language either way.
#[derive(Debug, Clone, PartialEq)]
pub struct LanguageCreateResult {
    pub created: bool,
    pub language: Language,
}

/// `getLanguages`: the Worksite's languages, case-insensitively ordered by name.
/// No Worksite reads nothing.
pub fn get_languages(conn: &Connection, worksite: &Option<Worksite>) -> Result<Vec<Language>> {
    let Some(worksite) = worksite else {
        return Ok(Vec::new());
    };

    let mut statement = conn.prepare(
        "SELECT id, name FROM languages WHERE worksite_id = ?1 ORDER BY name COLLATE NOCASE",
    )?;
    let languages = statement
        .query_map([&worksite.id], |row| {
            Ok(Language {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<Language>>>()?;

    Ok(languages)
}

/// `findLanguageByName`: the `name` column is `COLLATE NOCASE`, so this compares
/// case-insensitively without a `COLLATE` of its own — that is what makes create
/// idempotent.
fn find_language_by_name(
    conn: &Connection,
    worksite: &Worksite,
    name: &str,
) -> Result<Option<Language>> {
    let language = conn
        .query_row(
            "SELECT id, name FROM languages WHERE worksite_id = ?1 AND name = ?2",
            params![worksite.id, name],
            |row| {
                Ok(Language {
                    id: row.get(0)?,
                    name: row.get(1)?,
                })
            },
        )
        .optional()?;

    Ok(language)
}

/// `findUnknownLanguageIds`: the subset of the given ids this Worksite does not have.
pub fn find_unknown_language_ids(
    conn: &Connection,
    worksite: &Worksite,
    ids: &[String],
) -> Result<Vec<String>> {
    let mut statement =
        conn.prepare("SELECT 1 FROM languages WHERE id = ?1 AND worksite_id = ?2")?;

    let mut unknown = Vec::new();
    for id in ids {
        let exists: Option<i64> = statement
            .query_row(params![id, worksite.id], |row| row.get(0))
            .optional()?;
        if exists.is_none() {
            unknown.push(id.clone());
        }
    }

    Ok(unknown)
}

/// `saveWorkerLanguages`: the worker's assignments go, then each id is inserted through
/// the same-Worksite `EXISTS` guards. The caller holds the transaction.
pub fn save_worker_languages(
    conn: &Connection,
    worksite: &Worksite,
    worker_id: &str,
    ids: &[String],
) -> Result<()> {
    conn.prepare_cached(
        "DELETE FROM worker_languages \
         WHERE worker_id = ?1 \
           AND worker_id IN (SELECT id FROM workers WHERE worksite_id = ?2) \
           AND language_id IN (SELECT id FROM languages WHERE worksite_id = ?3)",
    )?
    .execute(params![worker_id, worksite.id, worksite.id])?;

    let mut insert = conn.prepare_cached(
        "INSERT INTO worker_languages (worker_id, language_id) \
         SELECT ?1, ?2 \
         WHERE EXISTS (SELECT 1 FROM workers WHERE id = ?3 AND worksite_id = ?4) \
           AND EXISTS (SELECT 1 FROM languages WHERE id = ?5 AND worksite_id = ?6)",
    )?;
    for id in ids {
        insert.execute(params![
            worker_id,
            id,
            worker_id,
            worksite.id,
            id,
            worksite.id
        ])?;
    }

    Ok(())
}

/// `createLanguage`: an already-listed name wins and keeps its stored spelling,
/// otherwise a new row is minted. No trim here — the action trims.
pub fn create_language(
    conn: &Connection,
    worksite: &Worksite,
    name: &str,
    id_source: &impl IdSource,
) -> Result<LanguageCreateResult> {
    let result = match find_language_by_name(conn, worksite, name)? {
        Some(language) => LanguageCreateResult {
            created: false,
            language,
        },
        None => {
            let language = Language {
                id: id_source.next_id(),
                name: name.to_owned(),
            };
            conn.execute(
                "INSERT INTO languages (id, worksite_id, name) VALUES (?1, ?2, ?3)",
                params![language.id, worksite.id, language.name],
            )?;

            LanguageCreateResult {
                created: true,
                language,
            }
        }
    };

    Ok(result)
}

/// One Language removed from the list by a merge: its assignments move to the kept
/// survivor, and the folded row is deleted.
#[derive(Debug, Clone, PartialEq)]
pub struct LanguageMerge {
    pub folded_id: String,
    pub survivor_id: String,
}

/// A proposed kept Language that another Worksite owns is not this Worksite's to save.
/// The read-only preview refuses it through the same helper and the same message.
pub fn reject_foreign_language_ids(
    conn: &Connection,
    worksite: &Worksite,
    languages: &[Language],
) -> Result<()> {
    let mut find_owner = conn.prepare("SELECT worksite_id FROM languages WHERE id = ?1")?;
    for language in languages {
        let owner: Option<String> = find_owner
            .query_row([&language.id], |row| row.get(0))
            .optional()?;
        if let Some(owner) = owner {
            if owner != worksite.id {
                return Err(Error::Message(format!(
                    "Language \"{}\" belongs to another Worksite.",
                    language.id
                )));
            }
        }
    }

    Ok(())
}

/// Every merge a replacement proposes, checked against the stored ids and the list's kept
/// ids exactly as the Save checks them. The read-only preview calls this too, so it never
/// reports an effect for a Save that would fail.
pub fn validate_language_merges(
    stored_ids: &[String],
    kept_ids: &HashSet<&str>,
    merges: &[LanguageMerge],
) -> Result<()> {
    let stored: HashSet<&str> = stored_ids.iter().map(String::as_str).collect();
    for merge in merges {
        if merge.folded_id == merge.survivor_id
            || kept_ids.contains(merge.folded_id.as_str())
            || !stored.contains(merge.folded_id.as_str())
        {
            return Err(Error::Message(format!(
                "Language \"{}\" cannot be merged into \"{}\".",
                merge.folded_id, merge.survivor_id
            )));
        }
        if !kept_ids.contains(merge.survivor_id.as_str())
            || !stored.contains(merge.survivor_id.as_str())
        {
            return Err(Error::Message(format!(
                "Merge survivor \"{}\" is not a kept Language of this Worksite.",
                merge.survivor_id
            )));
        }
    }

    Ok(())
}

/// `replaceLanguages`: ids left out are deleted, kept rows are parked on throwaway
/// names and then rewritten, unknown ids are inserted — all in the caller's
/// transaction, so a name swap never trips `UNIQUE (worksite_id, name)`.
pub fn replace_languages(
    conn: &Connection,
    worksite: &Worksite,
    languages: &[Language],
    id_source: &impl IdSource,
) -> Result<Vec<Language>> {
    replace_languages_with_merges(conn, worksite, languages, &[], id_source)
}

/// `replaceLanguages` with merges: as above, plus each merge remaps the folded
/// Language's assignments to its survivor (a Worker holding both holds the survivor
/// once), then deletes the folded row. Survivors keep their id and position; every
/// check runs before the first write, and the caller's transaction rolls back on any error.
pub fn replace_languages_with_merges(
    conn: &Connection,
    worksite: &Worksite,
    languages: &[Language],
    merges: &[LanguageMerge],
    id_source: &impl IdSource,
) -> Result<Vec<Language>> {
    reject_foreign_language_ids(conn, worksite, languages)?;

    let stored_ids = {
        let mut statement = conn.prepare("SELECT id FROM languages WHERE worksite_id = ?1")?;
        let ids = statement
            .query_map([&worksite.id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        ids
    };
    let kept_ids: HashSet<&str> = languages
        .iter()
        .map(|language| language.id.as_str())
        .collect();
    validate_language_merges(&stored_ids, &kept_ids, merges)?;

    {
        let mut remap_shared = conn.prepare(
            "DELETE FROM worker_languages WHERE language_id = ?1 \
               AND worker_id IN (SELECT worker_id FROM worker_languages WHERE language_id = ?2)",
        )?;
        let mut remap =
            conn.prepare("UPDATE worker_languages SET language_id = ?2 WHERE language_id = ?1")?;
        let mut fold = conn.prepare("DELETE FROM languages WHERE id = ?1 AND worksite_id = ?2")?;
        for merge in merges {
            crate::edits::fold(conn, "language", &merge.folded_id, &merge.survivor_id)?;
            remap_shared.execute(params![merge.folded_id, merge.survivor_id])?;
            remap.execute(params![merge.folded_id, merge.survivor_id])?;
            fold.execute(params![merge.folded_id, worksite.id])?;
        }
    }

    {
        let mut delete =
            conn.prepare("DELETE FROM languages WHERE id = ?1 AND worksite_id = ?2")?;
        for stored_id in &stored_ids {
            if !kept_ids.contains(stored_id.as_str()) {
                delete.execute(params![stored_id, worksite.id])?;
            }
        }
    }

    {
        let mut park =
            conn.prepare("UPDATE languages SET name = ?1 WHERE id = ?2 AND worksite_id = ?3")?;
        for language in languages {
            if stored_ids.contains(&language.id) {
                // `__updating_${randomUUID()}`: the parking name is thrown away by the
                // rewrite below, but the id is still minted so the counter the recorder
                // stubbed stays in lock-step with this port.
                park.execute(params![
                    format!("__updating_{}", id_source.next_id()),
                    language.id,
                    worksite.id
                ])?;
            }
        }
    }

    {
        let mut rename =
            conn.prepare("UPDATE languages SET name = ?1 WHERE id = ?2 AND worksite_id = ?3")?;
        let mut insert =
            conn.prepare("INSERT INTO languages (id, worksite_id, name) VALUES (?1, ?2, ?3)")?;
        for language in languages {
            if stored_ids.contains(&language.id) {
                rename.execute(params![language.name, language.id, worksite.id])?;
            } else {
                insert.execute(params![language.id, worksite.id, language.name])?;
            }
        }
    }

    get_languages(conn, &Some(worksite.clone()))
}

#[cfg(test)]
#[path = "language_tests.rs"]
mod tests;
