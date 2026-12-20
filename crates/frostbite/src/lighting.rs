//! A time of day's lighting: the sun, the sky's colours and the exposure, and the sky
//! drawn behind everything, from a visual environment partition (a
//! `VisualEnvironmentBlueprint` and its components). See `docs/FORMATS.md`,
//! "Lighting" and "Sky".

use crate::ebx::{Object, Partition, Value};
use crate::level::{elements, field, float, vec3};
use crate::store::Store;
use crate::texture::{R10G10B10A2, Textures, import};
use crate::{Result, bail};

/// Palm City's midday visual environment (bundle `tod_day3`).
pub const MIDDAY: &str =
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_day_02v03_neutral_ve";
/// Palm City's night visual environment (bundle `tod_night3`, with the tealnight
/// radiosity).
pub const TEALNIGHT: &str =
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_twilight_02_neutral_ve";
/// Palm City's low-sun visual environment (bundle `tod_day6`, with the sunset
/// radiosity): a golden sun 20° up.
pub const MORNING: &str =
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_day_05_morning_neutral_ve";

/// Palm City's overcast visual environment (bundle `ToD_Day9`): one of the three
/// looks Heat's day is picked from ([`crate::daynight`]), off the 24-hour clock.
pub const OVERCAST: &str =
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_day_04_overcast_neutral_ve";

/// Heat's looks: the times of day a clock passes through, in the order [`Clock`]
/// indexes them, then the overcast day, which only Heat's day picks.
pub const TIMES: [(&str, &str); 4] = [
    ("midday", MIDDAY),
    ("tealnight", TEALNIGHT),
    ("morning", MORNING),
    ("overcast", OVERCAST),
];

/// Where each of [`TIMES`] stands on a 24-hour clock, in hours, in order around the
/// day: Heat's data names three looks and no hours, so the hours are ours. The low
/// sun stands at both ends of the day (its bundle lights the sunset tunnels too), and
/// between two keys the look is blended.
pub const KEYS: [(f32, usize); 5] = [(2.0, 1), (6.5, 2), (13.0, 0), (19.5, 2), (22.0, 1)];

/// A time of day on a 24-hour clock, and what it blends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    /// Hours since midnight, in [0, 24).
    pub hours: f32,
}

