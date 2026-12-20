//! The zone's lights (street lamps and the like, [`frostbite::lights`]) as the zone
//! shader reads them: each light once ([`Lamp`]), and a grid over the ground (x and
//! z) listing in each cell the lights that reach it, so a pixel only sums the few
//! lights near it.
//!
//! The grid is one array of `u32`: a header ([`HEADER`] words: the grid's corner x and
//! z and one over its cell's size, as `f32` bits, then its columns and rows), then a
//! (start, count) pair per cell, row by row, then the cells' lists of light indices,
//! each start an index into the array itself; then the IES profiles the lights name
//! ([`Profiles`]), each light's at the word its [`Lamp::axis`] says.

use std::collections::HashMap;

use frostbite::lights::{Ies, Light};

/// A light as the shader takes it (std430, 64 bytes).
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Lamp {
    /// Where it is, and its reach in metres.
    pub position: [f32; 4],
    /// Where its beam points, and the cosine of half its outer cone.
    pub direction: [f32; 4],
    /// Its colour times its intensity in candela, and the cosine of half its inner
    /// cone.
    pub colour: [f32; 4],
    /// Where its IES profile's horizontal angle is 0 (unit, square to the beam), and
    /// the word of the grid its profile starts at, or -1 for none.
    pub axis: [f32; 4],
}

impl Lamp {
    /// `l` as the shader takes it; dark where any of its values isn't finite, so a
    /// moving light gone wrong lights nothing rather than everything.
    pub fn of(l: &Light) -> Self {
        Self::masked(l, None)
    }

    /// `l` as [`Lamp::of`], masked by the profile starting at grid word `profile`.
    fn masked(l: &Light, profile: Option<u32>) -> Self {
        let finite = [l.position, l.direction, l.colour, l.right]
            .iter()
            .flatten()
            .all(|x| x.is_finite())
            && [l.candela, l.radius, l.cos_inner, l.cos_outer]
                .iter()
                .all(|x| x.is_finite());
        if !finite {
            return Self::of_valid(&DARK, None);
        }
        Self::of_valid(l, profile)
    }

    fn of_valid(l: &Light, profile: Option<u32>) -> Self {
        let [x, y, z] = l.position;
        let [dx, dy, dz] = l.direction;
        let [rx, ry, rz] = l.right;
        let c = l.colour.map(|c| c.max(0.0) * l.candela);
        Self {
            position: [x, y, z, l.radius],
            direction: [dx, dy, dz, l.cos_outer],
            colour: [c[0], c[1], c[2], l.cos_inner],
            axis: [rx, ry, rz, profile.map_or(-1.0, |p| p as f32)],
        }
    }
}

/// The IES profiles lights name, packed as the shader reads them: each its columns
/// and rows, then its values row by row as 16-bit unorms, two a word (the first in
/// the low half), by partition where it starts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profiles {
    at: HashMap<[u8; 16], u32>,
    words: Vec<u32>,
}

/// The most words the profiles take (about 1 MiB); those past it are left out, their
/// lights unmasked.
const MOST_PROFILE_WORDS: usize = 1 << 18;

impl Profiles {
    pub fn new(profiles: &[([u8; 16], Ies)]) -> Self {
        let mut out = Self::default();
        for (guid, ies) in profiles {
            let n = ies.columns * ies.rows;
            let finite = ies.values.len() == n && n > 0;
            if !finite || out.at.contains_key(guid) {
                continue;
            }
            if out.words.len() + 2 + n.div_ceil(2) > MOST_PROFILE_WORDS {
                break;
            }
            out.at.insert(*guid, out.words.len() as u32);
            out.words.extend([ies.columns as u32, ies.rows as u32]);
            let unorm = |x: f32| (x.clamp(0.0, 1.0) * 65535.0).round() as u32;
            for pair in ies.values.chunks(2) {
                let hi = pair.get(1).map_or(0, |&x| unorm(x));
                out.words.push(unorm(pair[0]) | hi << 16);
            }
        }
        out
    }
}

/// The header's words. Words 5 and 6 are where the moving lights start in the lights
/// and how many there are ([`with_moving`]).
pub const HEADER: usize = 8;

