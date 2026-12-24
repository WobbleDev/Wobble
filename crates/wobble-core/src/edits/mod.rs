//! The one way an edit is saved. [`save`] opens the transaction, records every row the edit
//! changes, tells Sync from that record and commits it all together. [`undo`] applies a record
//! backwards the same way, one part at a time: a bulk change has a part for each Worker, so a
//! Worker changed since stays as it is and the others go back. Changes that arrive from Sync do not come through here, so they are
//! never sent back or undone.

mod feed;
mod record;

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::db::Db;
use crate::error::Result;
use crate::handle::Response;
use crate::schema::Worksite;

pub(crate) use record::{fold, install};

/// The response header that names a saved edit, for [`undo`].
const EDIT_HEADER: &str = "x-wobble-edit";

/// How many edits can be undone. The page offers only the latest; the rest cover an Undo
/// pressed while other edits were on their way.
const KEPT: usize = 50;

/// Numbers are never reused while the app runs, so a number from before a Restore or an Erase
/// cannot name an edit made after it.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The recent edits of one open database, newest last. Never written to disk.
#[derive(Default)]
pub(crate) struct History(VecDeque<(u64, Vec<record::Row>)>);

impl History {
    fn remember(&mut self, rows: Vec<record::Row>) -> u64 {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.0.push_back((id, rows));
        if self.0.len() > KEPT {
            self.0.pop_front();
        }
        id
    }

    fn get(&self, id: u64) -> Option<&[record::Row]> {
        let found = self.0.iter().find(|(held, _)| *held == id);
        found.map(|(_, rows)| rows.as_slice())
    }

    fn forget(&mut self, id: u64) {
        self.0.retain(|(held, _)| *held != id);
    }

    /// For the data controls, which replace or destroy what the edits changed.
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

/// Runs one edit on the open database. An error, or a response of 300 or above, saves and sends
/// nothing. `edit` must not open a transaction of its own.
///
/// `locale` is the language the organizer is writing in, which Sync records with a change to
/// the Attributes.
pub(crate) fn save(
    db: &Db,
    locale: &str,
    edit: impl FnOnce() -> Result<Response>,
) -> Result<Response> {
    let tx = Transaction::new_unchecked(db.conn(), TransactionBehavior::Immediate)?;
    record::start(&tx)?;
    // Returning before the commit rolls back the edit and its record.
    let mut response = edit()?;
    if response.status >= 300 {
        return Ok(response);
    }
    let rows = record::finish(&tx)?;
    let folds = record::take_folds(&tx)?;
    feed::tell_sync(&tx, locale, &rows, &folds)?;
    tx.commit()?;
    // A merge gets no number: the rows alone cannot take it back on the other devices. Nor does
    // a change to the Attributes: it also rewrites Worker drafts, which are not recorded.
    let attributes = rows.iter().any(|row| row.table() == "worker_attributes");
    if !rows.is_empty() && folds.is_empty() && !attributes {
        let id = db.history().borrow_mut().remember(rows);
        response
            .headers
            .push((EDIT_HEADER.to_owned(), id.to_string()));
    }
    Ok(response)
}

/// Starts a new part of the edit being saved, which [`undo`] restores or keeps on its own.
pub(crate) fn part(conn: &Connection) -> Result<()> {
    record::part(conn)
}

/// What [`undo`] did with an edit, by part.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Undone {
    pub(crate) restored: u32,
    /// Parts left alone: something newer is stored, or what was replaced no longer fits.
    pub(crate) kept: u32,
}

/// Puts back what edit `id` changed, each part all or nothing, and tells Sync once. `locale` is
/// as in [`save`]. `None`: the edit is not remembered.
pub(crate) fn undo(db: &Db, locale: &str, id: u64) -> Result<Option<Undone>> {
    let done = {
        let history = db.history().borrow();
        let Some(edit) = history.get(id) else {
            return Ok(None);
        };
        let mut tx = Transaction::new_unchecked(db.conn(), TransactionBehavior::Immediate)?;
        let mut done = Undone::default();
        let mut restored = Vec::new();
        // The Workers this Undo could not bring back. Someone tied to one comes back without that
        // Relationship, as after any other delete.
        let mut lost = HashSet::new();
        for part in edit.chunk_by(|a, b| a.part == b.part).rev() {
            // Dropped without a commit, it takes back what this part wrote.
            let point = tx.savepoint()?;
            record::start(&point)?;
            let applied = record::apply_backwards(&point, part, &lost)?;
            let rows = record::finish(&point)?;
            if applied
                && record::only_these(&rows, part)
                && still_reads(&point, &rows)?
                && !feed::takes_a_merged_worker(&point, &rows)?
            {
                point.commit()?;
                restored.extend(rows);
                done.restored += 1;
            } else {
                done.kept += 1;
                let deleted = |row: &&record::Row| row.table() == "workers" && row.new.is_none();
                lost.extend(part.iter().filter(deleted).map(|row| row.id(0)));
            }
        }
        feed::tell_sync(&tx, locale, &restored, &[])?;
        tx.commit()?;
        done
    };
    db.history().borrow_mut().forget(id);
    Ok(Some(done))
}

/// Whether every Worker the Undo touched still decodes: an answer it put back may be gone.
fn still_reads(conn: &Connection, rows: &[record::Row]) -> Result<bool> {
    for (id, worksite) in record::touched_workers(conn, rows)? {
        let scope = Some(Worksite::new(worksite, String::new(), 5));
        if crate::assembly::read_worker(conn, &scope, &id).is_err() {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
