mod server;
use server::Server;
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};
use wobble_core::{
    db::{open_seeded, Db},
    id::RandomId,
    persistence::worksite::*,
    sync::{capture::*, crypto::*},
};
use wobble_sync::{
    oauth::{validate_browser_url, PendingOAuth},
    *,
};
use zeroize::Zeroizing;

#[derive(Clone)]
struct Peer(Arc<Mutex<Db>>, Arc<AtomicUsize>);
impl Host for Peer {
    fn sync_updated(&self, _ws: &str) {
        self.1.fetch_add(1, Ordering::SeqCst);
    }
    fn delivery_updated(&self, _ws: &str) {}
    /// Batches of one change or a few, however fast the machine is.
    fn held_batch(&self) -> Duration {
        Duration::from_millis(1)
    }
    fn with_db<T>(&self, work: impl FnOnce(&Db) -> wobble_core::Result<T>) -> Result<T> {
        Ok(work(&self.0.lock().unwrap())?)
    }
}
impl Peer {
    fn new(id: &str) -> Self {
        let db = open_seeded(":memory:", &RandomId).unwrap();
        save_device_identity(db.conn(), &DeviceIdentity::generate(id.into()).unwrap()).unwrap();
        let account_id = format!("dbid:{id}");
        save_dropbox_account(
            db.conn(),
            &DropboxAccount {
                refresh_token: Zeroizing::new(account_id.clone()),
                account_id,
                email: None,
            },
        )
        .unwrap();
        Self(Arc::new(Mutex::new(db)), Arc::default())
    }
    fn api(&self, s: &Server) -> DropboxApiTransport<Self> {
        DropboxApiTransport::fixture(self.clone(), s.port).unwrap()
    }
    fn ws(&self) -> String {
        self.with_db(|db| Ok(list_worksites(db.conn())?.remove(0).id))
            .unwrap()
    }
    fn site(&self) -> SyncedWorksite {
        self.with_db(|db| Ok(list_synced_worksites(db.conn())?.remove(0)))
            .unwrap()
    }
    fn edit(&self, name: &str) {
        let ws = self.site().worksite_id;
        self.with_db(|db| {
            let tx = db.conn().unchecked_transaction()?;
            let local = find_worksite(&tx, &ws)?.unwrap();
            save_worksite_name(&tx, &local, name)?;
            capture_worksite_mutation(&tx, &ws, |doc| doc.set_worksite_name(name))?;
            tx.commit()?;
            Ok(())
        })
        .unwrap()
    }
    fn set_goal(&self, goal: i64) {
        let ws = self.site().worksite_id;
        self.with_db(|db| {
            let tx = db.conn().unchecked_transaction()?;
            let local = find_worksite(&tx, &ws)?.unwrap();
            save_worksite_committee_goal(&tx, &local, goal)?;
            capture_worksite_mutation(&tx, &ws, |doc| doc.set_committee_goal(goal))?;
            tx.commit()?;
            Ok(())
        })
        .unwrap()
    }
    fn goal(&self) -> i64 {
        let ws = self.site().worksite_id;
        self.with_db(|db| Ok(find_worksite(db.conn(), &ws)?.unwrap().committee_goal))
            .unwrap()
    }
    fn name(&self) -> String {
        let ws = self.site().worksite_id;
        self.with_db(|db| Ok(find_worksite(db.conn(), &ws)?.unwrap().name))
            .unwrap()
    }
    fn coordinator(&self, s: &Server) -> SyncCoordinator<Self> {
        let port = s.port;
        SyncCoordinator::new(self.clone(), move |peer, _| {
            Ok(Some(Arc::new(DropboxApiTransport::fixture(
                peer.clone(),
                port,
            )?)))
        })
    }
    async fn add(&self, s: &Server, joiner: &Self, id: &str) {
        let api = self.api(s);
        let other = joiner.api(s);
        let ticket = api
            .invite(&self.site().worksite_id, &format!("dbid:{id}"))
            .await
            .unwrap();
        let request = other.submit(&ticket).await.unwrap();
        api.approve(&self.site().worksite_id, &ticket)
            .await
            .unwrap();
        other
            .receive_approval(&ticket, &request, false)
            .await
            .unwrap();
    }
}
async fn until(mut ready: impl FnMut() -> bool) {
    timeout(Duration::from_secs(10), async {
        while !ready() {
            sleep(Duration::from_millis(25)).await
        }
    })
    .await
    .expect("mock sync timed out")
}
async fn get(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream
        .write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut s = String::new();
    stream.read_to_string(&mut s).await.unwrap();
    s
}

fn unwrap_account(peer: &Peer, check: impl FnOnce(&DropboxAccount)) {
    peer.with_db(|db| {
        let account = load_dropbox_account(db.conn())?.unwrap();
        check(&account);
        Ok(())
    })
    .unwrap();
}

fn callback_port(redirect: &str) -> u16 {
    let url = url::Url::parse(redirect).unwrap();
    assert_eq!(
        (url.host_str(), url.path()),
        (Some("127.0.0.1"), "/callback")
    );
    url.port().unwrap()
}

#[tokio::test]
async fn pkce_port_fallback_state_single_callback_and_refresh() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let peer = Peer::new("a");
        let api = peer.api(&s);
        peer.with_db(|db| clear_dropbox_account(db.conn())).unwrap();
        // The other tests' servers and connections get any free port, on Linux this one too. Then
        // it is occupied already.
        let occupied = TcpListener::bind(("127.0.0.1", 53682)).await.ok();
        let oauth = PendingOAuth::bind("fixture").await.unwrap();
        let link = oauth.browser_url().unwrap();
        assert!(
            validate_browser_url("https://www.dropbox.com.evil.invalid/oauth2/authorize?").is_err()
        );
        assert!(validate_browser_url("http://127.0.0.1/oauth2/authorize?").is_err());
        let url = url::Url::parse(&link).unwrap();
        let args: std::collections::BTreeMap<_, _> = url.query_pairs().collect();
        assert_eq!(args["code_challenge_method"], "S256");
        assert_eq!(args["token_access_type"], "offline");
        let port = callback_port(&args["redirect_uri"]);
        assert!(occupied.is_none() || port != 53682);
        s.state().challenge = args["code_challenge"].to_string();
        let receiver = api.clone();
        let task = tokio::spawn(async move { receiver.authorize(oauth).await });
        assert!(get(port, "/callback?code=valid&state=bad")
            .await
            .contains("400"));
        assert!(get(
            port,
            &format!("/callback?code=valid&state={}", args["state"])
        )
        .await
        .contains("200"));
        task.await.unwrap().unwrap();
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
        unwrap_account(&peer, |account| {
            assert_eq!(account.account_id, "dbid:a");
            assert_eq!(account.email.as_deref(), Some("organizer@example.test"));
        });
        // A failing users/get_current_account never fails OAuth; metadata falls back to None.
        peer.with_db(|db| clear_dropbox_account(db.conn())).unwrap();
        let oauth = PendingOAuth::bind("fixture").await.unwrap();
        let link = oauth.browser_url().unwrap();
        let url = url::Url::parse(&link).unwrap();
        let args: std::collections::BTreeMap<_, _> = url.query_pairs().collect();
        let port = callback_port(&args["redirect_uri"]);
        s.state().challenge = args["code_challenge"].to_string();
        s.state().fail_account = true;
        let receiver = api.clone();
        let task = tokio::spawn(async move { receiver.authorize(oauth).await });
        assert!(get(
            port,
            &format!("/callback?code=valid&state={}", args["state"])
        )
        .await
        .contains("200"));
        task.await.unwrap().unwrap();
        unwrap_account(&peer, |account| {
            assert_eq!(account.account_id, "dbid:a");
            assert_eq!(account.email, None);
        });
        s.state().unauthorized = true;
        api.enable(&peer.ws()).await.unwrap();
        assert_eq!(
            s.state()
                .calls
                .iter()
                .filter(|c| c.starts_with("/oauth2/token"))
                .count(),
            3
        );
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn invitation_errors_expiry_decline_cancel_and_rotation() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let a = Peer::new("a");
        let b = Peer::new("b");
        let api = a.api(&s);
        let ws = a.ws();
        api.enable(&ws).await.unwrap();
        let ticket = api.invite(&ws, "dbid:c").await.unwrap();
        assert!(matches!(
            b.api(&s).submit(&ticket).await,
            Err(Error::EmailMismatch)
        ));
        api.decline(&ws, &ticket.invite_id).await.unwrap();
        let ticket = api.invite(&ws, "dbid:b").await.unwrap();
        s.state().unverified = true;
        assert!(matches!(
            b.api(&s).submit(&ticket).await,
            Err(Error::UnverifiedEmail)
        ));
        s.state().unverified = false;
        api.cancel(&ws, &ticket.invite_id).await.unwrap();
        let expired = api.invite(&ws, "dbid:e").await.unwrap();
        api.cleanup_expired(&ws, expired.submit_by).await.unwrap();
        assert_eq!(
            s.state()
                .calls
                .iter()
                .filter(|c| c.starts_with("sharing/check_remove"))
                .count(),
            3
        );
        let ticket = api.invite(&ws, "dbid:b").await.unwrap();
        let request = b.api(&s).submit(&ticket).await.unwrap();
        api.cleanup_expired(&ws, ticket.submit_by + 1)
            .await
            .unwrap();
        assert_eq!(
            a.with_db(|db| pending_access(db.conn(), &ws))
                .unwrap()
                .len(),
            1
        );
        a.add(&s, &Peer::new("c"), "c").await;
        let rotation = a
            .with_db(|db| list_pending_outbox(db.conn(), &ws, 1))
            .unwrap()
            .pop()
            .unwrap();
        api.publish(&a.site(), &rotation.bytes).await.unwrap();
        assert_eq!(
            b.api(&s).receive_approval(&ticket, &request, false).await,
            Err(Error::RevokedDuringInvite)
        );
    })
    .await
    .expect("test timed out");
}
#[tokio::test]
async fn quota_backoff_oversize_before_download_and_reset_healing() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let a = Peer::new("a");
        let api = a.api(&s);
        s.state().throttle = 2;
        let start = tokio::time::Instant::now();
        api.enable(&a.ws()).await.unwrap();
        assert!(start.elapsed() >= Duration::from_millis(750));
        s.state().oversize = true;
        assert_eq!(
            api.fetch_unseen(&a.site()).await.unwrap().envelopes.len(),
            1
        );
        assert_eq!(
            s.state()
                .calls
                .iter()
                .filter(|c| c.starts_with("files/download"))
                .count(),
            1
        );
        s.state().oversize = false;
        s.state().reset = true;
        a.with_db(|db| {
            update_dropbox_sync_metadata(
                db.conn(),
                &list_synced_worksites(db.conn())?[0].worksite_id,
                Some("1"),
                Some("0"),
            )
        })
        .unwrap();
        let c = a.coordinator(&s);
        c.start_after_unlock().await.unwrap();
        until(|| {
            s.state()
                .calls
                .iter()
                .filter(|c| *c == "Snapshot:1")
                .count()
                >= 2
        })
        .await;
        c.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}
