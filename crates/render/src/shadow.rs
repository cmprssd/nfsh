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
    /// What of the view the slice holds, as the sun sees it: its corners' outline
    /// across the sun's view, each side as its outward normal and how far out it lies,
    /// the margin added ([`Cascade::reaches`]).
    sides: [[f32; 3]; 8],
    count: usize,
    /// The slice's least height towards the sun.
    lowest: f32,
    /// Across the sun's view (x, y), and towards it.
    axes: [Vec3; 3],
    /// The slice's corners in those axes, without the margin.
    corners: [Vec3; 8],
    /// The margin its casters need past its outline ([`MARGIN_TEXELS`]), in metres.
    margin: f32,
}

/// How far past the slice's outline casters are kept, in its texels: the shaders'
/// offset along the normal (1.5) and their taps between texels, with room to spare.
const MARGIN_TEXELS: f32 = 4.0;

/// How far past their outline the slices after the first keep casters, as a share of
/// their sphere's radius: room for the eye to move and turn while the slice's tile is
/// kept from an earlier frame ([`Cascade::holds`]).
const REUSE_PAD: f64 = 0.1;

impl Cascade {
    /// Whether a caster in the box `b` (world space) can shadow any of the view the
    /// slice holds: some of it lies over the slice's outline as the sun sees it, and
    /// not wholly further from the sun than the slice. The slice's square holds much
    /// more than the view does (behind the eye, beside it), and what is only there
    /// shadows nothing that is seen.
    pub fn reaches(&self, b: &crate::cull::Bounds) -> bool {
        // A box that cannot be read (NaN) is kept.
        if b.iter().flatten().any(|v| !v.is_finite()) {
            return true;
        }
        let [x, y, l] = self.axes;
        let mut points = [[0.0f32; 2]; 8];
        let mut top = f32::NEG_INFINITY;
        for (i, point) in points.iter_mut().enumerate() {
            let c = [0, 1, 2].map(|k| b[(i >> k) & 1][k]);
            *point = [dot(x, c), dot(y, c)];
            top = top.max(dot(l, c));
        }
        if top < self.lowest {
            return false;
        }
        // Separated by one of the outline's sides: every corner past it.
        !self.sides[..self.count]
            .iter()
            .any(|n| points.iter().all(|c| n[0] * c[0] + n[1] * c[1] > n[2]))
    }

    /// Whether this slice, drawn in an earlier frame, still serves `now` (the same
    /// slice of a later view): the sun hasn't moved, and every corner of `now`, with
    /// the margin its casters need, lies inside this tile and within the outline this
    /// slice's casters were kept over. Then nothing that shadows `now` was left out.
    pub fn holds(&self, now: &Cascade) -> bool {
        let same_sun = (self.axes.iter().flatten())
            .zip(now.axes.iter().flatten())
            .all(|(a, b)| (a - b).abs() < 1e-6);
        let inside = 1.0 - 8.0 / TILE as f32;
        same_sun
            && now.texel <= self.texel * 1.001
            && now.corners.iter().all(|c| {
                let [x, y, l] = self.axes;
                let w = [0, 1, 2].map(|k| c[0] * x[k] + c[1] * y[k] + c[2] * l[k]);
                let p = [0, 1, 2].map(|row| {
                    (0..3).map(|k| self.view_proj[k][row] * w[k]).sum::<f32>()
                        + self.view_proj[3][row]
                });
                c[2] - now.margin >= self.lowest
                    && p[0].abs() <= inside
                    && p[1].abs() <= inside
                    && (0.0..=1.0).contains(&p[2])
                    && (self.sides[..self.count].iter())
                        .all(|n| n[0] * c[0] + n[1] * c[1] + now.margin <= n[2])
            })
    }
}

