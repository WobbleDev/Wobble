//! A device on an older Wobble keeps what a newer one sends. The version a build knows is set
//! here, so these run inside the crate.

use serde_json::{json, Value};

use super::*;
use crate::actions::fixtures::dispatch;
use crate::db::{open_seeded, Db};
use crate::id::RandomId;
use crate::sync::crypto::{SYNC_SCHEMA_VERSION, TEST_KNOWN_VERSION};
use crate::test_support::request_for;

const NEWER: u32 = SYNC_SCHEMA_VERSION + 1;

/// Runs `work` as a Wobble that reads up to `version`.
fn as_build<T>(version: u32, work: impl FnOnce() -> T) -> T {
    TEST_KNOWN_VERSION.set(Some(version));
    let done = work();
    TEST_KNOWN_VERSION.set(None);
    done
}

pub(super) struct Device {
    pub(super) db: Db,
    pub(super) ws: String,
    id: String,
}

impl Device {
    pub(super) fn new(id: &str) -> Self {
        let db = open_seeded(":memory:", &RandomId).unwrap();
        save_device_identity(db.conn(), &DeviceIdentity::generate(id.into()).unwrap()).unwrap();
        let ws = db
            .conn()
            .query_row("SELECT id FROM worksites LIMIT 1", [], |r| r.get(0))
            .unwrap();
        Self {
            db,
            ws,
            id: id.into(),
        }
    }

    pub(super) fn call(&self, action: &str, id: &str, body: Option<Value>) -> Value {
        let request = request_for(action, id, &self.ws, body);
        let response = dispatch(&self.db, &request, &RandomId);
        assert!(response.status < 300, "{action}: {}", response.body);
        response.body
    }

    pub(super) fn add_worker(&self, name: &str) {
        self.call("createWorker", "", Some(json!({ "name": name })));
    }

    pub(super) fn has_worker(&self, name: &str) -> bool {
        self.db
            .conn()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM workers WHERE name = ?1)",
                [name],
                |r| r.get(0),
            )
            .unwrap()
    }

    pub(super) fn count(&self, table: &str) -> i64 {
        self.db
            .conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    pub(super) fn sync_status(&self) -> Value {
        let reply = crate::actions::call(
            &self.db,
            crate::actions::Call {
                action: "syncStatus".to_owned(),
                input: Value::Null,
                worksite: Some(self.ws.clone()),
                locale: None,
            },
            &RandomId,
        );
        let crate::actions::Reply::Done { value: status, .. } = reply else {
            panic!("syncStatus failed: {reply:?}");
        };
        status
    }

    /// What the app is told: (needs an update, waits for missing changes).
    fn status(&self) -> (bool, bool) {
        let status = self.sync_status();
        (
            status["needsUpdate"].as_bool().unwrap(),
            status["missingHistory"].as_bool().unwrap(),
        )
    }

    pub(super) fn drain(&self) -> Vec<Vec<u8>> {
        let conn = self.db.conn();
        let out = conn
            .prepare("SELECT envelope_bytes FROM sync_outbox ORDER BY rowid")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        conn.execute("DELETE FROM sync_outbox", []).unwrap();
        out
    }

    /// The same data, as a Wobble that writes `version` would send it.
    pub(super) fn reseal(&self, bytes: &[u8], version: u32) -> Vec<u8> {
        self.reseal_content(bytes, version, |content| content)
    }

    /// [`Self::reseal`], with the content as `change` leaves it.
    pub(super) fn reseal_content(
        &self,
        bytes: &[u8],
        version: u32,
        change: impl FnOnce(Vec<u8>) -> Vec<u8>,
    ) -> Vec<u8> {
        let conn = self.db.conn();
        let (epoch, id, key, registry) = load_current_epoch_material(conn, &self.ws).unwrap();
        let (header, body, _) =
            DataEnvelope::open(bytes, &self.ws, epoch, &id, &key, &registry).unwrap();
        DataEnvelope::seal_as_version(
            version,
            header.kind,
            epoch,
            id,
            &key,
            &load_device_identity(conn).unwrap().unwrap(),
            &self.ws,
            body.parents,
            change(body.crdt_bytes),
        )
        .unwrap()
        .1
    }

    pub(super) fn receive(&self, bytes: &[u8]) -> Result<ApplyDataOutcome> {
        apply_remote_data_envelope_on_db(&self.db, &self.ws, bytes)
    }

    pub(super) fn retry(&self) -> bool {
        retry_held_envelopes_on_db(&self.db, &self.ws).unwrap()
    }

    /// The database as it is now, opened again as after a restart.
    pub(super) fn reopen(&mut self, file: &str) {
        let path = std::env::temp_dir().join(format!("wobble-newer-{}-{file}", std::process::id()));
        let path = path.to_str().unwrap();
        let _ = std::fs::remove_file(path);
        self.db.conn().execute("VACUUM INTO ?1", [path]).unwrap();
        self.db = Db::open_legacy_fixture(path).unwrap();
        // Unix keeps an open file readable after its name is gone.
        let _ = std::fs::remove_file(path);
    }
}

