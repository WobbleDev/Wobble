//! Worksite Agitations: list, create, replace, and assign them to workers.
//!
//! ADR-0015 keeps this deliberately parallel to language.rs: two tables,
//! two modules, no shared code.

use std::collections::HashSet;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::id::IdSource;
use crate::schema::Worksite;

/// An Agitation as the handlers surface it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Agitation {
    pub id: String,
    pub text: String,
}

/// `AgitationCreateResult`: whether a row was inserted, plus the agitation either way.
#[derive(Debug, Clone, PartialEq)]
pub struct AgitationCreateResult {
    pub created: bool,
    pub agitation: Agitation,
}

/// `getAgitations`: the Worksite's agitations, case-insensitively ordered by text.
/// No Worksite reads nothing.
pub fn get_agitations(conn: &Connection, worksite: &Option<Worksite>) -> Result<Vec<Agitation>> {
    let Some(worksite) = worksite else {
        return Ok(Vec::new());
    };

    let mut statement = conn.prepare(
        "SELECT id, text FROM agitations WHERE worksite_id = ?1 ORDER BY text COLLATE NOCASE",
    )?;
    let agitations = statement
        .query_map([&worksite.id], |row| {
            Ok(Agitation {
                id: row.get(0)?,
                text: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<Agitation>>>()?;

    Ok(agitations)
}

/// `findAgitationByText`: the `text` column is `COLLATE NOCASE`, so this compares
/// case-insensitively without a `COLLATE` of its own — that is what makes create
/// idempotent.
fn find_agitation_by_text(
    conn: &Connection,
    worksite: &Worksite,
    text: &str,
) -> Result<Option<Agitation>> {
    let agitation = conn
        .query_row(
            "SELECT id, text FROM agitations WHERE worksite_id = ?1 AND text = ?2",
            params![worksite.id, text],
            |row| {
                Ok(Agitation {
                    id: row.get(0)?,
                    text: row.get(1)?,
                })
            },
        )
        .optional()?;

    Ok(agitation)
}

/// `findUnknownAgitationIds`: the subset of the given ids this Worksite does not have.
pub fn find_unknown_agitation_ids(
    conn: &Connection,
    worksite: &Worksite,
    ids: &[String],
) -> Result<Vec<String>> {
    let mut statement =
        conn.prepare("SELECT 1 FROM agitations WHERE id = ?1 AND worksite_id = ?2")?;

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

/// `saveWorkerAgitations`: the worker's assignments go, then each id is inserted through
/// the same-Worksite `EXISTS` guards. The caller holds the transaction.
pub fn save_worker_agitations(
    conn: &Connection,
    worksite: &Worksite,
    worker_id: &str,
    ids: &[String],
) -> Result<()> {
    conn.prepare_cached(
        "DELETE FROM worker_agitations \
         WHERE worker_id = ?1 \
           AND worker_id IN (SELECT id FROM workers WHERE worksite_id = ?2) \
           AND agitation_id IN (SELECT id FROM agitations WHERE worksite_id = ?3)",
    )?
    .execute(params![worker_id, worksite.id, worksite.id])?;

    let mut insert = conn.prepare_cached(
        "INSERT INTO worker_agitations (worker_id, agitation_id) \
         SELECT ?1, ?2 \
         WHERE EXISTS (SELECT 1 FROM workers WHERE id = ?3 AND worksite_id = ?4) \
           AND EXISTS (SELECT 1 FROM agitations WHERE id = ?5 AND worksite_id = ?6)",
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

/// Links one Agitation to one Worker, answering whether the link was new. The primary key
/// makes a repeat insert a no-op rather than a second row. The caller has already proved
/// both ids belong to the Worksite.
pub fn assign_agitation(conn: &Connection, worker_id: &str, agitation_id: &str) -> Result<bool> {
    let inserted = conn.execute(
        "INSERT OR IGNORE INTO worker_agitations (worker_id, agitation_id) VALUES (?1, ?2)",
        params![worker_id, agitation_id],
    )?;

    Ok(inserted > 0)
}

/// Unlinks one Agitation from one Worker only: the shared Agitation and every other
/// Worker's assignment stay (ADR-0004). Answers whether the link was there.
pub fn unassign_agitation(conn: &Connection, worker_id: &str, agitation_id: &str) -> Result<bool> {
    let removed = conn.execute(
        "DELETE FROM worker_agitations WHERE worker_id = ?1 AND agitation_id = ?2",
        params![worker_id, agitation_id],
    )?;

    Ok(removed > 0)
}

/// `createAgitation`: an already-listed text wins and keeps its stored spelling,
/// otherwise a new row is minted. No trim here — the action trims.
pub fn create_agitation(
    conn: &Connection,
    worksite: &Worksite,
    text: &str,
    id_source: &impl IdSource,
) -> Result<AgitationCreateResult> {
    let result = match find_agitation_by_text(conn, worksite, text)? {
        Some(agitation) => AgitationCreateResult {
            created: false,
            agitation,
        },
        None => {
            let agitation = Agitation {
                id: id_source.next_id(),
                text: text.to_owned(),
            };
            conn.execute(
                "INSERT INTO agitations (id, worksite_id, text) VALUES (?1, ?2, ?3)",
                params![agitation.id, worksite.id, agitation.text],
            )?;

            AgitationCreateResult {
                created: true,
                agitation,
            }
        }
    };

    Ok(result)
}

/// One Agitation removed from the list by a merge: its assignments move to the kept
/// survivor, and the folded row is deleted.
#[derive(Debug, Clone, PartialEq)]
pub struct AgitationMerge {
    pub folded_id: String,
    pub survivor_id: String,
}

/// A proposed kept Agitation that another Worksite owns is not this Worksite's to save.
/// The read-only preview refuses it through the same helper and the same message.
pub fn reject_foreign_agitation_ids(
    conn: &Connection,
    worksite: &Worksite,
    agitations: &[Agitation],
) -> Result<()> {
    let mut find_owner = conn.prepare("SELECT worksite_id FROM agitations WHERE id = ?1")?;
    for agitation in agitations {
        let owner: Option<String> = find_owner
            .query_row([&agitation.id], |row| row.get(0))
            .optional()?;
        if let Some(owner) = owner {
            if owner != worksite.id {
                return Err(Error::Message(format!(
                    "Agitation \"{}\" belongs to another Worksite.",
                    agitation.id
                )));
            }
        }
    }

    Ok(())
}

/// Every merge a replacement proposes, checked against the stored ids and the list's kept
/// ids exactly as the Save checks them. The read-only preview calls this too, so it never
/// reports an effect for a Save that would fail.
pub fn validate_agitation_merges(
    stored_ids: &[String],
    kept_ids: &HashSet<&str>,
    merges: &[AgitationMerge],
) -> Result<()> {
    let stored: HashSet<&str> = stored_ids.iter().map(String::as_str).collect();
    for merge in merges {
        if merge.folded_id == merge.survivor_id
            || kept_ids.contains(merge.folded_id.as_str())
            || !stored.contains(merge.folded_id.as_str())
        {
            return Err(Error::Message(format!(
                "Agitation \"{}\" cannot be merged into \"{}\".",
                merge.folded_id, merge.survivor_id
            )));
        }
        if !kept_ids.contains(merge.survivor_id.as_str())
            || !stored.contains(merge.survivor_id.as_str())
        {
            return Err(Error::Message(format!(
                "Merge survivor \"{}\" is not a kept Agitation of this Worksite.",
                merge.survivor_id
            )));
        }
    }

    Ok(())
}

/// `replaceAgitations`: ids left out are deleted, kept rows are parked on throwaway
/// text and then rewritten, unknown ids are inserted — all in the caller's
/// transaction, so a text swap never trips `UNIQUE (worksite_id, text)`.
pub fn replace_agitations(
    conn: &Connection,
    worksite: &Worksite,
    agitations: &[Agitation],
    id_source: &impl IdSource,
) -> Result<Vec<Agitation>> {
    replace_agitations_with_merges(conn, worksite, agitations, &[], id_source)
}

/// `replaceAgitations` with merges: as above, plus each merge remaps the folded
/// Agitation's assignments to its survivor (a Worker holding both holds the survivor
/// once), then deletes the folded row. Survivors keep their id and position; every
/// check runs before the first write, and the caller's transaction rolls back on any error.
pub fn replace_agitations_with_merges(
    conn: &Connection,
    worksite: &Worksite,
    agitations: &[Agitation],
    merges: &[AgitationMerge],
    id_source: &impl IdSource,
) -> Result<Vec<Agitation>> {
    reject_foreign_agitation_ids(conn, worksite, agitations)?;

    let stored_ids = {
        let mut statement = conn.prepare("SELECT id FROM agitations WHERE worksite_id = ?1")?;
        let ids = statement
            .query_map([&worksite.id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        ids
    };
    let kept_ids: HashSet<&str> = agitations
        .iter()
        .map(|agitation| agitation.id.as_str())
        .collect();
    validate_agitation_merges(&stored_ids, &kept_ids, merges)?;

    {
        let mut remap_shared = conn.prepare(
            "DELETE FROM worker_agitations WHERE agitation_id = ?1 \
               AND worker_id IN (SELECT worker_id FROM worker_agitations WHERE agitation_id = ?2)",
        )?;
        let mut remap =
            conn.prepare("UPDATE worker_agitations SET agitation_id = ?2 WHERE agitation_id = ?1")?;
        let mut fold = conn.prepare("DELETE FROM agitations WHERE id = ?1 AND worksite_id = ?2")?;
        for merge in merges {
            crate::edits::fold(conn, "agitation", &merge.folded_id, &merge.survivor_id)?;
            remap_shared.execute(params![merge.folded_id, merge.survivor_id])?;
            remap.execute(params![merge.folded_id, merge.survivor_id])?;
            fold.execute(params![merge.folded_id, worksite.id])?;
        }
    }

    {
        let mut delete =
            conn.prepare("DELETE FROM agitations WHERE id = ?1 AND worksite_id = ?2")?;
        for stored_id in &stored_ids {
            if !kept_ids.contains(stored_id.as_str()) {
                delete.execute(params![stored_id, worksite.id])?;
            }
        }
    }

    {
        let mut park =
            conn.prepare("UPDATE agitations SET text = ?1 WHERE id = ?2 AND worksite_id = ?3")?;
        for agitation in agitations {
            if stored_ids.contains(&agitation.id) {
                // `__updating_${randomUUID()}`: the parking text is thrown away by the
                // rewrite below, but the id is still minted so the counter the recorder
                // stubbed stays in lock-step with this port.
                park.execute(params![
                    format!("__updating_{}", id_source.next_id()),
                    agitation.id,
                    worksite.id
                ])?;
            }
        }
    }

    {
        let mut rename =
            conn.prepare("UPDATE agitations SET text = ?1 WHERE id = ?2 AND worksite_id = ?3")?;
        let mut insert =
            conn.prepare("INSERT INTO agitations (id, worksite_id, text) VALUES (?1, ?2, ?3)")?;
        for agitation in agitations {
            if stored_ids.contains(&agitation.id) {
                rename.execute(params![agitation.text, agitation.id, worksite.id])?;
            } else {
                insert.execute(params![agitation.id, worksite.id, agitation.text])?;
            }
        }
    }

    get_agitations(conn, &Some(worksite.clone()))
}

#[cfg(test)]
#[path = "agitation_tests.rs"]
mod tests;
