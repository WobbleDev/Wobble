use crate::model::{
    dot_radius_for_degree, Assessment, LayoutConfig, NetworkGraph, PositionedNode, WorksiteProfile,
};
use crate::separate::separate;
use std::collections::{BTreeMap, HashMap, VecDeque};

/// Exact axis-aligned architectural plate rectangle `[x0, y0, x1, y1]`.
#[derive(Debug, Clone, Copy)]
pub struct PlateRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl PlateRect {
    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }
    pub fn cx(&self) -> f32 {
        (self.x0 + self.x1) * 0.5
    }
    pub fn cy(&self) -> f32 {
        (self.y0 + self.y1) * 0.5
    }
}

/// Exact floorplan geometry passed to `hulls.rs` and `routing.rs` (VCG-Sifted VLSI Channel Router).
#[derive(Debug, Clone)]
pub struct FloorplanMeta {
    pub l0_rects: BTreeMap<String, PlateRect>,
    pub l1_rects: BTreeMap<String, PlateRect>,
    /// Outer campus bounding frame `[x0, y0, x1, y1]`.
    pub campus_rect: PlateRect,
    /// Open canal sides per top-level hull id: `[North, South, West, East]`.
    pub l0_canal_sides: BTreeMap<String, [bool; 4]>,
    /// Shared central horizontal canal Y-band (if 2-row campus exists).
    pub main_h_canal: Option<[f32; 2]>,
    /// Named vertical canal X-bands (e.g. central vertical divider or column gutters).
    pub v_canal_bands: Vec<[f32; 2]>,
    /// Named horizontal canal Y-bands (e.g. left stack divider or main row gutter).
    pub h_canal_bands: Vec<[f32; 2]>,
    /// Per-node docked waterfront side (`0=North, 1=South, 2=West, 3=East`) if bridge-docked.
    pub node_dock_side: Vec<Option<u8>>,
}

pub struct LayoutContext {
    pub nodes: Vec<PositionedNode>,
    pub id_to_idx: BTreeMap<String, usize>,
    pub adj: Vec<Vec<(usize, f32, usize)>>,
    pub territory_order: Vec<String>,
    pub floorplan: Option<FloorplanMeta>,
    pub profile: WorksiteProfile,
}

pub fn run_layout(graph: &NetworkGraph, config: &LayoutConfig) -> LayoutContext {
    let n = graph.nodes.len();
    let mut id_to_idx = BTreeMap::new();
    for (i, node) in graph.nodes.iter().enumerate() {
        id_to_idx.insert(node.id.clone(), i);
    }

    let mut adj: Vec<Vec<(usize, f32, usize)>> = vec![Vec::new(); n];
    let mut weighted_degree = vec![0.0f32; n];
    let mut edges_uv: Vec<(usize, usize, f32)> = Vec::with_capacity(graph.edges.len());
    for (e_idx, edge) in graph.edges.iter().enumerate() {
        if let (Some(&u), Some(&v)) = (id_to_idx.get(&edge.source), id_to_idx.get(&edge.target)) {
            if u != v {
                let w = edge.weight.max(0.05);
                adj[u].push((v, w, e_idx));
                adj[v].push((u, w, e_idx));
                weighted_degree[u] += w;
                weighted_degree[v] += w;
                edges_uv.push((u, v, w));
            }
        }
    }

    let betweenness = compute_betweenness(n, &adj);
    let organizer_hops = compute_organizer_hops(&graph.nodes, &adj);
    let (components, _) = find_connected_components(n, &adj);
    let mut group_paths: Vec<Vec<Option<String>>> = Vec::with_capacity(n);
    let mut top_group: Vec<Option<String>> = Vec::with_capacity(n);
    let mut sub_group: Vec<Option<String>> = Vec::with_capacity(n);
    for node in &graph.nodes {
        let mut path = Vec::with_capacity(config.grouping_keys.len());
        for key in &config.grouping_keys {
            let val = node.attributes.get(key).and_then(|opt| opt.clone());
            path.push(val);
        }
        top_group.push(path.first().and_then(|v| v.clone()));
        sub_group.push(path.get(1).and_then(|v| v.clone()));
        group_paths.push(path);
    }

    let territory_order = build_territory_order(graph, config, &top_group);
    let structure = territory_order
        .is_empty()
        .then(|| crate::neighborhoods::infer(&adj, &components, graph.edges.len()));
    let community_id = structure
        .as_ref()
        .map(|s| s.groups.clone())
        .unwrap_or_else(|| detect_communities(n, &adj));

    let radii: Vec<f32> = (0..n)
        .map(|u| dot_radius_for_degree(adj[u].len(), n))
        .collect();

    let max_deg = adj.iter().map(|a| a.len() as f32).fold(1.0f32, f32::max);
    let max_btw = betweenness.iter().copied().fold(0.001f32, f32::max);
    let pull_scores: Vec<f32> = (0..n)
        .map(|u| {
            let d = adj[u].len() as f32 / max_deg;
            let b = betweenness[u] / max_btw;
            (0.55 * d + 0.45 * b).clamp(0.0, 1.0)
        })
        .collect();

    let mut cross_group_degree = vec![0usize; n];
    let mut cross_hull_ratio = vec![0.0f32; n];
    let mut is_bridge = vec![false; n];
    for u in 0..n {
        if config.grouping_keys.is_empty() {
            let my_c = community_id[u];
            let mut cross = 0usize;
            for &(v, _, _) in &adj[u] {
                if community_id[v] != my_c {
                    cross += 1;
                }
            }
            cross_group_degree[u] = cross;
            let deg = adj[u].len();
            cross_hull_ratio[u] = if deg > 0 {
                cross as f32 / deg as f32
            } else {
                0.0
            };
            is_bridge[u] = cross >= 2 || (cross >= 1 && betweenness[u] >= 0.08);
        } else {
            let my_top = top_group[u].as_deref();
            let mut cross = 0usize;
            let mut cross_w = 0.0f32;
            for &(v, w, _) in &adj[u] {
                if top_group[v].as_deref() != my_top {
                    cross += 1;
                    cross_w += w;
                }
            }
            cross_group_degree[u] = cross;
            cross_hull_ratio[u] = if weighted_degree[u] > 0.0 {
                (cross_w / weighted_degree[u]).clamp(0.0, 1.0)
            } else {
                0.0
            };
            is_bridge[u] = cross >= 1;
        }
    }

    let mut is_isolated_component = vec![false; n];
    let mut is_pier_docked = vec![false; n];

    // Diagnose worksite characteristics BEFORE laying out a single node!
    let scale_regime = if n <= 45 {
        "micro"
    } else if n <= 160 {
        "atelier"
    } else if n <= 550 {
        "campus"
    } else {
        "metropolis"
    };
    let mut dept_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for g in top_group.iter().flatten() {
        *dept_counts.entry(g.as_str()).or_insert(0) += 1;
    }
    let skew_ratio = if dept_counts.len() >= 2 {
        let max_c = *dept_counts.values().max().unwrap_or(&1) as f32;
        let min_c = (*dept_counts.values().min().unwrap_or(&1)).max(1) as f32;
        max_c / min_c
    } else {
        1.0
    };
    let cross_edge_cnt = if territory_order.is_empty() {
        edges_uv
            .iter()
            .filter(|&&(u, v, _)| community_id[u] != community_id[v])
            .count()
    } else {
        edges_uv
            .iter()
            .filter(|&&(u, v, _)| {
                top_group[u] != top_group[v] && top_group[u].is_some() && top_group[v].is_some()
            })
            .count()
    };
    let bridge_ratio = cross_edge_cnt as f32 / (edges_uv.len().max(1) as f32);
    let deg0_cnt = adj.iter().filter(|a| a.is_empty()).count();
    let isolate_ratio = deg0_cnt as f32 / (n.max(1) as f32);
    let unassessed_cnt = graph
        .nodes
        .iter()
        .filter(|p| p.assessment == Assessment::Unassessed)
        .count();
    let unassessed_ratio = unassessed_cnt as f32 / (n.max(1) as f32);
    let avg_degree = (2.0 * edges_uv.len() as f32) / (n.max(1) as f32);

    let mut adaptations: Vec<String> = Vec::new();
    let mut profile = WorksiteProfile {
        scale_regime: scale_regime.to_owned(),
        skew_ratio,
        bridge_ratio,
        isolate_ratio,
        unassessed_ratio,
        avg_degree,
        adaptations: Vec::new(),
    };

    if unassessed_ratio > 0.70 {
        adaptations.push("Cold-start organizer spotlight".to_owned());
    }
    if avg_degree > 5.8 {
        adaptations.push("Dense-mesh spine contrast".to_owned());
    }

    let (pos, floorplan, regions) = if let Some(social) = &structure {
        for (flag, links) in is_isolated_component.iter_mut().zip(&adj) {
            *flag = links.is_empty();
        }
        adaptations.push("Social neighborhoods and shared contacts".to_owned());
        let variant = if n > 140 { 0 } else { config.composition };
        let (p, regions) = crate::free::place(
            &adj,
            &radii,
            &components,
            social,
            variant,
            config.free_aspect,
        );
        if regions.iter().any(Option::is_some) {
            adaptations.push("Larger networks of connected neighborhoods".to_owned());
        }
        (p, None, regions)
    } else {
        let (p, fp) = layout_mondrian_campus(
            config.composition == 2,
            n,
            &graph.nodes,
            &adj,
            &edges_uv,
            &radii,
            &pull_scores,
            &territory_order,
            &top_group,
            &sub_group,
            &profile,
            &mut is_pier_docked,
            &mut adaptations,
            config.separate_dots,
        );
        (p, Some(fp), vec![None; n])
    };
    profile.adaptations = adaptations;

    let mut nodes = Vec::with_capacity(n);
    for (u, person) in graph.nodes.iter().enumerate() {
        let hull_id = top_group[u].as_ref().map(|v| format!("L0:{v}"));
        let sub_hull_id = match (&top_group[u], &sub_group[u]) {
            (Some(t), Some(s)) => Some(format!("L1:{t}/{s}")),
            _ => None,
        };
        let deg = adj[u].len();
        nodes.push(PositionedNode {
            id: person.id.clone(),
            name: person.name.clone(),
            assessment: person.assessment,
            languages: person.languages.clone(),
            attributes: person.attributes.clone(),
            x: pos[u][0],
            y: pos[u][1],
            radius: radii[u],
            mark: crate::model::WorkerMark::new(deg),
            degree: deg,
            capped_degree: deg.min(5) as u8,
            weighted_degree: weighted_degree[u],
            betweenness: betweenness[u],
            pull_score: pull_scores[u],
            cross_group_degree: cross_group_degree[u],
            cross_hull_ratio: cross_hull_ratio[u],
            is_bridge: is_bridge[u],
            is_pier_docked: is_pier_docked[u],
            community_id: community_id[u],
            region_id: regions[u],
            is_isolated_component: is_isolated_component[u],
            organizer_hops: organizer_hops[u],
            group_path: group_paths[u].clone(),
            hull_id,
            sub_hull_id,
        });
    }

    LayoutContext {
        nodes,
        id_to_idx,
        adj,
        territory_order,
        floorplan,
        profile,
    }
}

