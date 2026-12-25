use crate::model::*;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
};

#[derive(Debug, Serialize)]
pub struct Element {
    pub id: String,
    pub level: String,
    pub kind: String,
    pub label: String,
    pub info: Value,
    pub parts: Vec<Part>,
}

#[derive(Debug, Default, Serialize)]
pub struct Part {
    pub material: &'static str,
    pub v: Vec<V>,
    pub i: Vec<u32>,
}

#[derive(Serialize)]
pub struct Scene {
    pub name: String,
    pub levels: Vec<Placement>,
    pub elements: Vec<Element>,
    pub grids: BTreeMap<String, Vec<Axis>>,
    pub reference: BTreeMap<String, Vec<ReferenceLine>>,
    pub warnings: Vec<String>,
    pub origin: P,
    pub elevation_origin: f64,
    pub workbench: Option<Workbench>,
}

impl Part {
    pub(crate) fn new(material: &'static str) -> Self {
        Self {
            material,
            ..Self::default()
        }
    }
    pub(crate) fn face(&mut self, face: &[V]) {
        let start = self.v.len() as u32;
        self.v.extend(face);
        for j in 1..face.len() as u32 - 1 {
            self.i.extend([start, start + j, start + j + 1]);
        }
    }
    fn box_at(&mut self, f: Frame, [a, b]: [f64; 2], [c, d]: [f64; 2], [e, g]: [f64; 2]) {
        if b - a < 1e-7 || d - c < 1e-7 || g - e < 1e-7 {
            return;
        }
        let p = [
            f.at(a, c, e),
            f.at(b, c, e),
            f.at(b, d, e),
            f.at(a, d, e),
            f.at(a, c, g),
            f.at(b, c, g),
            f.at(b, d, g),
            f.at(a, d, g),
        ];
        for q in [
            [3, 2, 1, 0],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ] {
            self.face(&q.map(|n| p[n]));
        }
    }
}

#[derive(Clone, Copy)]
struct Frame {
    a: P,
    u: P,
    z: f64,
}
impl Frame {
    fn at(self, x: f64, y: f64, z: f64) -> V {
        let p = add(add(self.a, mul(self.u, x)), mul(perp(self.u), y));
        [p[0], p[1], self.z + z]
    }
}

