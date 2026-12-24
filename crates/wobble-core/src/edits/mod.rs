//! The one way an edit is saved. [`save`] opens the transaction, records every row the edit
//! changes, tells Sync from that record and commits it all together. [`undo`] applies a record
//! backwards the same way. Changes that arrive from Sync do not come through here, so they are
//! never sent back or undone.

mod feed;
mod record;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::db::Db;
use crate::error::{Error, Result};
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
    enum Stop {
        Refused(Response),
        Failed(Error),
    }
    impl From<Error> for Stop {
        fn from(error: Error) -> Self {
            Stop::Failed(error)
        }
    }
    let saved = save_value(db, locale, || match edit()? {
        response if response.status >= 300 => Err(Stop::Refused(response)),
        response => Ok(response),
    });
    match saved {
        Ok((mut response, id)) => {
            if let Some(id) = id {
                response
                    .headers
                    .push((EDIT_HEADER.to_owned(), id.to_string()));
            }
            Ok(response)
        }
        Err(Stop::Refused(response)) => Ok(response),
        Err(Stop::Failed(error)) => Err(error),
    }
}

/// [`save`] for an edit with any answer: an `Err` saves and sends nothing. Also answers the
/// number [`undo`] takes, or None when there is nothing to undo.
pub(crate) fn save_value<T, E: From<Error>>(
    db: &Db,
    locale: &str,
    edit: impl FnOnce() -> std::result::Result<T, E>,
) -> std::result::Result<(T, Option<u64>), E> {
    let tx = Transaction::new_unchecked(db.conn(), TransactionBehavior::Immediate)
        .map_err(Error::from)?;
    record::start(&tx)?;
    // Returning before the commit rolls back the edit and its record.
    let value = edit()?;
    let rows = record::finish(&tx)?;
    let folds = record::take_folds(&tx)?;
    feed::tell_sync(&tx, locale, &rows, &folds)?;
    tx.commit().map_err(Error::from)?;
    // A merge gets no number: the rows alone cannot take it back on the other devices. Nor does
    // a change to the Attributes: it also rewrites Worker drafts, which are not recorded.
    let attributes = rows.iter().any(|row| row.table() == "worker_attributes");
    let undoable = !rows.is_empty() && folds.is_empty() && !attributes;
    let id = undoable.then(|| db.history().borrow_mut().remember(rows));
    Ok((value, id))
}

/// What [`undo`] did with an edit.
#[derive(Debug, PartialEq)]
pub(crate) enum Undone {
    Restored,
    /// Something newer is stored, or what the edit replaced no longer fits. Nothing changed.
    Kept,
    /// The edit is not remembered.
    Expired,
}

/// Puts back what edit `id` changed, all of it or none, and tells Sync. `locale` is as in
/// [`save`].
pub(crate) fn undo(db: &Db, locale: &str, id: u64) -> Result<Undone> {
    let done = {
        let history = db.history().borrow();
        let Some(edit) = history.get(id) else {
            return Ok(Undone::Expired);
        };
        let tx = Transaction::new_unchecked(db.conn(), TransactionBehavior::Immediate)?;
        record::start(&tx)?;
        let applied = record::apply_backwards(&tx, edit)?;
        let rows = record::finish(&tx)?;
        if applied
            && record::only_these(&rows, edit)
            && still_reads(&tx, &rows)?
            && !feed::takes_a_merged_worker(&tx, &rows)?
        {
            feed::tell_sync(&tx, locale, &rows, &[])?;
            tx.commit()?;
            Undone::Restored
        } else {
            Undone::Kept
        }
    };
    db.history().borrow_mut().forget(id);
    Ok(done)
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
