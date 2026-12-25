//! Deterministic post-merge canonicalization and non-destructive SQLite projection.
//!
//! Every remote CRDT merge passes through [`canonicalize`] before committing to SQLite so
//! every SQL constraint and Rust read-time validator (`assembly.rs`, `serialization.rs`,
//! `attribute.rs`, `store_validation.rs`, `saved_view.rs`) is guaranteed to succeed with
//! no failed load.
//!
//! Worker rows are written strictly via targeted `INSERT ... ON CONFLICT(id) DO UPDATE`
//! (never `INSERT OR REPLACE`), so the `worker_drafts_cascade_worker` trigger only fires
//! when a worker is genuinely deleted or merged away.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::{params, Connection};
use serde_json::{Map, Value};

use crate::abbreviation::{self, Entry as AbbrEntry, ORIGIN_EDITED};
use crate::attribute_migration::WorkerAttributeKind;
use crate::attribute_migration::{PositionedWorkerAttributeDefinition, StoredAnswer};
use crate::domain::assessment::ASSESSMENT_OPTIONS;
use crate::domain::attribute_text::cut_to_limit;
use crate::error::Error;
use crate::error::Result;
use crate::saved_view_persistence::{
    self, MappingView, Population, Snapshot, StoredView, ViewKind, WorkersView, MAX_NAME_CHARS,
};
use crate::schema::DEFAULT_WORKSITE_NAME;
use crate::select_mode;
use crate::serialization::{is_note_timestamp, COMMITTEE_GOAL_MAXIMUM, COMMITTEE_GOAL_MINIMUM};
use crate::service::WorkerUpdate;
use crate::sync::crdt::{RawAnswer, RawCrdtState, RawWorker, RawWorkerNote, WorksiteCrdt};
use crate::worker_draft_persistence::WorkerDraftInput;

/// Canonical, validated state of a single Worksite ready for atomic SQLite projection.
#[derive(Debug, Clone)]
pub struct CanonicalWorksiteState {
    vocabulary: Vocabulary,
    pub name: String,
    pub committee_goal: i64,
    pub attributes: Vec<PositionedWorkerAttributeDefinition>,
    /// Transitive map from folded/merged answer IDs to their surviving canonical answer ID.
    pub answer_merge_map: HashMap<String, String>,
    pub agitations: Vec<CanonicalAgitation>,
    pub languages: Vec<CanonicalLanguage>,
    pub workers: Vec<CanonicalWorker>,
    /// Surviving worker IDs that absorbed another worker: `absorbed_id -> survivor_id`.
    pub worker_merge_map: HashMap<String, String>,
    /// Canonical undirected edges `(a, b)` with `a < b` among surviving workers.
    pub relationships: BTreeSet<(String, String)>,
    pub saved_views: Vec<StoredView>,
}

#[derive(Debug, Clone)]
pub struct CanonicalAgitation {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct CanonicalLanguage {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CanonicalWorker {
    pub id: String,
    pub name: String,
    pub email: String,
    pub phone: String,
    pub assessment: String,
    pub attributes: BTreeMap<String, Value>,
    pub agitations: Vec<String>,
    pub languages: Vec<String>,
    pub notes: Value,
}

/// Disambiguates a candidate label against `used` (compared by `.trim().to_lowercase()`),
/// appending ` (2)`, ` (3)`, … until unique.
fn allocate_unique_label(base: &str, fallback: &str, used: &mut HashSet<String>) -> String {
    // Control characters are reserved for the parking names of the projection.
    let base: String = base.chars().filter(|c| !c.is_control()).collect();
    let trimmed = base.trim();
    let root = if trimmed.is_empty() {
        fallback
    } else {
        trimmed
    };
    if used.insert(root.to_lowercase()) {
        return root.to_owned();
    }
    let mut suffix: usize = 2;
    loop {
        let candidate = format!("{root} ({suffix})");
        if used.insert(candidate.to_lowercase()) {
            return candidate;
        }
        suffix += 1;
    }
}

/// Same as [`allocate_unique_label`] but also enforces a maximum character length (for `saved_views`).
fn allocate_unique_bounded_label(
    base: &str,
    fallback: &str,
    max_chars: usize,
    used: &mut HashSet<String>,
) -> String {
    let base: String = base.chars().filter(|c| !c.is_control()).collect();
    let trimmed = base.trim();
    let root: String = if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.chars().take(max_chars).collect()
    };
    let root = root.trim().to_owned();
    let root = if root.is_empty() {
        fallback.to_owned()
    } else {
        root
    };
    if used.insert(root.to_lowercase()) {
        return root;
    }
    let mut suffix: usize = 2;
    loop {
        let tag = format!(" ({suffix})");
        let prefix_budget = max_chars.saturating_sub(tag.chars().count());
        let prefix: String = root.chars().take(prefix_budget).collect();
        let candidate = format!("{}{}", prefix.trim_end(), tag);
        if used.insert(candidate.to_lowercase()) {
            return candidate;
        }
        suffix += 1;
    }
}

/// Builds a transitive, cycle-free merge remap from raw `id -> target` entries.
fn resolve_merge_chains(
    raw_merges: &BTreeMap<String, String>,
    valid_targets: &HashSet<String>,
) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for start in raw_merges.keys() {
        let mut cur = start.as_str();
        let mut seen: HashSet<&str> = HashSet::new();
        seen.insert(cur);
        while let Some(next) = raw_merges.get(cur) {
            if !seen.insert(next.as_str()) {
                // Cycle in merge pointers; stop cleanly.
                break;
            }
            cur = next.as_str();
        }
        if cur != start.as_str() && valid_targets.contains(cur) {
            out.insert(start.clone(), cur.to_owned());
        }
    }
    out
}

/// Resolves worker `merged_into` pointers across all non-deleted workers.
///
/// Breaks concurrent merge cycles (`A <- B` and `B <- A`) deterministically by picking the
/// lexicographically smallest worker ID in any cycle as the survivor and clearing its
/// `merged_into` pointer so neither worker vanishes. Any other merge that no longer `holds` is
/// left out.
fn resolve_worker_merges(
    workers: &[RawWorker],
    holds: impl Fn(&RawWorker) -> bool,
) -> HashMap<String, String> {
    let known: HashSet<&str> = workers
        .iter()
        .filter(|w| !w.id.trim().is_empty())
        .map(|w| w.id.as_str())
        .collect();

    let mut merge_target: BTreeMap<String, String> = BTreeMap::new();
    for w in workers {
        if w.deleted || w.id.trim().is_empty() {
            continue;
        }
        if let Some(target) = w.merged_into.as_deref() {
            if target != w.id && known.contains(target) {
                merge_target.insert(w.id.clone(), target.to_owned());
            }
        }
    }

    // Break any cycles deterministically: the lexicographically smallest ID in a cycle survives.
    let all_ids: Vec<String> = merge_target.keys().cloned().collect();
    let mut mutual: HashSet<String> = HashSet::new();
    for start in all_ids {
        let mut path: Vec<String> = Vec::new();
        let mut index_in_path: HashMap<String, usize> = HashMap::new();
        let mut cur = start;
        loop {
            if let Some(&cycle_start) = index_in_path.get(&cur) {
                let cycle = &path[cycle_start..];
                mutual.extend(cycle.iter().cloned());
                if let Some(survivor) = cycle.iter().min().cloned() {
                    merge_target.remove(&survivor);
                }
                break;
            }
            let Some(next) = merge_target.get(&cur).cloned() else {
                break;
            };
            index_in_path.insert(cur.clone(), path.len());
            path.push(cur);
            cur = next;
        }
    }

    // Two devices that merged the same Workers into each other agree that they are one person,
    // so only a one-way merge is given up for an edit made beside it.
    for w in workers {
        if merge_target.contains_key(&w.id) && !mutual.contains(&w.id) && !holds(w) {
            merge_target.remove(&w.id);
        }
    }

    // Flatten transitive chains: C -> B -> A becomes C -> A.
    let mut resolved = HashMap::new();
    for id in merge_target.keys() {
        let mut cur = id.as_str();
        let mut steps = 0usize;
        while let Some(next) = merge_target.get(cur) {
            cur = next.as_str();
            steps += 1;
            if steps > merge_target.len() + 1 {
                break;
            }
        }
        if cur != id.as_str() {
            resolved.insert(id.clone(), cur.to_owned());
        }
    }
    resolved
}

