//! How loud each of a car's engine recordings plays, from its sound patch: the shared
//! graph `audio/vehicles/shared/nfs20_engineexhaust` (its curves and parameters'
//! defaults) under the car's `_engineexhaust` configuration (the values and curves
//! the car and its ancestors change). The graph's wiring for each layer's gain was
//! read once and is written out here (`docs/FORMATS.md`, "Engine sound: the mix");
//! every number comes from the data. Heat's own names for the parameters, found by
//! their hashes, are used where known.

use std::collections::HashMap;

use crate::ebx::{Partition, Ref, Value, name_hash};
use crate::engine_shots::Shots;
use crate::level::{elements, field};
use crate::store::Store;
use crate::{Result, bail};

/// The shared graph every car's engine patch configures.
pub const SHARED_GRAPH: &str = "audio/vehicles/shared/nfs20_engineexhaust";

/// One point of a race curve, on 0..1 both ways, with the tangents its Bézier handles
/// lie along: a handle reaches a third of the tangent times the segment's width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvePoint {
    pub x: f32,
    pub y: f32,
    pub tan_in: [f32; 2],
    pub tan_out: [f32; 2],
}

/// A `RaceCurveNodeData`: its input mapped from `input` onto 0..1 (held at the ends),
/// through its points, then onto `output`.
#[derive(Debug, Clone, PartialEq)]
pub struct RaceCurve {
    pub points: Vec<CurvePoint>,
    pub input: [f32; 2],
    pub output: [f32; 2],
}

impl RaceCurve {
    /// A straight line from `from` at the input's low end to `to` at its high end.
    pub fn line(input: [f32; 2], from: f32, to: f32) -> Self {
        let p = |x: f32| CurvePoint {
            x,
            y: x,
            tan_in: [1.0, 1.0],
            tan_out: [1.0, 1.0],
        };
        Self {
            points: vec![p(0.0), p(1.0)],
            input,
            output: [from, to],
        }
    }

    /// The same value everywhere.
    pub fn constant(value: f32) -> Self {
        Self::line([0.0, 1.0], value, value)
    }

    /// Its value at `v`.
    pub fn at(&self, v: f32) -> f32 {
        let span = self.input[1] - self.input[0];
        let u = if span.abs() > f32::EPSILON && v.is_finite() {
            ((v - self.input[0]) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let y = bezier(&self.points, u);
        self.output[0] + y * (self.output[1] - self.output[0])
    }
}

/// The curve through `points` at `u`: each segment a cubic Bézier from one point to
/// the next, its handles along the tangents; `x` solved for by bisection, as the
/// handles keep each segment's `x` rising.
fn bezier(points: &[CurvePoint], u: f32) -> f32 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 0.0;
    };
    if u <= first.x {
        return first.y;
    }
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        if u > b.x {
            continue;
        }
        let width = b.x - a.x;
        if width <= 0.0 {
            return b.y;
        }
        let k = width / 3.0;
        // Each tangent's x as a share of its length; the handles stay inside the
        // segment so x rises along it.
        let reach = |t: [f32; 2]| {
            if t[0] > 0.0 {
                [t[0] * k, t[1] * k]
            } else {
                [0.0, 0.0]
            }
        };
        let (o, i) = (reach(a.tan_out), reach(b.tan_in));
        let x1 = (a.x + o[0]).min(b.x);
        let x2 = (b.x - i[0]).max(a.x);
        let (y1, y2) = (a.y + o[1], b.y - i[1]);
        let cubic = |p0: f32, p1: f32, p2: f32, p3: f32, t: f32| {
            let s = 1.0 - t;
            s * s * s * p0 + 3.0 * s * s * t * p1 + 3.0 * s * t * t * p2 + t * t * t * p3
        };
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..30 {
            let mid = 0.5 * (lo + hi);
            if cubic(a.x, x1, x2, b.x, mid) < u {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        return cubic(a.y, y1, y2, b.y, 0.5 * (lo + hi));
    }
    last.y
}

/// Which part of the car a layer was recorded at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Engine,
    Exhaust,
    Intake,
}

/// How loud one recording plays: `db` decibels, plus each of `rpm_db`'s decibels at
/// the normalised rpm, times `load` at the engine load (or, for the intake, at the
/// smaller of throttle and load).
#[derive(Debug, Clone, PartialEq)]
pub struct LayerMix {
    pub db: f32,
    pub rpm_db: Vec<RaceCurve>,
    pub load: RaceCurve,
    pub by_throttle: bool,
}

impl LayerMix {
    /// Its gain at `rpm` (normalised, 0 at idle and 1 at the top), with the engine
    /// load `load` (-1 to 1) and `throttle` (0 to 1) as the patch filters them.
    pub fn gain(&self, rpm: f32, load: f32, throttle: f32) -> f32 {
        let db = self.db + self.rpm_db.iter().map(|c| c.at(rpm)).sum::<f32>();
        let x = if self.by_throttle {
            throttle.min(load)
        } else {
            load
        };
        db_to_gain(db) * self.load.at(x).max(0.0)
    }
}