impl Clock {
    /// Hours since midnight from `HH:MM`; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        let (h, m) = s.split_once(':')?;
        let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
        (h < 24 && m < 60 && s.len() == 5).then(|| Self::new(h as f32 + m as f32 / 60.0))
    }

    /// `hours`, wrapped into the day (0 for a value that isn't finite).
    pub fn new(hours: f32) -> Self {
        let hours = if hours.is_finite() {
            hours.rem_euclid(24.0)
        } else {
            0.0
        };
        // rem_euclid can round up to 24 itself.
        Self {
            hours: if hours >= 24.0 { 0.0 } else { hours },
        }
    }

    /// `HH:MM`.
    pub fn label(&self) -> String {
        let minutes = (self.hours * 60.0) as u32 % (24 * 60);
        format!("{:02}:{:02}", minutes / 60, minutes % 60)
    }

    /// The two of [`TIMES`] this hour lies between, and how far it is from the first
    /// to the second (0 to 1, eased so the look rests at each key).
    pub fn blend(&self) -> (usize, usize, f32) {
        let h = self.hours;
        let n = KEYS.len();
        // The key at or before h, around the day.
        let i = KEYS.iter().rposition(|&(at, _)| at <= h).unwrap_or(n - 1);
        let (from, a) = KEYS[i];
        let (to, b) = KEYS[(i + 1) % n];
        let span = (to - from).rem_euclid(24.0);
        let gone = (h - from).rem_euclid(24.0);
        let t = if span > 0.0 {
            (gone / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (a, b, t * t * (3.0 - 2.0 * t))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lighting {
    /// `SunColor`, linear RGB.
    pub sun_colour: [f32; 3],
    /// `SunIntensity`: the sun's illuminance in lux (170,000 at midday, 6 at night).
    pub sun_intensity: f32,
    /// `SunRotationX` and `SunRotationY`, in degrees: the sun's bearing and its
    /// elevation above the horizon.
    pub sun_rotation: [f32; 2],
    /// `SkyColor` and `GroundColor`: the light from above and below.
    pub sky_colour: [f32; 3],
    pub ground_colour: [f32; 3],
    /// The tonemap's automatic exposure range (`MinEV`, `MaxEV`, EV at ISO 100) and
    /// its `ExposureCompensation`, in stops.
    pub ev: [f32; 2],
    pub exposure_compensation: f32,
    /// What the time's `ShaderParamsComponentData` sets the shaders'
    /// `RetroRefIntensity_VE` to, its `w`: how brightly the roads' cat's eyes glint,
    /// as a share of their `retroReflectiveSwitch` (cd/m²). 0 where the time sets
    /// none, the shader's default (`docs/FORMATS.md`, "Cat's eyes").
    pub retro_reflect: f32,
}

impl Lighting {
    /// The lighting the viewer uses when a visual environment can't be read: a sun
    /// at midday's angle, exposed for it.
    pub const FALLBACK: Self = Self {
        sun_colour: [1.0, 0.95, 0.85],
        sun_intensity: 100_000.0,
        sun_rotation: [150.0, 35.0],
        sky_colour: [0.32, 0.34, 0.40],
        ground_colour: [0.05; 3],
        ev: [14.0, 15.0],
        exposure_compensation: 0.0,
        retro_reflect: 0.0,
    };

    /// Between `a` (at `t` = 0) and `b` (at 1): colours, the exposure's range and its
    /// compensation linearly; the sun's illuminance geometrically (6 to 170,000 lux
    /// would otherwise be all day by a quarter of the way); the sun along the short
    /// way round its bearing.
    pub fn blend(a: &Self, b: &Self, t: f32) -> Self {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mix = |x: f32, y: f32| x + (y - x) * t;
        let mix3 = |x: [f32; 3], y: [f32; 3]| [0, 1, 2].map(|k| mix(x[k], y[k]));
        let geometric = |x: f32, y: f32| {
            let (x, y) = (x.max(1e-3), y.max(1e-3));
            (x.ln() + (y.ln() - x.ln()) * t).exp()
        };
        let turn = (b.sun_rotation[0] - a.sun_rotation[0] + 180.0).rem_euclid(360.0) - 180.0;
        Self {
            sun_colour: mix3(a.sun_colour, b.sun_colour),
            sun_intensity: geometric(a.sun_intensity, b.sun_intensity),
            sun_rotation: [
                (a.sun_rotation[0] + turn * t).rem_euclid(360.0),
                mix(a.sun_rotation[1], b.sun_rotation[1]),
            ],
            sky_colour: mix3(a.sky_colour, b.sky_colour),
            ground_colour: mix3(a.ground_colour, b.ground_colour),
            ev: [mix(a.ev[0], b.ev[0]), mix(a.ev[1], b.ev[1])],
            exposure_compensation: mix(a.exposure_compensation, b.exposure_compensation),
            retro_reflect: mix(a.retro_reflect, b.retro_reflect),
        }
    }

    /// Reads the `OutdoorLightComponentData` and `TonemapComponentData` of the
    /// visual environment `p`.
    pub fn parse(p: &Partition) -> Result<Self> {
        let component = |ty: &str| {
            let found = p
                .instances
                .iter()
                .map(|i| p.object(i))
                .find(|o| p.type_name(o.type_index) == ty);
            match found {
                Some(o) => Ok(o),
                None => bail!("{}: no {ty}", p.name),
            }
        };
        let light = component("OutdoorLightComponentData")?;
        let tonemap = component("TonemapComponentData")?;
        let colour = |name| vec3(p, field(p, light, name)?);
        Ok(Self {
            sun_colour: colour("SunColor")?,
            sun_intensity: float(p, light, "SunIntensity")?,
            sun_rotation: [
                float(p, light, "SunRotationX")?,
                float(p, light, "SunRotationY")?,
            ],
            sky_colour: colour("SkyColor")?,
            ground_colour: colour("GroundColor")?,
            ev: [float(p, tonemap, "MinEV")?, float(p, tonemap, "MaxEV")?],
            exposure_compensation: float(p, tonemap, "ExposureCompensation")?,
            retro_reflect: retro_reflect(p)?,
        })
    }

    /// The visual environment in the ebx `name` of `store`.
    pub fn read(store: &Store, name: &str) -> Result<Self> {
        let data = environment(store, name)?;
        let p = Partition::parse(&data).map_err(|e| crate::Error(format!("{name}: {e}")))?;
        Self::parse(&p)
    }

    /// The unit vector towards the sun: the bearing turns from +z towards +x, the
    /// elevation lifts towards +y.
    pub fn sun_direction(&self) -> [f32; 3] {
        let [bearing, elevation] = self.sun_rotation.map(f32::to_radians);
        [
            bearing.sin() * elevation.cos(),
            elevation.sin(),
            bearing.cos() * elevation.cos(),
        ]
    }

    /// The automatic exposure, in EV at ISO 100: what a light meter reads off a grey
    /// card (18%) in the sun (log2 of its luminance × 100 / 12.5), brightened by the
    /// compensation, then kept in the tonemap's range.
    pub fn ev(&self) -> f32 {
        let grey = 0.18 * self.sun_intensity.max(0.0) / std::f32::consts::PI;
        let metered = (grey * 8.0).max(f32::MIN_POSITIVE).log2();
        let [low, high] = self.ev;
        (metered - self.exposure_compensation).clamp(low.min(high), high.max(low))
    }

    /// What a luminance (cd/m²) is multiplied by to give the tonemap's input: a
    /// camera's 1 / (1.2 × 2^EV) at [`Lighting::ev`].
    pub fn exposure(&self) -> f32 {
        1.0 / (1.2 * self.ev().exp2())
    }
}

/// The `w` of the `RetroRefIntensity_VE` that visual environment `p`'s
/// `ShaderParamsComponentData` sets ([`Lighting::retro_reflect`]); 0 where none does,
/// or it isn't finite.
fn retro_reflect(p: &Partition) -> Result<f32> {
    for o in p.instances.iter().map(|i| p.object(i)) {
        if p.type_name(o.type_index) != "ShaderParamsComponentData" {
            continue;
        }
        let Some(Value::String(Some("RetroRefIntensity_VE"))) = field(p, o, "ParameterName")?
        else {
            continue;
        };
        let Some(Value::Struct(v)) = field(p, o, "Vec4Value")? else {
            bail!("{}: RetroRefIntensity_VE has no Vec4Value", p.name);
        };
        let w = float(p, v, "w")?;
        return Ok(if w.is_finite() { w } else { 0.0 });
    }
    Ok(0.0)
}

/// The visual environment `name`'s bytes in `store`.
fn environment(store: &Store, name: &str) -> Result<Vec<u8>> {
    let Some(asset) = store.ebx(name) else {
        bail!("no ebx named {name} in the store");
    };
    store
        .entries()?
        .read(asset.location)
        .map_err(|e| crate::Error(format!("{name}: {e}")))
}

/// The sky drawn behind everything: a photographed panorama of the upper half of the
/// sky, laid over a gradient of the whole sky where its mask lets it, and the sun's
/// disc (a visual environment's `SkyComponentData`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    /// `PanoramicTexture`, `SkyGradientTexture` and `PanoramicAlphaTexture`: each a
    /// `TextureAsset`'s partition.
    pub panorama: Option<[u8; 16]>,
    pub gradient: Option<[u8; 16]>,
    pub mask: Option<[u8; 16]>,
    /// `LuminanceScale`: what the textures' values are multiplied by to give
    /// luminance in cd/m² (983 at midday, 30 at night).
    pub luminance_scale: f32,
    /// `PanoramicRotation`, in turns: the bearing of the panorama's left edge, from which
    /// it runs against the bearing.
    pub rotation: f32,
    /// `PanoramicUVMinX`, `…MinY`, `…MaxX`, `…MaxY`: the part of the panorama laid
    /// over the dome, left to right and zenith to horizon.
    pub uv: [f32; 4],
    /// `DrawSunDisc`, `SunSize` (the disc's angular radius, in radians) and
    /// `SunScale` (its luminance in cd/m² before the sun's colour; 0 draws none).
    pub sun_disc: bool,
    pub sun_size: f32,
    pub sun_scale: f32,
}

impl Sky {
    /// Reads the `SkyComponentData` of the visual environment `p`; `None` when it
    /// has none or it isn't enabled.
    pub fn parse(p: &Partition) -> Result<Option<Self>> {
        let found = p
            .instances
            .iter()
            .map(|i| p.object(i))
            .find(|o| p.type_name(o.type_index) == "SkyComponentData");
        let Some(sky) = found else {
            return Ok(None);
        };
        if !boolean(p, sky, "Enable")? {
            return Ok(None);
        }
        let texture = |name| import(p, field(p, sky, name)?);
        let f = |name| float(p, sky, name);
        Ok(Some(Self {
            panorama: texture("PanoramicTexture")?,
            gradient: texture("SkyGradientTexture")?,
            mask: texture("PanoramicAlphaTexture")?,
            luminance_scale: f("LuminanceScale")?,
            rotation: f("PanoramicRotation")?,
            uv: [
                f("PanoramicUVMinX")?,
                f("PanoramicUVMinY")?,
                f("PanoramicUVMaxX")?,
                f("PanoramicUVMaxY")?,
            ],
            sun_disc: boolean(p, sky, "DrawSunDisc")?,
            sun_size: f("SunSize")?,
            sun_scale: f("SunScale")?,
        }))
    }

    /// The sky of the visual environment in the ebx `name` of `store`.
    pub fn read(store: &Store, name: &str) -> Result<Option<Self>> {
        let data = environment(store, name)?;
        let p = Partition::parse(&data).map_err(|e| crate::Error(format!("{name}: {e}")))?;
        Self::parse(&p)
    }
}

/// Each of [`TIMES`]' post effects, in the same order: the visual environment laid
/// over its neutral one (priority 20 over 10) that sets its colour grading.
pub const GRADINGS: [&str; 4] = [
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_day_02v03_posteffects_var_01_ve",
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_twilight_02_posteffects_ve",
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_day_05_morning_posteffects_ve",
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_day_04_overcast_posteffects_var_01_ve",
];

/// Each of [`TIMES`]' rain look, in the same order: the `_wetness_rain` visual
/// environment its database lays over its post effects (priority 30), blended in
/// `Lerp` by its visibility ([`crate::weather::Weather::look`]). By day they set only
/// shader values, the bloom's sharpness, the wind and an `EV` that the automatic
/// exposure leaves unused; the night's also sets its fog (`docs/FORMATS.md`, "Weather").
pub const RAIN_LOOKS: [&str; 4] = [
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_day_02_wetness_rain_ve",
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_twilight_02_wetness_rain_ve",
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_day_05_morning_wetness_rain_ve",
    "levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_day_04_overcast_wetness_rain_ve",
];

/// A grading LUT's size along each of its three axes.
pub const LUT_SIZE: usize = 33;
/// A grading LUT's texels.
pub const LUT_TEXELS: usize = LUT_SIZE * LUT_SIZE * LUT_SIZE;

/// A time of day's colour grading (a visual environment's
/// `ColorCorrectionComponentData`): the tonemapped colour's brightness, contrast and
/// saturation, then its LUT.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grading {
    /// `HdrColorGradingLut`: a `GradingLutAsset`'s partition (none: no LUT).
    pub lut: Option<[u8; 16]>,
    /// `Brightness`, `Contrast` and `Saturation`, per channel (1: unchanged).
    pub brightness: [f32; 3],
    pub contrast: [f32; 3],
    pub saturation: [f32; 3],
}

impl Grading {
    /// No grading: the colour as it is.
    pub const NEUTRAL: Self = Self {
        lut: None,
        brightness: [1.0; 3],
        contrast: [1.0; 3],
        saturation: [1.0; 3],
    };

    /// Reads the `ColorCorrectionComponentData` of the visual environment `p`;
    /// [`Grading::NEUTRAL`] when it has none, or it or its grading isn't enabled.
    pub fn parse(p: &Partition) -> Result<Self> {
        let found = p
            .instances
            .iter()
            .map(|i| p.object(i))
            .find(|o| p.type_name(o.type_index) == "ColorCorrectionComponentData");
        let Some(c) = found else {
            return Ok(Self::NEUTRAL);
        };
        if !boolean(p, c, "Enable")? {
            return Ok(Self::NEUTRAL);
        }
        let lut = if boolean(p, c, "ColorGradingEnable")? {
            import(p, field(p, c, "HdrColorGradingLut")?)?
        } else {
            None
        };
        let colour = |name| vec3(p, field(p, c, name)?);
        Ok(Self {
            lut,
            brightness: colour("Brightness")?,
            contrast: colour("Contrast")?,
            saturation: colour("Saturation")?,
        })
    }

    /// The grading of the visual environment in the ebx `name` of `store`.
    pub fn read(store: &Store, name: &str) -> Result<Self> {
        let data = environment(store, name)?;
        let p = Partition::parse(&data).map_err(|e| crate::Error(format!("{name}: {e}")))?;
        Self::parse(&p)
    }

    /// This grading as one LUT of [`LUT_TEXELS`] texels, each packed as `lut_texel`
    /// does, red fastest, then green, then blue: what the colour (sRGB-encoded, from 0
    /// to 1) becomes. Brightness multiplies the colour, contrast stretches it about 0.5,
    /// saturation moves it from its luma (Rec. 709) and towards it; then `lut` (as
    /// [`decode_lut`] gives it; none: the colour as it is) is read between its texels.
    pub fn bake(&self, lut: Option<&[[f32; 3]]>) -> Vec<u32> {
        let lut = lut.filter(|l| l.len() == LUT_TEXELS);
        let last = (LUT_SIZE - 1) as f32;
        let mut out = Vec::with_capacity(LUT_TEXELS);
        for b in 0..LUT_SIZE {
            for g in 0..LUT_SIZE {
                for r in 0..LUT_SIZE {
                    let mut c = [r, g, b].map(|v| v as f32 / last);
                    for k in 0..3 {
                        c[k] = (c[k] * self.brightness[k] - 0.5) * self.contrast[k] + 0.5;
                    }
                    let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                    for k in 0..3 {
                        c[k] = (luma + (c[k] - luma) * self.saturation[k]).clamp(0.0, 1.0);
                    }
                    let graded = match lut {
                        Some(l) => trilinear(l, c),
                        None => c,
                    };
                    out.push(lut_texel(graded));
                }
            }
        }
        out
    }
}

/// A colour packed as a 10:10:10:2 texel: red in the low 10 bits, then green, then
/// blue, alpha 3 (Vulkan's `A2B10G10R10_UNORM_PACK32`).
pub fn lut_texel(c: [f32; 3]) -> u32 {
    let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 1023.0).round() as u32);
    r | g << 10 | b << 20 | 3 << 30
}

