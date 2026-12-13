//! Dropbox is an untrusted, namespace-addressed store. Only content hashes are filenames.
mod http;
mod sharing;
use self::http::{Api, RPC_CAP};
use super::*;
use crate::oauth::PendingOAuth;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::sleep;
use wobble_core::sync::{capture::*, crypto::*, SyncMode};

#[derive(Clone)]
pub struct DropboxApiTransport<H> {
    api: Api,
    host: H,
}
fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key].as_str().ok_or(Error::Protocol)
}
fn folder(site: &SyncedWorksite) -> Result<&str> {
    if site.mode != SyncMode::AlwaysAvailableDropbox {
        return Err(Error::Inactive);
    }
    site.dropbox_shared_folder_id
        .as_deref()
        .ok_or(Error::Inactive)
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn filename(bytes: &[u8]) -> String {
    format!("{}.wbld", blake3::hash(bytes).to_hex())
}
fn file_cap() -> usize {
    DataEnvelopeKind::Snapshot.max_serialized_bytes()
}

impl<H: Host> DropboxApiTransport<H> {
    pub fn new(host: H, client_id: &str) -> Result<Self> {
        Ok(Self {
            api: Api::production(client_id)?,
            host,
        })
    }
    #[cfg(feature = "test-fixtures")]
    pub fn fixture(host: H, port: u16) -> Result<Self> {
        Ok(Self {
            host,
            api: Api::fixture(port)?,
        })
    }
    pub async fn authorize(&self, pending: PendingOAuth) -> Result<()> {
        let grant = pending.receive().await?;
        if grant.client_id != self.api.client_id {
            return Err(Error::OAuth);
        }
        let token = self
            .api
            .exchange(&[
                ("grant_type", "authorization_code"),
                ("code", &grant.code),
                ("client_id", &grant.client_id),
                ("redirect_uri", &grant.redirect),
                ("code_verifier", &grant.verifier),
            ])
            .await?;
        if token.refresh_token.is_empty() {
            return Err(Error::OAuth);
        }
        let account = DropboxAccount {
            account_id: token.account_id.ok_or(Error::OAuth)?,
            refresh_token: token.refresh_token,
        };
        self.host
            .with_db(|db| save_dropbox_account(db.conn(), &account))?;
        self.api.set_access(token.access_token).await;
        Ok(())
    }
    async fn rpc(&self, method: &'static str, ns: Option<&str>, arg: Value) -> Result<Value> {
        let bytes = self
            .api
            .call(&self.host, method, ns, arg, None, RPC_CAP)
            .await?;
        serde_json::from_slice(&bytes).map_err(|_| Error::Protocol)
    }
    async fn list(&self, ns: &str, cursor: Option<&str>) -> Result<Value> {
        match cursor {
            None => {
                self.rpc(
                    "files/list_folder",
                    Some(ns),
                    json!({"path":"","limit":16,"include_deleted":true}),
                )
                .await
            }
            Some(c) => {
                self.rpc("files/list_folder/continue", Some(ns), json!({"cursor":c}))
                    .await
            }
        }
    }
    async fn download(&self, ns: &str, entry: &Value, cap: usize) -> Result<Vec<u8>> {
        let size = entry["size"].as_u64().ok_or(Error::Protocol)?;
        if size > cap as u64 {
            return Err(Error::TooLarge);
        }
        let bytes = self
            .api
            .call(
                &self.host,
                "files/download",
                Some(ns),
                json!({"path":format!("/{}",field(entry,"name")?)}),
                None,
                size as usize,
            )
            .await?;
        if bytes.len() != size as usize {
            return Err(Error::Protocol);
        }
        Ok(bytes)
    }
    async fn put(&self, ns: &str, name: &str, bytes: &[u8]) -> Result<()> {
        let arg = json!({"path":format!("/{name}"),"mode":"add","autorename":false,"mute":true});
        match self
            .api
            .call(
                &self.host,
                "files/upload",
                Some(ns),
                arg,
                Some(bytes),
                RPC_CAP,
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(Error::AlreadyExists) => {
                let meta = self
                    .rpc(
                        "files/get_metadata",
                        Some(ns),
                        json!({"path":format!("/{name}")}),
                    )
                    .await?;
                if field(&meta, "name")? == name
                    && self.download(ns, &meta, bytes.len()).await? == bytes
                {
                    Ok(())
                } else {
                    Err(Error::AlreadyExists)
                }
            }
            Err(e) => Err(e),
        }
    }
    async fn upload(&self, ns: &str, bytes: &[u8]) -> Result<()> {
        self.put(ns, &filename(bytes), bytes).await
    }
    async fn page(&self, ns: &str, cursor: Option<&str>, rotations: bool) -> Result<Page> {
        let raw = self.list(ns, cursor).await?;
        let mut page = Page {
            envelopes: Vec::new(),
            cursor: Some(field(&raw, "cursor")?.to_owned()),
            more: raw["has_more"].as_bool().ok_or(Error::Protocol)?,
            deleted: false,
        };
        let mut total = 0;
        for file in raw["entries"].as_array().ok_or(Error::Protocol)? {
            let name = field(file, "name")?;
            let Some(id) = name
                .strip_suffix(".wbld")
                .and_then(|s| blake3::Hash::from_hex(s).ok())
            else {
                continue;
            };
            match field(file, ".tag")? {
                "deleted" => {
                    page.deleted = true;
                    continue;
                }
                "file" => {}
                _ => continue,
            }
            let size = file["size"].as_u64().ok_or(Error::Protocol)?;
            if rotations && size > MAX_ROTATION_BYTES as u64 {
                continue;
            }
            if size > file_cap() as u64
                || total + size > 2 * file_cap() as u64
                || page.envelopes.len() >= 256
            {
                return Err(Error::TooLarge);
            }
            let bytes = self.download(ns, file, file_cap()).await?;
            if blake3::hash(&bytes) != id {
                continue;
            }
            if !rotations || bytes.starts_with(&KEY_ROTATION_MAGIC) {
                total += size;
                page.envelopes.push(bytes);
            }
        }
        Ok(page)
    }
    async fn rotations(&self, ns: &str, epoch: u64) -> Result<Vec<Vec<u8>>> {
        let mut cursor = None;
        let mut result = Vec::new();
        loop {
            let page = self.page(ns, cursor.as_deref(), true).await?;
            for bytes in page.envelopes {
                if KeyRotationEnvelope::decode(&bytes).is_ok_and(|r| r.payload.new_epoch >= epoch) {
                    if result.len() >= 64 {
                        return Err(Error::TooLarge);
                    }
                    result.push(bytes);
                }
            }
            if !page.more {
                break;
            }
            cursor = page.cursor;
        }
        Ok(result)
    }
}
#[async_trait]
impl<H: Host> SyncTransport for DropboxApiTransport<H> {
    async fn publish(&self, site: &SyncedWorksite, bytes: &[u8]) -> Result<()> {
        self.upload(folder(site)?, bytes).await
    }
    async fn fetch_unseen(&self, site: &SyncedWorksite) -> Result<Page> {
        self.page(folder(site)?, site.dropbox_cursor.as_deref(), false)
            .await
    }
    async fn subscribe(&self, site: &SyncedWorksite) -> Result<Listener> {
        let ns = folder(site)?.to_owned();
        let cursor = match &site.dropbox_cursor {
            Some(c) => c.clone(),
            None => field(
                &self
                    .rpc(
                        "files/list_folder/get_latest_cursor",
                        Some(&ns),
                        json!({"path":"","include_deleted":true}),
                    )
                    .await?,
                "cursor",
            )?
            .to_owned(),
        };
        let api = self.clone();
        Ok(Box::pin(async move {
            let value = api
                .rpc(
                    "files/list_folder/longpoll",
                    Some(&ns),
                    json!({"cursor":cursor,"timeout":30}),
                )
                .await?;
            if let Some(delay) = value["backoff"].as_u64() {
                sleep(Duration::from_secs(delay)).await;
            }
            Ok(())
        }))
    }
    async fn fetch_rotations_since(&self, site: &SyncedWorksite) -> Result<Vec<Vec<u8>>> {
        let mut all = match self.rotations(folder(site)?, site.epoch).await {
            Ok(v) => v,
            Err(Error::NotFound | Error::AccessDenied) => vec![],
            Err(e) => return Err(e),
        };
        for candidate in self.mountable().await? {
            let Some(name) = candidate["name"].as_str() else {
                continue;
            };
            if name.len() != 32 || !name.bytes().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            let ns = field(&candidate, "shared_folder_id")?;
            // A wiped old folder may leave only a tag-shaped mountable namespace.
            self.mount(ns).await?;
            for bytes in self.rotations(ns, site.epoch).await? {
                if all.len() >= 128 {
                    return Err(Error::TooLarge);
                }
                if KeyRotationEnvelope::decode(&bytes)?.payload.worksite_id == site.worksite_id {
                    all.push(bytes)
                }
            }
        }
        all.sort_by_key(|b| {
            KeyRotationEnvelope::decode(b)
                .map(|r| r.payload.new_epoch)
                .unwrap_or_default()
        });
        Ok(all)
    }
    async fn delete_pruned_deltas(&self, site: &SyncedWorksite, ids: &[[u8; 32]]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let entries: Vec<_> = ids
            .iter()
            .map(|id| json!({"path":format!("/{}.wbld",hex(id))}))
            .collect();
        let ns = folder(site)?;
        let mut job = self
            .rpc("files/delete_batch", Some(ns), json!({"entries":entries}))
            .await?;
        if let Some(id) = job["async_job_id"].as_str() {
            job = self
                .poll_job("files/delete_batch/check", Some(ns), id)
                .await?;
        }
        if let Some(entries) = job["entries"].as_array() {
            for entry in entries {
                if entry[".tag"] == "failure" && !entry.to_string().contains("not_found") {
                    return Err(Error::Protocol);
                }
            }
        }
        Ok(())
    }
    async fn publish_rotation(
        &self,
        _site: &SyncedWorksite,
        plan: &FolderRotation,
        snapshot: &[u8],
    ) -> Result<()> {
        self.finish_rotation(plan, snapshot).await
    }
    async fn maintain(&self, site: &SyncedWorksite) -> Result<()> {
        self.cleanup_expired(&site.worksite_id, now()).await?;
        // Never repair the old pointer before the new uploads and ACL operation
        // have completed. An interrupted rotation is retried by the outbox first.
        if self
            .host
            .with_db(|db| list_pending_outbox(db.conn(), &site.worksite_id, 1))?
            .first()
            .is_some_and(|entry| entry.bytes.starts_with(&KEY_ROTATION_MAGIC))
        {
            return Ok(());
        }
        for plan in self
            .host
            .with_db(|db| folder_rotations(db.conn(), &site.worksite_id))?
        {
            if plan.new_folder != folder(site)? {
                continue;
            }
            let path = format!("/{}", filename(&plan.bytes));
            if let Err(Error::NotFound) = self
                .rpc(
                    "files/get_metadata",
                    Some(&plan.old_folder),
                    json!({"path":path}),
                )
                .await
            {
                let _ = self.upload(&plan.old_folder, &plan.bytes).await;
            }
        }
        Ok(())
    }
}
