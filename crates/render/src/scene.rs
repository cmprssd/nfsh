//! A zone made ready to draw, on the CPU: every LOD of every placed mesh packed into
//! one vertex and one index buffer, its placements into one instance buffer (each
//! with when its mesh's LODs take over), and one instanced draw per section, with the
//! section's LOD, colour texture and how it is shaded.

use std::collections::{BTreeMap, HashMap};

use frostbite::level::{Debris, Meets, Mesh, Transform, Zone};
use frostbite::mesh::{Geometry, Meshes, StoredChunk, Switches};
use frostbite::store::{Entries, Store};
use frostbite::terrain::{Ground, GroundMap};
use frostbite::texture::Material;

/// A placement's transform as the vertex shader reads it: right, up and forward,
/// each followed by one coordinate of the translation.
pub type Instance = [f32; 12];

/// One texture coordinate per vertex.
pub type Uvs = Vec<[f32; 2]>;

/// One instanced indexed draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Draw {
    pub first_index: u32,
    pub index_count: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
    pub instance_count: u32,
    /// Which of its mesh's LODs it is part of: drawn only for the placements that
    /// choose it ([`crate::cull::choose`]). 0 for the ground.
    pub lod: u8,
    /// Index into [`Scene::textures`]; `None` draws plain grey.
    pub texture: Option<u32>,
    /// Asphalt's other textures ([`ASPHALT_LAYERS`]), likewise.
    pub layers: [Option<u32>; 6],
    /// The normal map, likewise; `None` draws the mesh's own normals.
    pub normal_map: Option<u32>,
    pub shading: Shading,
    /// Whether the shading's colour is a car's paint ([`place_again`]).
    pub painted: bool,
}

/// How a draw's colour comes from its texture (see `docs/DECISIONS.md`, "Road
/// materials").
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Shading {
    /// The texture's colour.
    #[default]
    Colour,
    /// The texture's colour; pixels whose alpha is under a half are not drawn
    /// (leaves).
    Cutout,
    /// A far tree or bush (`veg_ss_vista_lodfade_ao_vertex`): the texture is its
    /// `_CA`, its colour and alpha, cut out where the alpha is under 0.665, and
    /// its normal map its `_NT`, red, green and blue the normal along the frame,
    /// mirrored across the surface where it is seen from behind (see
    /// `docs/FORMATS.md`, "Far vegetation").
    Vista,
    /// A vista structure's far LOD ([`VISTA_STRUCTURES`]: a bridge's, a gate's): the
    /// texture is its `_CA`, its colour as it stands, cut out where the alpha is under
    /// a half, and its normal map its `_NS`, red and green the normal along the frame,
    /// z made up as 1 − xy (see `docs/FORMATS.md`, "Vista structures").
    Structure,
    /// A surface of two colour layers ([`TWO_LAYER`]: the speedway jump's metal
    /// blocks): the texture is its `foregroundBasecolor`, at the first coordinates,
    /// over the first of [`Draw::layers`], its `backgroundBasecolor`, at the second,
    /// by the foreground's alpha; its normal map its `backgroundNormal`, at the
    /// background's coordinates, z made up as 1 − xy (see `docs/FORMATS.md`,
    /// "Two-layer surfaces").
    TwoLayer(TwoLayer),
    /// The texture's red channel as a grey, times `tint`: a road's asphalt when its
    /// layers are not all there.
    Grey { tint: [f32; 3] },
    /// One colour, linear RGB, no texture: a car's paint, calipers, rims and light
    /// glass ([`car_look`]).
    Solid { colour: [f32; 3] },
    /// One colour, linear RGB, no texture: a world surface of [`TINT_ONLY`] (barrier
    /// poles, ceiling lights, tube lights' bezels), its material's `BaseColor`, which
    /// its program writes as the colour and nothing else ([`tint_only`]).
    Tint { colour: [f32; 3] },
    /// A car's paint, linear RGB, under its livery: the texture's colour over it as
    /// much as its alpha says, read at the third texture coordinates ([`car_look`]).
    /// Where the vertex colour's red (the program's selector) is under 0.99 the
    /// paint gives way to a trim swatch: cell ⌊red × `swatches`⌋ of the atlas in
    /// [`Draw::layers`]' first slot ([`CAR_TRIM_SWATCHES`]), its cells in a square,
    /// read at its centre; `swatches` 0 for none. `row` is the paint's type, the
    /// row that picks how metal its flakes are (FORMATS "Car materials"). With
    /// `flakes`, the flakes' normals are the section's normal map, the first layer
    /// of [`CAR_PAINT_FLAKES`], read at the second texture coordinates (carried as
    /// the third).
    Livery {
        paint: [f32; 3],
        swatches: f32,
        row: f32,
        flakes: bool,
    },
    /// A car's trim (`cs_pbr_opaque_max` and the like), as its program reads its
    /// swatches: the texture's colour ([`CAR_SWATCHES`]) times 0.6 is its base colour,
    /// and the metal map in [`Draw::layers`]' first slot ([`CAR_SWATCH_METAL`]), read
    /// at the same coordinates, its metalness (red) and smoothness (green). A metal
    /// gives back no diffuse light but reflects the sky at its base colour; the rest
    /// diffuses its base colour and reflects 4% (see `docs/FORMATS.md`, "Car
    /// materials").
    Swatch,
    /// A car's tyres (`cs_pbr_tire_max`), as their program draws a clean tyre:
    /// `colour` (linear) is the base colour, no metal, and the texture, its metal map
    /// ([`CAR_TYRE_METAL`], at the second texture coordinates), gives the smoothness
    /// (green) and the reflectance (red, 0.5 of it as the program writes it: F0 =
    /// 0.16 × (red / 2)², 4% at 1); its normal map ([`CAR_TYRE_NORMAL`]) bends it;
    /// see `docs/FORMATS.md`, "Car materials".
    Tyre { colour: [f32; 3] },
    /// A road's asphalt, the texture its clean layer's diffuse.
    Asphalt(Asphalt),
    /// The ground: the vertex colour (sRGB-encoded), with [`Scene::detail`]'s layers
    /// over it as detail, each weighted by the vertex's weight for it (packed in its
    /// texture coordinates' bytes).
    Ground,
    /// The far ground ([`add_far_ground`]): as [`Shading::Ground`] with no detail layers,
    /// never solid, and sunk out of sight near the eye by its vertex shader.
    FarGround,
    /// Blended over what is drawn under it, after everything opaque: the opacity is
    /// the texture's blue and alpha weighted by `select`, times `opacity` and the vertex
    /// colour's red; the colour is the texture's red times `colour`, or else times
    /// the vertex colour (road lines, white or yellow).
    Decal {
        select: [f32; 2],
        opacity: f32,
        colour: Option<[f32; 3]>,
        wet: DecalWet,
    },
    /// The texture's colour, at coordinates moved as its normal map's blue, a
    /// height, says the surface stands out (manholes, the grass of planters and plots).
    Parallax(Parallax),
    /// The texture's colour, giving way to the ground's near it
    /// (`verge_basergb_n_smd_terrainblend_vertex`: the coastal rocks' skirts), as its
    /// program blends them: where the vertex colour's red is 1, the ground's colour and
    /// normal ([`Scene::ground_map`]) show from the ground up to the normal map's blue
    /// in metres above it, the mesh's own over that; where it is 0, the mesh's own (see
    /// `docs/FORMATS.md`, "A verge's blend into the ground").
    TerrainBlend,
    /// The texture's colour on a surface whose program lays Heat's water over it
    /// ([`paved`]): a pavement, its height its normal map's blue, or a road's far LOD
    /// (`far`), its height its texture's alpha squared (see `docs/FORMATS.md`,
    /// "Water on the roads").
    Paved { far: bool },
    /// A tree's trunk ([`TRUNK`]), as its program draws it: the texture overlaid by
    /// [`Trunk::tint`]; with [`Trunk::blend`] its tiling layer (the first two of
    /// [`Draw::layers`], `Diffuse_Tiling` and `Normal_Tiling`) over it by the vertex's
    /// blend, and with [`Trunk::broken`] the break surface (the next two,
    /// [`TRUNK_BREAK`]) over that by ⌊u⌋ times its break weight; both weights are the
    /// second vertex colour's ([`Trunk::packed`]; see `docs/FORMATS.md`, "Tree
    /// trunks").
    Trunk(Trunk),
    /// A car's window (`cs_pbr_glass_max`), blended over what is behind it after
    /// everything opaque, as its program draws clean glass: what is behind shows
    /// through by (1 − F) × the vertex colour's green × `tint` (the car's
    /// `Ext_WindowTint`), F = (1 − n·v)⁵, and the glass adds the sky and sun it
    /// reflects (see `docs/FORMATS.md`, "Car materials").
    Glass { tint: f32 },
    /// The texture's colour, lit, blended over what is behind it by the texture's
    /// alpha, after everything opaque: the police helicopter's rotor blurs
    /// (`hs_pbr_rotor_max`), squares whose alpha makes them see-through discs.
    Blend,
    /// The shore's breaking waves ([`frostbite::water::SHORE_SHADER`], the `slm_*`
    /// strips along the beaches): drawn after the pass after the scene, over the sea,
    /// from the sea's frames, foam and tint ([`crate::sea::Sea`]), by the segment's
    /// texture coordinates and the vertex colour's red as its phase; no texture of its
    /// own (see `docs/FORMATS.md`, "The shore's waves").
    Shore,
    /// A police car's light bulbs (`cs_pbr_coplight_max`): the texture's colour, lit,
    /// and glowing as its program says, each vertex colour channel (r, g, b, a) the
    /// share of its colour in [`CopLight::colours`] at `strength` (cd/m²) times its
    /// level in `lights` (the game's `EXT_CopLights`; all 0, dark).
    CopLight(CopLight),
    /// A road's cat's eyes (`wstroads/cateyes_retroreflective_tintd_opacity`: two
    /// crossed cards over each stud), blended over the road after everything opaque as
    /// their programs draw them (see `docs/FORMATS.md`, "Cat's eyes"): the texture is
    /// their `SMD`, whose blue times the vertex colour is their colour, and the first
    /// of [`Draw::layers`] their `Normal`, whose alpha covers. They show past a
    /// distance the vertex alpha sets (80 m at 0, 50 at 1) and fade in from the eye,
    /// unless that alpha is 1; and glint, added to their light, out to 150 m, at
    /// `switch` (cd/m², `retroReflectiveSwitch`) times the time's
    /// [`frostbite::lighting::Lighting::retro_reflect`] (0 by day). Never solid.
    CatEye { switch: f32 },
    /// A freeway sign's panel ([`LETTERED`]) with its words, arrows and shields over it,
    /// from an atlas (its `EmissiveColor`, the first of [`Draw::layers`]) at the mesh's
    /// second coordinates; the second layer the `SMD` where [`Lettered::masked`] (see
    /// `docs/FORMATS.md`, "Lettered signs").
    Lettered(Lettered),
}

/// [`Shading::CopLight`]'s colours and levels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CopLight {
    /// Linear RGB, by vertex colour channel: the shader's `Color3`, `Color4` (red),
    /// `Color1`, `Color2` (blue).
    pub colours: [[f32; 3]; 4],
    /// The shader's `EmissiveStrenght`, cd/m² at level 1.
    pub strength: f32,
    pub lights: [f32; 4],
}

impl CopLight {
    /// The four channels' glow: each colour with its luminance (cd/m²) in `w`.
    pub fn glow(&self) -> [[f32; 4]; 4] {
        std::array::from_fn(|k| {
            let [r, g, b] = self.colours[k];
            [r, g, b, self.strength * self.lights[k].max(0.0)]
        })
    }
}

/// How `rd_dcl_base_parallax` and `…_noopacity` move a surface's coordinates (see
/// `docs/FORMATS.md`, "Parallax"): along the eye's direction in the surface's frame,
/// stepping down from the top until the step falls under the height its normal map's
/// blue gives (`ParallaxNH`, the same texture as its `Normal`). Each value is its
/// material's, or else its shader's default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parallax {
    /// How far the coordinates may move: a tenth of this over the eye's slope from
    /// the surface (`Parallax_Height`).
    pub height: f32,
    /// How many steps, seen face on and then edge on (`Parallax_Min`, `…_Max`).
    pub steps: [f32; 2],
    /// The blue that lies on the surface (`Parallax_NeutralHeight`).
    pub neutral: f32,
    /// What the colour is multiplied by (`Tint`, linear).
    pub tint: [f32; 3],
    /// How `rd_dcl_base_parallax` blends it over what is under it; `None` for
    /// `…_noopacity`, which draws it opaque.
    pub cover: Option<Cover>,
}

/// The road decals' colour of standing water, their shaders' default (`WaterColor`).
pub const WATER_COLOUR: [f32; 3] = [0.143, 0.134, 0.118];

/// What a road decal ([`Shading::Decal`]) is under the road's water (see
/// `docs/FORMATS.md`, "Water on the roads").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecalWet {
    /// The colour a puddle hides it under (`WaterColor`); `None` for the shaders
    /// without one, whose paint shows through.
    pub pool: Option<[f32; 3]>,
    /// What its texture's green is multiplied by for its own smoothness (`Smoothness`)…
    pub smoothness: f32,
    /// …where its normal map's blue is over this, 0 elsewhere (`SmoothTreshold`).
    pub threshold: f32,
}

impl Default for DecalWet {
    fn default() -> Self {
        Self {
            pool: None,
            smoothness: 1.0,
            threshold: 0.0,
        }
    }
}

/// `WaterColor` of material `m`, or its shader's default.
fn water_colour(m: &Material) -> [f32; 3] {
    m.vector("WaterColor")
        .map_or(WATER_COLOUR, |v| [v[0], v[1], v[2]])
}

/// A [`Parallax`] surface's coverage, as `rd_dcl_base_parallax`'s programs blend it:
/// the colour's alpha and its `SMD`'s blue weighed by `select` (`alphaSelector`'s x
/// and y), times `opacity` (`Opacity`). With `select`'s y not 0, the `SMD` is the
/// first of [`Draw::layers`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cover {
    pub select: [f32; 2],
    pub opacity: f32,
    /// The colour a puddle hides it under (`WaterColor`).
    pub pool: [f32; 3],
}

impl Parallax {
    /// The parallax of material `m` under the shader named `shader`, with the
    /// shaders' defaults for what it doesn't set.
    pub fn of(shader: &str, m: &Material) -> Self {
        let x = |name: &str, default: f32| m.vector(name).map_or(default, |v| v[0]);
        let tint = m.vector("Tint").unwrap_or([1.0; 4]);
        let cover = (!shader.ends_with("_noopacity")).then(|| {
            let s = m.vector("alphaSelector").unwrap_or([1.0, 0.0, 0.0, 0.0]);
            Cover {
                select: [s[0], s[1]],
                opacity: x("Opacity", 1.0),
                pool: water_colour(m),
            }
        });
        Self {
            height: x("Parallax_Height", 0.2),
            steps: [x("Parallax_Min", 16.0), x("Parallax_Max", 32.0)],
            neutral: x("Parallax_NeutralHeight", 0.5),
            tint: [tint[0], tint[1], tint[2]],
            cover,
        }
    }

    /// Whether its coverage reads the `SMD`'s blue.
    pub fn reads_smd(&self) -> bool {
        self.cover.is_some_and(|c| c.select[1] != 0.0)
    }
}

/// The shader of tree trunks whose program nfsh reads ([`Shading::Trunk`]).
pub const TRUNK: &str = "shaders/world/vegetation/veg_ss_trunk_ao_vertex";

/// How [`TRUNK`]'s program colours and bends a trunk (see `docs/FORMATS.md`, "Tree
/// trunks"). Each value is its material's, or else its shader's default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trunk {
    /// What the colour is overlaid by (`ColorTint`; a half leaves it as it is).
    pub tint: [f32; 3],
    /// Whether the tiling layer is blended in (`UseTextureBlending`, with both its
    /// textures named).
    pub blend: bool,
    /// The tiling layer's coordinates, times the first (`uvTilingMultiplier`)…
    pub tiling: [f32; 2],
    /// …and those of the fine relief its normal map adds to both layers
    /// (`detailUvMultiplier`)…
    pub detail_tiling: [f32; 2],
    /// …how much of each layer's own relief is kept (`normalMultiplier`) and how much
    /// of the fine relief is added (`detailMultiplier`).
    pub relief: [f32; 2],
    /// Whether the weights are packed in the vertex colour's blue (its mesh moved by
    /// the trees' wind, [`Material::tree_wind`]): the blend its two low bits, the break
    /// weight the two above, each out of 3; else the colour's blue and green
    /// ([`Trunk::weights`]).
    pub packed: bool,
    /// Whether the break surface is mixed in (`brk_UseBreakageBlending`, with both its
    /// textures)…
    pub broken: bool,
    /// …at the coordinates times this (`brk_breakUvMutiplier`)…
    pub break_tiling: [f32; 2],
    /// …overlaid by this (`brk_BreakSurfaceColor`).
    pub break_tint: [f32; 3],
}

/// The break surface's colour and normal map, which [`TRUNK`]'s parameter block binds
/// itself (no material names them).
pub const TRUNK_BREAK: [&str; 2] = [
    "worldassets_roboto/vegetation/textures/tree_breaksurface_c",
    "worldassets_roboto/vegetation/textures/tree_breaksurface_ns",
];

/// The textures shaders bind themselves where a material names none, looked up once
/// per store: asphalt's noise ([`ASPHALT_NOISE`]) and the trunks' break surface
/// ([`TRUNK_BREAK`]). The default has none.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ShaderTextures {
    pub noise: Option<[u8; 16]>,
    pub trunk_break: [Option<[u8; 16]>; 2],
}

impl ShaderTextures {
    pub fn of(store: &frostbite::store::Store) -> Self {
        Self {
            noise: texture_partition(store, ASPHALT_NOISE),
            trunk_break: TRUNK_BREAK.map(|name| texture_partition(store, name)),
        }
    }
}

impl Trunk {
    /// The trunk of material `m`, with the shader's defaults for what it doesn't set.
    pub fn of(m: &Material) -> Self {
        let xy = |name: &str, default: [f32; 2]| m.vector(name).map_or(default, |v| [v[0], v[1]]);
        let x = |name: &str, default: f32| m.vector(name).map_or(default, |v| v[0]);
        let tint = m
            .vector("ColorTint")
            .map_or([0.5; 3], |v| [v[0], v[1], v[2]]);
        Self {
            tint,
            blend: m.bool("UseTextureBlending")
                && m.texture("Diffuse_Tiling").is_some()
                && m.texture("Normal_Tiling").is_some(),
            tiling: xy("uvTilingMultiplier", [1.0, 1.0]),
            detail_tiling: xy("detailUvMultiplier", [3.0, 3.0]),
            relief: [x("normalMultiplier", 1.0), x("detailMultiplier", 0.5)],
            packed: m.tree_wind,
            broken: m.bool("brk_UseBreakageBlending"),
            break_tiling: xy("brk_breakUvMutiplier", [1.0, 1.0]),
            break_tint: m
                .vector("brk_BreakSurfaceColor")
                .map_or([BREAK_TINT; 3], |v| [v[0], v[1], v[2]]),
        }
    }

    /// Its weights at each of `g`'s vertices, as its vertex program hands them on: the
    /// break weight in green, the blend in blue. They are the second vertex colours; a
    /// mesh with one has them in that one, unless its wind's vertex program, which then
    /// hands on none (zeros). Packed ([`Trunk::packed`]), they are unpacked here, per
    /// vertex as that program does: the bits of colours between vertices mean nothing.
    pub fn weights(&self, g: &Geometry) -> Option<Vec<[u8; 4]>> {
        let colours = match (&g.colours2, &g.colours) {
            (Some(c), _) => c,
            (None, Some(c)) if !self.packed => c,
            _ => return None,
        };
        if !self.packed {
            return Some(colours.clone());
        }
        // Each two bits out of 3 is that many 85ths.
        let unpack = |[r, _, b, a]: [u8; 4]| [r, (b >> 2 & 3) * 85, (b & 3) * 85, a];
        Some(colours.iter().map(|&c| unpack(c)).collect())
    }
}

/// `brk_BreakSurfaceColor`'s default, a grey that leaves the colour about as it is.
const BREAK_TINT: f32 = 0.502_886_5;

/// The shader of the structures' far LODs whose program nfsh reads
/// ([`Shading::Structure`]).
pub const VISTA_STRUCTURES: &str = "shaders/world/vista/vista_structures_alpha";

/// The shader of world surfaces of two colour layers whose program nfsh reads
/// ([`Shading::TwoLayer`]).
pub const TWO_LAYER: &str = "shaders/world/generic/generic_2basecolor_2uv_tint";

/// How [`TWO_LAYER`]'s program mixes its two layers (see `docs/FORMATS.md`,
/// "Two-layer surfaces"). Each value is its material's, or else its shader's default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TwoLayer {
    /// What the foreground's colour is multiplied by (`foregroundTintColor`)…
    pub foreground: [f32; 3],
    /// …and the background's, where its alpha is 1 (`backgroundTintColor01`) and
    /// where it is 0 (`backgroundTintColor02`), mixed between by it.
    pub background: [[f32; 3]; 2],
    /// What the foreground's alpha is multiplied by to weigh it over the background
    /// (`foregroundTransparency`).
    pub opacity: f32,
    /// The background's coordinates, times this (`Tiling`).
    pub tiling: f32,
}

impl TwoLayer {
    /// The layers of material `m`, with the shader's defaults for what it doesn't set.
    pub fn of(m: &Material) -> Self {
        let rgb = |name: &str| m.vector(name).map_or([1.0; 3], |v| [v[0], v[1], v[2]]);
        let x = |name: &str| m.vector(name).map_or(1.0, |v| v[0]);
        Self {
            foreground: rgb("foregroundTintColor"),
            background: [rgb("backgroundTintColor01"), rgb("backgroundTintColor02")],
            opacity: x("foregroundTransparency"),
            tiling: x("Tiling"),
        }
    }
}

/// The shader of the freeway signs' lettered panels ([`Shading::Lettered`]).
pub const LETTERED: &str = "shaders/world/signs/sgn_emissive_2uv_retroreflective";

/// How [`LETTERED`]'s program draws a panel and its lettering (see `docs/FORMATS.md`,
/// "Lettered signs"). Each value is its material's, or else its shader's default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lettered {
    /// What the panel's colour is multiplied by (`colorTint`)…
    pub tint: [f32; 3],
    /// …as much as the `SMD`'s blue says (`useMask`), else all of it.
    pub masked: bool,
    /// The panel's coordinates, times this (`UV0Tiling`).
    pub tiling: [f32; 2],
    /// What the letters' studs give off, in cd/m² (`EmissiveIntensity`).
    pub studs: f32,
    /// What the letters give off from afar, in cd/m² (`retroRefIntensity_2` times
    /// `retroReflectiveSwitch`)…
    pub far: f32,
    /// …fading out by the square of the distance between these, in metres
    /// (`startFade`, `endFade`).
    pub fade: [f32; 2],
}

