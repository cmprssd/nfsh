//! Driving one car in `nfsh view --drive`: a rigid body on four tyres, driven by its
//! tuned powertrain (engine, gears, brakes, drag), gripping and sliding as its tyres'
//! tuning says, riding on its springs and dampers over the scene's surfaces and kept
//! out of its walls, and a camera that follows it. Its parts are placed with it, its wheels turning as
//! it rolls and its front ones as it steers. With `--cop`, police cars chase it on
//! the same physics ([`crate::pursuit`]), more of them as the heat climbs (Heat's
//! escalation tables, [`frostbite::heat::Escalation`]).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use frostbite::carshaders;
use frostbite::cop_radio;
use frostbite::damage::{self, Blow, Graph};
use frostbite::fitting::{Bought, Kit};
use frostbite::heat::Escalation;
use frostbite::level::{Meets, Streamer, Transform};
use frostbite::mesh::Meshes;
use frostbite::nitrous::Nitrous;
use frostbite::powertrain::{LB_FT, MPH};
use frostbite::roads::Roads;
use frostbite::store::Store;
use frostbite::vehicle::{self, Handling, Part, Wheel};
use nfsh_render::Camera;
use nfsh_render::cull::{self, Bounds};
use nfsh_render::scene::{self, Instance, Scene, Shading};

use crate::fleet::Fleet;
use crate::props::{Fallen, Prop};
use crate::pursuit::{self, Phase, Pursuit};
use crate::radio::{self, Call};
use crate::sirens::SirenCue;
use frostbite::cop_radio::Place;
use frostbite::places::{self, Places};

/// Gravity, m/s².
pub const G: f32 = 9.81;
/// Air density at sea level, kg/m³.
pub const AIR: f32 = 1.225;
/// The tyres' rolling resistance, of the car's weight (decided by Claude: a road tyre's; the tuning's `RollingResistanceScalarVSpeed` scales a base
/// not yet found).
pub const ROLLING: f32 = 0.015;
/// A burst tyre's wheel on its rim against the asphalt, as Heat's material grid relates
/// the wheels' rim material and the asphalt ([`frostbite::rim::Rim::read`], FORMATS
/// "Burst tyres"; a store test checks these against it): its grip along and across, of
/// a tyre's, and its drag (`MinDrag` 9 to `MaxDrag` 12 from 0 to 15 degrees of slip)
/// read as hundredths of its load (decided by Claude: the units
/// aren't in the data).
pub const RIM_GRIP: [f32; 2] = [0.2, 0.3];
pub const RIM_DRAG: [[f32; 2]; 2] = [[9.0, 0.0], [12.0, 15.0]];
/// How long a burst tyre takes to reinflate, seconds (decided by Claude: Heat's tyres reinflate, its reinflatable-tyres items cutting the time by
/// 0.4 and 0.8, but the base time isn't in the data read).
pub const REINFLATE: f32 = 15.0;
/// How much of a tyre's sidewall (its outside's radius less its rim's) a burst wheel
/// sinks by, the rest the flattened rubber under the rim (decided by Claude: Heat's data gives the rim's and the tyre's sizes, not a flat tyre's shape).
pub const FLAT_SAG: f32 = 0.8;

/// How far each of a car's corners sinks when its tyre is burst, metres, front left,
/// front right, rear left, rear right: [`FLAT_SAG`] of the sidewall of the wheel there
/// (none where a wheel's rim isn't known).
pub fn flats(wheels: &[Wheel]) -> [f32; 4] {
    let mut out = [0.0f32; 4];
    for w in wheels {
        let side = w.radius - w.rim;
        if w.rim > 0.0 && side.is_finite() && side > 0.0 {
            let k = corner(w);
            out[k] = out[k].max(FLAT_SAG * side);
        }
    }
    out
}

/// A burst tyre's drag at slip angle `angle` degrees, of its load: [`RIM_DRAG`]'s
/// straight line, held at its ends.
pub fn rim_drag(angle: f32) -> f32 {
    let [[d0, a0], [d1, a1]] = RIM_DRAG;
    let t = ((angle.abs() - a0) / (a1 - a0)).clamp(0.0, 1.0);
    (d0 + (d1 - d0) * t) / 100.0
}

/// Below this speed, in m/s, the car counts as stopped: the brake held then selects
/// reverse, and the throttle first gear.
pub const STOPPED: f32 = 0.5;
/// The speed at which the steering's reach is halved, in m/s: less lock at speed.
pub const STEER_HALVED_AT: f32 = 15.0;
/// How fast the wheels turn to where the keys hold them, in degrees per second.
pub const STEER_RATE: f32 = 120.0;
/// How far up a surface may be from the car and still be driven onto, in metres: a
/// kerb, not a bridge overhead.
pub const STEP: f32 = 0.6;

/// What the driver holds: the pedals from 0 (released) to 1 (floored) and the
/// steering from -1 (full left) to 1 (full right). Keys give the ends, a gamepad
/// anything between.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Input {
    pub throttle: f32,
    pub brake: f32,
    pub steer: f32,
    /// Whether the nitrous is held.
    pub nitrous: bool,
}

impl Input {
    /// The keys held: full throttle, brake or lock.
    pub fn keys(throttle: bool, brake: bool, left: bool, right: bool) -> Self {
        let f = |b: bool| f32::from(u8::from(b));
        Input {
            throttle: f(throttle),
            brake: f(brake),
            steer: f(right) - f(left),
            nitrous: false,
        }
    }

    /// The keys and a gamepad together: each pedal as far as either presses it, the
    /// steering both added and kept within the lock. Values out of range, or not
    /// numbers, are brought into it.
    pub fn with(self, other: Input) -> Self {
        let pedal = |a: f32, b: f32| clamp(a.max(b), 0.0, 1.0);
        Input {
            throttle: pedal(self.throttle, other.throttle),
            brake: pedal(self.brake, other.brake),
            steer: clamp(self.steer + other.steer, -1.0, 1.0),
            nitrous: self.nitrous || other.nitrous,
        }
    }
}

/// `x` within `lo..=hi`, a NaN as 0 (a misbehaving device must not stop the car).
fn clamp(x: f32, lo: f32, hi: f32) -> f32 {
    if x.is_nan() { 0.0 } else { x.clamp(lo, hi) }
}

/// How far a stick or trigger must move before it counts, of its full travel: a worn
/// stick at rest rarely reads 0 (decided by Claude).
pub const DEAD_ZONE: f32 = 0.12;

/// A gamepad's state as [`Input`]: the left stick across steers, the right trigger is
/// the throttle and the left one the brake, each with [`DEAD_ZONE`] cut off its rest
/// and the rest of its travel scaled back to the full range. `stick_x` is -1..1
/// (right positive), the triggers 0..1.
pub fn pad(stick_x: f32, right_trigger: f32, left_trigger: f32) -> Input {
    let live = |x: f32| {
        let x = clamp(x, -1.0, 1.0);
        (x.abs() - DEAD_ZONE).max(0.0) / (1.0 - DEAD_ZONE) * x.signum()
    };
    Input {
        throttle: live(right_trigger).max(0.0),
        brake: live(left_trigger).max(0.0),
        steer: live(stick_x),
        nitrous: false,
    }
}

/// How far around the car's start its surfaces are gathered, in metres along x and z.
pub const REACH: f32 = 1000.0;

/// Where a [`Driving::step`] spent its time, each part summed over its [`TICK`]s.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StepTimes {
    /// The [`TICK`]s it took.
    pub ticks: u32,
    /// The zones' streaming and a new surface taken.
    pub stream: Duration,
    /// A race's countdown, gates and the events met.
    pub events: Duration,
    /// The player's car: its step, walls and springs.
    pub player: Duration,
    pub parked: Duration,
    pub traffic: Duration,
    pub cops: Duration,
    pub rivals: Duration,
    /// Fallen props and the camera's shake.
    pub fallen: Duration,
    /// Every car's drawn place set.
    pub settle: Duration,
}

impl StepTimes {
    /// `4 ticks: stream 0.10, events 0.00, player 0.30, ...` in ms.
    pub fn line(&self) -> String {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        format!(
            "{} ticks: stream {:.2}, events {:.2}, player {:.2}, parked {:.2}, traffic {:.2}, cops {:.2}, rivals {:.2}, fallen {:.2}, settle {:.2} ms",
            self.ticks,
            ms(self.stream),
            ms(self.events),
            ms(self.player),
            ms(self.parked),
            ms(self.traffic),
            ms(self.cops),
            ms(self.rivals),
            ms(self.fallen),
            ms(self.settle),
        )
    }
}

/// The time since `clock`, which is set to now.
fn lap(clock: &mut Instant) -> Duration {
    let now = Instant::now();
    now - std::mem::replace(clock, now)
}

/// The car driven in the scene: its state and handling, the surfaces it drives on,
/// its parts and wheels, and its instances in the scene.
pub struct Driving {
    /// The model driven (`car_nissan_gtr_2017`), as its engine sound is named.
    pub name: String,
    pub car: Car,
    pub handling: Handling,
    /// The parts bought for it, in its handling.
    pub bought: Bought,
    /// Shared with the cop, which drives on the same ground.
    pub surface: Arc<Surface>,
    /// What brings the zones ahead into `surface` and drops those behind
    /// ([`Driving::stream`]); none, it stays as gathered.
    pub streaming: Option<crate::streaming::Streaming>,
    pub parts: Vec<Part>,
    pub wheels: Vec<Wheel>,
    /// Each wheel's turn about its axle, in radians.
    pub spin: Vec<f32>,
    /// How far above the surface the car's origin stands, in metres.
    pub ride: f32,
    /// What the walls see of it.
    pub body: Body,
    /// The body's and each placed part's instance, with its box in its own space.
    pub pieces: Vec<Piece>,
    /// Where the car is: its transform on the surface, raised by its ride height.
    pub world: Transform,
    /// Degrees the chase camera is swung round the car, as [`Car::chase`] takes.
    pub orbit: f32,
    /// Seconds of frame time not yet stepped: less than a [`TICK`].
    pub lag: f32,
    /// What the last [`Driving::step`] spent its time on.
    pub timed: StepTimes,
    /// Seconds its light bar has been flashing ([`bar`]); none while it is dark: a cop
    /// not chasing, or any other car.
    pub lights: Option<f32>,
    /// The race being driven, timed each tick; none for a free drive.
    pub race: Option<crate::race::Run>,
    /// The police cars chasing this one, if any (`--cop`).
    pub cops: Option<Box<Cops>>,
    /// The race's rivals, on the grid's other slots ([`Driving::add_rivals`]).
    pub rivals: Vec<crate::race::Rival>,
    /// Heat's pacing of the rivals by how far they are from the player; none without
    /// rivals, or with no pacing read (they go all out).
    pub pacer: Option<crate::race::Pacer>,
    /// The career a race finished or a pursuit ended pays into, if one is kept.
    pub career: Option<crate::career::Career>,
    /// The chase camera's shake on a burst tyre ([`Driving::chase`]): the driven car's
    /// alone, none for any other or with no shake read.
    pub shake: Option<crate::shake::Shake>,
    /// Heat's parked cars near the start, shoved by what hits them
    /// ([`Driving::add_parked`]); none for any other car, or with none read.
    pub parked: Option<crate::parked::Parked>,
    /// Heat's traffic on the roads near the start ([`Driving::add_traffic`]), as `parked`.
    pub traffic: Option<crate::traffic::Traffic>,
    /// What its car, the cops and the rivals broke, where they fell.
    pub fallen: Fallen,
    /// The races a free drive meets ([`Driving::add_events`]); none for any other car, or
    /// a drive started in a race.
    pub events: Option<Box<crate::events::Events>>,
    /// The garage of the safehouse it is in, with its career, nothing moving meanwhile
    /// ([`Driving::enter_safehouse`]); none on the road.
    pub garage: Option<Box<crate::garage::Garage>>,
    /// The main or the pause menu over the frame, nothing moving meanwhile
    /// ([`crate::menu`]).
    pub menu: Option<crate::menu::Menu>,
    /// The minimap and the full map, nothing moving while it is open ([`crate::map`]);
    /// none without Heat's roads.
    pub map: Option<Box<crate::map::Map>>,
    /// Its voice-over label's `NameHash` (`vehicle::Car::voice`), which the cops'
    /// radio names its make by; 0 for none.
    pub voice: u32,
    /// The car picked in a safehouse, on its way or driven in the first one's place.
    pub swap: Swap,
}

/// A car driven in the place of the one the drive started with
/// ([`Driving::leave_safehouse`]), read and drawn on the streaming thread
/// ([`crate::streaming::Streaming::car`]).
#[derive(Debug, Default)]
pub struct Swap {
    /// What draws the car's pieces, a part of its own; none: the scene's.
    pub drawn_as: Option<u32>,
    /// The scene's instances of the car the drive started with, out of sight from now on.
    pub hidden: Vec<(usize, Bounds)>,
    /// The model on its way: the car is held until it comes.
    pub coming: Option<String>,
    /// Its engine's sound and exhaust customisation, for the speaker to take.
    pub sound: Option<(frostbite::audio::EngineSound, [f32; 4])>,
}

/// The police cars chasing the driven car, each driven by [`pursuit::chase`], and the
/// one pursuit they share. Every car a pursuit may need is placed in the scene at its
/// start (the scene is fixed once drawn); those not yet chasing are parked out of
/// sight, [`PARKED_DEPTH`] below the world, and join behind the player as the heat
/// climbs Heat's escalation table.
pub struct Cops {
    /// The cars, the first [`Cops::chasing`] of them chasing; each with its vehicle tag.
    pub cars: Vec<(String, Driving)>,
    pub chasing: usize,
    pub pursuit: Pursuit,
    /// Which cops chase at which heat score; without it, the first car alone chases.
    pub escalation: Option<Escalation>,
    /// Whether the night table is read, else the day's.
    pub night: bool,
    /// Each car's health and contact with the player, as the cars are ordered.
    pub wear: Vec<Wear>,
    /// The damage the player's blows do to a cop, by Heat's police damage graph; none
    /// read, the cops aren't worn.
    pub damage: Option<Graph>,
    /// Seconds before the escalation sends anyone after a takedown.
    pub held_back: f32,
    /// Seconds of chase since the last wave (or the start).
    pub wave_clock: f32,
    /// The cars the last wave added to those the level sends: a wave brings the chase
    /// back up to the level's cars and its `NumberOfWaveCops` more.
    pub wave_extra: usize,
    /// Each car's own number, kept through the reordering a takedown does, so its
    /// siren stays its own (`siren_cues`); filled in when first asked for.
    pub ids: Vec<usize>,
    /// The roadblocks raised ahead of the player ([`Driving::add_roadblocks`]).
    pub roadblocks: Option<Box<crate::roadblock::Roadblocks>>,
    /// The helicopter, placed when a level sends it ([`crate::heli`]).
    pub helicopter: Option<Box<crate::heli::Helicopter>>,
    /// The pursuit's moments called in on the radio and not yet taken
    /// ([`Cops::take_calls`]).
    pub calls: Vec<Call>,
    /// Seconds since the last of the cops' side calls (a collision, a car lost
    /// behind), which keep [`CHATTER_GAP`] apart.
    pub quiet: f32,
    /// Heat's districts and locations, which the calls name where the player is
    /// ([`Cops::place`]); none read, no place is named.
    pub places: Option<Box<Places>>,
    /// The player's car as the last tick met it.
    pub player: Option<Car>,
    /// The player's car's voice-over label's `NameHash` ([`Driving::voice`]), its make
    /// as the radio names it; 0 for none.
    pub vehicle: u32,
}

/// One police car's wear: its health left and full, and its contact with the player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wear {
    pub health: f32,
    /// Its health profile's health, back to which it joins (infinite: never wrecked).
    pub full: f32,
    /// Seconds since the player's last blow that counted.
    pub since_hit: f32,
    /// Whether it touched the player last tick: a hit counts once per contact
    /// (decided by Claude: Heat's prefab has no cooldown of its own).
    pub touching: bool,
    /// Whether it has called its health low ([`LOW_HEALTH`]), once while it chases.
    pub low_said: bool,
    /// Whether it has called itself lost behind, until it is back within half of
    /// [`pursuit::RANGE`].
    pub lost: bool,
}

impl Wear {
    /// A car joining with `full` health.
    pub fn full(full: f32) -> Self {
        Self {
            health: full,
            full,
            since_hit: f32::INFINITY,
            touching: false,
            low_said: false,
            lost: false,
        }
    }
}

impl Default for Wear {
    fn default() -> Self {
        Self::full(f32::INFINITY)
    }
}

/// Seconds after a takedown before the escalation sends another (the wrecked car
/// itself, repaired, may be the one): decided by Claude: Heat's
/// reinforcement logic sends one when fewer chase than the table wants, its delay
/// not in the data.
pub const REJOIN_TIME: f32 = 10.0;
/// The least damage a blow must do to count (the cops' health profiles'
/// `MinimumGameplayDamageToCount`).
pub const LEAST_DAMAGE: f32 = 1.0;
/// The cops' side calls on the radio, decided by Claude (Heat's
/// timings aren't in its data): a collision is called in at this closing speed or
/// more, m/s (18 km/h); a side call keeps this many seconds from the last; a cop calls
/// its health low below this share of its full health.
pub const CALL_CLOSING: f32 = 5.0;
pub const CHATTER_GAP: f32 = 6.0;
pub const LOW_HEALTH: f32 = 0.3;

/// The collision a cop calls in for the blow it takes from the player: hit head on,
/// on its side, rammed by the player, or ramming the player; none for a glancing one.
pub fn collision_call(kind: Blow) -> Option<&'static str> {
    match kind {
        Blow::FrontSmash => Some(radio::HEAD_ON),
        Blow::SideSlam => Some(radio::SIDE),
        Blow::TBoneVictim | Blow::RearEndVictim => Some(radio::RAMMED),
        Blow::TBoneInstigator | Blow::RearEndInstigator => Some(radio::RAMMING),
        _ => None,
    }
}
/// The cosine of the angle within which a contact is on a car's front or rear,
/// else its side.
const END_ON: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// The kind of blow `car` takes from `other`, the contact's normal `n` pointing
/// from `car` to `other`: by which of each one's ends or sides meet.
pub fn blow(car: &Car, other: &Car, n: [f32; 2]) -> Blow {
    #[derive(PartialEq)]
    enum Face {
        Front,
        Rear,
        Side,
    }
    let face = |c: &Car, toward: [f32; 2]| {
        let (f, _) = c.axes();
        let along = dot([f[0], f[2]], toward);
        if along > END_ON {
            Face::Front
        } else if along < -END_ON {
            Face::Rear
        } else {
            Face::Side
        }
    };
    match (face(car, n), face(other, [-n[0], -n[1]])) {
        (Face::Rear, Face::Front) => Blow::RearEndVictim,
        (Face::Front, Face::Rear) => Blow::RearEndInstigator,
        (Face::Front, Face::Front) => Blow::FrontSmash,
        (Face::Side, Face::Front) => Blow::TBoneVictim,
        (Face::Front, Face::Side) => Blow::TBoneInstigator,
        (Face::Side, Face::Side) => Blow::SideSlam,
        _ => Blow::General,
    }
}

/// How far below the world, metres, the cars not yet chasing are kept.
pub const PARKED_DEPTH: f32 = 10_000.0;
/// How much further behind each cop joining at once starts than the one before, metres.
pub const COP_SPACING: f32 = 10.0;
/// The vehicle tag of the car chasing when Heat's escalation can't be read.
pub const FIRST_TAG: &str = "cop_crownvic_night_vehicletag";

/// Every police car a pursuit may need, by vehicle tag, in the order the levels bring
/// them in: each level's cars and its wave's, those past the ones placed for the
/// levels before; [`FIRST_TAG`] alone without the escalation.
pub fn pool(escalation: Option<&Escalation>, night: bool) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    if let Some(e) = escalation {
        for &t in &e.thresholds {
            let mut cars = e.cars(t, night);
            cars.extend(e.wave_cars(t, night));
            for (k, tag) in cars.iter().enumerate() {
                if k >= tags.len() {
                    tags.push(tag.to_string());
                }
            }
        }
    }
    if tags.is_empty() {
        tags.push(FIRST_TAG.to_string());
    }
    tags
}

/// The car a cop's vehicle `tag` drives as, its folder and model, by the tag's name
/// (Heat's ebx don't tie a tag to a car): the Charger for `cop_dodgecharger_*` and the
/// killswitch cops (`killswitchvehicletag_*`, a trait whose car isn't named; decided by
/// Claude), the Corvette for `cop_corvette_*`, else the Crown Vic.
pub fn cop_model(tag: &str) -> (&'static str, &'static str) {
    let tag = tag.to_ascii_lowercase();
    if tag.starts_with("cop_dodgecharger") || tag.starts_with("killswitchvehicletag") {
        vehicle::COP_CHARGER
    } else if tag.starts_with("cop_corvette") {
        vehicle::COP_CORVETTE
    } else {
        (vehicle::COP_CAR, vehicle::COP_CAR)
    }
}

/// The police car `car` (of `model`) in the livery it wears by day or by `night`, on
/// the paint under it ([`vehicle::police_livery`]); as it is when it has none.
fn liveried(store: &Store, mut car: vehicle::Car, model: &str, night: bool) -> vehicle::Car {
    match vehicle::police_livery(store, model, night) {
        Some(l) => {
            car.paint = l.paint.or(car.paint);
            car.livery = Some(l.diffuse);
        }
        None => eprintln!("pursuit: {model} has no livery"),
    }
    car
}

/// How far from the driven car, metres, the cop's blows sound half as loud.
pub const BLOW_HALF_AT: f32 = 10.0;

/// How far behind the driven car the cop starts, metres.
pub const COP_BEHIND: f32 = 30.0;

/// One instance of the car in the scene: the body (no part) or one of its parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    pub instance: usize,
    pub local: Bounds,
    pub part: Option<usize>,
    /// For a light bar's bulbs, the phase they are drawn for: each bar is placed once
    /// per [`Bar`], and only its car's phase now is shown ([`Driving::instances`]).
    pub bar: Option<Bar>,
}

/// A police car's light bar's phase: dark, or its red or blue side lit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bar {
    Off,
    Red,
    Blue,
}

impl Bar {
    /// Every phase, in the order the bar's pieces are placed.
    pub const ALL: [Bar; 3] = [Bar::Off, Bar::Red, Bar::Blue];

    /// The bulbs' levels in this phase, by vertex colour channel as
    /// [`scene::CopLight::lights`] takes them: the cop's `CopLightComponentData`'s
    /// `RedCycleEmissivenessColor` (3, 3, 0, 0) and `BlueCycleEmissivenessColor`
    /// (0, 0, 3, 3), into its shader's `EXT_CopLights`.
    pub fn lights(self) -> [f32; 4] {
        match self {
            Bar::Off => [0.0; 4],
            Bar::Red => [3.0, 3.0, 0.0, 0.0],
            Bar::Blue => [0.0, 0.0, 3.0, 3.0],
        }
    }
}

/// How long each side of a light bar stays lit, seconds: the cop's
/// `CopLightComponentData`'s `CycleInterval` (the same for the three cop cars).
pub const BAR_CYCLE: f32 = 0.15;

/// The light bar's phase `lit` seconds after it started flashing (none: dark): red
/// for [`BAR_CYCLE`], then blue, and over (decided by Claude: the data
/// gives the interval and each cycle's levels, not which comes first).
pub fn bar(lit: Option<f32>) -> Bar {
    match lit {
        Some(t) if t.is_finite() && t >= 0.0 => {
            if ((t / BAR_CYCLE) as u64).is_multiple_of(2) {
                Bar::Red
            } else {
                Bar::Blue
            }
        }
        _ => Bar::Off,
    }
}

impl Driving {
    /// Reads the car `model` from its `folder` (both [`vehicle::DEFAULT_CAR`] for the
    /// GT-R) and places it in `scene` at `start` (x and z; on the highest surface
    /// under its y, else the highest there), facing `heading`; prints what it drives.
    pub fn new(
        store: &Store,
        scene: &mut Scene,
        (folder, model): (&str, &str),
        start: [f32; 3],
        heading: f32,
    ) -> Result<Self, String> {
        Self::of(store, scene, (folder, model), None, start, heading)
    }

    /// As [`Driving::new`], on `surface` ([`crate::streaming::start`]).
    pub fn on(
        store: &Store,
        scene: &mut Scene,
        car: (&str, &str),
        surface: Surface,
        start: [f32; 3],
        heading: f32,
    ) -> Result<Self, String> {
        Self::of(store, scene, car, Some(Arc::new(surface)), start, heading)
    }

    /// Places every police car a pursuit may need (Heat's escalation tables read by
    /// night or by day, else one [`vehicle::COP_CAR`]), those the start of the chase
    /// sends [`COP_BEHIND`] metres behind the driven car, facing its way, and the rest
    /// parked out of sight; prints that the pursuit has started.
    pub fn add_cop(&mut self, store: &Store, scene: &mut Scene, night: bool) -> Result<(), String> {
        let escalation = Escalation::read(store)
            .inspect_err(|e| eprintln!("pursuit: no escalation, one cop ({e})"))
            .ok();
        let rules = frostbite::heat::Heat::read(store)
            .inspect_err(|e| eprintln!("pursuit: no heat ({e})"))
            .ok();
        let pursuit = Pursuit::with(rules);
        let damage = Graph::read(store, damage::POLICE_GRAPH)
            .inspect_err(|e| eprintln!("pursuit: no damage, the cops aren't worn ({e})"))
            .ok();
        let tags = pool(escalation.as_ref(), night);
        let mut models: Vec<(&str, vehicle::Car)> = Vec::new();
        let mut unread: Vec<&str> = Vec::new();
        let mut cars = Vec::new();
        let mut wear = Vec::new();
        let mut healths: Vec<(&str, f32)> = Vec::new();
        for tag in tags {
            let (folder, mut model) = cop_model(&tag);
            if model != vehicle::COP_CAR && !models.iter().any(|(m, _)| *m == model) {
                if !unread.contains(&model) {
                    match vehicle::read_in(store, folder, model) {
                        Ok(car) => models.push((model, liveried(store, car, model, night))),
                        Err(e) => {
                            eprintln!(
                                "pursuit: {model} unread, its cops drive the Crown Vic ({e})"
                            );
                            unread.push(model);
                        }
                    }
                }
                if unread.contains(&model) {
                    model = vehicle::COP_CAR;
                }
            }
            if !models.iter().any(|(m, _)| *m == model) {
                let car = vehicle::read(store, model).map_err(|e| e.to_string())?;
                models.push((model, liveried(store, car, model, night)));
            }
            let car = &models
                .iter()
                .find(|(m, _)| *m == model)
                .ok_or("no model")?
                .1;
            let surface = Some(Arc::clone(&self.surface));
            let below = [0, 1, 2].map(|k| self.car.position[k] - [0.0, PARKED_DEPTH, 0.0][k]);
            let d = Self::placed(store, scene, car, surface, below, self.car.heading)?;
            let profile = damage::cop_health_profile(model);
            let full = match healths.iter().find(|(p, _)| *p == profile) {
                Some(&(_, h)) => h,
                None => {
                    let h = damage::health(store, profile).unwrap_or_else(|e| {
                        eprintln!("pursuit: {model} can't be wrecked ({e})");
                        f32::INFINITY
                    });
                    healths.push((profile, h));
                    h
                }
            };
            wear.push(Wear::full(full));
            cars.push((tag, d));
        }
        let mut cops = Cops {
            cars,
            chasing: 0,
            pursuit,
            escalation,
            night,
            wear,
            damage,
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: None,
        };
        cops.vehicle = self.voice;
        match Places::read(store) {
            Ok(p) => cops.places = Some(Box::new(p)),
            Err(e) => eprintln!("pursuit: no districts or locations for the radio ({e})"),
        }
        if (cops.escalation.as_ref()).is_some_and(|e| e.sends_helicopter(night)) {
            match crate::heli::Helicopter::place(store, scene, self.car.position) {
                Ok(h) => cops.helicopter = Some(Box::new(h)),
                Err(e) => eprintln!("pursuit: no helicopter ({e})"),
            }
        }
        let joined = cops.reinforce(&self.car, true);
        // Parked where the scene first draws them, out of sight.
        for (i, instance, _) in cops.instances() {
            if let Some(at) = scene.instances.get_mut(i) {
                *at = instance;
            }
        }
        let gap = cops.gap(&self.car);
        let first = cops
            .cars
            .first()
            .map_or(vehicle::COP_CAR, |(_, d)| d.name.as_str());
        eprintln!("{}", cops.pursuit.start_line(first, gap));
        if joined > 1 {
            eprintln!("pursuit: {joined} cops chasing, {} placed", cops.cars.len());
        }
        self.cops = Some(Box::new(cops));
        Ok(())
    }

    /// Places Heat's roadblock spots around the car for its pursuit
    /// ([`crate::roadblock`]); every roll raises its spot when `always`. Without a
    /// pursuit, or what they need unread (said on stderr), there are none.
    pub fn add_roadblocks(&mut self, store: &Store, scene: &mut Scene, always: bool) {
        let Some(cops) = &mut self.cops else {
            return;
        };
        match crate::roadblock::Roadblocks::place(store, scene, self.car.position, always) {
            Ok(r) => {
                let mut r = Box::new(r);
                // Rolled for from where the chase starts.
                let level = cops.level();
                let player = Meeting {
                    car: &mut self.car,
                    body: &self.body,
                    handling: &self.handling,
                };
                for line in r.tick(player, level, cops.night, !cops.pursuit.over()) {
                    eprintln!("{line}");
                }
                for (i, instance, _) in r.instances() {
                    if let Some(at) = scene.instances.get_mut(i) {
                        *at = instance;
                    }
                }
                cops.roadblocks = Some(r);
            }
            Err(e) => eprintln!("pursuit: no roadblocks ({e})"),
        }
    }

    /// Places Heat's parked cars near the driven car's start ([`crate::parked::Parked`]);
    /// with none read, the streets stay empty (said on stderr). In a drive that `streams` the
    /// world they come and go with the player.
    pub fn add_parked(&mut self, fleet: &mut Fleet, scene: &mut Scene, streams: bool) {
        let at = self.car.position;
        match crate::parked::Parked::place(fleet, scene, &self.surface, at, streams) {
            Ok(p) => self.parked = Some(p),
            Err(e) => eprintln!("  parked cars: none ({e})"),
        }
    }

    /// Places Heat's traffic on `roads` near the driven car's start, clear of the rivals and
    /// cops already placed ([`crate::traffic::Traffic`]); with none placed, the roads stay empty (said on
    /// stderr).
    pub fn add_traffic(&mut self, fleet: &mut Fleet, scene: &mut Scene, roads: Roads) {
        let player = (&self.car, &self.body);
        let cops = (self.cops.iter()).flat_map(|c| c.cars[..c.chasing].iter().map(|(_, d)| d));
        let free: Vec<_> = (self.rivals.iter().map(|r| &r.d).chain(cops))
            .map(|d| (&d.car, &d.body))
            .collect();
        match crate::traffic::Traffic::place(fleet, scene, roads, &self.surface, player, &free) {
            Ok(t) => self.traffic = Some(t),
            Err(e) => eprintln!("  traffic: none ({e})"),
        }
    }

    /// Streams the zones of `streamer` round the car from `store`, its surface so far the
    /// patches of the zones `home`, drawn with the ground layers' `detail`
    /// ([`crate::streaming`]), a race's `props` among them.
    pub fn stream(
        &mut self,
        store: &Arc<Store>,
        streamer: Streamer,
        home: &[usize],
        detail: BTreeMap<u16, scene::Detail>,
        props: Option<String>,
    ) {
        let streaming =
            crate::streaming::palm_city(store, streamer, &self.surface, home, detail, props);
        self.streaming = Some(streaming);
    }

    /// Takes the zones streamed in since the last call and drops those left behind,
    /// under the car and every other; never waits for one.
    fn stream_on(&mut self) {
        let Some(streaming) = &mut self.streaming else {
            return;
        };
        let [x, _, z] = self.car.position;
        let surface = streaming.tick([x, z], self.car.motion().0);
        if let Some(came) = streaming.take_car() {
            self.car_came(came);
        }
        let (Some(surface), Some(streaming)) = (surface, &self.streaming) else {
            return;
        };
        let surface = Arc::new(surface);
        // All of them, or the patches dropped stay in memory.
        for d in (self.cops.iter_mut()).flat_map(|c| c.cars.iter_mut().map(|(_, d)| d)) {
            d.surface = surface.clone();
        }
        let waiting = self.events.iter_mut().flat_map(|e| &mut e.pool);
        for d in (self.rivals.iter_mut().map(|r| &mut r.d)).chain(waiting) {
            d.surface = surface.clone();
        }
        if let Some(parked) = &mut self.parked {
            parked.stand_on(&surface);
        }

        if let Some(traffic) = &mut self.traffic {
            traffic.stand_on(&surface, self.car.position);
        }

        self.fallen.keep(&surface);
        let left = std::mem::replace(&mut self.surface, surface);
        streaming.free(left);
    }

