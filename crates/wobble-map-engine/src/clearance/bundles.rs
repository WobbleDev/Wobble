//! Loose parallel routes between social neighborhoods. Endpoints, lane order,
//! and clearance are resolved once, independently of camera and focus.
use super::{add, dot, mul, pos, segment_sq, sq, sub, Grid, P};
use crate::model::{PositionedNode, RoutedEdge};
use std::collections::BTreeMap;

const FAN_STEPS: usize = 16;

struct Tie {
    index: usize,
    start: usize,
    end: usize,
    reverse: bool,
}

struct Obstacles {
    points: Vec<P>,
    radii: Vec<f32>,
    grid: Grid,
}

impl Obstacles {
    fn clear(&self, a: P, b: P, skip: usize) -> bool {
        // Visit only cells close to this segment. Include the halo of each
        // unrelated worker even at the reference overview scale.
        let pad = 32.;
        let min_x = super::cell(a[0].min(b[0]) - pad);
        let max_x = super::cell(a[0].max(b[0]) + pad);
        let min_y = super::cell(a[1].min(b[1]) - pad);
        let max_y = super::cell(a[1].max(b[1]) + pad);
        for x in min_x..=max_x {
            for y in min_y..=max_y {
                if let Some(bucket) = self.grid.0.get(&(x, y)) {
                    for &i in bucket {
                        if i != skip && segment_sq(self.points[i], a, b) < self.radii[i].powi(2) {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    // End each fan tangent to the straight lane. Try small changes to the
    // departure direction before falling back to the original direct tie.
    fn fan(&self, worker: usize, gate: P, along: P, normal: P) -> Option<[P; FAN_STEPS + 1]> {
        let a = self.points[worker];
        let d = sub(gate, a);
        let run = dot(d, along);
        if run < 12. {
            return None;
        }
        // Use the same handle length at both ends of every corridor.
        // The final sample follows the lane tangent exactly.
        let c2 = sub(gate, mul(along, run / 3.));
        let bend = (run * 0.46).min(92.);
        for factor in [0., 0.46, -0.46, 1., -1.] {
            let c1 = add(add(a, mul(d, 1. / 3.)), mul(normal, bend * factor));
            let mut points = [a; FAN_STEPS + 1];
            let mut clear = true;
            for k in 1..=FAN_STEPS {
                let t = k as f32 / FAN_STEPS as f32;
                let s = 1. - t;
                points[k] = add(
                    add(mul(a, s * s * s), mul(c1, 3. * t * s * s)),
                    add(mul(c2, 3. * s * t * t), mul(gate, t * t * t)),
                );
                if k == FAN_STEPS - 1 {
                    points[k] = sub(gate, mul(along, run / FAN_STEPS as f32));
                }
                if !self.clear(points[k - 1], points[k], worker) {
                    clear = false;
                    break;
                }
            }
            if clear {
                return Some(points);
            }
        }
        None
    }
}

fn length(path: &[P]) -> f32 {
    path.windows(2).map(|p| sq(sub(p[0], p[1])).sqrt()).sum()
}

fn route_pair(ties: &mut [Tie], obstacles: &Obstacles, edges: &mut [RoutedEdge], pitch: f32) {
    let pts = &obstacles.points;
    let mut a = [0., 0.];
    let mut b = [0., 0.];
    for tie in ties.iter() {
        a = add(a, pts[tie.start]);
        b = add(b, pts[tie.end]);
    }
    a = mul(a, 1. / ties.len() as f32);
    b = mul(b, 1. / ties.len() as f32);
    let d = sub(b, a);
    let span = sq(d).sqrt();
    if span < 100. {
        return;
    }
    let along = mul(d, 1. / span);
    let normal = [-along[1], along[0]];
    let order = |t: &Tie| dot(add(pts[t.start], pts[t.end]), normal);
    ties.sort_by(|u, v| order(u).total_cmp(&order(v)).then(u.index.cmp(&v.index)));
    // Keep a positive gap even for busy corridors.
    let center = (ties.len() - 1) as f32 * 0.5;
    let gap = pitch.min((span * 0.36 / ties.len() as f32).max(0.68 * pitch));
    // Split a broad fan before its outer lanes would have to double back.
    if (ties.len() - 1) as f32 * gap > span * 0.54 && ties.len() >= 4 {
        let mid = ties.len() / 2;
        let (left, right) = ties.split_at_mut(mid);
        route_pair(left, obstacles, edges, pitch);
        route_pair(right, obstacles, edges, pitch);
        return;
    }
    let mut best = Vec::new();
    let mut best_cost = f32::INFINITY;
    for (fraction, shift) in [
        (0.23, 0.),
        (0.32, 0.),
        (0.39, 0.),
        (0.36, 2.),
        (0.36, -2.),
        (0.4, 4.),
        (0.4, -4.),
    ] {
        let mut routes = Vec::new();
        let mut cost = 0.;
        for (lane, tie) in ties.iter().enumerate() {
            let offset = mul(normal, (lane as f32 - center + shift) * gap);
            let entry = add(add(a, mul(d, fraction)), offset);
            let exit = add(sub(b, mul(d, fraction)), offset);
            if !obstacles.clear(entry, exit, usize::MAX) {
                continue;
            }
            let direct = sq(sub(pts[tie.start], pts[tie.end])).sqrt();
            let middle = sq(sub(entry, exit)).sqrt();
            if sq(sub(entry, pts[tie.start])).sqrt() + middle + sq(sub(exit, pts[tie.end])).sqrt()
                > 1.24 * direct
            {
                continue;
            }
            let Some(left) = obstacles.fan(tie.start, entry, along, normal) else {
                continue;
            };
            let Some(right) = obstacles.fan(tie.end, exit, mul(along, -1.), normal) else {
                continue;
            };
            let run = length(&left) + middle + length(&right);
            if run > direct * 1.25 {
                continue;
            }
            let mut path = Vec::with_capacity(2 * (FAN_STEPS + 1));
            path.extend(left);
            path.extend(right.into_iter().rev());
            if tie.reverse {
                path.reverse();
            }
            routes.push((tie.index, path));
            cost += run / direct + 0.2 * fraction + shift.abs() * 0.01;
        }
        if routes.len() > best.len() || (routes.len() == best.len() && cost < best_cost) {
            best = routes;
            best_cost = cost;
        }
        if best.len() == ties.len() {
            break;
        }
    }
    // Wide fans and obstructions may rule out a common corridor for the
    // entire pair. Try smaller, spatially adjacent sets.
    if ties.len() >= 4 && best.len() < 2 {
        let mid = ties.len() / 2;
        let (left, right) = ties.split_at_mut(mid);
        route_pair(left, obstacles, edges, pitch);
        route_pair(right, obstacles, edges, pitch);
        return;
    }
    if best.len() < 2 {
        return;
    }
    let count = best.len();
    for (lane, (index, path)) in best.into_iter().enumerate() {
        let edge = &mut edges[index];
        edge.direct_control = Some(edge.points[1]);
        edge.points = path;
        edge.is_spline = true;
        edge.lane_index = lane as i32;
        edge.lane_count = count;
    }
}

pub(crate) fn route(
    nodes: &[PositionedNode],
    ids: &BTreeMap<String, usize>,
    edges: &mut [RoutedEdge],
    bounds: [f32; 4],
) {
    let mut pairs = BTreeMap::<(usize, usize), Vec<Tie>>::new();
    for (index, e) in edges.iter().enumerate() {
        let (Some(&i), Some(&j)) = (ids.get(&e.source), ids.get(&e.target)) else {
            continue;
        };
        let a = nodes[i].community_id;
        let b = nodes[j].community_id;
        if a == b {
            continue;
        }
        let (start, end) = if a < b { (i, j) } else { (j, i) };
        pairs.entry((a.min(b), a.max(b))).or_default().push(Tie {
            index,
            start,
            end,
            reverse: a > b,
        });
    }
    let fit = super::marks::fit(bounds);
    let pitch = (2.35 / fit).clamp(5., 18.);
    let points: Vec<_> = nodes.iter().map(pos).collect();
    let radii = nodes
        .iter()
        .map(|n| {
            (n.mark.base * 1.25 + 1.)
                .max((n.mark.radius(fit) + 0.55) / fit)
                .min(32.)
        })
        .collect();
    let obstacles = Obstacles {
        grid: Grid::new(&points),
        points,
        radii,
    };
    for ties in pairs.values_mut().filter(|ties| ties.len() >= 2) {
        route_pair(ties, &obstacles, edges, pitch);
    }
    // A region can have many one-off ties to different neighborhoods in
    // another region. Try a common direction for the remaining long spans.
    // Each lane must independently pass the same clearance and detour tests.
    let mut spans = BTreeMap::<(usize, usize), Vec<Tie>>::new();
    for tie in pairs.into_values().flatten() {
        if edges[tie.index].direct_control.is_some() {
            continue;
        }
        let (Some(a), Some(b)) = (nodes[tie.start].region_id, nodes[tie.end].region_id) else {
            continue;
        };
        if a == b || sq(sub(obstacles.points[tie.start], obstacles.points[tie.end])) < 480. * 480. {
            continue;
        }
        let ordered = if a < b {
            tie
        } else {
            Tie {
                start: tie.end,
                end: tie.start,
                reverse: !tie.reverse,
                index: tie.index,
            }
        };
        spans.entry((a.min(b), a.max(b))).or_default().push(ordered);
    }
    for ties in spans.values_mut().filter(|ties| ties.len() >= 2) {
        route_pair(ties, &obstacles, edges, pitch);
    }
}
