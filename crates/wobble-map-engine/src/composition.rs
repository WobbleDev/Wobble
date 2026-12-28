//! Bounded room-local operations. The original assignment is always an option.
use crate::{
    layout::{LayoutContext, PlateRect},
    model::PositionedNode,
};
use std::collections::BTreeMap;
type Point = [f32; 2];
fn point(n: &PositionedNode) -> Point {
    [n.x, n.y]
}
fn dist(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

struct Room {
    key: String,
    bounds: PlateRect,
    members: Vec<usize>,
    movable: Vec<usize>,
    ties: Vec<(usize, usize)>,
    density: f32,
    pitch: f32,
    passages: Vec<(usize, Point, Point)>,
}
impl Room {
    fn new(key: String, bounds: PlateRect, members: Vec<usize>, ctx: &LayoutContext) -> Self {
        let movable = members
            .iter()
            .copied()
            .filter(|&i| !ctx.nodes[i].is_pier_docked)
            .collect();
        let mut ties = Vec::new();
        let mut internal = 0;
        for &i in &members {
            for &(j, _, _) in &ctx.adj[i] {
                let same = members.binary_search(&j).is_ok();
                if !same || i < j {
                    ties.push((i, j));
                    internal += usize::from(same);
                }
            }
        }
        let n = members.len().max(1) as f32;
        let density = 2. * internal as f32 / n;
        let pitch = ((bounds.width() * bounds.height() / n).sqrt() / 6.).clamp(5., 14.);
        // Keep the approaches to docked workers clear, even when a tie
        // starts in a neighboring room and crosses this one on its way out.
        let mut passages = vec![];
        if let Some(fp) = &ctx.floorplan {
            for (i, n) in ctx.nodes.iter().enumerate() {
                let Some(side) = fp.node_dock_side[i] else {
                    continue;
                };
                let Some(plate) = n.hull_id.as_ref().and_then(|h| fp.l0_rects.get(h)) else {
                    continue;
                };
                let dest = match side {
                    0 => [n.x, plate.y0],
                    1 => [n.x, plate.y1],
                    2 => [plate.x0, n.y],
                    _ => [plate.x1, n.y],
                };
                if n.x.min(dest[0]) <= bounds.x1
                    && n.x.max(dest[0]) >= bounds.x0
                    && n.y.min(dest[1]) <= bounds.y1
                    && n.y.max(dest[1]) >= bounds.y0
                {
                    passages.push((i, point(n), dest));
                }
            }
        }
        Self {
            key,
            bounds,
            members,
            movable,
            ties,
            density,
            pitch,
            passages,
        }
    }

    fn fits(&self, p: &[Point], nodes: &[PositionedNode]) -> bool {
        let r = self.bounds;
        self.movable.iter().all(|&i| {
            let [x, y] = p[i];
            let pad = nodes[i].radius + 4.;
            x >= r.x0 + pad
                && x <= r.x1 - pad
                && y >= r.y0 + pad
                && y <= r.y1 - pad
                && self
                    .members
                    .iter()
                    .all(|&j| i == j || dist(p[i], p[j]) >= nodes[i].radius + nodes[j].radius + 4.)
        })
    }

    // A symmetric collision can survive repeated projection against a wall.
    // Only search the local grid for a worker that actually intersects another.
    fn repair(&self, p: &mut [Point], nodes: &[PositionedNode]) -> usize {
        let mut count = 0;
        let r = self.bounds;
        for &i in &self.movable {
            let clear = |q: Point, gap: f32| {
                self.members
                    .iter()
                    .all(|&j| i == j || dist(q, p[j]) >= nodes[i].radius + nodes[j].radius + gap)
            };
            if clear(p[i], 0.) {
                continue;
            }
            let pad = nodes[i].radius + 4.;
            let mut closest = None;
            let mut best = f32::INFINITY;
            let mut y = r.y0 + pad;
            while y <= r.y1 - pad {
                let mut x = r.x0 + pad;
                while x <= r.x1 - pad {
                    let q = [x, y];
                    let d = dist(p[i], q);
                    if d < best && clear(q, 4.) {
                        best = d;
                        closest = Some(q);
                    }
                    x += self.pitch * 0.5;
                }
                y += self.pitch * 0.5;
            }
            if let Some(q) = closest {
                p[i] = q;
                count += 1;
            }
        }
        count
    }

    fn energy(&self, p: &[Point], nodes: &[PositionedNode]) -> f32 {
        let alignment = if self.density > 3. { 0.08 } else { 0.19 };
        let mut cost = 0.;
        // Protect one horizontal name slot for the local hub. Either side can
        // satisfy it. Defer crowded names to the label solver at closer zoom.
        if let Some(&hub) = self.members.iter().max_by_key(|&&i| nodes[i].degree) {
            let h = &nodes[hub];
            let width = crate::labels::measure_text_width(&h.name, 12.) + 8.;
            let free = [-1., 1.].into_iter().any(|dir| {
                let near = p[hub][0] + dir * (h.radius + 5.);
                let end = near + dir * width;
                end >= self.bounds.x0
                    && end <= self.bounds.x1
                    && self.members.iter().all(|&j| {
                        j == hub
                            || (p[j][1] - p[hub][1]).abs() > nodes[j].radius + 8.
                            || p[j][0] + nodes[j].radius < near.min(end)
                            || p[j][0] - nodes[j].radius > near.max(end)
                    })
            });
            if !free {
                cost += 22.;
            }
        }
        for &(dock, a, b) in &self.passages {
            for &i in &self.movable {
                if i == dock {
                    continue;
                }
                let gap = crate::hulls::dist_point_to_segment(p[i], a, b) - nodes[i].radius;
                cost += (6. - gap).max(0.) * 8.;
            }
        }
        for &(i, j) in &self.ties {
            let dx = (p[i][0] - p[j][0]).abs();
            let dy = (p[i][1] - p[j][1]).abs();
            let angular = dx.min(dy).min((dx - dy).abs() * 0.707);
            let same = nodes[i].community_id == nodes[j].community_id;
            cost += dx.hypot(dy) * (if same { 1.12 } else { 1. }) + alignment * angular;
        }
        cost
    }
}

fn rooms(ctx: &LayoutContext) -> Vec<Room> {
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, n) in ctx.nodes.iter().enumerate() {
        if n.is_isolated_component {
            continue;
        }
        let id = n
            .sub_hull_id
            .as_ref()
            .or(n.hull_id.as_ref())
            .cloned()
            .unwrap_or_else(|| "Network".into());
        groups.entry(id).or_default().push(i);
    }
    groups
        .into_iter()
        .filter_map(|(key, members)| {
            let fp = ctx.floorplan.as_ref()?;
            let bounds = *fp.l1_rects.get(&key).or_else(|| fp.l0_rects.get(&key))?;
            Some(Room::new(key, bounds, members, ctx))
        })
        .collect()
}