impl Lettered {
    /// The panel of material `m`, with the shader's defaults for what it doesn't set.
    pub fn of(m: &Material) -> Self {
        let x = |name: &str, default: f32| m.vector(name).map_or(default, |v| v[0]);
        Self {
            tint: m
                .vector("colorTint")
                .map_or([1.0; 3], |v| [v[0], v[1], v[2]]),
            masked: m.bool("useMask"),
            tiling: m.vector("UV0Tiling").map_or([1.0; 2], |v| [v[0], v[1]]),
            studs: x("EmissiveIntensity", 150.0),
            far: x("retroRefIntensity_2", 1000.0) * x("retroReflectiveSwitch", 1.0),
            fade: [x("startFade", 30.0), x("endFade", 370.0)],
        }
    }
}

/// The shader of world surfaces coloured by their material alone ([`Shading::Tint`]).
pub const TINT_ONLY: &str = "shaders/world/generic/generic_tintonly";

/// How material `m` of `shader` is drawn when its shader is [`TINT_ONLY`]: in its
/// `BaseColor`, else the shader's default, a half grey (see `docs/FORMATS.md`,
/// "Tint-only surfaces").
pub fn tint_only(shader: &str, m: &Material) -> Option<Shading> {
    (shader == TINT_ONLY).then(|| Shading::Tint {
        colour: m
            .vector("BaseColor")
            .map_or([0.5; 3], |v| [v[0], v[1], v[2]]),
    })
}

/// A road's asphalt (see `docs/FORMATS.md`, "Road materials"): a clean and a
/// damaged layer, each a grey (its diffuse's red, as it stands) tinted and tiled,
/// blended by the road's mask; five detail colours laid over them; the wheel paths
/// tinted. Each value is its material's, or else its shader's default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Asphalt {
    /// The clean layer's, then the damaged one's (`Tarmac_Tint_FG`, `…_BG`).
    pub tint: [[f32; 3]; 2],
    /// Likewise, times the first texture coordinates (`Tarmac_Tiling_FG`, `…_BG`).
    pub tiling: [[f32; 2]; 2],
    /// Where the damaged layer's height times the mask's red falls under the offset,
    /// the damaged layer shows, sharper as the contrast rises
    /// (`Tarmac_Blend_Offset`, `…_Contrast`).
    pub blend: [f32; 2],
    /// Likewise for the wheel paths, the mask's blue (`RoadTire_Blend_Offset`,
    /// `…_Contrast`)…
    pub tyre: [f32; 2],
    /// …which take this tint (`RoadTire_Tint_Color`, 0.5 leaving them as they are).
    pub tyre_tint: [f32; 3],
    /// Added to both blends (`VertexColor_Blend_Offset`).
    pub bias: f32,
    /// `detailColor1` to `5`, each laid over the colour (an overlay, 0.5 leaving it
    /// as it is) as much as the layers' diffuse blue and the noise say.
    pub detail: [[f32; 3]; 5],
    /// Where the road gives way to the ground under it; `None` for a road drawn to
    /// its edges.
    pub edge: Option<Edge>,
    /// Where dirt lies over it ([`WETNESS`] only); `None` for none.
    pub dirt: Option<Dirt>,
}

/// The shader of the asphalt that lays a dirt layer over the road ([`Dirt`]) where
/// `rd_drv_blendwithterrain` gives way to the ground.
pub const WETNESS: &str = "shaders/world/roads/rd_drv_basesurface_wetness";

/// The dirt [`WETNESS`]' programs lay over a road (see `docs/FORMATS.md`, "Asphalt"):
/// `Dirt_BG_Diffuse`'s colour times `tint`, at the first texture coordinates times
/// `tiling`, where the mask's green times the layers' height, less the dirt's height
/// (`Dirt_BG_Normal`'s blue) off the road, falls under the offset, unless the vertex
/// colour's red keeps the road; its normal map bends the normal as much.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dirt {
    /// `Dirt_Tint_BG`.
    pub tint: [f32; 3],
    /// `Dirt_Tiling_BG`.
    pub tiling: [f32; 2],
    /// `Dirt_Height_Offset`, `…_Contrast`, then `…_Paint_Boost`, which takes from the
    /// mask's green.
    pub height: [f32; 3],
}

/// Where a road gives way to the ground (`rd_drv_blendwithterrain`, with its
/// `Shoulder_NH`): the shoulder texture's blue, in the third texture coordinates,
/// says where the road shows, and the road's mask's green times its height takes it
/// away again where it falls under the offset (see `docs/FORMATS.md`, "Asphalt").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    /// Times the third texture coordinates (`Shoulder_Tiling`).
    pub tiling: [f32; 2],
    /// `Dirt_Height_Offset`, `…_Contrast`, then `…_Paint_Boost`, which takes from the
    /// mask's green.
    pub dirt: [f32; 3],
}

/// The textures asphalt is drawn with besides its clean layer's diffuse, in the
/// order [`Draw::layers`] holds them: the damaged layer's diffuse and normal map
/// (its height in blue), the road's mask (in the second texture coordinates), the
/// noise its detail colours follow, the clean layer's normal map and the shoulder
/// ([`Edge`]). Most materials leave the noise to the shader, whose own is
/// [`ASPHALT_NOISE`]. The first [`ASPHALT_NEEDS`] must be there for asphalt to be
/// drawn as such; the clean layer's height is a half without its map.
pub const ASPHALT_LAYERS: [&str; 6] = [
    "Tarmac_BG_Diffuse",
    "Tarmac_BG_Normal",
    "detailMask",
    "Noise",
    "Tarmac_FG_Normal",
    "Shoulder_NH",
];
pub const ASPHALT_NEEDS: usize = 4;

pub const ASPHALT_NOISE: &str =
    "worldassets_roboto/common_textures/roadsurfaces/detailtexture/drv_road_detail_d";

/// The partition of the `TextureAsset` named `name`, if the store holds it.
pub fn texture_partition(store: &frostbite::store::Store, name: &str) -> Option<[u8; 16]> {
    let asset = store.ebx(name)?;
    let data = store.entries().ok()?.read(asset.location).ok()?;
    Some(frostbite::ebx::Partition::parse(&data).ok()?.header.guid)
}

impl Asphalt {
    /// The asphalt of material `m`, with the shader's defaults for what it doesn't
    /// set.
    pub fn of(m: &Material) -> Self {
        let rgb =
            |name: &str, default: f32| m.vector(name).map_or([default; 3], |v| [v[0], v[1], v[2]]);
        let xy = |name: &str| m.vector(name).map_or([1.0; 2], |v| [v[0], v[1]]);
        let x = |name: &str, default: f32| m.vector(name).map_or(default, |v| v[0]);
        let dirt_height = [
            x("Dirt_Height_Offset", 0.215_860),
            x("Dirt_Height_Contrast", 0.814_847),
            x("Dirt_Height_Paint_Boost", 0.0),
        ];
        Self {
            tint: [rgb("Tarmac_Tint_FG", 1.0), rgb("Tarmac_Tint_BG", 1.0)],
            tiling: [xy("Tarmac_Tiling_FG"), xy("Tarmac_Tiling_BG")],
            blend: [
                x("Tarmac_Blend_Offset", 0.171_457),
                x("Tarmac_Blend_Contrast", 0.879_622),
            ],
            tyre: [
                x("RoadTire_Blend_Offset", 0.501_961),
                x("RoadTire_Blend_Contrast", 0.879_622),
            ],
            tyre_tint: rgb("RoadTire_Tint_Color", 0.5),
            bias: x("VertexColor_Blend_Offset", 0.214_041),
            detail: [1, 2, 3, 4, 5].map(|i| rgb(&format!("detailColor{i}"), 0.5)),
            edge: m.texture("Shoulder_NH").map(|_| Edge {
                tiling: xy("Shoulder_Tiling"),
                dirt: dirt_height,
            }),
            dirt: (m.texture("Dirt_BG_Diffuse").is_some() && m.texture("Dirt_BG_Normal").is_some())
                .then(|| Dirt {
                    tint: rgb("Dirt_Tint_BG", 1.0),
                    tiling: xy("Dirt_Tiling_BG"),
                    height: dirt_height,
                }),
        }
    }
}

/// A mesh section and what it is drawn with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Section {
    /// Which of its mesh's LODs it is part of.
    pub lod: u8,
    pub geometry: Geometry,
    /// The `TextureAsset` partition its colour comes from; `None` for none, or when
    /// the section has no texture coordinates.
    pub texture: Option<[u8; 16]>,
    /// Asphalt's other textures ([`ASPHALT_LAYERS`]).
    pub layers: [Option<[u8; 16]>; 6],
    /// The `TextureAsset` partition of its material's `Normal`, if it names one;
    /// asphalt's are among its layers.
    pub normal_map: Option<[u8; 16]>,
    pub shading: Shading,
    /// Whether the shading's colour is a car's paint ([`place_again`]).
    pub painted: bool,
}

/// The one verge shader whose program nfsh reads for its blend into the ground
/// ([`Shading::TerrainBlend`]); the other `…terrainblend…` shaders' programs differ and
/// are drawn by their colour alone.
pub const TERRAIN_BLEND: &str = "shaders/world/verges/verge_basergb_n_smd_terrainblend_vertex";

/// Whether the shader named `shader` lays water over a surface that is otherwise its
/// colour alone ([`Shading::Paved`]), and then whether it is a road's far LOD.
fn paved(shader: &str) -> Option<bool> {
    match shader.strip_suffix("_tunnels").unwrap_or(shader) {
        "shaders/world/plots/plot_drv_sidewalk_dirt_tint" => Some(false),
        "shaders/world/roads/rd_drv_basesurface_lod1"
        | "shaders/vista/drivablesurfaces_vistashader" => Some(true),
        _ => None,
    }
}

/// The puddles' noise, which every shader laying Heat's water binds itself.
pub const WATER_NOISE: &str = "shaders/generictextures/ut_naturalnoises_d";

/// The texture parameters that hold a material's colour, in the order they are
/// looked for, and whether the colour's alpha cuts the surface out. A road's far LODs
/// take a baked colour of the whole road (`vista_texture`, then `_DS`).
const COLOUR: [(&str, bool); 6] = [
    ("Diffuse", false),
    ("ColorAlpha", true),
    ("Diffuse_Tiling", false),
    ("foregroundBasecolor", false),
    ("vista_texture", false),
    ("_DS", false),
];

/// A vertex normal as the GPU reads it: four signed bytes, 127 being 1, the fourth
/// 1 to say it is there.
pub fn normal(n: [f32; 3]) -> [i8; 4] {
    let byte = |x: f32| (x.clamp(-1.0, 1.0) * 127.0).round() as i8;
    [byte(n[0]), byte(n[1]), byte(n[2]), 127]
}

/// A vertex's tangent as the GPU reads it, likewise, the fourth byte the bitangent's
/// sign ([`frostbite::mesh::Frame::sign`]).
pub fn tangent(f: &frostbite::mesh::Frame) -> [i8; 4] {
    let [x, y, z, _] = normal(f.tangent);
    [x, y, z, if f.sign < 0.0 { -127 } else { 127 }]
}

/// The texture a material's colour comes from, and how it is shaded, for the
/// material `m` of the shader named `shader`: road decals (shaders named
/// `…transparentdcl…`) blend their `Diffuse` by its alpha, or by its blue and alpha
/// weighed by `alphaSelector` times `Opacity` when `diffuseRGBAOpacity` is on, and
/// paint it with `lineColor`; asphalt (`Tarmac_FG_Diffuse`) is [`Asphalt`] when it names the rest
/// of its layers ([`asphalt_layers`]), else that texture's grey times
/// `Tarmac_Tint_FG`, and gives way to the ground at its edges only with the shader
/// that blends it (`…blendwithterrain`); far vegetation naming `_CA` and `_NT` is
/// [`Shading::Vista`]; [`VISTA_STRUCTURES`]' `_CA` with `_NS` [`Shading::Structure`]; [`TWO_LAYER`]'s `foregroundBasecolor`
/// [`Shading::TwoLayer`]; [`LETTERED`]'s `Diffuse` [`Shading::Lettered`]; the verges of [`TERRAIN_BLEND`] [`Shading::TerrainBlend`] by
/// their `Diffuse`; anything else takes the first colour texture it names,
/// moved by [`Parallax`] under `rd_dcl_base_parallax…` when its `ParallaxNH` is its
/// `Normal`.
pub fn look(shader: &str, m: &Material) -> Option<([u8; 16], Shading)> {
    let rgb = |v: [f32; 4]| [v[0], v[1], v[2]];
    if frostbite::texture::cat_eyes(shader) {
        let switch = m.vector("retroReflectiveSwitch").map_or(15_000.0, |v| v[0]);
        return Some((m.texture("SMD")?, Shading::CatEye { switch }));
    }
    if shader.contains("transparentdcl") {
        // Weighed by the selector only when the material turns that on, else the
        // alpha, whole (FORMATS, "A decal's programs").
        let (select, opacity) = if m.bool("diffuseRGBAOpacity") {
            let s = m.vector("alphaSelector").unwrap_or([1.0, 0.0, 0.0, 0.0]);
            ([s[0], s[1]], m.vector("Opacity").map_or(1.0, |v| v[0]))
        } else {
            ([0.0, 1.0], 1.0)
        };
        let shading = Shading::Decal {
            select,
            opacity,
            colour: m.vector("lineColor").map(rgb),
            wet: DecalWet {
                // Of the three shaders only `…_lerp` names it.
                pool: shader
                    .ends_with("transparentdcl_lerp")
                    .then(|| water_colour(m)),
                smoothness: m.vector("Smoothness").map_or(1.0, |v| v[0]),
                threshold: m.vector("SmoothTreshold").map_or(0.0, |v| v[0]),
            },
        };
        return Some((m.texture("Diffuse")?, shading));
    }
    if let Some(t) = m.texture("Tarmac_FG_Diffuse") {
        if asphalt_layers(m, None)[..3].iter().all(Option::is_some) {
            let mut asphalt = Asphalt::of(m);
            if !shader.contains("blendwithterrain") {
                asphalt.edge = None;
            }
            if shader != WETNESS {
                asphalt.dirt = None;
            }
            return Some((t, Shading::Asphalt(asphalt)));
        }
        let tint = m.vector("Tarmac_Tint_FG").map_or([1.0; 3], rgb);
        return Some((t, Shading::Grey { tint }));
    }
    if let (Some(t), Some(_)) = (m.texture("_CA"), m.texture("_NT")) {
        return Some((t, Shading::Vista));
    }
    if shader == VISTA_STRUCTURES
        && let (Some(t), Some(_)) = (m.texture("_CA"), m.texture("_NS"))
    {
        return Some((t, Shading::Structure));
    }
    if shader == TERRAIN_BLEND {
        return Some((m.texture("Diffuse")?, Shading::TerrainBlend));
    }
    if shader == TRUNK {
        return Some((m.texture("Diffuse")?, Shading::Trunk(Trunk::of(m))));
    }
    if shader == LETTERED {
        return Some((m.texture("Diffuse")?, Shading::Lettered(Lettered::of(m))));
    }
    if shader == TWO_LAYER {
        let t = m.texture("foregroundBasecolor")?;
        return Some((t, Shading::TwoLayer(TwoLayer::of(m))));
    }
    // The height is read from the normal map's blue, which is the parallax's in
    // every material near zone 495 (18 of 18).
    let parallax = shader.starts_with("shaders/world/roads/rd_dcl_base_parallax")
        && m.texture("ParallaxNH").is_some()
        && m.texture("ParallaxNH") == m.texture("Normal");
    COLOUR.iter().find_map(|&(name, cutout)| {
        let shading = if cutout {
            Shading::Cutout
        } else if parallax {
            Shading::Parallax(Parallax::of(shader, m))
        } else if let Some(far) = paved(shader) {
            Shading::Paved { far }
        } else {
            Shading::Colour
        };
        Some((m.texture(name)?, shading))
    })
}

/// A [`Shading::TwoLayer`] section's coordinates, (foreground's, background's), of
/// its first (`TEXCOORD0`) and second (`TEXCOORD1`): as the shader's vertex programs
/// hand them on, the background at the first and the foreground at the second (see
/// `docs/FORMATS.md`, "Two-layer surfaces"). Without the second, the first stays the
/// foreground's and there is no background.
pub fn two_layer_uvs(first: Option<Uvs>, second: Option<Uvs>) -> (Option<Uvs>, Option<Uvs>) {
    match second {
        Some(second) => (Some(second), first),
        None => (first, None),
    }
}

/// The textures material `m` names for [`ASPHALT_LAYERS`], the noise being `noise`
/// where it names none.
pub fn asphalt_layers(m: &Material, noise: Option<[u8; 16]>) -> [Option<[u8; 16]>; 6] {
    let mut layers = ASPHALT_LAYERS.map(|name| m.texture(name));
    layers[3] = layers[3].or(noise);
    layers
}

/// A tyre's rubber, its base colour (linear): `cs_pbr_tire_max`'s programs take
/// 0.6 × (0.0103, 0.0103, 0.0110), a literal in them, on a clean tyre.
pub const CAR_RUBBER: [f32; 3] = [0.6 * 0.010_329_8, 0.6 * 0.010_329_8, 0.6 * 0.010_960_1];

/// The tyre's metal map ([`Shading::Tyre`]): the material's `A_Smoothness` (a tyre's
/// own, which its mesh's shader override sets: `shared_tire_race02_m`, ...), else the
/// shader's own, as [`frostbite::carshaders::Shaders::fill`] names it.
pub const CAR_TYRE_METAL: [&str; 2] = ["A_Smoothness", "shared_tire_01_m"];

/// The tyre's normal map ([`Shading::Tyre`]), its tread and lettering, at the same
/// coordinates: the material's `A_normal` (its mesh's shader override's,
/// `shared_tire_race02_n`, ...), else the shader's own. `cs_pbr_tire_max` reads it
/// as the rest of Heat's normal maps (BC5: red and green the normal along the frame).
pub const CAR_TYRE_NORMAL: [&str; 2] = ["A_normal", "shared_tire_01_regular_n"];

/// How material `m` of a car's shader (`vehicles/shaders/...`) is drawn, with what it
/// leaves to its shader filled in ([`frostbite::carshaders::Shaders::fill`]); `None`
/// for any other shader. The paint is its `Ext_Carpaint_Diffuse` under its livery
/// (`Ext_T_Livery_Diffuse`, transparent but on the cops), calipers their
/// `Ext_Caliper_Diffuse`, grilles their `DiffuseColor` or `Diffuse`, rims their
/// `Ext_Rim_Main_Diffuse`, lights' glass the clear, red or orange glass colour its
/// section's (material's) name says (`C_RedGlass`, `RedGlass`, ...), each one colour;
/// tyres [`Shading::Tyre`] in [`CAR_RUBBER`] by their metal map ([`CAR_TYRE_METAL`],
/// at the second texture coordinates), or [`CAR_RUBBER`] alone without it;
/// windows [`Shading::Glass`] at their `Ext_WindowTint` (1, clear, when unset);
/// licence plates their `Ext_T_LicensePlate_Diffuse`; the rest their `T_Diffuse`,
/// else the one colour map (`…_d`) their shader binds (the chassis' and the trim's
/// swatches), else grey. The trim's swatch atlas (`swatches_d`, 16 by 16 cells) is
/// read at the second texture coordinates ([`CarLook::second`]), as a
/// [`Shading::Swatch`] where its shader binds the metal map too.
pub fn car_look(shader: &str, section: &str, m: &Material) -> Option<CarLook> {
    let shader = shader.to_lowercase();
    let name = shader.strip_prefix("vehicles/shaders/")?;
    let name = name.rsplit('/').next().unwrap_or(name);
    let solid = |colour: [f32; 3]| {
        Some(CarLook {
            texture: None,
            shading: Shading::Solid { colour },
            second: false,
        })
    };
    let vector = |names: &[&str]| {
        names
            .iter()
            .find_map(|n| m.vector(n))
            .map(|v| [v[0], v[1], v[2]])
    };
    let coloured = |names: &[&str]| vector(names).and_then(solid);
    let by = |param: &str| m.texture(param).map(CarLook::colour);
    if car_paint(name) {
        let paint = vector(&["Ext_Carpaint_Diffuse"])?;
        let swatches = match (m.texture(CAR_TRIM_SWATCHES), m.vector("SwatchNum")) {
            (Some(_), Some([n, ..])) if n >= 1.0 => n,
            _ => 0.0,
        };
        // The paint's type: ⌊`IndexMulitplier` × `Ext_Carpaint_Material`'s x⌋.
        let row = match (
            m.vector("IndexMulitplier"),
            m.vector("Ext_Carpaint_Material"),
        ) {
            (Some([k, ..]), Some([x, ..])) => (k * x).floor().clamp(0.0, 255.0),
            _ => 0.0,
        };
        return Some(match m.texture(frostbite::carshaders::LIVERY) {
            Some(t) => CarLook {
                texture: Some(t),
                shading: Shading::Livery {
                    paint,
                    swatches,
                    row,
                    flakes: m.texture(CAR_PAINT_FLAKES).is_some(),
                },
                second: false,
            },
            None => CarLook {
                texture: None,
                shading: Shading::Solid { colour: paint },
                second: false,
            },
        });
    }
    if name.starts_with("cs_pbr_caliper_") {
        return coloured(&["Ext_Caliper_Diffuse"]);
    }
    if name.starts_with("cs_pbr_grille") {
        return coloured(&["DiffuseColor", "Diffuse"]);
    }
    if name == "cs_rim" {
        return coloured(&["Ext_Rim_Main_Diffuse", "_Rim_DefaultColor"]);
    }
    if name.starts_with("cs_pbr_coplight") {
        let colour = |n: &str| vector(&[n]).unwrap_or([0.0; 3]);
        let bulbs = m
            .textures
            .iter()
            .find(|t| t.name.ends_with("_d") && t.texture.is_some())
            .and_then(|t| t.texture);
        return Some(CarLook {
            texture: bulbs,
            shading: Shading::CopLight(CopLight {
                colours: ["Color3", "Color4", "Color1", "Color2"].map(colour),
                strength: m.vector("EmissiveStrenght").map_or(0.0, |v| v[0]),
                lights: [0.0; 4],
            }),
            second: false,
        });
    }
    if name.starts_with("cs_lglass") || name.starts_with("cs_pbr_lightglass") {
        // The material's name says which glass it is: `M_LGlass_InnerRed_Max`,
        // `M_LightGlass_Orange_SetB_Low`.
        let section = section.to_lowercase();
        return coloured(if section.contains("red") {
            &["C_RedGlass", "RedGlass"]
        } else if section.contains("orange") {
            &["C_OrangeGlass", "OrangeGlass"]
        } else {
            &["C_ClearGlass", "HeadLightColor"]
        });
    }
    if name.starts_with("cs_pbr_glass") {
        let tint = m
            .vector(frostbite::carshaders::WINDOW_TINT)
            .map_or(1.0, |v| v[0]);
        return Some(CarLook {
            texture: None,
            shading: Shading::Glass {
                tint: tint.clamp(0.0, 1.0),
            },
            second: false,
        });
    }
    if name.starts_with("cs_pbr_tire") {
        return Some(match CAR_TYRE_METAL.iter().find_map(|n| m.texture(n)) {
            Some(t) => CarLook {
                texture: Some(t),
                shading: Shading::Tyre { colour: CAR_RUBBER },
                second: true,
            },
            None => CarLook {
                texture: None,
                shading: Shading::Solid { colour: CAR_RUBBER },
                second: false,
            },
        });
    }
    if name.starts_with("hs_pbr_rotor") {
        return m.texture("Diffuse").map(|t| CarLook {
            texture: Some(t),
            shading: Shading::Blend,
            second: false,
        });
    }
    if name.starts_with("cs_pbr_licenseplate") {
        return by("Ext_T_LicensePlate_Diffuse");
    }
    by("T_Diffuse").or_else(|| {
        let mut maps = m
            .textures
            .iter()
            .filter(|t| t.name.ends_with("_d") && t.texture.is_some());
        match (maps.next(), maps.next()) {
            (Some(t), None) if t.name == CAR_SWATCHES => Some(CarLook {
                texture: t.texture,
                shading: match m.texture(CAR_SWATCH_METAL) {
                    Some(_) => Shading::Swatch,
                    None => Shading::Colour,
                },
                second: true,
            }),
            (Some(t), None) => Some(CarLook::colour(t.texture?)),
            _ => None,
        }
    })
}