/// A grading LUT's pixels (a `GradingLutAsset`'s texture: a 33×33×33 volume of
/// format 0x1B, 10:10:10:2) as colours, red fastest, then green, then blue. In
/// Heat's texels red runs along a row, blue across the slices and green up the rows:
/// row 0 is green 1.
pub fn decode_lut(pixels: &[u8]) -> Result<Vec<[f32; 3]>> {
    if pixels.len() != LUT_TEXELS * 4 {
        bail!(
            "a grading LUT of {} bytes, not {}",
            pixels.len(),
            LUT_TEXELS * 4
        );
    }
    let n = LUT_SIZE;
    let mut out = Vec::with_capacity(LUT_TEXELS);
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let at = 4 * (r + n * (n - 1 - g) + n * n * b);
                let w = u32::from_le_bytes(pixels[at..at + 4].try_into().expect("4 bytes"));
                out.push([0, 10, 20].map(|s| ((w >> s) & 1023) as f32 / 1023.0));
            }
        }
    }
    Ok(out)
}

/// `lut` (red fastest) at the colour `c`, between its eight nearest texels.
fn trilinear(lut: &[[f32; 3]], c: [f32; 3]) -> [f32; 3] {
    let n = LUT_SIZE;
    let x = c.map(|v| v.clamp(0.0, 1.0) * (n - 1) as f32);
    let lo = x.map(|v| (v.floor() as usize).min(n - 2));
    let f = [0, 1, 2].map(|k| x[k] - lo[k] as f32);
    let mut out = [0.0; 3];
    for corner in 0..8 {
        let d = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
        let w: f32 = (0..3)
            .map(|k| if d[k] == 1 { f[k] } else { 1.0 - f[k] })
            .product();
        let t = lut[(lo[0] + d[0]) + n * (lo[1] + d[1]) + n * n * (lo[2] + d[2])];
        for k in 0..3 {
            out[k] += w * t[k];
        }
    }
    out
}

/// A `GradingLutAsset`'s LUT (the partition `guid`), by `textures`, as [`decode_lut`]
/// gives it.
pub fn read_lut(textures: &mut Textures, guid: &[u8; 16]) -> Result<Vec<[f32; 3]>> {
    let (name, texture) = textures.by_partition(guid)?;
    let n = LUT_SIZE as u16;
    if texture.format != R10G10B10A2 || (texture.width, texture.height, texture.layers) != (n, n, n)
    {
        bail!(
            "{name}: a {}×{}×{} texture of format {:#04x}, not a 33×33×33 LUT",
            texture.width,
            texture.height,
            texture.layers,
            texture.format
        );
    }
    let (_, pixels) = textures
        .pixels(&texture)
        .map_err(|e| crate::Error(format!("{name}: {e}")))?;
    decode_lut(&pixels).map_err(|e| crate::Error(format!("{name}: {e}")))
}

