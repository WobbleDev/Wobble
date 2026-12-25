//! Per-Worksite Loro CRDT document model and explicit semantic domain mutations.
//!
//! Uses Loro 1.20 (`LoroMap` + `LoroTree`), gating history compaction strictly to `F_ack` (the
//! frontier acknowledged by all active peers).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use loro::{
    ExportMode, Frontiers, IdSpan, LoroDoc, LoroError, LoroMap, LoroTree, LoroValue, PeerID,
    TreeID, TreeParentId, VersionVector, ID,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::attribute_migration::{PositionedWorkerAttributeDefinition, StoredAnswer};
use crate::error::{Error, Result};
use crate::saved_view_persistence::StoredView;
use crate::service::WorkerUpdate;

const ROOT_META: &str = "meta";
const ROOT_ATTRIBUTES: &str = "attributes";
const ROOT_ANSWER_TREE: &str = "answer_tree";
const ROOT_ANSWER_MERGES: &str = "answer_merges";
const ROOT_WORKERS: &str = "workers";
const ROOT_RELATIONSHIPS: &str = "relationships";
const ROOT_AGITATIONS: &str = "agitations";
const ROOT_LANGUAGES: &str = "languages";
const ROOT_SAVED_VIEWS: &str = "saved_views";

fn random_peer_id() -> Result<PeerID> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes)
        .map_err(|e| Error::Message(format!("OS randomness unavailable: {e}")))?;
    Ok(u64::from_le_bytes(bytes))
}

/// The one Loro peer id a device writes a Worksite under for one enrollment, so version vectors
/// and acks grow with devices and joins, not with loads. A new enrollment gets a new id: a
/// device that rejoins must not reuse operation numbers it may already have sent out.
pub fn stable_peer_id(device_id: &str, worksite_id: &str, enrollment_id: &[u8]) -> PeerID {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"wobble-loro-peer-v1");
    hasher.update(device_id.as_bytes());
    hasher.update(worksite_id.as_bytes());
    hasher.update(enrollment_id);
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&hasher.finalize().as_bytes()[..8]);
    // `PeerID::MAX` is reserved by Loro.
    u64::from_le_bytes(bytes).min(PeerID::MAX - 1)
}

/// A Loro operation id as an `InnerBody.parents` entry.
fn encode_parent(id: ID) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[..8].copy_from_slice(&id.peer.to_le_bytes());
    out[8..12].copy_from_slice(&id.counter.to_le_bytes());
    out
}

fn decode_parent(bytes: &[u8; 32]) -> Result<ID> {
    let (head, rest) = bytes.split_at(12);
    let counter = i32::from_le_bytes([head[8], head[9], head[10], head[11]]);
    if rest.iter().any(|b| *b != 0) || counter < 0 {
        return Err(Error::coded(
            "sync_malformed_envelope",
            "Invalid causal parent.",
        ));
    }
    let mut peer = [0u8; 8];
    peer.copy_from_slice(&head[..8]);
    Ok(ID::new(u64::from_le_bytes(peer), counter))
}

fn import_error(e: LoroError) -> Error {
    match e {
        LoroError::ImportUpdatesThatDependsOnOutdatedVersion => Error::coded(
            "sync_needs_snapshot",
            "These changes depend on history this device has compacted away.",
        ),
        other => map_err(other),
    }
}

/// One outbound slice of local operations and the operations it directly follows.
pub struct DeltaChunk {
    pub parents: Vec<[u8; 32]>,
    pub bytes: Vec<u8>,
}

/// What an import left behind.
pub struct ImportedDelta {
    /// Some operations still wait for others, so the document must not be persisted.
    pub pending: bool,
    /// The Workers whose fields, notes or attribute values changed, when nothing else did.
    pub touched_workers: Option<Vec<String>>,
    /// Only the Worksite's name or committee goal changed (and not its locale).
    pub worksite_meta_only: bool,
}

fn map_err(e: impl std::fmt::Display) -> Error {
    Error::Message(format!("CRDT error: {e}"))
}

/// The key, before the writer's peer id, under which a Worker holds a copy of itself for a merge.
const MERGE_COPY: &str = "merged_as:";

fn merge_copies(worker: &LoroMap) -> Vec<String> {
    let keys = worker.keys().filter(|key| key.starts_with(MERGE_COPY));
    keys.filter_map(|key| get_str(worker, &key)).collect()
}

fn get_str(map: &LoroMap, key: &str) -> Option<String> {
    match map.get(key)? {
        loro::ValueOrContainer::Value(LoroValue::String(s)) => Some(s.to_string()),
        _ => None,
    }
}

fn get_i64(map: &LoroMap, key: &str) -> Option<i64> {
    match map.get(key)? {
        loro::ValueOrContainer::Value(LoroValue::I64(n)) => Some(n),
        _ => None,
    }
}

fn get_bool(map: &LoroMap, key: &str) -> Option<bool> {
    match map.get(key)? {
        loro::ValueOrContainer::Value(LoroValue::Bool(b)) => Some(b),
        _ => None,
    }
}

fn get_or_create_submap(parent: &LoroMap, key: &str) -> Result<LoroMap> {
    parent.ensure_mergeable_map(key).map_err(map_err)
}

fn canonical_edge_key(a: &str, b: &str) -> String {
    if a <= b {
        format!("{a}::{b}")
    } else {
        format!("{b}::{a}")
    }
}

fn split_edge_key(key: &str) -> Option<(String, String)> {
    let (a, b) = key.split_once("::")?;
    if a.is_empty() || b.is_empty() {
        return None;
    }
    Some((a.to_owned(), b.to_owned()))
}

/// Raw, uncanonicalized state extracted from a `WorksiteCrdt` before running the
/// deterministic post-merge canonicalization pass.
#[derive(Debug, Clone, Default)]
pub struct RawCrdtState {
    pub locale: String,
    pub name: String,
    pub committee_goal: i64,
    pub attributes: Vec<RawAttribute>,
    pub answers: Vec<RawAnswer>,
    pub language_merges: BTreeMap<String, String>,
    pub agitation_merges: BTreeMap<String, String>,
    pub answer_merges: BTreeMap<String, String>,
    pub agitations: Vec<RawAgitation>,
    pub languages: Vec<RawLanguage>,
    pub workers: Vec<RawWorker>,
    pub relationships: BTreeSet<(String, String)>,
    pub saved_views: Vec<RawSavedView>,
}

#[derive(Debug, Clone)]
pub struct RawAttribute {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub position: i64,
    pub deleted: bool,
}

#[derive(Debug, Clone)]
pub struct RawAnswer {
    pub tree_id: String,
    pub answer_id: String,
    pub attribute_id: String,
    pub parent_answer_id: Option<String>,
    pub value: String,
    pub mode: Option<String>,
    pub abbreviation: Option<String>,
    pub abbreviation_origin: Option<String>,
    pub merged_into: Option<String>,
    pub deleted: bool,
    pub order_rank: usize,
}

#[derive(Debug, Clone)]
pub struct RawAgitation {
    pub id: String,
    pub text: String,
    pub deleted: bool,
}

