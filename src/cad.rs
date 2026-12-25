use crate::model::*;
use anyhow::{Context, Result, bail, ensure};
use encoding_rs::GBK;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
};

#[path = "cad_layout.rs"]
mod layout;
pub use layout::layout_from_dxf;

#[derive(Debug, Deserialize)]
pub struct Job {
    pub name: String,
    pub default_storey_height: Option<f64>,
    pub family_library: Option<String>,
    pub grid_tolerance: Option<f64>,
    pub levels: Vec<Source>,
}

#[derive(Debug, Deserialize)]
pub struct Source {
    id: String,
    #[serde(default)]
    label: String,
    file: String,
    elevation: Option<f64>,
    height: Option<f64>,
    alignment: Option<Alignment>,
    millimeters_per_unit: Option<f64>,
    wall_thickness: Option<f64>,
    door_height: Option<f64>,
    window_height: Option<f64>,
    window_sill: Option<f64>,
    stair_width: Option<f64>,
    #[serde(default)]
    anchors: BTreeMap<String, P>,
    #[serde(default)]
    grid_layers: BTreeMap<String, String>,
    #[serde(default)]
    layers: BTreeMap<String, String>,
    #[serde(default)]
    ignore_proxies: bool,
    #[serde(default)]
    opening_types: BTreeMap<String, OpeningType>,
}

#[derive(Debug, Deserialize)]
struct OpeningType {
    height: Option<f64>,
    sill: Option<f64>,
    leaves: Option<u8>,
    family: Option<String>,
}

#[derive(Clone, Debug)]
struct Entity {
    kind: String,
    tags: Vec<(i32, String)>,
}
impl Entity {
    fn text(&self, c: i32) -> &str {
        self.tags
            .iter()
            .find(|(code, _)| *code == c)
            .map_or("", |(_, s)| s)
    }
    fn n(&self, c: i32) -> Option<f64> {
        self.text(c).parse::<f64>().ok().filter(|n| n.is_finite())
    }
    fn xy(&self, c: i32) -> Option<P> {
        Some([self.n(c)?, self.n(c + 10)?])
    }
    fn layer(&self) -> &str {
        self.text(8)
    }
    fn points(&self) -> Vec<P> {
        let mut points = Vec::new();
        let mut x = None;
        for (code, value) in &self.tags {
            if *code == 10 {
                x = value.parse::<f64>().ok();
            }
            if *code == 20
                && let (Some(a), Ok(b)) = (x.take(), value.parse::<f64>())
                && a.is_finite()
                && b.is_finite()
            {
                points.push([a, b]);
            }
        }
        points
    }
    fn closed(&self) -> bool {
        self.text(70).parse::<u32>().unwrap_or(0) & 1 != 0
    }
}

struct Block {
    origin: P,
    entities: Vec<Entity>,
}
struct Drawing {
    entities: Vec<Entity>,
    blocks: HashMap<String, Block>,
    units: Option<u32>,
}

fn dxf_scale(mm: Option<f64>, units: Option<u32>) -> Result<f64> {
    let scale = mm
        .map(|n| n / 1000.0)
        .or(match units {
            Some(1) => Some(0.0254),
            Some(2) => Some(0.3048),
            Some(4) => Some(0.001),
            Some(5) => Some(0.01),
            Some(6) => Some(1.0),
            Some(7) => Some(1000.0),
            _ => None,
        })
        .context("DXF 未声明受支持的单位，请设置 millimeters_per_unit")?;
    ensure!(valid_size(scale), "图纸单位比例无效");
    Ok(scale)
}