/// The most moving lights (zone.wgsl's `lamplight` caps them too).
pub const MOST_MOVING: usize = 4;

/// `moving` added after the lights `grid` kept, every pixel summing them all where
/// they reach (not listed in any cell), and the grid's header saying where they are.
/// The shader sums no more than [`MOST_MOVING`]; the rest are left out.
pub fn with_moving(lamps: &mut Vec<Lamp>, grid: &mut [u32], moving: &[Light]) {
    let moving = &moving[..moving.len().min(MOST_MOVING)];
    grid[5] = lamps.len() as u32;
    grid[6] = moving.len() as u32;
    lamps.extend(moving.iter().map(Lamp::of));
}

/// A cell's side, in metres, unless the grid would have more than [`MOST_CELLS`] a side.
pub const CELL: f32 = 32.0;
pub const MOST_CELLS: usize = 512;

/// The most lights a cell lists: the brightest where more reach it, so no pixel sums
/// more than this.
pub const MOST_PER_CELL: usize = 32;

/// The lights of `lights` that [`grid`] keeps, in its order.
fn kept(lights: &[Light]) -> impl Iterator<Item = &Light> {
    lights.iter().filter(|l| {
        l.position.iter().all(|x| x.is_finite())
            && l.radius.is_finite()
            && l.radius > 0.0
            && l.candela.is_finite()
            && l.candela > 0.0
            && l.colour.iter().any(|&c| c > 0.0)
    })
}

/// The model each light [`grid`] keeps is part of ([`Light::model`]), in its order.
pub fn models(lights: &[Light]) -> Vec<[f32; 3]> {
    kept(lights).map(|l| l.model).collect()
}

/// The lights `lights` keeps (finite, lit, reaching somewhere) and the grid over them.
/// With none, one dark light and a grid of no cells, as Vulkan has no empty buffers.
pub fn grid(lights: &[Light], profiles: &Profiles) -> (Vec<Lamp>, Vec<u32>) {
    let kept: Vec<&Light> = kept(lights).collect();
    if kept.is_empty() {
        let mut g = vec![0u32; HEADER];
        g[2] = 1.0f32.to_bits();
        return (vec![Lamp::of(&DARK)], g);
    }
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for l in &kept {
        for (k, axis) in [0, 2].into_iter().enumerate() {
            lo[k] = lo[k].min(l.position[axis] - l.radius);
            hi[k] = hi[k].max(l.position[axis] + l.radius);
        }
    }
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    let cell = CELL.max(span / MOST_CELLS as f32);
    let cols = (((hi[0] - lo[0]) / cell).ceil() as usize).clamp(1, MOST_CELLS);
    let rows = (((hi[1] - lo[1]) / cell).ceil() as usize).clamp(1, MOST_CELLS);
    let mut cells: Vec<Vec<u32>> = vec![Vec::new(); cols * rows];
    let index =
        |v: f32, lo: f32, n: usize| (((v - lo) / cell).floor().max(0.0) as usize).min(n - 1);
    for (i, l) in kept.iter().enumerate() {
        let [x, _, z] = l.position;
        let r = l.radius;
        for row in index(z - r, lo[1], rows)..=index(z + r, lo[1], rows) {
            for col in index(x - r, lo[0], cols)..=index(x + r, lo[0], cols) {
                // Only the cells its sphere reaches: the nearest point of the cell.
                let nx = x.clamp(lo[0] + col as f32 * cell, lo[0] + (col + 1) as f32 * cell);
                let nz = z.clamp(lo[1] + row as f32 * cell, lo[1] + (row + 1) as f32 * cell);
                if (nx - x).powi(2) + (nz - z).powi(2) <= r * r {
                    cells[row * cols + col].push(i as u32);
                }
            }
        }
    }
    let mut g = vec![0u32; HEADER + 2 * cells.len()];
    g[0] = lo[0].to_bits();
    g[1] = lo[1].to_bits();
    g[2] = (1.0 / cell).to_bits();
    g[3] = cols as u32;
    g[4] = rows as u32;
    for (c, list) in cells.iter_mut().enumerate() {
        if list.len() > MOST_PER_CELL {
            list.sort_by(|&a, &b| {
                let k = |i: u32| kept[i as usize].candela * kept[i as usize].radius;
                k(b).total_cmp(&k(a))
            });
            list.truncate(MOST_PER_CELL);
            list.sort_unstable();
        }
        g[HEADER + 2 * c] = g.len() as u32;
        g[HEADER + 2 * c + 1] = list.len() as u32;
        g.extend_from_slice(list);
    }
    let base = g.len() as u32;
    let used = |l: &&Light| l.profile.and_then(|p| profiles.at.get(&p)).is_some();
    if kept.iter().any(used) {
        g.extend_from_slice(&profiles.words);
    }
    let lamps = kept.iter().map(|l| {
        let at = l.profile.and_then(|p| profiles.at.get(&p));
        Lamp::masked(l, at.map(|at| base + at))
    });
    (lamps.collect(), g)
}

