pub mod adapter;
pub mod protocol;

use crate::{Error, Host, Result};
use adapter::SharedTor;
use futures::StreamExt;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    task::JoinSet,
    time::{sleep, timeout},
};
use wobble_core::{db::Db, sync::capture::*};

struct ReachableTracker<H> {
    host: H,
    ws: String,
    counts: Mutex<BTreeMap<String, usize>>,
}

impl<H: Host> ReachableTracker<H> {
    fn new(host: H, ws: String) -> Arc<Self> {
        Arc::new(Self {
            host,
            ws,
            counts: Mutex::new(BTreeMap::new()),
        })
    }

    fn acquire(&self, peer: &str) {
        let became_reachable = {
            let mut counts = self
                .counts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let count = counts.entry(peer.to_owned()).or_insert(0);
            *count += 1;
            *count == 1
        };
        if became_reachable {
            self.host.peer_reachable(&self.ws, peer, true);
        }
    }

    fn release(&self, peer: &str) {
        let became_unreachable = {
            let mut counts = self
                .counts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match counts.get_mut(peer) {
                Some(count) if *count > 1 => {
                    *count -= 1;
                    false
                }
                Some(_) => {
                    counts.remove(peer);
                    true
                }
                None => false,
            }
        };
        if became_unreachable {
            self.host.peer_reachable(&self.ws, peer, false);
        }
    }
}

struct StreamLease<H: Host> {
    tracker: Arc<ReachableTracker<H>>,
    held: Mutex<Option<String>>,
}

impl<H: Host> Drop for StreamLease<H> {
    fn drop(&mut self) {
        if let Some(peer) = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            self.tracker.release(&peer);
        }
    }
}

#[derive(Clone)]
struct StreamHost<H: Host> {
    inner: H,
    lease: Arc<StreamLease<H>>,
}

impl<H: Host> StreamHost<H> {
    fn new(inner: H, tracker: Arc<ReachableTracker<H>>) -> Self {
        Self {
            inner,
            lease: Arc::new(StreamLease {
                tracker,
                held: Mutex::new(None),
            }),
        }
    }
}

impl<H: Host> Host for StreamHost<H> {
    fn retrying(&self, ws: &str, retry: bool) {
        self.inner.retrying(ws, retry);
    }
    fn peer_reachable(&self, _ws: &str, peer: &str, reachable: bool) {
        if !reachable {
            return;
        }
        let previous = {
            let mut held = self
                .lease
                .held
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if held.as_deref() == Some(peer) {
                return;
            }
            held.replace(peer.to_owned())
        };
        if let Some(old) = previous {
            self.lease.tracker.release(&old);
        }
        self.lease.tracker.acquire(peer);
    }
    fn sync_updated(&self, ws: &str) {
        self.inner.sync_updated(ws);
    }
    fn with_db<T>(&self, work: impl FnOnce(&Db) -> wobble_core::Result<T>) -> Result<T> {
        self.inner.with_db(work)
    }
}

pub struct ArtiTransport<H> {
    pub host: H,
    pub ws: String,
    pub tor: Arc<SharedTor>,
}
impl<H: Host> ArtiTransport<H> {
    pub async fn run(self) {
        loop {
            let Ok(state) = self.host.with_db(|db| direct_state(db.conn(), &self.ws)) else {
                return;
            };
            if self.serve(state).await.is_err() {
                self.host.retrying(&self.ws, true);
                sleep(Duration::from_secs(5)).await
            }
        }
    }
    async fn serve(&self, mut state: DirectState) -> Result<()> {
        let (svc, incoming) = self
            .tor
            .launch(&state.nickname, &state.onion, &state.allowed)
            .await?;
        self.host.retrying(&self.ws, false);
        tokio::pin!(incoming);
        let tracker = ReachableTracker::new(self.host.clone(), self.ws.clone());
        let mut inbound = JoinSet::new();
        let mut outbound: JoinSet<String> = JoinSet::new();
        let mut connected = std::collections::BTreeSet::new();
        let mut timer = tokio::time::interval(Duration::from_millis(1500));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                stream=incoming.next(),if inbound.len()<8=>{
                    let Some(stream)=stream else{return Err(Error::Network)};
                    if let Ok(mut stream)=stream{
                        let host=StreamHost::new(self.host.clone(), tracker.clone());
                        let ws=self.ws.clone();
                        inbound.spawn(async move{
                            while matches!(timeout(Duration::from_secs(30),protocol::accept(&host,&ws,&mut *stream)).await,Ok(Ok(_))){}
                        });
                    }
                }
                _=inbound.join_next(),if !inbound.is_empty()=>{}
                result=outbound.join_next(),if !outbound.is_empty()=>{
                    if let Some(Ok(id))=result{
                        connected.remove(&id);
                        self.host.retrying(&self.ws,true);
                    }
                }
                _=timer.tick()=>{
                    let fresh=self.host.with_db(|db|direct_state(db.conn(),&self.ws))?;
                    if fresh.allowed!=state.allowed{
                        svc.reconfigure(&fresh.allowed)?;
                    }
                    if fresh.onion!=state.onion{return Ok(())}
                    state=fresh;
                    for (id,addr) in &state.peers {
                        if !connected.insert(id.clone()){continue}
                        let (host,ws,tor,auth,id,addr)=(StreamHost::new(self.host.clone(), tracker.clone()),self.ws.clone(),self.tor.clone(),state.auth.clone(),id.clone(),addr.clone());
                        outbound.spawn(async move{
                            if let Ok(Ok(mut stream))=timeout(Duration::from_secs(45),tor.connect(&addr,&auth)).await {
                                while matches!(timeout(Duration::from_secs(30),protocol::sync(&host,&ws,&mut *stream,&id)).await,Ok(Ok(()))) {
                                    host.peer_reachable(&ws,&id,true);
                                    if direct_pending_empty(&host,&ws){host.retrying(&ws,false)}
                                    sleep(Duration::from_millis(1500)).await;
                                }
                            }
                            id
                        });
                    }
                }
            }
        }
    }
}

