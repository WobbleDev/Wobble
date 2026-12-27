//! Local layout refinement. Do not move docked workers, shared trunks, or
//! workers whose incident routes depend on fixed canal tracks.
pub(crate) mod bundles;
pub(crate) mod marks;
use crate::layout::FloorplanMeta;
use crate::model::{PositionedNode, RoutedEdge};
use std::collections::{BTreeMap, HashMap};

type P = [f32; 2];
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: P, t: f32) -> P {
    [a[0] * t, a[1] * t]
}
fn dot(a: P, b: P) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}
fn sq(a: P) -> f32 {
    dot(a, a)
}
fn pos(n: &PositionedNode) -> P {
    [n.x, n.y]
}
fn quadratic(e: &RoutedEdge) -> bool {
    !e.is_spline && e.points.len() == 3
}

fn segment_sq(p: P, a: P, b: P) -> f32 {
    let d = sub(b, a);
    let v = sub(p, a);
    let t = (dot(d, v) / sq(d).max(1e-8)).clamp(0., 1.);
    sq(sub(v, mul(d, t)))
}

// Project onto a shallow quadratic, refining the chord parameter along
// the tangent. Endpoints are always included, even for short curves.
fn distance(p: P, path: &[P], arc: bool) -> f32 {
    if !arc {
        return path
            .windows(2)
            .map(|s| segment_sq(p, s[0], s[1]))
            .fold(f32::INFINITY, f32::min)
            .sqrt();
    }
    let d = sub(path[2], path[0]);
    let v = sub(p, path[0]);
    let bend = sub(mul(sub(path[1], path[0]), 2.), d);
    let mut t = (dot(v, d) / sq(d).max(1e-8)).clamp(0., 1.);
    let residual = |t: f32| sub(sub(v, mul(d, t)), mul(bend, t * (1. - t)));
    for _ in 0..2 {
        let tangent = add(d, mul(bend, 1. - 2. * t));
        t = (t + dot(residual(t), tangent) / sq(tangent).max(1e-8)).clamp(0., 1.);
    }
    sq(residual(t)).min(sq(v)).min(sq(sub(v, d))).sqrt()
}

// Index the initial positions. Queries include the full allowed displacement,
// so the index stays conservative throughout the placement pass.
const MOVE: f32 = 14.;
#[derive(Default)]
struct Grid(HashMap<(i32, i32), Vec<usize>>);
fn cell(x: f32) -> i32 {
    (x / 80.).floor() as i32
}
impl Grid {
    fn new(pts: &[P]) -> Self {
        let mut grid = Self::default();
        for (i, p) in pts.iter().enumerate() {
            grid.0.entry((cell(p[0]), cell(p[1]))).or_default().push(i);
        }
        grid
    }
    fn around(&self, path: &[P], pad: f32) -> Vec<usize> {
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for p in path {
            for axis in 0..2 {
                lo[axis] = lo[axis].min(p[axis]);
                hi[axis] = hi[axis].max(p[axis]);
            }
        }
        let mut ids = Vec::new();
        for x in cell(lo[0] - pad)..=cell(hi[0] + pad) {
            for y in cell(lo[1] - pad)..=cell(hi[1] + pad) {
                if let Some(v) = self.0.get(&(x, y)) {
                    ids.extend_from_slice(v)
                }
            }
        }
        ids
    }
}

struct Clearance {
    // World-space distance to edge center that yields visual contact at each zoom.
    contact: [f32; 3],
    reach: f32,
    zoom: [f32; 3],
}
impl Clearance {
    fn cost(&self, d: f32, bridge: bool) -> f32 {
        if d > 55. {
            return 0.;
        }
        let mut cost = 0.;
        for i in 0..3 {
            let gap = (d - self.contact[i]) * self.zoom[i] - if bridge { 0.65 } else { 0. };
            cost += if gap <= 0. {
                120. + (-gap).min(10.) * 10.
            } else if gap < 2. {
                15. + (2. - gap) * 22.
            } else {
                (5. - gap).max(0.) * 5.
            };
        }
        cost
    }
}

