//! Mesh geometry: a `RigidMeshAsset` or `CompositeMeshAsset` ebx names its
//! `MeshSetResource` res by id, and the res describes the LODs and their sections,
//! whose vertices and indices are in one chunk per LOD. See `docs/FORMATS.md`,
//! "Meshes".
//!
//! [`MeshSet::parse`] checks every pointer and table in the res before anything is
//! read; [`Lod::section`] decodes one section's positions, texture coordinates, vertex
//! colours and triangles from the LOD's chunk, checking each stream and every index.
//! [`Meshes`] finds a mesh's res and chunks in nfsh's store, and [`Switches`] when its
//! LODs take over (its lod group's distances).

use std::collections::HashMap;
use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

use crate::ebx::{Partition, Ref, Value};
use crate::level::field;
use crate::reader::{Reader, cstr_at};
use crate::store::{Entries, Store, guid_order};
use crate::texture::{Material, materials};
use crate::{Location, Result, bail};

/// The res type of a mesh set: the hash of `MeshSet` (see [`crate::sb::res_type_hash`]).
pub const MESH_SET: u32 = 0x49B1_56D4;

/// The most LODs a mesh set's header has room for.
const MAX_LODS: usize = 7;
const LOD_SIZE: usize = 0xA0;
const SECTION_SIZE: usize = 0xE0;
const ELEMENTS: usize = 16;
/// An element slot that holds no element.
const NO_ELEMENT: [u8; 4] = [0, 0, 0xFF, 0];
/// The LOD's inline offset when its geometry is in its chunk.
const IN_CHUNK: u32 = u32::MAX;

/// Vertex element usages read so far.
pub const POSITION: u8 = 0x01;
pub const TEXCOORD0: u8 = 0x21;
/// On roads, the mask's coordinates (see `docs/FORMATS.md`).
pub const TEXCOORD1: u8 = 0x22;
/// On roads, the shoulder's coordinates (see `docs/FORMATS.md`).
pub const TEXCOORD2: u8 = 0x23;
/// Taken as a vertex colour: road lines' are white or yellow (see `docs/FORMATS.md`).
pub const COLOUR0: u8 = 0x1E;
/// On roads, a second vertex colour: how much of three detail colours the asphalt
/// takes.
pub const COLOUR1: u8 = 0x1F;
/// The normal and tangent, packed in four bytes ([`Frame::unpack`]).
pub const TANGENT_FRAME: u8 = 0x34;
/// A normal alone, as four halves (the fourth always 1), on meshes without a
/// [`TANGENT_FRAME`]: cables and vegetation (see `docs/FORMATS.md`).
pub const NORMAL: u8 = 0x06;
/// On a composite mesh, the part each vertex is on: the first of four bytes, the
/// part's index in the mesh (one of its section's [`Section::parts`]).
pub const PART_INDEX: u8 = 0x02;

/// Vertex element formats read so far, with their sizes.
pub const FLOAT2: u8 = 0x02;
pub const FLOAT3: u8 = 0x03;
pub const HALF2: u8 = 0x06;
pub const HALF4: u8 = 0x08;
pub const UNORM4: u8 = 0x0D;
/// Eight bytes: a car's [`TANGENT_FRAME`] ([`Frame::unpack_wide`]).
pub const WIDE_FRAME: u8 = 0x19;

/// Index formats (the LOD's word after its flags).
const INDEX_U16: u32 = 0x21;
const INDEX_U32: u32 = 0x2E;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Bounds {
    /// Whether `p` is inside, allowing `slack` on every side.
    pub fn contains(&self, p: [f32; 3], slack: f32) -> bool {
        (0..3).all(|i| p[i] >= self.min[i] - slack && p[i] <= self.max[i] + slack)
    }
}

/// One vertex attribute: what it is, how it is stored, and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Element {
    pub usage: u8,
    pub format: u8,
    /// Offset in its stream's vertex.
    pub offset: u8,
    pub stream: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub name: String,
    /// Index into the mesh asset's `Materials`.
    pub material: u32,
    pub triangles: u32,
    /// In indices, from the start of the LOD's index buffer.
    pub first_index: u32,
    /// In bytes, from the start of the LOD's chunk.
    pub vertex_offset: u32,
    pub vertices: u32,
    pub elements: Vec<Element>,
    /// Each stream's bytes per vertex.
    pub strides: [u16; ELEMENTS],
    /// The low byte of the word after the vertex count: the strides' sum.
    pub stride: u8,
    pub bounds: Bounds,
    /// On a composite mesh, the parts the section's vertices are on ([`PART_INDEX`]).
    pub parts: Vec<u16>,
}

impl Section {
    /// Where stream `s` starts, from the start of the chunk: a section's streams are
    /// stored one after another, each with all the section's vertices.
    fn stream_start(&self, s: usize) -> u64 {
        let before: u64 = self.strides[..s].iter().map(|&w| u64::from(w)).sum();
        u64::from(self.vertex_offset) + u64::from(self.vertices) * before
    }

    /// The bytes all the section's streams take.
    pub fn vertex_bytes(&self) -> u64 {
        self.stream_start(ELEMENTS)
    }

    pub fn element(&self, usage: u8) -> Option<Element> {
        self.elements.iter().copied().find(|e| e.usage == usage)
    }

    /// Whether the section is a depth-only copy of its LOD: unnamed, with positions
    /// (and on a composite mesh its parts) and nothing else to shade with. Where a
    /// mesh has one it is the LOD's named sections again, triangle for triangle,
    /// on fewer vertices (welded where only the texture coordinates differed): a
    /// floodlight's 8468 triangles are its post, base and lamp's 7696 + 72 + 700.
    pub fn depth_only(&self) -> bool {
        self.name.is_empty()
            && self
                .elements
                .iter()
                .all(|e| matches!(e.usage, POSITION | PART_INDEX))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lod {
    pub name: String,
    /// The chunk holding the geometry, as a bundle lists its id; `None` when the
    /// geometry is inside the res instead (character meshes; not read yet).
    pub chunk: Option<[u8; 16]>,
    pub flags: u32,
    /// 2 or 4 bytes an index.
    pub index_width: u8,
    /// The index buffer's size; it follows the vertices in the chunk.
    pub index_bytes: u32,
    /// The vertices' size: where the index buffer starts.
    pub vertex_bytes: u32,
    pub sections: Vec<Section>,
}

/// One section's geometry, ready to draw.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Geometry {
    pub positions: Vec<[f32; 3]>,
    /// The first texture coordinates, if the section has them.
    pub uvs: Option<Vec<[f32; 2]>>,
    /// The vertex colours (RGBA, 255 is 1), if the section has them as four bytes.
    pub colours: Option<Vec<[u8; 4]>>,
    /// The second texture coordinates and vertex colours, likewise.
    pub uvs2: Option<Vec<[f32; 2]>>,
    pub colours2: Option<Vec<[u8; 4]>>,
    /// The third texture coordinates, likewise.
    pub uvs3: Option<Vec<[f32; 2]>>,
    /// Each vertex's normal and tangent, if the section has them.
    pub frames: Option<Vec<Frame>>,
    /// Each vertex's normal, if the section has one without a tangent ([`NORMAL`]).
    pub normals: Option<Vec<[f32; 3]>>,
    /// Three a triangle, counting from the section's first vertex.
    pub indices: Vec<u32>,
    /// On a composite mesh, the part each vertex is on ([`PART_INDEX`]).
    pub parts: Option<Vec<u16>>,
}

impl Geometry {
    /// The triangles on the parts `keep` takes (by their first vertex's part), with
    /// only the vertices they use; a geometry without parts is all on part 0.
    pub fn of_parts(&self, keep: impl Fn(u16) -> bool) -> Geometry {
        let part =
            |v: u32| (self.parts.as_ref()).map_or(0, |p| p.get(v as usize).copied().unwrap_or(0));
        let mut new = vec![u32::MAX; self.positions.len()];
        let mut used = Vec::new();
        let mut indices = Vec::new();
        for t in self.indices.as_chunks::<3>().0 {
            if !keep(part(t[0])) || t.iter().any(|&v| v as usize >= new.len()) {
                continue;
            }
            for &v in t {
                if new[v as usize] == u32::MAX {
                    new[v as usize] = used.len() as u32;
                    used.push(v as usize);
                }
                indices.push(new[v as usize]);
            }
        }
        fn pick<T: Clone>(all: &Option<Vec<T>>, used: &[usize]) -> Option<Vec<T>> {
            let all = all.as_ref()?;
            used.iter().map(|&v| all.get(v).cloned()).collect()
        }
        Geometry {
            positions: used.iter().map(|&v| self.positions[v]).collect(),
            uvs: pick(&self.uvs, &used),
            colours: pick(&self.colours, &used),
            uvs2: pick(&self.uvs2, &used),
            colours2: pick(&self.colours2, &used),
            uvs3: pick(&self.uvs3, &used),
            frames: pick(&self.frames, &used),
            normals: pick(&self.normals, &used),
            indices,
            parts: pick(&self.parts, &used),
        }
    }
}

/// A vertex's tangent frame, in the mesh's space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub normal: [f32; 3],
    /// Along the first texture coordinates' u.
    pub tangent: [f32; 3],
    /// The bitangent is `sign` × normal × tangent, along their v decreasing.
    pub sign: f32,
}