/// Canonicalizes a worker's notes in deterministic `(timestamp, id)` order, dropping deleted,
/// empty-text, or invalid-timestamp entries so `assembly::decode_notes` always succeeds.
fn canonicalize_notes(raw_notes: &[RawWorkerNote]) -> Value {
    let mut valid: Vec<&RawWorkerNote> = raw_notes
        .iter()
        .filter(|n| {
            !n.deleted && !n.id.is_empty() && !n.text.is_empty() && is_note_timestamp(&n.timestamp)
        })
        .collect();
    valid.sort_by(|a, b| a.timestamp.cmp(&b.timestamp).then_with(|| a.id.cmp(&b.id)));

    let mut seen_ids: HashSet<&str> = HashSet::new();
    let mut arr = Vec::with_capacity(valid.len());
    for note in valid {
        if !seen_ids.insert(note.id.as_str()) {
            continue;
        }
        let mut obj = Map::new();
        obj.insert("id".to_owned(), Value::String(note.id.clone()));
        obj.insert("text".to_owned(), Value::String(note.text.clone()));
        obj.insert(
            "timestamp".to_owned(),
            Value::String(note.timestamp.clone()),
        );
        if let Some(edited) = note.edited_at.as_deref() {
            if is_note_timestamp(edited) {
                obj.insert("editedAt".to_owned(), Value::String(edited.to_owned()));
            }
        }
        arr.push(Value::Object(obj));
    }
    Value::Array(arr)
}

/// A text Attribute's value as the database holds it.
fn canonical_text(raw: Option<&Value>) -> Value {
    Value::String(cut_to_limit(
        raw.and_then(Value::as_str).unwrap_or_default(),
    ))
}

/// Canonicalizes one worker's attribute value map against the Worksite's canonical attributes.
pub fn canonicalize_worker_attributes(
    raw_attributes: &BTreeMap<String, String>,
    canonical_attrs: &[PositionedWorkerAttributeDefinition],
    answer_merge_map: &HashMap<String, String>,
) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for attr in canonical_attrs {
        let raw_val = raw_attributes
            .get(&attr.id)
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .unwrap_or(Value::Null);
        if attr.kind == WorkerAttributeKind::Text.as_str() {
            out.insert(attr.id.clone(), canonical_text(Some(&raw_val)));
            continue;
        }
        let valid_answers: HashSet<&str> = attr.options.iter().map(|o| o.id.as_str()).collect();
        let held = select_mode::held_ids(&raw_val);
        let mut mapped: Vec<String> = Vec::with_capacity(held.len());
        let mut seen: HashSet<String> = HashSet::new();
        for id in held {
            let resolved = answer_merge_map.get(&id).cloned().unwrap_or(id);
            if valid_answers.contains(resolved.as_str()) && seen.insert(resolved.clone()) {
                mapped.push(resolved);
            }
        }
        let (kept, _) = select_mode::resolve_ids(&attr.kind, &attr.options, &mapped);
        let shaped = select_mode::shape_value(&attr.kind, &attr.options, &kept);
        out.insert(attr.id.clone(), shaped);
    }
    out
}

fn canonicalize_attribute_value_from_json(
    raw_val: Option<&Value>,
    attr: &PositionedWorkerAttributeDefinition,
    answer_merge_map: &HashMap<String, String>,
) -> Value {
    // Someone may still be typing it. A save tidies it, or refuses it when it is too long.
    if attr.kind == WorkerAttributeKind::Text.as_str() {
        return Value::from(raw_val.and_then(Value::as_str).unwrap_or_default());
    }
    let valid_answers: HashSet<&str> = attr.options.iter().map(|o| o.id.as_str()).collect();
    let held = raw_val.map(select_mode::held_ids).unwrap_or_default();
    let mut mapped: Vec<String> = Vec::with_capacity(held.len());
    let mut seen: HashSet<String> = HashSet::new();
    for id in held {
        let resolved = answer_merge_map.get(&id).cloned().unwrap_or(id);
        if valid_answers.contains(resolved.as_str()) && seen.insert(resolved.clone()) {
            mapped.push(resolved);
        }
    }
    let (kept, _) = select_mode::resolve_ids(&attr.kind, &attr.options, &mapped);
    select_mode::shape_value(&attr.kind, &attr.options, &kept)
}

fn prune_population(
    pop: &mut Population,
    attr_answers: &HashMap<&str, HashSet<&str>>,
    answer_merge_map: &HashMap<String, String>,
) {
    let filter_map = |map: &mut BTreeMap<String, Vec<String>>| {
        let mut cleaned = BTreeMap::new();
        for (attr_id, ids) in std::mem::take(map) {
            let Some(valid_answers) = attr_answers.get(attr_id.as_str()) else {
                continue;
            };
            let mut next_ids = Vec::new();
            let mut seen = HashSet::new();
            for id in ids {
                let mapped = answer_merge_map.get(&id).cloned().unwrap_or(id);
                if valid_answers.contains(mapped.as_str()) && seen.insert(mapped.clone()) {
                    next_ids.push(mapped);
                }
            }
            if !next_ids.is_empty() {
                cleaned.insert(attr_id, next_ids);
            }
        }
        *map = cleaned;
    };
    filter_map(&mut pop.answers);
    filter_map(&mut pop.exact_answers);
    pop.missing
        .retain(|attr_id| attr_answers.contains_key(attr_id.as_str()));
}

const BUILTIN_WORKER_COLUMNS: &[&str] = &[
    "name",
    "email",
    "phone",
    "assessment",
    "agitations",
    "languages",
    "relationships",
    "notes",
];

#[derive(Debug, Clone)]
struct Vocabulary {
    agitations: HashMap<String, String>,
    languages: HashMap<String, String>,
}
fn remap_list(ids: &mut Vec<String>, map: &HashMap<String, String>) {
    let mut seen = HashSet::new();
    ids.retain_mut(|id| {
        if let Some(target) = map.get(id) {
            id.clone_from(target);
        }
        seen.insert(id.clone())
    });
}

fn prune_saved_view_snapshot(
    vocabulary: &Vocabulary,
    snapshot: &mut Snapshot,
    attr_answers: &HashMap<&str, HashSet<&str>>,
    all_answer_ids: &HashSet<&str>,
    answer_merge_map: &HashMap<String, String>,
    valid_agitations: &HashSet<&str>,
    valid_languages: &HashSet<&str>,
) {
    let valid_column = |col: &str| -> bool {
        BUILTIN_WORKER_COLUMNS.contains(&col) || attr_answers.contains_key(col)
    };

    if let Some(workers_view) = snapshot.workers.as_mut() {
        let WorkersView {
            filters,
            sort,
            hidden_columns,
            order,
        } = workers_view;
        prune_population(&mut filters.population, attr_answers, answer_merge_map);
        remap_list(&mut filters.agitations, &vocabulary.agitations);
        remap_list(&mut filters.languages, &vocabulary.languages);
        filters
            .agitations
            .retain(|id| valid_agitations.contains(id.as_str()));
        filters
            .languages
            .retain(|id| valid_languages.contains(id.as_str()));
        filters
            .assessments
            .retain(|a| ASSESSMENT_OPTIONS.contains(&a.as_str()));
        sort.retain(|s| valid_column(&s.column));
        hidden_columns.retain(|c| valid_column(c));
        order.retain(|c| valid_column(c));
    }

    if let Some(mapping_view) = snapshot.mapping.as_mut() {
        let MappingView {
            grouping,
            detail,
            layout: _,
            population,
            visibility,
            highlight: _,
        } = mapping_view;
        if !grouping.group.is_empty() && !attr_answers.contains_key(grouping.group.as_str()) {
            grouping.group.clear();
        }
        if !grouping.sub_group.is_empty() && !attr_answers.contains_key(grouping.sub_group.as_str())
        {
            grouping.sub_group.clear();
        }
        detail
            .expanded
            .retain(|id| all_answer_ids.contains(id.as_str()));
        detail
            .expanded_sub
            .retain(|id| all_answer_ids.contains(id.as_str()));
        prune_population(population, attr_answers, answer_merge_map);
        visibility
            .assessments
            .retain(|a| ASSESSMENT_OPTIONS.contains(&a.as_str()));
        let mut cleaned_vals = BTreeMap::new();
        for (attr_id, ids) in std::mem::take(&mut visibility.values) {
            let Some(valid_answers) = attr_answers.get(attr_id.as_str()) else {
                continue;
            };
            let mut next_ids = Vec::new();
            let mut seen = HashSet::new();
            for id in ids {
                let mapped = answer_merge_map.get(&id).cloned().unwrap_or(id);
                if valid_answers.contains(mapped.as_str()) && seen.insert(mapped.clone()) {
                    next_ids.push(mapped);
                }
            }
            if !next_ids.is_empty() {
                cleaned_vals.insert(attr_id, next_ids);
            }
        }
        visibility.values = cleaned_vals;
        remap_list(&mut visibility.languages, &vocabulary.languages);
        visibility
            .languages
            .retain(|id| valid_languages.contains(id.as_str()));
    }
}

