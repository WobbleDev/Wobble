//! Embed a network of neighborhoods, then unfold each one using the same
//! distance solver. The final pass works on individual ties without boundaries.
use crate::layout::{resolve_collisions_local, seg_hit};
use crate::neighborhoods::Structure;
use std::collections::{BTreeMap, HashMap, VecDeque};

type Point = [f32; 2];
type Links = Vec<(usize, f32, usize)>;

fn hops(start: usize, adj: &[Links]) -> Vec<usize> {
    let mut d = vec![usize::MAX; adj.len()];
    d[start] = 0;
    let mut queue = VecDeque::from([start]);
    while let Some(i) = queue.pop_front() {
        for &(j, _, _) in &adj[i] {
            if d[j] == usize::MAX {
                d[j] = d[i] + 1;
                queue.push_back(j);
            }
        }
    }
    d
}

// Start along a long path, then pick a second axis across it. This leaves
// chains long and narrow without forcing a dense mesh onto a line.
fn embed(adj: &[Links], sizes: &[f32], coarse: bool, overlap: &[f32], spring: f32) -> Vec<Point> {
    let n = adj.len();
    if n < 2 {
        return vec![[0., 0.]; n];
    }
    let ids: Vec<_> = (0..n).collect();
    let far = |dist: &[usize]| *ids.iter().max_by_key(|&&i| dist[i]).unwrap();
    let a = far(&hops(ids[0], adj));
    let left = hops(a, adj);
    let b = far(&left);
    let right = hops(b, adj);
    let span = left[b] as f32;
    let transverse = *ids.iter().max_by_key(|&&i| left[i] + right[i]).unwrap();
    let top = hops(transverse, adj);
    let bottom = hops(far(&top), adj);
    let pitch = if coarse {
        72. + 2. * sizes.iter().sum::<f32>() / n as f32
    } else {
        72.
    } * (n as f32 / 120.).max(1.).powf(0.22);
    let slope = (top[b] as f32 - bottom[b] as f32 - top[a] as f32 + bottom[a] as f32) / span;
    let mut points: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(k, &i)| {
            let angle = k as f32 * 2.399963;
            let jitter = 0.16 * (k as f32 + 1.).sqrt().min(5.);
            let x = (left[i] as f32 - right[i] as f32) * 0.5;
            let y = (top[i] as f32 - bottom[i] as f32 - x * slope) * 0.5;
            [
                pitch * (x + jitter * angle.cos()),
                pitch * (y + jitter * angle.sin()),
            ]
        })
        .collect();
    // Full graph distances on small networks. On large ones sample far-apart
    // landmarks, retaining every direct tie in the local part of the solve.
    let mut targets = vec![Vec::new(); n];
    let mut nearest = vec![usize::MAX; n];
    let mut pivot = a;
    let count = if n <= 140 { n } else { 32 };
    for _ in 0..count {
        let d = hops(ids[pivot], adj);
        for (k, &i) in ids.iter().enumerate() {
            nearest[k] = nearest[k].min(d[i]);
            if k == pivot {
                continue;
            }
            let steps = d[i] as f32;
            let length = pitch * steps.powf(0.9);
            targets[k].push((pivot, length, 1. / (steps * steps)));
        }
        pivot = (0..n).max_by_key(|&k| nearest[k]).unwrap();
    }
    for (i, ns) in adj.iter().enumerate() {
        for &(j, weight, e) in ns {
            let (rest, pull) = if coarse {
                let strength = weight.sqrt().min(5.);
                (sizes[i] + sizes[j] + 115. / strength, strength)
            } else {
                let shared = overlap[e];
                (
                    sizes[i] + sizes[j] + 52. - 26. * shared,
                    spring * (1. + 2. * shared),
                )
            };
            targets[i].push((j, rest, pull));
        }
    }
    let mut next = points.clone();
    for tick in 0..80 {
        for (k, &[x, y]) in points.iter().enumerate() {
            let (mut dx, mut dy, mut sum) = (0., 0., 0.);
            for &(j, length, weight) in &targets[k] {
                let vx = points[j][0] - x;
                let vy = points[j][1] - y;
                let f = weight * (1. - length / (vx * vx + vy * vy).sqrt().max(0.01));
                dx += f * vx;
                dy += f * vy;
                sum += weight;
            }
            let step = 0.72 * (1. - tick as f32 / 90.) / sum;
            next[k] = [x + dx * step, y + dy * step];
        }
        std::mem::swap(&mut points, &mut next);
        if tick % 4 == 3 {
            resolve_collisions_local(&mut points, sizes, if coarse { 54. } else { 22. }, 2);
        }
    }

    resolve_collisions_local(&mut points, sizes, if coarse { 56. } else { 18. }, 20);
    if !coarse {
        untangle(adj, &mut points);
    }
    points
}

