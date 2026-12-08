//! The police helicopter's sound, from its patch: eight looped recordings (rotor chops,
//! turbine, engine, tail rotor, howl, the downwash), each as loud as the distance, the
//! way the helicopter faces the listener and its trims say, some pulsing by a low-
//! frequency oscillator, some pitched by its speed; a fade in and out, a slow settle
//! after it starts, the output's attenuation curve and a low-pass that closes with
//! distance. The graph's wiring was read once and is written out here
//! (`docs/FORMATS.md`, "The helicopter"); every number comes from the data.

use std::collections::{HashMap, HashSet};

use crate::audio::{Wave, decode_sps};
use crate::ebx::{Partition, Value};
use crate::engine_patch::{Patch, RaceCurve, db_to_gain, guid, number};
use crate::level::field;
use crate::siren::{FloatCurve, attenuation};
use crate::store::Store;
use crate::{Result, bail};

/// The helicopter's sound: the configuration, and the graph it configures.
pub const CONFIG: &str = "audio/gameplay/helicopter/nfs20_helicopter_config";
pub const GRAPH: &str = "audio/gameplay/helicopter/nfs20_helicopter_patch";

/// The graph's nodes and parameters read (FORMATS "The helicopter").
mod node {
    use super::guid;
    /// The distance scale-clamp, its range set by two parameters.
    pub const NEAR: u32 = 1_243_328_099;
    pub const FAR: u32 = 1_026_337_149;
    /// The distance, 10..80 m, onto how much a face turned away keeps (0..0.3).
    pub const AWAY: [u8; 16] = guid("44460ab06fff6442aa3b59f6b2dabdd3");
    /// The two remaps of the facing weight: onto 0.7..1, and onto 1..0.5.
    pub const FACING_LOW: [u8; 16] = guid("bf6bf1298bf9f54e9412a4a16368a0ac");
    pub const FACING_TURBINE: [u8; 16] = guid("b1beeb4990980f44810bc2c1ac3bfa22");
    /// The fade in and out (an ADSR on the start and stop events), the hold before the
    /// settle and the settle's timer, and the settle's decibels by its progress.
    pub const FADE: [u8; 16] = guid("6cef674a9d7c6040a42667d00184d712");
    pub const HOLD: [u8; 16] = guid("f3ec5e5ce493ec42bae0b6e5a3964c46");
    pub const SETTLE: [u8; 16] = guid("4d2c7aa772aa4a42b1977e18ccf99cb8");
    pub const SETTLE_DB: [u8; 16] = guid("e188f92c7ff7984f92d6bae49b8b5a70");
    /// The low-pass's cutoff by the square root of the distance.
    pub const CUTOFF: [u8; 16] = guid("eb37fae42dbdcd46b4fd4aa38467f8db");
}

/// How a layer's gain follows the distance, as the patch's 0 (near) to 1 (far).
#[derive(Debug, Clone, PartialEq)]
pub enum ByDistance {
    /// `(1 - d)` to this power.
    Power(f32),
    /// A race curve of `d`.
    Curve(RaceCurve),
}

/// How a layer's gain follows the way the helicopter faces. With `f` 0 facing the
/// listener and 1 facing away, and `n` what a face turned away keeps at the distance:
#[derive(Debug, Clone, PartialEq)]
pub enum Facing {
    /// Not at all.
    Flat,
    /// The front's weight `lerp(1, n, f)`.
    Front,
    /// The front's weight remapped onto a range (a scale-clamp's).
    FrontOnto([f32; 2]),
    /// The back's weight `lerp(n, 1, f)`.
    Back,
}

/// A low-frequency oscillator: a sine between `min` and `max` at `hz`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lfo {
    pub hz: f32,
    pub min: f32,
    pub max: f32,
}

impl Lfo {
    /// Its value `t` seconds in.
    pub fn at(&self, t: f32) -> f32 {
        let s = 0.5 + 0.5 * (std::f32::consts::TAU * self.hz * t).sin();
        self.min + (self.max - self.min) * s
    }
}

/// How a layer's pitch is set.
#[derive(Debug, Clone, PartialEq)]
pub enum Pitch {
    Fixed(f32),
    /// By the helicopter's speed, m/s.
    BySpeed(RaceCurve),
    Lfo(Lfo),
}

/// One looped recording and how loud and high it plays.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// The recording (an ebx name).
    pub wave: String,
    /// Its trims, decibels.
    pub db: f32,
    pub distance: ByDistance,
    pub facing: Facing,
    /// A pulse its gain is multiplied by.
    pub lfo: Option<Lfo>,
    pub pitch: Pitch,
}

