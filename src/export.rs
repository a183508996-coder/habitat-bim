use crate::mesh::{Part, Scene, bounds};
use crate::model::V;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::fmt::Write;

pub const MATERIALS: [(&str, [f64; 4]); 17] = [
    ("wall", [0.85, 0.84, 0.79, 1.0]),
    ("exterior_wall", [0.73, 0.75, 0.76, 1.0]),
    ("slab", [0.58, 0.62, 0.65, 1.0]),
    ("column", [0.59, 0.68, 0.72, 1.0]),
    ("door", [0.64, 0.37, 0.19, 1.0]),
    ("door_frame", [0.32, 0.20, 0.13, 1.0]),
    ("window_frame", [0.25, 0.38, 0.44, 1.0]),
    ("glass", [0.43, 0.72, 0.82, 0.5]),
    ("door_leaf", [0.60, 0.58, 0.53, 1.0]),
    ("door_hardware", [0.33, 0.36, 0.39, 1.0]),
    ("facade_panel", [0.62, 0.65, 0.67, 1.0]),
    ("facade_frame", [0.075, 0.098, 0.115, 1.0]),
    ("facade_glass", [0.13, 0.24, 0.36, 0.72]),
    ("stair", [0.40, 0.57, 0.54, 1.0]),
    ("base_model", [0.68, 0.70, 0.72, 1.0]),
    ("equipment", [0.23, 0.55, 0.60, 1.0]),
    ("pipe", [0.72, 0.22, 0.15, 1.0]),
];

fn name(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || c.is_whitespace() || c == '#' {
                '_'
            } else {
                c
            }
        })
        .collect()
}

pub fn obj(scene: &Scene, material_file: Option<&str>) -> (String, String) {
    let mut out = String::from("# Habitat BIM · metre · Z up\n");
    if let Some(file) = material_file {
        let _ = writeln!(out, "mtllib {file}");
    }
    let mut mtl = String::new();
    for (id, [r, g, b, a]) in MATERIALS {
        let _ = writeln!(mtl, "newmtl {id}\nKd {r} {g} {b}\nd {a}\nillum 2\n");
    }
    let mut start = 1;
    for e in &scene.elements {
        let _ = writeln!(
            out,
            "o {}_{}_{}",
            name(&e.level),
            name(&e.kind),
            name(&e.id)
        );
        for p in &e.parts {
            if material_file.is_some() {
                let _ = writeln!(out, "usemtl {}", p.material);
            }
            if e.info["shape"] == "box" && p.v.len() == 24 {
                write_obj_box(&mut out, p, start);
                start += 8;
                continue;
            }
            for [x, y, z] in &p.v {
                let _ = writeln!(out, "v {x:.7} {y:.7} {z:.7}");
            }
            for t in p.i.as_chunks::<3>().0 {
                let _ = writeln!(
                    out,
                    "f {} {} {}",
                    t[0] as usize + start,
                    t[1] as usize + start,
                    t[2] as usize + start
                );
            }
            start += p.v.len();
        }
    }
    (out, mtl)
}

fn write_obj_box(out: &mut String, part: &Part, start: usize) {
    let mut corners = Vec::with_capacity(8);
    let mut faces = Vec::with_capacity(6);
    for face in part.v.as_chunks::<4>().0 {
        faces.push(face.map(|point| {
            if let Some(i) = corners.iter().position(|p| *p == point) {
                start + i
            } else {
                corners.push(point);
                start + corners.len() - 1
            }
        }));
    }
    debug_assert_eq!(corners.len(), 8);
    for [x, y, z] in corners {
        let _ = writeln!(out, "v {x:.7} {y:.7} {z:.7}");
    }
    for [a, b, c, d] in faces {
        let _ = writeln!(out, "f {a} {b} {c} {d}");
    }
}

