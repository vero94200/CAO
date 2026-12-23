//! Point cloud import, export, filtering/decimation, and statistics commands.

use cadcraft_doc::{EntityKind, Handle, Point as DocPoint};
use cadcraft_geom::Vec3;
use serde_json::{Value, json};
use std::collections::HashMap;

use super::machines::{SelOutcome, SelectPhase, SelectRun};
use super::{CommandSpec, bad, has_doc};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

const MAX_CLOUD_POINTS: usize = 250_000;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("pcimport", "Import point cloud (XYZ/CSV/PTS)", run_pc_import)
            .enabled(has_doc)
            .interactive(|_| Ok(Box::new(PcImportM)))
            .menu(&["Terrassement", "Point Cloud", "Import (XYZ/CSV/PTS)"])
            .params("{path?: string, data?: string, layer?: string, stride?: integer >= 1, voxelSize?: number > 0, zMin?: number, zMax?: number}"),
        CommandSpec::new("pcexport", "Export point cloud (CSV/XYZ)", run_pc_export)
            .enabled(has_doc)
            .noundo()
            .interactive(|_| Ok(Box::new(PcExportM::default())))
            .menu(&["Terrassement", "Point Cloud", "Export (CSV/XYZ)"])
            .params("{handles?, format?: \"csv\" | \"xyz\", path?: string, delimiter?: string, precision?: integer 0..10, header?: bool}"),
        CommandSpec::new("pcfilter", "Filter or decimate point cloud", run_pc_filter)
            .enabled(has_doc)
            .interactive(|_| Ok(Box::new(PcFilterM::default())))
            .menu(&["Terrassement", "Point Cloud", "Filter / Decimate"])
            .params("{handles?, voxelSize?: number > 0, zMin?: number, zMax?: number, deduplicateTol?: number > 0, zSigma?: number > 0}"),
        CommandSpec::new("pcstats", "Point cloud statistics", run_pc_stats)
            .enabled(has_doc)
            .noundo()
            .interactive(|_| Ok(Box::new(SelectRun::new("pcstats", "PCSTATS"))))
            .menu(&["Terrassement", "Point Cloud", "Statistics"])
            .params("{handles?} -> {count, min, max, span, meanZ, stdDevZ, area2d, density}"),
    ]
}

struct PcImportM;

impl Interactive for PcImportM {
    fn name(&self) -> &'static str {
        "PCIMPORT"
    }

    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Specify XYZ/CSV/PTS point cloud file path", Accept::TEXT)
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
                let r = run_pc_import(s, &json!({ "path": path }))?;
                s.echo(format!("PCIMPORT: {} of {} points imported.", r["imported"], r["parsed"]));
                Ok(Step::Done)
            }
            _ => Ok(Step::Continue),
        }
    }
}

#[derive(Default)]
struct PcExportM {
    sel: SelectPhase,
    ready: bool,
    format: Option<String>,
}

impl Interactive for PcExportM {
    fn name(&self) -> &'static str {
        "PCEXPORT"
    }

    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        self.ready = self.sel.done;
        Ok(Step::Continue)
    }

    fn prompt(&self, s: &Session) -> Prompt {
        if !self.ready {
            self.sel.prompt()
        } else if self.format.is_none() {
            Prompt::new("Export format", Accept::TEXT).kw(&["CSV", "XYZ"]).default("CSV")
        } else {
            Prompt::new("Output file path", Accept::TEXT)
                .default(default_export_path(s, self.format.as_deref().unwrap_or("csv")))
        }
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let Input::Cancel = i {
            return Ok(Step::Cancel);
        }
        if !self.ready {
            return match self.sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Empty => Ok(Step::Done),
                SelOutcome::Done(_) => {
                    self.ready = true;
                    Ok(Step::Continue)
                }
            };
        }
        if self.format.is_none() {
            let format = match i {
                Input::Enter => "csv".to_string(),
                Input::Keyword(k) | Input::Text(k) => k.trim().to_ascii_lowercase(),
                _ => return Ok(Step::Continue),
            };
            if format != "csv" && format != "xyz" {
                return Err(bad("pcexport", "enter CSV or XYZ"));
            }
            self.format = Some(format);
            return Ok(Step::Continue);
        }
        let format = self.format.as_deref().unwrap_or("csv");
        let path = match i {
            Input::Enter => default_export_path(s, format),
            Input::Text(path) | Input::Keyword(path) if !path.trim().is_empty() => {
                path.trim().trim_matches('"').to_string()
            }
            _ => return Ok(Step::Continue),
        };
        let r = run_pc_export(s, &json!({ "format": format, "path": path }))?;
        s.echo(format!("PCEXPORT: {} points written to {}.", r["count"], r["path"]));
        Ok(Step::Done)
    }
}