impl Frame {
    /// Unpacks a [`TANGENT_FRAME`] element (see `docs/FORMATS.md`, "Meshes"): the
    /// normal by its largest component's axis and sign, with the other two in 9 bits
    /// each; the tangent as an angle around it from a vector the normal's axis picks.
    pub fn unpack(b: [u8; 4]) -> Self {
        let byte = |x: u8| f32::from(x) / 255.0;
        Self::from_parts(byte(b[0]), byte(b[1]), byte(b[2]), b[3])
    }

    /// Unpacks a car's eight-byte [`TANGENT_FRAME`] ([`WIDE_FRAME`]): as
    /// [`Frame::unpack`]'s, with the two components and the angle in 16 bits each
    /// (little-endian, over 65,536), then the flags, twice.
    pub fn unpack_wide(b: [u8; 8]) -> Self {
        let wide = |i: usize| f32::from(u16::from_le_bytes([b[i], b[i + 1]])) / 65536.0;
        Self::from_parts(wide(0), wide(2), wide(4), b[6])
    }

    /// A frame from its two smaller normal components' and its tangent angle's low
    /// parts (0 to 1) and its `flags`.
    fn from_parts(first: f32, second: f32, turn: f32, flags: u8) -> Self {
        let bit = |n: u8| f32::from((flags >> n) & 1);
        let small = |low: f32, high: u8| (low + bit(high)) * FRAC_1_SQRT_2 - FRAC_1_SQRT_2;
        let (a, c) = (small(first, 4), small(second, 5));
        let large = (1.0 - a * a - c * c).abs().sqrt();
        let large = if flags & 1 != 0 { -large } else { large };
        let n = match (flags >> 1) & 3 {
            0 => [large, c, a],
            1 => [a, large, c],
            2 => [a, c, large],
            _ => [large, a, c],
        };
        let reference = if flags & 2 != 0 {
            [-n[1], n[0], 0.0]
        } else {
            [n[2], 0.0, -n[0]]
        };
        let r = normalize(reference);
        let angle = (turn + f32::from(flags >> 6)) * FRAC_PI_2;
        let (sin, cos) = angle.sin_cos();
        let nr = cross(n, r);
        // The vector turned by the angle points along u decreasing.
        let tangent = std::array::from_fn(|i| -(r[i] * cos + nr[i] * sin));
        let sign = if flags & 8 != 0 { 1.0 } else { -1.0 };
        Frame {
            normal: n,
            tangent,
            sign,
        }
    }
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if length > 0.0 {
        v.map(|x| x / length)
    } else {
        v
    }
}

impl Lod {
    /// The chunk's size the LOD needs: its vertices, then its indices.
    pub fn chunk_bytes(&self) -> u64 {
        u64::from(self.vertex_bytes) + u64::from(self.index_bytes)
    }

    /// Decodes `section` from the LOD's chunk `data`.
    pub fn section(&self, section: &Section, data: &[u8]) -> Result<Geometry> {
        if (data.len() as u64) < self.chunk_bytes() {
            bail!(
                "{}: the chunk has {} bytes, the LOD needs {}",
                self.name,
                data.len(),
                self.chunk_bytes()
            );
        }
        if section.vertex_bytes() > u64::from(self.vertex_bytes) {
            bail!(
                "{}: section {} ends at {}, past the vertices ({})",
                self.name,
                section.name,
                section.vertex_bytes(),
                self.vertex_bytes
            );
        }
        let Some(position) = section.element(POSITION) else {
            bail!("{}: section {} has no positions", self.name, section.name);
        };
        let positions = self.attribute(section, position, data, |v| match position.format {
            FLOAT3 => Some([f32_at(v, 0)?, f32_at(v, 4)?, f32_at(v, 8)?]),
            HALF4 => Some([half_at(v, 0)?, half_at(v, 2)?, half_at(v, 4)?]),
            _ => None,
        })?;
        let uvs = |usage| match section.element(usage) {
            None => Ok(None),
            Some(uv) => self
                .attribute(section, uv, data, |v| match uv.format {
                    FLOAT2 => Some([f32_at(v, 0)?, f32_at(v, 4)?]),
                    HALF2 => Some([half_at(v, 0)?, half_at(v, 2)?]),
                    _ => None,
                })
                .map(Some),
        };
        let colours = |usage| match section.element(usage) {
            Some(c) if c.format == UNORM4 => self
                .attribute(section, c, data, |v| v.first_chunk::<4>().copied())
                .map(Some),
            _ => Ok(None),
        };
        let (uvs2, colours2, uvs3) = (uvs(TEXCOORD1)?, colours(COLOUR1)?, uvs(TEXCOORD2)?);
        let frames = match section.element(TANGENT_FRAME) {
            Some(f) if f.format == WIDE_FRAME => Some(
                self.attribute(section, f, data, |v| v.first_chunk::<8>().copied())?
                    .into_iter()
                    .map(Frame::unpack_wide)
                    .collect(),
            ),
            _ => colours(TANGENT_FRAME)?.map(|f| f.into_iter().map(Frame::unpack).collect()),
        };
        let normals = match section.element(NORMAL) {
            Some(n) if frames.is_none() && n.format == HALF4 => {
                Some(self.attribute(section, n, data, |v| {
                    Some([half_at(v, 0)?, half_at(v, 2)?, half_at(v, 4)?])
                })?)
            }
            _ => None,
        };
        let (uvs, colours) = (uvs(TEXCOORD0)?, colours(COLOUR0)?);
        let parts = match section.element(PART_INDEX) {
            Some(p) if !section.parts.is_empty() => {
                Some(self.attribute(section, p, data, |v| v.first().map(|&b| u16::from(b)))?)
            }
            _ => None,
        };

        let width = usize::from(self.index_width);
        let count = u64::from(section.triangles) * 3;
        let end = (u64::from(section.first_index) + count) * width as u64;
        if end > u64::from(self.index_bytes) {
            bail!(
                "{}: section {} indices end at byte {end}, past the index buffer ({})",
                self.name,
                section.name,
                self.index_bytes
            );
        }
        let start = self.vertex_bytes as usize + section.first_index as usize * width;
        let bytes = &data[start..start + count as usize * width];
        let indices: Vec<u32> = match width {
            2 => bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&b| u32::from(u16::from_le_bytes(b)))
                .collect(),
            _ => bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&b| u32::from_le_bytes(b))
                .collect(),
        };
        if let Some(&bad) = indices.iter().find(|&&i| i >= section.vertices) {
            bail!(
                "{}: section {} has index {bad}, past its {} vertices",
                self.name,
                section.name,
                section.vertices
            );
        }
        Ok(Geometry {
            positions,
            uvs,
            colours,
            uvs2,
            colours2,
            uvs3,
            frames,
            normals,
            indices,
            parts,
        })
    }

    /// Every vertex's `element`, decoded by `decode` from its bytes.
    fn attribute<T>(
        &self,
        section: &Section,
        element: Element,
        data: &[u8],
        decode: impl Fn(&[u8]) -> Option<T>,
    ) -> Result<Vec<T>> {
        let stream = usize::from(element.stream);
        let Some(&stride) = section.strides.get(stream) else {
            bail!("{}: element in stream {stream}", self.name);
        };
        // Inside the chunk: the caller checked that the section's streams are.
        let start = section.stream_start(stream) as usize;
        let (stride, offset) = (usize::from(stride), usize::from(element.offset));
        (0..section.vertices as usize)
            .map(|i| {
                let vertex = start + i * stride;
                let value = data
                    .get(vertex + offset.min(stride)..vertex + stride)
                    .and_then(&decode);
                match value {
                    Some(value) => Ok(value),
                    None => bail!(
                        "{}: section {}: element {:#04x} in format {:#04x} doesn't fit \
                         its {stride}-byte stream",
                        self.name,
                        section.name,
                        element.usage,
                        element.format
                    ),
                }
            })
            .collect()
    }
}