#[tokio::test]
async fn three_peers_longpoll_membership_and_ack_gated_gc() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b, c) = (Peer::new("a"), Peer::new("b"), Peer::new("c"));
        a.api(&s).enable(&a.ws()).await.unwrap();
        a.add(&s, &c, "c").await;
        a.add(&s, &b, "b").await;
        let (ca, cb, cc) = (a.coordinator(&s), b.coordinator(&s), c.coordinator(&s));
        ca.start_after_unlock().await.unwrap();
        cb.start_after_unlock().await.unwrap();
        cc.start_after_unlock().await.unwrap();
        until(|| c.site().epoch == 3).await;
        let _paused = cc.quiesce().await;
        b.edit("Live");
        until(|| a.name() == "Live").await;
        assert!(!s
            .state()
            .calls
            .iter()
            .any(|c| c.starts_with("files/delete_batch")));
        _paused.resume().unwrap();
        until(|| c.name() == "Live").await;
        until(|| {
            s.state()
                .calls
                .iter()
                .any(|c| c.starts_with("files/delete_batch"))
        })
        .await;
        assert!(s
            .state()
            .calls
            .iter()
            .any(|c| c.starts_with("files/list_folder/longpoll")));
        ca.shutdown().await.unwrap();
        cb.shutdown().await.unwrap();
        cc.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}
#[tokio::test]
async fn out_of_order_delivery_is_drained() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        let api = a.api(&s);
        api.enable(&a.ws()).await.unwrap();
        a.add(&s, &b, "b").await;
        a.edit("First");
        a.edit("Second");
        let site = a.site();
        let queue = a
            .with_db(|db| list_pending_outbox(db.conn(), &site.worksite_id, 8))
            .unwrap();
        for item in queue.iter().rev() {
            api.publish(&site, &item.bytes).await.unwrap()
        }
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.name() == "Second").await;
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}
#[tokio::test]
async fn owner_revocation_is_ordered_and_offline_peer_recovers_after_wipe() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b, c) = (Peer::new("a"), Peer::new("b"), Peer::new("c"));
        let ws = a.ws();
        a.api(&s).enable(&ws).await.unwrap();
        a.add(&s, &b, "b").await;
        b.add(&s, &c, "c").await;
        let api = b.api(&s);
        s.state().calls.clear();
        s.state().fail_rotation = true;
        assert!(api.revoke(&ws, "a").await.is_err());
        assert!(!s.state().owner_denied);
        s.state().fail_rotation = false;
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        // The server logs an upload before it replies. Stopping in that gap makes
        // shutdown send the rotation again, so wait until it counts as delivered.
        until(|| {
            b.with_db(|db| list_pending_outbox(db.conn(), &ws, 1))
                .unwrap()
                .is_empty()
        })
        .await;
        cb.shutdown().await.unwrap();
        {
            let mut state = s.state();
            assert!(state.owner_denied);
            let mut calls = state.calls.iter();
            for event in [
                "sharing/share_folder:",
                "sharing/add_folder_member:2",
                "Snapshot:2",
                "rotation:2",
                "sharing/remove_folder_member:1",
                "rotation:1",
            ] {
                assert!(
                    calls.any(|c| c == event),
                    "missing {event} in {:?}",
                    state.calls
                );
            }
            assert_eq!(
                state.calls.iter().filter(|c| *c == "rotation:2").count(),
                2,
                "new folder rotation retried"
            );
            state.folders.get_mut("1").unwrap().wipe();
        }
        let cc = c.coordinator(&s);
        cc.start_after_unlock().await.unwrap();
        until(|| c.site().epoch == 4).await;
        assert_eq!(c.site().dropbox_shared_folder_id.as_deref(), Some("2"));
        cc.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn returning_peer_walks_two_rotations_and_old_pointer_is_repaired() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b, c, d) = (
            Peer::new("a"),
            Peer::new("b"),
            Peer::new("c"),
            Peer::new("d"),
        );
        let ws = a.ws();
        let api = a.api(&s);
        api.enable(&ws).await.unwrap();
        for (peer, id) in [(&b, "b"), (&d, "d"), (&c, "c")] {
            a.add(&s, peer, id).await;
        }
        api.revoke(&ws, "b").await.unwrap();
        s.state().folders.get_mut("1").unwrap().wipe();
        api.maintain(&a.site()).await.unwrap();
        assert_eq!(s.state().folders["1"].files.len(), 1);
        api.revoke(&ws, "d").await.unwrap();
        let cc = c.coordinator(&s);
        cc.start_after_unlock().await.unwrap();
        until(|| c.site().epoch == 6).await;
        assert_eq!(c.site().dropbox_shared_folder_id.as_deref(), Some("3"));
        cc.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn offline_edit_survives_rotation_and_flushes_before_ack() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b, c) = (Peer::new("a"), Peer::new("b"), Peer::new("c"));
        let ws = a.ws();
        a.api(&s).enable(&ws).await.unwrap();
        a.add(&s, &c, "c").await;
        a.add(&s, &b, "b").await;
        b.edit("Offline");
        a.set_goal(17);
        a.api(&s).revoke(&ws, "c").await.unwrap();
        s.state().calls.clear();
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.goal() == 17 && s.state().calls.iter().any(|v| v == "Ack:2")).await;
        {
            let state = s.state();
            let idx = |kind: &str| state.calls.iter().position(|v| v == kind).unwrap();
            assert!(idx("Delta:2") < idx("Ack:2"));
            assert!(!state.calls.iter().any(|v| v == "Delta:1"));
        }
        let ca = a.coordinator(&s);
        ca.start_after_unlock().await.unwrap();
        until(|| a.name() == "Offline").await;
        assert_eq!(b.name(), a.name());
        assert_eq!(b.goal(), a.goal());
        ca.shutdown().await.unwrap();
        cb.shutdown().await.unwrap();
    })
    .await
    .unwrap()
}

impl Peer {
    fn pending(&self) -> Vec<OutboxEntry> {
        let ws = self.site().worksite_id;
        self.with_db(|db| list_pending_outbox(db.conn(), &ws, 16))
            .unwrap()
    }
    async fn deliver(&self, s: &Server) {
        let site = self.site();
        for row in self.pending() {
            self.api(s).publish(&site, &row.bytes).await.unwrap();
            self.with_db(|db| {
                mark_outbox_delivered(db.conn(), &site.worksite_id, &row.envelope_id)
            })
            .unwrap();
        }
    }
}