// Test a nearby lattice point or an exchange. Preserve the current geometry
// when both are inferior. Bound work for large, densely populated rooms.
fn refine_slots(room: &Room, p: &mut [Point], nodes: &[PositionedNode]) -> (usize, usize) {
    let mut aligned = 0;
    let mut swaps = 0;
    let mut best = room.energy(p, nodes);
    let unit = room.pitch;
    for &i in room.movable.iter().take(96) {
        let old = p[i];
        let snap = old.map(|x| (x / unit).round() * unit);
        let mut chosen = old;
        for q in [[snap[0], old[1]], [old[0], snap[1]], snap] {
            p[i] = q;
            let score = room.energy(p, nodes) + dist(q, old) * 0.3;
            if score < best && room.fits(p, nodes) {
                chosen = q;
                best = score;
            }
        }
        p[i] = chosen;
        aligned += usize::from(old != chosen);
        best = room.energy(p, nodes);
        if room.members.len() > 60 {
            continue;
        }
        for &j in &room.movable {
            if j <= i || dist(p[i], p[j]) > unit * 10. {
                continue;
            }
            let shift = dist(p[i], p[j]);
            p.swap(i, j);
            let score = room.energy(p, nodes);
            if score + shift * 0.22 < best && room.fits(p, nodes) {
                best = score;
                swaps += 1;
                break;
            }
            p.swap(i, j);
        }
    }
    (aligned, swaps)
}

