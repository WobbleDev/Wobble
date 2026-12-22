//! Equal-peer key rotation, fork merging, conflict resolution, and revocation.
use super::*;
use crate::sync::{crypto::KEY_ROTATION_MAGIC, lifecycle::worksite_sync_status};

/// Outcome of applying a remote `KeyRotationEnvelope` to a Worksite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyRotationOutcome {
    SelfRevoked,
    Duplicate,
    Advanced {
        new_epoch: u64,
        epoch_id: [u8; 32],
    },
    /// Another branch is stored; the named device mints the merge.
    ForkPending {
        merger_device_id: String,
    },
    /// A late branch whose changes the merged head already holds.
    Superseded,
    MergedConcurrent {
        new_epoch: u64,
        merged_epoch_id: [u8; 32],
        ordered_signers: Vec<String>,
    },
    ConflictHalted {
        branch_a_signer: String,
        branch_b_signer: String,
        reason: &'static str,
    },
}

/// Applies a verified remote `KeyRotationEnvelope` to `worksite_id`, persisting the chain in
/// `sync_key_rotations`. The head only ever moves forward, by one of:
///
/// - a rotation of the current head;
/// - a second branch from the head's parent: conflicts halt the Worksite
///   (`peer_conflict_halted`), otherwise the elected device merges and the others wait;
/// - that merge, naming every branch it joins.
///
/// A branch that arrives after its fork was merged halts the Worksite if it conflicts or
/// carries a revocation the merge lacks.
pub fn apply_remote_key_rotation(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyRotationOutcome> {
    atomically(conn, |conn| {
        let outcome = apply_rotation_in_transaction(conn, worksite_id, serialized, None)?;
        if matches!(
            outcome,
            ApplyRotationOutcome::Advanced { .. } | ApplyRotationOutcome::MergedConcurrent { .. }
        ) {
            drain_pending(conn, worksite_id)?;
        }
        Ok(outcome)
    })
}

/// [`apply_remote_key_rotation`] for the live `Db`.
pub fn apply_remote_key_rotation_on_db(
    db: &Db,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyRotationOutcome> {
    apply_rotation_with_folder(db, worksite_id, serialized, None)
}

pub struct MergeFolder {
    pub key: EpochKey,
    pub folder: String,
}

/// Simulate the exact signed merge before allocating a Dropbox namespace.
/// Never expose an intermediate registry or hold a transaction across I/O.
pub fn preview_merge_accounts(
    conn: &Connection,
    ws: &str,
    bytes: &[u8],
) -> Result<Option<Vec<String>>> {
    let tx = conn.unchecked_transaction()?;
    let mut accounts = None;
    if let ApplyRotationOutcome::MergedConcurrent {
        merged_epoch_id, ..
    } = apply_remote_key_rotation(&tx, ws, bytes)?
    {
        let merge: Vec<u8> = tx.query_row(
            "SELECT envelope_bytes FROM sync_key_rotations WHERE worksite_id=?1 AND epoch_id=?2",
            params![ws, merged_epoch_id],
            |r| r.get(0),
        )?;
        if KeyRotationEnvelope::decode(&merge)?
            .payload
            .revoked_device_ids
            .len()
            > 1
        {
            let (_, _, _, registry) = load_current_epoch_material(&tx, ws)?;
            let me = device(&tx)?.device_id;
            accounts = Some(
                registry
                    .active_peers
                    .values()
                    .filter(|p| p.device_id != me)
                    .map(|p| {
                        p.dropbox_account_id.clone().ok_or_else(|| {
                            Error::coded("sync_missing_account", "Missing Dropbox account.")
                        })
                    })
                    .collect::<Result<Vec<_>>>()?,
            );
        }
    }
    tx.rollback()?;
    Ok(accounts)
}

pub fn apply_rotation_with_folder(
    db: &Db,
    worksite_id: &str,
    serialized: &[u8],
    reserved: Option<MergeFolder>,
) -> Result<ApplyRotationOutcome> {
    let outcome = atomically(db.conn(), |conn| {
        let old = folder(conn, worksite_id)?;
        let outcome = apply_rotation_in_transaction(conn, worksite_id, serialized, reserved)?;
        if matches!(
            outcome,
            ApplyRotationOutcome::Advanced { .. } | ApplyRotationOutcome::MergedConcurrent { .. }
        ) {
            drain_pending(conn, worksite_id)?;
        }
        if matches!(
            outcome,
            ApplyRotationOutcome::Advanced { .. } | ApplyRotationOutcome::MergedConcurrent { .. }
        ) && old.is_some()
            && old != folder(conn, worksite_id)?
        {
            queue_full_snapshot(conn, worksite_id)?;
        }
        Ok(outcome)
    })?;
    db.set_merge_snapshot(None);
    Ok(outcome)
}

struct RotationContext<'a> {
    reserved: Option<MergeFolder>,
    conn: &'a Connection,
    worksite_id: &'a str,
    identity: DeviceIdentity,
    mode: SyncMode,
    epoch: u64,
    store: EpochKeyStore,
}

/// One stored or incoming branch of a fork.
struct Branch {
    verified: VerifiedRotation,
    bytes: Vec<u8>,
}

fn lineage_error(epoch: u64, payload: &KeyRotationPayload) -> Error {
    if payload.prev_epoch > epoch {
        Error::coded(
            "sync_missing_prev_epoch",
            "An earlier rotation has not arrived yet.",
        )
    } else if payload.new_epoch < epoch {
        Error::coded("sync_stale_rotation", "This rotation is out of date.")
    } else {
        Error::coded(
            "sync_lineage_mismatch",
            "This rotation does not follow the current epoch.",
        )
    }
}

impl RotationContext<'_> {
    fn entry(&self, epoch: u64) -> Result<&StoredEpochEntry> {
        self.store.epochs.get(&epoch).ok_or_else(|| {
            Error::coded(
                "sync_missing_prev_epoch",
                "Previous epoch registry not found for KeyRotationEnvelope.",
            )
        })
    }

    /// The stored rotations that fork from `parent_id` at `parent_epoch`, in a stable order.
    fn branches(&self, parent_epoch: u64, parent_id: &[u8; 32]) -> Result<Vec<Branch>> {
        let registry = &self.entry(parent_epoch)?.registry;
        let mut statement = self.conn.prepare(
            "SELECT envelope_bytes FROM sync_key_rotations \
             WHERE worksite_id = ?1 AND epoch = ?2 AND prev_epoch_id = ?3 ORDER BY epoch_id",
        )?;
        let rows = statement
            .query_map(
                params![
                    self.worksite_id,
                    (parent_epoch + 1) as i64,
                    parent_id.as_slice()
                ],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|bytes| {
                let verified =
                    KeyRotationEnvelope::verify_outer(&bytes, self.worksite_id, registry)?;
                Ok(Branch { verified, bytes })
            })
            .collect()
    }

    fn store_rotation(&self, verified: &VerifiedRotation, bytes: &[u8]) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO sync_key_rotations \
               (worksite_id, epoch, epoch_id, prev_epoch_id, envelope_bytes, previous_folder) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                self.worksite_id,
                verified.payload.new_epoch as i64,
                verified.epoch_id.as_slice(),
                verified.payload.prev_epoch_ids[0].as_slice(),
                bytes,
                folder(self.conn, self.worksite_id)?,
            ],
        )?;
        if verified.payload.signer_device_id != self.identity.device_id {
            record_peer_activity(
                self.conn,
                self.worksite_id,
                &verified.payload.signer_device_id,
            )?;
        }
        Ok(())
    }

    fn halt(&self, a: &str, b: &str, reason: &'static str) -> Result<ApplyRotationOutcome> {
        self.conn.execute(
            "UPDATE sync_worksite_state SET lifecycle_state = 'peer_conflict_halted' \
             WHERE worksite_id = ?1",
            params![self.worksite_id],
        )?;
        Ok(ApplyRotationOutcome::ConflictHalted {
            branch_a_signer: a.to_owned(),
            branch_b_signer: b.to_owned(),
            reason,
        })
    }

    /// The first conflicting pair among `branches`.
    fn conflict(branches: &[&KeyRotationPayload]) -> Option<(String, String, &'static str)> {
        branches.iter().enumerate().find_map(|(i, a)| {
            branches[i + 1..].iter().find_map(|b| {
                rotation_conflict(a, b).map(|reason| {
                    (
                        a.signer_device_id.clone(),
                        b.signer_device_id.clone(),
                        reason,
                    )
                })
            })
        })
    }

    /// Makes `opened` the head. Refuses to move it anywhere but forward.
    fn advance(&mut self, opened: &OpenedKeyRotation) -> Result<()> {
        let new_epoch = opened.payload.new_epoch;
        let registry = &opened.membership.member_registry;
        if self.mode == SyncMode::DirectArti {
            self.prune_direct_outbox(registry)?;
        }
        self.reseal_pending(opened)?;
        self.conn.execute(
            "DELETE FROM sync_delivery WHERE worksite_id=?1",
            [self.worksite_id],
        )?;
        if let Some(next) = &opened.membership.dropbox_shared_folder_id {
            if folder(self.conn, self.worksite_id)?.as_ref() != Some(next) {
                // Deletion candidates belong to the namespace we just left.
                self.conn.execute(
                    "UPDATE sync_envelopes_seen SET delta_for_gc=0,
                    auxiliary_for_gc=0, latest_ack_author=NULL WHERE worksite_id=?1",
                    [self.worksite_id],
                )?;
            }
        }
        self.store.epochs.insert(
            new_epoch,
            StoredEpochEntry {
                epoch_id: opened.epoch_id,
                epoch_key: Zeroizing::new(*opened.new_epoch_key.as_bytes()),
                registry: registry.clone(),
                parents: opened.payload.prev_epoch_ids.clone(),
            },
        );
        let encoded_keys = self.store.encode()?;
        let changed = self.conn.execute(
            "UPDATE sync_worksite_state \
             SET current_epoch = ?1, current_epoch_id = ?2, peer_ack_frontiers_blob=X'', \
                 epoch_keys_blob = ?3, member_registry_blob = ?4, \
                 dropbox_cursor = NULL, \
                 dropbox_shared_folder_id = COALESCE(?5, dropbox_shared_folder_id) \
             WHERE worksite_id = ?6 AND current_epoch < ?1",
            params![
                new_epoch as i64,
                opened.epoch_id.as_slice(),
                encoded_keys.as_slice(),
                encode_registry(registry)?,
                opened.membership.dropbox_shared_folder_id,
                self.worksite_id,
            ],
        )?;
        if changed != 1 {
            return Err(Error::coded(
                "sync_stale_rotation",
                "This rotation would move the Worksite backwards.",
            ));
        }
        self.epoch = new_epoch;
        Ok(())
    }

    /// A rotation of the current head.
    fn extend(&mut self, bytes: &[u8]) -> Result<ApplyRotationOutcome> {
        let outer = KeyRotationEnvelope::verify_outer(
            bytes,
            self.worksite_id,
            &self.entry(self.epoch)?.registry,
        )?;
        if outer
            .payload
            .revoked_device_ids
            .contains(&self.identity.device_id)
        {
            self.store_rotation(&outer, bytes)?;
            return self.self_revoked();
        }
        let opened = KeyRotationEnvelope::verify_and_open(
            bytes,
            self.worksite_id,
            &self.entry(self.epoch)?.registry,
            &self.identity,
        )?;
        self.store_rotation(
            &VerifiedRotation {
                epoch_id: opened.epoch_id,
                payload: opened.payload.clone(),
            },
            bytes,
        )?;
        self.advance(&opened)?;
        Ok(ApplyRotationOutcome::Advanced {
            new_epoch: opened.payload.new_epoch,
            epoch_id: opened.epoch_id,
        })
    }

    /// A second (or later) branch beside the head.
    fn sibling(&mut self, bytes: &[u8], parent_id: [u8; 32]) -> Result<ApplyRotationOutcome> {
        let parent_epoch = self.epoch - 1;
        let fork = self.entry(parent_epoch)?.registry.clone();
        let incoming = KeyRotationEnvelope::verify_outer(bytes, self.worksite_id, &fork)?;
        // Check the membership now when this device can read it.
        let addressed = incoming
            .payload
            .sealed_boxes
            .iter()
            .any(|b| b.recipient_device_id == self.identity.device_id);
        if addressed {
            KeyRotationEnvelope::verify_and_open(bytes, self.worksite_id, &fork, &self.identity)?;
        }
        self.store_rotation(&incoming, bytes)?;

        let branches = self.branches(parent_epoch, &parent_id)?;
        let payloads: Vec<&KeyRotationPayload> =
            branches.iter().map(|b| &b.verified.payload).collect();
        if let Some((a, b, reason)) = Self::conflict(&payloads) {
            return self.halt(&a, &b, reason);
        }
        if incoming
            .payload
            .revoked_device_ids
            .contains(&self.identity.device_id)
        {
            return self.self_revoked();
        }
        let Some(merger) = elected_merger(&fork, &payloads) else {
            return self.halt("", "", "no_eligible_merger");
        };
        if merger != self.identity.device_id {
            return Ok(ApplyRotationOutcome::ForkPending {
                merger_device_id: merger,
            });
        }
        self.merge(&fork, &branches)
    }

    /// Mints the merge of `branches` as the elected device.
    fn merge(
        &mut self,
        fork: &MemberRegistry,
        branches: &[Branch],
    ) -> Result<ApplyRotationOutcome> {
        let mut opened = branches
            .iter()
            .map(|branch| {
                KeyRotationEnvelope::verify_and_open(
                    &branch.bytes,
                    self.worksite_id,
                    fork,
                    &self.identity,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        opened.sort_by(|a, b| a.payload.signer_device_id.cmp(&b.payload.signer_device_id));
        let Ok(registry) = merged_registry(fork, &opened) else {
            return self.halt(
                &opened[0].payload.signer_device_id,
                &opened[1].payload.signer_device_id,
                "conflicting_enrollment",
            );
        };
        let payloads: Vec<&KeyRotationPayload> = opened.iter().map(|b| &b.payload).collect();
        let revoked = revoked_by_any(&payloads);
        let branch_epoch = opened[0].payload.new_epoch;
        let (key, folder) = match self.reserved.take() {
            Some(plan) => (plan.key, Some(plan.folder)),
            None => (EpochKey::generate()?, None),
        };
        let (_, bytes, _) = KeyRotationEnvelope::seal(
            self.worksite_id,
            branch_epoch,
            opened.iter().map(|b| b.epoch_id).collect(),
            branch_epoch + 1,
            &self.identity,
            &key,
            &registry,
            &revoked,
            Vec::new(),
            // Prefer a revocation folder over the original namespace of a concurrent join.
            folder.or_else(|| {
                opened
                    .iter()
                    .filter(|b| !b.payload.revoked_device_ids.is_empty())
                    .chain(opened.iter())
                    .find_map(|b| b.membership.dropbox_shared_folder_id.clone())
            }),
        )?;
        // Open our own merge as every other peer will, so it meets the same rules.
        let merged =
            KeyRotationEnvelope::verify_and_open(&bytes, self.worksite_id, fork, &self.identity)?;
        self.store_rotation(
            &VerifiedRotation {
                epoch_id: merged.epoch_id,
                payload: merged.payload.clone(),
            },
            &bytes,
        )?;
        self.advance(&merged)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_outbox \
               (envelope_id, worksite_id, envelope_bytes, pending_transports) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                merged.epoch_id.as_slice(),
                self.worksite_id,
                bytes,
                pending_transports_json(self.mode),
            ],
        )?;
        Ok(ApplyRotationOutcome::MergedConcurrent {
            new_epoch: merged.payload.new_epoch,
            merged_epoch_id: merged.epoch_id,
            ordered_signers: opened
                .iter()
                .map(|b| b.payload.signer_device_id.clone())
                .collect(),
        })
    }

    /// Another device's merge of branches that include the head.
    fn accept_merge(&mut self, bytes: &[u8], parent_id: [u8; 32]) -> Result<ApplyRotationOutcome> {
        let parent_epoch = self.epoch - 1;
        let fork = self.entry(parent_epoch)?.registry.clone();
        let incoming = KeyRotationEnvelope::verify_outer(bytes, self.worksite_id, &fork)?;
        let branches = self.branches(parent_epoch, &parent_id)?;
        let (joined, omitted): (Vec<Branch>, Vec<Branch>) = branches.into_iter().partition(|b| {
            incoming
                .payload
                .prev_epoch_ids
                .contains(&b.verified.epoch_id)
        });
        if joined.len() != incoming.payload.prev_epoch_ids.len() {
            return Err(Error::coded(
                "sync_missing_prev_epoch",
                "A merged branch has not arrived yet.",
            ));
        }
        let payloads: Vec<&KeyRotationPayload> =
            joined.iter().map(|b| &b.verified.payload).collect();
        if let Some((a, b, reason)) = Self::conflict(&payloads) {
            self.store_rotation(&incoming, bytes)?;
            return self.halt(&a, &b, reason);
        }
        if elected_merger(&fork, &payloads).as_ref() != Some(&incoming.payload.signer_device_id) {
            return Err(Error::coded(
                "sync_unauthorized_signer",
                "Only the elected device may merge these branches.",
            ));
        }
        if incoming.payload.revoked_device_ids != revoked_by_any(&payloads) {
            return Err(Error::coded(
                "sync_invalid_registry",
                "A merge revokes exactly what its branches revoke.",
            ));
        }
        if incoming
            .payload
            .revoked_device_ids
            .contains(&self.identity.device_id)
        {
            self.store_rotation(&incoming, bytes)?;
            return self.self_revoked();
        }
        let merged =
            KeyRotationEnvelope::verify_and_open(bytes, self.worksite_id, &fork, &self.identity)?;
        // Every surviving fork member can open every parent. Recompute
        // the same intersection as the elected peer, including overlapping removals.
        let opened = joined
            .iter()
            .map(|branch| {
                KeyRotationEnvelope::verify_and_open(
                    &branch.bytes,
                    self.worksite_id,
                    &fork,
                    &self.identity,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let expected = merged_registry(&fork, &opened)?;
        let actual = &merged.membership.member_registry;
        if expected.active_peers != actual.active_peers
            || expected.revoked_device_ids != actual.revoked_device_ids
            || expected.cutoffs.len() != actual.cutoffs.len()
            || !expected.cutoffs.iter().all(|(id, v)| {
                actual.cutoffs.get(id).is_some_and(|other| {
                    VersionVector::decode(other).ok() == VersionVector::decode(v).ok()
                })
            })
        {
            return Err(Error::coded(
                "sync_invalid_registry",
                "Conflicting merged membership.",
            ));
        }
        self.store_rotation(&incoming, bytes)?;
        self.advance(&merged)?;
        let head = &merged.membership.member_registry;
        for late in &omitted {
            if let Some(outcome) = self.judge_late(late, &fork, &payloads, head)? {
                return Ok(outcome);
            }
        }
        Ok(ApplyRotationOutcome::Advanced {
            new_epoch: merged.payload.new_epoch,
            epoch_id: merged.epoch_id,
        })
    }

    /// Halts for a branch left out of a merge if it conflicts, revokes someone still in, or
    /// enrolls someone the head does not have.
    fn judge_late(
        &self,
        late: &Branch,
        fork: &MemberRegistry,
        merged_branches: &[&KeyRotationPayload],
        head: &MemberRegistry,
    ) -> Result<Option<ApplyRotationOutcome>> {
        let payload = &late.verified.payload;
        for branch in merged_branches {
            if let Some(reason) = rotation_conflict(payload, branch) {
                return self
                    .halt(&payload.signer_device_id, &branch.signer_device_id, reason)
                    .map(Some);
            }
        }
        let revokes = payload
            .revoked_device_ids
            .iter()
            .any(|id| !head.revoked_device_ids.contains(id));
        // A device a branch enrolls is only visible to a recipient of that branch.
        let enrolls = payload.sealed_boxes.iter().any(|sealed| {
            let id = &sealed.recipient_device_id;
            !fork.active_peers.contains_key(id)
                && !head.active_peers.contains_key(id)
                && !head.revoked_device_ids.contains(id)
        });
        if revokes || enrolls {
            let reason = if revokes {
                "late_concurrent_revocation"
            } else {
                "late_concurrent_enrollment"
            };
            return self.halt(&payload.signer_device_id, "", reason).map(Some);
        }
        Ok(None)
    }

    /// A branch of a fork that the head already merged.
    fn late_sibling(&mut self, bytes: &[u8], parent_id: [u8; 32]) -> Result<ApplyRotationOutcome> {
        let parent_epoch = self.epoch - 2;
        let fork = self.entry(parent_epoch)?.registry.clone();
        let incoming = KeyRotationEnvelope::verify_outer(bytes, self.worksite_id, &fork)?;
        let head = self.entry(self.epoch)?;
        let head_registry = head.registry.clone();
        let merged_ids = head.parents.clone();
        let branches = self.branches(parent_epoch, &parent_id)?;
        let payloads: Vec<&KeyRotationPayload> = branches
            .iter()
            .filter(|b| merged_ids.contains(&b.verified.epoch_id))
            .map(|b| &b.verified.payload)
            .collect();
        self.store_rotation(&incoming, bytes)?;
        let late = Branch {
            verified: incoming,
            bytes: bytes.to_vec(),
        };
        Ok(self
            .judge_late(&late, &fork, &payloads, &head_registry)?
            .unwrap_or(ApplyRotationOutcome::Superseded))
    }

    /// The `prev_epoch_id` of a stored rotation.
    fn parent_of(&self, epoch_id: &[u8; 32]) -> Result<Option<[u8; 32]>> {
        let parent: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT prev_epoch_id FROM sync_key_rotations \
                 WHERE worksite_id = ?1 AND epoch_id = ?2",
                params![self.worksite_id, epoch_id.as_slice()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(parent.and_then(|bytes| bytes.try_into().ok()))
    }
}

fn apply_rotation_in_transaction(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
    reserved: Option<MergeFolder>,
) -> Result<ApplyRotationOutcome> {
    require_active(conn, worksite_id)?;
    let payload = KeyRotationEnvelope::decode(serialized)?.payload;
    let envelope_id = *blake3::hash(serialized).as_bytes();
    let already_stored: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sync_key_rotations WHERE worksite_id = ?1 AND epoch_id = ?2",
            params![worksite_id, envelope_id.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    if already_stored.is_some() {
        return Ok(ApplyRotationOutcome::Duplicate);
    }

    let (mode, _) = crate::sync::lifecycle::worksite_sync_status(conn, worksite_id)?;
    let (epoch, head_id, _, _) = load_current_epoch_material(conn, worksite_id)?;
    let mut context = RotationContext {
        reserved,
        conn,
        worksite_id,
        identity: load_device_identity(conn)?
            .ok_or_else(|| Error::Message("Missing sync_device_identity.".to_owned()))?,
        mode,
        epoch,
        store: load_key_store(conn, worksite_id)?,
    };
    let parents = context.entry(epoch)?.parents.clone();
    let prev = payload.prev_epoch_ids.as_slice();

    if payload.prev_epoch == epoch && prev == [head_id] {
        return context.extend(serialized);
    }
    match parents.as_slice() {
        // The head is one branch of its parent.
        [parent] => {
            if payload.prev_epoch == epoch && prev.len() > 1 && prev.contains(&head_id) {
                return context.accept_merge(serialized, *parent);
            }
            if payload.new_epoch == epoch && prev == [*parent] {
                return context.sibling(serialized, *parent);
            }
        }
        // The head merged a fork.
        [first, _, ..] => {
            if let Some(fork_id) = context.parent_of(first)? {
                if payload.new_epoch.checked_add(1) == Some(epoch) && prev == [fork_id] {
                    return context.late_sibling(serialized, fork_id);
                }
            }
        }
        [] => {}
    }
    Err(lineage_error(epoch, &payload))
}

impl RotationContext<'_> {
    pub(super) fn self_revoked(&self) -> Result<ApplyRotationOutcome> {
        self.conn.execute("UPDATE sync_worksite_state SET lifecycle_state='revoked',dropbox_cursor=NULL WHERE worksite_id=?1",[self.worksite_id])?;
        for table in [
            "sync_outbox",
            "sync_pending_approvals",
            "sync_pending_invites",
            "sync_pending_envelopes",
        ] {
            self.conn.execute(
                &format!("DELETE FROM {table} WHERE worksite_id=?1"),
                [self.worksite_id],
            )?;
        }
        Ok(ApplyRotationOutcome::SelfRevoked)
    }

    /// Drop revoked peers (and self) from Direct Sync outbox rows on rotation so
    /// envelopes waiting only on a revoked device do not stick `pending` forever.
    pub(super) fn prune_direct_outbox(&self, registry: &MemberRegistry) -> Result<()> {
        let mut stmt = self
            .conn
            .prepare("SELECT rowid, pending_transports FROM sync_outbox WHERE worksite_id = ?1")?;
        let rows: Vec<(i64, String)> = stmt
            .query_map([self.worksite_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (rowid, raw) in rows {
            let mut pending: Vec<String> = serde_json::from_str(&raw).map_err(|_| {
                Error::coded("sync_invalid_direct", "Invalid direct outbox transports.")
            })?;
            if pending == ["arti"] {
                pending = registry
                    .active_peers
                    .keys()
                    .filter(|id| id.as_str() != self.identity.device_id)
                    .map(|id| format!("device:{id}"))
                    .collect();
            } else {
                pending.retain(|item| {
                    item.strip_prefix("device:").is_some_and(|id| {
                        id != self.identity.device_id && registry.active_peer(id).is_some()
                    })
                });
            }
            if pending.is_empty() {
                self.conn
                    .execute("DELETE FROM sync_outbox WHERE rowid = ?1", [rowid])?;
            } else {
                self.conn.execute(
                    "UPDATE sync_outbox SET pending_transports = ?1 WHERE rowid = ?2",
                    params![serde_json::to_string(&pending)?, rowid],
                )?;
            }
        }
        Ok(())
    }

    /// Update rows in place, preserving causal order. Never reinterpret a signed rotation.
    pub(super) fn reseal_pending(&self, next: &OpenedKeyRotation) -> Result<()> {
        let mut stmt=self.conn.prepare("SELECT rowid,envelope_bytes FROM sync_outbox WHERE worksite_id=?1 AND substr(envelope_bytes,1,4)!=?2 ORDER BY rowid")?;
        let mut rows = stmt.query(params![self.worksite_id, KEY_ROTATION_MAGIC])?;
        while let Some(row) = rows.next()? {
            let bytes: Vec<u8> = row.get(1)?;
            let header = DataEnvelope::decode(&bytes)?.header;
            let entry = self.entry(header.epoch)?;
            let (_, body, _) = DataEnvelope::open(
                &bytes,
                self.worksite_id,
                header.epoch,
                &entry.epoch_id,
                &EpochKey::from_bytes(*entry.epoch_key),
                &entry.registry,
            )?;
            if body.author_device_id != self.identity.device_id {
                return Err(Error::coded(
                    "sync_unauthorized_author",
                    "Outbox author mismatch.",
                ));
            }
            let (_, sealed, id) = DataEnvelope::seal(
                header.kind,
                next.payload.new_epoch,
                next.epoch_id,
                &next.new_epoch_key,
                &self.identity,
                self.worksite_id,
                body.parents,
                body.crdt_bytes,
            )?;
            self.conn.execute("UPDATE sync_outbox SET envelope_id=?1,envelope_bytes=?2,retry_count=0,next_retry_at=NULL WHERE rowid=?3",params![id,sealed,row.get::<_,i64>(0)?])?;
            record_seen(self.conn, self.worksite_id, &id)?;
        }
        Ok(())
    }
}

pub(super) fn rotate(
    conn: &Connection,
    ws: &str,
    registry: &MemberRegistry,
    revoked: &[String],
    folder: Option<String>,
    key: &EpochKey,
) -> Result<Vec<u8>> {
    let (mode, _) = worksite_sync_status(conn, ws)?;
    let (epoch, id, _, _) = load_current_epoch_material(conn, ws)?;
    let (_, bytes, new_id) = KeyRotationEnvelope::seal(
        ws,
        epoch,
        vec![id],
        epoch + 1,
        &device(conn)?,
        key,
        registry,
        revoked,
        load_crdt(conn, ws)?.oplog_vv().encode(),
        folder,
    )?;
    if !matches!(
        apply_remote_key_rotation(conn, ws, &bytes)?,
        ApplyRotationOutcome::Advanced { .. }
    ) {
        return Err(Error::coded(
            "sync_stale_rotation",
            "Could not advance epoch.",
        ));
    }
    let local_id = device(conn)?.device_id;
    let transports = if mode == SyncMode::DirectArti {
        let recipients: Vec<String> = registry
            .active_peers
            .keys()
            .filter(|id| id.as_str() != local_id)
            .map(|id| format!("device:{id}"))
            .collect();
        if recipients.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&recipients)?)
        }
    } else {
        Some(pending_transports_json(mode).to_owned())
    };
    if let Some(transports) = transports {
        conn.execute("INSERT INTO sync_outbox(envelope_id,worksite_id,envelope_bytes,pending_transports) VALUES(?1,?2,?3,?4)",params![new_id,ws,bytes,transports])?;
    }
    Ok(bytes)
}
/// Reserve the key before creating the tag-named folder. Reject stale ACL plans.
pub fn revoke_peer_with_key_on_db(
    db: &Db,
    ws: &str,
    peer: &str,
    new_folder: Option<String>,
    expected_head: [u8; 32],
    key: &EpochKey,
) -> Result<Vec<u8>> {
    let bytes = atomically(db.conn(), |conn| {
        require_active(conn, ws)?;
        let (_, head, old, mut registry) = load_current_epoch_material(conn, ws)?;
        if head != expected_head || old.as_bytes() == key.as_bytes() {
            return Err(Error::coded("sync_stale_rotation", "Refresh membership."));
        }
        if peer == device(conn)?.device_id || registry.active_peer(peer).is_none() {
            return Err(Error::coded(
                "sync_invalid_peer",
                "Select another active device.",
            ));
        }
        if worksite_sync_status(conn, ws)?.0 == SyncMode::DirectArti {
            let seed = random_32()?;
            let me = device(conn)?.device_id;
            registry
                .active_peers
                .get_mut(&me)
                .ok_or_else(bad_ticket)?
                .arti_onion_address = Some(onion_address(&seed));
            conn.execute(
                "UPDATE sync_worksite_state SET arti_onion_secret_key=?2,arti_hs_nickname=?3 WHERE worksite_id=?1",
                params![ws, seed.as_slice(),generate_opaque_hs_nickname()?],
            )?;
        }
        registry.revoke_peer(peer);
        registry
            .cutoffs
            .insert(peer.into(), load_crdt(conn, ws)?.oplog_vv().encode());
        rotate(
            conn,
            ws,
            &registry,
            &[peer.to_string()],
            new_folder.or(folder(conn, ws)?),
            key,
        )
    })?;
    db.set_merge_snapshot(None);
    Ok(bytes)
}
pub fn revoke_peer_and_rotate_on_db(
    db: &Db,
    ws: &str,
    peer: &str,
    new_folder: Option<String>,
) -> Result<Vec<u8>> {
    let (_, head, _, _) = load_current_epoch_material(db.conn(), ws)?;
    revoke_peer_with_key_on_db(db, ws, peer, new_folder, head, &EpochKey::generate()?)
}

pub enum ConflictResolution {
    Adopt([u8; 32]),
    LocalOnly,
}
pub fn resolve_peer_conflict_on_db(db: &Db, ws: &str, choice: ConflictResolution) -> Result<()> {
    atomically(db.conn(), |conn| {
        let (mode, state) = worksite_sync_status(conn, ws)?;
        if state != LifecycleState::PeerConflictHalted {
            return Err(Error::coded("sync_no_conflict", "No pending conflict."));
        }
        let ConflictResolution::Adopt(id) = choice else {
            return reset_worksite_sync_rows(conn, ws);
        };
        // A verified merged head can be retained without rewinding or opening it
        // as a single-parent branch.
        if load_current_epoch_material(conn, ws)?.1 == id {
            conn.execute("UPDATE sync_worksite_state SET lifecycle_state='active',dropbox_cursor=NULL WHERE worksite_id=?1",[ws])?;
            return Ok(());
        }
        let bytes: Vec<u8> = conn.query_row(
            "SELECT envelope_bytes FROM sync_key_rotations WHERE worksite_id=?1 AND epoch_id=?2",
            params![ws, id],
            |r| r.get(0),
        )?;
        let payload = KeyRotationEnvelope::decode(&bytes)?.payload;
        let store = load_key_store(conn, ws)?;
        let parent = store
            .epochs
            .get(&payload.prev_epoch)
            .filter(|e| payload.prev_epoch_ids == [e.epoch_id])
            .ok_or_else(|| Error::coded("sync_missing_prev_epoch", "Not a stored branch."))?;
        let identity = device(conn)?;
        let opened = KeyRotationEnvelope::verify_and_open(&bytes, ws, &parent.registry, &identity)?;
        if opened.epoch_id != id {
            return Err(Error::coded("sync_stale_rotation", "Head mismatch."));
        }
        let (epoch, _, _, _) = load_current_epoch_material(conn, ws)?;
        let mut ctx = RotationContext {
            reserved: None,
            conn,
            worksite_id: ws,
            mode,
            identity,
            epoch,
            store,
        };
        // Explicit choice is the only path allowed to replace a sibling at the same height.
        conn.execute("UPDATE sync_worksite_state SET current_epoch=?2,lifecycle_state='active',peer_ack_frontiers_blob=X'',dropbox_cursor=NULL WHERE worksite_id=?1",params![ws,payload.prev_epoch as i64])?;
        conn.execute("DELETE FROM sync_outbox WHERE worksite_id=?1 AND substr(envelope_bytes,1,4)=?2 AND envelope_id!=?3",params![ws,KEY_ROTATION_MAGIC,id])?;
        ctx.advance(&opened)?;
        ctx.store
            .epochs
            .retain(|epoch, _| *epoch <= payload.new_epoch);
        conn.execute(
            "UPDATE sync_worksite_state SET epoch_keys_blob=?2 WHERE worksite_id=?1",
            params![ws, ctx.store.encode()?.as_slice()],
        )?;
        Ok(())
    })?;
    db.set_merge_snapshot(None);
    Ok(())
}

pub struct FolderRotation {
    pub old_folder: String,
    pub new_folder: String,
    pub removed_account: String,
    pub bytes: Vec<u8>,
}
/// Replay the publication steps after an interrupted revocation using the persisted,
/// locally signed rotation and the registry that preceded it.
pub fn folder_rotations(conn: &Connection, ws: &str) -> Result<Vec<FolderRotation>> {
    let mut stmt=conn.prepare("SELECT previous_folder,envelope_bytes FROM sync_key_rotations WHERE worksite_id=?1 AND previous_folder IS NOT NULL ORDER BY epoch")?;
    let identity = device(conn)?;
    let store = load_key_store(conn, ws)?;
    let mut rows = stmt.query([ws])?;
    let mut plans = Vec::new();
    while let Some(row) = rows.next()? {
        let old_folder: String = row.get(0)?;
        let bytes: Vec<u8> = row.get(1)?;
        let payload = KeyRotationEnvelope::decode(&bytes)?.payload;
        if payload.signer_device_id != identity.device_id
            || payload.revoked_device_ids.len() != 1
            || payload.prev_epoch_ids.len() != 1
        {
            continue;
        }
        let Some(parent) = store.epochs.get(&payload.prev_epoch) else {
            continue;
        };
        let Some(removed_account) = parent
            .registry
            .active_peer(&payload.revoked_device_ids[0])
            .and_then(|p| p.dropbox_account_id.clone())
        else {
            continue;
        };
        let opened = KeyRotationEnvelope::verify_and_open(&bytes, ws, &parent.registry, &identity)?;
        if let Some(new_folder) = opened
            .membership
            .dropbox_shared_folder_id
            .filter(|f| f != &old_folder)
        {
            plans.push(FolderRotation {
                old_folder,
                new_folder,
                removed_account,
                bytes,
            });
        }
    }
    Ok(plans)
}

/// Verify discovery candidates against the fork registry where available. Full
/// lineage and membership validation still runs on application.
pub fn verify_rotation_candidate(
    conn: &Connection,
    ws: &str,
    bytes: &[u8],
) -> Result<VerifiedRotation> {
    let p = KeyRotationEnvelope::decode(bytes)?.payload;
    let parent = p
        .prev_epoch
        .saturating_sub(u64::from(p.prev_epoch_ids.len() > 1));
    let store = load_key_store(conn, ws)?;
    let signer = store
        .epochs
        .get(&parent)
        .or_else(|| store.epochs.values().next_back())
        .ok_or_else(|| Error::coded("sync_missing_prev_epoch", "No signing registry."))?;
    KeyRotationEnvelope::verify_outer(bytes, ws, &signer.registry)
}

/// The selected branch can still grant access to accounts removed only by
/// a sibling. Resolve *all* accounts from the common fork, before either removal.
pub struct MergeCleanup {
    pub selected: String,
    pub accounts: Vec<String>,
    pub branches: Vec<(String, Vec<u8>)>,
}
pub fn merge_cleanup(conn: &Connection, ws: &str, bytes: &[u8]) -> Result<Option<MergeCleanup>> {
    let p = KeyRotationEnvelope::decode(bytes)?.payload;
    if p.prev_epoch_ids.len() < 2 || p.revoked_device_ids.is_empty() {
        return Ok(None);
    }
    let identity = device(conn)?;
    let store = load_key_store(conn, ws)?;
    let fork = &store
        .epochs
        .get(&p.prev_epoch.saturating_sub(1))
        .ok_or_else(|| Error::coded("sync_missing_prev_epoch", "Missing fork."))?
        .registry;
    let opened = KeyRotationEnvelope::verify_and_open(bytes, ws, fork, &identity)?;
    let selected = opened
        .membership
        .dropbox_shared_folder_id
        .ok_or_else(bad_ticket)?;
    let mut accounts = Vec::new();
    for id in &p.revoked_device_ids {
        let account = fork
            .active_peer(id)
            .and_then(|peer| peer.dropbox_account_id.clone())
            .ok_or_else(|| Error::coded("sync_missing_account", "Missing revoked account."))?;
        if !accounts.contains(&account) {
            accounts.push(account);
        }
    }
    let mut branches = Vec::new();
    for id in p.prev_epoch_ids {
        let branch: Vec<u8> = conn.query_row(
            "SELECT envelope_bytes FROM sync_key_rotations WHERE worksite_id=?1 AND epoch_id=?2",
            params![ws, id],
            |r| r.get(0),
        )?;
        let parent = KeyRotationEnvelope::verify_and_open(&branch, ws, fork, &identity)?;
        branches.push((
            parent
                .membership
                .dropbox_shared_folder_id
                .ok_or_else(bad_ticket)?,
            branch,
        ));
    }
    Ok(Some(MergeCleanup {
        selected,
        accounts,
        branches,
    }))
}

pub fn matches_successor(
    conn: &Connection,
    ws: &str,
    matches: impl Fn(&EpochKey) -> bool,
) -> Result<bool> {
    let store = load_key_store(conn, ws)?;
    Ok(store
        .epochs
        .values()
        .rev()
        .take(2)
        .any(|e| matches(&EpochKey::from_bytes(*e.epoch_key))))
}