    /// Drives the car picked in a safehouse once it has come, with its engine's sound for
    /// the speaker to take; one that couldn't come is said, and the car driven before goes on.
    fn car_came(&mut self, came: Result<(u32, crate::streaming::NewCar), String>) {
        let wanted = self.swap.coming.take().unwrap_or_default();
        match came {
            Ok((drawn_as, new)) => {
                eprintln!("  safehouse: {} driven from its door", new.fitted.name());
                self.swap.sound = new.sound;
                self.swap_to(new.fitted, drawn_as);
            }
            Err(e) => eprintln!(
                "  safehouse: {wanted} not driven ({e}); the {} drives on",
                self.name
            ),
        }
    }

    /// Places a rival on each of the race's rival slots ([`Race::rival_slots`]), driving
    /// `models` (folder and model) in turn, each read once; one that can't be read
    /// is left out. Each runs the race as the player does, on the same countdown.
    /// Prints how many race.
    ///
    /// [`Race::rival_slots`]: frostbite::race::Race::rival_slots
    pub fn add_rivals(
        &mut self,
        store: &Store,
        scene: &mut Scene,
        models: &[(String, String)],
    ) -> Result<(), String> {
        // A drift trial is driven alone.
        let Some(run) = self.race.as_ref().filter(|r| r.trial.is_none()) else {
            return Ok(());
        };
        let fresh = run.again();
        let slots: Vec<_> = (run.race.rival_slots().iter())
            .map(|s| {
                let f = s.forward;
                (s.trans, f[0].atan2(f[2]).to_degrees())
            })
            .collect();
        for d in self.rival_cars(store, scene, models, &slots)? {
            self.rivals.push(crate::race::Rival::new(d, fresh.clone()));
        }
        if !self.rivals.is_empty() {
            match frostbite::pacing::Pacing::read(store) {
                Ok(pacing) => self.pacer = Some(crate::race::Pacer::new(pacing, &fresh.race)),
                Err(e) => eprintln!("  race: Heat's pacing unread, rivals go all out ({e})"),
            }
        }
        let racers = run.race.racers;
        eprintln!(
            "  race: {} rival{} on the grid ({} slots, {racers} racers by Heat's starting grid)",
            self.rivals.len(),
            if self.rivals.len() == 1 { "" } else { "s" },
            run.race.slots.len()
        );
        Ok(())
    }

    /// Puts a finished race's cars back on its grid for another run: the car at its start,
    /// each rival on its slot with a fresh run, the cops off the grid (as a met race's
    /// entry does). False, and nothing moved, without a finished race.
    pub fn regrid(&mut self) -> bool {
        let Some(run) = &self.race else {
            return false;
        };
        if run.finished.is_none() {
            return false;
        }
        let fresh = run.again();
        for (r, s) in self.rivals.iter_mut().zip(fresh.race.rival_slots()) {
            let f = s.forward;
            r.d.put(s.trans, f[0].atan2(f[2]).to_degrees());
            r.follow = crate::race::Follower::new(&fresh.race);
            r.run = fresh.clone();
            (r.unstick, r.recover, r.riding) = Default::default();
        }
        if let Some(p) = &mut self.pacer {
            p.player = crate::race::Follower::new(&fresh.race);
        }
        let (start, heading) = (fresh.race.start().trans, fresh.race.heading());
        self.race = Some(fresh);
        self.put(start, heading);
        if let Some(cops) = &mut self.cops {
            cops.chasing = 0;
        }
        true
    }

    /// Places a car at each of `at` (where, and its heading) on the car's surface, driving
    /// `models` (folder and model) in turn, each read once; one that can't be read is left
    /// out.
    pub(crate) fn rival_cars(
        &self,
        store: &Store,
        scene: &mut Scene,
        models: &[(String, String)],
        at: &[([f32; 3], f32)],
    ) -> Result<Vec<Driving>, String> {
        let mut read: Vec<(usize, vehicle::Car)> = Vec::new();
        let mut unread: Vec<usize> = Vec::new();
        let mut out = Vec::new();
        for (k, &(start, heading)) in at.iter().enumerate() {
            let Some(m) = (0..models.len())
                .map(|i| (k + i) % models.len())
                .find(|i| !unread.contains(i))
            else {
                break;
            };
            if !read.iter().any(|(i, _)| *i == m) {
                let (folder, model) = &models[m];
                match vehicle::read_in(store, folder, model) {
                    Ok(mut car) => {
                        fit_parts(store, folder, &mut car, &Bought::new());
                        read.push((m, car));
                    }
                    Err(e) => {
                        eprintln!("  race: rival {model} unread, left out ({e})");
                        unread.push(m);
                        continue;
                    }
                }
            }
            let Some((_, car)) = read.iter().find(|(i, _)| *i == m) else {
                continue;
            };
            let surface = Some(Arc::clone(&self.surface));
            out.push(Self::placed(store, scene, car, surface, start, heading)?);
        }
        Ok(out)
    }

    /// The player's place in the race among its rivals, from 1, and how many race;
    /// none without a race.
    pub fn place(&self) -> Option<(usize, usize)> {
        let run = self.race.as_ref()?;
        let me = crate::race::Standing::of(run, self.car.position);
        let others: Vec<_> = (self.rivals.iter())
            .map(|r| crate::race::Standing::of(&r.run, r.d.car.position))
            .collect();
        Some((crate::race::place(&me, &others), others.len() + 1))
    }

    /// One [`TICK`] of the rivals: each drives the race's path ([`crate::race::Follower`]),
    /// meets the walls, the player and the others, and runs its race; a finish is
    /// said with its place.
    fn tick_rivals(&mut self) {
        let player = self
            .race
            .as_ref()
            .map(|r| crate::race::Standing::of(r, self.car.position));
        if let (Some(pacer), Some(run)) = (&mut self.pacer, &self.race) {
            pacer.tick(self.car.position, run.race.laps > 1, &mut self.rivals);
        }
        for k in 0..self.rivals.len() {
            let r = &mut self.rivals[k];
            let input = r.input();
            r.d.tick(input);
            r.ride(self.car.position);
            if let Some(put) = r.recovered() {
                eprintln!("  race: {} {put}", r.d.name);
            }
            collide_cars(
                Meeting {
                    car: &mut self.car,
                    body: &self.body,
                    handling: &self.handling,
                },
                Meeting {
                    car: &mut r.d.car,
                    body: &r.d.body,
                    handling: &r.d.handling,
                },
            );
            if let Some(passed) = r.run.tick(r.d.car.position) {
                let me = crate::race::Standing::of(&r.run, r.d.car.position);
                let others: Vec<_> = (self.rivals.iter().enumerate())
                    .filter(|&(i, _)| i != k)
                    .map(|(_, o)| crate::race::Standing::of(&o.run, o.d.car.position))
                    .chain(player)
                    .collect();
                let r = &self.rivals[k];
                let place = crate::race::place(&me, &others);
                if let Some(line) = r.run.rival_line(&r.d.name, passed, place) {
                    eprintln!("{line}");
                }
            }
        }
        for i in 1..self.rivals.len() {
            let (before, rest) = self.rivals.split_at_mut(i);
            let b = &mut rest[0].d;
            for a in before.iter_mut() {
                collide_cars(
                    Meeting {
                        car: &mut a.d.car,
                        body: &a.d.body,
                        handling: &a.d.handling,
                    },
                    Meeting {
                        car: &mut b.car,
                        body: &b.body,
                        handling: &b.handling,
                    },
                );
            }
        }
    }

    /// Reads the car `model` in `folder` and places it as [`Driving::new`] does, on
    /// `surface` if given, else on the surfaces gathered around `start`.
    fn of(
        store: &Store,
        scene: &mut Scene,
        (folder, model): (&str, &str),
        surface: Option<Arc<Surface>>,
        start: [f32; 3],
        heading: f32,
    ) -> Result<Self, String> {
        let mut car = vehicle::read_in(store, folder, model).map_err(|e| e.to_string())?;
        fit_parts(store, folder, &mut car, &Bought::new());
        let mut d = Self::placed(store, scene, &car, surface, start, heading)?;
        d.shake = (frostbite::camera_shake::BurstShake::read(store))
            .inspect_err(|e| eprintln!("  no camera shake on a burst ({e})"))
            .ok()
            .map(crate::shake::Shake::new);
        Ok(d)
    }

    /// Puts the parts `bought` on the car, of the model's `folder`, stock till then.
    pub fn refit(&mut self, store: &Store, folder: &str, bought: Bought) -> Result<(), String> {
        let mut car = vehicle::read_in(store, folder, &self.name).map_err(|e| e.to_string())?;
        fit_parts(store, folder, &mut car, &bought);
        (self.handling, self.bought) = (car.handling, bought);
        Ok(())
    }

    /// Places `car` as [`Driving::of`] does.
    pub(crate) fn placed(
        store: &Store,
        scene: &mut Scene,
        car: &vehicle::Car,
        surface: Option<Arc<Surface>>,
        start: [f32; 3],
        heading: f32,
    ) -> Result<Self, String> {
        let mut meshes = Meshes::new(store).map_err(|e| e.to_string())?;
        // Without the cars' shaders the car is drawn as its materials name it alone.
        let mut shaders = carshaders::Shaders::read(store)
            .inspect_err(|e| eprintln!("  car shaders: {e}"))
            .ok();
        let gathering = std::time::Instant::now();
        let surface =
            surface.unwrap_or_else(|| Arc::new(Surface::new(scene, [start[0], start[2]], REACH)));
        let gathered = gathering.elapsed().as_secs_f64();
        let d = Self::placed_with(
            &mut meshes,
            shaders.as_mut(),
            scene,
            car,
            surface,
            start,
            heading,
        )?;
        for why in &car.left_out {
            eprintln!("  car part left out: {why}");
        }
        let h = &d.handling;
        eprintln!(
            "  car: {} ({:.0} kg, {:.0} lb-ft, {} gears, final drive {}, wheelbase {:.2} m, steering {:.0}°, {} parts, {} wheels, ride {:.2} m, body {:.2}×{:.2} m) at {:.1?}; {} surface and {} wall triangles around it, gathered in {:.2} s",
            d.name,
            h.mass,
            h.powertrain.torque.peak(),
            h.powertrain.forward,
            h.powertrain.final_drive,
            h.wheelbase,
            h.max_steer,
            d.pieces.len() - 1,
            d.wheels.len(),
            d.ride,
            2.0 * d.body.half[0],
            2.0 * d.body.half[1],
            d.car.position,
            d.surface.len(),
            d.surface.wall_count(),
            gathered
        );
        Ok(d)
    }

    /// Places `car` as [`Driving::placed`] does, quietly, on a `surface` gathered
    /// already and through `meshes` and `shaders` read once for many cars.
    pub(crate) fn placed_with(
        meshes: &mut Meshes,
        shaders: Option<&mut carshaders::Shaders>,
        scene: &mut Scene,
        car: &vehicle::Car,
        surface: Arc<Surface>,
        start: [f32; 3],
        heading: f32,
    ) -> Result<Self, String> {
        let fitted = Fitted::new(meshes, shaders, scene, car)?;
        Ok(Self::standing(scene, fitted, surface, start, heading))
    }

    /// The car `fitted` standing at `start` on `surface`, its instances moved there.
    pub(crate) fn standing(
        scene: &mut Scene,
        fitted: Fitted,
        surface: Arc<Surface>,
        start: [f32; 3],
        heading: f32,
    ) -> Self {
        let Fitted {
            car,
            ride,
            body,
            pieces,
            bought,
        } = fitted;
        let mut state = Car::new(grounded(&surface, start), heading);
        state.flat = flats(&car.wheels);
        let d = Self {
            name: car.name,
            car: state,
            handling: car.handling,
            bought,
            surface,
            streaming: None,
            parts: car.parts,
            spin: vec![0.0; car.wheels.len()],
            wheels: car.wheels,
            ride,
            body,
            pieces,
            world: drawn(&state, ride),
            orbit: 0.0,
            lag: 0.0,
            timed: StepTimes::default(),
            lights: None,
            race: None,
            cops: None,
            rivals: Vec::new(),
            pacer: None,
            career: None,
            shake: None,
            parked: None,
            traffic: None,
            fallen: Fallen::default(),
            events: None,
            garage: None,
            menu: None,
            map: None,
            swap: Swap::default(),
            voice: car.voice.unwrap_or(0),
        };
        // Drawn as it stands from the first frame: its light bar's other phases out
        // of sight.
        for (i, instance, _) in d.instances() {
            if let Some(at) = scene.instances.get_mut(i) {
                *at = instance;
            }
        }
        d
    }

    /// Puts the car at `start` (on the surface as [`Driving::new`] places it), facing
    /// `heading`, at rest.
    pub fn put(&mut self, start: [f32; 3], heading: f32) {
        self.car = Car::new(grounded(&self.surface, start), heading);
        self.car.flat = flats(&self.wheels);
        if let Some(run) = &mut self.race {
            run.moved();
        }
        self.lag = 0.0;
        self.world = drawn(&self.car, self.ride);
    }

    /// Drives the car `dt` seconds with `input` held, in [`TICK`]s (what is left
    /// over waits for the next frame): it moves, and its wheels turn by as far as it
    /// rolled.
    pub fn step(&mut self, input: Input, dt: f32) {
        self.timed = StepTimes::default();
        let mut clock = Instant::now();
        self.stream_on();
        self.timed.stream = lap(&mut clock);
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        // Held where a race's grid has no ground yet, in a garage, a menu or the map, or
        // while the car picked there comes, nothing moves.
        let held = self.garage.is_some()
            || self.menu.is_some()
            || self.map_open()
            || self.swap.coming.is_some();
        self.lag = if self.race_events(dt) || held {
            0.0
        } else {
            self.lag + dt
        };
        self.timed.events = lap(&mut clock);
        while self.lag >= TICK {
            self.lag -= TICK;
            self.timed.ticks += 1;
            let whole = self.car.burst.map(|b| b == 0.0);
            self.tick(input);
            let mut clock = Instant::now();
            if let Some(cops) = &mut self.cops {
                let player = Meeting {
                    car: &mut self.car,
                    body: &self.body,
                    handling: &self.handling,
                };
                cops.tick(player, &mut self.career);
            }
            self.timed.cops += lap(&mut clock);
            if !self.rivals.is_empty() {
                self.tick_rivals();
            }
            self.timed.rivals += lap(&mut clock);
            let cops = (self.cops.iter())
                .flat_map(|c| c.cars[..c.chasing].iter().map(|(_, d)| (&d.car, &d.body)));
            let rivals = self.rivals.iter().map(|r| (&r.d.car, &r.d.body));
            let cars = std::iter::once((&self.car, &self.body))
                .chain(cops)
                .chain(rivals);
            self.fallen.tick(&self.surface, cars);
            if let Some(shake) = &mut self.shake {
                // Any of its wheels bursting shakes the camera (the prefab's four
                // `OnBurstTire`s on its one input).
                if newly_burst(whole, self.car.burst) {
                    shake.burst();
                }
                shake.step(TICK);
            }
            self.timed.fallen += lap(&mut clock);
        }
        let mut clock = Instant::now();
        if let Some(m) = &mut self.map {
            m.follow(crate::map::plan(self.car.position), dt);
        }
        self.world = drawn(&self.car, self.ride);
        for r in &mut self.rivals {
            r.d.world = drawn(&r.d.car, r.d.ride);
        }
        if let Some(parked) = &mut self.parked {
            parked.settle();
        }
        if let Some(traffic) = &mut self.traffic {
            traffic.settle();
        }
        if let Some(cops) = &mut self.cops {
            for (_, d) in &mut cops.cars[..cops.chasing] {
                d.world = drawn(&d.car, d.ride);
            }
        }
        self.timed.settle = lap(&mut clock);
    }

    /// It and what it collides by.
    pub(crate) fn meeting(&mut self) -> Meeting<'_> {
        Meeting {
            car: &mut self.car,
            body: &self.body,
            handling: &self.handling,
        }
    }

    /// One [`TICK`] with `input` held (the pedals out before a race's GO): the car
    /// moves, meets the walls, rides its springs, the race is timed, and its wheels turn by as far as it rolled.
    fn tick(&mut self, input: Input) {
        // Held on the grid until a race's GO.
        let input = self.race.as_ref().map_or(input, |r| r.held(input));
        let mut clock = Instant::now();
        self.car.step(&self.handling, input, TICK);
        self.car.collide(&self.surface, &self.body, &self.handling);
        self.timed.player += lap(&mut clock);
        if self.parked.is_some() || self.traffic.is_some() {
            let player = Meeting {
                car: &mut self.car,
                body: &self.body,
                handling: &self.handling,
            };
            let cops = (self.cops.iter_mut())
                .flat_map(|c| c.cars[..c.chasing].iter_mut().map(|(_, d)| d.meeting()));
            let rivals = self.rivals.iter_mut().map(|r| r.d.meeting());
            // The player first.
            let mut free: Vec<Meeting> =
                std::iter::once(player).chain(cops).chain(rivals).collect();
            if let Some(parked) = &mut self.parked {
                parked.tick(&self.surface, free.iter_mut().map(Meeting::again));
                parked.follow(&self.surface, &free, self.orbit);
            }
            self.timed.parked += lap(&mut clock);
            if let Some(traffic) = &mut self.traffic {
                let parked = self.parked.as_mut();
                traffic.tick(&self.surface, &mut free, parked, self.orbit);
            }
            self.timed.traffic += lap(&mut clock);
        }
        (self.car).suspend(&self.surface, &self.handling, self.ride, TICK);
        self.timed.player += lap(&mut clock);
        let struck = std::mem::take(&mut self.car.struck);
        if let Some(run) = &mut self.race
            && run.started()
            && run.finished.is_none()
            && let Some(trial) = &mut run.trial
        {
            let (s, at) = (&self.handling.suspension, self.car.position);
            let wheels = (0..4).any(|k| self.car.travel[k] > -s.reach(k / 2));
            let nearest = || {
                let cops = (self.cops.iter())
                    .flat_map(|c| c.cars[..c.chasing].iter().map(|(_, d)| d.car.position));
                let rivals = self.rivals.iter().map(|r| r.d.car.position);
                let traffic = self.traffic.iter().flat_map(|t| t.positions());
                (cops.chain(rivals).chain(traffic))
                    .map(|p| pursuit::distance(p, at))
                    .fold(f32::INFINITY, f32::min)
            };
            trial.tick(&self.car, wheels, struck, run.race.laps > 1, nearest);
        }
        if let Some(run) = &mut self.race
            && let Some(passed) = run.tick(self.car.position)
        {
            eprintln!("{}", run.line(passed));
            // Placed behind the rivals already over the line (alone, a win); the
            // rivals tick after the player, so a tie goes to the player.
            if let crate::race::Passed::Finish(_) = passed
                && let Some(trial) = &mut run.trial
            {
                trial.bank();
                let (score, target) = (trial.score(), trial.target);
                eprintln!("  race: drifted {score}, the target {target}");
                if let Some(c) = self.career.as_mut().filter(|_| trial.won()) {
                    eprintln!("{}", c.trial_won());
                }
            } else if let crate::race::Passed::Finish(_) = passed {
                let place = 1
                    + (self.rivals.iter())
                        .filter(|r| r.run.finished.is_some())
                        .count();
                if !self.rivals.is_empty() {
                    eprintln!(
                        "  race: finished {} of {}",
                        crate::race::ordinal(place).to_lowercase(),
                        self.rivals.len() + 1
                    );
                }
                if let Some(c) = &mut self.career {
                    eprintln!("{}", c.finished(place as u32));
                }
            }
        }
        self.roll_wheels();
    }

    /// Turns the wheels by as far as the car rolled in a [`TICK`].
    pub(crate) fn roll_wheels(&mut self) {
        let rolled = self.car.speed * TICK;
        for (a, w) in self.spin.iter_mut().zip(&self.wheels) {
            if w.radius > 0.0 {
                *a = (*a + rolled / w.radius).rem_euclid(std::f32::consts::TAU);
            }
        }
    }

    /// Places `camera` behind the car as [`Car::chase`] does, swung [`Driving::orbit`],
    /// shaken while a tyre has just burst.
    pub fn chase(&self, camera: &mut Camera) {
        self.car.chase(camera, self.orbit);
        if let Some(shake) = &self.shake {
            shake.aim(camera, CHASE_BACK.hypot(CHASE_UP));
        }
    }

    /// The blows heard since the last call, as closing speeds in m/s: the driven
    /// car's own, or a cop's softened by its distance (half as loud at
    /// [`BLOW_HALF_AT`]), the loudest of each; all cleared.
    pub fn take_blow(&mut self) -> Blows {
        let mut heard = std::mem::take(&mut self.car.blow);
        let cops = (self.cops.as_mut()).map_or(&mut [][..], |c| &mut c.cars[..c.chasing]);
        let others =
            (cops.iter_mut().map(|(_, d)| d)).chain(self.rivals.iter_mut().map(|r| &mut r.d));
        for d in others {
            let theirs = std::mem::take(&mut d.car.blow);
            let gap = pursuit::distance(d.car.position, self.car.position);
            let soften = 1.0 + gap.max(0.0) / BLOW_HALF_AT;
            // Only the driven car's own tyres are heard bursting.
            heard = Blows {
                wall: heard.wall.max(theirs.wall / soften),
                car: heard.car.max(theirs.car / soften),
                scrape: heard.scrape.max(theirs.scrape / soften),
                ..heard
            };
        }
        heard
    }

    /// Each of the scene's instances the drive moves, where they are now, with its box in
    /// its own space: the car's while the scene draws it ([`Swap::drawn_as`]), the first
    /// car's out of sight once another is driven, and every other car's.
    pub fn instances(&self) -> Vec<(usize, Instance, Bounds)> {
        let mut out = if self.swap.drawn_as.is_none() {
            self.own()
        } else {
            Vec::new()
        };
        for &(i, local) in &self.swap.hidden {
            let mut gone = scene::instance(&self.world);
            gone[7] -= PARKED_DEPTH;
            out.push((i, gone, local));
        }
        if let Some(cops) = &self.cops {
            out.extend(cops.instances());
        }
        for r in &self.rivals {
            out.extend(r.d.instances());
        }
        if let Some(parked) = &self.parked {
            out.extend(parked.instances());
        }
        if let Some(traffic) = &self.traffic {
            out.extend(traffic.instances());
        }
        if let Some(events) = &self.events {
            out.extend(events.instances());
        }
        out
    }

    /// Moves every instance the drive moves in `zone`: [`Driving::instances`], and the
    /// car's in the part that draws it.
    pub fn move_in(&self, zone: &mut nfsh_render::ZoneRenderer) {
        for (i, instance, local) in self.instances() {
            zone.move_instance(i, instance, &local);
        }
        if let Some(part) = self.swap.drawn_as {
            for (i, instance, local) in self.own() {
                zone.move_in(Some(part), i, instance, &local);
            }
        }
    }

    /// The car's own instances where it is now, with their boxes in their own space.
    fn own(&self) -> Vec<(usize, Instance, Bounds)> {
        let t = |p: &Piece| match p.part.and_then(|k| self.parts.get(k)) {
            Some(part) => {
                let mut t = place_part(part, &self.wheels, self.car.steer, &self.spin);
                // A wheel's parts rise into the body as its spring compresses.
                if let Some(w) = part.wheel.and_then(|w| self.wheels.get(w)) {
                    t.trans[1] += self.car.travel[corner(w)];
                }
                t.then(&self.world)
            }
            None => self.world,
        };
        let shown = bar(self.lights);
        (self.pieces.iter())
            .map(|p| {
                let mut instance = scene::instance(&t(p));
                // A light bar's other phases, out of sight.
                if p.bar.is_some_and(|b| b != shown) {
                    instance[7] -= PARKED_DEPTH;
                }
                (p.instance, instance, p.local)
            })
            .collect()
    }

    /// Drives `fitted` from now on, where the car is and as it faces, drawn as the part
    /// `drawn_as`: its name, handling, parts, wheels, body and voice. The first car's
    /// pieces go out of sight; a car drawn as a part before goes with its part.
    pub(crate) fn swap_to(&mut self, fitted: Fitted, drawn_as: u32) {
        let Fitted {
            car,
            ride,
            body,
            pieces,
            bought,
        } = fitted;
        let before = std::mem::replace(&mut self.pieces, pieces);
        if self.swap.drawn_as.replace(drawn_as).is_none() {
            self.swap.hidden = before.iter().map(|p| (p.instance, p.local)).collect();
        }
        self.name = car.name;
        (self.handling, self.bought) = (car.handling, bought);
        self.parts = car.parts;
        self.spin = vec![0.0; car.wheels.len()];
        self.wheels = car.wheels;
        (self.ride, self.body) = (ride, body);
        self.voice = car.voice.unwrap_or(0);
        if let Some(cops) = &mut self.cops {
            cops.vehicle = self.voice;
        }
        let (at, heading) = (self.car.position, self.car.heading);
        self.put(at, heading);
    }

    /// The moving lights where they are now, by their index among the scene's: the
    /// helicopter's searchlight on the car.
    pub fn lights(&self) -> Vec<(usize, frostbite::lights::Light)> {
        (self.cops.as_ref())
            .and_then(|c| c.helicopter.as_ref())
            .and_then(|h| h.searchlight(&self.car))
            .into_iter()
            .collect()
    }
}

/// Puts on `car`, read from its model's `folder`, its stock parts and those `bought`
/// for it. What can't be is said, and the car drives by its own tuning. The cops' cars
/// go without: theirs change nothing but the tank, which they never fire.
pub(crate) fn fit_parts(store: &Store, folder: &str, car: &mut vehicle::Car, bought: &Bought) {
    match Kit::of(store, folder, &car.name, bought) {
        Ok((kit, left_out)) => {
            for why in left_out {
                eprintln!("  part left out: {why}");
            }
            car.handling = kit.fit(&car.handling);
        }
        Err(e) => eprintln!("  {}: no performance parts ({e})", car.name),
    }
}

/// Where a car dropped at `start` stands on `surface`: on the highest surface under its
/// height, else the highest there, else where it is.
pub(crate) fn grounded(surface: &Surface, [x, y, z]: [f32; 3]) -> [f32; 3] {
    let ground = (surface.height(x, z, y))
        .or_else(|| surface.height(x, z, f32::INFINITY))
        .unwrap_or(y);
    [x, ground, z]
}

impl Cops {
    /// The pursuit's calls since the last take, then the roadblocks', oldest first.
    pub fn take_calls(&mut self) -> Vec<Call> {
        let mut out = std::mem::take(&mut self.calls);
        if let Some(r) = &mut self.roadblocks {
            out.extend(r.take_calls());
        }
        out
    }

    /// Calls in `event` in the voice of the cop numbered `id`.
    fn call(&mut self, event: &'static str, id: usize) {
        self.call_lost(event, id, 0);
    }

    /// Calls in `event` in the voice of the cop numbered `id`, out of the pursuit for
    /// `lost_reason`.
    fn call_lost(&mut self, event: &'static str, id: usize, lost_reason: u32) {
        let call = Call {
            event,
            patrol_car: radio::voice(id),
            night: self.night,
            lost_reason,
            place: self.place(),
        };
        radio::queue(&mut self.calls, call);
    }

    /// Where the player is, as the radio names it: the heading they drive and the
    /// district and location they are in ([`frostbite::places`]), none without them;
    /// and the car they drive.
    pub fn place(&self) -> Place {
        let vehicle = self.vehicle;
        let (Some(places), Some(car)) = (&self.places, &self.player) else {
            return Place {
                vehicle,
                ..Place::default()
            };
        };
        let [x, _, z] = car.position;
        Place {
            direction: places::direction(car.heading, car.speed < 0.0),
            district: places.district_at(x, z).map_or(0, |p| p.tag),
            location: places.location_at(x, z).map_or(0, |p| p.tag),
            vehicle,
        }
    }

    /// Each car's own number, kept through reordering, filled in when first needed.
    fn number(&mut self) {
        if self.ids.len() != self.cars.len() {
            self.ids = (0..self.cars.len()).collect();
        }
    }

    /// The number of the lead unit, the first car (it speaks for the pursuit).
    fn lead(&mut self) -> usize {
        self.number();
        self.ids.first().copied().unwrap_or(0)
    }

    /// What each police car's siren does, heard from `player`: on while it chases in
    /// a pursuit not yet over; wrecked once its health is gone; with its distance,
    /// the speed between them and how fast it closes.
    pub fn siren_cues(&mut self, player: &Car) -> Vec<SirenCue> {
        if self.ids.len() != self.cars.len() {
            self.ids = (0..self.cars.len()).collect();
        }
        let over = self.pursuit.over();
        let velocity = |c: &Car| {
            let (f, r) = c.axes();
            [0, 2].map(|k| f[k] * c.speed + r[k] * c.slide)
        };
        let v = velocity(player);
        (self.cars.iter().enumerate())
            .map(|(k, (_, d))| {
                let to = [0, 1, 2].map(|i| player.position[i] - d.car.position[i]);
                let distance = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
                let u = velocity(&d.car);
                let rel = [u[0] - v[0], u[1] - v[1]];
                let closing = if distance > 1e-3 {
                    (rel[0] * to[0] + rel[1] * to[2]) / distance
                } else {
                    0.0
                };
                SirenCue {
                    id: self.ids[k],
                    on: k < self.chasing && !over,
                    wrecked: k >= self.chasing && self.wear.get(k).is_some_and(|w| w.health <= 0.0),
                    distance,
                    relative_speed: rel[0].hypot(rel[1]),
                    closing,
                }
            })
            .collect()
    }

    /// The distance from the nearest chasing cop to `player`, metres (infinite with
    /// none chasing).
    pub fn gap(&self, player: &Car) -> f32 {
        (self.cars[..self.chasing].iter())
            .map(|(_, d)| pursuit::distance(d.car.position, player.position))
            .fold(f32::INFINITY, f32::min)
    }

    /// The escalation level the pursuit's score has reached (1 without the tables).
    pub fn level(&self) -> usize {
        (self.escalation.as_ref()).map_or(1, |e| e.level(self.pursuit.score))
    }

    /// How many cars the escalation wants chasing now, the level's and the last
    /// wave's (at least one, at most those placed).
    pub fn wanted(&self) -> usize {
        let n =
            (self.escalation.as_ref()).map_or(1, |e| e.cars(self.pursuit.score, self.night).len());
        (n + self.wave_extra)
            .clamp(1, self.cars.len().max(1))
            .min(self.cars.len())
    }

    /// Runs the wave clock one [`TICK`] of chase: every `TimeBetweenWaves` seconds at
    /// the level reached, a wave brings the chase back up to the level's cars and
    /// `NumberOfWaveCops` more, even right after a takedown (decided by Claude: the data names the wave's size and period, not whether waves
    /// pile up; refilling keeps a long chase hard without an endless swarm). Returns
    /// the wave's line when one comes.
    pub fn wave(&mut self) -> Option<String> {
        if self.pursuit.over() {
            return None;
        }
        let e = self.escalation.as_ref()?;
        let wave = e.wave(self.pursuit.score, self.night);
        if !wave.sends() {
            self.wave_clock = 0.0;
            return None;
        }
        self.wave_clock += TICK;
        if self.wave_clock < wave.every {
            return None;
        }
        self.wave_clock = 0.0;
        self.wave_extra = wave.cops as usize;
        self.held_back = 0.0;
        Some(format!(
            "pursuit: heat {}, a wave of {} cops sent after {:.0} s",
            self.pursuit.level(),
            wave.cops,
            wave.every
        ))
    }

    /// After a pursuit is over, starts another behind `player`: those the last left
    /// standing parked, every car repaired, and the cops the new one's start sends
    /// joining behind. An escape carries its heat into the next (as Heat's night
    /// does), a bust starts again from none. The line saying it started; none, and
    /// nothing changed, while the pursuit runs.
    pub fn rearm(&mut self, player: &Car) -> Option<String> {
        let carried = match self.pursuit.phase {
            Phase::Escaped => self.pursuit.score,
            Phase::Busted => 0,
            _ => return None,
        };
        let mut pursuit = Pursuit::with(self.pursuit.rules.take());
        pursuit.least = self.pursuit.least;
        let carry = pursuit.carry(carried);
        self.pursuit = pursuit;
        for (_, d) in &mut self.cars {
            d.lights = None;
        }
        for w in &mut self.wear {
            *w = Wear::full(w.full);
        }
        self.chasing = 0;
        (self.held_back, self.wave_clock, self.wave_extra) = (0.0, 0.0, 0);
        self.calls.clear();
        self.quiet = f32::INFINITY;
        self.reinforce(player, true);
        let first = self.cars.first().map_or(vehicle::COP_CAR, |(_, d)| &d.name);
        let start = self.pursuit.start_line(first, self.gap(player));
        Some(carry.map_or(start.clone(), |c| format!("{start}\n{c}")))
    }