fn direct_pending_empty<H: Host>(host: &H, ws: &str) -> bool {
    host.with_db(|db| Ok(direct_pending(db.conn(), ws)?.is_empty()))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use tokio::io::{duplex, AsyncWriteExt};
    use wobble_core::{
        db::open_seeded, id::RandomId, persistence::worksite::list_worksites,
        sync::crypto::DeviceIdentity, sync::SyncMode,
    };

    #[derive(Clone)]
    struct TrackedHost {
        db: Arc<Mutex<Db>>,
        reachable: Arc<Mutex<BTreeSet<String>>>,
        events: Arc<Mutex<Vec<(String, bool)>>>,
    }

    impl TrackedHost {
        fn new(id: &str) -> Self {
            let db = open_seeded(":memory:", &RandomId).unwrap();
            save_device_identity(db.conn(), &DeviceIdentity::generate(id.into()).unwrap()).unwrap();
            Self {
                db: Arc::new(Mutex::new(db)),
                reachable: Arc::default(),
                events: Arc::default(),
            }
        }

        fn enable(&self) -> String {
            self.with_db(|db| {
                let ws = list_worksites(db.conn())?.remove(0).id;
                enable_worksite_sync_on_db(db, &ws, SyncMode::DirectArti, None)?;
                Ok(ws)
            })
            .unwrap()
        }
    }

    impl Host for TrackedHost {
        fn peer_reachable(&self, _ws: &str, peer: &str, reachable: bool) {
            if reachable {
                self.reachable.lock().unwrap().insert(peer.to_owned());
            } else {
                self.reachable.lock().unwrap().remove(peer);
            }
            self.events
                .lock()
                .unwrap()
                .push((peer.to_owned(), reachable));
        }
        fn with_db<T>(&self, work: impl FnOnce(&Db) -> wobble_core::Result<T>) -> Result<T> {
            Ok(work(&self.db.lock().unwrap())?)
        }
    }

    #[tokio::test]
    async fn inbound_disconnect_clears_reachable_only_when_last_stream_closes() {
        let (a, b) = (TrackedHost::new("a"), TrackedHost::new("b"));
        let ws = a.enable();
        let ticket = a
            .with_db(|db| create_direct_invite(db.conn(), &ws))
            .unwrap();
        let ticket = Invite::decode(&ticket.encode().unwrap()).unwrap();
        let (request, keys) = b.with_db(|db| direct_request(db.conn(), &ticket)).unwrap();
        a.with_db(|db| approve_join_request(db.conn(), &ws, ticket.invite_id, &request))
            .unwrap();
        let (mut x, mut y) = duplex(256);
        let (accepted, joined) = tokio::join!(
            protocol::accept(&a, &ws, &mut x),
            protocol::join(&b, &mut y, &ticket, &request, &keys, false)
        );
        assert_eq!(accepted.unwrap(), None);
        assert!(joined.unwrap());

        let tracker = ReachableTracker::new(a.clone(), ws.clone());
        let inbound_host = StreamHost::new(a.clone(), tracker.clone());
        let outbound_host = StreamHost::new(a.clone(), tracker.clone());

        let (mut s1, mut c1) = duplex(512);
        let (accepted, synced) = tokio::join!(
            protocol::accept(&inbound_host, &ws, &mut s1),
            protocol::sync(&b, &ws, &mut c1, "a")
        );
        assert_eq!(accepted.unwrap().as_deref(), Some("b"));
        synced.unwrap();
        assert!(a.reachable.lock().unwrap().contains("b"));

        // Second active stream for the same peer keeps reachability true if inbound drops.
        outbound_host.peer_reachable(&ws, "b", true);
        drop(inbound_host);
        assert!(a.reachable.lock().unwrap().contains("b"));

        // Closing the final stream marks the peer unreachable.
        drop(outbound_host);
        assert!(!a.reachable.lock().unwrap().contains("b"));
        assert_eq!(
            a.events.lock().unwrap().as_slice(),
            &[("b".to_owned(), true), ("b".to_owned(), false)]
        );
        let _ = s1.shutdown().await;
    }
}
