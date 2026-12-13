//! Heat's effects: an `EffectBlueprint`'s emitters and what each throws, read from its
//! emitter graph (FORMATS "What breaking throws"): each emitter's `EmitterTemplateData`
//! and the chain of processors from its `RootProcessor`, each with the evaluator its `Pre`
//! names. What a processor sets is its own value times its evaluator's at its input (1,
//! or the particle's share of its life).

use std::collections::BTreeSet;

use crate::ebx::{Object, Partition, Ref, Value};
use crate::level::{class_ref, elements, field, float, vec3};

/// The most emitters read of one effect, and processors followed in one chain: more is
/// not something that was read right.
const MAX_EMITTERS: usize = 16;
const MAX_CHAIN: usize = 64;
/// The most particles one emitter throws at a hit (decided by Claude, pending review:
/// Heat's crash emitters throw 15 at most).
pub const MAX_COUNT: u32 = 64;

/// An evaluator over its input `x` (0 to 1): a constant, a random number between two,
/// or a cubic clamped and scaled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    Const(f32),
    Random(f32, f32),
    /// `Coefficients` (x, y, z, w: x·t³ + y·t² + z·t + w at t = `ScaleValueX`·x), clamped
    /// to `MinClamp`..`MaxClamp` after scaling by `ScaleValue` (decided by Claude, pending
    /// review: the order isn't written anywhere; clamped first, the crash smoke would grow
    /// to 30 m).
    Poly {
        c: [f32; 4],
        x: f32,
        scale: f32,
        clamp: [f32; 2],
    },
}

impl Curve {
    /// Its value at `x`, with `r` (0 to 1) the random number it takes.
    pub fn at(&self, x: f32, r: f32) -> f32 {
        match *self {
            Curve::Const(v) => v,
            Curve::Random(a, b) => a + (b - a) * r,
            Curve::Poly {
                c,
                x: sx,
                scale,
                clamp,
            } => {
                let t = x * sx;
                let v = ((c[0] * t + c[1]) * t + c[2]) * t + c[3];
                (v * scale).clamp(clamp[0], clamp[1].max(clamp[0]))
            }
        }
    }

    /// The least and most it takes as a particle is thrown, its input 1 (`EfOne`).
    fn at_birth(&self) -> [f32; 2] {
        match *self {
            Curve::Random(a, b) => [a.min(b), a.max(b)],
            _ => [self.at(1.0, 0.0); 2],
        }
    }

    fn scaled(self, k: f32) -> Curve {
        match self {
            Curve::Const(v) => Curve::Const(v * k),
            Curve::Random(a, b) => Curve::Random(a * k, b * k),
            Curve::Poly { c, x, scale, clamp } => Curve::Poly {
                c,
                x,
                scale: scale * k,
                clamp: clamp.map(|v| v * k),
            },
        }
    }

    fn finite(&self) -> bool {
        match *self {
            Curve::Const(v) => v.is_finite(),
            Curve::Random(a, b) => a.is_finite() && b.is_finite(),
            Curve::Poly { c, x, scale, clamp } => c
                .iter()
                .chain(&clamp)
                .chain(&[x, scale])
                .all(|v| v.is_finite()),
        }
    }
}

/// What one emitter throws when its effect starts, its particles alike but for their
/// random numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct Emitter {
    /// Its `DebugName`.
    pub name: String,
    /// How many it throws: its rate over its own lifetime, no more than its `MaxCount`.
    pub count: u32,
    /// Seconds after the effect starts that it does (`StartDelay`).
    pub delay: f32,
    /// The chance it throws at all (`SpawnProbability`).
    pub probability: f32,
    /// Where it is in the effect's space.
    pub offset: [f32; 3],
    /// Seconds each lives (`UpdateAgeData`), shorter by up to `life_random` of it at random.
    pub life: f32,
    pub life_random: f32,
    /// Its size across at birth, metres, between two at random (`SpawnSizeData`).
    pub size: [f32; 2],
    /// How fast it is thrown, m/s, between two (`SpawnSpeedData`).
    pub speed: [f32; 2],
    /// The way it is thrown, each axis between two (`SpawnDirectionData`'s evaluator;
    /// straight up where it has none), and how much of the velocity of what started the
    /// effect it takes on.
    pub direction: [[f32; 2]; 3],
    pub inherit: f32,
    /// How far from the emitter it starts, each way at most (`SpawnPositionData`'s
    /// sphere or box).
    pub spread: [f32; 3],
    /// Metres per second squared down (`GravityData`; below 0, up), and how much of its
    /// velocity the air takes each second (`AirResistanceData`).
    pub gravity: f32,
    pub drag: f32,
    /// Its colour, linear, between two at random (`SpawnColorRandomData`) times
    /// `UpdateColorData`'s.
    pub colour: [[f32; 3]; 2],
    /// Its opacity (`UpdateTransparencyData`) and size against its size at birth
    /// (`UpdateSizeData`) over its life.
    pub opacity: Curve,
    pub grow: Curve,
    /// How much of its speed it keeps as it bounces off the ground
    /// (`UpdateCollisionData`'s `Restitution`), if it does.
    pub bounce: Option<f32>,
    /// A mesh is thrown (`EmittableType_Mesh`), not a quad; it glows (`Emissive`).
    pub mesh: bool,
    pub emissive: bool,
}