/// Whether material `m` of a car's shader is the glass over a police car's light
/// bulbs, which is not drawn: a light glass its material tints blue
/// (`HeadLightColor`, grey by its shader's default; the Crown Vic's bar), which its
/// shader draws nine tenths see-through (`GlassOpacitySmooth` 0.1), so the bulbs under
/// it show (decided by Claude).
pub fn car_light_bar_glass(shader: &str, m: &Material) -> bool {
    let shader = shader.to_lowercase();
    let Some(name) = shader.strip_prefix("vehicles/shaders/") else {
        return false;
    };
    name.starts_with("cs_pbr_lightglass")
        && m.vector("HeadLightColor")
            .is_some_and(|[r, g, b, _]| b > 0.0 && b > 10.0 * r.max(g))
}

/// The trim's swatch atlas, as [`frostbite::carshaders::Shaders::fill`] names it.
pub const CAR_SWATCHES: &str = "swatches_d";

/// The trim's metal map ([`Shading::Swatch`]): metalness and smoothness by swatch,
/// as [`frostbite::carshaders::Shaders::fill`] names it.
pub const CAR_SWATCH_METAL: &str = "swatches_m";

/// The paint's trim swatch atlas ([`Shading::Livery`]), as
/// [`frostbite::carshaders::Shaders::fill`] names it.
pub const CAR_TRIM_SWATCHES: &str = "trimswatches_da";

/// The paint's flakes ([`Shading::Livery`]), as
/// [`frostbite::carshaders::Shaders::fill`] names it: an array of ten layers (format
/// 0x12: red and green a normal, blue the coat's reflectance, alpha the flakes'
/// metal), of which only the first is uploaded, the one every car item's type reads.
pub const CAR_PAINT_FLAKES: &str = "paintnormalarray";

/// How one of a car's materials is drawn ([`car_look`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CarLook {
    pub texture: Option<[u8; 16]>,
    pub shading: Shading,
    /// Whether the texture is read at the second texture coordinates (`TEXCOORD1`).
    pub second: bool,
}

impl CarLook {
    fn colour(texture: [u8; 16]) -> Self {
        Self {
            texture: Some(texture),
            shading: Shading::Colour,
            second: false,
        }
    }
}

/// What a zone draws, and what it could not.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    pub positions: Vec<[f32; 3]>,
    /// One per position; zero where a section has none.
    pub uvs: Vec<[f32; 2]>,
    /// One per position (RGBA, 255 is 1); white where a section has none.
    pub colours: Vec<[u8; 4]>,
    /// The second texture coordinates and colours, one per position; zero where a
    /// section has none.
    pub uvs2: Vec<[f32; 2]>,
    pub colours2: Vec<[u8; 4]>,
    /// The third texture coordinates, likewise.
    pub uvs3: Vec<[f32; 2]>,
    /// One per position, in the mesh's space ([`normal`]); zero where a section has
    /// none, which draws the triangle's own.
    pub normals: Vec<[i8; 4]>,
    /// Their tangents ([`tangent`]), likewise.
    pub tangents: Vec<[i8; 4]>,
    pub indices: Vec<u32>,
    pub instances: Vec<Instance>,
    /// One per instance: when its mesh's LODs take over.
    pub lods: Vec<Lods>,
    /// One per instance: whether its mesh is driven on by its name ([`driven`]), so
    /// is a surface whatever its shader.
    pub driven: Vec<bool>,
    /// One per instance: what a car that meets it does; those past its end stop it.
    /// A [`Meets::Piece`] is placed nowhere (all zeros) until something breaks.
    pub meets: Vec<Meets>,
    /// What its breaking instances break into ([`Zone::debris`]; their `mesh` is the
    /// zone's).
    pub debris: Vec<Debris>,
    /// The effects its breaking instances start ([`Zone::effects`]).
    pub effects: Vec<frostbite::emitter::Effect>,
    /// The zone each instance stands in, by any number the zones are told apart by;
    /// those past its end (the cars, placed last) are in none. Each zone is drawn from
    /// buffers of its own ([`part`]); empty, the scene is drawn whole.
    pub zones: Vec<u32>,
    /// The placement each of the first instances stands for, by its index in the
    /// [`Zone`] [`build`] was given; those added after it (the ground, the cars) have none.
    pub placed: Vec<u32>,
    pub draws: Vec<Draw>,
    /// The `TextureAsset` partitions the draws use, each once.
    pub textures: Vec<[u8; 16]>,
    /// Of where the drawn meshes are placed (their origins, not their vertices: some
    /// meshes' vertices are authored far from their origin, e.g. a speedway stand's
    /// steps already in world space, which their placements then move kilometres
    /// away); `None` if nothing is drawn.
    pub bounds: Option<([f32; 3], [f32; 3])>,
    /// The ground's detail: one per weight its vertices carry, in that order.
    pub detail: Vec<Detail>,
    /// The ground's colour and weights on a grid, for asphalt's edges; `None` without
    /// a ground.
    pub ground_map: Option<GroundMap>,
    /// Meshes that could not be read, with why, and how many placements that left
    /// out.
    pub failed: Vec<(String, String)>,
    pub placements_left_out: usize,
    /// The lights the zone places ([`crate::lamps`]).
    pub lights: Vec<frostbite::lights::Light>,
    /// The zone each of `lights` goes with, numbered as `zones` ([`lights_by_zone`]);
    /// empty when the scene is drawn whole.
    pub light_zones: Vec<u32>,
    /// The lights that move (the police helicopter's searchlight), where they start:
    /// each lights all it reaches, not listed in the lamps' grid, and is moved with
    /// [`crate::zone::ZoneRenderer::move_light`] by its index here.
    pub moving_lights: Vec<frostbite::lights::Light>,
    /// The IES profiles the lights name, by partition ([`frostbite::lights::profiles`]);
    /// none read: every light unmasked.
    pub profiles: Vec<([u8; 16], frostbite::lights::Ies)>,
    /// Each time of day's colour grading, baked into a LUT, one after another
    /// ([`crate::grade`]); none: no grading.
    pub grades: Vec<u32>,
    /// Each time of day's fog, in the same order ([`crate::fog`]); none: no fog.
    pub fogs: Vec<crate::fog::Fog>,
    /// Each fog's sky gradient (`TextureAsset` partition), in the same order; none
    /// where the fog takes the light in the air ([`crate::fog::gradients`]).
    pub fog_gradients: Vec<Option<[u8; 16]>>,
    /// The times' local light grids, one after another, each point its light over
    /// the time's default probe's, red, green, blue, and 1 (0 throughout where no
    /// probe reaches); where each starts and lies is in its fog
    /// ([`crate::fog::Fog::with_local`]).
    pub local_light: Vec<[f32; 4]>,
    /// The puddles' noise ([`WATER_NOISE`]); none: its middle everywhere.
    pub water_noise: Option<[u8; 16]>,
    /// The sea, drawn by the pass after the scene where it is nearer than what the
    /// scene drew ([`crate::sea`]); none: no sea.
    pub sea: Option<crate::sea::Sea>,
}

/// A mesh as [`build`] takes it: its sections, of all its LODs, and when they take
/// over.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub sections: Vec<Section>,
    pub switches: Switches,
}

impl Model {
    /// Takes out of this model the triangles on the composite mesh parts `keep` takes
    /// ([`frostbite::mesh::Geometry::of_parts`]), as a model of their own with the same
    /// switches, to be placed apart (a helicopter's rotors); sections left empty go.
    pub fn take_parts(&mut self, keep: impl Fn(u16) -> bool) -> Model {
        let mut taken = Vec::new();
        for s in &mut self.sections {
            let part = s.geometry.of_parts(&keep);
            if !part.indices.is_empty() {
                s.geometry = s.geometry.of_parts(|p| !keep(p));
                taken.push(Section {
                    lod: s.lod,
                    geometry: part,
                    texture: s.texture,
                    layers: s.layers,
                    normal_map: s.normal_map,
                    shading: s.shading,
                    painted: s.painted,
                });
            }
        }
        self.sections.retain(|s| !s.geometry.indices.is_empty());
        Model {
            sections: taken,
            switches: self.switches,
        }
    }

    /// Sections drawn at any distance, however small: one LOD, no switches.
    pub fn whole(sections: Vec<Section>) -> Self {
        Self {
            sections,
            switches: Switches::NEVER,
        }
    }
}

/// When a placement's LODs take over, and how many it has (one past its last
/// section's LOD).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lods {
    pub switches: Switches,
    pub count: u8,
    /// Its first section's LOD: an install can leave out the ones before, which
    /// this one is drawn in place of.
    pub first: u8,
}

impl Lods {
    /// One LOD, drawn at any distance however small: the ground's.
    pub const ONE: Self = Self {
        switches: Switches::NEVER,
        count: 1,
        first: 0,
    };
}

/// A layer drawn as detail over the ground's colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Detail {
    /// Its diffuse map's ebx name.
    pub texture: String,
    /// Its normal map's, if it has one.
    pub normal: Option<String>,
    /// World x and z times this are both maps' coordinates.
    pub scale: f32,
    /// The far detail overlaid on both, if it has one.
    pub far: Option<Far>,
}

/// A far detail map overlaid on a layer's diffuse and normal maps, as Heat's terrain
/// shaders do ([`frostbite::layers::Far`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Far {
    /// Its ebx name.
    pub texture: String,
    /// World x and z times this are its coordinates.
    pub scale: f32,
    /// How much of its red and green, overlaid on the normal map's, is mixed in.
    pub normal: f32,
    /// Its channel overlaid on the diffuse colour, and how much of that is mixed in
    /// (0 for none).
    pub colour: (u8, f32),
}

/// The far detail maps `detail` names, each once, in slot order.
pub fn far_maps(detail: &[Detail]) -> Vec<String> {
    let mut maps: Vec<String> = Vec::new();
    for f in detail.iter().filter_map(|d| d.far.as_ref()) {
        if !maps.contains(&f.texture) {
            maps.push(f.texture.clone());
        }
    }
    maps
}

/// The road sets' maps (`drv_…_d`), whose channels are not plain colour.
const ROAD_SET: &str = "drv_";

/// Each layer's detail, from its own textures ([`frostbite::layers::textures`]): the
/// diffuse map (`…_d`) with the finest scale (the first by name among equals),
/// leaving out maps with no scale and the road sets', with the normal map of the same
/// name (`…_n`) where the layer has it, and the far detail overlaid on them (the
/// diffuse's and the normal's are of one map at one scale, else the normal's is left
/// out). A layer with no diffuse has no detail.
pub fn ground_detail(
    textures: &BTreeMap<u16, Vec<frostbite::layers::Texture>>,
) -> BTreeMap<u16, Detail> {
    textures
        .iter()
        .filter_map(|(&layer, maps)| {
            let finest = maps
                .iter()
                .filter(|d| {
                    let short = d.name.rsplit('/').next().unwrap_or("");
                    short.ends_with("_d") && !short.starts_with(ROAD_SET)
                })
                .filter_map(|d| Some((d.scale?, &d.name)))
                .reduce(|a, b| if b.0 > a.0 { b } else { a })?;
            let normal = format!("{}_n", finest.1.strip_suffix("_d").unwrap_or(finest.1));
            let normal = maps.iter().find(|n| n.name == normal);
            let on_diffuse = maps.iter().find(|d| d.name == *finest.1)?.far.as_ref();
            let on_normal = normal.and_then(|n| n.far.as_ref());
            let far = match (on_diffuse, on_normal) {
                (Some(c), n) => Some(Far {
                    texture: c.name.clone(),
                    scale: c.scale,
                    normal: n
                        .filter(|n| n.name == c.name && n.scale == c.scale)
                        .map_or(0.0, |n| n.strength),
                    colour: (c.channel, c.strength),
                }),
                (None, Some(n)) => Some(Far {
                    texture: n.name.clone(),
                    scale: n.scale,
                    normal: n.strength,
                    colour: (0, 0.0),
                }),
                (None, None) => None,
            };
            Some((
                layer,
                Detail {
                    texture: finest.1.clone(),
                    normal: normal.map(|n| n.name.clone()),
                    scale: finest.0,
                    far,
                },
            ))
        })
        .collect()
}

impl Scene {
    /// The triangles of every placement at its first LOD.
    pub fn triangles(&self) -> usize {
        self.draws
            .iter()
            .filter(|d| d.lod == 0)
            .map(|d| d.index_count as usize / 3 * d.instance_count as usize)
            .sum()
    }
}

/// The instance [`Scene::instances`] holds for `t`: its rows, each with its offset.
pub fn instance(t: &Transform) -> Instance {
    let [r, u, f, o] = [t.right, t.up, t.forward, t.trans];
    [
        r[0], r[1], r[2], o[0], u[0], u[1], u[2], o[1], f[0], f[1], f[2], o[2],
    ]
}

/// The transform `i` was made of ([`instance`]).
pub fn transform(i: &Instance) -> Transform {
    let axis = |at: usize| [i[at], i[at + 1], i[at + 2]];
    Transform {
        right: axis(0),
        up: axis(4),
        forward: axis(8),
        trans: [i[3], i[7], i[11]],
    }
}

/// The meshes of `zone` that it places, by index, in their order: those [`build`]
/// loads, in the order it loads them.
pub fn drawn_meshes(zone: &Zone) -> Vec<usize> {
    let mut placed = vec![false; zone.meshes.len()];
    for p in &zone.placements {
        // Level::zone only makes valid indices; a bad one is left out, not a panic.
        if let Some(at) = placed.get_mut(p.mesh) {
            *at = true;
        }
    }
    (0..placed.len()).filter(|&m| placed[m]).collect()
}

/// Where a piece not drawn yet is placed: nowhere, its every vertex at the origin.
pub const HIDDEN: Transform = Transform {
    right: [0.0; 3],
    up: [0.0; 3],
    forward: [0.0; 3],
    trans: [0.0; 3],
};

/// `model` at its finest LOD alone, at any distance, and still left out where it
/// covers too little of the screen: a piece of something broken, seen near the car
/// for a few seconds, held in every zone.
fn finest(mut model: Model) -> Model {
    if let Some(first) = model.sections.iter().map(|s| s.lod).min() {
        model.sections.retain(|s| s.lod == first);
    }
    model.switches.distances = [f32::INFINITY; 6];
    model
}

/// The draws for `zone`, its meshes from `load`. A mesh that fails to load, or has no
/// triangles, is left out and listed.
pub fn build(zone: &Zone, mut load: impl FnMut(&Mesh) -> frostbite::Result<Model>) -> Scene {
    let mut scene = Scene {
        lights: zone.lights.clone(),
        debris: zone.debris.clone(),
        effects: zone.effects.clone(),
        ..Scene::default()
    };
    let mut texture_index = HashMap::new();
    let mut by_mesh: Vec<Vec<&Transform>> = vec![Vec::new(); zone.meshes.len()];
    let mut placed: Vec<Vec<u32>> = vec![Vec::new(); zone.meshes.len()];
    for (i, p) in (0u32..).zip(&zone.placements) {
        // Level::zone only makes valid indices; a bad one is left out, not a panic.
        if let Some(list) = by_mesh.get_mut(p.mesh) {
            list.push(&p.transform);
            placed[p.mesh].push(i);
        }
    }
    let (mut min, mut max) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for m in drawn_meshes(zone) {
        let (mesh, transforms) = (&zone.meshes[m], &by_mesh[m]);
        let model = match load(mesh) {
            Ok(m) => m,
            Err(e) => {
                scene.failed.push((mesh.name.clone(), e.0));
                scene.placements_left_out += transforms.len();
                continue;
            }
        };
        let meets = |i: &u32| zone.placements[*i as usize].meets;
        let part = |i: &u32| match meets(i) {
            Meets::Piece { part, .. } => Some(part),
            _ => None,
        };
        // Its pieces, each part a model of its own placed nowhere yet; then the rest.
        let mut parts: Vec<u16> = placed[m].iter().filter_map(part).collect();
        parts.dedup();
        for &k in &parts {
            let of: Vec<u32> = placed[m]
                .iter()
                .copied()
                .filter(|i| part(i) == Some(k))
                .collect();
            let hidden = vec![&HIDDEN; of.len()];
            let piece = finest(model.clone().take_parts(|p| p == k));
            if add_model(&mut scene, &mut texture_index, &mesh.name, piece, &hidden) {
                scene.meets.extend(of.iter().map(meets));
                scene.placed.extend(of);
            }
        }
        let whole: Vec<u32> = placed[m]
            .iter()
            .copied()
            .filter(|i| part(i).is_none())
            .collect();
        let transforms: Vec<&Transform> = (whole.iter())
            .map(|&i| &zone.placements[i as usize].transform)
            .collect();
        if whole.is_empty()
            || !add_model(
                &mut scene,
                &mut texture_index,
                &mesh.name,
                model,
                &transforms,
            )
        {
            continue;
        }
        scene.meets.extend(whole.iter().map(meets));
        scene.placed.extend(whole);
        for t in &transforms {
            for k in 0..3 {
                min[k] = min[k].min(t.trans[k]);
                max[k] = max[k].max(t.trans[k]);
            }
        }
    }
    if !scene.draws.is_empty() && min.iter().chain(&max).all(|v| v.is_finite()) {
        scene.bounds = Some((min, max));
    }
    scene
}

