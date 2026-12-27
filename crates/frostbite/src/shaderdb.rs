//! A level's shader database: its parameter blocks (the textures each shader binds
//! and its named constants) and its shader permutations (see docs/FORMATS.md,
//! "Terrain layers"), and what the textures a program reads but its block does not
//! bind hold.
//! Little-endian.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::dxbc::{self, Instruction};
use crate::ebx::name_hash;
use crate::reader::Reader;
use crate::store::Store;
use crate::{Error, Result, bail};

/// Palm City's shader database, a res.
pub const MAINLEVEL: &str = "levels/mainlevel/mainlevel/shaderdb";
/// The cars' shader database (`vehicles/shaders/...`), a res.
pub const VEHICLES: &str = "vehicles/globalvehiclesharedbundle/shaderdb";

/// The parameter blocks' count, and where the first starts.
const BLOCK_COUNT_AT: usize = 0x18;
const BLOCKS: usize = 0x1C;
/// A block's header: its size, then six offsets from its start; its textures lie
/// between the second and third.
const BLOCK_HEADER: usize = 56;
const TEXTURE: usize = 16;
/// A constant: its name (32 bytes, NUL-padded), its name hash, a slot word, a count
/// and a default `Vec4`; they lie between the block's third and fourth offsets.
const CONSTANT: usize = 60;
const CONSTANT_NAME: usize = 32;
/// Where a constant's default `Vec4` starts: after its name, hash, slot word and count.
const CONSTANT_DEFAULT: usize = CONSTANT_NAME + 12;
/// Where a file holds its programs' count (the programs follow it), then its
/// permutations' (theirs follow 8 bytes on); the sections between the blocks and them
/// are not worked out, so these are not found from the file but known per file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// The vertex programs' count (the programs follow it), when worked out.
    pub vertex_program_count_at: Option<usize>,
    pub program_count_at: usize,
    pub permutation_count_at: usize,
}

impl Layout {
    /// Palm City's ([`MAINLEVEL`]).
    pub const MAINLEVEL: Self = Self {
        vertex_program_count_at: Some(0x36_7854),
        program_count_at: 0x39_8338,
        permutation_count_at: 0x3D_0808,
    };
    /// The cars' ([`VEHICLES`]): 707 blocks, 782 programs, 10228 permutations.
    pub const VEHICLES: Self = Self {
        vertex_program_count_at: None,
        program_count_at: 0xB_4590,
        permutation_count_at: 0xB_D840,
    };

    fn permutations(&self) -> usize {
        self.permutation_count_at + 8
    }
}

/// A program's record: 16 bytes, its GUID, then 16 bytes.
const PROGRAM: usize = 48;
const PROGRAM_GUID: usize = 16;
/// A permutation's record, and where in it its parameter block and its program
/// (bytecode) are; after all of them, a second record of each, starting with its
/// shader's name hash.
const PERMUTATION: usize = 176;
const BLOCK_AT: usize = 68;
const PROGRAM_AT: usize = 28;
/// Where in a permutation's record its vertex program is, an index into
/// [`ShaderDb::vertex_programs`].
const VERTEX_PROGRAM_AT: usize = 20;
const PERMUTATION_NAME: usize = 32;

/// A texture a parameter block binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    /// The texture's name hash ([`crate::ebx::name_hash`] of its lowercase ebx name).
    pub texture: u32,
    pub slot: u32,
}

/// A constant a parameter block names.
#[derive(Debug, Clone, PartialEq)]
pub struct Constant {
    pub name: String,
    /// Its register in the program's constant buffer 1: its place in the block's
    /// list.
    pub register: u32,
    /// Its value where a material sets none.
    pub default: [f32; 4],
}

/// What a texture holds that the engine supplies to a terrain or decal program (one
/// its parameter block does not bind), told by the constant its reads' coordinates
/// are mapped by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Supplied {
    /// The terrain's heightfield (`worldToHeightfieldUvTransform`).
    Heightfield,
    /// The terrain's global colour (`worldToGlobalColorUvTransform`).
    GlobalColor,
    /// The layers' masks (`worldToMask<n>UvTransform`).
    Mask,
    /// None of these.
    Unknown,
}

/// The slots program `code` reads that its block, binding `bound` and naming
/// `constants`, does not bind, with what each holds.
pub fn supplied(
    code: &[Instruction],
    bound: &[Binding],
    constants: &[Constant],
) -> BTreeMap<u32, Supplied> {
    dxbc::read_slots(code)
        .into_iter()
        .filter(|s| bound.iter().all(|b| b.slot != *s))
        .map(|slot| {
            let names: Vec<&str> = dxbc::read_constants(code, slot)
                .into_iter()
                .filter(|&(buffer, _)| buffer == 1)
                .filter_map(|(_, r)| constants.iter().find(|c| c.register == r))
                .map(|c| c.name.as_str())
                .collect();
            let has = |n: &str| names.contains(&n);
            let kind = if has("worldToHeightfieldUvTransform") {
                Supplied::Heightfield
            } else if has("worldToGlobalColorUvTransform") {
                Supplied::GlobalColor
            } else if names
                .iter()
                .any(|n| n.starts_with("worldToMask") && n.ends_with("UvTransform"))
            {
                Supplied::Mask
            } else {
                Supplied::Unknown
            };
            (slot, kind)
        })
        .collect()
}

/// One compiled variant of a shader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permutation {
    /// Its shader's name hash ([`crate::ebx::name_hash`] of its lowercase name).
    pub shader: u32,
    /// Its parameter block, an index into [`ShaderDb::blocks`].
    pub block: u32,
    /// Its program, an index into [`ShaderDb::programs`].
    pub program: u32,
    /// Its vertex program, an index into [`ShaderDb::vertex_programs`]; `None` where
    /// the file's are not worked out, or it names none of them.
    pub vertex_program: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShaderDb {
    /// Each parameter block's textures, in the order it lists them.
    pub blocks: Vec<Vec<Binding>>,
    /// Each parameter block's constants, in its order.
    pub constants: Vec<Vec<Constant>>,
    /// Each program's GUID, as stored: its bytecode is the res [`program_name`] names.
    pub programs: Vec<[u8; 16]>,
    /// Each vertex program's GUID, likewise; empty where not worked out.
    pub vertex_programs: Vec<[u8; 16]>,
    pub permutations: Vec<Permutation>,
}