fn read(path: &Path) -> Result<Drawing> {
    let bytes = fs::read(path).with_context(|| path.display().to_string())?;
    ensure!(
        !bytes.starts_with(b"AutoCAD Binary DXF"),
        "请另存为 ASCII DXF"
    );
    let (body, _) = match std::str::from_utf8(&bytes) {
        Ok(s) => (std::borrow::Cow::Borrowed(s), false),
        Err(_) => GBK.decode_without_bom_handling(&bytes),
    };
    let mut records = Vec::new();
    let mut section = String::new();
    let mut entities = Vec::new();
    let mut blocks = HashMap::new();
    let mut current = None;
    let mut block_name = String::new();
    let mut units = None;
    let mut lines = body.trim_start_matches('\u{feff}').lines();
    while let Some(code) = lines.next() {
        let Ok(code) = code.trim().parse::<i32>() else {
            bail!("DXF 组码无效：{}", path.display());
        };
        let value = lines.next().context("DXF 组码缺少对应值")?.trim();
        if code == 0 {
            if let Some(e) = current.take() {
                records.push(e);
            }
            current = Some(Entity {
                kind: value.into(),
                tags: Vec::new(),
            });
        } else if let Some(e) = current.as_mut() {
            e.tags.push((code, value.into()));
        }
    }
    if let Some(e) = current {
        records.push(e);
    }
    ensure!(
        records
            .first()
            .is_some_and(|e| e.kind == "SECTION" || e.kind == "999"),
        "文件缺少 DXF SECTION"
    );
    for e in records {
        match e.kind.as_str() {
            "SECTION" => {
                section = e.text(2).to_owned();
                if section == "HEADER" {
                    units = e
                        .tags
                        .windows(2)
                        .find(|w| w[0].0 == 9 && w[0].1 == "$INSUNITS")
                        .and_then(|w| w[1].1.parse().ok());
                }
            }
            "ENDSEC" => section.clear(),
            "BLOCK" if section == "BLOCKS" => {
                block_name = e.text(2).to_uppercase();
                let block_origin = e.xy(10).unwrap_or([0.0; 2]);
                blocks.insert(
                    block_name.clone(),
                    Block {
                        origin: block_origin,
                        entities: Vec::new(),
                    },
                );
            }
            "ENDBLK" => block_name.clear(),
            _ if section == "BLOCKS" => {
                if let Some(block) = blocks.get_mut(&block_name) {
                    block.entities.push(e);
                }
            }
            _ if section == "ENTITIES" && e.text(67) != "1" => entities.push(e),
            _ => {}
        }
    }
    Ok(Drawing {
        entities,
        blocks,
        units,
    })
}

#[derive(Serialize)]
pub struct Inventory {
    units: Option<u32>,
    layers: BTreeMap<String, BTreeMap<String, usize>>,
    blocks: Vec<String>,
}
pub fn inspect(path: &Path) -> Result<Inventory> {
    let d = read(path)?;
    let mut layers: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for e in d.entities {
        *layers
            .entry(e.layer().into())
            .or_default()
            .entry(e.kind)
            .or_default() += 1;
    }
    let mut blocks: Vec<_> = d.blocks.into_keys().collect();
    blocks.sort();
    Ok(Inventory {
        units: d.units,
        layers,
        blocks,
    })
}

pub fn import(job: Job, root: &Path) -> Result<Plan> {
    let mut levels = Vec::new();
    for (i, source) in job.levels.into_iter().enumerate() {
        let file = root.join(&source.file);
        let next_id = i + 1;
        let mut level = if file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            let mut l: Level = serde_json::from_slice(&fs::read(&file)?)
                .with_context(|| format!("读取结构化底图 {}", file.display()))?;
            l.id = source.id;
            l.label = source.label;
            l.height = source.height.or(l.height);
            l.elevation = source.elevation.or(l.elevation);
            l.alignment = source.alignment.or(l.alignment);
            l.anchors.extend(source.anchors);
            apply_opening_types(&mut l, &source.opening_types)?;
            l
        } else {
            let mut l = import_level(&source, &file, next_id)
                .with_context(|| format!("楼层 {} · {}", source.id, file.display()))?;
            apply_opening_types(&mut l, &source.opening_types)?;
            l
        };
        if level.source.is_none() {
            level.source = Some(source.file);
        }
        levels.push(level);
    }
    for index in 0..levels.len().saturating_sub(1) {
        let next = levels[index + 1].id.clone();
        for stair in &mut levels[index].stairs {
            if stair.to.is_none() && stair.rise.is_none() {
                stair.to = Some(next.clone());
            }
        }
    }
    Ok(Plan {
        name: job.name,
        family_library: job.family_library,
        levels,
        default_storey_height: job.default_storey_height.unwrap_or(3.3),
        grid_tolerance: job.grid_tolerance.unwrap_or(0.035),
        layout: Default::default(),
        workbench: None,
    })
}