// Transform the interior as a unit, leaving boundary access and other rooms
// untouched. A linear team also gets an arrangement in graph traversal order.
fn arrange(room: &Room, p: &mut [Point], ctx: &LayoutContext) -> &'static str {
    let r = room.bounds;
    let base: Vec<_> = room.movable.iter().map(|&i| p[i]).collect();
    let mut chosen = base.clone();
    let mut name = "existing";
    let mut best = room.energy(p, &ctx.nodes);
    let mut try_plan = |label, candidate: Vec<Point>| {
        let mut shift = 0.;
        for (k, &i) in room.movable.iter().enumerate() {
            p[i] = candidate[k];
            shift += dist(base[k], p[i]);
        }
        let score = room.energy(p, &ctx.nodes) + 0.07 * shift;
        if score < best && room.fits(p, &ctx.nodes) {
            best = score;
            name = label;
            chosen = candidate;
        }
    };
    for (label, op) in [
        ("mirror X", 0),
        ("mirror Y", 1),
        ("half turn", 2),
        ("quarter turn", 3),
    ] {
        if op == 3 && r.width().max(r.height()) > 1.5 * r.width().min(r.height()) {
            continue;
        }
        try_plan(
            label,
            base.iter()
                .map(|&[x, y]| match op {
                    0 => [2. * r.cx() - x, y],
                    1 => [x, 2. * r.cy() - y],
                    2 => [2. * r.cx() - x, 2. * r.cy() - y],
                    _ => [r.cx() + y - r.cy(), r.cy() + r.cx() - x],
                })
                .collect(),
        );
    }
    let n = room.movable.len();
    if n == room.members.len() && (2..=12).contains(&n) {
        let adjacent = |i: usize| {
            ctx.adj[i]
                .iter()
                .filter_map(|&(j, _, _)| room.members.binary_search(&j).ok())
                .collect::<Vec<_>>()
        };
        let links: Vec<_> = room.members.iter().copied().map(adjacent).collect();
        if let Some(mut at) = links.iter().position(|ns| ns.len() == 1) {
            let mut order = vec![];
            while !order.contains(&at) {
                order.push(at);
                let Some(&next) = links[at].iter().find(|v| !order.contains(v)) else {
                    break;
                };
                at = next;
            }
            if order.len() == n && links.iter().all(|ns| ns.len() <= 2) {
                for reverse in [false, true] {
                    let mut chain = vec![[0., 0.]; n];
                    for (rank, &k) in order.iter().enumerate() {
                        let t =
                            ((rank as f32 + 0.5) / n as f32 - 0.5) * if reverse { -1. } else { 1. };
                        chain[k] = if r.width() > r.height() {
                            [r.cx() + t * r.width(), r.cy()]
                        } else {
                            [r.cx(), r.cy() + t * r.height()]
                        };
                    }
                    try_plan("chain", chain);
                }
            }
        }
        if let Some((hub, neighbors)) = links.iter().enumerate().max_by_key(|(_, ns)| ns.len()) {
            if n >= 4 && neighbors.len() * 2 >= n {
                let mut ring = vec![[r.cx(), r.cy()]; n];
                let mut k = 0;
                for (i, slot) in ring.iter_mut().enumerate() {
                    if i == hub {
                        continue;
                    }
                    let a = std::f32::consts::TAU * k as f32 / (n - 1) as f32;
                    *slot = [
                        r.cx() + 0.32 * r.width() * a.cos(),
                        r.cy() + 0.32 * r.height() * a.sin(),
                    ];
                    k += 1;
                }
                try_plan("hub", ring);
            }
        }
    }
    for (&i, point) in room.movable.iter().zip(chosen) {
        p[i] = point;
    }
    name
}

pub fn improve(ctx: &mut LayoutContext, variant: u8) {
    if variant == 0 {
        return;
    }
    // Free variants change the spring strength during placement.
    if ctx.floorplan.is_none() {
        return;
    }
    let mut positions: Vec<_> = ctx.nodes.iter().map(point).collect();
    for room in rooms(ctx) {
        if room.movable.is_empty() || room.members.len() > 180 {
            continue;
        }
        let repairs = room.repair(&mut positions, &ctx.nodes);
        if repairs > 0 {
            ctx.profile
                .adaptations
                .push(format!("{} · {} overlap repairs", room.key, repairs));
        }
        let (aligned, swaps) = refine_slots(&room, &mut positions, &ctx.nodes);
        let form = arrange(&room, &mut positions, ctx);
        if aligned + swaps > 0 || form != "existing" {
            ctx.profile.adaptations.push(format!(
                "{} · {} aligned · {} swaps · {}",
                room.key, aligned, swaps, form
            ));
        }
    }
    for (i, n) in ctx.nodes.iter_mut().enumerate() {
        [n.x, n.y] = positions[i];
    }
}
