//! The logic of Heat's screens (FORMATS "Rime logic"): a widget's entities that turn the
//! values it is given into what its elements show. Each value an element is connected to is
//! worked out from there back, through the widgets in it both ways: at any moment of its
//! timelines ([`Widget::run`]), or frame after frame with what its entities keep
//! ([`Widget::step`], `rime_state.rs`).

use std::collections::{BTreeMap, HashMap};

use crate::Result;
use crate::ebx::{Value, name_hash};
use crate::level::{Transform, transform};
use crate::rime::{AssetRef, Default, Kind, NamedValue, Text, Widget};
use crate::rime_fields::{Fields, Member, members};
use crate::rime_state::{Ease, Memory};
use crate::text::Text as Strings;

/// How many registers of a type a math program has at most; Heat's use under 20.
const REGISTERS: usize = 64;
/// How many connections are followed back from an element at most.
const MAX_DEPTH: usize = 64;

/// A value carried by a property connection.
#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    Bool(bool),
    Int(i32),
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Transform(Transform),
    Text(String),
    Texture(AssetRef),
}

impl Data {
    /// The value a text stands for: `true` or `false`, a number with a point or without,
    /// else the text.
    pub fn parse(text: &str) -> Self {
        if let Ok(b) = text.parse() {
            Self::Bool(b)
        } else if let Ok(i) = text.parse() {
            Self::Int(i)
        } else if let Ok(f) = text.parse() {
            Self::Float(f)
        } else {
            Self::Text(text.to_owned())
        }
    }

    pub(crate) fn bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(b) => Some(b),
            Self::Int(i) => Some(i != 0),
            Self::Float(f) => Some(f != 0.0),
            _ => None,
        }
    }

    pub(crate) fn int(&self) -> Option<i32> {
        match *self {
            Self::Bool(b) => Some(b.into()),
            Self::Int(i) => Some(i),
            Self::Float(f) => Some(f as i32),
            _ => None,
        }
    }

    pub(crate) fn float(&self) -> Option<f32> {
        match *self {
            Self::Bool(b) => Some(f32::from(u8::from(b))),
            Self::Int(i) => Some(i as f32),
            Self::Float(f) => Some(f),
            _ => None,
        }
    }

    fn vec3(&self) -> Option<[f32; 3]> {
        match *self {
            Self::Vec3(v) | Self::Vec4([v @ .., _]) => Some(v),
            _ => None,
        }
    }

    fn vec4(&self) -> Option<[f32; 4]> {
        match *self {
            Self::Vec4(v) => Some(v),
            _ => None,
        }
    }

    fn transform(&self) -> Option<Transform> {
        match *self {
            Self::Transform(t) => Some(t),
            _ => None,
        }
    }

    pub(crate) fn text(self) -> Option<String> {
        match self {
            Self::Text(s) => Some(s),
            _ => None,
        }
    }

    /// What an interface's field is until it is given.
    fn of(default: &Default) -> Option<Self> {
        Some(match default {
            Default::Bool(b) => Self::Bool(*b),
            Default::Int(i) => Self::Int(*i as i32),
            Default::Float(f) => Self::Float(*f),
            Default::Vec2(v) => Self::Vec2(*v),
            Default::Vec3(v) => Self::Vec3(*v),
            Default::Vec4(v) => Self::Vec4(*v),
            Default::Transform(t) => Self::Transform(*t),
            Default::Text(s) => Self::Text(s.clone()),
            Default::Axis(_) | Default::Member(_) | Default::Asset(_) => return None,
        })
    }
}

/// A logic entity: what it does, and its own fields' values by their names' hash, which
/// its inputs are until something is connected to them.
#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    pub type_name: String,
    /// `None` for a type that isn't run.
    pub logic: Option<Logic>,
    pub fields: HashMap<i32, Data>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Logic {
    Math(Program),
    /// The same, worked out when asked on `In` and kept until it is again.
    MathOnEvent(Program),
    /// `ValueIfTrue` or `ValueIfFalse`, by `Condition`.
    Conditional,
    /// The same of two textures, the one for false first.
    Textures([Option<AssetRef>; 2]),
    /// On `Out`, a `Vec4` of `X`, `Y`, `Z` and `W`.
    Vec4,
    Not,
    /// All of this many inputs, from `In1`.
    And(usize),
    /// Any of them.
    Or(usize),
    /// The input `InputSelect` or the last event picked, of each one's field and event.
    Select(Vec<(i32, i32)>),
    /// What its one connected input is, as another type.
    Cast {
        /// A decimal number's digits as a text, as many as it takes if negative.
        precision: i32,
    },
    /// `In`, from `InMin` to `InMax`, onto `OutMin` to `OutMax`.
    ScaleClamp,
    /// Whether the game's language is one of these.
    Language(Vec<String>),
    /// The string of the id in the field `id`, with these inputs in its places, given on
    /// the output `out`.
    Localized {
        id: &'static str,
        arguments: Vec<i32>,
        out: &'static str,
    },
    /// `Value` in a unit: a whole number of at least `digits`, or with `precision` decimals.
    Unit {
        unit: Unit,
        digits: usize,
        precision: usize,
    },
    Time(TimeStyle),
    /// On `Value`, what the game holds for the context key `name`.
    Key {
        name: String,
        default: Option<Data>,
    },
    /// On each id of a channel's or query's asset, what the game holds for it there; a query
    /// that `updates` says so each step.
    Channel {
        name: String,
        updates: bool,
    },
    /// On `Value`, always this.
    Constant(Data),
    /// On `Vec3Out`, always this colour.
    Color([f32; 3]),
    /// On `out`, what events set or count by `step`, or `In` last gave.
    Value {
        out: &'static str,
        step: f32,
    },
    /// On `OutValue`, `InValue` as it was at the last `Load`, or as the screen came with
    /// `on_create`.
    Cache {
        on_create: bool,
    },
    /// Sends `ValueChanged` when `Value` isn't what it was, and gives it on `NewValue`.
    Changed,
    /// On `Out`, from `DefaultValue` at first to what `In` is, in `Duration` each time that
    /// changes.
    Interpolator(Ease),
    /// On `Value`, a count by this much that goes round from `MinValue` to `MaxValue`.
    Looping(i32),
    /// Sends `Out` once this many inputs, from `In1`, have each had an event since `Reset`.
    EventAnd(usize),
    /// Sends how `A` stands to `B`, or whether `Bool` is true: when asked on `In`, as it
    /// starts, and when that changes, or with `always` when its inputs do.
    Compare {
        bool: bool,
        on_start: bool,
        on_change: bool,
        always: bool,
    },
    /// On `CurrentValue`, from `StartValue` to `TargetValue` in `Duration` once started;
    /// again from where it stands, or from the start with `reset`.
    Tween {
        ease: Ease,
        auto: bool,
        reset: bool,
    },
    /// On `CurrentValue`, from `StartValue` to `EndValue` and back.
    TwoWay {
        ease: Ease,
        auto: bool,
    },
    /// Sends on `Out` what comes on `In`, `Delay` later: only the first of those until it is
    /// reset with `once`, none while one waits with `single`.
    Delay {
        once: bool,
        auto: bool,
        single: bool,
    },
    /// Sends on `Out` what comes on `In` while it is open; with `closes`, one at a time.
    Gate {
        open: bool,
        closes: bool,
    },
    /// Sends `Impulse` on.
    Splitter,
    /// Runs the logic of this blueprint, which [`Widget::inner`] has.
    Prefab(AssetRef),
    /// Draws this widget, which [`Widget::inner`] has, for an element to show.
    Screen(AssetRef),
    /// On `Out`, the curve at `In`.
    Curve(FloatCurve),
    /// On `Out`, `In1` in the space `In2` is.
    Multiply,
}