/// Adds `model` placed at each of `transforms`, its textures indexed in
/// `texture_index` (each partition's index in [`Scene::textures`]). A model with no
/// triangles is left out and listed: false. One with no sections at all (all of them
/// never seen, as shadow casters are) is left out unlisted: false.
fn add_model(
    scene: &mut Scene,
    texture_index: &mut HashMap<[u8; 16], u32>,
    name: &str,
    Model { sections, switches }: Model,
    transforms: &[&Transform],
) -> bool {
    let (first_vertex, first_index) = (scene.positions.len(), scene.indices.len());
    let first_draw = scene.draws.len();
    let first_instance = scene.instances.len() as u32;
    if sections.is_empty() {
        return false;
    }
    for s in &sections {
        let g = &s.geometry;
        // Cat's eyes without their textures or coordinates aren't drawn: as grey
        // crosses they were solid walls (2026-12-05).
        if matches!(s.shading, Shading::CatEye { .. })
            && (s.texture.is_none() || s.layers[0].is_none() || g.uvs.is_none())
        {
            continue;
        }
        let vertex_offset = scene.positions.len() as i32;
        let index_start = scene.indices.len() as u32;
        scene.positions.extend_from_slice(&g.positions);
        match &g.uvs {
            Some(uvs) if uvs.len() == g.positions.len() => scene.uvs.extend_from_slice(uvs),
            _ => scene.uvs.resize(scene.positions.len(), [0.0; 2]),
        }
        match &g.colours {
            Some(c) if c.len() == g.positions.len() => scene.colours.extend_from_slice(c),
            _ => scene.colours.resize(scene.positions.len(), [255; 4]),
        }
        match &g.uvs2 {
            Some(uvs) if uvs.len() == g.positions.len() => scene.uvs2.extend_from_slice(uvs),
            _ => scene.uvs2.resize(scene.positions.len(), [0.0; 2]),
        }
        let weights;
        let colours2 = match s.shading {
            Shading::Trunk(t) => {
                weights = t.weights(g);
                weights.as_ref()
            }
            _ => g.colours2.as_ref(),
        };
        match colours2 {
            Some(c) if c.len() == g.positions.len() => scene.colours2.extend_from_slice(c),
            _ => scene.colours2.resize(scene.positions.len(), [0; 4]),
        }
        // Asphalt without them samples its shoulder at zero, as its shader does.
        match &g.uvs3 {
            Some(uvs) if uvs.len() == g.positions.len() => scene.uvs3.extend_from_slice(uvs),
            _ => scene.uvs3.resize(scene.positions.len(), [0.0; 2]),
        }
        match &g.frames {
            Some(f) if f.len() == g.positions.len() => {
                scene.normals.extend(f.iter().map(|f| normal(f.normal)));
                scene.tangents.extend(f.iter().map(tangent));
            }
            _ => {
                // A normal without a tangent: lit by it, with no normal map to bend;
                // one far from unit length (never seen) takes the triangle's.
                let unit = |n: [f32; 3]| (n.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 0.1;
                match &g.normals {
                    Some(n) if n.len() == g.positions.len() => scene
                        .normals
                        .extend(n.iter().map(|&n| if unit(n) { normal(n) } else { [0; 4] })),
                    _ => scene.normals.resize(scene.positions.len(), [0; 4]),
                }
                scene.tangents.resize(scene.positions.len(), [0; 4]);
            }
        }
        scene.indices.extend_from_slice(&g.indices);
        if g.indices.is_empty() {
            continue;
        }
        let mut index = |t: [u8; 16]| {
            *texture_index.entry(t).or_insert_with(|| {
                scene.textures.push(t);
                scene.textures.len() as u32 - 1
            })
        };
        // Without its own texture coordinates a section samples one texel.
        let texture = s.texture.filter(|_| g.uvs.is_some()).map(&mut index);
        // A normal map needs the section's frame to bend.
        let mut normal_map = s
            .normal_map
            .filter(|_| g.uvs.is_some() && g.frames.is_some())
            .map(&mut index);
        let mut layers = [None; 6];
        let shading = match s.shading {
            // One colour needs no texture, nor does a glow or a window.
            Shading::Solid { .. }
            | Shading::Tint { .. }
            | Shading::CopLight(_)
            | Shading::Glass { .. } => s.shading,
            // The shore's textures are the sea's.
            Shading::Shore => s.shading,
            // Paint without its livery's map or coordinates is the paint alone.
            Shading::Livery { paint, .. } if texture.is_none() => Shading::Solid { colour: paint },
            // The trim's swatches without their atlas: the paint all over.
            Shading::Livery {
                paint,
                swatches,
                row,
                flakes,
            } => {
                layers[0] = s.layers[0].map(&mut index);
                let swatches = if layers[0].is_some() { swatches } else { 0.0 };
                // The flakes need their map and their coordinates.
                let flakes = flakes && normal_map.is_some() && g.uvs3.is_some();
                Shading::Livery {
                    paint,
                    swatches,
                    row,
                    flakes,
                }
            }
            // A tyre without its metal map is its rubber alone.
            Shading::Tyre { colour } if texture.is_none() => Shading::Solid { colour },
            // What has no texture is drawn plain grey.
            _ if texture.is_none() => Shading::Colour,
            // The trim without its metal map: its swatches' colour as it is.
            Shading::Swatch => {
                layers[0] = s.layers[0].map(&mut index);
                match layers[0] {
                    Some(_) => Shading::Swatch,
                    None => Shading::Colour,
                }
            }
            // The tiling layer and the break surface each need both their textures,
            // and their weights, the vertex colours.
            Shading::Trunk(mut t) => {
                let weighed = t.weights(g).is_some();
                for (on, k) in [(&mut t.blend, 0), (&mut t.broken, 2)] {
                    *on = *on && weighed && s.layers[k..k + 2].iter().all(Option::is_some);
                    if *on {
                        layers[k] = s.layers[k].map(&mut index);
                        layers[k + 1] = s.layers[k + 1].map(&mut index);
                    }
                }
                Shading::Trunk(t)
            }
            // The background needs its texture and its coordinates (the mesh's first,
            // `two_layer_uvs`); without them, the foreground alone.
            Shading::TwoLayer(t) => {
                if g.uvs2.is_some() && s.layers[0].is_some() {
                    layers[0] = s.layers[0].map(&mut index);
                    Shading::TwoLayer(t)
                } else {
                    normal_map = None;
                    Shading::Colour
                }
            }
            // The lettering needs its atlas and its coordinates; the mask its SMD,
            // without which nothing is tinted.
            Shading::Lettered(mut l) => {
                if g.uvs2.is_some() && s.layers[0].is_some() {
                    layers[0] = s.layers[0].map(&mut index);
                    if l.masked {
                        layers[1] = s.layers[1].map(&mut index);
                        if layers[1].is_none() {
                            (l.masked, l.tint) = (false, [1.0; 3]);
                        }
                    }
                    Shading::Lettered(l)
                } else {
                    Shading::Colour
                }
            }
            // The Normal's alpha covers.
            Shading::CatEye { .. } => {
                layers[0] = s.layers[0].map(&mut index);
                s.shading
            }
            // The height is in the normal map, which needs the frame.
            Shading::Parallax(_) if normal_map.is_none() => Shading::Colour,
            // A coverage reading the SMD's blue needs it; without it, opaque.
            Shading::Parallax(mut p) => {
                if p.reads_smd() {
                    layers[0] = s.layers[0].map(&mut index);
                    if layers[0].is_none() {
                        p.cover = None;
                    }
                }
                Shading::Parallax(p)
            }
            // The blend's height is the normal map's blue, its say the vertex colour's.
            Shading::TerrainBlend if normal_map.is_none() || g.colours.is_none() => Shading::Colour,
            // Asphalt without its layers or its mask's coordinates is its clean
            // layer's grey.
            Shading::Asphalt(mut a) => {
                if g.uvs2.is_some() && s.layers[..ASPHALT_NEEDS].iter().all(Option::is_some) {
                    let mut wanted = s.layers;
                    // The dirt needs its colour and its normal map, whose blue is its
                    // height; its colour takes the shoulder's slot.
                    if a.dirt.is_some() && (wanted[5].is_none() || normal_map.is_none()) {
                        a.dirt = None;
                    }
                    if a.dirt.is_none() {
                        normal_map = None;
                    }
                    if a.edge.is_none() && a.dirt.is_none() {
                        wanted[5] = None;
                    }
                    layers = wanted.map(|t| t.map(&mut index));
                    Shading::Asphalt(a)
                } else {
                    normal_map = None;
                    Shading::Grey { tint: a.tint[0] }
                }
            }
            shading => shading,
        };
        scene.draws.push(Draw {
            first_index: index_start,
            index_count: g.indices.len() as u32,
            vertex_offset,
            first_instance,
            instance_count: transforms.len() as u32,
            lod: s.lod,
            texture,
            layers,
            normal_map,
            shading,
            painted: s.painted,
        });
    }
    if scene.draws.len() == first_draw {
        scene.positions.truncate(first_vertex);
        scene.uvs.truncate(first_vertex);
        scene.colours.truncate(first_vertex);
        scene.uvs2.truncate(first_vertex);
        scene.colours2.truncate(first_vertex);
        scene.uvs3.truncate(first_vertex);
        scene.normals.truncate(first_vertex);
        scene.tangents.truncate(first_vertex);
        scene.indices.truncate(first_index);
        scene.failed.push((name.to_owned(), "no triangles".into()));
        scene.placements_left_out += transforms.len();
        return false;
    }
    scene
        .instances
        .extend(transforms.iter().map(|t| instance(t)));
    let drawn = || scene.draws[first_draw..].iter().map(|d| d.lod);
    let lods = Lods {
        switches,
        count: drawn().max().unwrap_or(0).saturating_add(1),
        first: drawn().min().unwrap_or(0),
    };
    scene.lods.resize(scene.instances.len(), lods);
    scene.driven.resize(scene.instances.len(), driven(name));
    true
}

/// The zones `scene`'s instances stand in ([`Scene::zones`]), each once, in order.
pub fn zones(scene: &Scene) -> Vec<u32> {
    let mut zones = scene.zones.clone();
    zones.sort_unstable();
    zones.dedup();
    zones
}

/// `scene`'s lights by the zone they go with ([`Scene::light_zones`]), in their order.
pub fn lights_by_zone(scene: &Scene) -> Vec<(u32, Vec<frostbite::lights::Light>)> {
    let mut by: std::collections::BTreeMap<u32, Vec<_>> = Default::default();
    for (&zone, &light) in scene.light_zones.iter().zip(&scene.lights) {
        by.entry(zone).or_default().push(light);
    }
    by.into_iter().collect()
}

/// Leaves out of `scene`'s textures those none of its draws use: a [`part`] keeps the
/// whole scene's, and drawn on its own would load them all.
pub fn only_used(scene: &mut Scene) {
    let all = std::mem::take(&mut scene.textures);
    let mut new: Vec<Option<u32>> = vec![None; all.len()];
    for d in &mut scene.draws {
        let used = [&mut d.texture, &mut d.normal_map];
        for index in used.into_iter().chain(&mut d.layers) {
            *index = index.and_then(|i| {
                let guid = all.get(i as usize)?;
                Some(*new[i as usize].get_or_insert_with(|| {
                    scene.textures.push(*guid);
                    scene.textures.len() as u32 - 1
                }))
            });
        }
    }
}

/// What of `scene` stands in `zone`, as a scene of its own to draw: its draws with the
/// vertices they use, and the ground's map where its asphalt gives way to the ground.
/// With `None`, what is in no zone, its instances where they are in `scene`'s, so that
/// they are moved by the same index. The textures are `scene`'s, by the same index;
/// its detail, lights and times of day, which the zones share, stay with it.
pub fn part(scene: &Scene, zone: Option<u32>) -> Scene {
    let mut part = Scene {
        textures: scene.textures.clone(),
        ..Scene::default()
    };
    if zone.is_none() {
        part.instances = scene.instances.clone();
        part.lods = scene.lods.clone();
        // A zone's fall in its own part.
        if scene.zones.is_empty() {
            part.meets = scene.meets.clone();
        }
    }
    // The sections of a mesh share their instances, and the ground's blocks their
    // vertices: each is taken once. Where a run of instances starts here and how many
    // of it there are, by its start; and where the vertices at an offset start here,
    // with each one's new index (`NEW` until it has one).
    const NEW: u32 = u32::MAX;
    let mut placed: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut vertices: HashMap<i32, (i32, Vec<u32>)> = HashMap::new();
    // Cars of one model share their indices too ([`place_again`]): where those of a draw
    // start here, by their start, how many they are and their vertices' offset.
    let mut taken_indices: HashMap<(u32, u32, i32), u32> = HashMap::new();
    for d in &scene.draws {
        let run = d.first_instance..d.first_instance.saturating_add(d.instance_count);
        let (first_instance, instance_count) = match zone {
            None if scene.zones.len() <= run.start as usize => (run.start, d.instance_count),
            None => continue,
            Some(_) => *placed.entry(run.start).or_insert_with(|| {
                let first = part.instances.len();
                for i in run.map(|i| i as usize) {
                    if scene.zones.get(i).copied() == zone
                        && let Some(&instance) = scene.instances.get(i)
                    {
                        part.instances.push(instance);
                        let lods = scene.lods.get(i).copied();
                        part.lods.push(lods.unwrap_or(Lods::ONE));
                        part.meets
                            .push(scene.meets.get(i).copied().unwrap_or_default());
                    }
                }
                (first as u32, (part.instances.len() - first) as u32)
            }),
        };
        let key = (d.first_index, d.index_count, d.vertex_offset);
        if let (Some(&first_index), Some(&(vertex_offset, _))) =
            (taken_indices.get(&key), vertices.get(&d.vertex_offset))
            && instance_count > 0
        {
            part.draws.push(Draw {
                first_index,
                vertex_offset,
                first_instance,
                instance_count,
                ..*d
            });
            continue;
        }
        let indices = (d.first_index as usize..).zip(0..d.index_count);
        let Some(indices) = (instance_count > 0)
            .then(|| indices.map(|(i, _)| scene.indices.get(i).copied()))
            .and_then(Iterator::collect::<Option<Vec<u32>>>)
        else {
            continue;
        };
        let at = |i: u32| usize::try_from(i64::from(i) + i64::from(d.vertex_offset)).ok();
        // Vertices past the scene's: nothing to draw.
        let most = indices.iter().copied().max().unwrap_or(0);
        if at(0).is_none() || at(most).is_none_or(|v| v >= scene.positions.len()) {
            continue;
        }
        let start = part.positions.len() as i32;
        let (vertex_offset, taken) =
            (vertices.entry(d.vertex_offset)).or_insert_with(|| (start, Vec::new()));
        taken.resize(taken.len().max(most as usize + 1), NEW);
        let first_index = part.indices.len() as u32;
        let base = d.vertex_offset as usize;
        for i in indices {
            let index = &mut taken[i as usize];
            if *index == NEW {
                *index = (part.positions.len() as i32 - *vertex_offset) as u32;
                let at = base + i as usize;
                part.positions.push(scene.positions[at]);
                let pair = |v: &[[f32; 2]]| v.get(at).copied().unwrap_or_default();
                let bytes = |v: &[[u8; 4]]| v.get(at).copied().unwrap_or_default();
                let signed = |v: &[[i8; 4]]| v.get(at).copied().unwrap_or_default();
                part.uvs.push(pair(&scene.uvs));
                part.colours.push(bytes(&scene.colours));
                part.uvs2.push(pair(&scene.uvs2));
                part.colours2.push(bytes(&scene.colours2));
                part.uvs3.push(pair(&scene.uvs3));
                part.normals.push(signed(&scene.normals));
                part.tangents.push(signed(&scene.tangents));
            }
            part.indices.push(*index);
        }
        taken_indices.insert(key, first_index);
        part.draws.push(Draw {
            first_index,
            vertex_offset: *vertex_offset,
            first_instance,
            instance_count,
            ..*d
        });
    }
    part.ground_map = (scene.ground_map.as_ref()).and_then(|m| map_under(m, &part));
    part
}

/// Whether a draw reads the ground's map: asphalt that gives way to the ground, and
/// verges that blend into it.
pub fn reads_ground_map(shading: &Shading) -> bool {
    matches!(shading, Shading::Asphalt(a) if a.edge.is_some()) || *shading == Shading::TerrainBlend
}

/// The part of `map` under `scene`'s draws that read it ([`reads_ground_map`]), and
/// two texels around it; none without such draws.
fn map_under(map: &GroundMap, scene: &Scene) -> Option<GroundMap> {
    let bounds = crate::cull::instance_bounds(scene);
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for d in &scene.draws {
        if !reads_ground_map(&d.shading) {
            continue;
        }
        let run = d.first_instance as usize..(d.first_instance + d.instance_count) as usize;
        for [least, most] in bounds.get(run).into_iter().flatten().flatten() {
            for (k, axis) in [0, 2].into_iter().enumerate() {
                lo[k] = lo[k].min(least[axis]);
                hi[k] = hi[k].max(most[axis]);
            }
        }
    }
    if lo[0] > hi[0] || map.width == 0 || map.height == 0 {
        return None;
    }
    let side = [map.width, map.height];
    // One texel at least, where the asphalt lies past the map's edge.
    let first = [0, 1].map(|k| {
        let at = ((lo[k] - map.min[k]) / map.texel).floor() - 2.0;
        (at.max(0.0) as usize).min(side[k] - 1)
    });
    let end = [0, 1].map(|k| {
        let at = ((hi[k] - map.min[k]) / map.texel).ceil() + 2.0;
        (at.max(0.0) as usize).clamp(first[k] + 1, side[k])
    });
    Some(GroundMap {
        min: [0, 1].map(|k| map.min[k] + first[k] as f32 * map.texel),
        texel: map.texel,
        width: end[0] - first[0],
        height: end[1] - first[1],
        colours: rows(&map.colours, map.width, first, end),
        weights: rows(&map.weights, map.width, first, end),
        normals: rows(&map.normals, map.width, first, end),
        heights: rows(&map.heights, map.width, first, end),
    })
}

/// The texels from `first` to before `end` (column, row) of `of`, `width` to a row.
fn rows<T: Clone>(of: &[T], width: usize, first: [usize; 2], end: [usize; 2]) -> Vec<T> {
    (first[1]..end[1])
        .filter_map(|row| of.get(row * width + first[0]..row * width + end[0]))
        .flatten()
        .cloned()
        .collect()
}

/// Frees `scene`'s vertices and indices, once they are uploaded, and returns how many
/// bytes they held: on an integrated GPU the upload is a second copy in the same
/// memory. What places, culls and draws it (instances, LODs, draws, bounds) stays.
pub fn shed_geometry(scene: &mut Scene) -> usize {
    use std::mem::{size_of_val, take};
    let bytes = size_of_val(scene.positions.as_slice())
        + size_of_val(scene.uvs.as_slice())
        + size_of_val(scene.colours.as_slice())
        + size_of_val(scene.uvs2.as_slice())
        + size_of_val(scene.colours2.as_slice())
        + size_of_val(scene.uvs3.as_slice())
        + size_of_val(scene.normals.as_slice())
        + size_of_val(scene.tangents.as_slice())
        + size_of_val(scene.indices.as_slice());
    take(&mut scene.positions);
    take(&mut scene.uvs);
    take(&mut scene.colours);
    take(&mut scene.uvs2);
    take(&mut scene.colours2);
    take(&mut scene.uvs3);
    take(&mut scene.normals);
    take(&mut scene.tangents);
    take(&mut scene.indices);
    bytes
}

/// Whether the mesh `name` is driven on by its name: Heat names the meshes of its
/// drivable plots `plot_drv_…` (a drawbridge's deck,
/// `…/plot_drv_pbh_infra_drawbridge/plot_drv_pbh_infra_drawbridge_02_mesh`), some in a
/// concrete shader rather than a road's.
pub fn driven(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or(name);
    file.to_ascii_lowercase().starts_with("plot_drv_")
}

/// Adds `model` (the mesh `name`'s) to `scene` once more, placed at `transform`, after
/// what [`build`] placed; the scene's bounds stay those of its placements. Returns its
/// instance's index, for moving it, or `None` (listed) when it has no triangles.
pub fn place(scene: &mut Scene, name: &str, model: Model, transform: &Transform) -> Option<usize> {
    let mut texture_index: HashMap<[u8; 16], u32> = (scene.textures.iter().enumerate())
        .map(|(i, t)| (*t, i as u32))
        .collect();
    add_model(scene, &mut texture_index, name, model, &[transform])
        .then(|| scene.instances.len() - 1)
}

/// Places what instance `like` of `scene` draws ([`place`]) once more, where it stands,
/// in `paint` where it is painted (its own with none): the two share their vertices and
/// indices. Returns the new instance's index, or `None` when nothing draws `like`.
pub fn place_again(scene: &mut Scene, like: usize, paint: Option<[f32; 3]>) -> Option<usize> {
    let instance = *scene.instances.get(like)?;
    let i = scene.instances.len();
    let runs = |d: &&Draw| {
        let first = d.first_instance as usize;
        (first..first + d.instance_count as usize).contains(&like)
    };
    let mut draws: Vec<Draw> = scene.draws.iter().filter(runs).copied().collect();
    if draws.is_empty() {
        return None;
    }
    for d in &mut draws {
        (d.first_instance, d.instance_count) = (i as u32, 1);
        if let (true, Some(new)) = (d.painted, paint)
            && let Shading::Solid { colour } | Shading::Livery { paint: colour, .. } =
                &mut d.shading
        {
            *colour = new;
        }
    }
    scene.draws.append(&mut draws);
    scene.instances.push(instance);
    let lods = scene.lods.get(like).copied().unwrap_or(Lods::ONE);
    scene.lods.resize(i + 1, lods);
    let driven = scene.driven.get(like).copied().unwrap_or(false);
    scene.driven.resize(i + 1, driven);
    Some(i)
}

/// The side of the ground's blocks, in metres: each is one draw, culled on its own.
pub const GROUND_BLOCK: f32 = 128.0;

/// Adds `ground`, already in world space, as one draw per [`GROUND_BLOCK`] square of
/// it (each triangle in the block of its middle, in their order) in its vertices'
/// colours with
/// `detail` (one per layer of `ground.detail`) over them, and its map for asphalt's
/// edges; it leaves the bounds, which are of the placements, as they are.
pub fn add_ground(scene: &mut Scene, ground: &Ground, detail: Vec<Detail>) {
    if ground.indices.is_empty() {
        return;
    }
    scene.detail = detail;
    scene.ground_map = Some(ground.map.clone());
    push_ground(scene, ground, Shading::Ground, GROUND_BLOCK, 127);
}

/// The side of the far ground's blocks, its draws, in metres.
pub const FAR_BLOCK: f32 = 1024.0;

/// What the far ground's normals carry in their fourth byte, for zone.wgsl's
/// `vs_ground` (the ground's carry 127).
pub const FAR_MARK: i8 = -127;

/// Adds the far ground ([`frostbite::terrain::far_ground`]), the land past the streamed
/// ground, as [`Shading::FarGround`] draws of [`FAR_BLOCK`]s, leaving the scene's detail
/// layers and ground map as they were.
pub fn add_far_ground(scene: &mut Scene, ground: &Ground) {
    push_ground(scene, ground, Shading::FarGround, FAR_BLOCK, FAR_MARK);
}

/// Adds `ground`'s vertices and its triangles as draws of `shading`, a draw each square
/// of side `block` its triangles' middles lie in; `mark` is its normals' fourth byte.
fn push_ground(scene: &mut Scene, ground: &Ground, shading: Shading, block: f32, mark: i8) {
    if ground.indices.is_empty() {
        return;
    }
    let vertex_offset = scene.positions.len() as i32;
    let first_index = scene.indices.len() as u32;
    scene.positions.extend_from_slice(&ground.positions);
    // The weights' 8 bytes go up as they are, in the texture coordinates' place.
    scene
        .uvs
        .extend(ground.weights.iter().take(ground.positions.len()).map(|w| {
            [0, 4].map(|i| f32::from_bits(u32::from_le_bytes(w[i..i + 4].try_into().expect("4"))))
        }));
    scene.uvs.resize(scene.positions.len(), [0.0; 2]);
    // Ground::colours has one per position; a short list is made up in grey.
    scene
        .colours
        .extend(ground.colours.iter().take(ground.positions.len()));
    scene
        .colours
        .resize(scene.positions.len(), [128, 128, 128, 255]);
    scene.uvs2.resize(scene.positions.len(), [0.0; 2]);
    scene.colours2.resize(scene.positions.len(), [0; 4]);
    scene.uvs3.resize(scene.positions.len(), [0.0; 2]);
    // Its normals likewise, a short list's last drawn by their triangles; its
    // tangent is world x, in the shader.
    scene.normals.extend(
        ground
            .normals
            .iter()
            .take(ground.positions.len())
            .map(|&n| {
                let [x, y, z, _] = normal(n);
                [x, y, z, mark]
            }),
    );
    scene.normals.resize(scene.positions.len(), [0; 4]);
    scene.tangents.resize(scene.positions.len(), [0; 4]);
    let mut blocks: std::collections::BTreeMap<(i64, i64), Vec<u32>> = Default::default();
    for t in ground.indices.as_chunks::<3>().0 {
        let middle = |k: usize| {
            t.iter()
                .filter_map(|&i| ground.positions.get(i as usize))
                .map(|p| p[k] / 3.0)
                .sum::<f32>()
        };
        let at = [0, 2].map(|k| (middle(k) / block).floor() as i64);
        blocks
            .entry((at[0], at[1]))
            .or_default()
            .extend_from_slice(t);
    }
    let mut first_index = first_index;
    for indices in blocks.values() {
        scene.indices.extend_from_slice(indices);
        scene.draws.push(Draw {
            first_index,
            index_count: indices.len() as u32,
            vertex_offset,
            first_instance: scene.instances.len() as u32,
            instance_count: 1,
            lod: 0,
            texture: None,
            layers: [None; 6],
            normal_map: None,
            shading,
            painted: false,
        });
        scene.instances.push(instance(&Transform::IDENTITY));
        scene.lods.push(Lods::ONE);
        first_index += indices.len() as u32;
    }
}

/// Every section of every LOD of the mesh asset `mesh`, each with its material's
/// [`look`], from the store, and when its LODs take over; the textures shaders bind
/// themselves are `shared`'s (asphalt's noise where its material names none). A
/// section whose material is out of range is drawn grey. A mesh whose lod group can't
/// be read keeps its first LOD only, drawn at any distance; one whose later LOD can't
/// be read keeps the LODs before it. [`plan`] then [`decode`], on one thread.
pub fn lods(meshes: &mut Meshes, mesh: &Mesh, shared: ShaderTextures) -> frostbite::Result<Model> {
    let plan = plan(meshes, mesh)?;
    let store = meshes.store();
    decode(plan, &mut store.entries()?, store, shared)
}

/// What [`decode`] needs of a mesh asset to make its [`Model`], found by [`plan`].
#[derive(Debug)]
pub struct Plan {
    switches: Switches,
    /// The mesh's materials, as its asset names them: a car's are filled in from
    /// their shaders before decoding ([`frostbite::carshaders`]).
    pub materials: Vec<Material>,
    /// The LODs to decode, each with its number, until one fails: the first an
    /// install keeps, then as many as the mesh switches between.
    lods: Vec<(u8, frostbite::mesh::Lod, frostbite::Result<StoredChunk>)>,
}

/// The mesh asset `mesh`'s set, LOD switches and materials, and its LODs' chunks as
/// `meshes` read them ahead: the reads [`lods`] makes in one order, so that
/// [`decode`], the decompressing and decoding, can run on other threads.
pub fn plan(meshes: &mut Meshes, mesh: &Mesh) -> frostbite::Result<Plan> {
    let set = meshes.by_partition(&mesh.partition)?;
    if set.lods.is_empty() {
        return Err(frostbite::Error(format!("{}: no LODs", mesh.name)));
    }
    let switches = meshes.switches(&mesh.partition).unwrap_or(Switches::NEVER);
    // A mesh whose lod group can't be read draws one LOD.
    let wanted = if switches == Switches::NEVER {
        1
    } else {
        set.lods.len().min(usize::from(u8::MAX))
    };
    let materials = meshes.materials(&mesh.partition)?;
    // An install can leave out a mesh's first LODs (their chunks can't be read): it is
    // drawn from the first it has, at their distances too ([`Lods::first`]).
    let lods: Vec<_> = set
        .lods
        .into_iter()
        .take(u8::MAX.into())
        .enumerate()
        .skip_while(|(_, lod)| meshes.left_out(lod))
        .take(wanted)
        .map(|(k, lod)| {
            let chunk = meshes.stored_chunk(&lod);
            (k as u8, lod, chunk)
        })
        .collect();
    if lods.is_empty() {
        return Err(frostbite::Error(format!(
            "{}: every LOD is left out of this install",
            mesh.name
        )));
    }
    Ok(Plan {
        switches,
        materials,
        lods,
    })
}

/// The model [`plan`] found, its chunks decompressed by `entries` (one of `store`'s,
/// the thread's own); with `shared` as in [`lods`]. The first LOD that fails
/// fails the mesh; a later one ends it, the LODs before drawn on past its distance.
pub fn decode(
    plan: Plan,
    entries: &mut Entries,
    store: &Store,
    shared: ShaderTextures,
) -> frostbite::Result<Model> {
    let mut sections = Vec::new();
    for (n, (k, lod, chunk)) in plan.lods.iter().enumerate() {
        let read = chunk
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|c| c.read(entries));
        match read.and_then(|data| lod_sections(store, &plan.materials, lod, *k, &data, shared)) {
            Ok(s) => sections.extend(s),
            Err(e) if n == 0 => return Err(e),
            Err(_) => break,
        }
    }
    Ok(Model {
        sections,
        switches: plan.switches,
    })
}