fn f32_at(v: &[u8], at: usize) -> Option<f32> {
    let b = v.get(at..at + 4)?;
    Some(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn half_at(v: &[u8], at: usize) -> Option<f32> {
    let b = v.get(at..at + 2)?;
    Some(half(u16::from_le_bytes([b[0], b[1]])))
}

/// An IEEE 754 half-precision float.
pub fn half(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1F);
    let frac = f32::from(h & 0x3FF);
    sign * match exp {
        0 => frac * (-24f32).exp2(),
        0x1F if frac == 0.0 => f32::INFINITY,
        0x1F => f32::NAN,
        _ => (1.0 + frac / 1024.0) * ((exp - 15) as f32).exp2(),
    }
}

/// When a mesh's LODs take over, and when it is too small to draw: its asset's
/// `MeshLodGroup` (`Lod1Distance` to `Lod6Distance`, `CullScreenArea`) scaled by the
/// asset's own `LodScale` and `CullScale`. See `docs/FORMATS.md`, "LOD groups".
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Switches {
    /// From how far (metres) LOD 1, 2, … 6 is drawn instead of the one before.
    pub distances: [f32; 6],
    /// The percentage of the screen a mesh must cover to be drawn at all (0 draws it
    /// however small; how it is measured is the renderer's, see `docs/FORMATS.md`);
    /// [`Switches::cull_scale`] scales the size it is measured at.
    pub cull_area: f32,
    pub cull_scale: f32,
}

impl Switches {
    /// The first LOD always, however small: a mesh whose group can't be read.
    pub const NEVER: Self = Self {
        distances: [f32::INFINITY; 6],
        cull_area: 0.0,
        cull_scale: 1.0,
    };

    /// Which of `lods` LODs is drawn at `distance` metres from the camera.
    pub fn lod(&self, distance: f32, lods: usize) -> usize {
        let past = self
            .distances
            .iter()
            .take_while(|&&d| distance >= d)
            .count();
        past.min(lods.saturating_sub(1))
    }

    /// From a mesh asset's partition: its lod group from `group` (the group's
    /// partition by GUID), else [`Switches::NEVER`] when it names none. A value that
    /// is missing or not a finite non-negative number is an error.
    pub fn of(asset: &Partition, group: impl FnOnce(&[u8; 16]) -> Result<Vec<u8>>) -> Result<Self> {
        let Some(instance) = asset.instances.first() else {
            bail!("{}: no instances", asset.name);
        };
        let o = asset.object(instance);
        let number = |p: &Partition, o, name: &str| -> Result<f32> {
            match field(p, o, name)? {
                Some(Value::Float32(v)) if v.is_finite() && v >= 0.0 => Ok(v),
                other => bail!("{}: {name} is {other:?}", p.name),
            }
        };
        let Some(import) = lod_group(asset)? else {
            return Ok(Self::NEVER);
        };
        let lod_scale = number(asset, o, "LodScale")?;
        let cull_scale = number(asset, o, "CullScale")?;
        let data = group(&import.partition)?;
        let g = Partition::parse(&data)?;
        let Some(instance) = g.instances.iter().find(|i| i.guid == Some(import.instance)) else {
            bail!("{}: no instance {:02x?}", g.name, import.instance);
        };
        let o = g.object(instance);
        let mut distances = [0.0; 6];
        for (k, d) in distances.iter_mut().enumerate() {
            *d = number(&g, o, &format!("Lod{}Distance", k + 1))? * lod_scale;
        }
        Ok(Self {
            distances,
            cull_area: number(&g, o, "CullScreenArea")?,
            cull_scale,
        })
    }
}

/// The import of a mesh asset's lod group; `None` when it names none.
fn lod_group(asset: &Partition) -> Result<Option<crate::ebx::Import>> {
    let Some(instance) = asset.instances.first() else {
        bail!("{}: no instances", asset.name);
    };
    let import = match field(asset, asset.object(instance), "LodGroup")? {
        Some(Value::Class(Ref::Null)) => return Ok(None),
        Some(Value::Class(Ref::Import(i))) => asset.imports.get(i).copied(),
        other => bail!("{}: LodGroup is {other:?}", asset.name),
    };
    match import {
        Some(import) => Ok(Some(import)),
        None => bail!("{}: LodGroup names a missing import", asset.name),
    }
}

/// A mesh set res: the LODs and their sections.
#[derive(Debug, Clone, PartialEq)]
pub struct MeshSet {
    pub name: String,
    /// 0 for a rigid mesh, 1 skinned, 2 composite.
    pub kind: u32,
    pub bounds: Bounds,
    pub lods: Vec<Lod>,
}

impl MeshSet {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let at = |pos: u64| -> Result<Reader> {
            match usize::try_from(pos) {
                Ok(pos) => Reader::at(data, pos),
                Err(_) => bail!("mesh set pointer {pos:#x} is out of range"),
            }
        };
        let string = |pos: u64| -> Result<String> {
            match usize::try_from(pos) {
                Ok(pos) => Ok(cstr_at(data, pos)?.to_owned()),
                Err(_) => bail!("mesh set string {pos:#x} is out of range"),
            }
        };
        let mut r = Reader::new(data);
        let bounds = read_bounds(&mut r)?;
        let lod_at: Vec<u64> = (0..MAX_LODS).map(|_| r.u64_le()).collect::<Result<_>>()?;
        let name = string(r.u64_le()?)?;
        r.u64_le()?; // the name without its folders
        r.u32_le()?; // the name's hash
        let kind = r.u32_le()?;
        let mut r = at(0x90)?;
        let lod_count = usize::from(r.u16_le()?);
        let section_count = usize::from(r.u16_le()?);
        if lod_count > MAX_LODS {
            bail!("{name}: {lod_count} LODs, at most {MAX_LODS} fit");
        }

        let mut lods = Vec::with_capacity(lod_count);
        for &pos in &lod_at[..lod_count] {
            let mut r = at(pos)?;
            r.bytes(LOD_SIZE)?; // the whole record is there
            let mut r = at(pos + 8)?;
            let sections = r.u32_le()? as usize;
            let sections_at = r.u64_le()?;
            if sections > section_count {
                bail!("{name}: a LOD has {sections} sections of {section_count}");
            }
            let mut r = at(pos + 0x50)?;
            let flags = r.u32_le()?;
            let index_width = match r.u32_le()? {
                INDEX_U16 => 2,
                INDEX_U32 => 4,
                other => bail!("{name}: index format {other:#x}"),
            };
            let index_bytes = r.u32_le()?;
            let vertex_bytes = r.u32_le()?;
            let id: [u8; 16] = r.array()?;
            let inline = r.u32_le()?;
            let lod_name = string(r.u64_le()?)?;
            let chunk = match (id == [0; 16], inline) {
                (false, IN_CHUNK) => Some(guid_order(id)),
                (true, offset) if offset != IN_CHUNK => None,
                _ => bail!("{lod_name}: chunk {id:02x?} with inline offset {inline:#x}"),
            };
            let sections = (0..sections as u64)
                .map(|s| read_section(data, sections_at + s * SECTION_SIZE as u64))
                .collect::<Result<Vec<_>>>()
                .map_err(|e| crate::Error(format!("{lod_name}: {e}")))?;
            lods.push(Lod {
                name: lod_name,
                chunk,
                flags,
                index_width,
                index_bytes,
                vertex_bytes,
                sections,
            });
        }
        let total: usize = lods.iter().map(|l| l.sections.len()).sum();
        if total != section_count {
            bail!("{name}: the LODs have {total} sections, the header says {section_count}");
        }
        Ok(Self {
            name,
            kind,
            bounds,
            lods,
        })
    }
}

fn read_bounds(r: &mut Reader) -> Result<Bounds> {
    let mut vec = || -> Result<[f32; 3]> {
        let v = [r.u32_le()?, r.u32_le()?, r.u32_le()?].map(f32::from_bits);
        r.u32_le()?; // padding to 16 bytes
        Ok(v)
    };
    Ok(Bounds {
        min: vec()?,
        max: vec()?,
    })
}

