//! A police car's siren, from its sound patch: the recording each siren mode loops and
//! the one it winds down with when the car is wrecked, how many modes a cop picks from,
//! and how the siren fades with distance (its output's attenuation curve). The shared
//! graph's wiring was read once and is written out here (`docs/FORMATS.md`, "The
//! siren"); the recordings come from the configuration over it.

use std::collections::{HashMap, HashSet};

use crate::audio::{Wave, decode_sps};
use crate::ebx::{Object, Partition, Ref, Value};
use crate::engine_patch::{Patch, guid, number};
use crate::level::{elements, field};
use crate::store::Store;
use crate::{Result, bail};

/// The siren the cops' player plays (`SirenAudio_Player`'s sound), and the graph it
/// configures.
pub const CONFIG: &str = "audio/cars/carboltons/siren/siren_z3_config";
pub const GRAPH: &str = "audio/cars/carboltons/siren/sirenpatch_nfs18_legacy";

/// The graph's nodes and parameters read (FORMATS "The siren").
mod node {
    use super::guid;
    /// The wave switchers by siren mode: the looped siren, its wind-down.
    pub const LOOPS: [u8; 16] = guid("42137d119c63f74d83dd804f5465eceb");
    pub const DEATHS: [u8; 16] = guid("f5b2bd5f0e56494bac3fad6347d2e216");
    /// The scale-clamp of the speed between the siren and the listener, m/s, onto
    /// decibels.
    pub const SPEED_DB: [u8; 16] = guid("922efa1e343a774e8d7eab257f5ca885");
}

/// How many siren modes a cop picks from at the start (unnamed, hash 865170739).
const MODES: u32 = 865_170_739;

/// A `FloatCurve`: points joined by cubic Béziers whose handles are each point's
/// tangent offsets, held at the end points' values outside them.
#[derive(Debug, Clone, PartialEq)]
pub struct FloatCurve {
    /// `x`, `y`, the in tangent's offset `(dx, dy)` and the out tangent's, in order of `x`.
    pub points: Vec<[f32; 6]>,
}

