use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{duplex, AsyncWriteExt},
    time::timeout,
};
use wobble_core::{
    db::{open_seeded, Db},
    id::RandomId,
    persistence::worksite::list_worksites,
    sync::{capture::*, crypto::DeviceIdentity, SyncMode},
};
use wobble_sync::{
    arti::{adapter, protocol},
    Error, Host, Result,
};

#[derive(Clone)]
struct Peer(Arc<Mutex<Db>>);
impl Host for Peer {
    fn with_db<T>(&self, work: impl FnOnce(&Db) -> wobble_core::Result<T>) -> Result<T> {
        Ok(work(&self.0.lock().unwrap())?)
    }
}
impl Peer {
    fn new(id: &str) -> Self {
        let db = open_seeded(":memory:", &RandomId).unwrap();
        save_device_identity(db.conn(), &DeviceIdentity::generate(id.into()).unwrap()).unwrap();
        Self(Arc::new(Mutex::new(db)))
    }
    fn enable(&self) -> String {
        self.with_db(|db| {
            let ws = list_worksites(db.conn())?.remove(0).id;
            enable_worksite_sync_on_db(db, &ws, SyncMode::DirectArti, None)?;
            Ok(ws)
        })
        .unwrap()
    }
    fn state(&self, ws: &str) -> DirectState {
        self.with_db(|db| direct_state(db.conn(), ws)).unwrap()
    }
    fn pending(&self, ws: &str) -> usize {
        self.with_db(|db| direct_pending(db.conn(), ws))
            .unwrap()
            .len()
    }
    fn edit(&self, ws: &str, name: &str) {
        self.with_db(|db| {
            let tx = db.conn().unchecked_transaction()?;
            tx.execute("UPDATE worksites SET name=?2 WHERE id=?1", [ws, name])?;
            capture_worksite_mutation(&tx, ws, |doc| doc.set_worksite_name(name))?;
            tx.commit()?;
            Ok(())
        })
        .unwrap();
    }
    fn name(&self, ws: &str) -> String {
        self.with_db(|db| {
            Ok(db
                .conn()
                .query_row("SELECT name FROM worksites WHERE id=?1", [ws], |r| r.get(0))?)
        })
        .unwrap()
    }
    async fn add(&self, ws: &str, b: &Peer) {
        let ticket = self
            .with_db(|db| create_direct_invite(db.conn(), ws))
            .unwrap();
        let ticket = Invite::decode(&ticket.encode().unwrap()).unwrap();
        assert_eq!(ticket.endpoint, Some(onion_address(&self.state(ws).onion)));
        let (request, keys) = b.with_db(|db| direct_request(db.conn(), &ticket)).unwrap();
        for ready in [false, true] {
            if ready {
                self.with_db(|db| approve_join_request(db.conn(), ws, ticket.invite_id, &request))
                    .unwrap();
                assert_eq!(
                    self.with_db(|db| list_pending_approvals(db.conn(), ws))
                        .unwrap()
                        .len(),
                    1
                );
            }
            let (mut x, mut y) = duplex(256);
            let (sent, joined) = tokio::join!(
                protocol::accept(self, ws, &mut x),
                protocol::join(b, &mut y, &ticket, &request, &keys, false)
            );
            sent.unwrap();
            assert_eq!(joined.unwrap(), ready);
        }
        assert!(self
            .with_db(|db| list_pending_approvals(db.conn(), ws))
            .unwrap()
            .is_empty());
        assert_eq!(
            self.state(ws).peers[&b.state(ws).local],
            onion_address(&b.state(ws).onion)
        );
    }
    async fn sync(&self, ws: &str, peer: &Peer) -> Result<()> {
        let (mut x, mut y) = duplex(512);
        let remote = peer.state(ws).local;
        let (accepted, _) = tokio::try_join!(
            protocol::accept(peer, ws, &mut x),
            protocol::sync(self, ws, &mut y, &remote)
        )?;
        assert_eq!(accepted.as_deref(), Some(self.state(ws).local.as_str()));
        Ok(())
    }
}

