//! Terrain modelling commands. MNT builds a 2.5D Delaunay surface from XYZ survey points.

use cadcraft_doc::{EntityKind, Face3d, Point as DocPoint, Polyline3d};
use cadcraft_geom::{Vec2, Vec3};
use serde_json::{Value, json};
use std::collections::HashMap;

use super::machines::{SelOutcome, SelectPhase};
use super::{CommandSpec, Interactive, always, bad, has_doc};
use crate::{Accept, Input, Prompt, Result, Session, Step};

const MAX_POINTS: usize = 5_000;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        // Build a terrain from POINT, LwPolyline and/or Polyline3d entities in model space.
        // The JSON form with explicit `points` remains available for automation.
        CommandSpec::new("mnt", "Create terrain from points and/or polylines", run_mnt)
            .interactive(|_| Ok(Box::new(MntSelect::default())))
            .menu(&["Terrassement", "MNT", "Create from points / polylines"])
            .params("{points?: [[x,y,z], ...]} (optional; uses selected or all POINT, LwPolyline and Polyline3d entities)"),
        // Preserve the original interactive point-by-point workflow.
        CommandSpec::new("mntpoint", "Create terrain by picking new points", run_mnt)
            .interactive(|_| Ok(Box::new(MntM::default())))
            .menu(&["Terrassement", "MNT", "Pick points and elevations"]),
        CommandSpec::new("mntimport", "Import survey points or LAS/LAZ and create terrain surface", run_mnt_import)
            .interactive(|_| Ok(Box::new(MntImportM)))
            .menu(&["Terrassement", "MNT", "Import points (CSV/TXT/LAS/LAZ)"])
            .params("{path?: string, data?: string, stride?: integer >= 1} (CSV/TXT file path or contents with X,Y,Z or ID,X,Y,Z, or a LAS/LAZ file path; creates POINT entities and a Delaunay 3DFACE surface)"),
        CommandSpec::new("mntcontours", "Generate terrain contour lines", run_mnt_contours)
            .interactive(|_| Ok(Box::new(MntContoursM)))
            .menu(&["Terrassement", "MNT", "Contour lines"])
            .params("{interval?: number} (positive contour interval, default 1.0; reads 3DFACE terrain triangles and creates Polyline3d contours)"),
        CommandSpec::new("mntboundary", "Clip terrain surface to a convex or concave polygon boundary", run_mnt_boundary)
            .interactive(|_| Ok(Box::new(MntBoundaryM::default())))
            .menu(&["Terrassement", "MNT", "Set boundary"])
            .params("{boundary?: [[x,y], ...], handles?: [hex]} (convex or concave polygon, even-odd for self-intersecting outlines, or selected polyline; clips existing 3DFACE triangles)"),
        CommandSpec::new("mntelevation", "Query elevation and slope on terrain surface", run_mnt_elevation)
            .enabled(always)
            .noundo()
            .interactive(|_| Ok(Box::new(MntElevationM)))
            .menu(&["Terrassement", "MNT", "Query elevation"])
            .params("{point: [x, y]} -> {x, y, z, slopePct, found}"),
        CommandSpec::new("mntstats", "Compute terrain surface statistics", run_mnt_stats)
            .enabled(always)
            .noundo()
            .menu(&["Terrassement", "MNT", "Surface statistics"])
            .params("{} -> {triangles, area2d, area3d, minZ, maxZ, meanZ, minSlopePct, maxSlopePct, meanSlopePct}"),
        CommandSpec::new("mntvolume", "Compute cut and fill volumes against a datum", run_mnt_volume)
            .enabled(always)
            .noundo()
            .interactive(|_| Ok(Box::new(MntVolumeM)))
            .menu(&["Terrassement", "MNT", "Cut/Fill volume"])
            .params("{datum?: number} (reference elevation Z, default 0.0) -> {datum, cutVolume, fillVolume, netVolume, area2d, triangles}"),
        CommandSpec::new("mntprofile", "Sample terrain profile along a 2D polyline", run_mnt_profile)
            .enabled(has_doc)
            .interactive(|_| Ok(Box::new(MntProfileM::default())))
            .menu(&["Terrassement", "MNT", "Cross-section / Profile"])
            .params("{points?: [[x,y], ...], handles?: [hex], step?: number, drape?: bool} -> {samples: [{station,x,y,z}], handle?}"),
        CommandSpec::new("mntexport", "Export terrain surface (OBJ/CSV)", run_mnt_export)
            .enabled(always)
            .noundo()
            .interactive(|_| Ok(Box::new(MntExportM::default())))
            .menu(&["Terrassement", "MNT", "Export (OBJ/CSV)"])
            .params("{format?: \"obj\" | \"csv\", path?: string} -> {format, triangles, text, path?}"),
    ]
}
/// In interactive mode MNT uses existing point entities. A PICKFIRST selection
/// runs immediately; otherwise it prompts for picks/window selection and Enter.
/// JSON automation through `run_mnt` remains unchanged.
#[derive(Default)]
struct MntSelect {
    sel: SelectPhase,
}

impl Interactive for MntSelect {
    fn name(&self) -> &'static str {
        "MNT"
    }

    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        if self.sel.done {
            run_mnt(s, &Value::Null)?;
            Ok(Step::Done)
        } else {
            Ok(Step::Continue)
        }
    }

    fn prompt(&self, _s: &Session) -> Prompt {
        self.sel.prompt()
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let Input::Cancel = i {
            return Ok(Step::Cancel);
        }
        match self.sel.feed(s, &i)? {
            SelOutcome::More => Ok(Step::Continue),
            SelOutcome::Empty => Ok(Step::Done),
            SelOutcome::Done(_) => {
                run_mnt(s, &Value::Null)?;
                s.set_selection(Vec::new());
                Ok(Step::Done)
            }
        }
    }
}

/// Interactive MNT command: pick XY coordinates and enter each elevation.
#[derive(Default)]
struct MntM {
    points: Vec<Vec3>,
    pending_xy: Option<Vec2>,
}

impl Interactive for MntM {
    fn name(&self) -> &'static str {
        "MNTPOINT"
    }

    fn prompt(&self, _s: &Session) -> Prompt {
        if self.pending_xy.is_some() {
            return Prompt::new("Specify elevation (Z)", Accept::NUMBER);
        }

        if self.points.is_empty() {
            Prompt::new("Specify first terrain point", Accept::POINT)
        } else {
            Prompt::new("Specify next terrain point or", Accept::POINT)
                .kw(&["Finish"])
                .default("Finish")
                .base_opt(self.points.last().map(|p| Vec2::new(p.x, p.y)))
        }
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Cancel => Ok(Step::Cancel),

            Input::Keyword(k) if k.eq_ignore_ascii_case("finish") => {
                if self.pending_xy.is_some() {
                    return Err(bad("mnt", "enter the elevation (Z) first"));
                }

                if self.points.len() < 3 {
                    return Err(bad("mnt", "at least three terrain points are required"));
                }

                create_surface(s, &self.points)?;
                Ok(Step::Done)
            }
            Input::Point(p) if self.pending_xy.is_none() => {
                if self.points.len() >= MAX_POINTS {
                    return Err(bad("mnt", format!("at most {MAX_POINTS} points are accepted per surface")));
                }

                if self.points.iter().any(|v| v.x == p.x && v.y == p.y) {
                    return Err(bad("mnt", "a point already exists at this XY position"));
                }

                self.pending_xy = Some(p);
                Ok(Step::Continue)
            }

            Input::Text(t) if self.pending_xy.is_some() => {
                let z = crate::units::parse_distance(&t).filter(|v| v.is_finite()).ok_or_else(|| bad("mnt", "enter a valid elevation"))?;

                let Some(xy) = self.pending_xy.take() else {
                    return Ok(Step::Continue);
                };
                self.points.push(Vec3::new(xy.x, xy.y, z));

                Ok(Step::Continue)
            }

            Input::Enter if self.pending_xy.is_none() => {
                if self.points.len() < 3 {
                    return Ok(Step::Done);
                }

                create_surface(s, &self.points)?;
                Ok(Step::Done)
            }

            _ => Ok(Step::Continue),
        }
    }
}
fn append_entity_points(kind: &EntityKind, out: &mut Vec<Vec3>) {
    match kind {
        EntityKind::Point(point) => out.push(point.p),
        EntityKind::LwPolyline(pl) => {
            for v in &pl.vertices {
                out.push(Vec3::new(v.p.x, v.p.y, pl.elevation));
            }
        }
        EntityKind::Polyline3d(pl) => {
            out.extend(pl.points.iter().copied());
        }
        _ => {}
    }
}

