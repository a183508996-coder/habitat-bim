use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub type P = [f64; 2];
pub type V = [f64; 3];

pub fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}
pub fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
pub fn mul(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}
pub fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
pub fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
pub fn length(p: P) -> f64 {
    p[0].hypot(p[1])
}
pub fn perp(p: P) -> P {
    [-p[1], p[0]]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub name: String,
    #[serde(default = "default_height")]
    pub default_storey_height: f64,
    #[serde(default)]
    pub family_library: Option<String>,
    #[serde(default = "default_grid_tolerance")]
    pub grid_tolerance: f64,
    pub levels: Vec<Level>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workbench: Option<Workbench>,
    #[serde(default, skip_serializing_if = "crate::mep::Layout::is_empty")]
    pub layout: crate::mep::Layout,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workbench {
    pub floor: String,
    pub mode: ViewMode,
    pub center: V,
    pub theta: f64,
    pub pitch: f64,
    pub range: f64,
    pub clipping: Option<[f64; 2]>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    Orbit,
    Plan,
    Envelope,
}

impl Workbench {
    pub fn validate(&self, plan: &Plan) -> Result<()> {
        ensure!(
            self.floor.is_empty() || plan.levels.iter().any(|l| l.id == self.floor),
            "视图指定了不存在的楼层"
        );
        ensure!(
            self.center.iter().all(|v| v.is_finite())
                && self.theta.is_finite()
                && (0.0..=1.56).contains(&self.pitch)
                && (0.2..=20000.0).contains(&self.range),
            "摄像机参数无效"
        );
        ensure!(
            self.clipping.is_none_or(|[near, far]| near.is_finite()
                && far.is_finite()
                && near >= -100000.0
                && far <= 100000.0
                && far - near >= 0.01 - 1e-9),
            "剪切深度无效"
        );
        Ok(())
    }
}
fn default_height() -> f64 {
    3.3
}
fn default_grid_tolerance() -> f64 {
    0.035
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Level {
    pub id: String,
    #[serde(default)]
    pub label: String,
    pub elevation: Option<f64>,
    pub height: Option<f64>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub alignment: Option<Alignment>,
    #[serde(default)]
    pub anchors: BTreeMap<String, P>,
    #[serde(default)]
    pub grids: Vec<Axis>,
    #[serde(default)]
    pub walls: Vec<Wall>,
    #[serde(default)]
    pub openings: Vec<Opening>,
    #[serde(default)]
    pub stairs: Vec<Stair>,
    #[serde(default)]
    pub slabs: Vec<Slab>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curtain_walls: Vec<CurtainWall>,
    #[serde(default)]
    pub columns: Vec<Column>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reference: Vec<ReferenceLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferenceLine {
    pub a: P,
    pub b: P,
    pub layer: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Alignment {
    Shared,
    Grid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Axis {
    pub name: String,
    pub a: P,
    pub b: P,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Wall {
    pub id: String,
    pub a: P,
    pub b: P,
    pub thickness: f64,
    pub height: Option<f64>,
    #[serde(default)]
    pub offset: f64,
    #[serde(default)]
    pub base: f64,
    #[serde(default)]
    pub exterior: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Door,
    Window,
    Void,
}
impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Door => "door",
            Self::Window => "window",
            Self::Void => "opening",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Opening {
    pub id: String,
    pub kind: Kind,
    pub at: P,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub sill: f64,
    pub wall: Option<String>,
    pub leaves: Option<u8>,
    pub tag: Option<String>,
    pub family: Option<String>,
    pub direction: Option<P>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stair {
    pub id: String,
    pub to: Option<String>,
    pub rise: Option<f64>,
    pub runs: Vec<Run>,
    #[serde(default)]
    pub landings: Vec<Landing>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    pub a: P,
    pub b: P,
    pub width: f64,
    pub risers: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Landing {
    pub after_run: usize,
    pub outline: Vec<P>,
    pub thickness: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Slab {
    pub id: String,
    pub outline: Vec<P>,
    #[serde(default)]
    pub holes: Vec<Vec<P>>,
    pub thickness: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CurtainWall {
    pub id: String,
    pub a: P,
    pub b: P,
    pub source: String,
    pub height: Option<f64>,
    #[serde(default)]
    pub sill: f64,
    #[serde(default = "panel_width")]
    pub panel_width: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc: Option<CurtainArc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<CurtainFinish>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CurtainArc {
    pub center: P,
    /// Signed angle from the start point to the end point, in radians.
    pub sweep: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CurtainFinish {
    pub head_band: f64,
    /// Left (+1) or right (-1) of the curtain path, looking from a toward b.
    pub exterior_side: i8,
}

fn panel_width() -> f64 {
    1.35
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Column {
    pub id: String,
    pub outline: Vec<P>,
    pub height: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Family {
    pub id: String,
    pub kind: Kind,
    #[serde(default)]
    pub tags: Vec<String>,
    pub leaves: Option<u8>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub mesh: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Transform {
    pub cos: f64,
    pub sin: f64,
    pub translation: P,
}
impl Transform {
    pub const IDENTITY: Self = Self {
        cos: 1.0,
        sin: 0.0,
        translation: [0.0, 0.0],
    };
    pub fn rotate(self, p: P) -> P {
        [
            p[0] * self.cos - p[1] * self.sin,
            p[0] * self.sin + p[1] * self.cos,
        ]
    }
    pub fn apply(self, p: P) -> P {
        add(self.rotate(p), self.translation)
    }
}

#[derive(Debug, Serialize)]
pub struct Placement {
    pub id: String,
    pub label: String,
    pub elevation: f64,
    pub height: f64,
    pub assumed_height: bool,
    pub explicit_elevation: bool,
    pub transform: Transform,
    pub grid_error: Option<f64>,
    pub source: Option<String>,
}

pub fn placements(plan: &Plan) -> Result<Vec<Placement>> {
    ensure!(!plan.levels.is_empty(), "项目至少需要一个楼层");
    ensure!(valid_size(plan.grid_tolerance), "轴网对齐容差无效");
    let datum = anchors(&plan.levels[0])?;
    let mut next = 0.0;
    let mut used = HashSet::new();
    let mut placed = Vec::new();
    for (index, level) in plan.levels.iter().enumerate() {
        ensure!(
            !level.id.is_empty() && used.insert(&level.id),
            "楼层 ID 为空或重复：{}",
            level.id
        );
        let height = level.height.unwrap_or(plan.default_storey_height);
        let elevation = level.elevation.unwrap_or(next);
        ensure!(
            valid_size(height) && elevation.is_finite(),
            "{} 的标高或层高无效",
            level.id
        );
        ensure!(
            index == 0
                || elevation
                    > placed
                        .last()
                        .map_or(f64::NEG_INFINITY, |p: &Placement| p.elevation),
            "楼层需按标高升序输入：{}",
            level.id
        );
        let (transform, grid_error) = if index == 0 {
            (Transform::IDENTITY, None)
        } else {
            let source = anchors(level)?;
            let pairs: Vec<_> = source
                .iter()
                .filter_map(|(key, p)| datum.get(key).map(|q| (*p, *q)))
                .collect();
            ensure!(
                pairs.len() >= 2,
                "{} 找不到两个共名轴网控制点。请提供共名轴网交点或在基准层和本层填写对应的 anchors",
                level.id
            );
            let (transform, error) = fit(&pairs)?;
            ensure!(
                error <= plan.grid_tolerance,
                "{} 轴网最大残差 {:.3} m 超出 {:.3} m。请核对层图、轴号和图纸单位",
                level.id,
                error,
                plan.grid_tolerance
            );
            (transform, Some(error))
        };
        next = elevation + height;
        placed.push(Placement {
            id: level.id.clone(),
            label: if level.label.is_empty() {
                level.id.clone()
            } else {
                level.label.clone()
            },
            elevation,
            height,
            assumed_height: level.height.is_none(),
            explicit_elevation: level.elevation.is_some(),
            transform,
            grid_error,
            source: level.source.clone(),
        });
    }
    Ok(placed)
}

fn anchors(level: &Level) -> Result<BTreeMap<String, P>> {
    let mut map = BTreeMap::new();
    let mut axes: Vec<_> = level.grids.iter().filter(|a| !a.name.is_empty()).collect();
    axes.sort_by(|a, b| a.name.cmp(&b.name));
    let mut counts = BTreeMap::new();
    for axis in &axes {
        *counts.entry(axis.name.as_str()).or_insert(0) += 1;
    }
    axes.retain(|a| counts[a.name.as_str()] == 1);
    for (i, a) in axes.iter().enumerate() {
        let d = sub(a.b, a.a);
        for b in &axes[i + 1..] {
            let e = sub(b.b, b.a);
            let denominator = cross(d, e);
            if denominator.abs() > 0.1 * length(d) * length(e) && denominator.abs() > 1e-9 {
                map.insert(
                    format!("{}×{}", a.name, b.name),
                    add(a.a, mul(d, cross(sub(b.a, a.a), e) / denominator)),
                );
            }
        }
    }
    for (name, p) in &level.anchors {
        ensure!(
            p.iter().all(|x| x.is_finite()),
            "轴网控制点坐标无效：{name}"
        );
        map.insert(name.clone(), *p);
    }
    Ok(map)
}

fn fit(pairs: &[(P, P)]) -> Result<(Transform, f64)> {
    let n = pairs.len() as f64;
    let mut a = [0.0; 2];
    let mut b = [0.0; 2];
    for &(p, q) in pairs {
        a = add(a, mul(p, 1.0 / n));
        b = add(b, mul(q, 1.0 / n));
    }
    let mut ab = 0.0;
    let mut area = 0.0;
    for &(p, q) in pairs {
        ab += dot(sub(p, a), sub(q, b));
        area += cross(sub(p, a), sub(q, b));
    }
    let norm = ab.hypot(area);
    if !(norm > 1e-6 && norm.is_finite()) {
        bail!("共名轴网交点重合或无法确定旋转");
    }
    let mut transform = Transform {
        cos: ab / norm,
        sin: area / norm,
        translation: [0.0; 2],
    };
    transform.translation = sub(b, transform.rotate(a));
    let max = pairs
        .iter()
        .map(|&(p, q)| length(sub(transform.apply(p), q)))
        .fold(0.0, f64::max);
    Ok((transform, max))
}

pub fn valid_size(n: f64) -> bool {
    n.is_finite() && n > 1e-5 && n < 1e6
}

pub fn world_origin(plan: &Plan, placed: &[Placement]) -> V {
    plan.levels
        .iter()
        .zip(placed)
        .find_map(|(level, position)| {
            level.walls.first().map(|wall| {
                let [x, y] = position.transform.apply(wall.a);
                [x, y, position.elevation + wall.base]
            })
        })
        .unwrap_or([0.0; 3])
}
