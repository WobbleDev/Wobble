//! What the map must never get wrong, on made-up Workers: every Worker gets a dot, dots do not
//! overlap, and a large grouped Worksite still gives a map.

use std::collections::{BTreeMap, BTreeSet};

use wobble_map_engine::model::{
    Assessment, AttributeDef, LayoutConfig, LayoutScene, NetworkGraph, PersonNode, TieEdge,
};
use wobble_map_engine::{dots_stuck, solve_graph_json, solve_layout};

/// `groups` departments of two roles each. Six Workers in seven are tied to the one before them or,
/// now and then, to someone further back, often in another department.
fn graph(workers: usize, groups: usize, crowded_share: usize) -> NetworkGraph {
    let department = |i: usize| {
        // `crowded_share` out of every ten Workers land in the first department.
        if i % 10 < crowded_share {
            0
        } else {
            1 + i % (groups - 1)
        }
    };
    let nodes = (0..workers)
        .map(|i| PersonNode {
            id: format!("w{i:05}"),
            name: format!("Worker {i}"),
            assessment: Assessment::ALL[i % Assessment::ALL.len()],
            languages: vec!["en".to_owned()],
            attributes: BTreeMap::from([
                (
                    "department".to_owned(),
                    Some(format!("Department {}", department(i))),
                ),
                ("role".to_owned(), Some(format!("Role {}", i % 2))),
            ]),
        })
        .collect();
    let edges = (1..workers)
        .filter(|i| i % 7 != 0)
        .map(|i| {
            let other = if i % 11 == 0 { i / 3 } else { i - 1 };
            TieEdge {
                source: format!("w{i:05}"),
                target: format!("w{other:05}"),
                weight: 1.0,
                kind: "coworker".to_owned(),
            }
        })
        .collect();
    NetworkGraph {
        id: "synthetic".to_owned(),
        label: "Synthetic Worksite".to_owned(),
        description: String::new(),
        attribute_defs: ["department", "role"]
            .map(|key| AttributeDef {
                key: key.to_owned(),
                label: key.to_owned(),
                values: Vec::new(),
            })
            .into(),
        default_grouping: Vec::new(),
        nodes,
        edges,
    }
}

/// Solves through the same JSON entry point the app calls.
fn solve(graph: &NetworkGraph, grouping: &[&str]) -> LayoutScene {
    solve_as(graph, grouping, false)
}

fn solve_as(graph: &NetworkGraph, grouping: &[&str], separate_dots: bool) -> LayoutScene {
    let config = LayoutConfig {
        grouping_keys: grouping.iter().map(|&key| key.to_owned()).collect(),
        separate_dots,
        ..LayoutConfig::default()
    };
    let json = solve_graph_json(
        &serde_json::to_string(graph).expect("serialize graph"),
        &serde_json::to_string(&config).expect("serialize config"),
    );
    serde_json::from_str(&json).expect("a map, not an error")
}

fn assert_every_worker_placed(graph: &NetworkGraph, scene: &LayoutScene) {
    let expected: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let placed: BTreeSet<&str> = scene.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(scene.nodes.len(), graph.nodes.len(), "one dot each");
    assert_eq!(placed, expected);
    assert!(scene
        .nodes
        .iter()
        .all(|n| n.x.is_finite() && n.y.is_finite() && n.radius > 0.0));
}

/// Pairs of dots that cover each other, found here rather than taken from the engine's own count.
fn overlapping_pairs(scene: &LayoutScene) -> usize {
    let mut nodes: Vec<_> = scene.nodes.iter().collect();
    nodes.sort_by(|a, b| a.x.total_cmp(&b.x));
    let widest = nodes.iter().map(|n| n.radius).fold(0.0, f32::max);
    let mut pairs = 0;
    for (i, a) in nodes.iter().enumerate() {
        for b in &nodes[i + 1..] {
            if b.x - a.x > a.radius + widest {
                break;
            }
            // A hundredth of a unit of rounding is not an overlap.
            if (b.x - a.x).hypot(b.y - a.y) + 0.01 < a.radius + b.radius {
                pairs += 1;
            }
        }
    }
    pairs
}

const MODES: [&[&str]; 3] = [&[], &["department"], &["department", "role"]];

#[test]
fn five_thousand_workers_give_a_map() {
    let graph = graph(5_000, 12, 3);
    let scene = solve(&graph, &[]);
    assert_every_worker_placed(&graph, &scene);
    assert_eq!(overlapping_pairs(&scene), 0);
}

#[test]
fn every_worker_gets_a_dot() {
    let mut graph = graph(120, 6, 1);
    // No answer to the Grouping question, and no ties.
    graph.nodes[0]
        .attributes
        .insert("department".to_owned(), None);
    graph.nodes[1].attributes.clear();
    for grouping in MODES {
        assert_every_worker_placed(&graph, &solve(&graph, grouping));
    }
}

#[test]
fn crowded_groups_have_no_overlapping_dots() {
    // Seven Workers in ten are in one department.
    let graph = graph(400, 5, 7);
    for grouping in MODES {
        let scene = solve(&graph, grouping);
        assert_every_worker_placed(&graph, &scene);
        assert_eq!(overlapping_pairs(&scene), 0, "grouped by {grouping:?}");
    }
}

#[test]
fn five_thousand_grouped_workers_give_a_map() {
    let graph = graph(5_000, 12, 3);
    for grouping in &MODES[1..] {
        // The app asks for this once every plan has failed.
        let scene = solve_as(&graph, grouping, true);
        assert_every_worker_placed(&graph, &scene);
        assert_eq!(overlapping_pairs(&scene), 0, "grouped by {grouping:?}");
        assert_eq!(scene.telemetry.node_overlaps, 0, "grouped by {grouping:?}");
        assert_eq!(scene.telemetry.members_outside_hull, 0);
        assert_eq!(scene.telemetry.foreign_in_hull, 0);
    }
}

/// The app skips a plan's first solve when `dots_stuck` says so, so it must never be wrong.
#[test]
fn stuck_dots_are_still_covered_in_the_finished_map() {
    let graph = graph(1_000, 12, 3);
    for composition in 0..3 {
        let config = LayoutConfig {
            grouping_keys: vec!["department".to_owned(), "role".to_owned()],
            composition,
            ..LayoutConfig::default()
        };
        assert!(dots_stuck(&graph, &config));
        assert!(overlapping_pairs(&solve_layout(&graph, &config)) > 0);
    }
}