// ============================================================================
// MODE B & C: FLUSH 16:10 AREA-PROPORTIONAL MONDRIAN CAMPUS FLOORPLAN
// Every department's area is proportional to its workforce, filling a balanced
// 16:10 archival frame with flush aligned edges, dedicated zero-jam Canals,
// waterfront-first sub-room slicing, and two-pass Sugiyama quay alignment!
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn layout_mondrian_campus(
    alternate: bool,
    n: usize,
    people: &[crate::model::PersonNode],
    adj: &[Vec<(usize, f32, usize)>],
    edges_uv: &[(usize, usize, f32)],
    radii: &[f32],
    pull_scores: &[f32],
    territory_order: &[String],
    top_group: &[Option<String>],
    sub_group: &[Option<String>],
    profile: &WorksiteProfile,
    is_pier_docked: &mut [bool],
    adaptations: &mut Vec<String>,
    separate_dots: bool,
) -> (Vec<[f32; 2]>, FloorplanMeta) {
    let k = territory_order.len();
    let terr_idx: BTreeMap<&str, usize> = territory_order
        .iter()
        .enumerate()
        .map(|(i, name)| (name.as_str(), i))
        .collect();

    let mut node_terr: Vec<Option<usize>> = vec![None; n];
    let mut terr_members: Vec<Vec<usize>> = vec![Vec::new(); k];
    for u in 0..n {
        if let Some(tname) = top_group[u].as_deref() {
            if let Some(&ti) = terr_idx.get(tname) {
                node_terr[u] = Some(ti);
                terr_members[ti].push(u);
            }
        }
    }

    let mut bridge_mat = vec![vec![0.0f32; k]; k];
    for &(u, v, w) in edges_uv {
        if let (Some(ta), Some(tb)) = (node_terr[u], node_terr[v]) {
            if ta != tb {
                bridge_mat[ta][tb] += w;
                bridge_mat[tb][ta] += w;
            }
        }
    }

    let has_subgroups = sub_group.iter().any(|s| s.is_some());
    let mut terr_subs: Vec<Vec<(String, Vec<usize>)>> = vec![Vec::new(); k];
    let mut node_sub_key: Vec<Option<usize>> = vec![None; n];

    if has_subgroups {
        for ti in 0..k {
            let mut map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for &u in &terr_members[ti] {
                let sname = sub_group[u]
                    .clone()
                    .unwrap_or_else(|| "Unassigned".to_owned());
                map.entry(sname).or_default().push(u);
            }
            let mut list: Vec<(String, Vec<usize>)> = map.into_iter().collect();
            list.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
            for (si, (_, members)) in list.iter().enumerate() {
                for &u in members {
                    node_sub_key[u] = Some(si);
                }
            }
            terr_subs[ti] = list;
        }
    }

    // 1. Adaptive 16:10 Master Campus Frame shaped by scale regime, group count, & bridge density!
    let cell_area = if n <= 65 {
        6400.0
    } else if n <= 130 {
        5200.0
    } else if n <= 260 {
        3800.0
    } else if n <= 550 {
        2900.0
    } else {
        2250.0
    };
    let sub_mult = if has_subgroups {
        if n > 550 {
            1.18
        } else {
            1.24
        }
    } else {
        1.04
    };
    let total_plate_area = (n.max(12) as f32) * cell_area * sub_mult;
    let aspect = if alternate {
        adaptations.push("Alternative partition and room proportions".into());
        if k <= 3 {
            1.38
        } else {
            1.84
        }
    } else {
        1.62
    };

    // Adaptive Canal Width: narrow intimate canals for siloed worksites,
    // roomy boulevards for Campus (161..550), and wide express boulevards for Metropolis (551+)!
    let (canal_v, canal_h) = if n > 550 {
        adaptations.push("Express transit boulevards".to_owned());
        (185.0f32, 210.0f32)
    } else if profile.bridge_ratio < 0.06 && n <= 300 {
        adaptations.push("Intimate siloed canals".to_owned());
        (74.0f32, 66.0f32)
    } else if profile.bridge_ratio > 0.18 && n > 80 {
        adaptations.push("Widened high-bridge canals".to_owned());
        (124.0f32, 114.0f32)
    } else if n > 160 {
        (112.0f32, 114.0f32)
    } else if n <= 80 {
        (116.0f32, 92.0f32)
    } else {
        (104.0f32, 96.0f32)
    };

    let row_count = if k <= 2 {
        1usize
    } else if k <= 8 {
        2usize
    } else {
        3usize
    };
    let max_cols = k.div_ceil(row_count);
    let extra_w = (max_cols.saturating_sub(1) as f32) * canal_v;
    let extra_h = (row_count.saturating_sub(1) as f32) * canal_h;

    let frame_w = ((total_plate_area * aspect).sqrt() + extra_w).clamp(840.0, 3600.0);
    let frame_h = ((total_plate_area / aspect).sqrt() + extra_h).clamp(520.0, 2240.0);
    let campus_rect = PlateRect {
        x0: -frame_w * 0.5,
        y0: -frame_h * 0.5,
        x1: frame_w * 0.5,
        y1: frame_h * 0.5,
    };

    // Adaptive Power-Law Area Damping:
    // Balanced worksites (skew <= 3.2) stay strictly linear (gamma = 1.0);
    // Extreme skew (e.g. 520 Inpatient Nursing vs 85 Pharmacy -> 6.1x) smoothly damps
    // so tiny departments remain spacious & readable while keeping unmistakable visual scale!
    let gamma = if profile.skew_ratio <= 3.2 {
        1.0f32
    } else {
        let t = ((profile.skew_ratio - 3.2) / 4.0).clamp(0.0, 1.0);
        let g = 1.0 - 0.25 * t;
        adaptations.push(format!(
            "Power-law area damping ({:.1}× skew)",
            profile.skew_ratio
        ));
        g
    };

    let terr_w: Vec<f32> = (0..k)
        .map(|ti| {
            let cnt = terr_members[ti].len().max(1) as f32;
            let sub_pad = if has_subgroups {
                (terr_subs[ti].len().saturating_sub(1) as f32) * 1.4
            } else {
                0.0
            };
            (cnt + sub_pad + 1.5).powf(gamma)
        })
        .collect();

    let mut terr_rect = vec![campus_rect; k];
    let mut l0_rects: BTreeMap<String, PlateRect> = BTreeMap::new();
    let mut l0_canal_sides: BTreeMap<String, [bool; 4]> = BTreeMap::new();
    let mut v_canal_bands: Vec<[f32; 2]> = Vec::new();
    let mut h_canal_bands: Vec<[f32; 2]> = Vec::new();
    let mut main_h_canal: Option<[f32; 2]> = None;

    if k == 1 {
        terr_rect[0] = campus_rect;
        let hid = format!("L0:{}", territory_order[0]);
        l0_rects.insert(hid.clone(), campus_rect);
        l0_canal_sides.insert(hid, [false, false, false, false]);
    } else if k == 2 {
        // Two full-height plates side-by-side filling the exact 16:10 frame!
        let usable_w = frame_w - canal_v;
        let sum = terr_w[0] + terr_w[1];
        let w0 = (usable_w * (terr_w[0] / sum)).clamp(usable_w * 0.28, usable_w * 0.72);
        let vx0 = campus_rect.x0 + w0;
        let vx1 = vx0 + canal_v;
        v_canal_bands.push([vx0, vx1]);

        terr_rect[0] = PlateRect {
            x0: campus_rect.x0,
            y0: campus_rect.y0,
            x1: vx0,
            y1: campus_rect.y1,
        };
        terr_rect[1] = PlateRect {
            x0: vx1,
            y0: campus_rect.y0,
            x1: campus_rect.x1,
            y1: campus_rect.y1,
        };
        let h0 = format!("L0:{}", territory_order[0]);
        let h1 = format!("L0:{}", territory_order[1]);
        l0_rects.insert(h0.clone(), terr_rect[0]);
        l0_rects.insert(h1.clone(), terr_rect[1]);
        l0_canal_sides.insert(h0, [false, false, false, true]);
        l0_canal_sides.insert(h1, [false, false, true, false]);
    } else if k == 3 {
        // MONDRIAN L-SPLIT FOR 3 DEPARTMENTS (e.g. Middle 9 + Back 16 on Left | Front 25 Full-Height on Right!)
        // Every outer edge aligns to the pixel, areas strictly proportional, ZERO T-junction traffic jam!
        let mut by_size: Vec<usize> = (0..3).collect();
        by_size.sort_by(|&a, &b| terr_w[a].total_cmp(&terr_w[b]));
        if alternate {
            // Give the highest-traffic department both shared boundaries.
            let hub = (0..3)
                .max_by(|&a, &b| {
                    bridge_mat[a]
                        .iter()
                        .sum::<f32>()
                        .total_cmp(&bridge_mat[b].iter().sum::<f32>())
                })
                .unwrap();
            let at = by_size.iter().position(|&v| v == hub).unwrap();
            by_size.swap(at, 2);
        }
        let top_left = by_size[0];
        let bot_left = by_size[1];
        let right_full = by_size[2];

        let left_sum = terr_w[top_left] + terr_w[bot_left];
        let all_sum = left_sum + terr_w[right_full];
        let usable_w = frame_w - canal_v;
        let w_left = (usable_w * (left_sum / all_sum)).clamp(usable_w * 0.38, usable_w * 0.62);
        let vx0 = campus_rect.x0 + w_left;
        let vx1 = vx0 + canal_v;
        v_canal_bands.push([vx0, vx1]);

        let usable_h = frame_h - canal_h;
        let h_top =
            (usable_h * (terr_w[top_left] / left_sum)).clamp(usable_h * 0.30, usable_h * 0.56);
        let hy0 = campus_rect.y0 + h_top;
        let hy1 = hy0 + canal_h;
        h_canal_bands.push([hy0, hy1]);

        terr_rect[top_left] = PlateRect {
            x0: campus_rect.x0,
            y0: campus_rect.y0,
            x1: vx0,
            y1: hy0,
        };
        terr_rect[bot_left] = PlateRect {
            x0: campus_rect.x0,
            y0: hy1,
            x1: vx0,
            y1: campus_rect.y1,
        };
        terr_rect[right_full] = PlateRect {
            x0: vx1,
            y0: campus_rect.y0,
            x1: campus_rect.x1,
            y1: campus_rect.y1,
        };

        let h_tl = format!("L0:{}", territory_order[top_left]);
        let h_bl = format!("L0:{}", territory_order[bot_left]);
        let h_rf = format!("L0:{}", territory_order[right_full]);
        l0_rects.insert(h_tl.clone(), terr_rect[top_left]);
        l0_rects.insert(h_bl.clone(), terr_rect[bot_left]);
        l0_rects.insert(h_rf.clone(), terr_rect[right_full]);
        // Open canal sides [N, S, W, E]
        l0_canal_sides.insert(h_tl, [false, true, false, true]);
        l0_canal_sides.insert(h_bl, [true, false, false, true]);
        l0_canal_sides.insert(h_rf, [false, false, true, false]);
    } else if k <= 8 {
        // FLUSH 2-ROW MONDRIAN CAMPUS FOR 4..8 DEPARTMENTS!
        // Every department sits directly on the central Horizontal Boulevard, outer borders flush!
        let mut order = find_best_cyclic_order(k, &bridge_mat);
        if alternate {
            // Move the row break while retaining the optimized cyclic order.
            order.rotate_left(1);
        }
        let top_n = k.div_ceil(2);
        let top_row: Vec<usize> = order[..top_n].to_vec();
        let mut bot_row: Vec<usize> = order[top_n..].to_vec();
        bot_row.reverse();

        let sum_top: f32 = top_row.iter().map(|&ti| terr_w[ti]).sum();
        let sum_bot: f32 = bot_row.iter().map(|&ti| terr_w[ti]).sum();
        let usable_h = frame_h - canal_h;
        let h_top =
            (usable_h * (sum_top / (sum_top + sum_bot))).clamp(usable_h * 0.36, usable_h * 0.64);
        let hy0 = campus_rect.y0 + h_top;
        let hy1 = hy0 + canal_h;
        h_canal_bands.push([hy0, hy1]);
        main_h_canal = Some([hy0, hy1]);

        for (r_idx, row) in [&top_row, &bot_row].iter().enumerate() {
            let (y0, y1) = if r_idx == 0 {
                (campus_rect.y0, hy0)
            } else {
                (hy1, campus_rect.y1)
            };
            let gaps = (row.len().saturating_sub(1) as f32) * canal_v;
            let usable_w = frame_w - gaps;
            let row_sum: f32 = row.iter().map(|&ti| terr_w[ti]).sum();
            let mut cx = campus_rect.x0;

            for (c_idx, &ti) in row.iter().enumerate() {
                let w = if c_idx + 1 == row.len() {
                    campus_rect.x1 - cx
                } else {
                    usable_w * (terr_w[ti] / row_sum)
                };
                let rect = PlateRect {
                    x0: cx,
                    y0,
                    x1: cx + w,
                    y1,
                };
                terr_rect[ti] = rect;
                let hid = format!("L0:{}", territory_order[ti]);
                l0_rects.insert(hid.clone(), rect);
                l0_canal_sides.insert(
                    hid,
                    [r_idx == 1, r_idx == 0, c_idx > 0, c_idx + 1 < row.len()],
                );
                if c_idx + 1 < row.len() {
                    v_canal_bands.push([cx + w, cx + w + canal_v]);
                }
                cx += w + canal_v;
            }
        }
    } else {
        // FLUSH 3-ROW MONDRIAN ATLAS FOR 9+ DEPARTMENTS!
        adaptations.push("Flush 3-row Mondrian atlas".to_owned());
        let mut order = find_best_cyclic_order(k, &bridge_mat);
        if alternate {
            // Move the row break while retaining the optimized cyclic order.
            order.rotate_left(1);
        }
        let r0_n = k.div_ceil(3);
        let r1_n = (k - r0_n).div_ceil(2);
        let rows: [Vec<usize>; 3] = [
            order[..r0_n].to_vec(),
            order[r0_n..(r0_n + r1_n)].to_vec(),
            order[(r0_n + r1_n)..].iter().copied().rev().collect(),
        ];
        let row_sums: [f32; 3] = [
            rows[0].iter().map(|&ti| terr_w[ti]).sum(),
            rows[1].iter().map(|&ti| terr_w[ti]).sum(),
            rows[2].iter().map(|&ti| terr_w[ti]).sum(),
        ];
        let total_s = (row_sums[0] + row_sums[1] + row_sums[2]).max(1.0);
        let usable_h = frame_h - 2.0 * canal_h;
        let mut cy = campus_rect.y0;
        for (r_idx, row) in rows.iter().enumerate() {
            let rh = if r_idx == 2 {
                campus_rect.y1 - cy
            } else {
                (usable_h * (row_sums[r_idx] / total_s)).clamp(usable_h * 0.24, usable_h * 0.44)
            };
            let y0 = cy;
            let y1 = cy + rh;
            if r_idx < 2 {
                h_canal_bands.push([y1, y1 + canal_h]);
                if r_idx == 0 {
                    main_h_canal = Some([y1, y1 + canal_h]);
                }
            }
            let gaps = (row.len().saturating_sub(1) as f32) * canal_v;
            let usable_w = frame_w - gaps;
            let r_sum = row_sums[r_idx].max(1.0);
            let mut cx = campus_rect.x0;
            for (c_idx, &ti) in row.iter().enumerate() {
                let w = if c_idx + 1 == row.len() {
                    campus_rect.x1 - cx
                } else {
                    usable_w * (terr_w[ti] / r_sum)
                };
                let rect = PlateRect {
                    x0: cx,
                    y0,
                    x1: cx + w,
                    y1,
                };
                terr_rect[ti] = rect;
                let hid = format!("L0:{}", territory_order[ti]);
                l0_rects.insert(hid.clone(), rect);
                l0_canal_sides.insert(
                    hid,
                    [r_idx > 0, r_idx < 2, c_idx > 0, c_idx + 1 < row.len()],
                );
                if c_idx + 1 < row.len() {
                    v_canal_bands.push([cx + w, cx + w + canal_v]);
                }
                cx += w + canal_v;
            }
            cy = y1 + canal_h;
        }
    }

    // 2. Waterfront-First Sub-Room Slicing inside each Plate!
    let mut l1_rects: BTreeMap<String, PlateRect> = BTreeMap::new();
    let mut sub_rects: Vec<Vec<PlateRect>> = vec![Vec::new(); k];

    if has_subgroups {
        let pad_outer = if n > 550 { 12.0f32 } else { 16.0f32 };
        let room_gap = if n > 550 { 9.0f32 } else { 12.0f32 };
        for ti in 0..k {
            let subs = &terr_subs[ti];
            let sc = subs.len();
            if sc == 0 {
                continue;
            }
            let pr = terr_rect[ti];
            let inner = PlateRect {
                x0: pr.x0 + pad_outer,
                y0: pr.y0 + pad_outer,
                x1: pr.x1 - pad_outer,
                y1: pr.y1 - pad_outer,
            };
            if sc == 1 {
                sub_rects[ti].push(inner);
                let sid = format!("L1:{}/{}", territory_order[ti], subs[0].0);
                l1_rects.insert(sid, inner);
                continue;
            }

            // Compute each sub-room's exact bridge pull vector toward external partner plates!
            let mut pull_xy: Vec<[f32; 2]> = vec![[0.0, 0.0]; sc];
            let mut has_east_or_west_bridge = 0usize;
            for (si, (_, members)) in subs.iter().enumerate() {
                let mut ew = false;
                let mut w_tot = 0.0f32;
                for &u in members {
                    for &(v, w, _) in &adj[u] {
                        if let Some(tb) = node_terr[v] {
                            if tb != ti {
                                let dx = terr_rect[tb].cx() - pr.cx();
                                let dy = terr_rect[tb].cy() - pr.cy();
                                let d = dx.hypot(dy).max(1.0);
                                pull_xy[si][0] += (dx / d) * w;
                                pull_xy[si][1] += (dy / d) * w;
                                w_tot += w;
                                if dx.abs() > dy.abs() * 0.55 {
                                    ew = true;
                                }
                            }
                        }
                    }
                }
                if w_tot > 0.0 {
                    pull_xy[si][0] /= w_tot;
                    pull_xy[si][1] /= w_tot;
                }
                if ew {
                    has_east_or_west_bridge += 1;
                }
            }

            // If multiple sibling sub-rooms bridge across an East/West vertical canal (like
            // Dishwasher & Cook bridging East, or Barista/Bartender/Host bridging West!),
            // prefer horizontal slicing so EVERY bridging room gets direct waterfront frontage!
            let prefer_horizontal_bands = sc == 2 && has_east_or_west_bridge >= 2;
            let tiled =
                tile_subrooms_waterfront(inner, subs, &pull_xy, room_gap, prefer_horizontal_bands);
            for (si, rect) in tiled.iter().enumerate() {
                let sid = format!("L1:{}/{}", territory_order[ti], subs[si].0);
                l1_rects.insert(sid, *rect);
            }
            sub_rects[ti] = tiled;
        }
    }

    // 3. Pass 1: Watchmaker Structural Node Placement inside each Room
    let mut pos = vec![[0.0f32; 2]; n];
    let mut node_dock_side: Vec<Option<u8>> = vec![None; n];

    // Precompute each bridge worker's exact best Canal side (`0=N, 1=S, 2=W, 3=E`) based on
    // which open Canal actually connects their plate to their partner's plate!
    let mut bridge_partner_pt: Vec<Option<[f32; 2]>> = vec![None; n];
    let mut bridge_pref_side: Vec<Option<u8>> = vec![None; n];

    for u in 0..n {
        let Some(ta) = node_terr[u] else { continue };
        let ra = terr_rect[ta];
        let mut sx = 0.0f32;
        let mut sy = 0.0f32;
        let mut sw = 0.0f32;
        let mut side_votes = [0.0f32; 4];

        for &(v, w, _) in &adj[u] {
            if let Some(tb) = node_terr[v] {
                if tb != ta {
                    let rb = terr_rect[tb];
                    let pt = if has_subgroups {
                        let sj = node_sub_key[v].unwrap_or(0);
                        let sr = sub_rects[tb][sj];
                        [sr.cx(), sr.cy()]
                    } else {
                        [rb.cx(), rb.cy()]
                    };
                    sx += pt[0] * w;
                    sy += pt[1] * w;
                    sw += w;

                    // Vote strictly for the exact direct Canal separating plate `ra` and plate `rb`!
                    if let Some(side) = direct_canal_side(&ra, &rb) {
                        side_votes[side as usize] += w;
                    } else {
                        // Diagonal across main horizontal canal -> dock on N/S facing the main canal!
                        let side = if rb.cy() < ra.cy() { 0 } else { 1 };
                        side_votes[side] += w;
                    }
                }
            }
        }
        if sw > 0.0 {
            bridge_partner_pt[u] = Some([sx / sw, sy / sw]);
            let best = (0..4)
                .max_by(|&a, &b| side_votes[a].total_cmp(&side_votes[b]))
                .unwrap_or(0) as u8;
            bridge_pref_side[u] = Some(best);
        }
    }

    // Track every quay slot list so Pass 2 can run coupled Sugiyama barycentric re-ordering!
    struct QuayGroup {
        room: PlateRect,
        side: u8,
        nodes: Vec<usize>,
    }
    let mut all_quays: Vec<QuayGroup> = Vec::new();

    let mut used_phyllotaxis = false;
    let mut used_annex = false;
    let mut used_double_quay = false;

    for ti in 0..k {
        let rooms: Vec<(PlateRect, Vec<usize>)> = if has_subgroups {
            terr_subs[ti]
                .iter()
                .enumerate()
                .map(|(si, (_, mem))| (sub_rects[ti][si], mem.clone()))
                .collect()
        } else {
            vec![(terr_rect[ti], terr_members[ti].clone())]
        };

        for (room, members) in rooms {
            if members.is_empty() {
                continue;
            }
            let (room_quays, flags) = place_watchmaker_room(
                &room,
                &members,
                people,
                &mut pos,
                &mut node_dock_side,
                is_pier_docked,
                adj,
                radii,
                pull_scores,
                &bridge_partner_pt,
                &bridge_pref_side,
            );
            used_phyllotaxis |= flags.0;
            used_annex |= flags.1;
            used_double_quay |= flags.2;
            for (side, qnodes) in room_quays.into_iter().enumerate() {
                if qnodes.len() >= 2 {
                    all_quays.push(QuayGroup {
                        room,
                        side: side as u8,
                        nodes: qnodes,
                    });
                }
            }
        }
    }
    if used_phyllotaxis {
        adaptations.push("Degree-graded phyllotaxis fields".to_owned());
    }
    if used_annex {
        adaptations.push("Unmapped perimeter annex".to_owned());
    }
    if used_double_quay {
        adaptations.push("Double-tier waterfront quays".to_owned());
    }

    // 4. PASS 2: COUPLED SUGIYAMA BARYCENTRIC QUAY ALIGNMENT!!
    // Now that every partner node has an exact (x, y) coordinate, re-sort every Waterfront Quay
    // strictly by the exact mean X (for N/S quays) or mean Y (for W/E quays) of its ACTUAL
    // connected cross-department partners — slashing canal crossings dramatically!
    for _sweep in 0..4 {
        for qg in &mut all_quays {
            let mut scored: Vec<(usize, f32)> = qg
                .nodes
                .iter()
                .map(|&u| {
                    let mut side_sum = 0.0f32;
                    let mut side_wsum = 0.0f32;
                    let mut all_sum = 0.0f32;
                    let mut all_wsum = 0.0f32;
                    let tu = node_terr[u];
                    for &(v, w, _) in &adj[u] {
                        if node_terr[v] != tu {
                            let coord = if qg.side <= 1 { pos[v][0] } else { pos[v][1] };
                            all_sum += coord * w;
                            all_wsum += w;
                            if let (Some(ta), Some(tb)) = (tu, node_terr[v]) {
                                let face = direct_canal_side(&terr_rect[ta], &terr_rect[tb]);
                                if face == Some(qg.side) {
                                    side_sum += coord * w;
                                    side_wsum += w;
                                }
                            }
                        }
                    }
                    let key = if side_wsum > 0.0 {
                        side_sum / side_wsum
                    } else if all_wsum > 0.0 {
                        all_sum / all_wsum
                    } else if qg.side <= 1 {
                        pos[u][0]
                    } else {
                        pos[u][1]
                    };
                    (u, key)
                })
                .collect();

            scored.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

            // Place smoothly along the quay edge, nudged gently toward partner median without overlapping!
            let inset = 22.0f32;
            let ix0 = (qg.room.x0 + inset).min(qg.room.cx());
            let ix1 = (qg.room.x1 - inset).max(qg.room.cx());
            let iy0 = (qg.room.y0 + inset).min(qg.room.cy());
            let iy1 = (qg.room.y1 - inset).max(qg.room.cy());
            let qn = scored.len();
            let edge_len = if qg.side <= 1 {
                (ix1 - ix0).max(20.0)
            } else {
                (iy1 - iy0).max(20.0)
            };
            let max_single = ((edge_len - 12.0) / 17.0).floor().max(2.0) as usize;
            let double_tier = qn > max_single;
            let tier_depth = 18.0f32;

            for (i, &(u, _)) in scored.iter().enumerate() {
                let frac = (i as f32 + 0.5) / (qn as f32);
                let margin = if qn == 1 { 0.5 } else { 0.10 + frac * 0.80 };
                let inset_extra = if double_tier && i % 2 == 1 {
                    tier_depth
                } else {
                    0.0
                };
                pos[u] = match qg.side {
                    0 => [
                        ix0 + (ix1 - ix0) * margin,
                        (iy0 + inset_extra).min(qg.room.cy()),
                    ],
                    1 => [
                        ix0 + (ix1 - ix0) * margin,
                        (iy1 - inset_extra).max(qg.room.cy()),
                    ],
                    2 => [
                        (ix0 + inset_extra).min(qg.room.cx()),
                        iy0 + (iy1 - iy0) * margin,
                    ],
                    _ => [
                        (ix1 - inset_extra).max(qg.room.cx()),
                        iy0 + (iy1 - iy0) * margin,
                    ],
                };
            }
            qg.nodes = scored.into_iter().map(|(u, _)| u).collect();
        }
    }

    // 5. Intra-room exact crossing-minimizing 2-opt sifting on interior crew
    for ti in 0..k {
        let rooms: Vec<Vec<usize>> = if has_subgroups {
            terr_subs[ti].iter().map(|(_, m)| m.clone()).collect()
        } else {
            vec![terr_members[ti].clone()]
        };
        for members in rooms {
            let mut non_dock: Vec<usize> = members
                .iter()
                .copied()
                .filter(|&u| !is_pier_docked[u])
                .collect();
            if non_dock.len() >= 2 && non_dock.len() <= 24 {
                sift_room_positions(&mut pos, &mut non_dock, adj, &node_terr);
            }
        }
    }

    // 6. Guarantee zero dot overlaps strictly inside each territory plate (or sub-room when grouped!)
    let coll_pad = if n > 550 {
        4.2f32
    } else if n > 200 {
        6.0
    } else {
        8.0
    };
    if has_subgroups {
        for ti in 0..k {
            for (si, (_, members)) in terr_subs[ti].iter().enumerate() {
                if members.len() < 2 {
                    continue;
                }
                let r = sub_rects[ti][si];
                let mut local_p: Vec<[f32; 2]> = members.iter().map(|&u| pos[u]).collect();
                let local_r: Vec<f32> = members.iter().map(|&u| radii[u]).collect();
                for _ in 0..24 {
                    resolve_collisions_local(&mut local_p, &local_r, coll_pad, 2);
                    for (i, p) in local_p.iter_mut().enumerate() {
                        let pad = local_r[i] + if n > 550 { 5.0 } else { 8.0 };
                        p[0] = p[0].clamp((r.x0 + pad).min(r.cx()), (r.x1 - pad).max(r.cx()));
                        p[1] = p[1].clamp((r.y0 + pad).min(r.cy()), (r.y1 - pad).max(r.cy()));
                    }
                }
                if separate_dots {
                    separate(&mut local_p, &local_r, &r, coll_pad);
                }
                for (i, &u) in members.iter().enumerate() {
                    pos[u] = local_p[i];
                }
            }
        }
    } else {
        for ti in 0..k {
            let members = &terr_members[ti];
            let r = terr_rect[ti];
            let mut local_p: Vec<[f32; 2]> = members.iter().map(|&u| pos[u]).collect();
            let local_r: Vec<f32> = members.iter().map(|&u| radii[u]).collect();
            for _ in 0..32 {
                resolve_collisions_local(&mut local_p, &local_r, coll_pad, 2);
                for (i, p) in local_p.iter_mut().enumerate() {
                    let pad = local_r[i] + if n > 550 { 6.0 } else { 10.0 };
                    p[0] = p[0].clamp((r.x0 + pad).min(r.cx()), (r.x1 - pad).max(r.cx()));
                    p[1] = p[1].clamp((r.y0 + pad).min(r.cy()), (r.y1 - pad).max(r.cy()));
                }
            }
            if separate_dots {
                separate(&mut local_p, &local_r, &r, coll_pad);
            }
            for (i, &u) in members.iter().enumerate() {
                pos[u] = local_p[i];
            }
        }
    }

    (
        pos,
        FloorplanMeta {
            l0_rects,
            l1_rects,
            campus_rect,
            l0_canal_sides,
            main_h_canal,
            v_canal_bands,
            h_canal_bands,
            node_dock_side,
        },
    )
}