fn apply_opening_types(level: &mut Level, types: &BTreeMap<String, OpeningType>) -> Result<()> {
    for (tag, kind) in types {
        ensure!(
            kind.height.is_none_or(valid_size)
                && kind.sill.is_none_or(|s| s.is_finite() && s >= 0.0)
                && kind.leaves.is_none_or(|n| n == 1 || n == 2),
            "门窗表中的 {tag} 参数无效"
        );
    }
    for opening in &mut level.openings {
        let Some(kind) = opening.tag.as_ref().and_then(|tag| types.get(tag)) else {
            continue;
        };
        opening.height = kind.height.unwrap_or(opening.height);
        opening.sill = kind.sill.unwrap_or(opening.sill);
        opening.leaves = kind.leaves.or(opening.leaves);
        if let Some(family) = &kind.family {
            opening.family = Some(family.clone());
        }
    }
    Ok(())
}

fn default_role(layer: &str) -> &str {
    match layer {
        "BIM-WALL" | "WALL-CL" | "A-WALL-CL" | "墙中心线" => "wall",
        "BIM-WALL-FACE" => "wall_face",
        "BIM-EXTERIOR-WALL" => "exterior_wall",
        "BIM-CURTAIN" | "A-CURTAIN-CL" => "curtain_wall",
        "BIM-DOOR" | "DOOR" | "A-DOOR" | "门" => "door",
        "BIM-WINDOW" | "WINDOW" | "A-WINDOW" | "窗" => "window",
        "BIM-STAIR" | "STAIR-RUN" | "楼梯梯段" => "stair",
        "BIM-SLAB" | "A-SLAB" | "楼板" => "slab",
        "BIM-SLAB-HOLE" => "slab_hole",
        "BIM-COLUMN" | "A-COLS" | "柱" => "column",
        "BIM-GRID" | "GRID" | "AXIS" | "轴线" => "grid",
        s if s.starts_with("BIM-GRID-") => "grid",
        _ => "ignore",
    }
}