    /// Brings in the cars the escalation wants that aren't chasing yet, repaired
    /// (none for [`REJOIN_TIME`] after a takedown), each
    /// [`COP_BEHIND`] metres behind `player` and [`COP_SPACING`] more than the one
    /// joining before it, facing its way; says so on stderr unless `quiet` (the
    /// pursuit's start). None join once the pursuit is over. Returns how many chase.
    pub fn reinforce(&mut self, player: &Car, quiet: bool) -> usize {
        if self.pursuit.over() || self.held_back > 0.0 {
            return self.chasing;
        }
        let wanted = self.wanted();
        let (forward, _) = player.axes();
        let p = player.position;
        let mut behind = COP_BEHIND;
        self.wear.resize(self.cars.len(), Wear::default());
        while self.chasing < wanted {
            let w = &mut self.wear[self.chasing];
            *w = Wear::full(w.full);
            let (tag, d) = &mut self.cars[self.chasing];
            // From above, so it lands on the road behind, not under it.
            let start = [0, 1, 2].map(|k| p[k] - forward[k] * behind + [0.0, 2.0, 0.0][k]);
            d.put(start, player.heading);
            // Its bar starts flashing as it joins, every other cop a cycle on, so two
            // side by side show red and blue (decided by Claude).
            d.lights = Some(BAR_CYCLE * (self.chasing % 2) as f32);
            self.chasing += 1;
            behind += COP_SPACING;
            if !quiet {
                eprintln!(
                    "pursuit: heat {}, {tag} joins ({}), {} cops chasing",
                    self.pursuit.level(),
                    d.name,
                    self.chasing
                );
            }
        }
        self.chasing
    }

    /// One [`TICK`]: its moments called in on the radio ([`Cops::take_calls`]); cars
    /// join as the heat climbs, each chasing one drives (or pulls
    /// up once the pursuit is over: in reverse the throttle brakes) and meets the
    /// player and the others, and the pursuit runs on the nearest's distance; its end
    /// is paid into `career`.
    fn tick(&mut self, player: Meeting, career: &mut Option<crate::career::Career>) {
        let Meeting {
            car: target,
            body,
            handling,
        } = player;
        self.held_back = (self.held_back - TICK).max(0.0);
        self.quiet += TICK;
        self.player = Some(*target);
        self.number();
        let lead = self.lead();
        // Its first tick: the lead unit calls the pursuit in.
        if self.pursuit.ticks == 0 && !self.pursuit.over() {
            self.call(radio::PURSUIT_START, lead);
        }
        let level = self.pursuit.level();
        if let Some(line) = self.wave() {
            eprintln!("{line}");
        }
        // Cars joining together are called in once, by the last of them.
        let before = self.chasing;
        self.reinforce(target, false);
        if self.chasing > before {
            self.call(radio::ARRIVED, self.ids[self.chasing - 1]);
        }
        let over = self.pursuit.over();
        let wanted = (self.escalation.as_ref())
            .is_some_and(|e| e.helicopter(self.pursuit.score, self.night));
        if let Some(h) = &mut self.helicopter {
            let (state, arrived) = (h.state, h.arrived);
            if let Some(line) = h.tick(target, wanted, over) {
                eprintln!("{line}");
            }
            use crate::heli::State;
            let event = match (state, h.state) {
                (State::Parked, State::Following) => Some(radio::HELI_SENT),
                (State::Following, State::Departing(_)) => Some(radio::HELI_LEAVES),
                (State::Following, State::Following) if h.arrived && !arrived => {
                    Some(radio::HELI_ARRIVES)
                }
                _ => None,
            };
            if let Some(e) = event {
                self.call(e, lead);
            }
        }
        self.wear.resize(self.cars.len(), Wear::default());
        let mut wrecked = Vec::new();
        // The side call this tick, the car's index and why lost, and a car whose
        // health ran low (called once, past the gap).
        let mut side: Option<(&'static str, usize, u32)> = None;
        let mut low = None;
        let chasing = &mut self.cars[..self.chasing];
        for (k, (_, d)) in chasing.iter_mut().enumerate() {
            let held = if over {
                let v = d.car.speed;
                Input {
                    brake: if v >= STOPPED { 1.0 } else { 0.0 },
                    throttle: if v <= -STOPPED { 1.0 } else { 0.0 },
                    steer: 0.0,
                    nitrous: false,
                }
            } else {
                pursuit::chase(&d.car, &d.handling, target)
            };
            d.tick(held);
            d.lights = Some(d.lights.unwrap_or(0.0) + TICK);
            let speed = target.speed;
            let contact = collide_cars(
                Meeting {
                    car: target,
                    body,
                    handling,
                },
                Meeting {
                    car: &mut d.car,
                    body: &d.body,
                    handling: &d.handling,
                },
            );
            let w = &mut self.wear[k];
            w.since_hit += TICK;
            if let Some(c) = contact
                && !w.touching
            {
                if let Some(line) = self.pursuit.hit(speed) {
                    eprintln!("{line}");
                }
                // Its blow: the contact's normal points from the cop to the player.
                let kind = blow(&d.car, target, c.normal);
                if !over && c.closing >= CALL_CLOSING && side.is_none() {
                    side = collision_call(kind).map(|e| (e, k, 0));
                }
                if let Some(g) = &self.damage
                    && !over
                    && w.since_hit >= g.between_hits
                {
                    let damage = g.damage(kind, c.closing);
                    if damage >= LEAST_DAMAGE {
                        w.since_hit = 0.0;
                        w.health -= damage;
                        eprintln!(
                            "pursuit: {} takes {damage:.0} ({kind:?} at {:.0} km/h), {:.0} left",
                            d.name,
                            c.closing * damage::KMH_PER_MS,
                            w.health.max(0.0)
                        );
                        if w.health <= 0.0 {
                            wrecked.push(k);
                        } else if w.health < LOW_HEALTH * w.full && !w.low_said {
                            w.low_said = true;
                            low = Some(k);
                        }
                    }
                }
            }
            w.touching = contact.is_some();
        }
        for i in 1..chasing.len() {
            let (before, rest) = chasing.split_at_mut(i);
            let b = &mut rest[0].1;
            for (_, a) in before.iter_mut() {
                collide_cars(
                    Meeting {
                        car: &mut a.car,
                        body: &a.body,
                        handling: &a.handling,
                    },
                    Meeting {
                        car: &mut b.car,
                        body: &b.body,
                        handling: &b.handling,
                    },
                );
            }
        }
        // A cop left more than the range behind while another has the player calls
        // itself lost, once until it is back within half the range.
        let has_player = self.gap(target) <= pursuit::RANGE;
        for k in 0..self.chasing {
            let gap = pursuit::distance(self.cars[k].1.car.position, target.position);
            let w = &mut self.wear[k];
            if gap < pursuit::RANGE / 2.0 {
                w.lost = false;
            } else if !over && has_player && gap > pursuit::RANGE && !w.lost && side.is_none() {
                side = Some((radio::LOST, k, cop_radio::FELL_BEHIND));
            }
        }
        if let Some(k) = low {
            self.call(radio::HEALTH_LOW, self.ids[k]);
            self.quiet = 0.0;
        } else if let Some((event, k, reason)) = side
            && self.quiet >= CHATTER_GAP
        {
            if event == radio::LOST {
                self.wear[k].lost = true;
            }
            self.call_lost(event, self.ids[k], reason);
            self.quiet = 0.0;
        }
        // Wrecked: out of the chase, parked where it stopped (drawn out of sight).
        for &k in wrecked.iter().rev() {
            if let Some(line) = self.pursuit.takedown() {
                eprintln!("{line}");
            }
            // Every other wreck the cop says it was taken out, the rest disabled.
            if self.pursuit.takedowns.is_multiple_of(2) {
                self.call_lost(radio::LOST, self.ids[k], cop_radio::TAKEN_OUT);
            } else {
                self.call(radio::DISABLED, self.ids[k]);
            }
            self.chasing -= 1;
            self.cars[k].1.lights = None;
            self.cars.swap(k, self.chasing);
            self.wear.swap(k, self.chasing);
            if self.ids.len() == self.cars.len() {
                self.ids.swap(k, self.chasing);
            }
            self.wear[self.chasing].touching = false;
            self.held_back = REJOIN_TIME;
            eprintln!(
                "pursuit: {} wrecked, {} cops chasing",
                self.cars[self.chasing].1.name, self.chasing
            );
        }
        let gap = self.gap(target);
        let phase = self.pursuit.phase;
        let (held, busting) = (self.pursuit.held(), self.pursuit.busting);
        let line = self.pursuit.tick(gap, target.speed);
        let event = match (phase, self.pursuit.phase) {
            (Phase::Busted, _) | (Phase::Escaped, _) => None,
            (_, Phase::Busted) => Some(radio::BUSTED),
            (_, Phase::Escaped) => Some(radio::ESCAPED),
            (Phase::Search(_), Phase::Chase) => Some(radio::FOUND),
            (Phase::Chase | Phase::OutOfRange(_), Phase::Search(_)) => Some(radio::SEARCH),
            _ => None,
        };
        if let Some(e) = event {
            self.call(e, lead);
        }
        // The busting begun, run out without a bust, and a heat level up.
        if !self.pursuit.over() {
            let p = &self.pursuit;
            if p.held() && !held {
                self.call(radio::BUSTING, lead);
            } else if busting > 0.0 && p.busting == 0.0 && !p.held() {
                self.call(radio::BUSTING_FAILED, lead);
            }
            if self.pursuit.level() > level {
                self.call(radio::ESCALATION, lead);
            }
        }
        if let Some(line) = line {
            eprintln!("{line}");
            if let Some(c) = career {
                let p = &self.pursuit;
                match p.phase {
                    pursuit::Phase::Busted => eprintln!("{}", c.busted(p.level())),
                    pursuit::Phase::Escaped => {
                        let line = c.escaped(p.escape_rep(), p.score, p.level(), self.night);
                        eprintln!("{line}");
                    }
                    _ => {}
                }
            }
        }
        let (level, night, chasing) = (self.level(), self.night, !self.pursuit.over());
        if let Some(r) = &mut self.roadblocks {
            let player = Meeting {
                car: target,
                body,
                handling,
            };
            for line in r.tick(player, level, night, chasing) {
                eprintln!("{line}");
            }
        }
    }

    /// Each car's instances: the chasing ones where they are, the rest parked
    /// [`PARKED_DEPTH`] below.
    pub fn instances(&self) -> Vec<(usize, Instance, Bounds)> {
        let mut out = Vec::new();
        for (k, (_, d)) in self.cars.iter().enumerate() {
            let mut own = d.instances();
            if k >= self.chasing {
                for (_, instance, _) in &mut own {
                    // The translation's y.
                    instance[7] -= PARKED_DEPTH;
                }
            }
            out.extend(own);
        }
        if let Some(r) = &self.roadblocks {
            out.extend(r.instances());
        }
        if let Some(h) = &self.helicopter {
            out.extend(h.instances());
        }
        out
    }
}

/// A car put together in the scene, not yet standing anywhere ([`Driving::standing`]).
#[derive(Debug, Clone)]
pub(crate) struct Fitted {
    /// The car, its baked wheels among its parts ([`baked_wheels`]).
    car: vehicle::Car,
    ride: f32,
    body: Body,
    pieces: Vec<Piece>,
    /// The parts bought for it, in its handling already ([`fit_parts`]).
    pub(crate) bought: Bought,
}

impl Fitted {
    /// Its car's model, as its engine sound is named.
    pub(crate) fn name(&self) -> &str {
        &self.car.name
    }

    /// Reads `car`'s meshes and adds them to `scene`, as [`Driving::placed_with`] does.
    pub(crate) fn new(
        meshes: &mut Meshes,
        mut shaders: Option<&mut carshaders::Shaders>,
        scene: &mut Scene,
        car: &vehicle::Car,
    ) -> Result<Self, String> {
        let mut car = car.clone();
        let mut painted = dressed(meshes, &car.mesh, shaders.as_deref_mut(), &car)
            .map_err(|e| format!("{}: {e}", car.mesh.name))?;
        let baked = baked_wheels(&mut painted, &mut car);
        let ride = car.ride_height();
        let spin = vec![0.0; car.wheels.len()];
        let mut pieces = Vec::new();
        let mut put = |name: &str,
                       model: scene::Model,
                       transform: &Transform,
                       part: Option<usize>|
         -> Result<(), String> {
            // A light bar's bulbs are placed apart, once per phase: the sections
            // whose vertex colours say which colour each bulb takes (not the
            // unnamed ones, positions alone, that share their material).
            let switches = model.switches;
            let (bulbs, rest): (Vec<_>, Vec<_>) = (model.sections.into_iter()).partition(|s| {
                matches!(s.shading, Shading::CopLight(_)) && s.geometry.colours.is_some()
            });
            let mut models = Vec::new();
            if !rest.is_empty() || bulbs.is_empty() {
                models.push((
                    None,
                    scene::Model {
                        sections: rest,
                        switches,
                    },
                ));
            }
            if !bulbs.is_empty() {
                for b in Bar::ALL {
                    let mut sections = bulbs.clone();
                    for s in &mut sections {
                        if let Shading::CopLight(c) = &mut s.shading {
                            c.lights = b.lights();
                        }
                    }
                    models.push((Some(b), scene::Model { sections, switches }));
                }
            }
            for (bar, model) in models {
                let instance = scene::place(scene, name, model, transform)
                    .ok_or_else(|| format!("{name}: no triangles"))?;
                let local = cull::local_bounds(scene, instance).ok_or("no box")?;
                pieces.push(Piece {
                    instance,
                    local,
                    part,
                    bar,
                });
            }
            Ok(())
        };
        put(&car.mesh.name, painted, &Transform::IDENTITY, None)?;
        for (k, p) in car.parts.iter().enumerate() {
            let t = place_part(p, &car.wheels, 0.0, &spin);
            // A part that can't be drawn is left off, not the car.
            let drawn = dressed(meshes, &p.mesh, shaders.as_deref_mut(), &car)
                .map_err(|e| format!("{}: {e}", p.mesh.name))
                .and_then(|model| put(&p.mesh.name, model, &t, Some(k)));
            if let Err(e) = drawn {
                eprintln!("  car part left off: {e}");
            }
        }
        for (p, model) in baked {
            let t = place_part(&p, &car.wheels, 0.0, &spin);
            put(&p.mesh.name, model, &t, Some(car.parts.len()))?;
            car.parts.push(p);
        }
        // The body and its parts, wheels and all, as fitted: what hits a wall.
        let mut reach = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
        for piece in &pieces {
            let t = match piece.part.and_then(|k| car.parts.get(k)) {
                Some(p) => place_part(p, &car.wheels, 0.0, &spin),
                None => Transform::IDENTITY,
            };
            for corner in 0..8 {
                let v = [0, 1, 2].map(|k| piece.local[(corner >> k) & 1][k]);
                let mut w = [0, 1, 2]
                    .map(|k| t.right[k] * v[0] + t.up[k] * v[1] + t.forward[k] * v[2] + t.trans[k]);
                // From the mesh's space to the car's, +x its right.
                w[0] = -w[0];
                for k in 0..3 {
                    reach[0][k] = reach[0][k].min(w[k]);
                    reach[1][k] = reach[1][k].max(w[k]);
                }
            }
        }
        Ok(Self {
            ride,
            body: Body::of(reach, ride),
            car,
            pieces,
            bought: Bought::new(),
        })
    }

    /// Another such car in `scene`, in `paint`, drawn from the same meshes
    /// ([`scene::place_again`]); `None` when the scene doesn't have this one.
    pub(crate) fn again(&self, scene: &mut Scene, paint: Option<[f32; 3]>) -> Option<Self> {
        let mut new = self.clone();
        new.car.paint = paint;
        for piece in &mut new.pieces {
            piece.instance = scene::place_again(scene, piece.instance, paint)?;
        }
        Some(new)
    }
}

/// The model of `mesh`, one of `car`'s, its materials filled in from `shaders` with
/// the car's paint, livery and window tint where given.
pub(crate) fn dressed(
    meshes: &mut Meshes,
    mesh: &frostbite::level::Mesh,
    shaders: Option<&mut carshaders::Shaders>,
    car: &vehicle::Car,
) -> frostbite::Result<scene::Model> {
    let mut plan = scene::plan(meshes, mesh)?;
    let store = meshes.store();
    if let Some(shaders) = shaders {
        let look = carshaders::Look {
            paint: car.paint,
            material: car.paint_material,
            livery: car.livery,
            window_tint: car.window_tint,
        };
        for m in &mut plan.materials {
            let shader = m
                .shader
                .and_then(|g| store.partition_name(&g))
                .unwrap_or("");
            let shader = shader.to_owned();
            shaders.fill(m, &shader, &look, |name| carshaders::partition(store, name));
        }
    }
    scene::decode(
        plan,
        &mut store.entries()?,
        store,
        scene::ShaderTextures::default(),
    )
}

/// Takes a traffic car's wheels out of its body's `model`, whose mesh holds them heaped
/// at its origin ([`vehicle::wheel_of_part`]): each as a part of `car` that goes round
/// with its wheel, and its model. Their wheels take the radii they are modelled at.
/// None for any other car.
pub(crate) fn baked_wheels(
    model: &mut scene::Model,
    car: &mut vehicle::Car,
) -> Vec<(Part, scene::Model)> {
    if !vehicle::TRAFFIC_CARS.contains(&car.name.as_str()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for part in 1..=4 {
        let Some(w) = vehicle::wheel_of_part(part, &car.wheels) else {
            continue;
        };
        let taken = model.take_parts(|p| p == part);
        let radius = (taken.sections.iter())
            .flat_map(|s| &s.geometry.positions)
            .map(|p| p[1].abs())
            .fold(0.0, f32::max);
        if radius <= 0.0 || !radius.is_finite() {
            continue;
        }
        car.wheels[w].radius = radius;
        let part = Part {
            mesh: car.mesh.clone(),
            transform: Transform::IDENTITY,
            wheel: Some(w),
            spins: true,
        };
        out.push((part, taken));
    }
    out
}

/// Which of [`Car::travel`]'s corners `wheel` is at: front left, front right, rear
/// left, rear right; a car mesh's +x is its left (see [`Car::transform`]).
fn corner(wheel: &Wheel) -> usize {
    let axle = if wheel.front { 0 } else { 2 };
    axle + usize::from(wheel.centre[0] < 0.0)
}

/// Where a car's meshes are drawn: [`Car::transform`] raised `ride` metres.
pub(crate) fn drawn(car: &Car, ride: f32) -> Transform {
    raised(car.transform(), ride)
}

/// `t` moved `ride` metres along its up.
fn raised(mut t: Transform, ride: f32) -> Transform {
    t.trans = [0, 1, 2].map(|k| t.trans[k] + t.up[k] * ride);
    t
}

/// Where `part` is in the car mesh's space (+x the car's left, see [`Car::transform`]): a
/// wheel's part turned `spin` (radians, by wheel) about the axle if it spins, then
/// `steer` degrees about up if its wheel is a front one (positive towards the car's
/// right, as [`Car::steer`]), at its wheel's centre; any other part where it is fitted.
pub fn place_part(part: &Part, wheels: &[Wheel], steer: f32, spin: &[f32]) -> Transform {
    let Some((w, wheel)) = part.wheel.and_then(|w| Some((w, wheels.get(w)?))) else {
        return part.transform;
    };
    let mut t = part.transform;
    if part.spins {
        // Rolling forward (+z), the top of the wheel goes forward: y towards z.
        let (s, c) = spin.get(w).copied().unwrap_or(0.0).sin_cos();
        t = t.then(&Transform {
            right: [1.0, 0.0, 0.0],
            up: [0.0, c, s],
            forward: [0.0, -s, c],
            trans: [0.0; 3],
        });
    }
    if wheel.front {
        // Positive towards the car's right: from +z towards the mesh's -x.
        let (s, c) = (-steer).to_radians().sin_cos();
        t = t.then(&Transform {
            right: [c, 0.0, -s],
            up: [0.0, 1.0, 0.0],
            forward: [s, 0.0, c],
            trans: [0.0; 3],
        });
    }
    t.trans = [0, 1, 2].map(|k| t.trans[k] + wheel.centre[k]);
    t
}

/// Where the car is and how it moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Car {
    /// Its centre of mass on the level (the drawn car's origin is taken to be there),
    /// its height that of the ground it stands on at rest: the body rises and sinks
    /// on its springs ([`Car::suspend`]).
    pub position: [f32; 3],
    /// The body's speed up, m/s.
    pub climb: f32,
    /// The body's pitch, radians, nose up; and how fast it pitches, rad/s.
    pub pitch: f32,
    pub pitch_rate: f32,
    /// The body's roll, radians, its right side up; and how fast it rolls, rad/s.
    pub roll: f32,
    pub roll_rate: f32,
    /// The ground's slope under the wheels at the last [`Car::suspend`], as sines:
    /// along the heading (nose up) and across it (right side up). Its weight pulls
    /// the car down it in [`Car::step`].
    pub slope: [f32; 2],
    /// How far each wheel's spring is compressed past where it stands at rest,
    /// metres (negative extended), front left, front right, rear left, rear right.
    pub travel: [f32; 4],
    /// Degrees from +z towards +x, as the camera's yaw: it falls turning right.
    pub heading: f32,
    /// Its velocity along the heading, in m/s; negative in reverse.
    pub speed: f32,
    /// Its velocity to its right, in m/s: sliding.
    pub slide: f32,
    /// How fast it turns, degrees per second, positive as the heading grows.
    pub yaw_rate: f32,
    /// Its acceleration along the heading and to its right at the last step, m/s².
    pub accel: [f32; 2],
    /// The front wheels' turn, in degrees; positive is right.
    pub steer: f32,
    /// The gear engaged: 1 is first, -1 reverse.
    pub gear: i8,
    /// Seconds left of a gear change, when nothing drives.
    pub shifting: f32,
    /// The engine's speed, rpm.
    pub rpm: f32,
    /// Each tyre's spin ratio at the last step, front left, front right, rear left,
    /// rear right: 0 rolling, 1 spinning or locked.
    pub spin: [f32; 4],
    /// Each tyre's slip angle at the last step, degrees, in the same order.
    pub slip: [f32; 4],
    /// Seconds until each tyre, burst, is whole again (0 whole), in the same order:
    /// a burst one rolls on its rim ([`RIM_GRIP`], [`rim_drag`]).
    pub burst: [f32; 4],
    /// How far each corner sinks while its tyre is burst, metres, in the same order
    /// ([`flats`]): its wheel sits lower on its rim.
    pub flat: [f32; 4],
    /// The fastest a point of the car closed on a wall and on a car, m/s, and slid
    /// along a wall, since this was last taken ([`Driving::take_blow`]): what a blow
    /// and a scrape sound by.
    pub blow: Blows,
    /// Whether it hit a wall or a car since a drift trial last asked.
    pub struck: bool,
    /// Its nitrous.
    pub tank: Tank,
}

/// A car's nitrous as it is driven ([`Car::step`]), its tuning in [`Handling::nitrous`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tank {
    /// How much of all the tanks hold is gone: 0 full.
    pub used: f32,
    /// While it burns, seconds since it was fired and how much this shot has left.
    pub burning: Option<[f32; 2]>,
    /// Whether it was held at the last step: a new press fires it.
    held: bool,
}

impl Tank {
    /// A step of `dt` seconds at `mph` of the tank `n`, `held` or not and `ready` to be
    /// fired or not: what it pushes, N, and the share it adds to the engine's torque. A
    /// press fires it: a one-shot only with a whole tank, which it burns out; any other
    /// with whatever is left, for as long as it is held. Not burning, it refills.
    fn step(&mut self, n: &Nitrous, held: bool, ready: bool, mph: f32, dt: f32) -> (f32, f32) {
        let pressed = held && !self.held;
        self.held = held;
        let left = n.full() - self.used;
        let shot = if n.one_shot { n.capacity } else { left };
        if self.burning.is_none() && pressed && ready && left > 0.0 && left >= shot {
            self.burning = Some([0.0, shot]);
        }
        if !n.one_shot && !held {
            self.burning = None;
        }
        let Some([since, shot]) = self.burning else {
            self.used = (self.used - n.recharge.at(mph).max(0.0) * dt).max(0.0);
            return (0.0, 0.0);
        };
        let burnt = (n.flow.at(since).max(0.0) * dt).min(shot);
        self.used = (self.used + burnt).min(n.full());
        self.burning = (shot > burnt).then_some([since + dt, shot - burnt]);
        (n.force.at(mph).max(0.0), n.torque)
    }
}

/// The fastest blows against a wall and against a car, closing speeds in m/s, and the
/// fastest the car's touching point slid along a wall, m/s (0 for none); how many of
/// its tyres burst, and how many were whole again.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Blows {
    pub wall: f32,
    pub car: f32,
    pub scrape: f32,
    /// Where on the level (x, z) the hardest of them touched; none for no blow.
    pub at: Option<[f32; 2]>,
    pub bursts: u32,
    pub reinflated: u32,
}

/// Whether a tyre `whole` before is now `burst` (seconds to reinflate, 0 whole).
fn newly_burst(whole: [bool; 4], burst: [f32; 4]) -> bool {
    whole.iter().zip(burst).any(|(&w, b)| w && b > 0.0)
}

/// `x`'s sign, 0 for 0 (where `signum` gives 1).
fn sign(x: f32) -> f32 {
    if x == 0.0 { 0.0 } else { x.signum() }
}

/// The physics' fixed time step, in seconds: [`Driving::step`] moves the car in ticks
/// of this, whatever the frame time, so a run is the same at any frame rate.
pub const TICK: f32 = 1.0 / 120.0;
/// Below this speed, in m/s, a tyre's slip angle is taken against this speed instead,
/// so a car barely moving doesn't see huge angles from small sideways creep.
pub const SLIP_SPEED: f32 = 2.0;

impl Car {
    pub fn new(position: [f32; 3], heading: f32) -> Self {
        Self {
            position,
            climb: 0.0,
            pitch: 0.0,
            pitch_rate: 0.0,
            roll: 0.0,
            roll_rate: 0.0,
            slope: [0.0; 2],
            travel: [0.0; 4],
            heading,
            speed: 0.0,
            slide: 0.0,
            yaw_rate: 0.0,
            accel: [0.0; 2],
            steer: 0.0,
            gear: 1,
            shifting: 0.0,
            rpm: 0.0,
            spin: [0.0; 4],
            slip: [0.0; 4],
            burst: [0.0; 4],
            flat: [0.0; 4],
            blow: Blows::default(),
            struck: false,
            tank: Tank::default(),
        }
    }

    /// Where each wheel of the car `h` meets the ground on the level, x and z, front
    /// left, front right, rear left, rear right.
    pub fn wheel_points(&self, h: &Handling) -> [[f32; 2]; 4] {
        let wheels = Wheels::of(h, self.speed.abs() / MPH);
        let (f, r) = self.axes();
        wheels.at.map(|[x, z]| {
            [
                self.position[0] + f[0] * z + r[0] * x,
                self.position[2] + f[2] * z + r[2] * x,
            ]
        })
    }

    /// Bursts tyre `k` (front left, front right, rear left, rear right), to reinflate
    /// in [`REINFLATE`] seconds; whether it was whole.
    pub fn burst_tyre(&mut self, k: usize) -> bool {
        let Some(b) = self.burst.get_mut(k) else {
            return false;
        };
        let whole = *b == 0.0;
        if whole {
            *b = REINFLATE;
            self.blow.bursts += 1;
        }
        whole
    }

    /// Where each tyre of the car `h` touches the ground, in the world, front left,
    /// front right, rear left, rear right.
    pub fn tyres(&self, h: &Handling) -> [[f32; 3]; 4] {
        let (forward, right) = self.axes();
        let wheels = Wheels::of(h, self.speed.abs() / MPH);
        wheels.at.map(|[x, z]| {
            [
                self.position[0] + right[0] * x + forward[0] * z,
                self.position[1],
                self.position[2] + right[2] * x + forward[2] * z,
            ]
        })
    }

    /// The car's forward and right directions on the level.
    pub fn axes(&self) -> ([f32; 3], [f32; 3]) {
        let (s, c) = self.heading.to_radians().sin_cos();
        ([s, 0.0, c], [-c, 0.0, s])
    }

    /// Moves the car `dt` seconds (best [`TICK`]) with `input` held, as a rigid body
    /// on four tyres. The engine's torque at its speed goes through the gear and final
    /// drive, an automatic gearbox shifting at the tuning's engine speeds, split
    /// between the axles by the torque split; the brakes' torque, held to what each
    /// tyre can take (anti-lock), and off the throttle the engine's friction slow
    /// it, with drag and rolling resistance. Each tyre pushes along itself as its
    /// grip at its spin ratio allows, spinning up when asked for more, and across
    /// itself as its grip at its slip angle allows, each taking from the other as its
    /// tuning says, on its share of the weight by the tuning's front weight bias at
    /// this speed (no load transfer: see DECISIONS "2026-12-04: The driven car's tyres
    /// and body"). Its weight (by the tuning's `GravityScale`) pulls it down the
    /// ground's slope ([`Car::slope`]): added
    /// to its velocity before the tyres and brakes act, so they can hold it there.
    /// Stopped, the brake held selects reverse, where it drives and the
    /// throttle brakes. Its nitrous, fired in a forward gear ([`Tank`]), pushes it along
    /// its heading and adds to the engine's torque.
    pub fn step(&mut self, h: &Handling, input: Input, dt: f32) {
        let p = &h.powertrain;
        let input = Input::default().with(input);
        // The weight's pull down the slope, first: what the tyres then do is
        // against the velocity it leaves, so a braked car stands on a hill.
        let g = G * h.powertrain.gravity;
        let [along, across] = self.slope.map(|s| if s.is_finite() { s } else { 0.0 });
        self.speed -= g * along * dt;
        self.slide -= g * across * dt;
        let u = self.speed;
        if u.abs() < STOPPED {
            if input.brake > input.throttle && self.gear > 0 {
                (self.gear, self.shifting) = (-1, 0.0);
            } else if input.throttle > input.brake && self.gear < 0 {
                (self.gear, self.shifting) = (1, 0.0);
            }
        }
        let reverse = self.gear < 0;
        // The pedals as one, towards the gear's way or against it; both floored
        // cancel, as the keys held together coast.
        let push = if reverse {
            input.brake - input.throttle
        } else {
            input.throttle - input.brake
        };
        let (drive, stop) = (push.max(0.0), (-push).max(0.0));

        let gear = p.gear(self.gear);
        let ratio = gear.ratio * p.final_drive;
        let r = p.wheel_radius;
        let rpm = (u.abs() / r * ratio * 60.0 / std::f32::consts::TAU).max(p.idle);
        self.rpm = rpm;
        if self.shifting > 0.0 {
            self.shifting = (self.shifting - dt).max(0.0);
        } else if !reverse {
            let n = usize::try_from(self.gear).unwrap_or(1);
            if drive > 0.0 && rpm >= gear.up_rpm && n < p.forward {
                (self.gear, self.shifting) = (self.gear + 1, p.change_time);
            } else if self.gear > 1 && rpm < gear.down_rpm {
                (self.gear, self.shifting) = (self.gear - 1, p.change_time);
            }
        }

        let (thrust, boost) = h.nitrous.as_ref().map_or((0.0, 0.0), |n| {
            (self.tank).step(n, input.nitrous, !reverse, u.abs() / MPH, dt)
        });

        // The engine at the driven wheels, N·m: driving towards the gear's way, or
        // off the throttle its friction, against the way the car rolls.
        let way = if reverse { -1.0 } else { 1.0 };
        let (mut engine, mut friction) = (0.0, 0.0);
        if self.shifting == 0.0 {
            if drive > 0.0 && rpm < p.max_rpm {
                let torque = p.pull(rpm) * (1.0 + boost);
                engine = way * drive * torque * LB_FT * ratio * gear.efficiency;
            } else if drive == 0.0 && u != 0.0 {
                let gear_number = f32::from(self.gear.max(0));
                let f = p.friction.at(rpm).min(0.0) * p.engine_braking.at(gear_number);
                friction = -f * LB_FT * ratio;
            }
        }

        let wanted = input.steer * h.max_steer / (1.0 + u.abs() / STEER_HALVED_AT);
        let turn = STEER_RATE * dt;
        self.steer += (wanted - self.steer).clamp(-turn, turn);

        for b in &mut self.burst {
            let was = *b;
            *b = (*b - dt).max(0.0);
            self.blow.reinflated += u32::from(was > 0.0 && *b == 0.0);
        }
        let m = h.mass;
        let mph = u.abs() / MPH;
        let wheels = Wheels::of(h, mph);
        // Here, turning right is positive: the heading falls.
        let omega = -self.yaw_rate.to_radians();
        let (mut force, mut torque) = ([0.0f32; 2], 0.0f32);
        for k in 0..4 {
            let axle = k / 2;
            let [x, z] = wheels.at[k];
            let load = wheels.load[k];
            // The wheel's velocity in the car's frame, then its own.
            let (vf, vr) = (u - omega * x, self.slide + omega * z);
            let delta = if axle == 0 {
                self.steer.to_radians()
            } else {
                0.0
            };
            let (sd, cd) = delta.sin_cos();
            let (along, across) = (vf * cd + vr * sd, -vf * sd + vr * cd);
            let angle = across.atan2(along.abs().max(SLIP_SPEED)).to_degrees();
            // What the wheel is asked to do, N along itself: its share of the
            // engine; its brake, rolling resistance and share of the engine's
            // friction against its rolling, none more than stops it this step.
            let drive_share = if axle == 0 {
                p.front_drive
            } else {
                1.0 - p.front_drive
            } / 2.0;
            let brake = if axle == 0 {
                p.front_brake.at(mph)
            } else {
                p.rear_brake.at(mph)
            } * LB_FT;
            let tyre = &p.tyres[axle];
            // A burst tyre's wheel grips as its rim does and drags.
            let burst = self.burst[k] > 0.0;
            let [rim_long, rim_lat] = if burst { RIM_GRIP } else { [1.0, 1.0] };
            let rim = if burst { rim_drag(angle) * load } else { 0.0 };
            // The anti-lock lets the brake take what the engine's friction and
            // the rolling leave of the tyre's most.
            let other = friction * drive_share / r + ROLLING * load + rim;
            let most = tyre.most(angle, true) * rim_long * load;
            let brake = (stop * brake / r).min((most - other).max(0.0));
            let resist = brake + other;
            let quarter = m / 4.0;
            let resist = resist.min(quarter * along.abs() / dt);
            let wanted = engine * drive_share / r - sign(along) * resist;
            let braking = along != 0.0 && sign(wanted) == -sign(along);
            let (long, spin) = if load > 0.0 {
                let slip = tyre.along(wanted / (load * rim_long), angle, braking);
                (sign(wanted) * slip.grip * rim_long * load, slip.spin)
            } else {
                (0.0, 0.0)
            };
            self.spin[k] = spin;
            self.slip[k] = angle;
            let grip = tyre.across(angle, spin, braking) * rim_lat * load;
            let lateral = -sign(angle) * grip.min(quarter * across.abs() / dt);
            // Back to the car's frame, and its turn about the centre of mass.
            let (ff, fr) = (long * cd - lateral * sd, long * sd + lateral * cd);
            force[0] += ff;
            force[1] += fr;
            torque += z * fr - x * ff;
        }
        // Drag against the velocity.
        let v2 = (u * u + self.slide * self.slide).sqrt();
        let drag = AIR / 2.0 * p.drag_area * v2;
        force[0] -= drag * u;
        force[1] -= drag * self.slide;
        force[0] += thrust;
        self.accel = force.map(|f| f / m);

        let [w, _, l] = p.inertia_box;
        let inertia = m * (w * w + l * l) / 12.0;
        let omega = omega + torque / inertia.max(1.0) * dt;
        // Integrated on the level, then seen from the new heading.
        let (forward, right) = self.axes();
        let next_u = u + self.accel[0] * dt;
        let next_w = self.slide + self.accel[1] * dt;
        let v = [0, 2].map(|k| forward[k] * next_u + right[k] * next_w);
        self.yaw_rate = -omega.to_degrees();
        self.heading = (self.heading + self.yaw_rate * dt).rem_euclid(360.0);
        let (forward, right) = self.axes();
        let mut speed = v[0] * forward[0] + v[1] * forward[2];
        self.slide = v[0] * right[0] + v[1] * right[2];
        // Resistance stops the car at rest rather than pushing it through.
        if engine == 0.0 && u != 0.0 && sign(speed) != sign(u) {
            speed = 0.0;
        }
        self.speed = speed.clamp(-h.top_speed, h.top_speed);
        self.position[0] += v[0] * dt;
        self.position[2] += v[1] * dt;
    }