fn deduplicate_xy(points: Vec<Vec3>) -> Vec<Vec3> {
    let mut unique: Vec<Vec3> = Vec::with_capacity(points.len());
    for q in points {
        if !unique.iter().any(|v| (v.x - q.x).hypot(v.y - q.y) <= 1e-9) {
            unique.push(q);
        }
    }
    unique
}

fn run_mnt(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mnt";
    // With no JSON points, read XYZ values from POINT, LwPolyline and Polyline3d entities.
    // Preselection is used when available; without it all matching entities are used.
    if p.get("points").is_none() {
        let selected = s.selection().to_vec();
        let mut raw_points: Vec<Vec3> = Vec::new();
        if selected.is_empty() {
            for entity in s.doc()?.model.iter() {
                append_entity_points(&entity.kind, &mut raw_points);
            }
        } else {
            let doc = s.doc()?;
            for handle in &selected {
                if let Some(entity) = doc.entity(*handle) {
                    append_entity_points(&entity.kind, &mut raw_points);
                }
            }
        }
        if raw_points.iter().any(|point| !point.is_finite()) {
            return Err(bad(cmd, "a point or polyline vertex contains non-finite XYZ coordinates"));
        }
        let points = deduplicate_xy(raw_points);
        if points.len() < 3 {
            s.echo("MNT: at least three distinct XY points are required (select POINTs and/or polylines).");
            return Err(bad(cmd, "at least three distinct XY points are required (from POINT, LwPolyline or Polyline3d entities)"));
        }
        if points.len() > MAX_POINTS {
            return Err(bad(cmd, format!("at most {MAX_POINTS} points are accepted per surface")));
        }
        return create_surface(s, &points);
    }
    let raw = p.get("points").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`points` must be an array of [x,y,z] coordinates"))?;
    if raw.len() < 3 {
        return Err(bad(cmd, "at least three survey points are required"));
    }
    if raw.len() > MAX_POINTS {
        return Err(bad(cmd, format!("at most {MAX_POINTS} points are accepted per surface")));
    }
    let mut points = Vec::with_capacity(raw.len());
    for (i, item) in raw.iter().enumerate() {
        let a = item.as_array().filter(|a| a.len() == 3).ok_or_else(|| bad(cmd, format!("point {} must contain exactly [x,y,z]", i + 1)))?;
        let xyz = [a[0].as_f64(), a[1].as_f64(), a[2].as_f64()];
        let [Some(x), Some(y), Some(z)] = xyz else {
            return Err(bad(cmd, format!("point {} contains a non-numeric coordinate", i + 1)));
        };
        let q = Vec3::new(x, y, z);
        if !q.is_finite() {
            return Err(bad(cmd, format!("point {} contains a non-finite coordinate", i + 1)));
        }
        if points.iter().any(|v: &Vec3| v.x == x && v.y == y) {
            return Err(bad(cmd, format!("two points have the same XY position (point {})", i + 1)));
        }
        points.push(q);
    }
    create_surface(s, &points)
}

/// MNTIMPORT accepts survey text (`data`), a CSV/TXT path, or a LAS/LAZ path.
fn run_mnt_import(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mntimport";
    let stride = super::pointcloud::cloud_stride(cmd, p)?;
    let (points, las_loaded) = if let Some(data) = p.get("data").and_then(Value::as_str) {
        (parse_survey_points(data).map_err(|e| bad(cmd, e))?, false)
    } else if let Some(path) = p.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        if super::pointcloud::is_las_path(path) {
            (super::pointcloud::load_cloud(cmd, p, MAX_POINTS)?.points, true)
        } else {
            crate::file_access::check_read(path).map_err(|e| bad(cmd, e))?;
            let data = std::fs::read_to_string(path).map_err(|e| bad(cmd, format!("cannot read `{path}`: {e}")))?;
            (parse_survey_points(&data).map_err(|e| bad(cmd, e))?, false)
        }
    } else {
        return Err(bad(cmd, "provide `path` to a CSV/TXT/LAS/LAZ file or `data` with text contents"));
    };
    let points = if las_loaded { points } else { points.into_iter().step_by(stride).collect() };
    if points.len() < 3 {
        return Err(bad(cmd, "at least three valid survey points are required"));
    }
    if points.len() > MAX_POINTS {
        return Err(bad(cmd, format!("at most {MAX_POINTS} points are accepted per surface")));
    }
    validate_unique_xy(&points).map_err(|e| bad(cmd, e))?;
    let triangles = delaunay(&points).ok_or_else(|| bad(cmd, "the points are collinear or do not define a valid terrain surface"))?;
    if triangles.is_empty() {
        return Err(bad(cmd, "no triangles could be generated from these points"));
    }
    let mut point_handles = Vec::with_capacity(points.len());
    for p in &points {
        point_handles.push(s.add_entity(EntityKind::Point(DocPoint { p: *p, angle: 0.0 }))?.hex());
    }
    let mut face_handles = Vec::with_capacity(triangles.len());
    for [a, b, c] in &triangles {
        let corners = [points[*a], points[*b], points[*c], points[*c]];
        face_handles.push(s.add_entity(EntityKind::Face3d(Face3d { corners, hidden_edges: 0b0100 }))?.hex());
    }
    Ok(json!({ "pointHandles": point_handles, "faceHandles": face_handles, "points": points.len(), "triangles": triangles.len() }))
}

struct MntImportM;

impl Interactive for MntImportM {
    fn name(&self) -> &'static str {
        "MNTIMPORT"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Specify CSV/TXT/LAS/LAZ survey file path", Accept::TEXT)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Cancel => Ok(Step::Cancel),
            Input::Enter => Ok(Step::Done),
            Input::Text(path) => {
                let path = path.trim().trim_matches('"');
                if path.is_empty() {
                    return Ok(Step::Done);
                }
                let r = run_mnt_import(s, &json!({ "path": path }))?;
                s.echo(format!("MNTIMPORT: {} points, {} triangles created.", r["points"], r["triangles"]));
                Ok(Step::Done)
            }
            _ => Ok(Step::Continue),
        }
    }
}

struct MntContoursM;

impl Interactive for MntContoursM {
    fn name(&self) -> &'static str {
        "MNTCONTOURS"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Specify contour interval", Accept::NUMBER).default("1.0")
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Cancel => Ok(Step::Cancel),
            Input::Enter => {
                let r = run_mnt_contours(s, &json!({ "interval": 1.0 }))?;
                s.echo(format!("MNTCONTOURS: {} contour polylines across {} levels.", r["polylines"], r["levels"]));
                Ok(Step::Done)
            }
            Input::Text(t) => {
                let v = crate::units::parse_distance(&t).ok_or_else(|| bad("mntcontours", "enter a positive number"))?;
                let r = run_mnt_contours(s, &json!({ "interval": v }))?;
                s.echo(format!("MNTCONTOURS: {} contour polylines across {} levels.", r["polylines"], r["levels"]));
                Ok(Step::Done)
            }
            _ => Ok(Step::Continue),
        }
    }
}