fn read_section(data: &[u8], pos: u64) -> Result<Section> {
    let Ok(pos) = usize::try_from(pos) else {
        bail!("section pointer {pos:#x} is out of range");
    };
    let mut r = Reader::at(data, pos)?;
    let record = r.bytes(SECTION_SIZE)?;
    let mut r = Reader::new(record);
    r.u64_le()?;
    let name_at = r.u64_le()?;
    let Ok(name_at) = usize::try_from(name_at) else {
        bail!("section name {name_at:#x} is out of range");
    };
    let name = cstr_at(data, name_at)?.to_owned();
    let material = r.u32_le()?;
    r.u32_le()?;
    let triangles = r.u32_le()?;
    let first_index = r.u32_le()?;
    let vertex_offset = r.u32_le()?;
    let vertices = r.u32_le()?;
    let stride = r.u8()?;
    let mut r = Reader::at(record, 0x2C)?;
    let part_count = r.u32_le()?;
    let parts_at = r.u64_le()?;
    let parts = match (part_count, usize::try_from(parts_at)) {
        (0, _) => Vec::new(),
        (n, Ok(at)) if n <= 256 => {
            let mut r = Reader::at(data, at)?;
            (0..n).map(|_| r.u16_le()).collect::<Result<_>>()?
        }
        _ => bail!("section {name}: {part_count} parts at {parts_at:#x}"),
    };
    let mut r = Reader::at(record, 0x40)?;
    let mut elements = Vec::new();
    for _ in 0..ELEMENTS {
        let e: [u8; 4] = r.array()?;
        if e != NO_ELEMENT {
            elements.push(Element {
                usage: e[0],
                format: e[1],
                offset: e[2],
                stream: e[3],
            });
        }
    }
    let mut strides = [0; ELEMENTS];
    for s in &mut strides {
        *s = r.u16_le()?;
    }
    if let Some(e) = elements.iter().find(|e| usize::from(e.stream) >= ELEMENTS) {
        bail!("section {name}: an element in stream {}", e.stream);
    }
    let mut r = Reader::at(record, 0xC0)?;
    let bounds = read_bounds(&mut r)?;
    Ok(Section {
        name,
        material,
        triangles,
        first_index,
        vertex_offset,
        vertices,
        elements,
        strides,
        stride,
        bounds,
        parts,
    })
}

/// Finds meshes' res and chunks in a store.
pub struct Meshes<'s> {
    store: &'s Store,
    entries: Entries<'s>,
    /// Every mesh set res by id.
    sets: HashMap<u64, Location>,
    /// Every chunk by id (as bundles list it), with its size.
    chunks: HashMap<[u8; 16], Location>,
    /// Each shader partition materials named, read: what it sets when it is a
    /// preset ([`crate::texture::preset`]), else `None` (or unreadable).
    presets: HashMap<[u8; 16], Option<Material>>,
}

impl<'s> Meshes<'s> {
    pub fn new(store: &'s Store) -> Result<Self> {
        Ok(Self {
            store,
            entries: store.entries()?,
            sets: store.res_of_type(MESH_SET),
            chunks: store.whole_chunks(),
            presets: HashMap::new(),
        })
    }

    pub fn store(&self) -> &'s Store {
        self.store
    }

    /// Reads ahead, in the packs' order, what loading the mesh assets in the partitions
    /// `guids` reads ([`Meshes::by_partition`], [`Meshes::switches`],
    /// [`Meshes::materials`], [`Meshes::chunk`]), in the three rounds that each needs
    /// the one before: the partitions; their mesh sets and lod groups; every LOD's
    /// chunk. What can't be found or parsed is left for the loading to report.
    pub fn prefetch(&mut self, guids: &[[u8; 16]]) {
        let partition = |g: &[u8; 16]| self.partition_location(g);
        let assets: Vec<Location> = guids.iter().filter_map(partition).collect();
        self.entries.prefetch(assets.iter().copied());

        let mut sets = Vec::new();
        let mut groups = Vec::new();
        for &l in &assets {
            let Ok(data) = self.entries.read(l) else {
                continue;
            };
            let Ok(p) = Partition::parse(&data) else {
                continue;
            };
            if let Ok(id) = p.resource("MeshSetResource")
                && let Some(&res) = self.sets.get(&id)
            {
                sets.push(res);
            }
            if let Ok(Some(import)) = lod_group(&p)
                && let Some(l) = self.partition_location(&import.partition)
            {
                groups.push(l);
            }
        }
        self.entries.prefetch(sets.iter().chain(&groups).copied());

        let mut chunks = Vec::new();
        for &res in &sets {
            let Ok(set) = self.entries.read(res).and_then(|d| MeshSet::parse(&d)) else {
                continue;
            };
            let ids = set.lods.iter().filter_map(|lod| lod.chunk);
            chunks.extend(ids.filter_map(|id| self.chunks.get(&id).copied()));
        }
        self.entries.prefetch(chunks);
    }

    /// Where the partition `guid`'s first copy is.
    fn partition_location(&self, guid: &[u8; 16]) -> Option<Location> {
        let copy = self.store.partitions(guid).ok()?.next()?;
        self.store.ebx_at(copy).map(|(_, a)| a.location)
    }

    /// The mesh set of the mesh asset in the partition `guid`.
    pub fn by_partition(&mut self, guid: &[u8; 16]) -> Result<MeshSet> {
        let copy = self.store.partitions(guid)?.next();
        let Some((_, asset)) = copy.and_then(|at| self.store.ebx_at(at)) else {
            bail!("no partition {guid:02x?} in the store");
        };
        self.by_location(asset.location, &asset.name)
    }

    /// The materials of the mesh asset in the partition `guid` (see
    /// [`crate::texture::materials`]), each naming a shader preset joined to it
    /// ([`Material::over`]), so that its shader is the preset's.
    pub fn materials(&mut self, guid: &[u8; 16]) -> Result<Vec<Material>> {
        let copy = self.store.partitions(guid)?.next();
        let Some((_, asset)) = copy.and_then(|at| self.store.ebx_at(at)) else {
            bail!("no partition {guid:02x?} in the store");
        };
        let data = self.entries.read(asset.location)?;
        let p =
            Partition::parse(&data).map_err(|e| crate::Error(format!("{}: {e}", asset.name)))?;
        let mut all = materials(&p)?;
        for m in &mut all {
            // A preset could name another; a few steps, never a loop.
            for _ in 0..4 {
                let Some(preset) = m.shader.and_then(|g| self.preset(&g)) else {
                    break;
                };
                *m = std::mem::take(m).over(&preset);
            }
        }
        Ok(all)
    }

    /// What the partition `guid` sets when it is a shader preset; `None` for a
    /// shader, or a partition that can't be read (its materials stay as they are).
    fn preset(&mut self, guid: &[u8; 16]) -> Option<Material> {
        if let Some(known) = self.presets.get(guid) {
            return known.clone();
        }
        let preset = self.partition(guid).ok().and_then(|data| {
            let p = Partition::parse(&data).ok()?;
            crate::texture::preset(&p).ok().flatten()
        });
        self.presets.insert(*guid, preset.clone());
        preset
    }

    /// The mesh set of the mesh asset in the ebx `name`.
    pub fn by_name(&mut self, name: &str) -> Result<MeshSet> {
        let Some(asset) = self.store.ebx(name) else {
            bail!("no ebx named {name} in the store");
        };
        self.by_location(asset.location, name)
    }

    fn by_location(&mut self, location: Location, name: &str) -> Result<MeshSet> {
        let data = self.entries.read(location)?;
        let p = Partition::parse(&data).map_err(|e| crate::Error(format!("{name}: {e}")))?;
        let id = p.resource("MeshSetResource")?;
        let Some(&res) = self.sets.get(&id) else {
            bail!("{name}: no mesh set res {id:016x} in the store");
        };
        let data = self.entries.read(res)?;
        MeshSet::parse(&data).map_err(|e| crate::Error(format!("{name}: {e}")))
    }

    /// When the LODs of the mesh asset in the partition `guid` take over
    /// ([`Switches::of`]).
    pub fn switches(&mut self, guid: &[u8; 16]) -> Result<Switches> {
        let data = self.partition(guid)?;
        let p = Partition::parse(&data)?;
        Switches::of(&p, |g| self.partition(g))
    }

    /// The bytes of the partition `guid`'s first copy.
    fn partition(&mut self, guid: &[u8; 16]) -> Result<Vec<u8>> {
        let copy = self.store.partitions(guid)?.next();
        let Some((_, asset)) = copy.and_then(|at| self.store.ebx_at(at)) else {
            bail!("no partition {guid:02x?} in the store");
        };
        self.entries.read(asset.location)
    }

    /// Whether an install left out `lod`'s chunk (a LOD cut), rather than it being
    /// missing or unread.
    pub fn left_out(&self, lod: &Lod) -> bool {
        let location = lod.chunk.and_then(|id| self.chunks.get(&id));
        location.is_some_and(|&l| self.store.is_cut(l).unwrap_or(false))
    }

    /// The chunk holding `lod`'s geometry.
    pub fn chunk(&mut self, lod: &Lod) -> Result<Vec<u8>> {
        let location = self.chunk_location(lod)?;
        self.entries.read(location)
    }

    /// The chunk holding `lod`'s geometry, to be decompressed on another thread
    /// ([`StoredChunk::read`]): a copy of its stored frames if they were read ahead.
    pub fn stored_chunk(&self, lod: &Lod) -> Result<StoredChunk> {
        let location = self.chunk_location(lod)?;
        Ok(StoredChunk {
            location,
            ahead: self.entries.ahead(location),
        })
    }

    fn chunk_location(&self, lod: &Lod) -> Result<Location> {
        let Some(id) = lod.chunk else {
            bail!("{}: the geometry is inline, not read yet", lod.name);
        };
        let Some(&location) = self.chunks.get(&id) else {
            bail!("{}: no chunk {id:02x?} in the store", lod.name);
        };
        Ok(location)
    }
}