/// A time of day's fog (a visual environment's `FogComponentData`): a depth fog that
/// thickens with the distance from the eye, and a height fog lying over the ground.
/// Both are ramps over a distance shaped by a cubic (`Curve`, `HeightFogCurve`:
/// x t³ + y t² + z t + w of the ramp's 0 to 1); the height fog's layer is full below
/// its altitude and thins to nothing over its depth, and is as thick as its
/// visibility range says inside it. See `docs/FORMATS.md`, "Fog".
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fog {
    /// `Enable`: no fog at all when false.
    pub enable: bool,
    /// `Start` and `End` (m), `Curve`, and `FogDistanceMultiplier` (what the distance
    /// is multiplied by first).
    pub start: f32,
    pub end: f32,
    pub curve: [f32; 4],
    pub distance_multiplier: f32,
    /// `HeightFogEnable`, `HeightFogStart` and `HeightFogEnd` (m), `HeightFogCurve`.
    pub height_enable: bool,
    pub height_start: f32,
    pub height_end: f32,
    pub height_curve: [f32; 4],
    /// `HeightFogAltitude` and `HeightFogDepth` (m): where the layer is full and how
    /// far above that it thins out; `HeightFogVisibilityRange` (m), how far one sees
    /// inside it; `HeightFogFollowCamera`, how much of the eye's height the altitude
    /// is raised by (1: the layer is measured from the eye).
    pub height_altitude: f32,
    pub height_depth: f32,
    pub height_visibility: f32,
    pub height_follow_camera: f32,
    /// `FogGradientEnable`: the fog takes the sky gradient's colour along the view
    /// ray (when false, the light in the air).
    pub gradient: bool,
}

impl Fog {
    /// No fog.
    pub const NONE: Self = Self {
        enable: false,
        start: 0.0,
        end: 0.0,
        curve: [0.0; 4],
        distance_multiplier: 1.0,
        height_enable: false,
        height_start: 0.0,
        height_end: 0.0,
        height_curve: [0.0; 4],
        height_altitude: 0.0,
        height_depth: 0.0,
        height_visibility: 0.0,
        height_follow_camera: 0.0,
        gradient: false,
    };

    /// Reads the fog of visual environments laid over each other, `layers` from the
    /// lowest priority to the highest: each field from the highest whose
    /// `FogComponentData` lists it in `PropertyOverrides`, else from the lowest's
    /// (whose values are the defaults where it doesn't). [`Fog::NONE`] when the lowest
    /// has no fog component.
    pub fn parse(layers: &[&Partition]) -> Result<Self> {
        let mut found = Vec::with_capacity(layers.len());
        for &p in layers {
            let fog = p
                .instances
                .iter()
                .map(|i| p.object(i))
                .find(|o| p.type_name(o.type_index) == "FogComponentData");
            let overrides = match fog {
                Some(o) => overrides(p, o)?,
                None => Vec::new(),
            };
            found.push((p, fog, overrides));
        }
        let Some(&(base, Some(base_fog), _)) = found.first() else {
            return Ok(Self::NONE);
        };
        // The partition and fog component a field is read from.
        let source = |name: &str| {
            found
                .iter()
                .rev()
                .find_map(|(p, o, set)| {
                    o.filter(|_| set.iter().any(|f| f == name)).map(|o| (*p, o))
                })
                .unwrap_or((base, base_fog))
        };
        let f = |name: &str| {
            let (p, o) = source(name);
            float(p, o, name)
        };
        let b = |name: &str| {
            let (p, o) = source(name);
            boolean(p, o, name)
        };
        let v4 = |name: &str| {
            let (p, o) = source(name);
            vec4(p, field(p, o, name)?)
        };
        Ok(Self {
            enable: b("Enable")?,
            start: f("Start")?,
            end: f("End")?,
            curve: v4("Curve")?,
            distance_multiplier: f("FogDistanceMultiplier")?,
            height_enable: b("HeightFogEnable")?,
            height_start: f("HeightFogStart")?,
            height_end: f("HeightFogEnd")?,
            height_curve: v4("HeightFogCurve")?,
            height_altitude: f("HeightFogAltitude")?,
            height_depth: f("HeightFogDepth")?,
            height_visibility: f("HeightFogVisibilityRange")?,
            height_follow_camera: f("HeightFogFollowCamera")?,
            gradient: b("FogGradientEnable")?,
        })
    }

    /// The fog of the visual environments `names` of `store`, lowest priority first
    /// (a time's neutral one, then its post effects).
    pub fn read(store: &Store, names: &[&str]) -> Result<Self> {
        let data = names
            .iter()
            .map(|n| environment(store, n))
            .collect::<Result<Vec<_>>>()?;
        let parts = data
            .iter()
            .zip(names)
            .map(|(d, n)| Partition::parse(d).map_err(|e| crate::Error(format!("{n}: {e}"))))
            .collect::<Result<Vec<_>>>()?;
        let layers: Vec<&Partition> = parts.iter().collect();
        Self::parse(&layers)
    }

    /// Between `a` (at `t` = 0) and `b` (at 1), as a visual environment blended in
    /// `Lerp` takes it: each number and curve linearly, each switch from the nearer
    /// end. A `t` that isn't finite is 0.
    pub fn blend(a: &Self, b: &Self, t: f32) -> Self {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mix = |x: f32, y: f32| x + (y - x) * t;
        let mix4 = |x: [f32; 4], y: [f32; 4]| [0, 1, 2, 3].map(|k| mix(x[k], y[k]));
        let pick = |x: bool, y: bool| if t < 0.5 { x } else { y };
        Self {
            enable: pick(a.enable, b.enable),
            start: mix(a.start, b.start),
            end: mix(a.end, b.end),
            curve: mix4(a.curve, b.curve),
            distance_multiplier: mix(a.distance_multiplier, b.distance_multiplier),
            height_enable: pick(a.height_enable, b.height_enable),
            height_start: mix(a.height_start, b.height_start),
            height_end: mix(a.height_end, b.height_end),
            height_curve: mix4(a.height_curve, b.height_curve),
            height_altitude: mix(a.height_altitude, b.height_altitude),
            height_depth: mix(a.height_depth, b.height_depth),
            height_visibility: mix(a.height_visibility, b.height_visibility),
            height_follow_camera: mix(a.height_follow_camera, b.height_follow_camera),
            gradient: pick(a.gradient, b.gradient),
        }
    }

    /// How much of a surface's light the fog takes over the `d` m from an eye at
    /// height `eye` to a point at height `at` (0: none, 1: all fog), as the shader
    /// reckons it (`zone.wgsl`, `fog_of`): the depth fog and the height fog, each
    /// letting through what the other leaves.
    pub fn amount(&self, d: f32, eye: f32, at: f32) -> f32 {
        if !self.enable || !(d.is_finite() && eye.is_finite() && at.is_finite()) {
            return 0.0;
        }
        let d = d.max(0.0) * self.distance_multiplier.max(0.0);
        let depth = cubic(self.curve, ramp(d, self.start, self.end));
        let height = if self.height_enable && self.height_visibility > 0.0 {
            let base = self.height_altitude + self.height_follow_camera * eye;
            let density = layer_density(eye, at, base, self.height_depth);
            let tau = VISIBLE / self.height_visibility * density * d;
            let ramped = cubic(
                self.height_curve,
                ramp(d, self.height_start, self.height_end),
            );
            ramped * (1.0 - (-tau).exp())
        } else {
            0.0
        };
        1.0 - (1.0 - depth) * (1.0 - height)
    }
}

/// The optical depth at which a dark object fades into the fog (2% contrast left,
/// Koschmieder's 3.912): what a visibility range is reckoned by.
pub const VISIBLE: f32 = 3.912;