#[derive(Default)]
struct PcFilterM {
    sel: SelectPhase,
    ready: bool,
    option: Option<&'static str>,
    params: serde_json::Map<String, Value>,
}

impl Interactive for PcFilterM {
    fn name(&self) -> &'static str {
        "PCFILTER"
    }

    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        self.ready = self.sel.done;
        Ok(Step::Continue)
    }

    fn prompt(&self, _s: &Session) -> Prompt {
        if !self.ready {
            return self.sel.prompt();
        }
        match self.option {
            Some("voxelSize") => Prompt::new("Voxel size (Enter to clear)", Accept::NUMBER),
            Some("zMin") => Prompt::new("Minimum Z (Enter to clear)", Accept::NUMBER),
            Some("zMax") => Prompt::new("Maximum Z (Enter to clear)", Accept::NUMBER),
            Some("deduplicateTol") => Prompt::new("Deduplication tolerance (Enter to clear)", Accept::NUMBER),
            Some("zSigma") => Prompt::new("Z sigma limit (Enter to clear)", Accept::NUMBER),
            _ => Prompt::new("Filter option", Accept::TEXT)
                .kw(&["Voxel size", "Z minimum", "Z maximum", "Deduplicate", "Z sigma", "Apply"])
                .default("Apply"),
        }
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let Input::Cancel = i {
            return Ok(Step::Cancel);
        }
        if !self.ready {
            return match self.sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Empty => Ok(Step::Done),
                SelOutcome::Done(_) => {
                    self.ready = true;
                    Ok(Step::Continue)
                }
            };
        }
        if let Some(key) = self.option {
            return match i {
                Input::Enter => {
                    self.params.remove(key);
                    self.option = None;
                    Ok(Step::Continue)
                }
                Input::Text(t) => {
                    let value = crate::units::parse_distance(&t)
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| bad("pcfilter", "enter a valid number"))?;
                    if !matches!(key, "zMin" | "zMax") && value <= 0.0 {
                        return Err(bad("pcfilter", "enter a positive number"));
                    }
                    self.params.insert(key.to_string(), json!(value));
                    self.option = None;
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            };
        }
        let option = match i {
            Input::Enter => Some("apply"),
            Input::Keyword(k) | Input::Text(k) => filter_option(&k),
            _ => None,
        };
        match option {
            Some("apply") => {
                let r = run_pc_filter(s, &Value::Object(self.params.clone()))?;
                s.set_selection(Vec::new());
                s.echo(format!("PCFILTER: {} points before, {} after, {} removed.", r["before"], r["after"], r["removed"]));
                Ok(Step::Done)
            }
            Some(key) => {
                self.option = Some(key);
                Ok(Step::Continue)
            }
            None => {
                s.echo("Choose Voxel size, Z minimum, Z maximum, Deduplicate, Z sigma or Apply.");
                Ok(Step::Continue)
            }
        }
    }
}

fn filter_option(text: &str) -> Option<&'static str> {
    match text.trim().to_ascii_lowercase().as_str() {
        "voxel size" | "voxel" | "voxelsize" => Some("voxelSize"),
        "z minimum" | "zmin" => Some("zMin"),
        "z maximum" | "zmax" => Some("zMax"),
        "deduplicate" | "deduplicatetol" => Some("deduplicateTol"),
        "z sigma" | "zsigma" => Some("zSigma"),
        "apply" => Some("apply"),
        _ => None,
    }
}