// Try nearby exchanges inside a neighborhood before aiming its external
// ties. Limit both the local edge set and the number of trials per person.
fn untangle(adj: &[Links], points: &mut [Point]) {
    if adj.len() < 4 || adj.len() > 96 {
        return;
    }
    let edges: Vec<_> = adj
        .iter()
        .enumerate()
        .flat_map(|(i, ns)| {
            ns.iter()
                .filter_map(move |&(j, _, _)| (i < j).then_some((i, j)))
        })
        .collect();
    if edges.len() > 240 {
        return;
    }
    for i in 0..adj.len() {
        for &(j, _, _) in adj[i].iter().filter(|e| e.0 > i).take(4) {
            if adj[i].len() + adj[j].len() > 18
                || (points[i][0] - points[j][0]).hypot(points[i][1] - points[j][1]) > 96.
            {
                continue;
            }
            let score = |p: &[Point]| {
                let mut cuts = 0;
                let mut length = 0.;
                for a in [i, j] {
                    for &(b, _, _) in &adj[a] {
                        length += (p[a][0] - p[b][0]).hypot(p[a][1] - p[b][1]);
                        for &(u, v) in &edges {
                            if u == a
                                || v == a
                                || u == b
                                || v == b
                                || (a == j && (u == i || v == i))
                            {
                                continue;
                            }
                            if seg_hit(p[a], p[b], p[u], p[v]) {
                                cuts += 1;
                            }
                        }
                    }
                }
                (cuts, length)
            };
            let before = score(points);
            if before.0 == 0 {
                continue;
            }
            points.swap(i, j);
            let after = score(points);
            if after.0 >= before.0 || after.1 > before.1 * 1.04 {
                points.swap(i, j);
            }
        }
    }
}

// A spatial grid keeps repulsion local. Unrelated circles leave open space
// between them, with a smaller gap for workers who have ties across the gap.
struct Grid(HashMap<(i32, i32), Vec<usize>>);
impl Grid {
    fn cell([x, y]: Point) -> (i32, i32) {
        ((x / 112.).floor() as i32, (y / 112.).floor() as i32)
    }
    fn new(p: &[Point]) -> Self {
        let mut map = HashMap::new();
        for (i, &xy) in p.iter().enumerate() {
            map.entry(Self::cell(xy)).or_insert_with(Vec::new).push(i);
        }
        Self(map)
    }
    fn near(&self, p: Point, range: i32) -> impl Iterator<Item = usize> + '_ {
        let (x, y) = Self::cell(p);
        (-range..=range).flat_map(move |a| {
            (-range..=range)
                .flat_map(move |b| self.0.get(&(x + a, y + b)).into_iter().flatten().copied())
        })
    }
}

// Choose a rigid orientation first. Penalize empty corners so a diagonal
// chain isn't mistaken for an efficient rectangular arrangement.
fn orient(points: &mut [Point], sizes: &[f32], aspect: f32, padding: [f32; 2]) -> [f32; 2] {
    let mut best = f32::INFINITY;
    let mut angle = 0.;
    let mut extent = [0.; 2];
    for step in -36..36 {
        let turn = step as f32 * std::f32::consts::PI / 72.;
        let (sin, cos) = turn.sin_cos();
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for (&[x, y], &r) in points.iter().zip(sizes) {
            let q = [x * cos - y * sin, x * sin + y * cos];
            for a in 0..2 {
                lo[a] = lo[a].min(q[a] - r);
                hi[a] = hi[a].max(q[a] + r);
            }
        }
        let w = hi[0] - lo[0] + padding[0];
        let h = hi[1] - lo[1] + padding[1];
        let score = (w / aspect).max(h) + 0.12 * (w * h / aspect).sqrt() + 0.005 * turn.abs() * h;
        if score < best {
            best = score;
            angle = turn;
            extent = [w, h];
        }
    }
    let (sin, cos) = angle.sin_cos();
    for p in points {
        let [x, y] = *p;
        *p = [x * cos - y * sin, x * sin + y * cos];
    }
    extent
}