/// An effect: its emitters, and what of it isn't read.
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    /// Its partition GUID.
    pub guid: [u8; 16],
    pub emitters: Vec<Emitter>,
    /// Emitters left out, by `DebugName`, and why: drawn on the camera's lens
    /// (`CameraSpace`), or a mesh animated by its vertices (`UpdateVertexAnimData`).
    pub left_out: Vec<String>,
    /// Processor and evaluator types met that nothing here reads.
    pub unread: BTreeSet<String>,
}

/// The effect whose `EffectBlueprint` is the partition `guid`, its emitters' partitions
/// from `load`; none where it has no `EffectEntityData` that reads.
pub fn read(guid: &[u8; 16], load: &mut dyn FnMut(&[u8; 16]) -> Option<Vec<u8>>) -> Option<Effect> {
    let data = load(guid)?;
    let p = Partition::parse(&data).ok()?;
    let entity = objects(&p).find(|o| p.type_name(o.type_index) == "EffectEntityData")?;
    let mut effect = Effect {
        guid: *guid,
        emitters: Vec::new(),
        left_out: Vec::new(),
        unread: BTreeSet::new(),
    };
    for c in elements(&p, entity, "Components")
        .ok()?
        .iter()
        .take(MAX_EMITTERS)
    {
        let Value::Class(Ref::Internal(i)) = *c else {
            continue;
        };
        let Some(o) = p.instances.get(i).map(|x| p.object(x)) else {
            continue;
        };
        if p.type_name(o.type_index) != "EmitterEntityData" {
            effect.unread.insert(p.type_name(o.type_index));
            continue;
        }
        let Ok(Ref::Import(e)) = class_ref(&p, o, "Emitter") else {
            continue;
        };
        let Some(document) = p.imports.get(e).and_then(|e| load(&e.partition)) else {
            continue;
        };
        let Ok(q) = Partition::parse(&document) else {
            continue;
        };
        let Some(mut emitter) = template(&q, &mut effect) else {
            continue;
        };
        emitter.delay = float(&p, o, "StartDelay").unwrap_or(0.0).max(0.0);
        emitter.probability = scalable(&p, o, "SpawnProbability")
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        emitter.offset = (field(&p, o, "Transform").ok().flatten())
            .and_then(|t| crate::level::transform(&p, Some(t)).ok())
            .map_or([0.0; 3], |t| t.trans);
        if finite(&emitter) {
            effect.emitters.push(emitter);
        }
    }
    Some(effect)
}

fn objects<'a>(p: &'a Partition<'a>) -> impl Iterator<Item = Object> + 'a {
    p.instances.iter().map(|i| p.object(i))
}

/// A `QualityScalableFloat`'s value at High.
fn scalable(p: &Partition, o: Object, name: &str) -> Option<f32> {
    let Value::Struct(s) = field(p, o, name).ok()?? else {
        return None;
    };
    float(p, s, "High").ok()
}

fn enum_name<'a>(p: &Partition<'a>, o: Object, name: &str) -> Option<&'a str> {
    match field(p, o, name).ok()?? {
        Value::Enum(v, ty) => p.enum_member(ty, v),
        _ => None,
    }
}

fn boolean(p: &Partition, o: Object, name: &str) -> bool {
    matches!(field(p, o, name), Ok(Some(Value::Bool(true))))
}

fn internal(p: &Partition, o: Object, name: &str) -> Option<Object> {
    match class_ref(p, o, name).ok()? {
        Ref::Internal(i) => p.instances.get(i).map(|x| p.object(x)),
        _ => None,
    }
}

