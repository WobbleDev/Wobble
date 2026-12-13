pub mod adapter;
pub mod protocol;

use crate::{Error, Host, Result};
use adapter::SharedTor;
use futures::StreamExt;
use std::{sync::Arc, time::Duration};
use tokio::{
    task::JoinSet,
    time::{sleep, timeout},
};
use wobble_core::sync::capture::*;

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
        let mut inbound = JoinSet::new();
        let mut outbound = JoinSet::new();
        let mut connected = std::collections::BTreeSet::new();
        let mut timer = tokio::time::interval(Duration::from_millis(1500));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                stream=incoming.next(),if inbound.len()<8=>{
                    let Some(stream)=stream else{return Err(Error::Network)};
                    if let Ok(mut stream)=stream{
                        let host=self.host.clone();
                        let ws=self.ws.clone();
                        inbound.spawn(async move{
                            while matches!(timeout(Duration::from_secs(30),protocol::accept(&host,&ws,&mut *stream)).await,Ok(Ok(()))){}
                        });
                    }
                }
                _=inbound.join_next(),if !inbound.is_empty()=>{}
                result=outbound.join_next(),if !outbound.is_empty()=>{
                    if let Some(Ok(id))=result{connected.remove(&id);self.host.retrying(&self.ws,true);}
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
                        let (host,ws,tor,auth,id,addr)=(self.host.clone(),self.ws.clone(),self.tor.clone(),state.auth.clone(),id.clone(),addr.clone());
                        outbound.spawn(async move{
                            if let Ok(Ok(mut stream))=timeout(Duration::from_secs(45),tor.connect(&addr,&auth)).await {
                                while matches!(timeout(Duration::from_secs(30),protocol::sync(&host,&ws,&mut *stream,&id)).await,Ok(Ok(()))) {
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
