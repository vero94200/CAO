//! Point cloud import, export, filtering/decimation, and statistics commands.

use cadcraft_doc::{EntityKind, Handle, Point as DocPoint};
use cadcraft_geom::Vec3;
use serde_json::{Value, json};
use std::collections::HashMap;

use super::{CommandSpec, always, bad, has_doc};
use crate::{Result, Session};

const MAX_CLOUD_POINTS: usize = 250_000;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("pcimport", "Import point cloud (XYZ/CSV/PTS)", run_pc_import)
            .enabled(has_doc)
            .menu(&["Terrassement", "Point Cloud", "Import (XYZ/CSV/PTS)"])
            .params("{data: string, layer?: string, stride?: number, voxelSize?: number, zMin?: number, zMax?: number}"),
        CommandSpec::new("pcexport", "Export point cloud (CSV/XYZ)", run_pc_export)
            .enabled(has_doc)
            .noundo()
            .menu(&["Terrassement", "Point Cloud", "Export (CSV/XYZ)"])
            .params("{handles?, delimiter?: string, precision?: number, header?: bool}"),
        CommandSpec::new("pcfilter", "Filter or decimate point cloud", run_pc_filter)
            .enabled(has_doc)
            .menu(&["Terrassement", "Point Cloud", "Filter / Decimate"])
            .params("{handles?, voxelSize?: number, zMin?: number, zMax?: number, deduplicateTol?: number, zSigma?: number}"),
        CommandSpec::new("pcstats", "Point cloud statistics", run_pc_stats)
            .enabled(always)
            .noundo()
            .menu(&["Terrassement", "Point Cloud", "Statistics"])
            .params("{handles?} -> {count, min, max, span, meanZ, stdDevZ, area2d, density}"),
    ]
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
    let data = p
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| bad(cmd, "`data` must contain point cloud text (XYZ/CSV/PTS)"))?;
    let mut pts = parse_cloud_points(data).map_err(|e| bad(cmd, e))?;
    let parsed = pts.len();

    if let Some(stride) = p.get("stride").and_then(Value::as_u64) {
        let stride = usize::try_from(stride).unwrap_or(0);
        if stride == 0 {
            return Err(bad(cmd, "`stride` must be >= 1"));
        }
        pts = pts.into_iter().step_by(stride).collect();
    }
    let z_min = p.get("zMin").and_then(Value::as_f64).filter(|v| v.is_finite());
    let z_max = p.get("zMax").and_then(Value::as_f64).filter(|v| v.is_finite());
    if z_min.is_some() || z_max.is_some() {
        pts.retain(|q| z_min.is_none_or(|lo| q.z >= lo) && z_max.is_none_or(|hi| q.z <= hi));
    }
    if let Some(voxel) = p.get("voxelSize").and_then(Value::as_f64) {
        if !voxel.is_finite() || voxel <= 0.0 {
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
    let delim = p.get("delimiter").and_then(Value::as_str).unwrap_or(",");
    let prec = p.get("precision").and_then(Value::as_u64).unwrap_or(3).min(10) as usize;
    let header = p.get("header").and_then(Value::as_bool).unwrap_or(true);

    let mut out = String::new();
    if header {
        out.push_str(&format!("X{delim}Y{delim}Z\n"));
    }
    for (_, q) in &pts {
        out.push_str(&format!("{:.prec$}{delim}{:.prec$}{delim}{:.prec$}\n", q.x, q.y, q.z));
    }
    Ok(json!({ "count": pts.len(), "text": out }))
}

fn run_pc_filter(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "pcfilter";
    let pts = target_points(s, p)?;
    if pts.is_empty() {
        return Err(bad(cmd, "no POINT entities found to filter"));
    }
    let before = pts.len();
    let mut kept = pts.clone();

    let z_min = p.get("zMin").and_then(Value::as_f64).filter(|v| v.is_finite());
    let z_max = p.get("zMax").and_then(Value::as_f64).filter(|v| v.is_finite());
    if z_min.is_some() || z_max.is_some() {
        kept.retain(|(_, q)| z_min.is_none_or(|lo| q.z >= lo) && z_max.is_none_or(|hi| q.z <= hi));
    }

    if let Some(sigma) = p.get("zSigma").and_then(Value::as_f64) {
        if !sigma.is_finite() || sigma <= 0.0 {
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

    if let Some(tol) = p.get("deduplicateTol").and_then(Value::as_f64) {
        if !tol.is_finite() || tol <= 0.0 {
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

    if let Some(voxel) = p.get("voxelSize").and_then(Value::as_f64) {
        if !voxel.is_finite() || voxel <= 0.0 {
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
