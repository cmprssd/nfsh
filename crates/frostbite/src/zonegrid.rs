//! A zone streamer's grid (its `GridResource`): each zone's outline on the ground, the
//! shape the game streams it by, and its streaming distances. See `docs/FORMATS.md`,
//! "The zones' outlines".

use crate::reader::Reader;
use crate::{Result, bail};

/// One zone's outline and streaming distances.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outline {
    /// The two distances the record gives (0 and 1500 m for all but one art zone).
    pub near: f32,
    pub far: f32,
    /// The outline's edges, each `[x, z, dx, dz]`: from (x, z) to (x + dx, z + dz).
    /// They close a polygon but are stored in no particular order or direction.
    pub edges: Vec<[f32; 4]>,
}

impl Outline {
    /// Whether (`x`, `z`) lies inside the outline (by the edges a ray to +x crosses).
    pub fn contains(&self, x: f32, z: f32) -> bool {
        let mut inside = false;
        for &[x0, z0, dx, dz] in &self.edges {
            let (x1, z1) = (x0 + dx, z0 + dz);
            if (z0 > z) != (z1 > z) {
                let at = x0 + (z - z0) / (z1 - z0) * (x1 - x0);
                if x < at {
                    inside = !inside;
                }
            }
        }
        inside
    }

    /// How far (`x`, `z`) is from the outline: 0 inside it, else to its nearest edge;
    /// infinite for an outline without edges.
    pub fn distance(&self, x: f32, z: f32) -> f32 {
        if self.contains(x, z) {
            return 0.0;
        }
        self.edges
            .iter()
            .map(|&[x0, z0, dx, dz]| {
                let len2 = dx * dx + dz * dz;
                let t = if len2 > 0.0 {
                    (((x - x0) * dx + (z - z0) * dz) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                ((x0 + t * dx - x).powi(2) + (z0 + t * dz - z).powi(2)).sqrt()
            })
            .fold(f32::INFINITY, f32::min)
    }
}

/// Edges come in groups of four, one per lane: four x, four z, four dx, four dz and
/// four inverse lengths. A lane past a zone's last edge has x = `f32::MAX`.
const GROUP: usize = 80;

/// Reads a grid resource: a `u32` zone count and a `u32` edge count (four per group);
/// per zone a record of `f32` near, `f32` far and a `u32` group count; the groups, zone
/// after zone; then 24 bytes per zone, not read.
pub fn parse(data: &[u8]) -> Result<Vec<Outline>> {
    let mut r = Reader::new(data);
    let zones = r.u32_le()? as usize;
    let edges = r.u32_le()? as usize;
    let f32 = |r: &mut Reader| r.u32_le().map(f32::from_bits);
    let mut records = Vec::new();
    for _ in 0..zones.min(data.len() / 12) {
        records.push((f32(&mut r)?, f32(&mut r)?, r.u32_le()? as usize));
    }
    if records.len() != zones {
        bail!("grid: {zones} zones in {} bytes", data.len());
    }
    let groups: usize = records.iter().map(|z| z.2).sum();
    if groups * 4 != edges {
        bail!("grid: {groups} groups of edges for {edges} edges");
    }
    let end = r.pos() + groups * GROUP + zones * 24;
    if end != data.len() {
        bail!("grid: {} bytes, expected {end}", data.len());
    }
    let mut out = Vec::with_capacity(zones);
    for (near, far, n) in records {
        let mut outline = Outline {
            near,
            far,
            edges: Vec::new(),
        };
        for _ in 0..n {
            let mut lanes = [[0.0f32; 4]; 5];
            for row in &mut lanes {
                for v in row.iter_mut() {
                    *v = f32(&mut r)?;
                }
            }
            for k in 0..4 {
                let edge = [lanes[0][k], lanes[1][k], lanes[2][k], lanes[3][k]];
                if edge[0] != f32::MAX && edge.iter().all(|v| v.is_finite()) {
                    outline.edges.push(edge);
                }
            }
        }
        out.push(outline);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid of `outlines`, each a closed polygon, as Heat lays it out.
    fn grid(outlines: &[&[[f32; 2]]]) -> Vec<u8> {
        let mut records = Vec::new();
        let mut groups = Vec::new();
        let mut count = 0;
        for points in outlines {
            let mut edges: Vec<[f32; 4]> = (0..points.len())
                .map(|i| {
                    let (a, b) = (points[i], points[(i + 1) % points.len()]);
                    [a[0], a[1], b[0] - a[0], b[1] - a[1]]
                })
                .collect();
            // Heat stores them out of order and some reversed.
            edges.reverse();
            let n = edges.len().div_ceil(4);
            while edges.len() < n * 4 {
                edges.push([f32::MAX; 4]);
            }
            for g in edges.chunks(4) {
                for lane in 0..5 {
                    for e in g {
                        let v = if lane < 4 { e[lane] } else { 1.0 };
                        groups.extend(v.to_le_bytes());
                    }
                }
            }
            records.extend(0.0f32.to_le_bytes());
            records.extend(1500.0f32.to_le_bytes());
            records.extend((n as u32).to_le_bytes());
            count += n;
        }
        let mut data = Vec::new();
        data.extend((outlines.len() as u32).to_le_bytes());
        data.extend((count as u32 * 4).to_le_bytes());
        data.extend(records);
        data.extend(groups);
        data.extend(vec![0; outlines.len() * 24]);
        data
    }

    #[test]
    fn reads_each_zones_outline_and_tells_whats_inside() {
        let square: &[[f32; 2]] = &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hexagon: &[[f32; 2]] = &[
            [20.0, 0.0],
            [30.0, 0.0],
            [35.0, 5.0],
            [30.0, 10.0],
            [20.0, 10.0],
            [15.0, 5.0],
        ];
        let zones = parse(&grid(&[square, hexagon])).unwrap();
        assert_eq!(zones.len(), 2);
        assert_eq!((zones[0].edges.len(), zones[1].edges.len()), (4, 6));
        assert_eq!((zones[0].near, zones[0].far), (0.0, 1500.0));
        assert!(zones[0].contains(5.0, 5.0) && !zones[0].contains(12.0, 5.0));
        assert!(zones[1].contains(33.0, 5.0) && !zones[1].contains(5.0, 5.0));
        assert_eq!(zones[0].distance(5.0, 5.0), 0.0);
        assert_eq!(zones[0].distance(13.0, 5.0), 3.0);
        assert_eq!(zones[1].distance(5.0, 5.0), 10.0);
    }

    #[test]
    fn a_short_or_inconsistent_grid_is_an_error() {
        let square: &[[f32; 2]] = &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]];
        let data = grid(&[square]);
        assert!(parse(&data[..data.len() - 1]).is_err());
        assert!(parse(&data[..6]).is_err());
        let mut wrong = data.clone();
        wrong[4] = 8;
        assert!(parse(&wrong).is_err());
        assert!(parse(&[]).is_err());
    }
}