pub fn build(plan: &Plan, root: &Path) -> Result<Scene> {
    let mut levels = placements(plan)?;
    let [x, y, elevation_origin] = world_origin(plan, &levels);
    for level in &mut levels {
        level.elevation -= elevation_origin;
    }
    if let Some(view) = &plan.workbench {
        view.validate(plan)?;
    }
    let (families, family_root) = load_families(plan, root)?;
    let origin = [x, y];
    let mut scene = Scene {
        name: plan.name.clone(),
        levels,
        elements: Vec::new(),
        grids: BTreeMap::new(),
        reference: BTreeMap::new(),
        warnings: Vec::new(),
        origin,
        elevation_origin,
        workbench: plan.workbench.clone(),
    };
    let mut asset_cache = HashMap::new();
    for (level, placement) in plan.levels.iter().zip(&scene.levels) {
        let transform = |p: P| sub(placement.transform.apply(p), origin);
        scene.warnings.extend(
            level
                .warnings
                .iter()
                .map(|s| format!("{} · {s}", placement.label)),
        );
        let mut ids = HashSet::new();
        for id in level
            .walls
            .iter()
            .map(|e| &e.id)
            .chain(level.openings.iter().map(|e| &e.id))
            .chain(level.stairs.iter().map(|e| &e.id))
            .chain(level.slabs.iter().map(|e| &e.id))
            .chain(level.curtain_walls.iter().map(|e| &e.id))
            .chain(level.columns.iter().map(|e| &e.id))
        {
            ensure!(
                !id.is_empty() && ids.insert(id),
                "{} 中有空或重复的构件 ID：{id}",
                level.id
            );
        }
        scene.grids.insert(
            level.id.clone(),
            level
                .grids
                .iter()
                .map(|g| Axis {
                    name: g.name.clone(),
                    a: transform(g.a),
                    b: transform(g.b),
                })
                .collect(),
        );
        if !level.reference.is_empty() {
            scene.reference.insert(
                level.id.clone(),
                level
                    .reference
                    .iter()
                    .map(|l| ReferenceLine {
                        a: transform(l.a),
                        b: transform(l.b),
                        layer: l.layer.clone(),
                    })
                    .collect(),
            );
        }
        for wall in &level.walls {
            ensure!(
                valid_size(length(sub(wall.b, wall.a)))
                    && valid_size(wall.thickness)
                    && valid_size(wall.height.unwrap_or(placement.height))
                    && wall.base.is_finite()
                    && wall.offset.is_finite(),
                "墙体 {} 的尺寸无效",
                wall.id
            );
        }
        let mut bound = vec![Vec::<(&Opening, f64)>::new(); level.walls.len()];
        for opening in &level.openings {
            ensure!(
                valid_size(opening.width) && valid_size(opening.height) && opening.sill.is_finite(),
                "{} 的门窗尺寸无效",
                opening.id
            );
            match host(opening, &level.walls) {
                Ok((index, station)) => bound[index].push((opening, station)),
                Err(reason) => scene
                    .warnings
                    .push(format!("{} · {}：{reason}", level.id, opening.id)),
            }
        }
        let (walls, sources): (Vec<_>, Vec<_>) = crate::wall_join::consolidate_walls(
            &level.walls,
            placement.height,
            &bound,
            &level.reference,
        )
        .into_iter()
        .map(|group| (group.wall, group.sources))
        .unzip();
        let grouped_openings: Vec<Vec<_>> = walls
            .iter()
            .zip(&sources)
            .map(|(wall, indices)| {
                let d = sub(wall.b, wall.a);
                let u = mul(d, 1.0 / length(d));
                indices
                    .iter()
                    .flat_map(|&i| {
                        let source = &level.walls[i];
                        let d = sub(source.b, source.a);
                        let dir = mul(d, 1.0 / length(d));
                        bound[i].iter().map(move |&(o, station)| {
                            (o, dot(u, sub(add(source.a, mul(dir, station)), wall.a)))
                        })
                    })
                    .collect()
            })
            .collect();
        let wall_ends = crate::wall_join::wall_ends(&walls, placement.height, &grouped_openings);
        for ((wall, sources), ends) in walls.iter().zip(sources).zip(wall_ends) {
            let a = transform(wall.a);
            let delta = sub(transform(wall.b), a);
            let span = length(delta);
            let height = wall.height.unwrap_or(placement.height);
            let frame = Frame {
                a,
                u: mul(delta, 1.0 / span),
                z: placement.elevation + wall.base,
            };
            let mut cuts = Vec::new();
            for (source_index, (opening, station)) in sources
                .iter()
                .flat_map(|&i| bound[i].iter().map(move |o| (i, o)))
            {
                let source_wall = &level.walls[source_index];
                let source_axis = sub(source_wall.b, source_wall.a);
                let source_span = length(source_axis);
                let mut cut = [
                    (station - opening.width / 2.0).max(0.0),
                    (station + opening.width / 2.0).min(source_span),
                    opening.sill.max(0.0),
                    (opening.sill + opening.height)
                        .min(source_wall.height.unwrap_or(placement.height)),
                ];
                // Suppress millimetric slivers introduced by source coordinates.
                if cut[0] < 0.0005 {
                    cut[0] = 0.0;
                }
                if source_span - cut[1] < 0.0005 {
                    cut[1] = source_span;
                }
                if cut[1] - cut[0] < 1e-5 || cut[3] - cut[2] < 1e-5 {
                    scene.warnings.push(format!(
                        "{} · {} 超出墙体 {} 的范围",
                        level.id, opening.id, source_wall.id
                    ));
                    continue;
                }
                if (cut[1] - cut[0] - opening.width).abs() > 0.01
                    || (cut[3] - cut[2] - opening.height).abs() > 0.01
                {
                    scene.warnings.push(format!(
                        "{} · {} 的洞口在墙体 {} 边界处裁切",
                        level.id, opening.id, source_wall.id
                    ));
                }
                if sources.len() > 1 {
                    let u = placement.transform.rotate(source_axis);
                    let sign = dot(frame.u, u).signum();
                    let start = dot(frame.u, sub(transform(source_wall.a), frame.a));
                    let lo = start + sign * cut[0];
                    let hi = start + sign * cut[1];
                    [cut[0], cut[1]] = [lo.min(hi).clamp(0.0, span), lo.max(hi).clamp(0.0, span)];
                }
                cuts.push(cut);
                if opening.kind == Kind::Void {
                    continue;
                }
                let family = choose_family(opening, &families)?;
                if family.is_none() && opening.kind == Kind::Door && opening.leaves.is_none() {
                    scene.warnings.push(format!(
                        "{} · {} 门扇数未识别，暂用单扇示意",
                        level.id, opening.id
                    ));
                }
                let leaf_count = opening
                    .leaves
                    .or_else(|| family.and_then(|f| f.leaves))
                    .unwrap_or(1);
                let family_frame = Frame {
                    a: add(frame.a, mul(perp(frame.u), wall.offset)),
                    ..frame
                };
                let parts = if let Some(file) = family.and_then(|f| f.mesh.as_deref()) {
                    if !asset_cache.contains_key(file) {
                        let file_path = family_root.join(file);
                        asset_cache.insert(file.to_owned(), FamilyAsset::read(&file_path)?);
                    }
                    let direction = opening.direction.unwrap_or(source_axis);
                    let flip = dot(placement.transform.rotate(direction), frame.u) < 0.0;
                    asset_cache[file].fit(family_frame, cut, opening.kind, flip)
                } else {
                    parametric_opening(family_frame, cut, opening.kind, leaf_count, wall.thickness)
                };
                scene.elements.push(Element {
                    id: opening.id.clone(), level: level.id.clone(), kind: opening.kind.name().into(),
                    label: opening.tag.as_deref().filter(|s| !s.is_empty()).unwrap_or(&opening.id).into(),
                    info: json!({"width":opening.width,"height":opening.height,"sill":opening.sill,
                        "host":wall.id,"family":family.map(|f| &f.id),"leaves":if opening.kind == Kind::Door {Some(leaf_count)} else {None},
                        "source_host":source_wall.id,"source_leaves":opening.leaves,"point":transform(opening.at),"cad_point":opening.at,"exterior":wall.exterior}),
                    parts,
                });
            }
            let kind = if wall.exterior {
                "exterior_wall"
            } else {
                "wall"
            };
            let mesh = wall_mesh(
                kind,
                frame,
                [span, height],
                wall.offset,
                wall.thickness,
                &cuts,
                ends,
            );
            let shape = if cuts.is_empty() && ends.iter().all(|end| (end[0] - end[1]).abs() < 1e-7)
            {
                "box"
            } else {
                "wall"
            };
            scene.elements.push(Element { id: wall.id.clone(), level: level.id.clone(), kind: kind.into(),
                label: wall.id.clone(), info: json!({"length":span,"height":height,"thickness":wall.thickness,"openings":cuts.len(),"a":a,"b":transform(wall.b),"cad_a":wall.a,"cad_b":wall.b,
                    "shape":shape,"source_walls":sources.iter().map(|&i| &level.walls[i].id).collect::<Vec<_>>() }), parts: vec![mesh] });
        }
        for curtain in &level.curtain_walls {
            let a = transform(curtain.a);
            let b = transform(curtain.b);
            let track = CurtainTrack::new(
                a,
                b,
                placement.elevation,
                curtain.arc.map(|arc| CurtainArc {
                    center: transform(arc.center),
                    ..arc
                }),
            )
            .with_context(|| format!("幕墙 {}", curtain.id))?;
            let span = track.length;
            let height = curtain.height.unwrap_or(placement.height);
            ensure!(
                valid_size(span)
                    && valid_size(height)
                    && valid_size(curtain.panel_width)
                    && curtain.sill.is_finite()
                    && curtain.sill >= 0.0
                    && curtain.sill < height,
                "{} 的幕墙尺寸无效",
                curtain.id
            );
            let panel_count = (span / curtain.panel_width - 1e-9).ceil().max(1.0);
            ensure!(panel_count <= 1000.0, "{} 的幕墙分格超过上限", curtain.id);
            let panel_count = panel_count as usize;
            let finish = curtain.finish;
            if let Some(style) = finish {
                ensure!(
                    style.exterior_side.abs_diff(0) == 1
                        && style.head_band.is_finite()
                        && style.head_band >= 0.0
                        && height - style.head_band - curtain.sill > 0.12,
                    "{} 的幕墙板带高度或外侧方向无效",
                    curtain.id
                );
            }
            scene.elements.push(Element {
                id:curtain.id.clone(),level:level.id.clone(),kind:"curtain_wall".into(),label:curtain.id.clone(),
                info:json!({"length":span,"height":height,"sill":curtain.sill,"source":curtain.source,
                    "panels":panel_count,"cad_a":curtain.a,"cad_b":curtain.b,
                    "radius":track.arc.map(|arc|length(sub(a,arc.center))),
                    "sweep_deg":track.arc.map(|arc|arc.sweep.abs().to_degrees()),
                    "head_band":finish.map(|style|style.head_band)}),
                parts:curtain_parts(track,height,curtain.sill,panel_count,finish),
            });
        }
        for slab in &level.slabs {
            ensure!(valid_size(slab.thickness), "{} 的楼板厚度无效", slab.id);
            let part = prism(
                "slab",
                &slab.outline,
                &slab.holes,
                placement.elevation - slab.thickness,
                placement.elevation,
                transform,
            )
            .with_context(|| format!("楼板 {}", slab.id))?;
            let outline: Vec<_> = slab.outline.iter().copied().map(transform).collect();
            let holes: Vec<Vec<_>> = slab
                .holes
                .iter()
                .map(|ring| ring.iter().copied().map(transform).collect())
                .collect();
            let area = ring_area(&outline) - holes.iter().map(|ring| ring_area(ring)).sum::<f64>();
            scene.elements.push(Element {
                id: slab.id.clone(),
                level: level.id.clone(),
                kind: "slab".into(),
                label: slab.id.clone(),
                info: json!({"thickness":slab.thickness,"openings":slab.holes.len(),"area":area,
                    "source":slab.source,"outline":outline,"holes":holes}),
                parts: vec![part],
            });
        }
        for column in &level.columns {
            let h = column.height.unwrap_or(placement.height);
            ensure!(valid_size(h), "{} 的柱高无效", column.id);
            let part = prism(
                "column",
                &column.outline,
                &[],
                placement.elevation,
                placement.elevation + h,
                transform,
            )
            .with_context(|| format!("柱 {}", column.id))?;
            scene.elements.push(Element {
                id: column.id.clone(),
                level: level.id.clone(),
                kind: "column".into(),
                label: column.id.clone(),
                info: json!({"height":h}),
                parts: vec![part],
            });
        }
        for stair in &level.stairs {
            let to =
                if let Some(id) = &stair.to {
                    Some(
                        scene.levels.iter().find(|p| &p.id == id).with_context(|| {
                            format!("楼梯 {} 的目标标高 {} 不存在", stair.id, id)
                        })?,
                    )
                } else {
                    None
                };
            let rise = to
                .map(|p| p.elevation - placement.elevation)
                .or(stair.rise)
                .unwrap_or(placement.height);
            let (parts, risers) = stairs(stair, rise, placement.elevation, transform)
                .with_context(|| format!("楼梯 {}", stair.id))?;
            if rise / (risers as f64) > 0.21 {
                scene.warnings.push(format!(
                    "{} · {} 梯级高度 {:.0} mm，请复核图纸",
                    level.id,
                    stair.id,
                    1000.0 * rise / risers as f64
                ));
            }
            scene.elements.push(Element { id: stair.id.clone(), level: level.id.clone(), kind: "stair".into(), label: stair.id.clone(),
                info: json!({"to":stair.to,"rise":rise,"risers":risers,"runs":stair.runs.len(),"riser_height":rise/risers as f64}), parts });
        }
    }
    crate::mep::append(&mut scene, &plan.layout, root)?;
    ensure!(
        scene
            .elements
            .iter()
            .any(|e| e.parts.iter().any(|p| !p.i.is_empty())),
        "图纸中没有可生成的构件"
    );
    Ok(scene)
}

