//! One edit to one Worker: read, write, read back, capture for Sync and commit, all in one
//! transaction. If any step fails, nothing is saved.

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::assembly::{read_worker, Worker};
use crate::domain::assessment::AssessmentOption;
use crate::domain::worker_text::WorkerTextField;
use crate::error::Result;
use crate::schema::Worksite;
use crate::worker_persistence::{set_worker_assessment, set_worker_text};

/// The change one edit makes.
pub(crate) enum WorkerEdit {
    Assessment {
        value: AssessmentOption,
        /// What an Undo believes is stored. The edit is refused when something else is.
        expected: Option<AssessmentOption>,
    },
    /// One free-text field. The value arrives already trimmed and validated.
    Text {
        field: WorkerTextField,
        value: String,
    },
}

/// What an edit did.
#[derive(Debug, PartialEq)]
pub(crate) enum WorkerEditResult {
    /// The Worker as stored before and after the edit.
    Saved {
        before: Box<Worker>,
        after: Box<Worker>,
    },
    /// This Worksite has no such Worker.
    NotFound,
    /// The stored value is not the expected one. Nothing was written.
    Changed,
}

/// Reads the Worker, checks what the edit expects, writes and captures.
pub(crate) fn edit_worker(
    conn: &Connection,
    worksite: &Worksite,
    worker_id: &str,
    edit: &WorkerEdit,
) -> Result<WorkerEditResult> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred)?;
    let scope = Some(worksite.clone());
    let Some(before) = read_worker(&tx, &scope, worker_id)? else {
        return Ok(WorkerEditResult::NotFound);
    };
    let found = match edit {
        WorkerEdit::Assessment { value, expected } => {
            if expected.is_some_and(|expected| expected.as_str() != before.assessment) {
                return Ok(WorkerEditResult::Changed);
            }
            set_worker_assessment(&tx, worksite, worker_id, *value)?
        }
        WorkerEdit::Text { field, value } => {
            set_worker_text(&tx, worksite, worker_id, *field, value)?
        }
    };
    if !found {
        return Ok(WorkerEditResult::NotFound);
    }
    let Some(after) = read_worker(&tx, &scope, worker_id)? else {
        return Ok(WorkerEditResult::NotFound);
    };

    crate::sync::capture::capture_worker_change(&tx, &worksite.id, &before, &after)?;
    tx.commit()?;
    Ok(WorkerEditResult::Saved {
        before: Box::new(before),
        after: Box::new(after),
    })
}
