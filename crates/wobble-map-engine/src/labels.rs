use crate::hulls::dist_point_to_segment;
use crate::model::{HullContour, LabelAlign, PlacedLabel, PositionedNode, RoutedEdge};
use std::collections::{BTreeMap, BTreeSet};

pub struct LabelOutput {
    pub labels: Vec<PlacedLabel>,
    pub label_overlaps: usize,
}

#[derive(Clone, Copy)]
struct Rect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Rect {
    fn intersects(&self, other: &Rect) -> bool {
        self.x0 < other.x1 && self.x1 > other.x0 && self.y0 < other.y1 && self.y1 > other.y0
    }
}

struct SpatialGrid {
    cell: f32,
    buckets: BTreeMap<(i32, i32), Vec<(usize, Rect)>>,
}

impl SpatialGrid {
    fn new(cell: f32) -> Self {
        Self {
            cell: cell.max(14.0),
            buckets: BTreeMap::new(),
        }
    }

    fn insert(&mut self, r: Rect) {
        self.insert_indexed(usize::MAX, r);
    }

    fn insert_indexed(&mut self, id: usize, r: Rect) {
        let gx0 = (r.x0 / self.cell).floor() as i32;
        let gx1 = (r.x1 / self.cell).floor() as i32;
        let gy0 = (r.y0 / self.cell).floor() as i32;
        let gy1 = (r.y1 / self.cell).floor() as i32;
        for gx in gx0..=gx1 {
            for gy in gy0..=gy1 {
                self.buckets.entry((gx, gy)).or_default().push((id, r));
            }
        }
    }

    fn collides(&self, r: &Rect) -> bool {
        self.collides_opt(r, None)
    }

    fn collides_excluding(&self, r: &Rect, skip_id: usize) -> bool {
        self.collides_opt(r, Some(skip_id))
    }