fn host(o: &Opening, walls: &[Wall]) -> std::result::Result<(usize, f64), &'static str> {
    let mut candidates = Vec::new();
    for (index, w) in walls.iter().enumerate() {
        if o.wall.as_ref().is_some_and(|h| h != &w.id) {
            continue;
        }
        let d = sub(w.b, w.a);
        let span = length(d);
        if span < 1e-5 {
            continue;
        }
        let u = mul(d, 1.0 / span);
        let p = sub(o.at, w.a);
        let station = dot(p, u);
        let deviation = (cross(u, p) - w.offset).abs();
        let alignment = o
            .direction
            .filter(|d| length(*d) > 1e-6)
            .map_or(1.0, |d| dot(d, u).abs() / length(d));
        if station + o.width / 2.0 <= 0.0 || station - o.width / 2.0 >= span {
            continue;
        }
        if o.wall.is_none()
            && (alignment < 0.96
                || deviation > w.thickness / 2.0 + 0.05
                || station < o.width / 2.0 - 0.12
                || station > span - o.width / 2.0 + 0.12)
        {
            continue;
        }
        candidates.push((deviation + (1.0 - alignment) * 0.3, index, station));
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    match candidates.as_slice() {
        [] => Err("未找到可挂接的墙，洞口待复核"),
        [first, second, ..] if second.0 - first.0 < 0.012 => Err("多面墙同样接近，洞口待复核"),
        [(_, i, t), ..] => Ok((*i, *t)),
    }
}

