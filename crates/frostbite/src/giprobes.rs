//! Heat's baked local light: the GI grid cells' own probes, as each zone variant's
//! `GiGridStreamingGroupAsset` packs them in its `PackedStreamingGroupResource`, and
//! the light they give at a point (see `docs/FORMATS.md`, "GI grid", "The packed
//! probes").
//!
//! A cell (512 m a side) is a sparse tree: each node splits into 3×3×3 children and
//! holds up to 27 probes on the lattice of its children's near corners, so a level's
//! probes, over all its nodes, lie on one regular lattice a third as fine as the last
//! (170.7, 56.9, 19 and 6.3 m). A probe holds the light by the normal, as the default
//! probe does ([`Probe`]), with the ground's bounce in it; one inside a wall is left dark
//! by the bake, or holds leftovers ([`drop_leftovers`]), and is taken as missing. The
//! light at a point is the finest level whose probes around it are mostly there,
//! trilinear.

use std::collections::HashMap;

use crate::ebx::Partition;
use crate::gigrid::Probe;
use crate::progression::ebx;
use crate::store::Store;
use crate::{Result, bail};

/// The bytes of a page of probes: 512 probes of 16 bytes, 8×8×8.
const PAGE: usize = 0x2000;
/// The tree's levels below a cell.
pub const LEVELS: usize = 4;

/// One GI grid cell's probes as one streaming group carries them: the whole tree,
/// and the pages of probes this group holds (a cell shared by zones spreads its pages
/// over their groups; [`Cell::merge`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// Its index in the grid (`CellIndex`).
    pub index: u32,
    /// Its least corner, in metres (Frostbite's axes, y up).
    pub corner: [f32; 3],
    /// Its edge, in metres.
    pub size: f32,
    /// Each node: its first child's node and its first probe's index, then which of
    /// its 27 children and probes are there (bit x + 3y + 9z).
    nodes: Vec<[u32; 4]>,
    /// Each probe's place in the pages: its page less one, and its slot there
    /// (x + 8y + 64z).
    addresses: Vec<(u16, u16)>,
    /// The pages this group holds, by number.
    pages: HashMap<u32, Vec<u8>>,
}

fn u32_at(d: &[u8], at: usize) -> Result<u32> {
    match d.get(at..at.wrapping_add(4)) {
        Some(b) => Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        None => bail!("GI probes: a u32 at {at:#x} past the end ({:#x})", d.len()),
    }
}

fn f32_at(d: &[u8], at: usize) -> Result<f32> {
    u32_at(d, at).map(f32::from_bits)
}

fn slice(d: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    match at.checked_add(len).and_then(|end| d.get(at..end)) {
        Some(s) => Ok(s),
        None => bail!("GI probes: {len:#x} bytes at {at:#x} past the end"),
    }
}

/// A `count`, `offset` pair at `at` from `base`, the offset from `base`, checked to
/// leave `count` items of `size` bytes inside `d`.
fn table(d: &[u8], base: usize, at: usize, size: usize) -> Result<(usize, usize)> {
    let count = u32_at(d, base + at)? as usize;
    let offset = base + u32_at(d, base + at + 4)? as usize;
    slice(d, offset, count.saturating_mul(size))?;
    Ok((count, offset))
}

/// The cells of a `PackedStreamingGroupResource`: a u32 cell count, a u32 offset of
/// the cell table, then each cell's index, chunk count and the offset of its chunk
/// table (16 bytes a row), each chunk its size and offset (16 bytes a row). A chunk
/// is a 0x40-byte `RTXE` header, then a `PIPC` block (the tree) or a `PBPC` block
/// (pages of probes). A cell without its tree is left out.
pub fn parse(d: &[u8]) -> Result<Vec<Cell>> {
    let count = u32_at(d, 0)? as usize;
    let at = u32_at(d, 4)? as usize;
    slice(d, at, count.saturating_mul(16))?;
    let mut cells = Vec::new();
    for c in 0..count {
        let row = at + 16 * c;
        let index = u32_at(d, row)?;
        let chunks = u32_at(d, row + 4)? as usize;
        let table_at = u32_at(d, row + 8)? as usize;
        slice(d, table_at, chunks.saturating_mul(16))?;
        let mut tree = None;
        let mut pages = HashMap::new();
        for k in 0..chunks {
            let size = u32_at(d, table_at + 16 * k)? as usize;
            let offset = u32_at(d, table_at + 16 * k + 4)? as usize;
            let chunk = slice(d, offset, size)?;
            match chunk.get(0..4) {
                Some(b"RTXE") => {}
                _ => bail!("GI probes: cell {index}'s chunk {k} isn't RTXE"),
            }
            match chunk.get(0x48..0x4c) {
                Some(b"PIPC") => tree = Some(read_tree(chunk)?),
                Some(b"PBPC") => read_pages(chunk, &mut pages)?,
                m => bail!("GI probes: cell {index}'s chunk {k} is {m:?}"),
            }
        }
        if let Some((corner, size, nodes, addresses)) = tree {
            cells.push(Cell {
                index,
                corner,
                size,
                nodes,
                addresses,
                pages,
            });
        }
    }
    Ok(cells)
}

