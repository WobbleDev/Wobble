use super::*;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

fn member(target: &str) -> Value {
    if target.starts_with("dbid:") {
        json!({".tag":"dropbox_id","dropbox_id":target})
    } else {
        json!({".tag":"email","email":target})
    }
}
fn invite_name(id: &[u8; 16], suffix: &str) -> String {
    format!("join-{}.{suffix}", hex(id))
}
fn endpoint(ticket: &Invite) -> Result<&str> {
    if ticket.mode != SyncMode::AlwaysAvailableDropbox {
        return Err(Error::Inactive);
    }
    ticket
        .endpoint
        .as_deref()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .ok_or(Error::Protocol)
}
impl<H: Host> DropboxApiTransport<H> {
    pub(super) async fn poll_job(
        &self,
        method: &'static str,
        ns: Option<&str>,
        id: &str,
    ) -> Result<Value> {
        for _ in 0..60 {
            let status = self.rpc(method, ns, json!({"async_job_id":id})).await?;
            match field(&status, ".tag")? {
                "complete" => return Ok(status),
                "in_progress" => sleep(Duration::from_millis(500)).await,
                "failed" => return Err(http::tagged_error(&status)),
                _ => return Err(Error::Protocol),
            }
        }
        Err(Error::Timeout)
    }
    pub(super) async fn share(&self, tag: &[u8; 16]) -> Result<String> {
        let mut status=self.rpc("sharing/share_folder",None,json!({"path":format!("/Wobble Sync/{}",hex(tag)),"acl_update_policy":{".tag":"editors"}})).await?;
        if let Some(id) = status["async_job_id"].as_str() {
            status = self
                .poll_job("sharing/check_share_job_status", None, id)
                .await?;
        }
        Ok(field(&status, "shared_folder_id")?.into())
    }
    pub(super) async fn add(&self, ns: &str, targets: &[String]) -> Result<()> {
        if targets.is_empty() {
            return Ok(());
        }
        let members: Vec<_> = targets
            .iter()
            .map(|s| json!({"member":member(s),"access_level":{".tag":"editor"}}))
            .collect();
        self.rpc(
            "sharing/add_folder_member",
            None,
            json!({"shared_folder_id":ns,"members":members,"quiet":true}),
        )
        .await?;
        Ok(())
    }
    async fn remove(&self, ns: &str, target: &str) -> Result<()> {
        let job = self
            .rpc(
                "sharing/remove_folder_member",
                None,
                json!({"shared_folder_id":ns,"member":member(target),"leave_a_copy":false}),
            )
            .await?;
        if let Some(id) = job["async_job_id"].as_str() {
            self.poll_job("sharing/check_remove_member_job_status", None, id)
                .await?;
        }
        Ok(())
    }
    pub(super) async fn mountable(&self) -> Result<Vec<Value>> {
        let mut list = self
            .rpc("sharing/list_mountable_folders", None, json!({"limit":100}))
            .await?;
        let mut entries = vec![];
        loop {
            entries.extend(
                list["entries"]
                    .as_array()
                    .ok_or(Error::Protocol)?
                    .iter()
                    .cloned(),
            );
            if entries.len() > 1000 {
                return Err(Error::TooLarge);
            }
            let Some(cursor) = list["cursor"].as_str() else {
                break;
            };
            list = self
                .rpc(
                    "sharing/list_mountable_folders/continue",
                    None,
                    json!({"cursor":cursor}),
                )
                .await?;
        }
        Ok(entries)
    }
    pub(super) async fn mount(&self, ns: &str) -> Result<()> {
        match self
            .rpc("sharing/mount_folder", None, json!({"shared_folder_id":ns}))
            .await
        {
            Ok(_) | Err(Error::AlreadyExists) => Ok(()),
            Err(e) => Err(e),
        }
    }
    pub async fn enable(&self, ws: &str) -> Result<()> {
        if self
            .site(ws)
            .is_ok_and(|s| s.dropbox_shared_folder_id.is_none())
        {
            return self.resume_enable(ws).await;
        }
        let info = self.host.with_db(|db| {
            enable_worksite_sync_on_db(db, ws, SyncMode::AlwaysAvailableDropbox, None)
        })?;
        self.provision(ws, &info.worksite_tag).await
    }
    /// Retry after an interrupted enable without re-founding the Worksite.
    pub async fn resume_enable(&self, ws: &str) -> Result<()> {
        let site = self.site(ws)?;
        if site.dropbox_shared_folder_id.is_some() {
            return Err(Error::AlreadyExists);
        }
        let tag = self
            .host
            .with_db(|db| Ok(load_current_epoch_material(db.conn(), ws)?.2.worksite_tag()))?;
        self.provision(ws, &tag).await
    }
    fn site(&self, ws: &str) -> Result<SyncedWorksite> {
        self.host
            .with_db(|db| list_synced_worksites(db.conn()))?
            .into_iter()
            .find(|s| s.worksite_id == ws && s.mode == SyncMode::AlwaysAvailableDropbox)
            .ok_or(Error::Inactive)
    }
    async fn provision(&self, ws: &str, tag: &[u8; 16]) -> Result<()> {
        let ns = self.share(tag).await?;
        self.host
            .with_db(|db| update_dropbox_sync_metadata(db.conn(), ws, Some(&ns), None))?;
        let first = self
            .host
            .with_db(|db| list_pending_outbox(db.conn(), ws, 1))?
            .pop()
            .ok_or(Error::Protocol)?;
        self.upload(&ns, &first.bytes).await?;
        self.host
            .with_db(|db| mark_outbox_delivered(db.conn(), ws, &first.envelope_id))
    }
    pub async fn invite(&self, ws: &str, target: &str) -> Result<Invite> {
        let ticket = self
            .host
            .with_db(|db| create_dropbox_invite(db.conn(), ws, target))?;
        self.add(endpoint(&ticket)?, &[target.to_owned()]).await?;
        Ok(ticket)
    }
    pub async fn cancel(&self, ws: &str, id: &[u8; 16]) -> Result<()> {
        let Some(p) = self
            .host
            .with_db(|db| pending_access(db.conn(), ws))?
            .into_iter()
            .find(|p| p.invite_id == *id)
        else {
            return Ok(());
        };
        match self.remove(&p.folder, &p.target).await {
            Ok(()) | Err(Error::NotMember) => {}
            Err(e) => return Err(e),
        }
        self.host
            .with_db(|db| cancel_join_invite(db.conn(), ws, id))?;
        Ok(())
    }
    pub async fn decline(&self, ws: &str, id: &[u8; 16]) -> Result<()> {
        self.cancel(ws, id).await
    }
    async fn invite_file(
        &self,
        ns: &str,
        id: &[u8; 16],
        suffix: &str,
        cap: usize,
    ) -> Result<(Vec<u8>, i64)> {
        let name = invite_name(id, suffix);
        let meta = self
            .rpc(
                "files/get_metadata",
                Some(ns),
                json!({"path":format!("/{name}")}),
            )
            .await?;
        if field(&meta, "name")? != name {
            return Err(Error::Protocol);
        }
        let time = OffsetDateTime::parse(field(&meta, "server_modified")?, &Rfc3339)
            .map_err(|_| Error::Protocol)?
            .unix_timestamp();
        Ok((self.download(ns, &meta, cap).await?, time))
    }
    async fn submission(&self, ws: &str, ns: &str, id: &[u8; 16]) -> Result<JoinRequest> {
        let (bytes, when) = self
            .invite_file(ns, id, "request", MAX_JOIN_REQUEST_BYTES)
            .await?;
        let request = JoinRequest::decode(&bytes)?;
        self.host
            .with_db(|db| record_join_submission(db.conn(), ws, id, &request, when))?;
        Ok(request)
    }
    pub async fn cleanup_expired(&self, ws: &str, at: i64) -> Result<()> {
        for access in self.host.with_db(|db| pending_access(db.conn(), ws))? {
            if access.submitted {
                continue;
            }
            match self.submission(ws, &access.folder, &access.invite_id).await {
                Ok(_) => {
                    self.host.sync_updated(ws);
                    continue;
                }
                Err(Error::NotFound | Error::TooLarge | Error::Core(_)) => {
                    if at >= access.submit_by {
                        self.cancel(ws, &access.invite_id).await?
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    async fn check_pending(&self, ticket: &Invite) -> Result<()> {
        if self
            .rotations(None, endpoint(ticket)?, ticket.epoch)
            .await?
            .iter()
            .any(|b| {
                KeyRotationEnvelope::decode(b).is_ok_and(|r| r.payload.new_epoch > ticket.epoch)
            })
        {
            return Err(Error::RevokedDuringInvite);
        }
        Ok(())
    }
    pub async fn ensure_mounted(&self, ticket: &Invite) -> Result<()> {
        let ns = endpoint(ticket)?;
        if !self
            .mountable()
            .await?
            .iter()
            .any(|entry| entry["shared_folder_id"] == ns)
        {
            // The previous attempt may already have mounted the folder.
            match self.list(ns, None).await {
                Ok(_) => {}
                Err(Error::AccessDenied | Error::NotFound) => return Err(Error::EmailMismatch),
                Err(e) => return Err(e),
            }
        } else {
            self.mount(ns).await?;
        }
        Ok(())
    }
    pub async fn submit(&self, ticket: &Invite) -> Result<JoinRequest> {
        ticket.check_submission(now()).map_err(|_| Error::Expired)?;
        let (request, _) = self
            .host
            .with_db(|db| wobble_core::sync::api::prepare_join(db, ticket, None))?;
        self.ensure_mounted(ticket).await?;
        self.check_pending(ticket).await?;
        let ns = endpoint(ticket)?;
        self.put(
            ns,
            &invite_name(&ticket.invite_id, "request"),
            &request.encode()?,
        )
        .await?;
        Ok(request)
    }
    pub async fn approve(&self, ws: &str, ticket: &Invite) -> Result<()> {
        let ns = endpoint(ticket)?;
        self.approve_id(ws, ns, ticket.invite_id).await
    }
    pub async fn approve_pending(&self, ws: &str, id: [u8; 16]) -> Result<()> {
        let pending = self
            .host
            .with_db(|db| pending_access(db.conn(), ws))?
            .into_iter()
            .find(|p| p.invite_id == id && p.submitted)
            .ok_or(Error::NotFound)?;
        self.approve_id(ws, &pending.folder, id).await
    }
    async fn approve_id(&self, ws: &str, ns: &str, id: [u8; 16]) -> Result<()> {
        if folder(&self.site(ws)?)? != ns {
            return Err(Error::RevokedDuringInvite);
        }
        let request = self.submission(ws, ns, &id).await?;
        let approval = self
            .host
            .with_db(|db| approve_join_request(db.conn(), ws, id, &request))?;
        self.put(ns, &invite_name(&id, "approval"), &approval.encode()?)
            .await?;
        self.host
            .with_db(|db| mark_approval_delivered(db.conn(), ws, &id))
    }
    pub(super) async fn retry_approvals(&self, ws: &str) -> Result<()> {
        loop {
            let rows = self
                .host
                .with_db(|db| list_pending_approvals(db.conn(), ws))?;
            if rows.is_empty() {
                return Ok(());
            }
            for row in rows {
                let ns = row.folder.as_deref().ok_or(Error::Protocol)?;
                self.put(ns, &invite_name(&row.invite_id, "approval"), &row.bytes)
                    .await?;
                self.host
                    .with_db(|db| mark_approval_delivered(db.conn(), ws, &row.invite_id))?;
            }
        }
    }
    pub async fn receive_approval(
        &self,
        ticket: &Invite,
        request: &JoinRequest,
        relink: bool,
    ) -> Result<()> {
        let raw = match self
            .invite_file(endpoint(ticket)?, &ticket.invite_id, "approval", file_cap())
            .await
        {
            Err(Error::NotFound) => {
                self.check_pending(ticket).await?;
                let ns = endpoint(ticket)?;
                let name = invite_name(&ticket.invite_id, "request");
                match self
                    .rpc(
                        "files/get_metadata",
                        Some(ns),
                        json!({"path":format!("/{name}")}),
                    )
                    .await
                {
                    Err(Error::NotFound) => {
                        ticket.check_submission(now()).map_err(|_| Error::Expired)?;
                        self.put(ns, &name, &request.encode()?).await?;
                    }
                    Err(e) => return Err(e),
                    Ok(_) => {}
                }
                return Err(Error::NotFound);
            }
            res => res?.0,
        };
        let approval = JoinApproval::decode(&raw)?;
        self.host.with_db(|db| {
            if relink {
                relink_restored_worksite_on_db(db, ticket, request, &approval, None)
            } else {
                join_from_approval_on_db(db, ticket, request, &approval, None)
            }
        })
    }

    /// Invoke under the same quiesce guard as other changes to membership.
    pub async fn revoke(&self, ws: &str, peer: &str) -> Result<()> {
        let site = self.site(ws)?;
        let old = folder(&site)?;
        let (head, registry, me) = self.host.with_db(|db| {
            let (_, head, _, registry) = load_current_epoch_material(db.conn(), ws)?;
            Ok((
                head,
                registry,
                load_device_identity(db.conn())?.map(|d| d.device_id),
            ))
        })?;
        let me = me.ok_or(Error::Inactive)?;
        if me == peer {
            return Err(Error::Inactive);
        }
        let removed = registry
            .active_peer(peer)
            .and_then(|p| p.dropbox_account_id.clone())
            .ok_or(Error::MissingAccount)?;
        let mut remaining = Vec::new();
        for p in registry
            .active_peers
            .values()
            .filter(|p| p.device_id != me && p.device_id != peer)
        {
            let id = p.dropbox_account_id.clone().ok_or(Error::MissingAccount)?;
            if id == removed {
                return Err(Error::Protocol);
            }
            remaining.push(id);
        }
        // A peer that has yet to see an enrollment needs its signed predecessor
        // in the old namespace before it can follow the new pointer.
        while let Some(row) = self
            .host
            .with_db(|db| list_pending_outbox(db.conn(), ws, 1))?
            .pop()
        {
            if !row.bytes.starts_with(&KEY_ROTATION_MAGIC) {
                break;
            }
            if !KeyRotationEnvelope::decode(&row.bytes)?
                .payload
                .revoked_device_ids
                .is_empty()
            {
                return Err(Error::AlreadyExists);
            }
            self.upload(old, &row.bytes).await?;
            self.host
                .with_db(|db| mark_outbox_delivered(db.conn(), ws, &row.envelope_id))?;
        }
        let key = EpochKey::generate()?;
        let previous = self
            .host
            .with_db(|db| Ok(load_current_epoch_material(db.conn(), ws)?.2))?;
        let new_folder = self
            .share(&successor_name(&previous, &key.worksite_tag()[..8]))
            .await?;
        self.add(&new_folder, &remaining).await?;
        let bytes = self.host.with_db(|db| {
            revoke_peer_with_key_on_db(db, ws, peer, Some(new_folder.clone()), head, &key)
        })?;
        let plan = FolderRotation {
            old_folder: old.into(),
            new_folder,
            removed_account: removed,
            bytes,
        };
        let snapshot = self.host.with_db(|db| seal_snapshot(db.conn(), ws))?;
        self.finish_rotation(&plan, &snapshot).await?;
        self.host.with_db(|db| {
            mark_outbox_delivered(db.conn(), ws, blake3::hash(&plan.bytes).as_bytes())
        })
    }
    pub(super) async fn finish_merge(
        &self,
        ws: &str,
        plan: MergeCleanup,
        bytes: &[u8],
    ) -> Result<()> {
        // Neither branch alone excludes the union of removed peers. The selected
        // namespace must be clean before publishing the merged key or snapshot.
        let mut folders = std::collections::BTreeSet::from([plan.selected.clone()]);
        folders.extend(plan.branches.iter().map(|(ns, _)| ns.clone()));
        for ns in &folders {
            if ns == &plan.selected && !plan.branches.iter().any(|(id, _)| id == ns) {
                continue;
            }
            for account in &plan.accounts {
                match self.remove(ns, account).await {
                    Ok(()) | Err(Error::NotMember) => {}
                    Err(Error::AccessDenied | Error::FolderOwner) if ns != &plan.selected => {}
                    Err(e) => return Err(e),
                }
            }
        }
        let snapshot = self.host.with_db(|db| seal_snapshot(db.conn(), ws))?;
        self.upload(&plan.selected, &snapshot).await?;
        // Either branch can be the only one a returning peer has mounted.
        for ns in folders {
            for (_, parent) in &plan.branches {
                self.upload(&ns, parent).await?;
            }
            self.upload(&ns, bytes).await?;
        }
        Ok(())
    }
    pub(super) async fn finish_rotation(
        &self,
        plan: &FolderRotation,
        snapshot: &[u8],
    ) -> Result<()> {
        self.upload(&plan.new_folder, snapshot).await?;
        self.upload(&plan.new_folder, &plan.bytes).await?;
        match self.remove(&plan.old_folder, &plan.removed_account).await {
            Ok(()) | Err(Error::NotMember) => {}
            Err(Error::AccessDenied | Error::FolderOwner) => {
                let members = self
                    .rpc(
                        "sharing/list_folder_members",
                        None,
                        json!({"shared_folder_id":plan.old_folder}),
                    )
                    .await?;
                if !members["users"].as_array().is_some_and(|peers| {
                    peers.iter().any(|p| {
                        p["user"]["account_id"] == plan.removed_account
                            && p["access_type"][".tag"] == "owner"
                    })
                }) {
                    return Err(Error::AccessDenied);
                }
            }
            Err(e) => return Err(e),
        }
        self.upload(&plan.old_folder, &plan.bytes).await
    }
}