impl ShaderDb {
    /// Palm City's file ([`Layout::MAINLEVEL`]).
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_with(data, Layout::MAINLEVEL)
    }

    pub fn parse_with(data: &[u8], layout: Layout) -> Result<Self> {
        let (program_count_at, permutation_count_at, permutations_at) = (
            layout.program_count_at,
            layout.permutation_count_at,
            layout.permutations(),
        );
        let count = Reader::at(data, BLOCK_COUNT_AT)?.u32_le()? as usize;
        let mut blocks = Vec::with_capacity(count.min(data.len() / BLOCK_HEADER));
        let mut constants = Vec::with_capacity(blocks.capacity());
        let mut at = BLOCKS;
        for b in 0..count {
            let block = read_block(data, at).map_err(|e| Error(format!("block {b}: {e}")))?;
            blocks.push(block.1);
            constants.push(block.2);
            at += block.0;
        }
        if at > program_count_at {
            bail!("the blocks end at {at:#x}, past the programs");
        }
        if program_count_at >= permutation_count_at {
            bail!("the programs at {program_count_at:#x} are past the permutations");
        }
        let programs = read_programs(data, program_count_at, permutation_count_at)?;
        let vertex_programs = match layout.vertex_program_count_at {
            Some(v) if v < at || v > program_count_at => {
                bail!("the vertex programs at {v:#x} are not between the blocks and the programs")
            }
            Some(v) => read_programs(data, v, program_count_at)
                .map_err(|e| Error(format!("vertex programs: {e}")))?,
            None => Vec::new(),
        };
        let count = Reader::at(data, permutation_count_at)?.u32_le()? as usize;
        let names = count
            .checked_mul(PERMUTATION)
            .and_then(|n| n.checked_add(permutations_at))
            .filter(|&end| end <= data.len())
            .ok_or_else(|| Error(format!("{count} permutations run past the end")))?;
        let mut first = Reader::at(data, permutations_at)?;
        let mut second = Reader::at(data, names)?;
        let mut permutations = Vec::with_capacity(count);
        for p in 0..count {
            let record = first.bytes(PERMUTATION)?;
            let word = |at: usize| u32::from_le_bytes(record[at..at + 4].try_into().expect("4"));
            let shader = Reader::new(second.bytes(PERMUTATION_NAME)?).u32_le()?;
            let block = word(BLOCK_AT);
            if block as usize >= blocks.len() {
                bail!("permutation {p}: block {block} of {}", blocks.len());
            }
            let program = word(PROGRAM_AT);
            if program as usize >= programs.len() {
                bail!("permutation {p}: program {program} of {}", programs.len());
            }
            let vertex_program =
                Some(word(VERTEX_PROGRAM_AT)).filter(|&v| (v as usize) < vertex_programs.len());
            permutations.push(Permutation {
                shader,
                block,
                program,
                vertex_program,
            });
        }
        Ok(Self {
            blocks,
            constants,
            programs,
            vertex_programs,
            permutations,
        })
    }

    /// Reads Palm City's shader database from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        Self::read_named(store, MAINLEVEL, Layout::MAINLEVEL)
    }

    /// Reads the cars' shader database from `store`.
    pub fn read_vehicles(store: &Store) -> Result<Self> {
        Self::read_named(store, VEHICLES, Layout::VEHICLES)
    }

    fn read_named(store: &Store, name: &str, layout: Layout) -> Result<Self> {
        let asset = store
            .res(name)
            .ok_or_else(|| Error(format!("{name}: not in the store")))?;
        let data = store.entries()?.read(asset.location)?;
        Self::parse_with(&data, layout).map_err(|e| Error(format!("{name}: {e}")))
    }

    /// The permutations of the shader whose name hash is `shader`.
    pub fn permutations_of(&self, shader: u32) -> impl Iterator<Item = &Permutation> {
        self.permutations.iter().filter(move |p| p.shader == shader)
    }

    /// The parameter block, of the permutations of the shader whose name hash is
    /// `shader`, that names the most constants and textures (the first of those
    /// naming as many): its depth-only permutations' blocks name none.
    pub fn fullest_block(&self, shader: u32) -> Option<usize> {
        let size = |b: usize| self.constants[b].len() + self.blocks[b].len();
        self.permutations_of(shader)
            .map(|p| p.block as usize)
            .fold(None, |best, b| match best {
                Some(a) if size(a) >= size(b) => Some(a),
                _ => Some(b),
            })
    }

    /// The textures the shader whose name hash is `shader` binds, in every
    /// permutation of it; empty when it has none.
    pub fn textures(&self, shader: u32) -> impl Iterator<Item = &Binding> {
        self.permutations_of(shader)
            .flat_map(|p| &self.blocks[p.block as usize])
    }
}

/// The ebx names of the textures whose name hashes are in `wanted`, as the store
/// spells them; a hash no ebx has is left out.
pub fn texture_names(store: &Store, wanted: &BTreeSet<u32>) -> HashMap<u32, String> {
    let mut names = HashMap::new();
    for e in store
        .superbundles
        .iter()
        .flat_map(|sb| &sb.bundles)
        .flat_map(|b| &b.bundle.ebx)
    {
        let hash = name_hash(&e.name.to_lowercase());
        if wanted.contains(&hash) {
            names.entry(hash).or_insert_with(|| e.name.clone());
        }
    }
    names
}

/// A table of programs: the count at `at`, then a record each, which must end by
/// `end`; each program's GUID.
fn read_programs(data: &[u8], at: usize, end: usize) -> Result<Vec<[u8; 16]>> {
    let mut r = Reader::at(data, at)?;
    let count = r.u32_le()? as usize;
    if count > end.saturating_sub(r.pos()) / PROGRAM {
        bail!("{count} programs at {at:#x} run past {end:#x}");
    }
    (0..count)
        .map(|_| {
            Ok(r.bytes(PROGRAM)?[PROGRAM_GUID..][..16]
                .try_into()
                .expect("16"))
        })
        .collect()
}

/// The res holding the bytecode of the program whose GUID is `guid`:
/// `shaders/bytecode/` and the GUID in its usual text form (its first three fields
/// little-endian).
pub fn program_name(guid: &[u8; 16]) -> String {
    let g = crate::store::guid_order(*guid);
    let hex =
        |r: std::ops::Range<usize>| -> String { g[r].iter().map(|b| format!("{b:02x}")).collect() };
    format!(
        "shaders/bytecode/{}-{}-{}-{}-{}",
        hex(0..4),
        hex(4..6),
        hex(6..8),
        hex(8..10),
        hex(10..16)
    )
}

