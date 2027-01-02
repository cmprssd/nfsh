//! What the logic of Heat's screens keeps from a frame to the next (FORMATS "Rime logic"):
//! values that events set, compares, tweens, delays, gates and the timelines events start.
//! A [`Widget::step`] moves them all on, then carries events until none is left.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::ebx::name_hash;
use crate::level::Transform;
use crate::rime::Widget;
use crate::rime_logic::{Data, Logic, Pin, Run};
use crate::rime_timeline::{AutoPlay, EndRule, Keys, Timeline};

/// How many events a step carries at most: a loop of them ends there, not the game.
const MAX_EVENTS: usize = 1000;
/// How many times a step looks at what the events changed.
const MAX_ROUNDS: usize = 8;
/// How many events wait in a delay at most.
const MAX_WAITING: usize = 64;
/// The event a query that updates sends each step; its name isn't known.
const UPDATED: i32 = 836_224_534;
/// The one a maths sends once it has been worked out on `In`; nor is its.
const WORKED: i32 = -1_245_643_072;

/// What a screen's entities keep, by the widget's place in the tree and the instance.
#[derive(Debug, Clone, Default)]
pub struct Memory {
    kept: BTreeMap<(usize, usize), Kept>,
    begun: bool,
}

#[derive(Debug, Clone)]
enum Kept {
    /// A value, and what its `In` was given last.
    Value(Data, Option<Data>),
    /// What a cache took last, or a maths gave.
    Taken(Option<Data>),
    /// What was compared last, and how it came out.
    Compared([Option<Data>; 2], Option<Ordering>),
    Tween {
        /// Where it started from, and since when it runs.
        from: Data,
        running: Option<f32>,
        /// Where it stands; its `StartValue` before it ever ran.
        at: Option<Data>,
    },
    TwoWay {
        /// 0 to 1 of the way.
        at: f32,
        forward: bool,
        running: bool,
    },
    Delay {
        /// The time each event in it has left.
        waiting: Vec<f32>,
        spent: bool,
    },
    Gate {
        open: bool,
    },
    /// Which input an event picked, and what `InputSelect` was given then.
    Picked(i32, Option<Data>),
    Interpolator {
        from: Data,
        to: Data,
        /// Since when it goes there.
        running: Option<f32>,
        at: Data,
    },
    /// Which inputs have had their event, and whether all had.
    All(Vec<bool>, bool),
    Timeline(Play),
}

/// Where a timeline that has played is.
#[derive(Debug, Clone, Copy)]
struct Play {
    /// Seconds since it started.
    played: f32,
    running: bool,
}

/// An `EasingFunction`: its curve, and which ends of it are eased.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ease {
    curve: Curve,
    ends: Ends,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Curve {
    Power(i32),
    Sine,
    Exponential,
    Circular,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ends {
    In,
    Out,
    InOut,
}

impl Ease {
    /// The one of that member, `None` for a curve that isn't known.
    pub(crate) fn named(member: &str) -> Option<Self> {
        let name = member.strip_prefix("EasingFunction_")?;
        let (curve, ends) = if let Some(curve) = name.strip_suffix("EaseInOut") {
            (curve, Ends::InOut)
        } else if let Some(curve) = name.strip_suffix("EaseIn") {
            (curve, Ends::In)
        } else {
            (name.strip_suffix("EaseOut").unwrap_or(name), Ends::Out)
        };
        let curve = match curve {
            "Linear" => Curve::Power(1),
            "Quadratic" => Curve::Power(2),
            "Cubic" => Curve::Power(3),
            "Quartic" => Curve::Power(4),
            "Quintic" => Curve::Power(5),
            "Sine" => Curve::Sine,
            "Exponential" => Curve::Exponential,
            "Circular" => Curve::Circular,
            _ => return None,
        };
        Some(Self { curve, ends })
    }

    /// The one of an interpolator's `PropertyInterpolationType` and `Mode`.
    pub(crate) fn interpolation(kind: &str, mode: &str) -> Option<Self> {
        let curve = match kind.strip_prefix("PropertyInterpolationType_")? {
            "Linear" => Curve::Power(1),
            "Quad" => Curve::Power(2),
            "Expo" => Curve::Exponential,
            _ => return None,
        };
        let ends = match mode.strip_prefix("PropertyInterpolationMode_")? {
            "EaseIn" => Ends::In,
            "EaseOut" => Ends::Out,
            "EaseInOut" => Ends::InOut,
            _ => return None,
        };
        Some(Self { curve, ends })
    }

    /// How far along the value is when the time is `t`, both 0 to 1.
    fn at(self, t: f32) -> f32 {
        let eased = |t: f32| match self.curve {
            Curve::Power(n) => t.powi(n),
            Curve::Sine => 1.0 - (t * std::f32::consts::FRAC_PI_2).cos(),
            Curve::Exponential if t <= 0.0 => 0.0,
            Curve::Exponential => 2.0f32.powf(10.0 * (t - 1.0)),
            Curve::Circular => 1.0 - (1.0 - t * t).max(0.0).sqrt(),
        };
        match self.ends {
            Ends::In => eased(t),
            Ends::Out => 1.0 - eased(1.0 - t),
            Ends::InOut if t < 0.5 => eased(2.0 * t) / 2.0,
            Ends::InOut => 1.0 - eased(2.0 - 2.0 * t) / 2.0,
        }
    }
}

fn hash(name: &str) -> i32 {
    name_hash(name) as i32
}

fn lerp(from: &Data, to: &Data, by: f32) -> Option<Data> {
    let between = |a: f32, b: f32| a + (b - a) * by;
    Some(match (from, to) {
        (Data::Vec3(a), Data::Vec3(b)) => Data::Vec3(std::array::from_fn(|i| between(a[i], b[i]))),
        (Data::Transform(a), Data::Transform(b)) => {
            let row = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| between(a[i], b[i]));
            Data::Transform(Transform {
                right: row(a.right, b.right),
                up: row(a.up, b.up),
                forward: row(a.forward, b.forward),
                trans: row(a.trans, b.trans),
            })
        }
        _ => Data::Float(between(from.float()?, to.float()?)),
    })
}

