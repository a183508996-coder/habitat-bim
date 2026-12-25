use crate::{
    mesh::{self, Element, Part, Scene},
    model::{Alignment, Level, Plan, V, valid_size},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Layout {
    pub base_models: Vec<BaseModel>,
    pub equipment_types: Vec<EquipmentType>,
    pub equipment: Vec<Equipment>,
    pub pipes: Vec<Pipe>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseModel {
    pub id: String,
    pub level: String,
    pub mesh: String,
    #[serde(default)]
    pub at: V,
    #[serde(default)]
    pub rotation_deg: f64,
    #[serde(default = "one")]
    pub unit_scale: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquipmentType {
    pub id: String,
    pub mesh: String,
    #[serde(default = "one")]
    pub unit_scale: f64,
    #[serde(default)]
    pub ports: BTreeMap<String, V>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Equipment {
    pub id: String,
    pub label: Option<String>,
    pub level: String,
    pub equipment_type: String,
    pub at: V,
    #[serde(default)]
    pub coordinate_space: CoordinateSpace,
    #[serde(default)]
    pub rotation_deg: f64,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoordinateSpace {
    #[default]
    Building,
    Drawing,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pipe {
    pub id: String,
    pub level: String,
    pub system: String,
    pub diameter: f64,
    pub from: Endpoint,
    pub to: Endpoint,
    #[serde(default)]
    pub via: Vec<V>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Endpoint {
    Port { equipment: String, port: String },
    Point { point: V },
}

fn one() -> f64 {
    1.0
}

impl Layout {
    pub fn is_empty(&self) -> bool {
        self.base_models.is_empty()
            && self.equipment_types.is_empty()
            && self.equipment.is_empty()
            && self.pipes.is_empty()
    }

    pub fn resolve_assets(&mut self, root: &Path) -> Result<()> {
        for file in self
            .base_models
            .iter_mut()
            .map(|x| &mut x.mesh)
            .chain(self.equipment_types.iter_mut().map(|x| &mut x.mesh))
        {
            *file = crate::absolute(root, file)?;
        }
        Ok(())
    }
}

pub fn plan_for_mesh(file: &Path, mesh: String) -> Plan {
    Plan {
        name: file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        default_storey_height: 3.3,
        grid_tolerance: 0.035,
        family_library: None,
        workbench: None,
        levels: vec![Level {
            id: "L1".into(),
            label: "建筑底模".into(),
            elevation: Some(0.0),
            height: None,
            source: Some(file.display().to_string()),
            alignment: Some(Alignment::Shared),
            anchors: BTreeMap::new(),
            grids: vec![],
            walls: vec![],
            openings: vec![],
            stairs: vec![],
            slabs: vec![],
            curtain_walls: vec![],
            columns: vec![],
            warnings: vec![],
            reference: vec![],
        }],
        layout: Layout {
            base_models: vec![BaseModel {
                id: "Base".into(),
                level: "L1".into(),
                mesh,
                at: [0.0; 3],
                rotation_deg: 0.0,
                unit_scale: 1.0,
            }],
            ..Layout::default()
        },
    }
}

pub fn append(scene: &mut Scene, layout: &Layout, root: &Path) -> Result<()> {
    let mut ids: HashSet<_> = scene
        .elements
        .iter()
        .map(|e| (e.level.clone(), e.id.clone()))
        .collect();
    let levels: HashMap<_, _> = scene
        .levels
        .iter()
        .map(|l| (l.id.as_str(), l.elevation))
        .collect();
    let mut types = HashMap::new();
    for ty in &layout.equipment_types {
        ensure!(
            !ty.id.is_empty() && types.insert(ty.id.as_str(), ty).is_none(),
            "设备类型 ID 缺失或重复：{}",
            ty.id
        );
        ensure!(
            valid_size(ty.unit_scale)
                && ty
                    .ports
                    .iter()
                    .all(|(name, p)| !name.is_empty() && finite(*p)),
            "设备类型 {} 的单位比例或接口坐标无效",
            ty.id
        );
    }
    let mut assets = HashMap::new();
    let mut ports = HashMap::new();
    let mut equipment_ids = HashSet::new();
    let mut register = |level: &str, id: &str, at: V, rotation: f64| -> Result<V> {
        ensure!(
            !id.is_empty() && ids.insert((level.to_owned(), id.to_owned())),
            "构件 ID 缺失或在楼层内重复：{id}"
        );
        ensure!(
            finite(at) && rotation.is_finite(),
            "{} 的坐标或旋转角无效",
            id
        );
        let elevation = levels
            .get(level)
            .with_context(|| format!("{id} 的楼层 {level} 不存在"))?;
        Ok([at[0], at[1], at[2] + elevation])
    };
    for b in &layout.base_models {
        ensure!(valid_size(b.unit_scale), "{} 的单位比例无效", b.id);
        let origin = register(&b.level, &b.id, b.at, b.rotation_deg)?;
        let part = asset(
            &mut assets,
            root,
            &b.mesh,
            origin,
            b.rotation_deg,
            b.unit_scale,
            "base_model",
        )?;
        scene.elements.push(Element {
            id: b.id.clone(),
            level: b.level.clone(),
            kind: "base_model".into(),
            label: b.id.clone(),
            info: json!({"position":origin,"rotation_deg":b.rotation_deg}),
            parts: vec![part],
        });
    }
    for e in &layout.equipment {
        ensure!(
            equipment_ids.insert(&e.id),
            "设备 ID 必须全项目唯一：{}",
            e.id
        );
        let ty = types
            .get(e.equipment_type.as_str())
            .with_context(|| format!("{} 的设备类型 {} 不存在", e.id, e.equipment_type))?;
        let (at, rotation) = if matches!(e.coordinate_space, CoordinateSpace::Drawing) {
            let placement = scene
                .levels
                .iter()
                .find(|l| l.id == e.level)
                .with_context(|| format!("{} 的楼层 {} 不存在", e.id, e.level))?;
            let p = crate::model::sub(placement.transform.apply([e.at[0], e.at[1]]), scene.origin);
            (
                [p[0], p[1], e.at[2]],
                e.rotation_deg
                    + placement
                        .transform
                        .sin
                        .atan2(placement.transform.cos)
                        .to_degrees(),
            )
        } else {
            (e.at, e.rotation_deg)
        };
        let origin = register(&e.level, &e.id, at, rotation)?;
        let part = asset(
            &mut assets,
            root,
            &ty.mesh,
            origin,
            rotation,
            ty.unit_scale,
            "equipment",
        )?;
        let mut own_ports = BTreeMap::new();
        for (name, p) in &ty.ports {
            let point = place(*p, origin, rotation, 1.0);
            ports.insert((e.id.as_str(), name.as_str()), point);
            own_ports.insert(name, point);
        }
        scene.elements.push(Element {id:e.id.clone(),level:e.level.clone(),kind:"equipment".into(),
            label:e.label.clone().unwrap_or_else(|| e.id.clone()),
            info:json!({"equipment_type":e.equipment_type,"position":origin,"rotation_deg":rotation,"ports":own_ports}),parts:vec![part]});
    }
    for p in &layout.pipes {
        register(&p.level, &p.id, [0.0; 3], 0.0)?;
        ensure!(
            valid_size(p.diameter)
                && !p.system.trim().is_empty()
                && p.via.iter().all(|v| finite(*v)),
            "管道 {} 的系统、直径或路径无效",
            p.id
        );
        let point = |end: &Endpoint| match end {
            Endpoint::Point { point } if finite(*point) => {
                Ok([point[0], point[1], point[2] - scene.elevation_origin])
            }
            Endpoint::Point { .. } => anyhow::bail!("{} 的管道坐标无效", p.id),
            Endpoint::Port { equipment, port } => ports
                .get(&(equipment.as_str(), port.as_str()))
                .copied()
                .with_context(|| format!("{} 指向不存在的设备接口 {equipment}.{port}", p.id)),
        };
        let mut path = vec![point(&p.from)?];
        path.extend(
            p.via
                .iter()
                .map(|p| [p[0], p[1], p[2] - scene.elevation_origin]),
        );
        path.push(point(&p.to)?);
        path.dedup_by(|a, b| size(sub(*a, *b)) < 1e-5);
        ensure!(path.len() > 1, "{} 的管道路径长度为零", p.id);
        let length = path.windows(2).map(|w| size(sub(w[1], w[0]))).sum::<f64>();
        let part = tube(&path, p.diameter / 2.0).with_context(|| format!("管道 {}", p.id))?;
        scene.elements.push(Element {id:p.id.clone(),level:p.level.clone(),kind:"pipe".into(),label:p.id.clone(),
            info:json!({"system":p.system,"diameter":p.diameter,"length":length,"from":p.from,"to":p.to,"path":path}),parts:vec![part]});
    }
    Ok(())
}

fn asset(
    cache: &mut HashMap<String, Part>,
    root: &Path,
    file: &str,
    origin: V,
    rotation: f64,
    scale: f64,
    material: &'static str,
) -> Result<Part> {
    if !cache.contains_key(file) {
        cache.insert(file.to_owned(), mesh::load_asset(&root.join(file))?);
    }
    let source = &cache[file];
    Ok(Part {
        material,
        v: source
            .v
            .iter()
            .map(|p| place(*p, origin, rotation, scale))
            .collect(),
        i: source.i.clone(),
    })
}

pub(crate) fn place(p: V, origin: V, angle: f64, scale: f64) -> V {
    let (s, c) = angle.to_radians().sin_cos();
    plus(
        origin,
        times([c * p[0] - s * p[1], s * p[0] + c * p[1], p[2]], scale),
    )
}
fn finite(v: V) -> bool {
    v.iter().all(|n| n.is_finite() && n.abs() < 1e7)
}
fn plus(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V, b: V) -> V {
    plus(a, times(b, -1.0))
}
fn times(p: V, k: f64) -> V {
    p.map(|n| n * k)
}
fn size(a: V) -> f64 {
    a[0].hypot(a[1]).hypot(a[2])
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn normalized(a: V) -> V {
    times(a, 1.0 / size(a))
}

fn tube(path: &[V], radius: f64) -> Result<Part> {
    const SIDES: usize = 16;
    let dirs: Vec<_> = path
        .windows(2)
        .map(|p| normalized(sub(p[1], p[0])))
        .collect();
    let mut rings = Vec::new();
    let mut normal = [0.0, 0.0, 1.0];
    for (i, point) in path.iter().enumerate() {
        let a = dirs[i.saturating_sub(1)];
        let b = dirs[i.min(dirs.len() - 1)];
        ensure!(
            dot(a, b) > -0.995,
            "管路存在原地折返，请在折返位置给出弯曲路径"
        );
        let tangent = normalized(plus(a, b));
        let v = sub(normal, times(tangent, dot(normal, tangent)));
        normal = if size(v) > 0.001 {
            normalized(v)
        } else {
            let axis = if tangent[0].abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            };
            normalized(cross(tangent, axis))
        };
        let binormal = cross(tangent, normal);
        let ring = std::array::from_fn::<_, SIDES, _>(|j| {
            let (s, c) = (j as f64 * std::f64::consts::TAU / SIDES as f64).sin_cos();
            plus(
                *point,
                plus(times(normal, radius * c), times(binormal, radius * s)),
            )
        });
        rings.push(ring);
    }
    let mut p = Part::new("pipe");
    for ab in rings.windows(2) {
        for j in 0..SIDES {
            let k = (j + 1) % SIDES;
            p.face(&[ab[0][j], ab[0][k], ab[1][k], ab[1][j]]);
        }
    }
    let first: Vec<_> = rings[0].iter().rev().copied().collect();
    p.face(&first);
    p.face(rings.last().unwrap());
    Ok(p)
}
