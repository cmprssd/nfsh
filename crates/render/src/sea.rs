//! The sea as the pass after the scene draws it (zone.wgsl, `sea_at`): Heat's plane
//! ([`frostbite::water::Sea`]) where its map and its mask say, coloured by its tint
//! texture and rippled by its normal map as strongly as its mask says.

use frostbite::water;

/// A scene's sea: its plane and map, its tint's, mask's and ripples' textures, and the shore's
/// waves' frames and foam (`TextureAsset` partitions; none: drawn without; the shore's
/// strips themselves are the scene's draws of [`crate::scene::Shading::Shore`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Sea {
    pub water: water::Sea,
    pub tint: Option<[u8; 16]>,
    pub ripples: Option<[u8; 16]>,
    pub mask: Option<[u8; 16]>,
    pub frames: Option<[u8; 16]>,
    pub foam: Option<[u8; 16]>,
}

/// The words before the map's in [`words`].
pub const HEADER: usize = 8;

/// The tint texture was made ([`words`]'s flags).
pub const HAS_TINT: u32 = 1;
/// The ripples' texture was made.
pub const HAS_RIPPLES: u32 = 2;
/// The shore's waves' frames were made (an array).
pub const HAS_FRAMES: u32 = 4;
/// The shore's foam was made.
pub const HAS_FOAM: u32 = 8;
/// The sea's mask was made.
pub const HAS_MASK: u32 = 16;

/// What zone.wgsl's `sea` reads: its height, its square's least x and z, one over a
/// cell's side and over the square's (as f32 bits), its cells to a side, its words a
/// row and `flags` ([`HAS_TINT`], [`HAS_RIPPLES`], [`HAS_FRAMES`], [`HAS_FOAM`],
/// [`HAS_MASK`]); then
/// the map's words. No sea: a header of no cells, which the shader draws nothing for.
pub fn words(sea: Option<&water::Sea>, flags: u32) -> Vec<u32> {
    let Some(s) = sea else {
        return vec![0; HEADER];
    };
    let [x0, z0] = s.corner();
    let header = [
        s.height.to_bits(),
        x0.to_bits(),
        z0.to_bits(),
        (s.side as f32 / s.size).to_bits(),
        (1.0 / s.size).to_bits(),
        s.side,
        s.stride,
        flags,
    ];
    let mut w = Vec::with_capacity(HEADER + s.bits.len());
    w.extend_from_slice(&header);
    w.extend_from_slice(&s.bits);
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_places_the_map_and_no_sea_has_no_cells() {
        let s = water::Sea::new(62.0, [0.0, 0.0], 16_384.0, 64, 2, vec![7; 128]).unwrap();
        let w = words(Some(&s), HAS_TINT);
        assert_eq!(w.len(), HEADER + 128);
        assert_eq!(f32::from_bits(w[0]), 62.0);
        assert_eq!([f32::from_bits(w[1]), f32::from_bits(w[2])], [-8192.0; 2]);
        assert_eq!(f32::from_bits(w[3]), 64.0 / 16_384.0);
        assert_eq!(&w[5..8], &[64, 2, HAS_TINT]);
        assert_eq!(w[HEADER], 7);
        let none = words(None, 0);
        assert_eq!(none.len(), HEADER);
        assert_eq!(none[5], 0);
    }
}
