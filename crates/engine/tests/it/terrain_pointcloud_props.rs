use cadcraft_doc::{EntityKind, Face3d, LwPolyline, Point as DocPoint, Polyline3d};
use cadcraft_engine::{Input, Session};
use cadcraft_geom::{PolyVertex, Vec2, Vec3};
use serde_json::json;

#[test]
fn properties_set_edits_point_and_polyline_vertices() {
    let mut s = Session::new();
    let pt_h = s.add_entity(EntityKind::Point(DocPoint { p: Vec3::new(1.0, 2.0, 3.0), angle: 0.0 })).unwrap();
    let lw_h = s
        .add_entity(EntityKind::LwPolyline(LwPolyline {
            vertices: vec![PolyVertex::new(Vec2::new(0.0, 0.0)), PolyVertex::new(Vec2::new(10.0, 0.0))],
            closed: false,
            const_width: 0.0,
            elevation: 0.0,
            plinegen: false,
        }))
        .unwrap();
    let p3d_h = s
        .add_entity(EntityKind::Polyline3d(Polyline3d {
            points: vec![Vec3::new(0.0, 0.0, 1.0), Vec3::new(5.0, 5.0, 2.0)],
            closed: false,
        }))
        .unwrap();

    // Edit Point X/Y/Z
    let r = s
        .execute("properties.set", &json!({ "handles": [pt_h.hex()], "positionX": 11.0, "positionY": 22.0, "positionZ": 33.0 }))
        .unwrap();
    assert_eq!(r["changed"], 1);
    assert!(r["ignored"].as_array().unwrap().is_empty());
    let EntityKind::Point(pt) = &s.doc().unwrap().entity(pt_h).unwrap().kind else { panic!() };
    assert_eq!(pt.p, Vec3::new(11.0, 22.0, 33.0));

    // Edit LwPolyline vertex 1 and elevation
    let r = s
        .execute("properties.set", &json!({ "handles": [lw_h.hex()], "elevation": 4.5, "vertexIndex": 1, "vertexX": 12.0, "vertexY": 8.0 }))
        .unwrap();
    assert_eq!(r["changed"], 1);
    assert!(r["ignored"].as_array().unwrap().is_empty());
    let EntityKind::LwPolyline(lw) = &s.doc().unwrap().entity(lw_h).unwrap().kind else { panic!() };
    assert_eq!(lw.elevation, 4.5);
    assert_eq!(lw.vertices[1].p, Vec2::new(12.0, 8.0));

    // Edit Polyline3d vertex 1 and closed
    let r = s
        .execute("properties.set", &json!({ "handles": [p3d_h.hex()], "closed": true, "vertexIndex": 1, "vertexX": 7.0, "vertexY": 8.0, "vertexZ": 9.5 }))
        .unwrap();
    assert_eq!(r["changed"], 1);
    assert!(r["ignored"].as_array().unwrap().is_empty());
    let EntityKind::Polyline3d(p3d) = &s.doc().unwrap().entity(p3d_h).unwrap().kind else { panic!() };
    assert!(p3d.closed);
    assert_eq!(p3d.points[1], Vec3::new(7.0, 8.0, 9.5));
}

#[test]
fn pointcloud_and_mnt_workflow_end_to_end() {
    let mut s = Session::new();
    let cloud_data = "X,Y,Z\n0,0,10\n10,0,12\n10,10,14\n0,10,12\n0.1,0.1,10.05\n";
    let imp = s.execute("pcimport", &json!({ "data": cloud_data, "layer": "CLOUD" })).unwrap();
    assert_eq!(imp["imported"], 5);

    let stats = s.execute("pcstats", &json!({})).unwrap();
    assert_eq!(stats["count"], 5);

    // Filter out near-duplicate (0.1, 0.1, 10.05) using voxelSize 1.0
    let filt = s.execute("pcfilter", &json!({ "voxelSize": 1.0 })).unwrap();
    assert_eq!(filt["before"], 5);
    assert_eq!(filt["after"], 4);

    let exp = s.execute("pcexport", &json!({ "header": false })).unwrap();
    assert_eq!(exp["count"], 4);

    // Build MNT from remaining 4 POINTs
    let mnt = s.execute("mnt", &json!({})).unwrap();
    assert_eq!(mnt["triangles"], 2);

    // Query elevation at center (5, 5) -> Z should be 12.0
    let elev = s.execute("mntelevation", &json!({ "point": [5.0, 5.0] })).unwrap();
    assert_eq!(elev["found"], true);
    assert!((elev["z"].as_f64().unwrap() - 12.0).abs() < 1e-6);

    // Surface stats & volume against datum 10.0
    let mstats = s.execute("mntstats", &json!({})).unwrap();
    assert!((mstats["area2d"].as_f64().unwrap() - 100.0).abs() < 1e-6);
    let vol = s.execute("mntvolume", &json!({ "datum": 10.0 })).unwrap();
    assert!((vol["cutVolume"].as_f64().unwrap() - 200.0).abs() < 1e-6);
    assert!(vol["fillVolume"].as_f64().unwrap().abs() < 1e-6);

    // Profile along diagonal
    let prof = s.execute("mntprofile", &json!({ "points": [[0.0, 0.0], [10.0, 10.0]], "step": 2.5 })).unwrap();
    assert!(prof["samples"].as_array().unwrap().len() >= 5);

    // Export MNT as OBJ
    let obj = s.execute("mntexport", &json!({ "format": "obj" })).unwrap();
    assert_eq!(obj["triangles"], 2);
    assert!(obj["text"].as_str().unwrap().contains("f 1 2 3"));
}

