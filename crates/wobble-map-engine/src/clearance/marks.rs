//! Reserve space before routing. Emit a local radius budget so a camera
//! change only changes the marks, never the solved worker positions.
use super::{add, distance, mul, pos, quadratic, sq, sub, Grid};
use crate::layout::{FloorplanMeta, PlateRect};
use crate::model::{PositionedNode, RoutedEdge};

fn room<'a>(n: &PositionedNode, floor: Option<&'a FloorplanMeta>) -> Option<&'a PlateRect> {
    let fp = floor?;
    n.sub_hull_id
        .as_ref()
        .and_then(|key| fp.l1_rects.get(key))
        .or_else(|| n.hull_id.as_ref().and_then(|key| fp.l0_rects.get(key)))
}

pub(super) fn fit(bounds: [f32; 4]) -> f32 {
    (854.4 / (bounds[2] - bounds[0]).max(120.))
        .min(440. / (bounds[3] - bounds[1]).max(120.))
        .min(1.75)
}

pub(crate) fn reserve(nodes: &mut [PositionedNode], floor: Option<&FloorplanMeta>) {
    let fit = fit(crate::compute_scene_bounds(nodes, &[], &[]));
    let wanted: Vec<_> = nodes
        .iter()
        .map(|n| (n.mark.target(fit) / fit + 0.65 / fit).min(48.))
        .collect();
    let origin: Vec<_> = nodes.iter().map(pos).collect();
    let mut pts = origin.clone();
    let grid = Grid::new(&pts);
    // Limit drift relative to the composition, particularly near shared
    // portals. Accept only proposals which preserve the physical packing.
    const MOVE: f32 = 22.;
    for (i, n) in nodes.iter().enumerate() {
        if n.is_pier_docked || n.is_isolated_component {
            continue;
        }
        let near = grid.around(&[origin[i]], wanted[i] + 48. + 2. * MOVE);
        let rect = room(n, floor);
        let cost = |p| {
            let mut total = 0.025 * sq(sub(p, origin[i]));
            for &j in &near {
                if i == j {
                    continue;
                }
                let d = sq(sub(p, pts[j])).sqrt();
                if d < n.radius + nodes[j].radius + 2. {
                    return f32::INFINITY;
                }
                total += (wanted[i] + wanted[j] - d).max(0.).powi(2);
            }
            total
        };
        let mut best = cost(origin[i]);
        if best < 0.1 {
            continue;
        }
        let mut chosen = origin[i];
        for step in [4., 10., MOVE] {
            for k in 0..8 {
                let (sin, cos) = (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                let p = add(origin[i], mul([cos, sin], step));
                let pad = n.radius + 3.;
                if rect.is_some_and(|r| {
                    p[0] < r.x0 + pad || p[0] > r.x1 - pad || p[1] < r.y0 + pad || p[1] > r.y1 - pad
                }) {
                    continue;
                }
                let score = cost(p);
                if score < best {
                    chosen = p;
                    best = score;
                }
            }
        }
        pts[i] = chosen;
    }
    for (n, p) in nodes.iter_mut().zip(pts) {
        [n.x, n.y] = p;
    }
    measure(nodes, floor, &[]);
}

pub(crate) fn measure(
    nodes: &mut [PositionedNode],
    floor: Option<&FloorplanMeta>,
    edges: &[RoutedEdge],
) {
    let pts: Vec<_> = nodes.iter().map(pos).collect();
    let grid = Grid::new(&pts);
    for (i, p) in pts.iter().enumerate() {
        let n = &nodes[i];
        let mut space = 80_f32;
        if let Some(r) = room(n, floor) {
            space = space
                .min(p[0] - r.x0)
                .min(r.x1 - p[0])
                .min(p[1] - r.y0)
                .min(r.y1 - p[1]);
        }
        for j in grid.around(&[*p], 160.) {
            if i == j {
                continue;
            }
            let d = sq(sub(*p, pts[j])).sqrt();
            // Divide the available gap proportionally instead of giving a
            // leaf and its hub two equally small marks.
            let share = (n.mark.minimum + 0.6) / (n.mark.minimum + nodes[j].mark.minimum + 1.2);
            space = space.min(d * share);
        }
        nodes[i].mark.space = space.max(0.01);
        nodes[i].mark.tie = 80.;
    }
    // Tighten the budget near unrelated lines. The renderer keeps a small
    // paper knockout even when no clear path exists at overview scale.
    for edge in edges {
        if edge.points.len() < 2 {
            continue;
        }
        let arc = quadratic(edge);
        let mut check = |path: &[[f32; 2]], curve: bool| {
            for i in grid.around(path, 48.) {
                let n = &mut nodes[i];
                if n.id == edge.source || n.id == edge.target {
                    continue;
                }
                let d = distance(pts[i], path, curve);
                n.mark.tie = n.mark.tie.min(d);
            }
        };
        if arc {
            check(&edge.points, true);
        } else {
            for pair in edge.points.windows(2) {
                check(pair, false);
            }
        }
        if let Some(ctrl) = edge.direct_control {
            check(&[edge.points[0], ctrl, *edge.points.last().unwrap()], true);
        }
    }
}
