//! Heat's UI animations (FORMATS "Rime widgets"): a widget's timelines (a
//! `TimelineEntityData` and its tracks) and sequences (`SequenceEntityData`), as the files
//! give them: what each track drives, its keys and curves; and a timeline's tracks at a
//! time, put on the elements they drive ([`Widget::pose`]). Sequences aren't played.

use std::collections::HashMap;

use crate::ebx::{Partition, Ref, Value, name_hash};
use crate::level::Transform;
use crate::reader::Reader;
use crate::rime::{Library, Widget};
use crate::rime_fields::{Fields, members};
use crate::rime_logic::Data;
use crate::{Result, bail};

/// How deep track groups nest; Heat's nest one deep.
const MAX_DEPTH: usize = 8;
/// A key in a transform-key res: six floats.
const RES_KEY: usize = 24;
/// The tangent out of a key a `Complex` curve holds until the next.
const STEPPED: [f32; 2] = [f32::MAX; 2];

members!(EndRule "EndRule_" { Finish, Loop, Infinite, Pause, PauseNoEvents "Pause_NoEvents" });
members!(AutoPlay "AutoPlay_" { None, Play "AutoPlay", Pause "AutoPause", InitConnectedProperties });
members!(Clock "Clock_" { SimTimeWithTimeDilation, RawSimTime, RealTime });
members!(
    /// How a curve goes between its keys. `Zero` and `One` are those values whatever keys
    /// they list.
    CurveKind "CurveType_" {
        Zero, One, Constant, Linear "Basic_Linear", Step "Basic_Step",
        StepNext "Basic_StepNext", Complex,
    }
);
members!(Infinity "InfinityType_" { Constant, Linear, Cycle, CycleWithOffset, Oscillate, None });
members!(
    /// How a layer joins the layers under it.
    Blend "LayeredTransform_BlendType_" {
        WorldOverride, WorldAdditive, WorldTranslationLocalRotationAdditive, LocalAdditive, Special,
    }
);
members!(Interpolation "InterpolationType_" { None, Linear, CatmullRom, Curves });
members!(
    /// A translation or a rotation in degrees.
    Part "TransformPart_" { TranslationX, TranslationY, TranslationZ, RotationX, RotationY, RotationZ }
);

#[derive(Debug, Clone, PartialEq)]
pub struct Timeline {
    /// In seconds.
    pub start: f32,
    pub end: f32,
    pub rate: f32,
    pub end_rule: EndRule,
    pub auto_play: AutoPlay,
    pub clock: Clock,
    pub reset_on_start: bool,
    pub tracks: Vec<Track>,
}