#[test]
fn mnt_builds_from_selected_points_and_polylines() {
    let mut s = Session::new();
    s.settings.pickfirst = true;
    let point = s
        .add_entity(EntityKind::Point(DocPoint { p: Vec3::new(0.0, 0.0, 1.0), angle: 0.0 }))
        .unwrap();
    let lw = s
        .add_entity(EntityKind::LwPolyline(LwPolyline {
            vertices: vec![PolyVertex::new(Vec2::new(10.0, 0.0)), PolyVertex::new(Vec2::new(10.0, 10.0))],
            closed: false,
            const_width: 0.0,
            elevation: 2.0,
            plinegen: false,
        }))
        .unwrap();
    let p3d = s
        .add_entity(EntityKind::Polyline3d(Polyline3d {
            points: vec![Vec3::new(0.0, 10.0, 3.0), Vec3::new(5.0, 5.0, 4.0)],
            closed: false,
        }))
        .unwrap();
    s.set_selection(vec![point, lw, p3d]);

    s.cmdline("mnt").unwrap();

    assert!(s.running.is_none(), "{}", s.prompt_text());
    let faces = s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Face3d(_))).count();
    assert!(faces >= 3, "{faces} faces from five XYZ vertices");
    let elevation = s.execute("mntelevation", &json!({ "point": [5.0, 5.0] })).unwrap();
    assert_eq!(elevation["found"], true);
    assert!((elevation["z"].as_f64().unwrap() - 4.0).abs() < 1e-9);
}

#[test]
fn triangular_and_quadrilateral_face_vertices_remain_editable() {
    let mut s = Session::new();
    let triangular = s
        .add_entity(EntityKind::Face3d(Face3d {
            corners: [
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::new(0.0, 10.0, 10.0),
                Vec3::new(0.0, 10.0, 10.0),
            ],
            hidden_edges: 0,
        }))
        .unwrap();
    assert_eq!(s.doc().unwrap().entity(triangular).unwrap().kind.grips().len(), 3);

    let changed = s
        .execute(
            "properties.set",
            &json!({ "handles": [triangular.hex()], "vertexIndex": 2, "vertexX": 2.0, "vertexY": 3.0, "vertexZ": 4.0 }),
        )
        .unwrap();
    assert_eq!(changed["changed"], 1);
    s.execute("grip.stretch", &json!({ "handle": triangular.hex(), "index": 2, "to": [5.0, 6.0] })).unwrap();
    let EntityKind::Face3d(face) = &s.doc().unwrap().entity(triangular).unwrap().kind else { panic!() };
    assert_eq!(face.corners[2], Vec3::new(5.0, 6.0, 4.0));
    assert_eq!(face.corners[3], face.corners[2]);
    assert_eq!(face.corners.len(), 4);

    let quadrilateral = s
        .add_entity(EntityKind::Face3d(Face3d {
            corners: [
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::new(10.0, 10.0, 1.0),
                Vec3::new(0.0, 10.0, 2.0),
            ],
            hidden_edges: 0,
        }))
        .unwrap();
    let changed = s
        .execute(
            "properties.set",
            &json!({ "handles": [quadrilateral.hex()], "vertexIndex": 3, "vertexX": 1.0, "vertexY": 2.0, "vertexZ": 3.0 }),
        )
        .unwrap();
    assert_eq!(changed["changed"], 1);
    let EntityKind::Face3d(face) = &s.doc().unwrap().entity(quadrilateral).unwrap().kind else { panic!() };
    assert_eq!(face.corners[3], Vec3::new(1.0, 2.0, 3.0));
}