/// Whether the section named `section` is the police helicopter's slow-motion rotor
/// blades (`RotorSlowmotionBlur_*`), which nfsh doesn't draw: by its name it is for
/// slow motion, which nfsh has none of. Its blurred discs (`RotorBlurred_*`,
/// `TailRotorBlurred_*`) are drawn see-through ([`Shading::Blend`]) and its blades
/// modelled in its parts are drawn, both turning (`heli.rs`; decided by Claude).
pub fn rotor_slow_motion_blur(section: &str) -> bool {
    section
        .to_ascii_lowercase()
        .starts_with("rotorslowmotionblur")
}

/// The sections of `lod`, the `k`th LOD of a mesh with `materials`, from its chunk
/// `data`, less those that only cast a shadow ([`frostbite::texture::shadow_only`]),
/// and its depth-only copy
/// ([`frostbite::mesh::Section::depth_only`]) where it has sections to draw besides.
fn lod_sections(
    store: &Store,
    materials: &[Material],
    lod: &frostbite::mesh::Lod,
    k: u8,
    data: &[u8],
    shared: ShaderTextures,
) -> frostbite::Result<Vec<Section>> {
    // The depth-only copy repeats the named sections: drawn, it was grey under
    // their textures and cast every shadow twice. Kept only where it is all the
    // LOD has, so no mesh goes missing.
    let shaded = lod.sections.iter().any(|s| !s.depth_only());
    lod.sections
        .iter()
        .filter(|s| !(shaded && s.depth_only()))
        .filter_map(|s| {
            let material = materials.get(s.material as usize);
            let shader = material
                .and_then(|m| m.shader)
                .and_then(|g| store.partition_name(&g))
                .unwrap_or_default();
            // Shadow casters are never seen: not decoded, not drawn, not solid. Nor
            // are cat's eyes without both their textures: as grey crosses they were
            // solid walls (2026-12-05).
            let bare_cat_eyes = frostbite::texture::cat_eyes(shader)
                && !material
                    .is_some_and(|m| m.texture("SMD").is_some() && m.texture("Normal").is_some());
            if frostbite::texture::shadow_only(shader)
                || bare_cat_eyes
                || material.is_some_and(|m| car_light_bar_glass(shader, m))
                || rotor_slow_motion_blur(&s.name)
            {
                return None;
            }
            let car = material.and_then(|m| car_look(shader, &s.name, m));
            let shore =
                (shader == frostbite::water::SHORE_SHADER).then_some((None, Shading::Shore));
            let tint = material
                .and_then(|m| tint_only(shader, m))
                .map(|t| (None, t));
            let look = car
                .map(|c| (c.texture, c.shading))
                .or(shore)
                .or(tint)
                .or_else(|| {
                    material
                        .and_then(|m| look(shader, m))
                        .map(|(t, s)| (Some(t), s))
                });
            let second = car.is_some_and(|c| c.second);
            let painted = car.is_some() && car_paint(shader);

            let (layers, normal_map) = section_maps(look.map(|l| l.1), material, shared);
            Some(lod.section(s, data).map(|mut geometry| {
                if second && geometry.uvs2.is_some() {
                    geometry.uvs = geometry.uvs2.take();
                }
                // The livery is laid out on the third coordinates (TEXCOORD2), the
                // flakes on the second (TEXCOORD1), which take the third's place.
                if matches!(look, Some((_, Shading::Livery { .. }))) {
                    geometry.uvs = geometry.uvs3.take();
                    geometry.uvs3 = geometry.uvs2.clone();
                }
                if matches!(look, Some((_, Shading::TwoLayer(_)))) {
                    (geometry.uvs, geometry.uvs2) =
                        two_layer_uvs(geometry.uvs.take(), geometry.uvs2.take());
                    geometry.uvs3 = None;
                }
                Section {
                    lod: k,
                    geometry,
                    texture: look.and_then(|l| l.0),
                    layers,
                    normal_map,
                    shading: look.map(|l| l.1).unwrap_or_default(),
                    painted,
                }
            }))
        })
        .collect()
}

/// Whether `shader` draws a car's paint.
fn car_paint(shader: &str) -> bool {
    let name = shader.rsplit('/').next().unwrap_or(shader);
    name.to_ascii_lowercase().contains("carpaint")
}

/// The other textures a section of `shading` and `material` draws with, beside its
/// colour: its [`Draw::layers`] and its normal map.
fn section_maps(
    shading: Option<Shading>,
    material: Option<&Material>,
    shared: ShaderTextures,
) -> ([Option<[u8; 16]>; 6], Option<[u8; 16]>) {
    match (shading, material) {
        // The dirt's colour in the shoulder's place, which its shader has not, and
        // its normal map.
        (Some(Shading::Asphalt(a)), Some(m)) if a.dirt.is_some() => {
            let mut layers = asphalt_layers(m, shared.noise);
            layers[5] = m.texture("Dirt_BG_Diffuse");
            (layers, m.texture("Dirt_BG_Normal"))
        }
        (Some(Shading::Asphalt(_)), Some(m)) => (asphalt_layers(m, shared.noise), None),
        // The paint's trim swatches beside its livery, and its flakes.
        (Some(Shading::Livery { .. }), Some(m)) => {
            let mut layers = [None; 6];
            layers[0] = m.texture(CAR_TRIM_SWATCHES);
            (layers, m.texture(CAR_PAINT_FLAKES))
        }
        // The trim's metal map beside its swatches.
        (Some(Shading::Swatch), Some(m)) => {
            let mut layers = [None; 6];
            layers[0] = m.texture(CAR_SWATCH_METAL);
            (layers, None)
        }
        (
            Some(
                Shading::Grey { .. }
                | Shading::Solid { .. }
                | Shading::Tint { .. }
                | Shading::Livery { .. },
            ),
            _,
        ) => ([None; 6], None),
        (Some(Shading::Vista), Some(m)) => ([None; 6], m.texture("_NT")),
        (Some(Shading::Structure), Some(m)) => ([None; 6], m.texture("_NS")),
        // The background's colour and normal map.
        (Some(Shading::TwoLayer(_)), Some(m)) => {
            let mut layers = [None; 6];
            layers[0] = m.texture("backgroundBasecolor");
            (layers, m.texture("backgroundNormal"))
        }
        // The lettering, and the SMD whose blue masks the panel's tint.
        (Some(Shading::Lettered(l)), Some(m)) => {
            let mut layers = [None; 6];
            layers[0] = m.texture("EmissiveColor");
            if l.masked {
                layers[1] = m.texture("SMD");
            }
            (layers, m.texture("Normal"))
        }
        // The tiling layer's colour and normal map, then the break surface's.
        (Some(Shading::Trunk(t)), Some(m)) => {
            let mut layers = [None; 6];
            if t.blend {
                layers[0] = m.texture("Diffuse_Tiling");
                layers[1] = m.texture("Normal_Tiling");
            }
            if t.broken {
                [layers[2], layers[3]] = shared.trunk_break;
            }
            (layers, m.texture("Normal"))
        }
        // The Normal, whose alpha covers, beside the SMD.
        (Some(Shading::CatEye { .. }), Some(m)) => {
            let mut layers = [None; 6];
            layers[0] = m.texture("Normal");
            (layers, m.texture("Normal"))
        }
        // The SMD, whose blue its coverage reads.
        (Some(Shading::Parallax(p)), Some(m)) if p.reads_smd() => {
            let mut layers = [None; 6];
            layers[0] = m.texture("SMD");
            (layers, m.texture("Normal"))
        }
        // The tyre's tread and lettering.
        (Some(Shading::Tyre { .. }), Some(m)) => {
            ([None; 6], CAR_TYRE_NORMAL.iter().find_map(|n| m.texture(n)))
        }
        _ => ([None; 6], material.and_then(|m| m.texture("Normal"))),
    }
}

