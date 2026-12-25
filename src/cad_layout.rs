use super::{Entity, dxf_scale, has_bulge, read};
use crate::{
    mep::{self, CoordinateSpace, Endpoint, Equipment, EquipmentType, Layout, Pipe},
    model::{Plan, V, placements, sub, valid_size, world_origin},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutRules {
    level: String,
    millimeters_per_unit: Option<f64>,
    #[serde(default)]
    equipment_types: Vec<EquipmentType>,
    #[serde(default)]
    equipment_blocks: BTreeMap<String, String>,
    #[serde(default)]
    pipe_layers: BTreeMap<String, PipeRule>,
    #[serde(default = "default_port_snap")]
    port_snap: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PipeRule {
    system: String,
    diameter: f64,
    elevation: f64,
}
fn default_port_snap() -> f64 {
    0.045
}

pub fn layout_from_dxf(file: &Path, plan: &Plan, rules: LayoutRules) -> Result<Layout> {
    let drawing = read(file)?;
    let scale = dxf_scale(rules.millimeters_per_unit, drawing.units)?;
    let placed = placements(plan)?;
    let [x, y, _] = world_origin(plan, &placed);
    let origin = [x, y];
    let level = placed
        .into_iter()
        .find(|l| l.id == rules.level)
        .with_context(|| format!("找不到设备图对应楼层 {}", rules.level))?;
    ensure!(
        rules.port_snap.is_finite() && (0.0..=0.5).contains(&rules.port_snap),
        "端口吸附容差范围为 0 到 0.5 m"
    );
    let block_types: HashMap<_, _> = rules
        .equipment_blocks
        .iter()
        .map(|(b, t)| (b.to_uppercase(), t))
        .collect();
    let pipe_layers: HashMap<_, _> = rules
        .pipe_layers
        .iter()
        .map(|(l, r)| (l.to_uppercase(), r))
        .collect();
    let mut equipment = Vec::new();
    let mut pipes = Vec::new();
    let mut ports = Vec::new();
    let world = |[x, y, z]: V| {
        let p = sub(level.transform.apply([x, y]), origin);
        [p[0], p[1], z + level.elevation]
    };
    for (i, e) in drawing.entities.iter().enumerate() {
        if e.kind != "INSERT" {
            continue;
        }
        let Some(kind) = block_types.get(&e.text(2).to_uppercase()) else {
            continue;
        };
        let ty = rules
            .equipment_types
            .iter()
            .find(|t| &t.id == *kind)
            .with_context(|| format!("设备图块 {} 引用不存在的设备类型 {}", e.text(2), kind))?;
        let [x, y] = e.xy(10).context("设备图块缺少插入坐标")?;
        let at = [x * scale, y * scale, e.n(30).unwrap_or(0.0) * scale];
        let rotation = e.n(50).unwrap_or(0.0);
        let angle = rotation + level.transform.sin.atan2(level.transform.cos).to_degrees();
        let id = entity_id(e, i, "EQ");
        for (name, p) in &ty.ports {
            ports.push((
                mep::place(*p, world(at), angle, 1.0),
                id.clone(),
                name.clone(),
            ));
        }
        equipment.push(Equipment {
            id,
            label: Some(e.text(2).into()),
            level: rules.level.clone(),
            equipment_type: ty.id.clone(),
            at,
            coordinate_space: CoordinateSpace::Drawing,
            rotation_deg: rotation,
        });
    }
    let endpoint = |p: V| {
        let mut near: Vec<_> = ports
            .iter()
            .filter_map(|(q, id, name)| {
                let dist = (p[0] - q[0]).hypot(p[1] - q[1]).hypot(p[2] - q[2]);
                (dist <= rules.port_snap).then_some((dist, id, name))
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        match near.as_slice() {
            [(d, id, name), rest @ ..] if rest.first().is_none_or(|q| q.0 - *d >= 0.005) => {
                Endpoint::Port {
                    equipment: (*id).clone(),
                    port: (*name).clone(),
                }
            }
            _ => Endpoint::Point { point: p },
        }
    };
    for (i, e) in drawing.entities.iter().enumerate() {
        let Some(rule) = pipe_layers.get(&e.layer().to_uppercase()) else {
            continue;
        };
        let local_z = |code| {
            e.n(code)
                .map(|n| n * scale)
                .filter(|n| n.abs() > 1e-7)
                .unwrap_or(rule.elevation)
        };
        let route = match e.kind.as_str() {
            "LINE" => e.xy(10).zip(e.xy(11)).map(|(a, b)| {
                vec![
                    [a[0] * scale, a[1] * scale, local_z(30)],
                    [b[0] * scale, b[1] * scale, local_z(31)],
                ]
            }),
            "LWPOLYLINE" if !has_bulge(e) && !e.closed() => Some(
                e.points()
                    .iter()
                    .map(|p| [p[0] * scale, p[1] * scale, local_z(38)])
                    .collect(),
            ),
            "ATTRIB" | "SEQEND" | "TEXT" | "MTEXT" => continue,
            _ => bail!(
                "管道图层 {} 中的 {} 需要转换成直线或开放多段线",
                e.layer(),
                e.kind
            ),
        }
        .context("无效的管线坐标")?;
        ensure!(
            route.len() >= 2 && valid_size(rule.diameter) && rule.elevation.is_finite(),
            "管线路径或映射参数无效"
        );
        let route: Vec<V> = route.into_iter().map(world).collect();
        pipes.push(Pipe {
            id: entity_id(e, i, "PIPE"),
            level: rules.level.clone(),
            system: rule.system.clone(),
            diameter: rule.diameter,
            from: endpoint(route[0]),
            to: endpoint(*route.last().unwrap()),
            via: route[1..route.len() - 1].to_vec(),
        });
    }
    ensure!(
        !equipment.is_empty() || !pipes.is_empty(),
        "没有匹配设备图块或管线图层"
    );
    Ok(Layout {
        equipment_types: rules.equipment_types,
        equipment,
        pipes,
        ..Layout::default()
    })
}

fn entity_id(entity: &Entity, index: usize, prefix: &str) -> String {
    let handle = entity.text(5);
    if handle.is_empty() {
        format!("{prefix}-{index}")
    } else {
        format!("{prefix}-{handle}")
    }
}