#[derive(Default)]
struct MntBoundaryM {
    pts: Vec<Vec2>,
}

impl Interactive for MntBoundaryM {
    fn name(&self) -> &'static str {
        "MNTBOUNDARY"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let sel = s.selection().to_vec();
        if !sel.is_empty() && boundary_from_selection(s, &sel).is_some() {
            let r = run_mnt_boundary(s, &Value::Null)?;
            s.echo(format!("MNTBOUNDARY: clipped {} -> {} triangles.", r["removedTriangles"], r["createdTriangles"]));
            return Ok(Step::Done);
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if self.pts.is_empty() {
            Prompt::new("Specify first convex boundary vertex (or preselect a polyline)", Accept::POINT)
        } else {
            Prompt::new("Specify next boundary vertex or", Accept::POINT).kw(&["Finish"]).default("Finish").base_opt(self.pts.last().copied())
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Cancel => Ok(Step::Cancel),
            Input::Point(p) => {
                self.pts.push(p);
                Ok(Step::Continue)
            }
            Input::Keyword(k) if k.eq_ignore_ascii_case("finish") => {
                if self.pts.len() < 3 {
                    return Err(bad("mntboundary", "at least three vertices are required"));
                }
                let boundary: Vec<Value> = self.pts.iter().map(|p| json!([p.x, p.y])).collect();
                let r = run_mnt_boundary(s, &json!({ "boundary": boundary }))?;
                s.echo(format!("MNTBOUNDARY: clipped {} -> {} triangles.", r["removedTriangles"], r["createdTriangles"]));
                Ok(Step::Done)
            }
            Input::Enter => {
                if self.pts.len() < 3 {
                    return Ok(Step::Done);
                }
                let boundary: Vec<Value> = self.pts.iter().map(|p| json!([p.x, p.y])).collect();
                let r = run_mnt_boundary(s, &json!({ "boundary": boundary }))?;
                s.echo(format!("MNTBOUNDARY: clipped {} -> {} triangles.", r["removedTriangles"], r["createdTriangles"]));
                Ok(Step::Done)
            }
            _ => Ok(Step::Continue),
        }
    }
}

struct MntVolumeM;

impl Interactive for MntVolumeM {
    fn name(&self) -> &'static str {
        "MNTVOLUME"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Specify reference elevation (datum Z)", Accept::NUMBER).default("0.0")
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Cancel => Ok(Step::Cancel),
            Input::Enter => {
                run_mnt_volume(s, &json!({ "datum": 0.0 }))?;
                Ok(Step::Done)
            }
            Input::Text(t) => {
                let v = crate::units::parse_distance(&t).ok_or_else(|| bad("mntvolume", "enter a valid elevation"))?;
                run_mnt_volume(s, &json!({ "datum": v }))?;
                Ok(Step::Done)
            }
            _ => Ok(Step::Continue),
        }
    }
}

#[derive(Default)]
struct MntProfileM {
    pts: Vec<Vec2>,
    picking_step: bool,
}

impl Interactive for MntProfileM {
    fn name(&self) -> &'static str {
        "MNTPROFILE"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        if !s.selection().is_empty() {
            self.picking_step = true;
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if self.picking_step {
            Prompt::new("Specify profile sampling step", Accept::NUMBER).default("1.0")
        } else if self.pts.is_empty() {
            Prompt::new("Specify first profile point (or preselect a Line/Polyline)", Accept::POINT)
        } else {
            Prompt::new("Specify next profile point or", Accept::POINT).kw(&["Finish"]).default("Finish").base_opt(self.pts.last().copied())
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Cancel => Ok(Step::Cancel),
            Input::Point(p) if !self.picking_step => {
                self.pts.push(p);
                Ok(Step::Continue)
            }
            Input::Keyword(k) if !self.picking_step && k.eq_ignore_ascii_case("finish") => {
                if self.pts.len() < 2 {
                    return Err(bad("mntprofile", "at least two profile points are required"));
                }
                self.picking_step = true;
                Ok(Step::Continue)
            }
            Input::Enter if !self.picking_step => {
                if self.pts.len() < 2 {
                    return Ok(Step::Done);
                }
                self.picking_step = true;
                Ok(Step::Continue)
            }
            Input::Enter | Input::Text(_) if self.picking_step => {
                let step = match i {
                    Input::Enter => 1.0,
                    Input::Text(t) => crate::units::parse_distance(&t).ok_or_else(|| bad("mntprofile", "enter a positive sampling step"))?,
                    _ => 1.0,
                };
                let params = if self.pts.len() >= 2 {
                    let pts: Vec<Value> = self.pts.iter().map(|p| json!([p.x, p.y])).collect();
                    json!({ "points": pts, "step": step, "drape": true })
                } else {
                    json!({ "step": step, "drape": true })
                };
                let r = run_mnt_profile(s, &params)?;
                let n = r["samples"].as_array().map_or(0, Vec::len);
                s.echo(format!("MNTPROFILE: sampled {n} points and created draped 3D polyline."));
                Ok(Step::Done)
            }
            _ => Ok(Step::Continue),
        }
    }
}

#[derive(Default)]
struct MntExportM {
    format: Option<String>,
}

impl Interactive for MntExportM {
    fn name(&self) -> &'static str {
        "MNTEXPORT"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if self.format.is_none() {
            Prompt::new("Export format", Accept::TEXT).kw(&["OBJ", "CSV"]).default("OBJ")
        } else {
            Prompt::new("Output file path (Enter to preview summary)", Accept::TEXT)
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Cancel => Ok(Step::Cancel),
            Input::Enter if self.format.is_none() => {
                self.format = Some("obj".into());
                Ok(Step::Continue)
            }
            Input::Keyword(k) if self.format.is_none() => {
                self.format = Some(k.to_ascii_lowercase());
                Ok(Step::Continue)
            }
            Input::Text(t) if self.format.is_none() => {
                let f = t.trim().to_ascii_lowercase();
                if f == "obj" || f == "csv" {
                    self.format = Some(f);
                    Ok(Step::Continue)
                } else {
                    Err(bad("mntexport", "enter OBJ or CSV"))
                }
            }
            Input::Enter if self.format.is_some() => {
                let fmt = self.format.as_deref().unwrap_or("obj");
                let r = run_mnt_export(s, &json!({ "format": fmt }))?;
                s.echo(format!("MNTEXPORT ({fmt}): {} triangles ready (pass a path to save).", r["triangles"]));
                Ok(Step::Done)
            }
            Input::Text(path) if self.format.is_some() => {
                let fmt = self.format.as_deref().unwrap_or("obj");
                let path = path.trim().trim_matches('"');
                let params = if path.is_empty() { json!({ "format": fmt }) } else { json!({ "format": fmt, "path": path }) };
                let r = run_mnt_export(s, &params)?;
                if let Some(saved) = r.get("path").and_then(Value::as_str) {
                    s.echo(format!("MNTEXPORT: wrote {} triangles to {saved}.", r["triangles"]));
                } else {
                    s.echo(format!("MNTEXPORT ({fmt}): {} triangles ready.", r["triangles"]));
                }
                Ok(Step::Done)
            }
            _ => Ok(Step::Continue),
        }
    }
}

fn boundary_from_selection(s: &Session, handles: &[cadcraft_doc::Handle]) -> Option<Vec<Vec3>> {
    let doc = s.doc().ok()?;
    for h in handles {
        let Some(e) = doc.entity(*h) else { continue };
        match &e.kind {
            EntityKind::LwPolyline(pl) if pl.vertices.len() >= 3 => {
                return Some(pl.vertices.iter().map(|v| Vec3::new(v.p.x, v.p.y, 0.0)).collect());
            }
            EntityKind::Polyline3d(pl) if pl.points.len() >= 3 => {
                return Some(pl.points.iter().map(|q| Vec3::new(q.x, q.y, 0.0)).collect());
            }
            _ => {}
        }
    }
    None
}