fn wall_mesh(
    material: &'static str,
    f: Frame,
    [length, h]: [f64; 2],
    offset: f64,
    thick: f64,
    cuts: &[[f64; 4]],
    ends: crate::wall_join::WallEnds,
) -> Part {
    let mut xs = vec![0.0, length];
    let mut zs = vec![0.0, h];
    for &[a, b, c, d] in cuts {
        xs.extend([a, b]);
        zs.extend([c, d]);
    }
    for axis in [&mut xs, &mut zs] {
        axis.sort_by(f64::total_cmp);
        axis.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
    }
    let inside = |i: usize, j: usize| {
        let x = (xs[i] + xs[i + 1]) / 2.0;
        let z = (zs[j] + zs[j + 1]) / 2.0;
        !cuts
            .iter()
            .any(|&[a, b, c, d]| x > a && x < b && z > c && z < d)
    };
    let mut result = Part::new(material);
    let n = offset - thick / 2.0;
    let s = offset + thick / 2.0;
    let at = |x: f64, side: usize, z: f64| {
        let station = if x.abs() < 1e-7 {
            ends[0][side]
        } else if (x - length).abs() < 1e-7 {
            ends[1][side]
        } else {
            x
        };
        f.at(station, [n, s][side], z)
    };
    for (i, x) in xs.windows(2).enumerate() {
        for (j, z) in zs.windows(2).enumerate() {
            if !inside(i, j) {
                continue;
            }
            let [a, b] = [x[0], x[1]];
            let [c, d] = [z[0], z[1]];
            let v = [
                at(a, 0, c),
                at(b, 0, c),
                at(b, 1, c),
                at(a, 1, c),
                at(a, 0, d),
                at(b, 0, d),
                at(b, 1, d),
                at(a, 1, d),
            ];
            for (emit, q) in [
                (true, [0, 1, 5, 4]),
                (true, [2, 3, 7, 6]),
                (i == 0 || !inside(i - 1, j), [3, 0, 4, 7]),
                (i + 2 == xs.len() || !inside(i + 1, j), [1, 2, 6, 5]),
                (j == 0 || !inside(i, j - 1), [3, 2, 1, 0]),
                (j + 2 == zs.len() || !inside(i, j + 1), [4, 5, 6, 7]),
            ] {
                if emit {
                    result.face(&q.map(|k| v[k]));
                }
            }
        }
    }
    result
}

