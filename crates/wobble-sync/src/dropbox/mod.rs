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
// Scope discovery to holders of the previous epoch. The folder hint
// never authorizes data exchange. Signed lineage is checked separately.
fn successor_name(previous: &EpochKey, nonce: &[u8]) -> [u8; 16] {
    let mut input = b"Wobble Dropbox successor v1".to_vec();
    input.extend_from_slice(nonce);
    let hash = blake3::keyed_hash(previous.as_bytes(), &input);
    let mut tag = [0; 16];
    tag[..8].copy_from_slice(nonce);
    tag[8..].copy_from_slice(&hash.as_bytes()[..8]);
    tag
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
        let account_id = token.account_id.ok_or(Error::OAuth)?;
        self.api.set_access(token.access_token).await;
        let email = match self
            .api
            .call(
                &self.host,
                "users/get_current_account",
                None,
                Value::Null,
                None,
                RPC_CAP,
            )
            .await
        {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|value| value["email"].as_str().map(str::to_owned)),
            Err(_) => None,
        };
        let account = DropboxAccount {
            account_id,
            refresh_token: token.refresh_token,
            email,
        };
        self.host
            .with_db(|db| save_dropbox_account(db.conn(), &account))?;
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
    async fn page(
        &self,
        ws: Option<&str>,
        ns: &str,
        cursor: Option<&str>,
        rotations: bool,
    ) -> Result<Page> {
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
                    if let Some(ws) = ws.filter(|_| !rotations) {
                        page.deleted |= self.host.with_db(|db| {
                            if !envelope_seen(db.conn(), ws, id.as_bytes())? {
                                return Ok(true);
                            }
                            // A peer has already collected this file. Remove its
                            // local candidacy so it cannot trigger a second GC.
                            finish_gc(db.conn(), ws, &[*id.as_bytes()])?;
                            Ok(false)
                        })?;
                    }
                    continue;
                }
                "file" => {}
                _ => continue,
            }
            let size = file["size"].as_u64().ok_or(Error::Protocol)?;
            if size > file_cap() as u64 || (rotations && size > MAX_ROTATION_BYTES as u64) {
                continue;
            }
            if total + size > 2 * file_cap() as u64 || page.envelopes.len() >= 256 {
                return Err(Error::TooLarge);
            }
            let bytes = match self.download(ns, file, file_cap()).await {
                Ok(bytes) => bytes,
                // Metadata can race a peer's compaction.
                Err(Error::NotFound | Error::TooLarge) => continue,
                Err(e) => return Err(e),
            };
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
    async fn rotations(&self, ws: Option<&str>, ns: &str, epoch: u64) -> Result<Vec<Vec<u8>>> {
        let mut cursor = None;
        let mut result = Vec::new();
        loop {
            let page = self.page(ws, ns, cursor.as_deref(), true).await?;
            for bytes in page.envelopes {
                let Ok(rotation) = KeyRotationEnvelope::decode(&bytes) else {
                    continue;
                };
                if rotation.payload.new_epoch < epoch {
                    continue;
                }
                if let Some(ws) = ws {
                    if rotation.payload.worksite_id != ws {
                        continue;
                    }
                    match self
                        .host
                        .with_db(|db| verify_rotation_candidate(db.conn(), ws, &bytes))
                    {
                        Ok(_) => {}
                        Err(Error::Core("sync_storage")) => {
                            return Err(Error::Core("sync_storage"))
                        }
                        Err(_) => continue,
                    }
                } else if rotation.payload.new_epoch == epoch {
                    continue;
                }
                result.push(bytes);
                if ws.is_none() || result.len() == 64 {
                    return Ok(result);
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
        if bytes.starts_with(&KEY_ROTATION_MAGIC) {
            if let Some(plan) = self
                .host
                .with_db(|db| merge_cleanup(db.conn(), &site.worksite_id, bytes))?
            {
                return self.finish_merge(&site.worksite_id, plan, bytes).await;
            }
        }
        self.upload(folder(site)?, bytes).await
    }
    async fn fetch_unseen(&self, site: &SyncedWorksite) -> Result<Page> {
        self.page(
            Some(&site.worksite_id),
            folder(site)?,
            site.dropbox_cursor.as_deref(),
            false,
        )
        .await
    }
    async fn subscribe(&self, site: &SyncedWorksite) -> Result<Listener> {
        let ns = folder(site)?.to_owned();
        if site.dropbox_cursor.is_none()
            && self
                .mountable()
                .await?
                .iter()
                .any(|f| f["shared_folder_id"] == ns)
        {
            self.mount(&ns).await?;
        }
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
        // Discovery follows incremental catch-up. Only scan the current
        // namespace from scratch for explicit recovery without a cursor.
        let mut all = Vec::new();
        if site.dropbox_cursor.is_none() {
            match self
                .rotations(Some(&site.worksite_id), folder(site)?, site.epoch)
                .await
            {
                Ok(v) => all = v,
                Err(Error::NotFound | Error::AccessDenied) => {}
                Err(e) => return Err(e),
            }
        }
        for candidate in self.mountable().await? {
            let Some(name) = candidate["name"].as_str() else {
                continue;
            };
            if name.len() != 32 || !name.bytes().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            let Ok(ns) = field(&candidate, "shared_folder_id") else {
                continue;
            };
            let nonce = wobble_core::sync::api::parse_id::<8>(&name[..16])?;
            let known = self.host.with_db(|db| {
                matches_successor(db.conn(), &site.worksite_id, |key| {
                    hex(&successor_name(key, &nonce)) == name
                })
            })?;
            if !known {
                continue;
            }
            if self.mount(ns).await.is_err() {
                continue;
            }
            let Ok(rotations) = self
                .rotations(Some(&site.worksite_id), ns, site.epoch)
                .await
            else {
                continue;
            };
            for bytes in rotations {
                if !all.contains(&bytes) && all.len() < 128 {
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
                if entry[".tag"] == "failure" && http::tagged_error(entry) != Error::NotFound {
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
    async fn prepare_merge(&self, accounts: &[String]) -> Result<Option<MergeFolder>> {
        let key = EpochKey::generate()?;
        let folder = self.share(&key.worksite_tag()).await?;
        self.add(&folder, accounts).await?;
        Ok(Some(MergeFolder { key, folder }))
    }
    async fn flush_approvals(&self, site: &SyncedWorksite) -> Result<()> {
        self.retry_approvals(&site.worksite_id).await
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