/// Clip the current 3DFACE terrain to an XY polygon boundary. Convex and concave polygons
/// are supported; self-intersecting outlines follow the even-odd rule. Z is interpolated on
/// each source triangle, so newly-created boundary vertices remain on the TIN plane.
fn run_mnt_boundary(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mntboundary";
    let mut boundary: Vec<Vec3> = if let Some(raw) = p.get("boundary").and_then(Value::as_array) {
        if raw.len() < 3 {
            return Err(bad(cmd, "the boundary needs at least three vertices"));
        }
        let mut pts = Vec::with_capacity(raw.len());
        for (i, item) in raw.iter().enumerate() {
            let a = item.as_array().filter(|a| a.len() >= 2).ok_or_else(|| bad(cmd, format!("boundary vertex {} must contain [x,y]", i + 1)))?;
            let (Some(x), Some(y)) = (a[0].as_f64(), a[1].as_f64()) else {
                return Err(bad(cmd, format!("boundary vertex {} is not numeric", i + 1)));
            };
            if !x.is_finite() || !y.is_finite() {
                return Err(bad(cmd, format!("boundary vertex {} is not finite", i + 1)));
            }
            let q = Vec3::new(x, y, 0.0);
            if pts.last().is_none_or(|last: &Vec3| (last.x - x).hypot(last.y - y) > 1e-10) {
                pts.push(q);
            }
        }
        pts
    } else {
        let hs = super::targets(s, p)?;
        boundary_from_selection(s, &hs).ok_or_else(|| bad(cmd, "provide `boundary: [[x,y], ...]` or select a polyline"))?
    };
    if boundary.len() > 3 && boundary.last().is_some_and(|last| near_xy(boundary[0], *last, 1e-10)) {
        boundary.pop();
    }
    if boundary.len() < 3 || polygon_area2(&boundary).abs() <= 1e-12 {
        return Err(bad(cmd, "the boundary is degenerate or has zero area"));
    }
    let convex = is_convex_polygon(&boundary);
    if polygon_area2(&boundary) < 0.0 {
        boundary.reverse();
    }
    let polygon_clip = if convex {
        None
    } else {
        let xy: Vec<Vec2> = boundary.iter().map(|p| p.xy()).collect();
        if xy.len() > cadcraft_render::clip::MAX_CLIP_POINTS {
            return Err(bad(cmd, format!("the boundary has too many vertices (maximum {})", cadcraft_render::clip::MAX_CLIP_POINTS)));
        }
        Some(cadcraft_render::clip::PolyClip::new(&xy).ok_or_else(|| bad(cmd, "the boundary is degenerate or has zero area"))?)
    };

    let source: Vec<(cadcraft_doc::Handle, [Vec3; 3])> = s
        .doc()?
        .model
        .iter()
        .filter_map(|entity| {
            if let EntityKind::Face3d(face) = &entity.kind {
                Some((entity.handle, [face.corners[0], face.corners[1], face.corners[2]]))
            } else {
                None
            }
        })
        .filter(|(_, tri)| tri.iter().all(|q| q.is_finite()))
        .collect();
    if source.is_empty() {
        return Err(bad(cmd, "no 3DFACE terrain triangles were found in model space"));
    }

    let mut replacements: Vec<[Vec3; 3]> = Vec::new();
    for (_, tri) in &source {
        if let Some(clip) = &polygon_clip {
            let pieces = clip_triangle_to_polygon(*tri, clip).map_err(|e| bad(cmd, e))?;
            replacements.extend(pieces);
        } else {
            let clipped = clip_triangle_to_convex_boundary(*tri, &boundary);
            if clipped.len() >= 3 {
                for i in 1..clipped.len() - 1 {
                    let t = [clipped[0], clipped[i], clipped[i + 1]];
                    if orient(t[0], t[1], t[2]).abs() > 1e-12 {
                        replacements.push(t);
                    }
                }
            }
        }
    }
    let removed = source.len();
    for (handle, _) in &source {
        s.doc_mut()?.remove_entity(*handle);
    }
    for tri in &replacements {
        let corners = [tri[0], tri[1], tri[2], tri[2]];
        s.add_entity(EntityKind::Face3d(Face3d { corners, hidden_edges: 0b0100 }))?;
    }
    Ok(json!({ "removedTriangles": removed, "createdTriangles": replacements.len(), "boundaryVertices": boundary.len() }))
}

fn polygon_area2(poly: &[Vec3]) -> f64 {
    (0..poly.len())
        .map(|i| {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            a.x * b.y - b.x * a.y
        })
        .sum()
}

fn is_convex_polygon(poly: &[Vec3]) -> bool {
    let mut sign = 0i8;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let c = poly[(i + 2) % poly.len()];
        let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
        if cross.abs() <= 1e-12 {
            continue;
        }
        let next = if cross > 0.0 { 1 } else { -1 };
        if sign != 0 && sign != next {
            return false;
        }
        sign = next;
    }
    sign != 0
}

fn clip_triangle_to_convex_boundary(tri: [Vec3; 3], boundary: &[Vec3]) -> Vec<Vec3> {
    let mut output = tri.to_vec();
    for i in 0..boundary.len() {
        if output.is_empty() {
            break;
        }
        let a = boundary[i];
        let b = boundary[(i + 1) % boundary.len()];
        let input = std::mem::take(&mut output);
        let Some(mut prev) = input.last().copied() else {
            break;
        };
        let mut prev_inside = cross_xy(a, b, prev) >= -1e-10;
        for curr in input {
            let curr_inside = cross_xy(a, b, curr) >= -1e-10;
            if curr_inside != prev_inside {
                let d_prev = cross_xy(a, b, prev);
                let d_curr = cross_xy(a, b, curr);
                let t = d_prev / (d_prev - d_curr);
                output.push(Vec3::new(prev.x + (curr.x - prev.x) * t, prev.y + (curr.y - prev.y) * t, prev.z + (curr.z - prev.z) * t));
            }
            if curr_inside {
                output.push(curr);
            }
            prev = curr;
            prev_inside = curr_inside;
        }
    }
    output
}

fn cross_xy(a: Vec3, b: Vec3, p: Vec3) -> f64 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

/// Clip one 3D source triangle against an arbitrary polygon and interpolate Z on the result.
fn clip_triangle_to_polygon(tri: [Vec3; 3], clip: &cadcraft_render::clip::PolyClip) -> std::result::Result<Vec<[Vec3; 3]>, String> {
    let xy = [tri[0].xy(), tri[1].xy(), tri[2].xy()];
    if clip.may_leave_out(&xy) {
        return Err("the boundary is too complex to clip completely".into());
    }
    let (clipped, whole) = clip.clip_triangles_within(&xy, usize::MAX);
    if !whole {
        return Err("the boundary or terrain is too complex to clip completely".into());
    }
    let mut out = Vec::new();
    for t in clipped.as_chunks::<3>().0 {
        let mut out_tri = [Vec3::ZERO; 3];
        for (dst, p) in out_tri.iter_mut().zip(t) {
            let z = interpolate_z_on_triangle(tri, *p).ok_or_else(|| "could not interpolate terrain elevation on a clipped triangle".to_string())?;
            *dst = Vec3::new(p.x, p.y, z);
        }
        if orient(out_tri[0], out_tri[1], out_tri[2]).abs() > 1e-12 {
            out.push(out_tri);
        }
    }
    Ok(out)
}