/// How `a` stands to `b`, a bool as greater than false; `None` where they can't be told.
fn order(a: &Option<Data>, b: &Option<Data>) -> Option<Ordering> {
    match (a, b) {
        // A text not set is an empty one.
        (Some(Data::Text(_)) | None, Some(Data::Text(_)) | None) => {
            let text = |d: &Option<Data>| d.clone().and_then(Data::text).unwrap_or_default();
            Some(text(a).cmp(&text(b)))
        }
        (Some(Data::Int(a)), Some(Data::Int(b))) => Some(a.cmp(b)),
        _ => a.as_ref()?.float()?.partial_cmp(&b.as_ref()?.float()?),
    }
}

/// Whether two values are one: a whole number may come as a decimal one.
fn same(a: &Option<Data>, b: &Option<Data>) -> bool {
    a == b || (a.is_some() && b.is_some() && order(a, b) == Some(Ordering::Equal))
}

impl Memory {
    /// That of `widget` with its timelines `seconds` in: all of the screen's own, as if
    /// started together; of those in it, the ones that play by themselves. Nothing else
    /// has happened.
    pub(crate) fn at(widget: &Widget, seconds: f32) -> Self {
        fn add(m: &mut Memory, widget: &Widget, node: &mut usize, seconds: f32) {
            let own = *node;
            *node += 1;
            for (&i, t) in &widget.timelines {
                if own == 0 || t.auto_play == AutoPlay::Play {
                    let play = Play {
                        played: seconds,
                        running: true,
                    };
                    m.kept.insert((own, i), Kept::Timeline(play));
                }
            }
            for inner in widget.inner.values() {
                add(m, inner, node, seconds);
            }
        }
        let mut memory = Self::default();
        add(&mut memory, widget, &mut 0, seconds);
        memory
    }

    /// Where on it the timeline `of` is, `None` for one that hasn't played.
    pub(crate) fn time(&self, of: (usize, usize), timeline: &Timeline) -> Option<f32> {
        match self.kept.get(&of)? {
            Kept::Timeline(play) => Some(timeline.time(play.played)),
            _ => None,
        }
    }
}

