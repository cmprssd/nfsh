//! A tyre bursting and reinflating, heard: Heat's `Wheel_BurstAndReinflate` patch as a
//! racer's car configures it. Its start event plays the deflate (one of its wave
//! asset's variations, picked at random) and a second event the reinflate, each once,
//! at its configured decibels and a pitch drawn at random between two configured
//! values each time. The graph's wiring was read once and is written out here
//! (`docs/FORMATS.md`, "Burst tyres"); every number comes from the data.

use crate::audio::{Wave, decode_sps, variations};
use crate::ebx::Partition;
use crate::engine_patch::{Patch, db_to_gain};
use crate::store::Store;
use crate::{Result, bail};

/// The racer's configuration and the graph it configures.
pub const CONFIG: &str = "audio/cars/tires/1_hashtag/flat/wheel_burstandreinflate_config_racer";
pub const GRAPH: &str = "audio/cars/tires/1_hashtag/flat/wheel_burstandreinflate";

/// The graph's public parameters read, by name hash (FORMATS "Burst tyres").
mod param {
    /// The deflate's wave asset, its decibels (a dB-to-linear transform onto its
    /// sampler's amplitude) and its pitch's random range (a number generator onto its
    /// sampler's pitch, drawn on the same trigger).
    pub const DEFLATE: u32 = 4_041_534_980;
    pub const DEFLATE_DB: u32 = 3_895_792_057;
    pub const DEFLATE_PITCH: [u32; 2] = [202_583_716, 202_583_482];
    /// The reinflate's, alike.
    pub const REINFLATE: u32 = 406_520_885;
    pub const REINFLATE_DB: u32 = 30_857_425;
    pub const REINFLATE_PITCH: [u32; 2] = [120_981_452, 120_981_714];
}

/// How one of the two sounds plays: its gain (linear) and the range its pitch (a
/// playback rate) is drawn from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Play {
    pub gain: f32,
    pub pitch: [f32; 2],
}

/// The deflate's variations and the reinflate's recordings, decoded, and how each plays.
#[derive(Debug, Clone, PartialEq)]
pub struct BurstSound {
    pub deflates: Vec<Wave>,
    pub deflate: Play,
    pub reinflates: Vec<Wave>,
    pub reinflate: Play,
}

impl BurstSound {
    /// Reads it from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let mut entries = store.entries()?;
        let Some(asset) = store.ebx(CONFIG) else {
            bail!("no ebx named {CONFIG}");
        };
        let bytes = entries.read(asset.location)?;
        let config = Partition::parse(&bytes)?;
        let patch = Patch::read(store, GRAPH, &config)?;
        let value = |h: u32| match patch.values.get(&h) {
            Some(v) if v.is_finite() => Ok(*v),
            _ => bail!("{GRAPH}: no value {h}"),
        };
        let play = |db: u32, [lo, hi]: [u32; 2]| -> Result<Play> {
            let (a, b) = (value(lo)?, value(hi)?);
            if !(a > 0.0 && b >= a && b < 4.0) {
                bail!("{GRAPH}: a pitch range {a}..{b}");
            }
            Ok(Play {
                gain: db_to_gain(value(db)?.clamp(-60.0, 12.0)),
                pitch: [a, b],
            })
        };
        let chunks = store.whole_chunks();
        let mut waves = |h: u32| -> Result<Vec<Wave>> {
            let Some(name) = patch.assets.get(&h) else {
                bail!("{GRAPH}: no asset {h}");
            };
            (variations(store, &mut entries, &chunks, name, usize::MAX)?.iter())
                .map(|b| decode_sps(b).map_err(|e| crate::Error(format!("{name}: {e}"))))
                .collect()
        };
        Ok(Self {
            deflates: waves(param::DEFLATE)?,
            deflate: play(param::DEFLATE_DB, param::DEFLATE_PITCH)?,
            reinflates: waves(param::REINFLATE)?,
            reinflate: play(param::REINFLATE_DB, param::REINFLATE_PITCH)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The deflate and reinflate decode from the store `NFSH_STORE` points at, with
    /// the racer's configured decibels and pitch ranges.
    #[test]
    fn reads_the_burst_and_reinflate_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let b = BurstSound::read(&store).unwrap();
        assert_eq!((b.deflates.len(), b.reinflates.len()), (5, 1));
        for w in b.deflates.iter().chain(&b.reinflates) {
            assert!(w.rate >= 22_050, "{}", w.rate);
            // A fraction of a second to a few seconds of sound, reaching well up.
            let seconds = w.samples.len() as f32 / w.rate as f32;
            assert!((0.2..6.0).contains(&seconds), "{seconds}");
            let peak = w.samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!(peak > 4_000, "{peak}");
        }
        assert_eq!(
            b.deflate,
            Play {
                gain: 1.0,
                pitch: [1.0, 1.2]
            }
        );
        assert!((b.reinflate.gain - db_to_gain(-3.0)).abs() < 1e-6);
        assert_eq!(b.reinflate.pitch, [1.0, 1.2]);
    }
}