impl FloatCurve {
    /// The curve's value at `x` (its first point's value for NaN; 0 with no points).
    pub fn at(&self, x: f32) -> f32 {
        let (Some(first), Some(last)) = (self.points.first(), self.points.last()) else {
            return 0.0;
        };
        if x.is_nan() || x <= first[0] {
            return first[1];
        }
        if x >= last[0] {
            return last[1];
        }
        let k = self
            .points
            .partition_point(|p| p[0] <= x)
            .clamp(1, self.points.len() - 1);
        let (a, b) = (self.points[k - 1], self.points[k]);
        // The handles, kept inside the segment so x rises along it.
        let w = b[0] - a[0];
        let h1 = [a[0] + a[4].clamp(0.0, w), a[1] + a[5]];
        let h2 = [b[0] + b[2].clamp(-w, 0.0), b[1] + b[3]];
        let bez = |t: f32, p0: f32, p1: f32, p2: f32, p3: f32| {
            let u = 1.0 - t;
            u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
        };
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..32 {
            let mid = 0.5 * (lo + hi);
            if bez(mid, a[0], h1[0], h2[0], b[0]) < x {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        bez(0.5 * (lo + hi), a[1], h1[1], h2[1], b[1])
    }
}

/// The siren's patch: each mode's recordings, how many modes there are, the
/// decibels by the speed between siren and listener, and the fall-off by distance.
#[derive(Debug, Clone, PartialEq)]
pub struct SirenPatch {
    /// By mode, the looped siren and its wind-down (ebx names).
    pub loops: Vec<String>,
    pub deaths: Vec<String>,
    /// Modes a cop picks from: the first `modes` of `loops`.
    pub modes: usize,
    /// Decibels by the speed between siren and listener, m/s: `speed_db[0..2]` the
    /// speeds, `speed_db[2..4]` the decibels at them, held outside.
    pub speed_db: [f32; 4],
    /// Decibels by distance in metres.
    pub attenuation: FloatCurve,
    /// The graph's loudness, on the scale its sibling patches share (the engine's
    /// graph: 88).
    pub loudness: f32,
}

impl SirenPatch {
    /// The decibels at `speed` m/s between siren and listener.
    pub fn speed_db(&self, speed: f32) -> f32 {
        let [x0, x1, y0, y1] = self.speed_db;
        let t = ((speed - x0) / (x1 - x0)).clamp(0.0, 1.0);
        if t.is_nan() { y0 } else { y0 + (y1 - y0) * t }
    }

    /// Reads it from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let mut entries = store.entries()?;
        let part = |name: &str, entries: &mut crate::store::Entries| -> Result<Vec<u8>> {
            let Some(asset) = store.ebx(name) else {
                bail!("no ebx named {name}");
            };
            entries.read(asset.location)
        };
        let config = part(CONFIG, &mut entries)?;
        let config = Partition::parse(&config)?;
        let patch = Patch::read(store, GRAPH, &config)?;
        let graph = part(GRAPH, &mut entries)?;
        let graph = Partition::parse(&graph)?;
        let attenuation = attenuation(store, &mut entries, &graph, GRAPH, &["ConeOutputNodeData"])?;
        let loudness = match graph.instances.first() {
            Some(root) => number(field(&graph, graph.object(root), "Loudness")?),
            None => None,
        };
        let Some(loudness) = loudness.map(|v| v as f32).filter(|v| v.is_finite()) else {
            bail!("{GRAPH}: no loudness");
        };
        let loops = patch.waves.get(&node::LOOPS).cloned().unwrap_or_default();
        let deaths = patch.waves.get(&node::DEATHS).cloned().unwrap_or_default();
        if loops.is_empty() {
            bail!("{CONFIG}: no siren recordings");
        }
        let modes = patch.values.get(&MODES).copied().unwrap_or(1.0);
        let modes = if modes.is_finite() {
            modes.round().clamp(1.0, loops.len() as f32)
        } else {
            1.0
        };
        let speed_db = match patch.curves.get(&node::SPEED_DB) {
            Some(c) => [c.input[0], c.input[1], c.output[0], c.output[1]],
            None => [0.0, 1.0, 0.0, 0.0],
        };
        Ok(Self {
            loops,
            deaths,
            modes: modes as usize,
            speed_db,
            attenuation,
            loudness,
        })
    }
}

/// The attenuation curve of `graph`'s (named `name`) first output of one of the
/// `types`, read from the curve collection it imports.
pub(crate) fn attenuation(
    store: &Store,
    entries: &mut crate::store::Entries,
    graph: &Partition,
    name: &str,
    types: &[&str],
) -> Result<FloatCurve> {
    let output = graph
        .instances
        .iter()
        .find(|i| types.contains(&graph.type_name(i.type_index).as_str()));
    let Some(output) = output else {
        bail!("{name}: no output node");
    };
    let Some(Value::Class(Ref::Import(i))) =
        field(graph, graph.object(output), "AttenuationCurve")?
    else {
        bail!("{name}: the output has no attenuation curve");
    };
    let Some(&imp) = graph.imports.get(i) else {
        bail!("{name}: attenuation curve import {i} missing");
    };
    let Some(at) = store.partitions(&imp.partition)?.next() else {
        bail!("{name}: the attenuation curves' partition is not in the store");
    };
    let Some((_, asset)) = store.ebx_at(at) else {
        bail!("{name}: the attenuation curves' partition is not in the store");
    };
    let data = entries.read(asset.location)?;
    let q = Partition::parse(&data)?;
    let Some(curve) = q.instances.iter().find(|x| x.guid == Some(imp.instance)) else {
        bail!("{}: no curve {:?}", q.name, imp.instance);
    };
    curve_points(&q, q.object(curve))
}

/// The `FloatCurve` `o` of `p`: its finite points, in order.
pub(crate) fn curve_points(p: &Partition, o: Object) -> Result<FloatCurve> {
    let mut points = Vec::new();
    for v in elements(p, o, "Points")? {
        let Value::Struct(s) = v else { continue };
        let f = |n: &str| -> Result<f32> { Ok(number(field(p, s, n)?).map_or(0.0, |v| v as f32)) };
        let point = [
            f("X")?,
            f("Y")?,
            f("InTangentOffsetX")?,
            f("InTangentOffsetY")?,
            f("OutTangentOffsetX")?,
            f("OutTangentOffsetY")?,
        ];
        if point.iter().all(|v| v.is_finite()) {
            points.push(point);
        }
    }
    if points.is_empty() {
        bail!("{}: a curve has no points", p.name);
    }
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    Ok(FloatCurve { points })
}

/// The siren: its patch and every recording it names, decoded, by ebx name.
#[derive(Debug, Clone)]
pub struct Siren {
    pub patch: SirenPatch,
    pub waves: HashMap<String, Wave>,
}

impl Siren {
    /// Reads the patch and decodes the recordings of the modes a cop can pick.
    pub fn read(store: &Store) -> Result<Self> {
        let patch = SirenPatch::read(store)?;
        let mut entries = store.entries()?;
        let chunks = store.whole_chunks();
        let names: HashSet<&String> = (patch.loops.iter().take(patch.modes))
            .chain(patch.deaths.iter().take(patch.modes))
            .collect();
        let mut waves = HashMap::new();
        for name in names {
            let data = crate::audio::variations(store, &mut entries, &chunks, name, 1)?;
            let Some(first) = data.first() else { continue };
            let wave = decode_sps(first).map_err(|e| crate::Error(format!("{name}: {e}")))?;
            waves.insert(name.clone(), wave);
        }
        Ok(Self { patch, waves })
    }