    /// Keeps the car out of `surface`'s walls: each wall between [`CLIMB`] above
    /// the car's ground and its roof that `body`'s footprint overlaps pushes the car
    /// out of it the shortest way, and takes the car's velocity into it at the point
    /// of contact ([`RESTITUTION`] of it back), with [`WALL_FRICTION`] along it,
    /// turning the car as the blow's place says against its tuning's collision
    /// inertia box. A wall is seen in plan, across the car's height band: a
    /// segment. Where the ground on the car's side of it is higher than the car
    /// (up a slope, under its nose), the band starts [`CLIMB`] above that ground
    /// instead ([`ground_before`]): a road's skirt hanging under its own edge
    /// is no wall. Returns how many walls it touched.
    pub fn collide(&mut self, surface: &Surface, body: &Body, h: &Handling) -> usize {
        let (forward, right) = self.axes();
        let (f, r) = ([forward[0], forward[2]], [right[0], right[2]]);
        let y = self.position[1];
        let band = [y + CLIMB.max(body.bottom), y + body.top];
        if band[1] <= band[0] {
            return 0;
        }
        let at = |c: [f32; 2], p: [f32; 2]| {
            [
                c[0] + f[0] * p[1] + r[0] * p[0],
                c[1] + f[1] * p[1] + r[1] * p[0],
            ]
        };
        let centre = |car: &Car| at([car.position[0], car.position[2]], body.centre);
        let reach = body.half[0].hypot(body.half[1]) + 0.1;
        let c = centre(self);
        let walls = surface.walls_in([c[0] - reach, c[1] - reach], [c[0] + reach, c[1] + reach]);
        let (m, inertia) = mass_and_inertia(h);
        let mut touched = 0;
        for wall in walls {
            let Some(seg) = across(wall, band) else {
                continue;
            };
            let c = centre(self);
            if overlap(c, f, r, body.half, seg).is_none() {
                continue;
            }
            let ground = ground_before(surface, seg, c, y);
            let seg = if ground > y {
                let low = ground + CLIMB.max(body.bottom);
                let Some(seg) = across(wall, [low, band[1]]) else {
                    continue;
                };
                seg
            } else {
                seg
            };
            let Some((n, depth)) = overlap(c, f, r, body.half, seg) else {
                continue;
            };
            touched += 1;
            self.position[0] += n[0] * depth;
            self.position[2] += n[1] * depth;
            // Where the blow lands, from the centre of mass: the box's deepest point
            // into the wall, or the wall's end deepest into the box.
            let c = centre(self);
            let corner = [-1.0f32, 1.0]
                .iter()
                .flat_map(|&a| [-1.0f32, 1.0].map(|b| [a, b]))
                .map(|[a, b]| {
                    [
                        c[0] + (r[0] * a * body.half[0] + f[0] * b * body.half[1]),
                        c[1] + (r[1] * a * body.half[0] + f[1] * b * body.half[1]),
                    ]
                })
                .chain(seg)
                .filter(|p| inside(*p, c, f, r, body.half, 0.01))
                .min_by(|a, b| dot(*a, n).total_cmp(&dot(*b, n)))
                .unwrap_or(c);
            let arm = [corner[0] - self.position[0], corner[1] - self.position[2]];
            self.hit(n, arm, m, inertia);
        }
        touched
    }

    /// Sets the car's velocity on the level (x, z) and its turn, rad/s about up.
    fn set_motion(&mut self, v: [f32; 2], omega: f32) {
        let (forward, right) = self.axes();
        self.speed = v[0] * forward[0] + v[1] * forward[2];
        self.slide = v[0] * right[0] + v[1] * right[2];
        self.yaw_rate = omega.to_degrees();
    }

    /// The car's velocity on the level (x, z) and its turn, rad/s about up.
    pub(crate) fn motion(&self) -> ([f32; 2], f32) {
        let (forward, right) = self.axes();
        let v = [0, 2].map(|k| forward[k] * self.speed + right[k] * self.slide);
        (v, self.yaw_rate.to_radians())
    }

    /// Takes the car's velocity into the wall whose normal (out of it, towards the
    /// car) is `n`, at `arm` from its centre of mass: an impulse along `n` and one of
    /// friction along the wall, each turning it as well.
    fn hit(&mut self, n: [f32; 2], arm: [f32; 2], m: f32, inertia: f32) {
        let (mut v, mut omega) = self.motion();
        // A turn about up moves a point at (x, z) by (z, -x) per radian.
        let point = |v: [f32; 2], omega: f32| [v[0] + omega * arm[1], v[1] - omega * arm[0]];
        let lever = |d: [f32; 2]| arm[1] * d[0] - arm[0] * d[1];
        let push = |d: [f32; 2], j: f32, v: &mut [f32; 2], omega: &mut f32| {
            *v = [v[0] + d[0] * j / m, v[1] + d[1] * j / m];
            *omega += lever(d) * j / inertia;
        };
        let into = dot(point(v, omega), n);
        if into >= 0.0 {
            return;
        }
        if -into >= self.blow.wall {
            self.blow.at = Some([self.position[0] + arm[0], self.position[2] + arm[1]]);
        }
        self.blow.wall = self.blow.wall.max(-into);
        self.struck = true;
        let j = -(1.0 + RESTITUTION) * into / (1.0 / m + lever(n).powi(2) / inertia);
        push(n, j, &mut v, &mut omega);
        let t = [-n[1], n[0]];
        let along = dot(point(v, omega), t);
        let jt = (-along / (1.0 / m + lever(t).powi(2) / inertia))
            .clamp(-WALL_FRICTION * j, WALL_FRICTION * j);
        push(t, jt, &mut v, &mut omega);
        // What friction left of the slide is what scrapes.
        self.blow.scrape = self.blow.scrape.max(dot(point(v, omega), t).abs());
        self.set_motion(v, omega);
    }

    /// Rides the body `dt` seconds (best [`TICK`]) on its springs, dampers and
    /// anti-roll bars over `surface`: each wheel's spring is compressed by how far
    /// the ground under it is above where its corner of the body stands, and pushes
    /// the body up by the weight it carries at rest and its tuning's rates (the
    /// dampers against the body's own motion at that corner). The body heaves, and
    /// pitches and rolls against its inertia box, by the springs' push and its
    /// acceleration acting at its centre of mass's height (`ride` metres from the
    /// ground to its origin, plus the tuning's). A wheel extended past its travel
    /// hangs, pushing nothing; one compressed past it bottoms out, lifting the body.
    /// Where a wheel finds no surface, the ground under it is taken to be where the
    /// body stands, so a car off the surface keeps its height and levels out. The
    /// tyres' loads stay their shares of the weight (DECISIONS "No load transfer").
    pub fn suspend(&mut self, surface: &Surface, h: &Handling, ride: f32, dt: f32) {
        let s = &h.suspension;
        let mph = self.speed.abs() / MPH;
        let wheels = Wheels::of(h, mph);
        let (forward, right) = self.axes();
        let (sp, sr) = (self.pitch.sin(), self.roll.sin());
        let [x, y, z] = self.position;
        let mut ground = [0.0f32; 4];
        let mut compression = [0.0f32; 4];
        let mut under = [0.0f32; 4];
        for k in 0..4 {
            let [cx, cz] = wheels.at[k];
            let corner = y + cz * sp + cx * sr;
            let (px, pz) = (
                x + forward[0] * cz + right[0] * cx,
                z + forward[2] * cz + right[2] * cx,
            );
            ground[k] = surface.height(px, pz, corner + STEP).unwrap_or(y);
            under[k] = ground[k];
            // A burst tyre's wheel stands on its rim: as if the ground there were lower.
            if self.burst[k] > 0.0 {
                ground[k] -= self.flat[k];
            }
            compression[k] = ground[k] - corner;
        }
        self.slope = slope(&wheels.at, under);
        let (mut lift, mut pitching, mut rolling) = (0.0f32, 0.0f32, 0.0f32);
        for k in 0..4 {
            let axle = k / 2;
            let [cx, cz] = wheels.at[k];
            let c = compression[k];
            if c < -s.reach(axle) {
                continue;
            }
            let rate = -(self.climb + cz * self.pitch_rate + cx * self.roll_rate);
            let other = compression[k ^ 1];
            let push = wheels.load[k]
                + s.spring_force(axle, c)
                + s.damper_force(axle, mph, rate)
                + s.sway_rate(axle, mph) * (c - other);
            let push = push.max(0.0);
            lift += push;
            pitching += push * cz;
            rolling += push * cx;
        }
        let m = h.mass.max(1.0);
        let height = ride + s.cog;
        let [bw, bh, bl] = h.powertrain.inertia_box;
        let pitch_inertia = (m * (bh * bh + bl * bl) / 12.0).max(1.0);
        let roll_inertia = (m * (bw * bw + bh * bh) / 12.0).max(1.0);
        // Pushed forward at the wheels, the body's centre of mass, above them, is
        // left behind: the nose rises; pushed right, its right side rises.
        pitching += m * self.accel[0] * height;
        rolling += m * self.accel[1] * height;
        self.climb += (lift / m - G) * dt;
        self.pitch_rate += pitching / pitch_inertia * dt;
        self.roll_rate += rolling / roll_inertia * dt;
        self.position[1] += self.climb * dt;
        self.pitch = (self.pitch + self.pitch_rate * dt).clamp(-TILT, TILT);
        self.roll = (self.roll + self.roll_rate * dt).clamp(-TILT, TILT);
        // Bottomed out: the body is lifted to the end of the wheel's travel.
        let (sp, sr) = (self.pitch.sin(), self.roll.sin());
        let mut bottom = 0.0f32;
        for k in 0..4 {
            let [cx, cz] = wheels.at[k];
            let corner = self.position[1] + cz * sp + cx * sr;
            let c = ground[k] - corner;
            bottom = bottom.max(c - s.reach(k / 2));
            self.travel[k] = c.clamp(-s.reach(k / 2), s.reach(k / 2));
        }
        if bottom > 0.0 {
            self.position[1] += bottom;
            self.climb = self.climb.max(0.0);
        }
        let state = [
            self.climb,
            self.pitch_rate,
            self.roll_rate,
            self.position[1],
        ];
        if state.iter().any(|v| !v.is_finite()) {
            let mean = ground.iter().sum::<f32>() / 4.0;
            self.position[1] = if mean.is_finite() { mean } else { y };
            (self.climb, self.pitch, self.pitch_rate) = (0.0, 0.0, 0.0);
            (self.roll, self.roll_rate, self.travel) = (0.0, 0.0, [0.0; 4]);
        }
    }

    /// Where the drawn car is: at its position, facing its heading, pitched and
    /// rolled as its body is. A car mesh's +x is the car's left (the Crown Vic's
    /// steering wheel is at +x), so the transform's x axis runs there.
    pub fn transform(&self) -> Transform {
        let (forward, right) = self.axes();
        let (sp, cp) = self.pitch.sin_cos();
        let (sr, cr) = self.roll.sin_cos();
        let f = normalize([forward[0] * cp, sp, forward[2] * cp]);
        let r = normalize([right[0] * cr, sr, right[2] * cr]);
        let up = normalize(cross(r, f));
        let left = cross(up, f);
        Transform {
            right: left,
            up,
            forward: f,
            trans: self.position,
        }
    }

    /// The camera behind and above the car, looking at it: along its heading, or
    /// swung `orbit` degrees round it, looking that much to the right of its heading
    /// (90: from its left side).
    pub fn chase(&self, camera: &mut Camera, orbit: f32) {
        let yaw = self.heading - orbit;
        let (s, c) = yaw.to_radians().sin_cos();
        let [x, y, z] = self.position;
        camera.origin = [x - s * CHASE_BACK, y + CHASE_UP, z - c * CHASE_BACK];
        camera.yaw = yaw.rem_euclid(360.0);
        camera.pitch = CHASE_PITCH;
    }
}

/// The ground's slope under wheels at `at` (x right, z forward; front left, front
/// right, rear left, rear right) standing at heights `ground`, as sines along z (front
/// up) and along x (right up); level where the wheels give no length.
fn slope(at: &[[f32; 2]; 4], ground: [f32; 4]) -> [f32; 2] {
    let mean = |a: usize, b: usize, i: usize| (at[a][i] + at[b][i]) / 2.0;
    let rise = |a: usize, b: usize, c: usize, d: usize, i: usize| {
        let run = mean(a, b, i) - mean(c, d, i);
        let up = (ground[a] + ground[b] - ground[c] - ground[d]) / 2.0;
        let s = up / run.hypot(up);
        if run.abs() > 0.1 && s.is_finite() {
            s
        } else {
            0.0
        }
    };
    [rise(0, 1, 2, 3, 1), rise(1, 3, 0, 2, 0)]
}

/// The most the body pitches or rolls, radians: past this a car would tip over,
/// which isn't modelled.
pub const TILT: f32 = 0.5;

/// Where a car's wheels are and what each carries at rest, front left, front right,
/// rear left, rear right.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wheels {
    /// Right and forward of the centre of mass, metres.
    at: [[f32; 2]; 4],
    /// Its share of the weight by the tuning's front weight bias, N.
    load: [f32; 4],
}

impl Wheels {
    /// The wheels of the car `h` at `mph`: half its track either side and the axles
    /// so that the centre of mass carries the front weight bias on the front.
    fn of(h: &Handling, mph: f32) -> Self {
        let front = (h.powertrain.front_weight.at(mph) / 100.0).clamp(0.0, 1.0);
        let base = h.wheelbase.max(0.5);
        let track = h.half_track.max(0.3);
        // The more weight on the front, the nearer the centre is to the front axle.
        let axles = [(1.0 - front) * base, -front * base];
        let weight = h.mass * G;
        let share = [front, 1.0 - front];
        Self {
            at: [0, 1, 2, 3].map(|k| [if k % 2 == 1 { track } else { -track }, axles[k / 2]]),
            load: [0, 1, 2, 3].map(|k| weight * share[k / 2] / 2.0),
        }
    }
}

/// The lowest a wall stands above the car's ground and still stops it, in metres:
/// a kerb's face below this is driven over, onto its top (decided by Claude: about the tyres' sidewall).
pub const CLIMB: f32 = 0.25;
/// Of the car's speed into a wall, what comes back out of it (decided by Claude: the tuning's `VehicleVsVehicleBounceScalar` is 0.125 between cars;
/// nothing was found for walls).
pub const RESTITUTION: f32 = 0.1;
/// The friction between the car's body and a wall, of the blow (decided by Claude: painted metal on concrete).
pub const WALL_FRICTION: f32 = 0.3;

/// Of two cars' speed into each other, what comes back out (the tuning's
/// `VehicleVsVehicleBounceScalar`, 0.125 on the cars read).
pub const CAR_RESTITUTION: f32 = 0.125;
/// The friction between two cars' bodies, of the blow (decided by Claude: as [`WALL_FRICTION`]).
pub const CAR_FRICTION: f32 = 0.3;

/// The car `h`'s mass, kg, and its turning inertia about up from its tuning's
/// collision inertia box, kg m².
fn mass_and_inertia(h: &Handling) -> (f32, f32) {
    let m = h.mass.max(1.0);
    let [bw, _, bl] = h.powertrain.collision_box;
    (m, (m * (bw * bw + bl * bl) / 12.0).max(1.0))
}

/// Two cars' contact: how fast they closed at it (m/s, 0 if already parting), and
/// the way out of it, in plan (x, z), pointing from the second car to the first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    pub closing: f32,
    pub normal: [f32; 2],
}

/// One car of two meeting: its state, body and handling.
pub struct Meeting<'a> {
    pub car: &'a mut Car,
    pub body: &'a Body,
    pub handling: &'a Handling,
}

impl Meeting<'_> {
    /// The same car, to meet one more.
    pub fn again(&mut self) -> Meeting<'_> {
        Meeting {
            car: self.car,
            body: self.body,
            handling: self.handling,
        }
    }
}

/// Where `car`'s box is in plan: its centre and its forward and right axes.
pub(crate) fn plan(car: &Car, body: &Body) -> ([f32; 2], [f32; 2], [f32; 2]) {
    let (forward, right) = car.axes();
    let (f, r) = ([forward[0], forward[2]], [right[0], right[2]]);
    let c = [
        car.position[0] + f[0] * body.centre[1] + r[0] * body.centre[0],
        car.position[2] + f[1] * body.centre[1] + r[1] * body.centre[0],
    ];
    (c, f, r)
}

/// The corners of the box at `c` with axes `f`, `r` and half sizes `half`.
fn corners(c: [f32; 2], f: [f32; 2], r: [f32; 2], half: [f32; 2]) -> [[f32; 2]; 4] {
    [[-1.0f32, -1.0], [-1.0, 1.0], [1.0, -1.0], [1.0, 1.0]].map(|[a, b]| {
        [
            c[0] + r[0] * a * half[0] + f[0] * b * half[1],
            c[1] + r[1] * a * half[0] + f[1] * b * half[1],
        ]
    })
}

/// Two cars' bodies meeting, seen in plan as boxes where their height bands
/// overlap: they are pushed apart along the shortest way out, each by its share of
/// the depth (the heavier moves less), and their velocities into each other at the
/// point of contact are taken out ([`CAR_RESTITUTION`] of it back), with
/// [`CAR_FRICTION`] across it, an equal and opposite impulse on each that turns it
/// as the blow's place says against its collision inertia box: the impulse
/// [`Car::collide`] gives against a wall, between two bodies that both move.
/// Returns their contact if they touched.
pub fn collide_cars(a: Meeting, b: Meeting) -> Option<Contact> {
    let (ya, yb) = (a.car.position[1], b.car.position[1]);
    if ya + a.body.top <= yb + b.body.bottom || yb + b.body.top <= ya + a.body.bottom {
        return None;
    }
    let (ca, fa, ra) = plan(a.car, a.body);
    let (cb, fb, rb) = plan(b.car, b.body);
    let d = [ca[0] - cb[0], ca[1] - cb[1]];
    // The separating axes: each box's two; the shallowest overlap is the way out,
    // turned to point from b to a.
    let mut best: Option<([f32; 2], f32)> = None;
    for axis in [ra, fa, rb, fb] {
        let reach = |f: [f32; 2], r: [f32; 2], half: [f32; 2]| {
            half[0] * dot(axis, r).abs() + half[1] * dot(axis, f).abs()
        };
        let along = dot(d, axis);
        let depth = reach(fa, ra, a.body.half) + reach(fb, rb, b.body.half) - along.abs();
        if depth.is_nan() || depth <= 0.0 {
            return None;
        }
        let out = if along >= 0.0 {
            axis
        } else {
            [-axis[0], -axis[1]]
        };
        if best.is_none_or(|(_, d)| depth < d) {
            best = Some((out, depth));
        }
    }
    let (n, depth) = best?;
    let ((ma, ia), (mb, ib)) = (mass_and_inertia(a.handling), mass_and_inertia(b.handling));
    let (sa, sb) = (mb / (ma + mb), ma / (ma + mb));
    a.car.position[0] += n[0] * depth * sa;
    a.car.position[2] += n[1] * depth * sa;
    b.car.position[0] -= n[0] * depth * sb;
    b.car.position[2] -= n[1] * depth * sb;
    // Where the blow lands: amid the corners of either box inside the other (two
    // faces meeting square have two each, so the blow lands in their middle); else
    // midway between them.
    let (ca, fa, ra) = plan(a.car, a.body);
    let (cb, fb, rb) = plan(b.car, b.body);
    let inside_other: Vec<[f32; 2]> = (corners(ca, fa, ra, a.body.half).into_iter())
        .filter(|p| inside(*p, cb, fb, rb, b.body.half, 0.05))
        .chain(
            corners(cb, fb, rb, b.body.half)
                .into_iter()
                .filter(|p| inside(*p, ca, fa, ra, a.body.half, 0.05)),
        )
        .collect();
    let point = if inside_other.is_empty() {
        [(ca[0] + cb[0]) / 2.0, (ca[1] + cb[1]) / 2.0]
    } else {
        let k = inside_other.len() as f32;
        let sum = inside_other
            .iter()
            .fold([0.0, 0.0], |s, p| [s[0] + p[0], s[1] + p[1]]);
        [sum[0] / k, sum[1] / k]
    };
    let arm_a = [point[0] - a.car.position[0], point[1] - a.car.position[2]];
    let arm_b = [point[0] - b.car.position[0], point[1] - b.car.position[2]];
    let (mut va, mut wa) = a.car.motion();
    let (mut vb, mut wb) = b.car.motion();
    // A turn about up moves a point at (x, z) by (z, -x) per radian.
    let at = |v: [f32; 2], w: f32, arm: [f32; 2]| [v[0] + w * arm[1], v[1] - w * arm[0]];
    let lever = |arm: [f32; 2], d: [f32; 2]| arm[1] * d[0] - arm[0] * d[1];
    let relative = |va: [f32; 2], wa: f32, vb: [f32; 2], wb: f32| {
        let (pa, pb) = (at(va, wa, arm_a), at(vb, wb, arm_b));
        [pa[0] - pb[0], pa[1] - pb[1]]
    };
    let share = |d: [f32; 2]| {
        1.0 / ma + 1.0 / mb + lever(arm_a, d).powi(2) / ia + lever(arm_b, d).powi(2) / ib
    };
    let push =
        |d: [f32; 2], j: f32, va: &mut [f32; 2], wa: &mut f32, vb: &mut [f32; 2], wb: &mut f32| {
            *va = [va[0] + d[0] * j / ma, va[1] + d[1] * j / ma];
            *wa += lever(arm_a, d) * j / ia;
            *vb = [vb[0] - d[0] * j / mb, vb[1] - d[1] * j / mb];
            *wb -= lever(arm_b, d) * j / ib;
        };
    let into = dot(relative(va, wa, vb, wb), n);
    let closing = (-into).max(0.0);
    if into < 0.0 {
        let blow = |c: &mut Car| {
            if -into >= c.blow.car {
                c.blow.at = Some(point);
            }
            c.blow.car = c.blow.car.max(-into);
            c.struck = true;
        };
        blow(a.car);
        blow(b.car);
        let j = -(1.0 + CAR_RESTITUTION) * into / share(n);
        push(n, j, &mut va, &mut wa, &mut vb, &mut wb);
        let t = [-n[1], n[0]];
        let along = dot(relative(va, wa, vb, wb), t);
        let jt = (-along / share(t)).clamp(-CAR_FRICTION * j, CAR_FRICTION * j);
        push(t, jt, &mut va, &mut wa, &mut vb, &mut wb);
        if [va[0], va[1], wa, vb[0], vb[1], wb]
            .iter()
            .all(|x| x.is_finite())
        {
            a.car.set_motion(va, wa);
            b.car.set_motion(vb, wb);
        }
    }
    Some(Contact { closing, normal: n })
}

/// The car's body as the walls see it: its footprint, a box in its own space (x
/// right, z forward, from its centre of mass), and the heights above the ground its
/// sides span.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    /// The footprint's centre, right and forward of the centre of mass.
    pub centre: [f32; 2],
    /// Its half width and half length.
    pub half: [f32; 2],
    pub bottom: f32,
    pub top: f32,
}

impl Body {
    /// The body of the drawn car whose box in its own space is `local`, its origin
    /// `ride` metres above the ground.
    pub fn of(local: Bounds, ride: f32) -> Self {
        let [lo, hi] = local;
        Body {
            centre: [(lo[0] + hi[0]) / 2.0, (lo[2] + hi[2]) / 2.0],
            half: [(hi[0] - lo[0]) / 2.0, (hi[2] - lo[2]) / 2.0].map(|v| v.max(0.1)),
            bottom: (ride + lo[1]).max(0.0),
            top: (ride + hi[1]).max(CLIMB + 0.1),
        }
    }
}