// A quadratic departs from its endpoint chord by at most one quarter
// of the second difference. Test this inexpensive bound before projecting.
fn path_cost(
    path: &[P],
    arc: bool,
    near: &[usize],
    pts: &[P],
    limits: &[Clearance],
    ceiling: f32,
) -> f32 {
    let deviation = if arc {
        sq(sub(mul(sub(path[1], path[0]), 2.), sub(path[2], path[0]))).sqrt() * 0.25
    } else {
        0.
    };
    let mut total = 0.;
    for &i in near {
        let limit = &limits[i];
        if arc && segment_sq(pts[i], path[0], path[2]) > (limit.reach + deviation).powi(2) {
            continue;
        }
        total += limit.cost(distance(pts[i], path, arc), !arc);
        // All remaining terms are nonnegative. Keep the original order
        // for competing proposals so tie breaking stays deterministic.
        if total >= ceiling {
            break;
        }
    }
    total
}

fn shifted(e: &RoutedEdge, start: bool, delta: P) -> [P; 3] {
    let mut q = [e.points[0], add(e.points[1], mul(delta, 0.5)), e.points[2]];
    let side = if start { 0 } else { 2 };
    q[side] = add(q[side], delta);
    q
}

pub fn refine(
    nodes: &mut [PositionedNode],
    ids: &BTreeMap<String, usize>,
    edges: &mut [RoutedEdge],
    floor: Option<&FloorplanMeta>,
    bounds: [f32; 4],
) {
    let n = nodes.len();
    if n == 0 {
        return;
    }
    let fit = marks::fit(bounds);
    let limits: Vec<_> = nodes
        .iter()
        .map(|node| {
            let zoom = [fit, 1., 2.];
            let contact = zoom.map(|z| (node.mark.radius(z) + 0.45) / z);
            // Outside this distance, even the widest bridge has zero
            // penalty at all three zooms. Round outwards for f32.
            let reach = (0..3)
                .map(|i| contact[i] + 5.66 / zoom[i])
                .fold(0., f32::max)
                .min(55.01);
            Clearance {
                contact,
                zoom,
                reach,
            }
        })
        .collect();
    let mut pts: Vec<_> = nodes.iter().map(pos).collect();
    let grid = Grid::new(&pts);
    let mut incident = vec![Vec::new(); n];
    let mut nearby = vec![Vec::new(); n];
    let mut obstacles = vec![Vec::new(); edges.len()];
    let mut fixed = vec![false; n];
    for (k, e) in edges.iter().enumerate() {
        let (Some(&a), Some(&b)) = (ids.get(&e.source), ids.get(&e.target)) else {
            continue;
        };
        if e.points.len() < 2 {
            continue;
        }
        for i in [a, b] {
            fixed[i] |= !quadratic(e);
            incident[i].push((k, i == a));
        }
        let arc = quadratic(e);
        for i in grid.around(&e.points, 76.) {
            if i == a || i == b {
                continue;
            }
            let d = distance(pts[i], &e.points, arc);
            if d <= 76. {
                nearby[i].push(k);
                obstacles[k].push(i);
            }
        }
    }
    // Evaluate the obstructed paths AND every tie attached to the proposed
    // mover. A move cannot create a worker overlap or cross a room boundary.
    for i in 0..n {
        let node = &nodes[i];
        if fixed[i] || node.is_pier_docked || node.is_isolated_component {
            continue;
        }
        let obstruction = |p: P, ceiling: f32| {
            let mut total = 0.;
            for &k in &nearby[i] {
                let e = &edges[k];
                total += limits[i].cost(distance(p, &e.points, quadratic(e)), e.is_cross_group);
                if total >= ceiling {
                    break;
                }
            }
            total
        };
        let start = obstruction(pts[i], f32::INFINITY);
        if start < 6. {
            continue;
        }
        let room = floor.and_then(|fp| {
            node.sub_hull_id
                .as_ref()
                .and_then(|id| fp.l1_rects.get(id))
                .or_else(|| node.hull_id.as_ref().and_then(|id| fp.l0_rects.get(id)))
        });
        let neighbors = grid.around(&[pts[i]], 120.);
        let attached = |delta: P, ceiling: f32| {
            let mut total = 0.;
            for &(k, src) in &incident[i] {
                total += path_cost(
                    &shifted(&edges[k], src, delta),
                    true,
                    &obstacles[k],
                    &pts,
                    &limits,
                    ceiling,
                );
                if total >= ceiling {
                    break;
                }
            }
            total
        };
        let mut best = start + attached([0., 0.], f32::INFINITY);
        let mut change = [0., 0.];
        for step in [6., MOVE] {
            for k in 0..8 {
                let angle = k as f32 * std::f32::consts::FRAC_PI_4;
                let delta = [step * angle.cos(), step * angle.sin()];
                let p = add(pts[i], delta);
                let pad = node.radius + 3.;
                if room.is_some_and(|r| {
                    p[0] < r.x0 + pad || p[0] > r.x1 - pad || p[1] < r.y0 + pad || p[1] > r.y1 - pad
                }) {
                    continue;
                }
                if neighbors.iter().any(|&j| {
                    let minimum = (node.radius + nodes[j].radius + 5.)
                        .max((limits[i].contact[0] + limits[j].contact[0]).min(90.));
                    i != j && sq(sub(p, pts[j])) < minimum.powi(2).min(sq(sub(pts[i], pts[j])))
                }) {
                    continue;
                }
                let next = obstruction(p, start.min(best));
                if next >= start || next + step * 0.85 >= best {
                    continue;
                }
                let value = next + attached(delta, best) + step * 0.85;
                if value < best {
                    best = value;
                    change = delta;
                }
            }
        }
        if change != [0., 0.] {
            pts[i] = add(pts[i], change);
            for &(k, src) in &incident[i] {
                let q = shifted(&edges[k], src, change);
                edges[k].points.copy_from_slice(&q);
            }
        }
    }
    for (node, p) in nodes.iter_mut().zip(&pts) {
        [node.x, node.y] = *p;
    }

    // A bundle can have multiple ties from the same worker. Route each
    // worker/portal pair once, independently of the far endpoint.
    let mut branches = BTreeMap::new();
    for edge in edges.iter_mut() {
        let Some(channel) = edge
            .channel_id
            .as_deref()
            .filter(|id| id.starts_with("conc:"))
        else {
            continue;
        };
        let len = edge.points.len();
        if len < 12 {
            continue;
        }
        for (source, id) in [(true, &edge.source), (false, &edge.target)] {
            let worker = ids[id];
            let path = if source {
                &mut edge.points[..6]
            } else {
                &mut edge.points[len - 6..]
            };
            if source {
                path.reverse();
            }
            let best = branches.entry((channel, worker)).or_insert_with(|| {
                let portal = path[0];
                let d = sub(path[1], portal);
                let normal = mul(d, 1. / sq(d).sqrt().max(0.001));
                let mut best: [P; 6] = path.try_into().unwrap();
                let mut near = grid.around(path, 60.);
                near.retain(|&j| j != worker);
                let mut score = path_cost(path, false, &near, &pts, &limits, f32::INFINITY);
                for fraction in [0.2, 0.65, 0.82, 0.1] {
                    if score == 0. {
                        break;
                    }
                    let trial =
                        crate::routing::branch_points(portal, pts[worker], normal, fraction);
                    let value = path_cost(&trial, false, &near, &pts, &limits, score)
                        + (fraction - 0.42).abs() * 12.;
                    if value < score {
                        score = value;
                        best = trial;
                    }
                }
                best
            });
            path.copy_from_slice(best);
            if source {
                path.reverse();
            }
        }
    }

    // Give neighboring spans a common bend direction, independent of
    // endpoint order. Aim away from the middle of the connected workers.
    let mut centers = BTreeMap::<usize, (P, f32)>::new();
    let mut center = [0., 0.];
    let mut count = 0_f32;
    if floor.is_none() {
        for node in nodes.iter().filter(|n| n.degree > 0) {
            let (sum, size) = centers.entry(node.community_id).or_default();
            *sum = add(*sum, pos(node));
            *size += 1.;
            center = add(center, pos(node));
            count += 1.;
        }
        center = mul(center, 1. / count.max(1.));
        for (sum, size) in centers.values_mut() {
            *sum = mul(*sum, 1. / *size);
        }
    }

    // Prefer a direct chord, then a single shallow arc. Control offset <=
    // 0.48 chord lengths bounds the curve length to under 1.14x the chord.
    for e in edges.iter_mut() {
        if !quadratic(e) {
            continue;
        }
        let a = e.points[0];
        let b = e.points[2];
        let d = sub(b, a);
        let len = sq(d).sqrt().max(1.);
        let normal = [-d[1] / len, d[0] / len];
        let mid = mul(add(a, b), 0.5);
        let max = (len * 0.48).min(60.);
        // Keep local arcs inside their department. The convex hull of the
        // endpoints and control point contains the entire curve.
        let room = floor.and_then(|fp| {
            nodes[ids[&e.source]]
                .hull_id
                .as_ref()
                .and_then(|id| fp.l0_rects.get(id))
        });
        let clearance = max * 0.5 + 55.01;
        let candidates: Vec<_> = grid
            .around(&[a, b], clearance + MOVE)
            .into_iter()
            .filter(|&i| {
                nodes[i].id != e.source
                    && nodes[i].id != e.target
                    && segment_sq(pts[i], a, b) < clearance.powi(2)
            })
            .collect();
        let mut best = f32::INFINITY;
        let mut ctrl = mid;
        for t in [0., 0.2, -0.2, 0.4, -0.4, 0.6, -0.6, 0.8, -0.8, 1., -1.] {
            let offset = t * max;
            let c = add(mid, mul(normal, offset));
            if t != 0.
                && room.is_some_and(|r| c[0] < r.x0 || c[0] > r.x1 || c[1] < r.y0 || c[1] > r.y1)
            {
                continue;
            }
            // Magnitudes are nondecreasing, so later bends cannot
            // recover once their penalty alone reaches the incumbent.
            if offset.abs() * 0.35 + 8. * t * t >= best {
                break;
            }
            let score = path_cost(&[a, c, b], true, &candidates, &pts, &limits, best)
                + offset.abs() * 0.35
                + 8. * t * t;
            if score < best {
                best = score;
                ctrl = c
            }
            if best == 0. {
                break;
            }
        }
        // A long crossing rises at most 3% of its span. Try a half
        // rise before retaining the clearance solver's original route.
        if floor.is_none() && len > 140. {
            let from = nodes[ids[&e.source]].community_id;
            let to = nodes[ids[&e.target]].community_id;
            if from != to {
                if let (Some(&(u, _)), Some(&(v, _))) = (centers.get(&from), centers.get(&to)) {
                    let axis = sub(v, u);
                    let outward = dot([-axis[1], axis[0]], sub(u, center));
                    let side = if outward.abs() < 1. {
                        if from < to {
                            1.
                        } else {
                            -1.
                        }
                    } else {
                        outward.signum()
                    };
                    let bow = side * ((len - 140.) * 0.06).min(max);
                    let baseline = path_cost(
                        &[a, ctrl, b],
                        true,
                        &candidates,
                        &pts,
                        &limits,
                        f32::INFINITY,
                    );
                    for weight in [1., 0.5] {
                        let c = add(mid, mul(normal, bow * weight));
                        if path_cost(&[a, c, b], true, &candidates, &pts, &limits, baseline + 1.)
                            <= baseline
                        {
                            ctrl = c;
                            break;
                        }
                    }
                }
            }
        }
        e.points[1] = ctrl;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        layout,
        model::{Assessment, AttributeDef, LayoutConfig, NetworkGraph, PersonNode, TieEdge},
    };

    fn synthetic_graph() -> NetworkGraph {
        let attributes = |dept: &str, role: &str| {
            BTreeMap::from([
                ("department".to_owned(), Some(dept.to_owned())),
                ("role".to_owned(), Some(role.to_owned())),
            ])
        };
        NetworkGraph {
            id: "synthetic_clearance".to_owned(),
            label: "Synthetic Clearance".to_owned(),
            description: "Minimal graph for local clearance refinement tests".to_owned(),
            attribute_defs: vec![
                AttributeDef {
                    key: "department".to_owned(),
                    label: "Department".to_owned(),
                    values: vec!["Dept A".to_owned()],
                },
                AttributeDef {
                    key: "role".to_owned(),
                    label: "Role".to_owned(),
                    values: vec!["Role 1".to_owned()],
                },
            ],
            default_grouping: vec!["department".to_owned()],
            nodes: vec![
                PersonNode {
                    id: "w1".to_owned(),
                    name: "Worker 1".to_owned(),
                    assessment: Assessment::Leader,
                    languages: vec!["en".to_owned()],
                    attributes: attributes("Dept A", "Role 1"),
                },
                PersonNode {
                    id: "w2".to_owned(),
                    name: "Worker 2".to_owned(),
                    assessment: Assessment::Supporter,
                    languages: vec!["en".to_owned()],
                    attributes: attributes("Dept A", "Role 1"),
                },
                PersonNode {
                    id: "w3".to_owned(),
                    name: "Worker 3".to_owned(),
                    assessment: Assessment::Unassessed,
                    languages: vec!["en".to_owned()],
                    attributes: attributes("Dept A", "Role 1"),
                },
            ],
            edges: vec![TieEdge {
                source: "w1".to_owned(),
                target: "w2".to_owned(),
                weight: 1.0,
                kind: "coworker".to_owned(),
            }],
        }
    }

    #[test]
    fn prefer_moving_blocker_then_limit_bypass() {
        let graph = synthetic_graph();
        let ctx = layout::run_layout(&graph, &LayoutConfig::default());
        for fixed in [false, true] {
            let mut nodes = ctx.nodes[..3].to_vec();
            for (i, n) in nodes.iter_mut().enumerate() {
                n.x = [0., 120., 60.][i];
                n.y = 0.;
                n.radius = 6.;
                n.mark.base = 6.;
                n.is_pier_docked = fixed;
                n.is_isolated_component = false;
            }
            let mut edges = [RoutedEdge {
                index: 0,
                source: nodes[0].id.clone(),
                target: nodes[1].id.clone(),
                points: vec![[0., 0.], [60., 0.], [120., 0.]],
                is_spline: false,
                direct_control: None,
                weight: 1.,
                kind: String::new(),
                is_spine: true,
                overview_alpha: 0.18,
                is_cross_group: false,
                is_cross_subgroup: false,
                channel_id: None,
                lane_index: 0,
                lane_count: 1,
            }];
            refine(
                &mut nodes,
                &ctx.id_to_idx,
                &mut edges,
                None,
                [0., 0., 120., 80.],
            );
            let path = &edges[0].points;
            assert_eq!(path[0], pos(&nodes[0]));
            assert_eq!(path[2], pos(&nodes[1]));
            assert!(distance(pos(&nodes[2]), path, true) > 9.);
            if fixed {
                assert_eq!(pos(&nodes[2]), [60., 0.]);
                assert!(path[1][1].abs() <= 120. * 0.48);
            } else {
                assert!(nodes[2].y.abs() <= MOVE);
                assert_eq!(path[1], [60., 0.]);
            }
        }
    }
}