/// Returns which side of plate `ra` directly faces plate `rb` across an unobstructed Canal
/// (`0=North, 1=South, 2=West, 3=East`), or `None` if diagonal.
pub fn direct_canal_side(ra: &PlateRect, rb: &PlateRect) -> Option<u8> {
    let y_ov = ra.y1.min(rb.y1) - ra.y0.max(rb.y0);
    let x_ov = ra.x1.min(rb.x1) - ra.x0.max(rb.x0);
    if y_ov > 16.0 {
        if rb.x0 >= ra.x1 - 2.0 {
            return Some(3); // East
        }
        if ra.x0 >= rb.x1 - 2.0 {
            return Some(2); // West
        }
    }
    if x_ov > 16.0 {
        if rb.y0 >= ra.y1 - 2.0 {
            return Some(1); // South
        }
        if ra.y0 >= rb.y1 - 2.0 {
            return Some(0); // North
        }
    }
    None
}

fn tile_subrooms_waterfront(
    bounds: PlateRect,
    subs: &[(String, Vec<usize>)],
    pull_xy: &[[f32; 2]],
    gap: f32,
    prefer_horizontal_bands: bool,
) -> Vec<PlateRect> {
    let sc = subs.len();
    let mut out = vec![bounds; sc];
    let indices: Vec<usize> = (0..sc).collect();
    slice_recursive(
        bounds,
        &indices,
        subs,
        pull_xy,
        gap,
        prefer_horizontal_bands,
        &mut out,
    );
    out
}