fn invite(
    host: &Device,
    joiner: &Device,
    mode: SyncMode,
) -> (Invite, JoinRequest, JoinApproval, Option<EnrolledArtiKeys>) {
    let ticket = create_join_invite(host.db.conn(), &host.ws).unwrap();
    let (request, keys) = if mode == SyncMode::DirectArti {
        let (request, keys) = direct_request(joiner.db.conn(), &ticket).unwrap();
        (request, Some(keys))
    } else {
        let identity = load_device_identity(joiner.db.conn()).unwrap().unwrap();
        let request = JoinRequest::create_with_transport(
            ticket.worksite_tag,
            &identity,
            &ticket.bootstrap_secret,
            None,
            Some(format!("dbid:{}", joiner.id)),
        )
        .unwrap();
        (request, None)
    };
    let approval =
        approve_join_request(host.db.conn(), &host.ws, ticket.invite_id, &request).unwrap();
    (ticket, request, approval, keys)
}

pub(super) fn join(host: &Device, id: &str, mode: SyncMode) -> Device {
    let mut joiner = Device::new(id);
    let (ticket, request, approval, keys) = invite(host, &joiner, mode);
    join_from_approval_on_db(&joiner.db, &ticket, &request, &approval, keys.as_ref()).unwrap();
    joiner.ws = host.ws.clone();
    joiner
}

/// Two devices sharing a Worksite with nothing left to send.
pub(super) fn pair(mode: SyncMode) -> (Device, Device) {
    let a = Device::new("dev-a");
    enable_worksite_sync_on_db(&a.db, &a.ws, mode, None).unwrap();
    let b = join(&a, "dev-b", mode);
    a.drain();
    (a, b)
}

#[test]
fn a_newer_change_is_held_through_a_restart_and_applies_after_the_update() {
    let (a, mut b) = pair(SyncMode::AlwaysAvailableDropbox);
    a.add_worker("Test Nia");
    let newer = a.reseal(&a.drain()[0], NEWER);
    let mut damaged = newer.clone();
    *damaged.last_mut().unwrap() ^= 1;
    let applied = b.count("sync_envelopes_seen WHERE delta_for_gc=1");
    let refused = b.receive(&damaged).unwrap_err();
    assert_eq!(refused.code(), Some("sync_decrypt_failed"));
    assert_eq!(b.count("sync_pending_envelopes"), 0);

    assert!(matches!(
        b.receive(&newer),
        Ok(ApplyDataOutcome::Deferred { .. })
    ));
    assert_eq!(b.status(), (true, false));
    assert!(!b.has_worker("Test Nia"));
    let now = b.count("sync_envelopes_seen WHERE delta_for_gc=1");
    assert_eq!(now, applied);

    // This device's own edits still save and queue.
    b.add_worker("Test Bo");
    assert_eq!(b.count("sync_outbox"), 1);

    assert!(!b.retry(), "the older build cannot read it yet");
    b.reopen("delta.sqlite");
    assert_eq!(b.count("sync_pending_envelopes"), 1);

    as_build(NEWER, || {
        assert!(b.retry());
        assert_eq!(b.status(), (false, false));
    });
    assert!(b.has_worker("Test Nia") && b.has_worker("Test Bo"));
    assert_eq!(b.count("sync_pending_envelopes"), 0);
}