fn import_level(s: &Source, path: &Path, number: usize) -> Result<Level> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("tch"))
    {
        let scale = s.millimeters_per_unit.unwrap_or(1.0) / 1000.0;
        ensure!(valid_size(scale), "图纸单位比例无效");
        let mut level = empty_level(s, scale);
        crate::tianzheng::populate(
            &mut level,
            path,
            scale,
            s.door_height.unwrap_or(2.1),
            s.window_height.unwrap_or(1.35),
        )?;
        return Ok(level);
    }
    let drawing = read(path)?;
    let scale = dxf_scale(s.millimeters_per_unit, drawing.units)?;
    let mut level = empty_level(s, scale);
    let layers: BTreeMap<_, _> = s
        .layers
        .iter()
        .map(|(k, v)| (k.to_uppercase(), v.as_str()))
        .collect();
    for role in layers.values() {
        ensure!(
            [
                "ignore",
                "wall",
                "wall_face",
                "exterior_wall",
                "curtain_wall",
                "door",
                "window",
                "stair",
                "slab",
                "slab_hole",
                "column",
                "grid"
            ]
            .contains(role),
            "未知的图层角色 {role}"
        );
    }
    let proxies = drawing
        .entities
        .iter()
        .filter(|e| e.kind == "ACAD_PROXY_ENTITY" || e.kind.starts_with("TCH_"))
        .count();
    ensure!(
        proxies == 0 || s.ignore_proxies,
        "检测到 {proxies} 个天正或 CAD 自定义对象。请使用天正导出的线图，或先提取结构化底图"
    );
    if proxies != 0 {
        level.warnings.push(format!("跳过 {proxies} 个自定义对象"));
    }
    let entities = &drawing.entities;
    let mut faces = Vec::new();
    let mut slab_holes = Vec::new();
    let mut index = 0;
    while index < entities.len() {
        let e = &entities[index];
        let position = index;
        index += 1;
        if matches!(e.kind.as_str(), "ATTRIB" | "SEQEND" | "VERTEX") {
            continue;
        }
        let layer = e.layer().to_uppercase();
        let role = layers
            .get(&layer)
            .copied()
            .unwrap_or_else(|| default_role(&layer));
        let grid = s
            .grid_layers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&layer))
            .map(|(_, v)| v.as_str());
        let role = if grid.is_some() { "grid" } else { role };
        if role == "ignore" {
            continue;
        }
        let id = if e.text(5).is_empty() {
            format!("CAD-{number}-{}", position + 1)
        } else {
            format!("CAD-{}", e.text(5))
        };
        let arc = if role == "curtain_wall" && e.kind == "ARC" {
            curtain_arc(e, scale)
        } else {
            None
        };
        let info = match e.kind.as_str() {
            "ARC" => arc.map(|(a, b, _)| vec![a, b]),
            "LINE" => e.xy(10).zip(e.xy(11)).map(|(a, b)| vec![a, b]),
            "LWPOLYLINE" if !has_bulge(e) => Some(e.points()),
            "POLYLINE" => {
                let mut points = Vec::new();
                let mut curved = false;
                while index < entities.len() && entities[index].kind == "VERTEX" {
                    let vertex = &entities[index];
                    if let Some(p) = vertex.xy(10) {
                        points.push(p);
                    }
                    curved |= has_bulge(vertex);
                    index += 1;
                }
                if index < entities.len() && entities[index].kind == "SEQEND" {
                    index += 1;
                }
                if curved { None } else { Some(points) }
            }
            _ => None,
        };
        let points: Vec<_> = info
            .unwrap_or_default()
            .into_iter()
            .map(|p| mul(p, scale))
            .collect();
        let msg = |hint: &str| format!("{id} · {} · {hint}", e.layer());
        match role {
            "wall" | "wall_face" | "exterior_wall" | "curtain_wall" if points.len() >= 2 => {
                for (j, (&a, &b)) in points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .take(points.len() - usize::from(!e.closed()))
                    .enumerate()
                {
                    if length(sub(b, a)) < 0.005 {
                        continue;
                    }
                    let id = if j == 0 {
                        id.clone()
                    } else {
                        format!("{id}-{j}")
                    };
                    if role == "wall_face" {
                        faces.push((id, a, b));
                    } else if role == "curtain_wall" {
                        level.curtain_walls.push(CurtainWall {
                            id,
                            a,
                            b,
                            height: None,
                            sill: 0.25,
                            panel_width: 1.35,
                            source: e.layer().into(),
                            arc: arc.map(|(_, _, arc)| CurtainArc {
                                center: mul(arc.center, scale),
                                ..arc
                            }),
                            finish: None,
                        });
                    } else {
                        level.walls.push(Wall {
                            id,
                            a,
                            b,
                            thickness: s.wall_thickness.unwrap_or(0.2),
                            height: None,
                            offset: 0.0,
                            base: 0.0,
                            exterior: role == "exterior_wall",
                        });
                    }
                }
            }
            "grid" if points.len() == 2 => {
                let name = grid
                    .or_else(|| layer.strip_prefix("BIM-GRID-"))
                    .unwrap_or("");
                level.grids.push(Axis {
                    name: name.into(),
                    a: points[0],
                    b: points[1],
                });
            }
            "door" | "window" => {
                let attrs: HashMap<_, _> = entities[index..]
                    .iter()
                    .take_while(|e| e.kind == "ATTRIB")
                    .map(|e| (e.text(2).to_ascii_uppercase(), e.text(1)))
                    .collect();
                let kind = if role == "door" {
                    Kind::Door
                } else {
                    Kind::Window
                };
                if let Some(o) = opening(s, &drawing, e, (id.clone(), kind), &points, &attrs, scale)
                {
                    level.openings.push(o);
                } else {
                    level
                        .warnings
                        .push(msg("门窗须为沿墙的宽度线或带宽度/门窗轮廓的图块"));
                }
            }
            "stair" if points.len() == 2 => {
                let span = length(sub(points[1], points[0]));
                let risers = (span / 0.27).round().clamp(2.0, 100.0) as u32;
                level
                    .warnings
                    .push(msg("按梯段中心线和默认踏步深度估算梯级"));
                level.stairs.push(Stair {
                    id,
                    to: None,
                    rise: None,
                    runs: vec![Run {
                        a: points[0],
                        b: points[1],
                        width: s.stair_width.unwrap_or(1.2),
                        risers,
                    }],
                    landings: Vec::new(),
                });
            }
            "column" | "slab" if points.len() >= 3 && e.closed() => {
                if role == "column" {
                    level.columns.push(Column {
                        id,
                        outline: points,
                        height: None,
                    });
                } else {
                    level.slabs.push(Slab {
                        id,
                        outline: points,
                        thickness: 0.18,
                        holes: Vec::new(),
                        source: None,
                    });
                }
            }
            "slab_hole" if points.len() >= 3 && e.closed() => slab_holes.push((id, points)),
            _ => level.warnings.push(msg("图元类型或形状尚未支持")),
        }
    }
    pair_faces(&mut level, faces);
    for (id, hole) in slab_holes {
        let mut owners = level
            .slabs
            .iter_mut()
            .filter(|slab| hole.iter().all(|&p| in_ring(p, &slab.outline)));
        match (owners.next(), owners.next()) {
            (Some(slab), None) => slab.holes.push(hole),
            _ => level
                .warnings
                .push(format!("{id} 未找到唯一包含它的楼板轮廓")),
        }
    }
    ensure!(
        !level.walls.is_empty()
            || !level.stairs.is_empty()
            || !level.slabs.is_empty()
            || !level.curtain_walls.is_empty()
            || !level.columns.is_empty(),
        "没有可建模的墙、柱、楼梯或楼板。请先 inspect 并在 layers 中映射图层"
    );
    Ok(level)
}