fn ring_area(ring: &[P]) -> f64 {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(&a, &b)| cross(a, b))
        .sum::<f64>()
        .abs()
        / 2.0
}

#[derive(Clone, Copy)]
struct CurtainTrack {
    frame: Frame,
    length: f64,
    arc: Option<CurtainArc>,
}

impl CurtainTrack {
    fn new(a: P, b: P, z: f64, arc: Option<CurtainArc>) -> Result<Self> {
        let chord = length(sub(b, a));
        ensure!(
            chord.is_finite() && a.iter().chain(b.iter()).all(|x| x.is_finite()),
            "端点坐标无效"
        );
        let span = if let Some(arc) = arc {
            let radial = sub(a, arc.center);
            let radius = length(radial);
            ensure!(
                radius > 0.07
                    && valid_size(radius)
                    && arc.sweep.is_finite()
                    && arc.sweep.abs() > 1e-5
                    && arc.sweep.abs() < std::f64::consts::TAU,
                "圆弧半径或扫掠角无效"
            );
            let expected = add(arc.center, rotate(radial, arc.sweep));
            ensure!(
                length(sub(expected, b)) < 0.005,
                "幕墙终点与圆弧相差超过 5 mm"
            );
            radius * arc.sweep.abs()
        } else {
            chord
        };
        ensure!(valid_size(span), "幕墙长度无效");
        let u = if arc.is_some() {
            [0.0; 2]
        } else {
            mul(sub(b, a), 1.0 / span)
        };
        Ok(Self {
            frame: Frame { a, u, z },
            length: span,
            arc,
        })
    }

    fn box_at(self, part: &mut Part, [a, b]: [f64; 2], [n, s]: [f64; 2], [low, high]: [f64; 2]) {
        let Some(arc) = self.arc else {
            part.box_at(self.frame, [a, b], [n, s], [low, high]);
            return;
        };
        if b - a < 1e-7 || high - low < 1e-7 {
            return;
        }
        let radial = sub(self.frame.a, arc.center);
        let radius = length(radial);
        let max_angle = (2.0
            * (1.0 - 0.002 / (radius + s.abs().max(n.abs())))
                .clamp(-1.0, 1.0)
                .acos())
        .min(8.0_f64.to_radians());
        let steps = (((b - a) / radius / max_angle).ceil() as usize).max(1);
        let mut rings = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = a + (b - a) * i as f64 / steps as f64;
            let direction = rotate(mul(radial, 1.0 / radius), t / self.length * arc.sweep);
            let point = |offset, height| {
                let p = add(
                    arc.center,
                    mul(direction, radius - offset * arc.sweep.signum()),
                );
                [p[0], p[1], height + self.frame.z]
            };
            rings.push([point(n, low), point(s, low), point(s, high), point(n, high)]);
        }
        // Each face strip shares indices along the arc for continuous curved normals.
        for face in 0..4 {
            let next = (face + 1) % 4;
            let start = part.v.len() as u32;
            for ring in &rings {
                part.v.extend([ring[face], ring[next]]);
            }
            for i in 0..steps as u32 {
                let a = start + i * 2;
                part.i.extend([a, a + 1, a + 3, a, a + 3, a + 2]);
            }
        }
        let first = rings[0];
        part.face(&[first[0], first[3], first[2], first[1]]);
        part.face(&rings[steps]);
    }
}

fn rotate([x, y]: P, angle: f64) -> P {
    let (s, c) = angle.sin_cos();
    [c * x - s * y, s * x + c * y]
}