/// Generate contour segments from existing 3DFACE terrain triangles.
/// Each triangle is intersected with regularly spaced horizontal Z planes.
fn run_mnt_contours(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mntcontours";
    let interval = match p.get("interval") {
        None | Some(Value::Null) => 1.0,
        Some(v) => v.as_f64().ok_or_else(|| bad(cmd, "`interval` must be a positive number"))?,
    };
    if !interval.is_finite() || interval <= 0.0 {
        return Err(bad(cmd, "`interval` must be finite and greater than zero"));
    }

    let faces: Vec<[Vec3; 3]> = s
        .doc()?
        .model
        .iter()
        .filter_map(|entity| {
            if let EntityKind::Face3d(face) = &entity.kind {
                let c = face.corners;
                Some([c[0], c[1], c[2]])
            } else {
                None
            }
        })
        .filter(|v| v.iter().all(|q| q.is_finite()))
        .collect();
    if faces.is_empty() {
        return Err(bad(cmd, "no 3DFACE terrain triangles were found in model space"));
    }

    let min_z = faces.iter().flatten().map(|p| p.z).fold(f64::INFINITY, f64::min);
    let max_z = faces.iter().flatten().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
    let (min_x, max_x, min_y, max_y) =
        faces.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY), |(lx, hx, ly, hy), p| {
            (lx.min(p.x), hx.max(p.x), ly.min(p.y), hy.max(p.y))
        });
    let span_xy = (max_x - min_x).max(max_y - min_y);
    let tolerance = (span_xy * 1e-10).max(1e-8);
    let first_level = (min_z / interval).ceil() * interval;
    let mut created = 0usize;
    let mut levels = 0usize;
    let mut level = first_level;
    // Guard against accidental requests that would generate an unreasonable number of levels.
    let estimated = ((max_z - first_level) / interval).floor().max(0.0);
    if !estimated.is_finite() || estimated > 20_000.0 {
        return Err(bad(cmd, "the interval would generate more than 20,000 contour levels"));
    }
    while level <= max_z + interval * 1e-10 {
        let mut segments: Vec<(Vec3, Vec3)> = Vec::new();
        for tri in &faces {
            let mut hits: Vec<Vec3> = Vec::with_capacity(2);
            for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
                // Half-open crossing rule avoids counting a shared vertex twice.
                if (a.z < level && b.z >= level) || (b.z < level && a.z >= level) {
                    let t = (level - a.z) / (b.z - a.z);
                    let q = Vec3::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, level);
                    if !hits.iter().any(|h| (h.x - q.x).hypot(h.y - q.y) <= tolerance) {
                        hits.push(q);
                    }
                }
            }
            if hits.len() == 2 && (hits[0].x - hits[1].x).hypot(hits[0].y - hits[1].y) > tolerance {
                segments.push((hits[0], hits[1]));
            }
        }
        if !segments.is_empty() {
            let polylines = join_contour_segments(&segments, tolerance);
            for points in polylines {
                if points.len() >= 2 {
                    let closed = points.len() > 2 && points.last().is_some_and(|last| near_xy(points[0], *last, tolerance));
                    s.add_entity(EntityKind::Polyline3d(Polyline3d { points, closed }))?;
                    created += 1;
                }
            }
            levels += 1;
        }
        level += interval;
    }
    Ok(json!({ "polylines": created, "levels": levels, "interval": interval, "sourceTriangles": faces.len() }))
}

fn near_xy(a: Vec3, b: Vec3, tolerance: f64) -> bool {
    (a.x - b.x).hypot(a.y - b.y) <= tolerance
}

/// Join triangle/contour intersections into 3D polylines. Endpoints are keyed in XY
/// because every segment on one contour level has the same elevation.
fn join_contour_segments(segments: &[(Vec3, Vec3)], tolerance: f64) -> Vec<Vec<Vec3>> {
    let key = |p: Vec3| -> (i64, i64) { ((p.x / tolerance).round() as i64, (p.y / tolerance).round() as i64) };
    let mut adjacency: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, (a, b)) in segments.iter().enumerate() {
        adjacency.entry(key(*a)).or_default().push(i);
        adjacency.entry(key(*b)).or_default().push(i);
    }
    let mut used = vec![false; segments.len()];
    let mut result = Vec::new();
    for seed in 0..segments.len() {
        if used[seed] {
            continue;
        }
        used[seed] = true;
        let (a, b) = segments[seed];
        let mut chain = vec![a, b];
        extend_contour_chain(&mut chain, &mut used, segments, &adjacency, tolerance, true, &key);
        extend_contour_chain(&mut chain, &mut used, segments, &adjacency, tolerance, false, &key);
        result.push(chain);
    }
    result
}

fn extend_contour_chain<F>(
    chain: &mut Vec<Vec3>,
    used: &mut [bool],
    segments: &[(Vec3, Vec3)],
    adjacency: &HashMap<(i64, i64), Vec<usize>>,
    tolerance: f64,
    at_front: bool,
    key: &F,
) where
    F: Fn(Vec3) -> (i64, i64),
{
    while let Some(endpoint) = if at_front { chain.first().copied() } else { chain.last().copied() } {
        let Some(candidates) = adjacency.get(&key(endpoint)) else {
            break;
        };
        let next = candidates
            .iter()
            .copied()
            .find(|i| !used[*i] && (near_xy(segments[*i].0, endpoint, tolerance) || near_xy(segments[*i].1, endpoint, tolerance)));
        let Some(i) = next else {
            break;
        };
        used[i] = true;
        let (a, b) = segments[i];
        let other = if near_xy(a, endpoint, tolerance) { b } else { a };
        if at_front {
            chain.insert(0, other);
        } else {
            chain.push(other);
        }
    }
}

fn create_surface(s: &mut Session, points: &[Vec3]) -> Result<Value> {
    let triangles = delaunay(points).ok_or_else(|| bad("mnt", "the points are collinear or do not define a valid terrain surface"))?;
    if triangles.is_empty() {
        return Err(bad("mnt", "no triangles could be generated from these points"));
    }
    let mut handles = Vec::with_capacity(triangles.len());
    for [a, b, c] in &triangles {
        let corners = [points[*a], points[*b], points[*c], points[*c]];
        handles.push(s.add_entity(EntityKind::Face3d(Face3d { corners, hidden_edges: 0b0100 }))?.hex());
    }
    Ok(json!({ "handles": handles, "points": points.len(), "triangles": triangles.len() }))
}

fn validate_unique_xy(points: &[Vec3]) -> std::result::Result<(), String> {
    for i in 0..points.len() {
        if points[..i].iter().any(|v| v.x == points[i].x && v.y == points[i].y) {
            return Err(format!("two points have the same XY position (point {})", i + 1));
        }
    }
    Ok(())
}

/// Parse common French survey exports: X;Y;Z, ID;X;Y;Z, comma CSV, TSV or whitespace.
/// A non-numeric first row is treated as a column header; subsequent malformed rows fail.
fn parse_survey_points(data: &str) -> std::result::Result<Vec<Vec3>, String> {
    let first = data
        .lines()
        .find(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .ok_or_else(|| "the import data is empty".to_string())?;
    let delimiter = if first.contains(';') {
        Some(';')
    } else if first.contains('\t') {
        Some('\t')
    } else if first.contains(',') {
        Some(',')
    } else {
        None
    };
    let mut points = Vec::new();
    let mut header_skipped = false;
    for (line_idx, raw) in data.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = match delimiter {
            Some(d) => line.split(d).map(str::trim).collect(),
            None => line.split_whitespace().collect(),
        };
        let coords = match fields.len() {
            3 => &fields[..],
            4 => &fields[1..], // common point-number, X, Y, Z exports
            _ => {
                if points.is_empty() && !header_skipped {
                    header_skipped = true;
                    continue;
                }
                return Err(format!("line {}: expected X,Y,Z or ID,X,Y,Z", line_idx + 1));
            }
        };
        let parsed: Option<Vec<f64>> = coords.iter().map(|v| parse_coordinate(v)).collect();
        let Some(v) = parsed else {
            if points.is_empty() && !header_skipped {
                header_skipped = true;
                continue;
            }
            return Err(format!("line {}: invalid numeric coordinate", line_idx + 1));
        };
        let point = Vec3::new(v[0], v[1], v[2]);
        if !point.is_finite() {
            return Err(format!("line {}: non-finite coordinate", line_idx + 1));
        }
        points.push(point);
        if points.len() > MAX_POINTS {
            return Err(format!("at most {MAX_POINTS} points are accepted per surface"));
        }
    }
    if points.len() < 3 {
        return Err("at least three valid survey points are required".into());
    }
    validate_unique_xy(&points)?;
    Ok(points)
}

