//! Palm City's sea: the one `WaterSurfaceEntityData` of `levels/mainlevel/world_water`, a
//! level plane drawn where its visibility map says (docs/FORMATS.md, "The sea"); the same
//! layer places the shore's breaking waves, `slm_*` meshes of [`SHORE_SHADER`]
//! (docs/FORMATS.md, "The shore's waves").

use crate::ebx::{Partition, Value};
use crate::level::{elements, field, transform};
use crate::store::Store;
use crate::{Error, Result};

/// The layer that places the sea.
pub const WORLD_WATER: &str = "levels/mainlevel/world_water";
/// The sea's colour over the world, on the same square as its visibility map
/// (`water_ocean`'s tint mask, BC1 sRGB).
pub const TINT: &str = "shaders/procedural/robotoocean/ocean_masks_tint";
/// The sea's masks over the same square (its `MaskTexture`, 1024², 8-bit RGBA sRGB):
/// red where the sea is drawn (`MaskVisibilityChannel`), blue the waves' amplitude
/// (`MaskAmplitudeScaleChannel`), green a region the program's vertex shader uses.
pub const MASK: &str = "shaders/procedural/robotoocean/ocean_masks_global";
/// The sea's ripples, a tiling normal map (`water_ocean`'s, BC7).
pub const RIPPLES: &str = "shaders/generictextures/ut_oceanwater_n";

/// The shader of the shoreline meshes (`slm_*`) the sea's layer places: strips along
/// the beaches where the waves break, drawn over the sea (docs/FORMATS.md, "The
/// shore's waves").
pub const SHORE_SHADER: &str = "shaders/procedural/robotoocean/ws_crashingwaves";
/// The breaking waves' frames: a texture array of 64 (128 × 256, BC7), each a normal
/// in red and green, the water's cover in blue and the foam's reach in alpha.
pub const SHORE_FRAMES: &str = "shaders/procedural/ocean/beach_animation/beach_ta";
/// The foam's pattern over a strip's segment (2048², BC7), as the shader binds it.
pub const SHORE_FOAM: &str = "worldassets_roboto/common_textures/water/water_oceanfoam";

/// The sea's plane and where it is drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Sea {
    /// Its height in metres (the transform's origin's y).
    pub height: f32,
    /// The square it covers, centred on its origin: its centre (x, z) and side in
    /// metres (the transform's x scale). Settled against the level's ground heights:
    /// no square of ground above the sea is marked water this way, and hundreds are
    /// with the square starting at the origin or its rows turned.
    pub centre: [f32; 2],
    pub size: f32,
    /// The finest visibility map's cells to a side, rows along +z from the square's
    /// least z, columns along +x; a set bit is water.
    pub side: u32,
    /// Its words a row; bit `c % 32` of word `row * stride + c / 32` is column `c`.
    pub stride: u32,
    pub bits: Vec<u32>,
}

impl Sea {
    /// Reads the first `WaterSurfaceEntityData` of `p`.
    pub fn from_partition(p: &Partition) -> Result<Self> {
        let entity = p
            .instances
            .iter()
            .map(|i| p.object(i))
            .find(|o| p.type_name(o.type_index) == "WaterSurfaceEntityData")
            .ok_or_else(|| Error(format!("{}: no WaterSurfaceEntityData", p.name)))?;
        let t = transform(p, field(p, entity, "Transform")?)?;
        let uint = |o, name: &str| match field(p, o, name)? {
            Some(Value::UInt(v)) => u32::try_from(v).map_err(|_| Error(format!("{name} {v}"))),
            Some(Value::Int(v)) => u32::try_from(v).map_err(|_| Error(format!("{name} {v}"))),
            other => Err(Error(format!("{}: {name} is {other:?}", p.name))),
        };
        // The finest map: the one with the most cells.
        let mut finest = None;
        for m in elements(p, entity, "VisibilityMap")? {
            let Value::Struct(m) = m else {
                return Err(Error(format!("{}: a visibility map is {m:?}", p.name)));
            };
            let side = uint(m, "Size")?;
            if finest.is_none_or(|(s, _)| side > s) {
                finest = Some((side, m));
            }
        }
        let Some((side, m)) = finest else {
            return Err(Error(format!("{}: the sea has no visibility map", p.name)));
        };
        let bits = elements(p, m, "Bitmap")?
            .into_iter()
            .map(|v| match v {
                Value::UInt(v) => u32::try_from(v).map_err(|_| Error(format!("bitmap {v}"))),
                other => Err(Error(format!("{}: a bitmap word is {other:?}", p.name))),
            })
            .collect::<Result<Vec<_>>>()?;
        Self::new(
            t.trans[1],
            [t.trans[0], t.trans[2]],
            t.right[0],
            side,
            uint(m, "Stride")?,
            bits,
        )
    }