/// A LOD's chunk from [`Meshes::stored_chunk`], still compressed.
#[derive(Debug)]
pub struct StoredChunk {
    location: Location,
    ahead: Option<Vec<u8>>,
}

impl StoredChunk {
    /// The chunk, decompressed by `entries` (any of the store's).
    pub fn read(&self, entries: &mut Entries) -> Result<Vec<u8>> {
        entries.read_stored(self.location, self.ahead.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_composite_geometry_splits_by_part() {
        // Two triangles on part 0 and 2, sharing vertex 2; the second triangle's
        // part is its first vertex's.
        let g = Geometry {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [5.0, 5.0, 5.0]],
            uvs: Some(vec![[0.0; 2], [0.1; 2], [0.2; 2], [0.3; 2]]),
            indices: vec![0, 1, 2, 3, 2, 1],
            parts: Some(vec![0, 0, 0, 2]),
            ..Geometry::default()
        };
        let blades = g.of_parts(|p| p == 2);
        assert_eq!(blades.indices, vec![0, 1, 2]);
        assert_eq!(
            blades.positions,
            vec![[5.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
        );
        assert_eq!(blades.uvs, Some(vec![[0.3; 2], [0.2; 2], [0.1; 2]]));
        assert_eq!(blades.parts, Some(vec![2, 0, 0]));
        assert_eq!(blades.frames, None);
        let body = g.of_parts(|p| p != 2);
        assert_eq!((body.indices, body.positions.len()), (vec![0, 1, 2], 3));
        // Without parts it is all part 0.
        let plain = Geometry { parts: None, ..g };
        assert!(plain.of_parts(|p| p == 2).indices.is_empty());
        assert_eq!(plain.of_parts(|p| p == 0).indices.len(), 6);
    }
    use std::collections::{BTreeMap, HashSet};
    use std::path::Path;

    use crate::level::Level;

    fn put(d: &mut [u8], at: usize, bytes: &[u8]) {
        d[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// A mesh set laid out as FORMATS.md describes, one LOD of one section with
    /// float3 positions and half2 texture coordinates in two streams, and its chunk:
    /// a triangle and its three 16-bit indices.
    fn sample() -> (Vec<u8>, Vec<u8>) {
        const LOD: usize = 0xA0;
        const SECTION: usize = LOD + LOD_SIZE;
        const NAMES: usize = SECTION + SECTION_SIZE;
        let mut d = vec![0u8; NAMES];
        d.extend_from_slice(b"props/box_mesh\0Mesh:props/box_mesh_lod0\0box_mat\0");
        let name = NAMES as u64;
        let lod_name = name + 15;
        let section_name = lod_name + 25;
        let bounds = |d: &mut Vec<u8>, at: usize| {
            for (i, v) in [0.0f32, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]
                .iter()
                .enumerate()
            {
                put(d, at + 4 * i, &v.to_le_bytes());
            }
        };
        bounds(&mut d, 0);
        put(&mut d, 0x20, &(LOD as u64).to_le_bytes());
        put(&mut d, 0x58, &name.to_le_bytes());
        put(&mut d, 0x90, &[1, 0, 1, 0]); // one LOD, one section

        put(&mut d, LOD + 8, &1u32.to_le_bytes());
        put(&mut d, LOD + 12, &(SECTION as u64).to_le_bytes());
        put(&mut d, LOD + 0x50, &0x40u32.to_le_bytes());
        put(&mut d, LOD + 0x54, &INDEX_U16.to_le_bytes());
        put(&mut d, LOD + 0x58, &8u32.to_le_bytes()); // 6 bytes of indices, to 4
        put(&mut d, LOD + 0x5C, &48u32.to_le_bytes()); // 3 × (12 + 4), to 16
        put(
            &mut d,
            LOD + 0x60,
            &[
                0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 9, 9, 9, 9, 9, 9, 9, 9,
            ],
        );
        put(&mut d, LOD + 0x70, &IN_CHUNK.to_le_bytes());
        put(&mut d, LOD + 0x74, &lod_name.to_le_bytes());

        put(&mut d, SECTION + 8, &section_name.to_le_bytes());
        put(&mut d, SECTION + 0x18, &1u32.to_le_bytes()); // a triangle
        put(&mut d, SECTION + 0x24, &3u32.to_le_bytes()); // three vertices
        put(&mut d, SECTION + 0x28, &[16, 3, 0, 0]);
        for e in 0..ELEMENTS {
            put(&mut d, SECTION + 0x40 + 4 * e, &NO_ELEMENT);
        }
        put(&mut d, SECTION + 0x40, &[POSITION, FLOAT3, 0, 0]);
        put(&mut d, SECTION + 0x44, &[TEXCOORD0, HALF2, 0, 1]);
        put(&mut d, SECTION + 0x80, &[12, 0, 4, 0]);
        bounds(&mut d, SECTION + 0xC0);

        let mut chunk = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            p.iter()
                .for_each(|v| chunk.extend_from_slice(&v.to_le_bytes()));
        }
        // 0.0, 0.5, 1.0 and 2.0 as halves
        for uv in [[0x0000u16, 0x3800], [0x3C00, 0x0000], [0x4000, 0x3C00]] {
            uv.iter()
                .for_each(|v| chunk.extend_from_slice(&v.to_le_bytes()));
        }
        chunk.resize(48, 0);
        for i in [0u16, 1, 2, 0] {
            chunk.extend_from_slice(&i.to_le_bytes());
        }
        (d, chunk)
    }

    #[test]
    fn the_res_type_is_the_hash_of_mesh_set() {
        assert_eq!(crate::sb::res_type_hash("MeshSet"), MESH_SET);
    }

    #[test]
    fn halves_convert() {
        assert_eq!(half(0x3C00), 1.0);
        assert_eq!(half(0xC000), -2.0);
        assert_eq!(half(0x0001), 2f32.powi(-24));
        assert_eq!(half(0x7C00), f32::INFINITY);
        assert!(half(0x7E00).is_nan());
    }

    #[test]
    fn reads_a_mesh_set_and_decodes_its_section() {
        let (res, chunk) = sample();
        let set = MeshSet::parse(&res).unwrap();
        assert_eq!(set.name, "props/box_mesh");
        assert_eq!(set.kind, 0);
        assert_eq!(set.bounds.max, [1.0, 1.0, 0.0]);
        let lod = &set.lods[0];
        assert_eq!(lod.name, "Mesh:props/box_mesh_lod0");
        assert_eq!(
            lod.chunk,
            Some([
                0x44, 0x33, 0x22, 0x11, 0x66, 0x55, 0x88, 0x77, 9, 9, 9, 9, 9, 9, 9, 9
            ])
        );
        assert_eq!(
            (lod.index_width, lod.index_bytes, lod.vertex_bytes),
            (2, 8, 48)
        );
        let s = &lod.sections[0];
        assert_eq!(
            (s.name.as_str(), s.triangles, s.vertices, s.stride),
            ("box_mat", 1, 3, 16)
        );
        assert_eq!(s.elements.len(), 2);
        let g = lod.section(s, &chunk).unwrap();
        assert_eq!(
            g.positions,
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
        assert_eq!(g.uvs, Some(vec![[0.0, 0.5], [1.0, 0.0], [2.0, 1.0]]));
        assert_eq!(g.colours, None);
        assert_eq!(g.indices, [0, 1, 2]);
    }

    #[test]
    fn reads_four_byte_vertex_colours() {
        let (res, chunk) = sample();
        let set = MeshSet::parse(&res).unwrap();
        let lod = &set.lods[0];
        // Colours over the texture coordinates' bytes: each vertex's two halves.
        let mut s = lod.sections[0].clone();
        s.elements.push(Element {
            usage: COLOUR0,
            format: UNORM4,
            offset: 0,
            stream: 1,
        });
        assert_eq!(
            lod.section(&s, &chunk).unwrap().colours,
            Some(vec![[0, 0, 0, 0x38], [0, 0x3C, 0, 0], [0, 0x40, 0, 0x3C]])
        );
        // Another format is not read as a colour.
        s.elements.last_mut().unwrap().format = HALF2;
        assert_eq!(lod.section(&s, &chunk).unwrap().colours, None);
    }

    #[test]
    fn an_unnamed_position_only_section_is_depth_only() {
        let (res, _) = sample();
        let set = MeshSet::parse(&res).unwrap();
        let mut s = set.lods[0].sections[0].clone();
        assert!(!s.depth_only(), "named, with texture coordinates");
        s.name.clear();
        assert!(!s.depth_only(), "unnamed, with texture coordinates");
        s.elements.retain(|e| e.usage == POSITION);
        assert!(s.depth_only());
        s.elements.push(Element {
            usage: PART_INDEX,
            format: UNORM4,
            offset: 0,
            stream: 0,
        });
        assert!(s.depth_only(), "a composite mesh's, with its parts");
        s.name = "box_mat".into();
        assert!(!s.depth_only(), "named");
    }

    fn assert_near(a: [f32; 3], b: [f32; 3]) {
        assert!(
            a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3),
            "{a:?} != {b:?}"
        );
    }

    /// Frames as stored on Heat's meshes, with the faces they lie on.
    #[test]
    fn unpacks_tangent_frames() {
        // An electric box's side facing +x, its texture's u running down.
        let f = Frame::unpack([0x00, 0x00, 0x00, 0x78]);
        assert_near(f.normal, [1.0, 0.0, 0.0]);
        assert_near(f.tangent, [0.0, -1.0, 0.0]);
        assert_eq!(f.sign, 1.0);
        // Its top, u along +x.
        let f = Frame::unpack([0x00, 0x00, 0x00, 0x3A]);
        assert_near(f.normal, [0.0, 1.0, 0.0]);
        assert_near(f.tangent, [1.0, 0.0, 0.0]);
        // Facing -x, the bitangent the other way.
        let f = Frame::unpack([0x00, 0x00, 0x00, 0xB9]);
        assert_near(f.normal, [-1.0, 0.0, 0.0]);
        assert_eq!(f.sign, 1.0);
        let f = Frame::unpack([0x00, 0x00, 0x00, 0x31]);
        assert_eq!(f.sign, -1.0);
        // A flagpole's hexagonal foot: a face 30 degrees from +z towards +x, the
        // smaller component 180/255 of the way from 0 to 1/sqrt 2.
        let f = Frame::unpack([0xB4, 0x00, 0x00, 0xBC]);
        let x = 180.0 / 255.0 * FRAC_1_SQRT_2;
        assert_near(f.normal, [x, 0.0, (1.0 - x * x).sqrt()]);
        // The tangent is always across the normal.
        let t = f.tangent;
        assert!((t[0] * f.normal[0] + t[1] * f.normal[1] + t[2] * f.normal[2]).abs() < 1e-5);
    }

    #[test]
    fn unpacks_wide_tangent_frames() {
        // The GT-R's chassis: a face along +x, then -x (the flags' low bit).
        let f = Frame::unpack_wide([0, 0, 0, 0, 3, 0, 0xF8, 0xF8]);
        assert_near(f.normal, [1.0, 0.0, 0.0]);
        let f = Frame::unpack_wide([0, 0, 0, 0, 0, 0, 0xF9, 0xF9]);
        assert_near(f.normal, [-1.0, 0.0, 0.0]);
        // The four-byte frame's layout with 16 bits a part: half of the first's low
        // part, without its high bit, is 1/sqrt 8 below 0 (the second, 0 with its high
        // bit, is 0).
        let f = Frame::unpack_wide([0x00, 0x80, 0, 0, 0, 0, 0x24, 0x24]);
        let a = -0.5 * FRAC_1_SQRT_2;
        assert_near(f.normal, [a, 0.0, (1.0 - a * a).sqrt()]);
        // The four-byte frame's bytes as the high bytes: the same frame, to the
        // four-byte one's precision.
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-2);
        for b in [
            [0x00, 0x00, 0x00, 0x78],
            [0xB4, 0x00, 0x00, 0xBC],
            [0x40, 0xC0, 0x80, 0x3A],
        ] {
            let wide = Frame::unpack_wide([0, b[0], 0, b[1], 0, b[2], b[3], b[3]]);
            let narrow = Frame::unpack(b);
            assert!(near(wide.normal, narrow.normal), "{wide:?} {narrow:?}");
            assert!(near(wide.tangent, narrow.tangent), "{wide:?} {narrow:?}");
            assert_eq!(wide.sign, narrow.sign);
        }
    }

    #[test]
    fn reads_tangent_frames() {
        let (res, chunk) = sample();
        let set = MeshSet::parse(&res).unwrap();
        let lod = &set.lods[0];
        let mut s = lod.sections[0].clone();
        assert_eq!(lod.section(&s, &chunk).unwrap().frames, None);
        // Over the coordinates' bytes: the first vertex's are 00 00 00 38, a normal
        // along +x.
        s.elements.push(Element {
            usage: TANGENT_FRAME,
            format: UNORM4,
            offset: 0,
            stream: 1,
        });
        let frames = lod.section(&s, &chunk).unwrap().frames.unwrap();
        assert_eq!(frames.len(), 3);
        assert_near(frames[0].normal, [1.0, 0.0, 0.0]);
        // A car's, eight bytes, doesn't fit a four-byte stream.
        s.elements.last_mut().unwrap().format = WIDE_FRAME;
        assert!(lod.section(&s, &chunk).is_err());
    }

    #[test]
    fn reads_normals_without_a_frame() {
        let (res, mut chunk) = sample();
        let set = MeshSet::parse(&res).unwrap();
        let lod = &set.lods[0];
        let mut s = lod.sections[0].clone();
        assert_eq!(lod.section(&s, &chunk).unwrap().normals, None);
        // Over the first vertex's position: 0, 0, 1 and 1 as halves.
        for (i, h) in [0u16, 0, 0x3C00, 0x3C00].iter().enumerate() {
            put(&mut chunk, 2 * i, &h.to_le_bytes());
        }
        s.elements.push(Element {
            usage: NORMAL,
            format: HALF4,
            offset: 0,
            stream: 0,
        });
        let normals = lod.section(&s, &chunk).unwrap().normals.unwrap();
        assert_eq!(normals.len(), 3);
        assert_eq!(normals[0], [0.0, 0.0, 1.0]);
        // A section with a frame takes the frame's normal.
        s.elements.push(Element {
            usage: TANGENT_FRAME,
            format: UNORM4,
            offset: 0,
            stream: 1,
        });
        let g = lod.section(&s, &chunk).unwrap();
        assert!(g.frames.is_some() && g.normals.is_none());
    }

    #[test]
    fn reads_the_second_and_third_coordinates_and_colours() {
        let (res, chunk) = sample();
        let set = MeshSet::parse(&res).unwrap();
        let lod = &set.lods[0];
        let mut s = lod.sections[0].clone();
        let g = lod.section(&s, &chunk).unwrap();
        assert_eq!((g.uvs2, g.uvs3), (None, None));
        // All over the first coordinates' bytes.
        for (usage, format) in [(TEXCOORD1, HALF2), (COLOUR1, UNORM4), (TEXCOORD2, HALF2)] {
            s.elements.push(Element {
                usage,
                format,
                offset: 0,
                stream: 1,
            });
        }
        let g = lod.section(&s, &chunk).unwrap();
        assert_eq!(g.uvs2, g.uvs);
        assert_eq!(g.uvs3, g.uvs);
        assert_eq!(
            g.colours2,
            Some(vec![[0, 0, 0, 0x38], [0, 0x3C, 0, 0], [0, 0x40, 0, 0x3C]])
        );
        assert_eq!(g.colours, None);
    }

    #[test]
    fn bad_geometry_is_an_error() {
        let (res, chunk) = sample();
        let set = MeshSet::parse(&res).unwrap();
        let lod = &set.lods[0];
        let s = &lod.sections[0];
        // An index past the section's vertices.
        let mut bad = chunk.clone();
        bad[50] = 3;
        assert!(lod.section(s, &bad).unwrap_err().0.contains("index 3"));
        // A chunk shorter than the LOD says.
        assert!(lod.section(s, &chunk[..50]).is_err());
        // More vertices than the vertex buffer holds.
        let mut more = s.clone();
        more.vertices = 4;
        assert!(lod.section(&more, &chunk).is_err());
        // More triangles than the index buffer holds.
        let mut more = s.clone();
        more.triangles = 2;
        assert!(lod.section(&more, &chunk).is_err());
        // A position format not read yet.
        let mut odd = s.clone();
        odd.elements[0].format = 0x7F;
        assert!(lod.section(&odd, &chunk).is_err());
    }

    #[test]
    fn a_damaged_res_is_an_error() {
        let (res, _) = sample();
        for cut in [0x10, 0x95, 0x120, 0x200, res.len() - 2] {
            assert!(MeshSet::parse(&res[..cut]).is_err(), "cut at {cut:#x}");
        }
        let mut far = res.clone();
        put(&mut far, 0x20, &u64::MAX.to_le_bytes());
        assert!(MeshSet::parse(&far).is_err());
        let mut lods = res.clone();
        put(&mut lods, 0x90, &[8, 0]);
        assert!(MeshSet::parse(&lods).is_err());
        let mut sections = res.clone();
        put(&mut sections, 0x92, &[2, 0]);
        assert!(MeshSet::parse(&sections).is_err());
        let mut format = res;
        put(&mut format, 0xA0 + 0x54, &7u32.to_le_bytes());
        assert!(MeshSet::parse(&format).is_err());
    }

    /// A mesh asset with `LodScale` 2 and `CullScale` 1.5 naming the lod group
    /// `group` (a reference as stored), and that group: 50, 100, 800, 850, 1010 and
    /// 1025 m, and a cut at 0.001.
    fn asset_and_group(group: u32) -> (Vec<u8>, Vec<u8>) {
        use crate::ebx::tests::{Builder, F, V};
        let names = (1..=6).map(|k| format!("Lod{k}Distance").leak() as &'static str);
        let names = names.chain(["CullScreenArea"]);
        let fields: Vec<(&str, F)> = names.map(|n| (n, F::F32)).collect();
        let values = [50.0, 100.0, 800.0, 850.0, 1010.0, 1025.0, 0.001];
        // Two array types first: the empty array record names type 2.
        let group_data = Builder::default()
            .array("DataContainer[]", F::Ref)
            .array("float[]", F::F32)
            .ty("MeshLodGroup", true, &fields)
            .instance("MeshLodGroup", [8; 16], values.map(V::F32).to_vec())
            .build("lodgroups/world/architecture_m", [7; 16]);
        let asset = Builder::default()
            .array("DataContainer[]", F::Ref)
            .array("float[]", F::F32)
            .ty(
                "RigidMeshAsset",
                true,
                &[
                    ("LodGroup", F::Ref),
                    ("LodScale", F::F32),
                    ("CullScale", F::F32),
                ],
            )
            .import([7; 16], [8; 16])
            .instance(
                "RigidMeshAsset",
                [2; 16],
                vec![V::Ref(group), V::F32(2.0), V::F32(1.5)],
            )
            .build("stand_mesh", [1; 16]);
        (asset, group_data)
    }

    #[test]
    fn switches_are_the_lod_group_s_distances_times_the_asset_s_scale() {
        let (asset, group) = asset_and_group(0x8000_0000);
        let p = Partition::parse(&asset).unwrap();
        let s = Switches::of(&p, |g| {
            assert_eq!(g, &[7; 16]);
            Ok(group.clone())
        })
        .unwrap();
        assert_eq!(s.distances, [100.0, 200.0, 1600.0, 1700.0, 2020.0, 2050.0]);
        assert_eq!((s.cull_area, s.cull_scale), (0.001, 1.5));
        // No group: the first LOD always, never too small.
        let (asset, _) = asset_and_group(0);
        let p = Partition::parse(&asset).unwrap();
        let none = Switches::of(&p, |_| unreachable!()).unwrap();
        assert_eq!(none, Switches::NEVER);
        // A group that can't be read is an error, not a guess.
        let (asset, _) = asset_and_group(0x8000_0000);
        let p = Partition::parse(&asset).unwrap();
        assert!(Switches::of(&p, |_| Err(crate::Error("gone".into()))).is_err());
    }

    #[test]
    fn a_lod_is_drawn_from_its_distance_until_the_next() {
        let s = Switches {
            distances: [100.0, 200.0, 1600.0, 1700.0, 2020.0, 2050.0],
            ..Switches::NEVER
        };
        assert_eq!(s.lod(0.0, 3), 0);
        assert_eq!(s.lod(99.9, 3), 0);
        assert_eq!(s.lod(100.0, 3), 1);
        assert_eq!(s.lod(250.0, 3), 2);
        // Past its last LOD's distance a mesh keeps its last LOD.
        assert_eq!(s.lod(5000.0, 3), 2);
        assert_eq!(s.lod(5000.0, 1), 0);
        assert_eq!(s.lod(5000.0, 0), 0);
        assert_eq!(Switches::NEVER.lod(1e9, 4), 0);
        // NaN (a box that can't be read) draws the first.
        assert_eq!(s.lod(f32::NAN, 3), 0);
    }

    /// Reads every mesh the 232 zones of Palm City place, in the store `NFSH_STORE`
    /// points at (local-ci sets it on the Windows side): every LOD's chunk, every
    /// section decoded, and the rules FORMATS.md gives checked on each, and each one's
    /// LOD switches read.
    /// How many of the vertices that have triangles take a normal within 30 degrees
    /// of their triangles' (weighted by area), and of how many.
    fn agreeing(g: &Geometry, normals: impl Iterator<Item = [f32; 3]>) -> (u64, u64) {
        let mut sum = vec![[0f32; 3]; g.positions.len()];
        for t in g.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| g.positions[i as usize]);
            let n = cross(
                std::array::from_fn(|i| b[i] - a[i]),
                std::array::from_fn(|i| c[i] - a[i]),
            );
            for &i in t {
                (0..3).for_each(|k| sum[i as usize][k] += n[k]);
            }
        }
        let mut agree = 0;
        let mut of = 0;
        for (n, normal) in sum.iter().zip(normals) {
            if n.iter().all(|&x| x == 0.0) {
                continue;
            }
            of += 1;
            let cos: f32 = (0..3).map(|k| normalize(*n)[k] * normal[k]).sum();
            agree += u64::from(cos > 30f32.to_radians().cos());
        }
        (agree, of)
    }

    #[test]
    fn reads_every_mesh_palm_city_places() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(Path::new(&dir)).unwrap();
        let mut level = Level::new(&store, "Win32/levels/mainlevel/mainlevel").unwrap();
        let mut placed = Vec::new();
        let mut seen = HashSet::new();
        for z in level.sub_levels("levels/mainlevel/mainlevel").unwrap() {
            let zone = z.name.strip_prefix("levels/mainlevel/worldart_zs_");
            if !zone.is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())) {
                continue;
            }
            for m in level.zone(&z.name).unwrap().meshes {
                if seen.insert(m.partition) {
                    placed.push(m);
                }
            }
        }
        drop(level);

