use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Assessment {
    Leader,
    Activist,
    Supporter,
    Disengaged,
    Hostile,
    Unassessed,
}

impl Assessment {
    pub const ALL: [Assessment; 6] = [
        Assessment::Unassessed,
        Assessment::Leader,
        Assessment::Activist,
        Assessment::Supporter,
        Assessment::Disengaged,
        Assessment::Hostile,
    ];

    pub fn index(self) -> usize {
        match self {
            Assessment::Leader => 0,
            Assessment::Activist => 1,
            Assessment::Supporter => 2,
            Assessment::Disengaged => 3,
            Assessment::Hostile => 4,
            Assessment::Unassessed => 5,
        }
    }

    pub fn is_organizer(self) -> bool {
        matches!(self, Assessment::Leader | Assessment::Activist)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttributeDef {
    pub key: String,
    pub label: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatasetSummary {
    pub id: String,
    pub label: String,
    pub description: String,
    pub node_count: usize,
    pub edge_count: usize,
    pub attribute_defs: Vec<AttributeDef>,
    pub default_grouping: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonNode {
    pub id: String,
    pub name: String,
    pub assessment: Assessment,
    #[serde(default)]
    pub languages: Vec<String>,
    pub attributes: BTreeMap<String, Option<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TieEdge {
    pub source: String,
    pub target: String,
    pub weight: f32,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkGraph {
    pub id: String,
    pub label: String,
    pub description: String,
    pub attribute_defs: Vec<AttributeDef>,
    pub default_grouping: Vec<String>,
    pub nodes: Vec<PersonNode>,
    pub edges: Vec<TieEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutConfig {
    pub composition: u8,
    pub grouping_keys: Vec<String>,
    pub free_aspect: f32,
    pub bridge_gravity: f32,
    pub lane_spacing: f32,
    pub seed: u64,
    /// Move dots that still cover each other to free places. The app asks for this only when
    /// every plan failed, so that a map which already works keeps its shape.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub separate_dots: bool,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            composition: 0,
            grouping_keys: Vec::new(),
            free_aspect: 1.75,
            bridge_gravity: 0.9,
            lane_spacing: 7.2,
            seed: 42,
            separate_dots: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelAlign {
    Left,
    Center,
    Right,
}

/// Screen dimensions in CSS pixels, with local clearance in layout units.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct WorkerMark {
    pub base: f32,
    pub minimum: f32,
    pub space: f32,
    pub tie: f32,
}

impl WorkerMark {
    pub fn new(degree: usize) -> Self {
        let minimum = [2.25, 2.75, 3.25, 3.75, 4.25, 5.][degree.min(5)];
        Self {
            base: degree_radius(degree),
            minimum,
            space: 80.,
            tie: 80.,
        }
    }

    pub fn target(self, z: f32) -> f32 {
        let factor = if z <= 1. {
            z
        } else {
            (1. + (z - 1.) * 0.22).min(1.25)
        };
        (self.base * factor).max(self.minimum)
    }

    pub fn radius(self, z: f32) -> f32 {
        let available = self.space * z;
        let room = (available - 0.6)
            .max(available * 0.72)
            .max((available * 0.92).min(1.6));
        let line = (self.tie * z - 0.6).max(self.minimum * 0.82);
        self.target(z).min(room).min(line)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PositionedNode {
    pub id: String,
    pub name: String,
    pub assessment: Assessment,
    pub languages: Vec<String>,
    pub attributes: BTreeMap<String, Option<String>>,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub mark: WorkerMark,
    pub degree: usize,
    pub capped_degree: u8,
    pub weighted_degree: f32,
    pub betweenness: f32,
    pub pull_score: f32,
    pub cross_group_degree: usize,
    pub cross_hull_ratio: f32,
    pub is_bridge: bool,
    pub is_pier_docked: bool,
    pub community_id: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_id: Option<usize>,
    pub is_isolated_component: bool,
    pub organizer_hops: Option<u8>,
    pub group_path: Vec<Option<String>>,
    pub hull_id: Option<String>,
    pub sub_hull_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HullContour {
    pub id: String,
    pub label: String,
    pub depth: usize,
    pub parent_id: Option<String>,
    pub attribute_key: String,
    pub attribute_value: String,
    pub is_community: bool,
    pub is_isolate_shelf: bool,
    pub member_count: usize,
    pub member_ids: Vec<String>,
    /// Counts in order: [Leader, Activist, Supporter, Disengaged, Hostile, Unassessed]
    pub assessment_counts: [usize; 6],
    pub polygon: Vec<[f32; 2]>,
    pub centroid: [f32; 2],
    pub label_anchor: [f32; 2],
    pub label_align: LabelAlign,
    pub area: f32,
}

/// Retained for compatibility with previously saved orbital scenes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuideRing {
    pub radius: f32,
    pub label: String,
    pub is_dashed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutedEdge {
    pub index: usize,
    pub source: String,
    pub target: String,
    pub weight: f32,
    pub kind: String,
    pub is_cross_group: bool,
    pub is_cross_subgroup: bool,
    pub is_spine: bool,
    pub overview_alpha: f32,
    pub channel_id: Option<String>,
    pub lane_index: i32,
    pub lane_count: usize,
    pub is_spline: bool,
    /// Original quadratic control point for a parallel Free route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_control: Option<[f32; 2]>,
    pub points: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlacedLabel {
    pub node_id: String,
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub align: LabelAlign,
    pub priority: f32,
    pub z_appear: f32,
    pub is_hub: bool,
    pub is_bridge: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leader_to: Option<[f32; 2]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Telemetry {
    pub dataset: String,
    pub solve_ms: f64,
    pub node_count: usize,
    pub edge_count: usize,
    pub cross_group_edges: usize,
    pub hull_count: usize,
    pub node_overlaps: usize,
    pub label_overlaps: usize,
    pub edge_crossings: usize,
    pub intra_crossings: usize,
    pub inter_crossings: usize,
    pub min_crossing_angle_deg: f32,
    pub fit_zoom: f32,
    pub members_outside_hull: usize,
    pub foreign_in_hull: usize,
    pub l2_sibling_overlap: f32,
    pub p50_spacing_ratio: f32,
    pub label_ov_fit: usize,
    pub top_hubs_labeled: usize,
    pub top_hubs_total: usize,
    pub reached_count: usize,
    pub stage_ms: [f64; 4],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorksiteProfile {
    /// "micro" (<=45) | "atelier" (46..160) | "campus" (161..550) | "metropolis" (551+)
    pub scale_regime: String,
    /// Largest-to-smallest top-level group size ratio
    pub skew_ratio: f32,
    /// Fraction of all ties crossing between top-level groups
    pub bridge_ratio: f32,
    /// Fraction of workers with 0 recorded relationships
    pub isolate_ratio: f32,
    /// Fraction of workers currently Unassessed
    pub unassessed_ratio: f32,
    /// Average recorded relationships per worker
    pub avg_degree: f32,
    /// Concise list of layout & routing adaptations automatically activated
    pub adaptations: Vec<String>,
}

/// Engraved inter-departmental bridge concourse synthesized for large-scale worksites (`n > 150`).
/// Replaces dozens of colliding individual stems with one width-proportional architectural ribbon
/// between clean perimeter portals while individual `RoutedEdge` ties still unfold on hover/select/zoom.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConcourseBridge {
    pub id: String,
    pub hull_a: String,
    pub hull_b: String,
    pub bridge_count: usize,
    pub edge_indices: Vec<usize>,
    pub portal_a: [f32; 2],
    pub portal_b: [f32; 2],
    /// Smoothly filleted canal spine from `portal_a` to `portal_b`
    pub spine: Vec<[f32; 2]>,
    /// Optimal midpoint along the straight canal trunk for a tiny tabular count medallion
    pub badge_pos: [f32; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutScene {
    pub dataset: String,
    pub config: LayoutConfig,
    pub bounds: [f32; 4],
    pub nodes: Vec<PositionedNode>,
    pub hulls: Vec<HullContour>,
    pub guide_rings: Vec<GuideRing>,
    pub edges: Vec<RoutedEdge>,
    pub concourses: Vec<ConcourseBridge>,
    pub labels: Vec<PlacedLabel>,
    pub profile: WorksiteProfile,
    pub telemetry: Telemetry,
}

fn degree_radius(degree: usize) -> f32 {
    [3.5, 4.9, 6.5, 8.3, 10.3, 12.4][degree.min(5)]
}

/// Physical packing only. Display size is independent of the worker count.
pub fn dot_radius_for_degree(degree: usize, node_count: usize) -> f32 {
    let base = degree_radius(degree);
    let scale = if node_count > 1100 {
        0.58
    } else if node_count > 500 {
        0.65
    } else if node_count > 300 {
        0.72
    } else if node_count > 160 {
        0.82
    } else if node_count > 90 {
        0.92
    } else {
        1.0
    };
    base * scale
}