/// A `FloatCurve`: its points, by x.
#[derive(Debug, Clone, PartialEq)]
pub struct FloatCurve(Vec<CurvePoint>);

#[derive(Debug, Clone, Copy, PartialEq)]
struct CurvePoint {
    at: [f32; 2],
    /// From it to the handles before and after it.
    before: [f32; 2],
    after: [f32; 2],
    /// It goes straight to the next.
    linear: bool,
}

impl FloatCurve {
    fn of(o: &Fields) -> Result<Self> {
        let points = o.objects("Points")?;
        let points = points.iter().map(|p| {
            let pair = |x, y| -> Result<[f32; 2]> { Ok([p.float(x)?, p.float(y)?]) };
            Ok(CurvePoint {
                at: pair("X", "Y")?,
                before: pair("InTangentOffsetX", "InTangentOffsetY")?,
                after: pair("OutTangentOffsetX", "OutTangentOffsetY")?,
                linear: p.member_name("CurveType")? != Some("FloatCurveType_Spline"),
            })
        });
        Ok(Self(points.collect::<Result<_>>()?))
    }

    /// Its value at `x`, the first's or the last's past them; 0 with no points. A spline is
    /// taken as a Bezier curve with the tangents' ends as its handles.
    pub fn at(&self, x: f32) -> f32 {
        let (Some(first), Some(last)) = (self.0.first(), self.0.last()) else {
            return 0.0;
        };
        let pair = self
            .0
            .windows(2)
            .find(|p| x >= p[0].at[0] && x < p[1].at[0]);
        let Some([a, b]) = pair.and_then(|p| <&[CurvePoint; 2]>::try_from(p).ok()) else {
            return if x < first.at[0] { first } else { last }.at[1];
        };
        if a.linear {
            let t = (x - a.at[0]) / (b.at[0] - a.at[0]);
            return a.at[1] + (b.at[1] - a.at[1]) * t;
        }
        let along = |i: usize, t: f32| {
            let [p, q, r, s] = [
                a.at[i],
                a.at[i] + a.after[i],
                b.at[i] + b.before[i],
                b.at[i],
            ];
            let u = 1.0 - t;
            u * u * u * p + 3.0 * u * u * t * q + 3.0 * u * t * t * r + t * t * t * s
        };
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..24 {
            let middle = (low + high) / 2.0;
            if along(0, middle) <= x {
                low = middle;
            } else {
                high = middle;
            }
        }
        along(1, low)
    }
}

members!(
    /// What a `UnitLocalizationEntityData` writes its value as. `Currency` isn't run.
    Unit "LocalizationUnits_" {
        Integer, Float, ShortDistance, LongDistance, Speed, Percent, Ordinal, OrdinalRaw,
    }
);

members!(Padding "TimePadding_" { None, AtLeastSeconds, AtLeastMinutes });

/// How a `TimeLocalizationEntityData` writes its seconds as `hh:mm:ss.ff`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeStyle {
    pub padding: Padding,
    pub hundreds: bool,
}

members!(OpCode "MathOpCode_" {
    ConstB, ConstI, ConstF, InputB, InputI, InputF, InputV2, InputV3, InputT,
    FieldV2, FieldV3, FieldT, NotB, AndB, OrB, EqB,
    EqI, NotEqI, LessI, LessEqI, GreaterI, GreaterEqI,
    EqF, NotEqF, LessF, LessEqF, GreaterF, GreaterEqF,
    AddI, SubI, MulI, DivI, NegI, AddF, SubF, MulF, DivF, NegF, AddV3,
    MulT, MulV2I, Func, Return,
});