#[tokio::test]
async fn joiner_advances_past_prejoin_delta_and_collects_new_edits() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        s.state().page_size = 1;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        a.api(&s).enable(&a.ws()).await.unwrap();
        a.edit("Before");
        let old = a.pending().remove(0).bytes;
        a.deliver(&s).await;
        a.add(&s, &b, "b").await;
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.site().dropbox_cursor.is_some() && s.state().calls.iter().any(|c| c == "Ack:1"))
            .await;
        assert!(s.state().folders["1"]
            .files
            .values()
            .any(|file| file == &old));
        let cursor = b.site().dropbox_cursor;
        a.edit("After");
        let ca = a.coordinator(&s);
        ca.start_after_unlock().await.unwrap();
        until(|| {
            b.name() == "After"
                && b.site().dropbox_cursor != cursor
                && s.state().deleted.iter().any(|k| k == "Delta")
        })
        .await;
        assert!(s.state().calls.iter().any(|c| c == "has_more"));
        ca.shutdown().await.unwrap();
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn late_old_folder_edit_crosses_rotation_after_last_page() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b, c, d) = (
            Peer::new("a"),
            Peer::new("b"),
            Peer::new("c"),
            Peer::new("d"),
        );
        let ws = a.ws();
        a.api(&s).enable(&ws).await.unwrap();
        a.add(&s, &c, "c").await;
        a.add(&s, &d, "d").await;
        a.add(&s, &b, "b").await;
        let last = a.pending().pop().unwrap();
        d.with_db(|db| apply_remote_key_rotation_on_db(db, &ws, &last.bytes))
            .unwrap();
        assert_eq!(d.site().epoch, b.site().epoch);
        a.api(&s).revoke(&ws, "c").await.unwrap();
        d.edit("Late survivor");
        d.deliver(&s).await;
        s.state().page_size = 1;
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.site().epoch == 5 && b.pending().is_empty()).await;
        assert_eq!(b.name(), "Late survivor");
        assert!(s
            .state()
            .uploads
            .contains(&("dbid:b".into(), "Snapshot".into(), "2".into())));
        let ca = a.coordinator(&s);
        ca.start_after_unlock().await.unwrap();
        until(|| a.name() == "Late survivor").await;
        ca.shutdown().await.unwrap();
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn approval_upload_replays_exact_bytes_after_restart() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        let ws = a.ws();
        let api = a.api(&s);
        api.enable(&ws).await.unwrap();
        let ticket = api.invite(&ws, "dbid:b").await.unwrap();
        let request = b.api(&s).submit(&ticket).await.unwrap();
        s.state().fail_approval = true;
        assert!(api.approve(&ws, &ticket).await.is_err());
        let pending = || {
            a.with_db(|db| list_pending_approvals(db.conn(), &ws))
                .unwrap()
        };
        let row = pending().pop().unwrap();
        assert_eq!(row.target.as_deref(), Some("dbid:b"));
        assert!(a
            .with_db(|db| pending_access(db.conn(), &ws))
            .unwrap()
            .is_empty());
        let ca = a.coordinator(&s);
        ca.start_after_unlock().await.unwrap();
        until(|| pending().is_empty()).await;
        assert!(s.state().folders["1"]
            .files
            .values()
            .any(|file| file == &row.bytes));
        b.api(&s)
            .receive_approval(&ticket, &request, false)
            .await
            .unwrap();
        assert_eq!(b.site().epoch, 2);
        assert_eq!(a.site().epoch, 2);
        ca.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn already_removed_retries_pointer_and_cleans_late_invite() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        let ws = a.ws();
        let api = a.api(&s);
        api.enable(&ws).await.unwrap();
        let late = api.invite(&ws, "dbid:b").await.unwrap();
        s.state().modified = Some("2099-01-01T00:00:00Z".into());
        b.api(&s).submit(&late).await.unwrap();
        api.cleanup_expired(&ws, late.submit_by + 1).await.unwrap();
        assert!(!s.state().folders["1"].access("dbid:b"));
        let expired = api.invite(&ws, "dbid:d").await.unwrap();
        s.state()
            .folders
            .get_mut("1")
            .unwrap()
            .pending
            .remove("dbid:d");
        api.cleanup_expired(&ws, expired.submit_by + 1)
            .await
            .unwrap();
        assert!(a
            .with_db(|db| pending_access(db.conn(), &ws))
            .unwrap()
            .is_empty());
        s.state().modified = None;
        a.add(&s, &b, "b").await;
        s.state().fail_pointer = true;
        assert!(api.revoke(&ws, "b").await.is_err());
        assert!(!s.state().folders["1"].access("dbid:b"));
        assert!(matches!(
            b.api(&s).fetch_unseen(&b.site()).await,
            Err(Error::AccessDenied)
        ));
        let ca = a.coordinator(&s);
        ca.start_after_unlock().await.unwrap();
        until(|| a.pending().is_empty()).await;
        assert_eq!(
            s.state()
                .calls
                .iter()
                .filter(|v| *v == "not_a_member")
                .count(),
            2
        );
        ca.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn longpoll_honors_server_backoff() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let a = Peer::new("a");
        let api = a.api(&s);
        api.enable(&a.ws()).await.unwrap();
        s.state().backoff = 1;
        let watch = api.subscribe(&a.site()).await.unwrap();
        let start = tokio::time::Instant::now();
        watch.await.unwrap();
        assert!(start.elapsed() >= Duration::from_secs(1));
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn poison_and_unverified_rotations_do_not_block_recovery() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b, c) = (Peer::new("a"), Peer::new("b"), Peer::new("c"));
        let ws = a.ws();
        let api = a.api(&s);
        api.enable(&ws).await.unwrap();
        a.add(&s, &c, "c").await;
        a.add(&s, &b, "b").await;
        let signed = a.pending().pop().unwrap().bytes;
        let spam = (1..=70)
            .map(|i| {
                let mut bad = signed.clone();
                *bad.last_mut().unwrap() ^= i;
                assert!(b
                    .with_db(|db| verify_rotation_candidate(db.conn(), &ws, &bad))
                    .is_err());
                bad
            })
            .collect();
        api.revoke(&ws, "c").await.unwrap();
        s.state().folders.get_mut("1").unwrap().wipe();
        s.state().share_spam("dbid:b", spam);
        let poison = b"malformed".to_vec();
        let mut corrupt = signed;
        *corrupt.last_mut().unwrap() ^= 1;
        {
            let mut state = s.state();
            let f = state.folders.get_mut("2").unwrap();
            f.inject(poison.clone());
            f.inject(corrupt.clone());
        }
        a.edit("Still live");
        let mut broken = a.pending().pop().unwrap().bytes;
        *broken.last_mut().unwrap() ^= 1;
        s.state()
            .folders
            .get_mut("2")
            .unwrap()
            .inject(broken.clone());
        a.deliver(&s).await;
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.name() == "Still live" && b.site().dropbox_cursor.is_some()).await;
        for file in [poison, corrupt, broken] {
            assert!(s.state().folders["2"].files.values().any(|v| v == &file))
        }
        assert!(
            s.state()
                .calls
                .iter()
                .filter(|c| *c == "files/download:0")
                .count()
                == 0
        );
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn simultaneous_revocations_remove_both_accounts() {
    timeout(Duration::from_secs(10), merge_branches(false))
        .await
        .unwrap()
}
#[tokio::test]
async fn simultaneous_revocations_leave_revoked_folder_owner_behind() {
    timeout(Duration::from_secs(10), merge_branches(true))
        .await
        .unwrap()
}
async fn merge_branches(transfer: bool) {
    let s = Server::start().await;
    let (a, b, c, d) = (
        Peer::new("a"),
        Peer::new("b"),
        Peer::new("c"),
        Peer::new("d"),
    );
    let ws = a.ws();
    a.api(&s).enable(&ws).await.unwrap();
    a.add(&s, &c, "c").await;
    a.add(&s, &d, "d").await;
    a.add(&s, &b, "b").await;
    let fork = b.site().epoch;
    a.api(&s).revoke(&ws, "c").await.unwrap();
    b.api(&s).revoke(&ws, "d").await.unwrap();
    assert!(s.state().folders["2"].access("dbid:d"));
    assert!(s.state().folders["3"].access("dbid:c"));
    if transfer {
        s.state().folders.get_mut("2").unwrap().transfer("dbid:d");
    }
    let ca = a.coordinator(&s);
    ca.start_after_unlock().await.unwrap();
    until(|| a.site().epoch == fork + 2 && a.pending().is_empty()).await;
    let cb = b.coordinator(&s);
    cb.start_after_unlock().await.unwrap();
    until(|| b.site().epoch == fork + 2 && b.pending().is_empty()).await;
    assert_eq!(
        a.site().dropbox_shared_folder_id,
        b.site().dropbox_shared_folder_id
    );
    assert_eq!(s.state().owner_denied, transfer);
    assert_eq!(a.site().dropbox_shared_folder_id.as_deref(), Some("4"));
    for peer in [&a, &b] {
        let registry = peer
            .with_db(|db| Ok(load_current_epoch_material(db.conn(), &ws)?.3))
            .unwrap();
        assert!(registry.cutoffs.contains_key("c") && registry.cutoffs.contains_key("d"));
    }
    for ns in ["2", "3", "4"] {
        for peer in ["dbid:c", "dbid:d"] {
            assert_eq!(
                s.state().folders[ns].access(peer),
                transfer && ns == "2" && peer == "dbid:d"
            )
        }
    }
    for peer in [c, d] {
        assert!(matches!(
            peer.api(&s).publish(&a.site(), b"denied").await,
            Err(Error::AccessDenied)
        ));
    }
    ca.shutdown().await.unwrap();
    cb.shutdown().await.unwrap();
}