fn parse_coordinate(value: &str) -> Option<f64> {
    let cleaned = value.trim().trim_matches('"').replace(',', ".");
    cleaned.parse::<f64>().ok()
}

#[derive(Clone, Copy)]
struct Tri(usize, usize, usize);

fn orient(a: Vec3, b: Vec3, c: Vec3) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// Bowyer-Watson incremental Delaunay triangulation in XY; elevations are retained unchanged.
fn delaunay(input: &[Vec3]) -> Option<Vec<[usize; 3]>> {
    let n = input.len();
    let (min_x, max_x, min_y, max_y) =
        input.iter().fold((f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY), |(lx, hx, ly, hy), p| {
            (lx.min(p.x), hx.max(p.x), ly.min(p.y), hy.max(p.y))
        });
    let span = (max_x - min_x).max(max_y - min_y);
    if !span.is_finite() || span <= 0.0 {
        return None;
    }
    let cx = min_x + (max_x - min_x) * 0.5;
    let cy = min_y + (max_y - min_y) * 0.5;
    let mut pts = input.to_vec();
    pts.extend([
        Vec3::new(cx - 32.0 * span, cy - 16.0 * span, 0.0),
        Vec3::new(cx + 32.0 * span, cy - 16.0 * span, 0.0),
        Vec3::new(cx, cy + 32.0 * span, 0.0),
    ]);
    let mut tris = vec![Tri(n, n + 1, n + 2)];
    for pi in 0..n {
        let mut bad = Vec::new();
        for (ti, t) in tris.iter().enumerate() {
            if in_circumcircle(pts[pi], pts[t.0], pts[t.1], pts[t.2]) {
                bad.push(ti);
            }
        }
        if bad.is_empty() {
            continue;
        }
        let mut edges: Vec<(usize, usize, usize)> = Vec::new();
        for &ti in &bad {
            let t = tris[ti];
            for (a, b) in [(t.0, t.1), (t.1, t.2), (t.2, t.0)] {
                if let Some(e) = edges.iter_mut().find(|e| (e.0 == b && e.1 == a) || (e.0 == a && e.1 == b)) {
                    e.2 += 1;
                } else {
                    edges.push((a, b, 1));
                }
            }
        }
        for &ti in bad.iter().rev() {
            tris.swap_remove(ti);
        }
        for (a, b, count) in edges {
            if count == 1 {
                let o = orient(pts[a], pts[b], pts[pi]);
                if o.abs() > f64::EPSILON {
                    if o > 0.0 {
                        tris.push(Tri(a, b, pi));
                    } else {
                        tris.push(Tri(b, a, pi));
                    }
                }
            }
        }
    }
    let out: Vec<[usize; 3]> = tris
        .into_iter()
        .filter_map(|t| {
            if t.0 >= n || t.1 >= n || t.2 >= n {
                return None;
            }
            (orient(pts[t.0], pts[t.1], pts[t.2]).abs() > f64::EPSILON).then_some([t.0, t.1, t.2])
        })
        .collect();
    (!out.is_empty()).then_some(out)
}

fn in_circumcircle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> bool {
    let (ax, ay) = (a.x - p.x, a.y - p.y);
    let (bx, by) = (b.x - p.x, b.y - p.y);
    let (cx, cy) = (c.x - p.x, c.y - p.y);
    let det = (ax * ax + ay * ay) * (bx * cy - cx * by) - (bx * bx + by * by) * (ax * cy - cx * ay) + (cx * cx + cy * cy) * (ax * by - bx * ay);
    let o = orient(a, b, c);
    if o > 0.0 { det >= 0.0 } else { det <= 0.0 }
}

struct MntElevationM;

impl super::Interactive for MntElevationM {
    fn name(&self) -> &'static str {
        "MNTELEVATION"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Specify XY point on terrain", Accept::POINT)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Cancel | Input::Enter => Ok(Step::Done),
            Input::Point(pt) => {
                let _ = run_mnt_elevation(s, &json!({ "point": [pt.x, pt.y] }))?;
                Ok(Step::Continue)
            }
            _ => Ok(Step::Continue),
        }
    }
}

fn terrain_faces(s: &Session) -> Result<Vec<[Vec3; 3]>> {
    let faces: Vec<[Vec3; 3]> = s
        .doc()?
        .model
        .iter()
        .filter_map(|entity| {
            if let EntityKind::Face3d(face) = &entity.kind {
                let c = face.corners;
                Some([c[0], c[1], c[2]])
            } else {
                None
            }
        })
        .filter(|v| v.iter().all(|q| q.is_finite()))
        .collect();
    Ok(faces)
}

fn triangle_barycentric(tri: [Vec3; 3], xy: Vec2) -> Option<(f64, f64, f64)> {
    let [a, b, c] = tri;
    let denom = (b.y - c.y) * (a.x - c.x) + (c.x - b.x) * (a.y - c.y);
    if !denom.is_finite() || denom.abs() <= 1e-12 {
        return None;
    }
    let w0 = ((b.y - c.y) * (xy.x - c.x) + (c.x - b.x) * (xy.y - c.y)) / denom;
    let w1 = ((c.y - a.y) * (xy.x - c.x) + (a.x - c.x) * (xy.y - c.y)) / denom;
    let w2 = 1.0 - w0 - w1;
    (w0.is_finite() && w1.is_finite() && w2.is_finite()).then_some((w0, w1, w2))
}

fn interpolate_z_on_triangle(tri: [Vec3; 3], xy: Vec2) -> Option<f64> {
    let [a, b, c] = tri;
    let (w0, w1, w2) = triangle_barycentric(tri, xy)?;
    let z = w0 * a.z + w1 * b.z + w2 * c.z;
    z.is_finite().then_some(z)
}

fn interpolate_on_triangle(tri: [Vec3; 3], xy: Vec2) -> Option<(f64, f64)> {
    let [a, b, c] = tri;
    let (w0, w1, w2) = triangle_barycentric(tri, xy)?;
    let eps = -1e-9;
    if w0 >= eps && w1 >= eps && w2 >= eps {
        let z = w0 * a.z + w1 * b.z + w2 * c.z;
        let slope = triangle_slope_pct(tri);
        Some((z, slope))
    } else {
        None
    }
}

fn triangle_slope_pct(tri: [Vec3; 3]) -> f64 {
    let u = tri[1] - tri[0];
    let v = tri[2] - tri[0];
    let nx = u.y * v.z - u.z * v.y;
    let ny = u.z * v.x - u.x * v.z;
    let nz = (u.x * v.y - u.y * v.x).abs();
    if nz <= 1e-12 {
        return 0.0;
    }
    ((nx * nx + ny * ny).sqrt() / nz) * 100.0
}

