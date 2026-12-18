use crate::model::*;
use anyhow::{Context, Result, ensure};
use encoding_rs::GBK;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

#[derive(Clone, Copy)]
struct Extents {
    lo: V,
    hi: V,
}
impl Extents {
    fn read(row: &[&str], i: usize, scale: f64) -> Option<Self> {
        let lo = vector(row, i, scale)?;
        let hi = vector(row, i + 3, scale)?;
        (0..3).all(|i| lo[i] <= hi[i]).then_some(Self { lo, hi })
    }
    fn centre(self) -> P {
        [
            (self.lo[0] + self.hi[0]) / 2.0,
            (self.lo[1] + self.hi[1]) / 2.0,
        ]
    }
    fn span(self, i: usize) -> f64 {
        self.hi[i] - self.lo[i]
    }
    fn footprint(self) -> Vec<P> {
        vec![
            [self.lo[0], self.lo[1]],
            [self.hi[0], self.lo[1]],
            [self.hi[0], self.hi[1]],
            [self.lo[0], self.hi[1]],
        ]
    }
}

fn vector(row: &[&str], i: usize, scale: f64) -> Option<V> {
    let p = [
        row.get(i)?.parse::<f64>().ok()? * scale,
        row.get(i + 1)?.parse::<f64>().ok()? * scale,
        row.get(i + 2)?.parse::<f64>().ok()? * scale,
    ];
    p.iter().all(|n| n.is_finite()).then_some(p)
}

struct Platform {
    id: String,
    bbox: Extents,
    outline: Vec<P>,
    thickness: f64,
    z: f64,
}