/// A light that lights nothing.
pub(crate) const DARK: Light = Light {
    position: [0.0; 3],
    model: [0.0; 3],
    direction: [0.0, -1.0, 0.0],
    colour: [0.0; 3],
    candela: 0.0,
    radius: 1.0,
    cos_inner: -1.0,
    cos_outer: -1.0,
    right: [1.0, 0.0, 0.0],
    profile: None,
};

#[cfg(test)]
mod tests {
    use super::*;

    /// The grid of `lights` with no profiles.
    fn plain(lights: &[Light]) -> (Vec<Lamp>, Vec<u32>) {
        grid(lights, &Profiles::default())
    }

    fn at(x: f32, z: f32, radius: f32) -> Light {
        Light {
            position: [x, 10.0, z],
            radius,
            candela: 1000.0,
            colour: [1.0; 3],
            ..DARK
        }
    }

    /// The lights a point's cell lists, as the shader finds them.
    fn listed(g: &[u32], x: f32, z: f32) -> Vec<u32> {
        let (ox, oz, inv) = (
            f32::from_bits(g[0]),
            f32::from_bits(g[1]),
            f32::from_bits(g[2]),
        );
        let (cols, rows) = (g[3] as i64, g[4] as i64);
        let (c, r) = (
            ((x - ox) * inv).floor() as i64,
            ((z - oz) * inv).floor() as i64,
        );
        if c < 0 || r < 0 || c >= cols || r >= rows {
            return Vec::new();
        }
        let cell = HEADER + 2 * (r * cols + c) as usize;
        let (start, count) = (g[cell] as usize, g[cell + 1] as usize);
        g[start..start + count].to_vec()
    }

    #[test]
    fn moving_lights_follow_the_kept_ones_and_the_header_says_where() {
        let (mut lamps, mut g) = plain(&[at(0.0, 0.0, 10.0), at(5.0, 5.0, 10.0)]);
        let mut wrong = at(1.0, 1.0, 50.0);
        wrong.position[1] = f32::NAN;
        with_moving(&mut lamps, &mut g, &[at(100.0, 100.0, 50.0), wrong]);
        assert_eq!((g[5], g[6]), (2, 2));
        assert_eq!(lamps.len(), 4);
        assert_eq!(lamps[2].position, [100.0, 10.0, 100.0, 50.0]);
        // Not finite: dark.
        assert_eq!(lamps[3], Lamp::of(&DARK));
        assert_eq!(lamps[3].colour[..3], [0.0; 3]);
        // No zone lights: after the one dark light.
        let (mut lamps, mut g) = plain(&[]);
        with_moving(&mut lamps, &mut g, &[at(0.0, 0.0, 10.0)]);
        assert_eq!((g[5], g[6], lamps.len()), (1, 1, 2));
    }