/// A math entity's program. Each type of value has its own registers.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq)]
struct Step {
    code: OpCode,
    a: i32,
    b: usize,
    result: usize,
    /// The function and its parameters' registers, in a `Func`.
    call: Option<(&'static str, Vec<usize>)>,
}

/// The functions Heat's programs call, by the name their hash is of.
const FUNCTIONS: [&str; 26] = [
    "ifb",
    "ifi",
    "iff",
    "ifv2",
    "ifv3",
    "ifv4",
    "ift",
    "vec2",
    "vec3",
    "vec4",
    "translation",
    "scale",
    "floati",
    "intf",
    "maxf",
    "clampf",
    "clampi",
    "lerpf",
    "floor",
    "ceil",
    "round",
    "sqrtf",
    "intb",
    "rotationx",
    "rotationy",
    "rotationz",
];

fn hash(name: &str) -> i32 {
    name_hash(name) as i32
}

/// The entity `o`, its fields read whatever it is.
pub(crate) fn entity(o: &Fields, type_name: String) -> Result<Entity> {
    let logic = logic(o, &type_name)?;
    let mut fields = HashMap::new();
    if logic.is_some() {
        for (hash, value) in o.all()? {
            let value = match value {
                Value::Bool(b) => Data::Bool(b),
                Value::Int(i) => Data::Int(i as i32),
                Value::UInt(i) => Data::Int(i as i32),
                Value::Float32(f) => Data::Float(f),
                Value::String(Some(s)) => Data::Text(s.to_owned()),
                Value::Struct(s) => {
                    let fields = Fields::new(o.p, s)?;
                    match fields.type_name().as_str() {
                        "Vec2" => Data::Vec2(fields.components()?),
                        "Vec3" => Data::Vec3(fields.components()?),
                        "Vec4" => Data::Vec4(fields.components()?),
                        "LinearTransform" => Data::Transform(transform(o.p, Some(value))?),
                        _ => continue,
                    }
                }
                _ => continue,
            };
            fields.insert(hash as i32, value);
        }
    }
    Ok(Entity {
        type_name,
        logic,
        fields,
    })
}

fn logic(o: &Fields, type_name: &str) -> Result<Option<Logic>> {
    let count = |name| -> Result<usize> { Ok(o.int(name)?.max(0) as usize) };
    let ids = |name| -> Result<Vec<i32>> {
        let ids = o.array(name)?;
        let ids = ids.into_iter().filter_map(|v| match v {
            Value::UInt(x) => Some(x as i32),
            Value::Int(x) => Some(x as i32),
            _ => None,
        });
        Ok(ids.collect())
    };
    let localized = |id, arguments, out| Logic::Localized { id, arguments, out };
    let value = |out, step| Logic::Value { out, step };
    let step = |name| -> Result<f32> {
        Ok(match o.get(name)? {
            Some(Value::Int(x)) => x as f32,
            Some(Value::Float32(x)) => x,
            _ => 1.0,
        })
    };
    Ok(Some(match type_name {
        "MathEntityData" => match (program(o)?, o.bool("EvaluateOnEvent")?) {
            (Some(program), false) => Logic::Math(program),
            (Some(program), true) => Logic::MathOnEvent(program),
            (None, _) => return Ok(None),
        },
        "ConditionalFloatEntityData"
        | "ConditionalIntEntityData"
        | "ConditionalStringEntityData"
        | "ConditionalVec3EntityData"
        | "ConditionalTransformEntityData" => Logic::Conditional,
        "Vec4BuilderEntityData" => Logic::Vec4,
        "BoolCacheEntityData"
        | "IntCacheEntityData"
        | "FloatCacheEntityData"
        | "StringCacheEntityData" => Logic::Cache {
            on_create: o.bool("LoadOnCreate")?,
        },
        "NotEntityData" => Logic::Not,
        "AndEntityData" => Logic::And(count("InputCount")?),
        "OrEntityData" => Logic::Or(count("InputCount")?),
        "StringHubEntityData"
        | "FloatHubEntityData"
        | "IntHubEntityData"
        | "Int64HubEntityData"
        | "Vec3HubEntityData" => {
            let inputs = ids("HashedInput")?.into_iter().enumerate();
            Logic::Select(
                inputs
                    .map(|(i, id)| (id, hash(&format!("SelectIn{i}"))))
                    .collect(),
            )
        }
        "SelectStringEntityData"
        | "SelectFloatEntityData"
        | "SelectIntEntityData"
        | "SelectVec3EntityData"
        | "SelectVec4EntityData"
        | "SelectTransformEntityData" => {
            let inputs = o.array("Inputs")?.into_iter().enumerate();
            let inputs = inputs.map(|(i, v)| match v {
                // One with a name has it for both.
                Value::String(Some(name)) if !name.is_empty() => (hash(name), hash(name)),
                _ => (hash(&format!("In{i}")), hash(&format!("Select{i}"))),
            });
            Logic::Select(inputs.collect())
        }
        "PropertyCastEntityData" => Logic::Cast {
            precision: o.int("Precision")?,
        },
        "ScaleClampEntityData" if !o.bool("EvaluateOnEvent")? => Logic::ScaleClamp,
        "BoolChangedEntityData"
        | "IntChangedEntityData"
        | "UintChangedEntityData"
        | "FloatChangedEntityData"
        | "Vec3ChangedEntityData" => Logic::Changed,
        "FloatInterpolatorEntityData"
        | "Vec3InterpolatorEntityData"
        | "TransformInterpolatorEntityData" => {
            let kind = o.member_name("InterpolationType")?;
            let ease = kind.zip(o.member_name("InterpolationMode")?);
            let Some(ease) = ease.and_then(|(kind, mode)| Ease::interpolation(kind, mode)) else {
                return Ok(None);
            };
            Logic::Interpolator(ease)
        }
        "LoopingIntEntityData" => Logic::Looping(step("IncDecValue")? as i32),
        "EventAndGateEntityData" => Logic::EventAnd(count("EventCount")?.min(REGISTERS)),
        "ActiveLanguageComparisonEntityData" => {
            let languages = o.array("LanguagesToCompare")?.into_iter();
            let languages = languages.filter_map(|v| match v {
                Value::Enum(x, ty) => o.p.enum_member(ty, x),
                _ => None,
            });
            Logic::Language(languages.map(str::to_owned).collect())
        }
        "LocalizedStringEntityData" => localized("Sid", ids("ArgumentHashes")?, "String"),
        "SimpleLocalizationEntityData" => localized("StringId", Vec::new(), "LocalizedText"),
        "StringBuilderLocalizationEntityData" => {
            let inputs = (0..count("InputCount")?.min(REGISTERS)).map(|i| hash(&format!("In{i}")));
            localized("StringId", inputs.collect(), "LocalizedText")
        }
        "UnitLocalizationEntityData" => {
            let Some(unit) = o.member_name("LocalizationUnits")?.and_then(Unit::named) else {
                return Ok(None);
            };
            Logic::Unit {
                unit,
                digits: count("MinimumDigitCount")?.min(20),
                precision: count("Precision")?.min(20),
            }
        }
        "TimeLocalizationEntityData"
            if o.member_name("TimeFormat")? == Some("TimeFormat_HHMMSS") =>
        {
            Logic::Time(TimeStyle {
                padding: o.member("TimePadding")?,
                hundreds: o.bool("ShowHundreds")?,
            })
        }
        "BoolEntityData" => value("Value", 0.0),
        "IntEntityData" | "FloatEntityData" => value("Value", step("IncDecValue")?),
        "StringEntityData" => value("String", 0.0),
        "CompareBoolEntityData"
        | "CompareIntEntityData"
        | "CompareUintEntityData"
        | "CompareInt64EntityData"
        | "CompareFloatEntityData"
        | "CompareStringEntityData" => Logic::Compare {
            bool: type_name == "CompareBoolEntityData",
            on_start: o.bool("TriggerOnStart")?,
            on_change: o.bool("TriggerOnPropertyChange")?,
            always: o.bool("AlwaysSend")?,
        },
        "FloatTweenEntityData" | "Vec3TweenEntityData" | "FloatTwoWayTweenEntityData" => {
            let Some(ease) = o.member_name("Easing")?.and_then(Ease::named) else {
                return Ok(None);
            };
            let auto = o.bool("AutoStart")?;
            match type_name {
                "FloatTwoWayTweenEntityData" => Logic::TwoWay { ease, auto },
                _ => Logic::Tween {
                    ease,
                    auto,
                    reset: o.bool("ResetOnStart")?,
                },
            }
        }
        "DelayEntityData" => Logic::Delay {
            once: o.bool("RunOnce")?,
            auto: o.bool("AutoStart")?,
            single: o.bool("RemoveDuplicateEvents")?,
        },
        "EventGateEntityData" => Logic::Gate {
            open: o.bool("Default")?,
            closes: o.bool("AutoClose")?
                || o.member_name("Closes")? != Some("EventGateCloses_ByEventOnly"),
        },
        "EventSplitterEntityData" => Logic::Splitter,
        "TransformMultiplierEntityData" => Logic::Multiply,
        "FloatCurveEntityData" => match o.internal("Curve")? {
            Some(curve) => Logic::Curve(FloatCurve::of(&Fields::instance(o.p, curve)?)?),
            None => return Ok(None),
        },
        _ => return Ok(None),
    }))
}

/// The program of a math entity, `None` if it does something that isn't run.
fn program(o: &Fields) -> Result<Option<Program>> {
    let assembly = o.object("Assembly")?;
    let calls = assembly.objects("FunctionCalls")?;
    let mut steps = Vec::new();
    for i in assembly.objects("Instructions")? {
        let Some(code) = i.member_name("Code")?.and_then(OpCode::named) else {
            return Ok(None);
        };
        let (a, b) = (i.int("Param1")?, i.int("Param2")?.max(0) as usize);
        let call = match code {
            OpCode::Func => {
                let name = FUNCTIONS.iter().find(|n| hash(n) == a);
                let (Some(name), Some(call)) = (name, calls.get(b)) else {
                    return Ok(None);
                };
                let parameters = call.array("Parameters")?.into_iter();
                let parameters = parameters.map(|v| match v {
                    Value::UInt(x) => x as usize,
                    _ => usize::MAX,
                });
                Some((*name, parameters.collect()))
            }
            _ => None,
        };
        steps.push(Step {
            code,
            a,
            b,
            result: i.int("Result")?.max(0) as usize,
            call,
        });
    }
    Ok(Some(Program { steps }))
}

/// A type's registers.
struct Bank<T>([T; REGISTERS]);

impl<T: Copy> Bank<T> {
    fn get(&self, at: usize) -> Option<T> {
        self.0.get(at).copied()
    }

