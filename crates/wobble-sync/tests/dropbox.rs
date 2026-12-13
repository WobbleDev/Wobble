mod server;
use server::Server;
use std::{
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
    sync::{capture::*, crypto::DeviceIdentity},
};
use wobble_sync::{
    oauth::{validate_browser_url, PendingOAuth},
    *,
};
use zeroize::Zeroizing;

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
        let account_id = format!("dbid:{id}");
        save_dropbox_account(
            db.conn(),
            &DropboxAccount {
                refresh_token: Zeroizing::new(account_id.clone()),
                account_id,
            },
        )
        .unwrap();
        Self(Arc::new(Mutex::new(db)))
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

#[tokio::test]
async fn pkce_port_fallback_state_single_callback_and_refresh() {
    let s = Server::start().await;
    let peer = Peer::new("a");
    let api = peer.api(&s);
    peer.with_db(|db| clear_dropbox_account(db.conn())).unwrap();
    let _occupied = TcpListener::bind(("127.0.0.1", 53682)).await.unwrap();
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
    assert_eq!(args["redirect_uri"], "http://127.0.0.1:53683/callback");
    s.state().challenge = args["code_challenge"].to_string();
    let receiver = api.clone();
    let task = tokio::spawn(async move { receiver.authorize(oauth).await });
    assert!(get(53683, "/callback?code=valid&state=bad")
        .await
        .contains("400"));
    assert!(get(
        53683,
        &format!("/callback?code=valid&state={}", args["state"])
    )
    .await
    .contains("200"));
    task.await.unwrap().unwrap();
    assert!(TcpStream::connect(("127.0.0.1", 53683)).await.is_err());
    assert_eq!(
        peer.with_db(|db| load_dropbox_account(db.conn()))
            .unwrap()
            .unwrap()
            .account_id,
        "dbid:a"
    );
    s.state().unauthorized = true;
    api.enable(&peer.ws()).await.unwrap();
    assert_eq!(
        s.state()
            .calls
            .iter()
            .filter(|c| c.starts_with("/oauth2/token"))
            .count(),
        2
    );
}

#[tokio::test]
async fn invitation_errors_expiry_decline_cancel_and_rotation() {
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
}
#[tokio::test]
async fn quota_backoff_oversize_before_download_and_reset_healing() {
    let s = Server::start().await;
    let a = Peer::new("a");
    let api = a.api(&s);
    s.state().throttle = 2;
    let start = tokio::time::Instant::now();
    api.enable(&a.ws()).await.unwrap();
    assert!(start.elapsed() >= Duration::from_millis(750));
    s.state().oversize = true;
    assert!(matches!(
        api.fetch_unseen(&a.site()).await,
        Err(Error::TooLarge)
    ));
    assert!(!s
        .state()
        .calls
        .iter()
        .any(|c| c.starts_with("files/download")));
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
}
#[tokio::test]
async fn three_peers_longpoll_membership_and_ack_gated_gc() {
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
}
#[tokio::test]
async fn out_of_order_delivery_is_drained() {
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
}
#[tokio::test]
async fn owner_revocation_is_ordered_and_offline_peer_recovers_after_wipe() {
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
    until(|| {
        let state = s.state();
        state
            .calls
            .iter()
            .rev()
            .take_while(|c| !c.starts_with("sharing/remove_folder_member"))
            .any(|c| c == "rotation:1")
            && state.owner_denied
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
}

#[tokio::test]
async fn returning_peer_walks_two_rotations_and_old_pointer_is_repaired() {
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
}
