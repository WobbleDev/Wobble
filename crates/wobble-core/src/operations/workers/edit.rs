//! One edit to one Worker: read, write, read back, capture for Sync and commit, all in one
//! transaction. If any step fails, nothing is saved.

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::assembly::{read_worker, Worker};
use crate::domain::assessment::AssessmentOption;
use crate::error::Result;
use crate::schema::Worksite;
use crate::worker_persistence::set_worker_assessment;

/// The change one edit makes.
pub(crate) enum WorkerEdit {
    Assessment(AssessmentOption),
}

/// The Worker as stored after the edit, or `None` when this Worksite has no such Worker.
pub(crate) fn edit_worker(
    conn: &Connection,
    worksite: &Worksite,
    worker_id: &str,
    edit: &WorkerEdit,
) -> Result<Option<Worker>> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred)?;
    let scope = Some(worksite.clone());
    let before = read_worker(&tx, &scope, worker_id)?;
    let found = match edit {
        WorkerEdit::Assessment(assessment) => {
            set_worker_assessment(&tx, worksite, worker_id, *assessment)?
        }
    };
    if !found {
        return Ok(None);
    }

    let worker = read_worker(&tx, &scope, worker_id)?;
    if let (Some(before), Some(after)) = (&before, &worker) {
        crate::sync::capture::capture_worker_change(&tx, &worksite.id, before, after)?;
    }
    tx.commit()?;
    Ok(worker)
}