    fn set(&mut self, at: usize, to: T) -> Option<()> {
        *self.0.get_mut(at)? = to;
        Some(())
    }
}

impl Program {
    /// What it returns, each input given by `input`, 0 where it gives none. `None` for a
    /// program that names a register there isn't, or returns nothing.
    pub(crate) fn run(&self, mut input: impl FnMut(i32) -> Option<Data>) -> Option<Data> {
        use OpCode::*;
        let mut b = Bank([false; REGISTERS]);
        let mut i = Bank([0i32; REGISTERS]);
        let mut f = Bank([0.0f32; REGISTERS]);
        let mut v2 = Bank([[0.0f32; 2]; REGISTERS]);
        let mut v3 = Bank([[0.0f32; 3]; REGISTERS]);
        let mut v4 = Bank([[0.0f32; 4]; REGISTERS]);
        let mut t = Bank([Transform::IDENTITY; REGISTERS]);
        for step in &self.steps {
            let (x, y, to) = (step.a as usize, step.b, step.result);
            let given = match step.code {
                InputB | InputI | InputF | InputV2 | InputV3 | InputT => input(step.a),
                _ => None,
            };
            let given = given.as_ref();
            match step.code {
                ConstB => b.set(to, step.a != 0)?,
                ConstI => i.set(to, step.a)?,
                ConstF => f.set(to, f32::from_bits(step.a as u32))?,
                InputB => b.set(to, given.and_then(Data::bool).unwrap_or_default())?,
                InputI => i.set(to, given.and_then(Data::int).unwrap_or_default())?,
                InputF => f.set(to, given.and_then(Data::float).unwrap_or_default())?,
                InputV2 => {
                    let Some(&Data::Vec2(v)) = given else {
                        v2.set(to, [0.0; 2])?;
                        continue;
                    };
                    v2.set(to, v)?;
                }
                InputV3 => v3.set(to, given.and_then(Data::vec3).unwrap_or_default())?,
                InputT => {
                    let given = given.and_then(Data::transform);
                    t.set(to, given.unwrap_or(Transform::IDENTITY))?;
                }
                FieldV2 => f.set(to, *v2.get(x)?.get(y)?)?,
                FieldV3 => f.set(to, *v3.get(x)?.get(y)?)?,
                FieldT => {
                    let t = t.get(x)?;
                    v3.set(to, *[t.right, t.up, t.forward, t.trans].get(y)?)?;
                }
                NotB => b.set(to, !b.get(x)?)?,
                AndB => b.set(to, b.get(x)? & b.get(y)?)?,
                OrB => b.set(to, b.get(x)? | b.get(y)?)?,
                EqB => b.set(to, b.get(x)? == b.get(y)?)?,
                EqI => b.set(to, i.get(x)? == i.get(y)?)?,
                NotEqI => b.set(to, i.get(x)? != i.get(y)?)?,
                LessI => b.set(to, i.get(x)? < i.get(y)?)?,
                LessEqI => b.set(to, i.get(x)? <= i.get(y)?)?,
                GreaterI => b.set(to, i.get(x)? > i.get(y)?)?,
                GreaterEqI => b.set(to, i.get(x)? >= i.get(y)?)?,
                EqF => b.set(to, f.get(x)? == f.get(y)?)?,
                NotEqF => b.set(to, f.get(x)? != f.get(y)?)?,
                LessF => b.set(to, f.get(x)? < f.get(y)?)?,
                LessEqF => b.set(to, f.get(x)? <= f.get(y)?)?,
                GreaterF => b.set(to, f.get(x)? > f.get(y)?)?,
                GreaterEqF => b.set(to, f.get(x)? >= f.get(y)?)?,
                AddI => i.set(to, i.get(x)?.wrapping_add(i.get(y)?))?,
                SubI => i.set(to, i.get(x)?.wrapping_sub(i.get(y)?))?,
                MulI => i.set(to, i.get(x)?.wrapping_mul(i.get(y)?))?,
                DivI => i.set(to, i.get(x)?.checked_div(i.get(y)?).unwrap_or_default())?,
                NegI => i.set(to, i.get(x)?.wrapping_neg())?,
                AddF => f.set(to, f.get(x)? + f.get(y)?)?,
                SubF => f.set(to, f.get(x)? - f.get(y)?)?,
                MulF => f.set(to, f.get(x)? * f.get(y)?)?,
                DivF => {
                    let by = f.get(y)?;
                    f.set(to, if by == 0.0 { 0.0 } else { f.get(x)? / by })?;
                }
                NegF => f.set(to, -f.get(x)?)?,
                AddV3 => {
                    let (x, y) = (v3.get(x)?, v3.get(y)?);
                    v3.set(to, [0, 1, 2].map(|k| x[k] + y[k]))?;
                }
                // The first, then the second.
                MulT => t.set(to, t.get(x)?.then(&t.get(y)?))?,
                MulV2I => {
                    let by = i.get(y)? as f32;
                    v2.set(to, v2.get(x)?.map(|v| v * by))?;
                }
                Func => {
                    let (name, parameters) = step.call.as_ref()?;
                    let at = |k: usize| parameters.get(k).copied();
                    // A condition's register picks one of the two after it.
                    let pick = || at(if b.get(at(0)?)? { 1 } else { 2 });
                    match *name {
                        "ifb" => b.set(to, b.get(pick()?)?)?,
                        "ifi" => i.set(to, i.get(pick()?)?)?,
                        "iff" => f.set(to, f.get(pick()?)?)?,
                        "ifv2" => v2.set(to, v2.get(pick()?)?)?,
                        "ifv3" => v3.set(to, v3.get(pick()?)?)?,
                        "ifv4" => v4.set(to, v4.get(pick()?)?)?,
                        "ift" => t.set(to, t.get(pick()?)?)?,
                        "vec2" => v2.set(to, [f.get(at(0)?)?, f.get(at(1)?)?])?,
                        "vec3" => {
                            let v = [f.get(at(0)?)?, f.get(at(1)?)?, f.get(at(2)?)?];
                            v3.set(to, v)?;
                        }
                        "vec4" => {
                            let (x, y) = (f.get(at(0)?)?, f.get(at(1)?)?);
                            v4.set(to, [x, y, f.get(at(2)?)?, f.get(at(3)?)?])?;
                        }
                        "translation" => {
                            let trans = v3.get(at(0)?)?;
                            let moved = Transform {
                                trans,
                                ..Transform::IDENTITY
                            };
                            t.set(to, moved)?;
                        }
                        "scale" => {
                            // One for all three axes, or one each.
                            let x = f.get(at(0)?)?;
                            let (y, z) = match (at(1), at(2)) {
                                (Some(y), Some(z)) => (f.get(y)?, f.get(z)?),
                                _ => (x, x),
                            };
                            let scaled = Transform {
                                right: [x, 0.0, 0.0],
                                up: [0.0, y, 0.0],
                                forward: [0.0, 0.0, z],
                                trans: [0.0; 3],
                            };
                            t.set(to, scaled)?;
                        }
                        "floati" => f.set(to, i.get(at(0)?)? as f32)?,
                        "intf" => i.set(to, f.get(at(0)?)? as i32)?,
                        "maxf" => f.set(to, f.get(at(0)?)?.max(f.get(at(1)?)?))?,
                        "clampf" => {
                            let (low, high) = (f.get(at(1)?)?, f.get(at(2)?)?);
                            f.set(to, f.get(at(0)?)?.max(low).min(high))?;
                        }
                        "clampi" => {
                            let (low, high) = (i.get(at(1)?)?, i.get(at(2)?)?);
                            i.set(to, i.get(at(0)?)?.max(low).min(high))?;
                        }
                        "lerpf" => {
                            let (from, by) = (f.get(at(0)?)?, f.get(at(2)?)?);
                            f.set(to, from + (f.get(at(1)?)? - from) * by)?;
                        }
                        "floor" => f.set(to, f.get(at(0)?)?.floor())?,
                        "ceil" => f.set(to, f.get(at(0)?)?.ceil())?,
                        "round" => f.set(to, f.get(at(0)?)?.round())?,
                        "sqrtf" => f.set(to, f.get(at(0)?)?.max(0.0).sqrt())?,
                        "intb" => i.set(to, b.get(at(0)?)?.into())?,
                        "rotationx" => t.set(to, turned(0, f.get(at(0)?)?))?,
                        "rotationy" => t.set(to, turned(1, f.get(at(0)?)?))?,
                        "rotationz" => t.set(to, turned(2, f.get(at(0)?)?))?,
                        _ => return None,
                    }
                }
                // Param1 is its type, a bit each.
                Return => {
                    return Some(match step.a {
                        1 => Data::Bool(b.get(to)?),
                        2 => Data::Int(i.get(to)?),
                        4 => Data::Float(f.get(to)?),
                        8 => Data::Vec2(v2.get(to)?),
                        16 => Data::Vec3(v3.get(to)?),
                        32 => Data::Vec4(v4.get(to)?),
                        64 => Data::Transform(t.get(to)?),
                        _ => return None,
                    });
                }
            }
        }
        None
    }
}

/// A turn of `angle` radians about the axis x, y or z, from the next axis to the one after.
fn turned(axis: usize, angle: f32) -> Transform {
    let (sin, cos) = angle.sin_cos();
    let (next, after) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut rows = [[0.0; 3]; 3];
    rows[axis][axis] = 1.0;
    (rows[next][next], rows[next][after]) = (cos, sin);
    (rows[after][next], rows[after][after]) = (-sin, cos);
    let [right, up, forward] = rows;
    Transform {
        right,
        up,
        forward,
        trans: [0.0; 3],
    }
}

/// `pattern` with each `{0:s}` replaced by the argument of its number.
fn filled(pattern: &str, arguments: &[String]) -> String {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let place = rest.find('}').and_then(|close| {
            let number = rest[1..close].strip_suffix(":s")?;
            Some((close, number.parse::<usize>().ok()?))
        });
        let Some((close, number)) = place else {
            out.push('{');
            rest = &rest[1..];
            continue;
        };
        out.push_str(arguments.get(number).map_or("", |s| s));
        rest = &rest[close + 1..];
    }
    out + rest
}