/// A view of the whole scene from above one corner of its bounds, looking at the
/// middle; at the origin looking along +z when there is nothing to look at.
pub fn overview(scene: &Scene, width: u32, height: u32) -> crate::Camera {
    let Some((min, max)) = scene.bounds else {
        return crate::Camera::new([0.0; 3], 0.0, 0.0, width, height);
    };
    let centre = [0, 1, 2].map(|k| (min[k] + max[k]) / 2.0);
    let size = (max[0] - min[0]).max(max[2] - min[2]).max(1.0);
    let eye = [
        centre[0] - size * 0.45,
        max[1] + size * 0.3,
        centre[2] - size * 0.45,
    ];
    crate::Camera::looking_at(eye, centre, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use frostbite::level::Placement;
    use frostbite::texture::TextureParameter;

    fn mesh(name: &str) -> Mesh {
        Mesh {
            name: name.into(),
            kind: "RigidMeshAsset".into(),
            partition: [0; 16],
        }
    }

    fn at(mesh: usize, x: f32) -> Placement {
        let mut transform = Transform::IDENTITY;
        transform.trans = [x, 0.0, 0.0];
        Placement {
            mesh,
            transform,
            meets: Meets::Stops,
        }
    }

    #[test]
    fn a_models_parts_are_taken_out_to_be_placed_apart() {
        let two = Section {
            geometry: Geometry {
                positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [9.0; 3]],
                indices: vec![0, 1, 2, 3, 1, 2],
                parts: Some(vec![0, 0, 0, 6]),
                ..Geometry::default()
            },
            lod: 1,
            ..Section::default()
        };
        let mut model = Model::whole(vec![two, triangle()]);
        let tail = model.take_parts(|p| p == 6);
        assert_eq!(tail.sections.len(), 1);
        assert_eq!(tail.sections[0].lod, 1);
        assert_eq!(tail.sections[0].geometry.positions[0], [9.0; 3]);
        assert_eq!(model.sections.len(), 2);
        assert_eq!(model.sections[0].geometry.indices, vec![0, 1, 2]);
        // Nothing on a part: nothing taken, nothing lost.
        assert!(model.take_parts(|p| p == 3).sections.is_empty());
        assert_eq!(model.sections.len(), 2);
    }

    fn triangle() -> Section {
        Section {
            geometry: Geometry {
                positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                indices: vec![0, 1, 2],
                ..Geometry::default()
            },
            ..Section::default()
        }
    }

    /// A triangle with texture coordinates, coloured by `texture` as `shading` says.
    fn textured(texture: u8, shading: Shading) -> Section {
        let mut s = triangle();
        s.geometry.uvs = Some(vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        s.texture = Some([texture; 16]);
        s.shading = shading;
        s
    }

    /// Its slow-motion blades are left out; its blurred discs are drawn blended by
    /// their colour map's alpha.
    #[test]
    fn the_helicopters_rotor_blurs_blend_and_its_slow_motion_blades_are_left_out() {
        assert!(rotor_slow_motion_blur("RotorSlowmotionBlur_Low"));
        assert!(!rotor_slow_motion_blur("RotorBlurred_Max"));
        assert!(!rotor_slow_motion_blur("TailRotorBlurred_Max"));
        assert!(!rotor_slow_motion_blur("M_Parts_Max"));
        assert!(!rotor_slow_motion_blur(""));
        let disc = Material {
            textures: vec![TextureParameter {
                name: "Diffuse".into(),
                texture: Some([4; 16]),
            }],
            ..Material::default()
        };
        assert_eq!(
            car_look(
                "Vehicles/Shaders/HS_PBR_Rotor_Max",
                "RotorBlurred_Max",
                &disc
            ),
            Some(CarLook {
                texture: Some([4; 16]),
                shading: Shading::Blend,
                second: false,
            })
        );
        assert_eq!(
            car_look(
                "vehicles/shaders/hs_pbr_rotor_max",
                "",
                &Material::default()
            ),
            None,
            "no colour map, no look"
        );
    }

    /// A lettered panel keeps its material's values, else its shader's defaults, and
    /// takes its atlas, and its SMD only where that masks the tint; without its atlas or
    /// the second coordinates it is its panel alone.
    #[test]
    fn a_lettered_sign_takes_its_atlas_and_its_mask() {
        let texture = |name: &str, k: u8| TextureParameter {
            name: name.into(),
            texture: Some([k; 16]),
        };
        let sign = Material {
            textures: vec![
                texture("Diffuse", 1),
                texture("Normal", 2),
                texture("SMD", 3),
                texture("EmissiveColor", 4),
            ],
            ..Material::default()
        };
        let plain = Lettered {
            tint: [1.0; 3],
            masked: false,
            tiling: [1.0; 2],
            studs: 150.0,
            far: 1000.0,
            fade: [30.0, 370.0],
        };
        let look = look(LETTERED, &sign).unwrap();
        assert_eq!(look, ([1; 16], Shading::Lettered(plain)));
        let maps = |s, m| section_maps(Some(s), Some(m), ShaderTextures::default());
        let (layers, normal) = maps(look.1, &sign);
        assert_eq!(layers[..2], [Some([4; 16]), None]);
        assert_eq!(normal, Some([2; 16]));
        let entrance = Material {
            vectors: vec![
                ("EmissiveIntensity".into(), [50.0, 0.0, 0.0, 0.0]),
                ("colorTint".into(), [0.0, 0.5, 0.25, 1.0]),
            ],
            bools: vec![("useMask".into(), true)],
            ..sign.clone()
        };
        let look = super::look(LETTERED, &entrance).unwrap();
        let masked = Lettered {
            tint: [0.0, 0.5, 0.25],
            masked: true,
            studs: 50.0,
            ..plain
        };
        assert_eq!(look.1, Shading::Lettered(masked));
        let (layers, _) = maps(look.1, &entrance);
        assert_eq!(layers[..2], [Some([4; 16]), Some([3; 16])]);

        let built = |layers: [Option<[u8; 16]>; 6], second: bool| {
            let mut section = textured(1, Shading::Lettered(masked));
            section.geometry.uvs2 = second.then(|| section.geometry.uvs.clone().unwrap());
            section.layers = layers;
            let zone = Zone {
                meshes: vec![mesh("sign")],
                placements: vec![at(0, 0.0)],
                ..Zone::default()
            };
            build(&zone, |_| Ok(Model::whole(vec![section.clone()]))).draws[0].shading
        };
        assert_eq!(built(layers, true), Shading::Lettered(masked));
        assert_eq!(built(layers, false), Shading::Colour);
        assert_eq!(built([None; 6], true), Shading::Colour);
        let mut unmasked = layers;
        unmasked[1] = None;
        assert_eq!(
            built(unmasked, true),
            Shading::Lettered(Lettered {
                studs: 50.0,
                ..plain
            })
        );
    }

    /// Cat's eyes are their SMD as the colour, their Normal beside it (its alpha
    /// covers) and as the normal map, at the shader's `retroReflectiveSwitch` unless
    /// the material sets one; without their SMD they have no look.
    #[test]
    fn cat_eyes_glint_from_their_smd_and_cover_by_their_normals_alpha() {
        let shader = "wstroads/cateyes_retroreflective_tintd_opacity";
        let texture = |name: &str, k: u8| TextureParameter {
            name: name.into(),
            texture: Some([k; 16]),
        };
        let eyes = Material {
            textures: vec![texture("SMD", 1), texture("Normal", 2)],
            ..Material::default()
        };
        let look = look(shader, &eyes).unwrap();
        assert_eq!(look, ([1; 16], Shading::CatEye { switch: 15_000.0 }));
        let (layers, normal) = section_maps(Some(look.1), Some(&eyes), ShaderTextures::default());
        assert_eq!(
            (layers[0], layers[1], normal),
            (Some([2; 16]), None, Some([2; 16]))
        );
        let brighter = Material {
            vectors: vec![("retroReflectiveSwitch".into(), [30_000.0, 0.0, 0.0, 0.0])],
            ..eyes.clone()
        };
        assert_eq!(
            super::look(shader, &brighter).unwrap().1,
            Shading::CatEye { switch: 30_000.0 }
        );
        let bare = Material {
            textures: vec![texture("Normal", 2)],
            ..Material::default()
        };
        assert_eq!(super::look(shader, &bare), None);
    }

    /// A cop's bulbs glow each vertex colour channel's colour (r, g red; b, a blue)
    /// at the shader's strength, dark until lit; its bar's blue-tinted glass is left
    /// out, other light glass not.
    #[test]
    fn a_cops_bulbs_glow_by_channel_and_its_bar_glass_is_left_out() {
        let red = [0.79, 0.014, 0.013, 0.0];
        let blue = [0.012, 0.032, 0.687, 0.0];
        let bulbs = Material {
            vectors: vec![
                ("EmissiveStrenght".into(), [20000.0, 0.0, 0.0, 0.0]),
                ("Color1".into(), blue),
                ("Color2".into(), blue),
                ("Color3".into(), red),
                ("Color4".into(), red),
            ],
            textures: vec![TextureParameter {
                name: "shared_car_copprops_lights_d".into(),
                texture: Some([5; 16]),
            }],
            ..Material::default()
        };
        let look = car_look(
            "vehicles/shaders/cs_pbr_coplight_max",
            "M_CopLights_Max",
            &bulbs,
        )
        .unwrap();
        assert_eq!(look.texture, Some([5; 16]));
        let Shading::CopLight(mut c) = look.shading else {
            panic!("{look:?}");
        };
        let (r, b) = ([0.79, 0.014, 0.013], [0.012, 0.032, 0.687]);
        assert_eq!(c.colours, [r, r, b, b]);
        assert!(c.glow().iter().all(|g| g[3] == 0.0), "dark");
        c.lights = [3.0, 3.0, 0.0, 0.0];
        assert_eq!(c.glow()[0], [0.79, 0.014, 0.013, 60000.0]);
        assert_eq!(c.glow()[2][3], 0.0);

        let glass = |head: [f32; 4]| Material {
            vectors: vec![("HeadLightColor".into(), head)],
            ..Material::default()
        };
        let lightglass = "vehicles/shaders/cs_pbr_lightglass_max";
        assert!(car_light_bar_glass(
            lightglass,
            &glass([0.0066, 0.0028, 0.787, 1.0])
        ));
        assert!(!car_light_bar_glass(
            lightglass,
            &glass([0.607, 0.671, 0.682, 0.0])
        ));
        assert!(!car_light_bar_glass(
            "vehicles/shaders/cs_pbr_glass_max",
            &glass([0.0, 0.0, 1.0, 0.0])
        ));
    }

    #[test]
    fn a_cars_materials_are_drawn_in_their_shaders_colours_and_maps() {
        let m = |vectors: &[(&str, [f32; 4])], textures: &[(&str, u8)]| Material {
            vectors: vectors.iter().map(|&(n, v)| (n.into(), v)).collect(),
            textures: (textures.iter())
                .map(|&(n, t)| TextureParameter {
                    name: n.into(),
                    texture: Some([t; 16]),
                })
                .collect(),
            ..Material::default()
        };
        let look = |shader: &str, section: &str, m: &Material| {
            car_look(&format!("Vehicles/Shaders/{shader}"), section, m)
                .map(|l| (l.texture, l.shading, l.second))
        };
        let solid = |colour| Some((None, Shading::Solid { colour }, false));
        let paint = m(&[("Ext_Carpaint_Diffuse", [0.443, 0.086, 0.01, 1.0])], &[]);
        assert_eq!(
            look("CS_PBR_CarPaint_Max", "M_Carpaint_Max", &paint),
            solid([0.443, 0.086, 0.01])
        );
        // Under its livery, read at the third coordinates.
        let mut liveried = paint.clone();
        liveried.textures.push(TextureParameter {
            name: frostbite::carshaders::LIVERY.into(),
            texture: Some([8; 16]),
        });
        assert_eq!(
            look("CS_PBR_CarPaint_Max", "M_Carpaint_Max", &liveried),
            Some((
                Some([8; 16]),
                Shading::Livery {
                    paint: [0.443, 0.086, 0.01],
                    swatches: 0.0,
                    row: 0.0,
                    flakes: false,
                },
                false
            ))
        );
        // Its type's row: the GT-R's `Material` x, 0.19, times 16.
        let mut typed = liveried.clone();
        typed.vectors.extend([
            ("IndexMulitplier".into(), [16.0, 0.0, 0.0, 0.0]),
            ("Ext_Carpaint_Material".into(), [0.19, 0.0, 0.0, 0.0]),
        ]);
        assert!(matches!(
            look("CS_PBR_CarPaint_Max", "M_Carpaint_Max", &typed),
            Some((_, Shading::Livery { row: 3.0, .. }, _))
        ));
        // With its trim's swatches, as many as its SwatchNum says.
        let mut trimmed = liveried.clone();
        trimmed
            .vectors
            .push(("SwatchNum".into(), [256.0, 0.0, 0.0, 0.0]));
        trimmed.textures.push(TextureParameter {
            name: CAR_TRIM_SWATCHES.into(),
            texture: Some([9; 16]),
        });
        assert!(matches!(
            look("CS_PBR_CarPaint_Max", "M_Carpaint_Max", &trimmed),
            Some((
                _,
                Shading::Livery {
                    swatches: 256.0,
                    ..
                },
                _
            ))
        ));
        // With its flakes, which ride as its normal map beside the swatches.
        let mut flaked = trimmed.clone();
        flaked.textures.push(TextureParameter {
            name: CAR_PAINT_FLAKES.into(),
            texture: Some([10; 16]),
        });
        let Some((_, shading, _)) = look("CS_PBR_CarPaint_Max", "M_Carpaint_Max", &flaked) else {
            panic!("no look for the flaked paint");
        };
        assert!(matches!(shading, Shading::Livery { flakes: true, .. }));
        let (layers, normal_map) =
            section_maps(Some(shading), Some(&flaked), ShaderTextures::default());
        assert_eq!((layers[0], normal_map), (Some([9; 16]), Some([10; 16])));
        let caliper = m(&[("Ext_Caliper_Diffuse", [0.3, 0.1, 0.0, 1.0])], &[]);
        assert_eq!(
            look("cs_pbr_caliper_high", "", &caliper),
            solid([0.3, 0.1, 0.0])
        );
        let glass = m(
            &[
                ("C_ClearGlass", [0.9; 4]),
                ("C_RedGlass", [0.8, 0.0, 0.0, 0.0]),
                ("C_OrangeGlass", [0.7, 0.2, 0.0, 0.0]),
            ],
            &[],
        );
        assert_eq!(
            look("Roboto/CS_LGlass", "M_LGlass_InnerRed_Max", &glass),
            solid([0.8, 0.0, 0.0])
        );
        assert_eq!(
            look("Roboto/CS_LGlass", "M_LGlass_InnerClear_Low", &glass),
            solid([0.9; 3])
        );
        let window = |tint: f32| Some((None, Shading::Glass { tint }, false));
        assert_eq!(
            look("cs_pbr_glass_max", "", &paint),
            window(1.0),
            "clear unset"
        );
        let tinted = m(&[("Ext_WindowTint", [0.9; 4])], &[]);
        assert_eq!(look("cs_pbr_glass_max", "", &tinted), window(0.9));
        // A tyre is its rubber by its metal map, at the second coordinates; the
        // rubber alone without the map.
        assert_eq!(look("cs_pbr_tire_max", "", &paint), solid(CAR_RUBBER));
        let tyre = m(
            &[],
            &[("shared_tire_01_regular_n", 8), ("shared_tire_01_m", 9)],
        );
        let rubber = |t: u8| Some((Some([t; 16]), Shading::Tyre { colour: CAR_RUBBER }, true));
        assert_eq!(look("cs_pbr_tire_max", "", &tyre), rubber(9));
        // The tyre's own map first.
        let own = m(&[], &[("A_Smoothness", 10), ("shared_tire_01_m", 9)]);
        assert_eq!(look("cs_pbr_tire_max", "", &own), rubber(10));
        // Bent by its normal map, its own (its mesh's override) first, else its
        // shader's.
        let maps = |m: &Material| {
            section_maps(
                Some(Shading::Tyre { colour: CAR_RUBBER }),
                Some(m),
                ShaderTextures::default(),
            )
        };
        assert_eq!(maps(&tyre), ([None; 6], Some([8; 16])));
        let own = m(&[], &[("A_normal", 11), ("shared_tire_01_regular_n", 8)]);
        assert_eq!(maps(&own), ([None; 6], Some([11; 16])));
        assert_eq!(maps(&paint), ([None; 6], None));
        // Its own map first, else the one map its shader binds; the trim's swatches
        // at the second coordinates.
        let badge = m(
            &[],
            &[("T_Normalmap", 1), ("T_Diffuse", 2), ("noisemap", 3)],
        );
        assert_eq!(
            look("cs_pbr_badge_max", "", &badge),
            Some((Some([2; 16]), Shading::Colour, false))
        );
        let chassis = m(
            &[],
            &[("shared_car_chassis_d", 4), ("shared_car_chassis_n", 5)],
        );
        assert_eq!(
            look("cs_pbr_chassis_max", "", &chassis),
            Some((Some([4; 16]), Shading::Colour, false))
        );
        let trim = m(&[], &[("swatches_d", 6), ("swatches_m", 7)]);
        assert_eq!(
            look("cs_pbr_opaque_max", "", &trim),
            Some((Some([6; 16]), Shading::Swatch, true))
        );
        let no_metal = m(&[], &[("swatches_d", 6)]);
        assert_eq!(
            look("cs_pbr_opaque_max", "", &no_metal),
            Some((Some([6; 16]), Shading::Colour, true)),
            "its swatches' colour as it is"
        );
        let two = m(&[], &[("a_d", 6), ("b_d", 7)]);
        assert_eq!(
            look("cs_pbr_opaque_max", "", &two),
            None,
            "which is unclear"
        );
        assert_eq!(car_look("shaders/props", "", &badge), None, "not a car's");
    }

    #[test]
    fn one_colour_is_drawn_without_a_texture() {
        let mut s = triangle();
        s.shading = Shading::Solid {
            colour: [0.5, 0.1, 0.0],
        };
        let zone = Zone {
            meshes: vec![mesh("paint")],
            placements: vec![at(0, 0.0)],
            ..Zone::default()
        };
        let scene = build(&zone, |_| Ok(Model::whole(vec![s.clone()])));
        assert_eq!(scene.draws[0].texture, None);
        assert_eq!(
            scene.draws[0].shading,
            Shading::Solid {
                colour: [0.5, 0.1, 0.0]
            }
        );
    }

    #[test]
    fn normals_are_signed_bytes_marked_present() {
        assert_eq!(normal([1.0, 0.0, -1.0]), [127, 0, -127, 127]);
        assert_eq!(normal([0.6, -0.8, 0.0]), [76, -102, 0, 127]);
    }

    #[test]
    fn tangents_carry_the_bitangent_sign() {
        let frame = |sign| frostbite::mesh::Frame {
            normal: [0.0, 1.0, 0.0],
            tangent: [0.6, 0.0, -0.8],
            sign,
        };
        assert_eq!(tangent(&frame(1.0)), [76, 0, -102, 127]);
        assert_eq!(tangent(&frame(-1.0)), [76, 0, -102, -127]);
    }

    #[test]
    fn a_normal_map_is_drawn_only_where_a_frame_bends_it() {
        let frames = Some(vec![
            frostbite::mesh::Frame {
                normal: [0.0, 0.0, 1.0],
                tangent: [1.0, 0.0, 0.0],
                sign: -1.0,
            };
            3
        ]);
        let mapped = |frames: Option<Vec<frostbite::mesh::Frame>>| {
            let mut s = textured(1, Shading::Colour);
            s.normal_map = Some([2; 16]);
            s.geometry.frames = frames;
            s
        };
        let mut no_uvs = mapped(frames.clone());
        no_uvs.geometry.uvs = None;
        let zone = Zone {
            meshes: vec![mesh("framed"), mesh("plain"), mesh("no uvs")],
            placements: vec![at(0, 0.0), at(1, 0.0), at(2, 0.0)],
            ..Zone::default()
        };
        let scene = build(&zone, |m| {
            Ok(Model::whole(vec![match m.name.as_str() {
                "framed" => mapped(frames.clone()),
                "plain" => mapped(None),
                _ => no_uvs.clone(),
            }]))
        });
        let maps: Vec<_> = scene.draws.iter().map(|d| d.normal_map).collect();
        assert_eq!(maps, [Some(1), None, None]);
        assert_eq!(scene.textures, [[1; 16], [2; 16]]);
        assert_eq!(scene.tangents.len(), scene.positions.len());
        assert_eq!(
            scene.tangents[..4],
            [
                [127, 0, 0, -127],
                [127, 0, 0, -127],
                [127, 0, 0, -127],
                [0; 4]
            ]
        );
    }

    #[test]
    fn sections_without_frames_take_no_normal() {
        let mut framed = triangle();
        framed.geometry.frames = Some(vec![
            frostbite::mesh::Frame {
                normal: [0.0, 0.0, 1.0],
                tangent: [1.0, 0.0, 0.0],
                sign: 1.0,
            };
            3
        ]);
        let zone = Zone {
            meshes: vec![mesh("plain"), mesh("framed")],
            placements: vec![at(0, 0.0), at(1, 0.0)],
            ..Zone::default()
        };
        let scene = build(&zone, |m| {
            Ok(Model::whole(vec![if m.name == "framed" {
                framed.clone()
            } else {
                triangle()
            }]))
        });
        assert_eq!(scene.normals.len(), scene.positions.len());
        assert_eq!(
            scene.normals,
            [
                [0; 4],
                [0; 4],
                [0; 4],
                [0, 0, 127, 127],
                [0, 0, 127, 127],
                [0, 0, 127, 127]
            ]
        );
    }

    #[test]
    fn normals_without_a_frame_light_without_a_tangent() {
        let mut lit = triangle();
        lit.geometry.normals = Some(vec![[0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [0.0; 3]]);
        let zone = Zone {
            meshes: vec![mesh("lit")],
            placements: vec![at(0, 0.0)],
            ..Zone::default()
        };
        let scene = build(&zone, |_| Ok(Model::whole(vec![lit.clone()])));
        // The zero normal (never seen) takes the triangle's.
        assert_eq!(scene.normals, [[0, 127, 0, 127], [0, 0, -127, 127], [0; 4]]);
        assert_eq!(scene.tangents, [[0; 4]; 3]);
    }

    fn draw(first_index: u32, vertex_offset: i32, first_instance: u32, instances: u32) -> Draw {
        Draw {
            first_index,
            index_count: 3,
            vertex_offset,
            first_instance,
            instance_count: instances,
            lod: 0,
            texture: None,
            layers: [None; 6],
            normal_map: None,
            shading: Shading::Colour,
            painted: false,
        }
    }

    #[test]
    fn packs_meshes_once_and_placements_as_instances() {
        let zone = Zone {
            meshes: vec![mesh("a"), mesh("b"), mesh("unplaced")],
            placements: vec![at(1, 10.0), at(0, 0.0), at(1, 20.0)],
            ..Zone::default()
        };
        let mut loaded = Vec::new();
        let scene = build(&zone, |m| {
            loaded.push(m.name.clone());
            // b has two sections, each drawn on its own, from its own first vertex.
            Ok(Model::whole(match m.name.as_str() {
                "b" => vec![triangle(), triangle()],
                _ => vec![triangle()],
            }))
        });
        assert_eq!(loaded, ["a", "b"]);
        assert_eq!(scene.positions.len(), 9);
        assert_eq!(scene.uvs, [[0.0; 2]; 9]);
        assert_eq!(scene.colours, [[255; 4]; 9]);
        assert_eq!(scene.indices, [0, 1, 2, 0, 1, 2, 0, 1, 2]);
        assert_eq!(
            scene.draws,
            [draw(0, 0, 0, 1), draw(3, 3, 1, 2), draw(6, 6, 1, 2)]
        );
        // b's instances in placement order, the translation in each row's last value.
        assert_eq!(scene.instances[1][3], 10.0);
        assert_eq!(scene.instances[2][3], 20.0);
        assert_eq!(scene.instances[2][..3], [1.0, 0.0, 0.0]);
        assert_eq!(scene.triangles(), 1 + 2 * 2);
        assert!(scene.textures.is_empty());
        assert_eq!(scene.bounds, Some(([0.0; 3], [20.0, 0.0, 0.0])));
        assert!(scene.failed.is_empty());
    }

    /// Two meshes over two zones and a car in none: each part draws what stands in it,
    /// from its own vertices, and the cars' part keeps every instance's index.
    #[test]
    fn a_zones_part_is_its_own_placements_and_their_vertices() {
        let zone = Zone {
            meshes: vec![mesh("a"), mesh("b")],
            placements: vec![at(0, 0.0), at(1, 10.0), at(1, 20.0), at(1, 30.0)],
            ..Zone::default()
        };
        let mut scene = build(&zone, |m| {
            let mut t = textured(7, Shading::Colour);
            t.geometry.positions[0][1] = if m.name == "b" { 5.0 } else { 1.0 };
            Ok(Model::whole(vec![t]))
        });
        scene.zones = vec![4, 4, 9, 4];
        let mut there = Transform::IDENTITY;
        there.trans = [99.0, 0.0, 0.0];
        let car = place(&mut scene, "car", Model::whole(vec![triangle()]), &there);
        assert_eq!(car, Some(4));
        assert_eq!(zones(&scene), [4, 9]);
        let placed = |s: &Scene| s.instances.iter().map(|i| i[3]).collect::<Vec<_>>();

        let first = part(&scene, Some(4));
        assert_eq!(placed(&first), [0.0, 10.0, 30.0]);
        assert_eq!(first.positions, scene.positions[..6]);
        assert_eq!(first.uvs, scene.uvs[..6]);
        assert_eq!(first.indices, [0, 1, 2, 0, 1, 2]);
        let runs = |s: &Scene| {
            (s.draws.iter())
                .map(|d| (d.vertex_offset, d.first_instance, d.instance_count))
                .collect::<Vec<_>>()
        };
        assert_eq!(runs(&first), [(0, 0, 1), (3, 1, 2)]);
        assert_eq!(first.lods.len(), 3);
        assert_eq!(first.textures, scene.textures);
        assert_eq!(first.draws[1].texture, scene.draws[1].texture);

        let second = part(&scene, Some(9));
        assert_eq!(placed(&second), [20.0]);
        assert_eq!(second.positions, scene.positions[3..6]);
        assert_eq!(runs(&second), [(0, 0, 1)]);

        let cars = part(&scene, None);
        assert_eq!(cars.instances, scene.instances);
        assert_eq!(runs(&cars), [(0, 4, 1)]);
        assert_eq!(cars.positions, scene.positions[6..]);
        // A zone nothing stands in, and a draw past the vertices: nothing, no panic.
        assert!(part(&scene, Some(5)).draws.is_empty());
        scene.positions.truncate(1);
        assert!(part(&scene, Some(4)).draws.is_empty());
    }

    /// A second car draws the first's vertices and indices, in its own paint where it is
    /// painted, and so does the cars' part.
    #[test]
    fn a_car_placed_again_shares_the_firsts_meshes_in_its_own_paint() {
        let (red, blue, trim) = ([0.8, 0.1, 0.1], [0.1, 0.1, 0.9], [0.8, 0.1, 0.1]);
        let solid = |colour, painted| Section {
            shading: Shading::Solid { colour },
            painted,
            ..triangle()
        };
        let body = Model::whole(vec![solid(red, true), solid(trim, false)]);
        let mut scene = Scene::default();
        let at = Transform::IDENTITY;
        assert_eq!(place_again(&mut scene, 0, None), None, "nothing to share");
        let first = place(&mut scene, "car", body, &at).unwrap();
        let wheel = place(&mut scene, "wheel", Model::whole(vec![triangle()]), &at).unwrap();
        let (vertices, indices) = (scene.positions.clone(), scene.indices.clone());

        let second = place_again(&mut scene, first, Some(blue)).unwrap();
        let third = place_again(&mut scene, second, None).unwrap();
        assert_eq!((first, wheel, second, third), (0, 1, 2, 3));
        assert_eq!((&scene.positions, &scene.indices), (&vertices, &indices));
        assert_eq!((scene.instances.len(), scene.lods.len()), (4, 4));
        assert_eq!(scene.driven, [false; 4]);

        let cars = part(&scene, None);
        assert_eq!((cars.positions, cars.indices), (vertices, indices));
        let drawn = |draws: &[Draw], i: usize| {
            (draws.iter().filter(|d| d.first_instance as usize == i))
                .map(|d| (d.first_index, d.vertex_offset, d.shading))
                .collect::<Vec<_>>()
        };
        let solid = |colour| Shading::Solid { colour };
        for draws in [&scene.draws, &cars.draws] {
            assert_eq!(draws.len(), 7);
            assert_eq!(
                drawn(draws, first),
                [(0, 0, solid(red)), (3, 3, solid(trim))]
            );
            for again in [second, third] {
                assert_eq!(
                    drawn(draws, again),
                    [(0, 0, solid(blue)), (3, 3, solid(trim))]
                );
            }
        }
        let boxed = |i| crate::cull::local_bounds(&scene, i);
        assert_eq!(boxed(second), boxed(first));
    }

    #[test]
    fn a_parts_ground_map_is_what_lies_under_its_asphalt() {
        let map = GroundMap {
            min: [-10.0, 0.0],
            texel: 2.0,
            width: 20,
            height: 10,
            colours: (0..200).map(|i| [i as u8, 0, 0, 255]).collect(),
            weights: vec![[0; 8]; 200],
            normals: vec![[0; 4]; 200],
            heights: vec![[0; 4]; 200],
        };
        // A triangle 1 m wide at x 4, z 8: texels 7 and 4, with two around them.
        let mut scene = build(
            &Zone {
                meshes: vec![mesh("road")],
                placements: vec![at(0, 4.0)],
                ..Zone::default()
            },
            |_| Ok(Model::whole(vec![triangle()])),
        );
        scene.instances[0][11] = 8.0;
        assert_eq!(map_under(&map, &scene), None);
        scene.draws[0].shading = Shading::Asphalt(Asphalt {
            tint: [[0.4; 3]; 2],
            tiling: [[1.0; 2]; 2],
            blend: [0.17, 0.88],
            tyre: [0.5, 0.88],
            tyre_tint: [0.5; 3],
            bias: 0.21,
            detail: [[0.5; 3]; 5],
            edge: Some(Edge {
                tiling: [1.0; 2],
                dirt: [0.2, 0.8, 0.0],
            }),
            dirt: None,
        });
        let under = map_under(&map, &scene).unwrap();
        assert_eq!((under.min, under.width), ([0.0, 4.0], 5));
        assert_eq!(under.colours[0], [2 * 20 + 5, 0, 0, 255]);
        assert_eq!(under.colours.len(), under.width * under.height);
        assert_eq!(under.weights.len(), under.colours.len());
        // Past the map: its nearest texels, never none.
        scene.instances[0][3] = 900.0;
        let past = map_under(&map, &scene).unwrap();
        assert_eq!((past.min[0], past.width), (28.0, 1));
    }

    #[test]
    fn the_drawn_meshes_are_those_build_loads_in_its_order() {
        let zone = Zone {
            meshes: vec![mesh("a"), mesh("unplaced"), mesh("c"), mesh("d")],
            placements: vec![at(3, 0.0), at(0, 0.0), at(9, 0.0), at(3, 1.0), at(2, 0.0)],
            ..Zone::default()
        };
        let mut loaded = Vec::new();
        build(&zone, |m| {
            loaded.push(m.name.clone());
            Ok(Model::whole(vec![triangle()]))
        });
        assert_eq!(drawn_meshes(&zone), [0, 2, 3]);
        assert_eq!(loaded, ["a", "c", "d"]);
    }

    #[test]
    fn pieces_are_held_by_part_placed_nowhere_after_what_stands() {
        let two = Section {
            geometry: Geometry {
                positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [9.0; 3]],
                indices: vec![0, 1, 2, 3, 1, 2],
                parts: Some(vec![0, 0, 0, 1]),
                ..Geometry::default()
            },
            ..Section::default()
        };
        let piece = |part: u16| Placement {
            meets: Meets::Piece {
                pieces: [5; 16],
                part,
            },
            ..at(1, 7.0)
        };
        let zone = Zone {
            meshes: vec![mesh("lamp"), mesh("lamp_dc_mesh")],
            placements: vec![at(0, 7.0), piece(0), piece(0), piece(1), piece(1)],
            ..Zone::default()
        };
        let scene = build(&zone, |m| {
            Ok(Model::whole(vec![if m.name == "lamp" {
                triangle()
            } else {
                two.clone()
            }]))
        });
        assert_eq!(scene.instances.len(), 5);
        assert_eq!(scene.placed, [0, 1, 2, 3, 4]);
        assert_eq!(
            scene.meets[1..],
            zone.placements[1..]
                .iter()
                .map(|p| p.meets)
                .collect::<Vec<_>>()
        );
        assert!(scene.instances[1..].iter().all(|i| *i == instance(&HIDDEN)));
        // Each part a draw of its own: three indices, then three.
        let counts: Vec<(u32, u32)> = (scene.draws.iter())
            .map(|d| (d.index_count, d.instance_count))
            .collect();
        assert_eq!(counts, [(3, 1), (3, 2), (3, 2)]);
        // Where they are held counts for nothing in where the scene's meshes are.
        assert_eq!(scene.bounds, Some(([7.0, 0.0, 0.0], [7.0, 0.0, 0.0])));
    }

    #[test]
    fn the_ground_draws_in_its_vertex_colours_after_the_meshes() {
        let zone = Zone {
            meshes: vec![mesh("a")],
            placements: vec![at(0, 5.0)],
            ..Zone::default()
        };
        let mut scene = build(&zone, |_| Ok(Model::whole(vec![triangle()])));
        let ground = Ground {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
            indices: vec![0, 2, 1, 0, 3, 2],
            // One short: the last is grey, with no weights.
            colours: vec![[10, 20, 30, 255]; 3],
            weights: vec![[1, 2, 3, 4, 5, 6, 7, 8]; 3],
            normals: vec![[0.0, 1.0, 0.0], [0.6, 0.8, 0.0]],
            ..Ground::default()
        };
        let detail = vec![Detail {
            texture: "grass".into(),
            normal: None,
            scale: 0.2,
            far: None,
        }];
        add_ground(&mut scene, &ground, detail.clone());
        assert_eq!(scene.positions.len(), 7);
        assert_eq!(scene.uvs.len(), 7);
        let bytes: &[u8] = bytemuck::cast_slice(&scene.uvs[3..]);
        assert_eq!(bytes[..8], [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(bytes[24..], [0; 8]);
        assert_eq!(scene.detail, detail);
        assert_eq!(scene.colours[3..6], [[10, 20, 30, 255]; 3]);
        assert_eq!(scene.colours[6], [128, 128, 128, 255]);
        assert_eq!(
            scene.normals[3..],
            [[0, 127, 0, 127], [76, 102, 0, 127], [0; 4], [0; 4]]
        );
        assert_eq!(scene.indices[3..], [0, 2, 1, 0, 3, 2]);
        let ground_draw = Draw {
            index_count: 6,
            shading: Shading::Ground,
            ..draw(3, 3, 1, 1)
        };
        assert_eq!(scene.draws[1], ground_draw);
        assert_eq!(
            scene.instances[1],
            [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        );
        assert_eq!(scene.triangles(), 3);
        assert_eq!(scene.bounds, Some(([5.0, 0.0, 0.0], [5.0, 0.0, 0.0])));
        // Nothing to draw adds nothing.
        let before = scene.clone();
        add_ground(&mut scene, &Ground::default(), Vec::new());
        assert_eq!(scene, before);
    }

    #[test]
    fn each_layers_detail_is_its_finest_scaled_diffuse_but_a_road_sets() {
        use frostbite::layers::Texture;
        let d = |name: &str, scale| Texture {
            name: format!("textures/{name}"),
            scale,
            far: None,
            channels: Default::default(),
        };
        let textures = BTreeMap::from([
            (1, vec![d("grass_d", Some(0.2)), d("grass_n", Some(0.2))]),
            (
                3,
                vec![
                    d("footprints_d", Some(0.2)),
                    d("footprints_smd", Some(0.2)),
                    d("waves_d", None),
                    d("waves_n", None),
                ],
            ),
            (
                6,
                vec![
                    d("burnt_01_d", Some(0.1)),
                    d("burnt_02_d", Some(0.1)),
                    d("burnt_02_n", Some(0.1)),
                ],
            ),
            (12, vec![d("pine_d", Some(0.48)), d("field_d", Some(0.4))]),
            (8, vec![d("drv_set3_clean_d", Some(0.1))]),
            (28, vec![d("gravel_d", None), d("gravel_n", Some(0.1))]),
            (30, vec![d("rock_n", Some(0.01))]),
        ]);
        let detail = ground_detail(&textures);
        let pick = |layer| {
            let d = &detail[&layer];
            (d.texture.as_str(), d.normal.as_deref(), d.scale)
        };
        assert_eq!(pick(1), ("textures/grass_d", Some("textures/grass_n"), 0.2));
        assert_eq!(pick(3), ("textures/footprints_d", None, 0.2));
        // The normal map goes with the diffuse chosen, not another of the layer's.
        assert_eq!(pick(6), ("textures/burnt_01_d", None, 0.1));
        assert_eq!(pick(12), ("textures/pine_d", None, 0.48));
        assert_eq!(detail.keys().copied().collect::<Vec<_>>(), [1, 3, 6, 12]);
    }

    #[test]
    fn a_layers_far_detail_is_its_diffuses_with_its_normals_strength() {
        use frostbite::layers::{self, Texture};
        let far = |name: &str, scale, channel, strength| layers::Far {
            name: format!("textures/{name}"),
            scale,
            channel,
            strength,
        };
        let d = |name: &str, far| Texture {
            name: format!("textures/{name}"),
            scale: Some(0.1),
            far,
            channels: Default::default(),
        };
        let textures = BTreeMap::from([
            (
                1,
                vec![
                    d("grass_d", Some(far("rock_n", 0.02, 2, 0.9))),
                    d("grass_n", Some(far("rock_n", 0.02, 0, 0.5))),
                ],
            ),
            // Only the normal map's: the colour takes none.
            (
                2,
                vec![
                    d("sand_d", None),
                    d("sand_n", Some(far("mid_n", 0.005, 0, 0.05))),
                ],
            ),
            // Another map or scale on the normal: its strength is left out.
            (
                3,
                vec![
                    d("mud_d", Some(far("rock_n", 0.01, 1, 0.4))),
                    d("mud_n", Some(far("rock_n", 0.002, 0, 0.3))),
                ],
            ),
            (4, vec![d("bare_d", None)]),
        ]);
        let detail = ground_detail(&textures);
        let f = |layer| detail[&layer].far.clone();
        let made = |texture: &str, scale, normal, colour| Far {
            texture: format!("textures/{texture}"),
            scale,
            normal,
            colour,
        };
        assert_eq!(f(1), Some(made("rock_n", 0.02, 0.5, (2, 0.9))));
        assert_eq!(f(2), Some(made("mid_n", 0.005, 0.05, (0, 0.0))));
        assert_eq!(f(3), Some(made("rock_n", 0.01, 0.0, (1, 0.4))));
        assert_eq!(f(4), None);
        let slots: Vec<Detail> = detail.into_values().collect();
        assert_eq!(far_maps(&slots), ["textures/rock_n", "textures/mid_n"]);
    }

    #[test]
    fn meshes_that_fail_are_listed_not_drawn() {
        let zone = Zone {
            meshes: vec![mesh("broken"), mesh("empty"), mesh("good"), mesh("unseen")],
            placements: vec![
                at(0, 0.0),
                at(0, 1.0),
                at(1, 0.0),
                at(2, 5.0),
                at(3, 2.0),
                at(9, 0.0),
            ],
            ..Zone::default()
        };
        let scene = build(&zone, |m| match m.name.as_str() {
            "broken" => Err(frostbite::Error("no chunk".into())),
            "empty" => Ok(Model::whole(vec![Section {
                geometry: Geometry {
                    positions: vec![[0.0; 3]],
                    ..Geometry::default()
                },
                ..Section::default()
            }])),
            "unseen" => Ok(Model::whole(Vec::new())),
            _ => Ok(Model::whole(vec![triangle()])),
        });
        assert_eq!(
            scene.failed,
            [
                ("broken".to_owned(), "no chunk".to_owned()),
                ("empty".to_owned(), "no triangles".to_owned())
            ]
        );
        assert_eq!(scene.placements_left_out, 3);
        assert_eq!(scene.positions.len(), 3);
        assert_eq!(scene.uvs.len(), 3);
        assert_eq!(scene.colours.len(), 3);
        assert_eq!(scene.draws.len(), 1);
        assert_eq!(scene.draws[0].vertex_offset, 0);
    }

    #[test]
    fn sections_name_their_textures_once() {
        let zone = Zone {
            meshes: vec![mesh("a"), mesh("b")],
            placements: vec![at(0, 0.0), at(1, 0.0)],
            ..Zone::default()
        };
        let decal = Shading::Decal {
            select: [1.0, 0.0],
            opacity: 0.5,
            colour: None,
            wet: DecalWet::default(),
        };
        let scene = build(&zone, |m| {
            Ok(Model::whole(match m.name.as_str() {
                // A section without texture coordinates is drawn plain grey, its
                // texture not loaded.
                "a" => vec![textured(7, Shading::Colour), {
                    let mut s = textured(9, decal);
                    s.geometry.uvs = None;
                    s
                }],
                _ => vec![textured(8, Shading::Cutout), {
                    let mut s = textured(7, decal);
                    s.geometry.colours = Some(vec![[255, 146, 19, 255]; 3]);
                    s
                }],
            }))
        });
        assert_eq!(scene.textures, [[7; 16], [8; 16]]);
        let used: Vec<_> = scene.draws.iter().map(|d| (d.texture, d.shading)).collect();
        assert_eq!(
            used,
            [
                (Some(0), Shading::Colour),
                (None, Shading::Colour),
                (Some(1), Shading::Cutout),
                (Some(0), decal)
            ]
        );
        assert_eq!(scene.uvs[1], [1.0, 0.0]);
        assert_eq!(scene.uvs[4], [0.0; 2]);
        assert_eq!(scene.colours[11], [255, 146, 19, 255]);
        assert_eq!(scene.colours[8], [255; 4]);
        assert_eq!(scene.colours[5], [255; 4]);
    }

    fn material(textures: &[(&str, Option<u8>)], vectors: &[(&str, [f32; 4])]) -> Material {
        Material {
            shader: None,
            textures: textures
                .iter()
                .map(|&(name, t)| TextureParameter {
                    name: name.into(),
                    texture: t.map(|t| [t; 16]),
                })
                .collect(),
            vectors: vectors.iter().map(|&(n, v)| (n.into(), v)).collect(),
            ..Material::default()
        }
    }

    /// A trunk takes its tint and tiling from its material, else the shader's
    /// defaults, and blends its tiling layer only when it turns that on and names
    /// both its textures, which then go in its first two layers.
    #[test]
    fn a_trunk_blends_its_tiling_layer_only_with_both_its_textures() {
        let mut bark = material(
            &[
                ("Diffuse", Some(1)),
                ("Normal", Some(2)),
                ("Diffuse_Tiling", Some(3)),
                ("Normal_Tiling", Some(4)),
            ],
            &[
                ("ColorTint", [0.3, 0.3, 0.3, 1.0]),
                ("uvTilingMultiplier", [2.0, 4.0, 0.0, 0.0]),
            ],
        );
        bark.bools.push(("UseTextureBlending".into(), true));
        let Some(([1, ..], Shading::Trunk(t))) = look(TRUNK, &bark) else {
            panic!("not a trunk: {:?}", look(TRUNK, &bark));
        };
        assert_eq!(
            t,
            Trunk {
                tint: [0.3; 3],
                blend: true,
                tiling: [2.0, 4.0],
                detail_tiling: [3.0, 3.0],
                relief: [1.0, 0.5],
                packed: false,
                broken: false,
                break_tiling: [1.0, 1.0],
                break_tint: [BREAK_TINT; 3],
            }
        );
        let shared = ShaderTextures {
            noise: None,
            trunk_break: [Some([7; 16]), Some([8; 16])],
        };
        let (layers, normal) = section_maps(Some(Shading::Trunk(t)), Some(&bark), shared);
        assert_eq!(layers[..4], [Some([3; 16]), Some([4; 16]), None, None]);
        assert_eq!(normal, Some([2; 16]));
        // Its break surface when it turns that on, its textures the shader's own.
        bark.bools.push(("brk_UseBreakageBlending".into(), true));
        bark.vectors
            .push(("brk_breakUvMutiplier".into(), [2.0, 2.0, 0.0, 0.0]));
        bark.tree_wind = true;
        let Some((_, Shading::Trunk(t))) = look(TRUNK, &bark) else {
            panic!("not a trunk");
        };
        assert_eq!((t.broken, t.packed, t.break_tiling), (true, true, [2.0; 2]));
        let (layers, _) = section_maps(Some(Shading::Trunk(t)), Some(&bark), shared);
        assert_eq!(layers[2..4], [Some([7; 16]), Some([8; 16])]);
        // Without the switch, or without the tiling normal map: no blend, no layers.
        bark.bools.clear();
        assert!(matches!(
            look(TRUNK, &bark),
            Some((_, Shading::Trunk(Trunk { blend: false, .. })))
        ));
        let plain = material(&[("Diffuse", Some(1)), ("Diffuse_Tiling", Some(3))], &[]);
        let Some((_, Shading::Trunk(t))) = look(TRUNK, &plain) else {
            panic!("not a trunk");
        };
        assert_eq!((t.blend, t.tint), (false, [0.5; 3]));
        assert_eq!(
            section_maps(
                Some(Shading::Trunk(t)),
                Some(&plain),
                ShaderTextures::default()
            )
            .0,
            [None; 6]
        );
    }

    /// A trunk's weights are its second vertex colours, unpacked from their blue when
    /// its wind's vertex program packs them; with one, that one, unless wound.
    #[test]
    fn a_trunks_weights_are_its_second_colours_unpacked_when_wound() {
        let Some((_, Shading::Trunk(still))) = look(TRUNK, &material(&[("Diffuse", Some(1))], &[]))
        else {
            panic!("not a trunk");
        };
        let wound = Trunk {
            packed: true,
            ..still
        };
        let one = Geometry {
            colours: Some(vec![[1, 2, 3, 4]]),
            ..Geometry::default()
        };
        let two = Geometry {
            colours2: Some(vec![[5, 6, 7, 8]]),
            ..one.clone()
        };
        assert_eq!(still.weights(&two), two.colours2);
        assert_eq!(still.weights(&one), one.colours);
        assert_eq!(wound.weights(&one), None);
        assert_eq!(still.weights(&Geometry::default()), None);
        // Wound, the blue's bits: 0b1110 is the break weight's 3 and the blend's 2.
        let packed = Geometry {
            colours2: Some(vec![[9, 6, 0b1110, 8], [9, 6, 0xF0, 8]]),
            ..one
        };
        assert_eq!(
            wound.weights(&packed),
            Some(vec![[9, 255, 170, 8], [9, 0, 0, 8]])
        );
    }

    /// A two-layer surface is its foreground over its background, the shader's
    /// defaults where its material sets nothing, only under its own shader.
    #[test]
    fn a_two_layer_surface_takes_its_background_and_its_normal_map() {
        let block = material(
            &[
                ("foregroundBasecolor", Some(1)),
                ("backgroundBasecolor", Some(2)),
                ("backgroundSMD", Some(3)),
                ("backgroundNormal", Some(4)),
            ],
            &[],
        );
        let plain = TwoLayer {
            foreground: [1.0; 3],
            background: [[1.0; 3]; 2],
            opacity: 1.0,
            tiling: 1.0,
        };
        assert_eq!(
            look(TWO_LAYER, &block),
            Some(([1; 16], Shading::TwoLayer(plain)))
        );
        let (layers, normal) = section_maps(
            Some(Shading::TwoLayer(plain)),
            Some(&block),
            ShaderTextures::default(),
        );
        assert_eq!((layers[0], normal), (Some([2; 16]), Some([4; 16])));
        let tinted = material(
            &[("foregroundBasecolor", Some(1))],
            &[
                ("backgroundTintColor02", [0.2, 0.3, 0.4, 0.0]),
                ("foregroundTransparency", [0.5, 0.0, 0.0, 0.0]),
                ("Tiling", [4.0, 0.0, 0.0, 0.0]),
            ],
        );
        let Some((_, Shading::TwoLayer(t))) = look(TWO_LAYER, &tinted) else {
            panic!("not two layers");
        };
        assert_eq!(t.background, [[1.0; 3], [0.2, 0.3, 0.4]]);
        assert_eq!((t.opacity, t.tiling), (0.5, 4.0));
        // Under another shader, the foreground's colour as before.
        assert_eq!(look(TRUNK, &block).map(|l| l.0), None);
        assert_eq!(
            look("shaders/world/generic/other", &block),
            Some(([1; 16], Shading::Colour))
        );
    }

    /// The background takes the first coordinates and the foreground the second;
    /// without the second, the foreground keeps the first and there is no background.
    #[test]
    fn a_two_layer_background_takes_the_first_coordinates() {
        let first = Some(vec![[-24.0, 0.1], [7.4, 2.0]]);
        let second = Some(vec![[-1.6, 0.8], [3.9, 0.9]]);
        assert_eq!(
            two_layer_uvs(first.clone(), second.clone()),
            (second.clone(), first.clone())
        );
        assert_eq!(two_layer_uvs(first.clone(), None), (first, None));
        assert_eq!(two_layer_uvs(None, second.clone()), (second, None));
        assert_eq!(two_layer_uvs(None, None), (None, None));
    }

    /// A tint-only surface is its material's `BaseColor`, else the shader's half
    /// grey, with no texture or maps; other shaders are not tint-only.
    #[test]
    fn a_tint_only_surface_is_its_base_colour() {
        let lamp = material(&[], &[("BaseColor", [1.0, 0.9, 0.6, 0.0])]);
        assert_eq!(
            tint_only(TINT_ONLY, &lamp),
            Some(Shading::Tint {
                colour: [1.0, 0.9, 0.6]
            })
        );
        assert_eq!(
            tint_only(TINT_ONLY, &material(&[], &[])),
            Some(Shading::Tint { colour: [0.5; 3] })
        );
        assert_eq!(tint_only(TRUNK, &lamp), None);
        let tint = Shading::Tint { colour: [0.5; 3] };
        assert_eq!(
            section_maps(Some(tint), Some(&lamp), ShaderTextures::default()),
            ([None; 6], None)
        );
    }

    #[test]
    fn only_the_vertex_terrainblend_verge_blends_into_the_ground() {
        let skirt = material(&[("Diffuse", Some(1)), ("Normal", Some(2))], &[]);
        assert_eq!(
            look(TERRAIN_BLEND, &skirt),
            Some(([1; 16], Shading::TerrainBlend))
        );
        let other = "shaders/world/verges/generic_basergb_n_smd_terrainblend";
        assert_eq!(look(other, &skirt), Some(([1; 16], Shading::Colour)));
        // What its program lays water over: pavements and roads' far LODs.
        for (shader, far) in [
            (
                "shaders/world/plots/plot_drv_sidewalk_dirt_tint_tunnels",
                false,
            ),
            ("shaders/vista/drivablesurfaces_vistashader", true),
        ] {
            let paved = Some(([1; 16], Shading::Paved { far }));
            assert_eq!(look(shader, &skirt), paved);
        }
    }

    #[test]
    fn the_colour_is_the_first_named_texture_set() {
        let look =
            |textures: &[(&str, Option<u8>)]| look("shaders/props", &material(textures, &[]));
        assert_eq!(
            look(&[("Normal", Some(1)), ("Diffuse", Some(2))]),
            Some(([2; 16], Shading::Colour))
        );
        assert_eq!(
            look(&[("Diffuse", None), ("ColorAlpha", Some(3))]),
            Some(([3; 16], Shading::Cutout))
        );
        assert_eq!(
            look(&[("Diffuse_Tiling", Some(4)), ("Diffuse", Some(5))]),
            Some(([5; 16], Shading::Colour))
        );
        assert_eq!(look(&[("Normal", Some(1)), ("SMD", Some(2))]), None);
        // Far vegetation: its colour and alpha, with its own normal map.
        assert_eq!(
            look(&[("_CA", Some(6)), ("_NT", Some(7))]),
            Some(([6; 16], Shading::Vista))
        );
        // Vista structures name `_NS`: theirs only under their own shader.
        let structure = material(&[("_CA", Some(6)), ("_NS", Some(7))], &[]);
        assert_eq!(look(&[("_CA", Some(6)), ("_NS", Some(7))]), None);
        assert_eq!(
            super::look(VISTA_STRUCTURES, &structure),
            Some(([6; 16], Shading::Structure))
        );
        assert_eq!(
            section_maps(
                Some(Shading::Structure),
                Some(&structure),
                ShaderTextures::default()
            ),
            ([None; 6], Some([7; 16]))
        );
    }

    #[test]
    fn the_ground_is_one_draw_per_block_each_culled_on_its_own() {
        let mut scene = Scene::default();
        // Four triangles: two in the block at the origin, one 200 m along x (the next
        // block), one at -10 m on z (the block before); listed out of block order.
        let ground = Ground {
            positions: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [200.0, 0.0, 0.0],
                [201.0, 0.0, 0.0],
                [200.0, 0.0, 1.0],
                [0.0, 0.0, -10.0],
                [1.0, 0.0, -10.0],
                [0.0, 0.0, -9.0],
            ],
            indices: vec![0, 1, 2, 3, 4, 5, 2, 1, 0, 6, 7, 8],
            ..Ground::default()
        };
        add_ground(&mut scene, &ground, Vec::new());
        // In block order (x, then z), each block's triangles in their order.
        assert_eq!(scene.indices, [6, 7, 8, 0, 1, 2, 2, 1, 0, 3, 4, 5]);
        let ranges: Vec<_> = scene
            .draws
            .iter()
            .map(|d| {
                (
                    d.first_index,
                    d.index_count,
                    d.first_instance,
                    d.instance_count,
                )
            })
            .collect();
        assert_eq!(ranges, [(0, 3, 0, 1), (3, 6, 1, 1), (9, 3, 2, 1)]);
        assert!(scene.draws.iter().all(|d| d.shading == Shading::Ground));
        assert_eq!(scene.instances, [instance(&Transform::IDENTITY); 3]);
        assert_eq!(scene.triangles(), 4);
        // Each block's box is its own.
        let bounds = crate::cull::instance_bounds(&scene);
        assert_eq!(bounds[2], Some([[200.0, 0.0, 0.0], [201.0, 0.0, 1.0]]));
    }

    #[test]
    fn the_far_ground_is_marked_and_leaves_the_grounds_detail_and_map() {
        let mut scene = Scene::default();
        let near = Ground {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            normals: vec![[0.0, 1.0, 0.0]; 3],
            indices: vec![0, 1, 2],
            ..Ground::default()
        };
        add_ground(&mut scene, &near, Vec::new());
        let map = scene.ground_map.clone();
        // Two blocks of FAR_BLOCK.
        let far = Ground {
            positions: vec![
                [0.0; 3],
                [9.0, 0.0, 0.0],
                [0.0, 0.0, 9.0],
                [1030.0, 0.0, 0.0],
                [1040.0, 0.0, 0.0],
                [1030.0, 0.0, 9.0],
            ],
            normals: vec![[0.0, 1.0, 0.0]; 6],
            indices: vec![0, 1, 2, 3, 4, 5],
            ..Ground::default()
        };
        add_far_ground(&mut scene, &far);
        assert_eq!(scene.ground_map, map);
        assert_eq!(scene.positions.len(), 9);
        assert_eq!(scene.normals[2][3], 127);
        assert!(scene.normals[3..].iter().all(|n| n[3] == FAR_MARK));
        let far_draws: Vec<_> = scene.draws[1..]
            .iter()
            .map(|d| (d.shading, d.index_count, d.vertex_offset))
            .collect();
        assert_eq!(
            far_draws,
            [(Shading::FarGround, 3, 3), (Shading::FarGround, 3, 3)]
        );
    }

    #[test]
    fn asphalt_is_its_foreground_layer_tinted() {
        let road = material(
            &[
                ("Shoulder_NH", Some(1)),
                ("Tarmac_FG_Diffuse", Some(2)),
                ("Tarmac_BG_Diffuse", Some(3)),
            ],
            &[
                ("Tarmac_Tint_BG", [0.5, 0.5, 0.5, 0.0]),
                ("Tarmac_Tint_FG", [0.57, 0.57, 0.57, 0.0]),
            ],
        );
        let shader = "shaders/world/roads/rd_drv_blendwithterrain";
        assert_eq!(
            look(shader, &road),
            Some((
                [2; 16],
                Shading::Grey {
                    tint: [0.57, 0.57, 0.57]
                }
            ))
        );
        // Without a tint, untinted.
        let road = material(&[("Tarmac_FG_Diffuse", Some(2))], &[]);
        assert_eq!(
            look(shader, &road),
            Some(([2; 16], Shading::Grey { tint: [1.0; 3] }))
        );
    }

    #[test]
    fn asphalt_lays_its_dirt_only_under_its_wet_shader() {
        let textures = [
            ("Tarmac_FG_Diffuse", Some(2)),
            ("Tarmac_BG_Diffuse", Some(3)),
            ("Tarmac_BG_Normal", Some(4)),
            ("detailMask", Some(5)),
            ("Dirt_BG_Diffuse", Some(6)),
            ("Dirt_BG_Normal", Some(7)),
        ];
        let road = material(
            &textures,
            &[
                ("Dirt_Tint_BG", [0.5, 0.4, 0.3, 0.0]),
                ("Dirt_Tiling_BG", [4.0, 4.0, 0.0, 0.0]),
                ("Dirt_Height_Offset", [0.3, 0.0, 0.0, 0.0]),
            ],
        );
        let asphalt = |shader: &str, m: &Material| match look(shader, m) {
            Some((_, Shading::Asphalt(a))) => a,
            other => panic!("not asphalt: {other:?}"),
        };
        // The material's tint, tiling and offset, the shader's contrast and paint boost.
        let wet = asphalt(WETNESS, &road);
        assert_eq!(
            wet.dirt,
            Some(Dirt {
                tint: [0.5, 0.4, 0.3],
                tiling: [4.0, 4.0],
                height: [0.3, 0.814_847, 0.0],
            })
        );
        // Its colour in the shoulder's slot, its normal map the section's.
        let (layers, normal) = section_maps(
            Some(Shading::Asphalt(wet)),
            Some(&road),
            ShaderTextures::default(),
        );
        assert_eq!(layers[5], Some([6; 16]));
        assert_eq!(normal, Some([7; 16]));
        // The blending shader's programs read no dirt layer: no dirt, no normal map.
        let blending = asphalt("shaders/world/roads/rd_drv_blendwithterrain", &road);
        assert_eq!(blending.dirt, None);
        let (layers, normal) = section_maps(
            Some(Shading::Asphalt(blending)),
            Some(&road),
            ShaderTextures::default(),
        );
        assert_eq!((layers[5], normal), (None, None));
        // Nor does a material without both its textures.
        let road = material(&textures[..5], &[]);
        assert_eq!(asphalt(WETNESS, &road).dirt, None);
    }

    #[test]
    fn asphalt_gives_way_to_the_ground_only_with_its_blending_shader() {
        let layers = [
            ("Tarmac_FG_Diffuse", Some(2)),
            ("Tarmac_BG_Diffuse", Some(3)),
            ("Tarmac_BG_Normal", Some(4)),
            ("detailMask", Some(5)),
            ("Shoulder_NH", Some(6)),
        ];
        let road = material(
            &layers,
            &[
                ("Shoulder_Tiling", [2.0, 2.0, 0.0, 0.0]),
                ("Dirt_Height_Offset", [0.3, 0.0, 0.0, 0.0]),
            ],
        );
        let edge = |shader: &str, m: &Material| match look(shader, m) {
            Some((_, Shading::Asphalt(a))) => a.edge,
            other => panic!("not asphalt: {other:?}"),
        };
        // The material's tiling and offset, the shader's contrast and paint boost.
        assert_eq!(
            edge("shaders/world/roads/rd_drv_blendwithterrain", &road),
            Some(Edge {
                tiling: [2.0, 2.0],
                dirt: [0.3, 0.814_847, 0.0],
            })
        );
        // The wet road's shader draws it to its edges.
        assert_eq!(
            edge("shaders/world/roads/rd_drv_basesurface_wetness", &road),
            None
        );
        // So does a material without a shoulder.
        let road = material(&layers[..4], &[]);
        assert_eq!(
            edge("shaders/world/roads/rd_drv_blendwithterrain", &road),
            None
        );
    }

    #[test]
    fn road_decals_blend_by_their_selected_channel() {
        let shader = "wstroads/rd_dcl_transparentdcl_lerp";
        let wet_decal = |select, opacity, colour, wet| {
            Some((
                [4; 16],
                Shading::Decal {
                    select,
                    opacity,
                    colour,
                    wet,
                },
            ))
        };
        let pooled = DecalWet {
            pool: Some([0.143, 0.134, 0.118]),
            smoothness: 1.0,
            threshold: 0.0,
        };
        let decal = |select, opacity, colour| wet_decal(select, opacity, colour, pooled);
        let mut lines = material(
            &[
                ("Diffuse", Some(4)),
                ("Normal", Some(5)),
                ("detailMask", Some(6)),
            ],
            &[
                ("alphaSelector", [0.0, 1.0, 0.0, 0.0]),
                ("Opacity", [0.5, 0.0, 0.0, 0.0]),
            ],
        );
        // Unless the material turns on diffuseRGBAOpacity, the alpha, whole, whatever
        // its selector and opacity.
        assert_eq!(look(shader, &lines), decal([0.0, 1.0], 1.0, None));
        lines.bools.push(("diffuseRGBAOpacity".into(), false));
        assert_eq!(look(shader, &lines), decal([0.0, 1.0], 1.0, None));
        // Turned on, the blue and alpha weighed by the selector, times the opacity.
        lines.bools[0].1 = true;
        assert_eq!(look(shader, &lines), decal([0.0, 1.0], 0.5, None));
        lines.vectors[0].1 = [0.25, 0.75, 1.0, 1.0];
        assert_eq!(look(shader, &lines), decal([0.25, 0.75], 0.5, None));
        // The shader's default selector is the blue; its default opacity 1.
        lines.vectors.clear();
        assert_eq!(look(shader, &lines), decal([1.0, 0.0], 1.0, None));
        // Its water's colour and its smoothness, where the material sets them.
        lines.vectors = vec![
            ("WaterColor".into(), [0.1, 0.2, 0.3, 0.0]),
            ("Smoothness".into(), [0.6, 0.0, 0.0, 0.0]),
            ("SmoothTreshold".into(), [0.4, 0.0, 0.0, 0.0]),
        ];
        let own = DecalWet {
            pool: Some([0.1, 0.2, 0.3]),
            smoothness: 0.6,
            threshold: 0.4,
        };
        assert_eq!(look(shader, &lines), wet_decal([1.0, 0.0], 1.0, None, own));
        // A line colour paints it; this shader has no water colour.
        let marks = material(
            &[("Diffuse", Some(4))],
            &[("lineColor", [0.003, 0.003, 0.003, 0.0])],
        );
        assert_eq!(
            look(
                "shaders/world/roads/rd_dcl_transparentdcl_lerpnsmultiply",
                &marks
            ),
            wet_decal(
                [0.0, 1.0],
                1.0,
                Some([0.003; 3]),
                DecalWet {
                    pool: None,
                    ..pooled
                }
            )
        );
        // A decal without a colour texture is not drawn with another one.
        let bare = material(&[("Normal", Some(5))], &[]);
        assert_eq!(look(shader, &bare), None);
        // The same parameters under another shader are an ordinary colour.
        assert_eq!(
            look("shaders/world/roads/rd_dcl_base_parallax", &marks),
            Some(([4; 16], Shading::Colour))
        );
    }

    #[test]
    fn manholes_move_their_colour_by_their_normal_maps_height() {
        let shader = "shaders/world/roads/rd_dcl_base_parallax";
        let mut manhole = material(
            &[
                ("Diffuse", Some(4)),
                ("Normal", Some(5)),
                ("ParallaxNH", Some(5)),
            ],
            &[("Parallax_Height", [0.15, 0.0, 0.0, 0.0])],
        );
        let cover = Some(Cover {
            select: [1.0, 0.0],
            opacity: 1.0,
            pool: WATER_COLOUR,
        });
        let moved = |height, steps, neutral, cover| {
            Some((
                [4; 16],
                Shading::Parallax(Parallax {
                    height,
                    steps,
                    neutral,
                    tint: [1.0; 3],
                    cover,
                }),
            ))
        };
        // What the material leaves out is the shader's default: blended by the
        // colour's alpha, untinted; `…_noopacity` opaque.
        assert_eq!(
            look(shader, &manhole),
            moved(0.15, [16.0, 32.0], 0.5, cover)
        );
        let noopacity = "shaders/world/roads/rd_dcl_base_parallax_noopacity";
        assert_eq!(
            look(noopacity, &manhole),
            moved(0.15, [16.0, 32.0], 0.5, None)
        );
        manhole
            .vectors
            .push(("Parallax_Min".into(), [8.0, 0.0, 0.0, 0.0]));
        manhole
            .vectors
            .push(("Parallax_Max".into(), [8.0, 0.0, 0.0, 0.0]));
        manhole
            .vectors
            .push(("Parallax_NeutralHeight".into(), [0.4, 0.0, 0.0, 0.0]));
        assert_eq!(look(shader, &manhole), moved(0.15, [8.0, 8.0], 0.4, cover));
        // The tint, the selector (the SMD's blue) and the opacity are the material's.
        let mut tinted = manhole.clone();
        tinted.vectors.extend([
            ("Tint".into(), [0.39, 0.39, 0.39, 0.0]),
            ("alphaSelector".into(), [0.0, 1.0, 0.0, 0.0]),
            ("Opacity".into(), [0.5, 0.0, 0.0, 0.0]),
        ]);
        let Some((_, Shading::Parallax(p))) = look(shader, &tinted) else {
            panic!("not a parallax");
        };
        assert_eq!(p.tint, [0.39; 3]);
        let half = Cover {
            select: [0.0, 1.0],
            opacity: 0.5,
            pool: WATER_COLOUR,
        };
        assert_eq!(p.cover, Some(half));
        assert!(p.reads_smd());
        let Some((_, Shading::Parallax(p))) = look(noopacity, &tinted) else {
            panic!("not a parallax");
        };
        assert_eq!((p.tint, p.cover, p.reads_smd()), ([0.39; 3], None, false));
        // Its SMD is the first layer only when the coverage reads it.
        tinted.textures.push(TextureParameter {
            name: "SMD".into(),
            texture: Some([7; 16]),
        });
        let smd = |p: Parallax| {
            section_maps(
                Some(Shading::Parallax(p)),
                Some(&tinted),
                ShaderTextures::default(),
            )
        };
        let blended = Parallax::of(shader, &tinted);
        assert_eq!(
            smd(blended),
            ([Some([7; 16]), None, None, None, None, None], Some([5; 16]))
        );
        assert_eq!(smd(p), ([None; 6], Some([5; 16])));
        // Under another shader, the same material is an ordinary colour…
        let plain = Some(([4; 16], Shading::Colour));
        assert_eq!(look("shaders/world/roads/rd_dcl_base", &manhole), plain);
        // …and so is one whose height is not its normal map's.
        manhole.textures[2].texture = Some([6; 16]);
        assert_eq!(look(shader, &manhole), plain);
    }

    #[test]
    fn nothing_to_draw_has_no_bounds() {
        let scene = build(&Zone::default(), |_| Ok(Model::whole(vec![triangle()])));
        assert_eq!(scene, Scene::default());
        let c = overview(&scene, 640, 480);
        assert_eq!(c.origin, [0.0; 3]);
    }

    /// Builds zone 495 (the speedway) from the store `NFSH_STORE` points at (local-ci
    /// sets it on the Windows side): every mesh it places is drawn.
    #[test]
    fn builds_the_speedway_zone() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let zone = frostbite::level::Level::new(&store, "Win32/levels/mainlevel/mainlevel")
            .unwrap()
            .zone("levels/mainlevel/worldart_zs_495")
            .unwrap();
        let mut meshes = Meshes::new(&store).unwrap();
        let shared = ShaderTextures::of(&store);
        let scene = build(&zone, |m| lods(&mut meshes, m, shared));
        assert_eq!(scene.failed, []);
        // Counted on the owner's store, 2026-10-31; the textures again on 2026-11-01,
        // with the normal maps (109 of them). 2026-12-05: with what only the zone's
        // connections name (its lamps and more), 143 placements more.
        // 2026-12-13: and 876 pieces of what breaks, held until it does.
        let pieces = (zone.placements.iter())
            .filter(|p| matches!(p.meets, Meets::Piece { .. }))
            .count();
        assert_eq!((zone.placements.len() - pieces, pieces), (2314, 876));
        // 2026-11-16: less the trees' 20 shadow casters (75 over every LOD, 55,508
        // triangles), which shared the foliage's textures; 40 more with the lamps.
        let first: Vec<_> = scene.draws.iter().filter(|d| d.lod == 0).collect();
        // 2026-12-15: less the meshes' depth-only copies (1297 with them).
        assert_eq!(first.len(), 900); // 800 before the pieces, 2026-12-13
        // 238 textures at the first LODs; the far roads' baked colours add 37, and
        // the far trees' and bushes' colours and normal maps (2026-11-19) 46, and the
        // wood walls' colours, which their shader presets name (2026-11-19), 3; the
        // lamps and the rest the connections name, 8 (2026-12-05).
        // The pieces (2026-12-13) add 8 textures, an instance each and 475,120 triangles.
        // The trunks' tiling bark, its colour and normal map, 2 (2026-12-19).
        // The vista structures' far LODs, their `_CA` and `_NS`, 4 (2026-12-19).
        // The jump's metal blocks' background, its colour and normal map, 2
        // (2026-12-19), drawn as two layers: the mesh has the second coordinates.
        // The freeway signs' two lettering atlases and their panel's SMD, 3 (2026-12-27).
        assert_eq!(scene.textures.len(), 351);
        let layered = (scene.draws.iter())
            .filter(|d| matches!(d.shading, Shading::TwoLayer(_)))
            .count();
        assert_eq!(layered, 4);
        assert_eq!(scene.instances.len(), 3190);
        assert_eq!(scene.triangles(), 3_290_119); // 5,088,256 with the depth-only copies
        // Every LOD, 2026-11-03: 6,061 LODs over the placements, and half as many
        // vertices again as the first LODs' 1,356,354; 2026-12-05, with the lamps.
        let lods = scene.lods.iter().map(|l| usize::from(l.count));
        // 2026-12-13, with the pieces: (2151, 6490) and 2,097,777 before.
        // 2026-12-15, less the depth-only copies: 2648 draws and 2,214,003 before.
        assert_eq!((scene.draws.len(), lods.sum::<usize>()), (1792, 7366));
        assert_eq!(scene.positions.len(), 1_672_956);
    }

    /// The speedway's wood walls, from the store `NFSH_STORE` points at: their
    /// materials name shader presets (`ssp_woodwalla_…`), whose shader and colour
    /// they take.
    #[test]
    fn the_speedway_wood_walls_take_their_presets_colours() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let mut level =
            frostbite::level::Level::new(&store, "Win32/levels/mainlevel/mainlevel").unwrap();
        let zone = level.zone("levels/mainlevel/worldart_zs_495").unwrap();
        let mut meshes = Meshes::new(&store).unwrap();
        let mut shaders = std::collections::BTreeMap::new();
        for mesh in zone.meshes.iter().filter(|m| m.name.contains("woodwalla")) {
            for m in meshes.materials(&mesh.partition).unwrap() {
                let shader = m.shader.and_then(|g| store.partition_name(&g)).unwrap();
                assert_eq!(look(shader, &m).map(|l| l.1), Some(Shading::Colour));
                *shaders.entry(shader.to_owned()).or_insert(0) += 1;
            }
        }
        // Counted 2026-11-19: the walls' 13 materials.
        assert_eq!(
            shaders.into_iter().collect::<Vec<_>>(),
            [
                (
                    "shaders/world/buildings/generic/bldn_walls_macro_4xdiffusetint_dirt".into(),
                    7
                ),
                ("shaders/world/decals/dcl_wall_dsmdn".into(), 6)
            ]
        );
    }

    /// The roads near zone 495, from the store `NFSH_STORE` points at: asphalt is
    /// drawn with its layers and road lines, cracks and tyre marks as decals.
    #[test]
    fn the_speedway_roads_are_asphalt_and_decals() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let mut level =
            frostbite::level::Level::new(&store, "Win32/levels/mainlevel/mainlevel").unwrap();
        let mut zone = level.zone("levels/mainlevel/worldart_zs_495").unwrap();
        level.add_drivable_surfaces(&mut zone, 150.0).unwrap();
        let mut meshes = Meshes::new(&store).unwrap();
        let shared = ShaderTextures::of(&store);
        let scene = build(&zone, |m| lods(&mut meshes, m, shared));
        assert_eq!(scene.failed, []);
        let mut count = [0; 5];
        for d in scene.draws.iter().filter(|d| d.lod == 0) {
            count[match d.shading {
                Shading::Colour
                | Shading::Ground
                | Shading::FarGround
                | Shading::Parallax(_)
                | Shading::TerrainBlend
                | Shading::Paved { .. }
                | Shading::Trunk(_)
                | Shading::TwoLayer(_)
                | Shading::Lettered(_)
                | Shading::CopLight(_)
                | Shading::Swatch
                | Shading::Tyre { .. } => 0,
                Shading::Cutout | Shading::Vista | Shading::Structure => 1,
                Shading::Grey { .. }
                | Shading::Solid { .. }
                | Shading::Tint { .. }
                | Shading::Livery { .. } => 2,
                Shading::Asphalt(_) => 3,
                Shading::Decal { .. }
                | Shading::Glass { .. }
                | Shading::Blend
                | Shading::Shore
                | Shading::CatEye { .. } => 4,
            }] += 1;
        }
        let painted = scene
            .draws
            .iter()
            .filter(|d| d.lod == 0 && matches!(d.shading, Shading::Decal { colour: None, .. }))
            .count();
        // Decals weighing their blue and alpha by a selector (diffuseRGBAOpacity on),
        // and of those the ones weighing the blue alone.
        let weighed: Vec<[f32; 2]> = scene
            .draws
            .iter()
            .filter_map(|d| match d.shading {
                Shading::Decal {
                    select, opacity, ..
                } if d.lod == 0 && (select, opacity) != ([0.0, 1.0], 1.0) => Some(select),
                _ => None,
            })
            .collect();
        let blue = weighed.iter().filter(|&&s| s == [1.0, 0.0]).count();
        let edged = scene
            .draws
            .iter()
            .filter(|d| d.lod == 0 && matches!(d.shading, Shading::Asphalt(a) if a.edge.is_some()))
            .count();
        let dirty = scene
            .draws
            .iter()
            .filter(|d| d.lod == 0 && matches!(d.shading, Shading::Asphalt(a) if a.dirt.is_some()))
            .count();
        // Counted on the owner's store, 2026-11-01: 88 asphalt sections, all with
        // their layers (the 36 with positions only are plain grey), 58 of them giving
        // way to the ground at their edges (the 30 others are the wet road's shader);
        // 130 decals, 53 of them lines coloured by their vertices; the asphalt's
        // layers add 22 textures, and the normal maps 132. The far roads' baked
        // colours (2026-11-03) add 67.
        // The 20 cutouts were the trees' shadow casters, left out since 2026-11-16,
        // and 23 meshes of cat's eyes alone were left out from 2026-12-05 until they
        // were drawn as their programs draw them (2026-12-20), blended. What only
        // the zone's connections name (its lamps and more, 2026-12-05) adds 40 opaque.
        // The pieces of what breaks (2026-12-13) add 534 opaque. The meshes'
        // depth-only copies, left out since 2026-12-15, were 544 of the opaque.
        // Six of those are tint-only, one colour each (2026-12-19).
        assert_eq!(count, [1048, 0, 6, 88, 153]);
        let cat_eyes = (scene.draws.iter())
            .filter(|d| d.lod == 0 && matches!(d.shading, Shading::CatEye { .. }))
            .count();
        assert_eq!(cat_eyes, 23);
        assert_eq!(edged, 58);
        // The 30 sections of the wet road's shader lay its dirt (2026-12-19).
        assert_eq!(dirty, 30);
        assert_eq!(painted, 53);
        // Counted 2026-11-18: 77 decals weigh by their selector, 67 of them the blue.
        assert_eq!((weighed.len(), blue), (77, 67));
        // The far trees' and bushes' colours and normal maps add 46 (2026-11-19), and
        // the wood walls' colours from their shader presets 3 (2026-11-19); the
        // cat's eyes' texture went with them (2026-12-05); the lamps and the rest
        // the zone's connections name add 8 (2026-12-05); the pieces 8 (2026-12-13);
        // the trunks' tiling bark 2 (2026-12-19); the vista structures' far LODs 4
        // (2026-12-19); the jump's metal blocks' background 2 (2026-12-19); the wet
        // road's dirt colour and normal map 2 (2026-12-19); the SMDs whose blue the
        // manholes cover by 2 (2026-12-20); the cat's eyes' SMD and Normal, back, 2
        // (2026-12-20); the freeway signs' two lettering atlases and their panel's SMD 3
        // (2026-12-27).
        assert_eq!(scene.textures.len(), 458);
        // Counted 2026-12-20: the manholes and planters' grass at their first LOD,
        // blended (of those, covering by their SMD's blue) and opaque (`…_noopacity`).
        let parallax = |f: fn(&Parallax) -> bool| {
            scene
                .draws
                .iter()
                .filter(|d| d.lod == 0)
                .filter(|d| matches!(&d.shading, Shading::Parallax(p) if f(p)))
                .count()
        };
        let counted = (
            parallax(|p| p.cover.is_some()),
            parallax(Parallax::reads_smd),
            parallax(|p| p.cover.is_none()),
        );
        assert_eq!(counted, (14, 9, 4));
    }
}