#[test]
fn a_device_holding_a_newer_change_keeps_the_history_it_builds_on() {
    let (a, b) = pair(SyncMode::AlwaysAvailableDropbox);
    a.add_worker("Test Early");
    b.receive(&a.drain()[0]).unwrap();
    // Both devices edit at once: A on the newer Wobble, B on this one.
    a.add_worker("Test Nia");
    b.receive(&a.reseal(&a.drain()[0], NEWER)).unwrap();
    b.add_worker("Test Bo");
    a.receive(&b.drain()[0]).unwrap();
    let ack = a.reseal(&seal_peer_ack(a.db.conn(), &a.ws).unwrap(), NEWER);
    apply_peer_ack(b.db.conn(), &b.ws, &ack).unwrap();

    let ids = gc_candidates(b.db.conn(), &b.ws).unwrap();
    assert_eq!(ids.len(), 2, "the copy B joined with, and Test Early");
    let compact = || compact_for_gc(b.db.conn(), &b.ws, &ids).unwrap();
    assert!(!compact(), "A's change still builds on that history");
    as_build(NEWER, || assert!(b.retry()));
    assert!(b.has_worker("Test Nia"));
}

#[test]
fn a_newer_snapshot_held_across_a_key_rotation_applies_after_the_update() {
    let (a, b) = pair(SyncMode::AlwaysAvailableDropbox);
    let c = join(&a, "dev-c", SyncMode::AlwaysAvailableDropbox);
    // B learns of C before C is removed again.
    for bytes in a.drain() {
        apply_remote_key_rotation_on_db(&b.db, &b.ws, &bytes).unwrap();
    }
    a.add_worker("Test Nia");
    a.drain();
    let newer = a.reseal(&seal_snapshot(a.db.conn(), &a.ws).unwrap(), NEWER);
    assert!(matches!(
        apply_remote_snapshot_on_db(&b.db, &b.ws, &newer),
        Ok(ApplyDataOutcome::Deferred { .. })
    ));

    let rotation = revoke_peer_and_rotate_on_db(&a.db, &a.ws, &c.id, None).unwrap();
    apply_remote_key_rotation_on_db(&b.db, &b.ws, &rotation).unwrap();
    assert_eq!(b.count("sync_pending_envelopes"), 1);
    assert_eq!(b.status(), (true, false));

    as_build(NEWER, || assert!(b.retry()));
    assert!(b.has_worker("Test Nia"));
    assert_eq!(b.count("sync_pending_envelopes"), 0);
}

#[test]
fn a_removed_devices_newer_change_is_judged_only_once_it_can_be_read() {
    let (a, b) = pair(SyncMode::AlwaysAvailableDropbox);
    let c = join(&a, "dev-c", SyncMode::AlwaysAvailableDropbox);
    for bytes in a.drain() {
        apply_remote_key_rotation_on_db(&b.db, &b.ws, &bytes).unwrap();
    }
    c.drain();
    // One change reaches A before C is removed, so it is inside the cutoff. One does not.
    c.add_worker("Test Seen");
    let seen = c.reseal(&c.drain()[0], NEWER);
    as_build(NEWER, || a.receive(&seen)).unwrap();
    c.add_worker("Test Unseen");
    let written = c.drain().remove(0);
    let unseen = c.reseal(&written, NEWER);
    // Content laid out as only the newer Wobble knows it.
    let unreadable = c.reseal_content(&written, NEWER, |_| vec![0; 8]);
    let rotation = revoke_peer_and_rotate_on_db(&a.db, &a.ws, &c.id, None).unwrap();

    let held = |bytes: &[u8]| matches!(b.receive(bytes), Ok(ApplyDataOutcome::Deferred { .. }));
    // One arrives before the removal and is retried by it, the others after.
    assert!(held(&seen));
    apply_remote_key_rotation_on_db(&b.db, &b.ws, &rotation).unwrap();
    assert!(held(&unseen), "this build cannot judge it yet");
    assert!(held(&unreadable), "nor what it cannot even parse");
    assert!(!b.retry());
    assert_eq!(b.count("sync_pending_envelopes"), 3);

    as_build(NEWER, || assert!(b.retry()));
    assert!(b.has_worker("Test Seen"));
    assert!(!b.has_worker("Test Unseen"), "past the cutoff");
    assert_eq!(b.count("sync_pending_envelopes"), 0);
}

