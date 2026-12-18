use crate::{cad, load, mesh, model::Kind};
use std::path::{Path, PathBuf};

fn demo() -> (crate::model::Plan, PathBuf) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let job = load(&path.join("drawings.json")).unwrap();
    (cad::import(job, &path).unwrap(), path)
}

#[test]
fn floor_alignment_preserves_plan_lengths_and_opening_widths() {
    let (plan, path) = demo();
    let scene = mesh::build(&plan, &path).unwrap();
    assert_eq!(scene.elements.len(), 53);
    assert!(scene.levels[1].grid_error.unwrap() < 0.00001);
    assert!((scene.levels[1].transform.sin + 1.0).abs() < 1e-8);
    assert_eq!(scene.levels[1].elevation, 3.3);
    let door = scene
        .elements
        .iter()
        .find(|e| e.kind == Kind::Door.name() && e.label == "D-180")
        .unwrap();
    assert_eq!(door.info["family"], "双扇门");
    assert_eq!(door.info["leaves"], 2);
    assert_eq!(door.info["width"], 1.8);
    let host = door.info["host"].as_str().unwrap();
    let w = scene
        .elements
        .iter()
        .find(|e| e.level == "F1" && e.id == host)
        .unwrap();
    assert_eq!(w.info["length"], 12.0);
    let p = &w.parts[0];
    assert!(
        !p.i.as_chunks::<3>().0.iter().any(|t| {
            let v: Vec<_> = t.iter().map(|&i| p.v[i as usize]).collect();
            let (min, max) = mesh::bounds(&v);
            min[0] < 6.25
                && max[0] > 6.25
                && min[2] < 1.0
                && max[2] > 1.0
                && (max[1] - min[1]).abs() < 0.0001
        }),
        "door location has to be a real wall opening"
    );
}

#[test]
fn editing_assumed_height_moves_upper_level_and_stairs_without_changing_xy() {
    let (mut plan, path) = demo();
    let baseline = mesh::build(&plan, &path).unwrap();
    plan.levels[0].height = Some(3.6);
    let update = mesh::build(&plan, &path).unwrap();
    assert_eq!(update.levels[1].elevation, 3.6);
    assert_eq!(
        update
            .elements
            .iter()
            .find(|e| e.kind == "stair")
            .unwrap()
            .info["rise"],
        3.6
    );
    for (a, b) in baseline
        .elements
        .iter()
        .zip(update.elements.iter())
        .filter(|(a, _)| a.kind == "wall")
    {
        assert_eq!(a.info["a"], b.info["a"]);
        assert_eq!(a.info["b"], b.info["b"]);
        assert_eq!(a.info["length"], b.info["length"]);
    }
}

#[test]
fn equipment_ports_define_pipe_endpoints_after_drawing_transform() {
    let (mut plan, path) = demo();
    plan.layout = load(&path.join("equipment-layout.json")).unwrap();
    let moved = &mut plan.layout.equipment[1];
    moved.level = "F2".into();
    moved.coordinate_space = crate::mep::CoordinateSpace::Drawing;
    moved.at = [42.0, 19.3, 0.0];
    moved.rotation_deg = 90.0;
    let scene = mesh::build(&plan, &path).unwrap();
    let eq = scene.elements.iter().find(|e| e.id == "EQ-02").unwrap();
    let connection = scene.elements.iter().find(|e| e.id == "P-01").unwrap();
    let route = connection.info["path"].as_array().unwrap();
    assert_eq!(route.last(), Some(&eq.info["ports"]["in"]));
    let expected = [6.14, 2.0, 3.65];
    for (i, v) in expected.iter().enumerate() {
        assert!((route.last().unwrap()[i].as_f64().unwrap() - v).abs() < 1e-8);
    }
    assert!(!connection.parts[0].i.is_empty());
    if let crate::mep::Endpoint::Port { port, .. } = &mut plan.layout.pipes[0].to {
        *port = "missing".into();
    }
    assert!(
        mesh::build(&plan, &path)
            .err()
            .unwrap()
            .to_string()
            .contains("missing")
    );
}