fn empty_level(s: &Source, scale: f64) -> Level {
    Level {
        id: s.id.clone(),
        label: s.label.clone(),
        elevation: s.elevation,
        height: s.height,
        source: Some(s.file.clone()),
        alignment: s.alignment,
        anchors: s
            .anchors
            .iter()
            .map(|(k, p)| (k.clone(), mul(*p, scale)))
            .collect(),
        grids: vec![],
        walls: vec![],
        openings: vec![],
        stairs: vec![],
        slabs: vec![],
        curtain_walls: vec![],
        columns: vec![],
        warnings: vec![],
        reference: vec![],
    }
}

fn in_ring([x, y]: P, ring: &[P]) -> bool {
    let mut inside = false;
    for (&[ax, ay], &[bx, by]) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
            inside = !inside;
        }
    }
    inside
}

fn has_bulge(e: &Entity) -> bool {
    e.tags
        .iter()
        .any(|(c, v)| *c == 42 && v.parse::<f64>().is_ok_and(|n| n.abs() > 1e-9))
}

fn curtain_arc(e: &Entity, scale: f64) -> Option<(P, P, CurtainArc)> {
    let normal = e.n(230).unwrap_or(1.0);
    let radius = e.n(40)?;
    if e.n(210).unwrap_or(0.0).abs() > 1e-8
        || e.n(220).unwrap_or(0.0).abs() > 1e-8
        || normal.abs() < 1e-8
        || radius * scale <= 0.07
    {
        return None;
    }
    let [x, y] = e.xy(10)?;
    let direction = normal.signum();
    let start = e.n(50)?.to_radians();
    let end = e.n(51)?.to_radians();
    let sweep = (end - start).rem_euclid(std::f64::consts::TAU);
    if sweep <= 1e-5 || sweep >= std::f64::consts::TAU - 1e-5 {
        return None;
    }
    let point = |angle: f64| {
        let (s, c) = angle.sin_cos();
        [(x + radius * c) * direction, y + radius * s]
    };
    Some((
        point(start),
        point(end),
        CurtainArc {
            center: [x * direction, y],
            sweep: sweep * direction,
        },
    ))
}

