//! Arti 0.49 API boundary. Service keys are injected into the ephemeral store only.
use crate::{Error, Result};
use arti_client::{config::TorClientConfigBuilder, TorClient};
use futures::{Stream, StreamExt};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Mutex;
use tokio_util::compat::FuturesAsyncReadCompatExt;
use tor_cell::relaycell::msg::Connected;
use tor_config::{ExplicitOrAuto, Reconfigure};
use tor_hscrypto::pk::{HsClientDescEncKey, HsClientDescEncSecretKey, HsId, HsIdKeypair};
use tor_hsservice::{config::OnionServiceConfigBuilder, OnionServiceConfig, RunningOnionService};
use tor_keymgr::{config::ArtiKeystoreKind, KeystoreSelector};
use tor_llcrypto::pk::{curve25519, ed25519};
use tor_rtcompat::PreferredRuntime;

type Client = Arc<TorClient<PreferredRuntime>>;
pub trait Rendezvous: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin> Rendezvous for T {}
pub type StreamBox = Box<dyn Rendezvous>;

fn identity(seed: &[u8; 32]) -> HsIdKeypair {
    HsIdKeypair::from(ed25519::ExpandedKeypair::from(
        &ed25519::Keypair::from_bytes(seed),
    ))
}
pub fn address(seed: &[u8; 32]) -> String {
    wobble_core::sync::capture::onion_address(seed)
}
fn config(nick: &str, allowed: &[[u8; 32]]) -> Result<OnionServiceConfig> {
    let mut b = OnionServiceConfigBuilder::default();
    b.nickname(nick.parse().map_err(|_| Error::Protocol)?);
    let discovery = b.restricted_discovery();
    discovery.enabled(true);
    for (i, pk) in allowed.iter().enumerate() {
        discovery.static_keys().access().push((
            format!("peer-{i}").parse().map_err(|_| Error::Protocol)?,
            HsClientDescEncKey::from(curve25519::PublicKey::from(*pk)),
        ));
    }
    b.build().map_err(|_| Error::Protocol)
}

pub struct SharedTor {
    root: PathBuf,
    client: Mutex<Option<Client>>,
}
impl SharedTor {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            client: Mutex::new(None),
        }
    }
    async fn client(&self) -> Result<Client> {
        let mut guard = self.client.lock().await;
        if let Some(client) = guard.as_ref() {
            return Ok(client.clone());
        }
        let mut builder = TorClientConfigBuilder::from_directories(
            self.root.join("state"),
            self.root.join("cache"),
        );
        builder
            .storage()
            .keystore()
            .primary()
            .kind(ExplicitOrAuto::Explicit(ArtiKeystoreKind::Ephemeral));
        builder.address_filter().allow_onion_addrs(true);
        let client = TorClient::create_bootstrapped(builder.build().map_err(|_| Error::Protocol)?)
            .await
            .map_err(|_| Error::Network)?;
        *guard = Some(client.clone());
        Ok(client)
    }
    pub async fn drain(&self) -> Result<()> {
        let dir = self.root.join("state/hss");
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                if let Some(nick) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.strip_suffix(".lock"))
                {
                    wait_unlocked(&self.root, nick).await?;
                }
            }
        }
        Ok(())
    }
    pub async fn purge(&self) -> Result<()> {
        self.stop().await;
        self.drain().await?;
        if self.root.file_name() != Some(std::ffi::OsStr::new("arti-state")) {
            return Err(Error::Protocol);
        }
        match std::fs::remove_dir_all(&self.root) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(Error::Network),
        }
    }
    pub async fn stop(&self) {
        self.client.lock().await.take();
    }
    pub async fn connect(&self, host: &str, auth: &[u8; 32]) -> Result<StreamBox> {
        let id: HsId = host.parse().map_err(|_| Error::Protocol)?;
        let client = self.client().await?;
        let secret = HsClientDescEncSecretKey::from(curve25519::StaticSecret::from(*auth));
        if client
            .get_service_discovery_key(id)
            .map_err(|_| Error::Protocol)?
            .as_ref()
            != Some(&HsClientDescEncKey::from(&secret))
        {
            client
                .remove_service_discovery_key(KeystoreSelector::Primary, id)
                .map_err(|_| Error::Protocol)?;
            client
                .insert_service_discovery_key(KeystoreSelector::Primary, id, secret)
                .map_err(|_| Error::Protocol)?;
        }
        let stream = client
            .connect((host, 443))
            .await
            .map_err(|_| Error::Network)?;
        Ok(Box::new(stream.compat()))
    }
    pub async fn launch(
        &self,
        nick: &str,
        seed: &[u8; 32],
        allowed: &[[u8; 32]],
    ) -> Result<(
        Service,
        impl Stream<Item = Result<StreamBox>> + Send + use<>,
    )> {
        let cfg = config(nick, allowed)?;
        let client = self.client().await?;
        wait_unlocked(&self.root, nick).await?;
        // A resumed service already has its key in this client's ephemeral
        // store. Arti's injection API rejects duplicate inserts.
        let (svc, requests): (
            Arc<RunningOnionService>,
            futures::stream::BoxStream<'static, _>,
        ) = match client.launch_onion_service_with_hsid(cfg.clone(), identity(seed)) {
            Ok(Some((svc, requests))) => (svc, requests.boxed()),
            Err(_) => {
                let (svc, requests) = client
                    .launch_onion_service(cfg)
                    .map_err(|_| Error::Network)?
                    .ok_or(Error::Protocol)?;
                (svc, requests.boxed())
            }
            _ => return Err(Error::Protocol),
        };
        if svc.onion_address() != Some(address(seed).parse::<HsId>().map_err(|_| Error::Protocol)?)
        {
            return Err(Error::Protocol);
        }
        let streams = tor_hsservice::handle_rend_requests(requests)
            .map(|r| async move {
                let stream = r
                    .accept(Connected::new_empty())
                    .await
                    .map_err(|_| Error::Network)?;
                Ok(Box::new(stream.compat()) as StreamBox)
            })
            .buffer_unordered(8);
        Ok((
            Service {
                svc,
                nick: nick.into(),
            },
            streams,
        ))
    }
}
pub struct Service {
    svc: Arc<RunningOnionService>,
    nick: String,
}
impl Service {
    pub fn reconfigure(&self, allowed: &[[u8; 32]]) -> Result<()> {
        self.svc
            .reconfigure(config(&self.nick, allowed)?, Reconfigure::AllOrNothing)
            .map_err(|_| Error::Network)
    }
}

pub async fn wait_unlocked(root: &Path, nick: &str) -> Result<()> {
    let lock = root.join("state/hss").join(format!("{nick}.lock"));
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&lock)
            {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(_) => return Err(Error::Network),
                Ok(file) if file.try_lock().is_ok() => return Ok(()),
                Ok(_) => tokio::time::sleep(Duration::from_millis(30)).await,
            }
        }
    })
    .await
    .map_err(|_| Error::Timeout)?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stored_seed_and_restricted_configuration_match_arti() {
        let seed = zeroize::Zeroizing::new([17u8; 32]);
        let id = tor_hscrypto::pk::HsIdKey::from(&identity(&seed)).id();
        assert_eq!(address(&seed).parse::<HsId>().unwrap(), id);
        let allowed = [[1; 32], [2; 32]];
        let old = config("wobble-opaque", &allowed).unwrap();
        let next = config("wobble-opaque", &allowed[..1]).unwrap();
        assert_ne!(old, next);
        assert!(config("wobble-opaque", &[]).is_err());
    }
}