fn default_export_path(s: &Session, format: &str) -> String {
    let base = s.state().ok().and_then(|st| st.path.clone()).unwrap_or_else(|| format!("point-cloud.{format}"));
    std::path::Path::new(&base).with_extension(format).to_string_lossy().into_owned()
}

fn target_points(s: &Session, p: &Value) -> Result<Vec<(Handle, Vec3)>> {
    let doc = s.doc()?;
    let explicit: Option<Vec<Handle>> = p.get("handles").and_then(Value::as_array).map(|arr| {
        arr.iter()
            .filter_map(|v| v.as_str().and_then(Handle::parse_hex).or_else(|| v.as_u64().map(Handle)))
            .collect()
    });
    let handles: Vec<Handle> = match explicit {
        Some(hs) => hs,
        None => {
            let sel = s.selection();
            if sel.is_empty() {
                doc.model.iter().map(|e| e.handle).collect()
            } else {
                sel.to_vec()
            }
        }
    };
    let mut out = Vec::new();
    for h in handles {
        if let Some(e) = doc.entity(h)
            && let EntityKind::Point(pt) = &e.kind
            && pt.p.is_finite()
        {
            out.push((h, pt.p));
        }
    }
    Ok(out)
}

fn parse_cloud_points(data: &str) -> std::result::Result<Vec<Vec3>, String> {
    let mut lines = data
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("//"));
    let first = lines.next().ok_or_else(|| "the point cloud data is empty".to_string())?;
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
    let mut skipped_first = false;
    for (idx, line) in std::iter::once(first).chain(lines).enumerate() {
        let fields: Vec<&str> = match delimiter {
            Some(d) => line.split(d).map(str::trim).collect(),
            None => line.split_whitespace().collect(),
        };
        // PTS files often start with a single-integer point count line.
        if idx == 0 && fields.len() == 1 && fields[0].parse::<usize>().is_ok() {
            skipped_first = true;
            continue;
        }
        let coords = match fields.len() {
            3 => &fields[..3],
            // ID X Y Z or X Y Z Intensity / R G B
            4 => {
                if parse_num(fields[0]).is_some() && parse_num(fields[1]).is_some() && parse_num(fields[2]).is_some() {
                    // Prefer X,Y,Z,Intensity when all 4 are numeric unless first looks like an integer ID?
                    // Standard XYZI has X,Y,Z in [0..3]; if header wasn't present, X,Y,Z is columns 0..3.
                    &fields[..3]
                } else {
                    &fields[1..4]
                }
            }
            n if n >= 5 => &fields[..3],
            _ => {
                if points.is_empty() && !skipped_first {
                    skipped_first = true;
                    continue;
                }
                return Err(format!("line {}: expected at least 3 coordinates (X, Y, Z)", idx + 1));
            }
        };
        let Some(x) = parse_num(coords[0]) else {
            if points.is_empty() && !skipped_first {
                skipped_first = true;
                continue;
            }
            return Err(format!("line {}: invalid X coordinate", idx + 1));
        };
        let Some(y) = parse_num(coords[1]) else {
            if points.is_empty() && !skipped_first {
                skipped_first = true;
                continue;
            }
            return Err(format!("line {}: invalid Y coordinate", idx + 1));
        };
        let Some(z) = parse_num(coords[2]) else {
            if points.is_empty() && !skipped_first {
                skipped_first = true;
                continue;
            }
            return Err(format!("line {}: invalid Z coordinate", idx + 1));
        };
        let pt = Vec3::new(x, y, z);
        if !pt.is_finite() {
            return Err(format!("line {}: non-finite coordinate", idx + 1));
        }
        points.push(pt);
        if points.len() > MAX_CLOUD_POINTS {
            return Err(format!("point cloud exceeds {MAX_CLOUD_POINTS} points; use stride or split the file"));
        }
    }
    if points.is_empty() {
        return Err("no valid 3D points found in point cloud data".into());
    }
    Ok(points)
}

fn parse_num(s: &str) -> Option<f64> {
    let cleaned = s.trim().trim_matches('"').replace(',', ".");
    cleaned.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn number_param(cmd: &str, p: &Value, key: &str) -> Result<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|v| v.is_finite())
            .map(Some)
            .ok_or_else(|| bad(cmd, format!("`{key}` must be a finite number"))),
    }
}