/// Decibels as a gain.
pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// A car's engine mix: its rpm range, the fades between idle and the Octane layers,
/// how fast the load follows, and each recording's gain.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineMix {
    /// The rpm the normalised rpm counts from and to (the GT-R: 1,100 and 6,400).
    pub idle_rpm: f32,
    pub max_rpm: f32,
    /// The Octane layers' fade in, and the idle recordings' fade out, by normalised rpm.
    pub fade_in: RaceCurve,
    pub idle_fade: RaceCurve,
    /// How far above its own pitch an idle recording goes, at twice the idle rpm.
    pub idle_pitch: f32,
    /// How fast the load rises and falls, in units a second.
    pub load_attack: f32,
    pub load_release: f32,
    /// The one-shots: pops, backfires, the limiter's click, the ignition.
    pub shots: Shots,
    /// The exhaust noise's tiers: the car's own recordings or the shared ramps.
    pub noise: NoiseTiers,
    layers: HashMap<(Option<bool>, Part, bool), LayerMix>,
}

impl EngineMix {
    /// The mix of the recording named `leaf` (`nissan_gtr_2017_accel_exh_noise`,
    /// `nissan_gtr_2017_idle_eng`), if the patch has one for it.
    pub fn layer(&self, leaf: &str) -> Option<&LayerMix> {
        self.layers.get(&key(leaf)?)
    }

    /// Sets the mix of the recordings named like `leaf`; false if the name says no
    /// layer.
    pub fn insert(&mut self, leaf: &str, mix: LayerMix) -> bool {
        key(leaf).map(|k| self.layers.insert(k, mix)).is_some()
    }

    /// Every layer at the same gain, whatever the load: for recordings without a
    /// patch.
    pub fn even(idle_rpm: f32, max_rpm: f32) -> Self {
        let flat = LayerMix {
            db: 0.0,
            rpm_db: Vec::new(),
            load: RaceCurve::constant(1.0),
            by_throttle: false,
        };
        let mut layers = HashMap::new();
        for accel in [None, Some(true), Some(false)] {
            for part in [Part::Engine, Part::Exhaust, Part::Intake] {
                for noise in [false, true] {
                    layers.insert((accel, part, noise), flat.clone());
                }
            }
        }
        Self {
            idle_rpm,
            max_rpm,
            fade_in: RaceCurve::constant(1.0),
            idle_fade: RaceCurve::constant(1.0),
            idle_pitch: 1.0,
            load_attack: 1000.0,
            load_release: 1000.0,
            shots: Shots::default(),
            noise: NoiseTiers::default(),
            layers,
        }
    }

    /// Reads the mix configured by the car's `_engineexhaust` patch `car` (parsed),
    /// over the shared graph.
    pub fn read(store: &Store, car: &Partition) -> Result<Self> {
        let patch = Patch::read(store, SHARED_GRAPH, car)?;
        let mut mix = build(&patch.values, &patch.curves);
        mix.shots =
            crate::engine_shots::build(&patch.values, &patch.curves, &patch.assets, &patch.waves);
        mix.noise = NoiseTiers::build(&patch);
        Ok(mix)
    }
}

/// One group of a `MultiCrossfaderNodeData`: as the graph gives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fade {
    pub begin: f32,
    pub end: f32,
    pub amplitude: f32,
}

/// The exhaust noise's tiers, as the graph switches them: the car's own accelerating
/// and decelerating exhaust noise (tier 0), and two shared ramps
/// (`customized_noise_ramps/…`, sport and race), crossfaded by a control, the tier
/// parameter (unnamed, 0 unless set) plus a fifth of `IN_ExhaustCustomTimbre`, the
/// player's exhaust customisation (0 stock to 1; a stock car's control is 0).
/// Two voices play the two loudest tiers, each at its weight
/// (FORMATS "The noise tiers").
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NoiseTiers {
    /// Each tier's recording, accelerating and decelerating, as the patch names them.
    pub accel: [Option<String>; 3],
    pub decel: [Option<String>; 3],
    /// The crossfader's groups, one a tier.
    pub fades: Vec<Fade>,
    /// The tier parameter, as the patch sets it.
    pub tier: f32,
    /// The control: the tier plus a fifth of the timbre ([`NoiseTiers::set_timbre`]).
    pub control: f32,
}

impl NoiseTiers {
    fn build(patch: &Patch) -> Self {
        let value = |h: u32| {
            (patch.values.get(&h).copied())
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
        };
        let named = |hs: [u32; 3]| hs.map(|h| patch.assets.get(&h).cloned());
        let tier = value(param::TIER);
        Self {
            accel: named(param::NOISE_ACCEL),
            decel: named(param::NOISE_DECEL),
            fades: (patch.crossfaders.get(&node::NOISE_TIERS).cloned()).unwrap_or_default(),
            tier,
            control: tier + value(param::TIMBRE) / 5.0,
        }
    }