/// `seconds` as the language's own pattern has it (`mm:ss.ff`), its hours and minutes only
/// as far as they are used or `style` keeps them.
fn time(seconds: f32, style: TimeStyle, strings: &Strings) -> Option<String> {
    // To the millisecond first: 4.35 as a float is just under.
    let hundredths = (f64::from(seconds.max(0.0)) * 1000.0).round() as u64 / 10;
    let (minutes, hours) = (hundredths / 6000, hundredths / 360_000);
    let parts = match style.padding {
        _ if hours > 0 => "HHMMSSFF",
        Padding::AtLeastMinutes => "MMSSFF",
        _ if minutes > 0 => "MMSSFF",
        Padding::None | Padding::AtLeastSeconds => "SSFF",
    };
    let pattern = strings.get(&format!("ID_TIME_FORMAT_REGION_{parts}"))?;
    let pattern = match (style.hundreds, pattern.find("ss")) {
        (false, Some(seconds)) => &pattern[..seconds + 2],
        _ => &pattern,
    };
    let two = |n: u64| format!("{n:02}");
    Some(
        pattern
            .replace("hh", &two(hours))
            .replace("mm", &two(minutes % 60))
            .replace("ss", &two(hundredths / 100 % 60))
            .replace("ff", &two(hundredths % 100)),
    )
}

impl Unit {
    /// `value` in this unit, miles or kilometres by `imperial`, and how it is written: the
    /// number, what follows it and the whole.
    fn write(
        self,
        value: &Data,
        (digits, precision): (usize, usize),
        imperial: bool,
        strings: Option<&Strings>,
    ) -> Option<(f32, String, String)> {
        let string = |id: &str| strings?.get(id);
        let (by, unit, space) = match self {
            Self::Integer => {
                let value = value.int()?;
                return Some((value as f32, String::new(), format!("{value:0digits$}")));
            }
            Self::Ordinal | Self::OrdinalRaw => {
                let value = value.int()?;
                let suffix = string(match (value % 10, value % 100) {
                    (_, 11..=13) => "ID_ORDINAL_GREATER_THAN_THREE_SUFFIX",
                    (1, _) => "ID_ORDINAL_FIRST_SUFFIX",
                    (2, _) => "ID_ORDINAL_SECOND_SUFFIX",
                    (3, _) => "ID_ORDINAL_THIRD_SUFFIX",
                    _ => "ID_ORDINAL_GREATER_THAN_THREE_SUFFIX",
                })?;
                let prefix = match self {
                    Self::Ordinal => string("ID_ORDINAL_PREFIX")?,
                    _ => String::new(),
                };
                let whole = format!("{value}{prefix}{suffix}");
                return Some((value as f32, suffix, whole));
            }
            Self::Float => (1.0, None, ""),
            Self::Percent => (1.0, Some("ID_UNITS_PERCENTAGE"), ""),
            Self::ShortDistance if imperial => {
                (1.0 / 0.9144, Some("ID_UNITS_IMPERIAL_DISTANCE_YARDS"), " ")
            }
            Self::ShortDistance => (1.0, Some("ID_UNITS_METRIC_DISTANCE_METERS"), " "),
            Self::LongDistance if imperial => {
                (1.0 / 1609.34, Some("ID_UNITS_IMPERIAL_DISTANCE_MILES"), " ")
            }
            Self::LongDistance => (0.001, Some("ID_UNITS_METRIC_DISTANCE_KILOMETERS"), " "),
            Self::Speed if imperial => {
                (2.23694, Some("ID_UNITS_IMPERIAL_SPEED_MILES_PER_HOUR"), " ")
            }
            Self::Speed => (3.6, Some("ID_UNITS_METRIC_SPEED_KILOMETERS_PER_HOUR"), " "),
        };
        let value = value.float()? * by;
        let unit = match unit {
            Some(id) => string(id)?,
            None => String::new(),
        };
        let whole = format!("{value:.precision$}{space}{unit}");
        Some((value, unit, whole))
    }
}

/// What a screen's logic runs on.
pub struct Given<'a> {
    /// Its interface's fields, by their names' hash.
    pub inputs: &'a BTreeMap<i32, Data>,
    /// What the game holds for each context key, by its name in
    /// `ui/presentationcontextkeys/`.
    pub keys: &'a BTreeMap<String, Data>,
    /// What it holds in each channel and query, by the asset's name without its folder, in
    /// lowercase, then by the field's id.
    pub channels: &'a BTreeMap<String, BTreeMap<i32, Data>>,
    /// How many take part in the event.
    pub participants: usize,
    /// A `LanguageFormat` name, and its strings.
    pub language: &'a str,
    pub strings: Option<&'a Strings>,
    /// How wide and high a text is, in a field this wide.
    pub size: &'a dyn Fn(&Text, f32) -> Option<[f32; 2]>,
}

/// A widget of the tree a [`Widget::run`] goes over.
pub(crate) struct Node<'a> {
    pub widget: &'a Widget,
    /// The widget it is in and the reference there, `None` for the screen itself.
    pub parent: Option<(usize, usize)>,
    /// Those in it, by the reference's instance.
    pub inner: HashMap<usize, usize>,
    /// Each target's sources, in the file's order.
    sources: HashMap<(usize, i32), Vec<(usize, i32)>>,
    /// The elements' fields something is connected to.
    driven: Vec<(usize, i32)>,
}

/// A field or output: the widget in [`Run::nodes`], the instance and the id.
pub(crate) type Pin = (usize, usize, i32);

/// What a [`Widget::run`] or [`Widget::step`] works its values out from.
pub(crate) struct Run<'a> {
    pub nodes: Vec<Node<'a>>,
    pub memory: &'a mut Memory,
    given: &'a Given<'a>,
    /// Outputs worked out already, and those being, as `None`: one that needs itself has
    /// nothing.
    pub known: HashMap<Pin, Option<Data>>,
}

impl<'a> Run<'a> {
    /// One of `widget` and those in it.
    pub(crate) fn of(widget: &'a Widget, given: &'a Given<'a>, memory: &'a mut Memory) -> Self {
        let mut run = Self {
            nodes: Vec::new(),
            memory,
            given,
            known: HashMap::new(),
        };
        run.add(widget, None);
        run
    }

    /// Adds `widget` and those in it, each before its own.
    fn add(&mut self, widget: &'a Widget, parent: Option<(usize, usize)>) -> usize {
        let mut sources: HashMap<_, Vec<_>> = HashMap::new();
        let mut driven = Vec::new();
        for c in &widget.properties {
            let (Some(source), Some(target)) = (c.source, c.target) else {
                continue;
            };
            let to = (target, c.target_id);
            let from: &mut Vec<_> = sources.entry(to).or_default();
            if from.is_empty() && widget.elements.contains_key(&target) {
                driven.push(to);
            }
            from.push((source, c.source_id));
        }
        let node = self.nodes.len();
        self.nodes.push(Node {
            widget,
            parent,
            inner: HashMap::new(),
            sources,
            driven,
        });
        for (&reference, inner) in &widget.inner {
            let at = self.add(inner, Some((node, reference)));
            self.nodes[node].inner.insert(reference, at);
        }
        node
    }

