//! Each time of day's fog ([`frostbite::lighting::Fog`]) as the shader reads it: one
//! entry a time, in a storage buffer beside the lamps; zone.wgsl's `fog_of` reckons
//! it as [`frostbite::lighting::Fog::amount`] does. Its colour is the time's sky
//! gradient along the view ray (`fog_colour`), the gradients one layer a time in a
//! texture array ([`gradients`]); a time without one takes the light in the air.

use std::sync::Arc;

use ash::vk;
use frostbite::lighting::{self, VISIBLE};

use crate::gpu::{Gpu, Result};
use crate::resource::{Image, Mip};
use crate::zone::{Loaded, mips, sampled_format};

/// One time's fog for the shader.
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Fog {
    /// The depth fog's start and end, then the height fog's, in metres of distance
    /// already multiplied by the fog's distance multiplier.
    pub ramp: [f32; 4],
    /// The depth fog's cubic; all 0 (no fog) when it is off.
    pub curve: [f32; 4],
    /// The height fog's cubic.
    pub height_curve: [f32; 4],
    /// The height fog's altitude, depth, extinction per metre at full density (0: no
    /// height fog) and how much the eye's height raises the altitude.
    pub height: [f32; 4],
    /// The sky gradient's values to exposed light (`LuminanceScale` × the time's
    /// exposure, as [`crate::sky::Look::scale`]), the bearing of its left edge in
    /// turns, 1 where the fog takes its colour (0: the light in the air), and the
    /// time's exposure ([`Fog::with_exposure`]), which the zone shader's glows take.
    pub sky: [f32; 4],
    /// The time's baked sky light ([`Fog::with_probe`]): what each of its terms
    /// (constant, x, y, z of the normal) adds to a white surface's luminance before
    /// exposure, with 1 in the first's w and in the second's the share of the sun's
    /// light on the ground sent back up ([`frostbite::gigrid::bounce`]); all 0 where
    /// the time has none, and the zone shader lights it by the sky's colour instead.
    pub probe: [[f32; 4]; 4],
    /// Where the time's local light grid lies ([`Fog::with_local`]): its least
    /// corner in metres and its points per metre.
    pub grid: [f32; 4],
    /// Its points along x, y and z, and the index of its first in the scene's
    /// [`crate::scene::Scene::local_light`]; -1 there where the time has none.
    pub grid_size: [f32; 4],
    /// The time's cat's eyes' glint ([`Fog::with_retro_reflect`]) in `x`; the rest 0.
    pub retro: [f32; 4],
}

impl Fog {
    /// No fog.
    pub const NONE: Self = Self {
        ramp: [0.0; 4],
        curve: [0.0; 4],
        height_curve: [0.0; 4],
        height: [0.0; 4],
        sky: [0.0; 4],
        probe: [[0.0; 4]; 4],
        grid: [0.0; 4],
        grid_size: [0.0, 0.0, 0.0, -1.0],
        retro: [0.0; 4],
    };

    /// `f` for the shader; [`Fog::NONE`] when it is off or its numbers aren't finite.
    pub fn of(f: &lighting::Fog) -> Self {
        let m = f.distance_multiplier;
        if !f.enable || !(m.is_finite() && m > 0.0) {
            return Self::NONE;
        }
        let height_on = f.height_enable && f.height_visibility > 0.0;
        let out = Self {
            ramp: [f.start, f.end, f.height_start, f.height_end].map(|d| d / m),
            curve: f.curve,
            height_curve: f.height_curve,
            height: [
                f.height_altitude,
                f.height_depth,
                if height_on {
                    VISIBLE / f.height_visibility * m
                } else {
                    0.0
                },
                f.height_follow_camera,
            ],
            sky: [0.0; 4],
            ..Self::NONE
        };
        let all = [out.ramp, out.curve, out.height_curve, out.height];
        if all.iter().flatten().all(|v| v.is_finite()) {
            out
        } else {
            Self::NONE
        }
    }

    /// `self` coloured by its time's sky gradient, drawn as `look` draws it, where
    /// `f` (the fog it was made of) asks for that; unchanged where it doesn't or the
    /// look's numbers aren't finite.
    pub fn with_sky(self, f: &lighting::Fog, look: &crate::sky::Look) -> Self {
        let ok = look.scale.is_finite() && look.scale >= 0.0 && look.rotation.is_finite();
        if !f.gradient
            || !ok
            || (Self {
                probe: self.probe,
                ..Self::NONE
            }) == self
        {
            return self;
        }
        Self {
            sky: [look.scale, look.rotation, 1.0, 0.0],
            ..self
        }
    }
}