pub fn glb(scene: &Scene) -> Result<Vec<u8>> {
    let mut glb = Buffer::default();
    let materials: Vec<_> = MATERIALS
        .iter()
        .map(|(name, color)| {
            let (metallic, roughness) = match *name {
                "facade_glass" => (0.2, 0.17),
                "facade_frame" | "door_hardware" => (0.35, 0.41),
                "facade_panel" => (0.04, 0.61),
                _ => (0.0, 0.75),
            };
            let mut mat = json!({"name":name,"pbrMetallicRoughness":{
            "baseColorFactor":color,"metallicFactor":metallic,"roughnessFactor":roughness}});
            if color[3] < 1.0 {
                mat["alphaMode"] = json!("BLEND");
                mat["doubleSided"] = json!(true);
            }
            mat
        })
        .collect();
    let mut nodes = Vec::new();
    let mut meshes = Vec::new();
    let mut roots = Vec::new();
    for floor in &scene.levels {
        let mut children = Vec::new();
        for e in scene.elements.iter().filter(|e| e.level == floor.id) {
            let mut primitives = Vec::new();
            for part in e.parts.iter().filter(|p| !p.i.is_empty()) {
                primitives.push(glb.primitive(part));
            }
            if primitives.is_empty() {
                continue;
            }
            let mesh = meshes.len();
            let name = format!("{} · {} · {}", e.level, e.id, e.label);
            meshes.push(json!({"name":name,"primitives":primitives}));
            children.push(nodes.len());
            nodes.push(json!({"name":name,"mesh":mesh,"extras":{
                "id":e.id,"level":e.level,"category":e.kind,"parameters":e.info
            }}));
        }
        roots.push(nodes.len());
        nodes.push(
            json!({"name":floor.label,"children":children,"extras":{"level":floor.id,
            "elevation_m":floor.elevation,"height_m":floor.height}}),
        );
        if nodes
            .last()
            .is_some_and(|n| n["children"].as_array().is_some_and(Vec::is_empty))
        {
            nodes
                .last_mut()
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove("children");
        }
    }
    let doc = json!({
        "asset":{"version":"2.0","generator":"Habitat BIM"},
        "scene":0, "scenes":[{"name":scene.name,"nodes":roots,"extras":{"plan_origin_m":scene.origin,"elevation_origin_m":scene.elevation_origin}}],
        "nodes":nodes,"meshes":meshes,"materials":materials,"bufferViews":glb.views,
        "accessors":glb.accessors,"buffers":[{"byteLength":glb.data.len()}],
    });
    let mut text = serde_json::to_vec(&doc)?;
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    while !glb.data.len().is_multiple_of(4) {
        glb.data.push(0);
    }
    let total = 28 + text.len() + glb.data.len();
    ensure!(u32::try_from(total).is_ok(), "GLB 超过 4 GB");
    let mut out = Vec::with_capacity(total);
    out.extend(b"glTF");
    for n in [2, total as u32, text.len() as u32, 0x4e4f_534a] {
        out.extend(n.to_le_bytes());
    }
    out.extend(text);
    out.extend((glb.data.len() as u32).to_le_bytes());
    out.extend(0x004e_4942_u32.to_le_bytes());
    out.extend(glb.data);
    Ok(out)
}

#[derive(Default)]
struct Buffer {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}
impl Buffer {
    fn view(&mut self, start: usize, target: u32) -> usize {
        let index = self.views.len();
        self.views.push(json!({"buffer":0,"byteOffset":start,"byteLength":self.data.len()-start,"target":target}));
        index
    }
    fn vectors(&mut self, vectors: &[V], with_bounds: bool) -> usize {
        let start = self.data.len();
        for v in vectors {
            for &n in v {
                self.data.extend((n as f32).to_le_bytes());
            }
        }
        let view = self.view(start, 34962);
        let mut access =
            json!({"bufferView":view,"componentType":5126,"count":vectors.len(),"type":"VEC3"});
        if with_bounds {
            let (min, max) = bounds(vectors);
            access["min"] = json!(min.map(|v| v as f32));
            access["max"] = json!(max.map(|v| v as f32));
        }
        self.accessors.push(access);
        self.accessors.len() - 1
    }
    fn primitive(&mut self, part: &Part) -> Value {
        let vertices: Vec<_> = part.v.iter().map(|&[x, y, z]| [x, z, -y]).collect();
        let mut normals = vec![[0.0; 3]; vertices.len()];
        for t in part.i.as_chunks::<3>().0 {
            let [a, b, c] = [
                vertices[t[0] as usize],
                vertices[t[1] as usize],
                vertices[t[2] as usize],
            ];
            let p = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let q = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let normal = [
                p[1] * q[2] - p[2] * q[1],
                p[2] * q[0] - p[0] * q[2],
                p[0] * q[1] - p[1] * q[0],
            ];
            for &i in t {
                for (k, n) in normal.iter().enumerate() {
                    normals[i as usize][k] += n;
                }
            }
        }
        for n in &mut normals {
            let size = n[0].hypot(n[1]).hypot(n[2]);
            if size > 1e-15 {
                *n = n.map(|x| x / size);
            } else {
                *n = [0.0, 1.0, 0.0];
            }
        }
        let pos = self.vectors(&vertices, true);
        let norm = self.vectors(&normals, false);
        let start = self.data.len();
        for index in &part.i {
            self.data.extend(index.to_le_bytes());
        }
        let view = self.view(start, 34963);
        let indices = self.accessors.len();
        self.accessors.push(
            json!({"bufferView":view,"componentType":5125,"count":part.i.len(),"type":"SCALAR"}),
        );
        let material = MATERIALS
            .iter()
            .position(|(name, _)| *name == part.material)
            .unwrap_or(0);
        json!({"attributes":{"POSITION":pos,"NORMAL":norm},"indices":indices,"material":material,"mode":4})
    }
}