fn voxel_decimate<T: Copy>(items: &[(T, Vec3)], voxel: f64) -> Vec<(T, Vec3)> {
    let mut cells: HashMap<(i64, i64, i64), Vec<(T, Vec3)>> = HashMap::new();
    for &(tag, p) in items {
        let key = (
            (p.x / voxel).floor() as i64,
            (p.y / voxel).floor() as i64,
            (p.z / voxel).floor() as i64,
        );
        cells.entry(key).or_default().push((tag, p));
    }
    let mut out = Vec::with_capacity(cells.len());
    for (_, group) in cells {
        let n = group.len() as f64;
        let centroid = group.iter().fold(Vec3::ZERO, |acc, (_, p)| acc + *p) * (1.0 / n);
        if let Some(best) = group
            .into_iter()
            .min_by(|(_, a), (_, b)| (*a - centroid).len().total_cmp(&(*b - centroid).len()))
        {
            out.push(best);
        }
    }
    out
}

fn run_pc_import(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "pcimport";
    let owned_data: String;
    let data = if let Some(data) = p.get("data").and_then(Value::as_str) {
        data
    } else if let Some(path) = p.get("path").and_then(Value::as_str).map(str::trim).filter(|path| !path.is_empty()) {
        crate::file_access::check_read(path).map_err(|e| bad(cmd, e))?;
        owned_data = std::fs::read_to_string(path).map_err(|e| bad(cmd, format!("cannot read `{path}`: {e}")))?;
        owned_data.as_str()
    } else {
        return Err(bad(cmd, "provide `path` to an XYZ/CSV/PTS file or `data` with its contents"));
    };
    let mut pts = parse_cloud_points(data).map_err(|e| bad(cmd, e))?;
    let parsed = pts.len();

    if let Some(value) = p.get("stride") {
        let stride = value
            .as_u64()
            .filter(|stride| *stride >= 1)
            .and_then(|stride| usize::try_from(stride).ok())
            .ok_or_else(|| bad(cmd, "`stride` must be an integer >= 1"))?;
        pts = pts.into_iter().step_by(stride).collect();
    }
    let z_min = number_param(cmd, p, "zMin")?;
    let z_max = number_param(cmd, p, "zMax")?;
    if let (Some(lo), Some(hi)) = (z_min, z_max)
        && lo > hi
    {
        return Err(bad(cmd, "`zMin` must not exceed `zMax`"));
    }
    if z_min.is_some() || z_max.is_some() {
        pts.retain(|q| z_min.is_none_or(|lo| q.z >= lo) && z_max.is_none_or(|hi| q.z <= hi));
    }
    if let Some(voxel) = number_param(cmd, p, "voxelSize")? {
        if voxel <= 0.0 {
            return Err(bad(cmd, "`voxelSize` must be a positive finite number"));
        }
        let tagged: Vec<(usize, Vec3)> = pts.iter().copied().enumerate().collect();
        pts = voxel_decimate(&tagged, voxel).into_iter().map(|(_, q)| q).collect();
    }
    if pts.is_empty() {
        return Err(bad(cmd, "all points were filtered out during import"));
    }

    let layer = p.get("layer").and_then(Value::as_str).map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
    if let Some(ref l) = layer {
        s.doc_mut()?.ensure_layer(l);
    }
    let mut handles = Vec::with_capacity(pts.len());
    for q in &pts {
        let h = s.add_entity(EntityKind::Point(DocPoint { p: *q, angle: 0.0 }))?;
        if let Some(ref l) = layer {
            s.doc_mut()?.modify_entity(h, |e| e.common.layer.clone_from(l))?;
        }
        handles.push(h.hex());
    }
    let (min, max) = bounds_3d(&pts);
    Ok(json!({
        "parsed": parsed,
        "imported": pts.len(),
        "handles": handles,
        "bounds": { "min": [min.x, min.y, min.z], "max": [max.x, max.y, max.z] }
    }))
}

