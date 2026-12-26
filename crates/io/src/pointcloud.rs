//! ASPRS LAS and LAZ point-cloud input.
//!
//! The `las` crate applies the scale and offset stored in the LAS header. LAZ
//! decompression is provided by its pure-Rust `laz` backend; no native LASzip
//! library is required.

use crate::{IoError, Result};
use cadcraft_geom::Vec3;
use std::io::Cursor;

/// Bound each decoder allocation, independently of the number of points in the file.
const CHUNK_POINTS: u64 = 4096;

fn bad(error: impl std::fmt::Display) -> IoError {
    IoError::Format(format!("LAS/LAZ: {error}"))
}

/// Read XYZ coordinates from LAS or LAZ bytes.
///
/// `stride` keeps every nth source point, starting with the first one. The
/// returned tuple contains the retained points and the number of source points
/// decoded, before stride. At most `max_points` retained points are allowed;
/// this keeps a large cloud from becoming an unbounded drawing.
pub fn read_las(bytes: &[u8], stride: usize, max_points: usize) -> Result<(Vec<Vec3>, usize)> {
    if stride == 0 {
        return Err(bad("stride must be at least 1"));
    }
    if max_points == 0 {
        return Err(bad("the point limit must be greater than zero"));
    }
    let stride = u64::try_from(stride).map_err(|_| bad("stride is too large"))?;
    let max_points_u64 = u64::try_from(max_points).map_err(|_| bad("the point limit is too large"))?;

    // Reader requires an owned, seekable stream. The input has already been
    // bounded by the command's file-reading path.
    let mut reader = las::Reader::new(Cursor::new(bytes.to_vec())).map_err(bad)?;
    let declared = reader.header().number_of_points();
    let declared_retained = declared / stride + u64::from(!declared.is_multiple_of(stride));
    if declared_retained > max_points_u64 {
        return Err(bad(format!("the file contains more than {max_points} points after stride")));
    }

    let mut retained = Vec::new();
    let mut parsed = 0u64;
    loop {
        if declared != 0 && parsed >= declared {
            break;
        }
        let remaining = if declared == 0 { CHUNK_POINTS } else { (declared - parsed).min(CHUNK_POINTS) };
        let chunk = reader.read_points(remaining).map_err(bad)?;
        if chunk.is_empty() {
            break;
        }

        let mut index = parsed;
        for wrapped in chunk.points() {
            let point = wrapped.map_err(bad)?;
            let xyz = Vec3::new(point.x, point.y, point.z);
            if !xyz.is_finite() {
                return Err(bad("a point contains non-finite XYZ coordinates"));
            }
            if index.is_multiple_of(stride) {
                if retained.len() >= max_points {
                    return Err(bad(format!("the file contains more than {max_points} points after stride")));
                }
                retained.push(xyz);
            }
            index = index.checked_add(1).ok_or_else(|| bad("the point count overflowed"))?;
        }
        parsed = index;
    }

    let parsed = usize::try_from(parsed).map_err(|_| bad("the point count does not fit in memory"))?;
    Ok((retained, parsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cloud_bytes(compressed: bool) -> Vec<u8> {
        let mut builder = las::Builder::from((1, 4));
        builder.point_format = las::point::Format::new(if compressed { 0x80 } else { 0 }).unwrap();
        let header = builder.into_header().unwrap();
        let mut writer = las::Writer::new(Cursor::new(Vec::new()), header).unwrap();
        for (x, y, z) in [(0.0, 0.0, 10.0), (10.0, 0.0, 12.0), (10.0, 10.0, 14.0), (0.0, 10.0, 12.0)] {
            writer.write_point(las::Point { x, y, z, ..Default::default() }).unwrap();
        }
        writer.into_inner().unwrap().into_inner()
    }

    #[test]
    fn reads_las_and_laz_coordinates_and_stride() {
        let expected = vec![Vec3::new(0.0, 0.0, 10.0), Vec3::new(10.0, 0.0, 12.0), Vec3::new(10.0, 10.0, 14.0), Vec3::new(0.0, 10.0, 12.0)];
        for compressed in [false, true] {
            let bytes = cloud_bytes(compressed);
            let (points, parsed) = read_las(&bytes, 1, 10).unwrap();
            assert_eq!(parsed, 4);
            assert_eq!(points, expected);

            let (sampled, parsed) = read_las(&bytes, 2, 10).unwrap();
            assert_eq!(parsed, 4);
            assert_eq!(sampled, vec![expected[0], expected[2]]);
        }
    }

    #[test]
    fn rejects_invalid_input_and_excess_retained_points() {
        assert!(read_las(b"not a LAS file", 1, 10).is_err());
        let bytes = cloud_bytes(false);
        assert!(read_las(&bytes, 1, 3).is_err());
        assert!(read_las(&bytes, 0, 10).is_err());
    }
}