impl Fog {
    /// `self` carrying its time's exposure (what a luminance, cd/m², is multiplied by
    /// to give exposed light: [`frostbite::lighting::Lighting::exposure`]), 0 where it
    /// isn't finite or is negative. Taken after [`Fog::with_sky`].
    pub fn with_exposure(mut self, exposure: f32) -> Self {
        self.sky[3] = if exposure.is_finite() && exposure > 0.0 {
            exposure
        } else {
            0.0
        };
        self
    }
}

impl Fog {
    /// `self` carrying its time's cat's eyes' glint, the share of their
    /// `retroReflectiveSwitch` they glint at
    /// ([`frostbite::lighting::Lighting::retro_reflect`]), 0 where it isn't finite or
    /// is negative.
    pub fn with_retro_reflect(mut self, retro: f32) -> Self {
        self.retro[0] = if retro.is_finite() {
            retro.max(0.0)
        } else {
            0.0
        };
        self
    }
}

impl Fog {
    /// `self` lit by its time's baked sky light, `probe`'s terms at no exposure
    /// ([`frostbite::gigrid::Probe::shader_terms`]), and the sun's light off the
    /// ground at `bounce` ([`frostbite::gigrid::bounce`]); unchanged where a term
    /// isn't finite, no bounce where it isn't.
    pub fn with_probe(mut self, probe: &frostbite::gigrid::Probe, bounce: f32) -> Self {
        let terms = probe.shader_terms(1.0, 1.0);
        if terms.iter().flatten().all(|v| v.is_finite()) {
            let bounce = if bounce.is_finite() {
                bounce.max(0.0)
            } else {
                0.0
            };
            let w = [1.0, bounce, 0.0, 0.0];
            for (i, t) in terms.iter().enumerate() {
                self.probe[i] = [t[0], t[1], t[2], w[i]];
            }
        }
        self
    }
}

impl Fog {
    /// `self` with its time's local light, the grid of `dims` points `step` metres
    /// apart from `corner` whose first point is `first` in the scene's
    /// [`crate::scene::Scene::local_light`]; unchanged where the numbers aren't
    /// finite, the step isn't positive or a size is 0.
    pub fn with_local(mut self, corner: [f32; 3], step: f32, dims: [u32; 3], first: usize) -> Self {
        let ok = corner.iter().all(|v| v.is_finite())
            && step.is_finite()
            && step > 0.0
            && dims.iter().all(|&d| d > 0 && d < 1 << 16)
            && first < 1 << 24;
        if ok {
            self.grid = [corner[0], corner[1], corner[2], 1.0 / step];
            self.grid_size = [dims[0] as f32, dims[1] as f32, dims[2] as f32, first as f32];
        }
        self
    }
}