#[test]
fn pointcloud_commands_accept_command_line_parameters() {
    let temp = crate::temp_dir::TempDir::new("pointcloud-command-line");
    let input = temp.file("cloud.csv", "X,Y,Z\n0,0,10\n10,0,12\n10,10,14\n0,10,12\n");
    let output = temp.path_str("cloud.xyz");
    let mut s = Session::new();
    s.settings.pickfirst = true;

    s.cmdline("pcimport").unwrap();
    assert!(s.prompt_text().contains("file path"), "{}", s.prompt_text());
    s.cmdline(&input).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Point(_))).count(), 4);

    let handles: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    s.set_selection(handles);
    s.cmdline("pcexport").unwrap();
    assert!(s.prompt_text().contains("Export format"), "{}", s.prompt_text());
    s.cmdline("XYZ").unwrap();
    s.cmdline(&output).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let exported = std::fs::read_to_string(&output).unwrap();
    assert_eq!(exported.lines().count(), 4);
    assert!(exported.lines().all(|line| line.split_whitespace().count() == 3));

    let handles: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    s.set_selection(handles);
    s.cmdline("pcfilter").unwrap();
    s.cmdline("Z minimum").unwrap();
    assert!(s.prompt_text().contains("Minimum Z"), "{}", s.prompt_text());
    s.cmdline("11").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Point(_))).count(), 3);

    let handles: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    s.set_selection(handles);
    s.cmdline("pcstats").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
}

#[test]
fn mnt_commands_accept_command_line_parameters() {
    let temp = crate::temp_dir::TempDir::new("mnt-command-line");
    let input = temp.file("terrain.csv", "X,Y,Z\n0,0,10\n10,0,12\n10,10,14\n0,10,12\n");
    let output = temp.path_str("terrain.csv");
    let mut s = Session::new();
    s.settings.pickfirst = true;

    s.cmdline("mntimport").unwrap();
    s.cmdline(&input).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Face3d(_))).count(), 2);

    s.cmdline("mntstats").unwrap();
    s.cmdline("mntelevation").unwrap();
    s.cmdline("5,5").unwrap();
    s.input(Input::Cancel).unwrap();
    s.cmdline("mntvolume").unwrap();
    s.cmdline("10").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());

    s.cmdline("mntcontours").unwrap();
    s.cmdline("2").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Polyline3d(_))));

    s.set_selection(Vec::new());
    s.cmdline("mntprofile").unwrap();
    s.cmdline("0,0").unwrap();
    s.cmdline("10,10").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("2.5").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());

    s.cmdline("mntexport").unwrap();
    s.cmdline("CSV").unwrap();
    s.cmdline(&output).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(std::fs::read_to_string(&output).unwrap().contains("ax,ay,az"));

    s.set_selection(Vec::new());
    s.cmdline("mntboundary").unwrap();
    s.cmdline("0,0").unwrap();
    s.cmdline("10,0").unwrap();
    s.cmdline("10,10").unwrap();
    s.cmdline("0,10").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Face3d(_))));
}

fn install_las_reader() {
    cadcraft_engine::cmd::pointcloud::set_las_reader(|bytes, stride, max_points| {
        cadcraft_io::pointcloud::read_las(bytes, stride, max_points).map_err(|e| e.to_string())
    });
}

fn cloud_bytes(compressed: bool) -> Vec<u8> {
    let mut builder = las::Builder::from((1, 4));
    builder.point_format = las::point::Format::new(if compressed { 0x80 } else { 0 }).unwrap();
    let header = builder.into_header().unwrap();
    let mut writer = las::Writer::new(std::io::Cursor::new(Vec::new()), header).unwrap();
    for (x, y, z) in [(0.0, 0.0, 10.0), (10.0, 0.0, 12.0), (10.0, 10.0, 14.0), (0.0, 10.0, 12.0)] {
        writer.write_point(las::Point { x, y, z, ..Default::default() }).unwrap();
    }
    writer.into_inner().unwrap().into_inner()
}

