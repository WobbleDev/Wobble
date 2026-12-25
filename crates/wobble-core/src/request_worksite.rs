//! The Active Worksite of a call: the one it names, or the first.

use rusqlite::Connection;

use crate::error::Result;
use crate::schema::Worksite;
use crate::worksite_persistence::{find_worksite, resolve_active_worksite};

/// The Active Worksite for a caller that named `preferred`, for a read or for a write.
pub fn resolve_named_worksite(
    conn: &Connection,
    preferred: Option<&str>,
    is_read: bool,
) -> Result<Option<Worksite>> {
    // A write that names a Worksite which is gone must not land in the fallback one:
    // the caller is told there is no Active Worksite and refreshes. Reads and an
    // absent or empty name keep the fallback.
    let names_a_worksite = preferred.is_some_and(|id| !id.is_empty());
    if names_a_worksite && !is_read {
        return preferred
            .and_then(|id| find_worksite(conn, id).transpose())
            .transpose();
    }

    resolve_active_worksite(conn, preferred)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_seeded;
    use crate::id::CounterId;
    use crate::worksite_persistence::{create_worksite, list_worksites};

    fn seeded() -> (crate::db::Db, CounterId) {
        let id_source = CounterId::new();
        let db = open_seeded(":memory:", &id_source).expect("a seeded database");
        (db, id_source)
    }

    fn read(db: &crate::db::Db, preferred: Option<&str>) -> Option<Worksite> {
        resolve_named_worksite(db.conn(), preferred, true).unwrap()
    }

    #[test]
    fn an_absent_empty_or_unknown_name_falls_back_to_the_first_worksite() {
        let (db, _ids) = seeded();
        let first = list_worksites(db.conn()).unwrap().remove(0);

        for preferred in [None, Some(""), Some("unknown-id")] {
            assert_eq!(read(&db, preferred), Some(first.clone()));
        }
        for unnamed in [None, Some("")] {
            let written = resolve_named_worksite(db.conn(), unnamed, false).unwrap();
            assert_eq!(written, Some(first.clone()));
        }
    }

    #[test]
    fn a_name_selects_that_worksite() {
        let (db, ids) = seeded();
        let second = create_worksite(db.conn(), &ids).unwrap();

        assert_eq!(read(&db, Some(&second.id)), Some(second));
    }

    #[test]
    fn a_write_naming_a_deleted_worksite_is_refused_not_retargeted() {
        let (db, ids) = seeded();
        let second = create_worksite(db.conn(), &ids).unwrap();
        crate::worksite_persistence::delete_worksite(db.conn(), &second.id).unwrap();
        let survivors = list_worksites(db.conn()).unwrap();

        assert_eq!(
            resolve_named_worksite(db.conn(), Some(&second.id), false).unwrap(),
            None
        );

        let reply = crate::actions::call(
            &db,
            crate::actions::Call {
                action: "deleteWorksite".to_owned(),
                input: serde_json::Value::Null,
                worksite: Some(second.id.clone()),
                locale: None,
            },
            &ids,
        );
        assert!(
            matches!(reply, crate::actions::Reply::Failed(failure) if failure.code == "no_active_worksite")
        );
        assert_eq!(list_worksites(db.conn()).unwrap(), survivors);
    }
}