    /// What the field `id` of `instance` is given: by the last connection to it that
    /// gives something, an interface's default only where none other does.
    pub fn given(&mut self, (node, instance, id): Pin, depth: usize) -> Option<Data> {
        let sources = self.nodes[node].sources.get(&(instance, id))?.clone();
        let mut default = None;
        for (from, field) in sources.into_iter().rev() {
            let pin = (node, from, field);
            let interface = self.nodes[node].widget.interface.as_ref();
            let data = match interface.filter(|i| i.instance == from) {
                Some(interface) => {
                    if default.is_none() {
                        let own = interface.fields.iter().find(|f| f.0 == field);
                        default = own.and_then(|f| Data::of(f.1.as_ref()?));
                    }
                    self.passed(pin, depth + 1)
                }
                None => self.output(pin, depth + 1),
            };
            if data.is_some() {
                return data;
            }
        }
        default
    }

    /// What the widget's interface is given for its field, from around it.
    fn passed(&mut self, (node, _, id): Pin, depth: usize) -> Option<Data> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.nodes[node].parent {
            Some((around, reference)) => self.given((around, reference, id), depth),
            None => self.given.inputs.get(&id).cloned(),
        }
    }

    /// An entity's input: what it is given, else its own field.
    pub fn input(&mut self, (node, instance, id): Pin, depth: usize) -> Option<Data> {
        self.given((node, instance, id), depth).or_else(|| {
            let entity = self.nodes[node].widget.entities.get(&instance)?;
            entity.fields.get(&id).cloned()
        })
    }

    fn output(&mut self, pin: Pin, depth: usize) -> Option<Data> {
        if depth > MAX_DEPTH {
            return None;
        }
        if let Some(known) = self.known.get(&pin) {
            return known.clone();
        }
        self.known.insert(pin, None);
        let out = self.fresh(pin, depth);
        self.known.insert(pin, out.clone());
        out
    }

    /// What an element gives: a widget's own interface's field, a text's size, how many
    /// its list has.
    fn shown(&mut self, (node, instance, id): Pin, depth: usize) -> Option<Data> {
        if let Some(&inner) = self.nodes[node].inner.get(&instance) {
            let interface = self.nodes[inner].widget.interface.as_ref()?.instance;
            return self.given((inner, interface, id), depth);
        }
        let e = self.nodes[node].widget.elements.get(&instance)?;
        match &e.kind {
            Kind::Text(text) if id == hash("TextSize") => {
                let mut text = text.clone();
                for field in ["StringId", "Text"] {
                    if let Some(data) = self.given((node, instance, hash(field)), depth) {
                        put(&mut text, hash(field), data);
                    }
                }
                (self.given.size)(&text, e.width).map(Data::Vec2)
            }
            // How it is turned for the way ahead to be up, which the game works out.
            _ if e.type_name == "MapPoiDrawerElementData" && id == hash("Rotation") => {
                self.given.channels.get("minimap")?.get(&id).cloned()
            }
            _ if e.type_name == "ParticipantTrackerListElementData"
                && id == hash("TotalParticipantsCount") =>
            {
                Some(Data::Int(self.given.participants as i32))
            }
            _ => None,
        }
    }

    fn fresh(&mut self, (node, instance, id): Pin, depth: usize) -> Option<Data> {
        let Node { widget, inner, .. } = &self.nodes[node];
        let widget = *widget;
        if widget.elements.contains_key(&instance) || inner.contains_key(&instance) {
            return self.shown((node, instance, id), depth);
        }
        if let Some(values) = widget.values.get(&instance) {
            let named = values.iter().find(|v| hash(&v.name) == id)?;
            return match &named.value {
                NamedValue::Float(f) => Some(Data::Float(*f)),
                NamedValue::Color(c) => Some(Data::Vec3(c.default)),
                NamedValue::Texture(_) | NamedValue::Font(_) => None,
            };
        }
        if let Some(timeline) = widget.timelines.get(&instance) {
            let time = self.memory.time((node, instance), timeline)?;
            return timeline.output(id, time);
        }
        let entity = widget.entities.get(&instance)?;
        let out = |name| id == hash(name);
        match entity.logic.as_ref()? {
            Logic::Math(program) if out("Out") => {
                program.run(|field| self.input((node, instance, field), depth))
            }
            Logic::Conditional if out("Output") => {
                let condition = self.input((node, instance, hash("Condition")), depth);
                let name = match condition.as_ref().and_then(Data::bool) {
                    Some(true) => "ValueIfTrue",
                    _ => "ValueIfFalse",
                };
                self.input((node, instance, hash(name)), depth)
            }
            Logic::Textures(textures) if out("Output") => {
                let condition = self.input((node, instance, hash("Condition")), depth);
                let which = condition.and_then(|c| c.bool()).unwrap_or_default();
                textures[usize::from(which)].clone().map(Data::Texture)
            }
            Logic::Vec4 if out("Out") => {
                let mut v = [0.0; 4];
                for (x, name) in v.iter_mut().zip(["X", "Y", "Z", "W"]) {
                    *x = self.input((node, instance, hash(name)), depth)?.float()?;
                }
                Some(Data::Vec4(v))
            }
            Logic::Channel { name, .. } => self.given.channels.get(name)?.get(&id).cloned(),
            Logic::Not if out("Out") => {
                let given = self.input((node, instance, hash("In")), depth);
                Some(Data::Bool(!given?.bool()?))
            }
            Logic::And(count) if out("Out") => {
                let all = (1..=*count).all(|i| self.truth((node, instance), i, depth));
                Some(Data::Bool(all))
            }
            Logic::Or(count) if out("Out") => {
                let any = (1..=*count).any(|i| self.truth((node, instance), i, depth));
                Some(Data::Bool(any))
            }
            Logic::Select(inputs) if out("Out") || out("SelectedIndex") => {
                let select = match self.picked((node, instance)) {
                    Some(picked) => picked,
                    None => self
                        .input((node, instance, hash("InputSelect")), depth)?
                        .int()?,
                };
                if out("SelectedIndex") {
                    return Some(Data::Int(select));
                }
                let &(field, _) = inputs.get(usize::try_from(select).ok()?)?;
                self.given((node, instance, field), depth)
            }
            Logic::Cast { precision } => {
                let inputs = [
                    "BoolValue",
                    "IntValue",
                    "UintValue",
                    "FloatValue",
                    "StringValue",
                ];
                let connected = &self.nodes[node].sources;
                let from = inputs.map(hash).into_iter();
                let mut from = from.filter(|&f| connected.contains_key(&(instance, f)));
                let value = self.input((node, instance, from.next()?), depth)?;
                cast(value, id, *precision)
            }
            Logic::ScaleClamp if out("Out") => {
                let mut of = |name| self.input((node, instance, hash(name)), depth)?.float();
                let (value, low, high) = (of("In")?, of("InMin")?, of("InMax")?);
                let (from, to) = (of("OutMin")?, of("OutMax")?);
                let part = if low == high {
                    f32::from(u8::from(value >= low))
                } else {
                    ((value - low) / (high - low)).clamp(0.0, 1.0)
                };
                Some(Data::Float(from + (to - from) * part))
            }
            Logic::Changed if out("NewValue") => self.input((node, instance, hash("Value")), depth),
            Logic::Language(languages) if out("ActiveLanguageMatches") => Some(Data::Bool(
                languages.iter().any(|l| l == self.given.language),
            )),
            Logic::Localized {
                id,
                arguments,
                out: name,
            } if out(name) => {
                let id = self.input((node, instance, hash(id)), depth)?.text()?;
                let pattern = self.given.strings?.get(&id)?;
                let arguments = arguments.iter().map(|&a| {
                    let given = self.input((node, instance, a), depth).and_then(Data::text);
                    given.unwrap_or_default()
                });
                let arguments: Vec<String> = arguments.collect();
                Some(Data::Text(filled(&pattern, &arguments)))
            }
            Logic::Unit {
                unit,
                digits,
                precision,
            } => {
                let value = self.input((node, instance, hash("Value")), depth)?;
                let imperial = self.given.keys.get("useimperialunits");
                let imperial = imperial.and_then(Data::bool).unwrap_or(true);
                let as_written = (*digits, *precision);
                let (value, unit, whole) =
                    unit.write(&value, as_written, imperial, self.given.strings)?;
                match id {
                    _ if out("LocalizedText") => Some(Data::Text(whole)),
                    _ if out("LocalizedUnit") => Some(Data::Text(unit)),
                    _ if out("LocalizedValue") => Some(Data::Float(value)),
                    _ => None,
                }
            }
            Logic::Time(style) if out("LocalizedText") => {
                let seconds = self.input((node, instance, hash("Time")), depth)?.float()?;
                time(seconds, *style, self.given.strings?).map(Data::Text)
            }
            Logic::Key { name, default } if out("Value") => {
                let held = self.given.keys.get(name.as_str());
                held.or(default.as_ref()).cloned()
            }
            Logic::Constant(value) if out("Value") => Some(value.clone()),
            Logic::Color(color) if out("Vec3Out") => Some(Data::Vec3(*color)),
            Logic::Curve(curve) if out("Out") => {
                let x = self.input((node, instance, hash("In")), depth)?.float()?;
                Some(Data::Float(curve.at(x)))
            }
            Logic::Multiply if out("Out") => {
                let [a, b] = ["In1", "In2"]
                    .map(|name| self.input((node, instance, hash(name)), depth)?.transform());
                Some(Data::Transform(a?.then(&b?)))
            }
            logic => self.kept((node, instance, id), logic, depth),
        }
    }

    /// Whether the input `In` and `i` is given and true.
    fn truth(&mut self, (node, instance): (usize, usize), i: usize, depth: usize) -> bool {
        let given = self.input((node, instance, hash(&format!("In{i}"))), depth);
        given.and_then(|g| g.bool()).unwrap_or_default()
    }
}