/// `c` = (x, y, z, w) as x t³ + y t² + z t + w, kept in [0, 1].
pub fn cubic(c: [f32; 4], t: f32) -> f32 {
    (((c[0] * t + c[1]) * t + c[2]) * t + c[3]).clamp(0.0, 1.0)
}

/// How far `d` is from `start` to `end`, in [0, 1].
fn ramp(d: f32, start: f32, end: f32) -> f32 {
    ((d - start) / (end - start).max(1e-3)).clamp(0.0, 1.0)
}

/// The height fog layer's mean density (1 below `base`, thinning linearly to 0 at
/// `base + depth`) along a line from height `a` to height `b`.
fn layer_density(a: f32, b: f32, base: f32, depth: f32) -> f32 {
    let depth = depth.max(1e-3);
    let (u, v) = ((a - base) / depth, (b - base) / depth);
    // The density's integral up to u, from 0 (below 0 it is 1 throughout).
    let integral = |u: f32| {
        if u < 0.0 {
            u
        } else if u < 1.0 {
            u - 0.5 * u * u
        } else {
            0.5
        }
    };
    if (v - u).abs() < 1e-4 {
        (1.0 - u).clamp(0.0, 1.0)
    } else {
        (integral(v) - integral(u)) / (v - u)
    }
}

/// The names a component lists in its `PropertyOverrides`.
fn overrides(p: &Partition, o: Object) -> Result<Vec<String>> {
    Ok(elements(p, o, "PropertyOverrides")?
        .into_iter()
        .filter_map(|v| match v {
            Value::String(Some(s)) => Some(s.to_owned()),
            _ => None,
        })
        .collect())
}

/// A `Vec4` value.
fn vec4(p: &Partition, v: Option<Value>) -> Result<[f32; 4]> {
    let Some(Value::Struct(o)) = v else {
        bail!("{}: {v:?} is not a Vec4", p.name);
    };
    Ok([
        float(p, o, "x")?,
        float(p, o, "y")?,
        float(p, o, "z")?,
        float(p, o, "w")?,
    ])
}

