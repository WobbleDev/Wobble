//! The last resort for a crowded room. Spreading neighbors apart cannot always clear a long row
//! of dots pinned to one wall, so each dot that still covers another moves to the nearest free
//! place. A dot that covers nothing stays where it is.

use crate::layout::PlateRect;
use std::collections::HashMap;

type Point = [f32; 2];

struct Taken {
    cell: f32,
    dots: HashMap<(i32, i32), Vec<(Point, f32)>>,
}

impl Taken {
    fn key(&self, p: Point) -> (i32, i32) {
        (
            (p[0] / self.cell).floor() as i32,
            (p[1] / self.cell).floor() as i32,
        )
    }

    fn clear(&self, p: Point, radius: f32, gap: f32) -> bool {
        let (x, y) = self.key(p);
        (x - 1..=x + 1).all(|x| {
            (y - 1..=y + 1).all(|y| {
                self.dots.get(&(x, y)).is_none_or(|near| {
                    near.iter().all(|&(q, r)| {
                        let min = radius + r + gap;
                        (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) >= min * min
                    })
                })
            })
        })
    }

    fn add(&mut self, p: Point, radius: f32) {
        self.dots.entry(self.key(p)).or_default().push((p, radius));
    }
}

/// The closest clear point on a lattice around `from`, searching outwards one square ring at a time.
fn nearest(taken: &Taken, room: &PlateRect, from: Point, radius: f32, gap: f32) -> Option<Point> {
    let step = radius.max(1.0);
    let pad = radius + 5.0;
    let (x0, x1) = (room.x0 + pad, room.x1 - pad);
    let (y0, y1) = (room.y0 + pad, room.y1 - pad);
    let rings = (room.width().max(room.height()) / step).ceil() as i32;
    let mut best: Option<(f32, Point)> = None;
    for ring in 1..=rings {
        // Every point of a later ring is at least this far away.
        if best.is_some_and(|(d, _)| d <= (ring as f32 * step).powi(2)) {
            break;
        }
        for i in -ring..=ring {
            for [dx, dy] in [[i, -ring], [i, ring], [-ring, i], [ring, i]] {
                let q = [from[0] + dx as f32 * step, from[1] + dy as f32 * step];
                let d = (q[0] - from[0]).powi(2) + (q[1] - from[1]).powi(2);
                if q[0] >= x0
                    && q[0] <= x1
                    && q[1] >= y0
                    && q[1] <= y1
                    && best.is_none_or(|(b, _)| d < b)
                    && taken.clear(q, radius, gap)
                {
                    best = Some((d, q));
                }
            }
        }
    }
    best.map(|(_, q)| q)
}

/// Uncovers the dots of one room. `gap` is the space a moved dot keeps, where the room has it.
pub(crate) fn separate(pos: &mut [Point], radii: &[f32], room: &PlateRect, gap: f32) {
    let widest = radii.iter().copied().fold(1.0, f32::max);
    let mut taken = Taken {
        cell: 2.0 * widest + gap,
        dots: HashMap::new(),
    };
    let mut covered = Vec::new();
    for (i, (&p, &r)) in pos.iter().zip(radii).enumerate() {
        if taken.clear(p, r, 0.0) {
            taken.add(p, r);
        } else {
            covered.push(i);
        }
    }
    for i in covered {
        let r = radii[i];
        if let Some(q) =
            nearest(&taken, room, pos[i], r, gap).or_else(|| nearest(&taken, room, pos[i], r, 0.0))
        {
            pos[i] = q;
        }
        taken.add(pos[i], r);
    }
}