/// Canonicalizes one worker against the Worksite's canonical attributes, agitations, and languages.
fn canonicalize_worker(
    w: &RawWorker,
    attributes: &[PositionedWorkerAttributeDefinition],
    answer_merge_map: &HashMap<String, String>,
    vocabulary: &Vocabulary,
    valid_agitation_ids: &HashSet<&str>,
    valid_language_ids: &HashSet<&str>,
) -> CanonicalWorker {
    let assessment = if ASSESSMENT_OPTIONS.contains(&w.assessment.as_str()) {
        w.assessment.clone()
    } else {
        "Unassessed".to_owned()
    };
    let worker_attrs =
        canonicalize_worker_attributes(&w.attributes, attributes, answer_merge_map);
    let worker_ags: Vec<String> = w
        .agitations
        .iter()
        .map(|id| vocabulary.agitations.get(id).unwrap_or(id))
        .filter(|id| valid_agitation_ids.contains(id.as_str()))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let worker_langs: Vec<String> = w
        .languages
        .iter()
        .map(|id| vocabulary.languages.get(id).unwrap_or(id))
        .filter(|id| valid_language_ids.contains(id.as_str()))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let notes = canonicalize_notes(&w.notes);

    CanonicalWorker {
        id: w.id.clone(),
        name: w.name.clone(),
        email: w.email.clone(),
        phone: w.phone.clone(),
        assessment,
        attributes: worker_attrs,
        agitations: worker_ags,
        languages: worker_langs,
        notes,
    }
}

/// Folds workers absorbed by a broken mutual-merge cycle into the cycle's surviving worker.
fn merge_cycle_absorbed(
    w: &mut RawWorker,
    all_workers: &[RawWorker],
    worker_merge_map: &HashMap<String, String>,
    attributes: &[PositionedWorkerAttributeDefinition],
) {
    // Only a broken cycle has a live survivor whose pointer still resolves
    // back to itself. Ordinary merges already applied the user's choices.
    if w.merged_into
        .as_ref()
        .and_then(|id| worker_merge_map.get(id))
        != Some(&w.id)
    {
        return;
    }
    let mut absorbed: Vec<_> = all_workers
        .iter()
        .filter(|other| worker_merge_map.get(&other.id) == Some(&w.id))
        .collect();
    absorbed.sort_by_key(|other| &other.id);
    for other in absorbed {
        if w.email.is_empty() {
            w.email.clone_from(&other.email)
        }
        if w.phone.is_empty() {
            w.phone.clone_from(&other.phone)
        }
        if w.assessment == "Unassessed" {
            w.assessment.clone_from(&other.assessment)
        }
        for (key, value) in &other.attributes {
            let held = w
                .attributes
                .entry(key.clone())
                .or_insert_with(|| value.clone());
            // A filled text wins over an empty one.
            let empty_text = attributes.iter().any(|attribute| {
                attribute.id == *key && attribute.kind == WorkerAttributeKind::Text.as_str()
            }) && canonical_text(serde_json::from_str(held).ok().as_ref()) == "";
            if empty_text {
                held.clone_from(value);
            }
        }
        w.notes.extend_from_slice(&other.notes);
        w.languages.extend(other.languages.iter().cloned());
        w.agitations.extend(other.agitations.iter().cloned());
    }
}

/// Deterministic post-merge canonicalization pass.
///
/// Guarantees every SQLite constraint and Rust read-time validator will pass after projection.
/// An id a peer may not use: blank, untrimmed, or `new`, which names the unsaved Worker draft.
pub(crate) fn is_reserved_id(id: &str) -> bool {
    id.is_empty() || id.trim() != id || id == "new"
}

/// The `folded answer -> surviving answer` map for the stored Attributes.
pub(crate) fn answer_remap(
    raw_merges: &BTreeMap<String, String>,
    attributes: &[PositionedWorkerAttributeDefinition],
) -> HashMap<String, String> {
    let valid: HashSet<String> = attributes
        .iter()
        .flat_map(|a| a.options.iter().map(|o| o.id.clone()))
        .collect();
    resolve_merge_chains(raw_merges, &valid)
}

fn canonical_worksite_meta(raw_name: &str, raw_committee_goal: i64) -> (String, i64) {
    let trimmed = raw_name.trim();
    let name = if trimmed.is_empty() {
        DEFAULT_WORKSITE_NAME.to_owned()
    } else {
        trimmed.to_owned()
    };
    let committee_goal = raw_committee_goal.clamp(COMMITTEE_GOAL_MINIMUM, COMMITTEE_GOAL_MAXIMUM);
    (name, committee_goal)
}