fn run_mnt_elevation(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mntelevation";
    let pt = super::point_req(cmd, p, "point")?;
    let faces = terrain_faces(s)?;
    if faces.is_empty() {
        return Err(bad(cmd, "no 3DFACE terrain triangles were found in model space"));
    }
    for tri in &faces {
        if let Some((z, slope)) = interpolate_on_triangle(*tri, pt) {
            s.echo(format!("X={:.3}, Y={:.3} -> Z={:.3}, Slope={:.2}%", pt.x, pt.y, z, slope));
            return Ok(json!({ "x": pt.x, "y": pt.y, "z": z, "slopePct": slope, "found": true }));
        }
    }
    s.echo(format!("X={:.3}, Y={:.3} -> outside terrain surface", pt.x, pt.y));
    Ok(json!({ "x": pt.x, "y": pt.y, "z": Value::Null, "slopePct": Value::Null, "found": false }))
}

fn run_mnt_stats(s: &mut Session, _p: &Value) -> Result<Value> {
    let faces = terrain_faces(s)?;
    if faces.is_empty() {
        s.echo("MNT: no 3DFACE terrain triangles found in model space.");
        return Ok(json!({
            "triangles": 0,
            "area2d": 0.0,
            "area3d": 0.0,
            "minZ": Value::Null,
            "maxZ": Value::Null,
            "meanZ": Value::Null,
            "minSlopePct": Value::Null,
            "maxSlopePct": Value::Null,
            "meanSlopePct": Value::Null,
        }));
    }
    let mut area2d = 0.0;
    let mut area3d = 0.0;
    let mut min_z = f64::INFINITY;
    let mut max_z = f64::NEG_INFINITY;
    let mut sum_z_area = 0.0;
    let mut min_slope = f64::INFINITY;
    let mut max_slope = f64::NEG_INFINITY;
    let mut sum_slope_area = 0.0;

    for tri in &faces {
        let a2 = 0.5 * orient(tri[0], tri[1], tri[2]).abs();
        let u = tri[1] - tri[0];
        let v = tri[2] - tri[0];
        let cross = Vec3::new(u.y * v.z - u.z * v.y, u.z * v.x - u.x * v.z, u.x * v.y - u.y * v.x);
        let a3 = 0.5 * cross.len();
        let slope = triangle_slope_pct(*tri);
        let mean_tri_z = (tri[0].z + tri[1].z + tri[2].z) / 3.0;
        for q in tri {
            min_z = min_z.min(q.z);
            max_z = max_z.max(q.z);
        }
        min_slope = min_slope.min(slope);
        max_slope = max_slope.max(slope);
        area2d += a2;
        area3d += a3;
        sum_z_area += mean_tri_z * a2;
        sum_slope_area += slope * a2;
    }
    let mean_z = if area2d > 1e-12 { sum_z_area / area2d } else { 0.0 };
    let mean_slope = if area2d > 1e-12 { sum_slope_area / area2d } else { 0.0 };
    s.echo(format!(
        "MNT: {} triangles | 2D area {:.2}, 3D area {:.2} | Z [{:.3} .. {:.3}] | Mean slope {:.2}%",
        faces.len(),
        area2d,
        area3d,
        min_z,
        max_z,
        mean_slope
    ));
    Ok(json!({
        "triangles": faces.len(),
        "area2d": area2d,
        "area3d": area3d,
        "minZ": min_z,
        "maxZ": max_z,
        "meanZ": mean_z,
        "minSlopePct": min_slope,
        "maxSlopePct": max_slope,
        "meanSlopePct": mean_slope,
    }))
}

fn triangle_cut_fill_against_datum(tri: [Vec3; 3], datum: f64) -> (f64, f64) {
    let h = [tri[0].z - datum, tri[1].z - datum, tri[2].z - datum];
    let above: Vec<usize> = (0..3).filter(|&i| h[i] >= 0.0).collect();
    let below: Vec<usize> = (0..3).filter(|&i| h[i] < 0.0).collect();
    let area = |p0: Vec3, p1: Vec3, p2: Vec3| 0.5 * orient(p0, p1, p2).abs();
    if below.is_empty() {
        return (area(tri[0], tri[1], tri[2]) * (h[0] + h[1] + h[2]) / 3.0, 0.0);
    }
    if above.is_empty() {
        return (0.0, area(tri[0], tri[1], tri[2]) * (-(h[0] + h[1] + h[2])) / 3.0);
    }
    // Split triangle along h == 0: either 1 vertex above and 2 below, or 1 below and 2 above.
    let (single_idx, pair_a, pair_b, single_is_cut) =
        if above.len() == 1 { (above[0], below[0], below[1], true) } else { (below[0], above[0], above[1], false) };
    let interp = |i: usize, j: usize| -> Vec3 {
        let t = h[i] / (h[i] - h[j]);
        Vec3::new(tri[i].x + (tri[j].x - tri[i].x) * t, tri[i].y + (tri[j].y - tri[i].y) * t, datum)
    };
    let q_a = interp(single_idx, pair_a);
    let q_b = interp(single_idx, pair_b);
    let v_single = area(tri[single_idx], q_a, q_b) * h[single_idx].abs() / 3.0;
    let v_quad =
        area(q_a, tri[pair_a], tri[pair_b]) * (h[pair_a].abs() + h[pair_b].abs()) / 3.0 + area(q_a, tri[pair_b], q_b) * h[pair_b].abs() / 3.0;
    if single_is_cut { (v_single, v_quad) } else { (v_quad, v_single) }
}

fn run_mnt_volume(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mntvolume";
    let datum = p.get("datum").and_then(Value::as_f64).unwrap_or(0.0);
    if !datum.is_finite() {
        return Err(bad(cmd, "`datum` must be a finite number"));
    }
    let faces = terrain_faces(s)?;
    if faces.is_empty() {
        return Err(bad(cmd, "no 3DFACE terrain triangles were found in model space"));
    }
    let mut cut = 0.0;
    let mut fill = 0.0;
    let mut area2d = 0.0;
    for tri in &faces {
        area2d += 0.5 * orient(tri[0], tri[1], tri[2]).abs();
        let (c, f) = triangle_cut_fill_against_datum(*tri, datum);
        cut += c;
        fill += f;
    }
    let net = cut - fill;
    s.echo(format!("Volume (datum Z={:.3}): Cut={:.3}, Fill={:.3}, Net={:.3}", datum, cut, fill, net));
    Ok(json!({
        "datum": datum,
        "cutVolume": cut,
        "fillVolume": fill,
        "netVolume": net,
        "area2d": area2d,
        "triangles": faces.len(),
    }))
}