        let mut meshes = Meshes::new(&store).unwrap();
        let mut count: BTreeMap<&str, u64> = BTreeMap::new();
        let mut formats: BTreeMap<(u8, u8), u64> = BTreeMap::new();
        let mut broken: Vec<String> = Vec::new();
        let mut outliers: Vec<String> = Vec::new();
        let mut unsorted: Vec<String> = Vec::new();
        let (mut frames_agree, mut frames_of) = (0u64, 0u64);
        let (mut normals_agree, mut normals_of) = (0u64, 0u64);
        for m in &placed {
            let set = meshes.by_partition(&m.partition).unwrap();
            let materials = meshes.materials(&m.partition).unwrap();
            *count.entry("meshes").or_default() += 1;
            match meshes.switches(&m.partition) {
                Ok(s) if s == Switches::NEVER => {
                    *count.entry("without a lod group").or_default() += 1
                }
                Ok(s) => {
                    if !s.distances.is_sorted() {
                        unsorted.push(format!("{}: {:?}", m.name, s.distances));
                    }
                }
                Err(e) => broken.push(format!("{}: switches: {e}", m.name)),
            }
            for lod in &set.lods {
                *count.entry("lods").or_default() += 1;
                let data = meshes.chunk(lod).unwrap();
                if data.len() as u64 != lod.chunk_bytes().next_multiple_of(16) {
                    broken.push(format!("{}: chunk of {} bytes", lod.name, data.len()));
                }
                for s in &lod.sections {
                    *count.entry("sections").or_default() += 1;
                    for e in &s.elements {
                        *formats.entry((e.usage, e.format)).or_default() += 1;
                    }
                    let strides: u32 = s.strides.iter().map(|&w| u32::from(w)).sum();
                    if strides != u32::from(s.stride) {
                        broken.push(format!("{}: strides add to {strides}", lod.name));
                    }
                    let g = lod.section(s, &data).unwrap();
                    let shader = materials
                        .get(s.material as usize)
                        .and_then(|m| m.shader)
                        .and_then(|g| store.partition_name(&g));
                    if shader.is_some_and(crate::texture::shadow_only) {
                        *count.entry("sections only casting a shadow").or_default() += 1;
                    }
                    *count.entry("triangles").or_default() += u64::from(s.triangles);
                    *count.entry("vertices").or_default() += u64::from(s.vertices);
                    if g.uvs.is_some() {
                        *count.entry("sections with uvs").or_default() += 1;
                    }
                    if let Some(frames) = &g.frames {
                        let (agree, of) = agreeing(&g, frames.iter().map(|f| f.normal));
                        frames_agree += agree;
                        frames_of += of;
                        let unit =
                            |v: [f32; 3]| (v.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-3;
                        let across = |f: &Frame| {
                            (0..3)
                                .map(|i| f.normal[i] * f.tangent[i])
                                .sum::<f32>()
                                .abs()
                                < 1e-3
                        };
                        if !frames
                            .iter()
                            .all(|f| unit(f.normal) && unit(f.tangent) && across(f))
                        {
                            broken.push(format!(
                                "{}: {}: a frame is not orthonormal",
                                lod.name, s.name
                            ));
                        }
                    }
                    if let Some(normals) = &g.normals {
                        *count.entry("sections with normals alone").or_default() += 1;
                        let (agree, of) = agreeing(&g, normals.iter().copied());
                        normals_agree += agree;
                        normals_of += of;
                        let unit = |v: &[f32; 3]| {
                            (v.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 2e-3
                        };
                        if !normals.iter().all(unit) {
                            broken.push(format!("{}: {}: a normal is not unit", lod.name, s.name));
                        }
                    }
                    // The bounds are the positions' before they were stored: floats
                    // keep them exactly, halves round by up to |x| / 2048.
                    let slack = match s.element(POSITION).map(|e| e.format) {
                        Some(HALF4) => {
                            (0..3)
                                .map(|i| s.bounds.min[i].abs().max(s.bounds.max[i].abs()))
                                .fold(0.0, f32::max)
                                / 1024.0
                        }
                        _ => 0.0,
                    };
                    let outside = g
                        .positions
                        .iter()
                        .filter(|&&p| !s.bounds.contains(p, slack));
                    if outside.count() > 0 {
                        outliers.push(format!("{}: {}", lod.name, s.name));
                    }
                }
            }
        }
        eprintln!("{count:?}");
        eprintln!("elements (usage, format) {formats:x?}");
        eprintln!("normals within 30 degrees of their triangles': {frames_agree} of {frames_of}");
        eprintln!("normals alone, likewise: {normals_agree} of {normals_of}");
        for b in broken.iter().take(20) {
            eprintln!("{b}");
        }
        assert!(broken.is_empty(), "{} broken", broken.len());
        // Every placed mesh names a lod group whose distances only grow (2026-11-03;
        // none without one, or the count below would list it).
        assert!(unsorted.is_empty(), "{unsorted:#?}");
        // One section of one breakable prop has 15 used vertices up to 2 cm outside
        // its bounds, in each of its three LODs: the stored bounds, not the reading
        // (every other vertex, and the prop, are where they should be).
        assert_eq!(outliers.len(), 3, "{outliers:#?}");
        assert!(
            outliers
                .iter()
                .all(|o| o.contains("/prop_brk_abandoned_15_front_01_mesh_lod")),
            "{outliers:#?}"
        );
        // 2026-11-01: 28,463,755 of 30,542,539. The rest are mostly where a vertex
        // joins faces at an angle, its normal one the art chose rather than their
        // average.
        assert!(
            frames_agree as f64 >= 0.93 * frames_of as f64,
            "{frames_agree} of {frames_of}"
        );
        // 2026-11-16: 1,182,150 of 1,217,071 (193 the other way); never with a
        // frame. Cables (923,028 of 923,030) are flat ribbons whose normal is their
        // face's; on foliage it bends outward, 61 to 100% within 30 degrees by species.
        assert!(
            normals_agree as f64 >= 0.95 * normals_of as f64,
            "{normals_agree} of {normals_of}"
        );
        // Counted on the whole install, 2026-10-31: each mesh once, every LOD; with
        // what only the zones' connections name (the street lamps and more), 2026-12-05; with the pieces of what
        // breaks (`Zone::debris`), 2026-12-13.
        let count: Vec<(&str, u64)> = count.into_iter().collect();
        assert_eq!(
            count,
            [
                ("lods", 15_689),
                ("meshes", 6_328),
                ("sections", 57_281),
                // 2026-11-16: no other shader's name has "shadow" in it; all are
                // unnamed, with normals alone.
                ("sections only casting a shadow", 255),
                ("sections with normals alone", 1_650),
                ("sections with uvs", 37_692),
                ("triangles", 50_579_851),
                ("vertices", 52_194_755),
            ]
        );
    }

    /// A palm moved by the trees' wind packs its trunk's weights in its second
    /// colours' blue: the blend in its two low bits and the break weight in the two
    /// above, each all or nothing on the beach palm, whose broken top takes the break
    /// surface; a stump, unmoved, has no wind (`Material::tree_wind`).
    #[test]
    fn a_palm_in_the_wind_packs_its_trunks_weights_in_its_second_colours_blue() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let mut meshes = Meshes::new(&store).unwrap();
        let guid = |name: &str| {
            let data = store
                .entries()
                .unwrap()
                .read(store.ebx(name).unwrap().location)
                .unwrap();
            Partition::parse(&data).unwrap().header.guid
        };
        let palm =
            "worldassets_roboto/vegetation/tree_coconutpalm/tree_brk_coconutpalm_beach_01_mesh";
        let stump =
            "worldassets_roboto/vegetation/brk_tree_treestump_01/tree_brk_treestump_01_mesh";
        assert!(
            meshes
                .materials(&guid(palm))
                .unwrap()
                .iter()
                .all(|m| m.tree_wind)
        );
        assert!(
            !meshes
                .materials(&guid(stump))
                .unwrap()
                .iter()
                .any(|m| m.tree_wind)
        );
        let set = meshes.by_name(palm).unwrap();
        let lod = &set.lods[0];
        let chunk = meshes.chunk(lod).unwrap();
        let s = lod
            .sections
            .iter()
            .find(|s| s.name.contains("trunk"))
            .unwrap();
        let blues: Vec<u8> = lod
            .section(s, &chunk)
            .unwrap()
            .colours2
            .unwrap()
            .iter()
            .map(|c| c[2])
            .collect();
        for field in [0, 2] {
            let mut seen: Vec<u8> = blues.iter().map(|b| b >> field & 3).collect();
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen, [0, 3], "bits {field}");
        }
    }
}
