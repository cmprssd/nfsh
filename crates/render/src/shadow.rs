//! The sun's shadows: the view split by distance into [`CASCADES`] slices, each seen
//! from the sun by an orthographic view around it, drawn depth only into its tile of
//! one map ([`TILE`] square tiles, two to a row), which the zone's shaders test the
//! sun's light against (zone.wgsl, `sun_shadow`). See docs/DECISIONS.md, "Sun shadows".

use crate::camera::{Camera, Vec3, dot};

/// How many slices the view is split into.
pub const CASCADES: usize = 3;

/// Each slice's tile in the map, in texels a side; the tiles lie two to a row, so the
/// map is `2 × TILE` square (within the 4096 every device can make).
pub const TILE: u32 = 2048;

/// Where each slice ends, in metres ahead of the eye; past the last, no shadows (they
/// fade out over its last tenth).
pub const ENDS: [f32; CASCADES] = [15.0, 60.0, 220.0];

/// How far towards the sun past a slice's sphere casters are kept (taller buildings,
/// lower suns), in metres.
const TOWARDS_SUN: f32 = 300.0;

/// One slice as the sun sees it: the matrix to its tile's clip space (x and y from -1
/// to 1 across it, depth 1 nearest the sun, 0 at its far side), the world's size of a
/// texel there and one over its depth's range in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cascade {
    pub view_proj: [[f32; 4]; 4],
    pub texel: f32,
    pub per_metre: f32,
}

/// What the shaders read (std430, zone.wgsl's `Shadows`): each slice's matrix, their
/// texels' sizes with 1 in `w` when the sun casts shadows, their depths' scales with
/// the distance they end at in `w`.
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Shadows {
    pub cascades: [[[f32; 4]; 4]; CASCADES],
    pub texel: [f32; 4],
    pub depth: [f32; 4],
}

impl Shadows {
    /// For `cascades`, or none (the sun is down): the shaders then leave the sun's light
    /// as it is.
    pub fn of(cascades: Option<&[Cascade; CASCADES]>) -> Self {
        let mut s = Self {
            cascades: [[[0.0; 4]; 4]; CASCADES],
            texel: [0.0; 4],
            depth: [0.0, 0.0, 0.0, ENDS[CASCADES - 1]],
        };
        if let Some(c) = cascades {
            for (i, c) in c.iter().enumerate() {
                s.cascades[i] = c.view_proj;
                s.texel[i] = c.texel;
                s.depth[i] = c.per_metre;
            }
            s.texel[3] = 1.0;
        }
        s
    }
}

/// Where slice `i`'s tile lies in the map, in texels: its corner.
pub fn tile_corner(i: usize) -> [u32; 2] {
    [(i as u32 % 2) * TILE, (i as u32 / 2) * TILE]
}