fn slice_recursive(
    rect: PlateRect,
    idxs: &[usize],
    subs: &[(String, Vec<usize>)],
    pull_xy: &[[f32; 2]],
    gap: f32,
    prefer_horizontal_bands: bool,
    out: &mut [PlateRect],
) {
    if idxs.is_empty() {
        return;
    }
    if idxs.len() == 1 {
        out[idxs[0]] = rect;
        return;
    }

    let split_vertical = if prefer_horizontal_bands {
        false
    } else {
        rect.width() >= rect.height() * 1.12
    };

    let mut sorted = idxs.to_vec();
    sorted.sort_by(|&a, &b| {
        let pa = if split_vertical {
            pull_xy[a][0]
        } else {
            pull_xy[a][1]
        };
        let pb = if split_vertical {
            pull_xy[b][0]
        } else {
            pull_xy[b][1]
        };
        pa.total_cmp(&pb)
            .then_with(|| subs[b].1.len().cmp(&subs[a].1.len()))
    });

    let weights: Vec<f32> = sorted
        .iter()
        .map(|&i| (subs[i].1.len().max(1) as f32).powf(0.88) + 1.2)
        .collect();
    let total_w: f32 = weights.iter().sum();
    let mut acc = 0.0f32;
    let mut split_at = 1usize;
    let mut best_diff = f32::INFINITY;
    for i in 1..sorted.len() {
        acc += weights[i - 1];
        let diff = (acc - total_w * 0.5).abs();
        if diff < best_diff {
            best_diff = diff;
            split_at = i;
        }
    }

    let left_w: f32 = weights[..split_at].iter().sum();
    let ratio = (left_w / total_w).clamp(0.24, 0.76);

    let (r_a, r_b) = if split_vertical {
        let usable = (rect.width() - gap).max(40.0);
        let wa = usable * ratio;
        (
            PlateRect {
                x0: rect.x0,
                y0: rect.y0,
                x1: rect.x0 + wa,
                y1: rect.y1,
            },
            PlateRect {
                x0: rect.x0 + wa + gap,
                y0: rect.y0,
                x1: rect.x1,
                y1: rect.y1,
            },
        )
    } else {
        let usable = (rect.height() - gap).max(40.0);
        let ha = usable * ratio;
        (
            PlateRect {
                x0: rect.x0,
                y0: rect.y0,
                x1: rect.x1,
                y1: rect.y0 + ha,
            },
            PlateRect {
                x0: rect.x0,
                y0: rect.y0 + ha + gap,
                x1: rect.x1,
                y1: rect.y1,
            },
        )
    };

    slice_recursive(r_a, &sorted[..split_at], subs, pull_xy, gap, false, out);
    slice_recursive(r_b, &sorted[split_at..], subs, pull_xy, gap, false, out);
}