    /// Checks the map's words fill its rows.
    pub fn new(
        height: f32,
        centre: [f32; 2],
        size: f32,
        side: u32,
        stride: u32,
        bits: Vec<u32>,
    ) -> Result<Self> {
        if side == 0 || stride < side.div_ceil(32) || bits.len() != (side * stride) as usize {
            return Err(Error(format!(
                "sea: {} words for {side} cells a side, {stride} a row",
                bits.len()
            )));
        }
        if !(size > 0.0 && height.is_finite() && centre.iter().all(|c| c.is_finite())) {
            return Err(Error(format!("sea: size {size}, height {height}")));
        }
        Ok(Self {
            height,
            centre,
            size,
            side,
            stride,
            bits,
        })
    }

    /// Reads Palm City's sea from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let asset = store
            .ebx(WORLD_WATER)
            .ok_or_else(|| Error(format!("{WORLD_WATER}: not in the store")))?;
        let data = store.entries()?.read(asset.location)?;
        let p = Partition::parse(&data)?;
        Self::from_partition(&p).map_err(|e| Error(format!("{WORLD_WATER}: {e}")))
    }

    /// The square's least corner (x, z).
    pub fn corner(&self) -> [f32; 2] {
        self.centre.map(|c| c - self.size / 2.0)
    }

    /// Whether the sea is drawn over the point (x, z): outside the square, never.
    pub fn is_water(&self, x: f32, z: f32) -> bool {
        let [x0, z0] = self.corner();
        let cell = self.size / self.side as f32;
        let (c, r) = (((x - x0) / cell).floor(), ((z - z0) / cell).floor());
        let n = self.side as f32;
        if !(c >= 0.0 && r >= 0.0 && c < n && r < n) {
            return false;
        }
        let (c, r) = (c as u32, r as u32);
        self.bits[(r * self.stride + c / 32) as usize] >> (c % 32) & 1 == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 64-cell square of 4 m cells centred on (100, -50): row 2's column 33 is
    /// water, and the whole of row 0.
    fn sea() -> Sea {
        let mut bits = vec![0u32; 64 * 2];
        bits[0] = u32::MAX;
        bits[1] = u32::MAX;
        bits[2 * 2 + 1] = 1 << 1;
        Sea::new(62.0, [100.0, -50.0], 256.0, 64, 2, bits).unwrap()
    }

    #[test]
    fn a_cell_is_read_by_its_row_along_z_and_column_along_x() {
        let s = sea();
        // Column 33 spans x from -28 + 132 = 104 to 108; row 2, z from -178 + 8.
        assert!(s.is_water(105.0, -169.0));
        assert!(!s.is_water(101.0, -169.0));
        assert!(!s.is_water(105.0, -173.0));
        // Row 0 is the least z.
        assert!(s.is_water(-27.9, -177.9));
        assert!(s.is_water(227.9, -174.1));
        assert!(!s.is_water(0.0, -173.9));
    }

    #[test]
    fn outside_the_square_is_never_water() {
        let s = sea();
        assert!(!s.is_water(-28.1, -177.0));
        assert!(!s.is_water(228.1, -177.0));
        assert!(!s.is_water(0.0, -178.1));
        assert!(!s.is_water(f32::NAN, -177.0));
    }

    #[test]
    fn a_map_whose_words_dont_fill_its_rows_is_refused() {
        assert!(Sea::new(0.0, [0.0; 2], 1.0, 64, 2, vec![0; 127]).is_err());
        assert!(Sea::new(0.0, [0.0; 2], 1.0, 64, 1, vec![0; 64]).is_err());
        assert!(Sea::new(0.0, [0.0; 2], 0.0, 64, 2, vec![0; 128]).is_err());
        assert!(Sea::new(0.0, [0.0; 2], 1.0, 0, 0, vec![]).is_err());
    }
}
