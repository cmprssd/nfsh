//! Heat's UI animations (FORMATS "Rime widgets"): a widget's timelines (a
//! `TimelineEntityData` and its tracks) and sequences (`SequenceEntityData`), as the files
//! give them: what each track drives, its keys and curves. Nothing here plays them.

use std::collections::HashMap;

use crate::ebx::{Partition, Ref, Value};
use crate::reader::Reader;
use crate::rime::Library;
use crate::rime_fields::{Fields, members};
use crate::{Result, bail};

/// How deep track groups nest; Heat's nest one deep.
const MAX_DEPTH: usize = 8;
/// A key in a transform-key res: six floats.
const RES_KEY: usize = 24;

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