fn boolean(p: &Partition, o: Object, name: &str) -> Result<bool> {
    match field(p, o, name)? {
        Some(Value::Bool(b)) => Ok(b),
        other => bail!("{}: {name} is {other:?}, not a bool", p.name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ebx::tests::{Builder, F, V};

    fn v3(v: [f32; 3]) -> V {
        V::Struct(v.map(V::F32).to_vec())
    }

    fn environment() -> Vec<u8> {
        environment_with(&[])
    }

    /// [`environment`] with a `ShaderParamsComponentData` setting each of `params`.
    fn environment_with(params: &[(&'static str, [f32; 4])]) -> Vec<u8> {
        let colour = F::Struct("Vec3");
        let mut b = Builder::default()
            .ty(
                "Vec3",
                false,
                &[("x", F::F32), ("y", F::F32), ("z", F::F32)],
            )
            .ty(
                "Vec4",
                false,
                &[("x", F::F32), ("y", F::F32), ("z", F::F32), ("w", F::F32)],
            )
            .ty(
                "ShaderParamsComponentData",
                true,
                &[("ParameterName", F::Str), ("Vec4Value", F::Struct("Vec4"))],
            )
            .ty("VisualEnvironmentBlueprint", true, &[])
            .ty(
                "OutdoorLightComponentData",
                true,
                &[
                    ("SunColor", colour),
                    ("GroundColor", colour),
                    ("SkyColor", colour),
                    ("SunIntensity", F::F32),
                    ("SunRotationY", F::F32),
                    ("SunRotationX", F::F32),
                ],
            )
            .ty(
                "TonemapComponentData",
                true,
                &[
                    ("ExposureCompensation", F::F32),
                    ("MaxEV", F::F32),
                    ("MinEV", F::F32),
                ],
            )
            .instance("VisualEnvironmentBlueprint", [1; 16], vec![])
            .instance(
                "TonemapComponentData",
                [2; 16],
                vec![V::F32(1.0), V::F32(15.0), V::F32(14.0)],
            )
            .instance(
                "OutdoorLightComponentData",
                [3; 16],
                vec![
                    v3([1.0, 0.8, 0.6]),
                    v3([0.05; 3]),
                    v3([0.3, 0.3, 0.4]),
                    V::F32(170_000.0),
                    V::F32(30.0),
                    V::F32(90.0),
                ],
            );
        for (k, (name, v)) in params.iter().enumerate() {
            b = b.instance(
                "ShaderParamsComponentData",
                [10 + k as u8; 16],
                vec![V::Str(name), V::Struct(v.map(V::F32).to_vec())],
            );
        }
        b.build("lighting/day_ve", [4; 16])
    }

    /// The night's `RetroRefIntensity_VE` (15, 50, 0.3, 0.01 in
    /// `lighting_mainlevel_twilight_02_neutral_ve`) gives the cat's eyes' glint its
    /// `w`; another parameter doesn't, and a time setting none leaves it 0.
    #[test]
    fn reads_the_cat_eyes_glint_from_the_shader_parameters() {
        let read = |params| {
            let data = environment_with(params);
            Lighting::parse(&Partition::parse(&data).unwrap())
                .unwrap()
                .retro_reflect
        };
        assert_eq!(read(&[]), 0.0);
        assert_eq!(read(&[("Overall_NormalIntensity_VE", [1.0; 4])]), 0.0);
        let night = [
            ("Overall_NormalIntensity_VE", [1.0; 4]),
            ("RetroRefIntensity_VE", [15.0, 50.0, 0.3, 0.01]),
        ];
        assert_eq!(read(&night), 0.01);
        assert_eq!(
            read(&[("RetroRefIntensity_VE", [0.0, 0.0, 0.0, f32::NAN])]),
            0.0
        );
    }

    #[test]
    fn reads_the_sun_the_sky_and_the_exposure() {
        let data = environment();
        let l = Lighting::parse(&Partition::parse(&data).unwrap()).unwrap();
        assert_eq!(
            l,
            Lighting {
                sun_colour: [1.0, 0.8, 0.6],
                sun_intensity: 170_000.0,
                sun_rotation: [90.0, 30.0],
                sky_colour: [0.3, 0.3, 0.4],
                ground_colour: [0.05; 3],
                ev: [14.0, 15.0],
                exposure_compensation: 1.0,
                retro_reflect: 0.0,
            }
        );
        // Bearing 90° is +x; 30° up.
        let d = l.sun_direction();
        assert!((d[0] - 0.866).abs() < 1e-3 && (d[1] - 0.5).abs() < 1e-6 && d[2].abs() < 1e-6);
        // The sun meters at EV 16.25, one stop brighter is still above the range.
        assert_eq!(l.ev(), 15.0);
        assert!((l.exposure() - 1.0 / (1.2 * 32768.0)).abs() < 1e-9);
        // A dim sun meters inside the range: 0.18 × 2000π / π × 8 = 2^11.49…, one
        // stop brighter.
        let dim = Lighting {
            sun_intensity: 2000.0 * std::f32::consts::PI,
            ev: [0.0, 15.0],
            ..l
        };
        assert!((dim.ev() - (2880.0f32.log2() - 1.0)).abs() < 1e-4);
        // No sun at all: the bottom of the range.
        let none = Lighting {
            sun_intensity: 0.0,
            ..dim
        };
        assert_eq!(none.ev(), 0.0);
    }

    /// A visual environment with only a sky, enabled or not.
    fn sky(enabled: bool) -> Vec<u8> {
        Builder::default()
            .ty("Vec2", false, &[("x", F::F32), ("y", F::F32)])
            .ty("VisualEnvironmentBlueprint", true, &[])
            .ty(
                "SkyComponentData",
                true,
                &[
                    ("PanoramicTexture", F::Ref),
                    ("SkyGradientTexture", F::Ref),
                    ("PanoramicAlphaTexture", F::Ref),
                    ("LuminanceScale", F::F32),
                    ("PanoramicRotation", F::F32),
                    ("PanoramicUVMinX", F::F32),
                    ("PanoramicUVMinY", F::F32),
                    ("PanoramicUVMaxX", F::F32),
                    ("PanoramicUVMaxY", F::F32),
                    ("SunSize", F::F32),
                    ("SunScale", F::F32),
                    ("Enable", F::Bool),
                    ("DrawSunDisc", F::Bool),
                ],
            )
            .import([7; 16], [8; 16])
            .import([9; 16], [10; 16])
            .instance("VisualEnvironmentBlueprint", [1; 16], vec![])
            .instance(
                "SkyComponentData",
                [2; 16],
                vec![
                    V::Ref(0x8000_0001),
                    V::Ref(0x8000_0000),
                    V::Ref(0),
                    V::F32(983.0),
                    V::F32(0.44),
                    V::F32(0.0),
                    V::F32(-0.02),
                    V::F32(1.0),
                    V::F32(1.0),
                    V::F32(0.001),
                    V::F32(1e7),
                    V::Bool(enabled),
                    V::Bool(true),
                ],
            )
            .build("lighting/sky_ve", [4; 16])
    }

    #[test]
    fn reads_the_sky_and_its_textures() {
        let data = sky(true);
        let s = Sky::parse(&Partition::parse(&data).unwrap()).unwrap();
        assert_eq!(
            s,
            Some(Sky {
                panorama: Some([9; 16]),
                gradient: Some([7; 16]),
                mask: None,
                luminance_scale: 983.0,
                rotation: 0.44,
                uv: [0.0, -0.02, 1.0, 1.0],
                sun_disc: true,
                sun_size: 0.001,
                sun_scale: 1e7,
            })
        );
        let data = sky(false);
        assert_eq!(Sky::parse(&Partition::parse(&data).unwrap()).unwrap(), None);
        // No sky at all is none either.
        let data = environment();
        assert_eq!(Sky::parse(&Partition::parse(&data).unwrap()).unwrap(), None);
    }

    #[test]
    fn a_partition_without_the_components_is_an_error() {
        // The builder's empty array names type 2, so three types at least.
        let data = Builder::default()
            .ty("Vec2", false, &[("x", F::F32), ("y", F::F32)])
            .ty("Vec3", false, &[("x", F::F32)])
            .ty("VisualEnvironmentBlueprint", true, &[("Name", F::Str)])
            .instance("VisualEnvironmentBlueprint", [1; 16], vec![V::Str("empty")])
            .build("lighting/empty_ve", [4; 16]);
        let e = Lighting::parse(&Partition::parse(&data).unwrap()).unwrap_err();
        assert_eq!(e.0, "lighting/empty_ve: no OutdoorLightComponentData");
    }

    #[test]
    fn a_blend_ends_on_its_two_times_and_stays_finite() {
        let day = Lighting {
            sun_intensity: 170_000.0,
            sun_rotation: [153.0, 35.0],
            ev: [14.25, 15.0],
            exposure_compensation: 1.1,
            retro_reflect: 0.0,
            ..Lighting::FALLBACK
        };
        let night = Lighting {
            sun_colour: [1.0; 3],
            sun_intensity: 6.0,
            sun_rotation: [229.6, 90.0],
            ev: [0.75, 2.25],
            retro_reflect: 0.01,
            exposure_compensation: -1.1,
            ..Lighting::FALLBACK
        };
        let close = |a: &Lighting, b: &Lighting| {
            let d = |x: f32, y: f32| (x - y).abs() <= 1e-3 * x.abs().max(1.0);
            d(a.sun_intensity, b.sun_intensity)
                && d(a.sun_rotation[0], b.sun_rotation[0])
                && d(a.sun_rotation[1], b.sun_rotation[1])
                && d(a.ev[0], b.ev[0])
                && d(a.exposure_compensation, b.exposure_compensation)
                && (0..3).all(|k| d(a.sun_colour[k], b.sun_colour[k]))
        };
        assert!(close(&Lighting::blend(&day, &night, 0.0), &day));
        assert!(close(&Lighting::blend(&day, &night, 1.0), &night));
        // Halfway, the sun is the geometric mean: 1,010 lux, not 85,000.
        let half = Lighting::blend(&day, &night, 0.5);
        assert!((half.retro_reflect - 0.005).abs() < 1e-6);
        assert!((half.sun_intensity - (170_000.0f32 * 6.0).sqrt()).abs() < 1.0);
        assert!((half.sun_rotation[0] - 191.3).abs() < 1e-3);
        // Across north the short way: 350° to 10° passes 0°, not 180°.
        let a = Lighting {
            sun_rotation: [350.0, 0.0],
            ..day
        };
        let b = Lighting {
            sun_rotation: [10.0, 0.0],
            ..day
        };
        assert!(Lighting::blend(&a, &b, 0.5).sun_rotation[0].abs() < 1e-3);
        for t in [
            -1.0,
            0.0,
            0.25,
            0.5,
            0.75,
            1.0,
            2.0,
            f32::NAN,
            f32::INFINITY,
        ] {
            let l = Lighting::blend(&day, &night, t);
            assert!(l.exposure().is_finite() && l.exposure() > 0.0, "{t}: {l:?}");
            assert!(l.sun_direction().iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn the_clock_blends_between_its_keys() {
        assert_eq!(Clock::parse("13:00"), Some(Clock { hours: 13.0 }));
        assert_eq!(Clock::parse("06:30").unwrap().label(), "06:30");
        for bad in ["24:00", "12:60", "1:00", "noon", "", "12:5x"] {
            assert_eq!(Clock::parse(bad), None, "{bad}");
        }
        assert_eq!(Clock::new(-1.0).hours, 23.0);
        assert_eq!(Clock::new(f32::NAN).hours, 0.0);
        // On a key: that time alone.
        assert_eq!(Clock::new(13.0).blend(), (0, 2, 0.0));
        assert_eq!(Clock::new(2.0).blend(), (1, 2, 0.0));
        // Halfway between midday and the evening's low sun.
        let (a, b, t) = Clock::new(16.25).blend();
        assert_eq!((a, b), (0, 2));
        assert!((t - 0.5).abs() < 1e-6);
        // Across midnight: 22:00's night to 02:00's.
        let (a, b, _) = Clock::new(0.0).blend();
        assert_eq!((a, b), (1, 1));
        let (a, b, t) = Clock::new(1.0).blend();
        assert_eq!((a, b), (1, 1));
        assert!((0.0..=1.0).contains(&t));
        // Every minute of the day blends two real times by a fraction in [0, 1].
        for m in 0..24 * 60 {
            let (a, b, t) = Clock::new(m as f32 / 60.0).blend();
            assert!(a < TIMES.len() && b < TIMES.len() && (0.0..=1.0).contains(&t));
        }
    }

    #[test]
    fn a_lut_is_read_with_green_up_the_rows() {
        // Heat's identity LUT: red along a row, green up the rows, blue across slices.
        let mut pixels = Vec::new();
        for b in 0..33u32 {
            for row in 0..33u32 {
                for r in 0..33u32 {
                    let g = 32 - row;
                    let w = [r, g, b].map(|v| v * 1023 / 32);
                    pixels.extend((w[0] | w[1] << 10 | w[2] << 20 | 3 << 30).to_le_bytes());
                }
            }
        }
        let lut = decode_lut(&pixels).unwrap();
        assert_eq!(lut[0], [0.0; 3]);
        assert_eq!(lut[32], [1.0, 0.0, 0.0]);
        assert_eq!(lut[32 * 33], [0.0, 1.0, 0.0]);
        assert_eq!(lut[32 * 33 * 33], [0.0, 0.0, 1.0]);
        assert!(decode_lut(&pixels[4..]).is_err());
        // Baked with no change, it is itself; and the same as no LUT.
        // (within a code: the LUT above is rounded down).
        let baked = Grading::NEUTRAL.bake(Some(&lut));
        let codes = |w: u32| [0, 10, 20].map(|s| ((w >> s) & 1023) as i32);
        for (a, b) in baked.iter().zip(Grading::NEUTRAL.bake(None)) {
            let (a, b) = (codes(*a), codes(b));
            assert!((0..3).all(|k| (a[k] - b[k]).abs() <= 1), "{a:?} {b:?}");
        }
        assert_eq!(baked.len(), LUT_TEXELS);
        assert_eq!(baked[0], 3 << 30);
        assert_eq!(baked[LUT_TEXELS - 1], u32::MAX);
        // Between texels it is read between them: half red at red 16.5 of 32.
        let mid = trilinear(&lut, [16.5 / 32.0, 0.0, 0.0]);
        assert!((mid[0] - 16.5 / 32.0).abs() < 1e-3);
    }

    #[test]
    fn saturation_and_contrast_are_baked_into_the_lut() {
        let red = |w: u32| (w & 1023) as f32 / 1023.0;
        let green = |w: u32| ((w >> 10) & 1023) as f32 / 1023.0;
        let at = |r: usize, g: usize, b: usize| r + 33 * g + 33 * 33 * b;
        // No saturation: pure red becomes its luma, grey.
        let grey = Grading {
            saturation: [0.0; 3],
            ..Grading::NEUTRAL
        }
        .bake(None);
        let w = grey[at(32, 0, 0)];
        assert!((red(w) - 0.2126).abs() < 1e-3 && (green(w) - 0.2126).abs() < 1e-3);
        // More contrast: a quarter goes darker, mid-grey stays.
        let steep = Grading {
            contrast: [2.0; 3],
            ..Grading::NEUTRAL
        }
        .bake(None);
        assert_eq!(red(steep[at(8, 8, 8)]), 0.0);
        assert!((red(steep[at(16, 16, 16)]) - 0.5).abs() < 1e-3);
        // A LUT of the wrong size is left out.
        assert_eq!(
            Grading::NEUTRAL.bake(Some(&[[0.5; 3]; 8])),
            Grading::NEUTRAL.bake(None)
        );
    }

    /// Reads midday and tealnight from the store `NFSH_STORE` points at.
    #[test]
    fn reads_midday_and_tealnight() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let day = Lighting::read(&store, MIDDAY).unwrap();
        let night = Lighting::read(&store, TEALNIGHT).unwrap();
        // Read on the owner's store, 2026-10-31.
        assert_eq!(day.sun_intensity, 170_000.0);
        assert_eq!(day.sun_rotation, [153.071, 34.724]);
        assert_eq!(day.ev, [14.25, 15.0]);
        assert_eq!(night.sun_intensity, 6.0);
        assert_eq!(night.sun_rotation, [229.606, 90.0]);
        assert_eq!(night.ev, [0.75, 2.25]);
        assert_eq!(night.exposure_compensation, -1.1);
        // Each at the top of its range: the sun meters brighter than it allows.
        assert_eq!(day.ev(), 15.0);
        assert_eq!(night.ev(), 2.25);
        // The cat's eyes glint at night alone (2026-12-20): the days set no
        // RetroRefIntensity_VE.
        assert_eq!(night.retro_reflect, 0.01);
        for (name, ve) in TIMES {
            let want = if ve == TEALNIGHT { 0.01 } else { 0.0 };
            assert_eq!(
                Lighting::read(&store, ve).unwrap().retro_reflect,
                want,
                "{name}"
            );
        }
        // Their skies (2026-11-15): a photographed panorama each, in cd/m² over
        // LuminanceScale, with a gradient and a mask.
        let day = Sky::read(&store, MIDDAY).unwrap().unwrap();
        let night = Sky::read(&store, TEALNIGHT).unwrap().unwrap();
        assert_eq!((day.luminance_scale, day.rotation), (983.0, 0.44));
        assert_eq!(day.uv, [0.0, -0.02, 1.0, 1.0]);
        assert_eq!(
            (day.sun_disc, day.sun_size, day.sun_scale),
            (true, 0.001, 1e7)
        );
        assert_eq!((night.luminance_scale, night.rotation), (30.0, 0.719));
        assert_eq!(
            (night.sun_disc, night.sun_size, night.sun_scale),
            (true, 0.002, 50.0)
        );
        for s in [day, night] {
            assert!(s.panorama.is_some() && s.gradient.is_some() && s.mask.is_some());
        }
        // The low sun (2026-12-04): 800 lux, 20° up, exposed for dusk.
        let morning = Lighting::read(&store, MORNING).unwrap();
        assert_eq!(morning.sun_intensity, 800.0);
        assert_eq!(morning.sun_rotation, [118.452, 20.0]);
        assert_eq!(morning.ev, [6.5, 7.25]);
        assert_eq!(morning.exposure_compensation, 0.9);
        let sky = Sky::read(&store, MORNING).unwrap().unwrap();
        assert_eq!((sky.luminance_scale, sky.rotation), (88.3, 0.836));
    }

    /// Each time's grading and LUT from the store `NFSH_STORE` points at.
    #[test]
    fn reads_the_gradings_and_their_luts() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let mut textures = Textures::new(&store).unwrap();
        // Read on the owner's store, 2026-12-05: the neutral night sets no LUT, its
        // post effects do (lut_roboto_twilight_02_v04), with less saturation and a
        // little more contrast.
        assert_eq!(Grading::read(&store, TEALNIGHT).unwrap().lut, None);
        let [day, night, morning, overcast] =
            GRADINGS.map(|name| Grading::read(&store, name).unwrap());
        // The overcast day's post effects set a LUT and leave the rest neutral.
        assert!(overcast.lut.is_some());
        assert_eq!(
            (overcast.saturation, overcast.contrast),
            ([1.0; 3], [1.0; 3])
        );
        assert_eq!(night.saturation, [0.85; 3]);
        assert_eq!(night.contrast, [1.05; 3]);
        assert_eq!(night.brightness, [1.0; 3]);
        assert_eq!((day.saturation, day.contrast), ([0.95; 3], [1.0; 3]));
        assert_eq!((morning.saturation, morning.contrast), ([0.9; 3], [1.0; 3]));
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 0.002);
        let at = |l: &[[f32; 3]], [r, g, b]: [usize; 3]| l[r + 33 * g + 33 * 33 * b];
        let luts: Vec<_> = [day, night, morning]
            .map(|g| read_lut(&mut textures, &g.lut.unwrap()).unwrap())
            .into();
        // Black stays black and pure red red; the night's lifts its shadows towards
        // teal and keeps white, midday's dims white.
        for l in &luts {
            assert!(near(at(l, [0, 0, 0]), [0.0; 3]));
            assert_eq!(at(l, [32, 0, 0])[1..], [0.0, 0.0]);
        }
        let night = &luts[1];
        assert!(near(at(night, [4, 4, 4]), [0.046, 0.058, 0.067]));
        assert!(near(at(night, [32, 32, 32]), [1.0; 3]));
        assert!(near(at(&luts[0], [32, 32, 32]), [0.866, 0.908, 0.797]));
    }

    /// Each time's fog from the store `NFSH_STORE` points at.
    #[test]
    fn reads_the_fogs() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let [day, night, morning, overcast] =
            std::array::from_fn(|i| Fog::read(&store, &[TIMES[i].1, GRADINGS[i]]).unwrap());
        assert!(overcast.enable && overcast.end > overcast.start);
        // Read on the owner's store, 2026-12-06. The post effects override only
        // Enable (on), so each neutral environment's fog stands.
        assert!(day.enable && night.enable && morning.enable);
        assert_eq!((day.start, day.end), (100.0, 8000.0));
        assert_eq!(day.curve, [2.232666, -2.122824, 0.8088296, -0.041580558]);
        assert_eq!((day.height_start, day.height_end), (100.0, 3500.0));
        assert_eq!(
            (day.height_altitude, day.height_depth, day.height_visibility),
            (0.0, 110.0, 2000.0)
        );
        assert_eq!(day.height_follow_camera, 1.0);
        // The night's fog is closer, its height fog lies 150 m up, 200 m deep, and
        // its curve is the default's (1 throughout).
        assert_eq!((night.start, night.end), (50.0, 3200.0));
        assert!(night.height_enable);
        assert_eq!(
            (
                night.height_altitude,
                night.height_depth,
                night.height_visibility
            ),
            (150.0, 200.0, 5500.0)
        );
        assert_eq!((night.height_start, night.height_end), (0.0, 700.0));
        assert_eq!(night.height_curve, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!((morning.start, morning.end), (150.0, 13000.0));
        for f in [day, night, morning] {
            assert_eq!(f.distance_multiplier, 1.0);
            // Next to none by the eye (the night's curve starts at 0.01); most of
            // the light gone at the far end.
            assert!(f.amount(0.0, 10.0, 0.0) < 0.02);
            assert!(f.amount(20_000.0, 10.0, 0.0) > 0.85);
        }
    }

    /// Each time's fog in its rain look, from the store `NFSH_STORE` points at.
    #[test]
    fn reads_the_fogs_in_rain() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let dry: [Fog; 4] =
            std::array::from_fn(|i| Fog::read(&store, &[TIMES[i].1, GRADINGS[i]]).unwrap());
        let wet: [Fog; 4] = std::array::from_fn(|i| {
            Fog::read(&store, &[TIMES[i].1, GRADINGS[i], RAIN_LOOKS[i]]).unwrap()
        });
        // Read on the owner's store, 2026-12-13: by day the rain looks have no fog,
        // so each day's stands.
        for i in [0, 2, 3] {
            assert_eq!(wet[i], dry[i], "{}", TIMES[i].0);
        }
        // The night's pulls its fog in from 3,200 m to 400 m and halves the height
        // fog's visibility; the height fog stays on (the rain look doesn't set it).
        let night = wet[1];
        assert_eq!((night.start, night.end), (25.0, 400.0));
        assert_eq!(night.height_visibility, 2500.0);
        assert_eq!(
            night.curve,
            [-0.48109865, 1.1595583, 0.11570561, 0.015000105]
        );
        assert!(night.enable && night.height_enable);
        assert_eq!(night.height_altitude, dry[1].height_altitude);
        assert!(night.amount(300.0, 10.0, 0.0) > dry[1].amount(300.0, 10.0, 0.0) + 0.3);
    }

    #[test]
    fn fog_blends_toward_the_rain_look() {
        let a = Fog {
            enable: true,
            start: 50.0,
            end: 3200.0,
            curve: [0.0, 0.0, 1.0, 0.0],
            height_enable: true,
            height_visibility: 5500.0,
            gradient: true,
            ..Fog::NONE
        };
        let b = Fog {
            start: 25.0,
            end: 400.0,
            curve: [0.0, 0.0, 0.0, 1.0],
            height_visibility: 2500.0,
            gradient: false,
            ..a
        };
        assert_eq!(Fog::blend(&a, &b, 0.0), a);
        assert_eq!(Fog::blend(&a, &b, 1.0), b);
        let half = Fog::blend(&a, &b, 0.5);
        assert_eq!((half.start, half.end), (37.5, 1800.0));
        assert_eq!(half.curve, [0.0, 0.0, 0.5, 0.5]);
        assert_eq!(half.height_visibility, 4000.0);
        // Switches flip half way.
        assert!(Fog::blend(&a, &b, 0.49).gradient && !half.gradient);
        // Out of range or not a number: held to the ends.
        assert_eq!(Fog::blend(&a, &b, 7.0), b);
        assert_eq!(Fog::blend(&a, &b, f32::NAN), a);
        // More of the rain look, more fog at a middle distance.
        let at = |t| Fog::blend(&a, &b, t).amount(300.0, 10.0, 0.0);
        assert!(at(0.0) < at(0.5) && at(0.5) < at(1.0));
    }

    #[test]
    fn fog_grows_with_distance_and_thins_with_height() {
        let fog = Fog {
            enable: true,
            start: 100.0,
            end: 1100.0,
            curve: [0.0, 0.0, 1.0, 0.0],
            height_enable: true,
            height_end: 1.0,
            height_curve: [0.0, 0.0, 0.0, 1.0],
            height_depth: 100.0,
            height_visibility: 1000.0,
            ..Fog::NONE
        };
        assert_eq!(fog.amount(50.0, 200.0, 200.0), 0.0);
        let mut last = 0.0;
        for d in [200.0, 400.0, 800.0, 1600.0] {
            let a = fog.amount(d, 200.0, 200.0);
            assert!(a > last, "{a} at {d} m");
            last = a;
        }
        // The depth fog alone above the layer; the layer adds below it.
        assert!((fog.amount(600.0, 200.0, 200.0) - 0.5).abs() < 1e-6);
        let low = fog.amount(600.0, 0.0, 0.0);
        assert!((low - (1.0 - 0.5 * (-VISIBLE * 0.6f32).exp())).abs() < 1e-5);
        // Halfway up the layer, half as thick; a line through it, between.
        assert!((layer_density(50.0, 50.0, 0.0, 100.0) - 0.5).abs() < 1e-6);
        assert!((layer_density(0.0, 100.0, 0.0, 100.0) - 0.5).abs() < 1e-6);
        assert!((layer_density(-100.0, 0.0, 0.0, 100.0) - 1.0).abs() < 1e-6);
        // Off, or given nonsense: none.
        assert_eq!(Fog::NONE.amount(1e4, 0.0, 0.0), 0.0);
        assert_eq!(fog.amount(f32::NAN, 0.0, 0.0), 0.0);
        assert_eq!(fog.amount(f32::INFINITY, 0.0, 0.0), 0.0);
    }
}
