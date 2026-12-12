//! The rain heard, from Heat's two weather patches (`docs/FORMATS.md`, "The rain's
//! sound"): the world's rain bed (`QuadWeatherPatch` as `BED_World_Rain_Config` sets
//! it), a light and a medium recording crossfaded by the mixer value `Rain`, and the
//! rain hitting the car (`RainHitCarBodyPatch` as `RainHitCarBody_Config` sets it), a
//! light and a medium recording crossfaded by `RainIntensity`, louder the harder it
//! rains and quieter the faster the car goes. The graphs' wiring was read once and is
//! written out here; the numbers come from the patches.

use std::collections::HashMap;

use crate::audio::{Wave, decode_sps, variations};
use crate::ebx::{Partition, Ref, Value};
use crate::engine_patch::{Fade, Patch, db_to_gain, guid, number};
use crate::level::{elements, field};
use crate::store::Store;
use crate::{Result, bail};

pub const BED_CONFIG: &str = "audio/ambience/weather/bed_world_rain_config";
pub const BED_GRAPH: &str = "audio/ambience/weather/quadweatherpatch";
pub const HIT_CONFIG: &str = "audio/ambience/weather/rainhitcarbody_config";
pub const HIT_GRAPH: &str = "audio/ambience/weather/rainhitcarbodypatch";

/// Miles per hour in a metre per second: the hit graph turns the car's speed into mph.
const MPH: f32 = 2.236_936_3;

/// The graphs' parameters read, by name hash.
mod param {
    /// The bed's light and medium recordings (asset parameters).
    pub const BED_LIGHT: u32 = 284_963_423;
    pub const BED_MEDIUM: u32 = 853_296_316;
    /// The hits' speed range, mph, and the decibels at its ends.
    pub const HIT_MPH: [u32; 2] = [1_706_216_002, 1_706_215_772];
    pub const HIT_DB: [u32; 2] = [1_338_635_190, 718_072_712];
    /// Each crossfader group's decibels: light, medium, heavy.
    pub const HIT_GROUP_DB: [u32; 3] = [3_149_509_773, 903_397_422, 3_978_191_471];
}

/// The graphs' nodes read, by GUID.
mod node {
    use super::guid;
    /// The bed's crossfade from light to medium, by `Rain`.
    pub const BED_CROSSFADE: [u8; 16] = guid("f5850074603aea49acfcac027e2c24b4");
    /// The hits' decibels by `RainIntensity`.
    pub const HIT_AMOUNT_DB: [u8; 16] = guid("87eb32b33a9bb24c879c70ca7cd4914e");
    /// The hits' crossfader, light, medium and heavy, by `RainIntensity`.
    pub const HIT_FADES: [u8; 16] = guid("c9e85f0894ecb146b0996f7fe56916f7");
    /// The wave switcher giving each crossfader group its recording.
    pub const HIT_WAVES: [u8; 16] = guid("168b3820ad692745a6264b098d34066b");
}

/// The share of `Rain` the bed's level follows (the graph halves it before its
/// clamp to 0..1), and how fast that level moves, per second (its linear filter).
pub const BED_SHARE: f32 = 0.5;
pub const BED_RATE: f32 = 1.0;

/// The two patches: their recordings and how they are played by the rain.
#[derive(Debug, Clone, PartialEq)]
pub struct RainSound {
    /// The bed's light and medium recordings.
    pub bed: [Wave; 2],
    /// `Rain` at which the bed is all light and all medium.
    pub bed_fade: [f32; 2],
    /// The hits' recordings, each once, and which one each crossfader group plays.
    pub hits: Vec<Wave>,
    pub group_wave: Vec<usize>,
    /// The hits' crossfader groups and each one's decibels.
    pub fades: Vec<Fade>,
    pub group_db: Vec<f32>,
    /// The hits' decibels by `RainIntensity`: `[from, to, db at from, db at to]`.
    pub amount_db: [f32; 4],
    /// The hits' decibels by the car's speed: `[mph, mph, db, db]`.
    pub speed_db: [f32; 4],
    /// Each graph's loudness, on the scale its sibling patches share.
    pub bed_loudness: f32,
    pub hit_loudness: f32,
}

/// `[x0, x1, y0, y1]` at `x`: a straight line, held at its ends; `y0` for NaN or no
/// span.
fn line([x0, x1, y0, y1]: [f32; 4], x: f32) -> f32 {
    let t = ((x - x0) / (x1 - x0)).clamp(0.0, 1.0);
    if t.is_nan() { y0 } else { y0 + (y1 - y0) * t }
}