/// The helicopter's patch.
#[derive(Debug, Clone, PartialEq)]
pub struct HeliPatch {
    pub layers: Vec<Layer>,
    /// The distance read as 0 at `near` metres and 1 at `far`.
    pub near: f32,
    pub far: f32,
    /// What a face turned away keeps, by distance in metres.
    pub away: RaceCurve,
    /// Seconds to fade in and out.
    pub attack: f32,
    pub release: f32,
    /// Seconds after it starts before it settles, seconds the settle takes, and its
    /// decibels at the end.
    pub hold: f32,
    pub settle: f32,
    pub settle_db: f32,
    /// The low-pass cutoff, Hz, by the square root of the 0..1 distance.
    pub cutoff: RaceCurve,
    /// Decibels by distance in metres.
    pub attenuation: FloatCurve,
    /// The graph's loudness, on the scale its sibling patches share (the engine's: 88).
    pub loudness: f32,
}

/// Each layer's wiring: its asset parameter, the parameters its trims sum, how it
/// follows the distance (a curve node, or `(1 - d)` to a power), the way it faces,
/// its pulse (an LFO node), and its pitch.
struct Wiring {
    asset: u32,
    trims: &'static [u32],
    distance: Dist,
    facing: Face,
    lfo: Option<[u8; 16]>,
    pitch: Pit,
}

enum Dist {
    Power(f32),
    Curve([u8; 16]),
}

enum Face {
    Flat,
    Front,
    Onto([u8; 16]),
    Back,
}

enum Pit {
    Fixed(f32),
    BySpeed([u8; 16]),
    Lfo([u8; 16]),
}

const WIRING: [Wiring; 8] = [
    // helicopter_tweet_st (its trim -100 dB: silent in Heat's configuration)
    Wiring {
        asset: 202_132_560,
        trims: &[3_877_314_799, 4_111_250_626],
        distance: Dist::Power(6.0),
        facing: Face::Onto(node::FACING_LOW),
        lfo: Some(guid("9e356e00143aa54cadaedda7d7708be9")),
        pitch: Pit::Fixed(1.0),
    },
    // helicopter_tail_rotor
    Wiring {
        asset: 869_575_424,
        trims: &[3_049_694_143],
        distance: Dist::Power(0.0),
        facing: Face::Back,
        lfo: None,
        pitch: Pit::Fixed(1.0),
    },
    // helicopter_turbine_high
    Wiring {
        asset: 1_908_775_993,
        trims: &[4_127_749_813, 3_587_523_845],
        distance: Dist::Curve(guid("a5c2526b7043f34cb94de5a7c7b3e233")),
        facing: Face::Onto(node::FACING_TURBINE),
        lfo: None,
        pitch: Pit::BySpeed(guid("94b28bf5f0a22448a0d7ebad23551d95")),
    },
    // helicopter_engine_close_st
    Wiring {
        asset: 1_740_935_012,
        trims: &[4_127_749_813],
        distance: Dist::Power(0.3),
        facing: Face::Front,
        lfo: None,
        pitch: Pit::Fixed(1.0),
    },
    // helicopter_low_chops
    Wiring {
        asset: 3_910_636_778,
        trims: &[3_877_314_799, 2_727_589_560],
        distance: Dist::Power(0.0),
        facing: Face::Onto(node::FACING_LOW),
        lfo: Some(guid("2265df7bf31dba44b2987385c7d98fea")),
        pitch: Pit::Fixed(0.8),
    },
    // helicopter_howl_tonal
    Wiring {
        asset: 3_219_097_432,
        trims: &[2_528_799_178, 3_049_694_143],
        distance: Dist::Curve(guid("1d95026cf46c984ca9076751d9a5faf4")),
        facing: Face::Back,
        lfo: None,
        pitch: Pit::BySpeed(guid("445662ad7d2c544d8711933cf60fee79")),
    },
    // helicopter_med_chops
    Wiring {
        asset: 3_910_635_646,
        trims: &[2_727_588_268, 3_877_314_799],
        distance: Dist::Curve(guid("346164917d784d45b31587f78784a98c")),
        facing: Face::Onto(node::FACING_LOW),
        lfo: Some(guid("4cf48984a1a01b459173bbc7699adfbc")),
        pitch: Pit::Fixed(1.0),
    },
    // helicopter_wash_st (its curve's top a parameter's decibels)
    Wiring {
        asset: 313_554_727,
        trims: &[4_021_913_334],
        distance: Dist::Curve(guid("34c3957dcd21d641a1a8e47952cf099f")),
        facing: Face::Flat,
        lfo: Some(guid("c393426c60aedd43b2f9b83cbea0bf9e")),
        pitch: Pit::Lfo(guid("3dc98aafc49c854393eb8568768dc00c")),
    },
];

/// The node `guid` of `graph`.
fn node_object(graph: &Partition, guid: &[u8; 16]) -> Option<crate::ebx::Object> {
    let inst = graph.instances.iter().find(|i| i.guid == Some(*guid))?;
    Some(graph.object(inst))
}