fn dot(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

/// How far before a wall the ground under a car is looked for, metres.
const BEFORE: f32 = 0.3;

/// The ground just on the side of the wall segment `seg` (in plan) that faces the
/// car's centre `c`, the higher of the two at its ends, as wheels at height `y` could
/// stand on it (up to [`STEP`] above them); `y` where there is none. The higher: a road's
/// strips may leave a hand's width between them, over lower ground, at one end.
fn ground_before(surface: &Surface, seg: [[f32; 2]; 2], c: [f32; 2], y: f32) -> f32 {
    let at = |p: [f32; 2]| {
        let (dx, dz) = (c[0] - p[0], c[1] - p[1]);
        let l = dx.hypot(dz);
        let (x, z) = if l > BEFORE {
            (p[0] + dx / l * BEFORE, p[1] + dz / l * BEFORE)
        } else {
            (c[0], c[1])
        };
        surface.height(x, z, y + STEP).unwrap_or(y)
    };
    at(seg[0]).max(at(seg[1]))
}

/// Wall triangle `t` cut to the heights `band`, seen in plan: the segment (x, z)
/// between the cut's furthest apart points; `None` if it is outside the band or
/// next to nothing.
fn across(t: &[[f32; 3]; 3], band: [f32; 2]) -> Option<[[f32; 2]; 2]> {
    let lo = t.iter().map(|v| v[1]).fold(f32::INFINITY, f32::min);
    let hi = t.iter().map(|v| v[1]).fold(f32::NEG_INFINITY, f32::max);
    if hi <= band[0] || lo >= band[1] {
        return None;
    }
    // The triangle's edges cut at each band height, and its corners within it.
    let mut points: Vec<[f32; 2]> = Vec::with_capacity(6);
    for k in 0..3 {
        let (a, b) = (t[k], t[(k + 1) % 3]);
        if (band[0]..=band[1]).contains(&a[1]) {
            points.push([a[0], a[2]]);
        }
        for y in band {
            if (a[1] - y) * (b[1] - y) < 0.0 {
                let s = (y - a[1]) / (b[1] - a[1]);
                points.push([a[0] + (b[0] - a[0]) * s, a[2] + (b[2] - a[2]) * s]);
            }
        }
    }
    let mut best = (0.0, None);
    for (i, a) in points.iter().enumerate() {
        for b in &points[i + 1..] {
            let d = (a[0] - b[0]).hypot(a[1] - b[1]);
            if d > best.0 {
                best = (d, Some([*a, *b]));
            }
        }
    }
    best.1.filter(|_| best.0 > 0.01)
}

/// Whether `p` is within the box at `c` with axes `f` (forward) and `r` (right) and
/// half sizes `half` (along r, along f), grown by `slack`.
fn inside(p: [f32; 2], c: [f32; 2], f: [f32; 2], r: [f32; 2], half: [f32; 2], slack: f32) -> bool {
    let d = [p[0] - c[0], p[1] - c[1]];
    dot(d, r).abs() <= half[0] + slack && dot(d, f).abs() <= half[1] + slack
}

/// How the box at `c` (axes `f` forward, `r` right, half sizes `half` along r and
/// f) overlaps segment `seg`: the shortest way out, a unit direction, and how far,
/// or `None` if they don't overlap. The way out is to the side of the segment the
/// box's centre is on, so a car is never pushed through a wall it has hit.
pub(crate) fn overlap(
    c: [f32; 2],
    f: [f32; 2],
    r: [f32; 2],
    half: [f32; 2],
    seg: [[f32; 2]; 2],
) -> Option<([f32; 2], f32)> {
    let d = [seg[1][0] - seg[0][0], seg[1][1] - seg[0][1]];
    let len = d[0].hypot(d[1]);
    if len.is_nan() || len <= 0.0 {
        return None;
    }
    let normal = [-d[1] / len, d[0] / len];
    let mut best: Option<([f32; 2], f32)> = None;
    for axis in [r, f, normal] {
        let reach = half[0] * dot(axis, r).abs() + half[1] * dot(axis, f).abs();
        let (a, b) = (dot(seg[0], axis), dot(seg[1], axis));
        let (lo, hi) = (a.min(b), a.max(b));
        let mid = dot(c, axis);
        let (out, depth) = if mid >= (lo + hi) / 2.0 {
            (axis, hi - (mid - reach))
        } else {
            ([-axis[0], -axis[1]], mid + reach - lo)
        };
        if depth.is_nan() || depth <= 0.0 {
            return None;
        }
        if best.is_none_or(|(_, d)| depth < d) {
            best = Some((out, depth));
        }
    }
    best
}

/// The chase camera's place: metres behind the car and above it, and its pitch.
const CHASE_BACK: f32 = 7.0;
const CHASE_UP: f32 = 2.4;
const CHASE_PITCH: f32 = -10.0;

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 0.0 {
        v.map(|x| x / len)
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// The side of the surface's cells, in metres.
const CELL: f32 = 8.0;

/// The scene's solid surfaces around a point, or over a zone: roads and the ground at
/// each placement's first LOD, and what stands on them up to [`HEADROOM`] above at
/// its [`SOLID_LOD`]. Those not near vertical are driven on, for their heights
/// (roads, ground, kerbs, pavements), and the near vertical ones are walls the car
/// hits ([`Car::collide`]). Leaves, far trees, decals and the car are not solid.
/// Held in patches, each gathered whole: a drive's come and go by zone as the car
/// moves ([`crate::streaming`]), in a new surface that shares those that stay.
#[derive(Default)]
pub struct Surface {
    patches: Vec<Arc<Patch>>,
}

impl Surface {
    /// The surfaces of `scene` within `reach` metres (along x and z) of `centre`.
    pub fn new(scene: &Scene, centre: [f32; 2], reach: f32) -> Self {
        let [lo, hi] = [-reach, reach].map(|r| centre.map(|c| c + r));
        Self::of(vec![Arc::new(Patch::over(scene, lo, hi))])
    }

    /// The surface `patches` make together; where they overlap, all of them count.
    pub fn of(patches: Vec<Arc<Patch>>) -> Self {
        Self { patches }
    }

    /// Its patches.
    pub fn patches(&self) -> &[Arc<Patch>] {
        &self.patches
    }

    /// The walls over the cells that the square from `lo` to `hi` (x, z) touches,
    /// each once a patch.
    pub fn walls_in(&self, lo: [f32; 2], hi: [f32; 2]) -> Vec<&[[f32; 3]; 3]> {
        (self.patches.iter())
            .flat_map(|p| p.walls_in(lo, hi))
            .collect()
    }

    /// Whether no wall it holds (they reach [`HEADROOM`] over the ground) stands
    /// between `from` and `to`.
    pub fn sees(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        self.patches.iter().all(|p| p.sees(from, to))
    }

    /// Whether it holds any ground in the cell ([`CELL`]) of (`x`, `z`): a quick look,
    /// for many places at once, before [`Surface::height`] says where.
    pub fn covers(&self, x: f32, z: f32) -> bool {
        let held = |p: &Arc<Patch>| {
            p.cell(x, z)
                .is_some_and(|c| p.filled[c / 64] >> (c % 64) & 1 == 1)
        };
        self.patches.iter().any(held)
    }

    /// What breaks over the cells that the square from `lo` to `hi` (x, z) touches, some
    /// more than once.
    pub fn props_in(&self, lo: [f32; 2], hi: [f32; 2]) -> impl Iterator<Item = &Prop> {
        self.patches.iter().flat_map(move |p| p.props_in(lo, hi))
    }

    /// How many walls it holds.
    pub fn wall_count(&self) -> usize {
        self.patches.iter().map(|p| p.walls.len()).sum()
    }

    /// The highest surface at (`x`, `z`) no higher than `ceiling`, if any.
    pub fn height(&self, x: f32, z: f32, ceiling: f32) -> Option<f32> {
        (self.patches.iter())
            .filter_map(|p| p.highest(x, z, ceiling))
            .reduce(f32::max)
    }

    /// The top of everything solid at (`x`, `z`), roofs, decks and ceilings with the
    /// ground (to 2 m squares, rounded up to a tenth of a metre), if anything is there:
    /// what rain falls onto.
    pub fn roof(&self, x: f32, z: f32) -> Option<f32> {
        (self.patches.iter())
            .filter_map(|p| p.roof(x, z))
            .reduce(f32::max)
    }

    /// How many triangles it holds.
    pub fn len(&self) -> usize {
        self.patches.iter().map(|p| p.triangles.len()).sum()
    }
}

/// One patch of a [`Surface`]: what a scene holds in a rectangle.
pub struct Patch {
    /// The rectangle's corner (x, z), and its columns (along x) and rows of cells.
    min: [f32; 2],
    cols: usize,
    rows: usize,
    /// The triangles driven on.
    triangles: Vec<[[f32; 3]; 3]>,
    /// Those over each cell, row by row, by number, one list after another: cell `c`'s
    /// are `over[starts[c]..starts[c + 1]]`, one over several cells in each (1.7 on
    /// average in Palm City).
    starts: Vec<usize>,
    over: Vec<u32>,
    /// Each of `over`'s square (x, then z) in its cell ([`Boxed`]), side by side: read
    /// for each, and the triangle only for a point in it (~1 in 6).
    boxes: Vec<Boxed>,
    /// While gathering, those over each cell; laid out into `over` after.
    cells: Vec<Vec<u32>>,
    /// A bit for each cell, set where it holds any: what [`Surface::covers`] reads, 64
    /// cells to a word (a zone's ~16,000 cells in 2 KiB) instead of a list each.
    filled: Vec<u64>,
    /// The near vertical triangles, what the car hits, and those by each cell.
    walls: Vec<[[f32; 3]; 3]>,
    wall_cells: Vec<Vec<u32>>,
    /// What breaks when a car meets it, and those over each cell that has any.
    props: Vec<Prop>,
    prop_cells: HashMap<usize, Vec<u32>>,
    /// The top of everything solid over each [`ROOF`] square, row by row, in tenths of a
    /// metre ([`NO_ROOF`] where nothing is): roofs, decks and ceilings too, which the
    /// car never reaches and `triangles` leaves out. What keeps the rain off
    /// ([`Surface::roof`]).
    roof: Vec<i16>,
}

/// The side of a [`Patch`]'s roof squares, in metres: four to a [`CELL`]'s side.
const ROOF: f32 = 2.0;
const ROOFS: usize = (CELL / ROOF) as usize;
/// A roof square with nothing over it.
const NO_ROOF: i16 = i16::MIN;

impl Patch {
    /// The surfaces of `scene` over the rectangle `lo`..`hi` (x, z): a zone's. None for
    /// one that is empty or not finite.
    pub fn over(scene: &Scene, lo: [f32; 2], hi: [f32; 2]) -> Self {
        let side = [0, 1].map(|k| hi[k] - lo[k]);
        if !side.iter().all(|s| s.is_finite() && *s > 0.0) {
            return Self::empty([0.0; 2], 1, 1);
        }
        let [cols, rows] = side.map(|s| ((s / CELL).ceil() as usize).max(1));
        Self::empty(lo, cols, rows).gathered(scene, None)
    }

    /// What `scene`, a race's props, places over the patch `under`, whose ground it
    /// stands on.
    pub fn on(scene: &Scene, under: &Patch) -> Self {
        Self::empty(under.min, under.cols, under.rows).gathered(scene, Some(under))
    }

    /// Whether it holds neither surfaces nor walls.
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty() && self.walls.is_empty() && self.props.is_empty()
    }

    /// A patch of `cols` by `rows` cells from `min`, with nothing in it.
    fn empty(min: [f32; 2], cols: usize, rows: usize) -> Self {
        Self {
            min,
            cols,
            rows,
            triangles: Vec::new(),
            starts: vec![0; cols * rows + 1],
            over: Vec::new(),
            boxes: Vec::new(),
            cells: vec![Vec::new(); cols * rows],
            filled: vec![0; (cols * rows).div_ceil(64)],
            walls: Vec::new(),
            wall_cells: vec![Vec::new(); cols * rows],
            props: Vec::new(),
            prop_cells: HashMap::new(),
            roof: vec![NO_ROOF; cols * rows * ROOFS * ROOFS],
        }
    }

    /// It with what `scene` places over it, standing on `scene`'s ground or on `under`.
    fn gathered(mut self, scene: &Scene, under: Option<&Patch>) -> Self {
        let s = &mut self;
        let min = s.min;
        let max = [min[0] + s.cols as f32 * CELL, min[1] + s.rows as f32 * CELL];
        let boxes = cull::instance_bounds(scene);
        let near = |i: usize| {
            boxes.get(i).copied().flatten().is_some_and(|b| {
                b[0][0] <= max[0] && b[1][0] >= min[0] && b[0][2] <= max[1] && b[1][2] >= min[1]
            })
        };
        for prop in crate::props::of(scene, near) {
            s.add_prop(prop);
        }
        // Roads, drivable plots and the ground first, then what stands on them, as far as the car
        // can reach of it: the rest is overhead (upper floors, roofs, signs).
        let mut ground = 0;
        for pass in [true, false] {
            for d in &scene.draws {
                if !solid(&d.shading) {
                    continue;
                }
                let first = d.first_instance as usize;
                for i in first..first + d.instance_count as usize {
                    // What nothing collides with still keeps the rain off (an awning).
                    let through = match scene.meets.get(i) {
                        None | Some(Meets::Stops) => false,
                        Some(Meets::Through) => true,
                        Some(_) => continue,
                    };
                    // A drivable plot's deck is driven on whatever its shader.
                    let driven = scene.driven.get(i).copied().unwrap_or(false);
                    if (road_or_ground(&d.shading) || driven) != pass {
                        continue;
                    }
                    let lod = scene.lods.get(i).map_or(0, |l| {
                        let coarser = if pass { 0 } else { SOLID_LOD };
                        (l.first + coarser)
                            .min(l.count.saturating_sub(1))
                            .max(l.first)
                    });
                    if d.lod != lod || !near(i) {
                        continue;
                    }
                    let Some(m) = scene.instances.get(i) else {
                        continue;
                    };
                    // As the shader places a vertex: x·right + y·up + z·forward + origin.
                    let place = |v: [f32; 3]| {
                        [0, 1, 2]
                            .map(|k| m[k] * v[0] + m[4 + k] * v[1] + m[8 + k] * v[2] + m[4 * k + 3])
                    };
                    let start = d.first_index as usize;
                    let end = (start + d.index_count as usize).min(scene.indices.len());
                    for t in scene.indices[start..end].as_chunks::<3>().0 {
                        let vertex = |k: usize| {
                            let at = i64::from(t[k]) + i64::from(d.vertex_offset);
                            usize::try_from(at)
                                .ok()
                                .and_then(|at| scene.positions.get(at))
                                .copied()
                        };
                        let (Some(a), Some(b), Some(c)) = (vertex(0), vertex(1), vertex(2)) else {
                            continue;
                        };
                        let t = [place(a), place(b), place(c)];
                        s.raise_roof(&t);
                        if through {
                            continue;
                        }
                        if !pass {
                            let low = t.iter().map(|v| v[1]).fold(f32::INFINITY, f32::min);
                            let (x, z) = (
                                (t[0][0] + t[1][0] + t[2][0]) / 3.0,
                                (t[0][2] + t[1][2] + t[2][2]) / 3.0,
                            );
                            let top = low + STEP;
                            let other = under.and_then(|u| u.highest(x, z, top));
                            let own = s.highest_gathered(x, z, top, ground);
                            if (own.into_iter().chain(other))
                                .reduce(f32::max)
                                .is_some_and(|g| low > g + HEADROOM)
                            {
                                continue;
                            }
                        }
                        s.add(t);
                    }
                }
            }
            ground = s.triangles.len();
        }
        // It is kept as it is now: not the room left to grow, up to as much again.
        s.triangles.shrink_to_fit();
        s.walls.shrink_to_fit();
        s.props.shrink_to_fit();
        for cell in &mut s.wall_cells {
            cell.shrink_to_fit();
        }
        for (c, _) in s.cells.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
            s.filled[c / 64] |= 1 << (c % 64);
        }
        s.lay_out();
        self
    }

    /// Lays the lists of the triangles over each cell out one after another, with their
    /// squares ([`Patch::over`]).
    fn lay_out(&mut self) {
        let cells = std::mem::take(&mut self.cells);
        let total: usize = cells.iter().map(Vec::len).sum();
        self.over = Vec::with_capacity(total);
        self.boxes = Vec::with_capacity(total);
        self.starts = Vec::with_capacity(cells.len() + 1);
        self.starts.push(0);
        for (c, cell) in cells.iter().enumerate() {
            let corner = self.corner(c);
            self.over.extend_from_slice(cell);
            (self.boxes).extend(
                cell.iter()
                    .map(|&i| Boxed::of(&self.triangles[i as usize], corner)),
            );
            self.starts.push(self.over.len());
        }
    }

    /// Raises the roof squares whose middles triangle `t` (in world space) covers to its
    /// height there, rounded up.
    fn raise_roof(&mut self, t: &[[f32; 3]; 3]) {
        // Called for every solid triangle of a zone, so kept to plain arithmetic: most
        // are small and hold no square's middle, and return before any division.
        let [a, b, c] = t;
        let (cols, rows) = (self.cols * ROOFS, self.rows * ROOFS);
        // The squares whose middles may be in it, lo to hi inclusive: square k's middle
        // is at min + (k + 0.5)·ROOF.
        let at = |v: f32, m: usize| (v - self.min[m]) / ROOF - 0.5;
        let x0 = at(a[0].min(b[0]).min(c[0]), 0).max(0.0).ceil();
        let x1 = at(a[0].max(b[0]).max(c[0]), 0)
            .min(cols as f32 - 1.0)
            .floor();
        let z0 = at(a[2].min(b[2]).min(c[2]), 1).max(0.0).ceil();
        let z1 = at(a[2].max(b[2]).max(c[2]), 1)
            .min(rows as f32 - 1.0)
            .floor();
        // Written so NaN (a vertex not finite) fails it too.
        if !(x0 <= x1 && z0 <= z1) || !t.iter().flatten().all(|v| v.is_finite()) {
            return;
        }
        for row in z0 as usize..=z1 as usize {
            let z = self.min[1] + (row as f32 + 0.5) * ROOF;
            for column in x0 as usize..=x1 as usize {
                let x = self.min[0] + (column as f32 + 0.5) * ROOF;
                if let Some(y) = on(t, x, z) {
                    let y = (y * 10.0)
                        .ceil()
                        .clamp(f32::from(NO_ROOF + 1), f32::from(i16::MAX));
                    let r = &mut self.roof[row * cols + column];
                    *r = (*r).max(y as i16);
                }
            }
        }
    }

    /// The top of what is solid at (`x`, `z`) on it, to its roof square; none off it or
    /// where nothing is.
    fn roof(&self, x: f32, z: f32) -> Option<f32> {
        let side = [self.cols * ROOFS, self.rows * ROOFS];
        let column = ((x - self.min[0]) / ROOF).floor();
        let row = ((z - self.min[1]) / ROOF).floor();
        if !((0.0..side[0] as f32).contains(&column) && (0.0..side[1] as f32).contains(&row)) {
            return None;
        }
        let r = *self.roof.get(row as usize * side[0] + column as usize)?;
        (r != NO_ROOF).then(|| f32::from(r) / 10.0)
    }

    /// Adds triangle `t` (in world space) to the cells under it, as a wall if it is
    /// near vertical; a degenerate one is left out.
    fn add(&mut self, t: [[f32; 3]; 3]) {
        let e1 = [0, 1, 2].map(|k| t[1][k] - t[0][k]);
        let e2 = [0, 1, 2].map(|k| t[2][k] - t[0][k]);
        let n = cross(e1, e2);
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if len.is_nan() || len <= 0.0 || t.iter().flatten().any(|v| !v.is_finite()) {
            return;
        }
        let wall = n[1].abs() < 0.3 * len;
        let cell = |v: f32, min: f32| ((v - min) / CELL).floor();
        let range = |k: usize, m: usize| {
            let lo = t.iter().map(|v| v[k]).fold(f32::INFINITY, f32::min);
            let hi = t.iter().map(|v| v[k]).fold(f32::NEG_INFINITY, f32::max);
            let (lo, hi) = (cell(lo, self.min[m]), cell(hi, self.min[m]));
            let last = [self.cols, self.rows][m] as f32 - 1.0;
            (lo <= last && hi >= 0.0).then(|| (lo.max(0.0) as usize, hi.min(last) as usize))
        };
        let (Some((x0, x1)), Some((z0, z1))) = (range(0, 0), range(2, 1)) else {
            return;
        };
        let (triangles, cells) = if wall {
            (&mut self.walls, &mut self.wall_cells)
        } else {
            (&mut self.triangles, &mut self.cells)
        };
        let index = triangles.len() as u32;
        triangles.push(t);
        for row in z0..=z1 {
            for column in x0..=x1 {
                cells[row * self.cols + column].push(index);
            }
        }
    }

    /// Adds `prop` to the cells under its foot.
    fn add_prop(&mut self, prop: Prop) {
        let index = self.props.len() as u32;
        let (lo, hi) = prop.square();
        for cell in self.cells_in(lo, hi) {
            self.prop_cells.entry(cell).or_default().push(index);
        }
        self.props.push(prop);
    }

    /// The crash recordings of what breaks on it.
    pub fn crash_sounds(&self) -> impl Iterator<Item = [u8; 16]> + '_ {
        self.props.iter().filter_map(|p| p.crash().sound)
    }

    /// What breaks over the cells that the square from `lo` to `hi` (x, z) touches; one
    /// over several cells, once for each.
    pub fn props_in(&self, lo: [f32; 2], hi: [f32; 2]) -> impl Iterator<Item = &Prop> {
        (self.cells_in(lo, hi))
            .filter_map(|c| self.prop_cells.get(&c))
            .flatten()
            .map(|&i| &self.props[i as usize])
    }

    /// The cells that the square from `lo` to `hi` (x, z) touches.
    fn cells_in(&self, lo: [f32; 2], hi: [f32; 2]) -> impl Iterator<Item = usize> + use<> {
        let side = [self.cols as f32, self.rows as f32];
        let cell = |v: f32, m: usize| ((v - self.min[m]) / CELL).floor().clamp(0.0, side[m] - 1.0);
        let outside = |m: usize| hi[m] < self.min[m] || lo[m] >= self.min[m] + side[m] * CELL;
        let none = outside(0) || outside(1) || lo.iter().chain(&hi).any(|v| !v.is_finite());
        let (x0, x1) = (cell(lo[0], 0) as usize, cell(hi[0], 0) as usize);
        let (z0, z1) = (cell(lo[1], 1) as usize, cell(hi[1], 1) as usize);
        let cols = self.cols;
        (z0..=z1)
            .filter(move |_| !none)
            .flat_map(move |row| (x0..=x1).map(move |column| row * cols + column))
    }

    /// The walls over the cells that the square from `lo` to `hi` (x, z) touches,
    /// each once.
    pub fn walls_in(&self, lo: [f32; 2], hi: [f32; 2]) -> Vec<&[[f32; 3]; 3]> {
        let mut found: Vec<u32> = (self.cells_in(lo, hi))
            .flat_map(|c| self.wall_cells[c].iter().copied())
            .collect();
        found.sort_unstable();
        found.dedup();
        found.iter().map(|&i| &self.walls[i as usize]).collect()
    }

    /// Whether no wall it holds (they reach [`HEADROOM`] over the ground) stands
    /// between `from` and `to`.
    pub fn sees(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        let d = [0, 1, 2].map(|k| to[k] - from[k]);
        let lo = [from[0].min(to[0]), from[2].min(to[2])];
        let hi = [from[0].max(to[0]), from[2].max(to[2])];
        // A line that passes by the patch meets none of its walls (most of a streamed
        // surface's patches, for a line across a few cells).
        if self.cells_in(lo, hi).next().is_none() {
            return true;
        }
        // A wall wholly below or above the line can't stand in its way: most are kerbs,
        // under a line from the camera to a car.
        let (y0, y1) = (from[1].min(to[1]), from[1].max(to[1]));
        let apart = |w: &[[f32; 3]; 3]| w.iter().all(|v| v[1] < y0) || w.iter().all(|v| v[1] > y1);
        let steps = (d[0].hypot(d[2]) / CELL).ceil().max(1.0) as usize;
        let at = |k: usize, i: usize| from[k] + d[k] * (i as f32 / steps as f32);
        // The cells of the step before, looked at already.
        let mut before: Vec<usize> = Vec::new();
        let mut cells: Vec<usize> = Vec::new();
        (0..steps).all(|i| {
            let side = |k: usize| {
                let (a, b) = (at(k, i), at(k, i + 1));
                (a.min(b), a.max(b))
            };
            let ((x0, x1), (z0, z1)) = (side(0), side(2));
            cells.clear();
            cells.extend(self.cells_in([x0, z0], [x1, z1]));
            let clear = (cells.iter())
                .filter(|c| !before.contains(c))
                .flat_map(|&c| &self.wall_cells[c])
                .map(|&w| &self.walls[w as usize])
                .all(|w| apart(w) || !crosses(from, d, w));
            std::mem::swap(&mut before, &mut cells);
            clear
        })
    }

    /// About how many bytes it holds.
    pub fn bytes(&self) -> usize {
        let lists: usize = (self.wall_cells.iter())
            .map(|c| 24 + 4 * c.capacity())
            .sum::<usize>()
            + size_of::<usize>() * self.starts.capacity()
            + (4 + size_of::<Boxed>()) * self.over.capacity()
            + 8 * self.filled.len()
            + 2 * self.roof.capacity();
        let by_prop: usize = (self.prop_cells.values())
            .map(|c| 32 + 4 * c.capacity())
            .sum();
        36 * (self.triangles.capacity() + self.walls.capacity())
            + lists
            + self.props.capacity() * size_of::<Prop>()
            + by_prop
    }

    /// The corner (x, z) of cell `c`.
    fn corner(&self, c: usize) -> [f32; 2] {
        let (row, column) = (c / self.cols, c % self.cols);
        [
            self.min[0] + column as f32 * CELL,
            self.min[1] + row as f32 * CELL,
        ]
    }

    /// The cell (`x`, `z`) is in; none off the patch.
    fn cell(&self, x: f32, z: f32) -> Option<usize> {
        let column = ((x - self.min[0]) / CELL).floor();
        let row = ((z - self.min[1]) / CELL).floor();
        ((0.0..self.cols as f32).contains(&column) && (0.0..self.rows as f32).contains(&row))
            .then(|| row as usize * self.cols + column as usize)
    }

    /// As [`Surface::height`].
    fn highest(&self, x: f32, z: f32, ceiling: f32) -> Option<f32> {
        let c = self.cell(x, z)?;
        let run = self.starts[c]..self.starts[c + 1];
        let point = Boxed::point([x, z], self.corner(c));
        let (over, boxes) = (self.over.get(run.clone())?, self.boxes.get(run)?);
        let mut best: Option<f32> = None;
        // The squares first, 64 at a time into a mask without a branch for each (one in six
        // holds the point, too unpredictable to branch on), then the triangles they name.
        for (chunk, over) in boxes.chunks(64).zip(over.chunks(64)) {
            let mut mask = 0u64;
            for (k, b) in chunk.iter().enumerate() {
                mask |= u64::from(b.holds(point)) << k;
            }
            while mask != 0 {
                let k = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let t = &self.triangles[over[k] as usize];
                if let Some(y) = on(t, x, z).filter(|&y| y <= ceiling) {
                    best = Some(best.map_or(y, |b| b.max(y)));
                }
            }
        }
        best
    }

    /// As [`Patch::highest`] while gathering, of the first `count` triangles only.
    fn highest_gathered(&self, x: f32, z: f32, ceiling: f32, count: usize) -> Option<f32> {
        let cell = &self.cells[self.cell(x, z)?];
        cell.iter()
            .filter(|&&i| (i as usize) < count)
            .filter_map(|&i| on(&self.triangles[i as usize], x, z))
            .filter(|&y| y <= ceiling)
            .reduce(f32::max)
    }
}

/// A triangle's square in a cell, in 255ths of [`CELL`] from its corner: x from, x to, z
/// from, z to; widened to whole steps and by [`Boxed::SLACK`], so every point [`on`] finds
/// over the triangle is in it. Four bytes beside a triangle's 36, read for every one in a
/// cell where its triangle is read for few.
#[derive(Clone, Copy)]
struct Boxed([u8; 4]);

impl Boxed {
    /// More than [`on`]'s slack reaches past a triangle's edge, in metres: it is 1e-5 of
    /// the triangle's height over that edge, 1 cm for a 1 km one.
    const SLACK: f32 = 0.1;

    /// `v` metres along from `from`, in steps, rounded down: clamped to the cell.
    fn step(v: f32, from: f32) -> f32 {
        ((v - from) * (255.0 / CELL)).floor().clamp(0.0, 255.0)
    }

    /// Triangle `t`'s, in the cell whose corner is `corner`.
    fn of(t: &[[f32; 3]; 3], corner: [f32; 2]) -> Self {
        let side = |k: usize, m: usize| {
            let lo = t.iter().map(|v| v[k]).fold(f32::INFINITY, f32::min);
            let hi = t.iter().map(|v| v[k]).fold(f32::NEG_INFINITY, f32::max);
            let lo = Self::step(lo - Self::SLACK, corner[m]);
            // Up to the next step: a point past `hi` by less than a step rounds down to it.
            let hi = (Self::step(hi + Self::SLACK, corner[m]) + 1.0).min(255.0);
            [lo as u8, hi as u8]
        };
        let ([x0, x1], [z0, z1]) = (side(0, 0), side(2, 1));
        Self([x0, x1, z0, z1])
    }

    /// The point (`x`, `z`) in the cell whose corner is `corner`, in steps.
    fn point([x, z]: [f32; 2], corner: [f32; 2]) -> [u8; 2] {
        [
            Self::step(x, corner[0]) as u8,
            Self::step(z, corner[1]) as u8,
        ]
    }

    /// Whether `point` ([`Boxed::point`]) is in it.
    fn holds(self, [x, z]: [u8; 2]) -> bool {
        let [x0, x1, z0, z1] = self.0;
        (x0 <= x) & (x <= x1) & (z0 <= z) & (z <= z1)
    }
}

/// Whether the line from `from` as far as `d` passes through triangle `t`.
fn crosses(from: [f32; 3], d: [f32; 3], t: &[[f32; 3]; 3]) -> bool {
    let sub = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|k| a[k] - b[k]);
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (e1, e2, s) = (sub(t[1], t[0]), sub(t[2], t[0]), sub(from, t[0]));
    let p = cross(d, e2);
    let det = dot(e1, p);
    // Along the triangle's plane.
    if det.abs() < 1e-6 {
        return false;
    }
    let q = cross(s, e1);
    let (u, v, along) = (dot(s, p) / det, dot(d, q) / det, dot(e2, q) / det);
    u >= 0.0 && v >= 0.0 && u + v <= 1.0 && (0.0..=1.0).contains(&along)
}

/// Whether what is drawn so is a road or the ground.
fn road_or_ground(shading: &Shading) -> bool {
    matches!(
        shading,
        Shading::Grey { .. } | Shading::Asphalt(_) | Shading::Ground
    )
}

/// How many LODs past its first a solid placement other than roads and the ground is
/// gathered at, or its last if it has fewer (decided by Claude: at
/// the first, zone 495's surroundings held 16 million triangles, gathered in 32 s;
/// at this, 4 million in 2.4 s, the shapes of kerbs and barriers kept).
pub(crate) const SOLID_LOD: u8 = 2;

/// How far above the road or ground under it a solid surface may start and still be
/// gathered, in metres: above the car's roof on a kerb, with room to spare.
const HEADROOM: f32 = 2.0;

/// Whether what is drawn so is solid, to drive on or hit: not leaves, far trees,
/// decals, cat's eyes (cards standing over the road's studs, which rivals stalled on
/// as walls before 2026-12-05) or the car's own paint and glass.
pub(crate) fn solid(shading: &Shading) -> bool {
    matches!(
        shading,
        Shading::Colour
            | Shading::Grey { .. }
            | Shading::Asphalt(_)
            | Shading::Ground
            | Shading::Parallax(_)
            | Shading::Trunk(_)
            | Shading::TwoLayer(_)
            | Shading::Lettered(_)
            | Shading::Tint { .. }
    )
}

