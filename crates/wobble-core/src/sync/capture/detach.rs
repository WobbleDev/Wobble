//! Detach the local projection so a later invite cannot overwrite private edits.
//! Only globally unique row IDs change. Answer and note IDs remain scoped.
use super::*;
use crate::{
    saved_view_persistence::{Population, Snapshot},
    worker_draft_persistence::WorkerDraftInput,
};

type Ids = BTreeMap<String, String>;

fn fresh(conn: &Connection, ws: &str, table: &str, refs: &[(&str, &str)]) -> Result<Ids> {
    let mut stmt = conn.prepare(&format!(
        "SELECT id FROM {table} WHERE worksite_id=?1 ORDER BY id"
    ))?;
    let old = stmt
        .query_map([ws], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // Keep canonical edge ordering when worker IDs change.
    let mut new: Vec<_> = old.iter().map(|_| crate::id::random_id()).collect();
    new.sort();
    let ids: Ids = old.into_iter().zip(new).collect();
    let mut row = conn.prepare(&format!(
        "UPDATE {table} SET id=?2 WHERE id=?1 AND worksite_id=?3"
    ))?;
    for (from, to) in &ids {
        row.execute(params![from, to, ws])?;
    }
    for (child, column) in refs {
        let mut update =
            conn.prepare(&format!("UPDATE {child} SET {column}=?2 WHERE {column}=?1"))?;
        for (from, to) in &ids {
            update.execute([from, to])?;
        }
    }
    Ok(ids)
}
fn remap(ids: &Ids, value: &mut String) {
    if let Some(new) = ids.get(value) {
        value.clone_from(new)
    }
}
fn list(ids: &Ids, values: &mut [String]) {
    for v in values {
        remap(ids, v);
    }
}
fn keys(ids: &Ids, values: &mut BTreeMap<String, Vec<String>>) {
    for (old, new) in ids {
        if let Some(val) = values.remove(old) {
            values.insert(new.clone(), val);
        }
    }
}
fn population(ids: &Ids, pop: &mut Population) {
    keys(ids, &mut pop.answers);
    keys(ids, &mut pop.exact_answers);
    list(ids, &mut pop.missing);
}
pub fn keep_private_copy(db: &Db, ws: &str) -> Result<String> {
    crate::edits::exempt(db.conn(), crate::edits::Exempt::SyncApply, || {
        keep_private_copy_inner(db, ws)
    })
}

fn keep_private_copy_inner(db: &Db, ws: &str) -> Result<String> {
    let id = atomically(db.conn(), |c| {
        if crate::sync::lifecycle::worksite_sync_status(c, ws)?.1
            != LifecycleState::PeerConflictHalted
        {
            return Err(Error::coded("sync_no_conflict", "No conflict to resolve."));
        }
        c.execute_batch("PRAGMA defer_foreign_keys=ON")?;
        let workers = fresh(
            c,
            ws,
            "workers",
            &[
                ("worker_relationships", "worker_a_id"),
                ("worker_relationships", "worker_b_id"),
                ("worker_attribute_values", "worker_id"),
                ("worker_agitations", "worker_id"),
                ("worker_languages", "worker_id"),
            ],
        )?;
        let attributes = fresh(
            c,
            ws,
            "worker_attributes",
            &[("worker_attribute_values", "attribute_id")],
        )?;
        let agitations = fresh(
            c,
            ws,
            "agitations",
            &[("worker_agitations", "agitation_id")],
        )?;
        let languages = fresh(c, ws, "languages", &[("worker_languages", "language_id")])?;
        fresh(c, ws, "saved_views", &[])?;
        let mut stmt =
            c.prepare("SELECT worker_id,payload FROM worker_drafts WHERE worksite_id=?1")?;
        let drafts = stmt
            .query_map([ws], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (old, payload) in drafts {
            let mut d: WorkerDraftInput = serde_json::from_str(&payload)?;
            for u in std::iter::once(&mut d.update).chain(d.base.iter_mut()) {
                list(&workers, &mut u.relationships);
                list(&languages, &mut u.languages);
                list(&agitations, &mut u.agitations);
                if let Some(map) = u.attributes.as_object_mut() {
                    for (key, new) in &attributes {
                        if let Some(v) = map.remove(key) {
                            map.insert(new.clone(), v);
                        }
                    }
                }
            }
            c.execute("UPDATE worker_drafts SET worker_id=?3,payload=?4 WHERE worksite_id=?1 AND worker_id=?2",params![ws,old,workers.get(&old).unwrap_or(&old),serde_json::to_string(&d)?])?;
        }
        let mut stmt = c.prepare("SELECT id,snapshot FROM saved_views WHERE worksite_id=?1")?;
        let views = stmt
            .query_map([ws], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (view, raw) in views {
            let mut snapshot: Snapshot = serde_json::from_str(&raw)?;
            if let Some(w) = &mut snapshot.workers {
                population(&attributes, &mut w.filters.population);
                list(&agitations, &mut w.filters.agitations);
                list(&languages, &mut w.filters.languages);
                list(&attributes, &mut w.hidden_columns);
                list(&attributes, &mut w.order);
                for sort in &mut w.sort {
                    remap(&attributes, &mut sort.column);
                }
            }
            if let Some(m) = &mut snapshot.mapping {
                population(&attributes, &mut m.population);
                remap(&attributes, &mut m.grouping.group);
                remap(&attributes, &mut m.grouping.sub_group);
                keys(&attributes, &mut m.visibility.values);
                list(&languages, &mut m.visibility.languages);
            }
            c.execute(
                "UPDATE saved_views SET snapshot=?2 WHERE id=?1",
                params![view, serde_json::to_string(&snapshot)?],
            )?;
        }
        move_worksite(c, ws)
    })?;
    Ok(id)
}