#[test]
fn direct_sync_confirms_nothing_it_has_not_applied_and_still_confirms_what_it_sends() {
    let (a, b) = pair(SyncMode::DirectArti);
    a.add_worker("Test Nia");
    let waiting = a.count("sync_outbox");
    let (epoch, ..) = load_current_epoch_material(a.db.conn(), &a.ws).unwrap();

    // Two rounds: the newer device sends the same change again, in new bytes.
    for _ in 0..2 {
        let version = direct_version(b.db.conn(), &b.ws).unwrap();
        let delta = missing_envelope(a.db.conn(), &a.ws, &version)
            .unwrap()
            .unwrap();
        b.receive(&a.reseal(&delta, NEWER)).unwrap();
        let ack = seal_peer_ack(b.db.conn(), &b.ws).unwrap();
        let sent = direct_version(a.db.conn(), &a.ws).unwrap();
        assert!(accept_direct_ack(a.db.conn(), &a.ws, &b.id, &sent, &ack).is_err());
    }
    assert_eq!(a.count("sync_outbox"), waiting);
    assert_eq!(
        b.count("sync_pending_envelopes"),
        1,
        "only the latest is kept"
    );
    assert_eq!(b.status(), (true, false));

    // The other direction: the newer device's receipt is still read.
    b.add_worker("Test Bo");
    let batch = direct_pending_for(b.db.conn(), &b.ws, &a.id).unwrap();
    assert_eq!(batch.len(), 1);
    let version = direct_version(a.db.conn(), &a.ws).unwrap();
    let delta = missing_envelope(b.db.conn(), &b.ws, &version)
        .unwrap()
        .unwrap();
    a.receive(&delta).unwrap();
    let ack = a.reseal(&seal_peer_ack(a.db.conn(), &a.ws).unwrap(), NEWER);
    let sent = direct_version(b.db.conn(), &b.ws).unwrap();
    // A's receipt covers what B sent, though A holds more than B does.
    accept_direct_ack(b.db.conn(), &b.ws, &a.id, &sent, &ack).unwrap();
    confirm_direct(b.db.conn(), &b.ws, &a.id, epoch, &batch).unwrap();
    assert_eq!(b.count("sync_outbox"), 0);

    as_build(NEWER, || assert!(b.retry()));
    assert!(b.has_worker("Test Nia"));
    assert_eq!(b.status(), (false, false));
}

#[test]
fn joining_what_a_newer_wobble_shared_says_to_update() {
    let a = Device::new("dev-a");
    enable_worksite_sync_on_db(&a.db, &a.ws, SyncMode::DirectArti, None).unwrap();
    let b = Device::new("dev-b");
    let (ticket, request, approval, keys) = invite(&a, &b, SyncMode::DirectArti);
    let join = || join_from_approval_on_db(&b.db, &ticket, &request, &approval, keys.as_ref());
    // To a Wobble older than this one, today's snapshot is a newer one.
    let refused = as_build(SYNC_SCHEMA_VERSION - 1, join).unwrap_err();
    assert_eq!(refused.code(), Some("sync_unsupported_schema_version"));
    assert_eq!(b.count("sync_worksite_state"), 0);
    join().unwrap();
}

