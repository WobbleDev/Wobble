//! One edit to one Worker: write and read back, inside the transaction of
//! [`crate::edits::save`].

use rusqlite::Connection;

use crate::assembly::{read_worker, Worker};
use crate::domain::assessment::AssessmentOption;
use crate::domain::worker_text::WorkerTextField;
use crate::error::Result;
use crate::schema::Worksite;
use crate::worker_persistence::{set_worker_assessment, set_worker_text};

/// The change one edit makes.
pub(crate) enum WorkerEdit {
    Assessment(AssessmentOption),
    /// One free-text field. The value arrives already trimmed and validated.
    Text {
        field: WorkerTextField,
        value: String,
    },
}

/// Writes and reads the Worker back. `None`: this Worksite has no such Worker.
pub(crate) fn edit_worker(
    conn: &Connection,
    worksite: &Worksite,
    worker_id: &str,
    edit: &WorkerEdit,
) -> Result<Option<Worker>> {
    let found = match edit {
        WorkerEdit::Assessment(value) => set_worker_assessment(conn, worksite, worker_id, *value)?,
        WorkerEdit::Text { field, value } => {
            set_worker_text(conn, worksite, worker_id, *field, value)?
        }
    };
    if !found {
        return Ok(None);
    }
    read_worker(conn, &Some(worksite.clone()), worker_id)
}