#[derive(Debug, Clone)]
pub struct RawLanguage {
    pub id: String,
    pub name: String,
    pub deleted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RawWorkerNote {
    pub id: String,
    pub text: String,
    pub timestamp: String,
    pub edited_at: Option<String>,
    pub deleted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RawWorker {
    pub id: String,
    pub name: String,
    pub email: String,
    pub phone: String,
    pub assessment: String,
    pub deleted: bool,
    /// Clearable merge pointer: the Undo of a merge clears it.
    pub merged_into: Option<String>,
    /// The Worker as each device that merged it knew it then, one JSON `RawWorker` each. None
    /// for a merge made by an older build.
    #[serde(skip)]
    pub merged_as: Vec<String>,
    pub attributes: BTreeMap<String, String>,
    pub agitations: BTreeSet<String>,
    pub languages: BTreeSet<String>,
    pub notes: Vec<RawWorkerNote>,
}

impl RawWorker {
    /// Whom the copies stored by merges say this Worker was merged into before.
    pub(crate) fn merges_before(&self) -> Vec<String> {
        let copies = self.merged_as.iter();
        let copies = copies.filter_map(|copy| serde_json::from_str::<RawWorker>(copy).ok());
        copies.filter_map(|copy| copy.merged_into).collect()
    }
}

#[derive(Debug, Clone)]
pub struct RawSavedView {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub snapshot_json: String,
    pub created_at: String,
    pub updated_at: String,
    pub deleted: bool,
}

/// Pure synchronous wrapper around one Worksite's `LoroDoc`.
pub struct WorksiteCrdt {
    doc: LoroDoc,
}

impl WorksiteCrdt {
    pub fn new() -> Result<Self> {
        let doc = LoroDoc::new();
        doc.set_peer_id(random_peer_id()?).map_err(map_err)?;
        Ok(Self { doc })
    }

    pub fn new_with_peer_id(peer_id: PeerID) -> Result<Self> {
        let doc = LoroDoc::new();
        doc.set_peer_id(peer_id).map_err(map_err)?;
        Ok(Self { doc })
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let doc = LoroDoc::new();
        doc.set_peer_id(random_peer_id()?).map_err(map_err)?;
        if !bytes.is_empty() {
            doc.import(bytes).map_err(map_err)?;
        }
        Ok(Self { doc })
    }

    pub fn from_bytes_with_peer_id(bytes: &[u8], peer_id: PeerID) -> Result<Self> {
        let doc = LoroDoc::new();
        doc.set_peer_id(peer_id).map_err(map_err)?;
        if !bytes.is_empty() {
            doc.import(bytes).map_err(map_err)?;
        }
        Ok(Self { doc })
    }

    /// The id this document writes under from here on.
    pub(crate) fn set_peer_id(&self, peer_id: PeerID) -> Result<()> {
        self.doc.set_peer_id(peer_id).map_err(map_err)
    }

    pub fn peer_id(&self) -> PeerID {
        self.doc.peer_id()
    }

    pub fn oplog_vv(&self) -> VersionVector {
        self.doc.oplog_vv()
    }

    pub(crate) fn acknowledged_frontiers(&self, vv: &VersionVector) -> Frontiers {
        self.doc.vv_to_frontiers(vv)
    }

    pub fn oplog_frontiers(&self) -> Frontiers {
        self.doc.oplog_frontiers()
    }

    /// Exports the full uncompacted CRDT document (for local SQLite persistence).
    pub fn export_full_snapshot(&self) -> Result<Vec<u8>> {
        self.doc.commit();
        self.doc.export(ExportMode::Snapshot).map_err(map_err)
    }

    pub fn compute_missing_delta_for_vv(&self, remote: &VersionVector) -> Result<Option<Vec<u8>>> {
        let ours = self.oplog_vv();
        if ours
            .iter()
            .all(|(peer, n)| remote.get(peer).unwrap_or(&0) >= n)
        {
            return Ok(None);
        }
        if self
            .doc
            .shallow_since_vv()
            .to_vv()
            .iter()
            .any(|(peer, n)| remote.get(peer).unwrap_or(&0) < n)
        {
            return Err(Error::coded(
                "sync_needs_snapshot",
                "Peer predates retained history.",
            ));
        }
        self.export_delta_since(remote).map(Some)
    }

    /// Exports incremental delta bytes since `from_vv`.
    pub fn export_delta_since(&self, from_vv: &VersionVector) -> Result<Vec<u8>> {
        self.doc.commit();
        self.doc
            .export(ExportMode::updates(from_vv))
            .map_err(map_err)
    }

    /// Whether the version at `frontiers` includes everything at `earlier`.
    pub fn covers(&self, frontiers: &Frontiers, earlier: &Frontiers) -> bool {
        self.doc
            .frontiers_to_vv(frontiers)
            .is_some_and(|vv| earlier.iter().all(|id| vv.includes_id(id)))
    }

    /// The causal parents of whatever this device writes next.
    pub fn parents(&self) -> Vec<[u8; 32]> {
        self.doc.commit();
        self.doc
            .oplog_frontiers()
            .iter()
            .map(encode_parent)
            .collect()
    }

    /// Whether any of `parents` has not reached this document.
    pub fn is_missing_any(&self, parents: &[[u8; 32]]) -> Result<bool> {
        let vv = self.doc.oplog_vv();
        for parent in parents {
            if !vv.includes_id(decode_parent(parent)?) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The operations this document's own peer wrote after `from_vv`, cut into slices of at
    /// most `max_bytes` that a peer applies in order.
    pub fn export_delta_chunks(
        &self,
        from_vv: &VersionVector,
        parents: Vec<[u8; 32]>,
        max_bytes: usize,
    ) -> Result<Vec<DeltaChunk>> {
        self.doc.commit();
        let peer = self.doc.peer_id();
        let start = from_vv.get(&peer).copied().unwrap_or(0);
        let end = self.doc.oplog_vv().get(&peer).copied().unwrap_or(0);
        let mut out = Vec::new();
        let mut ranges = if start < end {
            vec![(start, end)]
        } else {
            Vec::new()
        };
        while let Some((from, to)) = ranges.pop() {
            let span = vec![IdSpan::new(peer, from, to)];
            let bytes = self
                .doc
                .export(ExportMode::updates_in_range(span))
                .map_err(map_err)?;
            if bytes.len() <= max_bytes {
                let parents = if from == start {
                    parents.clone()
                } else {
                    vec![encode_parent(ID::new(peer, from - 1))]
                };
                out.push(DeltaChunk { parents, bytes });
            } else if to - from > 1 {
                let middle = from + (to - from) / 2;
                ranges.push((middle, to));
                ranges.push((from, middle));
            } else {
                return Err(Error::coded(
                    "sync_payload_too_large",
                    "A single change is too large to sync.",
                ));
            }
        }
        Ok(out)
    }

    /// Compacts active-peer local history strictly at `f_ack`, ONLY when every active peer in
    /// `active_peer_frontiers` has acknowledged `f_ack` (preventing orphaned offline deltas).
    /// Returns `Ok(None)` if compaction is not yet safe across all active peers.
    pub fn compact_at_acknowledged_frontier(
        &self,
        f_ack: &Frontiers,
        active_peer_vvs: &[VersionVector],
    ) -> Result<Option<Vec<u8>>> {
        if active_peer_vvs.is_empty() || f_ack.is_empty() {
            return Ok(None);
        }
        let target_vv = self.doc.frontiers_to_vv(f_ack).ok_or_else(|| {
            Error::Message("Requested F_ack frontier is not in local oplog.".to_owned())
        })?;
        // Every active peer must have acknowledged every op in target_vv.
        let all_acked = active_peer_vvs.iter().all(|peer_vv| {
            target_vv
                .iter()
                .all(|(peer, &counter)| peer_vv.get(peer).copied().unwrap_or(0) >= counter)
        });
        if !all_acked {
            return Ok(None);
        }
        self.doc.commit();
        let compacted = self
            .doc
            .export(ExportMode::shallow_snapshot(f_ack))
            .map_err(map_err)?;
        Ok(Some(compacted))
    }

    /// Imports a run of changes, each following only what comes before it.
    pub(crate) fn import_changes(&self, changes: &[Vec<u8>]) -> Result<()> {
        for change in changes {
            let status = self.doc.import(change).map_err(import_error)?;
            if status.pending.is_some() {
                return Err(Error::Message(
                    "A stored Sync change is missing what it follows.".to_owned(),
                ));
            }
        }
        Ok(())
    }

    pub fn import_bytes(&self, bytes: &[u8]) -> Result<()> {
        if !bytes.is_empty() {
            self.doc.import(bytes).map_err(import_error)?;
        }
        Ok(())
    }

    /// Imports remote CRDT bytes and reports what they changed. `touched_workers` is `Some`
    /// only when every change is inside Workers that already existed: their scalar fields,
    /// notes or attribute values. `worksite_meta_only` is `true` only when every change is in
    /// the Worksite's metadata and `locale` did not change. Anything else needs full
    /// canonicalization.
    pub fn import_delta(&self, bytes: &[u8]) -> Result<ImportedDelta> {
        if bytes.is_empty() {
            return Ok(ImportedDelta {
                pending: false,
                touched_workers: Some(Vec::new()),
                worksite_meta_only: false,
            });
        }
        let before = self.doc.oplog_frontiers();
        let locale_before = get_str(&self.doc.get_map(ROOT_META), "locale");
        let status = self.doc.import(bytes).map_err(import_error)?;
        if status.pending.is_some() {
            return Ok(ImportedDelta {
                pending: true,
                touched_workers: None,
                worksite_meta_only: false,
            });
        }
        let after = self.doc.oplog_frontiers();
        let locale_after = get_str(&self.doc.get_map(ROOT_META), "locale");
        let (touched_workers, worksite_meta_only) =
            self.classify_delta(&before, &after, locale_before == locale_after)?;
        Ok(ImportedDelta {
            pending: false,
            touched_workers,
            worksite_meta_only,
        })
    }

    fn classify_delta(
        &self,
        before: &Frontiers,
        after: &Frontiers,
        locale_unchanged: bool,
    ) -> Result<(Option<Vec<String>>, bool)> {
        let batch = self.doc.diff(before, after).map_err(map_err)?;
        let mut touched: BTreeSet<String> = BTreeSet::new();
        let mut saw_meta = false;
        let mut saw_other = false;
        for (cid, _) in batch.iter() {
            if matches!(cid, loro::ContainerID::Root { name, .. } if name.as_str() == ROOT_META) {
                saw_meta = true;
                continue;
            }
            // A change to the Workers root itself adds or removes a Worker.
            if !cid.is_mergeable() {
                saw_other = true;
                break;
            }
            let Some(path) = self.doc.get_path_to_container(cid) else {
                saw_other = true;
                break;
            };
            let Some((loro::ContainerID::Root { name, .. }, _)) = path.first() else {
                saw_other = true;
                break;
            };
            if name.as_str() != ROOT_WORKERS {
                saw_other = true;
                break;
            }
            let Some((_, loro::Index::Key(worker_id))) = path.get(1) else {
                saw_other = true;
                break;
            };
            match path.get(2) {
                None => {}
                Some((_, loro::Index::Key(part)))
                    if matches!(part.as_str(), "attributes" | "notes") => {}
                Some(_) => {
                    saw_other = true;
                    break;
                }
            }
            touched.insert(worker_id.to_string());
        }
        if saw_other {
            return Ok((None, false));
        }
        if saw_meta {
            if touched.is_empty() && locale_unchanged {
                return Ok((None, true));
            }
            return Ok((None, false));
        }
        if touched.is_empty() {
            return Ok((Some(Vec::new()), false));
        }
        for worker_id in &touched {
            let Some(raw) = self.extract_raw_worker(worker_id) else {
                return Ok((None, false));
            };
            if raw.deleted || raw.merged_into.is_some() {
                return Ok((None, false));
            }
        }
        Ok((Some(touched.into_iter().collect()), false))
    }

    /// Extracts the raw Worksite `(name, committee_goal)` without scanning the rest of the doc.
    pub(crate) fn extract_worksite_meta(&self) -> (String, i64) {
        let meta = self.doc.get_map(ROOT_META);
        let name = get_str(&meta, "name")
            .unwrap_or_else(|| crate::schema::DEFAULT_WORKSITE_NAME.to_owned());
        let committee_goal = get_i64(&meta, "committee_goal").unwrap_or(5);
        (name, committee_goal)
    }

    /// Validates surviving Attribute kinds without scanning Workers, so a malformed delta is
    /// rejected inside its own savepoint even when full projection is deferred to batch end.
    pub(crate) fn validate_attribute_kinds(&self) -> Result<()> {
        let attrs_map = self.doc.get_map(ROOT_ATTRIBUTES);
        for key in attrs_map.keys() {
            let id = key.to_string();
            if crate::sync::canonicalize::is_reserved_id(&id) {
                continue;
            }
            if let Some(loro::ValueOrContainer::Container(c)) = attrs_map.get(&id) {
                if let Ok(entry) = c.into_map() {
                    if get_bool(&entry, "deleted").unwrap_or(false) {
                        continue;
                    }
                    let kind = get_str(&entry, "kind").unwrap_or_else(|| "category".to_owned());
                    if crate::attribute_migration::WorkerAttributeKind::parse(&kind).is_none() {
                        return Err(Error::coded(
                            "sync_malformed_envelope",
                            "Unknown Worker Attribute kind.",
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// The raw `folded answer -> target` pointers.
    pub fn answer_merges(&self) -> BTreeMap<String, String> {
        self.merge_targets(ROOT_ANSWER_MERGES)
    }

    pub(crate) fn agitation_merges(&self) -> BTreeMap<String, String> {
        self.merge_targets("agitation_merges")
    }

    pub(crate) fn language_merges(&self) -> BTreeMap<String, String> {
        self.merge_targets("language_merges")
    }

    /// Extracts `ids` plus every non-deleted Worker with a `merged_into` pointer and its target,
    /// so merge chains and cycles resolve without reading unrelated Workers' fields.
    pub(crate) fn extract_raw_workers_for_projection(
        &self,
        ids: &BTreeSet<String>,
    ) -> Vec<RawWorker> {
        let mut needed = ids.clone();
        let workers_root = self.doc.get_map(ROOT_WORKERS);
        for key in workers_root.keys() {
            let id = key.to_string();
            if let Some(loro::ValueOrContainer::Container(c)) = workers_root.get(&id) {
                if let Ok(w) = c.into_map() {
                    if !get_bool(&w, "deleted").unwrap_or(false) {
                        if let Some(target) = get_str(&w, "merged_into").filter(|s| !s.is_empty()) {
                            needed.insert(id);
                            needed.insert(target);
                        }
                    }
                }
            }
        }
        needed
            .iter()
            .filter_map(|id| self.extract_raw_worker(id))
            .collect()
    }

    pub(crate) fn extract_relationships(&self) -> BTreeSet<(String, String)> {
        let mut relationships = BTreeSet::new();
        let rel_root = self.doc.get_map(ROOT_RELATIONSHIPS);
        for key in rel_root.keys() {
            let k = key.to_string();
            if get_bool(&rel_root, &k).unwrap_or(false) {
                if let Some((a, b)) = split_edge_key(&k) {
                    relationships.insert(if a <= b { (a, b) } else { (b, a) });
                }
            }
        }
        relationships
    }
    /// Stores a copy of a Worker about to be merged away, as this device knows it. Each device
    /// writes its own key, so that two concurrent merges keep both copies, and takes out the
    /// copies it has seen.
    pub(crate) fn record_merge_copy(&self, worker_id: &str) -> Result<()> {
        let Some(held) = self.extract_raw_worker(worker_id) else {
            return Ok(());
        };
        let workers = self.doc.get_map(ROOT_WORKERS);
        let w = get_or_create_submap(&workers, worker_id)?;
        for key in w.keys().filter(|key| key.starts_with(MERGE_COPY)) {
            w.delete(&key).map_err(map_err)?;
        }
        let key = format!("{MERGE_COPY}{}", self.peer_id());
        w.insert(&key, serde_json::to_string(&held)?)
            .map_err(map_err)?;
        Ok(())
    }

    /// Takes out this device's own copy only: another device may be writing its key again, and
    /// the removal could win over that.
    pub(crate) fn drop_merge_copy(&self, worker_id: &str) -> Result<()> {
        let w = get_or_create_submap(&self.doc.get_map(ROOT_WORKERS), worker_id)?;
        w.delete(&format!("{MERGE_COPY}{}", self.peer_id()))
            .map_err(map_err)
    }

    pub(crate) fn record_fold(&self, root: &str, id: &str, target: &str) -> Result<()> {
        self.doc.get_map(root).insert(id, target).map_err(map_err)?;
        Ok(())
    }
    fn merge_targets(&self, root: &str) -> BTreeMap<String, String> {
        let merges = self.doc.get_map(root);
        merges
            .keys()
            .filter_map(|key| {
                let id = key.to_string();
                let target = get_str(&merges, &id).filter(|s| !s.is_empty())?;
                Some((id, target))
            })
            .collect()
    }

    /// Extracts a single raw worker from `ROOT_WORKERS` without scanning the rest of the doc.
    pub fn extract_raw_worker(&self, worker_id: &str) -> Option<RawWorker> {
        let workers_root = self.doc.get_map(ROOT_WORKERS);
        let loro::ValueOrContainer::Container(c) = workers_root.get(worker_id)? else {
            return None;
        };
        let w = c.into_map().ok()?;
        let mut w_attrs = BTreeMap::new();
        if let Some(loro::ValueOrContainer::Container(ac)) = w.get("attributes") {
            if let Ok(am) = ac.into_map() {
                for ak in am.keys() {
                    let ak_s = ak.to_string();
                    if let Some(v) = get_str(&am, &ak_s) {
                        w_attrs.insert(ak_s, v);
                    }
                }
            }
        }
        let mut w_ags = BTreeSet::new();
        if let Some(loro::ValueOrContainer::Container(ac)) = w.get("agitations") {
            if let Ok(am) = ac.into_map() {
                for ak in am.keys() {
                    let ak_s = ak.to_string();
                    if get_bool(&am, &ak_s).unwrap_or(false) {
                        w_ags.insert(ak_s);
                    }
                }
            }
        }
        let mut w_langs = BTreeSet::new();
        if let Some(loro::ValueOrContainer::Container(lc)) = w.get("languages") {
            if let Ok(lm) = lc.into_map() {
                for lk in lm.keys() {
                    let lk_s = lk.to_string();
                    if get_bool(&lm, &lk_s).unwrap_or(false) {
                        w_langs.insert(lk_s);
                    }
                }
            }
        }
        let mut w_notes = Vec::new();
        if let Some(loro::ValueOrContainer::Container(nc)) = w.get("notes") {
            if let Ok(nm) = nc.into_map() {
                for nk in nm.keys() {
                    let nk_s = nk.to_string();
                    if let Some(loro::ValueOrContainer::Container(ec)) = nm.get(&nk_s) {
                        if let Ok(em) = ec.into_map() {
                            w_notes.push(RawWorkerNote {
                                id: nk_s,
                                text: get_str(&em, "text").unwrap_or_default(),
                                timestamp: get_str(&em, "timestamp").unwrap_or_default(),
                                edited_at: get_str(&em, "edited_at").filter(|s| !s.is_empty()),
                                deleted: get_bool(&em, "deleted").unwrap_or(false),
                            });
                        }
                    }
                }
            }
        }
        Some(RawWorker {
            id: worker_id.to_owned(),
            name: get_str(&w, "name").unwrap_or_default(),
            email: get_str(&w, "email").unwrap_or_default(),
            phone: get_str(&w, "phone").unwrap_or_default(),
            assessment: get_str(&w, "assessment").unwrap_or_else(|| "Unassessed".to_owned()),
            deleted: get_bool(&w, "deleted").unwrap_or(false),
            merged_into: get_str(&w, "merged_into").filter(|s| !s.is_empty()),
            merged_as: merge_copies(&w),
            attributes: w_attrs,
            agitations: w_ags,
            languages: w_langs,
            notes: w_notes,
        })
    }

    /// Seeds a fresh CRDT document from the current SQLite state of one Worksite.
    pub fn seed_from_sqlite(conn: &Connection, worksite_id: &str) -> Result<Self> {
        Self::seed_into(Self::new()?, conn, worksite_id)
    }

    /// [`Self::seed_from_sqlite`] written under `peer_id`.
    pub fn seed_from_sqlite_as(
        conn: &Connection,
        worksite_id: &str,
        peer_id: PeerID,
    ) -> Result<Self> {
        Self::seed_into(Self::new_with_peer_id(peer_id)?, conn, worksite_id)
    }

    fn seed_into(crdt: Self, conn: &Connection, worksite_id: &str) -> Result<Self> {
        let (name, committee_goal): (String, i64) = conn.query_row(
            "SELECT name, committee_goal FROM worksites WHERE id = ?1",
            params![worksite_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        crdt.set_worksite_meta(&name, committee_goal)?;

        let worksite = crate::schema::Worksite::new(worksite_id.to_owned(), name, committee_goal);
        let attrs = crate::attribute_persistence::get_stored_worker_attributes(
            conn,
            &Some(worksite.clone()),
        )?;
        for attr in &attrs {
            crdt.upsert_attribute(&attr.id, &attr.name, &attr.kind, attr.position)?;
            crdt.insert_attribute_answers(&attr.id, &attr.options)?;
        }

        let agitations =
            crate::agitation_persistence::get_agitations(conn, &Some(worksite.clone()))?;
        for ag in agitations {
            crdt.upsert_agitation(&ag.id, &ag.text)?;
        }

        let languages = crate::language_persistence::get_languages(conn, &Some(worksite.clone()))?;
        for lang in languages {
            crdt.upsert_language(&lang.id, &lang.name)?;
        }

        let workers = crate::service::get_workers(conn, Some(&worksite))?;
        for worker in &workers {
            let update = WorkerUpdate {
                name: worker.name.clone(),
                email: worker.email.clone(),
                phone: worker.phone.clone(),
                assessment: worker.assessment.clone(),
                attributes: worker.attributes.clone(),
                agitations: worker.agitations.clone(),
                languages: worker.languages.clone(),
                relationships: worker.relationships.clone(),
                notes: worker.notes.clone(),
            };
            crdt.upsert_worker(&worker.id, &update)?;
            for rel in &worker.relationships {
                crdt.set_relationship(&worker.id, rel, true)?;
            }
        }

        let views = crate::saved_view_persistence::list_views(conn, worksite_id)?;
        for view in views {
            crdt.upsert_saved_view(&view)?;
        }

        crdt.doc.commit();
        Ok(crdt)
    }

    pub fn set_locale(&self, locale: &str) -> Result<()> {
        self.doc
            .get_map(ROOT_META)
            .insert("locale", if locale == "es-419" { "es-419" } else { "en" })
            .map_err(map_err)?;
        Ok(())
    }

    pub fn set_worksite_meta(&self, name: &str, committee_goal: i64) -> Result<()> {
        let meta = self.doc.get_map(ROOT_META);
        meta.insert("name", name).map_err(map_err)?;
        meta.insert("committee_goal", committee_goal)
            .map_err(map_err)?;
        Ok(())
    }

    pub fn upsert_attribute(&self, id: &str, name: &str, kind: &str, position: i64) -> Result<()> {
        let attrs = self.doc.get_map(ROOT_ATTRIBUTES);
        let entry = get_or_create_submap(&attrs, id)?;
        entry.insert("name", name).map_err(map_err)?;
        entry.insert("kind", kind).map_err(map_err)?;
        entry.insert("position", position).map_err(map_err)?;
        entry.insert("deleted", false).map_err(map_err)?;
        Ok(())
    }

    pub fn delete_attribute(&self, id: &str) -> Result<()> {
        let attrs = self.doc.get_map(ROOT_ATTRIBUTES);
        let entry = get_or_create_submap(&attrs, id)?;
        entry.insert("deleted", true).map_err(map_err)?;
        Ok(())
    }

    fn answer_tree_index(&self) -> HashMap<String, TreeID> {
        let tree = self.doc.get_tree(ROOT_ANSWER_TREE);
        let mut index = HashMap::new();
        for node_id in tree.nodes() {
            if tree.is_node_deleted(&node_id).unwrap_or(true) {
                continue;
            }
            if let Ok(meta) = tree.get_meta(node_id) {
                if let Some(answer_id) = get_str(&meta, "answer_id") {
                    index.entry(answer_id).or_insert(node_id);
                }
            }
        }
        index
    }

    fn write_answer_meta(
        tree: &LoroTree,
        node_id: TreeID,
        attribute_id: &str,
        answer: &StoredAnswer,
    ) -> Result<()> {
        let meta = tree.get_meta(node_id).map_err(map_err)?;
        meta.insert("answer_id", answer.id.as_str())
            .map_err(map_err)?;
        meta.insert("attribute_id", attribute_id).map_err(map_err)?;
        meta.insert("value", answer.value.as_str())
            .map_err(map_err)?;
        meta.insert("mode", answer.mode.as_deref().unwrap_or(""))
            .map_err(map_err)?;
        meta.insert("abbreviation", answer.abbreviation.as_deref().unwrap_or(""))
            .map_err(map_err)?;
        meta.insert(
            "abbreviation_origin",
            answer.abbreviation_origin.as_deref().unwrap_or(""),
        )
        .map_err(map_err)?;
        meta.insert("merged_into", answer.merged_into.as_deref().unwrap_or(""))
            .map_err(map_err)?;
        meta.insert("deleted", false).map_err(map_err)?;
        Ok(())
    }

    pub fn insert_attribute_answers(
        &self,
        attribute_id: &str,
        answers: &[StoredAnswer],
    ) -> Result<()> {
        self.place_answers(attribute_id, &[], answers)
    }

    /// Brings the tree to `answers`: their fields (only those that differ from `previous`),
    /// parents and sibling order.
    fn place_answers(
        &self,
        attribute_id: &str,
        previous: &[StoredAnswer],
        answers: &[StoredAnswer],
    ) -> Result<()> {
        let tree = self.doc.get_tree(ROOT_ANSWER_TREE);
        let mut index = self.answer_tree_index();

        // Every answer gets a node, at the root until it is placed.
        for answer in answers {
            if let Some(&existing) = index.get(&answer.id) {
                match previous.iter().find(|old| old.id == answer.id) {
                    Some(old) if old == answer => {}
                    _ => Self::write_answer_meta(&tree, existing, attribute_id, answer)?,
                }
            } else {
                let node_id = tree.create(TreeParentId::Root).map_err(map_err)?;
                Self::write_answer_meta(&tree, node_id, attribute_id, answer)?;
                index.insert(answer.id.clone(), node_id);
            }
        }

        let target = |answer: &StoredAnswer| {
            answer
                .parent_id
                .as_ref()
                .and_then(|id| index.get(id).copied())
                .map_or(TreeParentId::Root, TreeParentId::Node)
        };
        let parents: HashMap<&str, &str> = answers
            .iter()
            .filter_map(|a| Some((a.id.as_str(), a.parent_id.as_deref()?)))
            .collect();
        let depth = |id: &str| {
            std::iter::successors(parents.get(id), |parent| parents.get(*parent))
                .take(answers.len())
                .count()
        };

        // Detach everything that changes parent, then attach from the top down, so a parent
        // and child can trade places without a cycle in between.
        let moving: Vec<&StoredAnswer> = answers
            .iter()
            .filter(|a| tree.parent(index[&a.id]) != Some(target(a)))
            .collect();
        for answer in &moving {
            if tree.parent(index[&answer.id]) != Some(TreeParentId::Root) {
                tree.mov(index[&answer.id], TreeParentId::Root)
                    .map_err(map_err)?;
            }
        }
        let mut ordered = moving;
        ordered.sort_by_key(|a| depth(&a.id));
        for answer in ordered {
            let parent = target(answer);
            if parent != TreeParentId::Root {
                tree.mov(index[&answer.id], parent).map_err(map_err)?;
            }
        }

        // Put siblings in list order, moving only those that are behind their predecessor.
        let mut last_under: HashMap<TreeParentId, TreeID> = HashMap::new();
        for answer in answers {
            let node = index[&answer.id];
            let parent = target(answer);
            if let Some(&before) = last_under.get(&parent) {
                let siblings = tree.children(parent).unwrap_or_default();
                let position = |id: TreeID| siblings.iter().position(|s| *s == id);
                if position(node) < position(before) {
                    tree.mov_after(node, before).map_err(map_err)?;
                }
            }
            last_under.insert(parent, node);
        }
        Ok(())
    }

    pub fn delete_answer(&self, answer_id: &str, merged_into: Option<&str>) -> Result<()> {
        if let Some(target) = merged_into {
            let merges = self.doc.get_map(ROOT_ANSWER_MERGES);
            merges.insert(answer_id, target).map_err(map_err)?;
        }
        let tree = self.doc.get_tree(ROOT_ANSWER_TREE);
        let index = self.answer_tree_index();
        if let Some(&node_id) = index.get(answer_id) {
            let meta = tree.get_meta(node_id).map_err(map_err)?;
            if let Some(target) = merged_into {
                meta.insert("merged_into", target).map_err(map_err)?;
            }
            meta.insert("deleted", true).map_err(map_err)?;
            let _ = tree.delete(node_id);
        }
        Ok(())
    }

    /// Emits the changes a `saveAttributes` made: only fields that differ.
    pub fn apply_attributes_configuration(
        &self,
        previous: &[PositionedWorkerAttributeDefinition],
        next: &[PositionedWorkerAttributeDefinition],
    ) -> Result<()> {
        let next_attr_ids: BTreeSet<&str> = next.iter().map(|a| a.id.as_str()).collect();
        let next_answer_ids: BTreeSet<&str> = next
            .iter()
            .flat_map(|a| a.options.iter().map(|o| o.id.as_str()))
            .collect();
        let attrs = self.doc.get_map(ROOT_ATTRIBUTES);
        for attr in next {
            match previous.iter().find(|old| old.id == attr.id) {
                None => self.upsert_attribute(&attr.id, &attr.name, &attr.kind, attr.position)?,
                Some(old) => {
                    let entry = get_or_create_submap(&attrs, &attr.id)?;
                    if old.name != attr.name {
                        entry.insert("name", attr.name.as_str()).map_err(map_err)?;
                    }
                    if old.kind != attr.kind {
                        entry.insert("kind", attr.kind.as_str()).map_err(map_err)?;
                    }
                    if old.position != attr.position {
                        entry.insert("position", attr.position).map_err(map_err)?;
                    }
                }
            }
            // Only this Attribute's own answers: one that moved in from another has to be
            // written again, even if nothing about it but its Attribute changed.
            let held = previous
                .iter()
                .find(|old| old.id == attr.id)
                .map_or(&[][..], |old| &old.options);
            if held != attr.options {
                self.place_answers(&attr.id, held, &attr.options)?;
            }
        }
        for old_attr in previous {
            for old_opt in &old_attr.options {
                if !next_answer_ids.contains(old_opt.id.as_str()) {
                    self.delete_answer(&old_opt.id, None)?;
                }
            }
            if !next_attr_ids.contains(old_attr.id.as_str()) {
                self.delete_attribute(&old_attr.id)?;
            }
        }
        Ok(())
    }

    pub fn upsert_agitation(&self, id: &str, text: &str) -> Result<()> {
        let agitations = self.doc.get_map(ROOT_AGITATIONS);
        let entry = get_or_create_submap(&agitations, id)?;
        entry.insert("text", text).map_err(map_err)?;
        entry.insert("deleted", false).map_err(map_err)?;
        Ok(())
    }

    pub fn delete_agitation(&self, id: &str) -> Result<()> {
        let agitations = self.doc.get_map(ROOT_AGITATIONS);
        let entry = get_or_create_submap(&agitations, id)?;
        entry.insert("deleted", true).map_err(map_err)?;
        Ok(())
    }

    pub fn upsert_language(&self, id: &str, name: &str) -> Result<()> {
        let languages = self.doc.get_map(ROOT_LANGUAGES);
        let entry = get_or_create_submap(&languages, id)?;
        entry.insert("name", name).map_err(map_err)?;
        entry.insert("deleted", false).map_err(map_err)?;
        Ok(())
    }

    pub fn delete_language(&self, id: &str) -> Result<()> {
        let languages = self.doc.get_map(ROOT_LANGUAGES);
        let entry = get_or_create_submap(&languages, id)?;
        entry.insert("deleted", true).map_err(map_err)?;
        Ok(())
    }

    pub fn upsert_worker(&self, worker_id: &str, update: &WorkerUpdate) -> Result<()> {
        let workers = self.doc.get_map(ROOT_WORKERS);
        let w = get_or_create_submap(&workers, worker_id)?;
        w.insert("name", update.name.as_str()).map_err(map_err)?;
        w.insert("email", update.email.as_str()).map_err(map_err)?;
        w.insert("phone", update.phone.as_str()).map_err(map_err)?;
        w.insert("assessment", update.assessment.as_str())
            .map_err(map_err)?;
        w.insert("deleted", false).map_err(map_err)?;
        w.insert("merged_into", "").map_err(map_err)?;

        let attr_map = get_or_create_submap(&w, "attributes")?;
        if let Some(obj) = update.attributes.as_object() {
            for (attr_id, val) in obj {
                attr_map
                    .insert(attr_id, serde_json::to_string(val)?)
                    .map_err(map_err)?;
            }
        }

        let ag_map = get_or_create_submap(&w, "agitations")?;
        let new_ags: BTreeSet<&str> = update.agitations.iter().map(String::as_str).collect();
        let old_ags: Vec<String> = ag_map.keys().map(|k| k.to_string()).collect();
        for old in old_ags {
            if !new_ags.contains(old.as_str()) {
                ag_map.insert(&old, false).map_err(map_err)?;
            }
        }
        for ag in &update.agitations {
            ag_map.insert(ag, true).map_err(map_err)?;
        }

        let lang_map = get_or_create_submap(&w, "languages")?;
        let new_langs: BTreeSet<&str> = update.languages.iter().map(String::as_str).collect();
        let old_langs: Vec<String> = lang_map.keys().map(|k| k.to_string()).collect();
        for old in old_langs {
            if !new_langs.contains(old.as_str()) {
                lang_map.insert(&old, false).map_err(map_err)?;
            }
        }
        for lang in &update.languages {
            lang_map.insert(lang, true).map_err(map_err)?;
        }

        let notes_map = get_or_create_submap(&w, "notes")?;
        let mut present_note_ids: BTreeSet<String> = BTreeSet::new();
        if let Some(arr) = update.notes.as_array() {
            for note in arr {
                let Some(obj) = note.as_object() else {
                    continue;
                };
                let Some(id) = obj.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let text = obj.get("text").and_then(Value::as_str).unwrap_or_default();
                let timestamp = obj
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let edited_at = obj
                    .get("editedAt")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                present_note_ids.insert(id.to_owned());
                let entry = get_or_create_submap(&notes_map, id)?;
                entry.insert("text", text).map_err(map_err)?;
                entry.insert("timestamp", timestamp).map_err(map_err)?;
                entry.insert("edited_at", edited_at).map_err(map_err)?;
                entry.insert("deleted", false).map_err(map_err)?;
            }
        }
        let existing_note_ids: Vec<String> = notes_map.keys().map(|k| k.to_string()).collect();
        for old_id in existing_note_ids {
            if !present_note_ids.contains(&old_id) {
                let entry = get_or_create_submap(&notes_map, &old_id)?;
                entry.insert("deleted", true).map_err(map_err)?;
            }
        }

        Ok(())
    }

    fn apply_note_changes(&self, worker: &LoroMap, before: &Value, after: &Value) -> Result<()> {
        let by_id = |notes: &Value| -> BTreeMap<String, [String; 3]> {
            notes
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|note| {
                    let text = |key: &str| {
                        note.get(key)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned()
                    };
                    let id = note.get("id")?.as_str()?.to_owned();
                    Some((id, [text("text"), text("timestamp"), text("editedAt")]))
                })
                .collect()
        };
        let (old, new) = (by_id(before), by_id(after));
        if old == new {
            return Ok(());
        }
        let notes = get_or_create_submap(worker, "notes")?;
        const KEYS: [&str; 3] = ["text", "timestamp", "edited_at"];
        for (id, fields) in &new {
            let entry = get_or_create_submap(&notes, id)?;
            let prior = old.get(id);
            for (i, key) in KEYS.iter().enumerate() {
                if prior.map(|p| &p[i]) != Some(&fields[i]) {
                    entry.insert(key, fields[i].as_str()).map_err(map_err)?;
                }
            }
            // A note that was not there before is new, or explicitly restored.
            if prior.is_none() {
                entry.insert("deleted", false).map_err(map_err)?;
            }
        }
        for id in old.keys().filter(|id| !new.contains_key(*id)) {
            get_or_create_submap(&notes, id)?
                .insert("deleted", true)
                .map_err(map_err)?;
        }
        Ok(())
    }

    /// Writes one field of a saved view's record: its name, snapshot or time of change.
    pub(crate) fn set_saved_view_field(&self, view_id: &str, key: &str, value: &str) -> Result<()> {
        let entry = get_or_create_submap(&self.doc.get_map(ROOT_SAVED_VIEWS), view_id)?;
        entry.insert(key, value).map_err(map_err)?;
        Ok(())
    }

    /// Writes one text field of a Worker record: its name, email, phone or assessment.
    pub(crate) fn set_worker_field(&self, worker_id: &str, key: &str, value: &str) -> Result<()> {
        let w = get_or_create_submap(&self.doc.get_map(ROOT_WORKERS), worker_id)?;
        w.insert(key, value).map_err(map_err)?;
        Ok(())
    }

    /// Links or unlinks one Agitation or Language (`part`) of one Worker.
    pub(crate) fn set_worker_member(
        &self,
        worker_id: &str,
        part: &str,
        id: &str,
        held: bool,
    ) -> Result<()> {
        let w = get_or_create_submap(&self.doc.get_map(ROOT_WORKERS), worker_id)?;
        get_or_create_submap(&w, part)?
            .insert(id, held)
            .map_err(map_err)?;
        Ok(())
    }

    /// Emits what differs between two Note lists of one Worker.
    pub(crate) fn set_worker_notes(
        &self,
        worker_id: &str,
        before: &Value,
        after: &Value,
    ) -> Result<()> {
        let w = get_or_create_submap(&self.doc.get_map(ROOT_WORKERS), worker_id)?;
        self.apply_note_changes(&w, before, after)
    }

    pub fn set_worksite_name(&self, name: &str) -> Result<()> {
        self.doc
            .get_map(ROOT_META)
            .insert("name", name)
            .map_err(map_err)?;
        Ok(())
    }

    pub fn set_committee_goal(&self, committee_goal: i64) -> Result<()> {
        self.doc
            .get_map(ROOT_META)
            .insert("committee_goal", committee_goal)
            .map_err(map_err)?;
        Ok(())
    }

    pub fn set_worker_attribute_value(
        &self,
        worker_id: &str,
        attribute_id: &str,
        value: &Value,
    ) -> Result<()> {
        let workers = self.doc.get_map(ROOT_WORKERS);
        let w = get_or_create_submap(&workers, worker_id)?;
        let attr_map = get_or_create_submap(&w, "attributes")?;
        attr_map
            .insert(attribute_id, serde_json::to_string(value)?)
            .map_err(map_err)?;
        Ok(())
    }

    /// Takes back [`Self::delete_worker`]. Everything the document holds for the Worker is
    /// still there.
    pub(crate) fn restore_worker(&self, worker_id: &str) -> Result<()> {
        let w = get_or_create_submap(&self.doc.get_map(ROOT_WORKERS), worker_id)?;
        w.insert("deleted", false).map_err(map_err)?;
        Ok(())
    }

    pub fn delete_worker(&self, worker_id: &str) -> Result<()> {
        let workers = self.doc.get_map(ROOT_WORKERS);
        let w = get_or_create_submap(&workers, worker_id)?;
        w.insert("deleted", true).map_err(map_err)?;
        Ok(())
    }

    pub fn set_relationship(&self, worker_a: &str, worker_b: &str, present: bool) -> Result<()> {
        if worker_a == worker_b {
            return Ok(());
        }
        let rels = self.doc.get_map(ROOT_RELATIONSHIPS);
        rels.insert(&canonical_edge_key(worker_a, worker_b), present)
            .map_err(map_err)?;
        Ok(())
    }

    pub fn upsert_saved_view(&self, view: &StoredView) -> Result<()> {
        let views = self.doc.get_map(ROOT_SAVED_VIEWS);
        let entry = get_or_create_submap(&views, &view.id)?;
        entry.insert("name", view.name.as_str()).map_err(map_err)?;
        let kind_str = match view.kind {
            crate::saved_view_persistence::ViewKind::Workers => "workers",
            crate::saved_view_persistence::ViewKind::Mapping => "mapping",
        };
        entry.insert("kind", kind_str).map_err(map_err)?;
        entry
            .insert("snapshot_json", serde_json::to_string(&view.snapshot)?)
            .map_err(map_err)?;
        entry
            .insert("created_at", view.created_at.as_str())
            .map_err(map_err)?;
        entry
            .insert("updated_at", view.updated_at.as_str())
            .map_err(map_err)?;
        entry.insert("deleted", false).map_err(map_err)?;
        Ok(())
    }

    pub fn delete_saved_view(&self, view_id: &str) -> Result<()> {
        let views = self.doc.get_map(ROOT_SAVED_VIEWS);
        let entry = get_or_create_submap(&views, view_id)?;
        entry.insert("deleted", true).map_err(map_err)?;
        Ok(())
    }

    /// Extracts the complete raw CRDT state for deterministic canonicalization.
    pub fn extract_raw_state(&self) -> Result<RawCrdtState> {
        let meta = self.doc.get_map(ROOT_META);
        let name = get_str(&meta, "name")
            .unwrap_or_else(|| crate::schema::DEFAULT_WORKSITE_NAME.to_owned());
        let committee_goal = get_i64(&meta, "committee_goal").unwrap_or(5);

        let mut attributes = Vec::new();
        let attrs_map = self.doc.get_map(ROOT_ATTRIBUTES);
        for key in attrs_map.keys() {
            let id = key.to_string();
            if let Some(loro::ValueOrContainer::Container(c)) = attrs_map.get(&id) {
                if let Ok(entry) = c.into_map() {
                    attributes.push(RawAttribute {
                        id,
                        name: get_str(&entry, "name").unwrap_or_default(),
                        kind: get_str(&entry, "kind").unwrap_or_else(|| "category".to_owned()),
                        position: get_i64(&entry, "position").unwrap_or(0),
                        deleted: get_bool(&entry, "deleted").unwrap_or(false),
                    });
                }
            }
        }

        // Traverse `LoroTree` in pre-order (preserving sibling order from LoroTree fractional indices).
        let tree = self.doc.get_tree(ROOT_ANSWER_TREE);
        let mut node_to_answer_id: HashMap<TreeID, String> = HashMap::new();
        for node_id in tree.nodes() {
            if tree.is_node_deleted(&node_id).unwrap_or(true) {
                continue;
            }
            if let Ok(m) = tree.get_meta(node_id) {
                if let Some(aid) = get_str(&m, "answer_id") {
                    node_to_answer_id.insert(node_id, aid);
                }
            }
        }

        let mut ordered_nodes = Vec::new();
        let mut stack = tree.children(TreeParentId::Root).unwrap_or_default();
        stack.reverse();
        while let Some(child) = stack.pop() {
            if !tree.is_node_deleted(&child).unwrap_or(true) {
                ordered_nodes.push(child);
                stack.extend(
                    tree.children(TreeParentId::Node(child))
                        .unwrap_or_default()
                        .into_iter()
                        .rev(),
                );
            }
        }
        let mut answers = Vec::new();
        for (rank, node_id) in ordered_nodes.into_iter().enumerate() {
            let Ok(m) = tree.get_meta(node_id) else {
                continue;
            };
            let Some(answer_id) = get_str(&m, "answer_id").filter(|s| !s.trim().is_empty()) else {
                continue;
            };
            let parent_answer_id = match tree.parent(node_id) {
                Some(TreeParentId::Node(pid)) => node_to_answer_id.get(&pid).cloned(),
                _ => None,
            };
            let opt_non_empty = |k: &str| get_str(&m, k).filter(|s| !s.is_empty());
            answers.push(RawAnswer {
                tree_id: format!("{}:{}", node_id.peer, node_id.counter),
                answer_id,
                attribute_id: get_str(&m, "attribute_id").unwrap_or_default(),
                parent_answer_id,
                value: get_str(&m, "value").unwrap_or_default(),
                mode: opt_non_empty("mode"),
                abbreviation: opt_non_empty("abbreviation"),
                abbreviation_origin: opt_non_empty("abbreviation_origin"),
                merged_into: opt_non_empty("merged_into"),
                deleted: get_bool(&m, "deleted").unwrap_or(false),
                order_rank: rank,
            });
        }

        let mut answer_merges = BTreeMap::new();
        let merges_root = self.doc.get_map(ROOT_ANSWER_MERGES);
        for key in merges_root.keys() {
            let id = key.to_string();
            if let Some(target) = get_str(&merges_root, &id).filter(|s| !s.is_empty()) {
                answer_merges.insert(id, target);
            }
        }

        let mut agitations = Vec::new();
        let ag_root = self.doc.get_map(ROOT_AGITATIONS);
        for key in ag_root.keys() {
            let id = key.to_string();
            if let Some(loro::ValueOrContainer::Container(c)) = ag_root.get(&id) {
                if let Ok(entry) = c.into_map() {
                    agitations.push(RawAgitation {
                        id,
                        text: get_str(&entry, "text").unwrap_or_default(),
                        deleted: get_bool(&entry, "deleted").unwrap_or(false),
                    });
                }
            }
        }

        let mut languages = Vec::new();
        let lang_root = self.doc.get_map(ROOT_LANGUAGES);
        for key in lang_root.keys() {
            let id = key.to_string();
            if let Some(loro::ValueOrContainer::Container(c)) = lang_root.get(&id) {
                if let Ok(entry) = c.into_map() {
                    languages.push(RawLanguage {
                        id,
                        name: get_str(&entry, "name").unwrap_or_default(),
                        deleted: get_bool(&entry, "deleted").unwrap_or(false),
                    });
                }
            }
        }

        let mut workers = Vec::new();
        let workers_root = self.doc.get_map(ROOT_WORKERS);
        for key in workers_root.keys() {
            let id = key.to_string();
            if let Some(loro::ValueOrContainer::Container(c)) = workers_root.get(&id) {
                if let Ok(w) = c.into_map() {
                    let mut w_attrs = BTreeMap::new();
                    if let Some(loro::ValueOrContainer::Container(ac)) = w.get("attributes") {
                        if let Ok(am) = ac.into_map() {
                            for ak in am.keys() {
                                let ak_s = ak.to_string();
                                if let Some(v) = get_str(&am, &ak_s) {
                                    w_attrs.insert(ak_s, v);
                                }
                            }
                        }
                    }
                    let mut w_ags = BTreeSet::new();
                    if let Some(loro::ValueOrContainer::Container(ac)) = w.get("agitations") {
                        if let Ok(am) = ac.into_map() {
                            for ak in am.keys() {
                                let ak_s = ak.to_string();
                                if get_bool(&am, &ak_s).unwrap_or(false) {
                                    w_ags.insert(ak_s);
                                }
                            }
                        }
                    }
                    let mut w_langs = BTreeSet::new();
                    if let Some(loro::ValueOrContainer::Container(lc)) = w.get("languages") {
                        if let Ok(lm) = lc.into_map() {
                            for lk in lm.keys() {
                                let lk_s = lk.to_string();
                                if get_bool(&lm, &lk_s).unwrap_or(false) {
                                    w_langs.insert(lk_s);
                                }
                            }
                        }
                    }
                    let mut w_notes = Vec::new();
                    if let Some(loro::ValueOrContainer::Container(nc)) = w.get("notes") {
                        if let Ok(nm) = nc.into_map() {
                            for nk in nm.keys() {
                                let nk_s = nk.to_string();
                                if let Some(loro::ValueOrContainer::Container(ec)) = nm.get(&nk_s) {
                                    if let Ok(em) = ec.into_map() {
                                        w_notes.push(RawWorkerNote {
                                            id: nk_s,
                                            text: get_str(&em, "text").unwrap_or_default(),
                                            timestamp: get_str(&em, "timestamp")
                                                .unwrap_or_default(),
                                            edited_at: get_str(&em, "edited_at")
                                                .filter(|s| !s.is_empty()),
                                            deleted: get_bool(&em, "deleted").unwrap_or(false),
                                        });
                                    }
                                }
                            }
                        }
                    }
                    workers.push(RawWorker {
                        id,
                        name: get_str(&w, "name").unwrap_or_default(),
                        email: get_str(&w, "email").unwrap_or_default(),
                        phone: get_str(&w, "phone").unwrap_or_default(),
                        assessment: get_str(&w, "assessment")
                            .unwrap_or_else(|| "Unassessed".to_owned()),
                        deleted: get_bool(&w, "deleted").unwrap_or(false),
                        merged_into: get_str(&w, "merged_into").filter(|s| !s.is_empty()),
                        merged_as: merge_copies(&w),
                        attributes: w_attrs,
                        agitations: w_ags,
                        languages: w_langs,
                        notes: w_notes,
                    });
                }
            }
        }

        let relationships = self.extract_relationships();

        let mut saved_views = Vec::new();
        let views_root = self.doc.get_map(ROOT_SAVED_VIEWS);
        for key in views_root.keys() {
            let id = key.to_string();
            if let Some(loro::ValueOrContainer::Container(c)) = views_root.get(&id) {
                if let Ok(entry) = c.into_map() {
                    saved_views.push(RawSavedView {
                        id,
                        name: get_str(&entry, "name").unwrap_or_default(),
                        kind: get_str(&entry, "kind").unwrap_or_else(|| "workers".to_owned()),
                        snapshot_json: get_str(&entry, "snapshot_json").unwrap_or_default(),
                        created_at: get_str(&entry, "created_at").unwrap_or_default(),
                        updated_at: get_str(&entry, "updated_at").unwrap_or_default(),
                        deleted: get_bool(&entry, "deleted").unwrap_or(false),
                    });
                }
            }
        }

        Ok(RawCrdtState {
            locale: get_str(&meta, "locale").unwrap_or_default(),
            name,
            committee_goal,
            attributes,
            answers,
            language_merges: self.merge_targets("language_merges"),
            agitation_merges: self.merge_targets("agitation_merges"),
            answer_merges,
            agitations,
            languages,
            workers,
            relationships,
            saved_views,
        })
    }
}

#[cfg(test)]
mod hardening {
    use super::*;
    use crate::sync::canonicalize::canonicalize;

    #[test]
    fn deep_tree_is_iterative_and_bounded_and_uses_spanish_forms() {
        let doc = WorksiteCrdt::new().unwrap();
        doc.set_locale("es-419").unwrap();
        doc.upsert_attribute("a", "Área", "category", 0).unwrap();
        let tree = doc.doc.get_tree(ROOT_ANSWER_TREE);
        let mut parent = TreeParentId::Root;
        for i in 0..1024 {
            let id = tree.create(parent).unwrap();
            let m = tree.get_meta(id).unwrap();
            m.insert("answer_id", i.to_string()).unwrap();
            m.insert("attribute_id", "a").unwrap();
            m.insert(
                "value",
                if i == 0 {
                    "Mantenimiento".to_owned()
                } else {
                    format!("Item {i}")
                },
            )
            .unwrap();
            parent = TreeParentId::Node(id);
        }
        let state = canonicalize(&doc.extract_raw_state().unwrap()).unwrap();
        let options = &state.attributes[0].options;
        assert_eq!(options.len(), 1024);
        assert_eq!(options[0].abbreviation.as_deref(), Some("Mant."));
        let mut depths = std::collections::HashMap::new();
        for opt in options {
            let depth = opt.parent_id.as_ref().map_or(1, |p| depths[p] + 1);
            assert!(depth <= 64);
            depths.insert(opt.id.clone(), depth);
        }
    }

    #[test]
    fn a_merge_gives_way_only_to_a_worker_that_no_copy_of_it_matches() {
        let worker = |id: &str| RawWorker {
            id: id.into(),
            name: id.into(),
            ..Default::default()
        };
        let mut raw = RawCrdtState {
            workers: vec![worker("kept"), worker("dup")],
            ..Default::default()
        };
        raw.workers[1].merged_into = Some("kept".into());
        let edited = RawWorker {
            phone: "123".into(),
            ..worker("dup")
        };
        let copy = |w: &RawWorker| serde_json::to_string(w).unwrap();
        for (copies, shown) in [
            // A merge made by an older build stores none.
            (vec![], 1),
            (vec!["not a copy".to_owned()], 1),
            (vec![copy(&worker("dup"))], 1),
            (vec![copy(&edited)], 2),
            (vec![copy(&edited), copy(&worker("dup"))], 1),
        ] {
            raw.workers[1].merged_as = copies;
            assert_eq!(canonicalize(&raw).unwrap().workers.len(), shown, "{raw:?}");
        }
    }

    fn raw_text_attribute(kind: &str) -> RawAttribute {
        RawAttribute {
            id: "nick".into(),
            name: "Nickname".into(),
            kind: kind.into(),
            position: 0,
            deleted: false,
        }
    }

    #[test]
    fn an_unknown_kind_is_an_error_and_a_text_has_no_answers() {
        let doc = WorksiteCrdt::new().unwrap();
        doc.upsert_attribute("nick", "Nickname", "category", 0)
            .unwrap();
        let answer = serde_json::from_value(serde_json::json!({ "id": "one", "value": "One" }));
        doc.insert_attribute_answers("nick", &[answer.unwrap()])
            .unwrap();
        let mut raw = doc.extract_raw_state().unwrap();
        assert_eq!(canonicalize(&raw).unwrap().attributes[0].options.len(), 1);
        raw.attributes = vec![raw_text_attribute("text")];
        assert!(canonicalize(&raw).unwrap().attributes[0].options.is_empty());
        raw.attributes = vec![raw_text_attribute("later")];
        assert_eq!(
            canonicalize(&raw).unwrap_err().code(),
            Some("sync_malformed_envelope")
        );
    }

    #[test]
    fn worker_cycles_fold_and_deleted_targets_stay_deleted() {
        for size in [2, 3] {
            let mut raw = RawCrdtState::default();
            raw.attributes.push(raw_text_attribute("text"));
            for n in 0..size {
                let id = n.to_string();
                let text = if n == 1 { r#""Filled""# } else { r#""""# };
                raw.agitations.push(RawAgitation {
                    id: id.clone(),
                    text: id.clone(),
                    deleted: false,
                });
                raw.languages.push(RawLanguage {
                    id: id.clone(),
                    name: id.clone(),
                    deleted: false,
                });
                raw.workers.push(RawWorker {
                    id: id.clone(),
                    name: id.clone(),
                    email: String::new(),
                    phone: if n == 1 { "123".into() } else { String::new() },
                    assessment: "Unassessed".into(),
                    deleted: false,
                    merged_into: Some(((n + 1) % size).to_string()),
                    merged_as: Vec::new(),
                    attributes: [("nick".to_owned(), text.to_owned())].into(),
                    agitations: [id.clone()].into(),
                    languages: [id.clone()].into(),
                    notes: vec![RawWorkerNote {
                        id: id.clone(),
                        text: id,
                        timestamp: "2025-01-01T00:00:00.000Z".into(),
                        edited_at: None,
                        deleted: false,
                    }],
                });
            }
            let state = canonicalize(&raw).unwrap();
            assert_eq!(state.workers.len(), 1);
            let w = &state.workers[0];
            assert_eq!(w.id, "0");
            assert_eq!(w.phone, "123");
            assert_eq!(w.attributes["nick"], "Filled");
            assert_eq!(w.notes.as_array().unwrap().len(), size);
            assert_eq!(w.agitations.len(), size);
            assert_eq!(w.languages.len(), size);
            raw.workers[0].deleted = true;
            assert!(canonicalize(&raw).unwrap().workers.is_empty());
        }
    }
}
