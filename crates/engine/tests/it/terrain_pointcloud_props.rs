use cadcraft_doc::{EntityKind, LwPolyline, Point as DocPoint, Polyline3d};
use cadcraft_engine::Session;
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
