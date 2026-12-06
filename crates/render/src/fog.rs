//! Each time of day's fog ([`frostbite::lighting::Fog`]) as the shader reads it: one
//! entry a time, in a storage buffer beside the lamps; zone.wgsl's `fog_of` reckons
//! it as [`frostbite::lighting::Fog::amount`] does.

use frostbite::lighting::{self, VISIBLE};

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
}

impl Fog {
    /// No fog.
    pub const NONE: Self = Self {
        ramp: [0.0; 4],
        curve: [0.0; 4],
        height_curve: [0.0; 4],
        height: [0.0; 4],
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
        };
        let all = [out.ramp, out.curve, out.height_curve, out.height];
        if all.iter().flatten().all(|v| v.is_finite()) {
            out
        } else {
            Self::NONE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