fn run_pc_export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "pcexport";
    let pts = target_points(s, p)?;
    if pts.is_empty() {
        return Err(bad(cmd, "no POINT entities found to export"));
    }
    let path_out = p.get("path").and_then(Value::as_str).map(str::trim).filter(|path| !path.is_empty());
    let format = if let Some(value) = p.get("format") {
        value
            .as_str()
            .map(str::to_ascii_lowercase)
            .ok_or_else(|| bad(cmd, "`format` must be \"csv\" or \"xyz\""))?
    } else if path_out.is_some_and(|path| std::path::Path::new(path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("xyz"))) {
        "xyz".to_string()
    } else {
        "csv".to_string()
    };
    if format != "csv" && format != "xyz" {
        return Err(bad(cmd, "`format` must be \"csv\" or \"xyz\""));
    }
    let delim = match p.get("delimiter") {
        None | Some(Value::Null) => {
            if format == "xyz" { " " } else { "," }
        }
        Some(value) => value.as_str().ok_or_else(|| bad(cmd, "`delimiter` must be a string"))?,
    };
    if delim.is_empty() || delim.contains('\r') || delim.contains('\n') {
        return Err(bad(cmd, "`delimiter` must be non-empty and fit on one line"));
    }
    let prec = match p.get("precision") {
        None | Some(Value::Null) => 3,
        Some(value) => value
            .as_u64()
            .filter(|precision| *precision <= 10)
            .ok_or_else(|| bad(cmd, "`precision` must be an integer from 0 to 10"))? as usize,
    };
    let header = match p.get("header") {
        None | Some(Value::Null) => format == "csv",
        Some(value) => value.as_bool().ok_or_else(|| bad(cmd, "`header` must be a boolean"))?,
    };

    let mut out = String::new();
    if header {
        out.push_str(&format!("X{delim}Y{delim}Z\n"));
    }
    for (_, q) in &pts {
        out.push_str(&format!("{:.prec$}{delim}{:.prec$}{delim}{:.prec$}\n", q.x, q.y, q.z));
    }
    if let Some(path) = path_out {
        write_cloud_text(cmd, path, &out)?;
    }
    Ok(json!({ "count": pts.len(), "format": format, "text": out, "path": path_out }))
}

