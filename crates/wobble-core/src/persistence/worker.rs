//! Persistence of the worker record: the one `INSERT INTO workers` statement, and the
//! insert of a new worker together with its attribute values and its agitation and
//! language assignments.

use rusqlite::{params, Connection};

use crate::agitation_persistence::save_worker_agitations;
use crate::attribute_migration::WorkerAttributeDefinition;
use crate::attribute_persistence::insert_worker_attribute_values;
use crate::domain::assessment::AssessmentOption;
use crate::domain::worker_text::WorkerTextField;
use crate::error::Result;
use crate::language_persistence::save_worker_languages;
use crate::schema::Worksite;
use crate::service::WorkerUpdate;

/// The one column list of a `workers` insert, in the order of its seven placeholders.
const INSERT_WORKER: &str =
    "INSERT INTO workers (id, worksite_id, name, email, phone, assessment, notes) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";

/// `insertWorkerRecordWithAttributes`: the worker row, then its attribute values, then
/// its agitation and language assignments. The callers hold the transaction, and the
/// values arrive checked: the request decode has proved their shape, and the service has
/// refused unknown agitation and language ids.
pub(crate) fn insert_worker_record_with_attributes(
    conn: &Connection,
    worksite: &Worksite,
    id: &str,
    worker: &WorkerUpdate,
    attributes: &[WorkerAttributeDefinition],
) -> Result<()> {
    conn.execute(
        INSERT_WORKER,
        params![
            id,
            worksite.id,
            worker.name,
            worker.email,
            worker.phone,
            worker.assessment,
            serde_json::to_string(&worker.notes)?,
        ],
    )?;

    insert_worker_attribute_values(conn, id, &worker.attributes, attributes)?;
    save_worker_agitations(conn, worksite, id, &worker.agitations)?;
    save_worker_languages(conn, worksite, id, &worker.languages)?;

    Ok(())
}

/// Sets one Worker's Assessment. False when this Worksite has no such Worker.
pub(crate) fn set_worker_assessment(
    conn: &Connection,
    worksite: &Worksite,
    id: &str,
    assessment: AssessmentOption,
) -> Result<bool> {
    let updated = conn.execute(
        "UPDATE workers SET assessment = ?1 WHERE id = ?2 AND worksite_id = ?3",
        params![assessment.as_str(), id, worksite.id],
    )?;
    Ok(updated > 0)
}

impl WorkerTextField {
    /// The `workers` column this field writes: with the statements of this module, the only
    /// strings that ever reach their SQL, from an exhaustive match.
    fn column(self) -> &'static str {
        match self {
            WorkerTextField::Name => "name",
            WorkerTextField::Email => "email",
            WorkerTextField::Phone => "phone",
        }
    }
}

/// Sets one of a Worker's free-text fields, to a value the caller has checked. False when
/// this Worksite has no such Worker.
pub(crate) fn set_worker_text(
    conn: &Connection,
    worksite: &Worksite,
    id: &str,
    field: WorkerTextField,
    value: &str,
) -> Result<bool> {
    let updated = conn.execute(
        &format!(
            "UPDATE workers SET {} = ?1 WHERE id = ?2 AND worksite_id = ?3",
            field.column()
        ),
        params![value, id, worksite.id],
    )?;
    Ok(updated > 0)
}

/// Test fixture: a bare Unassessed worker row with no phone, notes, or children, through
/// the same insert statement.
#[cfg(test)]
pub(crate) fn insert_bare_worker(
    conn: &Connection,
    worksite_id: &str,
    id: &str,
    name: &str,
    email: &str,
) {
    conn.execute(
        INSERT_WORKER,
        params![id, worksite_id, name, email, "", "Unassessed", "[]"],
    )
    .expect("a bare worker row");
}
