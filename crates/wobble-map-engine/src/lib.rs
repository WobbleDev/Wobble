mod clearance;
mod composition;
mod free;
pub mod hulls;
pub mod labels;
pub mod layout;
pub mod model;
mod neighborhoods;
pub mod routing;
mod separate;

use model::{
    HullContour, LabelAlign, LayoutConfig, LayoutScene, NetworkGraph, PlacedLabel, PositionedNode,
    Telemetry,
};
use std::collections::{BTreeMap, BTreeSet};

/// Runs the complete archival cartography pipeline:
/// 1. Spectral-Stress Free Layout OR Coastal-Bridge Grouped/Sub-grouped Layout
/// 2. Smooth-Min SDF Paper Well Hulls (with concentric parent/sub-group nesting)
/// 3. Vignelli Zero-Twist Parallel Bridge Channels + Gentle Obstacle-Clearing Ties
/// 4. Bridge-Aware Region Header Optimization + Editorial Radial Node Labeling
pub fn solve_layout(graph: &NetworkGraph, config: &LayoutConfig) -> LayoutScene {
    #[cfg(not(target_arch = "wasm32"))]
    let t0 = std::time::Instant::now();

    let mut ctx = place(graph, config);
    #[cfg(not(target_arch = "wasm32"))]
    let t1 = std::time::Instant::now();

    let mut hulls = hulls::build_hulls(&ctx.nodes, config, ctx.floorplan.as_ref()).hulls;
    let guide_rings = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    let t2 = std::time::Instant::now();

    let routed = routing::route_edges(
        graph,
        &mut ctx.nodes,
        &ctx.id_to_idx,
        &hulls,
        ctx.floorplan.as_ref(),
        config.lane_spacing,
    );
    clearance::marks::measure(&mut ctx.nodes, ctx.floorplan.as_ref(), &routed.edges);
    // Anchor headings against the refined worker positions.
    hulls = hulls::build_hulls(&ctx.nodes, config, ctx.floorplan.as_ref()).hulls;
    #[cfg(not(target_arch = "wasm32"))]
    let t3 = std::time::Instant::now();

    let mut profile = ctx.profile;
    if routed.used_concourses {
        profile
            .adaptations
            .push("Architectural Concourse Bridges".to_owned());
    }

    let prelim_bounds = compute_scene_bounds(&ctx.nodes, &hulls, &routed.edges);
    let fit_zoom = compute_fit_zoom(prelim_bounds);

    let placed = labels::place_labels(
        &ctx.nodes,
        &hulls,
        &routed.edges,
        fit_zoom,
        profile.unassessed_ratio,
        ctx.floorplan
            .as_ref()
            .map(|fp| fp.node_dock_side.as_slice()),
    );
    #[cfg(not(target_arch = "wasm32"))]
    let t4 = std::time::Instant::now();

    let bounds = compute_scene_bounds(&ctx.nodes, &hulls, &routed.edges);
    let (members_outside_hull, foreign_in_hull) = audit_hull_containment(&ctx.nodes, &hulls);
    let l2_sibling_overlap = compute_l2_sibling_overlap(&hulls);
    let p50_spacing_ratio = compute_p50_spacing_ratio(&ctx.nodes);
    let (label_ov_fit, top_hubs_labeled, top_hubs_total) =
        audit_labels_at_zoom(&ctx.nodes, &placed.labels, fit_zoom);
    let reached_count = ctx
        .nodes
        .iter()
        .filter(|n| matches!(n.organizer_hops, Some(0) | Some(1)))
        .count();

    #[cfg(not(target_arch = "wasm32"))]
    let (solve_ms, stage_ms) = (
        t4.duration_since(t0).as_secs_f64() * 1000.0,
        [
            t1.duration_since(t0).as_secs_f64() * 1000.0,
            t2.duration_since(t1).as_secs_f64() * 1000.0,
            t3.duration_since(t2).as_secs_f64() * 1000.0,
            t4.duration_since(t3).as_secs_f64() * 1000.0,
        ],
    );
    #[cfg(target_arch = "wasm32")]
    let (solve_ms, stage_ms) = (0.0, [0.0; 4]);

    let telemetry = Telemetry {
        dataset: graph.id.clone(),
        solve_ms,
        node_count: ctx.nodes.len(),
        edge_count: routed.edges.len(),
        cross_group_edges: routed.cross_group_edges,
        hull_count: hulls.len(),
        node_overlaps: layout::count_overlaps(
            &ctx.nodes.iter().map(|n| [n.x, n.y]).collect::<Vec<_>>(),
            &ctx.nodes.iter().map(|n| n.radius).collect::<Vec<_>>(),
        ),
        label_overlaps: placed.label_overlaps,
        edge_crossings: routed.edge_crossings,
        intra_crossings: routed.intra_crossings,
        inter_crossings: routed.inter_crossings,
        min_crossing_angle_deg: routed.min_crossing_angle_deg,
        fit_zoom,
        members_outside_hull,
        foreign_in_hull,
        l2_sibling_overlap,
        p50_spacing_ratio,
        label_ov_fit,
        top_hubs_labeled,
        top_hubs_total,
        reached_count,
        stage_ms,
    };

    LayoutScene {
        dataset: graph.id.clone(),
        config: config.clone(),
        bounds,
        nodes: ctx.nodes,
        hulls,
        guide_rings,
        edges: routed.edges,
        concourses: routed.concourses,
        labels: placed.labels,
        profile,
        telemetry,
    }
}