#[test]
fn exterior_components_follow_levels_and_slab_keeps_its_opening() {
    let (mut plan, root) = demo();
    let wall_id = plan.levels[1].walls[0].id.clone();
    plan.levels[1].walls[0].exterior = true;
    let position = plan.levels[1].walls[0].a;
    let endpoint = plan.levels[1].walls[0].b;
    plan.levels[1]
        .curtain_walls
        .push(crate::model::CurtainWall {
            id: "CW-TEST".into(),
            a: position,
            b: endpoint,
            height: None,
            sill: 0.25,
            panel_width: 1.5,
            source: "图纸测试线".into(),
            arc: None,
        });
    plan.levels[0].height = Some(4.2);
    let scene = mesh::build(&plan, &root).unwrap();
    let wall = scene
        .elements
        .iter()
        .find(|e| e.level == "F2" && e.id == wall_id)
        .unwrap();
    assert_eq!(wall.kind, "exterior_wall");
    let curtain = scene.elements.iter().find(|e| e.id == "CW-TEST").unwrap();
    assert_eq!(curtain.info["panels"], 8);
    assert!(
        curtain
            .parts
            .iter()
            .any(|p| p.material == "glass" && !p.i.is_empty())
    );
    let (lo, hi) = mesh::bounds(&curtain.parts[1].v);
    assert!(lo[2] >= 4.2 && (hi[2] - 7.5).abs() < 1e-9);
    let slab = scene
        .elements
        .iter()
        .find(|e| e.level == "F2" && e.kind == "slab")
        .unwrap();
    assert_eq!(slab.info["openings"], 1);
    let area = 12.24 * 8.24 - 1.7 * 4.9;
    assert!((slab.info["area"].as_f64().unwrap() - area).abs() < 1e-8);
}

#[test]
fn curtain_glass_and_frames_follow_a_cad_arc_across_floor_alignment() {
    let (mut plan, root) = demo();
    let center = plan.levels[1].walls[0].a;
    let radius = 2.8;
    let sweep = -std::f64::consts::FRAC_PI_2;
    plan.levels[1]
        .curtain_walls
        .push(crate::model::CurtainWall {
            id: "CW-ARC".into(),
            a: [center[0] + radius, center[1]],
            b: [center[0], center[1] - radius],
            height: None,
            sill: 0.25,
            panel_width: 1.35,
            source: "CAD ARC".into(),
            arc: Some(crate::model::CurtainArc { center, sweep }),
        });
    let scene = mesh::build(&plan, &root).unwrap();
    let aligned = scene.levels[1].transform.apply(center);
    let center = [aligned[0] - scene.origin[0], aligned[1] - scene.origin[1]];
    let curtain = scene.elements.iter().find(|e| e.id == "CW-ARC").unwrap();
    assert!((curtain.info["length"].as_f64().unwrap() - radius * sweep.abs()).abs() < 1e-8);
    assert!((curtain.info["radius"].as_f64().unwrap() - radius).abs() < 1e-8);
    assert_eq!(curtain.info["sweep_deg"], 90.0);
    assert_eq!(curtain.info["panels"], 4);
    let radial_distance = |v: &[f64; 3]| (v[0] - center[0]).hypot(v[1] - center[1]);
    let frame = curtain
        .parts
        .iter()
        .find(|p| p.material == "window_frame")
        .unwrap();
    for xy in [
        [0.0, -radius],
        [-radius, 0.0],
        [-radius / 2.0_f64.sqrt(); 2],
    ] {
        assert!(
            frame
                .v
                .iter()
                .any(|v| { (v[0] - center[0] - xy[0]).hypot(v[1] - center[1] - xy[1]) < 0.13 })
        );
    }
    let glass = curtain
        .parts
        .iter()
        .find(|p| p.material == "glass")
        .unwrap();
    assert!(glass.v.len() > 4 * 24);
    assert!(
        glass
            .v
            .iter()
            .all(|v| ((radial_distance(v) - radius).abs() - 0.014).abs() < 1e-8)
    );
}

#[test]
fn dxf_facade_example_imports_the_full_arc_and_adjacent_runs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let plan = cad::import(load(&root.join("facade-drawings.json")).unwrap(), &root).unwrap();
    let [first, curved, last] = plan.levels[0].curtain_walls.as_slice() else {
        panic!("expected a curved curtain wall between two straight runs");
    };
    assert!(first.arc.is_none() && last.arc.is_none());
    let arc = curved.arc.unwrap();
    assert!(crate::model::length(crate::model::sub(arc.center, [2.8, 2.8])) < 1e-9);
    assert!((arc.sweep - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert!(crate::model::length(crate::model::sub(first.a, curved.a)) < 1e-9);
    assert!(crate::model::length(crate::model::sub(last.a, curved.b)) < 1e-9);
    let scene = mesh::build(&plan, &root).unwrap();
    assert!(scene.warnings.is_empty());
    assert!(scene.elements.iter().any(|e| e.kind == "slab"));
}