fn curtain_parts(
    track: CurtainTrack,
    height: f64,
    sill: f64,
    count: usize,
    finish: Option<CurtainFinish>,
) -> Vec<Part> {
    let mut frame = Part::new(if finish.is_some() {
        "facade_frame"
    } else {
        "window_frame"
    });
    let mut glass = Part::new(if finish.is_some() {
        "facade_glass"
    } else {
        "glass"
    });
    let mut spandrel = Part::new(if finish.is_some() {
        "facade_panel"
    } else {
        "exterior_wall"
    });
    let length = track.length;
    let panel = length / count as f64;
    let window_head = height - finish.map_or(0.0, |style| style.head_band);
    let rail = 0.055_f64.min(panel / 4.0).min((window_head - sill) / 6.0);
    let shift = finish.map_or(0.0, |style| -0.028 * f64::from(style.exterior_side));
    let frame_depth = [shift - 0.065, shift + 0.065];
    let glass_depth = [shift - 0.014, shift + 0.014];
    track.box_at(
        &mut frame,
        [0.0, length],
        frame_depth,
        [window_head - rail, window_head],
    );
    track.box_at(&mut frame, [0.0, length], frame_depth, [sill, sill + rail]);
    if let Some(style) = finish {
        if window_head - sill >= 0.8 {
            let transom = window_head - (0.35_f64).min((window_head - sill) / 4.0);
            track.box_at(
                &mut frame,
                [0.0, length],
                frame_depth,
                [transom - rail / 2.0, transom + rail / 2.0],
            );
        }
        let side = f64::from(style.exterior_side);
        let panel_depth = if side > 0.0 {
            [0.025, 0.175]
        } else {
            [-0.175, -0.025]
        };
        let backing = if side > 0.0 {
            [0.0, 0.107]
        } else {
            [-0.107, 0.0]
        };
        for [low, high] in [[0.0, sill], [window_head, height]] {
            track.box_at(&mut frame, [0.0, length], backing, [low, high]);
            let joint = 0.004_f64.min(panel / 16.0);
            for index in 0..count {
                let x = index as f64 * panel;
                track.box_at(
                    &mut spandrel,
                    [x + joint, x + panel - joint],
                    panel_depth,
                    [low + 0.004, high - 0.004],
                );
            }
        }
    } else {
        track.box_at(&mut spandrel, [0.0, length], [-0.055, 0.055], [0.0, sill]);
    }
    for index in 0..=count {
        let x = index as f64 * panel;
        track.box_at(
            &mut frame,
            [(x - rail / 2.0).max(0.0), (x + rail / 2.0).min(length)],
            frame_depth,
            [sill + rail, window_head - rail],
        );
        if index < count {
            track.box_at(
                &mut glass,
                [x + rail / 2.0, x + panel - rail / 2.0],
                glass_depth,
                [sill + rail, window_head - rail],
            );
        }
    }
    vec![spandrel, frame, glass]
}

fn parametric_opening(
    f: Frame,
    [a, b, c, d]: [f64; 4],
    kind: Kind,
    leaves: u8,
    thickness: f64,
) -> Vec<Part> {
    let mut frame = Part::new(if kind == Kind::Door {
        "door_frame"
    } else {
        "window_frame"
    });
    let mut panel = Part::new(if kind == Kind::Door { "door" } else { "glass" });
    let w = (b - a).min(d - c).mul_add(0.10, 0.0).min(0.045);
    let depth = (thickness * 0.45).clamp(0.024, 0.11);
    let y = [-depth / 2.0, depth / 2.0];
    frame.box_at(f, [a, a + w], y, [c, d - w]);
    frame.box_at(f, [b - w, b], y, [c, d - w]);
    frame.box_at(f, [a, b], y, [d - w, d]);
    let start = if kind == Kind::Window {
        frame.box_at(f, [a + w, b - w], y, [c, c + w]);
        c + w
    } else {
        c + 0.007
    };
    let count = if kind == Kind::Window {
        usize::from(b - a > 1.2) + 1
    } else {
        usize::from(leaves.clamp(1, 2))
    };
    let opening = (b - a - 2.0 * w) / count as f64;
    for i in 0..count {
        let x = a + w + opening * i as f64;
        let x_next = x + opening;
        let inset = if kind == Kind::Door { 0.005 } else { 0.0 };
        let pane_depth = if kind == Kind::Door { 0.018 } else { 0.004 };
        panel.box_at(
            f,
            [x + inset, x_next - inset],
            [-pane_depth, pane_depth],
            [start, d - w - 0.003],
        );
        if kind == Kind::Window && i > 0 {
            frame.box_at(f, [x - w / 2.0, x + w / 2.0], y, [start, d - w]);
        }
    }
    vec![frame, panel]
}

fn prism(
    material: &'static str,
    outline: &[P],
    holes: &[Vec<P>],
    lo: f64,
    hi: f64,
    project: impl Fn(P) -> P,
) -> Result<Part> {
    let mut vertices = Vec::new();
    let mut offsets = Vec::new();
    let mut loops = Vec::new();
    for (i, ring) in std::iter::once(outline)
        .chain(holes.iter().map(Vec::as_slice))
        .enumerate()
    {
        let mut points: Vec<_> = ring.iter().copied().map(&project).collect();
        if points.first() == points.last() {
            points.pop();
        }
        points.dedup();
        ensure!(
            points.len() >= 3 && points.iter().flatten().all(|p| p.is_finite()),
            "无效的闭合轮廓"
        );
        let signed_area: f64 = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(&a, &b)| cross(a, b))
            .sum();
        ensure!(signed_area.abs() > 1e-8, "轮廓面积为零");
        if (i == 0) != (signed_area > 0.0) {
            points.reverse();
        }
        if i != 0 {
            offsets.push(vertices.len() / 2);
        }
        vertices.extend(points.iter().flatten().copied());
        loops.push(points);
    }
    let triangles =
        earcutr::earcut(&vertices, &offsets, 2).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    ensure!(!triangles.is_empty(), "无法三角化轮廓");
    let vertex = |k: usize, z| [vertices[2 * k], vertices[2 * k + 1], z];
    let mut part = Part::new(material);
    for t in triangles.as_chunks::<3>().0 {
        let mut p = [vertex(t[0], hi), vertex(t[1], hi), vertex(t[2], hi)];
        if cross(
            sub([p[1][0], p[1][1]], [p[0][0], p[0][1]]),
            sub([p[2][0], p[2][1]], [p[0][0], p[0][1]]),
        ) < 0.0
        {
            p.swap(1, 2);
        }
        part.face(&p);
        part.face(&[
            [p[2][0], p[2][1], lo],
            [p[1][0], p[1][1], lo],
            [p[0][0], p[0][1], lo],
        ]);
    }
    for ring in loops {
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            part.face(&[
                [a[0], a[1], lo],
                [b[0], b[1], lo],
                [b[0], b[1], hi],
                [a[0], a[1], hi],
            ]);
        }
    }
    Ok(part)
}