/// `value` as the type of the output `id` of a `PropertyCastEntityData`, whose names aren't
/// known.
fn cast(value: Data, id: i32, precision: i32) -> Option<Data> {
    let number = value.float().or_else(|| match &value {
        Data::Text(text) => text.trim().parse().ok(),
        _ => None,
    });
    match id {
        936_870_923 => number.map(Data::Float),
        245_372_264 => value.int().or(number.map(|n| n as i32)).map(Data::Int),
        142_996_302 => Some(Data::Text(match (value, usize::try_from(precision)) {
            (Data::Text(text), _) => text,
            (Data::Float(x), Ok(precision)) => format!("{x:.0$}", precision.min(20)),
            (Data::Float(x), Err(_)) => x.to_string(),
            (Data::Int(i), _) => i.to_string(),
            (Data::Bool(b), _) => b.to_string(),
            _ => return None,
        })),
        _ => None,
    }
}

/// Where a text's field `field` is given `data`.
fn put(text: &mut Text, field: i32, data: Data) {
    let Some(given) = data.text() else { return };
    if field == hash("StringId") {
        text.id = Some(given);
    } else if field == hash("Text") {
        // Its own text shows only without an id.
        text.text = Some(given);
        text.id = None;
    }
}

impl Widget {
    /// Puts its elements, and those of the widgets in it, as its `file` has them `seconds`
    /// after its timelines all started, and on them what its logic makes of what it is
    /// `given`. A field nothing gives a value stays as it is, and no event is sent.
    pub fn run(&mut self, file: &Widget, given: &Given, seconds: f32) {
        let mut memory = Memory::at(file, seconds);
        self.show(file, given, &mut memory, None);
    }

    /// The same a frame later, `seconds` after the last, with what its entities keep in
    /// `memory`; a new one is a screen just come, which plays what starts by itself.
    pub fn step(&mut self, file: &Widget, given: &Given, memory: &mut Memory, seconds: f32) {
        self.show(file, given, memory, Some(seconds));
    }

    fn show(&mut self, file: &Widget, given: &Given, memory: &mut Memory, step: Option<f32>) {
        let mut run = Run::of(file, given, memory);
        if let Some(seconds) = step {
            run.step(seconds);
        }
        let mut sets = Vec::new();
        for node in 0..run.nodes.len() {
            let driven = std::mem::take(&mut run.nodes[node].driven);
            let of = |(element, field)| {
                let data = run.given((node, element, field), 0)?;
                Some((element, field, data))
            };
            sets.push(driven.into_iter().filter_map(of).collect());
        }
        self.play(file, memory, &mut 0);
        self.take(&mut sets.into_iter());
    }

    /// Puts its elements where the timelines that have played have them, its own and, in
    /// [`Run::add`]'s order from `node`, those of the widgets in it.
    fn play(&mut self, file: &Widget, memory: &Memory, node: &mut usize) {
        self.elements.clone_from(&file.elements);
        for (&i, timeline) in &file.timelines {
            if let Some(time) = memory.time((*node, i), timeline) {
                self.pose(i, time);
            }
        }
        *node += 1;
        for (reference, inner) in &mut self.inner {
            if let Some(file) = file.inner.get(reference) {
                inner.play(file, memory, node);
            }
        }
    }

    /// Sets what is next in `sets` on it, then on those in it, in [`Run::add`]'s order.
    fn take(&mut self, sets: &mut impl Iterator<Item = Vec<(usize, i32, Data)>>) {
        for (element, field, data) in sets.next().unwrap_or_default() {
            self.set(element, field, data);
        }
        for inner in self.inner.values_mut() {
            inner.take(sets);
        }
    }