    /// Sets the player's exhaust timbre (`IN_ExhaustCustomTimbre`, 0 stock to 1,
    /// clamped; not a number is stock): the control becomes the tier plus a fifth of it.
    pub fn set_timbre(&mut self, timbre: f32) {
        let t = if timbre.is_finite() {
            timbre.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.control = self.tier + t / 5.0;
    }

    /// Each tier's weight at `control`. Read (decided by Claude, pending review): a
    /// group is full at its `begin`, crossfaded linearly with its neighbours from the
    /// one before's `begin` and to its `end`; the first holds below its `begin` and the
    /// last above it, so some tier always plays. Without groups the car's own plays.
    pub fn weights(&self, control: f32) -> [f32; 3] {
        let mut w = [0.0; 3];
        if self.fades.is_empty() {
            w[0] = 1.0;
            return w;
        }
        let c = if control.is_finite() { control } else { 0.0 };
        let n = self.fades.len().min(3);
        for (k, out) in w.iter_mut().enumerate().take(n) {
            let g = self.fades[k];
            let rise = match k.checked_sub(1).map(|j| self.fades[j].begin) {
                Some(from) if c < g.begin => ramp(c, from, g.begin),
                _ => 1.0,
            };
            let fall = if k + 1 < n && c > g.begin {
                1.0 - ramp(c, g.begin, g.end)
            } else {
                1.0
            };
            *out = (g.amplitude * rise * fall).clamp(0.0, 1.0);
        }
        w
    }

    /// The weight of the recording `leaf` (`nissan_gtr_2017_accel_exh_noise`) at
    /// `control`: its tier's, or 1 for a recording that is no tier's.
    pub fn weight_of(&self, leaf: &str, control: f32) -> f32 {
        let w = self.weights(control);
        let is = |n: &Option<String>| {
            n.as_deref()
                .is_some_and(|n| n.rsplit('/').next() == Some(leaf))
        };
        (0..3)
            .find(|&k| is(&self.accel[k]) || is(&self.decel[k]))
            .map_or(1.0, |k| w[k])
    }
}

/// Where `v` lies from `a` to `b`, 0 to 1; 1 when they meet.
fn ramp(v: f32, a: f32, b: f32) -> f32 {
    if b - a > f32::EPSILON {
        ((v - a) / (b - a)).clamp(0.0, 1.0)
    } else if v >= b {
        1.0
    } else {
        0.0
    }
}

/// A sound patch as configured: its graph's parameter values by name hash and curves
/// (race curves, scale-clamps) by node, with the configuration's over them, and the
/// configured recordings by name: asset parameters by name hash, wave switchers' waves
/// by node.
pub(crate) struct Patch {
    pub values: HashMap<u32, f32>,
    pub curves: HashMap<[u8; 16], RaceCurve>,
    pub assets: HashMap<u32, String>,
    pub waves: HashMap<[u8; 16], Vec<String>>,
    /// The graph's multi-crossfaders' groups, by node.
    pub crossfaders: HashMap<[u8; 16], Vec<Fade>>,
}

impl Patch {
    /// The graph `graph` (an ebx name) as the configuration `config` sets it.
    pub fn read(store: &Store, graph: &str, config: &Partition) -> Result<Self> {
        let mut entries = store.entries()?;
        let Some(asset) = store.ebx(graph) else {
            bail!("no ebx named {graph}");
        };
        let data = entries.read(asset.location)?;
        let shared = Partition::parse(&data)?;
        let mut values = HashMap::new();
        let mut curves = HashMap::new();
        let mut crossfaders = HashMap::new();
        defaults(&shared, &mut values, &mut curves, &mut crossfaders)?;
        let config = Config::read(store, &mut entries, config)?;
        // The configuration's curves replace the graph's points, keeping its ranges.
        for (guid, points) in config.curves {
            if let Some(c) = curves.get_mut(&guid) {
                let c: &mut RaceCurve = c;
                c.points = points;
            }
        }
        // A scale-clamp's configuration replaces its ranges.
        for (guid, [in_min, in_max, out_min, out_max]) in config.scales {
            curves.insert(guid, RaceCurve::line([in_min, in_max], out_min, out_max));
        }
        for (hash, v) in config.values {
            values.insert(hash, v);
        }
        let name = |part: &[u8; 16]| -> Option<String> {
            let at = store.partitions(part).ok()?.next()?;
            Some(store.ebx_at(at)?.1.name.to_lowercase())
        };
        let assets = (config.assets.iter())
            .filter_map(|(&h, p)| Some((h, name(p)?)))
            .collect();
        let waves = (config.waves.iter())
            .map(|(&g, ps)| (g, ps.iter().filter_map(&name).collect()))
            .collect();
        Ok(Self {
            values,
            curves,
            assets,
            waves,
            crossfaders,
        })
    }
}

/// The recording `leaf`'s layer: accelerating, decelerating or (`None`) idle, its part
/// and whether it is noise.
fn key(leaf: &str) -> Option<(Option<bool>, Part, bool)> {
    let words: Vec<&str> = leaf.split('_').collect();
    let has = |w: &str| words.contains(&w);
    let accel = if has("accel") {
        Some(true)
    } else if has("decel") {
        Some(false)
    } else if has("idle") {
        None
    } else {
        return None;
    };
    let part = if has("eng") {
        Part::Engine
    } else if has("exh") {
        Part::Exhaust
    } else if has("int") {
        Part::Intake
    } else {
        return None;
    };
    Some((accel, part, has("noise")))
}

/// The shared graph's parameter defaults by name hash, its race curves by GUID and its
/// multi-crossfaders' groups by GUID.
fn defaults(
    p: &Partition,
    values: &mut HashMap<u32, f32>,
    curves: &mut HashMap<[u8; 16], RaceCurve>,
    crossfaders: &mut HashMap<[u8; 16], Vec<Fade>>,
) -> Result<()> {
    for inst in &p.instances {
        let ty = p.type_name(inst.type_index);
        let o = p.object(inst);
        match ty.as_str() {
            "AudioGraphParameter" => {
                if let (Some(h), Some(v)) = (
                    number(field(p, o, "NameHash")?),
                    number(field(p, o, "DefaultValue")?),
                ) {
                    values.entry(h as u32).or_insert(v as f32);
                }
            }
            "ScaleClampNodeData" => {
                let Some(guid) = inst.guid else { continue };
                let port = |name: &str| -> Result<f32> {
                    match field(p, o, name)? {
                        Some(Value::Struct(s)) => {
                            Ok(number(field(p, s, "UnconnectedValue")?).map_or(0.0, |v| v as f32))
                        }
                        _ => Ok(0.0),
                    }
                };
                curves.insert(
                    guid,
                    RaceCurve::line(
                        [port("InMin")?, port("InMax")?],
                        port("OutMin")?,
                        port("OutMax")?,
                    ),
                );
            }
            "MultiCrossfaderNodeData" => {
                let Some(guid) = inst.guid else { continue };
                let mut groups = Vec::new();
                for v in elements(p, o, "CrossfaderGroups")? {
                    let Value::Class(Ref::Internal(i)) = v else {
                        continue;
                    };
                    let Some(g) = p.instances.get(i) else {
                        continue;
                    };
                    let g = p.object(g);
                    let f = |n: &str| -> Result<f32> {
                        Ok(number(field(p, g, n)?).map_or(0.0, |v| v as f32))
                    };
                    groups.push(Fade {
                        begin: f("FadeBegin")?,
                        end: f("FadeEnd")?,
                        amplitude: f("FadeAmplitude")?,
                    });
                }
                crossfaders.insert(guid, groups);
            }
            "RaceCurveNodeData" => {
                let Some(guid) = inst.guid else { continue };
                let port = |name: &str| -> Result<f32> {
                    match field(p, o, name)? {
                        Some(Value::Struct(s)) => {
                            Ok(number(field(p, s, "UnconnectedValue")?).map_or(0.0, |v| v as f32))
                        }
                        _ => Ok(0.0),
                    }
                };
                curves.insert(
                    guid,
                    RaceCurve {
                        points: points(p, o)?,
                        input: [port("InMin")?, port("InMax")?],
                        output: [port("OutMin")?, port("OutMax")?],
                    },
                );
            }
            _ => {}
        }
    }
    Ok(())
}

/// A curve's `CurvePoints`, in order of x.
fn points(p: &Partition, o: crate::ebx::Object) -> Result<Vec<CurvePoint>> {
    let mut out = Vec::new();
    for v in elements(p, o, "CurvePoints")? {
        let Value::Struct(s) = v else { continue };
        let f = |name: &str| -> Result<f32> {
            Ok(number(field(p, s, name)?).map_or(0.0, |v| v as f32))
        };
        let point = CurvePoint {
            x: f("X")?,
            y: f("Y")?,
            tan_in: [f("TanInX")?, f("TanInY")?],
            tan_out: [f("TanOutX")?, f("TanOutY")?],
        };
        if [point.x, point.y].iter().all(|v| v.is_finite()) {
            out.push(point);
        }
    }
    out.sort_by(|a, b| a.x.total_cmp(&b.x));
    Ok(out)
}

pub(crate) fn number(v: Option<Value>) -> Option<f64> {
    match v? {
        Value::Float32(x) => Some(f64::from(x)),
        Value::Float64(x) => Some(x),
        Value::Int(x) => Some(x as f64),
        Value::UInt(x) => Some(x as f64),
        _ => None,
    }
}

/// What a car's configuration sets: parameter values by name hash, and curve points
/// by the GUID of the graph's node they replace. Its own entries come before those it
/// imports from its ancestors (`_car_v6`, `_base`); the first of each wins.
struct Config {
    values: HashMap<u32, f32>,
    curves: HashMap<[u8; 16], Vec<CurvePoint>>,
    /// Scale-clamp nodes' ranges (in min, in max, out min, out max), by node.
    scales: HashMap<[u8; 16], [f32; 4]>,
    /// Asset parameters' assets, by name hash, as the partitions they are.
    assets: HashMap<u32, [u8; 16]>,
    /// Wave switchers' waves, by node, as partitions.
    waves: HashMap<[u8; 16], Vec<[u8; 16]>>,
}

impl Config {
    fn read(store: &Store, entries: &mut crate::store::Entries, p: &Partition) -> Result<Self> {
        let mut config = Self {
            values: HashMap::new(),
            curves: HashMap::new(),
            scales: HashMap::new(),
            assets: HashMap::new(),
            waves: HashMap::new(),
        };
        let Some(root) = p.instances.first() else {
            bail!("{}: no instances", p.name);
        };
        let root = p.object(root);
        let mut imported: Vec<crate::ebx::Import> = Vec::new();
        for list in ["ParameterConfigs", "NodeConfigs"] {
            for v in elements(p, root, list)? {
                match v {
                    Value::Class(Ref::Internal(i)) => {
                        if let Some(inst) = p.instances.get(i) {
                            config.take(p, p.object(inst))?;
                        }
                    }
                    Value::Class(Ref::Import(i)) => {
                        if let Some(&imp) = p.imports.get(i) {
                            imported.push(imp);
                        }
                    }
                    _ => {}
                }
            }
        }
        // Each ancestor once, in the order first named.
        let mut order: Vec<[u8; 16]> = Vec::new();
        for imp in &imported {
            if !order.contains(&imp.partition) {
                order.push(imp.partition);
            }
        }
        for part in order {
            let Some(at) = store.partitions(&part)?.next() else {
                continue;
            };
            let Some((_, asset)) = store.ebx_at(at) else {
                continue;
            };
            let data = entries.read(asset.location)?;
            let q = Partition::parse(&data)?;
            for imp in imported.iter().filter(|i| i.partition == part) {
                if let Some(inst) = q.instances.iter().find(|x| x.guid == Some(imp.instance)) {
                    config.take(&q, q.object(inst))?;
                }
            }
        }
        Ok(config)
    }