fn stairs(s: &Stair, rise: f64, z: f64, project: impl Fn(P) -> P) -> Result<(Vec<Part>, u32)> {
    let count: u32 = s.runs.iter().map(|r| r.risers.min(201)).sum();
    ensure!(
        valid_size(rise) && count > 0 && count <= 200,
        "高差或梯级总数无效"
    );
    let mut part = Part::new("stair");
    let riser = rise / count as f64;
    let mut placed = 0;
    for (index, run) in s.runs.iter().enumerate() {
        let a = project(run.a);
        let delta = sub(project(run.b), a);
        let span = length(delta);
        ensure!(
            valid_size(span) && valid_size(run.width) && run.risers > 0,
            "梯段尺寸无效"
        );
        let f = Frame {
            a,
            u: mul(delta, 1.0 / span),
            z,
        };
        let tread = span / run.risers as f64;
        for j in 0..run.risers {
            let top = (placed + j + 1) as f64 * riser;
            part.box_at(
                f,
                [j as f64 * tread, (j + 1) as f64 * tread],
                [-run.width / 2.0, run.width / 2.0],
                [(top - riser - 0.13).max(0.0), top],
            );
        }
        placed += run.risers;
        for landing in s.landings.iter().filter(|l| l.after_run == index + 1) {
            ensure!(valid_size(landing.thickness), "平台厚度无效");
            let height = z + placed as f64 * riser;
            let p = prism(
                "stair",
                &landing.outline,
                &[],
                height - landing.thickness,
                height,
                &project,
            )?;
            part.i.extend(p.i.iter().map(|i| *i + part.v.len() as u32));
            part.v.extend(p.v);
        }
    }
    ensure!(
        s.landings
            .iter()
            .all(|l| l.after_run > 0 && l.after_run <= s.runs.len()),
        "平台对应的梯段编号无效"
    );
    Ok((vec![part], count))
}

fn load_families(plan: &Plan, root: &Path) -> Result<(Vec<Family>, std::path::PathBuf)> {
    let Some(file) = &plan.family_library else {
        return Ok((Vec::new(), root.into()));
    };
    let path = root.join(file);
    let families: Vec<Family> =
        serde_json::from_slice(&fs::read(&path).with_context(|| path.display().to_string())?)
            .with_context(|| format!("族库 {}", path.display()))?;
    let mut ids = HashSet::new();
    for family in &families {
        ensure!(
            !family.id.is_empty() && ids.insert(&family.id),
            "族 ID 为空或重复：{}",
            family.id
        );
        ensure!(
            family.leaves.is_none_or(|n| n == 1 || n == 2)
                && family.width.is_none_or(valid_size)
                && family.height.is_none_or(valid_size),
            "族 {} 尺寸或门扇数无效",
            family.id
        );
    }
    Ok((families, path.parent().unwrap_or(root).into()))
}

fn choose_family<'a>(o: &Opening, families: &'a [Family]) -> Result<Option<&'a Family>> {
    let compatible = |f: &Family| {
        f.kind == o.kind && (o.leaves.is_none() || f.leaves.is_none() || f.leaves == o.leaves)
    };
    if let Some(id) = &o.family {
        return families
            .iter()
            .find(|f| &f.id == id && compatible(f))
            .map(Some)
            .with_context(|| format!("{} 指定的族 {id} 不存在或类型不符", o.id));
    }
    let mut options = Vec::new();
    for f in families.iter().filter(|f| compatible(f)) {
        let tag_match = o
            .tag
            .as_ref()
            .is_some_and(|tag| f.tags.iter().any(|s| s.eq_ignore_ascii_case(tag)));
        if !tag_match && !f.tags.is_empty() {
            continue;
        }
        if !tag_match && f.leaves.is_some() && o.leaves.is_none() {
            continue;
        }
        let error = f.width.map_or(0.0, |w| (w - o.width).abs())
            + f.height.map_or(0.0, |h| (h - o.height).abs());
        if !tag_match && error > 0.15 {
            continue;
        }
        let generic = usize::from(f.width.is_none())
            + usize::from(f.height.is_none())
            + usize::from(f.leaves.is_none());
        options.push((!tag_match, generic, error, f));
    }
    options.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)));
    match options.as_slice() {
        [a, b, ..] if a.0 == b.0 && a.1 == b.1 && (a.2 - b.2).abs() < 1e-6 => Ok(None),
        [a, ..] => Ok(Some(a.3)),
        [] => Ok(None),
    }
}