/// What drives one value over a timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// The instance its group's link targets, whose field `field` it drives; `None`
    /// outside a group.
    pub element: Option<usize>,
    /// The name hash of the field it drives.
    pub field: i32,
    /// The timeline's own output it drives, which connections carry on.
    pub pin: i32,
    pub disabled: bool,
    pub keys: Keys,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Keys {
    /// Times in seconds, here and in the kinds below.
    Bool(Vec<(f32, bool)>),
    Int(Vec<(f32, i32)>),
    /// When it fires, and whether it does when play skips over it.
    Event {
        times: Vec<f32>,
        when_skipped: bool,
    },
    /// Red, green, blue and alpha, and the outputs giving the first three and all four.
    Color {
        keys: Vec<(f32, [f32; 4])>,
        vec3_pin: i32,
        vec4_pin: i32,
    },
    Float(Curve),
    Vec3([Option<FloatTrack>; 3]),
    Transform(Vec<TransformLayer>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FloatTrack {
    pub disabled: bool,
    pub curve: Curve,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TransformLayer {
    pub blend: Blend,
    /// `TransformComponents`' bits: translation x, y, z from bit 0, rotation from bit 3,
    /// scale from bit 6.
    pub components: u32,
    pub weight: Option<FloatTrack>,
    /// `None` in a layer of scales only.
    pub translation: [Option<FloatTrack>; 3],
    pub rotation: [Option<FloatTrack>; 3],
    pub scale: [Option<FloatTrack>; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    pub kind: CurveKind,
    pub before: Infinity,
    pub after: Infinity,
    pub weighted: bool,
    pub keys: Vec<Key>,
}

/// A key of a curve: its time in seconds, its value, and the tangents in and out (time,
/// value), zero where the curve's kind has none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    pub time: f32,
    pub value: f32,
    pub tangent_in: [f32; 2],
    pub tangent_out: [f32; 2],
}

/// Times in seconds, made from the file's milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Sequence {
    pub start: f32,
    pub length: f32,
    pub speed: f32,
    pub auto_start: bool,
    /// Its first frame shows before it is started.
    pub auto_first_frame: bool,
    pub looping: bool,
    pub reverse: bool,
    /// Each event's time and id.
    pub events: Vec<(f32, i32)>,
    pub tracks: Vec<SequenceTrack>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SequenceTrack {
    /// The sequence's output it drives.
    pub pin: i32,
    pub keys: SequenceKeys,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SequenceKeys {
    Float(Interpolation, Vec<(f32, f32)>),
    /// One part of a transform; the others are tracks with the same output.
    Part(Part, Vec<Key>),
}

impl Curve {
    /// Its value at `time` seconds: its ends' outside its keys, as all of Heat's hold them,
    /// and 0 for a curve without any. Weighted tangents are taken as the others are.
    pub fn at(&self, time: f32) -> f32 {
        match self.kind {
            CurveKind::Zero => return 0.0,
            CurveKind::One => return 1.0,
            _ => {}
        }
        let next = self.keys.partition_point(|k| k.time <= time);
        let (Some(a), Some(b)) = (
            next.checked_sub(1).and_then(|i| self.keys.get(i)),
            self.keys.get(next),
        ) else {
            let end = match next {
                0 => self.keys.first(),
                _ => self.keys.last(),
            };
            return end.map_or(0.0, |k| k.value);
        };
        let length = b.time - a.time;
        let t = (time - a.time) / length;
        match self.kind {
            CurveKind::Constant | CurveKind::Step => a.value,
            CurveKind::StepNext => b.value,
            CurveKind::Complex if a.tangent_out == STEPPED => a.value,
            CurveKind::Complex => {
                let slope = |[x, y]: [f32; 2]| if x == 0.0 { 0.0 } else { y / x * length };
                let (out, into) = (slope(a.tangent_out), slope(b.tangent_in));
                let (t2, t3) = (t * t, t * t * t);
                a.value * (2.0 * t3 - 3.0 * t2 + 1.0)
                    + out * (t3 - 2.0 * t2 + t)
                    + b.value * (3.0 * t2 - 2.0 * t3)
                    + into * (t3 - t2)
            }
            _ => a.value + (b.value - a.value) * t,
        }
    }
}

impl FloatTrack {
    fn at(track: &Option<Self>, time: f32) -> Option<f32> {
        let track = track.as_ref().filter(|t| !t.disabled)?;
        Some(track.curve.at(time))
    }
}

/// The value of the last key by `time`; before them all, the first's.
fn held<T: Copy>(keys: &[(f32, T)], time: f32) -> Option<T> {
    let next = keys.partition_point(|k| k.0 <= time);
    keys.get(next.saturating_sub(1)).map(|k| k.1)
}

/// The keys' value at `time`, straight from one to the next.
fn between<const N: usize>(keys: &[(f32, [f32; N])], time: f32) -> Option<[f32; N]> {
    let from = held(keys, time)?;
    let next = keys.partition_point(|k| k.0 <= time);
    let (Some(a), Some(b)) = (next.checked_sub(1).map(|i| keys[i].0), keys.get(next)) else {
        return Some(from);
    };
    let t = (time - a) / (b.0 - a);
    Some(std::array::from_fn(|i| from[i] + (b.1[i] - from[i]) * t))
}

/// The transform `layers` make at `time`, each over those before it, from one that moves
/// nothing.
fn layered(layers: &[TransformLayer], time: f32) -> Transform {
    // Translations, rotations and scales, as `components`' bits are.
    let mut parts = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    for layer in layers {
        let weight = FloatTrack::at(&layer.weight, time).unwrap_or(1.0);
        let tracks = [&layer.translation, &layer.rotation, &layer.scale];
        for (i, track) in tracks.into_iter().flatten().enumerate() {
            let Some(value) = FloatTrack::at(track, time) else {
                continue;
            };
            if layer.components & (1 << i) == 0 {
                continue;
            }
            parts[i] = match layer.blend {
                Blend::WorldOverride | Blend::Special => parts[i] + (value - parts[i]) * weight,
                Blend::WorldAdditive
                | Blend::WorldTranslationLocalRotationAdditive
                | Blend::LocalAdditive => parts[i] + value * weight,
            };
        }
    }
    let [tx, ty, tz, rx, ry, rz, sx, sy, sz] = parts;
    let [x, y, z] = [rx, ry, rz].map(|d: f32| d.to_radians().sin_cos());
    // About x, then y, then z.
    let axis = |v: [f32; 3], scale: f32| {
        let v = [v[0], v[1] * x.1 - v[2] * x.0, v[1] * x.0 + v[2] * x.1];
        let v = [v[0] * y.1 + v[2] * y.0, v[1], v[2] * y.1 - v[0] * y.0];
        let v = [v[0] * z.1 - v[1] * z.0, v[0] * z.0 + v[1] * z.1, v[2]];
        v.map(|c| c * scale)
    };
    Transform {
        right: axis([1.0, 0.0, 0.0], sx),
        up: axis([0.0, 1.0, 0.0], sy),
        forward: axis([0.0, 0.0, 1.0], sz),
        trans: [tx, ty, tz],
    }
}

impl Timeline {
    /// Where on it play is, `seconds` after it started: round again if it loops, else at
    /// its end once past it.
    pub fn time(&self, seconds: f32) -> f32 {
        let (played, length) = (seconds * self.rate, self.end - self.start);
        let played = match self.end_rule {
            EndRule::Loop if length > 0.0 => played.rem_euclid(length),
            EndRule::Infinite => played,
            _ => played.clamp(0.0, length.max(0.0)),
        };
        self.start + played
    }

    /// What its track of its own output `pin` has at `time` on it.
    pub fn output(&self, pin: i32, time: f32) -> Option<Data> {
        let mut tracks = self.tracks.iter().filter(|t| !t.disabled);
        let track = tracks.find(|t| t.element.is_none() && t.pin == pin)?;
        Some(match &track.keys {
            Keys::Bool(keys) => Data::Bool(held(keys, time)?),
            Keys::Int(keys) => Data::Int(held(keys, time)?),
            Keys::Float(curve) => Data::Float(curve.at(time)),
            Keys::Color { keys, .. } => Data::Vec4(between(keys, time)?),
            Keys::Vec3(tracks) => {
                let [x, y, z] = tracks.each_ref().map(|t| FloatTrack::at(t, time));
                Data::Vec3([x?, y?, z?])
            }
            Keys::Transform(layers) => Data::Transform(layered(layers, time)),
            Keys::Event { .. } => return None,
        })
    }
}

impl Widget {
    /// Puts on the elements what the tracks of the timeline `timeline` have at `time` on it
    /// ([`Timeline::time`]). Tracks of fields an element doesn't have are left out.
    pub fn pose(&mut self, timeline: usize, time: f32) {
        let Some(timeline) = self.timelines.get(&timeline) else {
            return;
        };
        for track in timeline.tracks.iter().filter(|t| !t.disabled) {
            let element = track.element.and_then(|e| self.elements.get_mut(&e));
            let Some(e) = element else {
                continue;
            };
            let field = track.field;
            let is = |name| field == name_hash(name) as i32;
            match &track.keys {
                Keys::Bool(keys) if is("Visible") => {
                    e.visible = held(keys, time).unwrap_or(e.visible);
                }
                Keys::Float(curve) => {
                    let value = curve.at(time);
                    match () {
                        () if is("Alpha") => e.alpha = value,
                        () if is("Width") => e.width = value,
                        () if is("Height") => e.height = value,
                        () => {}
                    }
                }
                Keys::Color { keys, .. } if is("Color") => {
                    if let Some([r, g, b, _]) = between(keys, time) {
                        e.tint = [r, g, b];
                    }
                }
                Keys::Vec3(tracks) if is("Color") => {
                    for (c, track) in e.tint.iter_mut().zip(tracks) {
                        *c = FloatTrack::at(track, time).unwrap_or(*c);
                    }
                }
                Keys::Transform(layers) if is("Transform") || is("BlueprintTransform") => {
                    e.transform = layered(layers, time);
                }
                _ => {}
            }
        }
    }
}

/// The timeline of the `TimelineEntityData` `o`. `targets` gives what each track group
/// (by instance) drives.
pub(crate) fn timeline(
    library: &mut Library,
    o: &Fields,
    targets: &HashMap<usize, usize>,
) -> Result<Timeline> {
    let mut tracks = Vec::new();
    if let Some(data) = o.internal("TimelineData")? {
        let children = Fields::instance(o.p, data)?.internals("Children")?;
        read_tracks(library, o.p, &children, targets, None, 0, &mut tracks)?;
    }
    Ok(Timeline {
        start: o.float("StartTime")?,
        end: o.float("EndTime")?,
        rate: o.float("PlaybackRate")?,
        end_rule: o.member("EndRule")?,
        auto_play: o.member("AutoPlayOption")?,
        clock: o.member("DeltaTimeClock")?,
        reset_on_start: o.bool("ResetTimeOnStarted")?,
        tracks,
    })
}

fn read_tracks(
    library: &mut Library,
    p: &Partition,
    children: &[usize],
    targets: &HashMap<usize, usize>,
    element: Option<usize>,
    depth: usize,
    out: &mut Vec<Track>,
) -> Result<()> {
    if depth >= MAX_DEPTH {
        bail!("{}: tracks nest over {MAX_DEPTH} deep", p.name);
    }
    for &child in children {
        let o = Fields::instance(p, child)?;
        let ty = o.type_name();
        let keys = match ty.as_str() {
            "EntityTrackData" => {
                let children = o.internals("Children")?;
                let element = targets.get(&child).copied();
                read_tracks(library, p, &children, targets, element, depth + 1, out)?;
                continue;
            }
            "BoolTrackData" => Keys::Bool(keyed(&o, |k| k.bool("Value"))?),
            "IntTrackData" => Keys::Int(keyed(&o, |k| k.int("Value"))?),
            "EventTrackData" => Keys::Event {
                times: keyed(&o, |_| Ok(()))?.iter().map(|k| k.0).collect(),
                when_skipped: o.bool("FireEventsUponSkip")?,
            },
            "ColorTrackData" => Keys::Color {
                keys: keyed(&o, |k| k.vector("RGBColor"))?,
                vec3_pin: o.int("Vec3PinID")?,
                vec4_pin: o.int("Vec4PinID")?,
            },
            "FloatTrackData" => Keys::Float(curve(&o)?),
            "Vec3TrackData" => Keys::Vec3(axes(&o, "")?),
            "LayeredTransformTrackData" => {
                let layers = o.internals("LayerTracks")?.into_iter();
                Keys::Transform(layers.map(|l| layer(p, l)).collect::<Result<_>>()?)
            }
            _ => {
                library.count_unknown(ty);
                continue;
            }
        };
        out.push(Track {
            element,
            field: o.int("TargetPinNameHash")?,
            pin: o.int("SourcePinId")?,
            disabled: o.bool("IsDisabled")?,
            keys,
        });
    }
    Ok(())
}

/// Each of the track's `Keyframes`: its time and what `value` reads of it.
fn keyed<T>(o: &Fields, value: impl Fn(&Fields) -> Result<T>) -> Result<Vec<(f32, T)>> {
    let keys = o.objects("Keyframes")?;
    keys.iter()
        .map(|k| Ok((k.float("Time")?, value(k)?)))
        .collect()
}

fn layer(p: &Partition, index: usize) -> Result<TransformLayer> {
    let o = Fields::instance(p, index)?;
    let Some(Value::Enum(components, _)) = o.get("Components")? else {
        bail!("{}: {} has no Components", p.name, o.type_name());
    };
    let moves = o.has("TranslationX");
    Ok(TransformLayer {
        blend: o.member("Blendtype")?,
        components,
        weight: float_track(&o, "Weight")?,
        translation: match moves {
            true => axes(&o, "Translation")?,
            false => [None, None, None],
        },
        rotation: match moves {
            true => axes(&o, "Rotation")?,
            false => [None, None, None],
        },
        scale: axes(&o, "Scale")?,
    })
}

/// The float tracks of the fields `prefix` X, Y and Z.
fn axes(o: &Fields, prefix: &str) -> Result<[Option<FloatTrack>; 3]> {
    let axis = |a| float_track(o, &format!("{prefix}{a}"));
    Ok([axis("X")?, axis("Y")?, axis("Z")?])
}

fn float_track(o: &Fields, name: &str) -> Result<Option<FloatTrack>> {
    let Some(index) = o.internal(name)? else {
        return Ok(None);
    };
    let track = Fields::instance(o.p, index)?;
    Ok(Some(FloatTrack {
        disabled: track.bool("IsDisabled")?,
        curve: curve(&track)?,
    }))
}

/// The curve of a `FloatTrackData`.
fn curve(track: &Fields) -> Result<Curve> {
    let Some(index) = track.internal("CurveData")? else {
        bail!("{}: a float track has no curve", track.p.name);
    };
    let o = Fields::instance(track.p, index)?;
    let kind = o.member("CurveType")?;
    let times = o.floats("Time")?;
    let values = o.floats("Value")?;
    let mut tangents = [vec![], vec![], vec![], vec![]];
    if kind == CurveKind::Complex {
        for (list, name) in tangents
            .iter_mut()
            .zip(["InTanX", "InTanY", "OutTanX", "OutTanY"])
        {
            *list = o.floats(name)?;
            if list.len() != times.len() {
                bail!("{}: a curve's {name} isn't one a key", o.p.name);
            }
        }
    }
    if values.len() != times.len() {
        bail!("{}: a curve's values aren't one a key", o.p.name);
    }
    let tangent = |t: usize, k: usize| tangents[t].get(k).copied().unwrap_or(0.0);
    let keys = times.iter().zip(&values).enumerate();
    Ok(Curve {
        kind,
        before: o.member("PreInfinity")?,
        after: o.member("PostInfinity")?,
        weighted: o.bool("IsWeighted")?,
        keys: keys
            .map(|(k, (&time, &value))| Key {
                time,
                value,
                tangent_in: [tangent(0, k), tangent(1, k)],
                tangent_out: [tangent(2, k), tangent(3, k)],
            })
            .collect(),
    })
}

/// The sequence of the `SequenceEntityData` `o`.
pub(crate) fn sequence(library: &mut Library, o: &Fields) -> Result<Sequence> {
    let seconds = |ms: i32| ms as f32 / 1000.0;
    let mut tracks = Vec::new();
    for r in o.classes("PropertyTracks")? {
        let Ref::Internal(index) = r else {
            bail!("{}: a sequence's track is {r:?}", o.p.name);
        };
        let track = Fields::instance(o.p, index)?;
        let ty = track.type_name();
        let keys = match ty.as_str() {
            "FloatPropertyTrackData" => {
                let mut times = Vec::new();
                for v in track.array("Times")? {
                    match v {
                        Value::Int(ms) => times.push(seconds(ms as i32)),
                        v => bail!("{}: a sequence key's time is {v:?}", o.p.name),
                    }
                }
                let values = track.floats("Values")?;
                if values.len() != times.len() {
                    bail!("{}: a sequence's values aren't one a key", o.p.name);
                }
                let keys = times.into_iter().zip(values).collect();
                SequenceKeys::Float(track.member("InterpolationType")?, keys)
            }
            "TransformPartPropertyTrackData" => {
                let (first, count) = (track.int("KeyStartIndex")?, track.int("KeyCount")?);
                let res = library.res(track.res("Resource")?)?;
                let keys = res_keys(&res, first as usize, count as usize)?;
                SequenceKeys::Part(track.member("TransformPart")?, keys)
            }
            _ => {
                library.count_unknown(ty);
                continue;
            }
        };
        tracks.push(SequenceTrack {
            pin: track.int("Id")?,
            keys,
        });
    }
    let events = o.objects("Events")?.into_iter();
    Ok(Sequence {
        start: seconds(o.int("SequenceStartTime")?),
        length: seconds(o.int("SequenceLength")?),
        speed: o.float("PlaybackSpeed")?,
        auto_start: o.bool("AutoStart")?,
        auto_first_frame: o.bool("AutoPlayFirstFrame")?,
        looping: o.bool("Looping")?,
        reverse: o.bool("PlayInReverse")?,
        events: events
            .map(|e| Ok((seconds(e.int("Time")?), e.object("Event")?.int("Id")?)))
            .collect::<Result<_>>()?,
        tracks,
    })
}

/// `count` keys of a transform-key res from its key `first`.
fn res_keys(res: &[u8], first: usize, count: usize) -> Result<Vec<Key>> {
    let end = first
        .checked_add(count)
        .filter(|&n| n <= res.len() / RES_KEY);
    if end.is_none() {
        let held = res.len() / RES_KEY;
        bail!("transform keys {first} and {count} on: the res holds {held}");
    }
    let mut r = Reader::at(res, first * RES_KEY)?;
    let mut keys = Vec::with_capacity(count);
    for _ in 0..count {
        let mut f = [0.0; 6];
        for x in &mut f {
            *x = f32::from_bits(r.u32_le()?);
        }
        let [time, value, in_x, in_y, out_x, out_y] = f;
        keys.push(Key {
            time,
            value,
            tangent_in: [in_x, in_y],
            tangent_out: [out_x, out_y],
        });
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(kind: CurveKind, keys: Vec<Key>) -> Curve {
        Curve {
            kind,
            before: Infinity::Constant,
            after: Infinity::Constant,
            weighted: false,
            keys,
        }
    }

    fn key(time: f32, value: f32, tangent: [f32; 2]) -> Key {
        Key {
            time,
            value,
            tangent_in: tangent,
            tangent_out: tangent,
        }
    }

    #[test]
    fn a_curve_goes_between_its_keys_as_its_kind_says() {
        let flat = || vec![key(1.0, 0.0, [1.0, 0.0]), key(3.0, 8.0, [1.0, 0.0])];
        let at = |kind, time| curve(kind, flat()).at(time);
        assert_eq!(at(CurveKind::Linear, 1.5), 2.0);
        assert_eq!(at(CurveKind::Step, 2.9), 0.0);
        assert_eq!(at(CurveKind::StepNext, 1.1), 8.0);
        assert_eq!(at(CurveKind::One, 2.0), 1.0);
        // Flat at both keys: slow, then through the middle.
        assert_eq!(at(CurveKind::Complex, 1.5), 1.25);
        assert_eq!(at(CurveKind::Complex, 2.0), 4.0);
        assert_eq!(
            (at(CurveKind::Complex, 0.0), at(CurveKind::Complex, 9.0)),
            (0.0, 8.0)
        );
        // Tangents along the line between the keys keep to it.
        let line = vec![key(0.0, 0.0, [0.6, 0.8]), key(3.0, 4.0, [0.6, 0.8])];
        assert!((curve(CurveKind::Complex, line).at(0.75) - 1.0).abs() < 1e-5);
        let held = vec![key(0.0, 5.0, STEPPED), key(1.0, 7.0, STEPPED)];
        let held = curve(CurveKind::Complex, held);
        assert_eq!((held.at(0.99), held.at(1.0)), (5.0, 7.0));
        assert_eq!(curve(CurveKind::Linear, vec![]).at(1.0), 0.0);
    }

    #[test]
    fn a_later_layer_adds_to_the_scale_and_an_override_replaces() {
        let one = |value| {
            Some(FloatTrack {
                disabled: false,
                curve: curve(CurveKind::Constant, vec![key(0.0, value, [0.0; 2])]),
            })
        };
        let none = || [None, None, None];
        let layer = |blend, components| TransformLayer {
            blend,
            components,
            weight: None,
            translation: none(),
            rotation: none(),
            scale: none(),
        };
        let mut moved = layer(Blend::WorldOverride, 0x3f);
        moved.translation = [one(-50.0), one(4.0), one(0.0)];
        moved.rotation = [one(0.0), one(0.0), one(90.0)];
        // Its scales aren't among its components.
        moved.scale = [one(9.0), one(9.0), one(9.0)];
        let mut larger = layer(Blend::LocalAdditive, 0x1c0);
        larger.scale = [one(1.88), one(1.88), one(0.0)];
        let t = layered(&[moved, larger], 0.0);
        assert_eq!(t.trans, [-50.0, 4.0, 0.0]);
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5);
        assert!(near(t.right, [0.0, 2.88, 0.0]), "{t:?}");
        assert!(near(t.up, [-2.88, 0.0, 0.0]), "{t:?}");
        assert!(near(t.forward, [0.0, 0.0, 1.0]), "{t:?}");
    }

    #[test]
    fn a_loop_goes_round_at_its_rate_and_others_stop_at_their_end() {
        let mut t = Timeline {
            start: 1.0,
            end: 3.0,
            rate: 20.0,
            end_rule: EndRule::Loop,
            auto_play: AutoPlay::Play,
            clock: Clock::RealTime,
            reset_on_start: false,
            tracks: vec![],
        };
        assert_eq!(t.time(0.125), 1.5);
        t.end_rule = EndRule::Finish;
        assert_eq!((t.time(0.05), t.time(9.0)), (2.0, 3.0));
    }

    #[test]
    fn held_keys_and_colours_are_read_between_their_times() {
        let shown = [(0.0, false), (2.0, true), (3.0, false)];
        let at = |t| held(&shown, t);
        assert_eq!(
            [at(-1.0), at(1.9), at(2.0), at(9.0)],
            [false, false, true, false].map(Some)
        );
        assert_eq!(held::<bool>(&[], 0.0), None);
        let fade = [(0.0, [0.0, 1.0]), (2.0, [1.0, 1.0])];
        assert_eq!(between(&fade, 0.5), Some([0.25, 1.0]));
        assert_eq!(between(&fade, 5.0), Some([1.0, 1.0]));
        assert_eq!(between(&fade, -5.0), Some([0.0, 1.0]));
    }

    #[test]
    fn heats_countdown_shows_one_number_at_a_time() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = crate::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let mut library = Library::new(&store).unwrap();
        let name = "ui/hud/hud_eventcountdown_screen";
        let location = store.ebx(name).unwrap().location;
        let widget = library.widget(location).unwrap().unwrap();
        let shown = |time| {
            let mut w = widget.clone();
            for t in widget.timelines.keys() {
                w.pose(*t, widget.timelines[t].time(time));
            }
            let named = |n: &str| w.elements.values().find(|e| e.name.as_deref() == Some(n));
            let x = named("3_texture").unwrap().transform.trans[0];
            let names = w
                .elements
                .values()
                .filter(|e| e.visible && e.children.is_empty());
            let mut names: Vec<String> = names.filter_map(|e| e.name.clone()).collect();
            names.sort();
            (names, x)
        };
        assert_eq!(shown(0.5).0, ["3_text_texture", "3_texture"]);
        assert_eq!(shown(1.5).0, ["2_text_texture", "2_texture"]);
        assert_eq!(shown(2.5).0, ["1_text_texture", "1_texture"]);
        assert_eq!(shown(3.5).0, ["GO_text"]);
        // Its picture drifts from -50 at 0.17 s to -10 at 0.83.
        assert!((-50.0..-10.0).contains(&shown(0.5).1), "{}", shown(0.5).1);
    }

    #[test]
    fn a_tracks_keys_are_its_run_of_the_res() {
        let floats = [
            0.0f32, 1.0, 1.0, 0.0, 1.0, 0.0, 3.0, 360.0, 0.6, 0.8, 1.0, 0.0,
        ];
        let res: Vec<u8> = floats.iter().flat_map(|f| f.to_le_bytes()).collect();
        let last = Key {
            time: 3.0,
            value: 360.0,
            tangent_in: [0.6, 0.8],
            tangent_out: [1.0, 0.0],
        };
        assert_eq!(res_keys(&res, 1, 1), Ok(vec![last]));
        assert_eq!(res_keys(&res, 2, 0), Ok(vec![]));
        assert!(res_keys(&res, 1, 2).is_err());
        // Counts read from a broken file as negative numbers.
        assert!(res_keys(&res, usize::MAX, 1).is_err());
    }
}