#[tokio::test]
async fn gc_prunes_superseded_files_without_repair_echoes() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        a.api(&s).enable(&a.ws()).await.unwrap();
        a.add(&s, &b, "b").await;
        let (ca, cb) = (a.coordinator(&s), b.coordinator(&s));
        ca.start_after_unlock().await.unwrap();
        cb.start_after_unlock().await.unwrap();
        until(|| s.state().calls.iter().filter(|c| *c == "Ack:1").count() >= 2).await;
        for (i, name) in ["First", "Second"].into_iter().enumerate() {
            a.edit(name);
            until(|| {
                b.name() == name && s.state().deleted.iter().filter(|c| *c == "Delta").count() > i
            })
            .await;
        }
        let snapshots = || {
            s.state()
                .calls
                .iter()
                .filter(|c| *c == "Snapshot:1")
                .count()
        };
        until(|| {
            let state = s.state();
            state.deleted.iter().any(|v| v == "Snapshot")
                && state.deleted.iter().any(|v| v == "Ack")
        })
        .await;
        sleep(Duration::from_millis(350)).await;
        let count = snapshots();
        assert!(count <= 5, "unexpected repairs: {count}");
        sleep(Duration::from_millis(400)).await;
        assert_eq!(snapshots(), count);
        ca.shutdown().await.unwrap();
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn offline_retries_back_off_without_rescans_and_cancel_immediately() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let a = Peer::new("a");
        let ws = a.ws();
        a.api(&s).enable(&ws).await.unwrap();
        a.with_db(|db| update_dropbox_sync_metadata(db.conn(), &ws, Some("1"), Some("1")))
            .unwrap();
        s.state().offline = true;
        let ca = a.coordinator(&s);
        ca.start_after_unlock().await.unwrap();
        until(|| s.state().failures.len() >= 3).await;
        {
            let state = s.state();
            let times = &state.failures;
            assert!(times[1] - times[0] >= Duration::from_millis(500));
            assert!(times[2] - times[1] >= Duration::from_secs(1));
            assert!(times[2] - times[1] > times[1] - times[0]);
            assert!(!state
                .calls
                .iter()
                .any(|v| v == "files/list_folder:1" || v.starts_with("sharing/list_mountable")));
        }
        let start = tokio::time::Instant::now();
        let guard = ca.quiesce().await;
        assert!(start.elapsed() < Duration::from_millis(300));
        drop(guard);
        ca.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn same_epoch_fork_recovers_from_snapshot_before_cursor() {
    timeout(Duration::from_secs(10), async {
        use wobble_core::sync::crypto::{DataEnvelope, DataEnvelopeKind};
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        let ws = a.ws();
        a.api(&s).enable(&ws).await.unwrap();
        a.add(&s, &b, "b").await;
        a.edit("Recovered branch");
        let (snapshot, fork) = a
            .with_db(|db| {
                let (epoch, mut id, key, _) = load_current_epoch_material(db.conn(), &ws)?;
                id[0] ^= 1;
                let me = load_device_identity(db.conn())?.unwrap();
                let (_, bytes, _) = DataEnvelope::seal(
                    DataEnvelopeKind::Delta,
                    epoch,
                    id,
                    &key,
                    &me,
                    &ws,
                    vec![],
                    vec![],
                )?;
                Ok((seal_snapshot(db.conn(), &ws)?, bytes))
            })
            .unwrap();
        {
            let mut state = s.state();
            let folder = state.folders.get_mut("1").unwrap();
            folder.inject(snapshot);
            folder.inject(fork);
        }
        // Skip the preceding snapshot on normal catch-up.
        b.with_db(|db| update_dropbox_sync_metadata(db.conn(), &ws, Some("1"), Some("4")))
            .unwrap();
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.name() == "Recovered branch" && b.site().dropbox_cursor.as_deref() != Some("4"))
            .await;
        cb.shutdown().await.unwrap();
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn denied_removal_requires_confirmed_ownership() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        let ws = a.ws();
        let api = a.api(&s);
        api.enable(&ws).await.unwrap();
        a.add(&s, &b, "b").await;
        s.state().deny_removal = true;
        assert_eq!(api.revoke(&ws, "b").await, Err(Error::AccessDenied));
        assert!(!a.pending().is_empty());
        let state = s.state();
        assert!(state
            .calls
            .iter()
            .any(|c| c == "sharing/list_folder_members:1"));
        assert!(state.folders["1"].access("dbid:b"));
        assert!(!state.folders["2"].access("dbid:b"));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn audit_chain_after_restart() {
    let s = Server::start().await;
    let (a, b, c, d) = (
        Peer::new("a"),
        Peer::new("b"),
        Peer::new("c"),
        Peer::new("d"),
    );
    a.api(&s).enable(&a.ws()).await.unwrap();
    a.add(&s, &b, "b").await;
    a.deliver(&s).await;
    a.add(&s, &c, "c").await;
    a.deliver(&s).await;
    c.add(&s, &d, "d").await;
    c.deliver(&s).await;
    d.edit("Newest");
    d.deliver(&s).await;
    for _ in 0..2 {
        let count = s.state().calls.iter().filter(|v| *v == "Ack:1").count();
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| s.state().calls.iter().filter(|v| *v == "Ack:1").count() > count).await;
        cb.shutdown().await.unwrap();
    }
    assert_eq!((b.site().epoch, b.name()), (4, "Newest".into()));
}

#[tokio::test]
async fn audit_other_worksite_invite() {
    let s = Server::start().await;
    let (a, b) = (Peer::new("a"), Peer::new("b"));
    a.api(&s).enable(&a.ws()).await.unwrap();
    b.api(&s).enable(&b.ws()).await.unwrap();
    let ticket = a.api(&s).invite(&a.ws(), "dbid:b").await.unwrap();
    let cb = b.coordinator(&s);
    cb.start_after_unlock().await.unwrap();
    until(|| b.site().dropbox_cursor.is_some()).await;
    cb.shutdown().await.unwrap();
    assert!(!s
        .state()
        .calls
        .iter()
        .any(|v| v == "sharing/mount_folder:1"));
    b.api(&s).submit(&ticket).await.unwrap();
}

#[tokio::test]
async fn audit_future_snapshot() {
    let s = Server::start().await;
    let (a, b, c) = (Peer::new("a"), Peer::new("b"), Peer::new("c"));
    a.api(&s).enable(&a.ws()).await.unwrap();
    a.add(&s, &b, "b").await;
    a.deliver(&s).await;
    a.add(&s, &c, "c").await;
    a.deliver(&s).await;
    c.edit("Snapshot only");
    let ws = c.site().worksite_id;
    let snapshot = c.with_db(|db| seal_snapshot(db.conn(), &ws)).unwrap();
    c.api(&s).publish(&c.site(), &snapshot).await.unwrap();
    let cb = b.coordinator(&s);
    cb.start_after_unlock().await.unwrap();
    until(|| s.state().calls.iter().any(|v| v == "Ack:1")).await;
    cb.shutdown().await.unwrap();
    assert_eq!(b.site().epoch, 3);
    assert_eq!(b.name(), "Snapshot only");
}

#[tokio::test]
async fn audit_failed_enable() {
    let s = Server::start().await;
    let a = Peer::new("a");
    let ws = a.ws();
    s.state().unverified = true;
    assert_eq!(a.api(&s).enable(&ws).await, Err(Error::UnverifiedEmail));
    s.state().unverified = false;
    let ca = SyncCoordinator::dropbox(a.clone(), "fixture".to_string());
    ca.start_after_unlock().await.unwrap();
    assert_eq!(ca.worker_count().await, 0);
    ca.shutdown().await.unwrap();
    assert!(a.site().dropbox_shared_folder_id.is_none());
    a.api(&s).enable(&ws).await.unwrap();
}

impl Peer {
    /// Publishes this device's waiting changes the way a newer Wobble would write them.
    async fn deliver_as_newer(&self, s: &Server) {
        let site = self.site();
        for row in self.pending() {
            let newer = self
                .with_db(|db| {
                    let ws = &site.worksite_id;
                    let (epoch, id, key, registry) = load_current_epoch_material(db.conn(), ws)?;
                    let (header, body, _) =
                        DataEnvelope::open(&row.bytes, ws, epoch, &id, &key, &registry)?;
                    mark_outbox_delivered(db.conn(), ws, &row.envelope_id)?;
                    Ok(DataEnvelope::seal_as_version(
                        SYNC_SCHEMA_VERSION + 1,
                        header.kind,
                        epoch,
                        id,
                        &key,
                        &load_device_identity(db.conn())?.unwrap(),
                        ws,
                        body.parents,
                        body.crdt_bytes,
                    )?
                    .1)
                })
                .unwrap();
            self.api(s).publish(&site, &newer).await.unwrap();
        }
    }
    /// [`Peer::site`] for use while the database is already locked.
    fn site_id(&self, db: &Db) -> wobble_core::Result<String> {
        Ok(list_synced_worksites(db.conn())?.remove(0).worksite_id)
    }
    /// What `syncStatus` tells the app.
    fn status(&self) -> serde_json::Value {
        let ws = self.site().worksite_id;
        self.with_db(|db| {
            let reply = wobble_core::actions::call(
                db,
                wobble_core::actions::Call {
                    action: "syncStatus".into(),
                    input: serde_json::Value::Null,
                    worksite: Some(ws),
                    locale: None,
                },
                &RandomId,
            );
            match reply {
                wobble_core::actions::Reply::Done { value, .. } => Ok(value),
                other => panic!("syncStatus failed: {other:?}"),
            }
        })
        .unwrap()
    }
    /// As many held envelopes as there is room for, from an epoch so far ahead that nothing
    /// here ever tries to read them.
    fn fill_the_hold(&self) {
        let ws = self.site().worksite_id;
        self.with_db(|db| {
            db.conn().execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<1024)
                 INSERT INTO sync_pending_envelopes(worksite_id,envelope_id,epoch,envelope_bytes)
                 SELECT ?1, randomblob(32), 999, x'00' FROM n",
                [&ws],
            )?;
            Ok(())
        })
        .unwrap();
    }
    /// Leaves this device's oldest waiting change held on `other`, as an older build would
    /// have: stored there, and never sent to the folder.
    fn hold_next_on(&self, other: &Peer) {
        let row = self.pending().remove(0);
        let epoch = other.site().epoch;
        other
            .with_db(|db| {
                db.conn().execute(
                    "INSERT INTO sync_pending_envelopes(worksite_id,envelope_id,epoch,envelope_bytes)
                     VALUES(?1,?2,?3,?4)",
                    (&other.site_id(db)?, row.envelope_id, epoch as i64, &row.bytes),
                )?;
                Ok(())
            })
            .unwrap();
        self.with_db(|db| mark_outbox_delivered(db.conn(), &other.site_id(db)?, &row.envelope_id))
            .unwrap();
    }
    fn held(&self) -> i64 {
        self.with_db(|db| {
            Ok(db
                .conn()
                .query_row("SELECT count(*) FROM sync_pending_envelopes", [], |r| {
                    r.get(0)
                })?)
        })
        .unwrap()
    }
}