#[test]
fn a_device_that_needs_an_update_cannot_invite_or_approve_until_it_has_it() {
    for mode in [SyncMode::AlwaysAvailableDropbox, SyncMode::DirectArti] {
        let (a, b) = pair(mode);
        let c = Device::new("dev-c");
        // Made while B could still read everything.
        let ticket = create_join_invite(b.db.conn(), &b.ws).unwrap();
        let (request, keys) = if mode == SyncMode::DirectArti {
            let (request, keys) = direct_request(c.db.conn(), &ticket).unwrap();
            (request, Some(keys))
        } else {
            let identity = load_device_identity(c.db.conn()).unwrap().unwrap();
            let request =
                JoinRequest::create(ticket.worksite_tag, &identity, &ticket.bootstrap_secret)
                    .unwrap();
            (request, None)
        };
        a.add_worker("Test Nia");
        b.receive(&a.reseal(&a.drain()[0], NEWER)).unwrap();
        assert_eq!(b.status(), (true, false));

        let approve = || approve_join_request(b.db.conn(), &b.ws, ticket.invite_id, &request);
        let refused = create_join_invite(b.db.conn(), &b.ws).map(|_| ());
        assert_eq!(
            refused.unwrap_err().code(),
            Some("sync_unsupported_schema_version")
        );
        assert_eq!(
            approve().map(|_| ()).unwrap_err().code(),
            Some("sync_unsupported_schema_version")
        );
        assert_eq!(b.count("sync_pending_invites"), 1, "the invite is kept");

        // Updated, with the held change not yet retried: it goes to the new device.
        as_build(NEWER, || {
            let approval = approve().unwrap();
            join_from_approval_on_db(&c.db, &ticket, &request, &approval, keys.as_ref()).unwrap();
            create_join_invite(b.db.conn(), &b.ws).unwrap();
        });
        assert!(c.has_worker("Test Nia"), "{mode:?}");
    }
}

#[test]
fn a_device_only_waiting_for_an_earlier_change_can_still_invite() {
    let (a, b) = pair(SyncMode::AlwaysAvailableDropbox);
    a.add_worker("Test Nia");
    a.add_worker("Test Bo");
    b.receive(&a.drain()[1]).unwrap();
    assert_eq!(b.status(), (false, true));
    create_join_invite(b.db.conn(), &b.ws).unwrap();
}

/// Makes this database refuse a Worker called "Test Refused", or stops that.
fn refuse(d: &Device, on: bool) {
    let sql = if on {
        "CREATE TRIGGER no_insert BEFORE INSERT ON workers WHEN NEW.name = 'Test Refused'
           BEGIN SELECT RAISE(ABORT, 'refused'); END;
         CREATE TRIGGER no_update BEFORE UPDATE ON workers WHEN NEW.name = 'Test Refused'
           BEGIN SELECT RAISE(ABORT, 'refused'); END;"
    } else {
        "DROP TRIGGER no_insert; DROP TRIGGER no_update;"
    };
    d.db.conn().execute_batch(sql).unwrap();
}

#[test]
fn a_held_change_that_cannot_be_saved_costs_no_other_in_its_batch() {
    let (a, b) = pair(SyncMode::AlwaysAvailableDropbox);
    a.add_worker("Test Nia");
    b.receive(&a.drain()[0]).unwrap();
    let id: String =
        a.db.conn()
            .query_row("SELECT id FROM workers WHERE name = 'Test Nia'", [], |r| {
                r.get(0)
            })
            .unwrap();
    for name in ["Test One", "Test Refused"] {
        a.call(
            "editWorker",
            &id,
            Some(json!({ "field": "name", "value": name })),
        );
        b.receive(&a.reseal(&a.drain()[0], NEWER)).unwrap();
    }
    a.add_worker("Test Three");
    b.receive(&a.reseal(&a.drain()[0], NEWER)).unwrap();
    refuse(&b, true);
    as_build(NEWER, || {
        assert!(b.retry());
        // The last one builds on the one that failed.
        assert_eq!(b.count("sync_pending_envelopes"), 2);
        assert!(b.has_worker("Test One"));
        assert!(!b.retry());
        refuse(&b, false);
        assert!(b.retry());
    });
    assert_eq!(b.count("sync_pending_envelopes"), 0);
    for name in ["Test Refused", "Test Three"] {
        assert!(b.has_worker(name), "{name}");
    }
}

