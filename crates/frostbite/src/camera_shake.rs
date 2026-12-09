//! The chase camera's shake on a burst tyre: Heat's `ChaseCamera_BurstTiresShake` logic
//! prefab ([`BurstShake::read`]). Each wheel's burst opens a gate whose event sets a
//! flag true and restarts a delay that sets it false again; the flag, as 0 or 1, is
//! eased by a damper into the scale of a noise controller on the camera's target. The
//! wiring was read once and is written out in `docs/FORMATS.md`, "The chase camera's
//! shake"; every number comes from the data.

use crate::ebx::{Partition, Value};
use crate::level::{field, float, vec3};
use crate::progression::ebx;
use crate::store::Store;
use crate::{Result, bail};

/// The prefab the race chase camera (`race/cameras/racechasecameraprefabplb`) places,
/// its four wheels' `OnBurstTire` wired to its input event.
pub const PREFAB: &str = "race/cameras/subbehaviours/chasecamera_bursttiresshake";

/// How the camera shakes on a burst.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BurstShake {
    /// The noise's reach along each axis at full scale, metres (`Magnitude`).
    pub magnitude: [f32; 3],
    /// Its frequency, Hz (`Frequency`).
    pub frequency: f32,
    /// Its octaves and each octave's share of the one before (`Octaves`, `Roughness`).
    pub octaves: u32,
    pub roughness: f32,
    /// Seconds the shake is held at full after the last burst (the delay's `Delay`).
    pub hold: f32,
    /// The damper's time, seconds, easing the scale to and from full (`DampTime`).
    pub damp: f32,
}

impl BurstShake {
    /// Reads it from [`PREFAB`] in `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let bytes = ebx(store, PREFAB)?;
        of(&Partition::parse(&bytes)?)
    }
}

/// The shake in the prefab `p`: its one noise controller, delay and damper.
fn of(p: &Partition) -> Result<BurstShake> {
    let one = |ty: &str| {
        let mut found =
            (p.instances.iter().map(|i| p.object(i))).filter(|o| p.type_name(o.type_index) == ty);
        match (found.next(), found.next()) {
            (Some(o), None) => Ok(o),
            _ => bail!("{}: not one {ty}", p.name),
        }
    };
    let noise = one("NoiseControllerEntityData")?;
    let octaves = match field(p, noise, "Octaves")? {
        Some(Value::UInt(n)) => u32::try_from(n).ok(),
        Some(Value::Int(n)) => u32::try_from(n).ok(),
        _ => None,
    };
    let Some(octaves) = octaves.filter(|&n| (1..=8).contains(&n)) else {
        bail!("{}: no Octaves from 1 to 8", p.name);
    };
    let shake = BurstShake {
        magnitude: vec3(p, field(p, noise, "Magnitude")?)?,
        frequency: float(p, noise, "Frequency")?,
        octaves,
        roughness: float(p, noise, "Roughness")?,
        hold: float(p, one("DelayEntityData")?, "Delay")?,
        damp: float(p, one("CinebotDamperEntityData")?, "DampTime")?,
    };
    let finite = [shake.frequency, shake.roughness, shake.hold, shake.damp]
        .iter()
        .chain(&shake.magnitude)
        .all(|v| v.is_finite() && *v >= 0.0);
    if !finite || shake.frequency <= 0.0 {
        bail!("{}: a shake out of range: {shake:?}", p.name);
    }
    Ok(shake)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_burst_shake() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let shake = BurstShake::read(&store).unwrap();
        assert_eq!(
            shake,
            BurstShake {
                magnitude: [0.2; 3],
                frequency: 30.0,
                octaves: 1,
                roughness: 0.01,
                hold: 0.1,
                damp: 0.05,
            }
        );
    }
}