#[test]
fn las_laz_import_feeds_point_cloud_and_terrain_commands() {
    install_las_reader();
    let temp = crate::temp_dir::TempDir::new("pointcloud-las-laz");
    let las = temp.file("cloud.las", cloud_bytes(false));
    let laz = temp.file("cloud.laz", cloud_bytes(true));

    let mut session = Session::new();
    let imported = session.execute("pcimport", &json!({ "path": las })).unwrap();
    assert_eq!(imported["parsed"], 4);
    assert_eq!(imported["imported"], 4);
    let mnt = session.execute("mnt", &json!({})).unwrap();
    assert_eq!(mnt["triangles"], 2);
    assert_eq!(session.execute("mntelevation", &json!({ "point": [5.0, 5.0] })).unwrap()["found"], true);

    let mut compressed = Session::new();
    let imported = compressed.execute("pcimport", &json!({ "path": laz })).unwrap();
    assert_eq!(imported["parsed"], 4);
    assert_eq!(imported["imported"], 4);
    assert_eq!(compressed.execute("pcstats", &json!({})).unwrap()["count"], 4);

    let mut sampled = Session::new();
    let imported = sampled.execute("pcimport", &json!({ "path": laz, "stride": 2 })).unwrap();
    assert_eq!(imported["parsed"], 4);
    assert_eq!(imported["imported"], 2);

    for path in [&las, &laz] {
        let mut terrain = Session::new();
        let result = terrain.execute("mntimport", &json!({ "path": path })).unwrap();
        assert_eq!(result["points"], 4);
        assert_eq!(result["triangles"], 2);
    }
}

fn square_terrain() -> Session {
    let mut s = Session::new();
    s.execute("mnt", &json!({ "points": [[0, 0, 0], [10, 0, 10], [10, 10, 30], [0, 10, 20]] })).unwrap();
    s
}

fn terrain_faces(s: &Session) -> Vec<[Vec3; 3]> {
    s.doc().unwrap().model.iter().filter_map(|e| match &e.kind {
        EntityKind::Face3d(face) => Some([face.corners[0], face.corners[1], face.corners[2]]),
        _ => None,
    }).collect()
}

fn triangle_area2d(t: [Vec3; 3]) -> f64 {
    ((t[1].x - t[0].x) * (t[2].y - t[0].y) - (t[1].y - t[0].y) * (t[2].x - t[0].x)).abs() * 0.5
}

#[test]
fn mntboundary_still_clips_a_convex_polygon() {
    let mut s = square_terrain();
    let result = s.execute("mntboundary", &json!({ "boundary": [[2, 2], [8, 2], [8, 8], [2, 8]] })).unwrap();
    assert_eq!(result["removedTriangles"], 2);
    let stats = s.execute("mntstats", &json!({})).unwrap();
    assert!((stats["area2d"].as_f64().unwrap() - 36.0).abs() < 1e-6);
}

#[test]
fn mntboundary_clips_a_concave_polygon_and_interpolates_z() {
    let mut s = square_terrain();
    // Clockwise L-shaped boundary: the square 0..10 without its top-right quarter.
    let result = s.execute("mntboundary", &json!({ "boundary": [[0, 10], [5, 10], [5, 5], [10, 5], [10, 0], [0, 0]] })).unwrap();
    assert_eq!(result["removedTriangles"], 2);
    assert!(result["createdTriangles"].as_u64().unwrap() > 0);

    let faces = terrain_faces(&s);
    let area: f64 = faces.iter().map(|t| triangle_area2d(*t)).sum();
    assert!((area - 75.0).abs() < 1e-6, "area: {area}");
    assert!(faces.iter().flatten().all(|p| !(p.x > 5.0 + 1e-8 && p.y > 5.0 + 1e-8)));
    // The source plane is Z = X + 2Y, including newly-created boundary vertices.
    assert!(faces.iter().flatten().all(|p| (p.z - (p.x + 2.0 * p.y)).abs() < 1e-6));
}

#[test]
fn mntboundary_accepts_a_selected_concave_polyline() {
    let mut s = square_terrain();
    let handle = s.add_entity(EntityKind::LwPolyline(LwPolyline {
        vertices: vec![
            PolyVertex::new(Vec2::new(0.0, 0.0)),
            PolyVertex::new(Vec2::new(10.0, 0.0)),
            PolyVertex::new(Vec2::new(10.0, 5.0)),
            PolyVertex::new(Vec2::new(5.0, 5.0)),
            PolyVertex::new(Vec2::new(5.0, 10.0)),
            PolyVertex::new(Vec2::new(0.0, 10.0)),
        ],
        closed: true,
        const_width: 0.0,
        elevation: 0.0,
        plinegen: false,
    })).unwrap();
    s.set_selection(vec![handle]);
    let result = s.execute("mntboundary", &json!({})).unwrap();
    assert_eq!(result["removedTriangles"], 2);
    let stats = s.execute("mntstats", &json!({})).unwrap();
    assert!((stats["area2d"].as_f64().unwrap() - 75.0).abs() < 1e-6);
}

#[test]
fn mntboundary_rejects_a_degenerate_boundary_without_deleting_terrain() {
    let mut s = square_terrain();
    let result = s.execute("mntboundary", &json!({ "boundary": [[0, 0], [1, 1], [2, 2]] }));
    assert!(result.is_err());
    assert_eq!(terrain_faces(&s).len(), 2);
}