/// A build from before held changes moved its cursor past one it could not read. The upgrade
/// forgets the cursor, so the folder is read again.
#[tokio::test]
async fn after_the_upgrade_a_skipped_change_arrives() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        a.api(&s).enable(&a.ws()).await.unwrap();
        a.add(&s, &b, "b").await;
        a.deliver(&s).await;
        a.edit("Skipped");
        a.deliver(&s).await;
        let past = s.state().folders["1"].history.len().to_string();
        let ws = b.site().worksite_id;
        b.with_db(|db| {
            update_dropbox_sync_metadata(db.conn(), &ws, Some("1"), Some(&past))?;
            db.conn()
                .execute("UPDATE schema_migrations SET version = 31", [])?;
            wobble_core::schema::apply_migrations(db.conn())
        })
        .unwrap();
        assert_eq!(b.site().dropbox_cursor, None);
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.name() == "Skipped").await;
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn a_change_from_a_newer_wobble_is_kept_not_skipped() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        a.api(&s).enable(&a.ws()).await.unwrap();
        a.add(&s, &b, "b").await;
        a.deliver(&s).await;
        a.edit("Newer");
        a.deliver_as_newer(&s).await;
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        // A saved cursor is past every file in the folder, the newer change included, so
        // what was in it has to be stored here by now.
        until(|| b.site().dropbox_cursor.is_some()).await;
        assert_eq!(b.held(), 1, "the newer change was skipped for good");
        assert_ne!(b.name(), "Newer");
        assert_eq!(b.status()["needsUpdate"], true);
        assert_eq!(b.status()["missingHistory"], false);
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