impl Run<'_> {
    /// What an entity that keeps something gives on `pin`, its first value if it hasn't
    /// kept any.
    pub(crate) fn kept(&mut self, pin: Pin, logic: &Logic, depth: usize) -> Option<Data> {
        let (node, instance, id) = pin;
        let kept = self.memory.kept.get(&(node, instance)).cloned();
        match logic {
            Logic::Value { out, .. } if id == hash(out) => match kept {
                Some(Kept::Value(value, _)) => Some(value),
                _ => self.first(node, instance),
            },
            Logic::Cache { .. } if id == hash("OutValue") => match kept {
                Some(Kept::Taken(value)) => value,
                _ => None,
            },
            Logic::MathOnEvent(_) if id == hash("Out") => match kept {
                Some(Kept::Taken(value)) => value,
                _ => None,
            },
            Logic::Looping(_) if id == hash("Value") => match kept {
                Some(Kept::Value(value, _)) => Some(value),
                _ => self.input((node, instance, hash("DefaultValue")), depth),
            },
            Logic::Interpolator(_) if id == hash("Out") => match kept {
                Some(Kept::Interpolator { at, .. }) => Some(at),
                // Without a step, where it ends.
                _ => self.input((node, instance, hash("In")), depth),
            },
            Logic::Tween { .. } if id == hash("CurrentValue") => match kept {
                Some(Kept::Tween { at: Some(at), .. }) => Some(at),
                _ => self.input((node, instance, hash("StartValue")), depth),
            },
            Logic::TwoWay { ease, .. } if id == hash("CurrentValue") => {
                let at = match kept {
                    Some(Kept::TwoWay { at, .. }) => at,
                    _ => 0.0,
                };
                let from = self.input((node, instance, hash("StartValue")), depth)?;
                let to = self.input((node, instance, hash("EndValue")), depth)?;
                lerp(&from, &to, ease.at(at))
            }
            _ => None,
        }
    }

    /// The input an event had a hub or a select pick last.
    pub(crate) fn picked(&self, at: (usize, usize)) -> Option<i32> {
        match self.memory.kept.get(&at)? {
            Kept::Picked(input, _) => Some(*input),
            _ => None,
        }
    }

    /// What a value is before anything sets it.
    fn first(&self, node: usize, instance: usize) -> Option<Data> {
        let fields = &self.nodes[node].widget.entities.get(&instance)?.fields;
        let of = |name| fields.get(&hash(name)).cloned();
        of("DefaultValue").or_else(|| of("DefaultString"))
    }

    fn own(&mut self, (node, instance): (usize, usize), name: &str) -> Option<Data> {
        self.input((node, instance, hash(name)), 0)
    }

    fn seconds(&mut self, at: (usize, usize), name: &str) -> f32 {
        let seconds = self.own(at, name).and_then(|d| d.float());
        seconds.unwrap_or_default().max(0.0)
    }

    fn logic(&self, (node, instance): (usize, usize)) -> Option<Logic> {
        let entity = self.nodes[node].widget.entities.get(&instance)?;
        entity.logic.clone()
    }

    /// Moves what is kept `seconds` on, then carries the events that makes.
    pub(crate) fn step(&mut self, seconds: f32) {
        let mut events = Vec::new();
        if self.memory.begun {
            self.advance(seconds, &mut events);
        } else {
            self.begin(&mut events);
        }
        self.updated(&mut events);
        self.known.clear();
        let mut carried = 0;
        for _ in 0..MAX_ROUNDS {
            self.watch(&mut events);
            if events.is_empty() {
                break;
            }
            while !events.is_empty() {
                for pin in std::mem::take(&mut events) {
                    carried += 1;
                    if carried > MAX_EVENTS {
                        return self.known.clear();
                    }
                    self.carry(pin, &mut events);
                }
            }
        }
    }

    /// Sends what each query that updates does every step.
    fn updated(&self, events: &mut Vec<Pin>) {
        for (node, n) in self.nodes.iter().enumerate() {
            for (&i, entity) in &n.widget.entities {
                if let Some(Logic::Channel { updates: true, .. }) = entity.logic {
                    events.push((node, i, UPDATED));
                }
            }
        }
    }

    /// Sets up what each entity keeps, and starts what starts by itself.
    fn begin(&mut self, events: &mut Vec<Pin>) {
        self.memory.begun = true;
        for node in 0..self.nodes.len() {
            let widget = self.nodes[node].widget;
            for (&i, timeline) in &widget.timelines {
                let running = match timeline.auto_play {
                    AutoPlay::Play => true,
                    AutoPlay::InitConnectedProperties => false,
                    AutoPlay::None | AutoPlay::Pause => continue,
                };
                let played = 0.0;
                let kept = Kept::Timeline(Play { played, running });
                self.memory.kept.insert((node, i), kept);
                if running {
                    events.push((node, i, hash("OnStarted")));
                }
            }
            for (&i, entity) in &widget.entities {
                let at = (node, i);
                let kept = match &entity.logic {
                    Some(Logic::Value { .. }) => match self.first(node, i) {
                        Some(first) => Kept::Value(first, None),
                        None => continue,
                    },
                    Some(Logic::Gate { open, .. }) => Kept::Gate { open: *open },
                    // Its own, as what it is connected to changes it.
                    Some(Logic::Changed) => Kept::Taken(entity.fields.get(&hash("Value")).cloned()),
                    Some(Logic::Interpolator(_)) => {
                        let Some(at) = self.own(at, "DefaultValue") else {
                            continue;
                        };
                        Kept::Interpolator {
                            from: at.clone(),
                            to: at.clone(),
                            running: None,
                            at,
                        }
                    }
                    Some(Logic::Cache { on_create: true }) => Kept::Taken(self.own(at, "InValue")),
                    Some(Logic::Tween { auto: true, .. } | Logic::TwoWay { auto: true, .. }) => {
                        self.take(at, hash("Start"), events);
                        continue;
                    }
                    Some(Logic::Delay { auto: true, .. }) => {
                        self.take(at, hash("In"), events);
                        continue;
                    }
                    _ => continue,
                };
                self.memory.kept.insert(at, kept);
            }
        }
    }

    fn advance(&mut self, seconds: f32, events: &mut Vec<Pin>) {
        if seconds <= 0.0 {
            return;
        }
        let all: Vec<_> = self.memory.kept.keys().copied().collect();
        for at in all {
            let Some(mut kept) = self.memory.kept.get(&at).cloned() else {
                continue;
            };
            let mut out = |name| events.push((at.0, at.1, hash(name)));
            match (&mut kept, self.logic(at)) {
                (
                    Kept::Tween {
                        from,
                        running: running @ Some(_),
                        at: value,
                    },
                    Some(Logic::Tween { ease, .. }),
                ) => {
                    let passed = running.unwrap_or_default() + seconds;
                    let (length, to) = (self.seconds(at, "Duration"), self.own(at, "TargetValue"));
                    let Some(to) = to else { continue };
                    if passed < length {
                        *running = Some(passed);
                        *value = lerp(from, &to, ease.at(passed / length));
                    } else {
                        *running = None;
                        *value = Some(to);
                        out("Finished");
                    }
                }
                (
                    Kept::Interpolator {
                        from,
                        to,
                        running: running @ Some(_),
                        at: value,
                    },
                    Some(Logic::Interpolator(ease)),
                ) => {
                    let passed = running.unwrap_or_default() + seconds;
                    let length = self.seconds(at, "Duration");
                    if passed < length {
                        *running = Some(passed);
                        let between = lerp(from, to, ease.at(passed / length));
                        *value = between.unwrap_or_else(|| to.clone());
                    } else {
                        *running = None;
                        *value = to.clone();
                        out("OnInterpolationDone");
                    }
                }
                (
                    Kept::TwoWay {
                        at: part,
                        forward,
                        running: running @ true,
                    },
                    _,
                ) => {
                    let length = self.seconds(at, "Duration");
                    let by = if length > 0.0 { seconds / length } else { 1.0 };
                    *part = (*part + if *forward { by } else { -by }).clamp(0.0, 1.0);
                    if *part == if *forward { 1.0 } else { 0.0 } {
                        *running = false;
                        out(if *forward {
                            "ReachedEnd"
                        } else {
                            "ReachedStart"
                        });
                    }
                }
                (Kept::Delay { waiting, .. }, _) => {
                    waiting.iter_mut().for_each(|left| *left -= seconds);
                    for _ in waiting.iter().filter(|&&left| left <= 0.0) {
                        out("Out");
                    }
                    waiting.retain(|&left| left > 0.0);
                }
                (Kept::Timeline(play), _) if play.running => {
                    let Some(timeline) = self.nodes[at.0].widget.timelines.get(&at.1) else {
                        continue;
                    };
                    let from = play.played;
                    play.played += seconds;
                    for (instance, event) in timeline.fired(from, play.played) {
                        match instance {
                            // On the element its group drives.
                            Some(element) => self.take((at.0, element), event, events),
                            None => events.push((at.0, at.1, event)),
                        }
                    }
                    if timeline.ended(play.played) {
                        play.running = false;
                        if timeline.end_rule != EndRule::PauseNoEvents {
                            events.push((at.0, at.1, hash("OnFinished")));
                        }
                    }
                }
                _ => continue,
            }
            self.memory.kept.insert(at, kept);
        }
    }

    /// Takes the values given to what keeps them, and sends what the compares make of what
    /// changed.
    fn watch(&mut self, events: &mut Vec<Pin>) {
        for node in 0..self.nodes.len() {
            let widget = self.nodes[node].widget;
            for (&i, entity) in &widget.entities {
                let at = (node, i);
                match entity.logic {
                    Some(Logic::Value { .. }) => {
                        let given = self.given((node, i, hash("In")), 0);
                        let Some(Kept::Value(value, last)) = self.memory.kept.get_mut(&at) else {
                            continue;
                        };
                        if let Some(now) = &given
                            && *last != given
                        {
                            value.clone_from(now);
                            *last = given;
                            self.known.clear();
                        }
                    }
                    Some(Logic::Changed) => {
                        let now = self.own(at, "Value");
                        let last = self.memory.kept.get(&at);
                        if !matches!(last, Some(Kept::Taken(last)) if same(last, &now)) {
                            self.memory.kept.insert(at, Kept::Taken(now));
                            events.push((node, i, hash("ValueChanged")));
                        }
                    }
                    Some(Logic::Interpolator(_)) => {
                        let Some(now) = self.own(at, "In") else {
                            continue;
                        };
                        if let Some(Kept::Interpolator {
                            from,
                            to,
                            running,
                            at: value,
                        }) = self.memory.kept.get_mut(&at)
                            && *to != now
                        {
                            from.clone_from(value);
                            *to = now;
                            *running = Some(0.0);
                        }
                    }
                    // What it is given anew goes before what an event picked.
                    Some(Logic::Select(_)) => {
                        let Some(Kept::Picked(_, last)) = self.memory.kept.get(&at).cloned() else {
                            continue;
                        };
                        if self.given((node, i, hash("InputSelect")), 0) != last {
                            self.memory.kept.remove(&at);
                            self.known.clear();
                        }
                    }
                    Some(Logic::Compare {
                        on_change,
                        on_start,
                        always,
                        ..
                    }) => {
                        let before = match self.memory.kept.get(&at) {
                            Some(Kept::Compared(inputs, came)) => Some((inputs.clone(), *came)),
                            _ => None,
                        };
                        let (inputs, came) = self.compare(at);
                        let send = match &before {
                            None => on_start,
                            Some((last, _)) if *last == inputs => false,
                            Some((_, last)) => on_change && (always || *last != came),
                        };
                        if send {
                            self.compared(at, came, events);
                        }
                        self.memory.kept.insert(at, Kept::Compared(inputs, came));
                    }
                    _ => {}
                }
            }
        }
    }

    fn compare(&mut self, at: (usize, usize)) -> ([Option<Data>; 2], Option<Ordering>) {
        let inputs = match self.logic(at) {
            Some(Logic::Compare { bool: true, .. }) => {
                [self.own(at, "Bool"), Some(Data::Bool(false))]
            }
            _ => [self.own(at, "A"), self.own(at, "B")],
        };
        let came = order(&inputs[0], &inputs[1]);
        (inputs, came)
    }

    fn compared(&self, (node, i): (usize, usize), came: Option<Ordering>, events: &mut Vec<Pin>) {
        let bool = matches!(
            self.logic((node, i)),
            Some(Logic::Compare { bool: true, .. })
        );
        let names: &[&str] = match came {
            Some(Ordering::Greater) if bool => &["OnTrue"],
            _ if bool => &["OnFalse"],
            Some(Ordering::Less) => &["A<B", "A<=B", "A!=B"],
            Some(Ordering::Equal) => &["A=B", "A<=B", "A>=B"],
            Some(Ordering::Greater) => &["A>B", "A>=B", "A!=B"],
            None => &[],
        };
        events.extend(names.iter().map(|name| (node, i, hash(name))));
    }

    /// Brings the event sent on `pin` to what it is connected to, in the file's order, into
    /// the widgets there and out to the one around.
    fn carry(&mut self, (node, source, id): Pin, events: &mut Vec<Pin>) {
        let widget = self.nodes[node].widget;
        let sent = widget.events.iter();
        for c in sent.filter(|c| c.source == Some(source) && c.source_id == id) {
            let Some(target) = c.target else { continue };
            if widget
                .interface
                .as_ref()
                .is_some_and(|i| i.instance == target)
            {
                if let Some((around, reference)) = self.nodes[node].parent {
                    events.push((around, reference, c.target_id));
                }
            } else {
                self.take((node, target), c.target_id, events);
            }
        }
    }

    /// Has an entity, or a widget in this one, take the event `id`.
    fn take(&mut self, at: (usize, usize), id: i32, events: &mut Vec<Pin>) {
        let (node, instance) = at;
        if let Some(&inner) = self.nodes[node].inner.get(&instance) {
            if let Some(interface) = &self.nodes[inner].widget.interface {
                events.push((inner, interface.instance, id));
            }
            return;
        }
        let is = |name: &str| id == hash(name);
        let mut out = |name| events.push((node, instance, hash(name)));
        let kept = self.memory.kept.get(&at).cloned();
        if let Some(timeline) = self.nodes[node].widget.timelines.get(&instance) {
            let mut play = match kept {
                Some(Kept::Timeline(play)) => play,
                _ => Play {
                    played: 0.0,
                    running: false,
                },
            };
            if is("Play") || is("Start") {
                if timeline.reset_on_start || timeline.ended(play.played) {
                    play.played = 0.0;
                }
                play.running = true;
                out("OnStarted");
            } else if is("Stop") || is("Pause") {
                // One that hasn't played stays as it is.
                if !play.running {
                    return;
                }
                play.running = false;
                if is("Stop") {
                    out("OnStopped");
                }
            } else if is("GoToStart") {
                play.played = 0.0;
            } else if is("GoToEnd") {
                play.played = timeline.length();
            } else {
                return;
            }
            self.memory.kept.insert(at, Kept::Timeline(play));
            return self.known.clear();
        }
        let Some(logic) = self.logic(at) else { return };
        let kept = match logic.clone() {
            Logic::Value { step, .. } => {
                let Some(Kept::Value(value, last)) = kept else {
                    return;
                };
                let value = match value {
                    Data::Bool(_) if is("SetTrue") => Data::Bool(true),
                    Data::Bool(_) if is("SetFalse") => Data::Bool(false),
                    Data::Bool(b) if is("Toggle") => Data::Bool(!b),
                    Data::Int(n) if is("Increment") => Data::Int(n.saturating_add(step as i32)),
                    Data::Int(n) if is("Decrement") => Data::Int(n.saturating_sub(step as i32)),
                    Data::Float(x) if is("Increment") => Data::Float(x + step),
                    Data::Float(x) if is("Decrement") => Data::Float(x - step),
                    _ => return,
                };
                Kept::Value(value, last)
            }
            Logic::Cache { .. } if is("Load") => {
                let value = self.own(at, "InValue");
                if !matches!(&kept, Some(Kept::Taken(last)) if *last == value) {
                    out("OnValueChanged");
                }
                Kept::Taken(value)
            }
            Logic::MathOnEvent(program) if is("In") => {
                events.push((node, instance, WORKED));
                Kept::Taken(program.run(|field| self.input((node, instance, field), 0)))
            }
            Logic::Compare { .. } if is("In") => {
                let (inputs, came) = self.compare(at);
                self.compared(at, came, events);
                Kept::Compared(inputs, came)
            }
            Logic::Tween { reset, .. } => {
                let start = self.own(at, "StartValue");
                if is("Start") {
                    let stands = match kept {
                        Some(Kept::Tween { at, .. }) if !reset => at,
                        _ => None,
                    };
                    let Some(from) = stands.or(start) else { return };
                    out("Started");
                    Kept::Tween {
                        at: Some(from.clone()),
                        from,
                        running: Some(0.0),
                    }
                } else if is("Reset") {
                    self.memory.kept.remove(&at);
                    return self.known.clear();
                } else {
                    return;
                }
            }
            Logic::TwoWay { .. } => {
                let (mut part, mut forward, mut running) = match kept {
                    Some(Kept::TwoWay {
                        at,
                        forward,
                        running,
                    }) => (at, forward, running),
                    _ => (0.0, true, false),
                };
                let before = forward;
                if is("Start") {
                    running = true;
                    out("Started");
                } else if is("Stop") {
                    running = false;
                } else if is("GoToStart") {
                    (part, forward) = (0.0, true);
                } else if is("GoToEnd") {
                    (part, forward) = (1.0, false);
                } else if is("SetDirectionForward") {
                    forward = true;
                } else if is("SetDirectionBackward") {
                    forward = false;
                } else if is("ToggleDirection") {
                    forward = !forward;
                } else {
                    return;
                }
                if forward != before {
                    out("ChangedDirection");
                }
                Kept::TwoWay {
                    at: part,
                    forward,
                    running,
                }
            }
            Logic::Delay { once, single, .. } => {
                let (mut waiting, mut spent) = match kept {
                    Some(Kept::Delay { waiting, spent }) => (waiting, spent),
                    _ => (Vec::new(), false),
                };
                let restart = is("Restart");
                if restart || is("Reset") {
                    waiting.clear();
                    spent = false;
                } else if !is("In") {
                    return;
                }
                let room = if single { 1 } else { MAX_WAITING };
                if !is("Reset") && !(once && spent) && waiting.len() < room {
                    waiting.push(self.seconds(at, "Delay"));
                    spent = true;
                }
                Kept::Delay { waiting, spent }
            }
            Logic::Gate { closes, open } => {
                let mut open = match kept {
                    Some(Kept::Gate { open }) => open,
                    _ => open,
                };
                if is("In") && open {
                    out("Out");
                    open = !closes;
                } else if is("Open") {
                    open = true;
                    out("OnOpen");
                } else if is("Close") {
                    open = false;
                } else {
                    return;
                }
                Kept::Gate { open }
            }
            Logic::Select(inputs) => {
                let Some(picked) = inputs.iter().position(|&(_, event)| event == id) else {
                    return;
                };
                out("OnSelected");
                let given = self.given((node, instance, hash("InputSelect")), 0);
                Kept::Picked(picked as i32, given)
            }
            Logic::Looping(step) => {
                if is("Reset") {
                    self.memory.kept.remove(&at);
                    return self.known.clear();
                }
                let by = match () {
                    _ if is("Increment") => step,
                    _ if is("Decrement") => step.saturating_neg(),
                    _ => return,
                };
                let now = self.kept((node, instance, hash("Value")), &logic, 0);
                let mut int = |name| self.own(at, name).and_then(|d| d.int()).unwrap_or_default();
                let (low, high) = (int("MinValue"), int("MaxValue"));
                let to = now.and_then(|d| d.int()).unwrap_or_default();
                let to = match to.saturating_add(by) {
                    to if to > high => low,
                    to if to < low => high,
                    to => to,
                };
                Kept::Value(Data::Int(to), None)
            }
            Logic::EventAnd(count) => {
                let (mut had, sent) = match kept {
                    Some(Kept::All(had, sent)) => (had, sent),
                    _ => (vec![false; count], false),
                };
                if is("Reset") {
                    Kept::All(vec![false; count], false)
                } else {
                    let input = (1..=count).find(|i| is(&format!("In{i}")));
                    let Some(input) = input else { return };
                    had[input - 1] = true;
                    let all = had.iter().all(|&h| h);
                    if all && !sent {
                        out("Out");
                    }
                    Kept::All(had, all)
                }
            }
            Logic::Splitter if is("Impulse") => return out("OnImpulse"),
            _ => return,
        };
        self.memory.kept.insert(at, kept);
        self.known.clear();
    }
}

