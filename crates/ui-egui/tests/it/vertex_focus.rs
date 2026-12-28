use cadcraft_doc::Handle;
use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};
use serde_json::json;

fn harness(app: CadApp) -> Harness<'static, CadApp> {
    Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    )
}

fn select_polyline(app: &mut CadApp, center: [f64; 2]) -> Handle {
    let out = app.run("pline", json!({ "points": [[0, 0], [1000, 0], [1000, 1000]] })).unwrap();
    let handle = out["handle"].as_str().unwrap();
    app.run("select", json!({ "handles": [handle] })).unwrap();
    app.run("view.set", json!({ "center": center, "height": 100 })).unwrap();
    app.session.selection()[0]
}

fn select_3dpolyline(app: &mut CadApp, center: [f64; 2]) -> Handle {
    let out = app.run("3dpoly", json!({ "points": [[0, 0, 0], [1000, 0, 10], [1000, 1000, 20]] })).unwrap();
    let handle = out["handle"].as_str().unwrap();
    app.run("select", json!({ "handles": [handle] })).unwrap();
    app.run("view.set", json!({ "center": center, "height": 100 })).unwrap();
    app.session.selection()[0]
}

fn field<'h>(h: &'h Harness<'static, CadApp>, label: &'h str, shown: &'h str) -> egui_kittest::Node<'h> {
    h.get(by().label(label).role(egui::accesskit::Role::TextInput).value(shown))
}

fn type_into(h: &mut Harness<'static, CadApp>, label: &str, shown: &str, text: &str) {
    field(h, label, shown).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    field(h, label, shown).type_text(text);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn assert_visible(app: &CadApp, point: Vec2) {
    let xf = app.canvas.xf.expect("the canvas has been drawn");
    let screen = xf.to_screen(point);
    assert!(xf.rect.shrink(20.0).contains(screen), "vertex {point:?} is offscreen at {screen:?} in {:?}", xf.rect);
}

fn assert_active_marker(h: &Harness<'static, CadApp>, index: usize, point: Vec2) {
    fn visit(shape: &egui::Shape, screen: egui::Pos2, canvas: egui::Rect, label: &str, hot: egui::Color32, ring: &mut bool, text: &mut bool) {
        match shape {
            egui::Shape::Circle(c) if c.center.distance(screen) < 0.5 && c.radius >= 8.0 && c.stroke.color == hot && c.stroke.width >= 2.0 => {
                *ring = true;
            }
            egui::Shape::Text(t) if t.galley.text() == label && canvas.contains(t.pos) && t.pos.distance(screen) < 80.0 => {
                *text = true;
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    visit(shape, screen, canvas, label, hot, ring, text);
                }
            }
            _ => {}
        }
    }

    let xf = h.state().canvas.xf.expect("the canvas has been drawn");
    let screen = xf.to_screen(point);
    let label = (index + 1).to_string();
    let hot = cadcraft_ui_egui::theme::Tokens::get().grip_hot;
    let mut ring = false;
    let mut text = false;
    for clipped in &h.output().shapes {
        visit(&clipped.shape, screen, xf.rect, &label, hot, &mut ring, &mut text);
    }
    assert!(ring && text, "active vertex {label} has no ring and number at {screen:?} (ring={ring}, text={text})");
}

#[test]
fn properties_bring_each_selected_vertex_into_view() {
    let mut app = CadApp::new(Session::default(), Services::default());
    let handle = select_polyline(&mut app, [1000.0, 500.0]);
    let mut h = harness(app);
    h.run_steps(6);
    assert_visible(h.state(), Vec2::ZERO);
    assert_active_marker(&h, 0, Vec2::ZERO);
    let center = h.state().session.state().unwrap().view().center;
    h.run_steps(2);
    assert_eq!(h.state().session.state().unwrap().view().center, center);
    h.get(by().label(">").role(egui::accesskit::Role::Button)).click();
    h.run_steps(4);
    assert_visible(h.state(), Vec2::new(1000.0, 0.0));
    assert_active_marker(&h, 1, Vec2::new(1000.0, 0.0));
    h.get(by().label(">").role(egui::accesskit::Role::Button)).click();
    h.run_steps(4);
    assert_visible(h.state(), Vec2::new(1000.0, 1000.0));
    assert_active_marker(&h, 2, Vec2::new(1000.0, 1000.0));
    type_into(&mut h, "Vertex X", "1000.0000", "2000");
    assert_visible(h.state(), Vec2::new(2000.0, 1000.0));
    assert_active_marker(&h, 2, Vec2::new(2000.0, 1000.0));
    let EntityKind::LwPolyline(pl) = &h.state().session.doc().unwrap().entity(handle).unwrap().kind else { panic!() };
    assert_eq!(pl.vertices[2].p, Vec2::new(2000.0, 1000.0));
}

#[test]
fn properties_bring_each_selected_3d_vertex_into_view() {
    let mut app = CadApp::new(Session::default(), Services::default());
    let handle = select_3dpolyline(&mut app, [1000.0, 500.0]);
    let mut h = harness(app);
    h.run_steps(6);
    assert_visible(h.state(), Vec2::ZERO);
    assert_active_marker(&h, 0, Vec2::ZERO);
    h.get(by().label(">").role(egui::accesskit::Role::Button)).click();
    h.run_steps(4);
    assert_visible(h.state(), Vec2::new(1000.0, 0.0));
    assert_active_marker(&h, 1, Vec2::new(1000.0, 0.0));
    h.get(by().label(">").role(egui::accesskit::Role::Button)).click();
    h.run_steps(4);
    assert_visible(h.state(), Vec2::new(1000.0, 1000.0));
    assert_active_marker(&h, 2, Vec2::new(1000.0, 1000.0));
    type_into(&mut h, "Vertex X", "1000.0000", "2000");
    assert_visible(h.state(), Vec2::new(2000.0, 1000.0));
    assert_active_marker(&h, 2, Vec2::new(2000.0, 1000.0));
    let EntityKind::Polyline3d(pl) = &h.state().session.doc().unwrap().entity(handle).unwrap().kind else { panic!() };
    assert_eq!(pl.points[2], Vec3::new(2000.0, 1000.0, 20.0));
}

#[test]
fn pedit_brings_each_active_vertex_into_view() {
    let mut app = CadApp::new(Session::default(), Services::default());
    select_polyline(&mut app, [0.0, 0.0]);
    let mut h = harness(app);
    h.run_steps(6);
    h.state_mut().session.cmdline("pedit e").unwrap();
    h.run_steps(3);
    assert_visible(h.state(), Vec2::ZERO);
    h.state_mut().session.cmdline("n").unwrap();
    h.run_steps(3);
    assert_visible(h.state(), Vec2::new(1000.0, 0.0));
    h.state_mut().session.cmdline("n").unwrap();
    h.run_steps(3);
    assert_visible(h.state(), Vec2::new(1000.0, 1000.0));
}