// Place tightly linked neighborhoods near each other, leaving wider gaps
// between networks that exchange relatively few ties.
fn geography(links: &[Links], sizes: &[f32], regions: &[usize], aspect: f32) -> Vec<Point> {
    let mut parts = BTreeMap::<usize, Vec<usize>>::new();
    let mut slot = vec![0; links.len()];
    for (i, &r) in regions.iter().enumerate() {
        let list = parts.entry(r).or_default();
        slot[i] = list.len();
        list.push(i);
    }
    let index: BTreeMap<_, _> = parts.keys().enumerate().map(|(k, &r)| (r, k)).collect();
    let mut points = vec![[0., 0.]; links.len()];
    let mut outer = Vec::new();
    let mut radii = Vec::new();
    for (&r, part) in &parts {
        let mut between = BTreeMap::new();
        let mut inner = Vec::new();
        let mut local = Vec::new();
        for &i in part {
            let mut ns = Vec::new();
            for &(j, w, _) in &links[i] {
                if regions[j] == r {
                    ns.push((slot[j], w, 0));
                } else {
                    *between.entry(index[&regions[j]]).or_insert(0.) += w;
                }
            }
            inner.push(ns);
            local.push(sizes[i]);
        }
        outer.push(
            between
                .into_iter()
                .map(|(j, w)| (j, w, 0))
                .collect::<Links>(),
        );
        let sub = embed(&inner, &local, true, &[], 1.);
        let mut center = [0., 0.];
        for p in &sub {
            for a in 0..2 {
                center[a] += p[a] / part.len() as f32;
            }
        }
        let mut reach = 0_f32;
        let mut area = 0_f32;
        for (&i, p) in part.iter().zip(sub) {
            let x = p[0] - center[0];
            let y = p[1] - center[1];
            points[i] = [x, y];
            reach = reach.max(x.hypot(y) + sizes[i]);
            area += (sizes[i] + 36.).powi(2);
        }
        // Long branches can interleave. Reserve the occupied area and
        // resolve actual neighborhood conflicts after rotation.
        radii.push(reach.min(area.sqrt() * 1.06));
    }
    let anchors = embed(&outer, &radii, true, &[], 1.);
    for (&r, part) in &parts {
        let [cx, cy] = anchors[index[&r]];
        let (mut dot, mut cross) = (0_f32, 0_f32);
        for &i in part {
            let [x, y] = points[i];
            for &(j, w, _) in &links[i] {
                if regions[j] == r {
                    continue;
                }
                let [u, v] = anchors[index[&regions[j]]];
                dot += w * (x * (u - cx) + y * (v - cy));
                cross += w * (x * (v - cy) - y * (u - cx));
            }
        }
        let (sin, cos) = cross.atan2(dot).sin_cos();
        for &i in part {
            let [x, y] = points[i];
            points[i] = [cx + x * cos - y * sin, cy + x * sin + y * cos];
        }
    }
    // Sparse graphs with many neighborhoods can spend most of their
    // area on empty corridors. Shorten those spans without squeezing
    // individual crews. A contact-rich neighborhood keeps its footprint.
    let compact = ((links.len() as f32 - 12.) / 48.).clamp(0., 1.);
    if compact > 0. {
        for p in &mut points {
            p[0] *= 1. - compact * 0.24;
            p[1] *= 1. - compact * 0.24;
        }
    }
    if parts.len() < links.len() || compact > 0. {
        resolve_collisions_local(&mut points, sizes, 86. - 22. * compact, 24);
    }
    // Spread centers along the short axis. Local worker geometry is still
    // independent of this adjustment and will be placed at full resolution.
    let [w, h] = orient(&mut points, sizes, aspect, [0., 0.]);
    let ratio = (aspect * h / w).clamp(0.5, 2.);
    for p in &mut points {
        p[0] *= ratio.max(1.);
        p[1] /= ratio.min(1.);
    }
    points
}

