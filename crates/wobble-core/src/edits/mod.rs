//! The one way an edit is saved. [`save`] opens the transaction, records every row the edit
//! changes, tells Sync from that record and commits it all together. [`undo`] applies a record
//! backwards the same way, one part at a time: a bulk change has a part for each Worker, so a
//! Worker changed since stays as it is and the others go back. Changes that arrive from Sync do
//! not come through here, so they are never sent back or undone.

mod feed;
mod record;

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use serde_json::Value;

use crate::db::Db;
use crate::error::{Error, Result};
use crate::handle::Response;
use crate::schema::Worksite;
use crate::sync::capture::merge_target;

pub(crate) use record::{exempt, fold, install, Exempt};

/// Runs `body` with the debug/test write guard armed on `db`.
#[cfg_attr(not(any(debug_assertions, test)), inline(always))]
pub(crate) fn guard<T>(db: &Db, body: impl FnOnce() -> T) -> T {
    record::guard(db.conn(), body)
}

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
pub(crate) struct History {
    edits: VecDeque<(u64, Edit)>,
    /// Workers that someone was merged into, once for each merge. With Sync off nothing else
    /// knows: a new Worker who took someone over can be stored just as they were added.
    took_over: Vec<String>,
}

struct Edit {
    rows: Vec<record::Row>,
    merge: Option<Merge>,
}

/// A merge of two Workers, as its Undo needs it.
struct Merge {
    worksite: String,
    folded: String,
    kept: String,
    /// The rows of the kept Worker as the merge left them.
    left: Vec<Value>,
}

impl Merge {
    fn read(conn: &Connection, fold: &record::Fold) -> Result<Self> {
        Ok(Self {
            worksite: feed::worksite_of(conn, &fold.kept)?,
            folded: fold.folded.clone(),
            kept: fold.kept.clone(),
            left: record::of_worker(conn, &fold.kept)?,
        })
    }

    /// Whether Undo may still take the merge back: the kept Worker is stored as the merge left
    /// them and has no unsaved draft, and no other device has merged the other one elsewhere.
    fn holds(&self, conn: &Connection) -> Result<bool> {
        let drafted = conn
            .prepare_cached("SELECT 1 FROM worker_drafts WHERE worker_id = ?1")?
            .exists([&self.kept])?;
        let target = merge_target(conn, &self.worksite, &self.folded)?;
        Ok(!drafted
            && target.is_none_or(|target| target == self.kept)
            && record::of_worker(conn, &self.kept)? == self.left)
    }

    /// Whether both Workers are stored. Another device may have deleted one since.
    fn both_stored(&self, conn: &Connection) -> Result<bool> {
        let found: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM workers WHERE id IN (?1, ?2)")?
            .query_row(params![self.kept, self.folded], |row| row.get(0))?;
        Ok(found == 2)
    }
}

impl History {
    fn remember(&mut self, edit: Edit) -> u64 {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.edits.push_back((id, edit));
        if self.edits.len() > KEPT {
            self.edits.pop_front();
        }
        id
    }

    fn get(&self, id: u64) -> Option<&Edit> {
        let found = self.edits.iter().find(|(held, _)| *held == id);
        found.map(|(_, edit)| edit)
    }

    fn forget(&mut self, id: u64) {
        self.edits.retain(|(held, _)| *held != id);
    }

    /// Whether these rows remove a Worker who took someone over.
    fn removes_a_merged_into(&self, rows: &[record::Row]) -> bool {
        rows.iter()
            .filter(|row| row.table() == "workers" && row.new.is_none())
            .any(|row| self.took_over.iter().any(|id| id == row.id(0)))
    }

    /// For the data controls, which replace or destroy what the edits changed.
    pub(crate) fn clear(&mut self) {
        self.edits.clear();
        self.took_over.clear();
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
    feed::tell_sync(&tx, locale, &rows, &folds, None)?;
    let merge = match folds.iter().find(|fold| fold.kind == "worker") {
        Some(fold) => Some(Merge::read(&tx, fold)?),
        None => None,
    };
    tx.commit().map_err(Error::from)?;
    let mut history = db.history().borrow_mut();
    if let Some(merge) = &merge {
        history.took_over.push(merge.kept.clone());
    }
    // A merge of Agitations, Languages or answers gets no number: the rows alone cannot take it
    // back on the other devices. Nor does a change to the Attributes: it also rewrites Worker
    // drafts, which are not recorded.
    let lists = folds.iter().any(|fold| fold.kind != "worker");
    let attributes = rows.iter().any(|row| row.table() == "worker_attributes");
    let undoable = !rows.is_empty() && !lists && !attributes;
    let id = undoable.then(|| history.remember(Edit { rows, merge }));
    Ok((value, id))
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
    let (done, unmerged) = {
        let history = db.history().borrow();
        let Some(edit) = history.get(id) else {
            return Ok(None);
        };
        let mut tx = Transaction::new_unchecked(db.conn(), TransactionBehavior::Immediate)?;
        let done = put_back(&mut tx, locale, &history, edit)?;
        // Nothing went back: dropping the transaction leaves everything as it was.
        if done.restored > 0 {
            tx.commit()?;
        }
        let merge = edit.merge.as_ref().filter(|_| done.restored > 0);
        (done, merge.map(|merge| merge.kept.clone()))
    };
    let mut history = db.history().borrow_mut();
    history.forget(id);
    if let Some(kept) = unmerged {
        if let Some(index) = history.took_over.iter().position(|id| *id == kept) {
            history.took_over.remove(index);
        }
    }
    Ok(Some(done))
}

/// Applies `edit` backwards, one part at a time, inside the caller's transaction, and tells
/// Sync. If no part went back, the caller rolls back. A merge is an edit of one part.
fn put_back(
    tx: &mut Transaction<'_>,
    locale: &str,
    history: &History,
    edit: &Edit,
) -> Result<Undone> {
    const LEFT: Undone = Undone {
        restored: 0,
        kept: 1,
    };
    if let Some(merge) = &edit.merge {
        if !merge.holds(tx)? {
            return Ok(LEFT);
        }
    }
    let mut done = Undone::default();
    let mut restored = Vec::new();
    // The Workers this Undo could not bring back. Someone tied to one comes back without that
    // Relationship, as after any other delete.
    let mut lost = HashSet::new();
    for part in edit.rows.chunk_by(|a, b| a.part == b.part).rev() {
        // Dropped without a commit, it takes back what this part wrote.
        let point = tx.savepoint()?;
        record::start(&point)?;
        let applied = record::apply_backwards(&point, part, &lost)?;
        let rows = record::finish(&point)?;
        if applied
            && record::only_these(&rows, part)
            && still_reads(&point, &rows)?
            && !history.removes_a_merged_into(&rows)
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
    let unmerged = edit.merge.as_ref().map(|merge| merge.folded.as_str());
    feed::tell_sync(tx, locale, &restored, &[], unmerged)?;
    if let Some(merge) = &edit.merge {
        if !merge.both_stored(tx)? {
            return Ok(LEFT);
        }
    }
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