fn run_mnt_profile(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mntprofile";
    let faces = terrain_faces(s)?;
    if faces.is_empty() {
        return Err(bad(cmd, "no 3DFACE terrain triangles were found in model space"));
    }
    let path: Vec<Vec2> = if let Some(arr) = p.get("points").and_then(Value::as_array) {
        let mut pts = Vec::with_capacity(arr.len());
        for (i, item) in arr.iter().enumerate() {
            let a = item.as_array().filter(|a| a.len() >= 2).ok_or_else(|| bad(cmd, format!("point {} must be [x, y]", i + 1)))?;
            let (Some(x), Some(y)) = (a[0].as_f64(), a[1].as_f64()) else {
                return Err(bad(cmd, format!("point {} is not numeric", i + 1)));
            };
            if !x.is_finite() || !y.is_finite() {
                return Err(bad(cmd, format!("point {} is not finite", i + 1)));
            }
            pts.push(Vec2::new(x, y));
        }
        pts
    } else {
        let hs = super::targets(s, p)?;
        let doc = s.doc()?;
        let mut found = None;
        for h in hs {
            if let Some(e) = doc.entity(h) {
                match &e.kind {
                    EntityKind::Line(l) => {
                        found = Some(vec![l.a.xy(), l.b.xy()]);
                        break;
                    }
                    EntityKind::LwPolyline(pl) if pl.vertices.len() >= 2 => {
                        let mut pts: Vec<Vec2> = pl.vertices.iter().map(|v| v.p).collect();
                        if pl.closed {
                            pts.push(pts[0]);
                        }
                        found = Some(pts);
                        break;
                    }
                    EntityKind::Polyline3d(pl) if pl.points.len() >= 2 => {
                        let mut pts: Vec<Vec2> = pl.points.iter().map(|q| q.xy()).collect();
                        if pl.closed {
                            pts.push(pts[0]);
                        }
                        found = Some(pts);
                        break;
                    }
                    _ => {}
                }
            }
        }
        found.ok_or_else(|| bad(cmd, "provide `points: [[x,y], ...]` or select a Line/Polyline"))?
    };
    if path.len() < 2 {
        return Err(bad(cmd, "profile path needs at least two vertices"));
    }
    let step = p.get("step").and_then(Value::as_f64).unwrap_or(1.0);
    if !step.is_finite() || step <= 0.0 {
        return Err(bad(cmd, "`step` must be a positive finite number"));
    }
    let drape = p.get("drape").and_then(Value::as_bool).unwrap_or(true);

    let mut samples = Vec::new();
    let mut station = 0.0;
    for seg in path.windows(2) {
        let (a, b) = (seg[0], seg[1]);
        let seg_len = a.dist(b);
        if seg_len <= 1e-12 {
            continue;
        }
        let n = ((seg_len / step).ceil() as usize).clamp(1, 10_000);
        for i in 0..=n {
            if !samples.is_empty() && i == 0 {
                continue;
            }
            let t = i as f64 / n as f64;
            let xy = Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
            let s_pos = station + seg_len * t;
            if let Some((z, _)) = faces.iter().find_map(|tri| interpolate_on_triangle(*tri, xy)) {
                samples.push(Vec3::new(xy.x, xy.y, z));
                let _ = s_pos;
            }
        }
        station += seg_len;
    }
    if samples.len() < 2 {
        return Err(bad(cmd, "profile path does not intersect enough terrain triangles"));
    }

    let mut out_samples = Vec::with_capacity(samples.len());
    let mut st = 0.0;
    for (i, q) in samples.iter().enumerate() {
        if i > 0 {
            st += samples[i - 1].xy().dist(q.xy());
        }
        out_samples.push(json!({ "station": st, "x": q.x, "y": q.y, "z": q.z }));
    }

    let handle = if drape { Some(s.add_entity(EntityKind::Polyline3d(Polyline3d { points: samples, closed: false }))?.hex()) } else { None };
    Ok(json!({ "samples": out_samples, "handle": handle }))
}

fn run_mnt_export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "mntexport";
    let faces = terrain_faces(s)?;
    if faces.is_empty() {
        return Err(bad(cmd, "no 3DFACE terrain triangles were found in model space"));
    }
    let fmt = p.get("format").and_then(Value::as_str).unwrap_or("obj").to_ascii_lowercase();
    let mut text = String::new();
    match fmt.as_str() {
        "obj" => {
            for (i, tri) in faces.iter().enumerate() {
                for v in tri {
                    text.push_str(&format!("v {:.6} {:.6} {:.6}\n", v.x, v.y, v.z));
                }
                let base = i * 3 + 1;
                text.push_str(&format!("f {} {} {}\n", base, base + 1, base + 2));
            }
        }
        "csv" => {
            text.push_str("ax,ay,az,bx,by,bz,cx,cy,cz\n");
            for tri in &faces {
                text.push_str(&format!(
                    "{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}\n",
                    tri[0].x, tri[0].y, tri[0].z, tri[1].x, tri[1].y, tri[1].z, tri[2].x, tri[2].y, tri[2].z
                ));
            }
        }
        _ => return Err(bad(cmd, "`format` must be \"obj\" or \"csv\"")),
    }
    let path_out = p.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    if let Some(out_path) = path_out {
        crate::file_access::check_write(out_path).map_err(|e| bad(cmd, e))?;
        std::fs::write(out_path, &text).map_err(|e| bad(cmd, format!("cannot write `{out_path}`: {e}")))?;
    }
    Ok(json!({ "format": fmt, "triangles": faces.len(), "text": text, "path": path_out }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangulates_a_square_into_two_faces() {
        let p = [Vec3::new(0.0, 0.0, 1.0), Vec3::new(10.0, 0.0, 2.0), Vec3::new(10.0, 10.0, 3.0), Vec3::new(0.0, 10.0, 4.0)];
        let t = delaunay(&p).unwrap();
        assert_eq!(t.len(), 2);
        assert!(t.iter().all(|f| f.iter().all(|i| *i < p.len())));
    }

    #[test]
    fn parses_french_semicolon_csv_with_decimal_commas_and_header() {
        let data = "Numero;X;Y;Z\n1;100,25;200,50;12,75\n2;110,25;200,50;13,00\n3;100,25;210,50;14,25";
        let p = parse_survey_points(data).unwrap();
        assert_eq!(p.len(), 3);
        assert!((p[0].x - 100.25).abs() < 1e-9);
        assert!((p[0].z - 12.75).abs() < 1e-9);
    }

    #[test]
    fn parses_whitespace_xyz_without_header() {
        let p = parse_survey_points("0 0 1\n10 0 2\n0 10 3").unwrap();
        assert_eq!(p.len(), 3);
        assert_eq!(p[2].z, 3.0);
    }

    #[test]
    fn rejects_duplicate_xy_in_import() {
        let data = "X;Y;Z\n0;0;1\n10;0;2\n0;0;3";
        assert!(parse_survey_points(data).unwrap_err().contains("same XY"));
    }

    #[test]
    fn clips_triangle_to_convex_square_boundary() {
        let tri = [Vec3::new(-1.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 3.0), Vec3::new(0.0, 2.0, 2.0)];
        let boundary = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        let clipped = clip_triangle_to_convex_boundary(tri, &boundary);
        assert!(clipped.len() >= 3);
        assert!(clipped.iter().all(|p| p.x >= -1e-9 && p.x <= 1.0 + 1e-9 && p.y >= -1e-9 && p.y <= 1.0 + 1e-9));
    }

    #[test]
    fn detects_concave_boundary() {
        let boundary =
            [Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 2.0, 0.0), Vec3::new(0.0, 2.0, 0.0)];
        assert!(!is_convex_polygon(&boundary));
    }

    #[test]
    fn rejects_collinear_points() {
        let p = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 2.0, 0.0)];
        assert!(delaunay(&p).is_none());
    }

    #[test]
    fn interpolates_elevation_and_slope_on_triangle() {
        let tri = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(10.0, 0.0, 12.0), Vec3::new(0.0, 10.0, 10.0)];
        let (z, slope) = interpolate_on_triangle(tri, Vec2::new(5.0, 2.5)).unwrap();
        assert!((z - 11.0).abs() < 1e-9);
        assert!((slope - 20.0).abs() < 1e-9);
    }

    #[test]
    fn computes_exact_cut_and_fill_volume_across_datum() {
        // Right triangle in XY of area 50; Z goes from 0 at x=0 to 2 at x=10.
        // Against datum=1.0: half is cut (x in [5,10]), half is fill (x in [0,5]).
        let tri = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 2.0), Vec3::new(0.0, 10.0, 0.0)];
        let (cut, fill) = triangle_cut_fill_against_datum(tri, 1.0);
        assert!(cut > 0.0 && fill > 0.0);
        // Signed integral over triangle: mean Z = (0+2+0)/3 = 2/3, datum = 1 -> net = 50 * (2/3 - 1) = -50/3
        assert!(((cut - fill) - (-50.0 / 3.0)).abs() < 1e-9);
    }
}