/// The slices of `camera`'s view lit by a sun towards `sun`; `None` when `sun` can't
/// be read or is under the horizon.
pub fn cascades(camera: &Camera, sun: Vec3) -> Option<[Cascade; CASCADES]> {
    let length = dot(sun, sun).sqrt();
    if !length.is_finite() || length < 1e-6 || sun[1] / length <= 0.0 {
        return None;
    }
    let l = sun.map(|v| f64::from(v / length));
    // Across the sun's view: x level, y up the sky's way, both at right angles to it.
    let up = if l[1].abs() > 0.99 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let x = unit(cross(up, l));
    let y = cross(l, x);
    let f = camera.axes()[0].map(f64::from);
    let [tx, ty] = camera.tangents().map(f64::from);
    let o = camera.origin.map(f64::from);
    let mut near = f64::from(camera.z_near);
    let mut out = [Cascade {
        view_proj: [[0.0; 4]; 4],
        texel: 0.0,
        per_metre: 0.0,
    }; CASCADES];
    for (i, end) in ENDS.iter().enumerate() {
        let far = f64::from(*end).max(near + 1.0);
        // The sphere round the slice: its centre on the axis, where it is as far from
        // the near corners as from the far ones (or at the far plane's middle, when
        // that is farther from the near corners than the far ones are).
        let spread = tx * tx + ty * ty;
        let along = ((far + near) * 0.5 * (1.0 + spread)).min(far);
        let radius2 = |d: f64| (along - d).powi(2) + d * d * spread;
        // Rounded up to a metre, so it holds still as the view turns.
        let radius = radius2(near).max(radius2(far)).sqrt().ceil();
        let centre = [0, 1, 2].map(|k| o[k] + f[k] * along);
        // Moved by whole texels across the sun's view, so the shadows' edges don't
        // crawl as the eye moves.
        let texel = 2.0 * radius / f64::from(TILE);
        let snap = |axis: [f64; 3]| {
            let at = dot64(axis, centre);
            (at / texel).floor() * texel
        };
        let (cx, cy) = (snap(x), snap(y));
        let cz = dot64(l, centre);
        let range = 2.0 * radius + f64::from(TOWARDS_SUN);
        let rows = [
            [x[0] / radius, x[1] / radius, x[2] / radius, -cx / radius],
            [y[0] / radius, y[1] / radius, y[2] / radius, -cy / radius],
            [
                l[0] / range,
                l[1] / range,
                l[2] / range,
                (radius - cz) / range,
            ],
            [0.0, 0.0, 0.0, 1.0],
        ];
        out[i] = Cascade {
            view_proj: [0, 1, 2, 3].map(|c| [0, 1, 2, 3].map(|row| rows[row][c] as f32)),
            texel: texel as f32,
            per_metre: (1.0 / range) as f32,
        };
        near = far;
    }
    Some(out)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot64(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = dot64(a, a).sqrt();
    a.map(|v| v / l)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(m: &[[f32; 4]; 4], p: Vec3) -> [f32; 4] {
        [0, 1, 2, 3].map(|row| m[0][row] * p[0] + m[1][row] * p[1] + m[2][row] * p[2] + m[3][row])
    }

    fn camera() -> Camera {
        Camera::new([1200.0, 70.0, -3400.0], 30.0, -10.0, 1280, 720)
    }

    #[test]
    fn every_corner_of_each_slice_is_in_its_tile() {
        let cam = camera();
        let sun = [0.3, 0.8, -0.5];
        let c = cascades(&cam, sun).unwrap();
        let [f, r, u] = cam.axes();
        let [tx, ty] = cam.tangents();
        let mut near = cam.z_near;
        for (i, end) in ENDS.iter().enumerate() {
            for d in [near, *end] {
                for (sx, sy) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                    let p = [0, 1, 2]
                        .map(|k| cam.origin[k] + d * (f[k] + sx * tx * r[k] + sy * ty * u[k]));
                    let q = clip(&c[i].view_proj, p);
                    assert!(q[0].abs() <= 1.0 && q[1].abs() <= 1.0, "{i} {d} {q:?}");
                    assert!((0.0..=1.0).contains(&q[2]), "{i} {d} {q:?}");
                }
            }
            near = *end;
        }
    }

    #[test]
    fn nearer_the_sun_is_deeper() {
        let cam = camera();
        let sun = [0.0, 1.0, 0.0];
        let c = cascades(&cam, sun).unwrap();
        let ahead = [cam.origin[0], cam.origin[1] - 2.0, cam.origin[2] + 5.0];
        let above = [ahead[0], ahead[1] + 10.0, ahead[2]];
        let (a, b) = (clip(&c[0].view_proj, ahead), clip(&c[0].view_proj, above));
        assert!(b[2] > a[2]);
        // Straight down the sun's line, both land on the same texel.
        assert!((a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4);
        assert!(((b[2] - a[2]) / c[0].per_metre - 10.0).abs() < 1e-2);
    }

    #[test]
    fn a_sun_under_the_horizon_casts_none() {
        assert_eq!(cascades(&camera(), [0.3, -0.1, 0.9]), None);
        assert_eq!(cascades(&camera(), [f32::NAN, 1.0, 0.0]), None);
        assert_eq!(cascades(&camera(), [0.0; 3]), None);
        assert_eq!(Shadows::of(None).texel[3], 0.0);
    }

    #[test]
    fn slices_hold_still_as_the_eye_moves_less_than_a_texel() {
        let mut cam = camera();
        let sun = [0.3, 0.8, -0.5];
        let a = cascades(&cam, sun).unwrap();
        cam.origin[0] += 0.001;
        let b = cascades(&cam, sun).unwrap();
        // The same texel grid: offsets differ by whole texels (here none).
        for i in 0..CASCADES {
            let shift = (a[i].view_proj[3][0] - b[i].view_proj[3][0]) * TILE as f32 / 2.0;
            assert!((shift - shift.round()).abs() < 1e-2, "{i} {shift}");
        }
    }

    #[test]
    fn tiles_lie_two_to_a_row() {
        assert_eq!(tile_corner(0), [0, 0]);
        assert_eq!(tile_corner(1), [TILE, 0]);
        assert_eq!(tile_corner(2), [0, TILE]);
    }
}