/// The unconnected value of port `port` of node `guid`.
fn port(graph: &Partition, guid: &[u8; 16], port: &str) -> Result<f32> {
    let Some(o) = node_object(graph, guid) else {
        bail!("{GRAPH}: no node {guid:02x?}");
    };
    let Some(Value::Struct(s)) = field(graph, o, port)? else {
        bail!("{GRAPH}: node {guid:02x?} has no port {port}");
    };
    finite(number(field(graph, s, "UnconnectedValue")?), port)
}

/// The number in field `name` of node `guid`.
fn scalar(graph: &Partition, guid: &[u8; 16], name: &str) -> Result<f32> {
    let Some(o) = node_object(graph, guid) else {
        bail!("{GRAPH}: no node {guid:02x?}");
    };
    finite(number(field(graph, o, name)?), name)
}

fn finite(v: Option<f64>, what: &str) -> Result<f32> {
    match v.map(|v| v as f32) {
        Some(v) if v.is_finite() => Ok(v),
        _ => bail!("{GRAPH}: {what} is not a number"),
    }
}

fn lfo(graph: &Partition, guid: &[u8; 16]) -> Result<Lfo> {
    Ok(Lfo {
        hz: port(graph, guid, "Hz")?,
        min: scalar(graph, guid, "Min")?,
        max: scalar(graph, guid, "Max")?,
    })
}

impl HeliPatch {
    /// Reads it from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let mut entries = store.entries()?;
        let mut bytes = |name: &str| -> Result<Vec<u8>> {
            let Some(asset) = store.ebx(name) else {
                bail!("no ebx named {name}");
            };
            entries.read(asset.location)
        };
        let (config, graph) = (bytes(CONFIG)?, bytes(GRAPH)?);
        let (config, graph) = (Partition::parse(&config)?, Partition::parse(&graph)?);
        let patch = Patch::read(store, GRAPH, &config)?;
        let mut entries = store.entries()?;
        let attenuation = attenuation(
            store,
            &mut entries,
            &graph,
            GRAPH,
            &["ObjectOutputNodeData", "DirectOutputNodeData"],
        )?;
        let value = |h: u32| patch.values.get(&h).copied().filter(|v| v.is_finite());
        let curve = |g: &[u8; 16]| -> Result<RaceCurve> {
            match patch.curves.get(g) {
                Some(c) => Ok(c.clone()),
                None => bail!("{GRAPH}: no curve {g:02x?}"),
            }
        };
        let onto = |g: &[u8; 16]| -> Result<[f32; 2]> { Ok(curve(g)?.output) };
        let mut layers = Vec::new();
        for w in &WIRING {
            let Some(wave) = patch.assets.get(&w.asset) else {
                bail!("{CONFIG}: no recording for {}", w.asset);
            };
            let db = w.trims.iter().map(|&h| value(h).unwrap_or(0.0)).sum();
            layers.push(Layer {
                wave: wave.clone(),
                db,
                distance: match w.distance {
                    Dist::Power(p) => ByDistance::Power(p),
                    Dist::Curve(g) => ByDistance::Curve(curve(&g)?),
                },
                facing: match w.facing {
                    Face::Flat => Facing::Flat,
                    Face::Front => Facing::Front,
                    Face::Onto(g) => Facing::FrontOnto(onto(&g)?),
                    Face::Back => Facing::Back,
                },
                lfo: w.lfo.map(|g| lfo(&graph, &g)).transpose()?,
                pitch: match w.pitch {
                    Pit::Fixed(p) => Pitch::Fixed(p),
                    Pit::BySpeed(g) => Pitch::BySpeed(curve(&g)?),
                    Pit::Lfo(g) => Pitch::Lfo(lfo(&graph, &g)?),
                },
            });
        }
        let (Some(near), Some(far)) = (value(node::NEAR), value(node::FAR)) else {
            bail!("{GRAPH}: no distance range");
        };
        let Some(loudness) = (graph.instances.first())
            .map(|root| field(&graph, graph.object(root), "Loudness"))
            .transpose()?
            .and_then(number)
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
        else {
            bail!("{GRAPH}: no loudness");
        };
        Ok(Self {
            layers,
            near,
            far,
            away: curve(&node::AWAY)?,
            attack: port(&graph, &node::FADE, "A")?,
            release: port(&graph, &node::FADE, "R")?,
            hold: port(&graph, &node::HOLD, "Period")?,
            settle: port(&graph, &node::SETTLE, "Period")?,
            settle_db: curve(&node::SETTLE_DB)?.output[1],
            cutoff: curve(&node::CUTOFF)?,
            attenuation,
            loudness,
        })
    }

    /// The distance `metres` as the patch's 0 (near) to 1 (far).
    pub fn reach(&self, metres: f32) -> f32 {
        let t = ((metres - self.near) / (self.far - self.near)).clamp(0.0, 1.0);
        if t.is_nan() { 0.0 } else { t }
    }

    /// Layer `layer`'s gain (its trims, distance and facing; not its pulse) at
    /// `metres`, facing `away` (0 towards the listener, 1 away).
    pub fn gain(&self, layer: &Layer, metres: f32, away: f32) -> f32 {
        let d = self.reach(metres);
        let by_distance = match &layer.distance {
            ByDistance::Power(p) => (1.0 - d).powf(*p),
            ByDistance::Curve(c) => c.at(d),
        };
        let f = if away.is_finite() {
            away.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let n = self.away.at(metres);
        let front = 1.0 + (n - 1.0) * f;
        let facing = match layer.facing {
            Facing::Flat => 1.0,
            Facing::Front => front,
            Facing::FrontOnto([a, b]) => a + (b - a) * front,
            Facing::Back => n + (1.0 - n) * f,
        };
        let g = db_to_gain(layer.db) * by_distance * facing;
        if g.is_finite() { g.max(0.0) } else { 0.0 }
    }
}