    #[test]
    fn a_point_finds_every_light_that_reaches_it() {
        let lights = [
            at(0.0, 0.0, 40.0),
            at(100.0, 0.0, 40.0),
            at(50.0, 0.0, 10.0),
        ];
        let (lamps, g) = plain(&lights);
        assert_eq!(lamps.len(), 3);
        assert_eq!(lamps[0].position, [0.0, 10.0, 0.0, 40.0]);
        assert_eq!(lamps[0].colour, [1000.0, 1000.0, 1000.0, -1.0]);
        // Within reach of each light, its cell lists it.
        for (i, l) in lights.iter().enumerate() {
            for (dx, dz) in [(0.0, 0.0), (-30.0, 0.0), (0.0, 27.0), (20.0, -20.0)] {
                let (x, z) = (
                    l.position[0] + dx * l.radius / 40.0,
                    l.position[2] + dz * l.radius / 40.0,
                );
                assert!(listed(&g, x, z).contains(&(i as u32)), "{i} at {x},{z}");
            }
        }
        // A cell the small light can't reach doesn't list it (the cells are 32 m:
        // the big ones' reach can cover a corner of it); off the grid, none.
        assert!(!listed(&g, 50.0, 39.0).contains(&2));
        assert!(listed(&g, -500.0, 0.0).is_empty());
    }

    #[test]
    fn a_crowded_cell_keeps_its_brightest() {
        let mut lights: Vec<Light> = (0..40).map(|i| at(i as f32 * 0.1, 0.0, 20.0)).collect();
        lights[39].candela = 5000.0;
        let (_, g) = plain(&lights);
        let near = listed(&g, 1.0, 0.0);
        assert_eq!(near.len(), MOST_PER_CELL);
        assert!(near.contains(&39));
    }

    #[test]
    fn no_light_is_one_dark_one_and_no_cells() {
        let mut dark = at(0.0, 0.0, 10.0);
        dark.candela = 0.0;
        let mut nowhere = at(f32::NAN, 0.0, 10.0);
        nowhere.position[0] = f32::NAN;
        let (lamps, g) = plain(&[dark, nowhere]);
        assert_eq!(lamps.len(), 1);
        assert_eq!(lamps[0].colour[..3], [0.0; 3]);
        assert_eq!((g.len(), g[3], g[4]), (HEADER, 0, 0));
        assert!(listed(&g, 0.0, 0.0).is_empty());
    }

    #[test]
    fn a_light_finds_its_profile_after_the_cells() {
        let ies = |v: f32| Ies {
            columns: 3,
            rows: 2,
            lumens: 1.0,
            peak: 1.0,
            values: vec![1.0, 0.5, 0.0, v, 2.0, -1.0],
        };
        let (a, b) = ([1; 16], [2; 16]);
        let profiles = Profiles::new(&[(a, ies(0.25)), (b, ies(0.75)), (a, ies(0.0))]);
        let mut masked = at(0.0, 0.0, 10.0);
        masked.profile = Some(b);
        let mut unknown = at(1.0, 0.0, 10.0);
        unknown.profile = Some([3; 16]);
        let (lamps, g) = grid(&[masked, unknown, at(2.0, 0.0, 10.0)], &profiles);
        let start = lamps[0].axis[3] as usize;
        assert_eq!(&g[start..start + 2], [3, 2]);
        // 1 and 0.5; 0 and 0.75; 1 (2 kept to 1) and 0 (-1 kept to 0).
        assert_eq!(g[start + 2], 65535 | 32768 << 16);
        assert_eq!(g[start + 3], 49151 << 16);
        assert_eq!(g[start + 4], 65535);
        assert_eq!(g.len(), start + 5);
        assert_eq!(lamps[0].axis[..3], [1.0, 0.0, 0.0]);
        assert_eq!((lamps[1].axis[3], lamps[2].axis[3]), (-1.0, -1.0));
        // No light naming one: none appended.
        let (_, plain_g) = grid(&[at(2.0, 0.0, 10.0)], &profiles);
        assert_eq!(plain_g, plain(&[at(2.0, 0.0, 10.0)]).1);
    }

    #[test]
    fn a_city_wide_spread_keeps_the_grid_bounded() {
        let lights = [at(-20_000.0, -20_000.0, 40.0), at(20_000.0, 20_000.0, 40.0)];
        let (_, g) = plain(&lights);
        assert!(g[3] as usize <= MOST_CELLS && g[4] as usize <= MOST_CELLS);
        assert_eq!(listed(&g, 20_000.0, 20_000.0), [1]);
    }
}