#[test]
fn held_edits_of_two_workers_are_both_stored() {
    let (a, b) = pair(SyncMode::AlwaysAvailableDropbox);
    let names = ["Test Ada", "Test Bo"];
    let ids = names.map(|name| {
        a.add_worker(name);
        b.receive(&a.drain()[0]).unwrap();
        let sql = "SELECT id FROM workers WHERE name = ?1";
        let id: String = a.db.conn().query_row(sql, [name], |r| r.get(0)).unwrap();
        id
    });
    for (id, name) in ids.iter().zip(["Test Adela", "Test Bobo"]) {
        let body = json!({ "field": "name", "value": name });
        a.call("editWorker", id, Some(body));
        b.receive(&a.reseal(&a.drain()[0], NEWER)).unwrap();
    }
    as_build(NEWER, || assert!(b.retry()));
    assert!(b.has_worker("Test Adela") && b.has_worker("Test Bobo"));
}

#[test]
fn a_held_snapshot_keeps_what_was_applied_before_it_in_the_same_batch() {
    for refused_at_first in [false, true] {
        let (a, b) = pair(SyncMode::AlwaysAvailableDropbox);
        let c = join(&a, "dev-c", SyncMode::AlwaysAvailableDropbox);
        for bytes in a.drain() {
            apply_remote_key_rotation_on_db(&b.db, &b.ws, &bytes).unwrap();
        }
        // A's snapshot has nothing of C's change, which B applies first.
        c.add_worker("Test Cee");
        b.receive(&c.reseal(&c.drain()[0], NEWER)).unwrap();
        a.add_worker("Test Refused");
        a.drain();
        let snapshot = a.reseal(&seal_snapshot(a.db.conn(), &a.ws).unwrap(), NEWER);
        apply_remote_snapshot_on_db(&b.db, &b.ws, &snapshot).unwrap();
        a.add_worker("Test Later");
        b.receive(&a.reseal(&a.drain()[0], NEWER)).unwrap();
        as_build(NEWER, || {
            if refused_at_first {
                refuse(&b, true);
                assert!(b.retry());
                assert!(b.has_worker("Test Cee"));
                assert_eq!(b.count("sync_pending_envelopes"), 2);
                refuse(&b, false);
            }
            assert!(b.retry());
        });
        assert_eq!(b.count("sync_pending_envelopes"), 0);
        for name in ["Test Cee", "Test Refused", "Test Later"] {
            assert!(b.has_worker(name), "{name}");
        }
    }
}

/// Direct sends whatever the other side lacks, so only Dropbox needs the extra snapshot.
#[test]
fn a_change_from_before_a_join_owes_a_snapshot_over_dropbox_only() {
    for mode in [SyncMode::AlwaysAvailableDropbox, SyncMode::DirectArti] {
        let (a, b) = pair(mode);
        a.add_worker("Test Nia");
        let late = a.drain().remove(0);
        join(&b, "dev-c", mode);
        b.receive(&late).unwrap();
        assert!(b.has_worker("Test Nia"));
        let owes = owes_snapshot(b.db.conn(), &b.ws).unwrap();
        assert_eq!(owes, mode == SyncMode::AlwaysAvailableDropbox);
    }
}