/// Where the dots stand before the ties are routed.
fn place(graph: &NetworkGraph, config: &LayoutConfig) -> layout::LayoutContext {
    let mut ctx = layout::run_layout(graph, config);
    composition::improve(&mut ctx, config.composition);
    clearance::marks::reserve(&mut ctx.nodes, ctx.floorplan.as_ref());
    ctx
}

/// Whether this plan is bound to leave dots covering each other. Routing never moves a docked or
/// isolated dot, so two of them that overlap after placement still overlap in the finished scene.
pub fn dots_stuck(graph: &NetworkGraph, config: &LayoutConfig) -> bool {
    let (pos, radii): (Vec<_>, Vec<_>) = place(graph, config)
        .nodes
        .iter()
        .filter(|n| n.is_pier_docked || n.is_isolated_component)
        .map(|n| ([n.x, n.y], n.radius))
        .unzip();
    layout::count_overlaps(&pos, &radii) > 0
}

pub(crate) fn compute_scene_bounds(
    nodes: &[PositionedNode],
    hulls: &[HullContour],
    edges: &[model::RoutedEdge],
) -> [f32; 4] {
    if nodes.is_empty() {
        return [-100.0, -100.0, 100.0, 100.0];
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for n in nodes {
        min_x = min_x.min(n.x - n.radius - 28.0);
        min_y = min_y.min(n.y - n.radius - 28.0);
        max_x = max_x.max(n.x + n.radius + 28.0);
        max_y = max_y.max(n.y + n.radius + 28.0);
    }
    for h in hulls {
        for p in &h.polygon {
            min_x = min_x.min(p[0]);
            min_y = min_y.min(p[1]);
            max_x = max_x.max(p[0]);
            max_y = max_y.max(p[1]);
        }
        if !h.is_community {
            min_y = min_y.min(h.label_anchor[1] - 18.0);
            max_y = max_y.max(h.label_anchor[1] + 18.0);
        }
    }
    for e in edges {
        for p in &e.points {
            min_x = min_x.min(p[0] - 12.0);
            min_y = min_y.min(p[1] - 12.0);
            max_x = max_x.max(p[0] + 12.0);
            max_y = max_y.max(p[1] + 12.0);
        }
    }
    [min_x, min_y, max_x, max_y]
}

fn compute_fit_zoom(bounds: [f32; 4]) -> f32 {
    let bw = (bounds[2] - bounds[0]).max(80.0);
    let bh = (bounds[3] - bounds[1]).max(80.0);
    let avail_w = 1140.0f32;
    let avail_h = 640.0f32;
    (avail_w / bw).min(avail_h / bh).min(1.75)
}

fn poly_aabb(poly: &[[f32; 2]]) -> [f32; 4] {
    let mut b = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for &p in poly {
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    b
}

fn audit_hull_containment(nodes: &[PositionedNode], hulls: &[HullContour]) -> (usize, usize) {
    let mut members_out = 0usize;
    let mut foreign_in = 0usize;

    for hull in hulls
        .iter()
        .filter(|h| h.depth == 0 && !h.is_community && !h.is_isolate_shelf)
    {
        let member_set: BTreeSet<&str> = hull.member_ids.iter().map(String::as_str).collect();
        let aabb = poly_aabb(&hull.polygon);

        for node in nodes {
            if member_set.contains(node.id.as_str()) {
                if !hulls::point_in_polygon([node.x, node.y], &hull.polygon) {
                    members_out += 1;
                }
            } else if node.x >= aabb[0]
                && node.x <= aabb[2]
                && node.y >= aabb[1]
                && node.y <= aabb[3]
                && hulls::point_in_polygon([node.x, node.y], &hull.polygon)
            {
                foreign_in += 1;
            }
        }
    }

    (members_out, foreign_in)
}

fn compute_l2_sibling_overlap(hulls: &[HullContour]) -> f32 {
    let mut by_parent: BTreeMap<&str, Vec<&HullContour>> = BTreeMap::new();
    for h in hulls.iter().filter(|h| h.depth == 1) {
        if let Some(pid) = h.parent_id.as_deref() {
            by_parent.entry(pid).or_default().push(h);
        }
    }

    let mut ratio_sum = 0.0f32;
    let mut pair_cnt = 0usize;

    for siblings in by_parent.values() {
        for i in 0..siblings.len() {
            let ha = siblings[i];
            let ba = poly_aabb(&ha.polygon);
            for hb in siblings.iter().skip(i + 1) {
                pair_cnt += 1;
                let bb = poly_aabb(&hb.polygon);
                let ix0 = ba[0].max(bb[0]);
                let iy0 = ba[1].max(bb[1]);
                let ix1 = ba[2].min(bb[2]);
                let iy1 = ba[3].min(bb[3]);
                if ix1 <= ix0 || iy1 <= iy0 {
                    continue;
                }
                let grid_n = 12usize;
                let dx = (ix1 - ix0) / grid_n as f32;
                let dy = (iy1 - iy0) / grid_n as f32;
                let mut hits = 0usize;
                for gx in 0..grid_n {
                    let x = ix0 + (gx as f32 + 0.5) * dx;
                    for gy in 0..grid_n {
                        let y = iy0 + (gy as f32 + 0.5) * dy;
                        if hulls::point_in_polygon([x, y], &ha.polygon)
                            && hulls::point_in_polygon([x, y], &hb.polygon)
                        {
                            hits += 1;
                        }
                    }
                }
                let inter_area =
                    (hits as f32 / (grid_n * grid_n) as f32) * (ix1 - ix0) * (iy1 - iy0);
                let min_area = ha.area.min(hb.area).max(1.0);
                ratio_sum += (inter_area / min_area).clamp(0.0, 1.0);
            }
        }
    }

    if pair_cnt == 0 {
        0.0
    } else {
        ratio_sum / pair_cnt as f32
    }
}

fn compute_p50_spacing_ratio(nodes: &[PositionedNode]) -> f32 {
    let n = nodes.len();
    if n <= 1 {
        return 0.0;
    }
    let mut ratios = Vec::with_capacity(n.min(400));
    let stride = (n / 300).max(1);
    for i in (0..n).step_by(stride) {
        let a = &nodes[i];
        let mut best = f32::INFINITY;
        for (j, b) in nodes.iter().enumerate() {
            if i == j {
                continue;
            }
            let d = (b.x - a.x).hypot(b.y - a.y);
            let gap = d - a.radius - b.radius;
            let ratio = gap / (a.radius + b.radius).max(1.0);
            if ratio < best {
                best = ratio;
            }
        }
        if best.is_finite() {
            ratios.push(best);
        }
    }
    ratios.sort_by(f32::total_cmp);
    ratios[ratios.len() / 2]
}

fn audit_labels_at_zoom(
    nodes: &[PositionedNode],
    placed: &[PlacedLabel],
    zoom: f32,
) -> (usize, usize, usize) {
    let inv_z = 1.0 / zoom.max(0.05);
    let mut rects: Vec<[f32; 4]> = Vec::new();
    let mut visible_ids: BTreeSet<&str> = BTreeSet::new();

    for lbl in placed {
        if lbl.z_appear > 0.01 && zoom < lbl.z_appear {
            continue;
        }
        visible_ids.insert(lbl.node_id.as_str());
        let w = lbl.width * inv_z;
        let h = lbl.height * inv_z;
        let (x0, x1) = match lbl.align {
            LabelAlign::Left => (lbl.x, lbl.x + w),
            LabelAlign::Right => (lbl.x - w, lbl.x),
            LabelAlign::Center => (lbl.x - w * 0.5, lbl.x + w * 0.5),
        };
        rects.push([x0, lbl.y - h * 0.5, x1, lbl.y + h * 0.5]);
    }

    let mut ov = 0usize;
    for i in 0..rects.len() {
        let a = rects[i];
        for b in rects.iter().skip(i + 1) {
            if a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1] {
                ov += 1;
            }
        }
    }

    let mut ranked: Vec<&PositionedNode> = nodes.iter().collect();
    ranked.sort_by(|a, b| {
        b.degree
            .cmp(&a.degree)
            .then_with(|| b.betweenness.total_cmp(&a.betweenness))
            .then_with(|| a.id.cmp(&b.id))
    });
    let top_total = ranked.len().min(5);
    let top_labeled = ranked
        .iter()
        .take(top_total)
        .filter(|n| visible_ids.contains(n.id.as_str()))
        .count();

    (ov, top_labeled, top_total)
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub fn solve_graph_json(graph_json: &str, config_json: &str) -> String {
    let Ok(graph) = serde_json::from_str::<NetworkGraph>(graph_json) else {
        return r#"{"error":"invalid_graph_json"}"#.to_owned();
    };
    let config: LayoutConfig = serde_json::from_str(config_json).unwrap_or_else(|_| LayoutConfig {
        grouping_keys: graph.default_grouping.clone(),
        ..LayoutConfig::default()
    });
    let scene = solve_layout(&graph, &config);
    serde_json::to_string(&scene).unwrap_or_else(|_| r#"{"error":"serialize_failed"}"#.to_owned())
}

/// `dots_stuck` for the app. Anything it cannot read is left for the solve to report.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub fn dots_stuck_json(graph_json: &str, config_json: &str) -> bool {
    let graph = serde_json::from_str::<NetworkGraph>(graph_json);
    let config = serde_json::from_str::<LayoutConfig>(config_json);
    matches!((graph, config), (Ok(g), Ok(c)) if dots_stuck(&g, &c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Assessment, AttributeDef, PersonNode, TieEdge};

    fn synthetic_graph() -> NetworkGraph {
        let specs: [(&str, &str, &str, Assessment); 18] = [
            ("w01", "Operations", "Lead", Assessment::Leader),
            ("w02", "Operations", "Lead", Assessment::Activist),
            ("w03", "Operations", "Crew", Assessment::Supporter),
            ("w04", "Operations", "Crew", Assessment::Supporter),
            ("w05", "Operations", "Crew", Assessment::Disengaged),
            ("w06", "Operations", "Crew", Assessment::Unassessed),
            ("w07", "Logistics", "Lead", Assessment::Leader),
            ("w08", "Logistics", "Lead", Assessment::Supporter),
            ("w09", "Logistics", "Crew", Assessment::Activist),
            ("w10", "Logistics", "Crew", Assessment::Supporter),
            ("w11", "Logistics", "Crew", Assessment::Hostile),
            ("w12", "Logistics", "Crew", Assessment::Unassessed),
            ("w13", "Service", "Lead", Assessment::Leader),
            ("w14", "Service", "Lead", Assessment::Disengaged),
            ("w15", "Service", "Crew", Assessment::Activist),
            ("w16", "Service", "Crew", Assessment::Supporter),
            ("w17", "Service", "Crew", Assessment::Unassessed),
            ("w18", "Service", "Crew", Assessment::Unassessed),
        ];

        let nodes = specs
            .iter()
            .enumerate()
            .map(|(i, &(id, dept, role, assessment))| PersonNode {
                id: id.to_owned(),
                name: format!("Worker {}", i + 1),
                assessment,
                languages: vec!["en".to_owned()],
                attributes: BTreeMap::from([
                    ("department".to_owned(), Some(dept.to_owned())),
                    ("role".to_owned(), Some(role.to_owned())),
                ]),
            })
            .collect();

        // Intra-group, cross-subgroup, and cross-group ties; w18 intentionally isolated.
        let edge_pairs: [(&str, &str, f32); 20] = [
            ("w01", "w02", 1.0),
            ("w01", "w03", 1.0),
            ("w01", "w04", 0.8),
            ("w02", "w05", 0.7),
            ("w03", "w06", 0.6),
            ("w07", "w08", 1.0),
            ("w07", "w09", 1.0),
            ("w08", "w10", 0.8),
            ("w09", "w11", 0.5),
            ("w10", "w12", 0.7),
            ("w13", "w14", 1.0),
            ("w13", "w15", 0.9),
            ("w14", "w16", 0.8),
            ("w15", "w17", 0.6),
            ("w01", "w07", 0.9),
            ("w02", "w09", 0.7),
            ("w07", "w13", 0.8),
            ("w03", "w15", 0.6),
            ("w04", "w10", 0.5),
            ("w08", "w14", 0.6),
        ];

        let edges = edge_pairs
            .iter()
            .map(|&(source, target, weight)| TieEdge {
                source: source.to_owned(),
                target: target.to_owned(),
                weight,
                kind: "coworker".to_owned(),
            })
            .collect();

        NetworkGraph {
            id: "synthetic_worksite".to_owned(),
            label: "Synthetic Worksite".to_owned(),
            description: "Synthetic fixture covering Free, Grouped, and Sub-grouped modes"
                .to_owned(),
            attribute_defs: vec![
                AttributeDef {
                    key: "department".to_owned(),
                    label: "Department".to_owned(),
                    values: vec![
                        "Operations".to_owned(),
                        "Logistics".to_owned(),
                        "Service".to_owned(),
                    ],
                },
                AttributeDef {
                    key: "role".to_owned(),
                    label: "Role".to_owned(),
                    values: vec!["Lead".to_owned(), "Crew".to_owned()],
                },
            ],
            default_grouping: vec!["department".to_owned(), "role".to_owned()],
            nodes,
            edges,
        }
    }

    #[test]
    fn solve_layout_all_three_modes_are_clean_and_deterministic() {
        let graph = synthetic_graph();
        let modes: [(&str, Vec<&str>); 3] = [
            ("free", vec![]),
            ("grouped", vec!["department"]),
            ("subgrouped", vec!["department", "role"]),
        ];

        for (label, keys) in modes {
            let cfg = LayoutConfig {
                grouping_keys: keys.into_iter().map(str::to_owned).collect(),
                ..LayoutConfig::default()
            };
            let s1 = solve_layout(&graph, &cfg);
            let s2 = solve_layout(&graph, &cfg);

            assert_eq!(s1.nodes.len(), graph.nodes.len(), "node count on {label}");
            for (a, b) in s1.nodes.iter().zip(s2.nodes.iter()) {
                assert_eq!(a.id, b.id, "determinism id failed on {label}");
                assert_eq!(a.x, b.x, "determinism x failed on {label}");
                assert_eq!(a.y, b.y, "determinism y failed on {label}");
            }
            assert_eq!(s1.telemetry.node_overlaps, 0, "node overlap on {label}");
            assert_eq!(s1.telemetry.label_overlaps, 0, "label overlap on {label}");
            assert_eq!(
                s1.telemetry.members_outside_hull, 0,
                "member outside hull on {label}"
            );
            assert_eq!(
                s1.telemetry.foreign_in_hull, 0,
                "foreign inside hull on {label}"
            );
        }
    }

    #[test]
    fn solve_graph_json_is_deterministic_and_validates_input() {
        let graph = synthetic_graph();
        let graph_json = serde_json::to_string(&graph).expect("serialize graph");

        for keys in [vec![], vec!["department"], vec!["department", "role"]] {
            let cfg = LayoutConfig {
                grouping_keys: keys.into_iter().map(str::to_owned).collect(),
                ..LayoutConfig::default()
            };
            let cfg_json = serde_json::to_string(&cfg).expect("serialize config");

            let out1 = solve_graph_json(&graph_json, &cfg_json);
            let out2 = solve_graph_json(&graph_json, &cfg_json);
            let s1: LayoutScene = serde_json::from_str(&out1).expect("parse scene 1");
            let s2: LayoutScene = serde_json::from_str(&out2).expect("parse scene 2");

            assert_eq!(s1.nodes.len(), graph.nodes.len());
            for (a, b) in s1.nodes.iter().zip(s2.nodes.iter()) {
                assert_eq!(a.x, b.x);
                assert_eq!(a.y, b.y);
            }
            assert_eq!(s1.telemetry.node_overlaps, 0);
            assert_eq!(s1.telemetry.label_overlaps, 0);
            assert_eq!(s1.telemetry.members_outside_hull, 0);
            assert_eq!(s1.telemetry.foreign_in_hull, 0);
        }

        assert_eq!(
            solve_graph_json("{not valid json", "{}"),
            r#"{"error":"invalid_graph_json"}"#
        );
    }
}