impl Timeline {
    /// How long it plays from its start to its end.
    fn length(&self) -> f32 {
        let length = (self.end - self.start) / self.rate;
        if length.is_finite() {
            length.max(0.0)
        } else {
            0.0
        }
    }

    /// Whether it stops by itself that long after it started.
    fn ended(&self, played: f32) -> bool {
        !matches!(self.end_rule, EndRule::Loop | EndRule::Infinite) && played >= self.length()
    }

    /// The events its tracks have from `from` up to `to` seconds after it started, each
    /// with the instance it is for, or none for an output of its own; an event at its end
    /// comes as it ends.
    fn fired(&self, from: f32, to: f32) -> Vec<(Option<usize>, i32)> {
        let length = self.length();
        let mut fired = Vec::new();
        for track in self.tracks.iter().filter(|t| !t.disabled) {
            let Keys::Event { times, .. } = &track.keys else {
                continue;
            };
            for time in times {
                let at = (time - self.start) / self.rate;
                // How often it has come before `now`.
                let rounds = |now: f32| match self.end_rule {
                    EndRule::Loop if length > 0.0 => ((now - at) / length).ceil().max(0.0),
                    _ => f32::from(u8::from(now > at)),
                };
                let due = rounds(to) > rounds(from)
                    || at == length && from < at && self.ended(to) && to == at;
                if due {
                    fired.push(match track.element {
                        Some(element) => (Some(element), track.field),
                        None => (None, track.pin),
                    });
                }
            }
        }
        fired
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rime::{Connection, Kind, Library};
    use crate::rime_logic::Given;
    use crate::store::Store;

    #[test]
    fn easings_go_from_0_to_1_by_their_own_way() {
        let at = |name: &str, t| {
            Ease::named(&format!("EasingFunction_{name}"))
                .unwrap()
                .at(t)
        };
        for name in [
            "Linear",
            "QuadraticEaseInOut",
            "SineEaseOut",
            "ExponentialEaseIn",
        ] {
            assert!(
                at(name, 0.0).abs() < 1e-3 && (at(name, 1.0) - 1.0).abs() < 1e-3,
                "{name}"
            );
        }
        assert_eq!(at("Linear", 0.25), 0.25);
        assert_eq!(at("QuadraticEaseIn", 0.5), 0.25);
        assert_eq!(at("QuadraticEaseOut", 0.5), 0.75);
        assert_eq!(at("QuadraticEaseInOut", 0.25), 0.125);
        assert!(Ease::named("EasingFunction_Wobbly").is_none());
    }

    /// Plays `name`, one of Heat's own widgets, from the store `NFSH_STORE` points at.
    struct Played {
        file: Widget,
        widget: Widget,
        memory: Memory,
        inputs: BTreeMap<i32, Data>,
        keys: BTreeMap<String, Data>,
        channels: BTreeMap<String, BTreeMap<i32, Data>>,
    }

    impl Played {
        fn new(name: &str) -> Option<Self> {
            let Some(dir) = std::env::var_os("NFSH_STORE") else {
                eprintln!("NFSH_STORE not set; skipped");
                return None;
            };
            let store = Store::open(dir.as_ref()).unwrap();
            let file = Library::new(&store).unwrap().tree(name).unwrap();
            Some(Self {
                widget: file.clone(),
                file,
                memory: Memory::default(),
                inputs: BTreeMap::new(),
                keys: BTreeMap::new(),
                channels: BTreeMap::new(),
            })
        }

        fn step(&mut self, seconds: f32) {
            let given = Given {
                inputs: &self.inputs,
                keys: &self.keys,
                channels: &self.channels,
                participants: 1,
                language: "LanguageFormat_English",
                strings: None,
                size: &|_, _| None,
            };
            (self.widget).step(&self.file, &given, &mut self.memory, seconds);
        }

        fn alpha(&self, element: usize) -> f32 {
            self.widget.elements[&element].alpha
        }
    }

    /// Its tick fades in in 0.1 s as it is completed (tween 16); its glow pulses up to 0.5
    /// and back in 0.25 s each (two-way tween 17), 0.2 s after it comes (delay 15) and again
    /// as it is completed (compare 13).
    #[test]
    fn an_objective_pulses_as_it_comes_and_as_it_is_done() {
        let Some(mut w) = Played::new("ui/hud/objectivelist/commonobjectivewidget") else {
            return;
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a} is not {b}");
        let (tick, glow) = (8, 11);
        w.inputs.insert(hash("IsCompleted"), Data::Bool(false));
        w.step(0.0);
        w.step(0.15);
        near(w.alpha(glow), 0.0);
        // The delay ends; what it starts moves from the next step on.
        w.step(0.1);
        near(w.alpha(glow), 0.0);
        w.step(0.125);
        near(w.alpha(glow), 0.25);
        w.step(0.125);
        near(w.alpha(glow), 0.5);
        w.step(0.125);
        near(w.alpha(glow), 0.25);
        w.step(0.125);
        near(w.alpha(glow), 0.0);
        w.step(1.0);
        near(w.alpha(glow), 0.0);
        near(w.alpha(tick), 0.0);

        w.inputs.insert(hash("IsCompleted"), Data::Bool(true));
        w.step(0.016);
        w.step(0.05);
        near(w.alpha(tick), 0.5);
        near(w.alpha(glow), 0.1);
        // Paused, nothing moves.
        w.step(0.0);
        near(w.alpha(tick), 0.5);
        w.step(0.05);
        w.step(1.0);
        near(w.alpha(tick), 1.0);
    }

    /// The final lap's text blinks by a timeline its compare starts, from its start.
    #[test]
    fn the_final_laps_timeline_starts_with_it() {
        let Some(mut w) = Played::new("ui/hud/hud_sprintrace") else {
            return;
        };
        let (lap, timeline) = (11, (0, 46));
        let time = |w: &Played| w.memory.time(timeline, &w.file.timelines[&46]);
        // What the game holds for its context keys, as their defaults.
        let give = |w: &mut Played, lap: i32| {
            for e in w.file.entities.values_mut() {
                if let Some(Logic::Key { name, default }) = &mut e.logic {
                    match name.as_str() {
                        "currentlap" => *default = Some(Data::Int(lap)),
                        "totallaps" => *default = Some(Data::Int(3)),
                        _ => {}
                    }
                }
            }
        };
        w.inputs.insert(hash("CircuitRaceActive"), Data::Bool(true));
        give(&mut w, 1);
        w.step(0.0);
        w.step(10.0);
        assert_eq!((time(&w), w.alpha(lap)), (None, 1.0));
        give(&mut w, 3);
        w.step(0.016);
        assert_eq!(time(&w), Some(0.0));
        w.step(1.0);
        assert_eq!(time(&w), Some(1.0));
        let Some(Data::Float(alpha)) = w.file.timelines[&46].output(1_532_123_215, 1.0) else {
            panic!("no alpha");
        };
        assert_eq!(w.alpha(lap), alpha);
        // It loops in 3 s.
        w.step(2.5);
        assert_eq!(time(&w), Some(0.5));
    }

    /// Heat's speedometer, from what its vehicle query and channel hold.
    #[test]
    fn the_speedo_shows_a_speed_an_rpm_and_a_gear() {
        let Some(mut w) = Played::new("ui/hud/instruments/hud_instruments_speedo") else {
            return;
        };
        let give = |w: &mut Played, values: &[(i32, Data)]| {
            let query = w.channels.entry("vehiclequery".to_owned()).or_default();
            query.extend(values.iter().cloned());
        };
        let text = |w: &Played, element: usize| {
            let Kind::Text(text) = &w.widget.elements[&element].kind else {
                panic!("{element}");
            };
            text.text.clone().unwrap_or_default()
        };
        let meter = |w: &Played, element: usize| match w.widget.elements[&element].kind {
            Kind::Meter { value, .. } => value,
            _ => panic!("{element}"),
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a} is not {b}");
        let digits = |w: &Played| match &w.widget.elements[&15].kind {
            Kind::Texture { texture, .. } => texture.clone().unwrap().name,
            _ => panic!(),
        };
        let (speed, rpm, gear) = (hash("Speed"), hash("Rpm"), hash("Gear"));
        // Where the red zone starts.
        let red = -1_460_795_241;
        give(
            &mut w,
            &[
                (speed, Data::Float(30.0)),
                (rpm, Data::Float(5000.0)),
                (red, Data::Float(8000.0)),
                (gear, Data::Int(4)),
            ],
        );
        w.step(0.0);
        assert_eq!((text(&w, 11), text(&w, 12)), ("67".into(), "3".into()));
        near(meter(&w, 4), 0.5);
        near(meter(&w, 5), 0.2);
        // Half way, the hand stands straight up.
        near(w.widget.elements[&17].transform.right[0], 1.0);
        assert!(digits(&w).ends_with("tach-digits-mph"), "{}", digits(&w));

        w.keys
            .insert("useimperialunits".to_owned(), Data::Bool(false));
        give(
            &mut w,
            &[
                (speed, Data::Float(50.5)),
                (rpm, Data::Float(0.0)),
                (gear, Data::Int(0)),
            ],
        );
        w.step(0.016);
        assert_eq!((text(&w, 11), text(&w, 12)), ("181".into(), "R".into()));
        assert!(digits(&w).ends_with("tach-digits-kmh"), "{}", digits(&w));
        // Resting it points down to the left.
        let right = w.widget.elements[&17].transform.right;
        near(right[0], 2.35f32.cos());
        near(right[1], -(2.35f32.sin()));
    }

    /// The instruments lean back by the logic prefab `hud_transforms`, 0.66 radians at 89 m/s;
    /// the scales of the timeline that plays as the engine starts aren't among its parts.
    #[test]
    fn the_instruments_lean_back_with_the_speed() {
        let Some(mut w) = Played::new("ui/hud/instruments/hud_instruments") else {
            return;
        };
        let (speed, engine) = (hash("Speed"), hash("IsEngineOn"));
        let mut at = |metres: f32, on: bool, seconds: f32| {
            let query = w.channels.entry("vehiclequery".to_owned()).or_default();
            query.insert(speed, Data::Float(metres));
            query.insert(engine, Data::Bool(on));
            w.step(seconds);
            let speedo = w.widget.elements.values().find(|e| {
                matches!(&e.kind, Kind::Widget { blueprint: Some(b), .. }
                    if b.name.ends_with("hud_instruments_speedo"))
            });
            let t = speedo.unwrap().transform;
            (t.right[0], t.up)
        };
        at(0.0, false, 0.0);
        let near = |(x, up): (f32, [f32; 3]), angle: f32| {
            let wanted = [0.0, angle.cos(), -angle.sin()];
            let off = (0..3)
                .map(|i| (up[i] - wanted[i]).abs())
                .fold(0.0, f32::max);
            assert!(
                (x - 1.0).abs() < 1e-3 && off < 1e-3,
                "{x} {up:?} {wanted:?}"
            );
        };
        near(at(0.0, true, 0.016), 0.0);
        near(at(44.5, true, 0.016), 0.33);
        near(at(200.0, true, 0.016), 0.66);
    }

    /// The nitrous' maths work on the event the query sends each step.
    #[test]
    fn the_nitrous_burns_down_as_it_is_used() {
        let Some(mut w) = Played::new("ui/hud/instruments/hud_instruments_speedo") else {
            return;
        };
        let give = |w: &mut Played, burning: bool, left: f32| {
            let query = w.channels.entry("vehiclequery".to_owned()).or_default();
            query.insert(2_082_409_702, Data::Bool(burning));
            // Of two tanks, as one that isn't full shows empty by itself.
            query.insert(1_646_670_602, Data::Int(2));
            query.insert(1_482_975_134, Data::Int(1));
            query.insert(hash("Nos"), Data::Float(left));
        };
        // The tank's meter, and whether its burning glow shows.
        let shown = |w: &Played| {
            let nos = &w.widget.inner[&22];
            let Kind::Meter { value, .. } = nos.elements[&2].kind else {
                panic!();
            };
            (value, nos.elements[&2].visible)
        };
        give(&mut w, false, 0.75);
        w.step(0.0);
        assert_eq!(shown(&w), (0.75, false));
        give(&mut w, true, 0.5);
        w.step(0.016);
        assert_eq!(shown(&w), (0.5, true));
        give(&mut w, false, 0.25);
        w.step(0.016);
        assert_eq!(shown(&w), (0.25, false));
    }

    /// The heat meter's bar slides to the heat's part of its height in 0.2 s, and its glow
    /// to what an event selects in 0.6 s.
    #[test]
    fn the_heat_meter_slides_to_its_heat() {
        let Some(mut w) = Played::new("ui/hud/hud_heatmeter") else {
            return;
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-3, "{a} is not {b}");
        // The heat, how far in its level, and how much that level takes.
        w.inputs.insert(hash("HeatLevel"), Data::Int(2));
        w.inputs.insert(1_391_146_229, Data::Int(50));
        w.inputs.insert(-581_520_046, Data::Int(100));
        w.step(0.0);
        let Kind::Text(text) = &w.widget.elements[&5].kind else {
            panic!();
        };
        assert_eq!(text.text.as_deref(), Some("2"));
        w.step(0.1);
        let half_way = w.widget.elements[&8].height;
        w.step(0.1);
        let full = w.widget.elements[&8].height;
        assert!(full > 1.0);
        near(half_way, full / 2.0);
        w.step(1.0);
        let before = w.alpha(7);
        // Select1, as its timeline starts.
        w.file.events.push(Connection {
            source: Some(25),
            source_id: hash("Out"),
            target: Some(49),
            target_id: hash("Select1"),
        });
        let Some(Logic::Delay { auto, .. }) = &mut w.file.entities.get_mut(&25).unwrap().logic
        else {
            panic!();
        };
        *auto = true;
        w.memory = Memory::default();
        w.step(0.0);
        w.step(0.6);
        w.step(0.3);
        let between = w.alpha(7);
        w.step(0.3);
        let after = w.alpha(7);
        assert_ne!(before, after);
        near(between, (before + after) / 2.0);
    }

    /// The cop's health is a bar 92 wide, which takes a second to follow.
    #[test]
    fn a_cops_health_bar_follows_it() {
        let Some(mut w) = Played::new("ui/hud/cartags/hud_aicopcartag_rendertarget") else {
            return;
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-3, "{a} is not {b}");
        w.inputs.insert(hash("Health"), Data::Float(1.0));
        w.step(0.0);
        near(w.widget.elements[&5].width, 92.0);
        w.inputs.insert(hash("Health"), Data::Float(0.5));
        w.step(0.016);
        w.step(0.5);
        near(w.widget.elements[&5].width, 69.0);
        w.step(0.5);
        near(w.widget.elements[&5].width, 46.0);
    }

    /// The garage's notice opens from a tenth of its width, and closes to `Hide`'s, both
    /// inputs by their own names.
    #[test]
    fn a_select_takes_its_inputs_by_their_names() {
        let Some(mut w) = Played::new("ui/hud/hud_entergarageareablocked") else {
            return;
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-3, "{a} is not {b}");
        let wide = |w: &Played| w.widget.elements[&1].transform.right[0];
        w.step(0.0);
        near(wide(&w), 0.1);
        w.step(0.15);
        near(wide(&w), 0.55);
        w.step(0.15);
        near(wide(&w), 1.0);
        let Some(Logic::Select(inputs)) = &w.file.entities[&15].logic else {
            panic!();
        };
        let names = [hash("Show"), hash("Hide")];
        assert_eq!(*inputs, names.map(|n| (n, n)));
    }

    /// One made of a compare says so when its value isn't its own, then when it changes.
    #[test]
    fn a_change_is_told_once() {
        let Some(mut w) = Played::new("ui/hud/objectivelist/commonobjectivewidget") else {
            return;
        };
        let changed = w.file.entities.get_mut(&13).unwrap();
        changed.logic = Some(Logic::Changed);
        changed.fields = [(hash("Value"), Data::Int(0))].into();
        let mut told = |value: i32| {
            w.file.entities.get_mut(&13).unwrap().fields =
                [(hash("Value"), Data::Int(value))].into();
            let given = Given {
                inputs: &w.inputs,
                keys: &w.keys,
                channels: &w.channels,
                participants: 1,
                language: "LanguageFormat_English",
                strings: None,
                size: &|_, _| None,
            };
            let mut run = Run::of(&w.file, &given, &mut w.memory);
            let mut events = Vec::new();
            if !run.memory.begun {
                run.begin(&mut events);
                events.clear();
            }
            run.watch(&mut events);
            events.contains(&(0, 13, hash("ValueChanged")))
        };
        assert_eq!([0, 3, 3, 4].map(&mut told), [false, true, false, true]);
    }

    /// Two entities of Heat's screens made into others, events wired to them.
    #[test]
    fn counts_go_round_and_an_and_gate_waits_for_all() {
        let Some(mut w) = Played::new("ui/hud/objectivelist/commonobjectivewidget") else {
            return;
        };
        let fields = [("DefaultValue", -1), ("MinValue", 0), ("MaxValue", 2)];
        let looping = w.file.entities.get_mut(&13).unwrap();
        looping.logic = Some(Logic::Looping(1));
        looping.fields = fields.map(|(n, v)| (hash(n), Data::Int(v))).into();
        w.file.entities.get_mut(&16).unwrap().logic = Some(Logic::EventAnd(2));
        w.step(0.0);
        let given = Given {
            inputs: &w.inputs,
            keys: &w.keys,
            channels: &w.channels,
            participants: 1,
            language: "LanguageFormat_English",
            strings: None,
            size: &|_, _| None,
        };
        let mut run = Run::of(&w.file, &given, &mut w.memory);
        let mut value = |event: &str| {
            run.take((0, 13), hash(event), &mut Vec::new());
            let value = run.kept((0, 13, hash("Value")), &Logic::Looping(1), 0);
            value.unwrap().int().unwrap()
        };
        let all = [
            "Increment",
            "Increment",
            "Increment",
            "Increment",
            "Decrement",
            "Reset",
        ];
        assert_eq!(all.map(&mut value), [0, 1, 2, 0, 2, -1]);
        let mut sent = |event: &str| {
            let mut events = Vec::new();
            run.take((0, 16), hash(event), &mut events);
            events.len()
        };
        let all = ["In1", "In1", "In2", "In1", "Reset", "In2", "In1"];
        assert_eq!(all.map(&mut sent), [0, 0, 1, 0, 0, 0, 1]);
    }

    /// Gates, and a loop of events, on a widget of no more than those.
    #[test]
    fn a_gate_holds_events_and_a_loop_of_them_ends() {
        let Some(mut w) = Played::new("ui/hud/objectivelist/commonobjectivewidget") else {
            return;
        };
        let gate = Logic::Gate {
            open: false,
            closes: true,
        };
        w.file.entities.get_mut(&13).unwrap().logic = Some(gate);
        let wire = |from, sent: &str, to, taken: &str| Connection {
            source: Some(from),
            source_id: hash(sent),
            target: Some(to),
            target_id: hash(taken),
        };
        // The delay goes through the gate to the tick's tween, once it is opened.
        w.file.events = vec![wire(15, "Out", 13, "In"), wire(13, "Out", 16, "Start")];
        w.step(0.0);
        w.step(0.3);
        w.step(1.0);
        assert_eq!(w.alpha(8), 0.0);
        w.memory = Memory::default();
        w.file.events.insert(0, wire(15, "Out", 13, "Open"));
        w.step(0.0);
        w.step(0.3);
        w.step(1.0);
        assert_eq!(w.alpha(8), 1.0);
        let gate = w.memory.kept.get(&(0, 13));
        assert!(matches!(gate, Some(Kept::Gate { open: false })), "{gate:?}");

        w.memory = Memory::default();
        w.file.events = vec![wire(15, "Out", 13, "Open"), wire(13, "OnOpen", 13, "Open")];
        w.step(0.0);
        w.step(0.3);
    }
}