fn settle(
    ids: &[usize],
    adj: &[Links],
    radii: &[f32],
    social: &Structure,
    variant: u8,
    aspect: f32,
    region_ids: &mut [Option<usize>],
) -> Vec<Point> {
    let n = ids.len();
    let sizes: Vec<_> = ids.iter().map(|&i| radii[i]).collect();
    let spring = match variant {
        1 => 2.8,
        2 => 0.8,
        _ => 1.6,
    };
    let mut local = HashMap::new();
    let mut group_index = BTreeMap::new();
    let mut groups = Vec::<Vec<usize>>::new();
    let mut group = Vec::new();
    let mut slot = Vec::new();
    for (k, &i) in ids.iter().enumerate() {
        local.insert(i, k);
        let g = *group_index.entry(social.groups[i]).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        group.push(g);
        slot.push(groups[g].len());
        groups[g].push(k);
    }
    let mut between = vec![BTreeMap::new(); groups.len()];
    let mut inside = vec![Vec::new(); n];
    let mut external = vec![0_f32; n];
    for (k, &i) in ids.iter().enumerate() {
        for &(j, w, e) in &adj[i] {
            let t = local[&j];
            if group[k] == group[t] {
                inside[k].push((slot[t], w, e));
            } else {
                *between[group[k]].entry(group[t]).or_insert(0.) += 1.;
                external[k] += 1. / adj[i].len() as f32;
            }
        }
    }
    let reduced: Vec<Links> = between
        .into_iter()
        .map(|ns| ns.into_iter().map(|(j, w)| (j, w, 0)).collect())
        .collect();
    let mut points = vec![[0., 0.]; n];
    let mut footprint = Vec::new();
    for members in &groups {
        let links: Vec<_> = members
            .iter()
            .map(|&k| std::mem::take(&mut inside[k]))
            .collect();
        let radii: Vec<_> = members.iter().map(|&k| sizes[k]).collect();
        let part = embed(&links, &radii, false, &social.overlap, spring);
        let mut center = [0., 0.];
        for p in &part {
            for a in 0..2 {
                center[a] += p[a] / part.len() as f32;
            }
        }
        let mut mean_sq = 0.;
        for (&k, p) in members.iter().zip(part) {
            points[k] = [p[0] - center[0], p[1] - center[1]];
            mean_sq += (points[k][0].powi(2) + points[k][1].powi(2)) / members.len() as f32;
        }
        footprint.push(16. + 1.25 * mean_sq.sqrt());
    }
    let regions = crate::neighborhoods::regions(&reduced);
    let layered = regions.iter().enumerate().any(|(k, &g)| g != k);
    if layered {
        for (k, &i) in ids.iter().enumerate() {
            region_ids[i] = Some(ids[groups[regions[group[k]]][0]]);
        }
    }
    let centers = geography(&reduced, &footprint, &regions, aspect);
    // Rotate each neighborhood toward the actual endpoints of its outward
    // ties before letting individuals move. This avoids many long crossings.
    for (g, members) in groups.iter().enumerate() {
        let mut dot = 0_f32;
        let mut cross = 0_f32;
        for &k in members {
            let [x, y] = points[k];
            for &(j, _, _) in &adj[ids[k]] {
                let other = centers[group[local[&j]]];
                let dx = other[0] - centers[g][0];
                let dy = other[1] - centers[g][1];
                dot += x * dx + y * dy;
                cross += x * dy - y * dx;
            }
        }
        let (sin, cos) = cross.atan2(dot).sin_cos();
        for &k in members {
            let [x, y] = points[k];
            points[k] = [
                centers[g][0] + cos * x - sin * y,
                centers[g][1] + sin * x + cos * y,
            ];
        }
    }
    // Budget local separation from the density of this connected
    // component. Avoid letting a large worksite inflate detached pairs.
    let density = (((n as f32).sqrt() - 9.) / 32.).clamp(0., 1.);
    let extra = 22. * density.sqrt();
    let mut springs = Vec::new();
    for (k, &i) in ids.iter().enumerate() {
        for &(j, _, e) in &adj[i] {
            let t = local[&j];
            if t <= k {
                continue;
            }
            let shared = social.overlap[e];
            let (length, gain) = if group[k] == group[t] {
                (
                    sizes[k] + sizes[t] + 52. + extra - 26. * shared,
                    spring * (0.035 + 0.06 * shared),
                )
            } else if layered && regions[group[k]] != regions[group[t]] {
                // Long inter-region ties must not drag entire neighborhoods
                // into the center as the population grows.
                (240. - 75. * shared, 0.006 + 0.012 * shared)
            } else {
                (155. - 65. * shared, 0.016 + 0.04 * shared)
            };
            springs.push((k, t, length, gain));
        }
    }
    let mut delta = vec![[0., 0.]; n];
    for tick in 0..48 {
        delta.fill([0., 0.]);
        for &(i, j, length, gain) in &springs {
            let x = points[j][0] - points[i][0];
            let y = points[j][1] - points[i][1];
            let f = gain * (1. - length / (x * x + y * y).sqrt().max(0.01));
            for (a, d) in [x, y].into_iter().enumerate() {
                delta[i][a] += f * d;
                delta[j][a] -= f * d;
            }
        }
        if tick % 2 == 0 {
            let grid = Grid::new(&points);
            for (i, &p) in points.iter().enumerate() {
                for j in grid.near(p, 1) {
                    if j >= i || group[i] == group[j] {
                        continue;
                    }
                    let gap = 104. + extra - 47. * external[i].max(external[j]);
                    let x = p[0] - points[j][0];
                    let y = p[1] - points[j][1];
                    let d2 = x * x + y * y;
                    if d2 >= gap * gap {
                        continue;
                    }
                    let f = 0.28 * (gap / d2.sqrt().max(0.01) - 1.);
                    for (a, d) in [x, y].into_iter().enumerate() {
                        delta[i][a] += f * d;
                        delta[j][a] -= f * d;
                    }
                }
            }
        }
        for (i, p) in points.iter_mut().enumerate() {
            let step = (1. - tick as f32 / 50.) / (adj[ids[i]].len() as f32).sqrt();
            for a in 0..2 {
                p[a] += delta[i][a].clamp(-14., 14.) * step;
            }
        }
        if tick % 4 == 3 {
            resolve_collisions_local(&mut points, &sizes, 19. + extra, 2);
        }
    }
    let mut leaves = Grid::new(&points);
    // Place each pendant tie in an open direction at its own hub. Include
    // previously placed leaves when choosing a gap for the next one.
    for (k, &i) in ids.iter().enumerate() {
        if adj[i].len() != 1 || n == 2 {
            continue;
        }
        let hub = local[&adj[i][0].0];
        let [x, y] = points[hub];
        let length = 40. + extra + sizes[k] + sizes[hub];
        let mut best = f32::NEG_INFINITY;
        let mut chosen = points[k];
        let nearby: Vec<_> = leaves
            .near([x, y], 2)
            .filter(|&j| j != k && j != hub)
            .collect();
        for s in 0..32 {
            let angle = s as f32 * std::f32::consts::TAU / 32.;
            let p = [x + length * angle.cos(), y + length * angle.sin()];
            let mut clearance = 80_f32;
            for &j in &nearby {
                clearance =
                    clearance.min((p[0] - points[j][0]).hypot(p[1] - points[j][1]) - sizes[j]);
            }
            let score = clearance - 0.14 * (p[0] - points[k][0]).hypot(p[1] - points[k][1]);
            if score > best {
                best = score;
                chosen = p;
            }
        }
        let old = Grid::cell(points[k]);
        let new = Grid::cell(chosen);
        if new != old {
            leaves.0.get_mut(&old).unwrap().retain(|&j| j != k);
            leaves.0.entry(new).or_default().push(k);
        }
        points[k] = chosen;
    }
    resolve_collisions_local(&mut points, &sizes, 16. + extra, 60);
    // Guarantee separation even in a very dense hub neighborhood.
    let mut scale = 1_f32;
    let grid = Grid::new(&points);
    for i in 0..n {
        for j in grid.near(points[i], 1).filter(|&j| j < i) {
            let dx = points[i][0] - points[j][0];
            let dy = points[i][1] - points[j][1];
            let gap = sizes[i] + sizes[j] + 6.;
            if dx * dx + dy * dy < gap * gap {
                scale = scale.max(gap / (dx * dx + dy * dy).sqrt().max(0.01));
            }
        }
    }
    for p in &mut points {
        p[0] *= scale;
        p[1] *= scale;
    }
    points
}