    /// Sets an element's field, if it has it and it is one that shows.
    fn set(&mut self, element: usize, field: i32, data: Data) {
        let Some(e) = self.elements.get_mut(&element) else {
            return;
        };
        let is = |name| field == hash(name);
        let float = |to: &mut f32| *to = data.float().unwrap_or(*to);
        match &mut e.kind {
            _ if is("Visible") => e.visible = data.bool().unwrap_or(e.visible),
            _ if is("Alpha") => float(&mut e.alpha),
            _ if is("Width") => float(&mut e.width),
            _ if is("Height") => float(&mut e.height),
            _ if is("Color") => e.tint = data.vec3().unwrap_or(e.tint),
            _ if is("Transform") || is("BlueprintTransform") => {
                e.transform = data.transform().unwrap_or(e.transform);
            }
            Kind::Meter { value, .. } if is("MeterValue") => float(value),
            Kind::TiledTexture { parameter } if is("ShaderParameter") => {
                *parameter = data.vec4().unwrap_or(*parameter);
            }
            Kind::Texture { uv, .. } if is("UvRect") => *uv = data.vec4().unwrap_or(*uv),
            Kind::Texture { texture, .. } | Kind::Meter { texture, .. } if is("Texture") => {
                if let Data::Texture(given) = data {
                    *texture = Some(given);
                }
            }
            Kind::Text(text) => put(text, field, data),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rime::Library;
    use crate::store::Store;

    /// Heat's own, from the store `NFSH_STORE` points at: its map in its render target, as
    /// bright as the time of day has it, its border turned with the way ahead.
    #[test]
    fn the_minimap_goes_by_the_day_and_the_way_ahead() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(dir.as_ref()).unwrap();
        let mut library = Library::new(&store).unwrap();
        let file = library.tree("ui/hud/hud_minimap_widget").unwrap();
        let turn = turned(2, 1.0);
        let turning = BTreeMap::from([(hash("Rotation"), Data::Transform(turn))]);
        let channels = BTreeMap::from([("minimap".to_owned(), turning)]);
        for (day, wanted) in [(false, [1.0, 0.0, 0.0, 0.0]), (true, [2.0, 0.1, 0.0, 0.0])] {
            let given = Given {
                inputs: &BTreeMap::from([(hash("IsDay"), Data::Bool(day))]),
                keys: &BTreeMap::new(),
                channels: &channels,
                participants: 0,
                language: "",
                strings: None,
                size: &|_, _| None,
            };
            let mut widget = file.clone();
            widget.run(&file, &given, 0.0);
            let pois = &widget.inner[&2];
            let Kind::TiledTexture { parameter } = pois.inner[&14].elements[&2].kind else {
                panic!("no map");
            };
            assert_eq!(parameter, wanted);
            assert_eq!(pois.elements[&15].alpha, 0.8);
            assert_eq!(pois.elements[&18].transform, turn);
            let deeper = pois.elements[&17].transform;
            assert_eq!((deeper.right, deeper.trans), (turn.right, [0.0, 0.0, 25.0]));
        }
        let Some(Logic::Curve(radius)) = &file.inner[&2].inner[&14].entities[&5].logic else {
            panic!("no radius");
        };
        assert_eq!(
            [-1.0, 0.0, 80.0, 200.0].map(|v| radius.at(v)),
            [255.0, 255.0, 500.0, 500.0]
        );
        let between: Vec<_> = (0..=80).map(|v| radius.at(v as f32)).collect();
        assert!(between.windows(2).all(|w| w[0] < w[1]), "{between:?}");
    }

    fn step(code: OpCode, a: i32, b: usize, result: usize) -> Step {
        Step {
            code,
            a,
            b,
            result,
            call: None,
        }
    }

    fn call(name: &'static str, parameters: &[usize], result: usize) -> Step {
        Step {
            call: Some((name, parameters.to_vec())),
            ..step(OpCode::Func, hash(name), 0, result)
        }
    }

    #[test]
    fn each_type_has_its_own_registers() {
        // 5 + 20 if the input is 10 or more: bool 0 doesn't overwrite int 0.
        let steps = vec![
            step(OpCode::InputI, 7, 0, 0),
            step(OpCode::ConstI, 10, 0, 1),
            step(OpCode::GreaterEqI, 0, 1, 0),
            step(OpCode::ConstF, 20.0f32.to_bits() as i32, 0, 1),
            call("iff", &[0, 1, 2], 1),
            call("floati", &[0], 0),
            step(OpCode::AddF, 0, 1, 0),
            step(OpCode::Return, 4, 0, 0),
        ];
        let program = Program { steps };
        let run = |n| program.run(|id| (id == 7).then_some(Data::Int(n)));
        assert_eq!(run(9), Some(Data::Float(9.0)));
        assert_eq!(run(10), Some(Data::Float(30.0)));
        // Nothing given is 0.
        assert_eq!(program.run(|_| None), Some(Data::Float(0.0)));
    }

    #[test]
    fn a_turn_then_another_is_one_by_both() {
        // As the speedo's hand: 90 degrees less 30, clockwise where y is down.
        let angle = |a: f32| step(OpCode::ConstF, a.to_radians().to_bits() as i32, 0, 0);
        let steps = vec![
            angle(90.0),
            call("rotationz", &[0], 0),
            angle(-30.0),
            call("rotationz", &[0], 1),
            step(OpCode::MulT, 0, 1, 0),
            step(OpCode::Return, 64, 0, 0),
        ];
        let Some(Data::Transform(t)) = (Program { steps }).run(|_| None) else {
            panic!("no transform");
        };
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-6);
        let high = 0.75f32.sqrt();
        assert!(near(t.right, [0.5, high, 0.0]) && near(t.up, [-high, 0.5, 0.0]));
        // About x, y goes to z; about y, z goes to x.
        assert!(near(turned(0, 90f32.to_radians()).up, [0.0, 0.0, 1.0]));
        assert!(near(turned(1, 90f32.to_radians()).forward, [1.0, 0.0, 0.0]));
    }

    #[test]
    fn a_damaged_program_gives_nothing() {
        let run = |steps| Program { steps }.run(|_| None);
        assert_eq!(run(vec![]), None);
        assert_eq!(run(vec![step(OpCode::NotB, -1, 0, 0)]), None);
        assert_eq!(run(vec![step(OpCode::ConstI, 1, 0, REGISTERS)]), None);
        assert_eq!(run(vec![call("vec3", &[0], 0)]), None);
        assert_eq!(run(vec![step(OpCode::Return, 3, 0, 0)]), None);
        // A division by 0 isn't a crash.
        let divided = vec![step(OpCode::DivI, 0, 1, 0), step(OpCode::Return, 2, 0, 0)];
        assert_eq!(run(divided), Some(Data::Int(0)));
    }

    #[test]
    fn units_are_written_as_their_strings_say() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = crate::store::Store::open(dir.as_ref()).unwrap();
        let strings = Strings::read(&store, crate::text::ENGLISH).unwrap();
        let write = |unit: Unit, value: f32, precision, imperial| {
            let written = unit.write(
                &Data::Float(value),
                (1, precision),
                imperial,
                Some(&strings),
            );
            written.unwrap().2
        };
        assert_eq!(write(Unit::ShortDistance, 300.0, 0, false), "300 m");
        assert_eq!(write(Unit::ShortDistance, 91.44, 0, true), "100 yd");
        assert_eq!(write(Unit::LongDistance, 1250.0, 2, false), "1.25 km");
        assert_eq!(write(Unit::LongDistance, 1609.34, 2, true), "1.00 MILES");
        assert_eq!(write(Unit::Speed, 50.0, 2, false), "180.00 km/h");
        assert_eq!(write(Unit::Speed, 10.0, 2, true), "22.37 mph");
        assert_eq!(write(Unit::Percent, 42.0, 0, true), "42%");
        assert_eq!(write(Unit::Integer, 7.9, 0, true), "7");
        assert_eq!(write(Unit::Float, 7.25, 1, true), "7.2");
        let places = [1.0, 2.0, 3.0, 4.0, 11.0, 22.0];
        let places = places.map(|p| write(Unit::OrdinalRaw, p, 1, true).to_lowercase());
        assert_eq!(places, ["1st", "2nd", "3rd", "4th", "11th", "22nd"]);
        assert!(write(Unit::Ordinal, 1.0, 1, true).starts_with("1\\^"));
    }

    #[test]
    fn a_cast_gives_a_value_as_another_type() {
        let (float, int, text) = (936_870_923, 245_372_264, 142_996_302);
        assert_eq!(cast(Data::Bool(true), float, -5), Some(Data::Float(1.0)));
        assert_eq!(cast(Data::Bool(true), int, -5), Some(Data::Int(1)));
        assert_eq!(cast(Data::Float(2.9), int, -5), Some(Data::Int(2)));
        let written = |value, precision| cast(value, text, precision).unwrap().text().unwrap();
        assert_eq!(written(Data::Int(12), -5), "12");
        assert_eq!(written(Data::Float(1.25), 0), "1");
        assert_eq!(written(Data::Float(1.25), -5), "1.25");
        assert_eq!(cast(Data::Int(1), 5, 0), None);
    }

    #[test]
    fn a_pattern_takes_its_arguments_by_number() {
        let arguments = ["2".to_owned(), "3".to_owned()];
        assert_eq!(filled("LAP {0:s}/{1:s}", &arguments), "LAP 2/3");
        assert_eq!(filled("{1:s}{0:s}{2:s}", &arguments), "32");
        assert_eq!(filled("{x} {0:s", &arguments), "{x} {0:s");
    }
}
