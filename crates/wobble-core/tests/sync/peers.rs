//! Two installations sharing one synced Worksite, edited through the real request path.

use rusqlite::{params, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use wobble_core::actions::{self, fixtures::dispatch, Call, Reply};
use wobble_core::db::{open_seeded, Db};
use wobble_core::handle::Request;
use wobble_core::id::{CounterId, RandomId};
use wobble_core::sync::capture::{
    apply_remote_data_envelope_on_db, bootstrap_joined_worksite, capture_worksite_mutation,
    enable_worksite_sync, load_current_epoch_material, save_device_identity,
    update_member_registry, ApplyDataOutcome,
};
use wobble_core::sync::crdt::WorksiteCrdt;
use wobble_core::sync::crypto::DeviceIdentity;
use wobble_core::sync::SyncMode;

pub fn request(method: &str, path: &str, worksite_id: &str, body: Option<Value>) -> Request {
    let mut headers = vec![("x-wobble-worksite".to_owned(), worksite_id.to_owned())];
    if body.is_some() {
        headers.push(("content-type".to_owned(), "application/json".to_owned()));
    }
    Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: String::new(),
        headers,
        body: body.map(|b| b.to_string()),
    }
}

/// One installation holding the shared Worksite.
pub struct Peer {
    pub db: Db,
    pub ws: String,
    pub identity: DeviceIdentity,
}

impl Peer {
    pub fn call(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let response = dispatch(&self.db, &request(method, path, &self.ws, body), &RandomId);
        assert!(
            response.status < 300,
            "{method} {path}: {} {}",
            response.status,
            response.body
        );
        response.body
    }

    /// Runs an action on the shared Worksite.
    pub fn act(&self, action: &str, input: Value) -> Reply {
        let call = Call {
            action: action.to_owned(),
            input,
            worksite: Some(self.ws.clone()),
            locale: None,
        };
        actions::call(&self.db, call, &RandomId)
    }

    /// The value of an action that must succeed.
    pub fn done(&self, action: &str, input: Value) -> Value {
        match self.act(action, input) {
            Reply::Done { value, .. } => value,
            Reply::Failed(failure) => panic!("{action}: {failure:?}"),
        }
    }

    pub fn add_worker(&self, name: &str) -> String {
        self.call("POST", "/api/workers", Some(json!({ "name": name })))["worker"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    pub fn patch(&self, worker: &str, field: &str, value: Value) {
        self.call(
            "PATCH",
            &format!("/api/workers/{worker}"),
            Some(json!({ "field": field, "value": value })),
        );
    }

    pub fn text(&self, sql: &str, id: &str) -> Option<String> {
        self.db
            .conn()
            .query_row(sql, params![id], |r| r.get(0))
            .ok()
    }

    pub fn worker(&self, id: &str, column: &str) -> Option<String> {
        self.text(&format!("SELECT {column} FROM workers WHERE id = ?1"), id)
    }

    pub fn drain(&self) -> Vec<Vec<u8>> {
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

    pub fn receive(&self, bytes: &[u8]) -> wobble_core::Result<ApplyDataOutcome> {
        apply_remote_data_envelope_on_db(&self.db, &self.ws, bytes)
    }

    pub fn receive_all(&self, envelopes: &[Vec<u8>]) {
        for bytes in envelopes {
            self.receive(bytes).unwrap();
        }
    }

    pub fn crdt(&self) -> WorksiteCrdt {
        let blob: Vec<u8> = self
            .db
            .conn()
            .query_row(
                "SELECT crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
                params![self.ws],
                |r| r.get(0),
            )
            .unwrap();
        WorksiteCrdt::from_bytes(&blob).unwrap()
    }

    pub fn capture(&self, mutate: impl FnOnce(&WorksiteCrdt) -> wobble_core::Result<()>) {
        let tx =
            Transaction::new_unchecked(self.db.conn(), TransactionBehavior::Immediate).unwrap();
        capture_worksite_mutation(&tx, &self.ws, mutate).unwrap();
        tx.commit().unwrap();
    }
}

pub fn exchange(a: &Peer, b: &Peer) {
    let (from_a, from_b) = (a.drain(), b.drain());
    b.receive_all(&from_a);
    a.receive_all(&from_b);
}

pub fn first_worksite(db: &Db) -> String {
    db.conn()
        .query_row("SELECT id FROM worksites LIMIT 1", [], |r| r.get(0))
        .unwrap()
}

/// Peer A sets the Worksite up with `prepare`, then Peer B joins it.
pub fn pair_after(prepare: impl FnOnce(&Peer)) -> (Peer, Peer) {
    let db = open_seeded(":memory:", &CounterId::new()).unwrap();
    let ws = first_worksite(&db);
    let identity = DeviceIdentity::generate("dev-a".to_owned()).unwrap();
    save_device_identity(db.conn(), &identity).unwrap();
    let a = Peer { db, ws, identity };
    prepare(&a);
    enable_worksite_sync(a.db.conn(), &a.ws, SyncMode::AlwaysAvailableDropbox, None).unwrap();

    let db = open_seeded(":memory:", &RandomId).unwrap();
    let identity = DeviceIdentity::generate("dev-b".to_owned()).unwrap();
    save_device_identity(db.conn(), &identity).unwrap();
    let b = Peer {
        db,
        ws: a.ws.clone(),
        identity,
    };
    let (epoch, epoch_id, key, mut registry) =
        load_current_epoch_material(a.db.conn(), &a.ws).unwrap();
    registry
        .add_peer(b.identity.peer_record(None, None, None))
        .unwrap();
    update_member_registry(a.db.conn(), &a.ws, &registry).unwrap();
    let snapshot =
        a.db.conn()
            .query_row("SELECT crdt_doc_blob FROM sync_worksite_state", [], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .unwrap();
    bootstrap_joined_worksite(
        b.db.conn(),
        &b.ws,
        SyncMode::AlwaysAvailableDropbox,
        epoch,
        epoch_id,
        &key,
        &registry,
        &snapshot,
        None,
        None,
    )
    .unwrap();
    a.drain();
    b.drain();
    (a, b)
}

pub fn pair() -> (Peer, Peer) {
    pair_after(|_| {})
}