/// The times' sky gradients `loaded` (one per time, in [`Fog`]'s order) as one
/// texture array, each its top mip, and which of them made it in: a gradient that is
/// missing, can't be sampled, or isn't the first usable one's format and size is a
/// black layer, and listed in `missing` with why. One black texel a layer where none
/// is usable.
pub fn gradients(
    gpu: &Arc<Gpu>,
    loaded: &[Option<Loaded>],
    missing: &mut Vec<(String, String)>,
) -> Result<(Image, Vec<bool>)> {
    // Each usable one's format, top mip and its bytes.
    let mut top: Vec<Option<(vk::Format, Mip, &[u8])>> = loaded
        .iter()
        .map(|l| {
            let (name, texture, data) = l.as_ref()?;
            let made = sampled_format(gpu, texture).and_then(|format| {
                let m = *mips(texture, data.len())?.first().ok_or("no mips")?;
                let end = texture
                    .mip(0, 0)
                    .filter(|r| r.end <= data.len())
                    .ok_or("its top mip is past the chunk")?
                    .end;
                Ok((format, m, &data[m.offset as usize..end]))
            });
            made.map_err(|why| missing.push((name.clone(), why))).ok()
        })
        .collect();
    let first = top
        .iter()
        .flatten()
        .next()
        .map(|&(f, m, d)| (f, m.width, m.height, d.len()));
    let Some((format, width, height, bytes)) = first else {
        let mip = Mip {
            offset: 0,
            width: 1,
            height: 1,
        };
        let n = loaded.len().max(1);
        let black = vec![0u8; 4 * n];
        let image = Image::sampled_array(
            gpu,
            vk::Format::R8G8B8A8_UNORM,
            &[mip],
            (n as u32, 4),
            &black,
        )?;
        return Ok((image, vec![false; loaded.len()]));
    };
    for (t, l) in top.iter_mut().zip(loaded) {
        if let Some((f, m, d)) = *t
            && (f, m.width, m.height, d.len()) != (format, width, height, bytes)
        {
            if let Some((name, ..)) = l {
                missing.push((
                    name.clone(),
                    format!(
                        "{f:?} {}×{}, not the first gradient's {format:?} {width}×{height}",
                        m.width, m.height
                    ),
                ));
            }
            *t = None;
        }
    }
    // All zeros is black in the block formats a gradient comes in, as in the others.
    let mut data = vec![0u8; bytes * top.len().max(1)];
    for (i, t) in top.iter().enumerate() {
        if let Some((.., d)) = t {
            data[i * bytes..][..bytes].copy_from_slice(d);
        }
    }
    let mip = Mip {
        offset: 0,
        width,
        height,
    };
    let layers = top.len().max(1) as u32;
    let image = Image::sampled_array(gpu, format, &[mip], (layers, bytes as u64), &data)?;
    Ok((image, top.iter().map(Option::is_some).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probe_marks_its_time_lit_by_it() {
        use frostbite::gigrid::Probe;
        let p = Probe {
            sh: [[2.0; 3], [0.0; 3], [1.0, 2.0, 3.0], [0.0; 3]],
        };
        let f = Fog::NONE.with_probe(&p, 0.1);
        assert_eq!(f.probe[0][3], 1.0);
        assert_eq!(f.probe[1][3], 0.1);
        assert_eq!(f.probe[2][3], 0.0);
        assert!(f.probe[2][2] > f.probe[2][0]);
        assert_eq!(Fog::NONE.with_probe(&p, f32::NAN).probe[1][3], 0.0);
        let broken = Probe {
            sh: [[f32::INFINITY; 3], [0.0; 3], [0.0; 3], [0.0; 3]],
        };
        assert_eq!(Fog::NONE.with_probe(&broken, 0.1), Fog::NONE);
    }

    #[test]
    fn a_local_grid_marks_where_it_lies() {
        let f = Fog::NONE.with_local([10.0, 46.0, -5.0], 4.0, [3, 2, 5], 30);
        assert_eq!(f.grid, [10.0, 46.0, -5.0, 0.25]);
        assert_eq!(f.grid_size, [3.0, 2.0, 5.0, 30.0]);
        assert_eq!(Fog::NONE.grid_size[3], -1.0);
        assert_eq!(Fog::NONE.with_local([0.0; 3], 0.0, [1; 3], 0), Fog::NONE);
        assert_eq!(
            Fog::NONE.with_local([f32::NAN; 3], 1.0, [1; 3], 0),
            Fog::NONE
        );
        assert_eq!(Fog::NONE.with_local([0.0; 3], 1.0, [0, 1, 1], 0), Fog::NONE);
    }

    #[test]
    fn off_or_broken_is_none() {
        assert_eq!(Fog::of(&lighting::Fog::NONE), Fog::NONE);
        let broken = lighting::Fog {
            enable: true,
            start: f32::NAN,
            ..lighting::Fog::NONE
        };
        assert_eq!(Fog::of(&broken), Fog::NONE);
    }

    #[test]
    fn the_sky_colours_only_a_fog_that_asks_for_its_gradient() {
        let f = lighting::Fog {
            enable: true,
            end: 1000.0,
            curve: [0.0, 0.0, 0.0, 1.0],
            ..lighting::Fog::NONE
        };
        let look = crate::sky::Look {
            scale: 0.5,
            rotation: 0.25,
            uv: [0.0; 4],
            sun: [0.0, 1.0, 0.0],
            disc_radius: 0.0,
            disc: [0.0; 3],
        };
        assert_eq!(Fog::of(&f).with_sky(&f, &look).sky, [0.0; 4]);
        let g = lighting::Fog {
            gradient: true,
            ..f
        };
        assert_eq!(Fog::of(&g).with_sky(&g, &look).sky, [0.5, 0.25, 1.0, 0.0]);
        let broken = crate::sky::Look {
            scale: f32::NAN,
            ..look
        };
        assert_eq!(Fog::of(&g).with_sky(&g, &broken).sky, [0.0; 4]);
        // No fog stays none.
        let off = lighting::Fog { enable: false, ..g };
        assert_eq!(Fog::of(&off).with_sky(&off, &look), Fog::NONE);
    }

    #[test]
    fn the_multiplier_shortens_the_ramps() {
        let f = lighting::Fog {
            enable: true,
            start: 100.0,
            end: 1000.0,
            distance_multiplier: 2.0,
            height_enable: true,
            height_visibility: VISIBLE * 100.0,
            ..lighting::Fog::NONE
        };
        let g = Fog::of(&f);
        assert_eq!(g.ramp[..2], [50.0, 500.0]);
        assert!((g.height[2] - 0.02).abs() < 1e-6);
    }
}
