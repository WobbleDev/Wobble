//! Temporary social neighborhoods for Free layout. Only adjacency enters the
//! calculation. Worksite categories and assessment stay outside this module.
use std::collections::{BTreeMap, HashSet};
type Links = Vec<(usize, f32, usize)>;

pub(crate) struct Structure {
    pub groups: Vec<usize>,
    pub overlap: Vec<f32>,
}

pub(crate) fn infer(adj: &[Links], components: &[usize], edges: usize) -> Structure {
    let contacts: Vec<HashSet<_>> = adj
        .iter()
        .map(|ns| ns.iter().map(|e| e.0).collect())
        .collect();
    let mut overlap = vec![0.; edges];
    // Intersect the smaller contact list. A hub with many unrelated leaves
    // should not generate every pair of leaves as a candidate relationship.
    for (i, ns) in adj.iter().enumerate() {
        for &(j, _, e) in ns {
            if j <= i {
                continue;
            }
            let a = &contacts[i];
            let b = &contacts[j];
            let denom = ((a.len() - 1) as f32 * (b.len() - 1) as f32).sqrt();
            if denom > 0. {
                overlap[e] = a.intersection(b).count() as f32 / denom;
            }
        }
    }
    let degree: Vec<f32> = adj
        .iter()
        .map(|ns| ns.iter().map(|e| 1. + 2. * overlap[e.2]).sum())
        .collect();
    let mut total = vec![0_f32; adj.len()];
    for (i, &c) in components.iter().enumerate() {
        total[c] += degree[i];
    }
    let mut groups: Vec<_> = (0..adj.len()).collect();
    let mut volume = degree.clone();
    // Local modularity moves, then whole-neighborhood merges. Bound the
    // resolution on large components so small crews don't disappear.
    for pass in 0..14 {
        let mut changed = false;
        for k in 0..adj.len() {
            let i = if pass % 2 == 0 { k } else { adj.len() - 1 - k };
            if adj[i].is_empty() {
                continue;
            }
            let old = groups[i];
            let mut votes = BTreeMap::new();
            for &(j, _, e) in &adj[i] {
                *votes.entry(groups[j]).or_insert(0.) += 1. + 2. * overlap[e];
            }
            volume[old] -= degree[i];
            let scale = degree[i] / total[components[i]].min(1600.);
            let mut best = old;
            let mut score = votes.get(&old).copied().unwrap_or(0.) - scale * volume[old];
            for (label, weight) in votes {
                let gain = weight - scale * volume[label];
                if gain > score + 1e-5 {
                    best = label;
                    score = gain;
                }
            }
            groups[i] = best;
            volume[best] += degree[i];
            changed |= best != old;
        }
        if !changed {
            break;
        }
    }
    let mut members = vec![Vec::new(); adj.len()];
    for (i, &g) in groups.iter().enumerate() {
        members[g].push(i);
    }
    for _ in 0..4 {
        let mut changed = false;
        for g in 0..members.len() {
            let Some(&first) = members[g].first() else {
                continue;
            };
            let mut votes = BTreeMap::new();
            for &i in &members[g] {
                for &(j, _, e) in &adj[i] {
                    if groups[j] != g {
                        *votes.entry(groups[j]).or_insert(0.) += 1. + 2. * overlap[e];
                    }
                }
            }
            let mut best = g;
            let mut score = 0.;
            for (other, weight) in votes {
                let gain = weight - volume[g] * volume[other] / total[components[first]].min(1600.);
                if gain > score + 1e-5 {
                    best = other;
                    score = gain;
                }
            }
            if best != g {
                for i in std::mem::take(&mut members[g]) {
                    groups[i] = best;
                    members[best].push(i);
                }
                volume[best] += volume[g];
                volume[g] = 0.;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // A local move can split the remaining members. Keep each connected
    // piece separate and give pendant workers their neighbor's placement.
    for (i, ns) in adj.iter().enumerate() {
        if ns.len() == 1 {
            groups[i] = groups[ns[0].0];
        }
    }
    let mut labels = vec![usize::MAX; adj.len()];
    for start in 0..adj.len() {
        if labels[start] != usize::MAX {
            continue;
        }
        labels[start] = start;
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            for &(j, _, _) in &adj[i] {
                if labels[j] == usize::MAX && groups[i] == groups[j] {
                    labels[j] = start;
                    stack.push(j);
                }
            }
        }
    }
    Structure {
        groups: labels,
        overlap,
    }
}

// On the graph of neighborhoods, compare observed connections with the
// expected count given each side's outward traffic. Never merge across
// a lone tie. A connected component can have no larger-scale structure.
pub(crate) fn regions(adj: &[Links]) -> Vec<usize> {
    let n = adj.len();
    let mut labels: Vec<_> = (0..n).collect();
    if n < 6 {
        return labels;
    }
    let mut volume: Vec<f32> = adj.iter().map(|ns| ns.iter().map(|e| e.1).sum()).collect();
    let total = volume.iter().sum::<f32>().max(1.);
    let mut members: Vec<_> = (0..n).map(|i| vec![i]).collect();
    // Mutual best matches keep a high-degree neighborhood from absorbing
    // every nearby group just because it was processed first.
    for _ in 0..8 {
        let mut best: Vec<_> = (0..n).collect();
        for g in 0..n {
            let mut counts = BTreeMap::new();
            for &i in &members[g] {
                for &(j, w, _) in &adj[i] {
                    if labels[j] != g {
                        *counts.entry(labels[j]).or_insert(0.) += w;
                    }
                }
            }
            let mut score = 0.;
            for (h, count) in counts {
                let expected = volume[g] * volume[h] / total;
                let gain = (count - expected) / count.sqrt();
                if count >= 2. && gain > score {
                    best[g] = h;
                    score = gain;
                }
            }
        }
        let mut changed = false;
        for g in 0..n {
            let h = best[g];
            if h <= g || best[h] != g {
                continue;
            }
            for i in std::mem::take(&mut members[h]) {
                labels[i] = g;
                members[g].push(i);
            }
            volume[g] += volume[h];
            changed = true;
        }
        if !changed {
            break;
        }
    }
    labels
}