async fn held_is_applied_after_the_unlock_reply(linked: bool) {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        a.api(&s).enable(&a.ws()).await.unwrap();
        a.add(&s, &b, "b").await;
        a.deliver(&s).await;
        a.edit("Held");
        a.hold_next_on(&b);
        let cb = if linked {
            b.coordinator(&s)
        } else {
            // Dropbox not linked: the Worksite has no worker.
            SyncCoordinator::new(b.clone(), |_, _| Ok(None))
        };
        cb.start_after_unlock().await.unwrap();
        // This test's runtime has one thread, so nothing spawned has run yet: the unlock
        // answered without waiting for what is held.
        assert_eq!(b.held(), 1);
        assert_eq!(cb.worker_count().await, usize::from(linked));
        until(|| b.held() == 0).await;
        assert_eq!(b.name(), "Held");
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn what_was_held_is_tried_again_after_an_unlock_with_nothing_to_fetch() {
    held_is_applied_after_the_unlock_reply(true).await;
}

#[tokio::test]
async fn what_was_held_is_tried_again_for_a_worksite_with_no_worker() {
    held_is_applied_after_the_unlock_reply(false).await;
}

#[tokio::test]
async fn a_read_gets_through_while_a_large_hold_is_applied() {
    timeout(Duration::from_secs(60), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        a.api(&s).enable(&a.ws()).await.unwrap();
        a.add(&s, &b, "b").await;
        a.deliver(&s).await;
        let all = 60;
        for n in 0..all {
            a.edit(&format!("Held {n}"));
            a.hold_next_on(&b);
        }
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        // One thread: this reads only when the retry has let go of the database.
        let mut between = false;
        let calls = s.state().calls.len();
        until(|| {
            let held = b.held();
            between |= held > 0 && held < all;
            // Else a change it fetched would retry everything held in one go.
            assert!(
                held == 0 || s.state().calls.len() == calls,
                "the worker did not wait"
            );
            held == 0
        })
        .await;
        assert!(between, "nothing got in until everything had been applied");
        assert_eq!(b.name(), format!("Held {}", all - 1));
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn a_retry_stopped_halfway_carries_on_later() {
    timeout(Duration::from_secs(60), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        a.api(&s).enable(&a.ws()).await.unwrap();
        a.add(&s, &b, "b").await;
        a.deliver(&s).await;
        let all = 60;
        for n in 0..all {
            a.edit(&format!("Held {n}"));
            a.hold_next_on(&b);
        }
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.held() < all).await;
        b.set_goal(23);
        cb.shutdown().await.unwrap();
        let left = b.held();
        assert!(left > 0 && left < all, "{left} left");
        assert!(b.pending().is_empty(), "its own change went out");
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.held() == 0).await;
        assert_eq!(b.name(), format!("Held {}", all - 1));
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn the_app_is_told_when_an_approval_applied_what_was_held() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b, c) = (Peer::new("a"), Peer::new("b"), Peer::new("c"));
        a.api(&s).enable(&a.ws()).await.unwrap();
        a.add(&s, &b, "b").await;
        a.deliver(&s).await;
        b.edit("Held");
        b.hold_next_on(&a);
        let ca = a.coordinator(&s);
        ca.start_after_unlock().await.unwrap();
        {
            // As the app runs a Sync command: the retry is stopped before it has run, and the
            // approval's key rotation applies what was held.
            let _command = ca.quiesce().await;
            assert_eq!(a.held(), 1);
            a.add(&s, &c, "c").await;
            assert_eq!(a.held(), 0);
            assert_eq!(a.name(), "Held");
        }
        let told = a.1.load(Ordering::SeqCst);
        until(|| a.1.load(Ordering::SeqCst) > told).await;
        ca.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn a_full_hold_leaves_the_page_unread_and_still_sends_this_devices_changes() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        a.api(&s).enable(&a.ws()).await.unwrap();
        a.add(&s, &b, "b").await;
        a.deliver(&s).await;
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.site().dropbox_cursor.is_some() && b.site().epoch == a.site().epoch).await;
        // Set up while B's worker is stopped, so its next pass finds all of it.
        let paused = cb.quiesce().await;
        b.fill_the_hold();
        a.edit("Newer");
        a.deliver_as_newer(&s).await;
        b.set_goal(23);
        let cursor = b.site().dropbox_cursor;
        paused.resume().unwrap();
        until(|| {
            b.with_db(|db| list_pending_outbox(db.conn(), &b.site_id(db)?, 1))
                .unwrap()
                .is_empty()
        })
        .await;
        assert_eq!(b.site().dropbox_cursor, cursor);
        assert_eq!(b.held(), 1024);
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn a_full_hold_sends_even_when_the_same_page_calls_for_a_snapshot() {
    timeout(Duration::from_secs(10), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        let ws = a.ws();
        a.api(&s).enable(&ws).await.unwrap();
        a.add(&s, &b, "b").await;
        a.deliver(&s).await;
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.site().dropbox_cursor.is_some() && b.site().epoch == a.site().epoch).await;
        {
            let _paused = cb.quiesce().await;
            b.fill_the_hold();
            b.set_goal(23);
            // A change from a key branch B does not hold, which B answers by asking for a
            // snapshot, and then a snapshot from a newer Wobble, which it has no room for.
            let (fork, newer) = a
                .with_db(|db| {
                    let (epoch, id, key, registry) = load_current_epoch_material(db.conn(), &ws)?;
                    let me = load_device_identity(db.conn())?.unwrap();
                    let mut other = id;
                    other[0] ^= 1;
                    let fork = DataEnvelope::seal(
                        DataEnvelopeKind::Delta,
                        epoch,
                        other,
                        &key,
                        &me,
                        &ws,
                        vec![],
                        vec![],
                    )?
                    .1;
                    let snapshot = seal_snapshot(db.conn(), &ws)?;
                    let (header, body, _) =
                        DataEnvelope::open(&snapshot, &ws, epoch, &id, &key, &registry)?;
                    let newer = DataEnvelope::seal_as_version(
                        SYNC_SCHEMA_VERSION + 1,
                        header.kind,
                        epoch,
                        id,
                        &key,
                        &me,
                        &ws,
                        body.parents,
                        body.crdt_bytes,
                    )?
                    .1;
                    Ok((fork, newer))
                })
                .unwrap();
            let mut state = s.state();
            let folder = state.folders.get_mut("1").unwrap();
            folder.inject(fork);
            folder.inject(newer);
        }
        until(|| b.pending().is_empty()).await;
        assert_eq!(b.held(), 1024);
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn a_new_device_gets_a_change_the_approver_had_not_fetched_yet() {
    timeout(Duration::from_secs(30), async {
        // The change reaches the folder just before the approval, or just after it from a device
        // that has not seen the new key yet.
        for sent_before in [true, false] {
            let s = Server::start().await;
            let (a, b, c) = (Peer::new("a"), Peer::new("b"), Peer::new("c"));
            a.api(&s).enable(&a.ws()).await.unwrap();
            a.add(&s, &b, "b").await;
            a.deliver(&s).await;
            let ws = b.site().worksite_id;
            let ticket = b.api(&s).invite(&ws, "dbid:c").await.unwrap();
            let request = c.api(&s).submit(&ticket).await.unwrap();
            a.edit("On its way");
            if sent_before {
                a.deliver(&s).await;
            }
            b.api(&s).approve(&ws, &ticket).await.unwrap();
            if !sent_before {
                a.deliver(&s).await;
            }
            c.api(&s)
                .receive_approval(&ticket, &request, false)
                .await
                .unwrap();
            let all = [a.coordinator(&s), b.coordinator(&s), c.coordinator(&s)];
            for one in &all {
                one.start_after_unlock().await.unwrap();
            }
            until(|| a.site().epoch == c.site().epoch && b.name() == "On its way").await;
            // A later change, which builds on the one C missed.
            a.set_goal(31);
            until(|| b.goal() == 31).await;
            until(|| c.name() == "On its way" && c.goal() == 31).await;
            assert_eq!(c.held(), 0);
            for one in &all {
                one.shutdown().await.unwrap();
            }
        }
    })
    .await
    .expect("test timed out");
}

/// A change sealed before the last device joined reaches B's hold, as an older build would have
/// left it, and is applied only later: by the retry after an unlock, or by the key change of
/// another approval. Either way the device that joined in between still gets it.
#[tokio::test]
async fn a_new_device_gets_a_change_that_was_held_and_applied_after_it_joined() {
    timeout(Duration::from_secs(30), async {
        for by_key_change in [false, true] {
            let s = Server::start().await;
            let (a, b, c, d) = (
                Peer::new("a"),
                Peer::new("b"),
                Peer::new("c"),
                Peer::new("d"),
            );
            a.api(&s).enable(&a.ws()).await.unwrap();
            a.add(&s, &b, "b").await;
            a.deliver(&s).await;
            a.edit("Held");
            b.add(&s, &c, "c").await;
            a.hold_next_on(&b);
            if by_key_change {
                b.add(&s, &d, "d").await;
                assert_eq!(b.held(), 0);
            }
            let (cb, cc) = (b.coordinator(&s), c.coordinator(&s));
            cb.start_after_unlock().await.unwrap();
            cc.start_after_unlock().await.unwrap();
            until(|| c.name() == "Held").await;
            cb.shutdown().await.unwrap();
            cc.shutdown().await.unwrap();
        }
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn a_late_change_owes_no_snapshot_when_nobody_has_joined_since() {
    let s = Server::start().await;
    let (a, b, c) = (Peer::new("a"), Peer::new("b"), Peer::new("c"));
    let ws = a.ws();
    a.api(&s).enable(&ws).await.unwrap();
    a.add(&s, &b, "b").await;
    a.add(&s, &c, "c").await;
    // B takes the key change that added C.
    let added = a.pending().pop().unwrap().bytes;
    b.with_db(|db| apply_remote_key_rotation_on_db(db, &ws, &added))
        .unwrap();
    a.deliver(&s).await;
    a.edit("Late");
    let late = a.pending().remove(0).bytes;
    a.api(&s).revoke(&ws, "c").await.unwrap();
    let rotation = s.state().folders["1"]
        .files
        .values()
        .find(|bytes| {
            KeyRotationEnvelope::decode(bytes)
                .is_ok_and(|r| !r.payload.revoked_device_ids.is_empty())
        })
        .unwrap()
        .clone();
    b.with_db(|db| {
        apply_remote_key_rotation_on_db(db, &ws, &rotation)?;
        apply_remote_data_envelope_on_db(db, &ws, &late)?;
        assert!(!owes_snapshot(db.conn(), &ws)?);
        Ok(())
    })
    .unwrap();
    assert_eq!(b.name(), "Late");
}

impl Peer {
    fn owes(&self) -> bool {
        self.with_db(|db| owes_snapshot(db.conn(), &self.site_id(db)?))
            .unwrap()
    }
    /// Takes every key change in the folder so far.
    fn take_key_changes(&self, s: &Server) {
        let folder: Vec<_> = s.state().folders["1"].files.values().cloned().collect();
        let mut changes: Vec<_> = folder
            .iter()
            .filter_map(|bytes| Some((KeyRotationEnvelope::decode(bytes).ok()?, bytes)))
            .collect();
        changes.sort_by_key(|(change, _)| change.payload.new_epoch);
        let site = self.site();
        for (change, bytes) in changes {
            if change.payload.new_epoch > site.epoch {
                self.with_db(|db| apply_remote_key_rotation_on_db(db, &site.worksite_id, bytes))
                    .unwrap();
            }
        }
    }
}
impl Server {
    fn copies_sent(&self) -> Vec<String> {
        let state = self.state();
        let copies = state
            .uploads
            .iter()
            .filter(|(_, kind, _)| kind == "Snapshot");
        copies.map(|(sender, ..)| sender.clone()).collect()
    }
}

/// Only the device that approved without the change sends a copy, and nobody answers it with
/// another. One member stays away, so that no compaction adds copies of its own.
#[tokio::test]
async fn one_late_change_costs_one_snapshot_even_when_its_upload_fails() {
    timeout(Duration::from_secs(30), async {
        let s = Server::start().await;
        let [a, b, c, d, away] = ["a", "b", "c", "d", "away"].map(Peer::new);
        a.api(&s).enable(&a.ws()).await.unwrap();
        for (peer, id) in [(&b, "b"), (&d, "d"), (&away, "away")] {
            a.add(&s, peer, id).await;
        }
        a.deliver(&s).await;
        b.take_key_changes(&s);
        a.edit("On its way");
        a.deliver(&s).await;
        b.add(&s, &c, "c").await;
        s.state().uploads.clear();
        s.state().fail_snapshot = true;
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| !s.state().fail_snapshot).await;
        cb.shutdown().await.unwrap();
        // Closed before it could send the copy again.
        assert!(b.owes());
        assert_eq!(s.copies_sent(), ["dbid:b"]);
        let all = [&a, &b, &c, &d].map(|peer| peer.coordinator(&s));
        for one in &all {
            one.start_after_unlock().await.unwrap();
        }
        until(|| c.name() == "On its way" && d.name() == "On its way" && !b.owes()).await;
        // Long enough for an answer to the copy to go out.
        sleep(Duration::from_secs(2)).await;
        assert_eq!(s.copies_sent(), ["dbid:b", "dbid:b"]);
        for one in &all {
            one.shutdown().await.unwrap();
        }
    })
    .await
    .expect("test timed out");
}

/// B's copy goes out under the key from before D joined, and C has taken the next key by the
/// time it reads it.
#[tokio::test]
async fn a_snapshot_overtaken_by_the_next_join_still_reaches_the_first_new_device() {
    timeout(Duration::from_secs(30), async {
        let s = Server::start().await;
        let [a, b, c, d, p] = ["a", "b", "c", "d", "p"].map(Peer::new);
        a.api(&s).enable(&a.ws()).await.unwrap();
        let ws = a.site().worksite_id;
        a.add(&s, &b, "b").await;
        a.add(&s, &p, "p").await;
        a.deliver(&s).await;
        b.take_key_changes(&s);
        a.edit("Late");
        let late = a.pending().remove(0).bytes;
        a.deliver(&s).await;
        let apply = |peer: &Peer| {
            peer.with_db(|db| apply_remote_data_envelope_on_db(db, &ws, &late))
                .unwrap();
        };
        // P has the change before the approvals, B only after its own.
        apply(&p);
        b.add(&s, &c, "c").await;
        b.deliver(&s).await;
        p.take_key_changes(&s);
        apply(&b);
        assert!(b.owes() && !p.owes());
        // Only a copy that has all B has settles what B owes.
        let copy_of = |peer: &Peer| peer.with_db(|db| seal_snapshot(db.conn(), &ws)).unwrap();
        let take_copy = |peer: &Peer, copy: &[u8]| {
            peer.with_db(|db| apply_remote_snapshot_on_db(db, &ws, copy))
                .unwrap();
        };
        take_copy(&b, &copy_of(&c));
        assert!(b.owes());
        let copy = copy_of(&b);
        take_copy(&b, &copy_of(&p));
        assert!(!b.owes());
        p.add(&s, &d, "d").await;
        p.deliver(&s).await;
        c.take_key_changes(&s);
        b.api(&s).publish(&b.site(), &copy).await.unwrap();
        assert!(c.site().epoch > b.site().epoch);
        // D may lack what C learns from it, so C passes it on. A knew it all already.
        a.take_key_changes(&s);
        take_copy(&a, &copy);
        assert!(!a.owes());
        s.state().uploads.clear();
        let cc = c.coordinator(&s);
        cc.start_after_unlock().await.unwrap();
        until(|| c.name() == "Late" && !s.copies_sent().is_empty()).await;
        cc.shutdown().await.unwrap();
        assert_eq!(s.copies_sent(), ["dbid:c"]);
    })
    .await
    .expect("test timed out");
}

/// A removal moves everyone to a new folder, where each device sends a full snapshot anyway.
#[tokio::test]
async fn a_removal_settles_what_a_new_device_was_owed() {
    timeout(Duration::from_secs(30), async {
        let s = Server::start().await;
        let [a, b, c, d, p] = ["a", "b", "c", "d", "p"].map(Peer::new);
        a.api(&s).enable(&a.ws()).await.unwrap();
        let ws = a.site().worksite_id;
        a.add(&s, &d, "d").await;
        a.add(&s, &b, "b").await;
        a.add(&s, &p, "p").await;
        a.deliver(&s).await;
        b.take_key_changes(&s);
        p.edit("Held");
        b.add(&s, &c, "c").await;
        b.deliver(&s).await;
        // A never gets this one, so the copy it sends on the removal does not settle it.
        p.hold_next_on(&b);
        a.take_key_changes(&s);
        a.api(&s).revoke(&ws, "d").await.unwrap();
        s.state().uploads.clear();
        let cb = b.coordinator(&s);
        cb.start_after_unlock().await.unwrap();
        until(|| b.name() == "Held" && b.site().epoch == a.site().epoch && b.pending().is_empty())
            .await;
        sleep(Duration::from_secs(1)).await;
        assert_eq!(s.copies_sent(), ["dbid:b"]);
        cb.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

/// B's edit was made before it had A's latest one, and only goes out after C joined.
#[tokio::test]
async fn a_new_device_gets_an_edit_made_offline_before_it_joined() {
    timeout(Duration::from_secs(30), async {
        let s = Server::start().await;
        let [a, b, c] = ["a", "b", "c"].map(Peer::new);
        a.api(&s).enable(&a.ws()).await.unwrap();
        a.add(&s, &b, "b").await;
        a.deliver(&s).await;
        b.set_goal(31);
        a.edit("Meanwhile");
        a.deliver(&s).await;
        a.add(&s, &c, "c").await;
        // B takes the new key first, so its edit goes out under a key C has.
        a.deliver(&s).await;
        let all = [&a, &b, &c].map(|peer| peer.coordinator(&s));
        for one in &all {
            one.start_after_unlock().await.unwrap();
        }
        until(|| a.goal() == 31 && b.name() == "Meanwhile").await;
        until(|| c.goal() == 31).await;
        assert_eq!((c.name().as_str(), c.held()), ("Meanwhile", 0));
        for one in &all {
            one.shutdown().await.unwrap();
        }
    })
    .await
    .expect("test timed out");
}

#[tokio::test]
async fn the_worker_folds_changes_online_and_offline() {
    timeout(Duration::from_secs(60), async {
        let s = Server::start().await;
        let (a, b) = (Peer::new("a"), Peer::new("b"));
        a.api(&s).enable(&a.ws()).await.unwrap();
        // It confirms nothing, so no clean-up empties the table instead.
        a.add(&s, &b, "b").await;
        let count = |sql: &str| {
            a.with_db(|db| Ok(db.conn().query_row(sql, [], |r| r.get::<_, i64>(0))?))
                .unwrap()
        };
        let changes = || count("SELECT count(*) FROM sync_doc_changes");
        let synced = || count("SELECT count(last_synced_at) FROM sync_worksite_state") == 1;
        let edits = || (0..150).for_each(|n| a.edit(&format!("Test {n}")));
        let worker = a.coordinator(&s);
        worker.start_after_unlock().await.unwrap();
        // A first pass that meets edits fails, and folds as if offline.
        until(synced).await;
        edits();
        until(|| changes() == 0).await;
        worker.shutdown().await.unwrap();

        edits();
        assert_eq!(changes(), 150);
        s.state().offline = true;
        let worker = a.coordinator(&s);
        worker.start_after_unlock().await.unwrap();
        until(|| changes() == 0).await;
        assert!(!a.pending().is_empty(), "nothing could be sent");
        worker.shutdown().await.unwrap();
    })
    .await
    .expect("test timed out");
}

impl Peer {
    fn seed_workers(&self, count: usize) {
        let ws = self.ws();
        let rows: Vec<_> = (1..=count)
            .map(|n| wobble_core::service::ImportRow {
                row: n as u32,
                contact: wobble_core::service::WorkerImportContact {
                    name: format!("Worker {n}"),
                    email: Some(format!("worker{n}@example.test")),
                    phone: None,
                },
                attributes: serde_json::Map::new(),
            })
            .collect();
        self.with_db(|db| {
            let tx = db.conn().unchecked_transaction()?;
            let local = find_worksite(&tx, &ws)?.unwrap();
            let outcome =
                wobble_core::service::import_reviewed_rows(&tx, &local, &rows, None, &RandomId)?;
            assert!(matches!(
                outcome,
                wobble_core::service::ImportOutcome::Created(created) if created.len() == count
            ));
            tx.commit()?;
            Ok(())
        })
        .unwrap();
    }
}

struct JoinCopyCounts {
    late_change: usize,
    cleanup: usize,
    repair: usize,
    bytes: u64,
}

async fn run_join_and_one_change(worker_count: usize, wait: Duration) -> JoinCopyCounts {
    let s = Server::start().await;
    let peers = ["a", "b", "c", "d", "e", "f", "g", "h"].map(Peer::new);
    let [a, b, c, d, e, f, g, h] = &peers;
    a.seed_workers(worker_count);
    a.api(&s).enable(&a.ws()).await.unwrap();
    for (peer, id) in [(b, "b"), (c, "c"), (d, "d"), (e, "e"), (f, "f"), (g, "g")] {
        a.add(&s, peer, id).await;
    }
    a.deliver(&s).await;
    b.take_key_changes(&s);
    a.edit("On its way");
    a.deliver(&s).await;
    b.add(&s, h, "h").await;
    b.deliver(&s).await;

    let history_start = {
        let mut state = s.state();
        state.calls.clear();
        state.uploads.clear();
        state.deleted.clear();
        state.folders["1"].history.len()
    };

    let coordinators: Vec<_> = peers.iter().map(|peer| peer.coordinator(&s)).collect();
    for one in &coordinators {
        one.start_after_unlock().await.unwrap();
    }

    timeout(wait, async {
        while !(peers.iter().all(|p| p.name() == "On its way")
            && s.state().deleted.iter().any(|k| k == "Delta"))
        {
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("join and clean-up timed out");

    timeout(wait, async {
        loop {
            let (uploads_before, target) = {
                let state = s.state();
                (
                    state.uploads.len(),
                    state.folders["1"].history.len().to_string(),
                )
            };
            if peers
                .iter()
                .all(|p| p.site().dropbox_cursor.as_deref() == Some(target.as_str()))
            {
                sleep(Duration::from_millis(500)).await;
                let (uploads_after, current) = {
                    let state = s.state();
                    (
                        state.uploads.len(),
                        state.folders["1"].history.len().to_string(),
                    )
                };
                if uploads_after == uploads_before
                    && current == target
                    && peers
                        .iter()
                        .all(|p| p.site().dropbox_cursor.as_deref() == Some(current.as_str()))
                {
                    break;
                }
            } else {
                sleep(Duration::from_millis(25)).await;
            }
        }
    })
    .await
    .expect("clean-up did not settle");

    for one in &coordinators {
        one.shutdown().await.unwrap();
    }

    let state = s.state();
    let total_snapshots = state
        .uploads
        .iter()
        .filter(|(_, kind, _)| kind == "Snapshot")
        .count();
    let before_first_delete = state
        .calls
        .iter()
        .take_while(|c| *c != "files/delete_batch:1")
        .filter(|c| {
            matches!(
                c.as_str(),
                "Snapshot:1" | "Delta:1" | "Ack:1" | "rotation:1"
            )
        })
        .count();
    let joiner_ack = state.uploads[..before_first_delete]
        .iter()
        .rposition(|(actor, kind, _)| actor == "dbid:h" && kind == "Ack")
        .expect("joiner acknowledged the late change before clean-up");
    let late_change = state.uploads[..joiner_ack]
        .iter()
        .filter(|(_, kind, _)| kind == "Snapshot")
        .count();
    let cleanup = state
        .calls
        .iter()
        .filter(|c| *c == "files/delete_batch:1")
        .count();
    assert!(
        total_snapshots >= late_change + cleanup,
        "snapshot count {total_snapshots} < late_change {late_change} + cleanup {cleanup}"
    );
    let repair = total_snapshots - late_change - cleanup;

    let file_sizes: Vec<u64> = state.folders["1"].history[history_start..]
        .iter()
        .filter(|v| {
            v[".tag"] == "file"
                && v["name"]
                    .as_str()
                    .is_some_and(|name| name.ends_with(".wbld"))
        })
        .map(|v| v["size"].as_u64().unwrap())
        .collect();
    assert_eq!(file_sizes.len(), state.uploads.len());
    let bytes: u64 = state
        .uploads
        .iter()
        .zip(file_sizes)
        .filter(|((_, kind, _), _)| kind == "Snapshot")
        .map(|(_, size)| size)
        .sum();

    JoinCopyCounts {
        late_change,
        cleanup,
        repair,
        bytes,
    }
}

#[tokio::test]
async fn a_join_and_one_change_upload_at_most_two_copies_with_eight_devices() {
    let counts = run_join_and_one_change(5, Duration::from_secs(30)).await;
    assert_eq!((counts.cleanup, counts.repair), (1, 0));
    assert!(counts.late_change <= 1, "{}", counts.late_change);
}

#[tokio::test]
#[ignore = "manual measurement: run with --ignored --nocapture"]
async fn join_copies_at_5000_workers() {
    let counts = run_join_and_one_change(5_000, Duration::from_secs(300)).await;
    eprintln!("copies-late-change={}", counts.late_change);
    eprintln!("copies-cleanup={}", counts.cleanup);
    eprintln!("copies-repair={}", counts.repair);
    eprintln!("copies-bytes={}", counts.bytes);
}

impl Peer {
    /// Whether this device's own copy has dropped the history that everyone has.
    fn cleared(&self) -> bool {
        let ws = self.site().worksite_id;
        self.with_db(|db| {
            let blob: Vec<u8> = db.conn().query_row(
                "SELECT last_compacted_frontier FROM sync_worksite_state WHERE worksite_id=?1",
                [&ws],
                |r| r.get(0),
            )?;
            Ok(load_crdt(db.conn(), &ws)?.oplog_frontiers().encode() == blob)
        })
        .unwrap()
    }
}

/// Runs these devices until each has read the whole folder and nothing more is sent.
async fn run_until_quiet(s: &Server, peers: &[&Peer]) {
    let all: Vec<_> = peers.iter().map(|peer| peer.coordinator(s)).collect();
    for one in &all {
        one.start_after_unlock().await.unwrap();
    }
    let mut last = 0;
    loop {
        sleep(Duration::from_millis(1500)).await;
        let now = s.state().calls.len();
        let waits = |call: &String| call.starts_with("files/list_folder/longpoll");
        if last > 0 && s.state().calls[last..].iter().all(waits) {
            break;
        }
        last = now;
    }
    for one in &all {
        one.shutdown().await.unwrap();
    }
}

/// A, B and C with the same Worksite, up to date and closed.
async fn three(s: &Server) -> [Peer; 3] {
    let peers = ["a", "b", "c"].map(Peer::new);
    let [a, b, c] = &peers;
    a.api(s).enable(&a.ws()).await.unwrap();
    a.add(s, b, "b").await;
    a.add(s, c, "c").await;
    run_until_quiet(s, &[a, b, c]).await;
    peers
}

#[tokio::test]
async fn every_device_clears_its_copy_and_the_folder_waits_for_the_one_that_tidies_it() {
    timeout(Duration::from_secs(60), async {
        let s = Server::start().await;
        let [a, b, c] = three(&s).await;
        s.state().uploads.clear();
        b.edit("Changed");
        run_until_quiet(&s, &[&a, &b]).await;
        assert!(!a.cleared() && !b.cleared(), "C does not have it yet");

        // The last to have it, while the one that tidies is away.
        run_until_quiet(&s, &[&b, &c]).await;
        assert!(b.cleared() && c.cleared());
        assert!(!a.cleared());
        assert!(s.state().deleted.is_empty());
        assert!(s.copies_sent().is_empty());

        // It stops between sending the copy and deleting the files.
        s.state().fail_delete = true;
        let ca = a.coordinator(&s);
        ca.start_after_unlock().await.unwrap();
        until(|| !s.state().fail_delete).await;
        ca.shutdown().await.unwrap();
        assert!(s.state().deleted.is_empty());

        run_until_quiet(&s, &[&a, &b, &c]).await;
        assert!(a.cleared());
        assert!(s.state().deleted.contains(&"Delta".to_owned()));
        assert_eq!(s.copies_sent(), ["dbid:a", "dbid:a"]);
    })
    .await
    .expect("test timed out");
}

/// Someone deletes a change in Dropbox before B reads it.
async fn lose_a_change(s: &Server, peers: &[Peer; 3], joins: bool, c_has_it: bool) {
    let [a, b, c] = peers;
    a.edit("Lost");
    let lost = a.pending()[0].bytes.clone();
    a.deliver(s).await;
    let d = Peer::new("d");
    if joins {
        c.add(s, &d, "d").await;
        c.deliver(s).await;
    }
    if c_has_it {
        // A does not come back until B has it.
        run_until_quiet(s, &[c]).await;
        assert_eq!(c.name(), "Lost");
    }
    s.state().folders.get_mut("1").unwrap().lose(&lost);
    // The next page has B's change, and says nothing of the lost one.
    s.state().page_size = 1;
    b.set_goal(31);
    b.deliver(s).await;
    s.state().uploads.clear();

    run_until_quiet(s, &[if c_has_it { c } else { a }, b]).await;
    assert_eq!(b.name(), "Lost", "joins {joins}, C has it {c_has_it}");
    run_until_quiet(s, &[a, b, c]).await;
    if joins {
        run_until_quiet(s, &[a, b, c, &d]).await;
        assert_eq!(d.name(), "Lost");
        assert!(d.cleared());
    }
    assert!(peers.iter().all(|peer| peer.goal() == 31 && peer.cleared()));
}

#[tokio::test]
async fn a_change_deleted_by_hand_is_sent_again() {
    timeout(Duration::from_secs(120), async {
        for c_has_it in [false, true] {
            let s = Server::start().await;
            let peers = three(&s).await;
            lose_a_change(&s, &peers, false, c_has_it).await;
        }
    })
    .await
    .expect("test timed out");
}

/// It was sent under the key from before D joined.
#[tokio::test]
async fn a_change_from_before_a_join_deleted_by_hand_is_sent_again() {
    timeout(Duration::from_secs(120), async {
        for c_has_it in [false, true] {
            let s = Server::start().await;
            let peers = three(&s).await;
            lose_a_change(&s, &peers, true, c_has_it).await;
        }
    })
    .await
    .expect("test timed out");
}