    /// Mode `mode`'s loop and wind-down, if decoded.
    pub fn mode(&self, mode: usize) -> (Option<&Wave>, Option<&Wave>) {
        let get = |list: &[String]| list.get(mode).and_then(|n| self.waves.get(n));
        (get(&self.patch.loops), get(&self.patch.deaths))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_float_curve_follows_its_points_and_holds_outside() {
        // Heat's siren attenuation: flat at 0, easing down to -9.78 dB at 95 m.
        let c = FloatCurve {
            points: vec![
                [0.0, 0.0, -1.0, 0.0, 19.72, -10.07],
                [95.29, -9.78, -12.91, 0.30, 0.0, -4.44],
            ],
        };
        assert_eq!(c.at(-5.0), 0.0);
        assert_eq!(c.at(f32::NAN), 0.0);
        assert_eq!(c.at(300.0), -9.78);
        let mid = c.at(47.6);
        assert!(-9.78 < mid && mid < 0.0, "{mid}");
        // Falls all the way.
        let mut last = 0.0;
        for x in (0..96).map(|x| x as f32) {
            let y = c.at(x);
            assert!(y <= last + 1e-4, "{x}: {y} after {last}");
            last = y;
        }
        assert_eq!(FloatCurve { points: vec![] }.at(1.0), 0.0);
    }

    #[test]
    fn the_speed_gain_is_clamped() {
        let p = SirenPatch {
            loops: vec![],
            deaths: vec![],
            modes: 1,
            speed_db: [3.0, 20.0, -3.0, 0.0],
            attenuation: FloatCurve { points: vec![] },
            loudness: 82.0,
        };
        assert_eq!(p.speed_db(0.0), -3.0);
        assert_eq!(p.speed_db(50.0), 0.0);
        assert_eq!(p.speed_db(f32::NAN), -3.0);
        assert!((p.speed_db(11.5) + 1.5).abs() < 1e-4);
    }

    /// The cops' siren from the store `NFSH_STORE` points at: four modes, wail first,
    /// each a loop that decodes, the attenuation curve 0 dB near and -9.8 dB far.
    #[test]
    fn reads_the_siren_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let s = Siren::read(&store).unwrap();
        let p = &s.patch;
        eprintln!("{p:?}");
        for (n, w) in &s.waves {
            eprintln!("{n}: {} Hz, {} samples", w.rate, w.samples.len());
        }
        assert_eq!(p.modes, 4);
        assert_eq!(
            p.loops[0],
            "audio/cars/carboltons/siren/models/veh_siren_z3-wail"
        );
        assert_eq!(p.speed_db, [3.0, 20.0, -3.0, 0.0]);
        assert_eq!(p.loudness, 82.0);
        assert_eq!(p.attenuation.at(0.0), 0.0);
        assert!((p.attenuation.at(200.0) + 9.78).abs() < 0.01);
        for mode in 0..p.modes {
            let (looped, death) = s.mode(mode);
            let looped = looped.unwrap();
            assert!(looped.samples.len() as u32 > looped.rate / 2, "mode {mode}");
            assert!(death.is_some(), "mode {mode}");
        }
    }
}