/// Each group's weight at `control`, a reading (FORMATS "The rain's sound"): a group
/// is full at its `FadeBegin` and crossfades into the next by its begin, a cosine
/// fade (one out by the cosine of a quarter turn, the other in by its sine); the first
/// holds below its begin and the last above.
pub fn weights(fades: &[Fade], control: f32) -> Vec<f32> {
    let n = fades.len();
    let mut w = vec![0.0; n];
    if n == 0 {
        return w;
    }
    let c = if control.is_finite() { control } else { 0.0 };
    let k = fades.iter().rposition(|g| g.begin <= c);
    match k {
        None => w[0] = 1.0,
        Some(k) if k + 1 == n => w[k] = 1.0,
        Some(k) => {
            let (a, b) = (fades[k].begin, fades[k + 1].begin);
            let t = if b > a {
                ((c - a) / (b - a)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let q = t * std::f32::consts::FRAC_PI_2;
            (w[k], w[k + 1]) = (q.cos(), q.sin());
        }
    }
    for (w, g) in w.iter_mut().zip(fades) {
        *w *= g.amplitude.clamp(0.0, 1.0);
    }
    w
}

impl RainSound {
    /// The bed's light and medium gains at `rain` (0 to 1), before its loudness and the
    /// easing of its level.
    pub fn bed_gains(&self, rain: f32) -> [f32; 2] {
        let x = line([self.bed_fade[0], self.bed_fade[1], 0.0, 1.0], rain);
        [1.0 - x, x]
    }

    /// The level the bed eases toward at `rain`.
    pub fn bed_level(rain: f32) -> f32 {
        let l = (rain * BED_SHARE).clamp(0.0, 1.0);
        if l.is_nan() { 0.0 } else { l }
    }

    /// Each hit recording's gain at `rain` (0 to 1) and `speed` m/s, before its
    /// loudness, into `out` (one a recording): none while dry, the patch stopped.
    /// Groups playing the same recording (the heavy plays the medium) add by power.
    pub fn hit_gains(&self, rain: f32, speed: f32, out: &mut [f32]) {
        out.fill(0.0);
        // NaN too.
        if rain.is_nan() || rain <= 0.0 {
            return;
        }
        let db = line(self.amount_db, rain) + line(self.speed_db, speed.abs() * MPH);
        let base = db_to_gain(db);
        for (k, w) in weights(&self.fades, rain).into_iter().enumerate() {
            let at = self.group_wave.get(k).copied().unwrap_or(0);
            let g = db_to_gain(self.group_db.get(k).copied().unwrap_or(0.0));
            // Two groups on one recording are two voices out of step: their powers add.
            if let Some(o) = out.get_mut(at) {
                *o += (w * g).powi(2);
            }
        }
        for o in out.iter_mut() {
            *o = base * o.sqrt();
            if !o.is_finite() {
                *o = 0.0;
            }
        }
    }

    /// Reads both patches and their recordings from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let mut entries = store.entries()?;
        let mut bytes = |name: &str| -> Result<Vec<u8>> {
            let Some(asset) = store.ebx(name) else {
                bail!("no ebx named {name}");
            };
            entries.read(asset.location)
        };
        let data = [BED_CONFIG, HIT_CONFIG, BED_GRAPH, HIT_GRAPH].map(&mut bytes);
        let [bed_config, hit_config, bed_graph, hit_graph] = data;
        let (bed_config, hit_config) = (bed_config?, hit_config?);
        let (bed_graph, hit_graph) = (bed_graph?, hit_graph?);
        let (bed_config, hit_config) = (
            Partition::parse(&bed_config)?,
            Partition::parse(&hit_config)?,
        );
        let (bed_graph, hit_graph) = (Partition::parse(&bed_graph)?, Partition::parse(&hit_graph)?);
        let bed = Patch::read(store, BED_GRAPH, &bed_config)?;
        let hit = Patch::read(store, HIT_GRAPH, &hit_config)?;

        let value = |p: &Patch, g: &str, h: u32| match p.values.get(&h) {
            Some(v) if v.is_finite() => Ok(*v),
            _ => bail!("{g}: no value {h}"),
        };
        let ends = |p: &Patch, g: &str, n: [u8; 16]| match p.curves.get(&n) {
            Some(c) => Ok([c.input[0], c.input[1], c.output[0], c.output[1]]),
            None => bail!("{g}: no scale node {n:02x?}"),
        };
        let bed_fade = ends(&bed, BED_GRAPH, node::BED_CROSSFADE)?;
        // The crossfade runs from all light at its low end to all medium at its high.
        if bed_fade[2..] != [0.0, 1.0] || bed_fade[1].is_nan() || bed_fade[1] <= bed_fade[0] {
            bail!("{BED_GRAPH}: the bed's crossfade is {bed_fade:?}");
        }
        let amount_db = ends(&hit, HIT_GRAPH, node::HIT_AMOUNT_DB)?;
        let [m0, m1] = param::HIT_MPH.map(|h| value(&hit, HIT_GRAPH, h));
        let [d0, d1] = param::HIT_DB.map(|h| value(&hit, HIT_GRAPH, h));
        let speed_db = [m0?, m1?, d0?, d1?];
        let Some(fades) = hit.crossfaders.get(&node::HIT_FADES).cloned() else {
            bail!("{HIT_GRAPH}: no crossfader");
        };
        let group_db = (param::HIT_GROUP_DB.iter().take(fades.len()))
            .map(|&h| Ok(value(&hit, HIT_GRAPH, h)?.clamp(-60.0, 12.0)))
            .collect::<Result<Vec<f32>>>()?;

        let chunks = store.whole_chunks();
        let mut entries = store.entries()?;
        let mut wave = |name: &str| -> Result<Wave> {
            let mut v = variations(store, &mut entries, &chunks, name, 1)?;
            if v.is_empty() {
                bail!("{name}: no recording");
            }
            decode_sps(&v.swap_remove(0)).map_err(|e| crate::Error(format!("{name}: {e}")))
        };
        let asset = |h: u32| match bed.assets.get(&h) {
            Some(n) => Ok(n.clone()),
            None => bail!("{BED_CONFIG}: no asset {h}"),
        };
        let bed_waves = [
            wave(&asset(param::BED_LIGHT)?)?,
            wave(&asset(param::BED_MEDIUM)?)?,
        ];

        let names = switcher_waves(store, &hit_graph, node::HIT_WAVES)?;
        if names.len() < fades.len() {
            bail!(
                "{HIT_GRAPH}: {} recordings for {} groups",
                names.len(),
                fades.len()
            );
        }
        let mut unique: Vec<String> = Vec::new();
        let mut group_wave = Vec::new();
        for n in names.iter().take(fades.len()) {
            let at = unique.iter().position(|u| u == n).unwrap_or_else(|| {
                unique.push(n.clone());
                unique.len() - 1
            });
            group_wave.push(at);
        }
        let hits = unique.iter().map(|n| wave(n)).collect::<Result<Vec<_>>>()?;
        Ok(Self {
            bed: bed_waves,
            bed_fade: [bed_fade[0], bed_fade[1]],
            hits,
            group_wave,
            fades,
            group_db,
            amount_db,
            speed_db,
            bed_loudness: loudness(&bed_graph, BED_GRAPH)?,
            hit_loudness: loudness(&hit_graph, HIT_GRAPH)?,
        })
    }
}

/// The graph's loudness, on its root.
fn loudness(graph: &Partition, name: &str) -> Result<f32> {
    let l = match graph.instances.first() {
        Some(root) => number(field(graph, graph.object(root), "Loudness")?),
        None => None,
    };
    match l.map(|v| v as f32).filter(|v| v.is_finite()) {
        Some(l) => Ok(l),
        None => bail!("{name}: no loudness"),
    }
}

/// The recordings (ebx names, lower case) the wave switcher `node` of `graph` lists, in
/// order.
fn switcher_waves(store: &Store, graph: &Partition, node: [u8; 16]) -> Result<Vec<String>> {
    let Some(inst) = graph.instances.iter().find(|i| i.guid == Some(node)) else {
        bail!("{}: no wave switcher {node:02x?}", graph.name);
    };
    let mut names = HashMap::new();
    let mut out = Vec::new();
    for v in elements(graph, graph.object(inst), "Waves")? {
        let Value::Class(Ref::Import(i)) = v else {
            bail!("{}: a switcher's wave is {v:?}", graph.name);
        };
        let Some(imp) = graph.imports.get(i) else {
            bail!("{}: import {i} missing", graph.name);
        };
        let name = match names.entry(imp.partition) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let at = store.partitions(&imp.partition)?.next();
                let Some((_, asset)) = at.and_then(|at| store.ebx_at(at)) else {
                    bail!("{}: a recording not in the store", graph.name);
                };
                e.insert(asset.name.to_lowercase())
            }
        };
        out.push(name.clone());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fade(begin: f32, end: f32) -> Fade {
        Fade {
            begin,
            end,
            amplitude: 1.0,
        }
    }

    fn sound() -> RainSound {
        let w = Wave {
            rate: 48_000,
            samples: vec![0; 4],
        };
        RainSound {
            bed: [w.clone(), w.clone()],
            bed_fade: [0.0, 0.5],
            hits: vec![w.clone(), w],
            group_wave: vec![0, 1, 1],
            fades: vec![fade(0.0, 0.5), fade(0.5, 1.0), fade(2.0, 3.0)],
            group_db: vec![0.0; 3],
            amount_db: [0.0, 1.0, -12.0, 0.0],
            speed_db: [20.0, 100.0, 0.0, -18.0],
            bed_loudness: 70.0,
            hit_loudness: 75.0,
        }
    }

    #[test]
    fn a_group_is_full_at_its_begin_and_crossfades_into_the_next() {
        let f = [fade(0.0, 0.5), fade(0.5, 1.0), fade(2.0, 3.0)];
        assert_eq!(weights(&f, -1.0), [1.0, 0.0, 0.0]);
        assert_eq!(weights(&f, 0.0), [1.0, 0.0, 0.0]);
        let mid = weights(&f, 0.25);
        // Equal power halfway.
        assert!(
            (mid[0] - mid[1]).abs() < 1e-6 && (mid[0].powi(2) + mid[1].powi(2) - 1.0).abs() < 1e-5
        );
        let w = weights(&f, 0.5);
        assert!((w[1] - 1.0).abs() < 1e-6 && w[0].abs() < 1e-6);
        assert_eq!(weights(&f, 9.0), [0.0, 0.0, 1.0]);
        assert_eq!(weights(&f, f32::NAN), [1.0, 0.0, 0.0]);
        assert!(weights(&[], 0.3).is_empty());
    }

    #[test]
    fn the_hits_are_silent_dry_and_quieter_faster() {
        let s = sound();
        let g = |rain: f32, speed: f32| {
            let mut out = [0.0; 2];
            s.hit_gains(rain, speed, &mut out);
            out
        };
        assert_eq!(g(0.0, 0.0), [0.0, 0.0]);
        assert_eq!(g(f32::NAN, 0.0), [0.0, 0.0]);
        // Light rain, standing: mostly the light recording, 12 dB down at 0 rising to 0 dB at 1.
        let d = g(0.1, 0.0);
        assert!(d[0] > d[1] && d[1] > 0.0);
        // A downpour, standing: the medium at 0 dB (its group and the heavy's, which
        // plays it too, sum to it).
        let p = g(1.0, 0.0);
        assert!(p[0] < 1e-6 && (p[1] - 1.0).abs() < 1e-3, "{p:?}");
        // At 100 mph 18 dB down.
        let fast = g(1.0, 100.0 / MPH);
        assert!((fast[1] - db_to_gain(-18.0)).abs() < 1e-3);
        assert!(g(1.0, f32::INFINITY).iter().all(|g| g.is_finite()));
    }

    #[test]
    fn the_bed_goes_from_light_to_medium_and_follows_half_the_rain() {
        let s = sound();
        assert_eq!(s.bed_gains(0.0), [1.0, 0.0]);
        assert_eq!(s.bed_gains(0.25), [0.5, 0.5]);
        assert_eq!(s.bed_gains(1.0), [0.0, 1.0]);
        assert_eq!(RainSound::bed_level(0.0), 0.0);
        assert_eq!(RainSound::bed_level(1.0), 0.5);
        assert_eq!(RainSound::bed_level(f32::NAN), 0.0);
    }

    /// Both patches and their recordings read from the store `NFSH_STORE` points at.
    #[test]
    #[ignore = "needs NFSH_STORE"]
    fn the_rain_reads_from_the_store() {
        let dir = std::env::var("NFSH_STORE").expect("NFSH_STORE");
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let s = RainSound::read(&store).unwrap();
        // The bed: light to medium by `Rain` 0 to 0.5.
        assert_eq!(s.bed_fade, [0.0, 0.5]);
        // The hits: light, medium and heavy groups, the heavy playing the medium.
        assert_eq!(s.group_wave, [0, 1, 1]);
        let f: Vec<[f32; 2]> = s.fades.iter().map(|f| [f.begin, f.end]).collect();
        assert_eq!(f, [[0.0, 0.5], [0.5, 1.0], [2.0, 3.0]]);
        assert_eq!(s.group_db, [0.0; 3]);
        assert_eq!(s.amount_db, [0.0, 1.0, -12.0, 0.0]);
        assert_eq!(s.speed_db, [20.0, 100.0, 0.0, -18.0]);
        assert_eq!((s.bed_loudness, s.hit_loudness), (70.0, 75.0));
        for w in s.bed.iter().chain(&s.hits) {
            assert!(
                w.rate > 0 && w.samples.len() > w.rate as usize,
                "{}",
                w.samples.len()
            );
            assert!(w.samples.iter().any(|&x| x.unsigned_abs() > 1000));
        }
    }
}