pub fn canonicalize(raw: &RawCrdtState) -> Result<CanonicalWorksiteState> {
    let mut raw = raw.clone();
    raw.attributes.retain(|a| !is_reserved_id(&a.id));
    raw.agitations.retain(|a| !is_reserved_id(&a.id));
    raw.languages.retain(|l| !is_reserved_id(&l.id));
    raw.workers.retain(|w| !is_reserved_id(&w.id));
    raw.saved_views.retain(|v| !is_reserved_id(&v.id));
    let raw = &raw;
    // 1. Worksite metadata.
    let (name, committee_goal) = canonical_worksite_meta(&raw.name, raw.committee_goal);

    // 2. Attributes: filter surviving, assign deterministic unique names by stable AttrId order,
    //    and re-number positions strictly 0..N.
    let mut surviving_attrs: Vec<&crate::sync::crdt::RawAttribute> = raw
        .attributes
        .iter()
        .filter(|a| !a.deleted && !a.id.trim().is_empty() && a.id == a.id.trim())
        .collect();

    // Disambiguate names in stable AttrId ascending order so concurrent reorders never flip names.
    surviving_attrs.sort_by(|a, b| a.id.cmp(&b.id));
    let mut used_attr_names: HashSet<String> = HashSet::new();
    let mut canonical_attr_names: HashMap<String, String> = HashMap::new();
    for attr in &surviving_attrs {
        let unique = allocate_unique_label(&attr.name, "Attribute", &mut used_attr_names);
        canonical_attr_names.insert(attr.id.clone(), unique);
    }

    // Sort by (position, id) for final 0..N numbering.
    surviving_attrs.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));
    let surviving_attr_ids: HashSet<String> =
        surviving_attrs.iter().map(|a| a.id.clone()).collect();

    // 3. Answers: resolve cross-attribute duplicate answer IDs, single parent within same
    //    attribute, cycle breaking, sibling label disambiguation, and 10-grapheme abbreviations.
    let mut raw_answer_merges: BTreeMap<String, String> = raw.answer_merges.clone();
    for ans in &raw.answers {
        if let Some(target) = ans.merged_into.as_deref() {
            if !ans.answer_id.is_empty() && !target.is_empty() && target != ans.answer_id {
                raw_answer_merges.insert(ans.answer_id.clone(), target.to_owned());
            }
        }
    }

    // Deduplicate cross-attribute answer IDs deterministically by (attribute_id, tree_id).
    let mut candidates_by_id: BTreeMap<String, Vec<&RawAnswer>> = BTreeMap::new();
    for ans in &raw.answers {
        if ans.deleted
            || ans.merged_into.is_some()
            || ans.answer_id.trim().is_empty()
            || ans.answer_id != ans.answer_id.trim()
            || !surviving_attr_ids.contains(&ans.attribute_id)
        {
            continue;
        }
        candidates_by_id
            .entry(ans.answer_id.clone())
            .or_default()
            .push(ans);
    }

    let mut chosen_answers: Vec<&RawAnswer> = Vec::with_capacity(candidates_by_id.len());
    let mut surviving_answer_ids: HashSet<String> = HashSet::new();
    for (answer_id, mut list) in candidates_by_id {
        list.sort_by(|a, b| {
            a.attribute_id
                .cmp(&b.attribute_id)
                .then_with(|| a.tree_id.cmp(&b.tree_id))
        });
        chosen_answers.push(list[0]);
        surviving_answer_ids.insert(answer_id);
    }

    let answer_merge_map = resolve_merge_chains(&raw_answer_merges, &surviving_answer_ids);

    // Group surviving answers by attribute.
    let mut answers_by_attr: HashMap<&str, Vec<&RawAnswer>> = HashMap::new();
    for ans in chosen_answers {
        answers_by_attr
            .entry(ans.attribute_id.as_str())
            .or_default()
            .push(ans);
    }

    // First build canonical labels, parents, and modes per attribute (before abbreviations,
    // because abbreviation acronym conflict checking scans every answer name in the Worksite).
    struct PrepAttr {
        id: String,
        name: String,
        kind: String,
        position: i64,
        answers: Vec<StoredAnswer>,
    }

    let mut prep_attrs: Vec<PrepAttr> = Vec::with_capacity(surviving_attrs.len());
    for (position, attr) in surviving_attrs.iter().enumerate() {
        let mut attr_answers = answers_by_attr.remove(attr.id.as_str()).unwrap_or_default();
        attr_answers.sort_by(|a, b| {
            a.order_rank
                .cmp(&b.order_rank)
                .then_with(|| a.answer_id.cmp(&b.answer_id))
        });

        let local_ids: HashSet<&str> = attr_answers.iter().map(|a| a.answer_id.as_str()).collect();
        // Enforce single parent within the same attribute.
        let mut parent_of: BTreeMap<String, Option<String>> = BTreeMap::new();
        for ans in &attr_answers {
            let parent = ans
                .parent_answer_id
                .as_deref()
                .filter(|p| *p != ans.answer_id.as_str() && local_ids.contains(*p))
                .map(str::to_owned);
            parent_of.insert(ans.answer_id.clone(), parent);
        }

        // Deterministically break any parent cycles: the lexicographically largest answer_id
        // in the cycle is detached to root.
        let ordered_ids: Vec<String> = parent_of.keys().cloned().collect();
        let mut done = HashSet::new();
        for start in ordered_ids {
            if done.contains(&start) {
                continue;
            }
            let mut path: Vec<String> = Vec::new();
            let mut idx_map: HashMap<String, usize> = HashMap::new();
            let mut cur = start;
            loop {
                if !done.insert(cur.clone()) && !idx_map.contains_key(&cur) {
                    break;
                }
                if let Some(&cycle_start) = idx_map.get(&cur) {
                    if let Some(break_id) = path[cycle_start..].iter().max().cloned() {
                        parent_of.insert(break_id, None);
                    }
                    break;
                }
                let Some(Some(next)) = parent_of.get(&cur).cloned() else {
                    break;
                };
                idx_map.insert(cur.clone(), path.len());
                path.push(cur);
                cur = next;
            }
        }

        // Detach over-deep descendants before resolving sibling collisions.
        const MAX_DEPTH: usize = 64;
        let mut depths = HashMap::new();
        for start in parent_of.keys().cloned().collect::<Vec<_>>() {
            let mut path = vec![];
            let mut node = Some(start);
            let mut depth = 0;
            while let Some(id) = node {
                if let Some(&known) = depths.get(&id) {
                    depth = known;
                    break;
                }
                node = parent_of[&id].clone();
                path.push(id);
            }
            for id in path.into_iter().rev() {
                if depth == MAX_DEPTH {
                    parent_of.insert(id.clone(), None);
                    depth = 0;
                }
                depth += 1;
                depths.insert(id, depth);
            }
        }
        // Disambiguate colliding case/trim-insensitive sibling labels under the same parent
        // in stable answer_id order.
        let mut siblings_by_parent: BTreeMap<Option<String>, Vec<&RawAnswer>> = BTreeMap::new();
        for ans in &attr_answers {
            let parent = parent_of.get(&ans.answer_id).cloned().flatten();
            siblings_by_parent.entry(parent).or_default().push(ans);
        }
        let mut canonical_labels: HashMap<String, String> = HashMap::new();
        for (_, mut siblings) in siblings_by_parent {
            siblings.sort_by(|a, b| a.answer_id.cmp(&b.answer_id));
            let mut used_sibling_labels: HashSet<String> = HashSet::new();
            for ans in siblings {
                let unique = allocate_unique_label(&ans.value, "Option", &mut used_sibling_labels);
                canonical_labels.insert(ans.answer_id.clone(), unique);
            }
        }

        // Order parent-before-child deterministically preserving (order_rank, answer_id) within siblings.
        let mut children_map: HashMap<Option<String>, Vec<&RawAnswer>> = HashMap::new();
        for ans in &attr_answers {
            let parent = parent_of.get(&ans.answer_id).cloned().flatten();
            children_map.entry(parent).or_default().push(ans);
        }
        let mut ordered_answers: Vec<StoredAnswer> = Vec::with_capacity(attr_answers.len());
        let mut stack: Vec<_> = children_map
            .remove(&None)
            .unwrap_or_default()
            .into_iter()
            .rev()
            .collect();
        while let Some(ans) = stack.pop() {
            let parent = parent_of[&ans.answer_id].clone();
            let value = canonical_labels
                .get(&ans.answer_id)
                .cloned()
                .unwrap_or_else(|| "Option".to_owned());
            let mode = ans
                .mode
                .as_deref()
                .filter(|m| select_mode::is_mode(m))
                .map(str::to_owned);
            // Keep valid edited abbreviation; mark generated for deterministic resolution below.
            let (abbreviation, abbreviation_origin) = match (
                ans.abbreviation.as_deref(),
                ans.abbreviation_origin.as_deref(),
            ) {
                (Some(abbr), Some(ORIGIN_EDITED)) if abbreviation::is_valid(abbr) => (
                    Some(abbreviation::normalise(abbr)),
                    Some(ORIGIN_EDITED.to_owned()),
                ),
                (Some(form), Some(abbreviation::ORIGIN_GENERATED)) => {
                    (Some(form.to_owned()), ans.abbreviation_origin.clone())
                }
                _ => (None, None),
            };
            ordered_answers.push(StoredAnswer {
                id: ans.answer_id.clone(),
                value,
                parent_id: parent,
                mode,
                abbreviation,
                abbreviation_origin,
                merged_into: None,
            });
            stack.extend(
                children_map
                    .remove(&Some(ans.answer_id.clone()))
                    .unwrap_or_default()
                    .into_iter()
                    .rev(),
            );
        }

        // A newer kind only arrives with a newer Sync version, which is held before this.
        let kind = WorkerAttributeKind::parse(&attr.kind).ok_or_else(|| {
            Error::coded("sync_malformed_envelope", "Unknown Worker Attribute kind.")
        })?;
        if kind == WorkerAttributeKind::Text {
            ordered_answers.clear();
        }
        let kind = kind.as_str().to_owned();
        prep_attrs.push(PrepAttr {
            id: attr.id.clone(),
            name: canonical_attr_names
                .get(&attr.id)
                .cloned()
                .unwrap_or_else(|| "Attribute".to_owned()),
            kind,
            position: position as i64,
            answers: ordered_answers,
        });
    }

    // Resolve abbreviations across every attribute with the full Worksite value vocabulary
    // (preserving valid `edited` forms, auto-regenerating `generated` forms on renames).
    let all_worksite_values: Vec<String> = prep_attrs
        .iter()
        .flat_map(|a| a.answers.iter().map(|ans| ans.value.clone()))
        .collect();
    let worksite_value_refs: Vec<&str> = all_worksite_values.iter().map(String::as_str).collect();

    let mut attributes: Vec<PositionedWorkerAttributeDefinition> =
        Vec::with_capacity(prep_attrs.len());
    for mut prep in prep_attrs {
        let entries: Vec<AbbrEntry<'_>> = prep
            .answers
            .iter()
            .map(|ans| AbbrEntry {
                name: ans.value.as_str(),
                form: ans.abbreviation.as_deref(),
                origin: ans.abbreviation_origin.as_deref(),
                stored: ans
                    .abbreviation
                    .as_deref()
                    .zip(ans.abbreviation_origin.as_deref())
                    .map(|(form, origin)| (ans.value.as_str(), form, origin)),
            })
            .collect();
        let resolved =
            abbreviation::resolve_attribute(&raw.locale, &entries, &worksite_value_refs, true);
        for (ans, (form, origin)) in prep.answers.iter_mut().zip(resolved) {
            ans.abbreviation = Some(form);
            ans.abbreviation_origin = Some(origin);
        }
        attributes.push(PositionedWorkerAttributeDefinition {
            id: prep.id,
            name: prep.name,
            kind: prep.kind,
            options: prep.answers,
            position: prep.position,
        });
    }

    // 4. Shared agitations & languages: preserve stable IDs, disambiguate colliding labels.
    let mut raw_ags: Vec<&crate::sync::crdt::RawAgitation> = raw
        .agitations
        .iter()
        .filter(|a| !a.deleted && !a.id.trim().is_empty())
        .collect();
    raw_ags.sort_by(|a, b| a.id.cmp(&b.id));
    let mut used_ag_labels: HashSet<String> = HashSet::new();
    let agitations: Vec<CanonicalAgitation> = raw_ags
        .into_iter()
        .map(|a| CanonicalAgitation {
            id: a.id.clone(),
            text: allocate_unique_label(&a.text, "Agitation", &mut used_ag_labels),
        })
        .collect();
    let valid_agitation_ids: HashSet<&str> = agitations.iter().map(|a| a.id.as_str()).collect();

    let mut raw_langs: Vec<&crate::sync::crdt::RawLanguage> = raw
        .languages
        .iter()
        .filter(|l| !l.deleted && !l.id.trim().is_empty())
        .collect();
    raw_langs.sort_by(|a, b| a.id.cmp(&b.id));
    let mut used_lang_labels: HashSet<String> = HashSet::new();
    let languages: Vec<CanonicalLanguage> = raw_langs
        .into_iter()
        .map(|l| CanonicalLanguage {
            id: l.id.clone(),
            name: allocate_unique_label(&l.name, "Language", &mut used_lang_labels),
        })
        .collect();
    let valid_language_ids: HashSet<&str> = languages.iter().map(|l| l.id.as_str()).collect();
    let vocabulary = Vocabulary {
        languages: resolve_merge_chains(
            &raw.language_merges,
            &languages.iter().map(|l| l.id.clone()).collect(),
        ),
        agitations: resolve_merge_chains(
            &raw.agitation_merges,
            &agitations.iter().map(|l| l.id.clone()).collect(),
        ),
    };

    // 5. Workers, reversible merges, merge cycles, assessment guard, attribute reconciliation, notes.
    let canonical = |w: &RawWorker| {
        canonicalize_worker(
            w,
            &attributes,
            &answer_merge_map,
            &vocabulary,
            &valid_agitation_ids,
            &valid_language_ids,
        )
    };
    // A merge holds while the Worker reads as one of the merging devices knew it, both read by
    // the same rules. An edit from a device that had not heard of the merge brings the Worker
    // back with that edit.
    let holds = |w: &RawWorker| {
        let copies = w.merged_as.iter();
        let mut known = copies
            .filter_map(|copy| serde_json::from_str::<RawWorker>(copy).ok())
            .peekable();
        known.peek().is_none() || {
            let now = canonical(w);
            known.any(|copy| canonical(&copy) == now)
        }
    };
    let worker_merge_map = resolve_worker_merges(&raw.workers, holds);
    let mut surviving_raw_workers: Vec<&RawWorker> = raw
        .workers
        .iter()
        // A Worker whose name has not arrived yet (a bulk change split across deltas) waits.
        .filter(|w| !w.deleted && !w.name.is_empty() && !worker_merge_map.contains_key(&w.id))
        .collect();
    surviving_raw_workers.sort_by(|a, b| a.id.cmp(&b.id));

    let mut workers: Vec<CanonicalWorker> = Vec::with_capacity(surviving_raw_workers.len());
    let mut surviving_worker_ids: HashSet<String> =
        HashSet::with_capacity(surviving_raw_workers.len());
    for survivor in surviving_raw_workers {
        let mut w = survivor.clone();
        merge_cycle_absorbed(&mut w, &raw.workers, &worker_merge_map, &attributes);
        surviving_worker_ids.insert(w.id.clone());
        workers.push(canonical(&w));
    }

    // 6. Relationships: remap absorbed endpoints to their survivors, prune self-loops & dangling edges.
    let mut relationships: BTreeSet<(String, String)> = BTreeSet::new();
    for (a, b) in &raw.relationships {
        let ra = worker_merge_map.get(a).unwrap_or(a);
        let rb = worker_merge_map.get(b).unwrap_or(b);
        if ra == rb || !surviving_worker_ids.contains(ra) || !surviving_worker_ids.contains(rb) {
            continue;
        }
        if ra < rb {
            relationships.insert((ra.clone(), rb.clone()));
        } else {
            relationships.insert((rb.clone(), ra.clone()));
        }
    }

    // 7. Saved views: validate snapshots strictly, prune stale filter refs, disambiguate names.
    let attr_answers: HashMap<&str, HashSet<&str>> = attributes
        .iter()
        .map(|a| {
            (
                a.id.as_str(),
                a.options.iter().map(|o| o.id.as_str()).collect(),
            )
        })
        .collect();
    let all_answer_ids: HashSet<&str> = attributes
        .iter()
        .flat_map(|a| a.options.iter().map(|o| o.id.as_str()))
        .collect();

    let mut raw_views: Vec<&crate::sync::crdt::RawSavedView> = raw
        .saved_views
        .iter()
        .filter(|v| !v.deleted && !v.id.trim().is_empty())
        .collect();
    raw_views.sort_by(|a, b| a.id.cmp(&b.id));
    let mut used_view_names: HashSet<String> = HashSet::new();
    let mut saved_views: Vec<StoredView> = Vec::new();
    for rv in raw_views {
        let Ok(parsed_val) = serde_json::from_str::<Value>(&rv.snapshot_json) else {
            continue;
        };
        let Ok(mut snapshot) = saved_view_persistence::parse_snapshot(&parsed_val) else {
            continue;
        };
        prune_saved_view_snapshot(
            &vocabulary,
            &mut snapshot,
            &attr_answers,
            &all_answer_ids,
            &answer_merge_map,
            &valid_agitation_ids,
            &valid_language_ids,
        );
        let name = allocate_unique_bounded_label(
            &rv.name,
            "Saved view",
            MAX_NAME_CHARS,
            &mut used_view_names,
        );
        let created_at = if rv.created_at.is_empty() {
            "1970-01-01T00:00:00.000Z".to_owned()
        } else {
            rv.created_at.clone()
        };
        let updated_at = if rv.updated_at.is_empty() {
            created_at.clone()
        } else {
            rv.updated_at.clone()
        };
        saved_views.push(StoredView {
            id: rv.id.clone(),
            name,
            kind: snapshot.kind,
            snapshot,
            created_at,
            updated_at,
        });
    }

    Ok(CanonicalWorksiteState {
        vocabulary,
        name,
        committee_goal,
        attributes,
        answer_merge_map,
        agitations,
        languages,
        workers,
        worker_merge_map,
        relationships,
        saved_views,
    })
}