/// The helicopter's sound: its patch and every recording it names, decoded, by ebx name.
#[derive(Debug, Clone)]
pub struct HeliSound {
    pub patch: HeliPatch,
    pub waves: HashMap<String, Wave>,
}

/// A layer this many decibels down or more is never heard and isn't decoded.
const SILENT_DB: f32 = -90.0;

impl HeliSound {
    /// Reads the patch and decodes the recordings of the layers heard.
    pub fn read(store: &Store) -> Result<Self> {
        let patch = HeliPatch::read(store)?;
        let mut entries = store.entries()?;
        let chunks = store.whole_chunks();
        let names: HashSet<&String> = (patch.layers.iter())
            .filter(|l| l.db > SILENT_DB)
            .map(|l| &l.wave)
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
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The helicopter's patch from the store `NFSH_STORE` points at: eight layers, the
    /// tweet silenced, the distance 30 to 1,000 m, the fades and settle as the graph
    /// has them, quieter far, and every heard layer's recording decoded.
    #[test]
    fn reads_the_helicopter_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let s = HeliSound::read(&store).unwrap();
        let p = &s.patch;
        assert_eq!(p.layers.len(), 8);
        assert!(p.layers[0].wave.ends_with("helicopter_tweet_st"));
        assert_eq!(p.layers[0].db, -100.0);
        assert!(p.layers[2].wave.ends_with("helicopter_turbine_high"));
        assert_eq!(p.layers[2].db, -16.0);
        assert_eq!((p.near, p.far), (30.0, 1_000.0));
        assert_eq!(
            (p.attack, p.release, p.hold, p.settle),
            (1.5, 1.5, 10.0, 30.0)
        );
        assert_eq!(p.settle_db, -8.0);
        assert_eq!(p.loudness, 82.0);
        assert_eq!(p.cutoff.at(0.0), 24_000.0);
        assert!((p.cutoff.at(1.0) - 100.0).abs() < 1.0);
        assert_eq!(p.attenuation.at(0.0), 0.0);
        assert!((p.attenuation.at(600.0) + 14.81).abs() < 0.01);
        for (i, l) in p.layers.iter().enumerate() {
            // With the output's attenuation: the tail rotor's own weight rises to 80 m.
            let heard = |m: f32| p.gain(l, m, 0.0) * db_to_gain(p.attenuation.at(m));
            let (near, far) = (heard(40.0), heard(900.0));
            eprintln!("{i} {}: {} dB, {near:.3} near, {far:.3} far", l.wave, l.db);
            assert!(far <= near + 1e-6, "{i}");
        }
        assert_eq!(s.waves.len(), 7);
        for (name, w) in &s.waves {
            assert!(
                w.rate > 0 && w.samples.len() > w.rate as usize / 4,
                "{name}"
            );
            // Sound, not noise (a stereo stream's channels read wrongly would be): the
            // step between samples is small against the level.
            let x: Vec<f32> = w.samples.iter().map(|&v| f32::from(v)).collect();
            let rms = |v: &mut dyn Iterator<Item = f32>| {
                let (s, n) = v.fold((0.0f64, 0usize), |(s, n), x| (s + f64::from(x * x), n + 1));
                (s / n.max(1) as f64).sqrt()
            };
            let level = rms(&mut x.iter().copied());
            let step = rms(&mut x.windows(2).map(|p| p[1] - p[0]));
            eprintln!(
                "{name}: {} s, rms {level:.0}, step {:.2}",
                x.len() as f32 / w.rate as f32,
                step / level
            );
            assert!(level > 100.0 && step < 0.5 * level, "{name}");
        }
    }
}
