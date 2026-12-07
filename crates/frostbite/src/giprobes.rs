//! Heat's baked local light: the GI grid cells' own probes, as each zone variant's
//! `GiGridStreamingGroupAsset` packs them in its `PackedStreamingGroupResource`, and
//! the light they give at a point (see `docs/FORMATS.md`, "GI grid", "The packed
//! probes").
//!
//! A cell (512 m a side) is a sparse tree: each node splits into 3×3×3 children and
//! holds up to 27 probes on the lattice of its children's near corners, so a level's
//! probes, over all its nodes, lie on one regular lattice a third as fine as the last
//! (170.7, 56.9, 19 and 6.3 m). A probe's constant term (the light's average) is read;
//! one inside a wall is left dark by the bake and taken as missing. The light at a
//! point is the finest level whose probes around it are mostly there, trilinear.

use std::collections::HashMap;

use crate::ebx::Partition;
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

impl Cell {
    /// Takes in `other`'s pages where it is the same cell (another zone's group).
    pub fn merge(&mut self, other: Cell) {
        if other.index == self.index && other.nodes == self.nodes {
            for (id, page) in other.pages {
                self.pages.entry(id).or_insert(page);
            }
        }
    }

    /// How many probes the tree places.
    pub fn probe_count(&self) -> usize {
        self.addresses.len()
    }

    /// Probe `i`'s constant term, red, green, blue, in cd/m² (the first 4 of its 16
    /// bytes, R11G11B10): none where its page isn't here, or the bake left it out
    /// (inside a wall). Such a probe's first u32 is below 512, no green or blue at
    /// all: 0, or what reads as a slot in the page (another probe's, x + 8y + 64z),
    /// and the rest small numbers, not light.
    pub fn light(&self, i: usize) -> Option<[f32; 3]> {
        let &(page, slot) = self.addresses.get(i)?;
        let page = self.pages.get(&(u32::from(page) + 1))?;
        let at = 16 * usize::from(slot);
        let v = u32::from_le_bytes(page.get(at..at + 4)?.try_into().ok()?);
        let c = r11g11b10(v);
        (v >= 0x800 && c.iter().all(|x| x.is_finite())).then_some(c)
    }

    /// Every probe the tree places: its level, its place on that level's lattice
    /// counted from the cell's corner, and its light ([`Cell::light`]). A node or
    /// probe index out of range, or a loop, ends that branch.
    pub fn probes(&self) -> Vec<(usize, [i32; 3], Option<[f32; 3]>)> {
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

/// Probes on their levels' lattices, for the light at a point ([`Probes::at`]).
#[derive(Debug, Clone, Default)]
pub struct Probes {
    /// The first cell's corner, where the lattices start.
    origin: [f32; 3],
    /// A cell's edge.
    size: f32,
    /// Each level's probes that have light, by place on its lattice.
    levels: [HashMap<[i32; 3], [f32; 3]>; LEVELS],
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

    /// The light at `p` (red, green, blue constant terms, cd/m²): from the finest
    /// level whose eight probes around `p` have light for more than a third of their
    /// trilinear weight, those weighted; none where no level has.
    pub fn at(&self, p: [f32; 3]) -> Option<[f32; 3]> {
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
            let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
            for corner in 0..8 {
                let d = [corner & 1, corner >> 1 & 1, corner >> 2 & 1];
                let key = std::array::from_fn(|j| base[j] + d[j]);
                let w: f32 = (0..3)
                    .map(|j| if d[j] == 1 { t[j] } else { 1.0 - t[j] })
                    .product();
                if let Some(l) = map.get(&key) {
                    for k in 0..3 {
                        sum[k] += l[k] * w;
                    }
                    weight += w;
                }
            }
            if weight > 1.0 / 3.0 {
                return Some(sum.map(|v| v / weight));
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
    pub light: Vec<Option<[f32; 3]>>,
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
        assert_eq!(c.light(0), Some([2.0; 3]));
        assert_eq!(c.light(27), Some([4.0; 3]));
        assert_eq!(c.light(27 + 13), None, "a dark probe is missing");
        assert_eq!(c.light(27 + 26), None, "so is one naming a slot");
        let p = c.probes();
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
        let at = |d: [f32; 3]| probes.at(std::array::from_fn(|j| c[j] + d[j]));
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
        assert_eq!(g.light[0], Some([4.0; 3]));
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
        assert_eq!(c.light(3), Some([6848.0, 9472.0, 11520.0]));
        assert_eq!(c.light(0), Some([1296.0, 1984.0, 2560.0]));
        let probes = Probes::new(&cells);
        let up = probes
            .at([3840.0 + 300.0, 46.0 + 150.0, 2304.0 + 300.0])
            .unwrap();
        assert!((5000.0..20000.0).contains(&up[1]), "{up:?}");
        let g = probes.grid(512.0 / 27.0, 1 << 20).unwrap();
        assert_eq!(g.dims, [55, 28, 82]);
        let lit = g.light.iter().flatten().count();
        // Two fifths lit (52,182 of 126,280): the air above the towers has no
        // probes over it, and is left to the default probe.
        assert!(lit * 5 > g.light.len() * 2, "{lit} of {}", g.light.len());
    }
}