/// Non-destructively reconciles a `WorkerUpdate` inside a local `worker_drafts` row against
/// the canonical Worksite schema and surviving entities so opening/saving the draft never fails.
#[allow(clippy::too_many_arguments)]
fn reconcile_draft_update(
    update: &mut WorkerUpdate,
    attributes: &[PositionedWorkerAttributeDefinition],
    answer_merge_map: &HashMap<String, String>,
    vocabulary: &Vocabulary,
    worker_merge_map: &HashMap<String, String>,
    surviving_workers: &HashSet<&str>,
    valid_agitations: &HashSet<&str>,
    valid_languages: &HashSet<&str>,
) {
    if !ASSESSMENT_OPTIONS.contains(&update.assessment.as_str()) {
        update.assessment = "Unassessed".to_owned();
    }

    let current_attrs = update.attributes.as_object();
    let mut reconciled_attrs = Map::new();
    for attr in attributes {
        let raw_val = current_attrs.and_then(|obj| obj.get(&attr.id));
        let shaped = canonicalize_attribute_value_from_json(raw_val, attr, answer_merge_map);
        reconciled_attrs.insert(attr.id.clone(), shaped);
    }
    update.attributes = Value::Object(reconciled_attrs);

    remap_list(&mut update.agitations, &vocabulary.agitations);
    remap_list(&mut update.languages, &vocabulary.languages);
    update
        .agitations
        .retain(|id| valid_agitations.contains(id.as_str()));
    update
        .languages
        .retain(|id| valid_languages.contains(id.as_str()));

    let mut seen_rels = HashSet::new();
    let mut next_rels = Vec::new();
    for rel_id in std::mem::take(&mut update.relationships) {
        let mapped = worker_merge_map.get(&rel_id).cloned().unwrap_or(rel_id);
        if surviving_workers.contains(mapped.as_str()) && seen_rels.insert(mapped.clone()) {
            next_rels.push(mapped);
        }
    }
    update.relationships = next_rels;
}

