use crate::layout::{FloorplanMeta, PlateRect};
use crate::model::{HullContour, LabelAlign, LayoutConfig, PositionedNode};
use std::collections::BTreeMap;

pub struct HullBuildOutput {
    pub hulls: Vec<HullContour>,
}

/// Builds crisp, precision-rounded Architectural Harbor Plates (`depth = 0`) and
/// tiled non-overlapping Sub-Room Trays (`depth = 1`) from exact `FloorplanMeta`,
/// or a clean ruled `UNCONNECTED` tray for workers without a recorded tie in Free mode.
pub fn build_hulls(
    nodes: &[PositionedNode],
    config: &LayoutConfig,
    floorplan: Option<&FloorplanMeta>,
) -> HullBuildOutput {
    if nodes.is_empty() {
        return HullBuildOutput { hulls: Vec::new() };
    }

    let Some(fp) = floorplan else {
        return HullBuildOutput {
            hulls: build_free_isolate_shelf(nodes),
        };
    };

    let mut hulls: Vec<HullContour> = Vec::new();
    let has_subgroups = config.grouping_keys.len() >= 2;

    let mut l0_members: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut l1_members: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (u, node) in nodes.iter().enumerate() {
        if let Some(hid) = &node.hull_id {
            l0_members.entry(hid.clone()).or_default().push(u);
        }
        if has_subgroups {
            if let Some(sid) = &node.sub_hull_id {
                l1_members.entry(sid.clone()).or_default().push(u);
            }
        }
    }

    // 1. Top-level Architectural Plates (generously rounded squircle trays, scaled cleanly for massive campuses)
    let is_massive = nodes.len() > 550;
    let l0_radius = if is_massive { 22.0f32 } else { 26.0f32 };
    let l1_radius = if is_massive { 11.0f32 } else { 16.0f32 };
    for (hid, rect) in &fp.l0_rects {
        let members = l0_members.get(hid).map(Vec::as_slice).unwrap_or(&[]);
        let val = hid.strip_prefix("L0:").unwrap_or(hid).to_owned();
        let poly = rounded_rect_polygon(rect.x0, rect.y0, rect.x1, rect.y1, l0_radius);
        let (centroid, area) = polygon_centroid_and_area(&poly);
        let assessment_counts = count_assessments(nodes, members);

        // Place top-level heading cleanly on the OUTER campus rim (never inside an active Canal!):
        // If North side is clear -> above northern rim (`y0 - offset`);
        // else if South side is clear -> below southern rim (`y1 + offset`);
        // else (middle row of a 3-row atlas) -> clean top-left inset badge!
        let sides = fp.l0_canal_sides.get(hid).copied().unwrap_or([false; 4]);
        let rim_off = if is_massive { 22.0f32 } else { 16.0f32 };
        let label_anchor = if !sides[0] {
            [rect.x0 + 16.0, rect.y0 - rim_off]
        } else if !sides[1] {
            [rect.x0 + 16.0, rect.y1 + rim_off]
        } else {
            [rect.x0 + 16.0, rect.y0 - 12.0]
        };

        hulls.push(HullContour {
            id: hid.clone(),
            label: val.clone(),
            depth: 0,
            parent_id: None,
            attribute_key: config.grouping_keys[0].clone(),
            attribute_value: val,
            is_community: false,
            is_isolate_shelf: false,
            member_count: members.len(),
            member_ids: members.iter().map(|&u| nodes[u].id.clone()).collect(),
            assessment_counts,
            polygon: poly,
            centroid,
            label_anchor,
            label_align: LabelAlign::Left,
            area,
        });
    }

    // 2. Nested Non-Overlapping Sub-Room Trays (`depth = 1`, zero outline)
    if has_subgroups {
        for (sid, rect) in &fp.l1_rects {
            let members = l1_members.get(sid).map(Vec::as_slice).unwrap_or(&[]);
            let rest = sid.strip_prefix("L1:").unwrap_or(sid);
            let (parent_val, sub_val) = rest.split_once('/').unwrap_or(("", rest));
            let parent_id = format!("L0:{parent_val}");
            let poly = rounded_rect_polygon(rect.x0, rect.y0, rect.x1, rect.y1, l1_radius);
            let (centroid, area) = polygon_centroid_and_area(&poly);
            let assessment_counts = count_assessments(nodes, members);

            // Score all 4 interior corners of the sub-room and pick the corner furthest from any member dot!
            let corners: [([f32; 2], LabelAlign); 4] = [
                ([rect.x0 + 11.0, rect.y0 + 12.0], LabelAlign::Left),
                ([rect.x1 - 11.0, rect.y0 + 12.0], LabelAlign::Right),
                ([rect.x0 + 11.0, rect.y1 - 11.0], LabelAlign::Left),
                ([rect.x1 - 11.0, rect.y1 - 11.0], LabelAlign::Right),
            ];
            let mut best_anchor = corners[0].0;
            let mut best_align = corners[0].1;
            let mut best_clear = -1.0f32;
            for (c_pt, c_align) in corners {
                // Sample 3 points along the label's horizontal footprint
                let dir_x = if c_align == LabelAlign::Left {
                    1.0
                } else {
                    -1.0
                };
                let mut min_d = f32::INFINITY;
                for step in [0.0f32, 30.0, 60.0] {
                    let sx = c_pt[0] + dir_x * step;
                    let sy = c_pt[1];
                    for &u in members {
                        let d = (sx - nodes[u].x).hypot(sy - nodes[u].y) - nodes[u].radius;
                        if d < min_d {
                            min_d = d;
                        }
                    }
                }
                // Slight tie-break preference for top-left architectural stamp
                let score = min_d
                    + if c_align == LabelAlign::Left && c_pt[1] < rect.cy() {
                        2.5
                    } else {
                        0.0
                    };
                if score > best_clear {
                    best_clear = score;
                    best_anchor = c_pt;
                    best_align = c_align;
                }
            }

            hulls.push(HullContour {
                id: sid.clone(),
                label: sub_val.to_owned(),
                depth: 1,
                parent_id: Some(parent_id),
                attribute_key: config.grouping_keys[1].clone(),
                attribute_value: sub_val.to_owned(),
                is_community: false,
                is_isolate_shelf: false,
                member_count: members.len(),
                member_ids: members.iter().map(|&u| nodes[u].id.clone()).collect(),
                assessment_counts,
                polygon: poly,
                centroid,
                label_anchor: best_anchor,
                label_align: best_align,
                area,
            });
        }
    }

    HullBuildOutput { hulls }
}