fn write_cloud_text(cmd: &str, path: &str, text: &str) -> Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::file_access::check_write(path).map_err(|e| bad(cmd, e))?;
        crate::atomic_write::write_atomic_making_folders(std::path::Path::new(path), text.as_bytes())
            .map_err(|e| bad(cmd, format!("cannot write `{path}`: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let name = std::path::Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string());
        let deliver = super::file::deliver()
            .ok_or_else(|| bad(cmd, "files can't be written in this build; omit `path` to get the text"))?;
        deliver(&name, "text/plain", text.as_bytes()).map_err(|e| bad(cmd, format!("{name}: {e}")))
    }
}

fn run_pc_filter(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "pcfilter";
    let pts = target_points(s, p)?;
    if pts.is_empty() {
        return Err(bad(cmd, "no POINT entities found to filter"));
    }
    let before = pts.len();
    let mut kept = pts.clone();

    let z_min = number_param(cmd, p, "zMin")?;
    let z_max = number_param(cmd, p, "zMax")?;
    if let (Some(lo), Some(hi)) = (z_min, z_max)
        && lo > hi
    {
        return Err(bad(cmd, "`zMin` must not exceed `zMax`"));
    }
    if z_min.is_some() || z_max.is_some() {
        kept.retain(|(_, q)| z_min.is_none_or(|lo| q.z >= lo) && z_max.is_none_or(|hi| q.z <= hi));
    }

    if let Some(sigma) = number_param(cmd, p, "zSigma")? {
        if sigma <= 0.0 {
            return Err(bad(cmd, "`zSigma` must be positive"));
        }
        if kept.len() >= 2 {
            let mean = kept.iter().map(|(_, q)| q.z).sum::<f64>() / kept.len() as f64;
            let var = kept.iter().map(|(_, q)| (q.z - mean).powi(2)).sum::<f64>() / kept.len() as f64;
            let std_dev = var.sqrt();
            if std_dev > 0.0 {
                kept.retain(|(_, q)| (q.z - mean).abs() <= sigma * std_dev);
            }
        }
    }

    if let Some(tol) = number_param(cmd, p, "deduplicateTol")? {
        if tol <= 0.0 {
            return Err(bad(cmd, "`deduplicateTol` must be positive"));
        }
        let mut seen: HashMap<(i64, i64, i64), Vec<Vec3>> = HashMap::new();
        let mut deduped = Vec::with_capacity(kept.len());
        for (h, q) in kept {
            let key = ((q.x / tol).round() as i64, (q.y / tol).round() as i64, (q.z / tol).round() as i64);
            let bucket = seen.entry(key).or_default();
            if !bucket.iter().any(|p0| (*p0 - q).len() <= tol) {
                bucket.push(q);
                deduped.push((h, q));
            }
        }
        kept = deduped;
    }

    if let Some(voxel) = number_param(cmd, p, "voxelSize")? {
        if voxel <= 0.0 {
            return Err(bad(cmd, "`voxelSize` must be positive"));
        }
        kept = voxel_decimate(&kept, voxel);
    }

    let keep_set: std::collections::HashSet<Handle> = kept.iter().map(|(h, _)| *h).collect();
    let mut removed = 0usize;
    let doc = s.doc_mut()?;
    for (h, _) in &pts {
        if !keep_set.contains(h) && doc.remove_entity(*h).is_some() {
            removed += 1;
        }
    }
    Ok(json!({ "before": before, "after": before - removed, "removed": removed }))
}

fn run_pc_stats(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "pcstats";
    let pts = target_points(s, p)?;
    if pts.is_empty() {
        return Err(bad(cmd, "no POINT entities found"));
    }
    let coords: Vec<Vec3> = pts.iter().map(|(_, q)| *q).collect();
    let (min, max) = bounds_3d(&coords);
    let span = max - min;
    let n = coords.len() as f64;
    let mean_z = coords.iter().map(|q| q.z).sum::<f64>() / n;
    let var_z = coords.iter().map(|q| (q.z - mean_z).powi(2)).sum::<f64>() / n;
    let std_dev_z = var_z.sqrt();
    let area2d = (span.x * span.y).max(0.0);
    let density = if area2d > 1e-12 { n / area2d } else { 0.0 };

    s.echo(format!(
        "Point cloud: {} points | Z [{:.3} .. {:.3}] (mean {:.3}, σ {:.3}) | XY {:.3} x {:.3}",
        coords.len(),
        min.z,
        max.z,
        mean_z,
        std_dev_z,
        span.x,
        span.y
    ));
    Ok(json!({
        "count": coords.len(),
        "min": [min.x, min.y, min.z],
        "max": [max.x, max.y, max.z],
        "span": [span.x, span.y, span.z],
        "meanZ": mean_z,
        "stdDevZ": std_dev_z,
        "area2d": area2d,
        "density": density,
    }))
}

fn bounds_3d(pts: &[Vec3]) -> (Vec3, Vec3) {
    pts.iter().fold(
        (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY)),
        |(lo, hi), p| {
            (
                Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z)),
                Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z)),
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pts_with_count_header_and_rgb() {
        let data = "3\n10.0 20.0 5.5 128 128 128\n11.0 20.0 6.0 255 0 0\n10.0 21.0 6.5 0 255 0\n";
        let pts = parse_cloud_points(data).unwrap();
        assert_eq!(pts.len(), 3);
        assert_eq!(pts[0], Vec3::new(10.0, 20.0, 5.5));
        assert_eq!(pts[2], Vec3::new(10.0, 21.0, 6.5));
    }

    #[test]
    fn voxel_decimates_cluster_to_single_point() {
        let items = vec![
            (0usize, Vec3::new(0.1, 0.1, 1.0)),
            (1usize, Vec3::new(0.5, 0.5, 1.5)),
            (2usize, Vec3::new(0.9, 0.9, 1.9)),
            (3usize, Vec3::new(5.0, 5.0, 4.0)),
        ];
        let out = voxel_decimate(&items, 2.0);
        assert_eq!(out.len(), 2);
    }
}
