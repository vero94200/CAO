use cadcraft_engine::Session;
use cadcraft_geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::vec2;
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

fn select_polyline(app: &mut CadApp, center: [f64; 2]) {
    let out = app.run("pline", json!({ "points": [[0, 0], [1000, 0], [1000, 1000]] })).unwrap();
    let handle = out["handle"].as_str().unwrap();
    app.run("select", json!({ "handles": [handle] })).unwrap();
    app.run("view.set", json!({ "center": center, "height": 100 })).unwrap();
}

fn assert_visible(app: &CadApp, point: Vec2) {
    let xf = app.canvas.xf.expect("the canvas has been drawn");
    let screen = xf.to_screen(point);
    assert!(xf.rect.shrink(20.0).contains(screen), "vertex {point:?} is offscreen at {screen:?} in {:?}", xf.rect);
}

#[test]
fn properties_bring_each_selected_vertex_into_view() {
    let mut app = CadApp::new(Session::default(), Services::default());
    select_polyline(&mut app, [1000.0, 500.0]);
    let mut h = harness(app);
    h.run_steps(6);
    assert_visible(h.state(), Vec2::ZERO);
    let center = h.state().session.state().unwrap().view().center;
    h.run_steps(2);
    assert_eq!(h.state().session.state().unwrap().view().center, center);
    h.get(by().label(">").role(egui::accesskit::Role::Button)).click();
    h.run_steps(4);
    assert_visible(h.state(), Vec2::new(1000.0, 0.0));
    h.get(by().label(">").role(egui::accesskit::Role::Button)).click();
    h.run_steps(4);
    assert_visible(h.state(), Vec2::new(1000.0, 1000.0));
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