fn opening(
    s: &Source,
    drawing: &Drawing,
    e: &Entity,
    (id, kind): (String, Kind),
    p: &[P],
    attrs: &HashMap<String, &str>,
    scale: f64,
) -> Option<Opening> {
    let value = |k| {
        attrs
            .get(k)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|n| n.is_finite())
            .map(|n| n * scale)
    };
    let mut leaves = attrs
        .get("LEAVES")
        .and_then(|x| x.parse::<u8>().ok())
        .filter(|n| [1, 2].contains(n));
    let tag = attrs
        .get("TAG")
        .map(|s| (*s).to_owned())
        .or_else(|| (e.kind == "INSERT" && !e.text(2).is_empty()).then(|| e.text(2).to_owned()));
    let (at, direction, width) = if p.len() == 2 {
        (
            mul(add(p[0], p[1]), 0.5),
            sub(p[1], p[0]),
            length(sub(p[1], p[0])),
        )
    } else if e.kind == "INSERT" {
        let angle = e.n(50).unwrap_or(0.0).to_radians();
        let sx = e.n(41).unwrap_or(1.0);
        let u = [angle.cos() * sx.signum(), angle.sin() * sx.signum()];
        let mut width = value("WIDTH");
        let mut shift = 0.0;
        if let Some(block) = drawing.blocks.get(&e.text(2).to_uppercase()) {
            let arcs: Vec<_> = block
                .entities
                .iter()
                .filter(|b| b.kind == "ARC")
                .filter_map(|b| b.xy(10).zip(b.n(40)))
                .collect();
            let mut hx = arcs.iter().map(|&(a, _)| a[0]).collect::<Vec<_>>();
            hx.sort_by(f64::total_cmp);
            hx.dedup_by(|a, b| (*a - *b).abs() * scale < 0.025);
            if kind == Kind::Door && !hx.is_empty() && hx.len() <= 2 && leaves.is_none() {
                leaves = Some(hx.len() as u8);
            }
            if width.is_none() {
                let shapes: Vec<_> = block
                    .entities
                    .iter()
                    .filter(|b| b.kind == "LINE" || b.kind == "LWPOLYLINE")
                    .flat_map(|b| {
                        if b.kind == "LINE" {
                            [b.xy(10), b.xy(11)].into_iter().flatten().collect()
                        } else {
                            b.points()
                        }
                    })
                    .collect();
                let lo = shapes.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
                let hi = shapes
                    .iter()
                    .map(|p| p[0])
                    .fold(f64::NEG_INFINITY, f64::max);
                if lo.is_finite() && hi > lo {
                    width = Some((hi - lo) * scale * sx.abs());
                    shift = ((hi + lo) / 2.0 - block.origin[0]) * scale * sx.abs();
                }
            }
        }
        (add(mul(e.xy(10)?, scale), mul(u, shift)), u, width?)
    } else {
        return None;
    };
    if !(0.15..=20.0).contains(&width) {
        return None;
    }
    let height = value("HEIGHT").unwrap_or_else(|| {
        if kind == Kind::Door {
            s.door_height.unwrap_or(2.1)
        } else {
            s.window_height.unwrap_or(1.35)
        }
    });
    let sill = value("SILL").unwrap_or_else(|| {
        if kind == Kind::Door {
            0.0
        } else {
            s.window_sill.unwrap_or(0.9)
        }
    });
    Some(Opening {
        id,
        kind,
        at,
        width,
        height,
        sill,
        wall: None,
        leaves,
        tag,
        family: None,
        direction: Some(direction),
    })
}

fn pair_faces(level: &mut Level, faces: Vec<(String, P, P)>) {
    let mut candidates = vec![Vec::new(); faces.len()];
    for (i, (_, a, b)) in faces.iter().enumerate() {
        let d = sub(*b, *a);
        let span = length(d);
        if span < 0.15 {
            continue;
        }
        let u = mul(d, 1.0 / span);
        for (j, (_, c, e)) in faces.iter().enumerate().skip(i + 1) {
            let (c, e) = if dot(sub(*e, *c), u) >= 0.0 {
                (*c, *e)
            } else {
                (*e, *c)
            };
            let t = cross(u, sub(c, *a)).abs();
            if !(0.07..=0.6).contains(&t)
                || (cross(u, sub(e, *a)).abs() - t).abs() > 0.012
                || dot(sub(c, *a), u).abs() > 0.08
                || dot(sub(e, *b), u).abs() > 0.08
            {
                continue;
            }
            candidates[i].push((j, c, e, t));
            candidates[j].push((i, *a, *b, t));
        }
    }
    for (i, matches) in candidates.iter().enumerate() {
        let (id, a, b) = &faces[i];
        if let [(j, c, e, t)] = matches.as_slice()
            && candidates[*j].len() == 1
        {
            if i < *j {
                level.walls.push(Wall {
                    id: id.clone(),
                    a: mul(add(*a, *c), 0.5),
                    b: mul(add(*b, *e), 0.5),
                    thickness: *t,
                    height: None,
                    offset: 0.0,
                    base: 0.0,
                    exterior: false,
                });
            }
        } else {
            level.warnings.push(format!("{id} 墙边线无法唯一配对"));
        }
    }
}