#[test]
fn a_text_is_given_to_a_new_device_held_in_order_and_applied_after_the_update() {
    let a = Device::new("dev-a");
    let field = json!([{ "id": "nick", "name": "Nickname", "kind": "text", "options": [] }]);
    a.call("saveAttributes", "", Some(field));
    a.add_worker("Ada Example");
    let ada: String =
        a.db.conn()
            .query_row(
                "SELECT id FROM workers WHERE name = 'Ada Example'",
                [],
                |r| r.get(0),
            )
            .unwrap();
    let write = |value: &str| {
        a.call(
            "editWorker",
            &ada,
            Some(json!({ "attributeId": "nick", "value": value })),
        );
    };
    let text = |d: &Device| -> String {
        d.db.conn()
            .query_row(
                "SELECT value FROM worker_attribute_values WHERE worker_id = ?1 AND attribute_id = 'nick'",
                [&ada],
                |r| r.get(0),
            )
            .unwrap()
    };
    write("Shared");
    enable_worksite_sync_on_db(&a.db, &a.ws, SyncMode::AlwaysAvailableDropbox, None).unwrap();
    let b = join(&a, "dev-b", SyncMode::AlwaysAvailableDropbox);
    a.drain();
    assert_eq!(text(&b), "\"Shared\"");

    // The second change arrives first and waits for the one it builds on.
    write("First");
    write("Second");
    let sent = a.drain();
    b.receive(&sent[1]).unwrap();
    assert_eq!(text(&b), "\"Shared\"");
    b.receive(&sent[0]).unwrap();
    assert_eq!(text(&b), "\"Second\"");

    write("Newer");
    let newer = a.reseal(&a.drain()[0], NEWER);
    b.receive(&newer).unwrap();
    assert!(b.status().0, "needs an update");
    assert_eq!(text(&b), "\"Second\"");
    as_build(NEWER, || b.retry());
    assert_eq!(text(&b), "\"Newer\"");
}

/// The version before text Attributes.
const BEFORE_TEXT: u32 = 1;

fn nickname() -> Value {
    json!({ "id": "nick", "name": "Nickname", "kind": "text", "options": [] })
}

#[test]
fn a_wobble_from_before_text_joins_only_after_its_update() {
    for mode in [SyncMode::AlwaysAvailableDropbox, SyncMode::DirectArti] {
        let a = Device::new("dev-a");
        a.call("saveAttributes", "", Some(json!([nickname()])));
        enable_worksite_sync_on_db(&a.db, &a.ws, mode, None).unwrap();
        let b = Device::new("dev-b");
        let (ticket, request, approval, keys) = invite(&a, &b, mode);
        let join = || join_from_approval_on_db(&b.db, &ticket, &request, &approval, keys.as_ref());
        let refused = as_build(BEFORE_TEXT, join).unwrap_err();
        assert_eq!(refused.code(), Some("sync_unsupported_schema_version"));
        assert_eq!(b.count("sync_worksite_state"), 0);
        join().unwrap();
        assert_eq!(b.count("worker_attributes WHERE kind = 'text'"), 1);
    }
}

/// B edits the Attributes too while it holds the text field, which it does not know about.
#[test]
fn a_wobble_from_before_text_holds_it_and_its_own_edits_leave_it_alone() {
    let (a, b) = pair(SyncMode::AlwaysAvailableDropbox);
    let list = |d: &Device| d.call("loadDataset", "", None)["attributes"].clone();
    let mut fields = list(&a).as_array().unwrap().clone();
    fields.push(nickname());
    a.call("saveAttributes", "", Some(Value::Array(fields)));
    a.add_worker("Ada Example");
    let ada = a.call("loadDataset", "", None)["workers"][0]["id"].clone();
    let answer = json!({ "attributeId": "nick", "value": "Addie" });
    a.call("editWorker", ada.as_str().unwrap(), Some(answer));
    let before = list(&b);
    for bytes in a.drain() {
        let held = as_build(BEFORE_TEXT, || b.receive(&bytes));
        assert!(matches!(held, Ok(ApplyDataOutcome::Deferred { .. })));
    }
    assert_eq!(list(&b), before);

    let mut fields = before.as_array().unwrap().clone();
    fields[0]["name"] = json!("Renamed");
    b.call("saveAttributes", "", Some(Value::Array(fields)));
    for bytes in b.drain() {
        a.receive(&b.reseal(&bytes, BEFORE_TEXT)).unwrap();
    }
    assert!(!as_build(BEFORE_TEXT, || b.retry()));

    assert!(b.retry(), "the update applies what was held");
    let shown = |d: &Device| {
        let data = d.call("loadDataset", "", None);
        json!([data["attributes"], data["workers"]])
    };
    assert_eq!(shown(&a), shown(&b));
    assert_eq!(list(&b)[0]["name"], "Renamed");
    assert_eq!(shown(&b)[1][0]["attributes"]["nick"], "Addie");
}