pub(crate) fn place(
    adj: &[Links],
    radii: &[f32],
    components: &[usize],
    social: &Structure,
    variant: u8,
    aspect: f32,
) -> (Vec<Point>, Vec<Option<usize>>) {
    let mut region_ids = vec![None; adj.len()];
    let mut pieces = BTreeMap::<usize, Vec<usize>>::new();
    let mut singles = Vec::new();
    for (i, &id) in components.iter().enumerate() {
        if adj[i].is_empty() {
            singles.push(i);
        } else {
            pieces.entry(id).or_default().push(i);
        }
    }
    let mut pieces: Vec<_> = pieces.into_values().collect();
    pieces.sort_by_key(|v| std::cmp::Reverse(v.len()));
    let mut pos = vec![[0., 0.]; adj.len()];
    let aspect = aspect.clamp(0.5, 3.0);
    // Give isolates enough pitch to read as individuals and wrap long
    // rows before they span the whole map.
    let pitch = (31. + 0.48 * (adj.len() as f32).sqrt()).min(56.);
    let network_aspect = if singles.is_empty() {
        aspect
    } else {
        aspect
            * (1.
                + (96. + pitch * singles.len() as f32 / (adj.len() as f32).sqrt().max(1.))
                    / (66. * (adj.len() as f32).sqrt().max(1.)))
            .min(1.35)
    };
    // Allocate the space beside a dominant network to independent pairs
    // and small components. Preserve each component as a rigid unit.
    let mut width = 0_f32;
    let mut height = 0_f32;
    let mut detached = Vec::new();
    let mut small = Vec::new();
    for (index, ids) in pieces.iter().enumerate() {
        let mut points = if ids.len() == 2 {
            vec![[0., 0.], [72., 0.]]
        } else {
            settle(
                ids,
                adj,
                radii,
                social,
                variant,
                network_aspect,
                &mut region_ids,
            )
        };
        let satellite = ids.len() == 2 || (index > 0 && ids.len() <= 8);
        // Orient the network before attaching the side grid. Rotating the
        // combined cloud would skew every row, including isolated pairs.
        if ids.len() > 2 && (satellite || (index == 0 && pieces.len() > 1)) {
            let sizes: Vec<_> = ids.iter().map(|&i| radii[i]).collect();
            orient(
                &mut points,
                &sizes,
                if satellite { 3. } else { network_aspect },
                [0., 0.],
            );
        }
        let scale = if satellite {
            (width / 6100.).max(height / 3400.).clamp(1., 3.)
        } else {
            1.
        };
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for (p, &i) in points.iter().zip(ids) {
            for axis in 0..2 {
                lo[axis] = lo[axis].min(p[axis] * scale - radii[i]);
                hi[axis] = hi[axis].max(p[axis] * scale + radii[i]);
            }
        }
        for (p, &i) in points.iter().zip(ids) {
            pos[i] = [p[0] * scale - lo[0], p[1] * scale - lo[1]];
        }
        let w = hi[0] - lo[0];
        let h = hi[1] - lo[1];
        if satellite {
            small.push((ids, w, h));
        } else if index == 0 {
            width = w;
            height = h;
        } else {
            detached.push((ids, w, h));
        }
    }
    if !detached.is_empty() {
        // Approximate screen-space gaps once, before placement. A stack
        // spanning the full map height can look like one continuous chain.
        let unit = (width / 1120.).max(height / 600.);
        let gap = (14. * unit).max(60.);
        let area: f32 = detached.iter().map(|(_, w, h)| (w + gap) * (h + gap)).sum();
        let column_height = (area / aspect).sqrt().max(height * 0.52);
        let mut x = width + gap * 1.65;
        let mut start = 0;
        while start < detached.len() {
            let mut end = start;
            let (mut w, mut h) = (0_f32, 0_f32);
            while end < detached.len() {
                let (_, cw, ch) = detached[end];
                if end > start && h + ch > column_height {
                    break;
                }
                h += ch + gap;
                w = w.max(cw);
                end += 1;
            }
            h -= gap;
            let mut y = (height - h).max(0.) * 0.5;
            for &(ids, cw, ch) in &detached[start..end] {
                for &i in ids {
                    pos[i][0] += x + (w - cw) * 0.5;
                    pos[i][1] += y;
                }
                y += ch + gap;
            }
            width = x + w;
            height = height.max(h);
            x = width + gap * 1.3;
            start = end;
        }
    }
    if !small.is_empty() {
        // Pack larger fragments first, then pairs on common baselines.
        // Shared column centers and a centered last row keep the block
        // balanced even when its population is not a multiple of its width.
        let gap = (15. * (width / 1120.).max(height / 600.)).max(60.);
        let cell = small.iter().map(|&(_, w, _)| w).fold(0_f32, f32::max) + gap;
        let target = if width > 0. { 0.48 } else { aspect };
        let mut best = f32::INFINITY;
        let mut cols = 1;
        let mut block_height = 0.;
        for count in 1..=small.len() {
            let w = count as f32 * cell - gap;
            if w / target >= best {
                break;
            }
            let h = small
                .chunks(count)
                .map(|row| row.iter().map(|&(_, _, h)| h).fold(0_f32, f32::max) + gap)
                .sum::<f32>()
                - gap;
            let score = (w / target).max(h);
            if score < best {
                best = score;
                cols = count;
                block_height = h;
            }
        }
        let x = if width > 0. { width + 2. * gap } else { 0. };
        let block_width = cols as f32 * cell - gap;
        let mut y = (height - block_height).max(0.) * 0.5;
        for row in small.chunks(cols) {
            let row_height = row.iter().map(|&(_, _, h)| h).fold(0_f32, f32::max);
            let center = x + block_width * 0.5;
            for (col, &(ids, w, h)) in row.iter().enumerate() {
                let cx = center + (col as f32 - (row.len() - 1) as f32 * 0.5) * cell;
                for &i in ids {
                    pos[i][0] += cx - w * 0.5;
                    pos[i][1] += y + (row_height - h) * 0.5;
                }
            }
            y += row_height + gap;
        }
        width = x + block_width;
        height = height.max(block_height);
    }
    // Estimate the size of a CSS pixel at overview. Balance shelf rows
    // so the last worker never ends up alone on an otherwise empty row.
    let unit = (width / 1120.).max(height / 600.);
    let pitch = pitch.max(9. * unit);
    let shelf_gap = (40. * unit).max(106.);
    let columns = |w: f32| {
        let limit = ((w * 0.68 / pitch) as usize)
            .max((singles.len() as f32 * aspect).sqrt().ceil() as usize)
            .max(1);
        singles
            .len()
            .div_ceil(singles.len().div_ceil(limit).max(1))
            .max(1)
    };
    // Include disconnected networks and reserve room for the singleton shelf.
    // Rigid rotation preserves clearance. Only expand the short dimension,
    // and limit that residual correction for unusually long chains.
    let active: Vec<_> = pieces.iter().flatten().copied().collect();
    if !active.is_empty() {
        let mut cloud: Vec<_> = active.iter().map(|&i| pos[i]).collect();
        let sizes: Vec<_> = active.iter().map(|&i| radii[i]).collect();
        let rows = singles.len().div_ceil(columns(width)) as f32;
        let shelf = if rows > 0. {
            shelf_gap + pitch * (rows - 1.)
        } else {
            0.
        };
        let [w, h] = if small.is_empty() {
            orient(&mut cloud, &sizes, aspect, [56., 56. + shelf])
        } else {
            [width + 56., height + 56. + shelf]
        };
        let ratio = (aspect * h / w).clamp(0.74, 1.35);
        let mut left = f32::INFINITY;
        let mut top = f32::INFINITY;
        let mut right = f32::NEG_INFINITY;
        let mut bottom = f32::NEG_INFINITY;
        for (&i, [x, y]) in active.iter().zip(cloud) {
            pos[i] = [x * ratio.max(1.), y / ratio.min(1.)];
            left = left.min(pos[i][0] - radii[i]);
            right = right.max(pos[i][0] + radii[i]);
            top = top.min(pos[i][1] - radii[i]);
            bottom = bottom.max(pos[i][1] + radii[i]);
        }
        for i in active {
            pos[i][0] -= left;
            pos[i][1] -= top;
        }
        width = right - left;
        height = bottom - top;
    }
    let cols = columns(width);
    for (k, &i) in singles.iter().enumerate() {
        let row = cols.min(singles.len() - k / cols * cols);
        pos[i] = [
            width * 0.5 + (k % cols) as f32 * pitch - (row - 1) as f32 * pitch * 0.5,
            height + shelf_gap + (k / cols) as f32 * pitch,
        ];
    }
    (pos, region_ids)
}