/// The height of triangle `t` at (`x`, `z`), if that point is over it.
fn on(t: &[[f32; 3]; 3], x: f32, z: f32) -> Option<f32> {
    let [a, b, c] = t;
    let det = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
    if det.abs() < 1e-9 {
        return None;
    }
    let u = ((b[2] - c[2]) * (x - c[0]) + (c[0] - b[0]) * (z - c[2])) / det;
    let v = ((c[2] - a[2]) * (x - c[0]) + (a[0] - c[0]) * (z - c[2])) / det;
    let w = 1.0 - u - v;
    const SLACK: f32 = -1e-5;
    (u >= SLACK && v >= SLACK && w >= SLACK).then(|| u * a[1] + v * b[1] + w * c[1])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use frostbite::level::Mesh;
    use nfsh_render::scene::{Draw, Lods};

    pub(crate) fn gtr() -> Handling {
        Handling {
            mass: 1740.0,
            wheelbase: 2.782,
            top_speed: 230.0 * MPH,
            max_steer: 35.0,
            half_track: 0.79,
            powertrain: frostbite::powertrain::Powertrain::gtr(),
            suspension: frostbite::suspension::Suspension::gtr(),
            nitrous: None,
        }
    }

    /// The GT-R's origin above the ground.
    const RIDE: f32 = 0.15;

    /// Rides `car` on `surface` for `seconds` without driving it.
    fn settle(car: &mut Car, surface: &Surface, seconds: f32) {
        let h = gtr();
        for _ in 0..(seconds / TICK).round() as usize {
            car.suspend(surface, &h, RIDE, TICK);
        }
    }

    fn held(throttle: bool, brake: bool, left: bool, right: bool) -> Input {
        Input::keys(throttle, brake, left, right)
    }

    fn run(car: &mut Car, input: Input, seconds: f32) {
        let h = gtr();
        for _ in 0..(seconds / TICK).round() as usize {
            car.step(&h, input, TICK);
        }
    }

    /// Seconds from rest to `speed` (m/s) at full throttle.
    fn time_to(speed: f32) -> f32 {
        let (h, mut car) = (gtr(), Car::new([0.0; 3], 0.0));
        let mut t = 0.0;
        while car.speed < speed && t < 120.0 {
            car.step(&h, held(true, false, false, false), TICK);
            t += TICK;
        }
        t
    }

    #[test]
    fn the_engine_pulls_through_the_gears_as_tuned() {
        // 0-100 km/h: 621 N·m through 4.06 and 3.7 is about 1.3 g in first, under
        // the four driven tyres' 1.7; then second. The real car's is 2.9 s.
        let hundred = time_to(100.0 / 3.6);
        assert!(hundred > 2.5 && hundred < 3.5, "{hundred}");
        // A quarter of that again to 200 km/h is far too quick: drag and the taller
        // gears slow it (the real car takes about 10 s).
        let two_hundred = time_to(200.0 / 3.6);
        assert!(two_hundred > 8.0 && two_hundred < 14.0, "{two_hundred}");
        let mut car = Car::new([0.0; 3], 0.0);
        run(&mut car, held(true, false, false, false), 1.0);
        assert_eq!(car.gear, 1);
        assert!(car.position[2] > 3.0 && car.position[0].abs() < 1e-4);
        run(&mut car, held(true, false, false, false), 4.0);
        assert!(car.gear >= 3, "{}", car.gear);
    }

    #[test]
    fn drag_sets_the_top_speed_in_sixth() {
        let p = frostbite::powertrain::Powertrain::gtr();
        let mut car = Car::new([0.0; 3], 0.0);
        run(&mut car, held(true, false, false, false), 120.0);
        // Drag holds it in sixth at about 330 km/h (the real car's is 315), short of
        // the limiter's 349 km/h (7350 rpm through 0.76 and 3.7 on 0.354 m wheels)
        // and of the 230 mph ceiling.
        let limiter = p.max_rpm / 60.0 * std::f32::consts::TAU * p.wheel_radius / (0.76 * 3.7);
        assert_eq!(car.gear, 6);
        let top = car.speed * 3.6;
        assert!(top > 320.0 && top < 340.0 && car.speed < limiter, "{top}");
        run(&mut car, held(true, false, false, false), 10.0);
        assert!((car.speed * 3.6 - top).abs() < 0.1);
    }

    #[test]
    fn nitrous_gives_its_tunings_extra_speed_on_the_same_straight() {
        let n = Nitrous::first();
        let with = Handling {
            nitrous: Some(n),
            ..gtr()
        };
        let gas = held(true, false, false, false);
        let fired = Input {
            nitrous: true,
            ..gas
        };
        // The same straight from 40 m/s in fourth: as long as the tank burns, which its
        // flow says is 2.02 s.
        let mut plain = Car::new([0.0; 3], 0.0);
        (plain.speed, plain.gear) = (40.0, 4);
        let mut car = plain;
        let mut seconds = 0.0;
        loop {
            plain.step(&with, gas, TICK);
            car.step(&with, fired, TICK);
            seconds += TICK;
            if car.tank.burning.is_none() {
                break;
            }
        }
        assert!((seconds - 2.02).abs() < 0.03, "{seconds}");
        assert_eq!(plain.tank, Tank::default());
        // The push alone is 20,000 N on 1,740 kg; the engine's fifth more adds under 1 g
        // times that fifth, and the drag of the higher speed takes some back.
        let push = 20_000.0 / with.mass * seconds;
        let gained = car.speed - plain.speed;
        assert!(
            gained > 0.9 * push && gained < push + 0.2 * G * seconds,
            "{gained} {push}"
        );
        assert!(car.position[2] > plain.position[2] + 0.4 * push * seconds);

        // Held on, it doesn't fire again, and refills at 0.14 a second: 25 s.
        assert!((car.tank.used - n.full()).abs() < 1e-3);
        let hold = |car: &mut Car, input: Input, seconds: f32| {
            for _ in 0..(seconds / TICK).round() as usize {
                car.step(&with, input, TICK);
            }
        };
        hold(&mut car, fired, 12.5);
        assert!(
            (car.tank.used - n.full() / 2.0).abs() < 0.01,
            "{:?}",
            car.tank
        );
        // Half full, a one-shot doesn't fire; full, a new press does.
        hold(&mut car, gas, TICK);
        hold(&mut car, fired, TICK);
        assert!(car.tank.burning.is_none());
        hold(&mut car, gas, 13.0);
        assert_eq!(car.tank.used, 0.0);
        hold(&mut car, fired, TICK);
        assert!(car.tank.burning.is_some());
        // Let go, it burns out all the same.
        hold(&mut car, gas, 1.0);
        assert!(car.tank.burning.is_some());

        // One that isn't a one-shot burns only while held, and fires on what is left.
        let hose = Nitrous {
            one_shot: false,
            ..n
        };
        let mut tank = Tank::default();
        assert_eq!(tank.step(&hose, true, true, 60.0, TICK), (20_000.0, 0.2));
        assert_eq!(tank.step(&hose, false, true, 60.0, TICK), (0.0, 0.0));
        assert!(tank.used > 0.0);
        assert!(tank.step(&hose, true, true, 60.0, TICK).0 > 0.0);
        // Nothing fires in reverse, nor without a tank.
        assert_eq!(Tank::default().step(&n, true, false, 0.0, TICK).0, 0.0);
        let (mut none, mut same) = (Car::new([0.0; 3], 0.0), Car::new([0.0; 3], 0.0));
        run(&mut none, fired, 1.0);
        run(&mut same, gas, 1.0);
        assert_eq!(none, same);
    }

    #[test]
    fn braking_stops_then_reverses_and_coasting_stops() {
        let mut car = Car::new([0.0; 3], 90.0);
        (car.speed, car.gear) = (30.0, 4);
        // The brakes' 7200 lb-ft on 0.354 m wheels is about 1.6 g, with the engine's
        // friction and drag a little more; the anti-lock holds each tyre to its 1.8
        // times its load, so none locks.
        run(&mut car, held(false, true, false, false), 1.0);
        let decel = 30.0 - car.speed;
        assert!(decel > 1.6 * G && decel < 1.8 * G + 0.6, "{decel}");
        assert!(car.spin.iter().all(|&s| s <= 0.05 + 1e-4), "{:?}", car.spin);
        run(&mut car, held(false, true, false, false), 2.0);
        // Through rest the brake held backs the car up, in reverse, as far as
        // reverse's 3.31 and the limiter let it.
        assert_eq!(car.gear, -1);
        assert!(car.speed < 0.0);
        run(&mut car, held(false, true, false, false), 20.0);
        let p = frostbite::powertrain::Powertrain::gtr();
        let limiter = p.max_rpm / 60.0 * std::f32::consts::TAU * p.wheel_radius / (3.31 * 3.7);
        // (The limiter cuts the torque from the next step: a hair past it.)
        assert!(
            -car.speed > limiter * 0.97 && -car.speed < limiter * 1.01,
            "{}",
            car.speed
        );
        // Heading 90° is +x: it went that way, then back. Released, it stops.
        run(&mut car, Input::default(), 20.0);
        assert_eq!(car.speed, 0.0);
        // The throttle at rest takes first again.
        run(&mut car, held(true, false, false, false), 0.5);
        assert!(car.gear == 1 && car.speed > 0.0);
        car.speed = 3.0;
        run(&mut car, Input::default(), 3.0);
        assert_eq!(car.speed, 0.0);
    }

    #[test]
    fn off_the_throttle_the_engine_brakes_harder_in_a_low_gear() {
        let slowed = |gear: i8| {
            let mut car = Car::new([0.0; 3], 0.0);
            (car.speed, car.gear) = (15.0, gear);
            run(&mut car, Input::default(), 0.05);
            15.0 - car.speed
        };
        assert!(slowed(1) > slowed(2) && slowed(2) > 0.0);
    }

    #[test]
    fn steering_turns_the_way_held_tighter_when_slow() {
        let turned = |speed: f32, right: bool| {
            let mut car = Car::new([0.0; 3], 0.0);
            car.speed = speed;
            run(&mut car, held(false, false, !right, right), 1.0);
            (car.heading + 180.0).rem_euclid(360.0) - 180.0
        };
        // Right is towards -x: the heading falls.
        assert!(turned(10.0, true) < 0.0 && turned(10.0, false) > 0.0);
        // At rest it doesn't turn; the yaw rate peaks at moderate speed and the lock
        // closes at high speed, so the turning circle widens with speed.
        assert_eq!(turned(0.0, true), 0.0);
        let radius = |v: f32| v / turned(v, false).to_radians();
        assert!(radius(40.0) > radius(10.0));
        // Released, the wheels come back straight.
        let mut car = Car::new([0.0; 3], 0.0);
        run(&mut car, held(false, false, false, true), 1.0);
        run(&mut car, Input::default(), 1.0);
        assert_eq!(car.steer, 0.0);
    }

    /// Held right, the car goes to the right of the screen, and its drawn left side
    /// (a mesh's +x) is on the left of it; a swung camera sees its left side.
    #[test]
    fn steering_right_goes_right_on_screen() {
        let start = Car::new([100.0, 5.0, -40.0], 30.0);
        let mut camera = Camera::new([0.0; 3], 0.0, 0.0, 1280, 720);
        start.chase(&mut camera, 0.0);
        let across = |c: &Camera, p: [f32; 3]| c.project(p).unwrap().0 - 640.0;
        assert!(across(&camera, start.position).abs() < 0.1);
        for (steer, side) in [(1.0, 1.0), (-1.0, -1.0)] {
            let mut car = start;
            car.speed = 10.0;
            let input = Input {
                steer,
                ..Input::default()
            };
            run(&mut car, input, 1.0);
            let x = across(&camera, car.position);
            assert!(x * side > 20.0, "steer {steer}: {x} px");
        }
        let left = start.transform().apply([0.9, 0.0, 0.0]);
        assert!(across(&camera, left) < -50.0);
        // From its left side, its nose is to the left.
        start.chase(&mut camera, 90.0);
        let nose = start.transform().apply([0.0, 0.0, 2.0]);
        assert!(across(&camera, nose) < -50.0);
    }

    /// The most sideways acceleration (in g) and slide angle
    /// (degrees) over `seconds` from `speed` m/s holding `input`, and the car after.
    fn corner(speed: f32, input: Input, seconds: f32) -> (f32, f32, Car) {
        let h = gtr();
        let mut car = Car::new([0.0; 3], 0.0);
        (car.speed, car.gear) = (speed, 3);
        let (mut most_g, mut most_slide) = (0.0f32, 0.0f32);
        for _ in 0..(seconds / TICK).round() as usize {
            car.step(&h, input, TICK);
            most_g = most_g.max(car.accel[1].abs() / G);
            most_slide = most_slide.max(car.slide.atan2(car.speed.abs()).to_degrees().abs());
        }
        (most_g, most_slide, car)
    }

    #[test]
    fn the_tyres_hold_a_corner_up_to_their_grip() {
        let right = Input {
            steer: 1.0,
            ..Input::default()
        };
        // At 25 m/s the lock is 13°: the soft front tyres turn it at well over 1 g,
        // never past the tyres' most (2.25 g at the rear), and the stiff rear keeps
        // it pointing where it goes: it turns right without spinning.
        let (g, slide, car) = corner(25.0, right, 2.0);
        assert!(g > 1.0 && g < 2.3, "{g}");
        assert!(slide < 10.0, "{slide}");
        assert!(
            car.heading > 180.0 && car.heading < 330.0,
            "{}",
            car.heading
        );
        assert!(car.position[0] < 0.0);
        // At 60 m/s the lock closes to 7.6°: still within the tyres, still stable.
        let (g, slide, car) = corner(60.0, right, 2.0);
        assert!(g > 1.0 && g < 2.3 && slide < 10.0, "{g} {slide}");
        assert!(car.yaw_rate < 0.0);
        // Left is the mirror.
        let left = Input {
            steer: -1.0,
            ..Input::default()
        };
        let (_, _, mirrored) = corner(25.0, left, 2.0);
        let back = 360.0 - mirrored.heading;
        let (_, _, car) = corner(25.0, right, 2.0);
        assert!((back - car.heading).abs() < 1e-2, "{back} {}", car.heading);
        assert!((mirrored.position[0] + car.position[0]).abs() < 1e-2);
    }

    #[test]
    fn a_burst_tyre_rolls_on_its_rim_until_it_reinflates() {
        // The wheels where the car is: front left at its left front.
        let h = gtr();
        let car = Car::new([10.0, 0.0, 20.0], 0.0);
        let w = car.wheel_points(&h);
        assert!(w[0][0] > 10.0 && w[1][0] < 10.0 && w[0][1] > 20.0 && w[2][1] < 20.0);
        // Cornering on four rims: the rims' 0.3 of the tyres' grip across holds it to
        // well under the whole tyres' g, and it slides.
        let right = Input {
            steer: 1.0,
            ..Input::default()
        };
        let (whole_g, _, _) = corner(25.0, right, 2.0);
        let h = gtr();
        let mut car = Car::new([0.0; 3], 0.0);
        (car.speed, car.gear, car.burst) = (25.0, 3, [REINFLATE; 4]);
        let mut g = 0.0f32;
        for _ in 0..(2.0 / TICK) as usize {
            car.step(&h, right, TICK);
            g = g.max(car.accel[1].abs() / G);
        }
        assert!(g < 0.3 * 2.3 && g < whole_g / 2.0, "{g} against {whole_g}");
        // Braking on them stops it later; coasting, their drag slows it sooner.
        let stop = |burst: [f32; 4], input: Input, seconds: f32| {
            let mut car = Car::new([0.0; 3], 0.0);
            (car.speed, car.gear, car.burst) = (25.0, 3, burst);
            run(&mut car, input, seconds);
            car.speed
        };
        let brake = held(false, true, false, false);
        let rims = [REINFLATE; 4];
        assert!(stop(rims, brake, 1.0) > stop([0.0; 4], brake, 1.0) + 5.0);
        let coast = Input::default();
        assert!(stop(rims, coast, 1.0) < stop([0.0; 4], coast, 1.0) - 0.5);
        assert!((rim_drag(0.0), rim_drag(7.5), rim_drag(40.0)) == (0.09, 0.105, 0.12));
        // A burst tyre isn't burst again, and is whole after REINFLATE seconds.
        let mut car = Car::new([0.0; 3], 0.0);
        assert!(car.burst_tyre(1) && !car.burst_tyre(1) && !car.burst_tyre(4));
        assert_eq!(car.burst, [0.0, REINFLATE, 0.0, 0.0]);
        run(&mut car, Input::default(), REINFLATE - 1.0);
        assert!(car.burst[1] > 0.0);
        run(&mut car, Input::default(), 1.0 + TICK);
        assert_eq!(car.burst, [0.0; 4]);
        // Heard once burst and once whole again.
        assert_eq!((car.blow.bursts, car.blow.reinflated), (1, 1));
    }

    #[test]
    fn a_burst_wheel_sits_lower_on_its_rim() {
        // The GT-R's wheels at all four corners: a sidewall of 0.34 - 0.254 m.
        let wheel = |x: f32, z: f32| Wheel {
            centre: [x, 0.192, z],
            front: z > 0.0,
            radius: 0.34,
            rim: 0.254,
        };
        let wheels = [(0.78, 1.39), (-0.78, 1.39), (0.78, -1.39), (-0.78, -1.39)];
        let flat = flats(&wheels.map(|(x, z)| wheel(x, z)));
        let sag = FLAT_SAG * (0.34 - 0.254);
        assert!(flat.iter().all(|f| (f - sag).abs() < 1e-6), "{flat:?}");
        // No rim known, no sag.
        assert_eq!(
            flats(&[Wheel {
                rim: 0.0,
                ..wheel(0.78, 1.39)
            }]),
            [0.0; 4]
        );
        // At rest on flat ground, the front left tyre burst: that wheel drops most of
        // the sag below the body, the body leans onto that corner, and all is back
        // once it reinflates.
        let surface = Surface::new(&quads(&[ground()]), [0.0; 2], 30.0);
        let mut car = Car::new([0.0; 3], 0.0);
        car.flat = flat;
        let [cx, cz] = Wheels::of(&gtr(), 0.0).at[0];
        let body = |c: &Car| c.position[1] + cz * c.pitch.sin() + cx * c.roll.sin();
        settle(&mut car, &surface, 2.0);
        let (rest, rest_body) = (car.travel, body(&car));
        assert!(car.burst_tyre(0));
        settle(&mut car, &surface, 2.0);
        // The wheel, where the body's corner and its spring put it, down by the sag.
        let dropped = (rest_body + rest[0]) - (body(&car) + car.travel[0]);
        assert!((dropped - sag).abs() < 1e-3, "{dropped} of {sag}");
        let sank = rest_body - body(&car);
        assert!(sank > 0.3 * sag && sank < sag, "{sank} of {sag}");
        // Its left side down (the right up, a positive roll), and its nose.
        assert!(
            car.roll > 0.0 && car.pitch < 0.0,
            "{} {}",
            car.roll,
            car.pitch
        );
        car.burst = [0.0; 4];
        settle(&mut car, &surface, 3.0);
        assert!((car.travel[0] - rest[0]).abs() < 1e-3, "{:?}", car.travel);
    }

    #[test]
    fn released_the_car_runs_straight_and_a_slide_dies_away() {
        // Thrown sideways at 20 m/s, the tyres take the slide out and it settles.
        let mut car = Car::new([0.0; 3], 0.0);
        (car.speed, car.slide, car.gear) = (20.0, 4.0, 3);
        run(&mut car, Input::default(), 2.0);
        assert!(car.slide.abs() < 0.05, "{}", car.slide);
        assert!(car.yaw_rate.abs() < 1.0, "{}", car.yaw_rate);
        // Pushed sideways at rest, it stops rather than creeping on.
        let mut car = Car::new([0.0; 3], 0.0);
        car.slide = 1.0;
        run(&mut car, Input::default(), 1.0);
        assert!(car.slide.abs() < 1e-3, "{}", car.slide);
    }

    #[test]
    fn the_run_is_the_same_at_any_frame_rate() {
        let driving = still;
        let input = Input {
            throttle: 1.0,
            steer: 0.4,
            ..Input::default()
        };
        let (mut slow, mut fast) = (driving(), driving());
        for _ in 0..90 {
            slow.step(input, 1.0 / 30.0);
        }
        for _ in 0..360 {
            fast.step(input, 1.0 / 120.0);
        }
        assert_eq!(slow.car, fast.car);
        assert!(slow.car.speed > 10.0);
    }

    #[test]
    fn the_pad_maps_its_stick_and_triggers_past_the_dead_zone() {
        // At rest, and within the dead zone, nothing is held.
        assert_eq!(pad(0.0, 0.0, 0.0), Input::default());
        assert_eq!(
            pad(DEAD_ZONE * 0.9, DEAD_ZONE, -DEAD_ZONE),
            Input::default()
        );
        // Full travel is the full range, left stick across steers, right trigger
        // drives, left trigger brakes.
        let full = pad(1.0, 1.0, 1.0);
        assert_eq!((full.steer, full.throttle, full.brake), (1.0, 1.0, 1.0));
        assert_eq!(pad(-1.0, 0.0, 0.0).steer, -1.0);
        // Past the dead zone it rises from 0, in proportion, without a step.
        let half = pad(0.0, (1.0 + DEAD_ZONE) / 2.0, 0.0).throttle;
        assert!((half - 0.5).abs() < 1e-6, "{half}");
        assert!(pad(0.0, DEAD_ZONE + 0.01, 0.0).throttle < 0.02);
        assert!((pad(-0.56, 0.0, 0.0).steer + 0.5).abs() < 1e-6);
        // Out of range or not a number, it stays in range.
        let wild = pad(f32::NAN, 7.0, -3.0);
        assert_eq!((wild.steer, wild.throttle, wild.brake), (0.0, 1.0, 0.0));
    }

    #[test]
    fn keys_and_pad_together() {
        let keys = Input::keys(true, false, true, false);
        assert_eq!((keys.throttle, keys.brake, keys.steer), (1.0, 0.0, -1.0));
        let both = keys.with(pad(1.0, 0.0, 0.5));
        // Each pedal as far as either; the steering summed, within the lock.
        assert_eq!(both.throttle, 1.0);
        assert!(both.brake > 0.0 && both.brake < 1.0);
        assert_eq!(both.steer, 0.0);
        assert_eq!(
            Input::keys(false, false, false, true)
                .with(pad(1.0, 0.0, 0.0))
                .steer,
            1.0
        );
    }

    #[test]
    fn a_light_pedal_is_gentler_and_half_lock_turns_less() {
        let speed = |throttle: f32| {
            let mut car = Car::new([0.0; 3], 0.0);
            run(
                &mut car,
                Input {
                    throttle,
                    ..Input::default()
                },
                1.0,
            );
            car.speed
        };
        // In first the torque scales with the pedal, a little less as the engine
        // turns slower, down its torque curve.
        let ratio = speed(0.5) / speed(1.0);
        assert!(ratio > 0.42 && ratio < 0.52, "{ratio}");
        // Both pedals floored coast, as the keys held together do.
        let mut car = Car::new([0.0; 3], 0.0);
        car.speed = 10.0;
        run(
            &mut car,
            Input {
                throttle: 1.0,
                brake: 1.0,
                steer: 0.0,
                nitrous: false,
            },
            1.0,
        );
        let mut coasting = Car::new([0.0; 3], 0.0);
        coasting.speed = 10.0;
        run(&mut coasting, Input::default(), 1.0);
        assert_eq!(car.speed, coasting.speed);
        // In first the engine's friction slows it hard, as the tuning has it.
        assert!(car.speed > 2.0 && car.speed < 10.0, "{}", car.speed);
        let heading = |steer: f32| {
            let mut car = Car::new([0.0; 3], 0.0);
            car.speed = 10.0;
            run(
                &mut car,
                Input {
                    steer,
                    ..Input::default()
                },
                1.0,
            );
            360.0 - car.heading
        };
        assert!(heading(0.5) > 0.0 && heading(0.5) < heading(1.0) && heading(1.0) < 180.0);
    }

    /// A scene of one placed quad, 20 m square, rising 1 m along +z, at height 5.
    fn ramp(at: [f32; 3]) -> Scene {
        let mut s = Scene {
            positions: vec![
                [-10.0, 0.0, -10.0],
                [10.0, 0.0, -10.0],
                [10.0, 1.0, 10.0],
                [-10.0, 1.0, 10.0],
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            instances: vec![[
                1.0, 0.0, 0.0, at[0], 0.0, 1.0, 0.0, at[1], 0.0, 0.0, 1.0, at[2],
            ]],
            lods: vec![Lods::ONE],
            ..Default::default()
        };
        s.draws.push(Draw {
            first_index: 0,
            index_count: 6,
            vertex_offset: 0,
            first_instance: 0,
            instance_count: 1,
            lod: 0,
            texture: None,
            layers: [None; 6],
            normal_map: None,
            shading: Shading::Ground,
            painted: false,
        });
        s
    }

    #[test]
    fn the_car_stands_on_the_surface_under_it() {
        let scene = ramp([100.0, 5.0, 200.0]);
        let surface = Surface::new(&scene, [100.0, 200.0], 50.0);
        assert_eq!(surface.len(), 2);
        let h = surface.height(100.0, 200.0, 100.0).unwrap();
        assert!((h - 5.5).abs() < 1e-4);
        // Not above the ceiling, not off the quad, not off the square.
        assert_eq!(surface.height(100.0, 200.0, 5.0), None);
        assert_eq!(surface.height(115.0, 200.0, 100.0), None);
        assert_eq!(surface.height(1000.0, 200.0, 100.0), None);
        // Facing +z up the ramp (1 in 20), the car settles on it, nose up as much.
        let mut car = Car::new([100.0, 5.5, 200.0], 0.0);
        settle(&mut car, &surface, 3.0);
        let t = car.transform();
        assert!((t.trans[1] - 5.5).abs() < 0.01, "{:?}", t.trans);
        assert!((t.forward[1] - 0.05).abs() < 0.005, "{:?}", t.forward);
        assert!(t.right[1].abs() < 1e-4 && t.up[1] > 0.99);
        // Off the surface it keeps its height, level.
        let mut away = Car::new([500.0, 3.0, 500.0], 0.0);
        settle(&mut away, &surface, 1.0);
        let t = away.transform();
        assert_eq!(t.trans[1], 3.0);
        assert!(t.up[1] > 0.999_999, "{:?}", t.up);
    }

    #[test]
    fn a_rotated_placement_is_driven_on_where_it_is_drawn() {
        // The ramp turned a quarter round, its rise along +z now along +x.
        let mut scene = ramp([100.0, 5.0, 200.0]);
        scene.instances[0] = [
            0.0, 0.0, -1.0, 100.0, 0.0, 1.0, 0.0, 5.0, 1.0, 0.0, 0.0, 200.0,
        ];
        let surface = Surface::new(&scene, [100.0, 200.0], 50.0);
        let h = surface.height(105.0, 200.0, 100.0).unwrap();
        assert!((h - 5.75).abs() < 1e-4, "{h}");
    }

    /// The GT-R's footprint, about as drawn: 1.9 by 4.7 m, from 0.1 to 1.4 m.
    /// The light bar alternates red and blue every `CycleInterval`, starting red, and
    /// is dark when not flashing; each phase lights its side's two channels at 3.
    #[test]
    fn a_light_bar_flashes_red_then_blue_each_cycle() {
        assert_eq!(bar(None), Bar::Off);
        assert_eq!(bar(Some(f32::NAN)), Bar::Off);
        assert_eq!(bar(Some(-1.0)), Bar::Off);
        let at = |t: f32| bar(Some(t));
        assert_eq!(at(0.0), Bar::Red);
        assert_eq!(at(0.14), Bar::Red);
        assert_eq!(at(0.16), Bar::Blue);
        assert_eq!(at(0.29), Bar::Blue);
        assert_eq!(at(0.31), Bar::Red);
        // A second's worth of ticks: as long red as blue, switching every 0.15 s.
        let phases: Vec<Bar> = (0..120).map(|k| at(k as f32 * TICK)).collect();
        let reds = phases.iter().filter(|&&b| b == Bar::Red).count();
        assert!(reds.abs_diff(60) <= 9, "{reds} of 120 ticks red");
        let switches = phases.windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!(switches, (120.0 * TICK / BAR_CYCLE) as usize);
        assert_eq!(Bar::Off.lights(), [0.0; 4]);
        assert_eq!(Bar::Red.lights(), [3.0, 3.0, 0.0, 0.0]);
        assert_eq!(Bar::Blue.lights(), [0.0, 0.0, 3.0, 3.0]);
    }

    /// A cop's bar flashes while it chases, one phase of its bulbs shown at a time,
    /// and goes dark when it is out of the chase.
    #[test]
    fn only_the_bar_phase_now_is_shown() {
        let mut d = still();
        let local = [[0.0; 3], [1.0; 3]];
        d.pieces = Bar::ALL
            .iter()
            .enumerate()
            .map(|(k, &b)| Piece {
                instance: k,
                local,
                part: None,
                bar: Some(b),
            })
            .collect();
        let shown = |d: &Driving| -> Vec<bool> {
            d.instances().iter().map(|(_, m, _)| m[7] > -1.0).collect()
        };
        assert_eq!(shown(&d), [true, false, false], "dark");
        d.lights = Some(0.0);
        assert_eq!(shown(&d), [false, true, false], "red");
        d.lights = Some(BAR_CYCLE * 1.5);
        assert_eq!(shown(&d), [false, false, true], "blue");
    }

    /// The chase camera shakes when a tyre bursts while driving, not for one burst
    /// before (`--burst`'s start) nor one reinflating, and is otherwise exactly where
    /// the car's chase puts it.
    #[test]
    fn a_tyre_bursting_shakes_the_chase_camera() {
        assert!(newly_burst([true; 4], [0.0, REINFLATE, 0.0, 0.0]));
        assert!(!newly_burst(
            [true, false, true, true],
            [0.0, REINFLATE - TICK, 0.0, 0.0]
        ));
        assert!(!newly_burst([true; 4], [0.0; 4]));
        let mut d = still();
        d.shake = Some(crate::shake::Shake::new(
            frostbite::camera_shake::BurstShake {
                magnitude: [0.2; 3],
                frequency: 30.0,
                octaves: 1,
                roughness: 0.01,
                hold: 0.1,
                damp: 0.05,
            },
        ));
        let camera = |d: &Driving| {
            let mut c = Camera::new([0.0; 3], 0.0, 0.0, 64, 64);
            d.chase(&mut c);
            (c.origin, c.yaw, c.pitch)
        };
        let plain = |d: &Driving| {
            let mut c = Camera::new([0.0; 3], 0.0, 0.0, 64, 64);
            d.car.chase(&mut c, d.orbit);
            (c.origin, c.yaw, c.pitch)
        };
        d.car.burst_tyre(0);
        d.step(Input::default(), 0.1);
        assert_eq!(camera(&d), plain(&d), "burst before, not shaken");
        d.shake.as_mut().unwrap().burst();
        d.step(Input::default(), 0.05);
        assert_ne!(camera(&d), plain(&d), "shaken");
        d.step(Input::default(), 1.0 / 4.0);
        d.step(Input::default(), 1.0 / 4.0);
        d.step(Input::default(), 1.0 / 4.0);
        assert_eq!(camera(&d), plain(&d), "still again");
    }

    /// A test car standing at the origin on flat ground, facing +z.
    pub(crate) fn still() -> Driving {
        Driving {
            streaming: None,
            name: "car_test".into(),
            car: Car::new([0.0; 3], 0.0),
            handling: gtr(),
            bought: Bought::new(),
            surface: Surface::new(&Scene::default(), [0.0; 2], 10.0).into(),
            parts: Vec::new(),
            wheels: Vec::new(),
            spin: Vec::new(),
            ride: 0.15,
            body: body(),
            pieces: Vec::new(),
            world: Transform::IDENTITY,
            orbit: 0.0,
            lag: 0.0,
            timed: StepTimes::default(),
            lights: None,
            race: None,
            cops: None,
            rivals: Vec::new(),
            pacer: None,
            career: None,
            shake: None,
            parked: None,
            traffic: None,
            fallen: Fallen::default(),
            events: None,
            garage: None,
            menu: None,
            map: None,
            swap: Swap::default(),
            voice: 0,
        }
    }

    /// A car named `name` put together of the instances `instances` of what draws it, its
    /// voice 7, standing 0.3 m up.
    pub(crate) fn fitted(name: &str, instances: &[usize]) -> Fitted {
        let mesh = Mesh {
            name: String::new(),
            kind: String::new(),
            partition: [0; 16],
        };
        let piece = |&instance: &usize| Piece {
            instance,
            local: [[-1.0; 3], [1.0; 3]],
            part: None,
            bar: None,
        };
        Fitted {
            car: vehicle::Car {
                name: name.into(),
                mesh,
                handling: gtr(),
                parts: Vec::new(),
                wheels: Vec::new(),
                left_out: Vec::new(),
                paint: None,
                paint_material: None,
                livery: None,
                window_tint: None,
                voice: Some(7),
            },
            ride: 0.3,
            body: body(),
            pieces: instances.iter().map(piece).collect(),
            bought: Bought::new(),
        }
    }

    /// A car driven in the first one's place is moved in the part that draws it, the first
    /// out of sight in the scene; the next takes its place, the first staying hidden.
    #[test]
    fn a_car_driven_in_anothers_place_hides_the_first() {
        let mut d = still();
        d.pieces = fitted("car_test", &[3]).pieces;
        d.car.position = [5.0, 0.0, 2.0];
        assert_eq!(d.instances()[0].0, 3);
        d.swap_to(fitted("car_a", &[0, 1]), 100);
        assert_eq!((d.name.as_str(), d.voice, d.ride), ("car_a", 7, 0.3));
        assert_eq!(d.car.position, [5.0, 0.0, 2.0]);
        let scene = d.instances();
        assert_eq!(scene.len(), 1);
        assert_eq!(scene[0].0, 3);
        assert!(scene[0].1[7] < -PARKED_DEPTH / 2.0, "{:?}", scene[0].1);
        assert_eq!(d.own().iter().map(|o| o.0).collect::<Vec<_>>(), [0, 1]);
        d.swap_to(fitted("car_b", &[0]), 101);
        assert_eq!(d.swap.drawn_as, Some(101));
        assert_eq!(d.swap.hidden.iter().map(|h| h.0).collect::<Vec<_>>(), [3]);
        assert_eq!(d.own().len(), 1);
    }

    /// `cop` alone chasing.
    pub(crate) fn chased_by(cop: Driving) -> Cops {
        Cops {
            cars: vec![("t".to_string(), cop)],
            chasing: 1,
            pursuit: Pursuit::default(),
            escalation: None,
            night: false,
            wear: Vec::new(),
            damage: None,
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: None,
        }
    }

    fn body() -> Body {
        Body::of([[-0.95, -0.05, -2.35], [0.95, 1.25, 2.35]], 0.15)
    }

    /// A scene of quads (corners in order, world space), each drawn as given.
    pub(crate) fn quads(list: &[([[f32; 3]; 4], Shading)]) -> Scene {
        let mut s = Scene {
            instances: vec![[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]],
            lods: vec![Lods::ONE],
            ..Default::default()
        };
        for (q, shading) in list {
            let base = s.positions.len() as i32;
            s.positions.extend_from_slice(q);
            s.draws.push(Draw {
                first_index: s.indices.len() as u32,
                index_count: 6,
                vertex_offset: base,
                first_instance: 0,
                instance_count: 1,
                lod: 0,
                texture: None,
                layers: [None; 6],
                normal_map: None,
                shading: *shading,
                painted: false,
            });
            s.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        }
        s
    }

    /// Flat ground 200 m square at height 0.
    pub(crate) fn ground() -> ([[f32; 3]; 4], Shading) {
        let e = 100.0;
        (
            [[-e, 0.0, -e], [e, 0.0, -e], [e, 0.0, e], [-e, 0.0, e]],
            Shading::Ground,
        )
    }

    /// `scene` with `quad` drawn once more, as a new instance moved by `offset` (x, z),
    /// whose mesh is driven on by its name if `driven`; that instance's index.
    fn placed_quad(
        scene: &mut Scene,
        (q, shading): ([[f32; 3]; 4], Shading),
        offset: [f32; 2],
        driven: bool,
    ) -> usize {
        let i = scene.instances.len();
        let mut m = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        (m[3], m[11]) = (offset[0], offset[1]);
        scene.instances.push(m);
        scene.lods.push(Lods::ONE);
        scene.driven.resize(i, false);
        scene.driven.push(driven);
        let base = scene.positions.len() as i32;
        scene.positions.extend_from_slice(&q);
        scene.draws.push(Draw {
            first_index: scene.indices.len() as u32,
            index_count: 6,
            vertex_offset: base,
            first_instance: i as u32,
            instance_count: 1,
            lod: 0,
            texture: None,
            layers: [None; 6],
            normal_map: None,
            shading,
            painted: false,
        });
        scene.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        i
    }

    #[test]
    fn a_drivable_plots_deck_is_driven_on_high_above_the_ground() {
        // A bridge's deck 20 m over the ground, in a concrete shader: overhead, unless
        // its mesh is a drivable plot's.
        let deck = || {
            let q = [
                [0.0, 20.0, -5.0],
                [40.0, 20.0, -5.0],
                [40.0, 20.0, 5.0],
                [0.0, 20.0, 5.0],
            ];
            (q, Shading::Colour)
        };
        for (driven, want) in [(false, 0.0), (true, 20.0)] {
            let mut scene = quads(&[ground()]);
            placed_quad(&mut scene, deck(), [0.0; 2], driven);
            let surface = Surface::new(&scene, [0.0; 2], 60.0);
            assert_eq!(
                surface.height(20.0, 0.0, 100.0),
                Some(want),
                "driven {driven}"
            );
        }
        assert!(nfsh_render::scene::driven(
            "worldassets_roboto/palmerabeach/infrastructure/plot_drv_pbh_infra_drawbridge/plot_drv_pbh_infra_drawbridge_02_mesh"
        ));
        assert!(!nfsh_render::scene::driven(
            "worldassets_roboto/palmerabeach/infrastructure/plot_drv_pbh_infra_drawbridge/brdg_pbh_infra_drawbridge_02_mesh"
        ));
    }

    #[test]
    fn cat_eyes_are_not_solid() {
        assert!(!solid(&Shading::CatEye { switch: 15_000.0 }));
        assert!(solid(&Shading::Colour));
    }

    #[test]
    fn the_roof_is_the_top_of_what_is_solid_overhead_too() {
        // A roof 20 m over the ground, in a concrete shader: the car never reaches it, so
        // it is no height driven on, but it is the roof rain stops on.
        let roof = [
            [0.0, 20.0, -5.0],
            [40.0, 20.0, -5.0],
            [40.0, 20.0, 5.0],
            [0.0, 20.0, 5.0],
        ];
        let mut scene = quads(&[ground()]);
        placed_quad(&mut scene, (roof, Shading::Colour), [0.0; 2], false);
        let surface = Surface::new(&scene, [0.0; 2], 60.0);
        assert_eq!(surface.height(20.0, 0.0, 100.0), Some(0.0));
        assert_eq!(surface.roof(20.0, 0.0), Some(20.0));
        assert_eq!(surface.roof(39.0, 4.0), Some(20.0));
        // Beside it, the ground; off the patch, nothing.
        assert_eq!(surface.roof(-20.0, 0.0), Some(0.0));
        assert_eq!(surface.roof(20.0, 9.0), Some(0.0));
        assert_eq!(surface.roof(500.0, 0.0), None);
        // A slope's roof is its height at the square's middle, rounded up a tenth.
        let slope = [
            [-10.0, 0.0, -10.0],
            [10.0, 0.0, -10.0],
            [10.0, 5.0, 10.0],
            [-10.0, 5.0, 10.0],
        ];
        let surface = Surface::new(&quads(&[(slope, Shading::Ground)]), [0.0; 2], 10.0);
        // The square from z 0 to 2: its middle z 1, 2.75 m up.
        assert_eq!(surface.roof(0.5, 0.2), Some(2.8));
    }

    #[test]
    fn a_surface_of_patches_is_all_of_them_together() {
        let wall = |x: f32| {
            let quad = [[x, 0.0, -5.0], [x, 2.0, -5.0], [x, 2.0, 5.0], [x, 0.0, 5.0]];
            (quad, Shading::Colour)
        };
        let deck = [
            [-9.0, 1.0, -9.0],
            [9.0, 1.0, -9.0],
            [9.0, 1.0, 9.0],
            [-9.0, 1.0, 9.0],
        ];
        let low = quads(&[ground(), wall(20.0)]);
        let high = quads(&[(deck, Shading::Ground)]);
        let patch = |s: &Scene, e: f32| Arc::new(Patch::over(s, [-e; 2], [e; 2]));
        let s = Surface::of(vec![patch(&low, 40.0), patch(&high, 16.0)]);
        // The highest under the ceiling, whichever patch it is in.
        assert_eq!(s.height(0.0, 0.0, 5.0), Some(1.0));
        assert_eq!(s.height(0.0, 0.0, 0.5), Some(0.0));
        assert_eq!(s.height(30.0, 0.0, 5.0), Some(0.0));
        assert!(s.covers(30.0, 0.0) && !s.covers(50.0, 0.0));
        assert!(!s.sees([10.0, 1.0, 0.0], [30.0, 1.0, 0.0]), "the wall");
        assert_eq!((s.len(), s.wall_count()), (4, 2));
        // Nothing to cover, nothing held.
        let none = Patch::over(&low, [0.0; 2], [f32::NAN, 10.0]);
        assert_eq!(Surface::of(vec![Arc::new(none)]).len(), 0);
        assert_eq!(Surface::default().height(0.0, 0.0, 5.0), None);
    }

    /// A wall across x from -`half` to `half` at `z`, from `lo` to `hi` high.
    fn wall_at(z: f32, half: f32, lo: f32, hi: f32) -> ([[f32; 3]; 4], Shading) {
        (
            [[-half, lo, z], [half, lo, z], [half, hi, z], [-half, hi, z]],
            Shading::Colour,
        )
    }

    #[test]
    fn what_a_car_goes_through_is_no_wall_nor_ground() {
        // A hedge: its face across the road, and its top a car could stand on.
        let top = [
            [-5.0, 1.0, 9.0],
            [5.0, 1.0, 9.0],
            [5.0, 1.0, 11.0],
            [-5.0, 1.0, 11.0],
        ];
        let mut scene = quads(&[ground()]);
        placed_quad(&mut scene, wall_at(9.0, 5.0, 0.0, 1.0), [0.0; 2], false);
        placed_quad(&mut scene, (top, Shading::Colour), [0.0; 2], false);
        let found = |s: &Scene| {
            let s = Surface::new(s, [0.0; 2], 60.0);
            (s.wall_count(), s.height(0.0, 10.0, 5.0))
        };
        assert_eq!(found(&scene), (2, Some(1.0)));
        scene.meets = vec![
            Meets::Stops,
            Meets::Through,
            Meets::Breaks(Default::default()),
        ];
        assert_eq!(found(&scene), (0, Some(0.0)));
        // An awning without a body: driven through, but dry under it.
        scene.meets[2] = Meets::Through;
        assert_eq!(found(&scene), (0, Some(0.0)));
        let surface = Surface::new(&scene, [0.0; 2], 60.0);
        assert_eq!(surface.roof(0.5, 10.5), Some(1.0));
    }

    #[test]
    fn a_wall_hides_what_is_behind_it_and_lower() {
        let surface = Surface::new(
            &quads(&[ground(), wall_at(40.0, 10.0, 0.0, 3.0)]),
            [0.0; 2],
            90.0,
        );
        let eye = [0.0, 2.0, 0.0];
        assert!(!surface.sees(eye, [0.0, 1.0, 80.0]), "behind it");
        assert!(surface.sees(eye, [0.0, 1.0, 39.0]), "before it");
        assert!(surface.sees(eye, [30.0, 1.0, 80.0]), "past its end");
        assert!(surface.sees(eye, [0.0, 9.0, 80.0]), "over it");
        assert!(surface.sees(eye, [0.0, 1.0, -80.0]), "the other way");
        // The patch holds -90 to 90: a line from off it still meets its wall, one wholly
        // off it nothing.
        let off = [0.0, 2.0, -150.0];
        assert!(!surface.sees(off, [0.0, 1.0, 80.0]), "from off the patch");
        assert!(
            surface.sees([200.0, 2.0, 0.0], [300.0, 1.0, 80.0]),
            "off it"
        );
        // A kerb under the line hides nothing.
        let kerb = Surface::new(
            &quads(&[ground(), wall_at(40.0, 10.0, 0.0, 0.2)]),
            [0.0; 2],
            90.0,
        );
        assert!(kerb.sees(eye, [0.0, 1.0, 80.0]), "over a kerb");
        assert!(
            !kerb.sees([0.0, 0.1, 0.0], [0.0, 0.1, 80.0]),
            "along the ground"
        );
    }

    /// Drives `car` on `surface` for `seconds` with `input` held, colliding and
    /// riding each tick; the furthest its nose reached along +z.
    fn drive(car: &mut Car, surface: &Surface, input: Input, seconds: f32) -> f32 {
        let (h, b) = (gtr(), body());
        let mut nose = f32::NEG_INFINITY;
        for _ in 0..(seconds / TICK).round() as usize {
            car.step(&h, input, TICK);
            car.collide(surface, &b, &h);
            car.suspend(surface, &h, RIDE, TICK);
            let (forward, right) = car.axes();
            for a in [-1.0, 1.0] {
                let z = car.position[2]
                    + forward[2] * (b.centre[1] + b.half[1])
                    + right[2] * (b.centre[0] + a * b.half[0]);
                nose = nose.max(z);
            }
        }
        nose
    }

    /// Whether the two GT-R bodies at `a` and `b` overlap in plan, by more than a
    /// millimetre.
    fn overlapping(a: &Car, b: &Car) -> bool {
        let bd = body();
        let shrunk = Body {
            half: bd.half.map(|h| h - 0.001),
            ..bd
        };
        let (h, mut a, mut b) = (gtr(), *a, *b);
        collide_cars(
            Meeting {
                car: &mut a,
                body: &shrunk,
                handling: &h,
            },
            Meeting {
                car: &mut b,
                body: &shrunk,
                handling: &h,
            },
        )
        .is_some()
    }

    /// Steps the two cars `seconds` with nothing held, meeting each tick on flat
    /// ground; whether they ever overlapped after a tick.
    fn meet(a: &mut Car, b: &mut Car, seconds: f32) -> bool {
        let (h, bd) = (gtr(), body());
        let mut overlapped = false;
        for _ in 0..(seconds / TICK).round() as usize {
            a.step(&h, Input::default(), TICK);
            b.step(&h, Input::default(), TICK);
            collide_cars(
                Meeting {
                    car: a,
                    body: &bd,
                    handling: &h,
                },
                Meeting {
                    car: b,
                    body: &bd,
                    handling: &h,
                },
            );
            overlapped |= overlapping(a, b);
        }
        overlapped
    }

    #[test]
    fn two_cars_that_meet_push_apart_without_overlapping() {
        // Head on, each at 15 m/s, 20 m apart.
        let mut a = Car::new([0.0, 0.0, 0.0], 0.0);
        let mut b = Car::new([0.0, 0.0, 20.0], 180.0);
        a.speed = 15.0;
        b.speed = 15.0;
        assert!(!meet(&mut a, &mut b, 3.0));
        // They stopped each other and bounced a little apart, still in line.
        assert!(
            a.speed.abs() < 3.0 && b.speed.abs() < 3.0,
            "{} {}",
            a.speed,
            b.speed
        );
        assert!(b.position[2] - a.position[2] >= 2.0 * body().half[1] - 0.01);
        assert!(
            a.position[0].abs() < 0.01 && a.yaw_rate.abs() < 0.1,
            "{a:?}"
        );

        // Rear-ended, just touching: momentum is kept, and of the speed between
        // them CAR_RESTITUTION comes back: equal masses share it out.
        let (h, bd) = (gtr(), body());
        let mut a = Car::new([0.0, 0.0, 0.0], 0.0);
        let mut b = Car::new([0.0, 0.0, 2.0 * bd.half[1] - 0.01], 0.0);
        a.speed = 20.0;
        let contact = collide_cars(
            Meeting {
                car: &mut a,
                body: &bd,
                handling: &h,
            },
            Meeting {
                car: &mut b,
                body: &bd,
                handling: &h,
            },
        )
        .unwrap();
        // Closing at the speed between them, the way out pointing from b to a.
        assert!((contact.closing - 20.0).abs() < 1e-3, "{contact:?}");
        assert!((contact.normal[1] + 1.0).abs() < 1e-3, "{contact:?}");
        let (ea, eb) = (
            10.0 * (1.0 - CAR_RESTITUTION),
            10.0 * (1.0 + CAR_RESTITUTION),
        );
        assert!((a.speed - ea).abs() < 1e-3 && (b.speed - eb).abs() < 1e-3);
        assert!(!overlapping(&a, &b));

        // T-boned off centre: the one hit turns.
        let mut a = Car::new([-6.0, 0.0, 1.5], 90.0);
        let mut b = Car::new([0.0, 0.0, 0.0], 0.0);
        a.speed = 15.0;
        assert!(!meet(&mut a, &mut b, 0.5));
        assert!(b.yaw_rate.abs() > 5.0, "{}", b.yaw_rate);
        assert!(b.slide < -1.0, "{}", b.slide);
    }

    /// Each escalation tag drives its own car: the Charger's and killswitch tags the
    /// Charger, the Corvette's the Corvette, the Crown Vic's and any other the Crown Vic.
    #[test]
    fn each_cop_tag_drives_its_own_car() {
        let crown_vic = (vehicle::COP_CAR, vehicle::COP_CAR);
        for (tag, car) in [
            ("cop_dodgecharger_night_vehicletag", vehicle::COP_CHARGER),
            ("Cop_DodgeCharger_DAY_VehicleTag", vehicle::COP_CHARGER),
            ("killswitchvehicletag_night", vehicle::COP_CHARGER),
            ("cop_corvette_day_vehicletag", vehicle::COP_CORVETTE),
            ("cop_crownvic_night_vehicletag", crown_vic),
            (FIRST_TAG, crown_vic),
            ("rhino", crown_vic),
        ] {
            assert_eq!(cop_model(tag), car, "{tag}");
        }
    }

    #[test]
    fn cars_apart_or_at_other_heights_do_not_meet() {
        let (h, bd) = (gtr(), body());
        let mut a = Car::new([0.0, 0.0, 0.0], 0.0);
        let mut b = Car::new([2.5, 0.0, 0.0], 0.0);
        let meets = |a: &mut Car, b: &mut Car| {
            collide_cars(
                Meeting {
                    car: a,
                    body: &bd,
                    handling: &h,
                },
                Meeting {
                    car: b,
                    body: &bd,
                    handling: &h,
                },
            )
            .is_some()
        };
        assert!(!meets(&mut a, &mut b));
        // Side by side but one on a bridge above.
        b.position = [1.0, 5.0, 0.0];
        assert!(!meets(&mut a, &mut b));
        // On top of each other, a NaN speed: pushed apart, the speeds left alone.
        b.position = [0.0, 0.0, 1.0];
        b.speed = f32::NAN;
        assert!(meets(&mut a, &mut b));
        assert!(a.position.iter().all(|x| x.is_finite()));
        assert_eq!(a.speed, 0.0);
    }

    #[test]
    fn a_wall_stops_the_car() {
        let scene = quads(&[ground(), wall_at(30.0, 20.0, -0.5, 1.5)]);
        let surface = Surface::new(&scene, [0.0; 2], 60.0);
        assert_eq!((surface.len(), surface.wall_count()), (2, 2));
        let mut car = Car::new([0.0; 3], 0.0);
        car.speed = 25.0;
        let nose = drive(&mut car, &surface, Input::default(), 3.0);
        // Never more than a tick's travel into it, and it doesn't go through.
        assert!(nose < 30.0 + 0.25, "{nose}");
        assert!(car.position[2] < 30.0, "{:?}", car.position);
        // It stops there, bounced a little off it, not stuck to it or flung.
        assert!(car.speed.abs() < 3.0, "{}", car.speed);
        assert!(car.position[2] > 25.0, "{:?}", car.position);
        // The blow is heard at the speed it closed at: below the 25 m/s it set off
        // at, the engine's friction, drag and rolling having slowed it on the way.
        assert!((15.0..25.0).contains(&car.blow.wall), "{:?}", car.blow);
        assert_eq!(car.blow.car, 0.0);
        // Where it struck: the wall's face, before the car, about on its line.
        let [x, z] = car.blow.at.unwrap();
        assert!((29.0..30.5).contains(&z) && x.abs() < 1.5, "{x} {z}");
        // Square on, it barely slides along the wall: no scrape to speak of.
        assert!(car.blow.scrape < 1.0, "{:?}", car.blow);
        // Driving on into it keeps it there.
        let nose = drive(
            &mut car,
            &surface,
            Input::keys(true, false, false, false),
            2.0,
        );
        assert!(nose < 30.0 + 0.1, "{nose}");
    }

    #[test]
    fn a_glancing_blow_slides_the_car_along_the_wall() {
        let scene = quads(&[ground(), wall_at(30.0, 90.0, -0.5, 1.5)]);
        let surface = Surface::new(&scene, [0.0; 2], 100.0);
        // 15° into the wall at 25 m/s.
        let mut car = Car::new([0.0, 0.0, 15.0], 75.0);
        car.speed = 25.0;
        let nose = drive(&mut car, &surface, Input::default(), 2.0);
        assert!(nose < 30.0 + 0.25, "{nose}");
        // It goes on along the wall (+x), slowed by the blow and the friction,
        // turned towards running along it.
        let (v, _) = car.motion();
        assert!(v[0] > 10.0 && v[0] < 25.0, "{v:?}");
        assert!(car.position[2] < 30.0, "{:?}", car.position);
        assert!(
            car.heading > 30.0 && car.heading < 150.0 || car.heading < 15.0,
            "{}",
            car.heading
        );
    }

    #[test]
    fn a_car_steered_along_a_wall_scrapes_it() {
        let scene = quads(&[ground(), wall_at(30.0, 200.0, -0.5, 1.5)]);
        let surface = Surface::new(&scene, [0.0; 2], 200.0);
        // 15° into the wall at 25 m/s, close to it.
        let mut car = Car::new([0.0, 0.0, 26.0], 75.0);
        car.speed = 25.0;
        drive(&mut car, &surface, Input::default(), 0.5);
        // It struck it, and slides along it at most the speed it came in at.
        assert!(car.blow.wall > 0.5, "{:?}", car.blow);
        assert!((5.0..25.0).contains(&car.blow.scrape), "{:?}", car.blow);
        // Held against it by the steering, it scrapes on, tick after tick.
        let press = Input::keys(true, false, false, true);
        let mut touches = 0;
        for _ in 0..60 {
            car.blow = Blows::default();
            drive(&mut car, &surface, press, TICK);
            touches += usize::from(car.blow.scrape > 0.5);
        }
        assert!(touches > 30, "{touches} of 60 ticks, {:?}", car.blow);
    }

    #[test]
    fn a_kerb_lifts_the_car_and_a_step_or_beam_overhead_does_not_stop_it() {
        // A kerb 0.15 m high from z = 20 to 22: its face, below the climb, and top.
        let kerb_top = (
            [
                [-20.0, 0.15, 20.0],
                [20.0, 0.15, 20.0],
                [20.0, 0.15, 22.0],
                [-20.0, 0.15, 22.0],
            ],
            Shading::Colour,
        );
        let beam = wall_at(40.0, 20.0, 2.0, 3.0);
        let scene = quads(&[ground(), wall_at(20.0, 20.0, 0.0, 0.15), kerb_top, beam]);
        let surface = Surface::new(&scene, [0.0; 2], 60.0);
        let h = gtr();
        let mut car = Car::new([0.0; 3], 0.0);
        car.speed = 10.0;
        let mut top = 0.0f32;
        let light = Input {
            throttle: 0.3,
            ..Input::default()
        };
        for _ in 0..(3.0 / TICK) as usize {
            car.step(&h, light, TICK);
            assert_eq!(car.collide(&surface, &body(), &h), 0);
            car.suspend(&surface, &h, RIDE, TICK);
            top = top.max(car.position[1]);
        }
        // On its springs, the body rises most of the kerb's height in its 0.2 s on it.
        assert!((0.08..0.2).contains(&top), "{top} {:?}", car.position);
        // Past the beam, back down on the ground.
        assert!(
            car.position[2] > 41.0 && car.position[1].abs() < 0.01,
            "{:?}",
            car.position
        );
        // A step as high as the bumper stops it.
        let scene = quads(&[ground(), wall_at(20.0, 20.0, 0.0, 0.4)]);
        let surface = Surface::new(&scene, [0.0; 2], 60.0);
        let mut car = Car::new([0.0; 3], 0.0);
        car.speed = 10.0;
        let nose = drive(&mut car, &surface, Input::default(), 3.0);
        assert!(nose < 20.0 + 0.1, "{nose}");
    }

    /// d1_circuitrace_07's hill (point 474 of its path): the road climbs 15% from a level
    /// stretch, and its tiles' skirts hang from their top edges, on the road, to 1.4 m
    /// under it. Measured from the car's own height they stood half a metre over it under
    /// a long car's nose: an F-150 stopped dead there every lap.
    #[test]
    fn a_skirt_under_a_climbing_road_is_no_wall_and_a_barrier_on_it_is() {
        let ramp = (
            [
                [-20.0, 0.0, 20.0],
                [20.0, 0.0, 20.0],
                [20.0, 6.0, 60.0],
                [-20.0, 6.0, 60.0],
            ],
            Shading::Colour,
        );
        // At z = 26 the road is 0.9 m up; the skirt goes from there to 1.4 m under.
        let skirt = (
            [
                [-20.0, 0.9, 26.0],
                [20.0, 0.9, 26.0],
                [20.0, -0.5, 25.9],
                [-20.0, -0.5, 25.9],
            ],
            Shading::Colour,
        );
        let climb = Input {
            throttle: 1.0,
            ..Input::default()
        };
        let surface = Surface::new(&quads(&[ground(), ramp, skirt]), [0.0; 2], 60.0);
        assert!(surface.wall_count() > 0);
        let mut car = Car::new([0.0, 0.0, 10.0], 0.0);
        car.speed = 20.0;
        let (h, b) = (gtr(), body());
        for _ in 0..(1.5 / TICK) as usize {
            car.step(&h, climb, TICK);
            assert_eq!(car.collide(&surface, &b, &h), 0, "{:?}", car.position);
            car.suspend(&surface, &h, RIDE, TICK);
        }
        assert!(car.position[2] > 35.0, "{:?}", car.position);
        // A barrier a metre high standing on the climbing road still stops it.
        let barrier = wall_at(30.0, 20.0, 1.5, 2.5);
        let surface = Surface::new(&quads(&[ground(), ramp, barrier]), [0.0; 2], 60.0);
        let mut car = Car::new([0.0, 0.0, 10.0], 0.0);
        car.speed = 20.0;
        let nose = drive(&mut car, &surface, climb, 3.0);
        assert!(nose < 30.0 + 0.1, "{nose}");
    }

    /// A ramp across the whole surface rising `grade` (rise over run) along +z, or
    /// along +x `sideways`, level at the origin.
    fn slope_of(grade: f32, sideways: bool) -> Surface {
        let e = 60.0;
        let at = |x: f32, z: f32| [x, grade * if sideways { x } else { z }, z];
        let q = [at(-e, -e), at(e, -e), at(e, e), at(-e, e)];
        Surface::new(&quads(&[(q, Shading::Ground)]), [0.0; 2], e)
    }

    /// How fast a GT-R at 20 m/s on `surface`, from `at` facing `heading`, coasts
    /// after a second.
    fn coasted(surface: &Surface, at: [f32; 3], heading: f32) -> f32 {
        let mut car = Car::new(at, heading);
        settle(&mut car, surface, 1.0);
        car.speed = 20.0;
        drive(&mut car, surface, Input::default(), 1.0);
        car.speed
    }

    /// Measured before this: a GT-R started up a 25% grade as fast as on the level.
    #[test]
    fn its_weight_slows_a_car_up_a_slope_and_speeds_it_down_one() {
        let grade = 0.1f32;
        let pull = G * grade / grade.hypot(1.0);
        let level = coasted(&slope_of(0.0, false), [0.0, 0.0, -10.0], 0.0);
        let hill = slope_of(grade, false);
        let up = coasted(&hill, [0.0, -1.0, -10.0], 0.0);
        let down = coasted(&hill, [0.0, 1.0, 10.0], 180.0);
        assert!(
            (level - up - pull).abs() < 0.1 * pull,
            "{level} {up} {pull}"
        );
        assert!(
            (down - level - pull).abs() < 0.1 * pull,
            "{level} {down} {pull}"
        );
        // Across a slope: at heading 0 the right is -x, so its left side is up.
        let side = slope_of(grade, true);
        let mut car = Car::new([0.0; 3], 0.0);
        settle(&mut car, &side, 1.0);
        assert!(
            (car.slope[1] + grade / grade.hypot(1.0)).abs() < 1e-3,
            "{:?}",
            car.slope
        );
        car.speed = 20.0;
        // Unheld it would slide at 1 m/s after a second; its tyres hold it to a slow
        // crab, at a slip angle, and (more of its weight on the front) it turns
        // downhill a little, as a car does on a cambered road.
        for _ in 0..4 {
            drive(&mut car, &side, Input::default(), 0.25);
            assert!(car.slide.abs() < 0.2, "{}", car.slide);
        }
        assert!(
            car.position[0] < 0.0 && car.position[0] > -0.5,
            "{:?}",
            car.position
        );
    }

    #[test]
    fn at_rest_the_body_stands_still_on_its_springs() {
        let surface = Surface::new(&quads(&[ground()]), [0.0; 2], 60.0);
        let mut car = Car::new([0.0; 3], 30.0);
        settle(&mut car, &surface, 2.0);
        assert!(car.position[1].abs() < 1e-4, "{:?}", car.position);
        assert!(car.pitch.abs() < 1e-5 && car.roll.abs() < 1e-5);
        assert!(
            car.travel.iter().all(|c| c.abs() < 1e-4),
            "{:?}",
            car.travel
        );
    }

    #[test]
    fn a_kerb_pitches_the_body_and_it_settles() {
        // The kerb 0.15 m high and 2 m long, under both sides.
        let top = (
            [
                [-20.0, 0.15, 20.0],
                [20.0, 0.15, 20.0],
                [20.0, 0.15, 22.0],
                [-20.0, 0.15, 22.0],
            ],
            Shading::Colour,
        );
        let scene = quads(&[ground(), wall_at(20.0, 20.0, 0.0, 0.15), top]);
        let surface = Surface::new(&scene, [0.0; 2], 60.0);
        let mut car = Car::new([0.0; 3], 0.0);
        car.speed = 10.0;
        let light = Input {
            throttle: 0.3,
            ..Input::default()
        };
        let (mut up, mut down) = (0.0f32, 0.0f32);
        for _ in 0..(3.0 / TICK) as usize {
            drive(&mut car, &surface, light, TICK);
            up = up.max(car.pitch.to_degrees());
            down = down.min(car.pitch.to_degrees());
        }
        // The front wheels up first, nose up; then the rear, nose down.
        assert!(up > 1.0 && up < 6.0, "{up}");
        assert!(down < -0.5 && down > -6.0, "{down}");
        // Past it, the body comes back to rest.
        assert!(car.position[2] > 30.0, "{:?}", car.position);
        // Stopped there (no squat from the throttle), it comes to rest level.
        car.accel = [0.0; 2];
        settle(&mut car, &surface, 2.0);
        assert!(
            car.pitch.to_degrees().abs() < 0.05,
            "{}",
            car.pitch.to_degrees()
        );
        assert!(car.position[1].abs() < 0.005 && car.climb.abs() < 0.01);
    }

    #[test]
    fn braking_dips_the_nose_and_power_squats_it() {
        let surface = Surface::new(&quads(&[ground()]), [0.0; 2], 90.0);
        let mut car = Car::new([0.0, 0.0, -50.0], 0.0);
        car.speed = 25.0;
        drive(&mut car, &surface, held(false, true, false, false), 0.6);
        let dive = car.pitch.to_degrees();
        assert!((-3.0..-0.5).contains(&dive), "{dive}");
        let mut car = Car::new([0.0, 0.0, -50.0], 0.0);
        drive(&mut car, &surface, held(true, false, false, false), 0.6);
        let squat = car.pitch.to_degrees();
        assert!((0.3..3.0).contains(&squat), "{squat}");
    }

    #[test]
    fn a_hard_turn_rolls_the_body_out_of_it() {
        let surface = Surface::new(&quads(&[ground()]), [0.0; 2], 90.0);
        let roll = |input: Input| {
            let mut car = Car::new([0.0; 3], 0.0);
            car.speed = 25.0;
            drive(&mut car, &surface, input, 2.5);
            (car.roll.to_degrees(), car.travel)
        };
        let (right, travel) = roll(held(false, false, false, true));
        let (left, _) = roll(held(false, false, true, false));
        // Turning right, its left side (outside) sinks, its right rises.
        assert!((1.0..6.0).contains(&right), "{right}");
        assert!(travel[0] > travel[1] && travel[2] > travel[3], "{travel:?}");
        assert!((right + left).abs() < 0.05, "{right} {left}");
    }

    #[test]
    fn the_shortest_way_out_is_away_from_the_wall_the_car_is_in_front_of() {
        let (f, r) = ([0.0, 1.0], [1.0, 0.0]);
        // A wall across z = 2, the box's front edge at 2.35: out back along -z.
        let (n, depth) =
            overlap([0.0, 0.0], f, r, [0.95, 2.35], [[-5.0, 2.0], [5.0, 2.0]]).unwrap();
        assert!(
            (n[0] - 0.0).abs() < 1e-6 && (n[1] + 1.0).abs() < 1e-6 && (depth - 0.35).abs() < 1e-5
        );
        assert_eq!(
            overlap([0.0, 0.0], f, r, [0.95, 2.35], [[-5.0, 3.0], [5.0, 3.0]]),
            None
        );
        // A triangle cut to a band: its edges where they cross it.
        let t = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 4.0, 0.0]];
        let seg = across(&t, [1.0, 2.0]).unwrap();
        let xs = [seg[0][0].min(seg[1][0]), seg[0][0].max(seg[1][0])];
        assert!(
            (xs[0] - 0.0).abs() < 1e-5 && (xs[1] - 3.0).abs() < 1e-5,
            "{seg:?}"
        );
        assert_eq!(across(&t, [5.0, 6.0]), None);
    }

    fn mesh() -> Mesh {
        Mesh {
            name: "wheel".into(),
            kind: "RigidMeshAsset".into(),
            partition: [0; 16],
        }
    }

    /// The GT-R's front left and rear right wheels, as its blueprint has them.
    const WHEELS: [Wheel; 2] = [
        Wheel {
            centre: [0.781, 0.192, 1.391],
            front: true,
            radius: 0.34,
            rim: 0.254,
        },
        Wheel {
            centre: [-0.799, 0.192, -1.391],
            front: false,
            radius: 0.34,
            rim: 0.254,
        },
    ];

    fn part(wheel: usize, spins: bool) -> Part {
        Part {
            mesh: mesh(),
            transform: Transform::IDENTITY,
            wheel: Some(wheel),
            spins,
        }
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
    }

    #[test]
    fn the_wheels_go_at_their_centres_and_the_front_ones_steer() {
        let still = [0.0; 2];
        // Straight, a wheel's part is at its centre, as fitted.
        let t = place_part(&part(0, true), &WHEELS, 0.0, &still);
        assert!(close(t.trans, WHEELS[0].centre));
        assert!(close(t.right, [1.0, 0.0, 0.0]) && close(t.forward, [0.0, 0.0, 1.0]));
        // Steered right, the front wheel turns towards the car's right, the mesh's
        // -x. Its centre stays.
        let t = place_part(&part(0, true), &WHEELS, 30.0, &still);
        assert!(close(t.trans, WHEELS[0].centre));
        assert!(close(t.forward, [-0.5, 0.0, 0.866_025_4]));
        // The rear wheel doesn't steer.
        let t = place_part(&part(1, true), &WHEELS, 30.0, &still);
        assert!(close(t.forward, [0.0, 0.0, 1.0]) && close(t.trans, WHEELS[1].centre));
        // A part on no wheel stays where it was fitted.
        let body = Part {
            wheel: None,
            transform: Transform {
                trans: [0.0, 0.5, 2.0],
                ..Transform::IDENTITY
            },
            ..part(0, true)
        };
        assert_eq!(place_part(&body, &WHEELS, 30.0, &still), body.transform);
    }

    #[test]
    fn a_car_mesh_is_drawn_with_its_plus_x_on_the_left() {
        // Facing +z, the car's left is the world's +x, where the mesh's +x goes.
        let mut car = Car::new([0.0; 3], 0.0);
        let (_, right) = car.axes();
        let t = drawn(&car, 0.0);
        assert!(close(right, [-1.0, 0.0, 0.0]), "{right:?}");
        assert!(close(t.right, [1.0, 0.0, 0.0]), "{:?}", t.right);
        // The GT-R's wheel at +x is its front left, the one at -x its rear right.
        assert_eq!(
            (super::corner(&WHEELS[0]), super::corner(&WHEELS[1])),
            (0, 3)
        );
        // Rolled its right side up, the mesh's -x side rises.
        car.roll = 0.1;
        let t = drawn(&car, 0.0);
        assert!(t.right[1] < 0.0, "{:?}", t.right);
    }

    #[test]
    fn the_wheels_roll_with_the_car_and_calipers_dont() {
        let quarter = [std::f32::consts::FRAC_PI_2; 2];
        // A quarter turn rolling forward: the wheel's top (its up) comes forward.
        let t = place_part(&part(1, true), &WHEELS, 0.0, &quarter);
        assert!(close(t.up, [0.0, 0.0, 1.0]) && close(t.forward, [0.0, -1.0, 0.0]));
        let caliper = place_part(&part(1, false), &WHEELS, 0.0, &quarter);
        assert!(close(caliper.up, [0.0, 1.0, 0.0]));
        // Driving turns each wheel by the distance over its radius.
        let mut d = Driving {
            streaming: None,
            name: "car_test".into(),
            car: Car::new([0.0; 3], 0.0),
            handling: gtr(),
            bought: Bought::new(),
            surface: Surface::new(&Scene::default(), [0.0; 2], 10.0).into(),
            parts: vec![part(0, true)],
            wheels: WHEELS.to_vec(),
            spin: vec![0.0; 2],
            ride: 0.15,
            body: body(),
            pieces: Vec::new(),
            world: Transform::IDENTITY,
            orbit: 0.0,
            lag: 0.0,
            timed: StepTimes::default(),
            lights: None,
            race: None,
            cops: None,
            rivals: Vec::new(),
            pacer: None,
            career: None,
            shake: None,
            parked: None,
            traffic: None,
            fallen: Fallen::default(),
            events: None,
            garage: None,
            menu: None,
            map: None,
            swap: Swap::default(),
            voice: 0,
        };
        d.car.speed = 10.0;
        d.step(Input::default(), 0.01);
        let rolled = d.car.position[2];
        assert!((d.spin[0] - rolled / 0.34).abs() < 1e-5, "{:?}", d.spin);
        // The car stands its ride height above where it is.
        assert!((d.world.trans[1] - 0.15).abs() < 1e-6);
    }

    /// `n` still cars, none chasing, with neither an escalation (the first alone
    /// chases) nor Heat's heat values.
    pub(crate) fn lone_cops(n: usize) -> Cops {
        Cops {
            cars: (0..n).map(|_| ("t".to_string(), still())).collect(),
            chasing: 0,
            pursuit: Pursuit::default(),
            escalation: None,
            night: true,
            wear: Vec::new(),
            damage: None,
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: None,
        }
    }

    #[test]
    fn a_pursuit_over_starts_again_carrying_an_escapes_heat() {
        let player = still().car;
        let mut cops = lone_cops(2);
        cops.reinforce(&player, true);
        // Still running: nothing changes.
        assert!(cops.rearm(&player).is_none());
        // Busted, the second car left standing and worn: a fresh pursuit from no heat, the
        // first car alone behind the player, every car repaired.
        (cops.chasing, cops.held_back) = (2, 5.0);
        cops.wear = vec![Wear::full(100.0), Wear::full(100.0)];
        cops.wear[1].health = 10.0;
        cops.cars[1].1.put([500.0, 0.0, 500.0], 0.0);
        cops.pursuit.score = 900;
        cops.pursuit.phase = Phase::Busted;
        let line = cops.rearm(&player).unwrap();
        assert!(line.starts_with("pursuit: started"), "{line}");
        assert!(!cops.pursuit.over());
        assert_eq!(
            (cops.chasing, cops.pursuit.score, cops.held_back),
            (1, 0, 0.0)
        );
        assert!((cops.gap(&player) - COP_BEHIND).abs() < 0.5);
        assert_eq!(cops.wear[1].health, 100.0);
        assert!(cops.instances().iter().all(|(_, i, _)| i[7].is_finite()));
        // Escaped: its heat carried into the next.
        cops.pursuit.score = 900;
        cops.pursuit.phase = Phase::Escaped;
        let line = cops.rearm(&player).unwrap();
        assert!(line.contains("the night's heat carried, 900"), "{line}");
        assert_eq!((cops.pursuit.score, cops.pursuit.carried), (900, 900));
    }

    #[test]
    fn a_pursuit_over_starts_again_at_no_less_than_its_least_heat() {
        let player = still().car;
        let mut cops = lone_cops(1);
        cops.reinforce(&player, true);
        cops.pursuit.least = 23_700;
        // Busted: the fresh pursuit starts at the least heat, not at none.
        cops.pursuit.phase = Phase::Busted;
        let line = cops.rearm(&player).unwrap();
        assert!(line.contains("the night's heat carried, 23700"), "{line}");
        assert_eq!((cops.pursuit.score, cops.pursuit.least), (23_700, 23_700));
        // Escaped with more: the more is carried.
        (cops.pursuit.score, cops.pursuit.phase) = (90_000, Phase::Escaped);
        cops.rearm(&player).unwrap();
        assert_eq!(cops.pursuit.score, 90_000);
    }

    #[test]
    fn a_finished_race_is_gridded_again() {
        let at = |z: f32| Transform {
            trans: [0.0, 0.0, z],
            ..Transform::IDENTITY
        };
        let race = frostbite::race::Race {
            slots: vec![at(-5.0), at(-10.0)],
            racers: 2,
            ..crate::race::tests::sprint()
        };
        let mut d = still();
        let run = crate::race::Run::new(race).with_countdown(3.0);
        d.rivals.push(crate::race::Rival::new(still(), run.clone()));
        d.race = Some(run);
        // Not finished: left alone.
        assert!(!d.regrid());
        d.car = Car::new([0.0, 0.0, 400.0], 0.0);
        d.race.as_mut().unwrap().finished = Some(60.0);
        let r = &mut d.rivals[0];
        r.d.put([3.0, 0.0, 390.0], 0.0);
        r.run.finished = Some(61.0);
        r.riding = true;
        assert!(d.regrid());
        let run = d.race.as_ref().unwrap();
        assert_eq!((run.finished, run.ticks, run.countdown), (None, 0, 3.0));
        assert!(pursuit::distance(d.car.position, [0.0, 0.0, -5.0]) < 1.0);
        let r = &d.rivals[0];
        assert_eq!((r.run.finished, r.run.ticks, r.riding), (None, 0, false));
        let p = r.d.car.position;
        assert!(pursuit::distance(p, [0.0, 0.0, -10.0]) < 1.0, "{p:?}");
    }

    #[test]
    fn more_cops_join_as_the_heat_climbs() {
        use frostbite::heat::Chaser;
        let driving = still;
        let cv = |count| Chaser {
            tag: "cop_crownvic_night_vehicletag".into(),
            count,
        };
        let table = vec![vec![], vec![cv(1)], vec![cv(2)], vec![cv(3), cv(2)]];
        let escalation = Escalation {
            thresholds: vec![0, 3000, 5300],
            day: table.clone(),
            night: table,
            day_waves: Vec::new(),
            night_waves: Vec::new(),
        };
        let mut cops = Cops {
            cars: (0..3).map(|_| ("t".to_string(), driving())).collect(),
            chasing: 0,
            pursuit: Pursuit::default(),
            escalation: Some(escalation),
            night: true,
            wear: Vec::new(),
            damage: None,
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: None,
        };
        let mut player = driving();
        let mut tick = |cops: &mut Cops| {
            let meeting = Meeting {
                car: &mut player.car,
                body: &player.body,
                handling: &player.handling,
            };
            cops.tick(meeting, &mut None);
        };
        assert_eq!(cops.reinforce(&driving().car, true), 1);
        assert!((cops.gap(&driving().car) - COP_BEHIND).abs() < 0.5);
        tick(&mut cops);
        assert_eq!(cops.chasing, 1);
        let calls: Vec<_> = cops.take_calls().iter().map(|c| c.event).collect();
        assert_eq!(
            calls,
            [radio::PURSUIT_START],
            "the first isn't called in as joining"
        );
        cops.pursuit.score = 3000;
        tick(&mut cops);
        assert_eq!(cops.chasing, 2);
        // The one joining calls in its arrival, once, in its own voice.
        let calls = cops.take_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            (calls[0].event, calls[0].patrol_car),
            (radio::ARRIVED, radio::voice(1))
        );
        tick(&mut cops);
        assert!(cops.take_calls().is_empty());
        // The one joining starts behind the player, away from the first.
        let [a, b] = [0, 1].map(|k| cops.cars[k].1.car.position);
        assert!(pursuit::distance(a, b) > 1.0, "{a:?} {b:?}");
        // More than are placed are wanted: those placed chase.
        cops.pursuit.score = 5300;
        tick(&mut cops);
        assert_eq!(cops.chasing, 3);
        // The parked ones are out of sight; none join after the pursuit is over.
        cops.chasing = 1;
        cops.pursuit.phase = pursuit::Phase::Busted;
        tick(&mut cops);
        assert_eq!(cops.chasing, 1);
        // Without the escalation, one cop.
        let mut alone = Cops {
            escalation: None,
            chasing: 0,
            ..cops
        };
        alone.pursuit = Pursuit::default();
        assert_eq!(alone.reinforce(&driving().car, true), 1);
        alone.pursuit.score = 1_000_000;
        assert_eq!(alone.reinforce(&driving().car, true), 1);
    }

    /// The helicopter joins when the level that sends it is reached, follows above
    /// and behind the player, and leaves once the pursuit is over.
    #[test]
    fn the_helicopter_joins_at_its_level_and_follows() {
        use crate::heli::{self, Helicopter};
        use frostbite::heat::Chaser;
        let chaser = |tag: &str| Chaser {
            tag: tag.into(),
            count: 1,
        };
        let cv = chaser("cop_crownvic_night_vehicletag");
        let table = vec![
            vec![],
            vec![cv.clone()],
            vec![chaser("helicoptervehicletag"), cv],
        ];
        let escalation = Escalation {
            thresholds: vec![0, 117_550],
            day: table.clone(),
            night: table,
            day_waves: Vec::new(),
            night_waves: Vec::new(),
        };
        let mut cops = Cops {
            cars: vec![("t".to_string(), still())],
            chasing: 0,
            pursuit: Pursuit::default(),
            escalation: Some(escalation),
            night: true,
            wear: Vec::new(),
            damage: None,
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: Some(Box::new(Helicopter::bare())),
        };
        let mut player = still();
        let tick = |cops: &mut Cops, player: &mut Driving| {
            let meeting = Meeting {
                car: &mut player.car,
                body: &player.body,
                handling: &player.handling,
            };
            cops.tick(meeting, &mut None);
        };
        let flying = |cops: &Cops| {
            (cops.helicopter.as_ref()).is_some_and(|h| h.state != heli::State::Parked)
        };
        let heard = |cops: &Cops, player: &Car| cops.helicopter.as_ref().unwrap().sound_cue(player);
        cops.reinforce(&player.car, true);
        tick(&mut cops, &mut player);
        assert!(!flying(&cops), "not at heat 1");
        assert!(!heard(&cops, &player.car).flying, "silent parked");
        let events =
            |cops: &mut Cops| -> Vec<&str> { cops.take_calls().iter().map(|c| c.event).collect() };
        assert_eq!(events(&mut cops), [radio::PURSUIT_START]);
        cops.pursuit.score = 117_550;
        tick(&mut cops, &mut player);
        assert!(flying(&cops), "sent at its level");
        // Called in once as it is sent, once as it arrives over the player.
        assert_eq!(events(&mut cops), [radio::HELI_SENT]);
        for _ in 0..(15.0 / TICK) as usize {
            tick(&mut cops, &mut player);
        }
        assert_eq!(events(&mut cops), [radio::HELI_ARRIVES]);
        let h = cops.helicopter.as_ref().unwrap();
        let to = Helicopter::place_by(&player.car);
        assert!(
            pursuit::distance(h.position, to) < 2.0,
            "{:?} to {to:?}",
            h.position
        );
        assert!(h.position[1] > player.car.position[1] + heli::ABOVE - 1.0);
        // Heard flying at its place: 25 m up and 30 m back, facing the player's way
        // (40 degrees off the line to the player).
        let cue = heard(&cops, &player.car);
        assert!(cue.flying);
        let place = heli::ABOVE.hypot(heli::BEHIND);
        assert!((cue.distance - place).abs() < 2.0, "{cue:?}");
        let off = (heli::ABOVE / place).asin().to_degrees() / 180.0;
        assert!(
            (cue.away - off).abs() < 0.05 && cue.closing.abs() < 2.0,
            "{cue:?}"
        );
        // It leaves with the pursuit over.
        cops.pursuit.phase = pursuit::Phase::Busted;
        tick(&mut cops, &mut player);
        assert_eq!(
            cops.helicopter.as_ref().unwrap().state,
            heli::State::Departing(heli::DEPARTING_TIME)
        );
        assert!(heard(&cops, &player.car).flying, "heard leaving");
        // Its leaving is called in once, by night, in the lead unit's voice.
        for _ in 0..(20.0 / TICK) as usize {
            tick(&mut cops, &mut player);
        }
        let calls = cops.take_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].event, radio::HELI_LEAVES);
        assert!(calls[0].night && calls[0].patrol_car == radio::voice(0));
    }

    /// A call names where the player is: the heading driven, forward or in reverse,
    /// and the district and location around them; outside them, neither, and with no
    /// places read, nothing.
    #[test]
    fn a_call_names_the_players_heading_district_and_location() {
        let square = |tag, kind, [x, z]: [f32; 2], side: f32| frostbite::places::Place {
            tag,
            name: String::new(),
            kind,
            outline: frostbite::zonegrid::Outline {
                near: 0.0,
                far: 0.0,
                edges: vec![
                    [x, z, side, 0.0],
                    [x + side, z, 0.0, side],
                    [x + side, z + side, -side, 0.0],
                    [x, z + side, 0.0, -side],
                ],
            },
            perimeter: 50.0,
        };
        use frostbite::places::Kind;
        let mut cops = Cops {
            cars: vec![("t".to_string(), still())],
            chasing: 0,
            pursuit: Pursuit::default(),
            escalation: None,
            night: false,
            wear: Vec::new(),
            damage: None,
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: None,
        };
        let mut player = still();
        player.car = Car::new([500.0, 0.0, 500.0], 0.0);
        cops.player = Some(player.car);
        assert_eq!(cops.place(), Place::default());
        // The car's make is named with or without a place.
        cops.vehicle = 0x8000_0041;
        let car_only = Place {
            vehicle: 0x8000_0041,
            ..Place::default()
        };
        assert_eq!(cops.place(), car_only);
        cops.places = Some(Box::new(Places {
            districts: vec![square(7, Kind::District, [0.0, 0.0], 1000.0)],
            locations: vec![square(9, Kind::Location, [400.0, 400.0], 200.0)],
        }));
        // Heading 0 is south (+z).
        let at = Place {
            direction: frostbite::cop_radio::SOUTH,
            district: 7,
            location: 9,
            vehicle: 0x8000_0041,
        };
        assert_eq!(cops.place(), at);
        // Backing up while facing east (+x): going west, outside the location.
        player.car = Car::new([800.0, 0.0, 100.0], 90.0);
        player.car.speed = -3.0;
        cops.player = Some(player.car);
        let backing = Place {
            direction: frostbite::cop_radio::WEST,
            district: 7,
            location: 0,
            vehicle: 0x8000_0041,
        };
        assert_eq!(cops.place(), backing);
        // The pursuit's first tick calls it in with the place.
        cops.reinforce(&still().car, true);
        cops.tick(
            Meeting {
                car: &mut player.car,
                body: &player.body,
                handling: &player.handling,
            },
            &mut None,
        );
        let calls = cops.take_calls();
        assert_eq!(calls[0].event, radio::PURSUIT_START);
        assert_eq!(calls[0].place, backing);
    }

    /// Each moment of the pursuit is called in once, when it comes: it starts, the
    /// cops start searching, find the player again, search again, and lose the player; and
    /// another pursuit ends busted.
    #[test]
    fn the_pursuits_moments_are_each_called_in_once() {
        let cops = || Cops {
            cars: vec![("t".to_string(), still())],
            chasing: 0,
            pursuit: Pursuit::default(),
            escalation: None,
            night: false,
            wear: Vec::new(),
            damage: None,
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: None,
        };
        // The player held `at` (x, metres from the cop's start) for `seconds`.
        let run = |cops: &mut Cops, at: f32, seconds: f32| -> Vec<&'static str> {
            let mut player = still();
            for _ in 0..(seconds / TICK) as usize {
                player.car = Car::new([at, 0.0, 0.0], 0.0);
                let c = &mut cops.cars[0].1.car;
                *c = Car::new([0.0, 0.0, 0.0], 0.0);
                cops.tick(
                    Meeting {
                        car: &mut player.car,
                        body: &player.body,
                        handling: &player.handling,
                    },
                    &mut None,
                );
            }
            cops.take_calls().iter().map(|c| c.event).collect()
        };
        let mut c = cops();
        c.reinforce(&still().car, true);
        // Out of range past the out-of-range time: searching, once.
        let far = pursuit::RANGE * 2.0;
        let lost = pursuit::OUT_OF_RANGE_TIME + 2.0;
        assert_eq!(
            run(&mut c, far, lost),
            [radio::PURSUIT_START, radio::SEARCH]
        );
        // Back in range (not close enough to bust): found, once.
        let near = pursuit::RANGE * 0.5;
        assert_eq!(run(&mut c, near, 3.0), [radio::FOUND]);
        // Lost again for good: searching, then escaped, then nothing more.
        let gone = lost + pursuit::SEARCH_TIME + 2.0;
        assert_eq!(run(&mut c, far, gone), [radio::SEARCH, radio::ESCAPED]);
        assert!(run(&mut c, far, 5.0).is_empty());
        // Held still beside the cop: busting, then busted, once each, by day.
        let mut c = cops();
        c.reinforce(&still().car, true);
        assert_eq!(
            run(&mut c, 3.0, pursuit::BUSTING_TIME + 2.0),
            [radio::PURSUIT_START, radio::BUSTING, radio::BUSTED]
        );
        assert!(run(&mut c, 3.0, 2.0).is_empty());
        // Held a while, then away before the bust: busting, then its failing once
        // the busting has run back down; held again, busting again.
        let mut c = cops();
        c.reinforce(&still().car, true);
        assert_eq!(
            run(&mut c, 3.0, 2.0),
            [radio::PURSUIT_START, radio::BUSTING]
        );
        assert!(run(&mut c, 20.0, 1.0).is_empty(), "still running down");
        assert_eq!(run(&mut c, 20.0, 2.0), [radio::BUSTING_FAILED]);
        assert!(run(&mut c, 20.0, 5.0).is_empty());
        assert_eq!(run(&mut c, 3.0, 1.0), [radio::BUSTING]);
        // A heat level up: the escalation, once, in the lead unit's voice.
        let mut c = cops();
        c.pursuit = Pursuit::with(Some(pursuit::tests::rules()));
        c.reinforce(&still().car, true);
        assert_eq!(run(&mut c, 20.0, 1.0), [radio::PURSUIT_START]);
        // The next whole second's chase score takes it past 3000: level 2.
        c.pursuit.score = 2990;
        assert_eq!(run(&mut c, 20.0, 1.5), [radio::ESCALATION]);
        assert_eq!(c.pursuit.level(), 2);
        assert!(run(&mut c, 20.0, 2.0).is_empty());
    }

    /// Each blow a cop takes from the player is called in as its collision.
    #[test]
    fn a_cops_collision_is_called_by_its_blow() {
        assert_eq!(collision_call(Blow::FrontSmash), Some(radio::HEAD_ON));
        assert_eq!(collision_call(Blow::SideSlam), Some(radio::SIDE));
        assert_eq!(collision_call(Blow::TBoneVictim), Some(radio::RAMMED));
        assert_eq!(collision_call(Blow::RearEndVictim), Some(radio::RAMMED));
        assert_eq!(collision_call(Blow::TBoneInstigator), Some(radio::RAMMING));
        assert_eq!(
            collision_call(Blow::RearEndInstigator),
            Some(radio::RAMMING)
        );
        assert_eq!(collision_call(Blow::General), None);
    }

    #[test]
    fn a_wave_of_cops_joins_every_time_between_waves() {
        use frostbite::heat::{Chaser, Wave};
        let driving = still;
        let cv = |count| Chaser {
            tag: "cop_crownvic_night_vehicletag".into(),
            count,
        };
        let table = vec![vec![], vec![cv(1)]];
        let waves = vec![
            Wave::default(),
            Wave {
                cops: 2,
                every: 3.0,
            },
        ];
        let escalation = Escalation {
            thresholds: vec![0, 1_000_000],
            day: table.clone(),
            night: table,
            day_waves: waves.clone(),
            night_waves: waves,
        };
        let mut cops = Cops {
            cars: (0..4).map(|_| ("t".to_string(), driving())).collect(),
            chasing: 0,
            pursuit: Pursuit::default(),
            escalation: Some(escalation),
            night: true,
            wear: Vec::new(),
            damage: None,
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: None,
        };
        let mut player = driving();
        let mut tick = |cops: &mut Cops| {
            let meeting = Meeting {
                car: &mut player.car,
                body: &player.body,
                handling: &player.handling,
            };
            cops.tick(meeting, &mut None);
        };
        cops.reinforce(&driving().car, true);
        let ticks = (3.0 / TICK).round() as usize;
        // Not before the time between waves.
        for _ in 1..ticks {
            tick(&mut cops);
        }
        assert_eq!(cops.chasing, 1);
        // Then two more join behind, away from each other.
        tick(&mut cops);
        assert_eq!((cops.chasing, cops.wave_extra), (3, 2));
        let [a, b, c] = [0, 1, 2].map(|k| cops.cars[k].1.car.position);
        assert!(pursuit::distance(b, c) > 1.0, "{a:?} {b:?} {c:?}");
        // The next wave refills: one wrecked comes back with it, before its rejoin
        // time, and the chase doesn't grow past the level's and the wave's.
        cops.chasing = 2;
        cops.held_back = REJOIN_TIME;
        for _ in 0..ticks {
            tick(&mut cops);
        }
        assert_eq!(cops.chasing, 3);
        for _ in 0..ticks {
            tick(&mut cops);
        }
        assert_eq!(cops.chasing, 3);
        // None once the pursuit is over.
        cops.chasing = 1;
        cops.pursuit.phase = pursuit::Phase::Escaped;
        for _ in 0..2 * ticks {
            tick(&mut cops);
        }
        assert_eq!(cops.chasing, 1);
        // A level whose wave sends no one never sends one.
        assert!(
            !Wave {
                cops: 0,
                every: 3.0
            }
            .sends()
        );
    }

    /// A burst tyre's rim grips and drags as Heat's material grid relates the rim and
    /// the asphalt, from the store `NFSH_STORE` points at.
    #[test]
    fn the_rim_is_heats() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let rim = frostbite::rim::Rim::read(&store).unwrap();
        assert_eq!((rim.grip, rim.drag), (RIM_GRIP, RIM_DRAG));
        assert!((rim.rolling - 0.01).abs() < 1e-6, "{}", rim.rolling);
    }

    /// Heat's own tables, from the store `NFSH_STORE` points at: by night the chase
    /// starts with two Crown Vics and, after 40 s, a wave brings two more; the pool
    /// holds the most any level and its wave send (night heat 9: six cars and seven).
    #[test]
    fn heats_first_wave_comes_after_40_seconds_by_night() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let escalation = Escalation::read(&store).unwrap();
        let tags = pool(Some(&escalation), true);
        assert_eq!(tags.len(), 13);
        let mut cops = Cops {
            cars: tags.into_iter().map(|t| (t, still())).collect(),
            chasing: 0,
            pursuit: Pursuit::default(),
            escalation: Some(escalation),
            night: true,
            wear: Vec::new(),
            damage: None,
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: None,
        };
        let player = still().car;
        assert_eq!(cops.reinforce(&player, true), 2);
        let mut first = None;
        for k in 1..=(45.0 / TICK) as usize {
            if let Some(line) = cops.wave() {
                eprintln!("{line}");
                first.get_or_insert(k as f32 * TICK);
            }
            cops.reinforce(&player, false);
        }
        assert!(first.is_some_and(|t| (t - 40.0).abs() < 0.1), "{first:?}");
        assert_eq!(cops.chasing, 4);
        assert!(cops.cars[2].0.starts_with("cop_crownvic_night"));
    }

    #[test]
    fn a_cop_hit_counts_once_per_contact() {
        let mut cops = Cops {
            cars: vec![("t".to_string(), still())],
            chasing: 1,
            pursuit: Pursuit::with(Some(pursuit::tests::rules())),
            escalation: None,
            night: true,
            wear: Vec::new(),
            damage: None,
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: None,
        };
        let mut player = still();
        let mut tick = |cops: &mut Cops, touching: bool| {
            // The cop on the player, or far off; the player at 20 m/s.
            let at = if touching {
                [0.0; 3]
            } else {
                [500.0, 0.0, 0.0]
            };
            cops.cars[0].1.put(at, 0.0);
            player.put([0.0; 3], 0.0);
            player.car.speed = 20.0;
            let meeting = Meeting {
                car: &mut player.car,
                body: &player.body,
                handling: &player.handling,
            };
            cops.tick(meeting, &mut None);
        };
        // Held in contact three ticks: one hit.
        for _ in 0..3 {
            tick(&mut cops, true);
        }
        assert_eq!((cops.pursuit.score, cops.pursuit.hit_rep), (120, 20));
        // Apart, then touching again: a second.
        tick(&mut cops, false);
        tick(&mut cops, true);
        assert_eq!((cops.pursuit.score, cops.pursuit.hit_rep), (240, 40));
    }

    /// A graph whose every blow does `damage`, whatever the speed.
    fn flat_graph(damage: f32) -> Graph {
        let curve = damage::Curve {
            speed_scale: 100.0,
            damage_scale: damage,
            points: vec![[0.0, 1.0], [1.0, 1.0]],
        };
        let kinds = [
            Blow::RearEndVictim,
            Blow::RearEndInstigator,
            Blow::FrontSmash,
            Blow::TBoneVictim,
            Blow::TBoneInstigator,
            Blow::SideSlam,
            Blow::General,
        ];
        Graph {
            curves: kinds.iter().map(|&b| (b, curve.clone())).collect(),
            between_hits: 0.7,
        }
    }

    #[test]
    fn a_blow_is_told_by_the_faces_that_meet() {
        let at = |x: f32, z: f32, heading: f32| Car::new([x, 0.0, z], heading);
        let (cop, n_ahead) = (at(0.0, 0.0, 0.0), [0.0, 1.0]);
        // The other ahead of the cop (n from the cop to it, +z).
        assert_eq!(blow(&cop, &at(0.0, 5.0, 180.0), n_ahead), Blow::FrontSmash);
        assert_eq!(
            blow(&cop, &at(0.0, 5.0, 0.0), n_ahead),
            Blow::RearEndInstigator
        );
        assert_eq!(
            blow(&cop, &at(0.0, 5.0, 90.0), n_ahead),
            Blow::TBoneInstigator
        );
        // Behind it.
        let behind = [0.0, -1.0];
        assert_eq!(blow(&cop, &at(0.0, -5.0, 0.0), behind), Blow::RearEndVictim);
        assert_eq!(blow(&cop, &at(0.0, -5.0, 180.0), behind), Blow::General);
        // At its side.
        let side = [1.0, 0.0];
        assert_eq!(blow(&cop, &at(3.0, 0.0, 270.0), side), Blow::TBoneVictim);
        assert_eq!(blow(&cop, &at(3.0, 0.0, 0.0), side), Blow::SideSlam);
    }

    /// The cops' side calls: a cop left behind calls itself lost, once until it is
    /// back; a hit is called by its blow, no sooner than the gap after the last side
    /// call; a cop's health low once; and the second wreck is a cop taken out.
    #[test]
    fn the_cops_side_calls_keep_their_gap_and_say_why_a_car_is_lost() {
        let mut cops = Cops {
            cars: vec![("a".to_string(), still()), ("b".to_string(), still())],
            chasing: 2,
            pursuit: Pursuit::with(Some(pursuit::tests::rules())),
            escalation: None,
            night: true,
            wear: vec![Wear::full(35.0), Wear::full(35.0)],
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: None,
            damage: Some(flat_graph(10.0)),
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
        };
        let mut player = still();
        // For `seconds`: the player at 20 m/s rams cop a from behind (or passes 30 m
        // off), cop b `b` metres to the side; the calls, with why lost.
        let mut run = |cops: &mut Cops, touching: bool, b: f32, seconds: f32| {
            for _ in 0..(seconds / TICK).round().max(1.0) as usize {
                // Ahead of the player, facing its way (+z).
                let a = if touching {
                    [0.0, 0.0, 4.6]
                } else {
                    [30.0, 0.0, 0.0]
                };
                cops.cars[0].1.put(a, 0.0);
                cops.cars[1].1.put([b, 0.0, 0.0], 0.0);
                player.put([0.0; 3], 0.0);
                player.car.speed = 20.0;
                let meeting = Meeting {
                    car: &mut player.car,
                    body: &player.body,
                    handling: &player.handling,
                };
                cops.tick(meeting, &mut None);
            }
            // The player slowed beside a cop is being busted: not a side call.
            (cops.take_calls().iter())
                .filter(|c| ![radio::BUSTING, radio::BUSTING_FAILED].contains(&c.event))
                .map(|c| (c.event, c.patrol_car, c.lost_reason))
                .collect::<Vec<_>>()
        };
        let far = pursuit::RANGE + 50.0;
        let (a, b) = (radio::voice(0), radio::voice(1));
        // b left behind while a has the player: lost, fallen behind, once.
        assert_eq!(
            run(&mut cops, false, far, TICK),
            [
                (radio::PURSUIT_START, a, 0),
                (radio::LOST, b, cop_radio::FELL_BEHIND)
            ]
        );
        assert!(run(&mut cops, false, far, CHATTER_GAP + 1.0).is_empty());
        // Back within half the range, then behind again: lost again.
        assert!(run(&mut cops, false, 40.0, 1.0).is_empty());
        assert_eq!(
            run(&mut cops, false, far, TICK),
            [(radio::LOST, b, cop_radio::FELL_BEHIND)]
        );
        // Rammed from behind before the gap is up: not called; after it, called.
        let calls = run(&mut cops, true, 40.0, TICK);
        assert!(calls.is_empty(), "{calls:?}");
        assert_eq!(cops.wear[0].health, 25.0);
        run(&mut cops, false, 40.0, CHATTER_GAP);
        assert_eq!(run(&mut cops, true, 40.0, TICK), [(radio::RAMMED, a, 0)]);
        assert_eq!(cops.wear[0].health, 15.0);
        // Its health low (5 of 35): called at once, past the gap, and only once.
        run(&mut cops, false, 40.0, 1.0);
        assert_eq!(
            run(&mut cops, true, 40.0, TICK),
            [(radio::HEALTH_LOW, a, 0)]
        );
        // Wrecked, the night's second takedown: taken out.
        cops.pursuit.takedowns = 1;
        run(&mut cops, false, 40.0, 1.0);
        assert_eq!(
            run(&mut cops, true, 40.0, TICK),
            [(radio::LOST, a, cop_radio::TAKEN_OUT)]
        );
        assert_eq!(cops.chasing, 1);
    }

    #[test]
    fn blows_wreck_a_cop_which_leaves_the_chase_and_another_comes_later() {
        let mut cops = Cops {
            cars: vec![("a".to_string(), still()), ("b".to_string(), still())],
            chasing: 1,
            pursuit: Pursuit::with(Some(pursuit::tests::rules())),
            escalation: None,
            night: true,
            wear: vec![Wear::full(35.0), Wear::full(40.0)],
            ids: Vec::new(),
            calls: Vec::new(),
            quiet: f32::INFINITY,
            places: None,
            vehicle: 0,
            player: None,
            roadblocks: None,
            helicopter: None,
            damage: Some(flat_graph(20.0)),
            held_back: 0.0,
            wave_clock: 0.0,
            wave_extra: 0,
        };
        cops.cars[0].1.car.position = [0.0, -PARKED_DEPTH, 0.0];
        let mut player = still();
        // The player rams the chasing cop from behind at 20 m/s, or is far off.
        let mut tick = |cops: &mut Cops, touching: bool| {
            if let Some((_, cop)) = cops.cars[..cops.chasing].first_mut() {
                cop.put(
                    if touching {
                        [0.0, 0.0, 4.6]
                    } else {
                        [500.0, 0.0, 0.0]
                    },
                    0.0,
                );
            }
            player.put([0.0; 3], 0.0);
            player.car.speed = 20.0;
            let meeting = Meeting {
                car: &mut player.car,
                body: &player.body,
                handling: &player.handling,
            };
            cops.tick(meeting, &mut None);
        };
        tick(&mut cops, true);
        assert_eq!(cops.wear[0].health, 15.0);
        // The chasing cop's siren is on, 4.6 m off; the parked one's off.
        let cues = cops.siren_cues(&still().car);
        assert_eq!(
            cues.iter()
                .map(|c| (c.id, c.on, c.wrecked))
                .collect::<Vec<_>>(),
            [(0, true, false), (1, false, false)]
        );
        assert!((cues[0].distance - 4.6).abs() < 0.1, "{}", cues[0].distance);
        // Another contact sooner than Heat's 0.7 s: heat for the hit, no damage.
        tick(&mut cops, false);
        tick(&mut cops, true);
        assert_eq!(cops.wear[0].health, 15.0);
        assert_eq!(cops.pursuit.score, 240);
        for _ in 0..(0.7 / TICK) as usize {
            tick(&mut cops, false);
        }
        let (score, rep) = (cops.pursuit.score, cops.pursuit.hit_rep);
        cops.take_calls();
        tick(&mut cops, true);
        // Wrecked: called in once, in its own voice.
        let calls = cops.take_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            (calls[0].event, calls[0].patrol_car),
            (radio::DISABLED, radio::voice(0))
        );
        // Wrecked: the hit's heat and rep and the takedown's, out of the chase.
        assert_eq!(cops.pursuit.takedowns, 1);
        assert_eq!(cops.pursuit.score, score + 120 + 600);
        assert_eq!(cops.pursuit.hit_rep, rep + 20 + 25);
        assert_eq!(cops.chasing, 0);
        assert_eq!(cops.cars[0].0, "a");
        assert!(cops.wear[0].health <= 0.0);
        // Its siren off and wrecked: it winds down.
        let cue = cops.siren_cues(&still().car)[0];
        assert_eq!((cue.id, cue.on, cue.wrecked), (0, false, true));
        // No one joins for a while; then the escalation sends one, at full health.
        for _ in 0..((REJOIN_TIME - 1.0) / TICK) as usize {
            tick(&mut cops, false);
        }
        assert_eq!(cops.chasing, 0);
        for _ in 0..(2.0 / TICK) as usize {
            tick(&mut cops, false);
        }
        assert_eq!(cops.chasing, 1);
        assert_eq!(cops.wear[0].health, 35.0);
        let calls = cops.take_calls();
        let arrived = calls.iter().filter(|c| c.event == radio::ARRIVED).count();
        assert_eq!(arrived, 1, "{calls:?}");
        // Without the damage graph, cops aren't worn.
        cops.damage = None;
        let full = cops.wear[0].health;
        for _ in 0..(1.0 / TICK) as usize {
            tick(&mut cops, false);
        }
        tick(&mut cops, true);
        assert_eq!(cops.wear[0].health, full);
    }
}