type Tree = ([f32; 3], f32, Vec<[u32; 4]>, Vec<(u16, u16)>);

/// A `PIPC` block (at 0x48 in its chunk). From its start plus 8: at 0x1c the nodes'
/// count and offset (16 bytes each: first child, first probe, child mask, probe
/// mask), at 0x28 the probes' (4 bytes each: page less one in the low u16, slot in
/// the high), at 0x40 the cell's corner and edge as four floats.
fn read_tree(chunk: &[u8]) -> Result<Tree> {
    let base = 0x50;
    let corner = [
        f32_at(chunk, base + 0x40)?,
        f32_at(chunk, base + 0x44)?,
        f32_at(chunk, base + 0x48)?,
    ];
    let size = f32_at(chunk, base + 0x4c)?;
    if !(corner.iter().all(|v| v.is_finite()) && size.is_finite() && size > 0.0) {
        bail!("GI probes: a cell at {corner:?}, {size} m");
    }
    let (n, at) = table(chunk, base, 0x1c, 16)?;
    let nodes = (0..n)
        .map(|i| {
            let r = at + 16 * i;
            Ok([
                u32_at(chunk, r)?,
                u32_at(chunk, r + 4)?,
                u32_at(chunk, r + 8)? & 0x07ff_ffff,
                u32_at(chunk, r + 12)? & 0x07ff_ffff,
            ])
        })
        .collect::<Result<Vec<_>>>()?;
    let (n, at) = table(chunk, base, 0x28, 4)?;
    let addresses = (0..n)
        .map(|i| {
            let v = u32_at(chunk, at + 4 * i)?;
            Ok(((v & 0xffff) as u16, (v >> 16) as u16))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((corner, size, nodes, addresses))
}

/// A `PBPC` block's pages into `pages`. From its start plus 8: at 0x14 the page
/// numbers' count and offset (a u32 each), at 0x24 the offset of a row giving the
/// page size (0x2000), a 4, the bytes of all the pages and their offset.
fn read_pages(chunk: &[u8], pages: &mut HashMap<u32, Vec<u8>>) -> Result<()> {
    let base = 0x50;
    let (n, ids) = table(chunk, base, 0x14, 4)?;
    let row = base + u32_at(chunk, base + 0x24)? as usize;
    let size = u32_at(chunk, row)? as usize;
    let total = u32_at(chunk, row + 8)? as usize;
    let data = base + u32_at(chunk, row + 12)? as usize;
    if size != PAGE || total != n.saturating_mul(PAGE) {
        bail!("GI probes: pages of {size:#x} bytes, {total:#x} for {n}");
    }
    for k in 0..n {
        let id = u32_at(chunk, ids + 4 * k)?;
        pages.insert(id, slice(chunk, data + PAGE * k, PAGE)?.to_vec());
    }
    Ok(())
}

/// A packed float of `bits` mantissa bits under a 5-bit exponent (the unsigned
/// 11- and 10-bit floats), as f32.
fn small_float(v: u32, bits: u32) -> f32 {
    let m = (v & ((1 << bits) - 1)) as f32 / (1u32 << bits) as f32;
    let e = (v >> bits) & 31;
    match e {
        0 => m * 2f32.powi(-14),
        31 => f32::INFINITY,
        e => (1.0 + m) * 2f32.powi(e as i32 - 15),
    }
}

/// An R11G11B10 unsigned float colour (red in the low bits).
pub fn r11g11b10(v: u32) -> [f32; 3] {
    [
        small_float(v & 0x7ff, 6),
        small_float((v >> 11) & 0x7ff, 6),
        small_float(v >> 22, 5),
    ]
}

/// The nearest unsigned float of `bits` mantissa bits under a 5-bit exponent to `v`:
/// 0 for a negative or NaN one, the greatest finite for one past it.
fn to_small_float(v: f32, bits: u32) -> u32 {
    let most = (31 << bits) - 1;
    if v.is_nan() || v <= 0.0 {
        return 0;
    }
    // The f32's exponent rebased from 127 to 15, its mantissa rounded to `bits`.
    let v = v.max(2f32.powi(-14)).to_bits() - (112 << 23);
    ((v + (1 << (22 - bits))) >> (23 - bits)).min(most)
}

/// `p` as a cell's probe packs it, or none, for the shader: its constant term as
/// R11G11B10, then its x, y and z terms, a word each: red, green and blue in the low
/// three bytes, each over twice the constant ([`Cell::light`]), and in the x term's
/// high byte 255 where there is a probe. All 0 for none.
pub fn pack(p: Option<&Probe>) -> [u32; 4] {
    let Some(Probe {
        sh: [c, linear @ ..],
    }) = p
    else {
        return [0; 4];
    };
    let constant =
        to_small_float(c[0], 6) | to_small_float(c[1], 6) << 11 | to_small_float(c[2], 5) << 22;
    let [x, y, z] = linear.map(|t| {
        let b: [u32; 3] = std::array::from_fn(|k| {
            let share = if c[k] > 0.0 { t[k] / (2.0 * c[k]) } else { 0.0 };
            ((share + 1.0) * 127.5).round().clamp(0.0, 255.0) as u32
        });
        b[0] | b[1] << 8 | b[2] << 16
    });
    [constant, x | 0xff << 24, y, z]
}

impl Cell {
    /// Takes in `other`'s pages where it is the same cell (another zone's group).
    pub fn merge(&mut self, other: Cell) {
        if other.index == self.index && other.nodes == self.nodes {
            for (id, page) in other.pages {
                self.pages.entry(id).or_insert(page);
            }
        }
    }

    /// Probe `i`'s 16 bytes; none where its page isn't here.
    fn bytes(&self, i: usize) -> Option<&[u8; 16]> {
        let &(page, slot) = self.addresses.get(i)?;
        let page = self.pages.get(&(u32::from(page) + 1))?;
        let at = 16 * usize::from(slot);
        page.get(at..at + 16)?.try_into().ok()
    }

    /// How many probes the tree places.
    pub fn probe_count(&self) -> usize {
        self.addresses.len()
    }

    /// Probe `i`, in cd/m²: its constant term the first 4 of its 16 bytes (R11G11B10),
    /// then its x, y and z terms, 4 bytes each: one not read, then blue, green, red,
    /// each `2 * constant * (byte / 127.5 - 1)`. None where its page isn't here, or the bake left it out
    /// (inside a wall). Such a probe's first u32 is below 512, no green or blue at
    /// all: 0, or what reads as a slot in the page (another probe's, x + 8y + 64z),
    /// and the rest small numbers, not light.
    pub fn light(&self, i: usize) -> Option<Probe> {
        let b = self.bytes(i)?;
        let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let c = r11g11b10(v);
        let term = |t: usize| {
            std::array::from_fn(|k| 2.0 * c[k] * (f32::from(b[4 * t + 3 - k]) / 127.5 - 1.0))
        };
        (v >= 0x800 && c.iter().all(|x| x.is_finite())).then(|| Probe {
            sh: [c, term(1), term(2), term(3)],
        })
    }

    /// Every probe the tree places: its level, its place on that level's lattice
    /// counted from the cell's corner, and its light ([`Cell::light`]). A node or
    /// probe index out of range, or a loop, ends that branch.
    pub fn probes(&self) -> Vec<(usize, [i32; 3], Option<Probe>)> {
        let mut out = Vec::new();
        let mut stack = vec![(0usize, 0usize, [0i32; 3])];
        let mut seen = vec![false; self.nodes.len()];
        while let Some((n, level, at)) = stack.pop() {
            if level >= LEVELS || !seen.get(n).is_some_and(|s| !s) {
                continue;
            }
            seen[n] = true;
            let [child, probe, children, probes] = self.nodes[n];
            let mut k = 0usize;
            let mut c = 0usize;
            for b in 0..27 {
                let local: [i32; 3] = [b % 3, (b / 3) % 3, b / 9];
                let place = std::array::from_fn(|j| at[j] * 3 + local[j]);
                if probes >> b & 1 == 1 {
                    out.push((level, place, self.light(probe as usize + k)));
                    k += 1;
                }
                if children >> b & 1 == 1 {
                    stack.push((child as usize + c, level + 1, place));
                    c += 1;
                }
            }
        }
        out
    }
}

/// The cells of a zone variant's GI grid (`zone` a zone's bundle name,
/// `levels/mainlevel/worldart_zs_494`, `variant` one of [`crate::gigrid::VARIANTS`]):
/// its streaming group's packed probes.
pub fn read(store: &Store, zone: &str, variant: &str) -> Result<Vec<Cell>> {
    let name = format!("{zone}_{variant}");
    let data = ebx(store, &name)?;
    let p = Partition::parse(&data)?;
    let group = (p.imports.iter())
        .filter_map(|i| store.partition_name(&i.partition))
        .find(|n| n.to_ascii_lowercase().contains("gigridstreaminggroup"))
        .map(str::to_string);
    let Some(group) = group else {
        bail!("{name}: no GI grid streaming group");
    };
    let data = ebx(store, &group)?;
    let id = Partition::parse(&data)?.resource("PackedStreamingGroupResource")?;
    let Some(at) = store.res_by_id(id) else {
        bail!("{group}: its packed probes {id:016x} aren't in the store");
    };
    parse(&store.entries()?.read(at)?)
}

/// Whether a probe's bytes at each time of day are leftovers: the bake writes nothing
/// for a probe inside a wall, so its slot keeps what the reused buffer last held,
/// often another place's or time's light. The tree and what is walled in are the same
/// at every time, so a probe is one if it is dark at any, if its direction (the signed
/// bytes, from the geometry) isn't the same at all, or if two times' bytes are equal.
fn is_leftover(times: &[&[u8; 16]]) -> bool {
    let dark = |b: &[u8; 16]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) < 0x800;
    let facing = |b: &[u8; 16]| [b[4], b[8], b[12]];
    times
        .iter()
        .enumerate()
        .any(|(i, a)| dark(a) || (times[..i].iter()).any(|b| a == b || facing(a) != facing(b)))
}

/// Darkens the leftover probes ([`is_leftover`]) of a zone's cells, `times` each time
/// of day's; a cell is told by its corner, as its index differs by time.
pub fn drop_leftovers(times: &mut [Vec<Cell>]) {
    let mut drops = Vec::new();
    for (t, cells) in times.iter().enumerate() {
        for (c, cell) in cells.iter().enumerate() {
            let same: Vec<&Cell> = (times.iter().flatten())
                .filter(|o| {
                    o.corner == cell.corner
                        && o.nodes == cell.nodes
                        && o.addresses == cell.addresses
                })
                .collect();
            for i in 0..cell.probe_count() {
                let bytes: Vec<_> = same.iter().filter_map(|o| o.bytes(i)).collect();
                if is_leftover(&bytes) {
                    drops.push((t, c, i));
                }
            }
        }
    }
    for (t, c, i) in drops {
        let cell = &mut times[t][c];
        let (page, slot) = cell.addresses[i];
        let at = 16 * usize::from(slot);
        if let Some(b) =
            (cell.pages.get_mut(&(u32::from(page) + 1))).and_then(|p| p.get_mut(at..at + 16))
        {
            b.fill(0);
        }
    }
}

/// Probes on their levels' lattices, for the light at a point ([`Probes::at`]).
#[derive(Debug, Clone, Default)]
pub struct Probes {
    /// The first cell's corner, where the lattices start.
    origin: [f32; 3],
    /// A cell's edge.
    size: f32,
    /// Each level's probes that have light, by place on its lattice.
    levels: [HashMap<[i32; 3], Probe>; LEVELS],
    /// The cells' least and greatest corners.
    pub bounds: Option<([f32; 3], [f32; 3])>,
}

impl Probes {
    /// The probes of `cells`, laid on one set of lattices from the first's corner; a
    /// cell of another edge, or not a whole number of cells away, is left out.
    pub fn new(cells: &[Cell]) -> Self {
        let mut out = Self::default();
        let Some(first) = cells.first() else {
            return out;
        };
        out.origin = first.corner;
        out.size = first.size;
        for cell in cells {
            let off = std::array::from_fn::<f32, 3, _>(|j| {
                (cell.corner[j] - first.corner[j]) / first.size
            });
            if cell.size != first.size || off.iter().any(|v| (v - v.round()).abs() > 1e-3) {
                continue;
            }
            let off = off.map(|v| v.round() as i32);
            for (level, place, light) in cell.probes() {
                let Some(light) = light else { continue };
                let scale = 3i32.pow(level as u32 + 1);
                let key = std::array::from_fn(|j| off[j] * scale + place[j]);
                out.levels[level].insert(key, light);
            }
            let hi = cell.corner.map(|v| v + cell.size);
            out.bounds = Some(match out.bounds {
                None => (cell.corner, hi),
                Some((lo, h)) => (
                    std::array::from_fn(|j| lo[j].min(cell.corner[j])),
                    std::array::from_fn(|j| h[j].max(hi[j])),
                ),
            });
        }
        out
    }

    /// The light at `p`, by the normal: from the finest
    /// level whose eight probes around `p` have light for more than a third of their
    /// trilinear weight, those weighted; none where no level has.
    pub fn at(&self, p: [f32; 3]) -> Option<Probe> {
        if self.size.is_nan() || self.size <= 0.0 || p.iter().any(|v| !v.is_finite()) {
            return None;
        }
        for level in (0..LEVELS).rev() {
            let map = &self.levels[level];
            if map.is_empty() {
                continue;
            }
            let step = self.size / 3f32.powi(level as i32 + 1);
            let f: [f32; 3] = std::array::from_fn(|j| (p[j] - self.origin[j]) / step);
            let base = f.map(|v| v.floor());
            let t: [f32; 3] = std::array::from_fn(|j| f[j] - base[j]);
            let base = base.map(|v| v as i32);
            let (mut sum, mut weight) = ([[0.0f32; 3]; 4], 0.0f32);
            for corner in 0..8 {
                let d = [corner & 1, corner >> 1 & 1, corner >> 2 & 1];
                let key = std::array::from_fn(|j| base[j] + d[j]);
                let w: f32 = (0..3)
                    .map(|j| if d[j] == 1 { t[j] } else { 1.0 - t[j] })
                    .product();
                if let Some(l) = map.get(&key) {
                    for (s, t) in sum.iter_mut().flatten().zip(l.sh.iter().flatten()) {
                        *s += t * w;
                    }
                    weight += w;
                }
            }
            if weight > 1.0 / 3.0 {
                return Some(Probe {
                    sh: sum.map(|t| t.map(|v| v / weight)),
                });
            }
        }
        None
    }

    /// The light on a regular grid over the cells, `step` metres apart from their
    /// least corner (on the lattices), as [`Probes::at`] gives it: the corner and
    /// the grid's size, then each point x fastest, then y, then z; none where
    /// there are no cells or the grid would pass `most` points.
    pub fn grid(&self, step: f32, most: usize) -> Option<Grid> {
        let (lo, hi) = self.bounds?;
        if step.is_nan() || step <= 0.0 {
            return None;
        }
        let dims: [usize; 3] =
            std::array::from_fn(|j| ((hi[j] - lo[j]) / step).round() as usize + 1);
        let n = dims.iter().try_fold(1usize, |a, &d| a.checked_mul(d))?;
        if n > most {
            return None;
        }
        let mut light = Vec::with_capacity(n);
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                for x in 0..dims[0] {
                    let p = [x, y, z].map(|v| v as f32 * step);
                    light.push(self.at(std::array::from_fn(|j| lo[j] + p[j])));
                }
            }
        }
        Some(Grid {
            corner: lo,
            step,
            dims: dims.map(|d| d as u32),
            light,
        })
    }
}