/// Adaptive 3-Tier Watchmaker / Gallery / Vogel-Phyllotaxis Room Placer:
/// - **Double-tier waterfront quays** when bridge density exceeds one row.
/// - **Unmapped perimeter annex** sweeping degree-0 workers cleanly onto a sorted ledger baseline.
/// - **<= 18 active interior**: Classic Watchmaker Hub + Orbital Ring.
/// - **19..55 active interior**: Concentric Watchmaker Galleries (2-3 degree-ranked ellipses).
/// - **> 55 active interior**: Degree-Graded Vogel Sunflower Phyllotaxis Field (hubs at luminous center).
#[allow(clippy::too_many_arguments)]
fn place_watchmaker_room(
    room: &PlateRect,
    members: &[usize],
    people: &[crate::model::PersonNode],
    pos: &mut [[f32; 2]],
    node_dock_side: &mut [Option<u8>],
    is_pier_docked: &mut [bool],
    adj: &[Vec<(usize, f32, usize)>],
    radii: &[f32],
    pull_scores: &[f32],
    bridge_partner_pt: &[Option<[f32; 2]>],
    bridge_pref_side: &[Option<u8>],
) -> ([Vec<usize>; 4], (bool, bool, bool)) {
    let inset = if members.len() > 60 { 16.0f32 } else { 22.0f32 };
    let ix0 = (room.x0 + inset).min(room.cx());
    let ix1 = (room.x1 - inset).max(room.cx());
    let iy0 = (room.y0 + inset).min(room.cy());
    let iy1 = (room.y1 - inset).max(room.cy());

    let mut quays_out: [Vec<usize>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    let mut used_phyllotaxis = false;
    let mut used_annex = false;
    let mut used_double_quay = false;

    if members.len() == 1 {
        let u = members[0];
        pos[u] = [room.cx(), room.cy()];
        if let Some(side) = bridge_pref_side[u] {
            node_dock_side[u] = Some(side);
            is_pier_docked[u] = true;
            quays_out[side as usize].push(u);
        }
        return (quays_out, (false, false, false));
    }

    let mut quays: [Vec<(usize, f32)>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    let mut interior: Vec<usize> = Vec::new();

    for &u in members {
        if let (Some(target), Some(side)) = (bridge_partner_pt[u], bridge_pref_side[u]) {
            let sort_key = if side <= 1 { target[0] } else { target[1] };
            quays[side as usize].push((u, sort_key));
            node_dock_side[u] = Some(side);
            is_pier_docked[u] = true;
        } else {
            interior.push(u);
        }
    }

    let mut quay_depth = [0.0f32; 4];
    for side in 0..4usize {
        if quays[side].is_empty() {
            continue;
        }
        quays[side].sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let qn = quays[side].len();
        let edge_len = if side <= 1 {
            (ix1 - ix0).max(20.0)
        } else {
            (iy1 - iy0).max(20.0)
        };
        let max_single = ((edge_len - 12.0) / 17.0).floor().max(2.0) as usize;
        let double_tier = qn > max_single;
        if double_tier {
            used_double_quay = true;
            quay_depth[side] = 44.0;
        } else {
            quay_depth[side] = 30.0;
        }
        let tier_depth = 18.0f32;
        for (i, &(u, _)) in quays[side].iter().enumerate() {
            let frac = (i as f32 + 0.5) / (qn as f32);
            let margin = if qn == 1 { 0.5 } else { 0.12 + frac * 0.76 };
            let extra = if double_tier && i % 2 == 1 {
                tier_depth
            } else {
                0.0
            };
            pos[u] = match side {
                0 => [ix0 + (ix1 - ix0) * margin, (iy0 + extra).min(room.cy())],
                1 => [ix0 + (ix1 - ix0) * margin, (iy1 - extra).max(room.cy())],
                2 => [(ix0 + extra).min(room.cx()), iy0 + (iy1 - iy0) * margin],
                _ => [(ix1 - extra).max(room.cx()), iy0 + (iy1 - iy0) * margin],
            };
            quays_out[side].push(u);
        }
    }

    if interior.is_empty() {
        return (quays_out, (false, false, used_double_quay));
    }

    // Separate degree-0 unmapped isolates into a calm sorted Perimeter Annex on Atelier/Campus rooms
    // (disabled on Metropolis worksites `total_n > 550` or giant rooms `> 65` so overview dots
    // pack organically without thin horizontal stripe bars!).
    let mut zero_deg: Vec<usize> = Vec::new();
    let mut active_interior: Vec<usize> = Vec::new();
    for &u in &interior {
        if adj[u].is_empty() {
            zero_deg.push(u);
        } else {
            active_interior.push(u);
        }
    }

    let activate_annex = people.len() <= 550
        && members.len() <= 65
        && (zero_deg.len() >= 6 || (zero_deg.len() >= 4 && zero_deg.len() * 4 >= members.len()));

    let mut annex_reserve_bottom = 0.0f32;
    if activate_annex && !active_interior.is_empty() {
        used_annex = true;
        // Sort unmapped workers cleanly by Assessment color like an archival ledger!
        zero_deg.sort_by(|&a, &b| {
            people[a]
                .assessment
                .index()
                .cmp(&people[b].assessment.index())
                .then_with(|| a.cmp(&b))
        });
        let avail_w = (ix1 - ix0).max(40.0);
        let step_x = if zero_deg.len() > 24 {
            10.5f32
        } else {
            14.0f32
        };
        let per_row = ((avail_w / step_x).floor() as usize).clamp(4, zero_deg.len());
        let rows = zero_deg.len().div_ceil(per_row);
        let step_y = 11.5f32;
        let base_y = iy1
            - if quay_depth[1] > 0.0 {
                quay_depth[1] + 6.0
            } else {
                4.0
            };
        annex_reserve_bottom = (rows as f32) * step_y + 10.0;

        for (i, &u) in zero_deg.iter().enumerate() {
            let r = i / per_row;
            let c = i % per_row;
            let row_cnt = if r + 1 == rows {
                zero_deg.len() - r * per_row
            } else {
                per_row
            };
            let row_w = ((row_cnt.saturating_sub(1)) as f32) * step_x;
            let x = room.cx() - row_w * 0.5 + (c as f32) * step_x;
            let y = base_y - (r as f32) * step_y;
            pos[u] = [
                x.clamp(
                    (room.x0 + radii[u] + 6.0).min(room.cx()),
                    (room.x1 - radii[u] - 6.0).max(room.cx()),
                ),
                y.clamp(
                    (room.y0 + radii[u] + 6.0).min(room.cy()),
                    (room.y1 - radii[u] - 6.0).max(room.cy()),
                ),
            ];
        }
    } else {
        active_interior.extend(zero_deg);
    }

    if active_interior.is_empty() {
        return (quays_out, (used_phyllotaxis, used_annex, used_double_quay));
    }

    let mx0 = if quay_depth[2] > 0.0 {
        ix0 + quay_depth[2]
    } else {
        ix0 + 8.0
    };
    let mx1 = if quay_depth[3] > 0.0 {
        ix1 - quay_depth[3]
    } else {
        ix1 - 8.0
    };
    let my0 = if quay_depth[0] > 0.0 {
        iy0 + quay_depth[0]
    } else {
        iy0 + 8.0
    };
    let my1 = (if quay_depth[1] > 0.0 {
        iy1 - quay_depth[1]
    } else {
        iy1 - 8.0
    }) - annex_reserve_bottom;
    let (mx0, mx1) = if mx0 <= mx1 {
        (mx0, mx1)
    } else {
        (room.cx() - 8.0, room.cx() + 8.0)
    };
    let (my0, my1) = if my0 <= my1 {
        (my0, my1)
    } else {
        (room.cy() - 8.0, room.cy() + 8.0)
    };
    let cx = (mx0 + mx1) * 0.5;
    let cy = (my0 + my1) * 0.5;
    let rx = ((mx1 - mx0) * 0.5).max(16.0);
    let ry = ((my1 - my0) * 0.5).max(16.0);

    active_interior.sort_by(|&a, &b| {
        pull_scores[b]
            .total_cmp(&pull_scores[a])
            .then_with(|| adj[b].len().cmp(&adj[a].len()))
            .then_with(|| a.cmp(&b))
    });

    let m = active_interior.len();
    if m == 1 {
        pos[active_interior[0]] = [cx, cy];
        return (quays_out, (used_phyllotaxis, used_annex, used_double_quay));
    }

    if m > 55 {
        // TIER 3 (Metropolis): Degree-Graded Vogel Sunflower Phyllotaxis Field!
        // Top hubs sit at the luminous center; mid-degree connectors & outer crew tile the entire
        // room uniformly at golden-angle spacing with ZERO clumping and ZERO hollow voids!
        used_phyllotaxis = true;
        const GOLDEN_ANGLE: f32 = 2.399_963_1;
        for (i, &u) in active_interior.iter().enumerate() {
            let frac = ((i as f32) + 0.5) / (m as f32);
            let rad = frac.sqrt();
            let ang = (i as f32) * GOLDEN_ANGLE;
            let px = cx + ang.cos() * rx * rad;
            let py = cy + ang.sin() * ry * rad;
            pos[u] = [
                px.clamp(
                    (room.x0 + radii[u] + 6.0).min(room.cx()),
                    (room.x1 - radii[u] - 6.0).max(room.cx()),
                ),
                py.clamp(
                    (room.y0 + radii[u] + 6.0).min(room.cy()),
                    (room.y1 - radii[u] - 6.0).max(room.cy()),
                ),
            ];
        }
        return (quays_out, (used_phyllotaxis, used_annex, used_double_quay));
    }

    if m > 18 {
        // TIER 2 (Campus): Concentric Watchmaker Galleries (central hubs + 2-3 degree-ranked rings)!
        let hub_cnt = if m >= 32 { 3 } else { 2 };
        let hubs = &active_interior[..hub_cnt];
        let rest = &active_interior[hub_cnt..];
        for (hi, &hu) in hubs.iter().enumerate() {
            let ang = (hi as f32) * std::f32::consts::TAU / (hub_cnt as f32);
            let hr = 0.22;
            pos[hu] = [cx + ang.cos() * rx * hr, cy + ang.sin() * ry * hr];
        }
        let rings = if rest.len() > 28 { 3usize } else { 2usize };
        let ring_scales: &[f32] = if rings == 3 {
            &[0.50, 0.76, 0.98]
        } else {
            &[0.56, 0.96]
        };
        let mut cursor = 0usize;
        let total_w: f32 = ring_scales.iter().sum();
        for (ri, &rs) in ring_scales.iter().enumerate() {
            let take = if ri + 1 == rings {
                rest.len() - cursor
            } else {
                ((rest.len() as f32) * (rs / total_w)).round() as usize
            };
            let slice = &rest[cursor..(cursor + take).min(rest.len())];
            cursor += slice.len();
            let sc = slice.len().max(1);
            let offset_a = -std::f32::consts::FRAC_PI_2 + (ri as f32) * 0.45;
            for (idx, &u) in slice.iter().enumerate() {
                let a = offset_a + (idx as f32) * std::f32::consts::TAU / (sc as f32);
                let px = cx + a.cos() * rx * rs;
                let py = cy + a.sin() * ry * rs;
                pos[u] = [
                    px.clamp(
                        (room.x0 + radii[u] + 8.0).min(room.cx()),
                        (room.x1 - radii[u] - 8.0).max(room.cx()),
                    ),
                    py.clamp(
                        (room.y0 + radii[u] + 8.0).min(room.cy()),
                        (room.y1 - radii[u] - 8.0).max(room.cy()),
                    ),
                ];
            }
        }
        return (quays_out, (used_phyllotaxis, used_annex, used_double_quay));
    }

    // TIER 1 (Micro / Atelier): Classic Watchmaker Hub + Orbital Crew Ring!
    let hub_cnt = if m >= 7 { 2 } else { 1 };
    let hubs = &active_interior[..hub_cnt];
    let crew = &active_interior[hub_cnt..];

    if hub_cnt == 1 {
        pos[hubs[0]] = [cx, cy];
    } else if rx >= ry {
        pos[hubs[0]] = [cx - rx * 0.34, cy];
        pos[hubs[1]] = [cx + rx * 0.34, cy];
    } else {
        pos[hubs[0]] = [cx, cy - ry * 0.34];
        pos[hubs[1]] = [cx, cy + ry * 0.34];
    }

    let cn = crew.len();
    let mut crew_angles: Vec<(usize, f32)> = crew
        .iter()
        .map(|&u| {
            let mut sx = 0.0f32;
            let mut sy = 0.0f32;
            let mut cnt = 0.0f32;
            for &(v, w, _) in &adj[u] {
                if is_pier_docked[v] || hubs.contains(&v) {
                    sx += (pos[v][0] - cx) * w;
                    sy += (pos[v][1] - cy) * w;
                    cnt += w;
                }
            }
            let ang = if cnt > 0.0 && sx.hypot(sy) > 1.0 {
                sy.atan2(sx)
            } else {
                ((u * 37) as f32) * 0.618
            };
            (u, ang)
        })
        .collect();
    crew_angles.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

    let start_ang = -std::f32::consts::FRAC_PI_2;
    for (idx, &(u, _)) in crew_angles.iter().enumerate() {
        let a = start_ang + (idx as f32) * std::f32::consts::TAU / (cn as f32);
        let ring_scale = if cn > 8 && idx % 2 == 1 { 0.72 } else { 0.96 };
        let px = cx + a.cos() * rx * ring_scale;
        let py = cy + a.sin() * ry * ring_scale;
        pos[u] = [
            px.clamp(room.x0 + radii[u] + 10.0, room.x1 - radii[u] - 10.0),
            py.clamp(room.y0 + radii[u] + 10.0, room.y1 - radii[u] - 10.0),
        ];
    }

    (quays_out, (used_phyllotaxis, used_annex, used_double_quay))
}

fn sift_room_positions(
    pos: &mut [[f32; 2]],
    nodes: &mut [usize],
    adj: &[Vec<(usize, f32, usize)>],
    node_terr: &[Option<usize>],
) {
    let mut local_edges: Vec<(usize, usize)> = Vec::new();
    let mut seen: BTreeMap<(usize, usize), ()> = BTreeMap::new();
    for &u in nodes.iter() {
        for &(v, _, _) in &adj[u] {
            if node_terr[u] == node_terr[v] {
                let key = if u < v { (u, v) } else { (v, u) };
                if seen.insert(key, ()).is_none() {
                    local_edges.push(key);
                }
            }
        }
    }

    for _pass in 0..4 {
        let mut improved = false;
        for i in 0..nodes.len() {
            let u = nodes[i];
            for &v in nodes.iter().skip(i + 1) {
                let before = room_pair_energy(u, v, pos, adj, &local_edges, node_terr);
                pos.swap(u, v);
                let after = room_pair_energy(u, v, pos, adj, &local_edges, node_terr);
                if after < before - 0.25 {
                    improved = true;
                } else {
                    pos.swap(u, v);
                }
            }
        }
        if !improved {
            break;
        }
    }
}

fn room_pair_energy(
    u: usize,
    v: usize,
    pos: &[[f32; 2]],
    adj: &[Vec<(usize, f32, usize)>],
    local_edges: &[(usize, usize)],
    node_terr: &[Option<usize>],
) -> f32 {
    let mut cost = 0.0f32;
    for &p in &[u, v] {
        for &(q, w, _) in &adj[p] {
            if (p == v && q == u) || node_terr[p] != node_terr[q] {
                continue;
            }
            cost += dist(pos[p], pos[q]) * 0.03 * w;
            for &(a, b) in local_edges {
                if a == p || a == q || b == p || b == q {
                    continue;
                }
                if seg_hit(pos[p], pos[q], pos[a], pos[b]) {
                    cost += 12.0;
                }
            }
        }
    }
    cost
}

#[inline]
pub(crate) fn seg_hit(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
    if a[0].max(b[0]) < c[0].min(d[0]) || c[0].max(d[0]) < a[0].min(b[0]) {
        return false;
    }
    if a[1].max(b[1]) < c[1].min(d[1]) || c[1].max(d[1]) < a[1].min(b[1]) {
        return false;
    }
    let o1 = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let o2 = (b[0] - a[0]) * (d[1] - a[1]) - (b[1] - a[1]) * (d[0] - a[0]);
    let o3 = (d[0] - c[0]) * (a[1] - c[1]) - (d[1] - c[1]) * (a[0] - c[0]);
    let o4 = (d[0] - c[0]) * (b[1] - c[1]) - (d[1] - c[1]) * (b[0] - c[0]);
    (o1 * o2 < 0.0) && (o3 * o4 < 0.0)
}

// ============================================================================
// SHARED GRAPH & GEOMETRY UTILITIES
// ============================================================================

fn find_best_cyclic_order(k: usize, bridge_mat: &[Vec<f32>]) -> Vec<usize> {
    if k <= 3 {
        return (0..k).collect();
    }
    if k <= 6 {
        let mut perm: Vec<usize> = (1..k).collect();
        let mut best_order: Vec<usize> = (0..k).collect();
        let mut best_cost = f32::INFINITY;
        loop {
            let mut full = Vec::with_capacity(k);
            full.push(0);
            full.extend_from_slice(&perm);
            let cost = cyclic_layout_cost(&full, bridge_mat);
            if cost < best_cost {
                best_cost = cost;
                best_order = full;
            }
            if !next_permutation(&mut perm) {
                break;
            }
        }
        return best_order;
    }
    let mut order: Vec<usize> = (0..k).collect();
    let mut before = cyclic_layout_cost(&order, bridge_mat);
    for _ in 0..32 {
        let mut improved = false;
        for i in 1..k {
            for j in (i + 1)..k {
                order.swap(i, j);
                let after = cyclic_layout_cost(&order, bridge_mat);
                if after < before - 1e-4 {
                    before = after;
                    improved = true;
                } else {
                    order.swap(i, j);
                }
            }
        }
        if !improved {
            break;
        }
    }
    order
}

fn cyclic_layout_cost(order: &[usize], bridge_mat: &[Vec<f32>]) -> f32 {
    let k = order.len();
    let mut slot = vec![0usize; k];
    for (s, &ti) in order.iter().enumerate() {
        slot[ti] = s;
    }
    let mut chords: Vec<(usize, usize, f32)> = Vec::new();
    let mut span_cost = 0.0f32;
    for a in 0..k {
        for b in (a + 1)..k {
            let w = bridge_mat[a][b];
            if w > 0.0 {
                let sa = slot[a].min(slot[b]);
                let sb = slot[a].max(slot[b]);
                let hop = (sb - sa).min(k - (sb - sa)) as f32;
                span_cost += w * hop * hop;
                chords.push((sa, sb, w));
            }
        }
    }
    let mut cross_cost = 0.0f32;
    for i in 0..chords.len() {
        let (a1, b1, w1) = chords[i];
        for &(a2, b2, w2) in chords.iter().skip(i + 1) {
            if a1 == a2 || a1 == b2 || b1 == a2 || b1 == b2 {
                continue;
            }
            if (a1 < a2 && a2 < b1 && b1 < b2) || (a2 < a1 && a1 < b2 && b2 < b1) {
                cross_cost += w1 * w2 * 8.0;
            }
        }
    }
    cross_cost + span_cost
}

fn next_permutation(a: &mut [usize]) -> bool {
    if a.len() < 2 {
        return false;
    }
    let mut i = a.len() - 2;
    while a[i] >= a[i + 1] {
        if i == 0 {
            return false;
        }
        i -= 1;
    }
    let mut j = a.len() - 1;
    while a[j] <= a[i] {
        j -= 1;
    }
    a.swap(i, j);
    a[i + 1..].reverse();
    true
}

/// Linear-time spatial-hash collision solver (`O(N)` for large sets, direct pairwise for `<= 48`).
pub(crate) fn resolve_collisions_local(
    pos: &mut [[f32; 2]],
    radii: &[f32],
    pad: f32,
    iters: usize,
) {
    let n = pos.len();
    if n <= 1 {
        return;
    }
    if n <= 48 {
        for _ in 0..iters {
            let mut any = false;
            for i in 0..n {
                for j in (i + 1)..n {
                    let min_d = radii[i] + radii[j] + pad;
                    let dx = pos[j][0] - pos[i][0];
                    let dy = pos[j][1] - pos[i][1];
                    let d2 = dx * dx + dy * dy;
                    if d2 < min_d * min_d {
                        let d = d2.sqrt();
                        let (nx, ny) = if d > 1e-4 {
                            (dx / d, dy / d)
                        } else {
                            let a = (i * 17 + j * 31) as f32;
                            (a.cos(), a.sin())
                        };
                        let push = (min_d - d) * 0.52;
                        pos[i][0] -= nx * push;
                        pos[i][1] -= ny * push;
                        pos[j][0] += nx * push;
                        pos[j][1] += ny * push;
                        any = true;
                    }
                }
            }
            if !any {
                break;
            }
        }
        return;
    }

    let max_r = radii.iter().copied().fold(4.0f32, f32::max);
    let cell = (max_r * 2.2 + pad + 4.0).max(16.0);
    let inv_cell = 1.0 / cell;
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::with_capacity(n);

    for _ in 0..iters {
        grid.clear();
        for (i, p) in pos.iter().enumerate() {
            let gx = (p[0] * inv_cell).floor() as i32;
            let gy = (p[1] * inv_cell).floor() as i32;
            grid.entry((gx, gy)).or_default().push(i);
        }
        let mut any = false;
        for i in 0..n {
            let gx = (pos[i][0] * inv_cell).floor() as i32;
            let gy = (pos[i][1] * inv_cell).floor() as i32;
            for dx_c in -1..=1 {
                for dy_c in -1..=1 {
                    if let Some(bucket) = grid.get(&(gx + dx_c, gy + dy_c)) {
                        for &j in bucket {
                            if j <= i {
                                continue;
                            }
                            let min_d = radii[i] + radii[j] + pad;
                            let dx = pos[j][0] - pos[i][0];
                            let dy = pos[j][1] - pos[i][1];
                            let d2 = dx * dx + dy * dy;
                            if d2 < min_d * min_d {
                                let d = d2.sqrt();
                                let (nx, ny) = if d > 1e-4 {
                                    (dx / d, dy / d)
                                } else {
                                    let a = (i * 17 + j * 31) as f32;
                                    (a.cos(), a.sin())
                                };
                                let push = (min_d - d) * 0.52;
                                pos[i][0] -= nx * push;
                                pos[i][1] -= ny * push;
                                pos[j][0] += nx * push;
                                pos[j][1] += ny * push;
                                any = true;
                            }
                        }
                    }
                }
            }
        }
        if !any {
            break;
        }
    }
}

#[inline]
fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

pub(crate) fn count_overlaps(pos: &[[f32; 2]], radii: &[f32]) -> usize {
    let n = pos.len();
    if n <= 1 {
        return 0;
    }
    if n <= 96 {
        let mut count = 0usize;
        for i in 0..n {
            for j in (i + 1)..n {
                let min_d = radii[i] + radii[j];
                let dx = pos[j][0] - pos[i][0];
                let dy = pos[j][1] - pos[i][1];
                if dx * dx + dy * dy < min_d * min_d {
                    count += 1;
                }
            }
        }
        return count;
    }
    let max_r = radii.iter().copied().fold(4.0f32, f32::max);
    let cell = (max_r * 2.2 + 4.0).max(16.0);
    let inv_cell = 1.0 / cell;
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::with_capacity(n);
    for (i, p) in pos.iter().enumerate() {
        grid.entry((
            (p[0] * inv_cell).floor() as i32,
            (p[1] * inv_cell).floor() as i32,
        ))
        .or_default()
        .push(i);
    }
    let mut count = 0usize;
    for i in 0..n {
        let gx = (pos[i][0] * inv_cell).floor() as i32;
        let gy = (pos[i][1] * inv_cell).floor() as i32;
        for dx_c in -1..=1 {
            for dy_c in -1..=1 {
                if let Some(bucket) = grid.get(&(gx + dx_c, gy + dy_c)) {
                    for &j in bucket {
                        if j <= i {
                            continue;
                        }
                        let min_d = radii[i] + radii[j];
                        let dx = pos[j][0] - pos[i][0];
                        let dy = pos[j][1] - pos[i][1];
                        if dx * dx + dy * dy < min_d * min_d {
                            count += 1;
                        }
                    }
                }
            }
        }
    }
    count
}

fn build_territory_order(
    graph: &NetworkGraph,
    config: &LayoutConfig,
    top_group: &[Option<String>],
) -> Vec<String> {
    let Some(first_key) = config.grouping_keys.first() else {
        return Vec::new();
    };
    let mut seen: Vec<String> = Vec::new();
    if let Some(def) = graph.attribute_defs.iter().find(|d| &d.key == first_key) {
        for val in &def.values {
            if top_group.iter().any(|g| g.as_deref() == Some(val.as_str())) {
                seen.push(val.clone());
            }
        }
    }
    for g in top_group.iter().flatten() {
        if !seen.contains(g) {
            seen.push(g.clone());
        }
    }
    seen
}

fn compute_betweenness(n: usize, adj: &[Vec<(usize, f32, usize)>]) -> Vec<f32> {
    if n <= 2 {
        return vec![0.0; n];
    }
    let mut cb = vec![0.0f32; n];
    // Deterministic landmark-pivoted Brandes for large graphs (<= 96 BFS runs at N=2000!)
    let sources: Vec<usize> = if n <= 220 {
        (0..n).collect()
    } else {
        let mut by_deg: Vec<usize> = (0..n).collect();
        by_deg.sort_by(|&a, &b| adj[b].len().cmp(&adj[a].len()).then_with(|| a.cmp(&b)));
        let mut picked: Vec<usize> = by_deg.into_iter().take(40).collect();
        let stride = (n / 56).max(1);
        for u in (0..n).step_by(stride) {
            if !picked.contains(&u) {
                picked.push(u);
            }
        }
        picked
    };
    let mut stack: Vec<usize> = Vec::with_capacity(n);
    let mut pred: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut sigma = vec![0.0f32; n];
    let mut d = vec![-1i32; n];
    let mut delta = vec![0.0f32; n];
    let mut q = VecDeque::with_capacity(n);

    for s in sources {
        stack.clear();
        for p in &mut pred {
            p.clear();
        }
        sigma.fill(0.0);
        d.fill(-1);
        delta.fill(0.0);
        q.clear();
        sigma[s] = 1.0;
        d[s] = 0;
        q.push_back(s);
        while let Some(v) = q.pop_front() {
            stack.push(v);
            for &(w, _, _) in &adj[v] {
                if d[w] < 0 {
                    q.push_back(w);
                    d[w] = d[v] + 1;
                }
                if d[w] == d[v] + 1 {
                    sigma[w] += sigma[v];
                    pred[w].push(v);
                }
            }
        }
        while let Some(w) = stack.pop() {
            for &v in &pred[w] {
                if sigma[w] > 0.0 {
                    delta[v] += (sigma[v] / sigma[w]) * (1.0 + delta[w]);
                }
            }
            if w != s {
                cb[w] += delta[w];
            }
        }
    }

    let max_val = cb.iter().copied().fold(0.0f32, f32::max);
    if max_val > 1e-6 {
        for x in &mut cb {
            *x /= max_val;
        }
    }
    cb
}

fn compute_organizer_hops(
    nodes: &[crate::model::PersonNode],
    adj: &[Vec<(usize, f32, usize)>],
) -> Vec<Option<u8>> {
    let n = nodes.len();
    let mut hops: Vec<Option<u8>> = vec![None; n];
    let mut q = VecDeque::new();
    for (u, node) in nodes.iter().enumerate() {
        if matches!(node.assessment, Assessment::Leader | Assessment::Activist) {
            hops[u] = Some(0);
            q.push_back(u);
        }
    }
    while let Some(u) = q.pop_front() {
        let cur = hops[u].unwrap_or(0);
        if cur >= 4 {
            continue;
        }
        for &(v, _, _) in &adj[u] {
            if hops[v].is_none() {
                hops[v] = Some(cur + 1);
                q.push_back(v);
            }
        }
    }
    hops
}

fn detect_communities(n: usize, adj: &[Vec<(usize, f32, usize)>]) -> Vec<usize> {
    let mut labels: Vec<usize> = (0..n).collect();
    if n <= 3 {
        return labels;
    }
    for _ in 0..16 {
        let mut changed = false;
        for u in 0..n {
            if adj[u].is_empty() {
                continue;
            }
            let mut votes: BTreeMap<usize, f32> = BTreeMap::new();
            for &(v, w, _) in &adj[u] {
                *votes.entry(labels[v]).or_insert(0.0) += w;
            }
            if let Some((&best_lbl, _)) = votes
                .iter()
                .max_by(|a, b| a.1.total_cmp(b.1).then_with(|| b.0.cmp(a.0)))
            {
                if best_lbl != labels[u] {
                    labels[u] = best_lbl;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut map: BTreeMap<usize, usize> = BTreeMap::new();
    for l in &mut labels {
        let next_id = map.len();
        let id = *map.entry(*l).or_insert(next_id);
        *l = id;
    }
    labels
}

fn find_connected_components(n: usize, adj: &[Vec<(usize, f32, usize)>]) -> (Vec<usize>, usize) {
    let mut comp = vec![usize::MAX; n];
    let mut next_c = 0usize;
    let mut best_c = 0usize;
    let mut best_size = 0usize;
    let mut q = VecDeque::new();
    for s in 0..n {
        if comp[s] != usize::MAX {
            continue;
        }
        let cid = next_c;
        next_c += 1;
        let mut size = 0usize;
        comp[s] = cid;
        q.push_back(s);
        while let Some(u) = q.pop_front() {
            size += 1;
            for &(v, _, _) in &adj[u] {
                if comp[v] == usize::MAX {
                    comp[v] = cid;
                    q.push_back(v);
                }
            }
        }
        if size > best_size {
            best_size = size;
            best_c = cid;
        }
    }
    (comp, best_c)
}