pub fn populate(
    level: &mut Level,
    path: &Path,
    scale: f64,
    door_height: f64,
    window_height: f64,
) -> Result<()> {
    let bytes = fs::read(path).with_context(|| path.display().to_string())?;
    let decoded = std::str::from_utf8(&bytes)
        .map(std::borrow::Cow::Borrowed)
        .unwrap_or_else(|_| GBK.decode_without_bom_handling(&bytes).0);
    ensure!(
        decoded.lines().next() == Some("HABITAT-TCH-1") && decoded.lines().last() == Some("END"),
        "天正对象记录不完整，请重新执行 extract-tch"
    );
    let rows: Vec<Vec<_>> = decoded
        .lines()
        .skip(1)
        .map(|line| line.split('|').collect())
        .collect();
    let mut measurements = HashMap::new();
    let mut opening_rows = Vec::new();
    let mut runs = Vec::new();
    let mut platforms = Vec::new();
    let mut columns = 0;
    let mut labels = 0;
    let mut blank_slabs = Vec::new();
    for row in &rows {
        if row.len() < 2 {
            continue;
        }
        let id = format!("TCH-{}", row[1]);
        if row[0] == "OPENING_3D" {
            if let Some(bbox) = Extents::read(row, 2, scale) {
                measurements.insert(row[1], bbox);
            }
            continue;
        }
        if row[0] == "ERROR" {
            level.warnings.push(format!("{id} 无法从天正读取"));
            continue;
        }
        let Some(bbox) = Extents::read(row, 3, scale) else {
            continue;
        };
        match row[0] {
            "TCH_WALL" => {
                let wall = vector(row, 9, scale)
                    .zip(vector(row, 12, scale))
                    .and_then(|(a, b)| {
                        let angle = row.get(15)?.parse::<f64>().ok()?;
                        let delta = sub([b[0], b[1]], [a[0], a[1]]);
                        let span = length(delta);
                        if span < 0.02 || (a[2] - b[2]).abs() > 0.01 || angle.abs() > 1e-7 {
                            return None;
                        }
                        let dir = mul(delta, 1.0 / span);
                        let center = bbox.centre();
                        let normal_axis = if dir[0].abs() < 1e-6 {
                            0
                        } else if dir[1].abs() < 1e-6 {
                            1
                        } else {
                            return None;
                        };
                        let thickness = bbox.span(normal_axis);
                        if !(0.035..=2.0).contains(&thickness) {
                            return None;
                        }
                        let offset = cross(dir, sub(center, [a[0], a[1]]));
                        Some(Wall {
                            id: id.clone(),
                            a: [a[0], a[1]],
                            b: [b[0], b[1]],
                            thickness,
                            height: None,
                            offset,
                            base: a[2],
                            exterior: false,
                        })
                    });
                if let Some(wall) = wall {
                    level.walls.push(wall);
                } else {
                    level
                        .warnings
                        .push(format!("{id} 墙轮廓无法从当前测量确认，待复核"));
                }
            }
            "TCH_OPENING" => opening_rows.push(row),
            "TCH_LINESTAIR" => runs.push((id, bbox)),
            "TCH_RECTSTAIR" => level
                .warnings
                .push(format!("{id} 楼梯平面符号需要核对梯段，尚未据此生成梯级")),
            "TCH_SLAB" => {
                let lohi = row
                    .get(9)
                    .and_then(|x| x.parse::<f64>().ok())
                    .zip(row.get(10).and_then(|x| x.parse::<f64>().ok()));
                let outline: Vec<_> = (11..row.len())
                    .step_by(3)
                    .filter_map(|i| vector(row, i, scale))
                    .map(|[x, y, _]| [x, y])
                    .collect();
                if let Some((z, depth)) = lohi
                    && outline.len() >= 3
                    && (0.05..=2.0).contains(&(depth.abs() * scale))
                {
                    let z = z * scale;
                    let depth = depth.abs() * scale;
                    if row[2].eq_ignore_ascii_case("STAIR") && z > 0.05 {
                        platforms.push(Platform {
                            id,
                            bbox,
                            z,
                            outline,
                            thickness: depth,
                        });
                    } else if z.abs() <= 0.05 {
                        level.slabs.push(Slab {
                            id,
                            outline,
                            holes: vec![],
                            source: None,
                            thickness: depth,
                        });
                    } else {
                        blank_slabs.push(id);
                    }
                } else {
                    blank_slabs.push(id);
                }
            }
            "TCH_COLUMN" if bbox.span(0).min(bbox.span(1)) > 0.04 => {
                columns += 1;
                level.columns.push(Column {
                    id,
                    outline: bbox.footprint(),
                    height: None,
                });
            }
            "TCH_AXIS_LABEL" => labels += 1,
            "LINE"
                if ["AXIS", "GRID", "BIM-GRID"]
                    .iter()
                    .any(|a| row[2].eq_ignore_ascii_case(a))
                    || row[2].starts_with("BIM-GRID-") =>
            {
                if let Some((a, b)) = vector(row, 9, scale).zip(vector(row, 12, scale)) {
                    level.grids.push(Axis {
                        name: row[2].strip_prefix("BIM-GRID-").unwrap_or("").into(),
                        a: [a[0], a[1]],
                        b: [b[0], b[1]],
                    });
                }
            }
            _ => {}
        }
    }
    ensure!(!level.walls.is_empty(), "天正对象记录没有可建模的直墙");
    let cut_count = opening_rows.len();
    for row in opening_rows {
        let id = format!("TCH-{}", row[1]);
        let candidate = measurements
            .get(row[1])
            .and_then(|bbox| opening(&level.walls, &id, row, *bbox, door_height, window_height))
            .or_else(|| {
                Extents::read(row, 3, scale).and_then(|bbox| {
                    opening(&level.walls, &id, row, bbox, door_height, window_height)
                })
            });
        if let Some(opening) = candidate {
            level.openings.push(opening);
        } else {
            level
                .warnings
                .push(format!("{id} 无法唯一确定门窗洞口或宿主墙，待复核"));
        }
    }
    if cut_count > 0 {
        level.warnings.push("门窗平面位置、净宽和窗台标高来自天正三维视向测量。洞口高度采用项目默认值，可按门窗表覆盖。".into());
    }
    if columns > 0 {
        level.warnings.push(format!(
            "{columns} 根柱使用源轮廓的矩形包络，异形柱请复核。"
        ));
    }
    if labels > 0 && level.grids.iter().all(|a| a.name.is_empty()) {
        level.warnings.push(
            "天正轴号组没有输出可配对的轴号。叠层请填写共名控制点或核实图纸共用坐标。".into(),
        );
    }
    if !blank_slabs.is_empty() {
        level.warnings.push(format!(
            "未建模的额外标高或异形楼板：{}",
            blank_slabs.join("、")
        ));
    }
    place_stairs(level, &runs, platforms);
    Ok(())
}