#[tokio::test]
async fn three_peers_reconcile_offline_and_rotate_on_revocation() {
    timeout(Duration::from_secs(10), async {
        let (a, b, c) = (Peer::new("a"), Peer::new("b"), Peer::new("c"));
        let ws = a.enable();
        a.add(&ws, &b).await;
        a.add(&ws, &c).await;
        a.sync(&ws, &b).await.unwrap();
        a.edit(&ws, "Offline change");
        a.sync(&ws, &b).await.unwrap();
        assert_eq!(b.name(&ws), "Offline change");
        assert!(a.pending(&ws) > 0);
        assert!(a
            .with_db(|db| direct_pending_for(db.conn(), &ws, "b"))
            .unwrap()
            .is_empty());
        assert!(!a
            .with_db(|db| direct_pending_for(db.conn(), &ws, "c"))
            .unwrap()
            .is_empty());
        a.sync(&ws, &c).await.unwrap();
        assert_eq!(c.name(&ws), "Offline change");
        assert_eq!(a.pending(&ws), 0);
        let before = a.state(&ws);
        a.with_db(|db| revoke_peer_and_rotate_on_db(db, &ws, "c", None))
            .unwrap();
        let after = a.state(&ws);
        assert_ne!(before.onion, after.onion);
        assert_eq!(before.allowed.len(), after.allowed.len() + 1);
        a.sync(&ws, &b).await.unwrap();
        assert_eq!(b.state(&ws).peers["a"], onion_address(&after.onion));
        assert!(c.sync(&ws, &a).await.is_err());
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn revoking_offline_peer_prunes_direct_outbox_and_clears_pending() {
    timeout(Duration::from_secs(10), async {
        let (a, b, c) = (Peer::new("a"), Peer::new("b"), Peer::new("c"));
        let ws = a.enable();
        a.add(&ws, &b).await;
        a.add(&ws, &c).await;
        a.sync(&ws, &b).await.unwrap();
        a.edit(&ws, "Offline edit before revoke");
        a.sync(&ws, &b).await.unwrap();
        assert_eq!(b.name(&ws), "Offline edit before revoke");
        assert!(a
            .with_db(|db| direct_pending_for(db.conn(), &ws, "b"))
            .unwrap()
            .is_empty());
        assert!(!a
            .with_db(|db| direct_pending_for(db.conn(), &ws, "c"))
            .unwrap()
            .is_empty());
        a.with_db(|db| revoke_peer_and_rotate_on_db(db, &ws, "c", None))
            .unwrap();
        assert!(a
            .with_db(|db| direct_pending_for(db.conn(), &ws, "c"))
            .unwrap()
            .is_empty());
        a.sync(&ws, &b).await.unwrap();
        assert_eq!(a.pending(&ws), 0);
        let status = a
            .with_db(|db| {
                let req = wobble_core::handle::Request {
                    method: "GET".into(),
                    path: "/api/sync/status".into(),
                    headers: vec![("x-wobble-worksite".into(), ws.clone())],
                    query: String::new(),
                    body: None,
                };
                wobble_core::sync::api::dispatch(db, &req, false, false)
            })
            .unwrap();
        assert_eq!(status.body["pending"], false);
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn truncated_64mib_header_fails_without_preallocation() {
    timeout(Duration::from_secs(10), async {
        use tokio::io::AsyncReadExt;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        let ws = a.enable();
        let ticket = a
            .with_db(|db| create_direct_invite(db.conn(), &ws))
            .unwrap();
        let ticket = Invite::decode(&ticket.encode().unwrap()).unwrap();
        let (request, keys) = b.with_db(|db| direct_request(db.conn(), &ticket)).unwrap();
        let (mut server, mut client) = duplex(4096);
        let fake = tokio::spawn(async move {
            assert_eq!(server.read_u8().await.unwrap(), 2);
            for _ in 0..2 {
                let len = server.read_u32().await.unwrap() as usize;
                let mut buf = vec![0u8; len];
                server.read_exact(&mut buf).await.unwrap();
            }
            server.write_u32(64 * 1024 * 1024).await.unwrap();
            server.write_all(b"eof!").await.unwrap();
            server.shutdown().await.unwrap();
        });
        let result = protocol::join(&b, &mut client, &ticket, &request, &keys, false).await;
        fake.await.unwrap();
        assert_eq!(result, Err(Error::Network));
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn reject_oversize_before_reading_body() {
    timeout(Duration::from_secs(10), async {
        let a = Peer::new("a");
        let ws = a.enable();
        let (mut x, mut y) = duplex(512);
        y.write_u8(1).await.unwrap();
        y.write_u32(u32::MAX).await.unwrap();
        assert_eq!(
            protocol::accept(&a, &ws, &mut x).await,
            Err(Error::TooLarge)
        );
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn wait_for_reactor_lock_then_purge() {
    timeout(Duration::from_secs(10), async {
        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let parent =
            std::env::temp_dir().join(format!("wobble-{}", blake3::hash(&random).to_hex()));
        let root = parent.join("arti-state");
        std::fs::create_dir_all(root.join("state/hss")).unwrap();
        let lock = std::fs::File::create(root.join("state/hss/nick.lock")).unwrap();
        lock.lock().unwrap();
        let tor = adapter::SharedTor::new(root.clone());
        assert!(timeout(Duration::from_millis(60), tor.drain())
            .await
            .is_err());
        drop(lock);
        tor.purge().await.unwrap();
        assert!(!root.exists());
        std::fs::remove_dir(parent).unwrap();
    })
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "manual live Tor bootstrap and restricted onion round trip"]
async fn arti_live_tor_roundtrip() {
    use futures::StreamExt;
    use tokio::io::AsyncReadExt;
    let a = Peer::new("a");
    let ws = a.enable();
    let state = a.state(&ws);
    let dir = std::env::temp_dir().join(format!("wobble-live-{}", state.nickname));
    let tor = adapter::SharedTor::new(dir.join("arti-state"));
    // A cold Tor bootstrap and descriptor publication may take several minutes.
    let (service, incoming) = timeout(
        Duration::from_secs(180),
        tor.launch(&state.nickname, &state.onion, &state.allowed),
    )
    .await
    .unwrap()
    .unwrap();
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        tokio::pin!(incoming);
        let mut stream = incoming.next().await.unwrap().unwrap();
        timeout(Duration::from_secs(10), async {
            assert_eq!(stream.read_u8().await.unwrap(), 7);
            stream.write_u8(8).await.unwrap();
            stream.flush().await.unwrap()
        })
        .await
        .unwrap();
        let _ = done_rx.await;
    });
    let mut stream = timeout(Duration::from_secs(180), async {
        loop {
            if let Ok(s) = tor.connect(&onion_address(&state.onion), &state.auth).await {
                break s;
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    })
    .await
    .unwrap();
    timeout(Duration::from_secs(10), async {
        stream.write_u8(7).await.unwrap();
        stream.flush().await.unwrap();
        assert_eq!(stream.read_u8().await.unwrap(), 8);
        let _ = done_tx.send(());
        server.await.unwrap();
    })
    .await
    .unwrap();
    drop(stream);
    drop(service);
    tor.purge().await.unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[tokio::test]
async fn audit_same_removal() {
    let (a, b, c) = (Peer::new("a"), Peer::new("b"), Peer::new("c"));
    let ws = a.enable();
    a.add(&ws, &c).await;
    a.add(&ws, &b).await;
    a.edit(&ws, "Different frontier");
    let ra = a
        .with_db(|db| revoke_peer_and_rotate_on_db(db, &ws, "c", None))
        .unwrap();
    let rb = b
        .with_db(|db| revoke_peer_and_rotate_on_db(db, &ws, "c", None))
        .unwrap();
    b.with_db(|db| apply_remote_key_rotation_on_db(db, &ws, &ra))
        .unwrap();
    a.with_db(|db| apply_remote_key_rotation_on_db(db, &ws, &rb))
        .unwrap();
    let merge = a
        .with_db(|db| direct_rotations(db.conn(), &ws, 5))
        .unwrap()
        .pop()
        .unwrap();
    b.with_db(|db| apply_remote_key_rotation_on_db(db, &ws, &merge))
        .unwrap();
}
#[tokio::test]
async fn audit_mutual_removal() {
    let (a, b) = (Peer::new("a"), Peer::new("b"));
    let ws = a.enable();
    a.add(&ws, &b).await;
    a.sync(&ws, &b).await.unwrap();
    let left = a
        .with_db(|db| revoke_peer_and_rotate_on_db(db, &ws, "b", None))
        .unwrap();
    let right = b
        .with_db(|db| revoke_peer_and_rotate_on_db(db, &ws, "a", None))
        .unwrap();
    assert!(a.state(&ws).peers.is_empty() && b.state(&ws).peers.is_empty());
    assert!(a.sync(&ws, &b).await.is_err());
    // Disconnected peers need independently supplied signed evidence.
    a.with_db(|db| apply_remote_key_rotation_on_db(db, &ws, &right))
        .unwrap();
    b.with_db(|db| apply_remote_key_rotation_on_db(db, &ws, &left))
        .unwrap();
    for p in [a, b] {
        let state = p
            .with_db(|db| wobble_core::sync::lifecycle::worksite_sync_status(db.conn(), &ws))
            .unwrap()
            .1;
        assert_eq!(state, wobble_core::sync::LifecycleState::PeerConflictHalted);
    }
}
