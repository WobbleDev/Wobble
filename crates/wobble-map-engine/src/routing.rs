use crate::layout::FloorplanMeta;
use crate::model::{ConcourseBridge, HullContour, NetworkGraph, PositionedNode, RoutedEdge};
use std::collections::{BTreeMap, BTreeSet};

pub struct RoutingOutput {
    pub edges: Vec<RoutedEdge>,
    pub concourses: Vec<ConcourseBridge>,
    pub cross_group_edges: usize,
    pub edge_crossings: usize,
    pub intra_crossings: usize,
    pub inter_crossings: usize,
    pub min_crossing_angle_deg: f32,
    pub used_concourses: bool,
}

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) -> bool {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return false;
        }
        self.parent[rb] = ra;
        true
    }
}

/// Grouped maps use channel routing. Free ties begin straight and bend only for clearance.
pub fn route_edges(
    graph: &NetworkGraph,
    nodes: &mut [PositionedNode],
    id_to_idx: &BTreeMap<String, usize>,
    hulls: &[HullContour],
    floorplan: Option<&FloorplanMeta>,
    lane_spacing: f32,
) -> RoutingOutput {
    let n = nodes.len();
    let e_len = graph.edges.len();
    let pitch = lane_spacing.clamp(5.5, 10.0);

    // 1. Structural Spine Extraction (MST + strongest sub-group bridge)
    let mut is_cross_group = vec![false; e_len];
    let mut is_cross_subgroup = vec![false; e_len];
    let mut local_edges: Vec<(usize, usize, usize, f32)> = Vec::new();
    let mut cross_edges: Vec<(usize, usize, usize)> = Vec::new();

    for (idx, edge) in graph.edges.iter().enumerate() {
        let (Some(&u), Some(&v)) = (id_to_idx.get(&edge.source), id_to_idx.get(&edge.target))
        else {
            continue;
        };
        if floorplan.is_some() {
            if nodes[u].hull_id != nodes[v].hull_id
                && nodes[u].hull_id.is_some()
                && nodes[v].hull_id.is_some()
            {
                is_cross_group[idx] = true;
                cross_edges.push((idx, u, v));
                continue;
            }
            if nodes[u].sub_hull_id != nodes[v].sub_hull_id {
                is_cross_subgroup[idx] = true;
            }
        }
        let hub_score = edge.weight * 2.0 + ((nodes[u].degree + nodes[v].degree) as f32) * 0.08;
        local_edges.push((idx, u, v, hub_score));
    }

    let mut is_spine = vec![false; e_len];
    for &(idx, _, _) in &cross_edges {
        is_spine[idx] = true;
    }
    let mut sorted_local = local_edges.clone();
    sorted_local.sort_by(|a, b| b.3.total_cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
    let mut uf = UnionFind::new(n);
    for &(idx, u, v, _) in &sorted_local {
        if uf.union(u, v) {
            is_spine[idx] = true;
        }
    }
    let mut seen_sub_pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for &(idx, u, v, _) in &sorted_local {
        if is_spine[idx] || !is_cross_subgroup[idx] {
            continue;
        }
        if let (Some(sa), Some(sb)) = (&nodes[u].sub_hull_id, &nodes[v].sub_hull_id) {
            let pair = if sa < sb {
                (sa.clone(), sb.clone())
            } else {
                (sb.clone(), sa.clone())
            };
            if seen_sub_pairs.insert(pair) {
                is_spine[idx] = true;
            }
        }
    }

    let mut routed_points: Vec<Vec<[f32; 2]>> = vec![Vec::new(); e_len];
    let mut is_spline = vec![false; e_len];
    let mut channel_ids: Vec<Option<String>> = vec![None; e_len];
    let mut lane_indices = vec![0i32; e_len];
    let mut lane_counts = vec![1usize; e_len];

    let mut concourses: Vec<ConcourseBridge> = Vec::new();
    let mut used_concourses = false;

    if let Some(fp) = floorplan {
        if n >= 80 && cross_edges.len() >= 14 {
            // ================================================================
            // LARGE-SCALE ARCHITECTURAL CONCOURSE BRIDGES (`Campus` / `Metropolis`)
            // Clean perimeter portals + VCG-ordered width-proportional engraved ribbons
            // + individual branch highlighting on hover/select/isolate/zoom!
            // ================================================================
            concourses = route_concourse_bridges(
                &cross_edges,
                graph,
                nodes,
                fp,
                &mut routed_points,
                &mut is_spline,
                &mut channel_ids,
                &mut lane_indices,
                &mut lane_counts,
            );
            used_concourses = !concourses.is_empty();
        } else {
            // ================================================================
            // SMALL/MEDIUM-SCALE UNIFORM VLSI PARALLEL RAIL ROUTER (`Micro` / `Atelier`)
            // One globally uniform rail pitch across all canals, rounded circular
            // fillets, exact VCG crossing minimization, & staggered sub-room gutters!
            // ================================================================
            route_vlsi_canals(
                &cross_edges,
                graph,
                nodes,
                fp,
                pitch,
                &mut routed_points,
                &mut is_spline,
                &mut channel_ids,
                &mut lane_indices,
                &mut lane_counts,
            );
        }
    }

    // Every ordinary tie starts straight. Clearance introduces a bend only
    // when an unrelated worker obstructs its path.
    for &(idx, u, v, _) in &local_edges {
        let a = [nodes[u].x, nodes[u].y];
        let b = [nodes[v].x, nodes[v].y];
        routed_points[idx] = straight(a, b);
    }

    let mut edges = Vec::with_capacity(e_len);
    let mut cross_group_edges = 0usize;
    for (idx, edge) in graph.edges.iter().enumerate() {
        if is_cross_group[idx] {
            cross_group_edges += 1;
        }
        let overview_alpha = if floorplan.is_some() {
            if is_cross_group[idx] {
                0.46
            } else if is_cross_subgroup[idx] {
                0.32
            } else {
                0.18
            }
        } else if let (Some(&i), Some(&j)) =
            (id_to_idx.get(&edge.source), id_to_idx.get(&edge.target))
        {
            let (a, b) = (&nodes[i], &nodes[j]);
            let base = if a.region_id != b.region_id {
                0.46
            } else if a.community_id != b.community_id {
                0.32
            } else {
                0.18
            };
            // Long spans already cover more pixels. Limit their accumulated
            // ink while keeping the contrast order across all three tiers.
            let span = (a.x - b.x).hypot(a.y - b.y);
            let fade = ((span - 220.) / (span + 350.)).max(0.);
            0.18 + (base - 0.18) * (1. - 0.68 * fade)
        } else {
            0.18
        };
        edges.push(RoutedEdge {
            overview_alpha,
            index: idx,
            source: edge.source.clone(),
            target: edge.target.clone(),
            weight: edge.weight,
            kind: edge.kind.clone(),
            is_cross_group: is_cross_group[idx],
            is_cross_subgroup: is_cross_subgroup[idx],
            is_spine: is_spine[idx],
            channel_id: channel_ids[idx].take(),
            lane_index: lane_indices[idx],
            lane_count: lane_counts[idx],
            is_spline: is_spline[idx],
            direct_control: None,
            points: std::mem::take(&mut routed_points[idx]),
        });
    }

    let bounds = crate::compute_scene_bounds(nodes, hulls, &edges);
    crate::clearance::refine(nodes, id_to_idx, &mut edges, floorplan, bounds);
    if floorplan.is_none() && n > 140 {
        crate::clearance::bundles::route(nodes, id_to_idx, &mut edges, bounds);
    }
    let (intra_crossings, inter_crossings, min_crossing_angle_deg) =
        compute_crossings(&edges, id_to_idx);

    RoutingOutput {
        edges,
        concourses,
        cross_group_edges,
        edge_crossings: intra_crossings + inter_crossings,
        intra_crossings,
        inter_crossings,
        min_crossing_angle_deg,
        used_concourses,
    }
}

// ============================================================================
// 1. VCG CROSSING-MINIMAL VLSI CHANNEL ROUTER WITH CIRCULAR-ARC FILLETS
// ============================================================================

#[derive(Clone, Copy)]
struct CanalJob {
    e_idx: usize,
    u: usize,
    v: usize,
    /// Coordinate along the canal axis for endpoint `u` (y for V-canal, x for H-canal)
    coord_u: f32,
    /// Coordinate along the canal axis for endpoint `v` (y for V-canal, x for H-canal)
    coord_v: f32,
    /// Side of the canal for `u`: `0` = West/North, `1` = East/South
    side_u: u8,
    /// Side of the canal for `v`: `0` = West/North, `1` = East/South
    side_v: u8,
}

impl CanalJob {
    #[inline]
    fn lo(&self) -> f32 {
        self.coord_u.min(self.coord_v)
    }
    #[inline]
    fn hi(&self) -> f32 {
        self.coord_u.max(self.coord_v)
    }
}

#[allow(clippy::too_many_arguments)]
fn route_vlsi_canals(
    cross_edges: &[(usize, usize, usize)],
    graph: &NetworkGraph,
    nodes: &[PositionedNode],
    fp: &FloorplanMeta,
    pitch: f32,
    routed_points: &mut [Vec<[f32; 2]>],
    is_spline: &mut [bool],
    channel_ids: &mut [Option<String>],
    lane_indices: &mut [i32],
    lane_counts: &mut [usize],
) {
    if cross_edges.is_empty() {
        return;
    }

    // Group cross-department bridges by their exact shared Vertical or Horizontal Canal band.
    // Quantized key `(lo_i32, hi_i32)` merges aligned canal segments (e.g. MOH<->FOH and BOH<->FOH
    // share the full-height Central Vertical Canal in non-overlapping upper/lower Y ranges!).
    let mut v_canals: BTreeMap<(i32, i32), ([f32; 2], Vec<CanalJob>)> = BTreeMap::new();
    let mut h_canals: BTreeMap<(i32, i32), ([f32; 2], Vec<CanalJob>)> = BTreeMap::new();
    let mut fallback_edges: Vec<(usize, usize, usize)> = Vec::new();

    for &(e_idx, u, v) in cross_edges {
        let (Some(hu), Some(hv)) = (nodes[u].hull_id.as_deref(), nodes[v].hull_id.as_deref())
        else {
            fallback_edges.push((e_idx, u, v));
            continue;
        };
        let (Some(&ra), Some(&rb)) = (fp.l0_rects.get(hu), fp.l0_rects.get(hv)) else {
            fallback_edges.push((e_idx, u, v));
            continue;
        };

        let side = crate::layout::direct_canal_side(&ra, &rb);
        let mut routed_direct = false;

        if matches!(side, Some(2) | Some(3)) {
            let x_lo = ra.x1.min(rb.x1);
            let x_hi = ra.x0.max(rb.x0);
            let y_min = ra.y0.min(rb.y0);
            let y_max = ra.y1.max(rb.y1);
            let blocked_by_plate = fp.l0_rects.iter().any(|(hid, rc)| {
                hid != hu
                    && hid != hv
                    && rc.x0 < x_hi - 4.0
                    && rc.x1 > x_lo + 4.0
                    && rc.y0 < y_max - 4.0
                    && rc.y1 > y_min + 4.0
            });
            if !blocked_by_plate && x_hi - x_lo >= 12.0 {
                let (left_u, right_v) = if ra.cx() <= rb.cx() { (u, v) } else { (v, u) };
                let key = (
                    (x_lo * 0.5).round() as i32 * 2,
                    (x_hi * 0.5).round() as i32 * 2,
                );
                let entry = v_canals
                    .entry(key)
                    .or_insert_with(|| ([x_lo, x_hi], Vec::new()));
                entry.1.push(CanalJob {
                    e_idx,
                    u: left_u,
                    v: right_v,
                    coord_u: nodes[left_u].y,
                    coord_v: nodes[right_v].y,
                    side_u: 0,
                    side_v: 1,
                });
                routed_direct = true;
            }
        } else if matches!(side, Some(0) | Some(1)) {
            let y_lo = ra.y1.min(rb.y1);
            let y_hi = ra.y0.max(rb.y0);
            let x_min = ra.x0.min(rb.x0);
            let x_max = ra.x1.max(rb.x1);
            let blocked_by_plate = fp.l0_rects.iter().any(|(hid, rc)| {
                hid != hu
                    && hid != hv
                    && rc.y0 < y_hi - 4.0
                    && rc.y1 > y_lo + 4.0
                    && rc.x0 < x_max - 4.0
                    && rc.x1 > x_min + 4.0
            });
            if !blocked_by_plate && y_hi - y_lo >= 12.0 {
                let (top_u, bot_v) = if ra.cy() <= rb.cy() { (u, v) } else { (v, u) };
                let key = (
                    (y_lo * 0.5).round() as i32 * 2,
                    (y_hi * 0.5).round() as i32 * 2,
                );
                let entry = h_canals
                    .entry(key)
                    .or_insert_with(|| ([y_lo, y_hi], Vec::new()));
                entry.1.push(CanalJob {
                    e_idx,
                    u: top_u,
                    v: bot_v,
                    coord_u: nodes[top_u].x,
                    coord_v: nodes[bot_v].x,
                    side_u: 0,
                    side_v: 1,
                });
                routed_direct = true;
            }
        }

        if !routed_direct {
            // Diagonal or multi-column/multi-row bridge -> route through nearest Horizontal Boulevard!
            let mid_y = (nodes[u].y + nodes[v].y) * 0.5;
            let chosen_h = fp
                .h_canal_bands
                .iter()
                .copied()
                .min_by(|a, b| {
                    let da = ((a[0] + a[1]) * 0.5 - mid_y).abs();
                    let db = ((b[0] + b[1]) * 0.5 - mid_y).abs();
                    da.total_cmp(&db)
                })
                .or(fp.main_h_canal);

            if let Some([hy_lo, hy_hi]) = chosen_h {
                let hy_mid = (hy_lo + hy_hi) * 0.5;
                let (first_u, second_v) = if nodes[u].y <= nodes[v].y {
                    (u, v)
                } else {
                    (v, u)
                };
                let su = if nodes[first_u].y <= hy_mid { 0 } else { 1 };
                let sv = if nodes[second_v].y <= hy_mid { 0 } else { 1 };
                let key = (
                    (hy_lo * 0.5).round() as i32 * 2,
                    (hy_hi * 0.5).round() as i32 * 2,
                );
                let entry = h_canals
                    .entry(key)
                    .or_insert_with(|| ([hy_lo, hy_hi], Vec::new()));
                entry.1.push(CanalJob {
                    e_idx,
                    u: first_u,
                    v: second_v,
                    coord_u: nodes[first_u].x,
                    coord_v: nodes[second_v].x,
                    side_u: su,
                    side_v: sv,
                });
            } else {
                fallback_edges.push((e_idx, u, v));
            }
        }
    }

    // --- 1. SOLVE TRACK ASSIGNMENTS ACROSS ALL CANALS FIRST FOR ONE GLOBAL UNIFORM RAIL PITCH `P`! ---
    #[allow(clippy::type_complexity)]
    let mut solved_v: Vec<([f32; 2], Vec<CanalJob>, Vec<usize>, usize)> = Vec::new();
    #[allow(clippy::type_complexity)]
    let mut solved_h: Vec<([f32; 2], Vec<CanalJob>, Vec<usize>, usize)> = Vec::new();
    let mut uniform_pitch = pitch.clamp(6.0, 7.6);

    for (_, ([vx_lo, vx_hi], mut jobs)) in v_canals {
        // Preliminary partner-order micro-offset so VCG knows shared-hub separation
        apply_prelim_hub_fanning(&mut jobs, nodes, true);
        let canal_w = (vx_hi - vx_lo).max(28.0);
        let max_comfy = ((canal_w - 22.0) / 6.5).floor().clamp(1.0, 13.0) as usize;
        let (mut slots, mut nt) = assign_vcg_optimal_tracks(&jobs, max_comfy);
        compact_ghost_gaps(&jobs, &mut slots, &mut nt);
        let max_p = (canal_w - 22.0) / (nt.max(1) as f32);
        uniform_pitch = uniform_pitch.min(max_p);
        solved_v.push(([vx_lo, vx_hi], jobs, slots, nt));
    }

    for (_, ([hy_lo, hy_hi], mut jobs)) in h_canals {
        apply_prelim_hub_fanning(&mut jobs, nodes, false);
        let canal_h = (hy_hi - hy_lo).max(28.0);
        let max_comfy = ((canal_h - 22.0) / 6.5).floor().clamp(1.0, 13.0) as usize;
        let (mut slots, mut nt) = assign_vcg_optimal_tracks(&jobs, max_comfy);
        compact_ghost_gaps(&jobs, &mut slots, &mut nt);
        let max_p = (canal_h - 22.0) / (nt.max(1) as f32);
        uniform_pitch = uniform_pitch.min(max_p);
        solved_h.push(([hy_lo, hy_hi], jobs, slots, nt));
    }

    // ONE SINGLE UNIFIED RAIL PITCH `P` ACROSS EVERY CANAL, HUB FAN, AND SUB-ROOM GUTTER!
    uniform_pitch = uniform_pitch.clamp(5.8, 7.6);
    const R_STD: f32 = 9.0;
    let mut v_gutter_slots: BTreeMap<i32, usize> = BTreeMap::new();
    let mut h_gutter_slots: BTreeMap<i32, usize> = BTreeMap::new();

    // --- 2. EMIT VERTICAL CANAL RAILS (Uniform Pitch P + Rounded bends + True Local Concentric Fans) ---
    for (ci, ([vx_lo, vx_hi], mut jobs, slot_of, num_tracks)) in solved_v.into_iter().enumerate() {
        let chan_id = format!("vc:{ci}");
        let vx_center = (vx_lo + vx_hi) * 0.5;
        let (stem_needs_manifold, fan_ranks) =
            apply_concentric_hub_fanning(&mut jobs, &slot_of, nodes, true, uniform_pitch);

        for (ji, job) in jobs.iter().enumerate() {
            let slot = slot_of[ji];
            let x_track =
                vx_center + (slot as f32 - (num_tracks as f32 - 1.0) * 0.5) * uniform_pitch;
            let pu_center = [nodes[job.u].x, nodes[job.u].y];
            let pv_center = [nodes[job.v].x, nodes[job.v].y];
            let pu = [nodes[job.u].x, job.coord_u];
            let pv = [nodes[job.v].x, job.coord_v];

            let mut raw_poly: Vec<[f32; 2]> = Vec::with_capacity(8);
            if stem_needs_manifold[ji].0 {
                let dir = if x_track >= pu_center[0] { 1.0 } else { -1.0 };
                let x_m = pu_center[0] + dir * (nodes[job.u].radius + uniform_pitch);
                raw_poly.push(pu_center);
                raw_poly.push([x_m, pu_center[1]]);
                raw_poly.push([x_m, pu[1]]);
            } else {
                raw_poly.push(pu);
            }

            let y_dep_gutter = subroom_gutter_y(job.u, pu[0], x_track, pu[1], nodes, fp)
                .map(|gy| stagger_gutter(gy, uniform_pitch, &mut h_gutter_slots));
            let y_arr_gutter = subroom_gutter_y(job.v, x_track, pv[0], pv[1], nodes, fp)
                .map(|gy| stagger_gutter(gy, uniform_pitch, &mut h_gutter_slots));

            if y_dep_gutter.is_none()
                && y_arr_gutter.is_none()
                && (pu[1] - pv[1]).abs() < 6.0
                && !horizontal_leg_clips_dot(
                    pu[0],
                    pv[0],
                    (pu[1] + pv[1]) * 0.5,
                    job.u,
                    job.v,
                    nodes,
                )
            {
                // Snap near-collinear opposing dots (< 6px offset) straight across — ZERO micro-jog kinks!
                if stem_needs_manifold[ji].1 {
                    let dir = if x_track <= pv_center[0] { -1.0 } else { 1.0 };
                    let x_m = pv_center[0] + dir * (nodes[job.v].radius + uniform_pitch);
                    raw_poly.push([x_m, pv[1]]);
                    raw_poly.push([x_m, pv_center[1]]);
                    raw_poly.push(pv_center);
                } else {
                    raw_poly.push(pv);
                }
            } else {
                let y_dep = y_dep_gutter.unwrap_or_else(|| {
                    clear_horizontal_leg_y(
                        pu[0],
                        x_track,
                        pu[1],
                        uniform_pitch,
                        job.u,
                        job.v,
                        nodes,
                    )
                });
                let y_arr = y_arr_gutter.unwrap_or_else(|| {
                    clear_horizontal_leg_y(
                        x_track,
                        pv[0],
                        pv[1],
                        uniform_pitch,
                        job.u,
                        job.v,
                        nodes,
                    )
                });

                if (y_dep - pu[1]).abs() > 1.0 {
                    let mid_x = if pu[0] < x_track {
                        (pu[0] + uniform_pitch * 2.5).min(x_track - uniform_pitch * 1.5)
                    } else {
                        (pu[0] - uniform_pitch * 2.5).max(x_track + uniform_pitch * 1.5)
                    };
                    raw_poly.push([mid_x, pu[1]]);
                    raw_poly.push([mid_x, y_dep]);
                }
                raw_poly.push([x_track, y_dep]);
                raw_poly.push([x_track, y_arr]);
                if (y_arr - pv[1]).abs() > 1.0 {
                    let mid_x = if pv[0] > x_track {
                        (pv[0] - uniform_pitch * 2.5).max(x_track + uniform_pitch * 1.5)
                    } else {
                        (pv[0] + uniform_pitch * 2.5).min(x_track - uniform_pitch * 1.5)
                    };
                    raw_poly.push([mid_x, y_arr]);
                    raw_poly.push([mid_x, pv[1]]);
                }
                if stem_needs_manifold[ji].1 {
                    let dir = if x_track <= pv_center[0] { -1.0 } else { 1.0 };
                    let x_m = pv_center[0] + dir * (nodes[job.v].radius + uniform_pitch);
                    raw_poly.push([x_m, pv[1]]);
                    raw_poly.push([x_m, pv_center[1]]);
                    raw_poly.push(pv_center);
                } else {
                    raw_poly.push(pv);
                }
            }

            let filleted = fillet_orthogonal_precision(
                &raw_poly,
                fan_ranks[ji].0,
                fan_ranks[ji].1,
                uniform_pitch,
                R_STD,
            );
            store_oriented_edge(
                job.e_idx,
                job.u,
                graph,
                nodes,
                filleted,
                routed_points,
                is_spline,
            );
            channel_ids[job.e_idx] = Some(chan_id.clone());
            lane_indices[job.e_idx] = slot as i32;
            lane_counts[job.e_idx] = num_tracks;
        }
    }

    // --- 3. EMIT HORIZONTAL CANAL RAILS (Uniform Pitch P + Rounded bends + True Local Concentric Fans) ---
    for (ci, ([hy_lo, hy_hi], mut jobs, slot_of, num_tracks)) in solved_h.into_iter().enumerate() {
        let chan_id = format!("hc:{ci}");
        let hy_center = (hy_lo + hy_hi) * 0.5;
        let (stem_needs_manifold, fan_ranks) =
            apply_concentric_hub_fanning(&mut jobs, &slot_of, nodes, false, uniform_pitch);

        for (ji, job) in jobs.iter().enumerate() {
            let slot = slot_of[ji];
            let y_track =
                hy_center + (slot as f32 - (num_tracks as f32 - 1.0) * 0.5) * uniform_pitch;
            let pu_center = [nodes[job.u].x, nodes[job.u].y];
            let pv_center = [nodes[job.v].x, nodes[job.v].y];
            let pu = [job.coord_u, nodes[job.u].y];
            let pv = [job.coord_v, nodes[job.v].y];

            let mut raw_poly: Vec<[f32; 2]> = Vec::with_capacity(8);
            if stem_needs_manifold[ji].0 {
                let dir = if y_track >= pu_center[1] { 1.0 } else { -1.0 };
                let y_m = pu_center[1] + dir * (nodes[job.u].radius + uniform_pitch);
                raw_poly.push(pu_center);
                raw_poly.push([pu_center[0], y_m]);
                raw_poly.push([pu[0], y_m]);
            } else {
                raw_poly.push(pu);
            }

            let x_dep_gutter = subroom_gutter_x(job.u, pu[1], y_track, pu[0], nodes, fp)
                .map(|gx| stagger_gutter(gx, uniform_pitch, &mut v_gutter_slots));
            let x_arr_gutter = subroom_gutter_x(job.v, y_track, pv[1], pv[0], nodes, fp)
                .map(|gx| stagger_gutter(gx, uniform_pitch, &mut v_gutter_slots));

            if x_dep_gutter.is_none()
                && x_arr_gutter.is_none()
                && job.side_u != job.side_v
                && (pu[0] - pv[0]).abs() < 6.0
                && !vertical_leg_clips_dot(pu[1], pv[1], (pu[0] + pv[0]) * 0.5, job.u, job.v, nodes)
            {
                // Snap near-collinear opposing dots (< 6px offset) straight across — ZERO 2.5px micro-jogs!
                if stem_needs_manifold[ji].1 {
                    let dir = if y_track <= pv_center[1] { -1.0 } else { 1.0 };
                    let y_m = pv_center[1] + dir * (nodes[job.v].radius + uniform_pitch);
                    raw_poly.push([pv[0], y_m]);
                    raw_poly.push([pv_center[0], y_m]);
                    raw_poly.push(pv_center);
                } else {
                    raw_poly.push(pv);
                }
            } else {
                let x_dep = x_dep_gutter.unwrap_or_else(|| {
                    clear_vertical_leg_x(pu[1], y_track, pu[0], uniform_pitch, job.u, job.v, nodes)
                });
                let x_arr = x_arr_gutter.unwrap_or_else(|| {
                    clear_vertical_leg_x(y_track, pv[1], pv[0], uniform_pitch, job.u, job.v, nodes)
                });

                if (x_dep - pu[0]).abs() > 1.0 {
                    let mid_y = if pu[1] < y_track {
                        (pu[1] + uniform_pitch * 2.5).min(y_track - uniform_pitch * 1.5)
                    } else {
                        (pu[1] - uniform_pitch * 2.5).max(y_track + uniform_pitch * 1.5)
                    };
                    raw_poly.push([pu[0], mid_y]);
                    raw_poly.push([x_dep, mid_y]);
                }
                raw_poly.push([x_dep, y_track]);
                raw_poly.push([x_arr, y_track]);
                if (x_arr - pv[0]).abs() > 1.0 {
                    let mid_y = if pv[1] > y_track {
                        (pv[1] - uniform_pitch * 2.5).max(y_track + uniform_pitch * 1.5)
                    } else {
                        (pv[1] + uniform_pitch * 2.5).min(y_track - uniform_pitch * 1.5)
                    };
                    raw_poly.push([x_arr, mid_y]);
                    raw_poly.push([pv[0], mid_y]);
                }
                if stem_needs_manifold[ji].1 {
                    let dir = if y_track <= pv_center[1] { -1.0 } else { 1.0 };
                    let y_m = pv_center[1] + dir * (nodes[job.v].radius + uniform_pitch);
                    raw_poly.push([pv[0], y_m]);
                    raw_poly.push([pv_center[0], y_m]);
                    raw_poly.push(pv_center);
                } else {
                    raw_poly.push(pv);
                }
            }

            let filleted = fillet_orthogonal_precision(
                &raw_poly,
                fan_ranks[ji].0,
                fan_ranks[ji].1,
                uniform_pitch,
                R_STD,
            );
            store_oriented_edge(
                job.e_idx,
                job.u,
                graph,
                nodes,
                filleted,
                routed_points,
                is_spline,
            );
            channel_ids[job.e_idx] = Some(chan_id.clone());
            lane_indices[job.e_idx] = slot as i32;
            lane_counts[job.e_idx] = num_tracks;
        }
    }

    // Fallback (edge cases with ungrouped bridges)
    for (e_idx, u, v) in fallback_edges {
        let pu = [nodes[u].x, nodes[u].y];
        let pv = [nodes[v].x, nodes[v].y];
        routed_points[e_idx] = straight(pu, pv);
        is_spline[e_idx] = false;
    }
}

fn stagger_gutter(base: f32, pitch: f32, slots: &mut BTreeMap<i32, usize>) -> f32 {
    let key = (base / 8.0).round() as i32;
    let slot = *slots.entry(key).and_modify(|c| *c += 1).or_insert(0);
    // Spread stems sharing an inter-sub-room margin at the EXACT SAME rail pitch `P`!
    let signed = if slot == 0 {
        0.0
    } else if slot % 2 == 1 {
        slot.div_ceil(2) as f32 * pitch
    } else {
        -((slot / 2) as f32) * pitch
    };
    base + signed.clamp(-pitch * 2.0, pitch * 2.0)
}

// ============================================================================
// 1B. ARCHITECTURAL CONCOURSE BRIDGE ROUTER (`Campus` / `Metropolis`, N > 160)
// Replaces colliding walls of individual rebar wires with clean Perimeter Portals
// + VCG-ordered width-proportional engraved ribbons + smooth individual capillaries!
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn route_concourse_bridges(
    cross_edges: &[(usize, usize, usize)],
    graph: &NetworkGraph,
    nodes: &[PositionedNode],
    fp: &FloorplanMeta,
    routed_points: &mut [Vec<[f32; 2]>],
    is_spline: &mut [bool],
    channel_ids: &mut [Option<String>],
    lane_indices: &mut [i32],
    lane_counts: &mut [usize],
) -> Vec<ConcourseBridge> {
    struct PairDraft {
        hull_a: String,
        hull_b: String,
        edges: Vec<(usize, usize, usize)>, // (e_idx, u_in_a, v_in_b)
        is_vertical: bool,
        canal_key: (i32, i32),
        band: [f32; 2],
        /// Plate wall side (`0=N, 1=S, 2=W, 3=E`) for hull_a and hull_b
        wall_a: u8,
        wall_b: u8,
        /// Side relative to the canal (`0=West/North`, `1=East/South`)
        cside_a: u8,
        cside_b: u8,
        portal_a: [f32; 2],
        portal_b: [f32; 2],
        partner_sort_a: f32,
        partner_sort_b: f32,
    }

    // 1. Group cross-department bridges by unordered department pair `(hull_a < hull_b)`
    #[allow(clippy::type_complexity)]
    let mut grouped: BTreeMap<(String, String), Vec<(usize, usize, usize)>> = BTreeMap::new();
    for &(e_idx, u, v) in cross_edges {
        let (Some(hu), Some(hv)) = (nodes[u].hull_id.as_deref(), nodes[v].hull_id.as_deref())
        else {
            continue;
        };
        if hu < hv {
            grouped
                .entry((hu.to_owned(), hv.to_owned()))
                .or_default()
                .push((e_idx, u, v));
        } else {
            grouped
                .entry((hv.to_owned(), hu.to_owned()))
                .or_default()
                .push((e_idx, v, u));
        }
    }

    let mut drafts: Vec<PairDraft> = Vec::with_capacity(grouped.len());

    // 2. Classify each department pair onto its exact shared Canal & Plate Walls!
    for ((hull_a, hull_b), edges) in grouped {
        let (Some(&ra), Some(&rb)) = (fp.l0_rects.get(&hull_a), fp.l0_rects.get(&hull_b)) else {
            continue;
        };
        let side = crate::layout::direct_canal_side(&ra, &rb);
        let mut classified = false;
        let mut is_vertical = false;
        let mut band = [0.0f32, 0.0f32];
        let mut wall_a = 1u8;
        let mut wall_b = 0u8;
        let mut cside_a = 0u8;
        let mut cside_b = 1u8;

        if matches!(side, Some(2) | Some(3)) {
            let x_lo = ra.x1.min(rb.x1);
            let x_hi = ra.x0.max(rb.x0);
            let y_min = ra.y0.min(rb.y0);
            let y_max = ra.y1.max(rb.y1);
            let blocked = fp.l0_rects.iter().any(|(hid, rc)| {
                hid != &hull_a
                    && hid != &hull_b
                    && rc.x0 < x_hi - 4.0
                    && rc.x1 > x_lo + 4.0
                    && rc.y0 < y_max - 4.0
                    && rc.y1 > y_min + 4.0
            });
            if !blocked && x_hi - x_lo >= 12.0 {
                is_vertical = true;
                band = [x_lo, x_hi];
                if ra.cx() <= rb.cx() {
                    wall_a = 3; // East wall of A
                    wall_b = 2; // West wall of B
                    cside_a = 0;
                    cside_b = 1;
                } else {
                    wall_a = 2; // West wall of A
                    wall_b = 3; // East wall of B
                    cside_a = 1;
                    cside_b = 0;
                }
                classified = true;
            }
        } else if matches!(side, Some(0) | Some(1)) {
            let y_lo = ra.y1.min(rb.y1);
            let y_hi = ra.y0.max(rb.y0);
            let x_min = ra.x0.min(rb.x0);
            let x_max = ra.x1.max(rb.x1);
            let blocked = fp.l0_rects.iter().any(|(hid, rc)| {
                hid != &hull_a
                    && hid != &hull_b
                    && rc.y0 < y_hi - 4.0
                    && rc.y1 > y_lo + 4.0
                    && rc.x0 < x_max - 4.0
                    && rc.x1 > x_min + 4.0
            });
            if !blocked && y_hi - y_lo >= 12.0 {
                is_vertical = false;
                band = [y_lo, y_hi];
                if ra.cy() <= rb.cy() {
                    wall_a = 1; // South wall of A
                    wall_b = 0; // North wall of B
                    cside_a = 0;
                    cside_b = 1;
                } else {
                    wall_a = 0; // North wall of A
                    wall_b = 1; // South wall of B
                    cside_a = 1;
                    cside_b = 0;
                }
                classified = true;
            }
        }

        if !classified {
            // Diagonal or multi-column boulevard bridge
            let mid_y = (ra.cy() + rb.cy()) * 0.5;
            let chosen_h = fp
                .h_canal_bands
                .iter()
                .copied()
                .min_by(|a, b| {
                    let da = ((a[0] + a[1]) * 0.5 - mid_y).abs();
                    let db = ((b[0] + b[1]) * 0.5 - mid_y).abs();
                    da.total_cmp(&db)
                })
                .or(fp.main_h_canal);
            let Some(h_band) = chosen_h else {
                continue;
            };
            let h_mid = (h_band[0] + h_band[1]) * 0.5;
            is_vertical = false;
            band = h_band;
            if ra.cy() <= h_mid {
                wall_a = 1; // South wall of A
                cside_a = 0;
            } else {
                wall_a = 0; // North wall of A
                cside_a = 1;
            }
            if rb.cy() <= h_mid {
                wall_b = 1; // South wall of B
                cside_b = 0;
            } else {
                wall_b = 0; // North wall of B
                cside_b = 1;
            }
        }

        let canal_key = (
            (band[0] * 0.5).round() as i32 * 2,
            (band[1] * 0.5).round() as i32 * 2,
        );
        let partner_sort_a = if wall_a <= 1 { rb.cx() } else { rb.cy() };
        let partner_sort_b = if wall_b <= 1 { ra.cx() } else { ra.cy() };

        drafts.push(PairDraft {
            hull_a,
            hull_b,
            edges,
            is_vertical,
            canal_key,
            band,
            wall_a,
            wall_b,
            cside_a,
            cside_b,
            portal_a: [ra.cx(), ra.cy()],
            portal_b: [rb.cx(), rb.cy()],
            partner_sort_a,
            partner_sort_b,
        });
    }

    // 3. Stagger Perimeter Portals cleanly along EVERY `(hull_id, wall_side)` sorted by partner coordinate!
    // Guarantees zero overlapping portals AND zero twisted exits!
    #[allow(clippy::type_complexity)]
    let mut wall_portals: BTreeMap<(String, u8), Vec<(usize, bool, f32)>> = BTreeMap::new();
    for (di, d) in drafts.iter().enumerate() {
        wall_portals
            .entry((d.hull_a.clone(), d.wall_a))
            .or_default()
            .push((di, true, d.partner_sort_a));
        wall_portals
            .entry((d.hull_b.clone(), d.wall_b))
            .or_default()
            .push((di, false, d.partner_sort_b));
    }

    for ((hull_id, wall), mut list) in wall_portals {
        let Some(&rect) = fp.l0_rects.get(&hull_id) else {
            continue;
        };
        list.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
        let p = list.len();
        let (span_lo, span_hi) = if wall <= 1 {
            (rect.x0, rect.x1)
        } else {
            (rect.y0, rect.y1)
        };
        let wall_len = (span_hi - span_lo).max(40.0);
        let margin = (wall_len * 0.16).clamp(24.0, 56.0).min(wall_len * 0.42);
        let u0 = span_lo + margin;
        let u1 = span_hi - margin;

        for (rank, &(di, is_a, _)) in list.iter().enumerate() {
            let frac = if p == 1 {
                // Single portal: blend target center & wall center for crisp short spans!
                let target_c = if is_a {
                    drafts[di].partner_sort_a
                } else {
                    drafts[di].partner_sort_b
                };
                let norm = ((target_c - u0) / (u1 - u0).max(1.0)).clamp(0.0, 1.0);
                0.5 * 0.5 + 0.5 * norm
            } else {
                (rank as f32 + 0.5) / (p as f32)
            };
            let coord = u0 + (u1 - u0) * frac;
            let pt = match wall {
                0 => [coord, rect.y0],
                1 => [coord, rect.y1],
                2 => [rect.x0, coord],
                _ => [rect.x1, coord],
            };
            if is_a {
                drafts[di].portal_a = pt;
            } else {
                drafts[di].portal_b = pt;
            }
        }
    }

    // 3b. Direct-Across Portal Alignment:
    // When a Concourse connects two directly facing plates across a Vertical or Horizontal Canal
    // and both plates only have this 1 portal on that wall (or their overlap cleanly contains the
    // midpoint), snap both portals to the EXACT SAME aligned coordinate — ruler-straight bridges,
    // ZERO crooked 20px S-jogs across canals!
    for d in &mut drafts {
        let (Some(&ra), Some(&rb)) = (fp.l0_rects.get(&d.hull_a), fp.l0_rects.get(&d.hull_b))
        else {
            continue;
        };
        if d.is_vertical {
            let ov0 = ra.y0.max(rb.y0) + 28.0;
            let ov1 = ra.y1.min(rb.y1) - 28.0;
            if ov1 > ov0 {
                let avg_y = ((d.portal_a[1] + d.portal_b[1]) * 0.5).clamp(ov0, ov1);
                // Snap when portals are already nearly facing (within 90px) for clean straight bridges!
                if (d.portal_a[1] - d.portal_b[1]).abs() <= 90.0 {
                    d.portal_a[1] = avg_y;
                    d.portal_b[1] = avg_y;
                }
            }
        } else if d.cside_a != d.cside_b {
            let ov0 = ra.x0.max(rb.x0) + 28.0;
            let ov1 = ra.x1.min(rb.x1) - 28.0;
            if ov1 > ov0 {
                let avg_x = ((d.portal_a[0] + d.portal_b[0]) * 0.5).clamp(ov0, ov1);
                if (d.portal_a[0] - d.portal_b[0]).abs() <= 60.0 {
                    d.portal_a[0] = avg_x;
                    d.portal_b[0] = avg_x;
                }
            }
        }
    }

    // 4. Exact VCG Crossing-Minimal Track Ordering per Canal + CONSTANT EDGE-TO-EDGE GAP `G`!
    let mut v_groups: BTreeMap<(i32, i32), ([f32; 2], Vec<usize>)> = BTreeMap::new();
    let mut h_groups: BTreeMap<(i32, i32), ([f32; 2], Vec<usize>)> = BTreeMap::new();
    for (di, d) in drafts.iter().enumerate() {
        if d.is_vertical {
            v_groups
                .entry(d.canal_key)
                .or_insert_with(|| (d.band, Vec::new()))
                .1
                .push(di);
        } else {
            h_groups
                .entry(d.canal_key)
                .or_insert_with(|| (d.band, Vec::new()))
                .1
                .push(di);
        }
    }

    let mut concourses: Vec<ConcourseBridge> = Vec::with_capacity(drafts.len());
    let mut used_badges: Vec<[f32; 2]> = Vec::new();
    let base_fillet = if nodes.len() > 600 { 14.0f32 } else { 9.0f32 };
    // Approximate world ribbon width per concourse so adjacent ribbons get an EXACT constant edge-to-edge white gap!
    let approx_zoom = if nodes.len() > 600 { 0.34f32 } else { 0.62f32 };
    let est_ribbon_world_w =
        |cnt: usize| -> f32 { (2.8 + (cnt as f32).sqrt() * 1.75) / approx_zoom };

    for (is_vert, groups_map) in [(true, v_groups), (false, h_groups)] {
        for (ci, (_, ([b_lo, b_hi], d_indices))) in groups_map.into_iter().enumerate() {
            let jobs: Vec<CanalJob> = d_indices
                .iter()
                .map(|&di| {
                    let d = &drafts[di];
                    CanalJob {
                        e_idx: di,
                        u: 0,
                        v: 0,
                        coord_u: if is_vert {
                            d.portal_a[1]
                        } else {
                            d.portal_a[0]
                        },
                        coord_v: if is_vert {
                            d.portal_b[1]
                        } else {
                            d.portal_b[0]
                        },
                        side_u: d.cside_a,
                        side_v: d.cside_b,
                    }
                })
                .collect();

            let max_comfy = d_indices.len().clamp(1, 13);
            let (mut slot_of, mut num_tracks) = assign_vcg_optimal_tracks(&jobs, max_comfy);
            compact_ghost_gaps(&jobs, &mut slot_of, &mut num_tracks);

            // Compute max ribbon width per physical slot so EVERY adjacent slot has the EXACT SAME edge-to-edge gap `G`!
            let mut slot_w = vec![0.0f32; num_tracks];
            for (local_i, &di) in d_indices.iter().enumerate() {
                let s = slot_of[local_i];
                slot_w[s] = slot_w[s].max(est_ribbon_world_w(drafts[di].edges.len()));
            }
            let sum_w: f32 = slot_w.iter().sum();
            let canal_span = (b_hi - b_lo).max(40.0);
            let outer_pad = (canal_span * 0.12).clamp(14.0, 28.0);
            let avail = (canal_span - outer_pad * 2.0).max(16.0);
            let gap = if num_tracks <= 1 {
                0.0
            } else {
                ((avail - sum_w) / ((num_tracks - 1) as f32))
                    .clamp(6.0, if nodes.len() > 600 { 22.0 } else { 14.0 })
            };
            let total_bundle_w = sum_w + gap * (num_tracks.saturating_sub(1) as f32);
            let mut slot_pos = vec![(b_lo + b_hi) * 0.5; num_tracks];
            let mut cur = (b_lo + b_hi) * 0.5 - total_bundle_w * 0.5;
            for s in 0..num_tracks {
                slot_pos[s] = cur + slot_w[s] * 0.5;
                cur += slot_w[s] + gap;
            }
            let avg_step = if num_tracks <= 1 {
                16.0
            } else {
                (slot_pos[num_tracks - 1] - slot_pos[0]) / ((num_tracks - 1) as f32)
            };

            for (local_i, &di) in d_indices.iter().enumerate() {
                let d = &drafts[di];
                let slot = slot_of[local_i];
                let track = slot_pos[slot];

                // Crisp, razor-uniform ORTHOGONAL architectural conduits with exact concentric 90° arcs!
                let (raw_spine, trunk_a, trunk_b) = if is_vert {
                    if (d.portal_a[1] - d.portal_b[1]).abs() < 3.0 {
                        (vec![d.portal_a, d.portal_b], d.portal_a, d.portal_b)
                    } else {
                        let p1 = [track, d.portal_a[1]];
                        let p2 = [track, d.portal_b[1]];
                        (vec![d.portal_a, p1, p2, d.portal_b], p1, p2)
                    }
                } else if d.cside_a != d.cside_b && (d.portal_a[0] - d.portal_b[0]).abs() < 3.0 {
                    (vec![d.portal_a, d.portal_b], d.portal_a, d.portal_b)
                } else {
                    let p1 = [d.portal_a[0], track];
                    let p2 = [d.portal_b[0], track];
                    (vec![d.portal_a, p1, p2, d.portal_b], p1, p2)
                };

                let spine =
                    fillet_orthogonal_precision(&raw_spine, 0, 0, avg_step.max(10.0), base_fillet);

                // Place count numeral cleanly on the straight canal trunk segment!
                let mut badge = [
                    (trunk_a[0] + trunk_b[0]) * 0.5,
                    (trunk_a[1] + trunk_b[1]) * 0.5,
                ];
                let tdx = trunk_b[0] - trunk_a[0];
                let tdy = trunk_b[1] - trunk_a[1];
                let tlen = tdx.hypot(tdy);
                if tlen > 36.0 {
                    for frac in [0.50f32, 0.36, 0.64, 0.26, 0.74] {
                        let cand = [trunk_a[0] + tdx * frac, trunk_a[1] + tdy * frac];
                        let hits = used_badges
                            .iter()
                            .any(|b| (b[0] - cand[0]).hypot(b[1] - cand[1]) < 26.0);
                        if !hits {
                            badge = cand;
                            break;
                        }
                    }
                }
                used_badges.push(badge);

                let cid = format!("conc:{}:{ci}:{local_i}", if is_vert { "v" } else { "h" });
                let mut edge_indices = Vec::with_capacity(d.edges.len());

                // Route EVERY individual edge smoothly: `pu -> portal_a -> spine -> portal_b -> pv`
                // so hover, select, Isolate, and Trace unfold individual ties right inside the concourse!
                let norm_a = wall_inward_normal(d.wall_a);
                let norm_b = wall_inward_normal(d.wall_b);

                for &(e_idx, u_a, v_b) in &d.edges {
                    edge_indices.push(e_idx);
                    let pu = [nodes[u_a].x, nodes[u_a].y];
                    let pv = [nodes[v_b].x, nodes[v_b].y];

                    let mut pts: Vec<[f32; 2]> = Vec::with_capacity(spine.len() + 10);
                    append_branch(&mut pts, pu, d.portal_a, norm_a, true);
                    for &sp in spine.iter().skip(1) {
                        pts.push(sp);
                    }
                    append_branch(&mut pts, d.portal_b, pv, norm_b, false);

                    store_oriented_edge(e_idx, u_a, graph, nodes, pts, routed_points, is_spline);
                    channel_ids[e_idx] = Some(cid.clone());
                    lane_indices[e_idx] = slot as i32;
                    lane_counts[e_idx] = num_tracks;
                }

                concourses.push(ConcourseBridge {
                    id: cid,
                    hull_a: d.hull_a.clone(),
                    hull_b: d.hull_b.clone(),
                    bridge_count: d.edges.len(),
                    edge_indices,
                    portal_a: d.portal_a,
                    portal_b: d.portal_b,
                    spine,
                    badge_pos: badge,
                });
            }
        }
    }

    concourses
}

/// Returns unit inward normal pointing from a plate's wall into the plate interior (`0=N, 1=S, 2=W, 3=E`).
#[inline]
fn wall_inward_normal(wall: u8) -> [f32; 2] {
    match wall {
        0 => [0.0, 1.0],
        1 => [0.0, -1.0],
        2 => [1.0, 0.0],
        _ => [-1.0, 0.0],
    }
}

/// Route a worker into a shared track with two 45-degree chamfers.
/// The renderer draws the five segments at each end separately at overview zoom.
fn append_branch(
    out: &mut Vec<[f32; 2]>,
    from: [f32; 2],
    to: [f32; 2],
    normal: [f32; 2],
    entering: bool,
) {
    let (portal, worker) = if entering { (to, from) } else { (from, to) };
    let branch = branch_points(portal, worker, normal, 0.42);
    if entering {
        out.extend(branch.into_iter().rev());
    } else {
        out.extend_from_slice(&branch[1..]);
    }
}

pub(crate) fn branch_points(
    portal: [f32; 2],
    worker: [f32; 2],
    normal: [f32; 2],
    fraction: f32,
) -> [[f32; 2]; 6] {
    let tangent = [-normal[1], normal[0]];
    let dx = worker[0] - portal[0];
    let dy = worker[1] - portal[1];
    let depth = dx * normal[0] + dy * normal[1];
    let offset = dx * tangent[0] + dy * tangent[1];
    let track = (depth * fraction).min(48.0);
    let bevel = 10.0_f32
        .min(track * 0.65)
        .min(offset.abs() * 0.45)
        .min((depth - track) * 0.8);
    let step = offset.signum() * bevel;
    let point = |d: f32, t: f32| {
        [
            portal[0] + normal[0] * d + tangent[0] * t,
            portal[1] + normal[1] * d + tangent[1] * t,
        ]
    };
    [
        portal,
        point(track - bevel, 0.0),
        point(track, step),
        point(track, offset - step),
        point(track + bevel, offset),
        worker,
    ]
}

/// Preliminary gentle hub fanning before VCG track assignment so shared-hub ties are distinguishable.
fn apply_prelim_hub_fanning(jobs: &mut [CanalJob], nodes: &[PositionedNode], is_vertical: bool) {
    #[allow(clippy::type_complexity)]
    let mut ports: BTreeMap<(usize, u8), Vec<(usize, bool, f32)>> = BTreeMap::new();
    for (ji, job) in jobs.iter().enumerate() {
        let partner_for_u = if is_vertical {
            nodes[job.v].y
        } else {
            nodes[job.v].x
        };
        let partner_for_v = if is_vertical {
            nodes[job.u].y
        } else {
            nodes[job.u].x
        };
        ports
            .entry((job.u, job.side_u))
            .or_default()
            .push((ji, true, partner_for_u));
        ports
            .entry((job.v, job.side_v))
            .or_default()
            .push((ji, false, partner_for_v));
    }
    for ((node_idx, _), mut list) in ports {
        let m = list.len();
        if m < 2 {
            continue;
        }
        list.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
        let base = if is_vertical {
            nodes[node_idx].y
        } else {
            nodes[node_idx].x
        };
        for (rank, &(ji, is_u, _)) in list.iter().enumerate() {
            let offset = (rank as f32 - (m as f32 - 1.0) * 0.5) * 3.0;
            if is_u {
                jobs[ji].coord_u = base + offset;
            } else {
                jobs[ji].coord_v = base + offset;
            }
        }
    }
}

/// **Track-Aware Concentric Hub Fanning** at the **EXACT SAME global pitch `P`** as canal tracks!
/// Orders outgoing stems from any multi-bridge hub by `(turn direction, concentric track slot)` and
/// returns `(needs_manifold, (u_concentric_rank, v_concentric_rank))` where `concentric_rank > 0`
/// ONLY for actual co-turning shared-hub pairs — eliminating bloated giant radii on solo tracks!
#[allow(clippy::type_complexity)]
fn apply_concentric_hub_fanning(
    jobs: &mut [CanalJob],
    slot_of: &[usize],
    nodes: &[PositionedNode],
    is_vertical: bool,
    pitch: f32,
) -> (Vec<(bool, bool)>, Vec<(usize, usize)>) {
    let mut needs_peel = vec![(false, false); jobs.len()];
    let mut fan_ranks = vec![(0usize, 0usize); jobs.len()];
    let mut ports: BTreeMap<(usize, u8), Vec<(usize, bool)>> = BTreeMap::new();
    for (ji, job) in jobs.iter().enumerate() {
        ports
            .entry((job.u, job.side_u))
            .or_default()
            .push((ji, true));
        ports
            .entry((job.v, job.side_v))
            .or_default()
            .push((ji, false));
    }

    for ((node_idx, canal_side), mut list) in ports {
        let m = list.len();
        let base = if is_vertical {
            nodes[node_idx].y
        } else {
            nodes[node_idx].x
        };
        if m < 2 {
            if let Some(&(ji, is_u)) = list.first() {
                if is_u {
                    jobs[ji].coord_u = base;
                } else {
                    jobs[ji].coord_v = base;
                }
            }
            continue;
        }

        let dir_of = |ji: usize, is_u: bool| -> i32 {
            let job = &jobs[ji];
            let partner = if is_u { job.v } else { job.u };
            let p_coord = if is_vertical {
                nodes[partner].y
            } else {
                nodes[partner].x
            };
            let delta = p_coord - base;
            if delta < -6.0 {
                -1
            } else if delta > 6.0 {
                1
            } else {
                0
            }
        };

        list.sort_by(|&(ja, ua), &(jb, ub)| {
            let key = |ji: usize, is_u: bool| -> (i32, i32, usize) {
                let dir_bucket = dir_of(ji, is_u);
                let s = slot_of[ji] as i32;
                let track_order = match (canal_side, dir_bucket) {
                    (0, -1) => s,
                    (0, 1) => -s,
                    (1, -1) => -s,
                    (1, 1) => s,
                    _ => s,
                };
                (dir_bucket, track_order, ji)
            };
            key(ja, ua).cmp(&key(jb, ub))
        });

        // Compute true local concentric outer-rank ONLY within co-turning siblings from this hub!
        // For dir_bucket == -1 (turning up/left): first in list is inner (rank 0), next is outer (+1).
        // For dir_bucket == +1 (turning down/right): last in list is inner (rank 0), preceding is outer (+1).
        let mut neg_group: Vec<(usize, bool)> = Vec::new();
        let mut pos_group: Vec<(usize, bool)> = Vec::new();
        for &(ji, is_u) in &list {
            match dir_of(ji, is_u) {
                -1 => neg_group.push((ji, is_u)),
                1 => pos_group.push((ji, is_u)),
                _ => {}
            }
        }
        for (idx, &(ji, is_u)) in neg_group.iter().enumerate() {
            let r = idx.min(2);
            if is_u {
                fan_ranks[ji].0 = r;
            } else {
                fan_ranks[ji].1 = r;
            }
        }
        let plen = pos_group.len();
        for (idx, &(ji, is_u)) in pos_group.iter().enumerate() {
            let r = (plen - 1 - idx).min(2);
            if is_u {
                fan_ranks[ji].0 = r;
            } else {
                fan_ranks[ji].1 = r;
            }
        }

        let rim_limit = (nodes[node_idx].radius * 0.92).max(4.0);
        for (rank, &(ji, is_u)) in list.iter().enumerate() {
            let offset = (rank as f32 - (m as f32 - 1.0) * 0.5) * pitch;
            let peel = offset.abs() > rim_limit;
            if is_u {
                jobs[ji].coord_u = base + offset;
                needs_peel[ji].0 = peel;
            } else {
                jobs[ji].coord_v = base + offset;
                needs_peel[ji].1 = peel;
            }
        }
    }
    (needs_peel, fan_ranks)
}

/// **Post-VCG Ribbon Gravity Compaction**:
/// Eliminates awkward empty "ghost tracks" inside a canal by snapping parallel overlapping spans
/// flush against their nearest neighbor track whenever stepping closer adds 0 overlaps and 0 crossings!
fn compact_ghost_gaps(jobs: &[CanalJob], slot_of: &mut [usize], num_tracks: &mut usize) {
    let m = jobs.len();
    if m <= 1 || *num_tracks <= 2 {
        return;
    }

    let total_crossings = |slots: &[usize]| -> f32 {
        let mut sum = 0.0f32;
        for i in 0..m {
            for j in (i + 1)..m {
                if slots[i] < slots[j] {
                    sum += job_pair_crossing_cost(&jobs[i], &jobs[j]);
                } else if slots[j] < slots[i] {
                    sum += job_pair_crossing_cost(&jobs[j], &jobs[i]);
                }
            }
        }
        sum
    };

    let mut cur_x = total_crossings(slot_of);

    for _sweep in 0..4 {
        let mut changed = false;
        for i in 0..m {
            let cur_s = slot_of[i];
            let (a0, a1) = (jobs[i].lo() - 14.0, jobs[i].hi() + 14.0);

            // Find nearest active overlapping track ABOVE and BELOW job `i` in its own span
            let mut nearest_above: Option<usize> = None;
            let mut nearest_below: Option<usize> = None;
            for j in 0..m {
                if j == i {
                    continue;
                }
                if a0 < jobs[j].hi() && jobs[j].lo() < a1 {
                    let sj = slot_of[j];
                    if sj < cur_s {
                        nearest_above = Some(nearest_above.map_or(sj, |prev| prev.max(sj)));
                    } else if sj > cur_s {
                        nearest_below = Some(nearest_below.map_or(sj, |prev| prev.min(sj)));
                    }
                }
            }

            // Candidate target slots that close any >= 2-slot ghost gap, preferring centerward cohesion!
            let center_slot = (*num_tracks as f32 - 1.0) * 0.5;
            let mut targets: Vec<usize> = Vec::new();
            if let Some(sa) = nearest_above {
                if cur_s - sa >= 2 {
                    targets.push(sa + 1);
                }
            }
            if let Some(sb) = nearest_below {
                if sb - cur_s >= 2 {
                    targets.push(sb - 1);
                }
            }
            // If sitting alone on an outer track with an open adjacent slot toward center, step inward
            if targets.is_empty() {
                if (cur_s as f32) < center_slot - 0.6 && cur_s + 1 < *num_tracks {
                    targets.push(cur_s + 1);
                } else if (cur_s as f32) > center_slot + 0.6 && cur_s > 0 {
                    targets.push(cur_s - 1);
                }
            }
            targets.sort_by(|&a, &b| {
                (a as f32 - center_slot)
                    .abs()
                    .total_cmp(&(b as f32 - center_slot).abs())
            });

            for target in targets {
                // Check no interval collision on `target`
                let collides = (0..m).any(|j| {
                    j != i && slot_of[j] == target && a0 < jobs[j].hi() && jobs[j].lo() < a1
                });
                if collides {
                    continue;
                }
                slot_of[i] = target;
                let next_x = total_crossings(slot_of);
                if next_x <= cur_x + 0.001 {
                    cur_x = next_x;
                    changed = true;
                    break;
                } else {
                    slot_of[i] = cur_s;
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Re-index active slots tightly from `0..used_count` so no empty outer tracks remain
    let mut used: Vec<usize> = slot_of.to_vec();
    used.sort_unstable();
    used.dedup();
    for s in slot_of.iter_mut() {
        if let Ok(idx) = used.binary_search(s) {
            *s = idx;
        }
    }
    *num_tracks = used.len().max(1);
}

/// Exact **VCG Crossing-Minimal Track Optimizer**:
/// 1. Starts with dedicated tracks (if `m <= max_comfy`) or Left-Edge packed tracks.
/// 2. Solves the **exact globally minimum-crossing track permutation** via Held-Karp Bitmask DP
///    (`O(T * 2^T)` for `T <= 13`) or greedy + 2-opt relocate for larger canals.
/// 3. Greedily compacts non-overlapping tracks **only when merging adds ZERO crossings**,
///    producing crisp nested waterfall bundles with minimal line entanglement!
fn assign_vcg_optimal_tracks(jobs: &[CanalJob], max_comfy: usize) -> (Vec<usize>, usize) {
    let m = jobs.len();
    if m <= 1 {
        return (vec![0; m], 1);
    }

    // Step 1: Initial track partition
    let mut track_members: Vec<Vec<usize>> = if m <= max_comfy.min(13) {
        (0..m).map(|i| vec![i]).collect()
    } else {
        let mut order: Vec<usize> = (0..m).collect();
        order.sort_by(|&a, &b| {
            jobs[a]
                .lo()
                .total_cmp(&jobs[b].lo())
                .then_with(|| {
                    (jobs[a].hi() - jobs[a].lo()).total_cmp(&(jobs[b].hi() - jobs[b].lo()))
                })
                .then_with(|| jobs[a].e_idx.cmp(&jobs[b].e_idx))
        });
        let intervals: Vec<(f32, f32)> = order
            .iter()
            .map(|&i| (jobs[i].lo() - 9.0, jobs[i].hi() + 9.0))
            .collect();
        let (t_of, num_t) = left_edge_pack(&intervals);
        let mut groups = vec![Vec::new(); num_t];
        for (pos, &ji) in order.iter().enumerate() {
            groups[t_of[pos]].push(ji);
        }
        groups
    };

    // Step 2: Exact globally optimal VCG track permutation!
    let mut perm = solve_min_crossing_order(&track_members, jobs);

    // Step 3: Lossless track compaction — merge non-overlapping tracks ONLY if crossings stay <= current!
    let mut cur_cost = eval_order_cost(&perm, &track_members, jobs);
    let mut improved = true;
    while improved && track_members.len() > 1 {
        improved = false;
        let t_cnt = track_members.len();
        'outer: for a in 0..t_cnt {
            for b in (a + 1)..t_cnt {
                if tracks_overlap(&track_members[a], &track_members[b], jobs, 14.0) {
                    continue;
                }
                let mut cand = track_members.clone();
                let moved = cand.remove(b);
                cand[a].extend(moved);
                let cand_perm = solve_min_crossing_order(&cand, jobs);
                let cand_cost = eval_order_cost(&cand_perm, &cand, jobs);
                if cand_cost <= cur_cost + 0.001 {
                    track_members = cand;
                    perm = cand_perm;
                    cur_cost = cand_cost;
                    improved = true;
                    break 'outer;
                }
            }
        }
    }

    let num_tracks = track_members.len().max(1);
    let mut slot_of = vec![0usize; m];
    for (physical_slot, &track_idx) in perm.iter().enumerate() {
        for &ji in &track_members[track_idx] {
            slot_of[ji] = physical_slot;
        }
    }
    (slot_of, num_tracks)
}

fn tracks_overlap(ta: &[usize], tb: &[usize], jobs: &[CanalJob], pad: f32) -> bool {
    for &i in ta {
        let (a0, a1) = (jobs[i].lo() - pad, jobs[i].hi() + pad);
        for &j in tb {
            let (b0, b1) = (jobs[j].lo(), jobs[j].hi());
            if a0 < b1 && b0 < a1 {
                return true;
            }
        }
    }
    false
}

/// Exact pairwise crossing cost if job `i` sits closer to Side 0 (West/North) than job `j`.
#[inline]
fn job_pair_crossing_cost(a: &CanalJob, b: &CanalJob) -> f32 {
    let mut c = 0.0f32;
    let (a_lo, a_hi) = (a.lo(), a.hi());
    let (b_lo, b_hi) = (b.lo(), b.hi());

    // Job `a` (closer to Side 0) sends Side-1 stems across `b`'s trunk!
    if a.side_u == 1 && a.coord_u > b_lo + 0.5 && a.coord_u < b_hi - 0.5 {
        c += 1.0;
    }
    if a.side_v == 1 && a.coord_v > b_lo + 0.5 && a.coord_v < b_hi - 0.5 {
        c += 1.0;
    }
    // Job `b` (closer to Side 1) sends Side-0 stems across `a`'s trunk!
    if b.side_u == 0 && b.coord_u > a_lo + 0.5 && b.coord_u < a_hi - 0.5 {
        c += 1.0;
    }
    if b.side_v == 0 && b.coord_v > a_lo + 0.5 && b.coord_v < a_hi - 0.5 {
        c += 1.0;
    }

    // Keep longer continuing ribbons together on the inner side instead of letting short stubs
    // wedge between continuing parallel tracks and leave a 2× empty gap below!
    let span_a = a_hi - a_lo;
    let span_b = b_hi - b_lo;
    if (b_lo < a_lo && b_hi > a_hi) && span_b > span_a {
        c += 0.01;
    }
    c
}

fn build_track_cost_matrix(tracks: &[Vec<usize>], jobs: &[CanalJob]) -> Vec<Vec<f32>> {
    let t = tracks.len();
    let mut cost = vec![vec![0.0f32; t]; t];
    for a in 0..t {
        for b in 0..t {
            if a == b {
                continue;
            }
            let mut sum = 0.0f32;
            for &i in &tracks[a] {
                for &j in &tracks[b] {
                    sum += job_pair_crossing_cost(&jobs[i], &jobs[j]);
                }
            }
            cost[a][b] = sum;
        }
    }
    cost
}

fn eval_order_cost(perm: &[usize], tracks: &[Vec<usize>], jobs: &[CanalJob]) -> f32 {
    let cost = build_track_cost_matrix(tracks, jobs);
    let mut total = 0.0f32;
    for i in 0..perm.len() {
        for j in (i + 1)..perm.len() {
            total += cost[perm[i]][perm[j]];
        }
    }
    total
}

/// Solves Minimum Feedback Arc Set on `T` tracks:
/// - `T <= 13`: **Exact Held-Karp Bitmask DP** (`O(T * 2^T)`), provably globally optimal!
/// - `T > 13`: Greedy VCG construction + exhaustive 2-opt swap & relocation local search.
fn solve_min_crossing_order(tracks: &[Vec<usize>], jobs: &[CanalJob]) -> Vec<usize> {
    let t = tracks.len();
    if t <= 1 {
        return (0..t).collect();
    }
    let cost = build_track_cost_matrix(tracks, jobs);

    if t <= 13 {
        let states = 1usize << t;
        let mut dp = vec![f32::INFINITY; states];
        let mut parent = vec![0u8; states];
        dp[0] = 0.0;

        for mask in 0..states {
            let base = dp[mask];
            if !base.is_finite() {
                continue;
            }
            #[allow(clippy::needless_range_loop)]
            for next in 0..t {
                if (mask & (1 << next)) != 0 {
                    continue;
                }
                let mut add = 0.0f32;
                let mut m = mask;
                while m != 0 {
                    let prev = m.trailing_zeros() as usize;
                    add += cost[prev][next];
                    m &= m - 1;
                }
                let nmask = mask | (1 << next);
                let cand = base + add;
                if cand < dp[nmask] {
                    dp[nmask] = cand;
                    parent[nmask] = next as u8;
                }
            }
        }

        let mut perm = vec![0usize; t];
        let mut cur = states - 1;
        for slot in (0..t).rev() {
            let p = parent[cur] as usize;
            perm[slot] = p;
            cur ^= 1 << p;
        }
        return perm;
    }

    // Greedy + 2-opt swap/relocate for T > 13
    let mut perm: Vec<usize> = (0..t).collect();
    perm.sort_by(|&a, &b| {
        let net_a: f32 = (0..t).map(|k| cost[a][k] - cost[k][a]).sum();
        let net_b: f32 = (0..t).map(|k| cost[b][k] - cost[k][b]).sum();
        net_a.total_cmp(&net_b).then_with(|| a.cmp(&b))
    });

    for _ in 0..8 {
        let mut changed = false;
        for i in 0..t {
            for j in (i + 1)..t {
                // Evaluate delta for swapping perm[i] and perm[j]
                let a = perm[i];
                let b = perm[j];
                let mut delta = cost[b][a] - cost[a][b];
                for &mid in &perm[(i + 1)..j] {
                    delta += (cost[b][mid] + cost[mid][a]) - (cost[a][mid] + cost[mid][b]);
                }
                if delta < -1e-4 {
                    perm.swap(i, j);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    perm
}

fn horizontal_leg_clips_dot(
    x0: f32,
    x1: f32,
    y: f32,
    u: usize,
    v: usize,
    nodes: &[PositionedNode],
) -> bool {
    let lo = x0.min(x1) + 7.0;
    let hi = x0.max(x1) - 7.0;
    if hi <= lo {
        return false;
    }
    nodes.iter().enumerate().any(|(w, wn)| {
        w != u && w != v && wn.x > lo && wn.x < hi && (wn.y - y).abs() < wn.radius + 9.0
    })
}

fn clear_horizontal_leg_y(
    x0: f32,
    x1: f32,
    y: f32,
    pitch: f32,
    u: usize,
    v: usize,
    nodes: &[PositionedNode],
) -> f32 {
    if !horizontal_leg_clips_dot(x0, x1, y, u, v, nodes) {
        return y;
    }
    for mult in [3.0f32, -3.0, 5.0, -5.0] {
        let step = mult * pitch;
        if !horizontal_leg_clips_dot(x0, x1, y + step, u, v, nodes) {
            return y + step;
        }
    }
    y
}

fn vertical_leg_clips_dot(
    y0: f32,
    y1: f32,
    x: f32,
    u: usize,
    v: usize,
    nodes: &[PositionedNode],
) -> bool {
    let lo = y0.min(y1) + 7.0;
    let hi = y0.max(y1) - 7.0;
    if hi <= lo {
        return false;
    }
    nodes.iter().enumerate().any(|(w, wn)| {
        w != u && w != v && wn.y > lo && wn.y < hi && (wn.x - x).abs() < wn.radius + 9.0
    })
}

fn clear_vertical_leg_x(
    y0: f32,
    y1: f32,
    x: f32,
    pitch: f32,
    u: usize,
    v: usize,
    nodes: &[PositionedNode],
) -> f32 {
    if !vertical_leg_clips_dot(y0, y1, x, u, v, nodes) {
        return x;
    }
    for mult in [3.0f32, -3.0, 5.0, -5.0] {
        let step = mult * pitch;
        if !vertical_leg_clips_dot(y0, y1, x + step, u, v, nodes) {
            return x + step;
        }
    }
    x
}

/// If a vertical bridge stem from `node_idx` (`[x, y0..y1]`) would slice straight across an unrelated
/// sibling sub-room inside the same department, snap it cleanly into the nearest inter-sub-room margin gutter!
fn subroom_gutter_x(
    node_idx: usize,
    y0: f32,
    y1: f32,
    x: f32,
    nodes: &[PositionedNode],
    fp: &FloorplanMeta,
) -> Option<f32> {
    let my_sub = nodes[node_idx].sub_hull_id.as_deref()?;
    let my_parent = nodes[node_idx].hull_id.as_deref()?;
    let parent_prefix = format!("L1:{}/", my_parent.strip_prefix("L0:").unwrap_or(my_parent));
    let y_lo = y0.min(y1) + 6.0;
    let y_hi = y0.max(y1) - 6.0;
    if y_hi <= y_lo {
        return None;
    }
    let mut best_gutter: Option<(f32, f32)> = None;
    for (sid, sr) in &fp.l1_rects {
        if sid.as_str() == my_sub || !sid.starts_with(&parent_prefix) {
            continue;
        }
        if x > sr.x0 + 3.0 && x < sr.x1 - 3.0 && sr.y0 < y_hi && sr.y1 > y_lo {
            let left_g = sr.x0 - 5.5;
            let right_g = sr.x1 + 5.5;
            let dl = (x - left_g).abs();
            let dr = (x - right_g).abs();
            let (gx, d) = if dl <= dr {
                (left_g, dl)
            } else {
                (right_g, dr)
            };
            if best_gutter.is_none_or(|b| d < b.0) {
                best_gutter = Some((d, gx));
            }
        }
    }
    best_gutter.map(|(_, gx)| gx)
}

/// Symmetric horizontal inter-sub-room gutter snapper for East/West bridge stems!
fn subroom_gutter_y(
    node_idx: usize,
    x0: f32,
    x1: f32,
    y: f32,
    nodes: &[PositionedNode],
    fp: &FloorplanMeta,
) -> Option<f32> {
    let my_sub = nodes[node_idx].sub_hull_id.as_deref()?;
    let my_parent = nodes[node_idx].hull_id.as_deref()?;
    let parent_prefix = format!("L1:{}/", my_parent.strip_prefix("L0:").unwrap_or(my_parent));
    let x_lo = x0.min(x1) + 6.0;
    let x_hi = x0.max(x1) - 6.0;
    if x_hi <= x_lo {
        return None;
    }
    let mut best_gutter: Option<(f32, f32)> = None;
    for (sid, sr) in &fp.l1_rects {
        if sid.as_str() == my_sub || !sid.starts_with(&parent_prefix) {
            continue;
        }
        if y > sr.y0 + 3.0 && y < sr.y1 - 3.0 && sr.x0 < x_hi && sr.x1 > x_lo {
            let top_g = sr.y0 - 5.5;
            let bot_g = sr.y1 + 5.5;
            let dt = (y - top_g).abs();
            let db = (y - bot_g).abs();
            let (gy, d) = if dt <= db { (top_g, dt) } else { (bot_g, db) };
            if best_gutter.is_none_or(|b| d < b.0) {
                best_gutter = Some((d, gy));
            }
        }
    }
    best_gutter.map(|(_, gy)| gy)
}

fn store_oriented_edge(
    e_idx: usize,
    start_u: usize,
    graph: &NetworkGraph,
    nodes: &[PositionedNode],
    pts: Vec<[f32; 2]>,
    routed_points: &mut [Vec<[f32; 2]>],
    is_spline: &mut [bool],
) {
    let forward = graph.edges[e_idx].source == nodes[start_u].id;
    routed_points[e_idx] = if forward {
        pts
    } else {
        pts.into_iter().rev().collect()
    };
    is_spline[e_idx] = true;
}

/// Classic Hashimoto-Stevens **Left-Edge Interval Coloring Algorithm** (from VLSI Channel Routing):
/// Assigns intervals `[a_i, b_i]` to the minimum number of non-overlapping parallel tracks!
fn left_edge_pack(intervals: &[(f32, f32)]) -> (Vec<usize>, usize) {
    let m = intervals.len();
    let mut track_of = vec![0usize; m];
    let mut track_ends: Vec<f32> = Vec::new();

    for (i, &(a, b)) in intervals.iter().enumerate() {
        let mut placed = None;
        for (ti, end) in track_ends.iter_mut().enumerate() {
            if a >= *end {
                *end = b;
                placed = Some(ti);
                break;
            }
        }
        if let Some(ti) = placed {
            track_of[i] = ti;
        } else {
            let ti = track_ends.len();
            track_ends.push(b);
            track_of[i] = ti;
        }
    }
    (track_of, track_ends.len().max(1))
}

/// **Precision Orthogonal Circular-Arc Filleter**:
/// - Collapses any tiny `< 5.5px` micro-jog notches into clean straight runs (eliminates Crop 3 kinks!).
/// - Uses one crisp, uniform architectural radius `base_r` (`10.5px`) for solo turns (eliminates Crop 1 whale arcs!).
/// - Uses exact concentric radii `base_r + local_fan_rank * pitch` ONLY for true co-turning shared-hub pairs!
/// - Locks short Z/S-jogs (`mid_len < 36px`) to **100% identical symmetric radii** on both corners (eliminates Crop 2 lopsided curves!).
fn fillet_orthogonal_precision(
    pts: &[[f32; 2]],
    u_fan_rank: usize,
    v_fan_rank: usize,
    pitch: f32,
    base_r: f32,
) -> Vec<[f32; 2]> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut clean: Vec<[f32; 2]> = Vec::with_capacity(pts.len());
    for &p in pts {
        if clean
            .last()
            .is_none_or(|last| (p[0] - last[0]).hypot(p[1] - last[1]) > 0.5)
        {
            clean.push(p);
        }
    }
    if clean.len() < 3 {
        return clean;
    }

    // Collapse any broken tiny `< 5.5px` micro-jog `A -> B -> C -> D` directly into `A -> D`!
    if clean.len() == 4 {
        let mid_len = (clean[2][0] - clean[1][0]).hypot(clean[2][1] - clean[1][1]);
        if mid_len < 5.5 {
            return vec![clean[0], clean[3]];
        }
    }

    // Precompute exact per-corner radii, enforcing symmetry on short Z-jogs!
    let m = clean.len();
    let mut corner_r = vec![0.0f32; m];
    for i in 1..(m - 1) {
        let a = clean[i - 1];
        let b = clean[i];
        let c = clean[i + 1];
        let l1 = (a[0] - b[0]).hypot(a[1] - b[1]);
        let l2 = (c[0] - b[0]).hypot(c[1] - b[1]);
        let rank = if i == 1 {
            u_fan_rank
        } else if i == m - 2 {
            v_fan_rank
        } else {
            0
        };
        let target = base_r + (rank.min(2) as f32) * pitch;
        corner_r[i] = target.min(l1 * 0.47).min(l2 * 0.47);
    }

    // Symmetric S-jog lock: if two consecutive corners share a short middle segment (`< 38px`),
    // lock BOTH corners to the exact same radius so neither curve looks fatter than the other!
    for i in 1..(m - 2) {
        let seg_len = (clean[i + 1][0] - clean[i][0]).hypot(clean[i + 1][1] - clean[i][1]);
        if seg_len < 38.0 {
            let sym = corner_r[i].min(corner_r[i + 1]).min(base_r);
            corner_r[i] = sym;
            corner_r[i + 1] = sym;
        }
    }

    let mut out = Vec::with_capacity(m * 10);
    out.push(clean[0]);

    for i in 1..(m - 1) {
        let a = clean[i - 1];
        let b = clean[i];
        let c = clean[i + 1];

        let v1 = [a[0] - b[0], a[1] - b[1]];
        let v2 = [c[0] - b[0], c[1] - b[1]];
        let l1 = v1[0].hypot(v1[1]);
        let l2 = v2[0].hypot(v2[1]);
        if l1 < 1.0 || l2 < 1.0 {
            out.push(b);
            continue;
        }
        let u1 = [v1[0] / l1, v1[1] / l1];
        let u2 = [v2[0] / l2, v2[1] / l2];
        let dot = (u1[0] * u2[0] + u1[1] * u2[1]).clamp(-1.0, 1.0);
        if dot < -0.985 || dot > 0.985 {
            out.push(b);
            continue;
        }

        let r = corner_r[i];
        let p_start = [b[0] + u1[0] * r, b[1] + u1[1] * r];
        let p_end = [b[0] + u2[0] * r, b[1] + u2[1] * r];

        if dot.abs() < 0.12 {
            let center = [b[0] + (u1[0] + u2[0]) * r, b[1] + (u1[1] + u2[1]) * r];
            let a0 = (p_start[1] - center[1]).atan2(p_start[0] - center[0]);
            let a1 = (p_end[1] - center[1]).atan2(p_end[0] - center[0]);
            let da = wrap_angle(a1 - a0);
            const ARC_STEPS: usize = 8;
            for s in 0..=ARC_STEPS {
                let ang = a0 + da * (s as f32 / ARC_STEPS as f32);
                out.push([center[0] + ang.cos() * r, center[1] + ang.sin() * r]);
            }
        } else {
            const ARC_STEPS: usize = 6;
            for s in 0..=ARC_STEPS {
                let t = s as f32 / ARC_STEPS as f32;
                let o = 1.0 - t;
                out.push([
                    o * o * p_start[0] + 2.0 * o * t * b[0] + t * t * p_end[0],
                    o * o * p_start[1] + 2.0 * o * t * b[1] + t * t * p_end[1],
                ]);
            }
        }
    }

    out.push(*clean.last().unwrap());
    out
}

// ============================================================================
fn straight(a: [f32; 2], b: [f32; 2]) -> Vec<[f32; 2]> {
    vec![a, [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5], b]
}

fn wrap_angle(mut a: f32) -> f32 {
    while a > std::f32::consts::PI {
        a -= std::f32::consts::TAU;
    }
    while a < -std::f32::consts::PI {
        a += std::f32::consts::TAU;
    }
    a
}

fn compute_crossings(
    edges: &[RoutedEdge],
    id_to_idx: &BTreeMap<String, usize>,
) -> (usize, usize, f32) {
    struct Seg {
        a: [f32; 2],
        b: [f32; 2],
        u: usize,
        v: usize,
        is_cross: bool,
    }
    let mut segs: Vec<Seg> = Vec::new();
    for edge in edges {
        let (Some(&u), Some(&v)) = (id_to_idx.get(&edge.source), id_to_idx.get(&edge.target))
        else {
            continue;
        };
        if edge.points.len() == 3 && !edge.is_spline {
            let [p0, pc, p1] = [edge.points[0], edge.points[1], edge.points[2]];
            let mut prev = p0;
            for step in 1..=4 {
                let t = step as f32 / 4.0;
                let o = 1.0 - t;
                let cur = [
                    o * o * p0[0] + 2.0 * o * t * pc[0] + t * t * p1[0],
                    o * o * p0[1] + 2.0 * o * t * pc[1] + t * t * p1[1],
                ];
                segs.push(Seg {
                    a: prev,
                    b: cur,
                    u,
                    v,
                    is_cross: edge.is_cross_group,
                });
                prev = cur;
            }
        } else if edge.points.len() >= 2 {
            let step = (edge.points.len() / 8).max(1);
            let mut i = 0;
            while i + 1 < edge.points.len() {
                let j = (i + step).min(edge.points.len() - 1);
                segs.push(Seg {
                    a: edge.points[i],
                    b: edge.points[j],
                    u,
                    v,
                    is_cross: edge.is_cross_group,
                });
                i = j;
            }
        }
    }
    if segs.len() > 2200 {
        return (0, 0, 90.0);
    }

    let mut intra = 0usize;
    let mut inter = 0usize;
    let mut min_angle = 90.0f32;

    for i in 0..segs.len() {
        let sa = &segs[i];
        for sb in segs.iter().skip(i + 1) {
            if sa.u == sb.u || sa.u == sb.v || sa.v == sb.u || sa.v == sb.v {
                continue;
            }
            if segments_intersect(sa.a, sa.b, sb.a, sb.b) {
                if sa.is_cross || sb.is_cross {
                    inter += 1;
                } else {
                    intra += 1;
                }
                let ang = crossing_angle_deg(sa.a, sa.b, sb.a, sb.b);
                if ang < min_angle {
                    min_angle = ang;
                }
            }
        }
    }
    (intra, inter, min_angle)
}

fn segments_intersect(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
    if a[0].max(b[0]) < c[0].min(d[0]) || c[0].max(d[0]) < a[0].min(b[0]) {
        return false;
    }
    if a[1].max(b[1]) < c[1].min(d[1]) || c[1].max(d[1]) < a[1].min(b[1]) {
        return false;
    }
    let o1 = orient(a, b, c);
    let o2 = orient(a, b, d);
    let o3 = orient(c, d, a);
    let o4 = orient(c, d, b);
    (o1 * o2 < 0.0) && (o3 * o4 < 0.0)
}

#[inline]
fn orient(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn crossing_angle_deg(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> f32 {
    let ux = b[0] - a[0];
    let uy = b[1] - a[1];
    let vx = d[0] - c[0];
    let vy = d[1] - c[1];
    let lu = ux.hypot(uy).max(1e-5);
    let lv = vx.hypot(vy).max(1e-5);
    let cos_t = ((ux * vx + uy * vy) / (lu * lv)).abs().clamp(0.0, 1.0);
    cos_t.acos().to_degrees()
}
