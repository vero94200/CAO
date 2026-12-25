//! Quick Properties keeps a field's unconfirmed text with the drawing it was typed in.

use cadcraft_doc::{Face3d, Point as DocPoint, Polyline3d};
use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_ui_egui::{CadApp, Services, canvas::Xf};
use egui::{Key, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};
use serde_json::json;

fn texts(app: &CadApp) -> Vec<(String, String)> {
    app.session
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some((e.handle.hex(), t.value.clone())) } else { None })
        .collect()
}

fn field<'h>(h: &'h Harness<'static, CadApp>, shown: &'h str) -> egui_kittest::Node<'h> {
    h.get(by().role(egui::accesskit::Role::TextInput).value(shown))
}

fn type_into(h: &mut Harness<'static, CadApp>, shown: &str, text: &str) {
    field(h, shown).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(h, shown).type_text(text);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn assert_visible(app: &CadApp, point: Vec2) {
    let rect = app.canvas.rect.unwrap_or_else(|| Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)));
    let view = app.session.state().unwrap().view();
    let xf = Xf { rect, center: view.center, scale: f64::from(rect.height()) / view.height, twist: view.twist };
    let screen = xf.to_screen(point);
    assert!(rect.shrink(20.0).contains(screen), "vertex {point:?} is offscreen at {screen:?} in {rect:?}");
}

#[test]
fn text_typed_in_one_drawing_never_reaches_another() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("qpmode", json!({ "on": true })).unwrap();
    app.run("text", json!({ "at": [0, 0], "text": "First", "height": 1 })).unwrap();
    let handle = texts(&app)[0].0.clone();
    app.run("select", json!({ "handles": [handle] })).unwrap();
    let first = app.session.active;
    // Quick Properties' Layer and Linetype boxes have no accessible name yet, which this test
    // does not cover.
    let mut h = Harness::builder().with_size(vec2(1200.0, 900.0)).with_accessibility_check(false).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            cadcraft_ui_egui::quick::quick_properties(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    // Typed into the Contents field, not confirmed yet.
    field(&h, "First").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(&h, "First").type_text("Typed");
    h.run_steps(2);
    // Meanwhile a script or an agent opens another drawing and selects a text there with the
    // same handle (handles repeat across drawings).
    h.state_mut().run("new", json!({})).unwrap();
    h.state_mut().run("text", json!({ "at": [0, 0], "text": "Second", "height": 1 })).unwrap();
    h.state_mut().run("select", json!({ "handles": [handle] })).unwrap();
    h.run_steps(3);
    // Enter, as the field had focus: the second drawing keeps its text.
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(texts(h.state()), [(handle.clone(), "Second".to_string())]);
    h.state_mut().run("document.switch", json!({ "index": first })).unwrap();
    h.run_steps(3);
    assert_eq!(texts(h.state()), [(handle, "First".to_string())]);
}

#[test]
fn quick_properties_edits_3d_points_polylines_and_faces() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.canvas.rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)));
    app.session.viewport_px = (800.0, 600.0);
    app.run("qpmode", json!({ "on": true })).unwrap();
    let point = app
        .session
        .add_entity(EntityKind::Point(DocPoint { p: Vec3::new(1.0, 2.0, 3.0), angle: 0.0 }))
        .unwrap();
    let polyline = app
        .session
        .add_entity(EntityKind::Polyline3d(Polyline3d {
            points: vec![Vec3::new(1.0, 2.0, 3.0), Vec3::new(5.0, 6.0, 7.0)],
            closed: false,
        }))
        .unwrap();
    let face = app
        .session
        .add_entity(EntityKind::Face3d(Face3d {
            corners: [
                Vec3::new(0.0, 0.0, 1.0),
                Vec3::new(10.0, 0.0, 2.0),
                Vec3::new(10.0, 10.0, 3.0),
                Vec3::new(0.0, 10.0, 4.0),
            ],
            hidden_edges: 0,
        }))
        .unwrap();
    app.run("select", json!({ "handles": [point.hex()] })).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(1200.0, 900.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                cadcraft_ui_egui::quick::quick_properties(app, ui.ctx());
            },
            app,
        );
    h.run_steps(4);

    type_into(&mut h, "1.0000", "11");
    let EntityKind::Point(p) = &h.state().session.doc().unwrap().entity(point).unwrap().kind else {
        panic!()
    };
    assert_eq!(p.p, Vec3::new(11.0, 2.0, 3.0));

    h.state_mut().run("view.set", json!({ "center": [5, 6], "height": 0.1 })).unwrap();
    h.state_mut().run("select", json!({ "handles": [polyline.hex()] })).unwrap();
    h.run_steps(3);
    assert_visible(h.state(), Vec2::new(1.0, 2.0));
    h.get(by().label(">").role(egui::accesskit::Role::Button)).click();
    h.run_steps(2);
    assert_visible(h.state(), Vec2::new(5.0, 6.0));
    type_into(&mut h, "5.0000", "8");
    assert_visible(h.state(), Vec2::new(8.0, 6.0));
    let EntityKind::Polyline3d(p) = &h.state().session.doc().unwrap().entity(polyline).unwrap().kind else {
        panic!()
    };
    assert_eq!(p.points[0], Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(p.points[1], Vec3::new(8.0, 6.0, 7.0));

    h.state_mut().run("select", json!({ "handles": [face.hex()] })).unwrap();
    h.run_steps(3);
    type_into(&mut h, "1.0000", "5");
    let EntityKind::Face3d(f) = &h.state().session.doc().unwrap().entity(face).unwrap().kind else {
        panic!()
    };
    assert_eq!(f.corners[0], Vec3::new(0.0, 0.0, 5.0));
    assert_eq!(f.corners[3], Vec3::new(0.0, 10.0, 4.0));
}