/// The convex outline of `points` (Andrew's monotone chain) as its sides' outward
/// normals and how far out each lies, plus `pad`, into `out`; how many sides it has.
fn outline(mut points: [[f64; 2]; 8], pad: f64, out: &mut [[f32; 3]; 8]) -> usize {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let turn = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut hull: Vec<[f64; 2]> = Vec::with_capacity(16);
    for pass in 0..2 {
        let start = hull.len();
        let mut walk = |p: [f64; 2]| {
            while hull.len() >= start + 2
                && turn(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
            {
                hull.pop();
            }
            hull.push(p);
        };
        if pass == 0 {
            points.iter().for_each(|&p| walk(p));
        } else {
            points.iter().rev().for_each(|&p| walk(p));
        }
        hull.pop();
    }
    let mut count = 0;
    for (i, p) in hull.iter().enumerate() {
        let q = hull[(i + 1) % hull.len()];
        let (ex, ey) = (q[0] - p[0], q[1] - p[1]);
        let length = (ex * ex + ey * ey).sqrt();
        if length < 1e-6 || count == out.len() {
            continue;
        }
        // Outward, the outline going anticlockwise.
        let n = [ey / length, -ex / length];
        out[count] = [n[0], n[1], n[0] * p[0] + n[1] * p[1] + pad].map(|v| v as f32);
        count += 1;
    }
    count
}

/// What the shaders read (std430, zone.wgsl's `Shadows`): each slice's matrix, their
/// texels' sizes with 1 in `w` when the sun casts shadows, their depths' scales with
/// the distance they end at in `w`, where each ends ([`ENDS`]) and the eye's forward:
/// a point takes the slice its depth ahead of the eye falls in, the only one whose
/// casters are sure to be drawn for it ([`Cascade::reaches`]).
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Shadows {
    pub cascades: [[[f32; 4]; 4]; CASCADES],
    pub texel: [f32; 4],
    pub depth: [f32; 4],
    pub ends: [f32; 4],
    pub forward: [f32; 4],
}

impl Shadows {
    /// For `cascades` of a view looking along `forward`, or none (the sun is down): the
    /// shaders then leave the sun's light as it is.
    pub fn of(cascades: Option<&[Cascade; CASCADES]>, forward: Vec3) -> Self {
        let mut s = Self {
            cascades: [[[0.0; 4]; 4]; CASCADES],
            texel: [0.0; 4],
            depth: [0.0, 0.0, 0.0, ENDS[CASCADES - 1]],
            ends: [ENDS[0], ENDS[1], ENDS[2], 0.0],
            forward: [forward[0], forward[1], forward[2], 0.0],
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

/// Which slices to draw this frame, the `frame`th, for the view's slices `now`, given
/// those drawn before (`kept`, updated): the first every frame; the others in turn,
/// one a frame, and any whose kept tile no longer holds its slice of the view
/// ([`Cascade::holds`]: the eye jumped, turned fast or the sun moved). What the shaders
/// read for each slice, the kept one or `now`'s, and the slices to draw, a bit each.
pub fn schedule(
    kept: &mut [Option<Cascade>; CASCADES],
    now: &[Cascade; CASCADES],
    frame: u64,
) -> ([Cascade; CASCADES], u8) {
    let turn = 1 + (frame % (CASCADES as u64 - 1)) as usize;
    let mut draw = 0u8;
    for (i, (k, n)) in kept.iter_mut().zip(now).enumerate() {
        if i == 0 || i == turn || k.is_none_or(|k| !k.holds(n)) {
            *k = Some(*n);
            draw |= 1 << i;
        }
    }
    (std::array::from_fn(|i| kept[i].unwrap_or(now[i])), draw)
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
    let [_, r, u] = camera.axes().map(|a| a.map(f64::from));
    let mut out = [Cascade {
        view_proj: [[0.0; 4]; 4],
        texel: 0.0,
        per_metre: 0.0,
        sides: [[0.0; 3]; 8],
        count: 0,
        lowest: 0.0,
        axes: [x, y, l].map(|a| a.map(|v| v as f32)),
        corners: [[0.0; 3]; 8],
        margin: 0.0,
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
        // The slice's corners as the sun sees them.
        let mut across = [[0.0; 2]; 8];
        let mut corners = [[0.0f32; 3]; 8];
        let mut lowest = f64::INFINITY;
        for (k, a) in across.iter_mut().enumerate() {
            let d = if k & 4 == 0 { near } else { far };
            let (sx, sy) = (
                if k & 1 == 0 { -tx } else { tx },
                if k & 2 == 0 { -ty } else { ty },
            );
            let p = [0, 1, 2].map(|j| o[j] + d * (f[j] + sx * r[j] + sy * u[j]));
            *a = [dot64(x, p), dot64(y, p)];
            corners[k] = [a[0], a[1], dot64(l, p)].map(|v| v as f32);
            lowest = lowest.min(dot64(l, p));
        }
        let margin = MARGIN_TEXELS as f64 * texel;
        // The slices after the first may be kept over frames: their casters are kept
        // over a wider outline, for the views after this one.
        let pad = if i == 0 {
            margin
        } else {
            margin.max(REUSE_PAD * radius)
        };
        let c = &mut out[i];
        c.view_proj = [0, 1, 2, 3].map(|c| [0, 1, 2, 3].map(|row| rows[row][c] as f32));
        c.texel = texel as f32;
        c.per_metre = (1.0 / range) as f32;
        c.count = outline(across, pad, &mut c.sides);
        c.lowest = (lowest - pad) as f32;
        c.corners = corners;
        c.margin = margin as f32;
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
    use crate::cull::Frustum;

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
        assert_eq!(Shadows::of(None, [0.0; 3]).texel[3], 0.0);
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

    fn around(p: Vec3, half: f32) -> crate::cull::Bounds {
        [p.map(|v| v - half), p.map(|v| v + half)]
    }

    #[test]
    fn a_slice_keeps_what_shadows_its_view_and_drops_what_is_only_in_its_square() {
        let cam = camera();
        let sun = [0.3, 0.8, -0.5];
        let c = cascades(&cam, sun).unwrap();
        let [f, r, _] = cam.axes();
        let at =
            |ahead: f32, side: f32| [0, 1, 2].map(|k| cam.origin[k] + ahead * f[k] + side * r[k]);
        let far = Frustum::ortho(&c[2].view_proj);
        // In the far slice's view: kept.
        let seen = around(at(120.0, 0.0), 2.0);
        assert!(c[2].reaches(&seen));
        // 30 m behind the eye: in the far slice's square, yet it shadows nothing seen.
        let behind = around(at(-30.0, 0.0), 2.0);
        assert!(far.sees(&behind) && !c[2].reaches(&behind));
        // Far off to the side: the same.
        let beside = around(at(80.0, 200.0), 2.0);
        assert!(far.sees(&beside) && !c[2].reaches(&beside));
        // Up the sun's line from the view: it shadows it, kept.
        let s = 60.0 / dot(sun, sun).sqrt();
        let up = at(120.0, 0.0);
        let tower = around([0, 1, 2].map(|k| up[k] + sun[k] * s), 2.0);
        assert!(c[2].reaches(&tower));
        // A box that can't be read is kept.
        assert!(c[0].reaches(&[[f32::NAN; 3], [f32::NAN; 3]]));
    }

    #[test]
    fn what_lies_further_from_the_sun_than_the_slice_shadows_none_of_it() {
        let cam = camera();
        let c = cascades(&cam, [0.0, 1.0, 0.0]).unwrap();
        let [f, ..] = cam.axes();
        let p = [0, 1, 2].map(|k| cam.origin[k] + 8.0 * f[k]);
        assert!(c[0].reaches(&around(p, 0.5)));
        // Straight down under the near slice, far below the ground it sees.
        assert!(!c[0].reaches(&around([p[0], p[1] - 200.0, p[2]], 0.5)));
    }

    #[test]
    fn the_far_slices_are_drawn_in_turn_while_their_tiles_hold_the_view() {
        let mut cam = camera();
        let sun = [0.3, 0.8, -0.5];
        let mut kept = [None; CASCADES];
        // The first frame draws them all.
        let (_, draw) = schedule(&mut kept, &cascades(&cam, sun).unwrap(), 0);
        assert_eq!(draw, 0b111);
        // Then the first each frame, the others in turn.
        let mut drawn = [0; CASCADES];
        for frame in 1..=10 {
            cam.origin[0] += 0.3;
            let now = cascades(&cam, sun).unwrap();
            let (used, draw) = schedule(&mut kept, &now, frame);
            assert_eq!(draw.count_ones(), 2, "{frame} {draw:b}");
            assert!(draw & 1 != 0);
            for i in 0..CASCADES {
                drawn[i] += (draw >> i) & 1;
                // What isn't drawn is the tile kept, which still holds the view.
                assert_eq!(used[i] == now[i], draw & (1 << i) != 0);
                assert!(i == 0 || used[i].holds(&now[i]), "{frame} {i}");
            }
        }
        assert_eq!(drawn, [10, 5, 5]);
        // A jump, a fast turn or a moved sun draws all again.
        cam.origin[2] += 50.0;
        let (_, draw) = schedule(&mut kept, &cascades(&cam, sun).unwrap(), 11);
        assert_eq!(draw, 0b111);
        let turned = Camera::new(cam.origin, 75.0, -10.0, 1280, 720);
        let (_, draw) = schedule(&mut kept, &cascades(&turned, sun).unwrap(), 12);
        assert_eq!(draw, 0b111);
        let (_, draw) = schedule(&mut kept, &cascades(&turned, [0.3, 0.8, -0.4]).unwrap(), 13);
        assert_eq!(draw, 0b111);
    }

    #[test]
    fn a_kept_slice_holds_what_shadows_the_view_after_it() {
        // Casters kept for the slice drawn a frame ago cover those of the slice now.
        let sun = [0.3, 0.8, -0.5];
        let a = camera();
        let b = Camera::new([a.origin[0] + 1.5, 70.0, -3400.0], 31.0, -10.0, 1280, 720);
        let (old, now) = (cascades(&a, sun).unwrap(), cascades(&b, sun).unwrap());
        assert!(old[2].holds(&now[2]));
        let [f, r, _] = b.axes();
        for (ahead, side) in [(70.0, 0.0), (210.0, 100.0), (210.0, -100.0), (65.0, 30.0)] {
            let p = [0, 1, 2].map(|k| b.origin[k] + ahead * f[k] + side * r[k]);
            let caster = around(p, 0.5);
            if now[2].reaches(&caster) {
                assert!(old[2].reaches(&caster), "{ahead} {side}");
            }
        }
    }

    #[test]
    fn tiles_lie_two_to_a_row() {
        assert_eq!(tile_corner(0), [0, 0]);
        assert_eq!(tile_corner(1), [TILE, 0]);
        assert_eq!(tile_corner(2), [0, TILE]);
    }
}