#[cfg(test)]
mod laid_out {
    use super::*;

    /// A patch of `n` triangles over 40 by 40 cells, some flat, some sloped, some far larger
    /// than a cell and some off its edge, as gathered (its lists) or laid out.
    fn patch(n: usize, laid: bool) -> Patch {
        let mut seed = 7u32;
        let mut r = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let mut p = Patch::empty([-100.0, 50.0], 40, 40);
        for i in 0..n {
            let size = if i % 50 == 0 {
                2000.0
            } else {
                1.0 + r() * 12.0
            };
            let (x, z) = (-150.0 + r() * 420.0, r() * 420.0);
            let y = r() * 4.0;
            p.add([
                [x, y, z],
                [x + size * r(), y + r(), z + size * (0.2 + r())],
                [x + size * (0.2 + r()), y - r(), z - size * r()],
            ]);
        }
        if laid {
            p.lay_out();
        }
        p
    }

    #[test]
    fn a_laid_out_patch_finds_the_heights_its_lists_did() {
        let (lists, laid) = (patch(6000, false), patch(6000, true));
        assert_eq!(laid.triangles, lists.triangles);
        let mut found = 0;
        let mut check = |x: f32, z: f32| {
            for ceiling in [f32::INFINITY, 2.0, 0.5] {
                let want = lists.highest_gathered(x, z, ceiling, usize::MAX);
                assert_eq!(
                    laid.highest(x, z, ceiling),
                    want,
                    "at {x}, {z} under {ceiling}"
                );
                found += usize::from(want.is_some());
            }
        };
        // Across the patch and past its sides, on a grid finer than the boxes' steps.
        for i in 0..400 {
            for k in 0..400 {
                check(-110.0 + i as f32 * 0.85, 40.0 + k as f32 * 0.85);
            }
        }
        // On the triangles' corners and edges, where only [`on`]'s slack holds the point.
        for t in &lists.triangles {
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                for f in [0.0, 0.5] {
                    check(
                        t[a][0] + (t[b][0] - t[a][0]) * f,
                        t[a][2] + (t[b][2] - t[a][2]) * f,
                    );
                }
            }
        }
        assert!(found > 100_000, "{found}");
    }
}