/// The emitter its document `q` describes (its `TemplateDataHigh`), its entity's own
/// fields left at their defaults; none where it is left out (listed in `effect`).
fn template(q: &Partition, effect: &mut Effect) -> Option<Emitter> {
    let doc = objects(q).find(|o| q.type_name(o.type_index) == "ScalableEmitterDocument")?;
    let t = internal(q, doc, "TemplateDataHigh")?;
    let name = match field(q, t, "DebugName").ok()?? {
        Value::String(Some(s)) => s.to_string(),
        _ => q.name.to_string(),
    };
    if boolean(q, t, "CameraSpace") {
        effect.left_out.push(format!("{name}: on the lens"));
        return None;
    }
    let max = match field(q, t, "MaxCount").ok()?? {
        Value::Int(n) => u32::try_from(n).ok()?,
        Value::UInt(n) => u32::try_from(n).ok()?,
        _ => return None,
    };
    let window = float(q, t, "Lifetime").unwrap_or(0.0).max(0.0);
    let mut e = Emitter {
        name,
        count: 0,
        delay: 0.0,
        probability: 1.0,
        offset: [0.0; 3],
        life: 1.0,
        life_random: 0.0,
        size: [1.0; 2],
        speed: [0.0; 2],
        direction: [[0.0; 2], [1.0; 2], [0.0; 2]],
        inherit: 0.0,
        spread: [0.0; 3],
        gravity: 0.0,
        drag: 0.0,
        colour: [[1.0; 3]; 2],
        opacity: Curve::Const(1.0),
        grow: Curve::Const(1.0),
        bounce: None,
        mesh: enum_name(q, t, "EmittableType") == Some("EmittableType_Mesh"),
        emissive: boolean(q, t, "Emissive"),
    };
    let mut rate = 0.0;
    let mut update_colour = [1.0; 3];
    let mut next = internal(q, t, "RootProcessor");
    for _ in 0..MAX_CHAIN {
        let Some(o) = next else { break };
        next = internal(q, o, "NextProcessor");
        let ty = q.type_name(o.type_index);
        // The processor's evaluator, at its input when it is spawned (1).
        let pre = internal(q, o, "Pre");
        let curve = pre.map(|v| evaluator(q, v, effect));
        let at_one = |k: f32| curve.unwrap_or(Curve::Const(1.0)).scaled(k).at_birth();
        let f = |name: &str| float(q, o, name).ok();
        match ty.as_str() {
            "UpdateAgeData" => {
                e.life = f("Lifetime").unwrap_or(1.0);
                e.life_random = f("RandomLifetimeScale").unwrap_or(0.0).clamp(0.0, 1.0);
            }
            "SpawnRateData" => rate = f("SpawnRate").unwrap_or(0.0),
            "SpawnSizeData" => e.size = at_one(f("Size").unwrap_or(1.0)),
            "SpawnSpeedData" => e.speed = at_one(f("Speed").unwrap_or(0.0)),
            "SpawnDirectionData" => {
                e.inherit = f("InheritSpeedAmount").unwrap_or(0.0);
                if let Some(v) = pre
                    && q.type_name(v.type_index) == "RandomXYZEvaluatorData"
                {
                    let r = |a: &str, b: &str| [a, b].map(|n| float(q, v, n).unwrap_or(0.0));
                    e.direction = [r("MinX", "MaxX"), r("MinY", "MaxY"), r("MinZ", "MaxZ")];
                }
            }
            "SpawnPositionData" => {
                if let Some(v) = pre {
                    e.spread = spread(q, v).unwrap_or([0.0; 3]);
                }
            }
            "GravityData" => e.gravity = f("Gravity").unwrap_or(0.0),
            "AirResistanceData" => e.drag = f("DragFactor").unwrap_or(0.0).max(0.0),
            "UpdateColorData" => {
                update_colour = vec3(q, field(q, o, "Color").ok().flatten()).unwrap_or([1.0; 3]);
            }
            "SpawnColorRandomData" => {
                let c = |n: &str| vec3(q, field(q, o, n).ok().flatten()).unwrap_or([1.0; 3]);
                e.colour = [c("Color0"), c("Color1")];
            }
            "UpdateTransparencyData" => e.opacity = curve.unwrap_or(Curve::Const(1.0)),
            "UpdateSizeData" => e.grow = curve.unwrap_or(Curve::Const(1.0)),
            "UpdateCollisionData" => {
                if enum_name(q, o, "CollisionType") == Some("EmitterCollisionType_Bounce") {
                    e.bounce = Some(f("Restitution").unwrap_or(0.0).clamp(0.0, 1.0));
                }
            }
            "UpdateVertexAnimData" => {
                effect
                    .left_out
                    .push(format!("{}: a mesh animated by its vertices", e.name));
                return None;
            }
            // How it turns and its texture's frames: a quad of one colour has neither.
            "SpawnRotationData"
            | "SpawnRotationSpeedData"
            | "UpdateRotationData"
            | "SpawnAnimationData"
            | "SpawnAnimationFrameData"
            | "UpdateTextureCoordsData"
            | "SpawnOrientationData" => {}
            other => {
                effect.unread.insert(other.to_string());
            }
        }
    }
    e.colour = e.colour.map(|c| [0, 1, 2].map(|k| c[k] * update_colour[k]));
    // Its rate over the time it throws; one at least where it throws at all.
    let wanted = (rate * window).ceil();
    e.count = if rate > 0.0 && wanted.is_finite() {
        (wanted.max(1.0) as u32).min(max).min(MAX_COUNT)
    } else {
        0
    };
    (e.count > 0 && e.life > 0.0).then_some(e)
}