/// Reads the parameter block at `at`: its size, its textures and its constants.
fn read_block(data: &[u8], at: usize) -> Result<(usize, Vec<Binding>, Vec<Constant>)> {
    let mut r = Reader::at(data, at)?;
    let size = r.u64_le()?;
    let mut offsets = [0; 6];
    for o in &mut offsets {
        *o = r.u64_le()?;
    }
    let (from, to, end) = (offsets[1], offsets[2], offsets[3]);
    if size < BLOCK_HEADER as u64 || !(from <= to && to <= end && end <= size) {
        bail!("size {size}, textures from {from} to {to}, constants to {end}");
    }
    let (from, to) = (from as usize, to as usize);
    let mut r = Reader::at(data, at + from)?;
    let mut textures = Vec::with_capacity((to - from) / TEXTURE);
    for _ in 0..(to - from) / TEXTURE {
        let texture = r.u32_le()?;
        let slot = r.u32_le()?;
        r.bytes(8)?;
        textures.push(Binding { texture, slot });
    }
    let end = end as usize;
    let mut r = Reader::at(data, at + to)?;
    let mut constants = Vec::with_capacity((end - to) / CONSTANT);
    for register in 0..((end - to) / CONSTANT) as u32 {
        let c = r.bytes(CONSTANT)?;
        let name = &c[..CONSTANT_NAME];
        let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(CONSTANT_NAME)];
        let mut default = [0.0; 4];
        for (k, v) in default.iter_mut().enumerate() {
            let at = CONSTANT_DEFAULT + 4 * k;
            *v = f32::from_le_bytes([c[at], c[at + 1], c[at + 2], c[at + 3]]);
        }
        constants.push(Constant {
            name: String::from_utf8_lossy(name).into_owned(),
            register,
            default,
        });
    }
    Reader::at(data, at)?.bytes(size as usize)?;
    Ok((size as usize, textures, constants))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn put(d: &mut [u8], at: usize, bytes: &[u8]) {
        d[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// A block binding `textures` (name hash, slot), with 8 bytes after.
    fn block(textures: &[(u32, u32)]) -> Vec<u8> {
        block_with(textures, &[])
    }

    /// A block binding `textures` (name hash, slot) and naming `constants`, with 8
    /// bytes after.
    fn block_with(textures: &[(u32, u32)], constants: &[&str]) -> Vec<u8> {
        let to = (BLOCK_HEADER + TEXTURE * textures.len()) as u64;
        let end = to + (CONSTANT * constants.len()) as u64;
        let mut d = Vec::new();
        for v in [end + 8, 0, BLOCK_HEADER as u64, to, end, end + 8, end + 8] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        for &(name, slot) in textures {
            d.extend_from_slice(&name.to_le_bytes());
            d.extend_from_slice(&slot.to_le_bytes());
            d.extend_from_slice(&[0; 8]);
        }
        for (i, name) in constants.iter().enumerate() {
            let mut c = [0; CONSTANT];
            c[..name.len()].copy_from_slice(name.as_bytes());
            put(&mut c, CONSTANT_NAME, &name_hash(name).to_le_bytes());
            put(
                &mut c,
                CONSTANT_NAME + 4,
                &(0x1_0001 + i as u32).to_le_bytes(),
            );
            put(&mut c, CONSTANT_NAME + 8, &4u32.to_le_bytes());
            put(&mut c, CONSTANT_DEFAULT, &(i as f32 + 0.5).to_le_bytes());
            d.extend_from_slice(&c);
        }
        d.extend_from_slice(&[0xCC; 8]);
        d
    }

    /// A database of `blocks` and `permutations` (shader hash, block).
    pub(crate) fn sample(blocks: &[&[(u32, u32)]], permutations: &[(u32, u32)]) -> Vec<u8> {
        let mut d = vec![0; BLOCKS];
        put(&mut d, BLOCK_COUNT_AT, &(blocks.len() as u32).to_le_bytes());
        for b in blocks {
            d.extend_from_slice(&block(b));
        }
        // Two vertex programs; the permutations name the second, then past them.
        let vertex = Layout::MAINLEVEL.vertex_program_count_at.expect("known");
        d.resize(vertex, 0);
        d.extend_from_slice(&2u32.to_le_bytes());
        d.extend_from_slice(&[0xBB; 2 * PROGRAM]);
        d.resize(Layout::MAINLEVEL.program_count_at, 0);
        let programs = 100 + permutations.len();
        d.extend_from_slice(&(programs as u32).to_le_bytes());
        for i in 0..programs {
            let mut record = [0; PROGRAM];
            record[PROGRAM_GUID] = i as u8;
            record[PROGRAM_GUID + 15] = 0xEE;
            d.extend_from_slice(&record);
        }
        d.resize(Layout::MAINLEVEL.permutations(), 0);
        put(
            &mut d,
            Layout::MAINLEVEL.permutation_count_at,
            &(permutations.len() as u32).to_le_bytes(),
        );
        for (i, &(_, block)) in permutations.iter().enumerate() {
            let mut record = [0; PERMUTATION];
            put(&mut record, BLOCK_AT, &block.to_le_bytes());
            put(&mut record, PROGRAM_AT, &(100 + i as u32).to_le_bytes());
            put(
                &mut record,
                VERTEX_PROGRAM_AT,
                &(1 + i as u32).to_le_bytes(),
            );
            d.extend_from_slice(&record);
        }
        for &(shader, _) in permutations {
            let mut record = [0; PERMUTATION_NAME];
            put(&mut record, 0, &shader.to_le_bytes());
            d.extend_from_slice(&record);
        }
        d
    }

    #[test]
    fn reads_blocks_and_permutations() {
        let d = sample(
            &[&[(7, 3), (8, 4)], &[], &[(9, 3)]],
            &[(0xA, 2), (0xB, 0), (0xA, 0)],
        );
        let db = ShaderDb::parse(&d).unwrap();
        let t = |name, slot| Binding {
            texture: name,
            slot,
        };
        assert_eq!(db.blocks, [vec![t(7, 3), t(8, 4)], vec![], vec![t(9, 3)]]);
        assert_eq!(
            db.permutations[0],
            Permutation {
                shader: 0xA,
                block: 2,
                program: 100,
                vertex_program: Some(1),
            }
        );
        let a: Vec<_> = db.textures(0xA).map(|b| b.texture).collect();
        assert_eq!(a, [9, 7, 8]);
        assert_eq!(db.textures(0xC).count(), 0);
        assert_eq!(db.programs.len(), 103);
        assert_eq!(db.vertex_programs, [[0xBB; 16]; 2]);
        // One naming a vertex program past the table names none.
        assert_eq!(db.permutations[1].vertex_program, None);
        assert_eq!(db.programs[101][0], 101);
        assert_eq!(db.permutations_of(0xA).count(), 2);
    }

    #[test]
    fn reads_a_blocks_constants_in_order() {
        let d = block_with(&[(7, 1)], &["heightfieldPixelSizeAndAspect", "isOpaque"]);
        let (size, textures, constants) = read_block(&d, 0).unwrap();
        assert_eq!(size, d.len());
        assert_eq!(
            textures,
            [Binding {
                texture: 7,
                slot: 1
            }]
        );
        let c = |name: &str, register| Constant {
            name: name.into(),
            register,
            default: [register as f32 + 0.5, 0.0, 0.0, 0.0],
        };
        assert_eq!(
            constants,
            [c("heightfieldPixelSizeAndAspect", 0), c("isOpaque", 1)]
        );
        let mut crossed = d;
        put(&mut crossed, 32, &(1u64 << 20).to_le_bytes());
        assert!(read_block(&crossed, 0).is_err(), "constants past the block");
    }

    /// A program fetching t5 at a heightfield transform and sampling t6 at a global
    /// colour one, t1 bound: t5 and t6 are supplied, each told by its transform.
    #[test]
    fn tells_supplied_textures_by_their_coordinates_transform() {
        use crate::dxbc::tests::{ins, op, res, sample};
        let mad = |dest, constant| {
            ins(
                0x32,
                &[
                    op::dest(dest, 3),
                    op::input(2, [0, 1, 0, 0]),
                    op::constant(1, constant, [0, 1, 0, 0]),
                    op::constant(1, constant, [2, 3, 2, 2]),
                ],
            )
        };
        let code = dxbc::parse(&res(&[
            mad(0, 2),
            ins(
                0x2D,
                &[op::dest(14, 1), op::temp(0, [0, 1, 0, 0]), op::texture(5)],
            ),
            mad(1, 4),
            sample(1, 6),
            mad(2, 3),
            sample(2, 7),
            sample(1, 1),
        ]))
        .unwrap();
        let constants: Vec<Constant> = [
            "heightfieldPixelSizeAndAspect",
            "clipToWorldSpaceXzTransform",
            "worldToHeightfieldUvTransform",
            "worldToMask0UvTransform",
            "worldToGlobalColorUvTransform",
        ]
        .iter()
        .enumerate()
        .map(|(i, n)| Constant {
            name: n.to_string(),
            register: i as u32,
            default: [0.0; 4],
        })
        .collect();
        let bound = [Binding {
            texture: 9,
            slot: 1,
        }];
        assert_eq!(
            supplied(&code, &bound, &constants),
            BTreeMap::from([
                (5, Supplied::Heightfield),
                (6, Supplied::GlobalColor),
                (7, Supplied::Mask)
            ])
        );
        assert_eq!(
            supplied(&code, &bound, &[])[&5],
            Supplied::Unknown,
            "no names"
        );
    }

    #[test]
    fn names_a_program_by_its_guid() {
        let guid = [
            0x89, 0x3e, 0x21, 0x62, 0xca, 0x77, 0xa2, 0x0f, 0xfb, 0x1c, 0x28, 0xcb, 0xac, 0xed,
            0xee, 0x24,
        ];
        assert_eq!(
            program_name(&guid),
            "shaders/bytecode/62213e89-77ca-0fa2-fb1c-28cbacedee24"
        );
    }

    #[test]
    fn a_damaged_database_is_an_error() {
        let d = sample(&[&[(7, 3)]], &[(0xA, 0)]);
        assert!(ShaderDb::parse(&d[..d.len() - 1]).is_err());
        let mut far = d.clone();
        put(
            &mut far,
            Layout::MAINLEVEL.permutations() + BLOCK_AT,
            &1u32.to_le_bytes(),
        );
        assert!(ShaderDb::parse(&far).is_err(), "a block out of range");
        let mut program = d.clone();
        put(
            &mut program,
            Layout::MAINLEVEL.permutations() + PROGRAM_AT,
            &9999u32.to_le_bytes(),
        );
        assert!(ShaderDb::parse(&program).is_err(), "a program out of range");
        let mut many = d.clone();
        put(
            &mut many,
            Layout::MAINLEVEL.program_count_at,
            &u32::MAX.to_le_bytes(),
        );
        assert!(
            ShaderDb::parse(&many).is_err(),
            "programs past the permutations"
        );
        let mut big = d.clone();
        put(&mut big, BLOCKS, &(1u64 << 40).to_le_bytes());
        assert!(ShaderDb::parse(&big).is_err(), "a block past the end");
        let mut crossed = d;
        put(&mut crossed, BLOCKS + 16, &(1u64 << 20).to_le_bytes());
        assert!(
            ShaderDb::parse(&crossed).is_err(),
            "textures past the block"
        );
    }

    /// The road decals' programs (`rd_dcl_transparentdcl_…`): the 29 writing a colour
    /// paint their colour texture's (t3) red by `lineColor`, darkened when wet, and
    /// cover by its blue and alpha, weighed by `alphaSelector`, never its red or green.
    #[test]
    fn the_road_decals_paint_red_by_line_color_and_cover_by_blue_or_alpha() {
        use crate::dxbc::{Kind, Source};
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let mut entries = store.entries().unwrap();
        let t3 = |channel| Source::Texture { slot: 3, channel };
        let mut painting = BTreeMap::new();
        let mut code_of = HashMap::new();
        for shader in ["lerp", "lerpnsmultiply", "lerpbasecolor"] {
            let name = format!("shaders/world/roads/rd_dcl_transparentdcl_{shader}");
            let programs: BTreeMap<u32, u32> = db
                .permutations_of(name_hash(&name))
                .map(|p| (p.program, p.block))
                .collect();
            for (program, block) in programs {
                let asset = store
                    .res(&program_name(&db.programs[program as usize]))
                    .unwrap();
                let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
                if !dxbc::outputs(&code).contains(&1) {
                    continue;
                }
                let constants = &db.constants[block as usize];
                let register = |name: &str| {
                    let c = constants.iter().find(|c| c.name == name).unwrap();
                    (1, c.register)
                };
                let paint = dxbc::output_sources(&code, 1, 0);
                assert!(paint.contains(&t3(0)), "{program}: {paint:?}");
                let paint = dxbc::output_constants(&code, 1, 0);
                assert!(paint.contains(&register("lineColor")), "{program}");
                assert!(paint.contains(&register("WaterCycle")), "{program}");
                let cover = dxbc::output_sources(&code, 1, 3);
                assert!(
                    cover.contains(&t3(2)) && cover.contains(&t3(3)),
                    "{program}"
                );
                assert!(
                    !cover.contains(&t3(0)) && !cover.contains(&t3(1)),
                    "{program}"
                );
                let cover = dxbc::output_constants(&code, 1, 3);
                for name in ["alphaSelector", "Opacity", "diffuseRGBAOpacity"] {
                    assert!(cover.contains(&register(name)), "{program}: {name}");
                }
                let default =
                    |name: &str| constants.iter().find(|c| c.name == name).unwrap().default;
                assert_eq!(default("lineColor"), [1.0, 1.0, 1.0, 0.0]);
                assert_eq!(default("alphaSelector"), [1.0, 0.0, 0.0, 0.0]);
                assert_eq!(default("diffuseRGBAOpacity"), [0.0; 4]);
                assert_eq!(default("WaterCycle"), [0.0; 4]);
                painting
                    .entry(shader)
                    .or_insert_with(Vec::new)
                    .push(program);
                code_of.insert(program, (code, block));
            }
        }
        let count: Vec<(&str, usize)> = painting.iter().map(|(s, p)| (*s, p.len())).collect();
        assert_eq!(
            count,
            [("lerp", 12), ("lerpbasecolor", 8), ("lerpnsmultiply", 9)]
        );
        // Only `…_lerp` mixes toward a water colour, a dark warm grey.
        for (program, (_, block)) in &code_of {
            let water = db.constants[*block as usize]
                .iter()
                .find(|c| c.name == "WaterColor");
            assert_eq!(water.is_some(), painting["lerp"].contains(program));
            if let Some(w) = water {
                assert_eq!(w.default, [0.143, 0.134, 0.118, 0.0]);
            }
        }
        // 433 and 442 are one program but for t7, the engine's wetness and dirt
        // texture: 433 samples it at a fixed point, 442 at the mesh's first
        // coordinates (its own textures at its second).
        let t7_at = |program: u32| {
            let (code, _) = &code_of[&program];
            let read = code
                .iter()
                .find(|i| {
                    i.operands
                        .iter()
                        .any(|o| o.kind == Kind::Texture && o.register == 7)
                })
                .unwrap();
            read.operands[1].kind
        };
        assert_eq!(t7_at(433), Kind::Literal([0.0; 4]));
        assert_eq!(t7_at(442), Kind::Temp);
    }

    /// `rd_dcl_base_parallax`'s and `…_noopacity`'s programs that move their
    /// coordinates: each steps through a texture its block does not bind (the
    /// material's `ParallaxNH`), reading its blue, and its block names the parallax's
    /// four constants with the same defaults.
    #[test]
    fn the_parallax_programs_step_through_their_heights_blue() {
        use crate::dxbc::Kind;
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let mut entries = store.entries().unwrap();
        // `sample_d`, sampling with given derivatives, which a loop needs.
        const SAMPLE_D: u32 = 0x49;
        let mut stepping = BTreeMap::new();
        for shader in ["rd_dcl_base_parallax", "rd_dcl_base_parallax_noopacity"] {
            let name = format!("shaders/world/roads/{shader}");
            let programs: BTreeMap<u32, u32> = db
                .permutations_of(name_hash(&name))
                .map(|p| (p.program, p.block))
                .collect();
            for (program, block) in programs {
                let asset = store
                    .res(&program_name(&db.programs[program as usize]))
                    .unwrap();
                let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
                let reads: Vec<_> = code.iter().filter(|i| i.opcode == SAMPLE_D).collect();
                let constants = &db.constants[block as usize];
                let default = |name: &str| {
                    constants
                        .iter()
                        .find(|c| c.name == name)
                        .map(|c| c.default[0])
                };
                if reads.is_empty() {
                    continue;
                }
                assert_eq!(default("Parallax_Height"), Some(0.2), "{program}");
                assert_eq!(default("Parallax_Min"), Some(16.0), "{program}");
                assert_eq!(default("Parallax_Max"), Some(32.0), "{program}");
                assert_eq!(default("Parallax_NeutralHeight"), Some(0.5), "{program}");
                for read in reads {
                    let (dest, texture) = (read.operands[0], read.operands[2]);
                    assert_eq!(
                        (dest.written, texture.kind),
                        (1, Kind::Texture),
                        "{program}"
                    );
                    let channel = texture.components[usize::from(dest.components[0])];
                    assert_eq!(channel, 2, "{program}: not the blue");
                    let bound = db.blocks[block as usize]
                        .iter()
                        .any(|b| b.slot == texture.register);
                    assert!(
                        !bound,
                        "{program}: t{} bound by its block",
                        texture.register
                    );
                }
                *stepping.entry(shader).or_insert(0) += 1;
            }
        }
        // Counted 2026-11-20.
        assert_eq!(
            stepping.into_iter().collect::<Vec<_>>(),
            [
                ("rd_dcl_base_parallax", 7),
                ("rd_dcl_base_parallax_noopacity", 11)
            ]
        );
    }

    /// The parallax shaders' G-buffer programs (those writing the colour, o1): each
    /// tints the colour by `Tint`; `rd_dcl_base_parallax`'s cover every target by
    /// `alphaSelector` over two channels, times `Opacity`, and nothing else, and
    /// `…_noopacity`'s by neither (render's `Parallax::of`).
    #[test]
    fn the_parallax_programs_tint_and_cover_as_nfsh_draws_them() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let mut entries = store.entries().unwrap();
        let mut writing = BTreeMap::new();
        for shader in ["rd_dcl_base_parallax", "rd_dcl_base_parallax_noopacity"] {
            let name = format!("shaders/world/roads/{shader}");
            let programs: BTreeMap<u32, u32> = db
                .permutations_of(name_hash(&name))
                .map(|p| (p.program, p.block))
                .collect();
            for (program, block) in programs {
                let asset = store
                    .res(&program_name(&db.programs[program as usize]))
                    .unwrap();
                let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
                if !dxbc::outputs(&code).contains(&1) {
                    continue;
                }
                let constants = &db.constants[block as usize];
                // A constant the block doesn't name is in no register.
                let register = |name: &str| {
                    let c = constants.iter().find(|c| c.name == name);
                    (1, c.map_or(u32::MAX, |c| c.register))
                };
                assert!(
                    dxbc::output_constants(&code, 1, 0).contains(&register("Tint")),
                    "{program}"
                );
                let cover = [register("alphaSelector"), register("Opacity")];
                for o in [0, 1, 2] {
                    let w = dxbc::output_constants(&code, o, 3);
                    if shader == "rd_dcl_base_parallax" {
                        assert_eq!(w, cover.into_iter().collect(), "{program}: o{o}");
                        let sources = dxbc::output_sources(&code, o, 3);
                        assert_eq!(sources.len(), 2, "{program}: o{o} {sources:?}");
                    } else {
                        assert!(!cover.iter().any(|c| w.contains(c)), "{program}: o{o}");
                    }
                }
                let default =
                    |name: &str| constants.iter().find(|c| c.name == name).unwrap().default;
                assert_eq!(default("Tint"), [1.0, 1.0, 1.0, 0.0]);
                if shader == "rd_dcl_base_parallax" {
                    assert_eq!(default("alphaSelector"), [1.0, 0.0, 0.0, 0.0]);
                    assert_eq!(default("Opacity"), [1.0, 0.0, 0.0, 0.0]);
                }
                *writing.entry(shader).or_insert(0) += 1;
            }
        }
        // Counted 2026-12-20.
        assert_eq!(
            writing.into_iter().collect::<Vec<_>>(),
            [
                ("rd_dcl_base_parallax", 3),
                ("rd_dcl_base_parallax_noopacity", 15)
            ]
        );
    }

    /// `veg_ss_trunk_ao_vertex`'s G-buffer programs (those writing the colour, o1):
    /// the tiling layer's colour is read at `uvTilingMultiplier` times the
    /// coordinates, its normal map there and at `detailUvMultiplier`, and the
    /// colour is made with `ColorTint` and `UseTextureBlending`; the defaults are the
    /// ones nfsh takes (render's `Trunk::of`).
    #[test]
    fn the_trunk_programs_read_their_tiling_layer_as_nfsh_draws_it() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let mut entries = store.entries().unwrap();
        let name = "shaders/world/vegetation/veg_ss_trunk_ao_vertex";
        let programs: BTreeMap<u32, u32> = db
            .permutations_of(name_hash(name))
            .map(|p| (p.program, p.block))
            .collect();
        let mut drawing = 0;
        for (program, block) in programs {
            let asset = store
                .res(&program_name(&db.programs[program as usize]))
                .unwrap();
            let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
            if !dxbc::outputs(&code).contains(&1) {
                continue;
            }
            let constants = &db.constants[block as usize];
            let register = |name: &str| {
                let c = constants.iter().find(|c| c.name == name).unwrap();
                (1, c.register)
            };
            let default = |name: &str| constants.iter().find(|c| c.name == name).unwrap().default;
            // The material's textures come after those the engine supplies, in the
            // order Diffuse, Normal, Diffuse_Tiling, Normal_Tiling, then the break
            // surface's two, the first the block binds (t5 with none supplied).
            let broken = db.blocks[block as usize][0].slot;
            let (tiled, tiled_normal) = (broken - 2, broken - 1);
            assert!(
                dxbc::read_constants(&code, tiled).contains(&register("uvTilingMultiplier")),
                "{program}"
            );
            let normal = dxbc::read_constants(&code, tiled_normal);
            for name in ["uvTilingMultiplier", "detailUvMultiplier"] {
                assert!(normal.contains(&register(name)), "{program}: {name}");
            }
            let colour = dxbc::output_constants(&code, 1, 0);
            for name in ["ColorTint", "UseTextureBlending"] {
                assert!(colour.contains(&register(name)), "{program}: {name}");
            }
            assert_eq!(default("ColorTint")[..3], [0.5; 3]);
            assert_eq!(default("uvTilingMultiplier")[..2], [1.0; 2]);
            assert_eq!(default("detailUvMultiplier")[..2], [3.0; 2]);
            assert_eq!(default("normalMultiplier")[0], 1.0);
            assert_eq!(default("detailMultiplier")[0], 0.5);
            drawing += 1;
        }
        // Counted 2026-12-19.
        assert_eq!(drawing, 5);
    }

    /// `veg_ss_trunk_ao_vertex`'s vertex programs, paired with the G-buffer programs
    /// by their permutations, hand the pixel program its weights (v1.y the break
    /// weight, v1.z the blend) in one of two ways: an input colour's green and blue
    /// as they are, or that colour's blue for both, unpacked (the trees' wind's
    /// programs: its bits shifted and masked, then scaled by 1/3), per vertex. render's
    /// `Trunk::weights` hands them on so.
    #[test]
    fn the_trunk_vertex_programs_hand_on_its_weights_as_nfsh_reads_them() {
        use crate::dxbc::Source;
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        assert_eq!(db.vertex_programs.len(), 4154);
        let mut entries = store.entries().unwrap();
        let mut read = |guid: &[u8; 16]| {
            let asset = store.res(&program_name(guid)).unwrap();
            dxbc::parse(&entries.read(asset.location).unwrap()).unwrap()
        };
        let name = "shaders/world/vegetation/veg_ss_trunk_ao_vertex";
        let pairs: BTreeSet<(u32, u32)> = db
            .permutations_of(name_hash(name))
            .map(|p| (p.program, p.vertex_program.unwrap()))
            .collect();
        let mut ways = BTreeMap::new();
        for (program, vertex) in pairs {
            if !dxbc::outputs(&read(&db.programs[program as usize])).contains(&1) {
                continue;
            }
            let code = read(&db.vertex_programs[vertex as usize]);
            let sources = dxbc::outputs_sources(&code);
            let of = |c: u8| sources.get(&(1, c)).cloned().unwrap_or_default();
            let (y, z) = (of(1), of(2));
            let input = |s: &BTreeSet<Source>| match s.iter().collect::<Vec<_>>()[..] {
                [
                    &Source::Input {
                        register,
                        component,
                    },
                ] => Some((register, component)),
                _ => None,
            };
            // Whether o1's component `c` is somewhere scaled by 1/3: a two-bit field.
            let unpacks = |c: u8| {
                code.iter().any(|i| {
                    i.opcode == 0x38
                        && i.operands[0].kind == dxbc::Kind::Output
                        && i.operands[0].register == 1
                        && i.operands[0].components[..i.operands[0].written].contains(&c)
                        && i.operands[1..].iter().any(|o| match o.kind {
                            dxbc::Kind::Literal(v) => {
                                v[o.components[c as usize] as usize] == 1.0 / 3.0
                            }
                            _ => false,
                        })
                })
            };
            // Whether o1's y and z are somewhere an input's, as they are.
            let copies = || {
                code.iter().any(|i| {
                    i.opcode == 0x36
                        && i.operands[0].kind == dxbc::Kind::Output
                        && i.operands[0].register == 1
                        && i.operands[1].kind == dxbc::Kind::Input
                        && i.operands[1].components[1..3] == [1, 2]
                })
            };
            let way = match (input(&y), input(&z)) {
                (Some((a, 1)), Some((b, 2))) if a == b => "as they are",
                (Some((a, 2)), Some((b, 2))) if a == b && unpacks(1) && unpacks(2) => "unpacked",
                // A composite mesh's (its part index an input): in an `if` whose other
                // arm hides the part, writing zeros last, all the tracer sees.
                (None, None) if y.is_empty() && z.is_empty() && unpacks(1) && unpacks(2) => {
                    "unpacked, or hidden"
                }
                (None, None) if y.is_empty() && z.is_empty() && copies() => {
                    "as they are, or hidden"
                }
                _ => panic!("{program}/{vertex}: v1.y from {y:?}, v1.z from {z:?}"),
            };
            *ways.entry(way).or_insert(0) += 1;
        }
        // Counted 2026-12-20.
        assert_eq!(
            ways.into_iter().collect::<Vec<_>>(),
            [
                ("as they are", 52),
                ("as they are, or hidden", 2),
                ("unpacked", 36),
                ("unpacked, or hidden", 18)
            ]
        );
    }

    /// `generic_tintonly`'s G-buffer programs (those writing the colour, o1): the
    /// colour is `BaseColor` alone, from no texture or vertex input; its default is
    /// the one nfsh takes (render's `TINT_ONLY`).
    #[test]
    fn the_tint_only_programs_write_their_base_colour() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let mut entries = store.entries().unwrap();
        let name = "shaders/world/generic/generic_tintonly";
        let programs: BTreeMap<u32, u32> = db
            .permutations_of(name_hash(name))
            .map(|p| (p.program, p.block))
            .collect();
        let mut drawing = 0;
        for (program, block) in programs {
            let asset = store
                .res(&program_name(&db.programs[program as usize]))
                .unwrap();
            let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
            if !dxbc::outputs(&code).contains(&1) {
                continue;
            }
            let constants = &db.constants[block as usize];
            let base = constants.iter().find(|c| c.name == "BaseColor").unwrap();
            for c in 0..3 {
                assert_eq!(
                    dxbc::output_constants(&code, 1, c),
                    BTreeSet::from([(1, base.register)]),
                    "{program}: o1.{c}"
                );
                assert!(
                    dxbc::output_sources(&code, 1, c).is_empty(),
                    "{program}: o1.{c}"
                );
            }
            assert!((base.default[0] - 0.5).abs() < 1e-6, "{program}");
            assert_eq!(base.default[..3], [base.default[0]; 3], "{program}");
            drawing += 1;
        }
        // Counted 2026-12-19.
        assert_eq!(drawing, 5);
    }

    /// `vista_structures_alpha`'s G-buffer programs (those writing the colour, o1):
    /// the colour is its first texture's red, green and blue as they stand, no
    /// constant or vertex input in them, and a pixel is dropped where that texture's
    /// alpha less a half is under 0; the next texture's red and green are the normal,
    /// its z made up as 1 − xy (render's `Shading::Structure`).
    #[test]
    fn the_vista_structure_programs_write_their_colour_as_it_stands() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let mut entries = store.entries().unwrap();
        let name = "shaders/world/vista/vista_structures_alpha";
        let programs: BTreeSet<u32> = db
            .permutations_of(name_hash(name))
            .map(|p| p.program)
            .collect();
        let mut drawing = 0;
        for program in programs {
            let asset = store
                .res(&program_name(&db.programs[program as usize]))
                .unwrap();
            let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
            if !dxbc::outputs(&code).contains(&1) {
                continue;
            }
            // The colour's texture: the one o1.x is read from.
            let colour = dxbc::output_sources(&code, 1, 0);
            let [dxbc::Source::Texture { slot, channel: 0 }] =
                colour.into_iter().collect::<Vec<_>>()[..]
            else {
                panic!("{program}: o1.x not one texture's red");
            };
            for c in 0..3 {
                assert_eq!(
                    dxbc::output_sources(&code, 1, c),
                    BTreeSet::from([dxbc::Source::Texture { slot, channel: c }]),
                    "{program}: o1.{c}"
                );
                assert!(dxbc::output_constants(&code, 1, c).is_empty(), "{program}");
            }
            // Its first read is the colour's, then the normal map's; the cut and the
            // normal's z as described.
            let reads: Vec<u32> = code
                .iter()
                .filter(|i| i.opcode == 0x45)
                .map(|i| i.operands[2].register)
                .collect();
            assert_eq!(reads[..2], [slot, slot + 1], "{program}");
            let literal = |v: f32| dxbc::Kind::Literal([v; 4]);
            assert!(
                code.iter().any(|i| i.opcode == 0x00
                    && i.operands.iter().any(|o| o.kind == literal(-0.5))),
                "{program}: alpha − 0.5"
            );
            assert!(code.iter().any(|i| i.opcode == 0x0D), "{program}: discard");
            assert!(
                !code.iter().any(|i| i.opcode == 0x0F),
                "{program}: no dp2 (z is 1 − xy, not √(1 − x² − y²))"
            );
            drawing += 1;
        }
        // Counted 2026-12-19.
        assert_eq!(drawing, 5);
    }

    /// `generic_2basecolor_2uv_tint`'s G-buffer programs (those writing the colour,
    /// o1): each of the colour's red, green and blue is made of that channel and the
    /// alpha of two textures, the foreground's and the background's (read at
    /// coordinates times `Tiling`), with the four constants nfsh mixes them by; the
    /// normal is a third texture's, read at the background's coordinates, its z made
    /// up as 1 − xy (no dp2); the defaults are the ones nfsh takes (render's
    /// `TwoLayer::of`).
    #[test]
    fn the_two_layer_programs_mix_their_layers_as_nfsh_draws_them() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let mut entries = store.entries().unwrap();
        let name = "shaders/world/generic/generic_2basecolor_2uv_tint";
        let programs: BTreeMap<u32, u32> = db
            .permutations_of(name_hash(name))
            .map(|p| (p.program, p.block))
            .collect();
        let mut drawing = 0;
        for (program, block) in programs {
            let asset = store
                .res(&program_name(&db.programs[program as usize]))
                .unwrap();
            let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
            if !dxbc::outputs(&code).contains(&1) {
                continue;
            }
            let constants = &db.constants[block as usize];
            let register = |name: &str| {
                let c = constants.iter().find(|c| c.name == name).unwrap();
                (1, c.register)
            };
            let default = |name: &str| constants.iter().find(|c| c.name == name).unwrap().default;
            let tiling = register("Tiling");
            // The two layers: the slots o1.x is read from, the background the one
            // read at tiled coordinates.
            let slots: BTreeSet<u32> = dxbc::output_sources(&code, 1, 0)
                .into_iter()
                .map(|s| match s {
                    dxbc::Source::Texture { slot, .. } => slot,
                    dxbc::Source::Input { .. } => panic!("{program}: o1.x from an input"),
                })
                .collect();
            let tiled = |slot: u32| dxbc::read_constants(&code, slot).contains(&tiling);
            let (back, fore): (Vec<u32>, Vec<u32>) = slots.iter().partition(|&&s| tiled(s));
            let (&[back], &[fore]) = (&back[..], &fore[..]) else {
                panic!("{program}: layers {slots:?}");
            };
            for c in 0..3 {
                let t = |slot, channel| dxbc::Source::Texture { slot, channel };
                assert_eq!(
                    dxbc::output_sources(&code, 1, c),
                    BTreeSet::from([t(fore, c), t(fore, 3), t(back, c), t(back, 3)]),
                    "{program}: o1.{c}"
                );
                let colour = dxbc::output_constants(&code, 1, c);
                for name in [
                    "foregroundTintColor",
                    "backgroundTintColor01",
                    "backgroundTintColor02",
                    "foregroundTransparency",
                ] {
                    assert!(colour.contains(&register(name)), "{program}: {name}");
                }
            }
            // The normal map: the other tiled slot the normal (o0.x) is made from.
            let normal: Vec<u32> = dxbc::output_sources(&code, 0, 0)
                .into_iter()
                .filter_map(|s| match s {
                    dxbc::Source::Texture { slot, channel: 0 } if slot != back => Some(slot),
                    _ => None,
                })
                .collect();
            let [normal] = normal[..] else {
                panic!("{program}: normal maps {normal:?}");
            };
            assert!(
                tiled(normal),
                "{program}: the normal map at the background's coordinates"
            );
            assert!(
                !code.iter().any(|i| i.opcode == 0x0F),
                "{program}: no dp2 (z is 1 − xy, not √(1 − x² − y²))"
            );
            for name in [
                "foregroundTintColor",
                "backgroundTintColor01",
                "backgroundTintColor02",
            ] {
                assert_eq!(default(name)[..3], [1.0; 3], "{name}");
            }
            assert_eq!(default("foregroundTransparency")[0], 1.0);
            assert_eq!(default("Tiling")[0], 1.0);
            assert_eq!(default("Normal_Booster")[0], 0.0);
            drawing += 1;
        }
        // Counted 2026-12-19.
        assert_eq!(drawing, 5);
    }

    /// `generic_2basecolor_2uv_tint`'s vertex programs, paired with the G-buffer
    /// programs by their permutations: the background's coordinates are the
    /// vertex's first two-component input as it is, the foreground's its second
    /// (each traced from the pixel program's read, through the signatures, to the
    /// vertex program's input), or nothing where a composite mesh's part is hidden.
    /// The inputs are the mesh's elements in order, so the first is `TEXCOORD0` and
    /// the second `TEXCOORD1` (render's `two_layer_uvs`).
    #[test]
    fn the_two_layer_vertex_programs_hand_on_the_first_coordinates_to_the_background() {
        use crate::dxbc::Source;
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let mut entries = store.entries().unwrap();
        let mut read = |guid: &[u8; 16]| {
            let asset = store.res(&program_name(guid)).unwrap();
            entries.read(asset.location).unwrap()
        };
        let name = "shaders/world/generic/generic_2basecolor_2uv_tint";
        let triples: BTreeSet<(u32, u32, u32)> = db
            .permutations_of(name_hash(name))
            .map(|p| (p.program, p.vertex_program.unwrap(), p.block))
            .collect();
        let mut ways = BTreeMap::new();
        for (program, vertex, block) in triples {
            let ps = read(&db.programs[program as usize]);
            let code = dxbc::parse(&ps).unwrap();
            if !dxbc::outputs(&code).contains(&1) {
                continue;
            }
            let tiling = db.constants[block as usize]
                .iter()
                .find(|c| c.name == "Tiling")
                .map(|c| (1, c.register))
                .unwrap();
            let vs = read(&db.vertex_programs[vertex as usize]);
            let vcode = dxbc::parse(&vs).unwrap();
            let sources = dxbc::outputs_sources(&vcode);
            let (pixel_in, vertex_out) = (
                dxbc::signature(&ps, false).unwrap(),
                dxbc::signature(&vs, true).unwrap(),
            );
            // The vertex's two-component inputs, in order.
            let pairs: Vec<u32> = dxbc::signature(&vs, false)
                .unwrap()
                .iter()
                .filter(|e| e.mask == 0b11 && e.semantic == "TEXCOORD")
                .map(|e| e.register)
                .collect();
            // The vertex inputs texture `slot`'s coordinates come from, each copied
            // as it is (no constant on the way); `None` where nothing reaches them.
            let from = |slot: u32| -> Option<BTreeSet<u32>> {
                let mut inputs = BTreeSet::new();
                for (r, c) in dxbc::read_inputs(&code, slot) {
                    let e = pixel_in.iter().find(|e| e.register == r).unwrap();
                    let o = vertex_out
                        .iter()
                        .find(|o| o.semantic == e.semantic && o.index == e.index)
                        .unwrap();
                    let s = sources.get(&(o.register, c)).cloned().unwrap_or_default();
                    assert!(
                        dxbc::output_constants(&vcode, o.register, c).is_empty(),
                        "{program}/{vertex}: o{}.{c} scaled",
                        o.register
                    );
                    match s.into_iter().collect::<Vec<_>>()[..] {
                        [] => return None,
                        [
                            Source::Input {
                                register,
                                component,
                            },
                        ] => {
                            assert_eq!(component, c % 2, "{program}/{vertex}");
                            inputs.insert(register);
                        }
                        ref other => {
                            panic!("{program}/{vertex}: o{}.{c} from {other:?}", o.register)
                        }
                    }
                }
                Some(inputs)
            };
            let slots: BTreeSet<u32> = dxbc::output_sources(&code, 1, 0)
                .into_iter()
                .filter_map(|s| match s {
                    Source::Texture { slot, .. } => Some(slot),
                    Source::Input { .. } => None,
                })
                .collect();
            let tiled = |slot: u32| dxbc::read_constants(&code, slot).contains(&tiling);
            let (back, fore): (Vec<u32>, Vec<u32>) = slots.iter().partition(|&&s| tiled(s));
            let (&[back], &[fore]) = (&back[..], &fore[..]) else {
                panic!("{program}: layers {slots:?}");
            };
            let way = match (from(back), from(fore)) {
                (Some(b), Some(f)) => {
                    assert_eq!(
                        b,
                        BTreeSet::from([pairs[0]]),
                        "{program}/{vertex}: background"
                    );
                    assert_eq!(
                        f,
                        BTreeSet::from([pairs[1]]),
                        "{program}/{vertex}: foreground"
                    );
                    "first and second"
                }
                // A composite mesh's (its part index an input): in an `if` whose other
                // arm hides the part, writing zeros last, all the tracer sees.
                (None, None) => "hidden",
                other => panic!("{program}/{vertex}: {other:?}"),
            };
            *ways.entry(way).or_insert(0) += 1;
        }
        // Counted 2026-12-20.
        assert_eq!(
            ways.into_iter().collect::<Vec<_>>(),
            [("first and second", 89), ("hidden", 22)]
        );
    }

    /// `rd_drv_basesurface_wetness`'s G-buffer programs (those writing the colour,
    /// o1): each lays a dirt layer over the road, its colour channel by channel
    /// (`Dirt_BG_Diffuse`) and its height (`Dirt_BG_Normal`'s blue) in the colour, by
    /// `Dirt_Tint_BG` and the dirt's offset, contrast and paint boost, both read at
    /// coordinates times `Dirt_Tiling_BG`, the normal map's red and green in the
    /// normal (o0); the defaults are the ones nfsh takes (render's `Asphalt::of`).
    #[test]
    fn the_wet_road_programs_lay_dirt_as_nfsh_draws_it() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let mut entries = store.entries().unwrap();
        let name = "shaders/world/roads/rd_drv_basesurface_wetness";
        let programs: BTreeMap<u32, u32> = db
            .permutations_of(name_hash(name))
            .map(|p| (p.program, p.block))
            .collect();
        let mut drawing = 0;
        for (program, block) in programs {
            let asset = store
                .res(&program_name(&db.programs[program as usize]))
                .unwrap();
            let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
            if !dxbc::outputs(&code).contains(&1) {
                continue;
            }
            let constants = &db.constants[block as usize];
            let register = |name: &str| {
                let c = constants.iter().find(|c| c.name == name).unwrap();
                (1, c.register)
            };
            let default = |name: &str| constants.iter().find(|c| c.name == name).unwrap().default;
            let t = |slot, channel| dxbc::Source::Texture { slot, channel };
            let colour: Vec<BTreeSet<dxbc::Source>> =
                (0..3).map(|c| dxbc::output_sources(&code, 1, c)).collect();
            let normal = dxbc::output_sources(&code, 0, 0);
            let dirt: Vec<u32> = dxbc::read_slots(&code)
                .into_iter()
                .filter(|&s| dxbc::read_constants(&code, s).contains(&register("Dirt_Tiling_BG")))
                .collect();
            // The colour: the slot whose red, green and blue are each in that channel
            // of the colour alone.
            let diffuse: Vec<u32> = dirt
                .iter()
                .copied()
                .filter(|&s| {
                    (0..3u8).all(|c| {
                        (0..3u8).all(|k| colour[c as usize].contains(&t(s, k)) == (k == c))
                    })
                })
                .collect();
            let [diffuse] = diffuse[..] else {
                panic!("{program}: dirt colours {diffuse:?} of {dirt:?}");
            };
            // The normal map: the other slot whose red and green make the normal.
            let maps: Vec<u32> = dirt
                .iter()
                .copied()
                .filter(|&s| s != diffuse && normal.contains(&t(s, 0)) && normal.contains(&t(s, 1)))
                .collect();
            let [map] = maps[..] else {
                panic!("{program}: dirt normal maps {maps:?} of {dirt:?}");
            };
            for (c, sources) in colour.iter().enumerate().take(3) {
                assert!(
                    sources.contains(&t(map, 2)),
                    "{program}: the dirt's height in o1.{c}"
                );
                let k = dxbc::output_constants(&code, 1, c as u8);
                for name in [
                    "Dirt_Tint_BG",
                    "Dirt_Height_Offset",
                    "Dirt_Height_Contrast",
                    "Dirt_Height_Paint_Boost",
                ] {
                    assert!(k.contains(&register(name)), "{program}: {name} in o1.{c}");
                }
            }
            assert_eq!(default("Dirt_Tint_BG")[..3], [1.0; 3]);
            assert_eq!(default("Dirt_Tiling_BG")[..2], [1.0; 2]);
            assert!((default("Dirt_Height_Offset")[0] - 0.215_860).abs() < 1e-5);
            assert!((default("Dirt_Height_Contrast")[0] - 0.814_847).abs() < 1e-5);
            assert_eq!(default("Dirt_Height_Paint_Boost")[0], 0.0);
            drawing += 1;
        }
        // Counted 2026-12-19.
        assert_eq!(drawing, 15);
    }

    /// Heat's water ([`crate::weather::Weather::water`]; `docs/FORMATS.md`, "Water on
    /// the roads"): no program of the level is given the `Smoothness_` its wetness
    /// looks set; the road, pavement and ground programs make their colour and
    /// smoothness (o1, o0's z) of `WaterCycle`, and `generic`'s its smoothness alone.
    #[test]
    fn the_water_is_the_water_cycles_and_nothing_reads_the_looks_smoothness() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let named = |name: &str| db.constants.iter().flatten().any(|c| c.name == name);
        assert!(!named("Smoothness_") && named("WaterCycle"));
        let mut entries = store.entries().unwrap();
        for (name, coloured) in [
            ("shaders/world/roads/rd_drv_blendwithterrain", true),
            ("shaders/world/roads/rd_drv_basesurface_wetness", true),
            ("shaders/world/roads/rd_drv_basesurface_lod1", true),
            ("shaders/vista/drivablesurfaces_vistashader", true),
            ("shaders/world/plots/plot_drv_sidewalk_dirt_tint", true),
            ("shaders/world/roads/rd_dcl_base_parallax", true),
            ("shaders/world/roads/rd_dcl_base_parallax_noopacity", true),
            ("shaders/world/generic/generic", false),
        ] {
            let programs: BTreeMap<u32, u32> = db
                .permutations_of(name_hash(name))
                .map(|p| (p.program, p.block))
                .collect();
            let mut read = 0;
            for (program, block) in programs {
                let asset = store
                    .res(&program_name(&db.programs[program as usize]))
                    .unwrap();
                let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
                // The G-buffer ones, which write the colour.
                if !dxbc::outputs(&code).contains(&1) {
                    continue;
                }
                let water = db.constants[block as usize]
                    .iter()
                    .find(|c| c.name == "WaterCycle")
                    .map(|c| (1, c.register))
                    .unwrap();
                let of = |o, c| dxbc::output_constants(&code, o, c).contains(&water);
                assert_eq!(of(1, 0), coloured, "{name} {program}: colour");
                assert!(of(0, 2), "{name} {program}: smoothness");
                read += 1;
            }
            assert!(read > 0, "{name}");
        }
    }

    /// The lettered signs' programs that write their glow (o3): the colour
    /// (o1) is the panel's and the lettering's by the lettering's alpha, tinted by the
    /// mask's blue; the glow is that, with the constants nfsh makes it from, the eye and
    /// the exposure (cb2[37], cb2[40]); the defaults are the ones nfsh takes (render's
    /// `Lettered::of`; `docs/FORMATS.md`, "Lettered signs").
    #[test]
    fn the_lettered_sign_programs_glow_as_nfsh_draws_them() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let mut entries = store.entries().unwrap();
        let name = "shaders/world/signs/sgn_emissive_2uv_retroreflective";
        let programs: BTreeMap<u32, u32> = db
            .permutations_of(name_hash(name))
            .map(|p| (p.program, p.block))
            .collect();
        let mut drawing = 0;
        for (program, block) in programs {
            let asset = store
                .res(&program_name(&db.programs[program as usize]))
                .unwrap();
            let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
            if !dxbc::outputs(&code).contains(&3) {
                continue;
            }
            let constants = &db.constants[block as usize];
            let constant = |name: &str| constants.iter().find(|c| c.name == name).unwrap();
            let register = |name: &str| (1, constant(name).register);
            // The panel's colour, its SMD, and last the lettering, in slots that follow
            // what the engine binds of its own.
            let slots: BTreeSet<u32> = dxbc::output_sources(&code, 1, 0)
                .into_iter()
                .filter_map(|s| match s {
                    dxbc::Source::Texture { slot, .. } => Some(slot),
                    dxbc::Source::Input { .. } => None,
                })
                .collect();
            let [panel, mask, letters] = slots.iter().copied().collect::<Vec<_>>()[..] else {
                panic!("{program}: textures {slots:?}");
            };
            let t = |slot, channel| dxbc::Source::Texture { slot, channel };
            for c in 0..3 {
                assert_eq!(
                    dxbc::output_sources(&code, 1, c),
                    BTreeSet::from([t(panel, c), t(mask, 2), t(letters, c), t(letters, 3)]),
                    "{program}: o1.{c}"
                );
                assert_eq!(
                    dxbc::output_constants(&code, 1, c),
                    BTreeSet::from([register("colorTint"), register("useMask")]),
                    "{program}: o1.{c}"
                );
                let glow = dxbc::output_constants(&code, 3, c);
                for name in [
                    "EmissiveIntensity",
                    "retroRefIntensity_2",
                    "retroReflectiveSwitch",
                    "startFade",
                    "endFade",
                ] {
                    assert!(glow.contains(&register(name)), "{program}: {name}");
                }
                assert!(glow.contains(&(2, 37)) && glow.contains(&(2, 40)));
            }
            // The panel is read at tiled coordinates, the lettering at its own.
            let tiling = register("UV0Tiling");
            assert!(dxbc::read_constants(&code, panel).contains(&tiling));
            assert!(!dxbc::read_constants(&code, letters).contains(&tiling));
            for (name, value) in [
                ("EmissiveIntensity", 150.0),
                ("retroRefIntensity_2", 1000.0),
                ("retroReflectiveSwitch", 1.0),
                ("startFade", 30.0),
                ("endFade", 370.0),
                ("useMask", 0.0),
            ] {
                assert_eq!(constant(name).default[0], value, "{name}");
            }
            assert_eq!(constant("colorTint").default[..3], [1.0; 3]);
            assert_eq!(constant("UV0Tiling").default[..2], [1.0; 2]);
            drawing += 1;
        }
        // Counted 2026-12-27.
        assert_eq!(drawing, 10);
    }

    /// The cat's eyes' glint program (the only one of the shader writing o0 alone,
    /// its alpha 0: added over the lit scene): its colour from the eye's distance
    /// (cb2[37], the eye), the time's `RetroRefIntensity_VE` (its `w`),
    /// `retroReflectiveSwitch` and the exposure (cb2[40]), the `Normal`'s alpha and
    /// the `SMD`'s blue and the vertex colour (render's `Shading::CatEye`;
    /// `docs/FORMATS.md`, "Cat's eyes").
    #[test]
    fn the_cat_eyes_glint_program_reads_what_nfsh_draws_it_from() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read(&store).unwrap();
        let mut entries = store.entries().unwrap();
        let name = "wstroads/cateyes_retroreflective_tintd_opacity";
        let programs: BTreeMap<u32, u32> = db
            .permutations_of(name_hash(name))
            .map(|p| (p.program, p.block))
            .collect();
        // Counted 2026-12-20: two lit ones (forward), the G-buffer one, the glint.
        assert_eq!(programs.len(), 5);
        let mut glints = 0;
        for (program, block) in programs {
            let asset = store
                .res(&program_name(&db.programs[program as usize]))
                .unwrap();
            let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
            if dxbc::outputs(&code) != BTreeSet::from([0])
                || !dxbc::output_sources(&code, 0, 3).is_empty()
            {
                continue;
            }
            let constants = &db.constants[block as usize];
            let register = |name: &str| {
                let c = constants.iter().find(|c| c.name == name).unwrap();
                (1, c.register)
            };
            let default = |name: &str| constants.iter().find(|c| c.name == name).unwrap().default;
            assert_eq!(default("retroReflectiveSwitch")[0], 15000.0);
            assert_eq!(default("RetroRefIntensity_VE"), [1.0, 1.0, 0.0, 0.0]);
            for c in 0..3 {
                assert_eq!(
                    dxbc::output_constants(&code, 0, c),
                    BTreeSet::from([
                        register("retroReflectiveSwitch"),
                        register("RetroRefIntensity_VE"),
                        (2, 37),
                        (2, 40),
                    ]),
                    "{program}: o0.{c}"
                );
                // Two textures' channels (the Normal's alpha, the SMD's blue) and the
                // vertex colour, its alpha, the place and the coordinates.
                let sources = dxbc::output_sources(&code, 0, c);
                use dxbc::Source::{Input, Texture};
                let textures: BTreeSet<_> = sources
                    .iter()
                    .filter(|s| matches!(s, Texture { .. }))
                    .copied()
                    .collect();
                let (normal, smd) = (1, 2);
                assert_eq!(
                    textures,
                    BTreeSet::from([
                        Texture {
                            slot: normal,
                            channel: 3
                        },
                        Texture {
                            slot: smd,
                            channel: 2
                        },
                    ]),
                    "{program}: o0.{c}"
                );
                assert_eq!(
                    db.blocks[block as usize]
                        .iter()
                        .map(|b| b.slot)
                        .collect::<Vec<_>>(),
                    [normal]
                );
                for component in [c, 3] {
                    assert!(
                        sources.contains(&Input {
                            register: 1,
                            component
                        }),
                        "{program}: o0.{c}"
                    );
                }
            }
            glints += 1;
        }
        assert_eq!(glints, 1);
    }
}