/// The local light on a regular grid ([`Probes::grid`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub corner: [f32; 3],
    pub step: f32,
    pub dims: [u32; 3],
    /// Each point's light, x fastest; none where no probe reaches.
    pub light: Vec<Option<Probe>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(d: &mut Vec<u8>, at: usize, v: u32) {
        if d.len() < at + 4 {
            d.resize(at + 4, 0);
        }
        d[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// A probe's constant term.
    fn constant(p: Option<Probe>) -> Option<[f32; 3]> {
        p.map(|p| p.sh[0])
    }

    /// An R11G11B10 of whole-number exponents: `e` each channel, mantissa 0, so
    /// 2^(e-15).
    fn rgb(e: [u32; 3]) -> u32 {
        (e[0] << 6) | (e[1] << 17) | (e[2] << 27)
    }

    /// A one-cell group laid out as FORMATS.md describes: a root with probes at its
    /// 27 places, one child (slot 0) with all 27 probes; the root's probes on page 1,
    /// the child's on page 2; the child's probes 13 and 26 left out (in a wall), the
    /// first 0, the second naming slot 197.
    fn sample() -> Vec<u8> {
        let mut d = Vec::new();
        put(&mut d, 0, 1); // one cell
        put(&mut d, 4, 0x10); // its row
        put(&mut d, 0x10, 44); // index
        put(&mut d, 0x14, 2); // two chunks
        put(&mut d, 0x18, 0x40); // chunk table
        let tree = 0x100;
        let pages = 0x800;
        put(&mut d, 0x40, 0x600); // tree chunk size
        put(&mut d, 0x44, tree as u32);
        put(&mut d, 0x50, 0x50 + 0x60 + 2 * PAGE as u32); // pages chunk size
        put(&mut d, 0x54, pages as u32);
        // The tree.
        d.resize(tree + 0x600, 0);
        d[tree..tree + 4].copy_from_slice(b"RTXE");
        d[tree + 0x48..tree + 0x4c].copy_from_slice(b"PIPC");
        let b = tree + 0x50;
        put(&mut d, b + 0x1c, 2); // nodes
        put(&mut d, b + 0x20, 0x60);
        put(&mut d, b + 0x28, 54); // probes
        put(&mut d, b + 0x2c, 0x100);
        for (o, v) in [
            (0x40, 3840.0f32),
            (0x44, 46.0),
            (0x48, 1792.0),
            (0x4c, 512.0),
        ] {
            put(&mut d, b + o, v.to_bits());
        }
        // root: first child 1, first probe 0, child mask bit 0, all probes
        for (o, v) in [(0, 1), (4, 0), (8, 1), (12, 0x07ff_ffff)] {
            put(&mut d, b + 0x60 + o, v);
        }
        for (o, v) in [(0, 0), (4, 27), (8, 0), (12, 0x07ff_ffff)] {
            put(&mut d, b + 0x70 + o, v);
        }
        for i in 0..54u32 {
            let (page, local) = (i / 27, i % 27);
            let slot = local % 3 + 8 * (local / 3 % 3) + 64 * (local / 9);
            put(&mut d, b + 0x100 + 4 * i as usize, page | slot << 16);
        }
        // The pages: root probes 2 cd/m² (exponent 16), the child's 4 (17).
        d.resize(pages + 0x50 + 0x60 + 2 * PAGE, 0);
        d[pages..pages + 4].copy_from_slice(b"RTXE");
        d[pages + 0x48..pages + 0x4c].copy_from_slice(b"PBPC");
        let b = pages + 0x50;
        put(&mut d, b + 0x14, 2); // two page numbers
        put(&mut d, b + 0x18, 0x30);
        put(&mut d, b + 0x30, 1);
        put(&mut d, b + 0x34, 2);
        put(&mut d, b + 0x24, 0x40); // the row
        for (o, v) in [(0, PAGE as u32), (4, 4), (8, 2 * PAGE as u32), (12, 0x60)] {
            put(&mut d, b + 0x40 + o, v);
        }
        for i in 0..54usize {
            let (page, local) = (i / 27, i % 27);
            let slot = local % 3 + 8 * (local / 3 % 3) + 64 * (local / 9);
            let light = match (page, local) {
                (1, 13) => 0,
                (1, 26) => 197,
                (0, _) => rgb([16; 3]),
                _ => rgb([17; 3]),
            };
            put(&mut d, b + 0x60 + PAGE * page + 16 * slot, light);
        }
        d
    }

    #[test]
    fn r11g11b10_reads_the_three_floats() {
        assert_eq!(r11g11b10(rgb([15, 16, 14])), [1.0, 2.0, 0.5]);
        // Red's mantissa half: 1.5.
        assert_eq!(r11g11b10(15 << 6 | 32)[0], 1.5);
        assert_eq!(r11g11b10(0), [0.0; 3]);
    }

    /// A probe of 2, 1 and 4 cd/m² whose x, y and z terms' bytes (not read, blue,
    /// green, red) are the ones given, on page 1's slot 0.
    fn with_terms(terms: [[u8; 4]; 3]) -> Probe {
        let mut d = sample();
        let at = 0x800 + 0x50 + 0x60;
        put(&mut d, at, rgb([16, 15, 17]));
        for (i, t) in terms.into_iter().enumerate() {
            put(&mut d, at + 4 + 4 * i, u32::from_le_bytes(t));
        }
        parse(&d).unwrap()[0].light(0).unwrap()
    }

    #[test]
    fn a_probes_linear_terms_are_shares_of_twice_its_constant() {
        // Blue, green, red after a byte that isn't light: 255 is twice the constant
        // term, 0 less twice, 51 less 1.2 times.
        let p = with_terms([[9, 0, 51, 255], [7, 255, 255, 255], [0; 4]]);
        assert_eq!(p.sh[0], [2.0, 1.0, 4.0]);
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-5);
        assert!(near(p.sh[1], [4.0, -1.2, -8.0]), "{:?}", p.sh[1]);
        assert!(near(p.sh[2], [4.0, 2.0, 8.0]), "{:?}", p.sh[2]);
        assert!(near(p.sh[3], [-4.0, -2.0, -8.0]), "{:?}", p.sh[3]);
    }

    #[test]
    fn a_probe_packs_as_its_bytes_in_the_shaders_order() {
        let p = with_terms([[9, 0, 51, 255], [7, 1, 128, 200], [0; 4]]);
        assert_eq!(
            pack(Some(&p)),
            [rgb([16, 15, 17]), 0xff00_33ff, 0x0001_80c8, 0]
        );
        assert_eq!(pack(None), [0; 4]);
        // A channel with no light has no direction, one too bright or broken is kept
        // in what the floats hold.
        let odd = Probe {
            sh: [[0.0, 1e9, f32::NAN], [5.0; 3], [0.0; 3], [f32::NAN; 3]],
        };
        let [c, x, _, z] = pack(Some(&odd));
        assert_eq!(r11g11b10(c), [0.0, 65024.0, 0.0]);
        assert_eq!((x, z), (0xff80_8080, 0x0080_0080));
    }

    #[test]
    fn a_walled_in_probes_leftovers_are_dropped_at_every_time() {
        // Page 1's slots 0, 1, 2 and 8 are the root's probes 0 to 3: constant, then
        // each term's word, its first byte the direction's.
        let at = |slot: usize| 0x800 + 0x50 + 0x60 + 16 * slot;
        let time = |e: u32, dark: bool, facing: u32, copy: u32| {
            let mut d = sample();
            for (slot, c, x) in [
                (0, rgb([e; 3]), 5),
                (1, if dark { 0 } else { rgb([e; 3]) }, 5),
                (2, rgb([e; 3]), facing),
                (8, rgb([copy; 3]), 5),
            ] {
                put(&mut d, at(slot), c);
                put(&mut d, at(slot) + 4, x);
            }
            parse(&d).unwrap()
        };
        let mut times = [time(16, false, 5, 18), time(17, true, 9, 18)];
        // The rest of the sample is the same at both times, so leftovers too.
        drop_leftovers(&mut times);
        for (cells, own) in times.iter().zip([2.0, 4.0]) {
            let light: Vec<_> = (0..4).map(|i| constant(cells[0].light(i))).collect();
            // Kept; dark at one time; facing elsewhere at one; the same bytes at both.
            assert_eq!(light, [Some([own; 3]), None, None, None]);
        }
        // One time alone has nothing to tell by.
        let mut alone = [time(16, false, 5, 18)];
        let before = alone.clone();
        drop_leftovers(&mut alone);
        assert_eq!(alone[0][0].light(3), before[0][0].light(3));
    }

    /// Zone 358's overcast cell 261 at (768, 46, 4,864): a fifth of its lit probes read
    /// 400 to 17,000 cd/m², midday's sizes, before its leftovers are dropped.
    #[test]
    fn zone_358_overcast_has_no_midday_leftovers() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let mut times = crate::gigrid::VARIANTS
            .map(|v| read(&store, "levels/mainlevel/worldart_zs_358", v).unwrap());
        let count = |cells: &[Cell]| {
            let c = cells.iter().find(|c| c.index == 261).unwrap();
            let g: Vec<f32> = (c.probes().iter())
                .filter_map(|p| p.2.as_ref().map(|l| l.sh[0][1]))
                .collect();
            (g.len(), g.iter().filter(|&&g| g > 400.0).count())
        };
        assert_eq!(count(&times[3]), (2560, 528));
        drop_leftovers(&mut times);
        let (lit, bright) = count(&times[3]);
        assert_eq!(bright, 0);
        assert!((1692..1800).contains(&lit), "{lit}");
    }

    #[test]
    fn a_packed_group_reads_its_tree_and_pages() {
        let cells = parse(&sample()).unwrap();
        assert_eq!(cells.len(), 1);
        let c = &cells[0];
        assert_eq!(
            (c.index, c.corner, c.size),
            (44, [3840.0, 46.0, 1792.0], 512.0)
        );
        assert_eq!(c.probe_count(), 54);
        assert_eq!(constant(c.light(0)), Some([2.0; 3]));
        assert_eq!(constant(c.light(27)), Some([4.0; 3]));
        assert_eq!(c.light(27 + 13), None, "a dark probe is missing");
        assert_eq!(c.light(27 + 26), None, "so is one naming a slot");
        let p: Vec<_> = (c.probes().into_iter())
            .map(|(level, at, l)| (level, at, constant(l)))
            .collect();
        assert_eq!(p.len(), 54);
        // The child (slot 0) lies at the root's corner, three times as fine.
        assert!(p.contains(&(1, [2, 1, 0], Some([4.0; 3]))));
        assert!(p.contains(&(0, [2, 1, 0], Some([2.0; 3]))));
    }

    #[test]
    fn the_light_is_the_finest_level_around_a_point() {
        let cells = parse(&sample()).unwrap();
        let probes = Probes::new(&cells);
        let c = [3840.0, 46.0, 1792.0];
        let at = |d: [f32; 3]| constant(probes.at(std::array::from_fn(|j| c[j] + d[j])));
        // Inside the child's lattice (56.9 m apart up to 113.8): its 4 cd/m².
        assert_eq!(at([10.0, 10.0, 10.0]), Some([4.0; 3]));
        // Halfway from the dark probe to the next its neighbour still gives 4; on the
        // dark probe itself the child has nothing, and the root's 2 stands.
        let step = 512.0 / 9.0;
        assert_eq!(at([step * 1.5, step, step]), Some([4.0; 3]));
        assert_eq!(at([step, step, step]), Some([2.0; 3]));
        // Past the child, the root's 2.
        assert_eq!(at([300.0, 100.0, 300.0]), Some([2.0; 3]));
        // Outside the cell: nothing.
        assert_eq!(at([-400.0, 0.0, 0.0]), None);
        assert_eq!(probes.at([f32::NAN; 3]), None);
    }

    #[test]
    fn the_grid_covers_the_cells_on_the_lattice() {
        let probes = Probes::new(&parse(&sample()).unwrap());
        let g = probes.grid(512.0 / 27.0, 100_000).unwrap();
        assert_eq!(g.dims, [28; 3]);
        assert_eq!(g.light.len(), 28 * 28 * 28);
        assert_eq!(constant(g.light[0]), Some([4.0; 3]));
        assert!(probes.grid(1.0, 1000).is_none(), "too many points");
    }

    #[test]
    fn broken_groups_are_errors_not_panics() {
        let d = sample();
        for n in [0, 3, 0x20, 0x150, 0x7ff, d.len() - 1] {
            let _ = parse(&d[..n]);
        }
        let mut bad = d.clone();
        put(&mut bad, 0, u32::MAX);
        assert!(parse(&bad).is_err());
        let mut bad = d.clone();
        bad[0x100] = b'X';
        assert!(parse(&bad).is_err());
        // A tree whose child points back at the root ends there.
        let mut looped = d;
        put(&mut looped, 0x150 + 0x70, 0);
        put(&mut looped, 0x150 + 0x78, 1);
        let cells = parse(&looped).unwrap();
        assert!(cells[0].probes().len() <= 54);
    }

    /// Zone 494's midday group from the store `NFSH_STORE` points at, checked by
    /// hand: six cells; cell 44 at (3,840, 46, 1,792), 2,737 probes on four levels,
    /// pages 1 to 4 here (the rest in its other zones' groups); its root probe at
    /// (0, 1, 0), 171 m up at the cell's corner, lit like open sky, the one below it
    /// on the ground five times darker; the light 150 m up in cell 51 like the sky's.
    #[test]
    fn zone_494_midday_reads_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let cells = read(&store, "levels/mainlevel/worldart_zs_494", "midday").unwrap();
        let idx: Vec<u32> = cells.iter().map(|c| c.index).collect();
        assert_eq!(idx, [44, 51, 95, 74, 182, 29]);
        let c = &cells[0];
        assert_eq!((c.corner, c.size), ([3840.0, 46.0, 1792.0], 512.0));
        assert_eq!(c.probe_count(), 2737);
        let mut pages: Vec<u32> = c.pages.keys().copied().collect();
        pages.sort_unstable();
        assert_eq!(pages, [1, 2, 3, 4]);
        assert_eq!(constant(c.light(3)), Some([6848.0, 9472.0, 11520.0]));
        assert_eq!(constant(c.light(0)), Some([1296.0, 1984.0, 2560.0]));
        let probes = Probes::new(&cells);
        let up = probes
            .at([3840.0 + 300.0, 46.0 + 150.0, 2304.0 + 300.0])
            .unwrap()
            .sh[0];
        assert!((5000.0..20000.0).contains(&up[1]), "{up:?}");
        let g = probes.grid(512.0 / 27.0, 1 << 20).unwrap();
        assert_eq!(g.dims, [55, 28, 82]);
        let lit = g.light.iter().flatten().count();
        // Two fifths lit (52,182 of 126,280): the air above the towers has no
        // probes over it, and is left to the default probe.
        assert!(lit * 5 > g.light.len() * 2, "{lit} of {}", g.light.len());
    }
}