pub(crate) fn load_asset(file: &Path) -> Result<Part> {
    Ok(parse_obj(&asset_obj(file)?, file, false)?.remove(0))
}

fn asset_obj(file: &Path) -> Result<String> {
    if file.extension().is_some_and(|ext| {
        ["fbx", "glb", "gltf"]
            .iter()
            .any(|kind| ext.eq_ignore_ascii_case(kind))
    }) {
        crate::asset_to_obj(file)
    } else {
        ensure!(
            file.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("obj")),
            "{}：网格支持 FBX、GLB、glTF 或 OBJ",
            file.display()
        );
        fs::read_to_string(file).with_context(|| format!("读取族几何 {}", file.display()))
    }
}

fn parse_obj(body: &str, file: &Path, family_materials: bool) -> Result<Vec<Part>> {
    let mut v = Vec::new();
    let mut parts = BTreeMap::new();
    let mut material = "door";
    for line in body.lines() {
        let mut words = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_whitespace();
        match words.next() {
            Some("v") => {
                let xyz: Vec<f64> = words
                    .take(3)
                    .map(str::parse)
                    .collect::<std::result::Result<_, _>>()?;
                ensure!(
                    xyz.len() == 3 && xyz.iter().all(|x| x.is_finite()),
                    "OBJ 顶点无效"
                );
                v.push([xyz[0], xyz[1], xyz[2]]);
            }
            Some("f") => {
                let mut face = Vec::new();
                for w in words {
                    let n: isize = w.split('/').next().unwrap_or_default().parse()?;
                    let i = if n < 0 { v.len() as isize + n } else { n - 1 };
                    ensure!(i >= 0 && (i as usize) < v.len(), "OBJ 面索引越界");
                    face.push(v[i as usize]);
                }
                ensure!(
                    (3..=4).contains(&face.len()),
                    "族 OBJ 请使用三角面或凸四边面"
                );
                parts
                    .entry(material)
                    .or_insert_with(|| Part::new(material))
                    .face(&face);
            }
            Some("usemtl") if family_materials => {
                material = match words.next() {
                    Some("glass") => "glass",
                    Some("door_leaf") => "door_leaf",
                    Some("door_frame") => "door_frame",
                    Some("door_hardware") => "door_hardware",
                    Some("window_frame") => "window_frame",
                    _ => "door",
                };
            }
            _ => {}
        }
    }
    ensure!(!parts.is_empty(), "没有可用的网格面：{}", file.display());
    Ok(parts.into_values().collect())
}

struct FamilyAsset {
    parts: Vec<Part>,
    min: V,
    max: V,
}

impl FamilyAsset {
    fn read(file: &Path) -> Result<Self> {
        let parts = parse_obj(&asset_obj(file)?, file, true)?;
        let endpoints: Vec<_> = parts
            .iter()
            .flat_map(|p| {
                let (min, max) = bounds(&p.v);
                [min, max]
            })
            .collect();
        let (min, max) = bounds(&endpoints);
        ensure!(
            max[0] - min[0] > 1e-6 && max[2] - min[2] > 1e-6,
            "门窗族必须沿 X 有宽度、沿 Z 有高度：{}",
            file.display()
        );
        Ok(Self { parts, min, max })
    }

    fn fit(&self, frame: Frame, [a, b, c, d]: [f64; 4], kind: Kind, flip: bool) -> Vec<Part> {
        let min = self.min;
        let max = self.max;
        let centre = (min[1] + max[1]) / 2.0;
        self.parts
            .iter()
            .map(|part| Part {
                material: if part.material == "door" && kind == Kind::Window {
                    "window_frame"
                } else {
                    part.material
                },
                v: part
                    .v
                    .iter()
                    .map(|p| {
                        let x = (p[0] - min[0]) / (max[0] - min[0]);
                        frame.at(
                            a + (b - a) * if flip { 1.0 - x } else { x },
                            (p[1] - centre) * if flip { -1.0 } else { 1.0 },
                            c + (d - c) * (p[2] - min[2]) / (max[2] - min[2]),
                        )
                    })
                    .collect(),
                i: part.i.clone(),
            })
            .collect()
    }
}

pub fn bounds(vertices: &[V]) -> (V, V) {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for p in vertices {
        for j in 0..3 {
            min[j] = min[j].min(p[j]);
            max[j] = max[j].max(p[j]);
        }
    }
    (min, max)
}