fn opening(
    walls: &[Wall],
    id: &str,
    row: &[&str],
    bbox: Extents,
    door_h: f64,
    window_h: f64,
) -> Option<Opening> {
    let kind = match *row.get(9)? {
        "0" => Kind::Door,
        "1" => Kind::Window,
        "2" => Kind::Void,
        _ => return None,
    };
    let center = bbox.centre();
    let mut owners = Vec::new();
    for w in walls {
        let delta = sub(w.b, w.a);
        let span = length(delta);
        let u = mul(delta, 1.0 / span);
        let width = bbox.span(0) * u[0].abs() + bbox.span(1) * u[1].abs();
        let perpendicular = bbox.span(0) * u[1].abs() + bbox.span(1) * u[0].abs();
        if !(0.15..=15.0).contains(&width) || perpendicular > 0.045 {
            continue;
        }
        let p = sub(center, w.a);
        let t = dot(p, u);
        if t - width / 2.0 < -0.04 || t + width / 2.0 > span + 0.04 {
            continue;
        }
        let deviation = (cross(u, p) - w.offset).abs();
        if deviation > w.thickness / 2.0 + 0.02 {
            continue;
        }
        owners.push((deviation, w, u, width));
    }
    owners.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (deviation, w, direction, width) = *owners.first()?;
    if owners.get(1).is_some_and(|b| b.0 - deviation < 0.012) {
        return None;
    }
    let height = if bbox.span(2) > 0.2 {
        bbox.span(2)
    } else if kind == Kind::Window {
        window_h
    } else {
        door_h
    };
    let tag = row
        .get(11)
        .filter(|v| !v.is_empty())
        .map(|s| (*s).to_owned());
    let leaves = row
        .get(12)
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|n| *n == 1 || *n == 2);
    Some(Opening {
        id: id.into(),
        kind,
        at: center,
        width,
        height,
        sill: (bbox.lo[2] - w.base).max(0.0),
        wall: Some(w.id.clone()),
        leaves,
        tag,
        family: None,
        direction: Some(direction),
    })
}

fn place_stairs(level: &mut Level, runs: &[(String, Extents)], platforms: Vec<Platform>) {
    let mut used = HashSet::new();
    for platform in platforms {
        let mut matches = Vec::new();
        for (id, extents) in runs {
            let long = usize::from(extents.span(1) > extents.span(0));
            let wide = 1 - long;
            let span = extents.span(long);
            let width = extents.span(wide);
            if !((0.5..=4.0).contains(&width) && span > width * 1.2) {
                continue;
            }
            let mid = extents.centre();
            let mut a = mid;
            let mut b = mid;
            a[long] = extents.lo[long];
            b[long] = extents.hi[long];
            let at_landing = |p: P| {
                (0..2).all(|i| {
                    p[i] >= platform.bbox.lo[i] - 0.05 && p[i] <= platform.bbox.hi[i] + 0.05
                })
            };
            let lower = (extents.hi[2] - platform.z).abs() < 0.05;
            let upper = (extents.lo[2] - platform.z).abs() < 0.05;
            if !(lower || upper) || at_landing(a) == at_landing(b) {
                continue;
            }
            if at_landing(a) == lower {
                std::mem::swap(&mut a, &mut b);
            }
            let risers = (span / 0.285).round().clamp(2.0, 40.0) as u32;
            matches.push((
                lower,
                id,
                Run {
                    a,
                    b,
                    width,
                    risers,
                },
            ));
        }
        if matches.len() == 2
            && matches[0].0 != matches[1].0
            && !matches.iter().any(|(_, id, _)| used.contains(*id))
        {
            matches.sort_by_key(|(lower, _, _)| !lower);
            used.extend(matches.iter().map(|(_, id, _)| (*id).clone()));
            level.warnings.push(format!(
                "{} 梯段方向按原图平台定位，梯级数量按踏步宽估算。",
                platform.id
            ));
            level.stairs.push(Stair {
                id: platform.id,
                rise: None,
                to: None,
                runs: matches.into_iter().map(|(_, _, run)| run).collect(),
                landings: vec![Landing {
                    after_run: 1,
                    outline: platform.outline,
                    thickness: platform.thickness,
                }],
            });
        }
    }
    for (id, _) in runs.iter().filter(|(id, _)| !used.contains(id)) {
        level
            .warnings
            .push(format!("{id} 梯段缺少可唯一配对的平台，待复核"));
    }
}