/// Reconciles every local `worker_drafts` row for `worksite_id` non-destructively after a
/// remote projection (ADR-0023). Drafts of deleted workers were already cascaded when those
/// workers were deleted; surviving drafts are updated in place without losing unsaved edits.
pub fn reconcile_worker_drafts(
    conn: &Connection,
    worksite_id: &str,
    canonical: &CanonicalWorksiteState,
) -> Result<()> {
    let surviving_workers: HashSet<&str> =
        canonical.workers.iter().map(|w| w.id.as_str()).collect();
    let valid_agitations: HashSet<&str> =
        canonical.agitations.iter().map(|a| a.id.as_str()).collect();
    let valid_languages: HashSet<&str> =
        canonical.languages.iter().map(|l| l.id.as_str()).collect();

    let rows: Vec<(String, String)> = {
        let mut stmt = conn.prepare_cached(
            "SELECT worker_id, payload FROM worker_drafts WHERE worksite_id = ?1",
        )?;
        let out = stmt
            .query_map(params![worksite_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        out
    };

    let mut update_stmt = conn.prepare_cached(
        "UPDATE worker_drafts SET payload = ?1 WHERE worksite_id = ?2 AND worker_id = ?3",
    )?;
    for (worker_id, payload) in rows {
        let Ok(mut draft) = serde_json::from_str::<WorkerDraftInput>(&payload) else {
            continue;
        };
        reconcile_draft_update(
            &mut draft.update,
            &canonical.attributes,
            &canonical.answer_merge_map,
            &canonical.vocabulary,
            &canonical.worker_merge_map,
            &surviving_workers,
            &valid_agitations,
            &valid_languages,
        );
        // Keep the draft from pointing at itself after a worker merge remap.
        draft.update.relationships.retain(|id| id != &worker_id);
        if let Some(base) = draft.base.as_mut() {
            reconcile_draft_update(
                base,
                &canonical.attributes,
                &canonical.answer_merge_map,
                &canonical.vocabulary,
                &canonical.worker_merge_map,
                &surviving_workers,
                &valid_agitations,
                &valid_languages,
            );
            base.relationships.retain(|id| id != &worker_id);
        }
        let next_payload = serde_json::to_string(&draft)?;
        if next_payload != payload {
            update_stmt.execute(params![next_payload, worksite_id, worker_id])?;
        }
    }
    Ok(())
}

/// Ids in `canonical` that already belong to another Worksite on this device.
pub(crate) fn foreign_ids(
    conn: &Connection,
    worksite_id: &str,
    canonical: &CanonicalWorksiteState,
) -> Result<HashSet<(&'static str, String)>> {
    let groups: [(&'static str, Vec<&str>); 5] = [
        (
            "workers",
            canonical.workers.iter().map(|w| w.id.as_str()).collect(),
        ),
        (
            "worker_attributes",
            canonical.attributes.iter().map(|a| a.id.as_str()).collect(),
        ),
        (
            "agitations",
            canonical.agitations.iter().map(|a| a.id.as_str()).collect(),
        ),
        (
            "languages",
            canonical.languages.iter().map(|l| l.id.as_str()).collect(),
        ),
        (
            "saved_views",
            canonical
                .saved_views
                .iter()
                .map(|v| v.id.as_str())
                .collect(),
        ),
    ];
    let mut foreign = HashSet::new();
    for (table, ids) in groups {
        let mut statement = conn.prepare_cached(&format!(
            "SELECT 1 FROM {table} WHERE id = ?1 AND worksite_id <> ?2"
        ))?;
        for id in ids {
            if statement.exists(params![id, worksite_id])? {
                foreign.insert((table, id.to_owned()));
            }
        }
    }
    Ok(foreign)
}

/// `canonical` without the `foreign` entities and without references to them: a peer cannot
/// write into another Worksite by reusing one of its ids.
fn without_ids(
    canonical: &CanonicalWorksiteState,
    foreign: &HashSet<(&'static str, String)>,
) -> CanonicalWorksiteState {
    let is = |table: &'static str, id: &str| foreign.contains(&(table, id.to_owned()));
    let mut out = canonical.clone();
    out.attributes.retain(|a| !is("worker_attributes", &a.id));
    out.agitations.retain(|a| !is("agitations", &a.id));
    out.languages.retain(|l| !is("languages", &l.id));
    out.saved_views.retain(|v| !is("saved_views", &v.id));
    out.workers.retain(|w| !is("workers", &w.id));
    for worker in &mut out.workers {
        worker
            .attributes
            .retain(|id, _| !is("worker_attributes", id));
        worker.agitations.retain(|id| !is("agitations", id));
        worker.languages.retain(|id| !is("languages", id));
    }
    out.relationships
        .retain(|(a, b)| !is("workers", a) && !is("workers", b));
    out
}

/// Atomically projects `canonical` into `worksite_id`'s relational tables inside the caller's
/// active SQLite transaction.
///
/// - Uses targeted `INSERT ... ON CONFLICT(id) DO UPDATE` on `workers` (NEVER `INSERT OR REPLACE`)
///   so `worker_drafts_cascade_worker` never fires for surviving workers.
/// - Reconciles local `worker_drafts` non-destructively at the end of the projection.
pub fn project_to_sqlite(
    conn: &Connection,
    worksite_id: &str,
    canonical: &CanonicalWorksiteState,
) -> Result<()> {
    let _exempt = crate::edits::exempt(conn, crate::edits::Exempt::SyncApply);
    let foreign = foreign_ids(conn, worksite_id, canonical)?;
    let isolated;
    let canonical = if foreign.is_empty() {
        canonical
    } else {
        isolated = without_ids(canonical, &foreign);
        &isolated
    };
    // 1. Worksite metadata.
    conn.execute(
        "UPDATE worksites SET name = ?1, committee_goal = ?2 WHERE id = ?3",
        params![canonical.name, canonical.committee_goal, worksite_id],
    )?;

    // 2. Attributes (delete removed first, park surviving names to avoid UNIQUE swap collisions).
    let surviving_attr_ids: HashSet<&str> =
        canonical.attributes.iter().map(|a| a.id.as_str()).collect();
    let existing_attr_ids: Vec<String> = {
        let mut stmt =
            conn.prepare_cached("SELECT id FROM worker_attributes WHERE worksite_id = ?1")?;
        let out = stmt
            .query_map(params![worksite_id], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        out
    };
    {
        let mut del = conn
            .prepare_cached("DELETE FROM worker_attributes WHERE worksite_id = ?1 AND id = ?2")?;
        for id in &existing_attr_ids {
            if !surviving_attr_ids.contains(id.as_str()) {
                del.execute(params![worksite_id, id])?;
            }
        }
    }
    conn.execute(
        "UPDATE worker_attributes SET name = char(1) || 'sync' || rowid WHERE worksite_id = ?1",
        params![worksite_id],
    )?;
    {
        let mut upsert = conn.prepare_cached(
            "INSERT INTO worker_attributes (id, worksite_id, name, kind, options, position) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT(id) DO UPDATE SET \
               name = excluded.name, \
               kind = excluded.kind, \
               options = excluded.options, \
               position = excluded.position \
             WHERE worker_attributes.worksite_id = excluded.worksite_id",
        )?;
        for attr in &canonical.attributes {
            let options_json = serde_json::to_string(&attr.options)?;
            upsert.execute(params![
                attr.id,
                worksite_id,
                attr.name,
                attr.kind,
                options_json,
                attr.position
            ])?;
        }
    }

    // 3. Agitations (delete removed, park names, upsert).
    let surviving_ag_ids: HashSet<&str> =
        canonical.agitations.iter().map(|a| a.id.as_str()).collect();
    let existing_ag_ids: Vec<String> = {
        let mut stmt = conn.prepare_cached("SELECT id FROM agitations WHERE worksite_id = ?1")?;
        let out = stmt
            .query_map(params![worksite_id], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        out
    };
    {
        let mut del =
            conn.prepare_cached("DELETE FROM agitations WHERE worksite_id = ?1 AND id = ?2")?;
        for id in &existing_ag_ids {
            if !surviving_ag_ids.contains(id.as_str()) {
                del.execute(params![worksite_id, id])?;
            }
        }
    }
    conn.execute(
        "UPDATE agitations SET text = char(1) || 'sync' || rowid WHERE worksite_id = ?1",
        params![worksite_id],
    )?;
    {
        let mut upsert = conn.prepare_cached(
            "INSERT INTO agitations (id, worksite_id, text) VALUES (?1, ?2, ?3) \
             ON CONFLICT(id) DO UPDATE SET text = excluded.text \
             WHERE agitations.worksite_id = excluded.worksite_id",
        )?;
        for ag in &canonical.agitations {
            upsert.execute(params![ag.id, worksite_id, ag.text])?;
        }
    }

    // 4. Languages (delete removed, park names, upsert).
    let surviving_lang_ids: HashSet<&str> =
        canonical.languages.iter().map(|l| l.id.as_str()).collect();
    let existing_lang_ids: Vec<String> = {
        let mut stmt = conn.prepare_cached("SELECT id FROM languages WHERE worksite_id = ?1")?;
        let out = stmt
            .query_map(params![worksite_id], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        out
    };
    {
        let mut del =
            conn.prepare_cached("DELETE FROM languages WHERE worksite_id = ?1 AND id = ?2")?;
        for id in &existing_lang_ids {
            if !surviving_lang_ids.contains(id.as_str()) {
                del.execute(params![worksite_id, id])?;
            }
        }
    }
    conn.execute(
        "UPDATE languages SET name = char(1) || 'sync' || rowid WHERE worksite_id = ?1",
        params![worksite_id],
    )?;
    {
        let mut upsert = conn.prepare_cached(
            "INSERT INTO languages (id, worksite_id, name) VALUES (?1, ?2, ?3) \
             ON CONFLICT(id) DO UPDATE SET name = excluded.name \
             WHERE languages.worksite_id = excluded.worksite_id",
        )?;
        for lang in &canonical.languages {
            upsert.execute(params![lang.id, worksite_id, lang.name])?;
        }
    }

    // 5. Workers: delete ONLY removed/merged-away workers, and upsert surviving workers with
    //    targeted `ON CONFLICT(id) DO UPDATE` (NEVER `INSERT OR REPLACE`).
    let surviving_worker_ids: HashSet<&str> =
        canonical.workers.iter().map(|w| w.id.as_str()).collect();
    let existing_worker_ids: Vec<String> = {
        let mut stmt = conn.prepare_cached("SELECT id FROM workers WHERE worksite_id = ?1")?;
        let out = stmt
            .query_map(params![worksite_id], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        out
    };
    {
        let mut del =
            conn.prepare_cached("DELETE FROM workers WHERE worksite_id = ?1 AND id = ?2")?;
        for id in &existing_worker_ids {
            if !surviving_worker_ids.contains(id.as_str()) {
                del.execute(params![worksite_id, id])?;
            }
        }
    }
    {
        let mut upsert_worker = conn.prepare_cached(
            "INSERT INTO workers (id, worksite_id, name, email, phone, assessment, notes) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT(id) DO UPDATE SET \
               name = excluded.name, \
               email = excluded.email, \
               phone = excluded.phone, \
               assessment = excluded.assessment, \
               notes = excluded.notes \
             WHERE workers.worksite_id = excluded.worksite_id",
        )?;
        for w in &canonical.workers {
            let notes_json = serde_json::to_string(&w.notes)?;
            upsert_worker.execute(params![
                w.id,
                worksite_id,
                w.name,
                w.email,
                w.phone,
                w.assessment,
                notes_json
            ])?;
        }
    }

    // 6. Worker attribute values, agitations, languages, and relationships.
    conn.execute(
        "DELETE FROM worker_attribute_values \
         WHERE worker_id IN (SELECT id FROM workers WHERE worksite_id = ?1)",
        params![worksite_id],
    )?;
    conn.execute(
        "DELETE FROM worker_agitations \
         WHERE worker_id IN (SELECT id FROM workers WHERE worksite_id = ?1)",
        params![worksite_id],
    )?;
    conn.execute(
        "DELETE FROM worker_languages \
         WHERE worker_id IN (SELECT id FROM workers WHERE worksite_id = ?1)",
        params![worksite_id],
    )?;
    conn.execute(
        "DELETE FROM worker_relationships \
         WHERE worker_a_id IN (SELECT id FROM workers WHERE worksite_id = ?1) \
            OR worker_b_id IN (SELECT id FROM workers WHERE worksite_id = ?1)",
        params![worksite_id],
    )?;

    {
        let mut ins_val = conn.prepare_cached(
            "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) VALUES (?1, ?2, ?3)",
        )?;
        let mut ins_ag = conn.prepare_cached(
            "INSERT INTO worker_agitations (worker_id, agitation_id) VALUES (?1, ?2)",
        )?;
        let mut ins_lang = conn.prepare_cached(
            "INSERT INTO worker_languages (worker_id, language_id) VALUES (?1, ?2)",
        )?;
        for w in &canonical.workers {
            for (attr_id, val) in &w.attributes {
                ins_val.execute(params![w.id, attr_id, serde_json::to_string(val)?])?;
            }
            for ag_id in &w.agitations {
                ins_ag.execute(params![w.id, ag_id])?;
            }
            for lang_id in &w.languages {
                ins_lang.execute(params![w.id, lang_id])?;
            }
        }
    }

    {
        let mut ins_rel = conn.prepare_cached(
            "INSERT OR IGNORE INTO worker_relationships (worker_a_id, worker_b_id) VALUES (?1, ?2)",
        )?;
        for (a, b) in &canonical.relationships {
            ins_rel.execute(params![a, b])?;
        }
    }

    // 7. Saved views (delete removed, park names, upsert).
    let surviving_view_ids: HashSet<&str> = canonical
        .saved_views
        .iter()
        .map(|v| v.id.as_str())
        .collect();
    let existing_view_ids: Vec<String> = {
        let mut stmt = conn.prepare_cached("SELECT id FROM saved_views WHERE worksite_id = ?1")?;
        let out = stmt
            .query_map(params![worksite_id], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        out
    };
    {
        let mut del =
            conn.prepare_cached("DELETE FROM saved_views WHERE worksite_id = ?1 AND id = ?2")?;
        for id in &existing_view_ids {
            if !surviving_view_ids.contains(id.as_str()) {
                del.execute(params![worksite_id, id])?;
            }
        }
    }
    conn.execute(
        "UPDATE saved_views SET name = char(1) || 'sync' || rowid WHERE worksite_id = ?1",
        params![worksite_id],
    )?;
    {
        let mut upsert = conn.prepare_cached(
            "INSERT INTO saved_views (id, worksite_id, name, kind, snapshot, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT(id) DO UPDATE SET \
               name = excluded.name, \
               kind = excluded.kind, \
               snapshot = excluded.snapshot, \
               updated_at = excluded.updated_at \
             WHERE saved_views.worksite_id = excluded.worksite_id",
        )?;
        for v in &canonical.saved_views {
            let kind_str = match v.kind {
                ViewKind::Workers => "workers",
                ViewKind::Mapping => "mapping",
            };
            upsert.execute(params![
                v.id,
                worksite_id,
                v.name,
                kind_str,
                serde_json::to_string(&v.snapshot)?,
                v.created_at,
                v.updated_at
            ])?;
        }
    }

    // 8. Reconcile local worker_drafts non-destructively.
    reconcile_worker_drafts(conn, worksite_id, canonical)?;

    Ok(())
}

/// Fast incremental projection when a remote delta changed only the Worksite's name or
/// committee goal (and not its locale, which affects answer abbreviations).
pub(crate) fn project_worksite_meta(
    conn: &Connection,
    worksite_id: &str,
    raw_name: &str,
    raw_committee_goal: i64,
) -> Result<()> {
    let _exempt = crate::edits::exempt(conn, crate::edits::Exempt::SyncApply);
    let (name, committee_goal) = canonical_worksite_meta(raw_name, raw_committee_goal);
    conn.execute(
        "UPDATE worksites SET name = ?1, committee_goal = ?2 WHERE id = ?3",
        params![name, committee_goal, worksite_id],
    )?;
    Ok(())
}

/// Fast incremental projection for Workers that were already live in this Worksite, when a
/// remote delta changed only their scalar fields, notes or attribute values. Returns `false`,
/// having written nothing, if any of them is not, so the caller projects in full.
pub fn project_workers_incremental(
    conn: &Connection,
    worksite_id: &str,
    raw_workers: &[RawWorker],
    answer_merges: &BTreeMap<String, String>,
) -> Result<bool> {
    let _exempt = crate::edits::exempt(conn, crate::edits::Exempt::SyncApply);
    let mut live =
        conn.prepare_cached("SELECT 1 FROM workers WHERE id = ?1 AND worksite_id = ?2")?;
    for worker in raw_workers {
        if is_reserved_id(&worker.id) || !live.exists(params![worker.id, worksite_id])? {
            return Ok(false);
        }
    }
    let worksite = crate::schema::Worksite::new(worksite_id.to_owned(), String::new(), 5);
    let attrs = crate::attribute_persistence::get_stored_worker_attributes(conn, &Some(worksite))?;
    let remap = answer_remap(answer_merges, &attrs);

    for worker in raw_workers {
        let assessment = if ASSESSMENT_OPTIONS.contains(&worker.assessment.as_str()) {
            worker.assessment.as_str()
        } else {
            "Unassessed"
        };
        let notes_json = serde_json::to_string(&canonicalize_notes(&worker.notes))?;
        conn.execute(
            "UPDATE workers SET name = ?1, email = ?2, phone = ?3, assessment = ?4, notes = ?5 \
             WHERE id = ?6 AND worksite_id = ?7",
            params![
                worker.name,
                worker.email,
                worker.phone,
                assessment,
                notes_json,
                worker.id,
                worksite_id
            ],
        )?;
        conn.execute(
            "DELETE FROM worker_attribute_values WHERE worker_id = ?1",
            params![worker.id],
        )?;
        let mut insert = conn.prepare_cached(
            "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) VALUES (?1, ?2, ?3)",
        )?;
        for (attr_id, val) in &canonicalize_worker_attributes(&worker.attributes, &attrs, &remap) {
            insert.execute(params![worker.id, attr_id, serde_json::to_string(val)?])?;
        }
    }
    Ok(true)
}

/// Projects only `worker_ids` (plus any Workers merged into them or that they are merged into,
/// and their Relationships) from `crdt` into `worksite_id`'s tables.
pub(crate) fn project_workers(
    conn: &Connection,
    worksite_id: &str,
    crdt: &WorksiteCrdt,
    worker_ids: &BTreeSet<String>,
) -> Result<()> {
    if worker_ids.is_empty() {
        return Ok(());
    }
    let _exempt = crate::edits::exempt(conn, crate::edits::Exempt::SyncApply);

    let worksite = crate::schema::Worksite::new(worksite_id.to_owned(), String::new(), 5);
    let attributes =
        crate::attribute_persistence::get_stored_worker_attributes(conn, &Some(worksite))?;
    let answer_merge_map = answer_remap(&crdt.answer_merges(), &attributes);

    let agitation_ids: HashSet<String> = {
        let mut stmt = conn.prepare_cached("SELECT id FROM agitations WHERE worksite_id = ?1")?;
        let out = stmt
            .query_map(params![worksite_id], |r| r.get(0))?
            .collect::<std::result::Result<HashSet<_>, _>>()?;
        out
    };
    let language_ids: HashSet<String> = {
        let mut stmt = conn.prepare_cached("SELECT id FROM languages WHERE worksite_id = ?1")?;
        let out = stmt
            .query_map(params![worksite_id], |r| r.get(0))?
            .collect::<std::result::Result<HashSet<_>, _>>()?;
        out
    };
    let valid_agitation_ids: HashSet<&str> = agitation_ids.iter().map(String::as_str).collect();
    let valid_language_ids: HashSet<&str> = language_ids.iter().map(String::as_str).collect();
    let vocabulary = Vocabulary {
        agitations: resolve_merge_chains(&crdt.agitation_merges(), &agitation_ids),
        languages: resolve_merge_chains(&crdt.language_merges(), &language_ids),
    };

    let mut raw_workers = crdt.extract_raw_workers_for_projection(worker_ids);
    raw_workers.retain(|w| !is_reserved_id(&w.id));
    let canonical = |w: &RawWorker| {
        canonicalize_worker(
            w,
            &attributes,
            &answer_merge_map,
            &vocabulary,
            &valid_agitation_ids,
            &valid_language_ids,
        )
    };
    let holds = |w: &RawWorker| {
        let copies = w.merged_as.iter();
        let mut known = copies
            .filter_map(|copy| serde_json::from_str::<RawWorker>(copy).ok())
            .peekable();
        known.peek().is_none() || {
            let now = canonical(w);
            known.any(|copy| canonical(&copy) == now)
        }
    };
    let worker_merge_map = resolve_worker_merges(&raw_workers, holds);

    let mut scope: BTreeSet<String> = worker_ids
        .iter()
        .filter(|id| !is_reserved_id(id))
        .cloned()
        .collect();
    // If a brought-back Worker is merged into another in the document, project that target too.
    for id in worker_ids {
        if let Some(target) = worker_merge_map.get(id) {
            scope.insert(target.clone());
        }
    }
    // Include any Worker merged into `scope` so its stale row or links are cleared.
    for (absorbed, survivor) in &worker_merge_map {
        if scope.contains(survivor) {
            scope.insert(absorbed.clone());
        }
    }
    {
        let mut is_foreign = conn
            .prepare_cached("SELECT 1 FROM workers WHERE id = ?1 AND worksite_id <> ?2")?;
        let mut foreign = Vec::new();
        for id in &scope {
            if is_foreign.exists(params![id, worksite_id])? {
                foreign.push(id.clone());
            }
        }
        for id in foreign {
            scope.remove(&id);
        }
    }

    let mut surviving: Vec<CanonicalWorker> = Vec::new();
    let mut surviving_ids: HashSet<String> = HashSet::new();
    for raw in &raw_workers {
        if !scope.contains(&raw.id)
            || raw.deleted
            || raw.name.is_empty()
            || worker_merge_map.contains_key(&raw.id)
        {
            continue;
        }
        let mut w = raw.clone();
        merge_cycle_absorbed(&mut w, &raw_workers, &worker_merge_map, &attributes);
        surviving_ids.insert(w.id.clone());
        surviving.push(canonical(&w));
    }

    {
        let mut del =
            conn.prepare_cached("DELETE FROM workers WHERE worksite_id = ?1 AND id = ?2")?;
        for id in &scope {
            if !surviving_ids.contains(id) {
                del.execute(params![worksite_id, id])?;
            }
        }
    }
    {
        let mut upsert_worker = conn.prepare_cached(
            "INSERT INTO workers (id, worksite_id, name, email, phone, assessment, notes) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT(id) DO UPDATE SET \
               name = excluded.name, \
               email = excluded.email, \
               phone = excluded.phone, \
               assessment = excluded.assessment, \
               notes = excluded.notes \
             WHERE workers.worksite_id = excluded.worksite_id",
        )?;
        let mut del_val =
            conn.prepare_cached("DELETE FROM worker_attribute_values WHERE worker_id = ?1")?;
        let mut del_ag =
            conn.prepare_cached("DELETE FROM worker_agitations WHERE worker_id = ?1")?;
        let mut del_lang =
            conn.prepare_cached("DELETE FROM worker_languages WHERE worker_id = ?1")?;
        let mut ins_val = conn.prepare_cached(
            "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) VALUES (?1, ?2, ?3)",
        )?;
        let mut ins_ag = conn.prepare_cached(
            "INSERT INTO worker_agitations (worker_id, agitation_id) VALUES (?1, ?2)",
        )?;
        let mut ins_lang = conn.prepare_cached(
            "INSERT INTO worker_languages (worker_id, language_id) VALUES (?1, ?2)",
        )?;
        for w in &surviving {
            let notes_json = serde_json::to_string(&w.notes)?;
            upsert_worker.execute(params![
                w.id,
                worksite_id,
                w.name,
                w.email,
                w.phone,
                w.assessment,
                notes_json
            ])?;
            del_val.execute(params![w.id])?;
            del_ag.execute(params![w.id])?;
            del_lang.execute(params![w.id])?;
            for (attr_id, val) in &w.attributes {
                ins_val.execute(params![w.id, attr_id, serde_json::to_string(val)?])?;
            }
            for ag_id in &w.agitations {
                ins_ag.execute(params![w.id, ag_id])?;
            }
            for lang_id in &w.languages {
                ins_lang.execute(params![w.id, lang_id])?;
            }
        }
    }

    {
        let mut del_rel = conn.prepare_cached(
            "DELETE FROM worker_relationships WHERE worker_a_id = ?1 OR worker_b_id = ?1",
        )?;
        for id in &scope {
            del_rel.execute(params![id])?;
        }
        let mut live =
            conn.prepare_cached("SELECT 1 FROM workers WHERE id = ?1 AND worksite_id = ?2")?;
        let mut ins_rel = conn.prepare_cached(
            "INSERT OR IGNORE INTO worker_relationships (worker_a_id, worker_b_id) VALUES (?1, ?2)",
        )?;
        for (a, b) in crdt.extract_relationships() {
            let ra = worker_merge_map.get(&a).unwrap_or(&a);
            let rb = worker_merge_map.get(&b).unwrap_or(&b);
            if ra == rb || (!scope.contains(ra) && !scope.contains(rb)) {
                continue;
            }
            let a_live = if scope.contains(ra) {
                surviving_ids.contains(ra)
            } else {
                live.exists(params![ra, worksite_id])?
            };
            let b_live = if scope.contains(rb) {
                surviving_ids.contains(rb)
            } else {
                live.exists(params![rb, worksite_id])?
            };
            if !a_live || !b_live {
                continue;
            }
            if ra < rb {
                ins_rel.execute(params![ra, rb])?;
            } else {
                ins_rel.execute(params![rb, ra])?;
            }
        }
    }

    let draft_rows: Vec<(String, String)> = {
        let mut stmt = conn.prepare_cached(
            "SELECT worker_id, payload FROM worker_drafts WHERE worksite_id = ?1",
        )?;
        let out = stmt
            .query_map(params![worksite_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        out
    };
    if !draft_rows.is_empty() {
        let live_workers: HashSet<String> = {
            let mut stmt =
                conn.prepare_cached("SELECT id FROM workers WHERE worksite_id = ?1")?;
            let out = stmt
                .query_map(params![worksite_id], |r| r.get(0))?
                .collect::<std::result::Result<HashSet<_>, _>>()?;
            out
        };
        let surviving_workers: HashSet<&str> = live_workers.iter().map(String::as_str).collect();
        let mut update_stmt = conn.prepare_cached(
            "UPDATE worker_drafts SET payload = ?1 WHERE worksite_id = ?2 AND worker_id = ?3",
        )?;
        for (worker_id, payload) in draft_rows {
            let Ok(mut draft) = serde_json::from_str::<WorkerDraftInput>(&payload) else {
                continue;
            };
            reconcile_draft_update(
                &mut draft.update,
                &attributes,
                &answer_merge_map,
                &vocabulary,
                &worker_merge_map,
                &surviving_workers,
                &valid_agitation_ids,
                &valid_language_ids,
            );
            draft.update.relationships.retain(|id| id != &worker_id);
            if let Some(base) = draft.base.as_mut() {
                reconcile_draft_update(
                    base,
                    &attributes,
                    &answer_merge_map,
                    &vocabulary,
                    &worker_merge_map,
                    &surviving_workers,
                    &valid_agitation_ids,
                    &valid_language_ids,
                );
                base.relationships.retain(|id| id != &worker_id);
            }
            let next_payload = serde_json::to_string(&draft)?;
            if next_payload != payload {
                update_stmt.execute(params![next_payload, worksite_id, worker_id])?;
            }
        }
    }

    Ok(())
}