fn build_free_isolate_shelf(nodes: &[PositionedNode]) -> Vec<HullContour> {
    let isolates: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter_map(|(u, n)| n.is_isolated_component.then_some(u))
        .collect();
    if isolates.is_empty() {
        return Vec::new();
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &u in &isolates {
        let r = nodes[u].radius;
        min_x = min_x.min(nodes[u].x - r);
        min_y = min_y.min(nodes[u].y - r);
        max_x = max_x.max(nodes[u].x + r);
        max_y = max_y.max(nodes[u].y + r);
    }
    let pad_x = 32.0;
    let pad_y = 20.0;
    let poly = rounded_rect_polygon(
        min_x - pad_x,
        min_y - pad_y,
        max_x + pad_x,
        max_y + pad_y,
        18.0,
    );
    let (centroid, area) = polygon_centroid_and_area(&poly);
    let assessment_counts = count_assessments(nodes, &isolates);
    vec![HullContour {
        id: "shelf:unconnected".to_owned(),
        label: "Unconnected".to_owned(),
        depth: 0,
        parent_id: None,
        attribute_key: "status".to_owned(),
        attribute_value: "Unconnected".to_owned(),
        is_community: false,
        is_isolate_shelf: true,
        member_count: isolates.len(),
        member_ids: isolates.iter().map(|&u| nodes[u].id.clone()).collect(),
        assessment_counts,
        polygon: poly,
        centroid,
        label_anchor: [min_x - pad_x + 12.0, min_y - pad_y - 12.0],
        label_align: LabelAlign::Left,
        area,
    }]
}

pub fn rounded_rect_polygon(x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> Vec<[f32; 2]> {
    let rr = r.min((x1 - x0) * 0.42).min((y1 - y0) * 0.42).max(2.0);
    let corners = [
        ([x1 - rr, y0 + rr], -std::f32::consts::FRAC_PI_2, 0.0),
        ([x1 - rr, y1 - rr], 0.0, std::f32::consts::FRAC_PI_2),
        (
            [x0 + rr, y1 - rr],
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        (
            [x0 + rr, y0 + rr],
            std::f32::consts::PI,
            1.5 * std::f32::consts::PI,
        ),
    ];
    let mut pts = Vec::with_capacity(36);
    for (c, a0, a1) in corners {
        for s in 0..=7 {
            let a = a0 + (a1 - a0) * (s as f32 / 7.0);
            pts.push([c[0] + a.cos() * rr, c[1] + a.sin() * rr]);
        }
    }
    pts
}

fn count_assessments(nodes: &[PositionedNode], members: &[usize]) -> [usize; 6] {
    let mut counts = [0usize; 6];
    for &u in members {
        counts[nodes[u].assessment.index()] += 1;
    }
    counts
}

pub fn polygon_centroid_and_area(poly: &[[f32; 2]]) -> ([f32; 2], f32) {
    let n = poly.len();
    if n == 0 {
        return ([0.0, 0.0], 0.0);
    }
    if n < 3 {
        let mut sx = 0.0;
        let mut sy = 0.0;
        for p in poly {
            sx += p[0];
            sy += p[1];
        }
        return ([sx / n as f32, sy / n as f32], 0.0);
    }
    let mut a2 = 0.0f32;
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    for i in 0..n {
        let p0 = poly[i];
        let p1 = poly[(i + 1) % n];
        let cr = p0[0] * p1[1] - p1[0] * p0[1];
        a2 += cr;
        cx += (p0[0] + p1[0]) * cr;
        cy += (p0[1] + p1[1]) * cr;
    }
    if a2.abs() < 1e-4 {
        let mut sx = 0.0;
        let mut sy = 0.0;
        for p in poly {
            sx += p[0];
            sy += p[1];
        }
        return ([sx / n as f32, sy / n as f32], 0.0);
    }
    ([cx / (3.0 * a2), cy / (3.0 * a2)], (a2 * 0.5).abs())
}

pub fn point_in_polygon(pt: [f32; 2], poly: &[[f32; 2]]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let pi = poly[i];
        let pj = poly[j];
        let intersect = ((pi[1] > pt[1]) != (pj[1] > pt[1]))
            && (pt[0] < (pj[0] - pi[0]) * (pt[1] - pi[1]) / ((pj[1] - pi[1]) + 1e-9) + pi[0]);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub fn closest_point_on_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let ab2 = abx * abx + aby * aby;
    if ab2 < 1e-6 {
        return a;
    }
    let t = (((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / ab2).clamp(0.0, 1.0);
    [a[0] + abx * t, a[1] + aby * t]
}

pub fn dist_point_to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let c = closest_point_on_segment(p, a, b);
    (p[0] - c[0]).hypot(p[1] - c[1])
}

#[allow(dead_code)]
pub fn rect_contains_point(r: &PlateRect, pt: [f32; 2]) -> bool {
    pt[0] >= r.x0 && pt[0] <= r.x1 && pt[1] >= r.y0 && pt[1] <= r.y1
}