/// The evaluator `v` as a curve; one that isn't read is 1 (listed in `effect`).
fn evaluator(q: &Partition, v: Object, effect: &mut Effect) -> Curve {
    let f = |n: &str| float(q, v, n).unwrap_or(0.0);
    match q.type_name(v.type_index).as_str() {
        "RandomEvaluatorData" => Curve::Random(f("Min"), f("Max")),
        "PolynomialData" => {
            let c = match field(q, v, "Coefficients") {
                Ok(Some(Value::Struct(c))) => {
                    ["x", "y", "z", "w"].map(|n| float(q, c, n).unwrap_or(0.0))
                }
                _ => return Curve::Const(1.0),
            };
            Curve::Poly {
                c,
                x: f("ScaleValueX"),
                scale: f("ScaleValue"),
                clamp: [f("MinClamp"), f("MaxClamp")],
            }
        }
        // Read by the processor that names them.
        "RandomXYZEvaluatorData" | "SphereEvaluatorData" | "BoxEvaluatorData" => Curve::Const(1.0),
        other => {
            effect.unread.insert(other.to_string());
            Curve::Const(1.0)
        }
    }
}

/// How far each way a particle starts from its emitter: a sphere's radius times its
/// scale, or half a box.
fn spread(q: &Partition, v: Object) -> Option<[f32; 3]> {
    match q.type_name(v.type_index).as_str() {
        "SphereEvaluatorData" => {
            let r = float(q, v, "Radius").ok()?;
            let s = vec3(q, field(q, v, "Scale").ok()?).unwrap_or([1.0; 3]);
            Some(s.map(|s| (r * s).abs()))
        }
        "BoxEvaluatorData" => {
            let d = vec3(q, field(q, v, "Dimensions").ok()?).ok()?;
            Some(d.map(|d| d.abs() / 2.0))
        }
        _ => None,
    }
}

fn finite(e: &Emitter) -> bool {
    let all = [
        e.delay,
        e.probability,
        e.life,
        e.life_random,
        e.inherit,
        e.gravity,
        e.drag,
    ];
    let pairs = e
        .size
        .iter()
        .chain(&e.speed)
        .chain(e.direction.iter().flatten());
    let more = e
        .offset
        .iter()
        .chain(&e.spread)
        .chain(e.colour.iter().flatten());
    all.iter().chain(pairs).chain(more).all(|v| v.is_finite())
        && e.opacity.finite()
        && e.grow.finite()
        && e.bounce.is_none_or(|b| b.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cubic_is_scaled_then_clamped() {
        // The crash smoke's size: 0.195 at birth, 1.2 at its death, times 10, at most 1.
        let grow = Curve::Poly {
            c: [2.9925594, -5.392169, 3.4079804, 0.19499993],
            x: 1.0,
            scale: 10.0,
            clamp: [0.0, 1.0],
        };
        assert_eq!(grow.at(0.0, 0.0), 1.0);
        assert_eq!(grow.at(1.0, 0.0), 1.0);
        // Its opacity: rises to a third of its life, then fades out.
        let fade = Curve::Poly {
            c: [2.1677814, -4.3272266, 2.1350212, 0.034448653],
            x: 1.0,
            scale: 0.5,
            clamp: [0.0, 1.0],
        };
        assert!((fade.at(0.0, 0.0) - 0.0172).abs() < 1e-3);
        assert!((fade.at(1.0 / 3.0, 0.0) - 0.173).abs() < 1e-3);
        assert!(fade.at(1.0, 0.0) < 0.01);
        assert_eq!(Curve::Random(1.0, 3.0).at(0.7, 0.5), 2.0);
        assert_eq!(Curve::Random(0.85, 1.55).scaled(2.0).at_birth(), [1.7, 3.1]);
        assert_eq!(grow.scaled(0.5).at_birth(), [0.5; 2]);
    }
}
