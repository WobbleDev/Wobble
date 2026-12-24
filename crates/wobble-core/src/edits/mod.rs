//! The one way an edit is saved. [`save`] opens the transaction, records every row the edit
//! changes, tells Sync from that record and commits it all together. Changes that arrive from
//! Sync do not come through here, so they are never sent back.

mod feed;
mod record;

use rusqlite::{Transaction, TransactionBehavior};

use crate::db::Db;
use crate::error::Result;
use crate::handle::Response;

pub(crate) use record::{fold, install};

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
    let response = edit()?;
    if response.status >= 300 {
        return Ok(response);
    }
    let rows = record::finish(&tx)?;
    let folds = record::take_folds(&tx)?;
    feed::tell_sync(&tx, locale, &rows, &folds)?;
    tx.commit()?;
    Ok(response)
}

#[cfg(test)]
mod tests;