    fn collides_opt(&self, r: &Rect, skip_id: Option<usize>) -> bool {
        let gx0 = (r.x0 / self.cell).floor() as i32;
        let gx1 = (r.x1 / self.cell).floor() as i32;
        let gy0 = (r.y0 / self.cell).floor() as i32;
        let gy1 = (r.y1 / self.cell).floor() as i32;
        for gx in gx0..=gx1 {
            for gy in gy0..=gy1 {
                if let Some(items) = self.buckets.get(&(gx, gy)) {
                    for &(id, item) in items {
                        if Some(id) != skip_id && r.intersects(&item) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

/// Places worker names with editorial restraint:
/// - At rest (fit zoom), names the top overall hubs + the lead hub inside every top-level group
///   so every territory is anchored without clutter.
/// - Scores 16 radial positions close to the dot, penalizing edge crossings and dot occlusion.
/// - Uses a short delicate dotted leader (<= 26px) ONLY when a top hub is completely surrounded.
/// - Assigns clean progressive `z_appear` zoom thresholds for remaining workers.
pub fn place_labels(
    nodes: &[PositionedNode],
    hulls: &[HullContour],
    edges: &[RoutedEdge],
    fit_zoom: f32,
    unassessed_ratio: f32,
    node_dock_side: Option<&[Option<u8>]>,
) -> LabelOutput {
    let n = nodes.len();
    if n == 0 {
        return LabelOutput {
            labels: Vec::new(),
            label_overlaps: 0,
        };
    }

    let z0 = (fit_zoom * 0.88).min(1.05);
    let tiers = [z0, z0 * 1.45, z0 * 2.1, z0 * 3.1, z0 * 4.6];

    // Spatial index of all worker dot footprints for O(1) dot-occlusion queries!
    let mut node_grid = SpatialGrid::new(42.0);
    for (u, node) in nodes.iter().enumerate() {
        let r = node.mark.radius(z0) / z0 + 3.0;
        node_grid.insert_indexed(
            u,
            Rect {
                x0: node.x - r,
                y0: node.y - r,
                x1: node.x + r,
                y1: node.y + r,
            },
        );
    }

    // Identify top 6 overall hubs + top hub inside every top-level group
    let mut ranked: Vec<usize> = (0..n).collect();
    ranked.sort_by(|&a, &b| {
        nodes[b]
            .degree
            .cmp(&nodes[a].degree)
            .then_with(|| nodes[b].betweenness.total_cmp(&nodes[a].betweenness))
            .then_with(|| nodes[a].id.cmp(&nodes[b].id))
    });
    let mut anchor_hubs: BTreeSet<usize> = ranked.iter().take(6).copied().collect();

    let mut per_hull_best: BTreeMap<&str, usize> = BTreeMap::new();
    for &u in &ranked {
        if let Some(hid) = nodes[u].hull_id.as_deref() {
            per_hull_best.entry(hid).or_insert(u);
        }
    }
    for &u in per_hull_best.values() {
        anchor_hubs.insert(u);
    }

    // Priority ordering: anchor hubs -> key cross-group bridges -> cold-start organizers -> remaining by degree
    let cold_start_boost = unassessed_ratio > 0.70;
    let mut order: Vec<(usize, f32)> = (0..n)
        .map(|u| {
            let node = &nodes[u];
            let base = node.degree as f32 * 2.2
                + node.betweenness * 12.0
                + node.cross_group_degree as f32 * 2.5;
            let boost = if anchor_hubs.contains(&u) {
                1000.0 + node.degree as f32 * 10.0
            } else if cold_start_boost && node.assessment.is_organizer() {
                260.0 + node.degree as f32 * 3.0
            } else if node.is_bridge && node.degree >= 4 {
                180.0
            } else {
                0.0
            };
            (u, base + boost)
        })
        .collect();
    order.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| nodes[a.0].id.cmp(&nodes[b.0].id))
    });

    // Archival restraint: show 9–18 crisp names at rest depending on worksite scale!
    let rest_cap = if n <= 55 {
        9
    } else if n <= 110 {
        12
    } else if n <= 250 {
        15
    } else if n <= 600 {
        16
    } else {
        18
    };

    // Reserve region header bounding boxes across zoom tiers so worker names never hit headings
    let mut tier_grids: Vec<SpatialGrid> = tiers
        .iter()
        .map(|&z| SpatialGrid::new((86.0 / z).clamp(24.0, 240.0)))
        .collect();

    for h in hulls {
        if h.is_community {
            continue;
        }
        let text = format!("{} · {}", h.label.to_uppercase(), h.member_count);
        let font_px = if h.depth == 0 { 11.5 } else { 9.5 };
        let hw = measure_text_width(&text, font_px) + 18.0;
        let hh = if h.depth == 0 { 22.0 } else { 15.0 };
        for (ti, &z) in tiers.iter().enumerate() {
            let r = rect_at(
                h.label_anchor[0],
                h.label_anchor[1],
                h.label_align,
                hw / z,
                hh / z,
            );
            tier_grids[ti].insert(r);
        }
    }

    // Score the solved path, including the interior of a curve. Deduplicate
    // shared trunks so label penalties do not multiply with bundle size.
    let mut edge_segs = Vec::new();
    let mut seen = BTreeSet::new();
    for e in edges.iter().filter(|e| n <= 600 || e.is_cross_group) {
        if !e.is_spline && e.points.len() == 3 {
            let a = e.points[0];
            let b = e.points[1];
            let c = e.points[2];
            let mut last = a;
            for step in 1..=4 {
                let t = step as f32 / 4.;
                let mix =
                    |k: usize| (1. - t) * (1. - t) * a[k] + 2. * t * (1. - t) * b[k] + t * t * c[k];
                let next = [mix(0), mix(1)];
                edge_segs.push((last, next, e.is_cross_group));
                last = next;
            }
        } else {
            for pts in e.points.windows(2) {
                let key = |p: [f32; 2]| (p[0].to_bits(), p[1].to_bits());
                let a = key(pts[0]);
                let b = key(pts[1]);
                if seen.insert((a.min(b), a.max(b))) {
                    edge_segs.push((pts[0], pts[1], e.is_cross_group));
                }
            }
        }
    }

    let mut rest_placed = 0usize;
    let mut placed_rest_rects: Vec<Rect> = Vec::new();
    let mut labels = Vec::with_capacity(n);

    // 16 radial candidate angles (favoring crisp horizontal East/West/North/South placements)
    const ANGLES: [f32; 16] = [
        0.0,
        std::f32::consts::PI,
        -std::f32::consts::FRAC_PI_2,
        std::f32::consts::FRAC_PI_2,
        -0.42,
        0.42,
        std::f32::consts::PI - 0.42,
        -std::f32::consts::PI + 0.42,
        -0.95,
        0.95,
        std::f32::consts::PI - 0.95,
        -std::f32::consts::PI + 0.95,
        -1.28,
        1.28,
        std::f32::consts::PI - 1.28,
        -std::f32::consts::PI + 1.28,
    ];

    for (rank_i, &(u, priority)) in order.iter().enumerate() {
        let node = &nodes[u];
        let is_hub = anchor_hubs.contains(&u);
        let font_px = if is_hub { 12.0 } else { 11.2 };
        let w_screen = measure_text_width(&node.name, font_px) + 6.0;
        let h_screen = 15.0;

        // Fast O(1) deep-zoom tail placement on massive worksites (beyond top 180 ranked workers)
        if n > 300 && !is_hub && rank_i >= 180 {
            let tier_idx = if rank_i < 480 { 3 } else { 4 };
            let inv_z = 1.0 / tiers[tier_idx];
            let gap = (node.mark.radius(1. / inv_z) + 5.5) * inv_z;
            labels.push(PlacedLabel {
                node_id: node.id.clone(),
                text: node.name.clone(),
                x: node.x + gap,
                y: node.y,
                width: w_screen,
                height: h_screen,
                align: LabelAlign::Left,
                priority,
                z_appear: tiers[tier_idx],
                is_hub: false,
                is_bridge: node.is_bridge,
                leader_to: None,
            });
            continue;
        }

        let eligible_at_rest = is_hub || rest_placed < rest_cap;
        let start_tier = if eligible_at_rest { 0 } else { 1 };
        let score_edges = rank_i < 120;

        #[allow(clippy::type_complexity)]
        let mut chosen: Option<(usize, f32, f32, LabelAlign, Option<[f32; 2]>, Rect)> = None;

        'tier_loop: for (ti, &z) in tiers.iter().enumerate().skip(start_tier) {
            let inv_z = 1.0 / z;
            let w_world = w_screen * inv_z;
            let h_world = h_screen * inv_z;
            let close_gap = (node.mark.radius(1. / inv_z) + 6.5) * inv_z;

            // Pass 1: direct adjacent placement (no leader line needed)
            let mut best_cand: Option<(f32, f32, f32, LabelAlign, Rect)> = None;
            for &ang in &ANGLES {
                let (ax, ay, align) = anchor_for_angle(node.x, node.y, ang, close_gap, h_world);
                let rect = rect_at(ax, ay, align, w_world, h_world);
                if tier_grids[ti].collides(&rect) {
                    continue;
                }
                if node_grid.collides_excluding(&rect, u) {
                    continue;
                }
                let edge_pen = if score_edges {
                    edge_crossing_penalty(&rect, &edge_segs)
                } else {
                    0.0
                };
                // Keep waterfront-docked bridge labels INWARD inside their room, never out over the Canal wires!
                let canal_pen = match node_dock_side.and_then(|ds| ds.get(u).copied().flatten()) {
                    Some(0) if ang.sin() < -0.20 => 48.0, // North quay -> avoid placing North into canal
                    Some(1) if ang.sin() > 0.20 => 48.0, // South quay -> avoid placing South into canal
                    Some(2) if ang.cos() < -0.20 => 48.0, // West quay -> avoid placing West into canal
                    Some(3) if ang.cos() > 0.20 => 48.0, // East quay -> avoid placing East into canal
                    _ => 0.0,
                };
                // Mild preference for clean horizontal left/right labels
                let card_bonus =
                    if ang.abs() < 0.1 || (ang.abs() - std::f32::consts::PI).abs() < 0.1 {
                        6.0
                    } else {
                        0.0
                    };
                // A name closer to a different worker needs a leader or
                // another anchor. Test distance to the full text rectangle.
                let gap = |n: &PositionedNode| {
                    let dx = n.x - n.x.clamp(rect.x0, rect.x1);
                    let dy = n.y - n.y.clamp(rect.y0, rect.y1);
                    dx.hypot(dy) - n.mark.radius(1. / inv_z) * inv_z
                };
                let owner = gap(node);
                if nodes
                    .iter()
                    .enumerate()
                    .any(|(v, other)| v != u && gap(other) < owner)
                {
                    continue;
                }
                let score = card_bonus - edge_pen - canal_pen;
                if best_cand.is_none_or(|b| score > b.0) {
                    best_cand = Some((score, ax, ay, align, rect));
                }
            }

            if let Some((_, ax, ay, align, rect)) = best_cand {
                chosen = Some((ti, ax, ay, align, None, rect));
                break 'tier_loop;
            }

            // Pass 2 (top hubs at rest only): short delicate leader line (<= 24px screen)
            if ti == 0 && is_hub {
                let mut best_leader: Option<(f32, f32, f32, LabelAlign, Rect)> = None;
                // Try short offsets first. A leader must have a clear path to its owner.
                // A crowded hub gets a finer angular search only if the
                // standard anchors failed. Keep the same short reach.
                let fine =
                    std::array::from_fn::<_, 32, _>(|i| i as f32 * std::f32::consts::TAU / 32.);
                for angles in [ANGLES.as_slice(), fine.as_slice()] {
                    for offset in [12., 16., 20., 22., 24.] {
                        let leader_gap = (node.mark.radius(1. / inv_z) + offset) * inv_z;
                        for &ang in angles {
                            let (ax, ay, align) =
                                anchor_for_angle(node.x, node.y, ang, leader_gap, h_world);
                            let rect = rect_at(ax, ay, align, w_world, h_world);
                            if tier_grids[ti].collides(&rect)
                                || node_grid.collides_excluding(&rect, u)
                            {
                                continue;
                            }
                            if nodes.iter().enumerate().any(|(v, other)| {
                                v != u
                                    && dist_point_to_segment(
                                        [other.x, other.y],
                                        [node.x, node.y],
                                        [ax, ay],
                                    ) < (other.mark.radius(1. / inv_z) + 2.) * inv_z
                            }) {
                                continue;
                            }
                            let score = -edge_crossing_penalty(&rect, &edge_segs) - offset * 0.4;
                            if best_leader.is_none_or(|b| score > b.0) {
                                best_leader = Some((score, ax, ay, align, rect));
                            }
                        }
                    }
                    if best_leader.is_some() {
                        break;
                    }
                }
                if let Some((_, ax, ay, align, rect)) = best_leader {
                    chosen = Some((ti, ax, ay, align, Some([node.x, node.y]), rect));
                    break 'tier_loop;
                }
            }
        }

        // Fallback at deepest zoom if even tier 4 was crowded
        let (tier_idx, x, y, align, leader_to, rect) = if let Some(c) = chosen {
            c
        } else {
            let last_t = tiers.len() - 1;
            let inv_z = 1.0 / tiers[last_t];
            let gap = (node.mark.radius(1. / inv_z) + 6.) * inv_z;
            let ax = node.x + gap;
            let ay = node.y;
            let r = rect_at(ax, ay, LabelAlign::Left, w_screen * inv_z, h_screen * inv_z);
            (last_t, ax, ay, LabelAlign::Left, None, r)
        };

        // Reserve across this tier and all deeper tiers
        for grid in tier_grids.iter_mut().skip(tier_idx) {
            grid.insert(rect);
        }

        let z_appear = if tier_idx == 0 {
            rest_placed += 1;
            placed_rest_rects.push(rect);
            0.0
        } else {
            tiers[tier_idx]
        };

        labels.push(PlacedLabel {
            node_id: node.id.clone(),
            text: node.name.clone(),
            x,
            y,
            width: w_screen,
            height: h_screen,
            align,
            priority,
            z_appear,
            is_hub,
            is_bridge: node.is_bridge,
            leader_to,
        });
    }

    // Count any rest-level overlaps (should always be 0)
    let mut label_overlaps = 0usize;
    for i in 0..placed_rest_rects.len() {
        for r2 in placed_rest_rects.iter().skip(i + 1) {
            if placed_rest_rects[i].intersects(r2) {
                label_overlaps += 1;
            }
        }
    }

    LabelOutput {
        labels,
        label_overlaps,
    }
}

fn anchor_for_angle(nx: f32, ny: f32, ang: f32, dist: f32, h_world: f32) -> (f32, f32, LabelAlign) {
    let cx = ang.cos();
    let sy = ang.sin();
    let ax = nx + cx * dist;
    let ay = ny + sy * dist;
    let align = if cx > 0.35 {
        LabelAlign::Left
    } else if cx < -0.35 {
        LabelAlign::Right
    } else {
        LabelAlign::Center
    };
    let y_adj = if align == LabelAlign::Center {
        if sy < 0.0 {
            ay - h_world * 0.25
        } else {
            ay + h_world * 0.25
        }
    } else {
        ay
    };
    (ax, y_adj, align)
}

fn rect_at(x: f32, y: f32, align: LabelAlign, w: f32, h: f32) -> Rect {
    let (x0, x1) = match align {
        LabelAlign::Left => (x, x + w),
        LabelAlign::Right => (x - w, x),
        LabelAlign::Center => (x - w * 0.5, x + w * 0.5),
    };
    Rect {
        x0,
        y0: y - h * 0.5,
        x1,
        y1: y + h * 0.5,
    }
}

fn edge_crossing_penalty(r: &Rect, segs: &[([f32; 2], [f32; 2], bool)]) -> f32 {
    let center = [(r.x0 + r.x1) * 0.5, (r.y0 + r.y1) * 0.5];
    let radius = ((r.x1 - r.x0) * 0.5).hypot((r.y1 - r.y0) * 0.5);
    let mut pen = 0.0f32;
    for &(a, b, is_bridge) in segs {
        let d = dist_point_to_segment(center, a, b);
        if d < radius * 0.85 {
            pen += if is_bridge { 9.0 } else { 2.2 };
        }
    }
    pen
}

pub fn measure_text_width(text: &str, font_px: f32) -> f32 {
    let mut units = 0.0f32;
    for ch in text.chars() {
        units += match ch {
            'i' | 'l' | 'I' | 'j' | 't' | 'f' | 'r' | '.' | ',' | ':' | ';' | ' ' => 0.34,
            'm' | 'w' | 'M' | 'W' => 0.86,
            'A'..='Z' => 0.68,
            _ => 0.55,
        };
    }
    units * font_px
}