    /// Adds the configuration entry `o` of `p`, unless one before set the same thing.
    fn take(&mut self, p: &Partition, o: crate::ebx::Object) -> Result<()> {
        match p.type_name(o.type_index).as_str() {
            "AudioGraphValueParameterConfigData" => {
                if let (Some(h), Some(v)) = (
                    number(field(p, o, "NameHash")?),
                    number(field(p, o, "Value")?),
                ) && v.is_finite()
                {
                    self.values.entry(h as u32).or_insert(v as f32);
                }
            }
            "RaceCurveNodeConfigData" => {
                if let Some(node) = node(p, o)? {
                    let pts = points(p, o)?;
                    if !pts.is_empty() {
                        self.curves.entry(node).or_insert(pts);
                    }
                }
            }
            "ScaleClampNodeConfigData" => {
                let f = |n: &str| -> Result<Option<f32>> {
                    Ok(number(field(p, o, n)?)
                        .map(|v| v as f32)
                        .filter(|v| v.is_finite()))
                };
                if let (Some(node), Some(a), Some(b), Some(c), Some(d)) = (
                    node(p, o)?,
                    f("InMin")?,
                    f("InMax")?,
                    f("OutMin")?,
                    f("OutMax")?,
                ) {
                    self.scales.entry(node).or_insert([a, b, c, d]);
                }
            }
            "AudioGraphAssetParameterConfigData" => {
                if let (Some(h), Some(Value::Class(Ref::Import(i)))) =
                    (number(field(p, o, "NameHash")?), field(p, o, "Asset")?)
                    && let Some(imp) = p.imports.get(i)
                {
                    self.assets.entry(h as u32).or_insert(imp.partition);
                }
            }
            "WaveSwitcherNodeConfigData" => {
                if let Some(node) = node(p, o)? {
                    let waves: Vec<[u8; 16]> = (elements(p, o, "Waves")?.into_iter())
                        .filter_map(|v| match v {
                            Value::Class(Ref::Import(i)) => p.imports.get(i).map(|i| i.partition),
                            _ => None,
                        })
                        .collect();
                    if !waves.is_empty() {
                        self.waves.entry(node).or_insert(waves);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// The graph node a configuration entry `o` of `p` configures.
fn node(p: &Partition, o: crate::ebx::Object) -> Result<Option<[u8; 16]>> {
    Ok(match field(p, o, "Node")? {
        Some(Value::Class(Ref::Import(i))) => p.imports.get(i).map(|i| i.instance),
        Some(Value::Class(Ref::Internal(i))) => p.instances.get(i).and_then(|x| x.guid),
        _ => None,
    })
}

/// A shared graph node's GUID, as the dump prints it.
pub(crate) const fn guid(hex: &str) -> [u8; 16] {
    let b = hex.as_bytes();
    let mut out = [0u8; 16];
    let mut i = 0;
    while i < 16 {
        out[i] = digit(b[2 * i]) << 4 | digit(b[2 * i + 1]);
        i += 1;
    }
    out
}

const fn digit(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        _ => c - b'a' + 10,
    }
}

/// The exhaust customisation's tweakables, the player's four settings the engine graph
/// takes as `IN_ExhaustCustomOverrun`, `…Timbre`, `…Tone` and `…Resonance`.
pub const EXHAUST_CUSTOM: [&str; 4] = [
    "audio/system/tweakables/exhaustcustom_overrun",
    "audio/system/tweakables/exhaustcustom_timbre",
    "audio/system/tweakables/exhaustcustom_tone",
    "audio/system/tweakables/exhaustcustom_resonance",
];

/// Heat's stock exhaust customisation from `store`: each of [`EXHAUST_CUSTOM`]'s
/// `DefaultValue`s, in its order.
pub fn exhaust_stock(store: &Store) -> Result<[f32; 4]> {
    let mut out = [0.0; 4];
    for (v, name) in out.iter_mut().zip(EXHAUST_CUSTOM) {
        let data = crate::progression::ebx(store, name)?;
        *v = crate::daynight::default_value(&Partition::parse(&data)?)?;
    }
    Ok(out)
}

/// The shared graph's curves the mix reads (FORMATS "Engine sound: the mix").
mod node {
    use super::guid;
    /// The load curves: accelerating engine, exhaust tone, exhaust noise, intake (by
    /// throttle), decelerating engine, exhaust.
    pub const LOAD_ACCEL_ENG: [u8; 16] = guid("f2fa2bc3f9a76c42b9d28ef47944a0c7");
    pub const LOAD_ACCEL_EXH: [u8; 16] = guid("74572d3435a29e4db8380ed3a23c191f");
    pub const LOAD_ACCEL_EXH_NOISE: [u8; 16] = guid("4b4db326ad96fa42b370d25e9abeb29a");
    pub const LOAD_ACCEL_INT: [u8; 16] = guid("2a4d478694fa4646b2756444f6b7786e");
    pub const LOAD_DECEL_ENG: [u8; 16] = guid("b4f9d19ab573784d96ee35de05161ff8");
    pub const LOAD_DECEL_EXH: [u8; 16] = guid("d3e95c34f1dddd41902165f052be7f27");
    /// The Octane layers' fade in and the idle recordings' fade out.
    pub const FADE_IN: [u8; 16] = guid("a8a681bd8c65424c8a202372750a28e3");
    pub const IDLE_FADE: [u8; 16] = guid("1c3b583c57eaac4d9e0c88a981f9845d");
    /// Decibels by normalised rpm: the engine's, the decelerating engine's and
    /// exhaust's, the exhaust noise's (accelerating, decelerating).
    pub const RPM_ENG: [u8; 16] = guid("861afa25938afa438b7cee8faef662f0");
    pub const RPM_DECEL_ENG: [u8; 16] = guid("b84f336e46065543a6399b2001230553");
    pub const RPM_DECEL_EXH: [u8; 16] = guid("34777f5292082e4793d27c6c81553e38");
    pub const RPM_ACCEL_EXH_NOISE: [u8; 16] = guid("be83c7de11542047afca55ad61a2b953");
    pub const RPM_DECEL_EXH_NOISE: [u8; 16] = guid("14e1660ff7247044a6261eed918564ae");
    /// Decibels by an unnamed parameter (hash 3429804177, 0 unless set): the exhaust
    /// noise's (accelerating, decelerating), and the exhaust's floor at idle.
    pub const TIER_ACCEL_EXH_NOISE: [u8; 16] = guid("f02c6cc2153a7841bfdf2a68098b729d");
    pub const TIER_DECEL_EXH_NOISE: [u8; 16] = guid("7c533c2b61ff5a40b9e386b43508fbbf");
    pub const TIER_EXH_FLOOR: [u8; 16] = guid("d0847fb043383b468ab264e3149e1fdf");
    /// The multi-crossfader weighing the exhaust noise's tiers.
    pub const NOISE_TIERS: [u8; 16] = guid("de7e155e7d04a243934a0859ee334e0f");
}

/// Parameters without a known name, by hash.
mod param {
    pub const OCTANE_FADE: u32 = 2_422_234_227;
    pub const IDLE_FADE: u32 = 2_656_693_157;
    pub const IDLE_RPM: u32 = 2_335_590_806;
    pub const MAX_RPM: u32 = 2_547_484_616;
    pub const IDLE_PITCH: u32 = 297_101_294;
    pub const TIER: u32 = 3_429_804_177;
    /// `IN_ExhaustCustomTimbre`, added to the tier, a fifth of it, for the noise
    /// tiers' control.
    pub const TIMBRE: u32 = 3_658_619_981;
    /// The asset parameters of the exhaust noise's tiers (own, sport, race).
    pub const NOISE_ACCEL: [u32; 3] = [2_909_712_889, 2_909_577_299, 3_602_183_084];
    pub const NOISE_DECEL: [u32; 3] = [3_326_570_426, 3_326_434_896, 4_265_641_807];
    pub const LOAD_ATTACK: u32 = 3_334_160_310;
    pub const LOAD_RELEASE: u32 = 3_222_100_676;
}

/// The mix from the graph's values and curves, as configured.
fn build(values: &HashMap<u32, f32>, curves: &HashMap<[u8; 16], RaceCurve>) -> EngineMix {
    let value = |h: u32, or: f32| {
        values
            .get(&h)
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(or)
    };
    let named = |n: &str| value(name_hash(n), 0.0);
    let curve = |g: [u8; 16]| curves.get(&g).cloned().unwrap_or(RaceCurve::constant(1.0));
    let tier = value(param::TIER, 0.0);
    let at_tier = |g: [u8; 16]| curves.get(&g).map_or(0.0, |c| c.at(tier));
    let (eng, exh, int) = (
        named("GAIN_ENG_Trim"),
        named("GAIN_EXH_Trim"),
        named("GAIN_INT_Trim"),
    );
    let (eng_noise, exh_noise, int_noise) = (
        named("GAIN_ENG_Noise_Trim"),
        named("GAIN_EXH_Noise_Trim"),
        named("GAIN_INT_Noise_Trim"),
    );
    // The exhaust rises from a floor at idle to 0 dB at the top.
    let exh_ramp = RaceCurve::line([0.0, 1.0], at_tier(node::TIER_EXH_FLOOR), 0.0);
    let rpm_eng = curve(node::RPM_ENG);
    let layer = |db: f32, rpm_db: Vec<RaceCurve>, load: [u8; 16], by_throttle: bool| LayerMix {
        db,
        rpm_db,
        load: curve(load),
        by_throttle,
    };
    let mut layers = HashMap::new();
    let (accel, decel) = (Some(true), Some(false));
    use Part::{Engine, Exhaust, Intake};
    layers.insert(
        (accel, Engine, false),
        layer(eng, vec![rpm_eng.clone()], node::LOAD_ACCEL_ENG, false),
    );
    layers.insert(
        (accel, Engine, true),
        layer(
            eng + eng_noise,
            vec![rpm_eng.clone()],
            node::LOAD_ACCEL_ENG,
            false,
        ),
    );
    layers.insert(
        (accel, Exhaust, false),
        layer(exh, vec![exh_ramp.clone()], node::LOAD_ACCEL_EXH, false),
    );
    layers.insert(
        (accel, Exhaust, true),
        layer(
            exh + exh_noise + at_tier(node::TIER_ACCEL_EXH_NOISE),
            vec![curve(node::RPM_ACCEL_EXH_NOISE), exh_ramp.clone()],
            node::LOAD_ACCEL_EXH_NOISE,
            false,
        ),
    );
    layers.insert(
        (accel, Intake, false),
        layer(int, Vec::new(), node::LOAD_ACCEL_INT, true),
    );
    layers.insert(
        (accel, Intake, true),
        layer(int + int_noise, Vec::new(), node::LOAD_ACCEL_INT, true),
    );
    let decel_eng = vec![curve(node::RPM_DECEL_ENG), rpm_eng.clone()];
    layers.insert(
        (decel, Engine, false),
        layer(eng, decel_eng.clone(), node::LOAD_DECEL_ENG, false),
    );
    layers.insert(
        (decel, Engine, true),
        layer(eng + eng_noise, decel_eng, node::LOAD_DECEL_ENG, false),
    );
    layers.insert(
        (decel, Exhaust, false),
        layer(
            exh,
            vec![curve(node::RPM_DECEL_EXH), exh_ramp.clone()],
            node::LOAD_DECEL_EXH,
            false,
        ),
    );
    layers.insert(
        (decel, Exhaust, true),
        layer(
            exh + exh_noise + at_tier(node::TIER_DECEL_EXH_NOISE),
            vec![
                curve(node::RPM_DECEL_EXH),
                curve(node::RPM_DECEL_EXH_NOISE),
                exh_ramp.clone(),
            ],
            node::LOAD_DECEL_EXH,
            false,
        ),
    );
    // The idle recordings: loud whatever the load, faded out by rpm in the renderer.
    let idle = |db: f32, rpm_db: Vec<RaceCurve>| LayerMix {
        db,
        rpm_db,
        load: RaceCurve::constant(1.0),
        by_throttle: false,
    };
    layers.insert((None, Engine, false), idle(eng, vec![rpm_eng]));
    layers.insert((None, Exhaust, false), idle(exh, vec![exh_ramp]));
    let mut fade_in = curve(node::FADE_IN);
    fade_in.input[1] = value(param::OCTANE_FADE, 0.1);
    let mut idle_fade = curve(node::IDLE_FADE);
    idle_fade.input[1] = value(param::IDLE_FADE, 0.1);
    let idle_rpm = value(param::IDLE_RPM, 1000.0).max(1.0);
    EngineMix {
        idle_rpm,
        max_rpm: value(param::MAX_RPM, 6000.0).max(idle_rpm + 1.0),
        fade_in,
        idle_fade,
        idle_pitch: value(param::IDLE_PITCH, 1.0),
        load_attack: value(param::LOAD_ATTACK, 1000.0).max(0.0),
        load_release: value(param::LOAD_RELEASE, 1000.0).max(0.0),
        shots: Shots::default(),
        noise: NoiseTiers::default(),
        layers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(x: f32, y: f32) -> CurvePoint {
        CurvePoint {
            x,
            y,
            tan_in: [0.5, 0.0],
            tan_out: [0.5, 0.0],
        }
    }

    #[test]
    fn a_line_is_straight_and_flat_tangents_ease() {
        let line = RaceCurve::line([0.0, 1.0], -10.0, 0.0);
        for v in [0.0, 0.25, 0.5, 0.9, 1.0] {
            assert!((line.at(v) - (-10.0 + 10.0 * v)).abs() < 1e-3, "{v}");
        }
        // Held beyond its ends.
        assert_eq!(line.at(-3.0), -10.0);
        assert_eq!(line.at(7.0), 0.0);
        // Flat tangents: an ease in and out, through the middle at a half.
        let ease = RaceCurve {
            points: vec![flat(0.0, 0.0), flat(1.0, 1.0)],
            input: [-1.0, 1.0],
            output: [0.0, 1.5],
        };
        assert!((ease.at(0.0) - 0.75).abs() < 1e-3);
        assert!(ease.at(-0.8) < 0.15 && ease.at(-0.8) > 0.0);
        assert!((ease.at(1.0) - 1.5).abs() < 1e-6);
        assert!(ease.at(f32::NAN).is_finite());
    }

    #[test]
    fn the_noise_tiers_crossfade_between_neighbours() {
        let fade = |begin: f32, end: f32| Fade {
            begin,
            end,
            amplitude: 1.0,
        };
        let t = NoiseTiers {
            fades: vec![fade(0.0, 0.5), fade(0.5, 1.0), fade(1.0, 2.0)],
            ..NoiseTiers::default()
        };
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6);
        assert_eq!(t.weights(0.0), [1.0, 0.0, 0.0]);
        assert!(near(t.weights(0.125), [0.75, 0.25, 0.0]));
        assert_eq!(t.weights(0.5), [0.0, 1.0, 0.0]);
        assert!(near(t.weights(0.75), [0.0, 0.5, 0.5]));
        // Held beyond the ends: the own below, the race tier above.
        assert_eq!(t.weights(-3.0), [1.0, 0.0, 0.0]);
        assert_eq!(t.weights(1.5), [0.0, 0.0, 1.0]);
        assert_eq!(t.weights(9.0), [0.0, 0.0, 1.0]);
        assert_eq!(t.weights(f32::NAN), [1.0, 0.0, 0.0]);
        // No groups read: the car's own.
        assert_eq!(NoiseTiers::default().weights(0.7), [1.0, 0.0, 0.0]);
        // A recording's weight is its tier's, any other's 1.
        let t = NoiseTiers {
            accel: [
                Some("a/car_accel_exh_noise".into()),
                Some("r/sport".into()),
                None,
            ],
            ..t
        };
        assert_eq!(t.weight_of("car_accel_exh_noise", 0.5), 0.0);
        assert_eq!(t.weight_of("sport", 0.5), 1.0);
        assert_eq!(t.weight_of("car_accel_eng_tone", 0.5), 1.0);
    }

    #[test]
    fn layers_are_known_by_their_names() {
        assert_eq!(
            key("nissan_gtr_2017_accel_exh_noise"),
            Some((Some(true), Part::Exhaust, true))
        );
        assert_eq!(
            key("nissan_gtr_2017_decel_eng_tone"),
            Some((Some(false), Part::Engine, false))
        );
        assert_eq!(
            key("nissan_gtr_2017_idle_eng"),
            Some((None, Part::Engine, false))
        );
        assert_eq!(key("nissan_gtr_2017_ignition"), None);
    }

    #[test]
    fn heats_names_hash_as_the_patch_stores_them() {
        assert_eq!(name_hash("GAIN_ENG_Trim"), 3_937_543_242);
        assert_eq!(name_hash("IN_RPM_Normalised"), 825_941_509);
        assert_eq!(name_hash("IN_EngineLoad"), 3_084_719_893);
        // The exhaust customisation's four inputs.
        assert_eq!(name_hash("IN_ExhaustCustomTimbre"), param::TIMBRE);
        assert_eq!(name_hash("IN_ExhaustCustomTone"), 34_905_144);
        assert_eq!(name_hash("IN_ExhaustCustomResonance"), 3_620_735_556);
    }

    /// Heat's exhaust customisation from the store `NFSH_STORE` points at: its four
    /// tweakables, all 0 stock.
    #[test]
    fn reads_heats_exhaust_customisation_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        assert_eq!(exhaust_stock(&store).unwrap(), [0.0; 4]);
    }

    #[test]
    fn the_timbre_moves_the_noise_tiers_control() {
        let mut t = NoiseTiers {
            tier: 0.25,
            ..NoiseTiers::default()
        };
        t.set_timbre(1.0);
        assert!((t.control - 0.45).abs() < 1e-6, "{}", t.control);
        t.set_timbre(5.0);
        assert!((t.control - 0.45).abs() < 1e-6, "{}", t.control);
        t.set_timbre(f32::NAN);
        assert_eq!(t.control, 0.25);
    }
}
