//! `nfsh view`: a streaming zone of Palm City and the zones around it (`--rings`), with
//! the roads and ground under them, textured and lit, in a window to fly
//! through: mouse to look, W A S D to move, Space and C up and down, Shift to go
//! faster, N to switch between day and night, Esc to quit. The title shows
//! the time of day, the frame rate and frame time. `--time HH:MM` sets the clock
//! (13:00 by default, 02:00 with `--night`) and `--day-minutes N` runs it, one game day
//! every N real minutes; the light and sky are blended between Heat's times of day.
//! `--heat-day SEED` dresses the day as Heat does instead (frostbite::daynight). With `--shot`, one frame is drawn
//! without a window and written as a PNG. With `--path`, the camera flies a recorded
//! path (crate::path) instead, and the frame times along it and the time to the first
//! frame are printed at its end; `--headless` draws that path without a window, and
//! `--frames DIR` also writes its frames there as PNGs, 30 a second of path time, for
//! a video. With `--drive`, a car is set where the camera starts and the keys or a
//! gamepad drive it (crate::drive), the camera following it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use frostbite::layers;
use frostbite::level::{ART_ZONE, Level, Streamer, WORLD_ART, Zone};
use frostbite::level::{add_within, xz_bounds};
use frostbite::lighting::{self, Clock, Lighting, Sky as SkyData};
use frostbite::mesh::Meshes;
use frostbite::race::Race;
use frostbite::staging::{Bytes, Ring};
use frostbite::store::Store;
use frostbite::terrain::{self, Chunks, Ground, GroundWalk, Tree};
use frostbite::texture::{Asset, Textures, decode_workers};
use nfsh_render::frame::Inputs;
use nfsh_render::particles::{Particle, Particles};
use nfsh_render::resource::staging_ring;
use nfsh_render::scene::{self, Scene};
use nfsh_render::sky::{self, Sky};
use nfsh_render::zone::{DetailTextures, Loaded, Moves};
use nfsh_render::{
    Align, Camera, FrameLoop, Gpu, Label, Light, Presented, Rime, Shape, Swapchain, Target, Text,
    ZoneRenderer, vk,
};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::drive::{self, Driving, Input};
use crate::effects::{Effects, Skid};
use crate::engine::Engine;
use crate::fleet::Fleet;
use crate::fly::{self, Keys};
use crate::level::{SUPERBUNDLE, zone_bundle};
use crate::particles::World;
use crate::path::{Path as CameraPath, Stats};
use crate::rotor::Rotor;
use crate::screens::{COUNTDOWN, Countdown, Screen};
use crate::sirens::Sirens;
use crate::sound::Speaker;

/// The window's first size, and the screenshot's.
const SIZE: (u32, u32) = (1280, 720);
/// How far beyond the zone's own placements its drivable surfaces are taken from,
/// in metres: a road piece's origin can sit this far from the art over it.
pub(crate) const ROAD_MARGIN: f32 = 150.0;
/// The ground is drawn under the zone's placements and this far beyond them, in
/// metres, with a vertex every `GROUND_SPACING` metres (its tiles have one a metre).
const GROUND_MARGIN: f32 = ROAD_MARGIN;
pub(crate) const GROUND_SPACING: f32 = 2.0;
/// How often the title's frame rate is updated.
const TITLE_EVERY: Duration = Duration::from_millis(500);
/// The path time between two frames drawn with `--headless`, in seconds: every run
/// draws the same frames.
const HEADLESS_STEP: f64 = 1.0 / 60.0;
/// With `--frames`, every this many headless frames is written: 30 a second.
const FRAMES_EVERY: usize = 2;
/// How many rings of bordering zones are drawn around the one named, by default.
const RINGS: usize = 1;
/// Seconds a burst car's shot lets it settle on its rims first.
const BURST_SETTLE: f64 = 2.0;
/// The hours the clock starts at by day and with `--night`, and N jumps between: the
/// keys where midday and tealnight are drawn alone.
const DAY_NIGHT: (f32, f32) = (13.0, 2.0);

/// The hours, from and to, the cops' night table is read in a pursuit that starts
/// then, else the day's (decided by Claude: Heat's own switch is its
/// clock's day and night, not yet read).
const NIGHT_FROM_TO: (f32, f32) = (20.0, 6.0);

/// Whether `clock` is in [`NIGHT_FROM_TO`].
fn is_night(clock: Clock) -> bool {
    clock.hours >= NIGHT_FROM_TO.0 || clock.hours < NIGHT_FROM_TO.1
}

/// The clock has gone from `before` to `after`: if that passed from night into day,
/// the night ends and the driven career banks it ([`crate::career::Career::bank`]).
fn night_ends(before: Clock, after: Clock, driving: Option<&mut Driving>) {
    if is_night(before)
        && !is_night(after)
        && let Some(c) = driving.and_then(|d| d.career.as_mut())
        && let Some(line) = c.bank("at the night's end")
    {
        eprintln!("{line}");
    }
}

pub struct Options {
    pub store: PathBuf,
    pub zone: String,
    /// How many rings of the zones bordering it are drawn too (0: the zone alone).
    pub rings: usize,
    pub shot: Option<PathBuf>,
    /// The shot's width and height.
    pub size: (u32, u32),
    pub vsync: bool,
    /// Where the clock starts: `--time`, else 02:00 with `--night`, else 13:00.
    pub clock: Clock,
    /// Real minutes per game day (`--day-minutes`); 0 holds the clock still.
    pub day_minutes: f32,
    /// By day, Heat's own day ([`frostbite::daynight::Day`]) with its picks seeded
    /// so (`--heat-day SEED`), rather than the clock's look.
    pub heat_day: Option<u64>,
    /// Leave the sky out (black behind everything), its textures not loaded.
    pub no_sky: bool,
    /// Where the camera starts, and its yaw and pitch in degrees, rather than the
    /// overview.
    pub camera: Option<[f32; 5]>,
    /// A camera path to fly instead of the keys, and whether to draw it without a
    /// window.
    pub path: Option<PathBuf>,
    pub headless: bool,
    /// A folder to write the headless path's frames to, `00000.png` onwards.
    pub frames: Option<PathBuf>,
    /// Drive a car from the camera's start, the camera following it.
    pub drive: bool,
    /// Degrees the chase camera is swung round the car from behind it (90: at its
    /// left side, as [`crate::drive::Car::chase`]).
    pub orbit: f32,
    /// The race whose checkpoints are drawn (`d7_circuitrace_01`); driven, the car
    /// starts on its grid and the run is timed.
    pub race: Option<String>,
    /// A police car chases the driven car ([`crate::pursuit`]).
    pub cop: bool,
    /// Each pursuit starts at the top of this heat level at least (`--heat 1..5`,
    /// [`crate::pursuit::top_of`]; the soak's chase leg uses it to reach waves,
    /// roadblocks and the helicopter).
    pub heat: Option<u32>,
    /// Every roadblock spot rolled for is raised, to look at them ([`crate::roadblock`]).
    pub roadblock: bool,
    /// The car driven (`car_ford_mustang_1965`); default: the career's (a new one's
    /// first starter), else [`frostbite::vehicle::DEFAULT_CAR`] when there is none.
    pub car: Option<String>,
    /// The garage's list over the zone ([`crate::garage`]) instead of a car.
    pub garage: bool,
    /// The drive opens under the main menu ([`crate::menu`]).
    pub menu: bool,
    /// The drive opens under the full map ([`crate::map`]).
    pub map: bool,
    /// A waypoint set from the start, at world `X,Z` metres: its route on the map.
    pub waypoint: Option<[f32; 2]>,
    /// The driven car's left tyres start burst, to look at a car on its rims.
    pub burst: bool,
    /// Seconds the drive runs, no pedal held, before its shot.
    pub after: f64,
    /// The weather held (`--weather dry|drizzle|rain|downpour|postrain`), the roads as wet as
    /// it leaves them; none: a window's runs as Heat's controller does, starting dry,
    /// and a shot or headless path is dry.
    pub weather: Option<frostbite::weather::Rain>,
    /// That weather is dry after rain (`postrain`), the roads still wet.
    pub after_rain: bool,
    /// The driven car's rear tyres smoke as at full slip, to look at the smoke.
    pub smoke: bool,
    /// Minutes of unattended headless driving ([`crate::soak`]), instead of a window.
    pub soak: Option<f64>,
    /// The soak's seed: its pilot's picks and the weather's run.
    pub seed: u64,
}

/// Parses `X,Y,Z,YAW,PITCH`.
fn camera(s: &str) -> Option<[f32; 5]> {
    let v: Vec<f32> = s
        .split(',')
        .map(|n| n.trim().parse().ok())
        .collect::<Option<_>>()?;
    let v: [f32; 5] = v.try_into().ok()?;
    v.iter().all(|n| n.is_finite()).then_some(v)
}

/// Parses `STORE ZONE [--rings N] [--shot PNG] [--vsync] [--night | --time HH:MM]
/// [--day-minutes N | --heat-day SEED] [--no-sky]
/// [--camera X,Y,Z,YAW,PITCH] [--path FILE [--headless [--frames DIR]]]
/// [--weather dry|drizzle|rain|downpour|postrain]
/// [--drive [--car CAR] [--orbit DEG] [--burst] [--smoke] [--after SECONDS] [--race RACE]
/// [--cop [--roadblock] [--heat LEVEL]] [--menu] [--map] [--waypoint X,Z] [--soak MINUTES [--seed N]]]
/// [--garage]`: a
/// path is not a screenshot, only a drive opens under the menu or the map, only a path is drawn headless, only a headless path writes
/// its frames, a path is neither driven nor raced, only a driven car is chased,
/// chosen, burst or smoking, only its shot waits, only a shot has a size, only a chase raises every roadblock, and the garage is neither driven nor
/// flown along a path; a soak is a drive with neither a shot, a menu nor the map.
pub fn options(args: &[String]) -> Option<Options> {
    let (mut positional, mut shot, mut vsync, mut night) = (Vec::new(), None, false, false);
    let (mut no_sky, mut rings) = (false, RINGS);
    let (mut start, mut path, mut headless, mut frames) = (None, None, false, None);
    let (mut drive, mut orbit, mut race, mut cop) = (false, None, None, false);
    let (mut car, mut garage, mut roadblock, mut burst) = (None, false, false, false);
    let (mut after, mut menu, mut map, mut waypoint) = (None, false, false, None);
    let (mut weather, mut after_rain, mut smoke) = (None, false, false);
    let (mut soak, mut seed) = (None, None);
    let (mut heat, mut size) = (None, None);
    let (mut time, mut day_minutes, mut heat_day) = (None, 0.0, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--vsync" => vsync = true,
            "--time" => time = Some(Clock::parse(it.next()?)?),
            "--day-minutes" => {
                day_minutes = it
                    .next()?
                    .parse::<f32>()
                    .ok()
                    .filter(|m| m.is_finite() && *m >= 0.0)?
            }
            "--heat-day" => heat_day = Some(it.next()?.parse::<u64>().ok()?),
            "--night" => night = true,
            "--no-sky" => no_sky = true,
            "--rings" => rings = it.next()?.parse().ok()?,
            "--camera" => start = Some(camera(it.next()?)?),
            "--shot" => shot = Some(PathBuf::from(it.next()?)),
            "--size" => {
                let (w, h) = it.next()?.split_once('x')?;
                let side = |s: &str| s.parse().ok().filter(|n| (64..=7680).contains(n));
                size = Some((side(w)?, side(h)?));
            }
            "--path" => path = Some(PathBuf::from(it.next()?)),
            "--headless" => headless = true,
            "--frames" => frames = Some(PathBuf::from(it.next()?)),
            "--drive" => drive = true,
            "--cop" => cop = true,
            "--heat" => {
                let level = it.next()?.parse::<u32>().ok()?;
                heat = Some(level).filter(|l| (1..=frostbite::heat::MAX_LEVEL).contains(l));
                heat?;
            }
            "--roadblock" => roadblock = true,
            "--garage" => garage = true,
            "--menu" => menu = true,
            "--map" => map = true,
            "--waypoint" => {
                let v: Vec<f32> = (it.next()?.split(','))
                    .map(|n| n.trim().parse().ok())
                    .collect::<Option<_>>()?;
                let v: [f32; 2] = v.try_into().ok()?;
                waypoint = Some(v).filter(|v| v.iter().all(|n| n.is_finite()));
                waypoint?;
            }
            "--burst" => burst = true,
            "--smoke" => smoke = true,
            "--weather" => {
                let name = it.next()?;
                after_rain = name == "postrain";
                weather = Some(if after_rain {
                    frostbite::weather::Rain::None
                } else {
                    frostbite::weather::Rain::parse(name)?
                });
            }
            "--after" => {
                let seconds = it.next()?.parse::<f64>().ok();
                after = Some(seconds.filter(|s| (0.0..=600.0).contains(s))?);
            }
            "--soak" => {
                let minutes = it.next()?.parse::<f64>().ok();
                soak = Some(minutes.filter(|m| *m > 0.0 && *m <= 7.0 * 24.0 * 60.0)?);
            }
            "--seed" => seed = Some(it.next()?.parse::<u64>().ok()?),
            "--car" => car = Some(it.next()?.to_ascii_lowercase()),
            "--race" => race = Some(it.next()?.clone()),
            "--orbit" => orbit = Some(it.next()?.parse::<f32>().ok().filter(|d| d.is_finite())?),
            _ if a.starts_with("--") => return None,
            _ => positional.push(a),
        }
    }
    let [store, zone] = positional[..] else {
        return None;
    };
    if (path.is_some() && shot.is_some())
        || (headless && path.is_none())
        || (frames.is_some() && !headless)
        || (drive && path.is_some())
        || (orbit.is_some() && !drive)
        || (cop && !drive)
        || (roadblock && !cop)
        || (heat.is_some() && !cop)
        || (car.is_some() && !drive)
        || (burst && !drive)
        || (smoke && !drive)
        || (size.is_some() && shot.is_none())
        || (after.is_some() && !(drive && shot.is_some()))
        || (race.is_some() && path.is_some())
        || (night && time.is_some())
        || (heat_day.is_some() && (time.is_some() || day_minutes > 0.0))
        || (garage && (drive || path.is_some()))
        || ((menu || map || waypoint.is_some()) && !drive)
        || (soak.is_some() && (!drive || shot.is_some() || menu || map))
        || (seed.is_some() && soak.is_none())
    {
        return None;
    }
    let clock = time.unwrap_or(Clock::new(if night { DAY_NIGHT.1 } else { DAY_NIGHT.0 }));
    Some(Options {
        store: store.into(),
        zone: zone.clone(),
        rings,
        shot,
        size: size.unwrap_or(SIZE),
        vsync,
        clock,
        day_minutes,
        heat_day,
        no_sky,
        camera: start,
        path,
        headless,
        frames,
        drive,
        orbit: orbit.unwrap_or(0.0),
        race,
        cop,
        heat,
        roadblock,
        car,
        garage,
        menu,
        map,
        waypoint,
        burst,
        after: after.unwrap_or(0.0),
        weather,
        after_rain,
        smoke,
        soak,
        seed: seed.unwrap_or(1),
    })
}

/// The camera `o` asks for, else the overview of `scene`; behind the car when one is
/// driven and no camera is given.
fn start_camera(
    o: &Options,
    scene: &Scene,
    driving: Option<&Driving>,
    (width, height): (u32, u32),
) -> Camera {
    let mut camera = match o.camera {
        Some([x, y, z, yaw, pitch]) => Camera::new([x, y, z], yaw, pitch, width, height),
        None => scene::overview(scene, width, height),
    };
    // A camera given is kept: a driven shot from elsewhere than the chase camera.
    if let Some(d) = driving
        && o.camera.is_none()
    {
        d.chase(&mut camera);
    }
    camera
}

/// The career kept in its save (the second value: read from the file, not new); none,
/// saying why, when Heat's progression values can't be read.
fn career(store: &Arc<Store>) -> Option<(crate::career::Career, bool)> {
    use crate::career::{Career, Save, default_path, load};
    let progression = match frostbite::progression::Progression::read(store) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("career: none ({e})");
            return None;
        }
    };
    let path = default_path();
    let fresh = || Save::new(&progression, crate::career::first_starter(&progression));
    let (save, kept) = match &path {
        Some(p) => {
            let (save, kept, said) = load(p, fresh);
            eprintln!("{said}");
            (save, kept)
        }
        None => {
            eprintln!("career: no home folder; not saved");
            (fresh(), false)
        }
    };
    let heat = frostbite::heat::Heat::read(store)
        .inspect_err(|e| eprintln!("career: no heat values, a night banks with no bonus ({e})"))
        .ok();
    let c = Career {
        save,
        path,
        progression,
        heat,
        store: Some(store.clone()),
    };
    eprintln!(
        "career: ${} bank, {} rep (level {}), {} car(s)",
        c.save.bank,
        c.save.rep,
        c.level(),
        c.save.cars.len()
    );
    Some((c, kept))
}

/// The car to drive, as its model's folder and model: the one asked for, else the
/// career's; a kept career's cars only, refused otherwise.
fn chosen_car(
    asked: Option<&str>,
    career: Option<&(crate::career::Career, bool)>,
) -> Result<(String, String, String), String> {
    let kept = career.filter(|(_, kept)| *kept).map(|(c, _)| c);
    let car = match (asked, career) {
        (Some(a), _) => a.to_string(),
        (None, Some((c, _))) => c.save.car().to_string(),
        (None, None) => frostbite::vehicle::DEFAULT_CAR.to_string(),
    };
    if let Some(c) = kept
        && !c.save.owns(&car)
    {
        return Err(format!(
            "{car} isn't owned in the career kept in {}: buy it with `nfsh career STORE buy {car}`",
            c.path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        ));
    }
    let offer = career.and_then(|(c, _)| c.progression.car(&car));
    Ok(match offer {
        Some(o) => (o.car.clone(), o.folder.clone(), o.model.clone()),
        None => (car.clone(), car.clone(), car),
    })
}

/// How many models the rivals drive at most: each one read costs memory and load
/// time (decided by Claude).
const RIVAL_MODELS: usize = 3;

/// The cars the rivals drive (folder and model): the dealership's [`RIVAL_MODELS`]
/// nearest the driven car's price (cheapest first among equals), not the driven car
/// itself; that car alone without Heat's progression values or a price for it.
fn rival_models(
    career: Option<&crate::career::Career>,
    driven: (&str, &str),
) -> Vec<(String, String)> {
    let own = || vec![(driven.0.to_string(), driven.1.to_string())];
    let Some(cars) = career.map(|c| &c.progression.cars) else {
        return own();
    };
    let Some(price) = cars.iter().find(|o| o.model == driven.1).map(|o| o.buy) else {
        return own();
    };
    let mut near: Vec<_> = cars.iter().filter(|o| o.model != driven.1).collect();
    near.sort_by_key(|o| ((o.buy - price).abs(), o.buy));
    near.dedup_by(|a, b| a.model == b.model);
    let picked: Vec<_> = (near.into_iter().take(RIVAL_MODELS))
        .map(|o| (o.folder.clone(), o.model.clone()))
        .collect();
    if picked.is_empty() { own() } else { picked }
}

/// Where the car starts and its heading: the race's grid, else the camera's start, else
/// over the middle of the scene's placements, facing +z.
fn car_start(o: &Options, race: Option<&Race>, scene: &Scene) -> ([f32; 3], f32) {
    if let Some(r) = race {
        return (r.start().trans, r.heading());
    }
    match (o.camera, scene.bounds) {
        (Some([x, y, z, yaw, _]), _) => ([x, y, z], yaw),
        (None, Some((lo, hi))) => ([0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0), 0.0),
        (None, None) => ([0.0; 3], 0.0),
    }
}

const N: usize = lighting::TIMES.len();

/// The most points a time's local light grid takes (16 bytes each).
const LOCAL_POINTS: usize = 1 << 19;

/// A time's GI grid cells' probes as a grid ([`frostbite::giprobes`]): a point every
/// 19 m (the third level's lattice), or every 57 m where that would pass
/// [`LOCAL_POINTS`].
fn local_grid(cells: &[frostbite::giprobes::Cell]) -> frostbite::Result<frostbite::giprobes::Grid> {
    let probes = frostbite::giprobes::Probes::new(cells);
    let size = cells.first().map_or(512.0, |c| c.size);
    [27.0, 9.0]
        .into_iter()
        .find_map(|n| probes.grid(size / n, LOCAL_POINTS))
        .ok_or_else(|| frostbite::Error(format!("{} cells, too many points", cells.len())))
}

/// [`Times::fog`]'s result: each time's fog, its sky gradient, and the times' local
/// light points.
type FogParts = (
    Vec<nfsh_render::fog::Fog>,
    Vec<Option<[u8; 16]>>,
    Vec<[u32; 4]>,
);

/// Heat's times of day that the clock blends between ([`lighting::TIMES`]): their
/// names, light, sky, grading and fog.
struct Times {
    names: [&'static str; N],
    lightings: [Lighting; N],
    /// Each time's sky; none when it has none or it can't be read.
    skies: [Option<SkyData>; N],
    /// Each time's colour grading baked into a LUT ([`lighting::Grading::bake`]).
    grades: [Vec<u32>; N],
    /// Each time's fog, its neutral environment's with its post effects' over it;
    /// and in its rain look, that look's over both ([`lighting::RAIN_LOOKS`]).
    fogs: [lighting::Fog; N],
    rain_fogs: [lighting::Fog; N],
    /// Each time's baked sky light (its GI grid's default probe); none where it
    /// can't be read, and that time is lit by its sky's colour.
    probes: [Option<frostbite::gigrid::Probe>; N],
    /// Each time's share of the sun's light sent back up by the ground
    /// ([`frostbite::gigrid::bounce`]); 0 where it can't be read.
    bounces: [f32; N],
    /// Each time's local light, its zone variant's GI grid cells' probes on a grid
    /// ([`frostbite::giprobes`]); none where they can't be read.
    locals: [Option<frostbite::giprobes::Grid>; N],
    /// Heat's day, when it sets the look by day.
    day: Option<HeatDay>,
    /// Palm City's sea; none where it can't be read, and none is drawn.
    sea: Option<nfsh_render::sea::Sea>,
}

/// The rain look's fog as the window and soak show it: the fogs sent on the first
/// frame, then again when the look has moved on by a step (or reached either end),
/// not every frame.
struct RainFog {
    /// The scene's fogs with no rain look, and the look last sent (none yet: NaN).
    dry: Vec<nfsh_render::fog::Fog>,
    shown: f32,
}

impl RainFog {
    /// A 64th of the way between dry and the full look: under a visible change of
    /// fog, and at most about 110 sends in its 42 s rise.
    const STEP: f32 = 1.0 / 64.0;

    fn new(dry: &[nfsh_render::fog::Fog]) -> Self {
        Self {
            dry: dry.to_vec(),
            shown: f32::NAN,
        }
    }

    /// The fogs to send at `look`, if they are due.
    fn next(&mut self, times: &Times, look: f32) -> Option<Vec<nfsh_render::fog::Fog>> {
        let look = if look.is_finite() {
            look.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let ends = (look == 0.0 || look == 1.0) && look != self.shown;
        if !ends && (look - self.shown).abs() < Self::STEP {
            return None;
        }
        self.shown = look;
        Some(times.fogs_in_rain(&self.dry, look))
    }
}

/// Heat's day ([`frostbite::daynight::Day`]), each of its looks as one of
/// [`lighting::TIMES`], and the seed of its picks.
struct HeatDay {
    day: frostbite::daynight::Day,
    times: Vec<usize>,
    seed: u64,
}

impl HeatDay {
    /// Heat's day from `store`, seeded `seed`; none, and why, when it can't be read
    /// or one of its looks isn't one of [`lighting::TIMES`].
    fn read(store: &Store, seed: u64) -> Option<Self> {
        let day = frostbite::daynight::Day::read(store)
            .map_err(|e| eprintln!("  Heat's day: {e}; the clock's look instead"))
            .ok()?;
        let times = (day.looks.iter())
            .map(|l| lighting::TIMES.iter().position(|t| t.1 == l.environment))
            .collect::<Option<Vec<_>>>();
        let Some(times) = times else {
            eprintln!("  Heat's day: a look nfsh doesn't light; the clock's look instead");
            return None;
        };
        eprintln!(
            "  Heat's day: {} held {} minutes each",
            (times.iter().map(|&i| lighting::TIMES[i].0))
                .collect::<Vec<_>>()
                .join(", "),
            day.minutes
        );
        Some(Self { day, times, seed })
    }

    /// The two of [`lighting::TIMES`] shown `seconds` into the day and the share of
    /// the second.
    fn at(&self, seconds: f64) -> (usize, usize, f32) {
        let (a, b, t) = self.day.at(self.seed, seconds);
        (self.times[a], self.times[b], t)
    }
}

/// The light and the sky at one time on the clock, ready to draw.
struct Now {
    /// The time of day's name, or the hour and the two it is between.
    label: String,
    light: Light,
    /// The skies drawn, each with its look and share.
    skies: Vec<(usize, sky::Look, f32)>,
}

/// Palm City's sea from `store` ([`frostbite::water`]), with its tint's, ripples' and
/// mask's texture partitions; none, said, where it can't be read; a texture that can't, said,
/// and drawn without.
fn read_sea(store: &Store) -> Option<nfsh_render::sea::Sea> {
    let water = frostbite::water::Sea::read(store)
        .map_err(|e| eprintln!("  the sea: {e}; none drawn"))
        .ok()?;
    let guid = |name: &str| -> frostbite::Result<[u8; 16]> {
        let asset = store
            .ebx(name)
            .ok_or_else(|| frostbite::Error(format!("{name}: not in the store")))?;
        let data = store.entries()?.read(asset.location)?;
        Ok(frostbite::ebx::Partition::parse(&data)?.header.guid)
    };
    let texture = |name: &str| {
        guid(name)
            .map_err(|e| eprintln!("  the sea's texture: {e}; drawn without"))
            .ok()
    };
    Some(nfsh_render::sea::Sea {
        water,
        tint: texture(frostbite::water::TINT),
        ripples: texture(frostbite::water::RIPPLES),
        mask: texture(frostbite::water::MASK),
        frames: texture(frostbite::water::SHORE_FRAMES),
        foam: texture(frostbite::water::SHORE_FOAM),
    })
}

impl Times {
    /// Heat's times of day from `store`, their baked sky light as the zone bundle
    /// `zone`'s variants name it; a time whose lighting can't be read is lit by
    /// [`Lighting::FALLBACK`], one whose sky can't is drawn without one, one whose
    /// sky light can't by its sky's colour, and each says so.
    fn read(store: &Store, zone: &str, heat_day: Option<u64>) -> Self {
        let read = |(name, partition): (&'static str, &str)| {
            let l = Lighting::read(store, partition).unwrap_or_else(|e| {
                eprintln!("  {name}: {e}; lit by a default sun instead");
                Lighting::FALLBACK
            });
            let sky = SkyData::read(store, partition).unwrap_or_else(|e| {
                eprintln!("  {name}'s sky: {e}; none drawn");
                None
            });
            (name, l, sky)
        };
        let read = lighting::TIMES.map(read);
        let start = Instant::now();
        let mut textures = Textures::new(store).ok();
        let names = read.map(|r| r.0);
        let grades = std::array::from_fn(|i| {
            let graded = lighting::Grading::read(store, lighting::GRADINGS[i]).and_then(|g| {
                let lut = match (g.lut, textures.as_mut()) {
                    (Some(guid), Some(t)) => Some(lighting::read_lut(t, &guid)?),
                    (Some(_), None) => {
                        return Err(frostbite::Error(
                            "the store's textures can't be read".into(),
                        ));
                    }
                    (None, _) => None,
                };
                Ok(g.bake(lut.as_deref()))
            });
            graded.unwrap_or_else(|e| {
                eprintln!("  {}'s grading: {e}; not graded", names[i]);
                lighting::Grading::NEUTRAL.bake(None)
            })
        });
        eprintln!("gradings read in {:.2} s", start.elapsed().as_secs_f64());
        let fogs = std::array::from_fn(|i| {
            lighting::Fog::read(store, &[lighting::TIMES[i].1, lighting::GRADINGS[i]])
                .unwrap_or_else(|e| {
                    eprintln!("  {}'s fog: {e}; none", names[i]);
                    lighting::Fog::NONE
                })
        });
        let rain_fogs = std::array::from_fn(|i| {
            let layers = [
                lighting::TIMES[i].1,
                lighting::GRADINGS[i],
                lighting::RAIN_LOOKS[i],
            ];
            lighting::Fog::read(store, &layers).unwrap_or_else(|e| {
                eprintln!("  {}'s fog in rain: {e}; as dry", names[i]);
                fogs[i]
            })
        });
        let probes = match frostbite::gigrid::probes(store, zone) {
            Ok(p) => {
                let mut i = 0;
                p.map(|p| {
                    let name = names[i];
                    i += 1;
                    p.map_err(|e| eprintln!("  {name}'s sky light: {e}; lit by its sky's colour"))
                        .ok()
                })
            }
            Err(e) => {
                eprintln!("  no baked sky light: {e}; lit by the sky's colour");
                [None; N]
            }
        };
        let bounces = std::array::from_fn(|i| {
            frostbite::gigrid::read_bounce(store, lighting::TIMES[i].1).unwrap_or_else(|e| {
                eprintln!("  {}'s bounce: {e}; none", names[i]);
                0.0
            })
        });
        let start = std::time::Instant::now();
        let failed = |i: usize, e: frostbite::Error| {
            eprintln!("  {}'s local light: {e}; the default probe's", names[i]);
        };
        let mut read_ok = [true; N];
        let mut cells: [Vec<frostbite::giprobes::Cell>; N] = std::array::from_fn(|i| {
            frostbite::giprobes::read(store, zone, frostbite::gigrid::VARIANTS[i]).unwrap_or_else(
                |e| {
                    failed(i, e);
                    read_ok[i] = false;
                    Vec::new()
                },
            )
        });
        frostbite::giprobes::drop_leftovers(&mut cells);
        let locals: [Option<frostbite::giprobes::Grid>; N] = std::array::from_fn(|i| {
            if !read_ok[i] {
                return None;
            }
            local_grid(&cells[i]).map_err(|e| failed(i, e)).ok()
        });
        drop(cells);
        for (i, g) in locals.iter().enumerate() {
            if let (Some(g), Some(p)) = (g, &probes[i]) {
                let mut over: Vec<f32> = (g.light.iter().flatten())
                    .map(|l| l.sh[0][1] / p.sh[0][1])
                    .collect();
                over.sort_unstable_by(f32::total_cmp);
                let at = |q: f32| over.get((over.len() as f32 * q) as usize).copied();
                eprintln!(
                    "  {}'s local light: {} of {} points, green over the default {:.2} to {:.2}, median {:.2}",
                    names[i],
                    over.len(),
                    g.light.len(),
                    at(0.05).unwrap_or(0.0),
                    at(0.95).unwrap_or(0.0),
                    at(0.5).unwrap_or(0.0),
                );
            }
        }
        eprintln!("local light read in {:.2} s", start.elapsed().as_secs_f64());
        Self {
            names,
            lightings: read.map(|r| r.1),
            skies: read.map(|r| r.2),
            grades,
            fogs,
            rain_fogs,
            probes,
            bounces,
            locals,
            day: heat_day.and_then(|seed| HeatDay::read(store, seed)),
            sea: read_sea(store),
        }
    }

    /// The light and skies at `clock`: the two times it is between, blended. Each
    /// sky is exposed for its own time and weighted by how near that time is (one
    /// exposed for the blended light would wash midday's out at dusk), its sun disc
    /// where the blended sun is.
    /// By day with Heat's day, its look `seconds` into the day instead.
    fn at(&self, clock: Clock, seconds: f64) -> Now {
        let (a, b, t, label) = match self.day.as_ref().filter(|_| !is_night(clock)) {
            Some(day) => {
                let (a, b, t) = day.at(seconds);
                let label = if t <= 0.0 {
                    format!("Heat's day, {}", self.names[a])
                } else {
                    format!("Heat's day, {} to {}", self.names[a], self.names[b])
                };
                (a, b, t, label)
            }
            None => {
                let (a, b, t) = clock.blend();
                let label = if t <= 0.0 {
                    self.names[a].to_string()
                } else if a == b {
                    format!("{} {}", clock.label(), self.names[a])
                } else {
                    format!("{} {} to {}", clock.label(), self.names[a], self.names[b])
                };
                (a, b, t, label)
            }
        };
        let l = Lighting::blend(&self.lightings[a], &self.lightings[b], t);
        let shares = if a == b {
            vec![(a, 1.0)]
        } else {
            vec![(a, 1.0 - t), (b, t)]
        };
        let skies = shares
            .into_iter()
            .filter(|&(_, w)| w > 0.0)
            .filter_map(|(i, w)| {
                let look = sky::Look::new(self.skies[i].as_ref()?, &self.lightings[i]);
                Some((
                    i,
                    sky::Look {
                        sun: l.sun_direction(),
                        ..look
                    },
                    w,
                ))
            })
            .collect();
        Now {
            label,
            light: Light {
                grade: (a as u32, b as u32, if a == b { 0.0 } else { t }),
                ..Light::new(&l)
            },
            skies,
        }
    }

    /// Each time's fog for the shader, coloured by its sky's gradient where it asks
    /// for that and the time has one, with that gradient; and the times' local light
    /// grids for the scene ([`nfsh_render::scene::Scene::local_light`]), each point
    /// as [`frostbite::giprobes::pack`] has it. Dry, or in the rain look as far as
    /// `look` (0 to 1, [`frostbite::weather::Weather::look`]).
    fn fog(&self, look: f32) -> FogParts {
        let mut local = Vec::new();
        let (fogs, gradients) = (0..N)
            .map(|i| {
                let fog = self.shader_fog(i, look);
                let gradient = self.skies[i].as_ref().and_then(|s| s.gradient);
                match (&self.probes[i], &self.locals[i]) {
                    (Some(p), Some(g)) => {
                        let first = local.len();
                        local.extend(
                            g.light
                                .iter()
                                .map(|l| frostbite::giprobes::pack(l.as_ref())),
                        );
                        let fog = fog.with_probe(p, self.bounces[i]);
                        (fog.with_local(g.corner, g.step, g.dims, first), gradient)
                    }
                    (Some(p), None) => (fog.with_probe(p, self.bounces[i]), gradient),
                    (None, _) => (fog, gradient),
                }
            })
            .unzip();
        (fogs, gradients, local)
    }

    /// Time `i`'s fog for the shader as far into its rain look as `look`, coloured by
    /// its sky and exposed, without its sky light ([`Times::fog`] adds that).
    fn shader_fog(&self, i: usize, look: f32) -> nfsh_render::fog::Fog {
        let f = lighting::Fog::blend(&self.fogs[i], &self.rain_fogs[i], look);
        let fog = nfsh_render::fog::Fog::of(&f);
        let exposure = self.lightings[i].exposure();
        let fog = match self.skies[i].as_ref().filter(|s| s.gradient.is_some()) {
            Some(s) => fog
                .with_sky(&f, &sky::Look::new(s, &self.lightings[i]))
                .with_exposure(exposure),
            None => fog.with_exposure(exposure),
        };
        fog.with_retro_reflect(self.lightings[i].retro_reflect)
    }

    /// `dry`, the scene's fogs as [`Times::fog`] made them with no rain look, as far
    /// into it as `look`: each time's own numbers blended, its sky light kept.
    fn fogs_in_rain(&self, dry: &[nfsh_render::fog::Fog], look: f32) -> Vec<nfsh_render::fog::Fog> {
        (dry.iter().enumerate())
            .map(|(i, d)| {
                if i >= N {
                    return *d;
                }
                nfsh_render::fog::Fog {
                    probe: d.probe,
                    grid: d.grid,
                    grid_size: d.grid_size,
                    ..self.shader_fog(i, look)
                }
            })
            .collect()
    }

    /// Which times' skies a viewer at `o`'s clock needs: the one or two it is
    /// between, or all when the clock runs, Heat's day picks or the viewer can
    /// switch; none without a sky.
    fn wanted(o: &Options, switches: bool) -> [bool; N] {
        let (a, b, t) = o.clock.blend();
        let all = switches || o.day_minutes > 0.0 || o.heat_day.is_some();
        std::array::from_fn(|i| !o.no_sky && (all || (i == a && t < 1.0) || (i == b && t > 0.0)))
    }
}

/// The clock `elapsed` real seconds after `start`, at `day_minutes` real minutes per
/// game day (0 holds it still).
fn clock_after(start: Clock, day_minutes: f32, elapsed: f64) -> Clock {
    if day_minutes > 0.0 {
        Clock::new(start.hours + (elapsed * 24.0 / (f64::from(day_minutes) * 60.0)) as f32)
    } else {
        start
    }
}

/// What a frame draws: the zone, then the sky behind it, the particles, then text over
/// them all.
struct Drawn {
    zone: ZoneRenderer,
    sky: Option<Sky>,
    text: Option<Text>,
    /// The race's countdown and the pass that draws it, which both keep glyphs: a cell, as
    /// a frame is recorded from a shared `Drawn`.
    countdown: std::cell::RefCell<Option<(Countdown, Rime)>>,
    particles: Option<Particles>,
    /// How many particles this frame's [`Drawn::upload_particles`] wrote.
    drawn: std::cell::Cell<u32>,
}

impl Drawn {
    /// Records a frame at `extent` into `target`: the zone at `now`, then the pass
    /// after it, its sky, `particles`, and `overlay` over them.
    fn render(
        &self,
        target: &mut Target,
        camera: &Camera,
        now: &Now,
        overlay: &Overlay,
        particles: &[Particle],
        moves: &Moves,
    ) -> nfsh_render::Result<Vec<u8>> {
        let extent = target.color.extent;
        target.render_layered(
            |cmd| {
                self.zone.upload_moves(cmd, moves);
                self.zone.shadows(cmd, camera, &now.light);
                self.upload_particles(cmd, particles);
            },
            |cmd| self.zone.record(cmd, camera, extent, &now.light),
            |cmd, inputs| self.over(cmd, camera, extent, now, overlay, inputs),
        )
    }

    /// Writes this frame's `particles` for [`Drawn::over`] to draw, outside rendering
    /// (none without the particle pass).
    fn upload_particles(&self, cmd: vk::CommandBuffer, particles: &[Particle]) {
        let n = (self.particles.as_ref()).map_or(0, |p| p.upload(cmd, particles));
        self.drawn.set(n);
    }

    /// What is drawn after the zone, reading its `inputs`: the sky where it drew
    /// nothing, the pass that fogs, tonemaps and grades it at `now` (and draws the sea
    /// over the sky where the zones end), the particles uploaded this frame, then
    /// `overlay`.
    fn over(
        &self,
        cmd: vk::CommandBuffer,
        camera: &Camera,
        extent: vk::Extent2D,
        now: &Now,
        overlay: &Overlay,
        inputs: Inputs,
    ) {
        if let Some(sky) = &self.sky {
            sky.record_mix(cmd, camera, &now.skies);
        }
        self.zone.post(cmd, camera, extent, &now.light, inputs);
        if let Some(p) = &self.particles {
            p.record(cmd, camera, extent, self.drawn.get());
        }
        if let Some(text) = &self.text {
            text.record(cmd, extent, &overlay.shapes, &overlay.labels);
        }
        if let Some(seconds) = overlay.countdown {
            let mut countdown = self.countdown.borrow_mut();
            if let Some((count, rime)) = countdown.as_mut() {
                let drawing = count.draw(seconds, [extent.width as f32, extent.height as f32]);
                if let Err(e) = rime.record(cmd, extent, &drawing) {
                    eprintln!("the countdown isn't drawn any more: {e}");
                    *countdown = None;
                }
            }
        }
    }
}

/// What is drawn over a frame, back to front.
#[derive(Default)]
struct Overlay {
    shapes: Vec<Shape>,
    labels: Vec<Label>,
    /// How many seconds into it the race's countdown is ([`crate::race::Run::count`]).
    countdown: Option<f32>,
}

/// The size Heat's HUD font is rasterized at, in pixels: labels drawn larger are
/// magnified from it.
const FONT_PX: f32 = 64.0;

/// The text pass in Heat's HUD font, read from `store`; none, with why on stderr, if
/// the font can't be read or the pass made.
fn text(gpu: &Arc<Gpu>, store: &Store, format: vk::Format) -> Option<Text> {
    let made = frostbite::font::ttf(store, frostbite::font::HUD)
        .map_err(|e| e.to_string())
        .and_then(|font| Text::new(gpu, format, &font, FONT_PX).map_err(|e| e.to_string()));
    made.map_err(|e| eprintln!("no text drawn: {e}")).ok()
}

/// Heat's countdown and the pass that draws it, read from `store`; none, with why on
/// stderr, if it can't be read or the pass made.
fn countdown(gpu: &Arc<Gpu>, store: &Store, format: vk::Format) -> Option<(Countdown, Rime)> {
    let made = Screen::load(gpu, store, COUNTDOWN)
        .map_err(|e| e.to_string())
        .and_then(|loaded| {
            for why in &loaded.failures {
                eprintln!("the countdown: {why}");
            }
            let rime = Rime::new(gpu, format, loaded.images).map_err(|e| e.to_string())?;
            Ok((Countdown::new(loaded.screen), rime))
        });
    made.map_err(|e| eprintln!("no countdown drawn: {e}")).ok()
}

/// What is drawn over a frame `extent` big: the map's shapes and labels over a drive
/// ([`crate::map`]: the full map alone when open, else the minimap beside [`hud`]'s),
/// and [`hud`]'s.
fn overlay(
    driving: Option<&Driving>,
    garage: Option<&crate::garage::Garage>,
    extent: vk::Extent2D,
) -> Overlay {
    let (w, h) = (extent.width as f32, extent.height as f32);
    let on_road = driving.filter(|d| garage.is_none() && d.garage.is_none() && d.menu.is_none());
    let Some(d) = on_road else {
        return Overlay {
            labels: hud(driving, garage, extent),
            ..Overlay::default()
        };
    };
    let (mut shapes, mut labels) = d.map_overlay(w, h);
    let mut countdown = None;
    if !d.map_open() {
        shapes.extend(nitrous_hud(d, w, h));
        labels.extend(hud(driving, garage, extent));
        countdown = d.race.as_ref().and_then(crate::race::Run::count);
    }
    Overlay {
        shapes,
        labels,
        countdown,
    }
}

/// What is read over a frame `extent` big. Driving: the speed in mph at the bottom
/// right, as Heat's HUD has it, a race's clock at the top centre, the career's bank
/// and rep at the top right and, while chased, the heat level at the top left. In the garage, or a
/// safehouse's: its list, the bank and rep at the top
/// right. Nothing otherwise.
fn hud(
    driving: Option<&Driving>,
    garage: Option<&crate::garage::Garage>,
    extent: vk::Extent2D,
) -> Vec<Label> {
    if let Some(g) = garage.or(driving.and_then(|d| d.garage.as_deref())) {
        let (w, h) = (extent.width as f32, extent.height as f32);
        let mut labels = g.labels(w, h);
        labels.extend(career_hud(&g.career, w, h));
        return labels;
    }
    if let Some(d) = driving
        && let Some(m) = &d.menu
    {
        let (w, h) = (extent.width as f32, extent.height as f32);
        let mut labels = m.labels(w, h);
        if let Some(c) = &d.career {
            labels.extend(career_hud(c, w, h));
        }
        return labels;
    }
    let Some(d) = driving else {
        return Vec::new();
    };
    let (w, h) = (extent.width as f32, extent.height as f32);
    let mph = d.car.speed.hypot(d.car.slide) / frostbite::powertrain::MPH;
    let (big, small) = (h * 0.09, h * 0.03);
    let right = w - h * 0.05;
    let baseline = h * 0.93;
    let mut labels = (d.race.as_ref()).map_or_else(Vec::new, |r| race_hud(r, d.place(), w, h));
    if let Some(c) = &d.career {
        labels.extend(career_hud(c, w, h));
    }
    if let Some(cops) = &d.cops {
        labels.extend(heat_hud(&cops.pursuit, h));
    }
    labels.extend(offer_hud(d, w, h));
    labels.extend([
        Label {
            text: format!("{:.0}", mph.min(999.0)),
            at: [right - small * 2.2, baseline],
            size: big,
            align: Align::Right,
        },
        Label {
            text: "MPH".into(),
            at: [right, baseline],
            size: small,
            align: Align::Right,
        },
    ]);
    labels
}

/// The nitrous tanks under the speed, a bar each, filled by what is left from the left;
/// lighter while it burns or a shot is ready. None without a tank.
fn nitrous_hud(d: &Driving, w: f32, h: f32) -> Vec<Shape> {
    let Some(n) = &d.handling.nitrous else {
        return Vec::new();
    };
    let (right, top, bottom) = (w - h * 0.05, h * 0.947, h * 0.96);
    let (left, gap) = (right - h * 0.24, h * 0.006);
    let each = (right - left + gap) / n.tanks;
    let bar = |from: f32, to: f32, colour| Shape {
        from: [from, top],
        to: [to, bottom],
        width: 0.0,
        colour,
        clip: None,
    };
    let held = n.tanks - d.car.tank.used / n.capacity;
    let mut out = Vec::new();
    for k in 0..n.tanks as usize {
        let from = left + k as f32 * each;
        let wide = each - gap;
        out.push(bar(from, from + wide, [0.0, 0.0, 0.0, 0.5]));
        let fill = (held - k as f32).clamp(0.0, 1.0);
        if fill > 0.0 {
            let bright = fill >= 1.0 || d.car.tank.burning.is_some();
            let colour = if bright {
                [0.1, 0.6, 1.0, 0.95]
            } else {
                [0.05, 0.2, 0.4, 0.9]
            };
            out.push(bar(from, from + wide * fill, colour));
        }
    }
    out
}

/// A race's labels over a frame `w` by `h`: the clock at the top centre and, under it,
/// the gates driven through of all of them (`GATE 2/7`), after the lap driven on a
/// circuit (`LAP 1/3  GATE 2/7`); `FINISHED` once the last is. Against rivals, the
/// player's `place` of how many race shows under the gates (`POS 2/4`); in a drift trial,
/// its score ([`trial_hud`]).
fn race_hud(run: &crate::race::Run, place: Option<(usize, usize)>, w: f32, h: f32) -> Vec<Label> {
    let gates = run.race.gates.len();
    let under = if run.finished.is_some() {
        "FINISHED".to_string()
    } else if run.race.laps > 1 {
        let laps = run.race.laps;
        format!(
            "LAP {}/{laps}  GATE {}/{gates}",
            run.lap(),
            run.next.min(gates)
        )
    } else {
        format!("GATE {}/{gates}", run.next.min(gates))
    };
    vec![
        Label {
            text: crate::race::clock(run.time()),
            at: [w / 2.0, h * 0.1],
            size: h * 0.06,
            align: Align::Center,
        },
        Label {
            text: under,
            at: [w / 2.0, h * 0.145],
            size: h * 0.03,
            align: Align::Center,
        },
    ]
    .into_iter()
    .chain(place.filter(|&(_, of)| of > 1).map(|(p, of)| Label {
        text: format!("POS {p}/{of}"),
        at: [w / 2.0, h * 0.185],
        size: h * 0.03,
        align: Align::Center,
    }))
    .chain((run.trial.iter()).flat_map(|t| trial_hud(t, run.finished.is_some(), w, h)))
    .collect()
}

/// A drift trial's labels under its clock: the score banked and its target, then the
/// multiplier and what the drift going on has scored; Heat's `TARGET SCORE HIT` once it
/// is, `TARGET MISSED` if it `finished` without.
fn trial_hud(t: &crate::trial::Trial, finished: bool, w: f32, h: f32) -> Vec<Label> {
    let grouped = |n: u32| crate::career::grouped(n.into());
    let label = |text: String, y: f32, size: f32| Label {
        text,
        at: [w / 2.0, h * y],
        size: h * size,
        align: Align::Center,
    };
    let mut out = vec![label(
        format!("SCORE {} / {}", grouped(t.score()), grouped(t.target)),
        0.19,
        0.04,
    )];
    if !finished {
        let sum = match t.sum as u32 {
            0 => String::new(),
            n => format!("  +{}", grouped(n)),
        };
        out.push(label(format!("X{:.0}{sum}", t.multiplier), 0.235, 0.035));
    }
    if t.won() {
        out.push(label("TARGET SCORE HIT".into(), 0.275, 0.03));
    } else if finished {
        out.push(label("TARGET MISSED".into(), 0.275, 0.03));
    }
    out
}

/// The race offered where the car is, or the safehouse it is at, its name over what it is
/// and what enters it, low in the middle of a frame `w` by `h`; `LOADING` while a race, or
/// the car picked in a safehouse, is on its way.
fn offer_hud(d: &Driving, w: f32, h: f32) -> Vec<Label> {
    let label = |text: String, y: f32, size: f32| Label {
        text,
        at: [w / 2.0, h * y],
        size: h * size,
        align: Align::Center,
    };
    if d.events.as_ref().is_some_and(|e| e.loading()) || d.swap.coming.is_some() {
        return vec![label("LOADING".into(), 0.32, 0.06)];
    }
    let (title, what) = if let Some(e) = d.offered() {
        let kind = crate::events::kind(e.kind);
        let target = (e.target).map_or(String::new(), |t| {
            format!("  -  TARGET {}", crate::career::grouped(t.into()))
        });
        (
            &e.title,
            format!("{kind}{target}  -  ENTER OR (A) TO START"),
        )
    } else if let Some(s) = d.safehouse() {
        (&s.district, "SAFEHOUSE  -  ENTER OR (A) TO GO IN".into())
    } else {
        return Vec::new();
    };
    vec![label(title.clone(), 0.74, 0.07), label(what, 0.785, 0.03)]
}

/// A pursuit's heat level at the top left of a frame `h` high (`HEAT 2`), while it
/// goes on; none once it is over.
fn heat_hud(p: &crate::pursuit::Pursuit, h: f32) -> Option<Label> {
    (!p.over()).then(|| Label {
        text: format!("HEAT {}", p.level()),
        at: [h * 0.05, h * 0.1],
        size: h * 0.05,
        align: Align::Left,
    })
}

/// A career's labels over a frame `w` by `h`, at the top right: the bank (`$123,456`)
/// and, under it, the rep and the level it has reached (`REP 4,200  LV 3`).
fn career_hud(c: &crate::career::Career, w: f32, h: f32) -> Vec<Label> {
    use crate::career::grouped;
    let right = w - h * 0.05;
    vec![
        Label {
            text: format!("${}", grouped(c.save.bank)).replace("$-", "-$"),
            at: [right, h * 0.1],
            size: h * 0.05,
            align: Align::Right,
        },
        Label {
            text: format!("REP {}  LV {}", grouped(c.save.rep), c.level()),
            at: [right, h * 0.145],
            size: h * 0.03,
            align: Align::Right,
        },
    ]
}

/// The sky textures `times` needs for the domes `wanted` (by time): each dome's
/// panorama, gradient and mask, in that order, those it names.
fn sky_textures(times: &Times, wanted: [bool; N]) -> Vec<[u8; 16]> {
    times
        .skies
        .iter()
        .zip(wanted)
        .filter_map(|(sky, wanted)| sky.as_ref().filter(|_| wanted))
        .flat_map(|s| [s.panorama, s.gradient, s.mask])
        .flatten()
        .collect()
}

/// The skies of `times` that `wanted` asks for (by time), each texture from `load`
/// (by `TextureAsset` partition); none when none is wanted or it can't be made. Says
/// what it loaded and what failed.
fn skies(
    gpu: &std::sync::Arc<Gpu>,
    times: &Times,
    format: vk::Format,
    wanted: [bool; N],
    mut load: impl FnMut(&[u8; 16]) -> frostbite::Result<Loaded>,
) -> Option<Sky> {
    if !wanted.contains(&true) {
        return None;
    }
    let start = Instant::now();
    let mut failed = Vec::new();
    let mut load = |guid: Option<[u8; 16]>| -> Option<Loaded> {
        load(&guid?).map_err(|e| failed.push(e.0)).ok()
    };
    let domes: Vec<_> = times
        .skies
        .iter()
        .zip(wanted)
        .zip(&times.lightings)
        .zip(&times.grades)
        .map(|(((sky, wanted), lighting), grade)| {
            let data = sky.as_ref().filter(|_| wanted)?;
            let look = sky::Look::new(data, lighting);
            let textures = sky::Textures {
                panorama: load(data.panorama),
                gradient: load(data.gradient),
                mask: load(data.mask),
                grade: grade.clone(),
            };
            Some((look, textures))
        })
        .collect();
    let count = domes.iter().flatten().count();
    let made = Sky::new(gpu, format, domes);
    eprintln!(
        "sky: {count} of {} wanted in {:.2} s",
        wanted.iter().filter(|&&w| w).count(),
        start.elapsed().as_secs_f64()
    );
    for why in failed {
        eprintln!("  sky drawn without: {why}");
    }
    match made {
        Ok(sky) => {
            for (texture, why) in &sky.missing {
                eprintln!("  sky drawn without: {texture}: {why}");
            }
            Some(sky)
        }
        Err(e) => {
            eprintln!("  no sky: {e}");
            None
        }
    }
}

pub fn run(o: &Options) -> Result<String, String> {
    let started = Instant::now();
    let path = match &o.path {
        Some(file) => {
            let text =
                std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
            Some(CameraPath::parse(&text).map_err(|e| format!("{}: {e}", file.display()))?)
        }
        None => None,
    };
    let mut name = zone_bundle(&o.zone);
    let opening = Instant::now();
    let store = Arc::new(Store::open(&o.store).map_err(|e| e.to_string())?);
    eprintln!("store opened in {:.2} s", opening.elapsed().as_secs_f64());
    let race = match &o.race {
        Some(n) => Some(Race::read(&store, n).map_err(|e| e.to_string())?),
        None => None,
    };
    let props = race.as_ref().map(|r| frostbite::race::partition(&r.name));
    // A drive's zones come and go; what else is drawn stays, so is loaded whole.
    let streamer = (o.drive)
        .then(|| crate::streaming::zones(&store))
        .and_then(|s| {
            s.inspect_err(|e| eprintln!("  the zones round the car not streamed ({e})"))
                .ok()
        });
    // A race driven starts in its grid's zone.
    if let (Some(s), Some(r)) = (&streamer, &race)
        && let [x, _, z] = r.start().trans
        && let Some(grid) = s
            .zones
            .get(crate::streaming::owner(&s.outlines, [x, z]) as usize)
    {
        name = grid.clone();
    }
    let streamer = streamer.filter(|s| s.zones.contains(&name));
    // The roads take as long as a fair part of the zones: read beside them.
    // A drive not started in a race meets them; seen in a shot, entered in a window.
    let streams = streamer.is_some() && o.shot.is_none() && path.is_none();
    let meets = o.drive && o.race.is_none() && (streams || o.shot.is_some());
    let (scene, roads, met) = std::thread::scope(|s| {
        let roads = (o.drive).then(|| s.spawn(|| frostbite::roads::Roads::read(&store)));
        let met = meets.then(|| s.spawn(|| crate::events::Found::read(&store)));
        let scene = load(&store, &name, o.rings, props.as_deref(), streamer.as_ref());
        let met = met.map(std::thread::ScopedJoinHandle::join);
        (scene, roads.map(std::thread::ScopedJoinHandle::join), met)
    });
    let (mut scene, detail) = scene.map_err(|e| e.to_string())?;
    // Where the soak's pilot drives to.
    let mut places = Vec::new();
    let mut driving = if o.drive {
        let (start, heading) = car_start(o, race.as_ref(), &scene);
        let career = career(&store);
        let kept = career.as_ref().is_some_and(|(_, kept)| *kept);
        let (car, folder, model) = chosen_car(o.car.as_deref(), career.as_ref())?;
        let car_model = (folder.as_str(), model.as_str());
        let mut home = Vec::new();
        let mut d = match &streamer {
            Some(s) => {
                let ((zones, surface), took) =
                    timed(|| crate::streaming::start(&scene, &s.outlines));
                eprintln!(
                    "  surface of {} zones: {} triangles, {} walls, in {:.1} s",
                    zones.len(),
                    surface.len(),
                    surface.wall_count(),
                    took.as_secs_f64()
                );
                home = zones;
                Driving::on(&store, &mut scene, car_model, surface, start, heading)?
            }
            None => Driving::new(&store, &mut scene, car_model, start, heading)?,
        };
        let bought = (career.as_ref()).map_or_else(Default::default, |(c, _)| c.save.bought(&car));
        if !bought.is_empty() {
            d.refit(&store, &folder, bought)?;
        }
        d.orbit = o.orbit;
        let mut fleet = Fleet::read(&store)
            .inspect_err(|e| eprintln!("  street cars: none ({e})"))
            .ok();
        if let Some(fleet) = &mut fleet {
            d.add_parked(fleet, &mut scene, streams);
        }
        if o.burst {
            d.car.burst_tyre(0);
            d.car.burst_tyre(2);
        }
        if let Some(r) = race {
            eprintln!(
                "  race: {}, {} gates, {:.1} km through them from the grid, {} lap{}",
                r.name,
                r.gates.len(),
                r.length() / 1000.0,
                r.laps,
                if r.laps == 1 { "" } else { "s" }
            );
            // Heat's countdown, or none if it can't be read.
            let countdown = match frostbite::race::countdown(&store) {
                Ok(s) => f64::from(s),
                Err(e) => {
                    eprintln!("  race: no countdown ({e})");
                    0.0
                }
            };
            let mut run = crate::race::Run::new(r).with_countdown(countdown);
            run.trial = crate::trial::Trial::read(&store, &run.race)
                .inspect_err(|e| eprintln!("  race: not scored ({e})"))
                .unwrap_or_default();
            d.race = Some(run);
            let models = rival_models(career.as_ref().map(|(c, _)| c), (&folder, &model));
            d.add_rivals(&store, &mut scene, &models)?;
        }
        if o.cop {
            d.add_cop(&store, &mut scene, is_night(o.clock))?;
            if let Some(cops) = d.cops.as_mut()
                && let Some(level) = o.heat
            {
                let escalation = cops.escalation.as_ref().map(|e| &e.thresholds[..]);
                let p = &mut cops.pursuit;
                p.least = (p.rules.as_ref()).map_or(0, |h| {
                    crate::pursuit::top_of(h, escalation.unwrap_or(&[]), level)
                });
                if let Some(line) = p.carry(0) {
                    eprintln!("{line}");
                }
            }
            d.add_roadblocks(&store, &mut scene, o.roadblock);
        }
        match met {
            Some(Ok(Ok(found))) => {
                let models = if streams {
                    rival_models(career.as_ref().map(|(c, _)| c), (&folder, &model))
                } else {
                    Vec::new()
                };
                if let Err(e) = d.add_events(&store, &mut scene, found, &models) {
                    eprintln!("  races: none to meet ({e})");
                }
                if let Some(e) = &mut d.events {
                    e.night = is_night(o.clock);
                }
            }
            Some(Ok(Err(e))) => eprintln!("  races: none to meet ({e})"),
            Some(Err(_)) => eprintln!("  races: none to meet (their reading failed)"),
            None => {}
        }
        // After the rivals and the cop: it joins clear of them.
        match roads {
            Some(Ok(Ok(roads))) => {
                let roadmap = crate::map::Roadmap::of(&roads);
                eprintln!("  map: {} road lines", roadmap.lines());
                let mut map = crate::map::Map::new(Arc::new(roadmap));
                map.open = o.map;
                map.cursor = crate::map::plan(d.car.position);
                if let Some([x, z]) = o.waypoint {
                    map.waypoint = Some(crate::map::plan([x, 0.0, z]));
                    map.follow(map.cursor, 0.0);
                    match map.to_go(map.cursor) {
                        Some(m) if map.route.is_some() => eprintln!("  map: route {m:.0} m"),
                        _ => eprintln!("  map: no route to the waypoint"),
                    }
                }
                d.map = Some(Box::new(map));
                if o.soak.is_some() {
                    places = crate::traffic::places(&roads);
                }
                if let Some(mut fleet) = fleet {
                    d.add_traffic(&mut fleet, &mut scene, roads);
                }
            }
            Some(Ok(Err(e))) => eprintln!("  traffic: none ({e})"),
            Some(Err(_)) | None => eprintln!("  traffic: none (no roads)"),
        }
        // A kept career remembers the car; a new one is kept once it earns.
        if let Some((mut c, kept)) = career
            && (kept || d.race.is_some() || d.cops.is_some() || (streams && d.events.is_some()))
        {
            if !kept {
                c.save.driven = Some(car.clone());
            } else if let Some(e) = c.drove(&car) {
                eprintln!("{e}");
            }
            // By day the night is over: what it left unbanked banks now. By night a
            // pursuit starts at the heat it has built.
            if !is_night(o.clock) {
                if let Some(line) = c.bank("at the night's end") {
                    eprintln!("{line}");
                }
            } else if let Some(cops) = &mut d.cops
                && let Some(line) = cops.pursuit.carry(c.save.heat)
            {
                eprintln!("{line}");
            }
            d.career = Some(c);
        }
        if let Some(s) = streamer.filter(|_| streams) {
            d.stream(&store, s, &home, detail, props);
        }
        if o.menu {
            d.menu = Some(crate::menu::Menu::main(kept));
        }
        Some(d)
    } else {
        None
    };
    let garage = if o.garage {
        let (c, _) = career(&store).ok_or("the garage needs Heat's progression values")?;
        Some(crate::garage::Garage::new(c))
    } else {
        None
    };
    let times = Times::read(&store, &name, o.heat_day);
    scene.grades = times.grades.concat();
    (scene.fogs, scene.fog_gradients, scene.local_light) = times.fog(held_look(o));
    scene.water_noise =
        nfsh_render::scene::texture_partition(&store, nfsh_render::scene::WATER_NOISE);
    scene.sea = times.sea.clone();
    // A race's shot shows its countdown's first step: the car held on the grid till then;
    // a burst car's, the car settled on its rims; `--after`, as long again as it says.
    if o.shot.is_some()
        && let Some(d) = &mut driving
        && let first =
            (d.race.as_ref().map(crate::race::Run::to_count)).or(o.burst.then_some(BURST_SETTLE))
        && let to = first.unwrap_or(0.0) + o.after
        && to > 0.0
    {
        // Half a tick over, so rounding can't stop it one short.
        let mut left = to + f64::from(crate::drive::TICK) / 2.0;
        while left > 0.0 {
            let dt = left.min(0.25);
            d.step(crate::drive::Input::default(), dt as f32);
            left -= dt;
        }
        // Drawn where the countdown left them: the cops and helicopter that joined.
        for (i, instance, _) in d.instances() {
            if let Some(at) = scene.instances.get_mut(i) {
                *at = instance;
            }
        }
        for (i, light) in d.lights() {
            if let Some(at) = scene.moving_lights.get_mut(i) {
                *at = light;
            }
        }
    }
    match (&o.shot, &path) {
        (Some(png), _) => shot(
            o,
            &store,
            &scene,
            driving.as_ref(),
            garage.as_ref(),
            &times,
            png,
        ),
        (None, Some(path)) if o.headless => headless(o, &store, &scene, &times, path, started),
        (None, None) if o.soak.is_some() => {
            let d = driving.ok_or("a soak drives a car")?;
            soak(o, &store, scene, d, &times, &places, started)
        }
        _ => window(
            o,
            &name,
            &store,
            scene,
            driving,
            garage,
            &times,
            path.as_ref(),
            started,
        ),
    }
}

/// The line that says how long the viewer took from its start to its first frame.
fn load_line(started: Instant, first_frame: Instant) -> String {
    format!(
        "load: {:.2} s to the first frame\n",
        (first_frame - started).as_secs_f64()
    )
}

/// Draws `path` without a window, a frame every [`HEADLESS_STEP`] of path time, and
/// returns the time to the first frame and the frame times. A frame's time is its
/// recording, drawing and read back, one at a time: an upper bound on a window's,
/// where the CPU records a frame while the GPU draws the one before.
fn headless(
    o: &Options,
    store: &Store,
    scene: &Scene,
    times: &Times,
    path: &CameraPath,
    started: Instant,
) -> Result<String, String> {
    let gpu = Gpu::new_headless().map_err(|e| e.to_string())?;
    let wanted = Times::wanted(o, false);
    let renderer = renderer(&gpu, store, scene, Target::COLOR_FORMAT, times, wanted)?;
    let mut target = Target::new(&gpu, SIZE.0, SIZE.1).map_err(|e| e.to_string())?;
    let frames = (path.duration() / HEADLESS_STEP).floor() as usize + 1;
    if let Some(dir) = &o.frames {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let (mut first, mut ms) = (None, Vec::with_capacity(frames));
    let mut weather = world(o, store, false);
    for i in 0..frames {
        let at = i as f64 * HEADLESS_STEP;
        let [x, y, z, yaw, pitch] = path.at(at);
        let camera = Camera::new([x, y, z], yaw, pitch, SIZE.0, SIZE.1);
        frostbite::cas::trace_frame();
        let begin = Instant::now();
        let mut now = times.at(clock_after(o.clock, o.day_minutes, at), at);
        renderer.zone.set_clock(at as f32);
        let light = particle_light(&now.light);
        weather.tick(HEADLESS_STEP as f32, None, drive::Blows::default(), light);
        now.light.wet = weather.weather.water;
        let particles = weather.draw(camera.origin, light, None);
        let pixels = renderer
            .render(
                &mut target,
                &camera,
                &now,
                &Overlay::default(),
                particles,
                &Moves::default(),
            )
            .map_err(|e| e.to_string())?;
        let end = Instant::now();
        // Written after the frame is timed: the times stay the frames' own.
        if let Some(dir) = o.frames.as_ref().filter(|_| i % FRAMES_EVERY == 0) {
            write_png(&dir.join(frame_name(i / FRAMES_EVERY)), SIZE, &pixels)?;
        }
        // The first frame is part of the load (pipelines warm up); it is not timed.
        match first {
            None => first = Some(end),
            Some(_) => ms.push((end - begin).as_secs_f64() * 1000.0),
        }
    }
    let stats = Stats::of(&ms).ok_or("the path is too short to time")?;
    Ok(format!(
        "{}{} (headless, {}, {})\n",
        load_line(started, first.unwrap_or(started)),
        stats.line(),
        gpu.name,
        times.at(o.clock, 0.0).label
    ))
}

/// Drives `d` unattended for `o.soak` minutes without a window ([`crate::soak`]): the
/// window's frame, its car stepped by the pilot among `places`, its zones streamed and
/// drawn, the clock and the weather running; the load to the first frame, a line each
/// minute, the summary with every frame's times at the end.
/// Sound is not played. A hang ends the process.
fn soak(
    o: &Options,
    store: &Store,
    mut scene: Scene,
    mut d: Driving,
    times: &Times,
    places: &[crate::traffic::Place],
    started: Instant,
) -> Result<String, String> {
    use crate::soak::{Log, Pilot, beat, watchdog};
    let minutes = o.soak.unwrap_or(0.0);
    let gpu = Gpu::new_headless().map_err(|e| e.to_string())?;
    let wanted = Times::wanted(o, true);
    let mut renderer = renderer(&gpu, store, &scene, Target::COLOR_FORMAT, times, wanted)?;
    let mut target = Target::new(&gpu, SIZE.0, SIZE.1).map_err(|e| e.to_string())?;
    if let Some(s) = d.streaming.as_mut() {
        s.draw_with(&mut renderer.zone, &scene)
            .unwrap_or_else(|e| eprintln!("  the zones that come not drawn: {e}"));
    }
    let mut rain_fog = RainFog::new(&scene.fogs);
    scene::shed_geometry(&mut scene);
    let mut camera = start_camera(o, &scene, Some(&d), SIZE);
    let mut world = world(o, store, true);
    let mut pilot = Pilot::new(o.seed);
    let (mut clock, mut day_seconds) = (o.clock, 0.0);
    let mut log = Log::default();
    eprintln!(
        "soak: {minutes} minutes, seed {}, {} places on the roads, {}",
        o.seed,
        places.len(),
        gpu.name
    );
    let epoch = Instant::now();
    let heart = Arc::new(std::sync::atomic::AtomicU64::new(0));
    watchdog(heart.clone(), epoch, Duration::from_secs(120));
    let (mut last, mut minute) = (epoch, epoch);
    while epoch.elapsed().as_secs_f64() < minutes * 60.0 {
        frostbite::cas::trace_frame();
        let begin = Instant::now();
        let dt = (begin - last).as_secs_f32().min(0.1);
        last = begin;
        if let Some(e) = d.events.as_mut() {
            e.night = is_night(clock);
        }
        let mut now = times.at(clock, day_seconds);
        now.light.wet = world.weather.water;
        let light = particle_light(&now.light);
        let input = pilot.drive(&mut d, places, dt);
        let ((), step) = timed(|| d.step(input, dt));
        let own = d.car.blow;
        let _ = d.take_blow();
        if let Some(c) = d.cops.as_mut() {
            drop(c.take_calls());
        }
        drop(d.swap.sound.take());
        d.move_in(&mut renderer.zone);
        for (i, light) in d.lights() {
            renderer.zone.move_light(i, &light);
        }
        let came = (d.streaming.as_mut())
            .and_then(|s| s.draw(&mut renderer.zone))
            .is_some();
        d.fallen.draw(&mut renderer.zone, came);
        d.chase(&mut camera);
        world.throw(&d.fallen.take_struck(), light);
        world.tick(dt, Some(&d), own, light);
        if let Some(fogs) = rain_fog.next(times, world.weather.look) {
            renderer.zone.set_fogs(fogs);
        }
        let moves = renderer.zone.take_moves();
        renderer.zone.set_clock(day_seconds as f32);
        let overlay = overlay(Some(&d), None, target.color.extent);
        let particles = world.draw(camera.origin, light, Some(&d.surface));
        renderer
            .render(&mut target, &camera, &now, &overlay, particles, &moves)
            .map_err(|e| e.to_string())?;
        let before = clock;
        clock = clock_after(clock, o.day_minutes, f64::from(dt));
        day_seconds += f64::from(dt);
        night_ends(before, clock, Some(&mut d));
        if log.frames() == 0 {
            eprint!("{}", load_line(started, Instant::now()));
        }
        log.frame(begin.elapsed(), step, d.timed);
        beat(&heart, epoch);
        if minute.elapsed() >= Duration::from_secs(60) {
            minute = Instant::now();
            let [x, _, z] = d.car.position;
            let doing = match (&d.race, &d.cops) {
                (Some(r), _) if r.finished.is_none() => format!("racing {}", r.race.name),
                (Some(r), _) => format!("roaming after {}", r.race.name),
                (None, Some(c)) if !c.pursuit.over() => format!(
                    "chased at heat {}, escalation {}",
                    c.pursuit.level(),
                    c.level()
                ),
                _ => "roaming".into(),
            };
            let about = format!(
                "at {x:.0},{z:.0}, {doing}, {} {}, wet {:.2}, {} jumps, {} races, {} rescues, {} pursuits again, {} races again",
                now.label,
                if is_night(clock) { "night" } else { "day" },
                now.light.wet,
                pilot.jumps,
                pilot.races,
                pilot.rescues,
                pilot.pursuits,
                pilot.regrids
            );
            eprintln!("{}", log.minute(&about));
        }
    }
    Ok(log.summary())
}

/// The rain look `o`'s weather starts in: all of it when `--weather` holds a rain
/// (as [`frostbite::weather::Weather::held`] has it), else none (Heat's starts dry).
fn held_look(o: &Options) -> f32 {
    use frostbite::weather::{Rain, Rules, Weather};
    Weather::held(Rules::HEAT, o.weather.unwrap_or(Rain::None)).look
}

/// The weather and particles `o` asks for: the weather held as `--weather` says, else
/// Heat's controller running from dry when `running` (a window), else dry.
fn world(o: &Options, store: &Store, running: bool) -> World {
    use frostbite::weather::{Rain, Rules, Weather};
    let rules = Rules::read(store).unwrap_or_else(|e| {
        eprintln!("weather: {e}; Heat's rules as last read instead");
        Rules::HEAT
    });
    let weather = match o.weather {
        Some(_) if o.after_rain => Weather::held_after(rules),
        Some(rain) => Weather::held(rules, rain),
        None if running => {
            let seed = o.heat_day.or(o.soak.map(|_| o.seed)).unwrap_or_else(|| {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                now.map_or(0, |d| d.as_nanos() as u64)
            });
            Weather::new(rules, seed)
        }
        None => Weather::held(rules, Rain::None),
    };
    let mut w = World::new(weather);
    w.smoke = o.smoke;
    w
}

/// How bright the particles are in `light`.
fn particle_light(light: &nfsh_render::Light) -> f32 {
    crate::particles::brightness(light.sky, light.sun_light)
}

/// The file the `n`th written frame goes to, in the order a video reads them.
fn frame_name(n: usize) -> String {
    format!("{n:05}.png")
}

/// Uploads `scene` with its textures from `store`, and prints what was uploaded and
/// what is drawn grey.
fn renderer(
    gpu: &std::sync::Arc<Gpu>,
    store: &Store,
    scene: &Scene,
    format: vk::Format,
    times: &Times,
    skies_wanted: [bool; N],
) -> Result<Drawn, String> {
    let start = Instant::now();
    let disk = frostbite::cas::read_so_far();
    // The chunks are read on another thread while the textures are decoded and
    // uploaded here; the scope ends once both are done.
    let (renderer, sky, split) =
        std::thread::scope(|scope| upload(gpu, store, scene, format, times, skies_wanted, scope))?;
    let normals = scene.detail.iter().filter(|d| d.normal.is_some()).count();
    let ground = scene.detail.len() + normals + scene::far_maps(&scene.detail).len();
    let wanted = scene.textures.len() + ground;
    eprintln!(
        "{} textures ({} of them ground detail), {:.1} MiB uploaded in {:.1} s; {}",
        wanted.saturating_sub(renderer.missing.len()),
        ground,
        renderer.texture_bytes as f64 / f64::from(1 << 20),
        start.elapsed().as_secs_f64(),
        read_since(disk)
    );
    let took = start.elapsed();
    let rest =
        took.saturating_sub(split.found + split.waited + split.decoded + renderer.texture_upload);
    eprintln!(
        "  texture stage: finding {:.1} s, waiting for chunks {:.1} s, decoding here {:.1} s, uploading {:.1} s, the rest {:.1} s",
        split.found.as_secs_f64(),
        split.waited.as_secs_f64(),
        split.decoded.as_secs_f64(),
        renderer.texture_upload.as_secs_f64(),
        rest.as_secs_f64()
    );
    let [staged, own] = split.decoded_to.map(|b| b as f64 / f64::from(1 << 20));
    eprintln!(
        "  decoded into the staging ring {staged:.1} MiB, into memory of their own {own:.1} MiB"
    );
    let mib = |b: u64| format!("{:.1}", b as f64 / f64::from(1 << 20));
    match &renderer.part_bytes()[..] {
        [cars, zones @ ..] if !zones.is_empty() => {
            let each: Vec<String> = zones.iter().map(|&b| mib(b)).collect();
            eprintln!(
                "  drawn as {} zones of {} MiB without their textures, {} in all; in no zone {}",
                zones.len(),
                each.join(" "),
                mib(zones.iter().sum()),
                mib(*cars)
            );
        }
        whole => eprintln!(
            "  drawn whole, {} MiB without its textures",
            mib(whole.iter().sum())
        ),
    }
    for (texture, why) in &renderer.missing {
        eprintln!("  drawn grey: {texture}: {why}");
    }
    let particles = Particles::new(gpu, format, crate::particles::POOL + crate::particles::RAIN)
        .map_err(|e| eprintln!("no particles drawn: {e}"))
        .ok();
    Ok(Drawn {
        zone: renderer,
        sky,
        text: text(gpu, store, format),
        countdown: std::cell::RefCell::new(countdown(gpu, store, format)),
        particles,
        drawn: std::cell::Cell::new(0),
    })
}

/// Where [`renderer`]'s texture stage went, besides uploading: finding the textures
/// (their ebx and res, then each one's from memory), waiting for their chunks (read
/// and decoded on other threads), and decoding here those that weren't.
struct Split {
    found: Duration,
    waited: Duration,
    decoded: Duration,
    /// Bytes decoded into the staging ring, and into memory of their own.
    decoded_to: [u64; 2],
}

/// The staging ring's size ([`staging_ring`]). 128 MiB takes about 60% of a warm load's
/// decoded bytes and makes it about 0.3 s faster for a peak 106 MiB higher (256 MiB: 80%,
/// +192 MiB; 64 MiB: 30%, +75 MiB); what doesn't fit is decoded into memory of its own
/// (docs/BASELINE.md, "Decoding into the staging memory").
const STAGING_RING: u64 = 128 << 20;

/// [`renderer`]'s textures, read ahead on a thread of `scope`, and the upload; then
/// the skies `skies_wanted` asks for of `times`, their textures read ahead after the
/// zone's.
fn upload<'scope>(
    gpu: &std::sync::Arc<Gpu>,
    store: &'scope Store,
    scene: &Scene,
    format: vk::Format,
    times: &Times,
    skies_wanted: [bool; N],
    scope: &'scope std::thread::Scope<'scope, '_>,
) -> Result<(ZoneRenderer, Option<Sky>, Split), String> {
    let start = Instant::now();
    let mut textures = Textures::new(store).map_err(|e| e.to_string())?;
    let far_maps = scene::far_maps(&scene.detail);
    let sky = sky_textures(times, skies_wanted);
    let ring = staging_ring(gpu, STAGING_RING).unwrap_or_else(|e| {
        eprintln!("no staging ring, textures decoded into memory of their own: {e}");
        None
    });
    let order = plan_textures(&mut textures, scope, scene, &far_maps, &sky, ring);
    let found = std::cell::Cell::new(start.elapsed());
    let find = |took: Duration| found.set(found.get() + took);
    // Bytes decoded into the staging ring, and into memory of their own.
    let decoded_to = std::cell::Cell::new([0u64; 2]);
    let count = |pixels: &Bytes| {
        let mut d = decoded_to.get();
        d[usize::from(matches!(pixels, Bytes::Heap(_)))] += pixels.len() as u64;
        decoded_to.set(d);
    };
    let textures = std::cell::RefCell::new(textures);
    let by_name = |name: &str| -> frostbite::Result<Loaded> {
        let (texture, took) = timed(|| textures.borrow_mut().by_name(name));
        find(took);
        let texture = texture?;
        let (texture, pixels) = textures.borrow_mut().pixels(&texture)?;
        count(&pixels);
        Ok((name.to_owned(), texture, pixels))
    };
    let detail = scene
        .detail
        .iter()
        .map(|d| DetailTextures {
            diffuse: by_name(&d.texture),
            normal: d.normal.as_deref().map(by_name),
        })
        .collect();
    let far: Vec<_> = far_maps.iter().map(|name| by_name(name)).collect();
    let mut load = |guid: &[u8; 16]| -> frostbite::Result<Loaded> {
        let (found, took) = timed(|| textures.borrow_mut().by_partition(guid));
        find(took);
        let (name, texture) = found?;
        let (texture, pixels) = textures
            .borrow_mut()
            .pixels(&texture)
            .map_err(|e| frostbite::Error(format!("{name}: {e}")))?;
        count(&pixels);
        Ok((name, texture, pixels))
    };
    let renderer = ZoneRenderer::new(gpu, scene, format, &mut load, &order, detail, far)
        .map_err(|e| e.to_string())?;
    // The zone's texture stage ends here: the sky's time is its own line.
    let split = {
        let t = textures.borrow();
        Split {
            found: found.get(),
            waited: t.waited,
            decoded: t.decoded,
            decoded_to: decoded_to.get(),
        }
    };
    let sky = skies(gpu, times, format, skies_wanted, load);
    Ok((renderer, sky, split))
}

/// Finds every texture `renderer` loads (the ground's detail and far maps, then the
/// scene's, then the sky's `sky`) and has `textures` read their chunks on a thread of
/// `scope` in that order, the scene's in the packs' order: the order to upload the
/// scene's textures in, by index.
fn plan_textures<'scope>(
    textures: &mut Textures<'scope>,
    scope: &'scope std::thread::Scope<'scope, '_>,
    scene: &Scene,
    far_maps: &[String],
    sky: &[[u8; 16]],
    ring: Option<Arc<Ring>>,
) -> Vec<usize> {
    let mut assets = Vec::new();
    for d in &scene.detail {
        assets.push(Asset::Name(&d.texture));
        assets.extend(d.normal.as_deref().map(Asset::Name));
    }
    assets.extend(far_maps.iter().map(|n| Asset::Name(n)));
    let ground = assets.len();
    assets.extend(scene.textures.iter().map(Asset::Partition));
    let own_end = assets.len();
    assets.extend(sky.iter().map(Asset::Partition));
    let chunks = textures.locate(&assets);
    let (zone, sky) = chunks.split_at(own_end);
    let (ground, own) = zone.split_at(ground);
    let order = pack_order(own);
    let queue = ground
        .iter()
        .chain(order.iter().map(|&i| &own[i]))
        .chain(sky);
    textures.read_ahead(scope, queue.flatten().copied(), ring);
    order
}

/// The indices of `chunks` in the packs' order, those not found last.
pub(crate) fn pack_order(chunks: &[Option<frostbite::Location>]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..chunks.len()).collect();
    order.sort_by_key(|&i| (chunks[i].is_none(), chunks[i]));
    order
}

/// What has been read from the store since `then`, a [`frostbite::cas::read_so_far`].
fn read_since(then: (u64, u64)) -> String {
    frostbite::cas::flush_trace();
    let now = frostbite::cas::read_so_far();
    disk_line(now.0 - then.0, now.1 - then.1)
}

fn disk_line(bytes: u64, reads: u64) -> String {
    format!(
        "{:.1} MiB read from the store in {reads} reads",
        bytes as f64 / f64::from(1 << 20)
    )
}

/// The placements and meshes of the zone `name` and of the zones up to `rings` borders
/// away ([`zones_around`]), ready to upload; prints what it read and what it could not.
/// A zone around it that fails to walk is left out; only `name` itself must. `props`
/// names a partition whose blueprint's placements are drawn too (a race's checkpoints).
/// Of a race's `props` ([`frostbite::race::partition`]), those there. Given a `streamer`, each
/// instance is drawn with its zone there ([`crate::streaming::owners`]). With the scene,
/// the ground layers' detail, for the zones that stream in after it.
///
/// The disk and the processor take turns: the ground's layers, mostly decoding and
/// independent of the zone, are worked out on a thread from the start, and the ground
/// tiles are read on another once the zone's extent is known and its meshes are read,
/// each walked as it comes ([`walk_ground`]), while the meshes are built from memory
/// ([`build`], on threads of their own).
fn load(
    store: &Store,
    name: &str,
    rings: usize,
    props: Option<&str>,
    streamer: Option<&Streamer>,
) -> frostbite::Result<(Scene, BTreeMap<u16, scene::Detail>)> {
    let start = Instant::now();
    let disk = frostbite::cas::read_so_far();
    std::thread::scope(|s| {
        let layers = s.spawn(|| timed(|| layers::textures(store)));
        let mut parts = Parts::new();
        let mut level = Level::new(store, SUPERBUNDLE)?;
        let zones = zones_around(&mut level, name, rings);
        let name = zones[0].as_str();
        // The zones and every drivable-surface zone, whose roads near them are added.
        let mut walked = zones.clone();
        walked.extend(level.drivable_zones());
        let partitions_read = level.prefetch(&walked);
        let mut zone = level.zone(name)?;
        let short = |z: &'_ str| z.strip_prefix(ART_ZONE).unwrap_or(z).to_owned();
        let mut drawn = vec![short(name)];
        // The zone of each placement the zones' bundles make, by its number in the streamer.
        let number = |z: &str| {
            let at = streamer.and_then(|s| s.zones.iter().position(|n| n == z));
            at.map_or(0, |at| at as u32)
        };
        let mut bundles = vec![number(name); zone.placements.len()];
        let mut lit = vec![number(name); zone.lights.len()];
        for other in &zones[1..] {
            match level.zone(other) {
                // All of it: the placements' origins are finite, each zone's own.
                Ok(z) => {
                    add_within(&mut zone, &z, [f32::MIN; 2], [f32::MAX; 2]);
                    bundles.resize(zone.placements.len(), number(other));
                    lit.resize(zone.lights.len(), number(other));
                    drawn.push(short(other));
                }
                Err(e) => eprintln!("  zone {other} left out: {e}"),
            }
        }
        let roads = level.add_drivable_surfaces(&mut zone, ROAD_MARGIN)?;
        // A race's props, and the shore's waves the sea's layer places, where the zones are.
        let placed = [props, Some(frostbite::water::WORLD_WATER)];
        if let Some((lo, hi)) = xz_bounds(&zone) {
            for name in placed.into_iter().flatten() {
                match level.prefab(name) {
                    Ok(z) => {
                        let n = add_within(&mut zone, &z, lo, hi);
                        eprintln!("  {name}: {n} placements");
                    }
                    Err(e) => eprintln!("  {name} left out: {e}"),
                }
            }
        }
        drop(level);
        eprintln!("  zones: {}", drawn.join(" "));
        parts.done(&format!("walk ({partitions_read} partitions)"));
        let mut meshes = Meshes::new(store)?;
        let partitions: Vec<[u8; 16]> = zone.meshes.iter().map(|m| m.partition).collect();
        meshes.prefetch(&partitions);
        parts.done("meshes read");
        let bounds = xz_bounds(&zone);
        // In a drive the zones round the start go as the car leaves them: all of the
        // far ground; in a view, what lies past the near ground.
        let near = bounds.filter(|_| streamer.is_none());
        let far = s.spawn(move || timed(|| far_ground(store, near)));
        let ground = s.spawn(move || {
            let walked = bounds.map(|(lo, hi)| walk_ground(store, lo, hi, layers));
            let (detail, ground, times) = match walked {
                Some((detail, ground, times)) => (detail, Some(ground), times),
                None => (Default::default(), None, GroundTimes::default()),
            };
            (detail, ground, times)
        });
        let shared = scene::ShaderTextures::of(store);
        let mut scene = build(store, &zone, &mut meshes, shared, decode_workers());
        drop(meshes);
        // Every profile, not only these lights': the zones streamed in later use them.
        scene.profiles = frostbite::lights::profiles(store);
        parts.done("meshes built");
        let (detail, ground, times) = joined(ground).unwrap_or_else(|e| {
            (
                Default::default(),
                Some(Err(frostbite::Error(e))),
                GroundTimes::default(),
            )
        });
        parts.done("waiting for the ground");
        match ground {
            Some(Ok(g)) => {
                eprintln!(
                    "  ground: {} tiles, {} triangles, detail layers {:?}",
                    g.tiles,
                    g.indices.len() / 3,
                    g.detail
                );
                for (tile, why) in &g.failed {
                    eprintln!("  ground tile {tile}: {why}");
                }
                let slots = g
                    .detail
                    .iter()
                    .filter_map(|l| detail.get(l).cloned())
                    .collect();
                scene::add_ground(&mut scene, &g, slots);
            }
            Some(Err(e)) => eprintln!("  ground not drawn: {e}"),
            None => {}
        }
        if let Some(s) = streamer {
            scene.zones = crate::streaming::owners(&scene, &zone, &bundles, &s.outlines);
            let home: Vec<u32> = zones.iter().map(|z| number(z)).collect();
            scene.light_zones = crate::streaming::light_owners(&zone, &lit, &home, &s.outlines);
        }
        // After the zones' owners: no zone owns it, so a drive never drops it.
        match joined(far) {
            Ok((Ok(g), took)) => {
                eprintln!(
                    "  far ground: {} tiles, {} triangles, in {:.1} s",
                    g.tiles,
                    g.indices.len() / 3,
                    took.as_secs_f64()
                );
                for (tile, why) in &g.failed {
                    eprintln!("  far ground tile {tile}: {why}");
                }
                scene::add_far_ground(&mut scene, &g);
            }
            Ok((Err(e), _)) => eprintln!("  far ground not drawn: {e}"),
            Err(e) => eprintln!("  far ground not drawn: {e}"),
        }
        parts.done("far ground");
        eprintln!(
            "{name}: {} placements ({roads} of them drivable surfaces) of {} meshes; {} vertices, {} triangles, {} draws; read in {:.1} s; {}",
            zone.placements.len(),
            zone.meshes.len(),
            scene.positions.len(),
            scene.triangles(),
            scene.draws.len(),
            start.elapsed().as_secs_f64(),
            read_since(disk)
        );
        eprintln!(
            "  read stage: {}; on threads, ground layers {:.1} s, ground tiles read {:.1} s, walked {:.1} s after",
            parts.done.join(", "),
            times.layers.as_secs_f64(),
            times.read.as_secs_f64(),
            times.walk.as_secs_f64()
        );
        for (mesh, why) in &scene.failed {
            eprintln!("  not drawn: {mesh}: {why}");
        }
        if !scene.failed.is_empty() {
            eprintln!(
                "  {} meshes not drawn, {} placements left out",
                scene.failed.len(),
                scene.placements_left_out
            );
        }
        Ok((scene, detail))
    })
}

/// The art zone `name` and the zones up to `rings` borders away, nearest first, from
/// the art zones' streamer; `name` alone when it has none (a drivable-surface zone,
/// say) or can't be read, which is printed.
fn zones_around(level: &mut Level, name: &str, rings: usize) -> Vec<String> {
    if rings == 0 {
        return vec![name.to_owned()];
    }
    match level.streamer(WORLD_ART, ART_ZONE) {
        Ok(s) => match s.around(name, rings) {
            Some(zones) => zones.into_iter().map(String::from).collect(),
            None => {
                eprintln!("  {name} is not one of the art zones' streamer: drawn alone");
                vec![name.to_owned()]
            }
        },
        Err(e) => {
            eprintln!("  the zones around {name} not found ({e}): drawn alone");
            vec![name.to_owned()]
        }
    }
}

/// The scene of `zone`'s meshes: each planned here from `meshes` ([`scene::plan`]),
/// decompressed and decoded on `workers` threads in that order
/// ([`scene::decode`]), and added to the scene here as each is done, in order. A mesh
/// left undecoded by a panicking thread is listed as not drawn.
pub(crate) fn build(
    store: &Store,
    zone: &Zone,
    meshes: &mut Meshes,
    shared: scene::ShaderTextures,
    workers: usize,
) -> Scene {
    let order = scene::drawn_meshes(zone);
    let plans: Vec<Mutex<Option<_>>> = order
        .iter()
        .map(|&m| Mutex::new(Some(scene::plan(meshes, &zone.meshes[m]))))
        .collect();
    let (plans, next) = (&plans, &AtomicUsize::new(0));
    let (done, models) = mpsc::channel();
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..workers.max(1))
            .map(|_| {
                let done = done.clone();
                s.spawn(move || {
                    let mut entries = store.entries();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(plan) = plans.get(i) else { break };
                        let plan = plan.lock().ok().and_then(|mut p| p.take());
                        let model = match (plan, &mut entries) {
                            (Some(Ok(plan)), Ok(entries)) => {
                                scene::decode(plan, entries, store, shared)
                            }
                            (Some(Err(e)), _) => Err(e),
                            (_, Err(e)) => Err(e.clone()),
                            (None, _) => Err(frostbite::Error("decoded twice".into())),
                        };
                        if done.send((i, model)).is_err() {
                            break;
                        }
                    }
                })
            })
            .collect();
        drop(done);
        // The models that came ahead of the one the scene is waiting for, by index.
        let mut ahead = HashMap::new();
        let mut n = 0;
        let scene = scene::build(zone, |mesh| {
            let i = n;
            n += 1;
            if order.get(i).map(|&m| &zone.meshes[m]) != Some(mesh) {
                return Err(frostbite::Error("loaded out of order".into()));
            }
            loop {
                if let Some(model) = ahead.remove(&i) {
                    return model;
                }
                match models.recv() {
                    Ok((at, model)) => _ = ahead.insert(at, model),
                    Err(_) => return Err(frostbite::Error("a mesh thread panicked".into())),
                }
            }
        });
        for worker in workers {
            if let Err(e) = joined(worker) {
                eprintln!("  {e}");
            }
        }
        scene
    })
}

/// How long the ground's parts took, on their threads.
#[derive(Default)]
struct GroundTimes {
    /// Working out the detail layers ([`layers::textures`]).
    layers: Duration,
    /// Reading the tiles' chunks, from when the zone's extent was known.
    read: Duration,
    /// Walking the tiles after the last chunk was read.
    walk: Duration,
}

/// The layers' textures, as [`load`] works them out on their own thread.
type LayersThread<'scope> = std::thread::ScopedJoinHandle<
    'scope,
    (
        frostbite::Result<BTreeMap<u16, Vec<layers::Texture>>>,
        Duration,
    ),
>;

/// The ground's detail layers, from their thread; none (and why, printed) when they
/// could not be worked out.
fn detail_of(layers: LayersThread<'_>) -> (BTreeMap<u16, scene::Detail>, Duration) {
    let (textures, took) =
        joined(layers).unwrap_or_else(|e| (Err(frostbite::Error(e)), Duration::ZERO));
    match textures {
        Ok(textures) => (scene::ground_detail(&textures), took),
        Err(e) => {
            eprintln!("  ground drawn without detail: {e}");
            (BTreeMap::new(), took)
        }
    }
}

/// The land past the near ground ([`terrain::far_ground`]): all of it, or with the
/// tiles inside `near` (the zone's extent, with [`GROUND_MARGIN`] around it as
/// [`walk_ground`] takes it) left out.
fn far_ground(store: &Store, near: Option<([f32; 2], [f32; 2])>) -> frostbite::Result<Ground> {
    let tree = Tree::read(store)?;
    let near = near.map(|(lo, hi)| (lo.map(|v| v - GROUND_MARGIN), hi.map(|v| v + GROUND_MARGIN)));
    let skip = |min: [f32; 2], size: f32| {
        near.is_some_and(|(lo, hi)| (0..2).all(|k| min[k] >= lo[k] && min[k] + size <= hi[k]))
    };
    let mut chunks = Chunks::new(store)?;
    chunks.prefetch(&terrain::far_chunks(&tree, &skip));
    Ok(terrain::far_ground(&tree, &skip, |id| chunks.read(id)))
}

/// The ground under `lo`..`hi` and [`GROUND_MARGIN`] around it, with the detail layers
/// from the thread `layers`.
///
/// The tiles' chunks are read on a thread of their own in the packs' order, and each is
/// walked here as it comes ([`GroundWalk`]): the walk weights the vertices by the
/// layers, so its leaves wait for those, usually done first. Without the layers'
/// detail the ground is still drawn; without the ground, the zone.
fn walk_ground<'scope>(
    store: &Store,
    lo: [f32; 2],
    hi: [f32; 2],
    layers: LayersThread<'scope>,
) -> (
    BTreeMap<u16, scene::Detail>,
    frostbite::Result<Ground>,
    GroundTimes,
) {
    let start = Instant::now();
    let mut times = GroundTimes::default();
    let mut layers = Some(layers);
    let mut detail = None;
    let walked = (|| -> frostbite::Result<Ground> {
        let tree = Tree::read(store)?;
        let mut entries = store.entries()?;
        let (lo, hi) = (lo.map(|v| v - GROUND_MARGIN), hi.map(|v| v + GROUND_MARGIN));
        let mut walk = GroundWalk::new(&tree, lo, hi, GROUND_SPACING);
        let ids = walk.chunks();
        let (tx, rx) = mpsc::channel();
        std::thread::scope(|s| {
            let reading = s.spawn(move || {
                // Failing here, the walk reads its chunks itself and reports why.
                if let Ok(mut reader) = Chunks::new(store) {
                    reader.stream(&ids, |id, at, frame| {
                        tx.send((id, at, frame.to_vec())).is_ok()
                    });
                }
                start.elapsed()
            });
            // Takes the layers once their thread is done, or at once (`wait`); whether
            // they have been taken.
            let mut take = |walk: &mut GroundWalk, wait: bool| {
                if let Some(thread) = layers.take_if(|t| wait || t.is_finished()) {
                    let (d, took) = detail_of(thread);
                    times.layers = took;
                    walk.detail(&d.keys().copied().collect::<Vec<u16>>());
                    detail = Some(d);
                }
                layers.is_none()
            };
            loop {
                // Waits a little at a time while the layers may still finish.
                let next = match take(&mut walk, false) {
                    false => rx.recv_timeout(Duration::from_millis(5)),
                    true => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
                };
                match next {
                    Ok((id, at, frame)) => walk.chunk(&id, entries.read_stored(at, Some(&frame))),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            let read_end = Instant::now();
            take(&mut walk, true);
            match joined(reading) {
                Ok(took) => times.read = took,
                Err(e) => eprintln!("  ground tiles: {e}"),
            }
            // Those not handed over (none, unless their read failed) are read now,
            // and report why.
            let mut reader = None;
            let ground = walk.finish(|id| {
                let reader = match &mut reader {
                    Some(r) => r,
                    None => reader.insert(Chunks::new(store)?),
                };
                reader.read(id)
            });
            times.walk = read_end.elapsed();
            Ok(ground)
        })
    })();
    // The layers are still wanted when the ground could not be walked.
    let detail = match (detail, layers) {
        (Some(d), _) => d,
        (None, Some(thread)) => {
            let (d, took) = detail_of(thread);
            times.layers = took;
            d
        }
        (None, None) => BTreeMap::new(),
    };
    (detail, walked, times)
}

/// What `f` returns, and how long it took.
fn timed<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    (f(), start.elapsed())
}

/// A scoped thread's result; an error if it panicked, so a bug there costs what it
/// computes, not the load.
fn joined<T>(thread: std::thread::ScopedJoinHandle<T>) -> Result<T, String> {
    thread
        .join()
        .map_err(|_| "a loading thread panicked".to_owned())
}

/// How long each part of the read stage's own thread took, in order.
struct Parts {
    done: Vec<String>,
    since: Instant,
}

impl Parts {
    fn new() -> Self {
        Self {
            done: Vec::new(),
            since: Instant::now(),
        }
    }

    /// Ends the part `what`, which began where the last one ended.
    fn done(&mut self, what: &str) {
        let now = Instant::now();
        let took = (now - self.since).as_secs_f64();
        self.done.push(format!("{what} {took:.1} s"));
        self.since = now;
    }
}

/// Draws the overview of the zone once, without a window, and writes it as a PNG.
fn shot(
    o: &Options,
    store: &Store,
    scene: &Scene,
    driving: Option<&Driving>,
    garage: Option<&crate::garage::Garage>,
    times: &Times,
    png: &Path,
) -> Result<String, String> {
    let gpu = Gpu::new_headless().map_err(|e| e.to_string())?;
    let wanted = Times::wanted(o, false);
    let renderer = renderer(&gpu, store, scene, Target::COLOR_FORMAT, times, wanted)?;
    let mut target = Target::new(&gpu, o.size.0, o.size.1).map_err(|e| e.to_string())?;
    let camera = start_camera(o, scene, driving, o.size);
    let extent = target.color.extent;
    let mut now = times.at(o.clock, 0.0);
    let overlay = overlay(driving, garage, extent);
    // Two seconds of the car's particles, as it stands, before the shot.
    let mut weather = world(o, store, false);
    let light = particle_light(&now.light);
    for _ in 0..120 {
        weather.tick(1.0 / 60.0, driving, drive::Blows::default(), light);
    }
    now.light.wet = weather.weather.water;
    // With no car, the solid round the camera is gathered for the shot alone, so its
    // rain stops on the roofs there too.
    let own = (driving.is_none() && weather.weather.amount > 0.0).then(|| {
        let [x, _, z] = camera.origin;
        drive::Surface::new(scene, [x, z], 16.0)
    });
    let surface = driving.map(|d| &*d.surface).or(own.as_ref());
    let particles = weather.draw(camera.origin, light, surface);
    let pixels = renderer
        .render(
            &mut target,
            &camera,
            &now,
            &overlay,
            particles,
            &Moves::default(),
        )
        .map_err(|e| e.to_string())?;
    write_png(png, o.size, &pixels)?;
    Ok(format!(
        "{} written ({}x{}, {}, {}, camera at {:.1?} yaw {:.1} pitch {:.1})\n",
        png.display(),
        o.size.0,
        o.size.1,
        gpu.name,
        now.label,
        camera.origin,
        camera.yaw,
        camera.pitch
    ))
}

pub(crate) fn write_png(
    path: &Path,
    (width, height): (u32, u32),
    rgba: &[u8],
) -> Result<(), String> {
    let error = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = std::fs::File::create(path).map_err(|e| error(&e))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| error(&e))?;
    writer.write_image_data(rgba).map_err(|e| error(&e))?;
    writer.finish().map_err(|e| error(&e))
}

#[allow(clippy::too_many_arguments)]
fn window(
    o: &Options,
    name: &str,
    store: &Arc<Store>,
    scene: Scene,
    driving: Option<Driving>,
    garage: Option<crate::garage::Garage>,
    times: &Times,
    path: Option<&CameraPath>,
    started: Instant,
) -> Result<String, String> {
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    let mut app = App {
        title: format!("nfsh: {name}"),
        options: o,
        store,
        scene,
        driving,
        garage,
        times,
        clock: o.clock,
        day_seconds: 0.0,
        view: None,
        error: None,
        frames: 0,
        total: Duration::ZERO,
        path,
        first_frame: None,
        path_ms: Vec::new(),
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    if let Some(e) = app.error {
        return Err(e);
    }
    if path.is_some() {
        let first = app
            .first_frame
            .ok_or("the window closed before a frame was drawn")?;
        let stats = Stats::of(&app.path_ms).ok_or("the window closed before the path was timed")?;
        let present = if o.vsync { "vsync" } else { "no vsync" };
        let time = times.at(o.clock, 0.0).label;
        return Ok(format!(
            "{}{} (window, {present}, {time})\n",
            load_line(started, first.0),
            stats.line(),
        ));
    }
    let average = app.total.as_secs_f64() * 1000.0 / app.frames.max(1) as f64;
    Ok(format!(
        "{} frames, {average:.2} ms on average\n",
        app.frames
    ))
}

struct App<'a> {
    title: String,
    options: &'a Options,
    store: &'a Arc<Store>,
    /// The scene, its vertices and indices freed once uploaded ([`scene::shed_geometry`]).
    scene: Scene,
    /// The car to drive, until the window opens and its view takes it.
    driving: Option<Driving>,
    /// The garage's list, when it is shown: the arrows pick rows rather than fly.
    garage: Option<crate::garage::Garage>,
    times: &'a Times,
    /// The time of day, advanced each frame when the clock runs.
    clock: Clock,
    /// Real seconds since the window opened: how far into Heat's day it is.
    day_seconds: f64,
    view: Option<View>,
    error: Option<String>,
    /// Frames presented and the time between them, for the summary at the end.
    frames: u64,
    total: Duration,
    /// The path the camera flies, when there is one; when its first frame was
    /// presented and when it began; and the time of every frame after it, in ms.
    path: Option<&'a CameraPath>,
    first_frame: Option<(Instant, Instant)>,
    path_ms: Vec<f64>,
}

/// The open window and what draws into it. Fields drop in order: the GPU's users
/// before the window they present to.
struct View {
    renderer: Drawn,
    frames: FrameLoop,
    swapchain: Swapchain,
    window: Window,
    camera: Camera,
    keys: Keys,
    /// The car the keys drive, the camera following it; none to fly.
    driving: Option<Driving>,
    /// The gamepads, when driving and the system has them.
    pads: Option<Pads>,
    /// The driven car's engine on the sound output, when driving and there is one.
    speaker: Option<Speaker>,
    /// The weather and the particles.
    world: World,
    /// The fog in the weather's rain look.
    rain_fog: RainFog,
    last_frame: Instant,
    /// Frame times and GPU times since the title was last updated.
    shown: (Instant, Vec<f64>, Vec<f32>),
}

/// The driven car's exhaust customisation, 0 to 1 each in `Exhaust::NAMES`' order: the
/// career's for it, or Heat's stock where it keeps none (or there is no career).
fn exhaust(store: &Store, d: &Driving) -> [f32; 4] {
    let kept = (d.career.as_ref()).and_then(|c| c.exhaust_of_model(&d.name));
    exhaust_of(store, kept)
}

/// The exhaust customisation `kept` in a career, else Heat's stock, as [`exhaust`] gives it.
pub(crate) fn exhaust_of(store: &Store, kept: Option<crate::career::Exhaust>) -> [f32; 4] {
    if let Some(e) = kept {
        return std::array::from_fn(|k| e.value(k));
    }
    frostbite::engine_patch::exhaust_stock(store)
        .inspect_err(|e| eprintln!("  exhaust customisation: {e}; stock is 0"))
        .unwrap_or_default()
        .map(|v| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        })
}

/// The engine of `sound` between its idle and top `rpm`, at its `exhaust` customisation
/// ([`exhaust`]), for an output of `rate` samples a second: started.
fn engine(
    sound: frostbite::audio::EngineSound,
    rpm: (f32, f32),
    exhaust: [f32; 4],
    rate: u32,
) -> Engine {
    let [overrun, timbre, tone, resonance] = exhaust;
    let mut engine = Engine::new(sound, rpm.0, rpm.1, rate);
    engine.set_overrun(overrun);
    engine.set_custom(timbre, tone, resonance);
    engine.start();
    engine
}

/// The driven car's engine on the default sound output; none, and why said, where it
/// can't be read or there is no output: the car still drives.
fn speaker(store: &Arc<Store>, d: &Driving) -> Option<Speaker> {
    let reading = Instant::now();
    let [overrun, timbre, tone, resonance] = exhaust(store, d);
    // A car without its own engine sound plays the GT-R's.
    let sound = frostbite::audio::EngineSound::read(store, &d.name, timbre)
        .or_else(|e| {
            eprintln!("  engine sound of {}: {e}; the GT-R's instead", d.name);
            frostbite::audio::EngineSound::read(store, frostbite::vehicle::DEFAULT_CAR, timbre)
        })
        .inspect_err(|e| eprintln!("  engine sound: {e}"))
        .ok()?;
    let (layers, idle) = (sound.layers.len(), sound.idle.len());
    // The skids and blows are extra: without them the engine still plays.
    let effects = frostbite::audio::CarEffects::read(store)
        .inspect_err(|e| eprintln!("  skid, blow, wind and scrape sounds: {e}"))
        .ok();
    // The rain too: without it the rest still plays.
    let rain = frostbite::rain_sound::RainSound::read(store)
        .inspect_err(|e| eprintln!("  rain sound: {e}"))
        .ok();
    let rain_loops = rain.as_ref().map_or(0, |r| r.bed.len() + r.hits.len());
    let blows = effects.as_ref().map_or(0, |e| {
        e.car_impacts.len() + e.wall_slow.len() + e.wall_fast.len()
    });
    // The sirens only when cops are about; without them the rest still plays.
    let siren = (d.cops.is_some())
        .then(|| {
            frostbite::siren::Siren::read(store)
                .inspect_err(|e| eprintln!("  siren: {e}"))
                .ok()
        })
        .flatten();
    let sirens = siren.as_ref().map_or(0, |s| s.patch.modes);
    // The helicopter's sound only when a pursuit may send it.
    let heli = (d.cops.as_ref())
        .is_some_and(|c| c.helicopter.is_some())
        .then(|| {
            frostbite::heli_sound::HeliSound::read(store)
                .inspect_err(|e| eprintln!("  helicopter sound: {e}"))
                .ok()
        })
        .flatten();
    let rotors = heli.as_ref().map_or(0, |h| h.waves.len());
    // The cops' radio only in a pursuit; the roadblocks' lines only with roadblocks.
    let lines = (d.cops.as_ref())
        .map(|c| crate::radio::events(c.roadblocks.is_some()))
        .and_then(|events| {
            frostbite::cop_radio::Radio::read(store, &events)
                .inspect_err(|e| eprintln!("  cops' radio: {e}"))
                .ok()
        });
    let radio_lines: usize = lines
        .as_ref()
        .map_or(0, |l| l.banks.values().map(|b| b.len()).sum());
    let read = reading.elapsed().as_secs_f64();
    let (idle_rpm, max_rpm) = (d.handling.powertrain.idle, d.handling.powertrain.max_rpm);
    let s = Speaker::open(move |rate| {
        let effects = effects.map(|e| Effects::new(e, rate));
        let rain = rain.map(|r| crate::rain::Rain::new(r, rate));
        let sirens = siren.map(|s| Sirens::new(s, rate));
        let rotor = heli.map(|h| Rotor::new(h, rate));
        let radio = lines.map(|l| crate::radio::Radio::new(l, rate));
        let music = crate::music::start(Arc::clone(store), rate);
        let exhaust = [overrun, timbre, tone, resonance];
        let engine = engine(sound, (idle_rpm, max_rpm), exhaust, rate);
        (engine, effects, rain, sirens, rotor, radio, Some(music))
    })
    .inspect_err(|e| eprintln!("  engine sound off: {e}"))
    .ok()?;
    eprintln!(
        "  engine sound: {layers} layers, {idle} idle recordings, {blows} blows, \
         {rain_loops} rain loops, {sirens} siren modes, {rotors} helicopter loops, {radio_lines} radio lines, \
         read in {read:.2} s"
    );
    Some(s)
}

/// The gamepads, through gilrs: the one last touched drives, alongside the keys.
struct Pads {
    gilrs: gilrs::Gilrs,
    active: Option<gilrs::GamepadId>,
    /// Whether South is held to fire the nitrous: pressed on the road with nothing
    /// offered there ([`south`]).
    fires: bool,
}

/// What South (A, cross) pressed on the road does: enters what is `offered` there, else
/// fires the nitrous (`fires`) until it is let go.
fn south(offered: bool, fires: &mut bool) -> Option<Act> {
    *fires = !offered;
    offered.then_some(Act::Enter)
}

impl Pads {
    /// The garage's moves pressed on any gamepad since the last call: the d-pad, South
    /// (A, cross) for Enter, West (X, square) for the next exhaust setting, the right shoulder
    /// (RB, R1) for the car's parts and, in a
    /// safehouse's, North (Y, triangle) for day or night and East (B, circle) to drive on.
    fn menu(&mut self) -> Vec<Pick> {
        self.fires = false;
        let mut picks = Vec::new();
        while let Some(event) = self.gilrs.next_event() {
            self.active = Some(event.id);
            if let gilrs::EventType::ButtonPressed(button, _) = event.event {
                picks.extend(match button {
                    gilrs::Button::DPadUp => Some(Pick::Up),
                    gilrs::Button::DPadDown => Some(Pick::Down),
                    gilrs::Button::DPadLeft => Some(Pick::Less),
                    gilrs::Button::DPadRight => Some(Pick::More),
                    gilrs::Button::South => Some(Pick::Enter),
                    gilrs::Button::West => Some(Pick::Setting),
                    gilrs::Button::North => Some(Pick::Time),
                    gilrs::Button::East => Some(Pick::Leave),
                    gilrs::Button::Start => Some(Pick::Pause),
                    gilrs::Button::RightTrigger => Some(Pick::Parts),
                    _ => None,
                });
            }
        }
        picks
    }

    /// The full map's buttons pressed since the last call (South sets the waypoint,
    /// West clears it, East, North or Start closes the map) and where the left stick
    /// and the d-pad point (east, north).
    fn map(&mut self) -> (Vec<crate::map::Do>, [f32; 2]) {
        use crate::map::Do;
        self.fires = false;
        let mut acts = Vec::new();
        while let Some(event) = self.gilrs.next_event() {
            self.active = Some(event.id);
            if let gilrs::EventType::ButtonPressed(button, _) = event.event {
                acts.extend(match button {
                    gilrs::Button::South => Some(Do::Set),
                    gilrs::Button::West => Some(Do::Clear),
                    gilrs::Button::East | gilrs::Button::North | gilrs::Button::Start => {
                        Some(Do::Close)
                    }
                    _ => None,
                });
            }
        }
        let pad = (self.active)
            .and_then(|id| self.gilrs.connected_gamepad(id))
            .or_else(|| self.gilrs.gamepads().next().map(|(_, g)| g));
        let Some(pad) = pad else {
            return (acts, [0.0; 2]);
        };
        let held = |b| pad.is_pressed(b) as i8 as f32;
        // The stick's dead zone: a resting stick doesn't drift the cursor.
        let stick = |a| Some(pad.value(a)).filter(|v| v.abs() > 0.2).unwrap_or(0.0);
        let way = [
            stick(gilrs::Axis::LeftStickX) + held(gilrs::Button::DPadRight)
                - held(gilrs::Button::DPadLeft),
            stick(gilrs::Axis::LeftStickY) + held(gilrs::Button::DPadUp)
                - held(gilrs::Button::DPadDown),
        ];
        (acts, way)
    }

    /// None where the system offers no gamepads (no udev, say): the keys still drive.
    fn new() -> Option<Self> {
        match gilrs::Gilrs::new() {
            Ok(gilrs) => {
                for (_, g) in gilrs.gamepads() {
                    eprintln!("  gamepad: {}", g.name());
                }
                Some(Pads {
                    gilrs,
                    active: None,
                    fires: false,
                })
            }
            Err(e) => {
                eprintln!("  no gamepads: {e}");
                None
            }
        }
    }

    /// What the active gamepad holds now, after taking its events, and what was pressed
    /// to enter what is `offered` (South: A, cross; else it fires the nitrous), leave a race
    /// (Select), pause (Start) or open the map (North: Y, triangle); nothing held when none
    /// is connected.
    fn input(&mut self, offered: bool) -> (Input, Option<Act>) {
        let mut act = None;
        while let Some(event) = self.gilrs.next_event() {
            if let gilrs::EventType::Connected = event.event {
                eprintln!("  gamepad: {}", self.gilrs.gamepad(event.id).name());
            }
            match event.event {
                gilrs::EventType::ButtonPressed(gilrs::Button::South, _) => {
                    act = south(offered, &mut self.fires).or(act);
                }
                gilrs::EventType::ButtonReleased(gilrs::Button::South, _)
                | gilrs::EventType::Disconnected => self.fires = false,
                gilrs::EventType::ButtonPressed(gilrs::Button::Select, _) => act = Some(Act::Leave),
                gilrs::EventType::ButtonPressed(gilrs::Button::Start, _) => act = Some(Act::Pause),
                gilrs::EventType::ButtonPressed(gilrs::Button::North, _) => act = Some(Act::Map),
                _ => {}
            }
            self.active = Some(event.id);
        }
        let pad = self
            .active
            .and_then(|id| self.gilrs.connected_gamepad(id))
            .or_else(|| self.gilrs.gamepads().next().map(|(_, g)| g));
        let Some(pad) = pad else {
            return (Input::default(), act);
        };
        let trigger = |b| pad.button_data(b).map_or(0.0, |d| d.value());
        let mut held = drive::pad(
            pad.value(gilrs::Axis::LeftStickX),
            trigger(gilrs::Button::RightTrigger2),
            trigger(gilrs::Button::LeftTrigger2),
        );
        held.nitrous = self.fires;
        (held, act)
    }
}

/// What a drive does with its races and safehouses, from the keys or a gamepad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    /// Enters the race offered, else the safehouse.
    Enter,
    /// Leaves the race driven.
    Leave,
    /// Opens the pause menu.
    Pause,
    /// Opens the full map.
    Map,
}

impl Act {
    fn on(self, d: &mut Driving) {
        match self {
            Act::Enter if d.offered().is_some() => d.start_race(),
            Act::Enter => d.enter_safehouse(),
            Act::Leave => d.leave_race(),
            Act::Pause => d.pause(),
            // The frame's size matters only to a waypoint's pick.
            Act::Map => d.map_act(crate::map::Do::Toggle, 0.0, 0.0),
        }
    }
}

/// A move in the garage's list, from the keys or a gamepad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    Up,
    Down,
    Enter,
    /// The next exhaust setting, and a step down or up of it.
    Setting,
    Less,
    More,
    /// The car's parts.
    Parts,
    /// A safehouse's: from day to night or back, and out of it; out of the parts first.
    Time,
    Leave,
    /// A gamepad's Start: in a menu, back.
    Pause,
}

/// Does `pick` in the garage; what Enter or a step did is said on stderr too.
fn garage_pick(g: &mut crate::garage::Garage, pick: Pick) {
    let said = match pick {
        Pick::Up => return g.select(-1),
        Pick::Down => return g.select(1),
        Pick::Setting => return g.next_setting(),
        Pick::Parts => g.parts(),
        Pick::Leave => {
            g.back();
            return;
        }
        Pick::Enter => g.enter(),
        Pick::Less => g.adjust(-1),
        Pick::More => g.adjust(1),
        Pick::Time | Pick::Pause => return,
    };
    if !said.is_empty() {
        eprintln!("garage: {}", said.to_lowercase());
    }
}

/// Does `pick` in the garage of the safehouse `d` is in: day or night is `clock`'s.
fn safehouse_pick(d: &mut Driving, clock: &mut Clock, pick: Pick) {
    let Some(g) = &mut d.garage else { return };
    match pick {
        Pick::Leave => {
            if !g.back() {
                d.leave_safehouse();
            }
        }
        Pick::Time => {
            *clock = other_time(*clock);
            g.said = if is_night(*clock) { "NIGHT" } else { "DAY" }.into();
        }
        _ => garage_pick(g, pick),
    }
}

/// Does `pick` in the menu over `d`, if one is open; true when it quits the game.
fn menu_pick(d: &mut Driving, pick: Pick) -> bool {
    let Some(m) = &mut d.menu else { return false };
    let choice = match pick {
        Pick::Up | Pick::Down => {
            m.select(if pick == Pick::Up { -1 } else { 1 });
            return false;
        }
        Pick::Enter => m.chosen(),
        Pick::Leave | Pick::Pause => match m.back() {
            Some(c) => c,
            None => return false,
        },
        Pick::Setting | Pick::Parts | Pick::Less | Pick::More | Pick::Time => return false,
    };
    d.choose(choice)
}

/// Where the clock is put from `clock`: to night by day, to day by night.
fn other_time(clock: Clock) -> Clock {
    let day = (6.5..19.5).contains(&clock.hours);
    Clock::new(if day { DAY_NIGHT.1 } else { DAY_NIGHT.0 })
}

impl App<'_> {
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<View, String> {
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title(&self.title)
                    .with_inner_size(PhysicalSize::new(SIZE.0, SIZE.1)),
            )
            .map_err(|e| e.to_string())?;
        let (gpu, surface) = Gpu::new_for_window(
            window.display_handle().map_err(|e| e.to_string())?.as_raw(),
            window.window_handle().map_err(|e| e.to_string())?.as_raw(),
        )
        .map_err(|e| e.to_string())?;
        let size = window.inner_size();
        let swapchain =
            Swapchain::new(&gpu, surface, (size.width, size.height), self.options.vsync)
                .map_err(|e| e.to_string())?;
        let wanted = Times::wanted(self.options, true);
        if self.scene.indices.is_empty() && !self.scene.draws.is_empty() {
            return Err("the window reopened after its scene was uploaded and freed".into());
        }
        let mut renderer = renderer(
            &gpu,
            self.store,
            &self.scene,
            swapchain.format,
            self.times,
            wanted,
        )?;
        if let Some(s) = self.driving.as_mut().and_then(|d| d.streaming.as_mut()) {
            s.draw_with(&mut renderer.zone, &self.scene)
                .unwrap_or_else(|e| eprintln!("  the zones that come not drawn: {e}"));
        }
        let freed = scene::shed_geometry(&mut self.scene);
        eprintln!(
            "  uploaded: {:.0} MiB of vertices and indices freed",
            freed as f64 / f64::from(1 << 20)
        );
        eprintln!(
            "{}: {:?}, {:?}, {}x{}",
            gpu.name,
            swapchain.format,
            swapchain.present_mode,
            swapchain.extent.width,
            swapchain.extent.height
        );
        let extent = swapchain.extent;
        let now = Instant::now();
        Ok(View {
            renderer,
            frames: FrameLoop::new(&gpu).map_err(|e| e.to_string())?,
            swapchain,
            camera: start_camera(
                self.options,
                &self.scene,
                self.driving.as_ref(),
                (extent.width, extent.height),
            ),
            window,
            keys: Keys::default(),
            pads: (self.driving.is_some() || self.garage.is_some())
                .then(Pads::new)
                .flatten(),
            speaker: self.driving.as_ref().and_then(|d| speaker(self.store, d)),
            world: world(self.options, self.store, true),
            rain_fog: RainFog::new(&self.scene.fogs),
            driving: self.driving.take(),
            last_frame: now,
            shown: (now, Vec::new(), Vec::new()),
        })
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, e: impl ToString) {
        self.error = Some(e.to_string());
        event_loop.exit();
    }
}

impl View {
    /// Moves the camera, draws and presents a frame lit as `lit`, and updates
    /// the title. Returns the time since the previous frame.
    /// With `path` (the path and when its first frame began), the camera is where the
    /// path is at this time instead of where the keys take it. `times` give the fog
    /// in the weather's rain look.
    fn frame(
        &mut self,
        title: &str,
        lit: &Now,
        path: Option<(&CameraPath, Instant)>,
        garage: Option<&crate::garage::Garage>,
        times: &Times,
    ) -> nfsh_render::Result<Duration> {
        frostbite::cas::trace_frame();
        let now = Instant::now();
        let dt = now - self.last_frame;
        self.last_frame = now;
        let light = particle_light(&lit.light);
        match path {
            Some((path, began)) => {
                let [x, y, z, yaw, pitch] = path.at((now - began).as_secs_f64());
                (self.camera.origin, self.camera.yaw, self.camera.pitch) = ([x, y, z], yaw, pitch);
            }
            // A stall (the window dragged, a breakpoint) must not fling the camera
            // away, nor the car.
            None => match &mut self.driving {
                Some(d) => {
                    let k = self.keys;
                    let mut input = Input::keys(k.forward, k.back, k.left, k.right);
                    input.nitrous = k.nitrous;
                    // In a garage or a menu they pick there, taken before the frame.
                    let picking = d.garage.is_some() || d.menu.is_some();
                    if d.map_open() {
                        let size = self.swapchain.extent;
                        let (w, h) = (size.width as f32, size.height as f32);
                        let axis = |plus: bool, minus: bool| plus as i8 as f32 - minus as i8 as f32;
                        let mut way = [axis(k.right, k.left), axis(k.forward, k.back)];
                        if let Some(pads) = self.pads.as_mut() {
                            let (acts, stick) = pads.map();
                            way = [way[0] + stick[0], way[1] + stick[1]];
                            for what in acts {
                                d.map_act(what, w, h);
                            }
                        }
                        if let Some(m) = &mut d.map {
                            m.steer(way, dt.as_secs_f32(), w, h);
                        }
                    }
                    let picking = picking || d.map_open();
                    if let Some(pads) = self.pads.as_mut().filter(|_| !picking) {
                        let (held, act) =
                            pads.input(d.offered().is_some() || d.safehouse().is_some());
                        input = input.with(held);
                        if let Some(act) = act {
                            act.on(d);
                        }
                    }
                    d.step(input, dt.as_secs_f32().min(0.1));
                    // The car's own blows throw sparks, before they are taken to be heard.
                    let own = d.car.blow;
                    let blow = d.take_blow();
                    // Taken every frame, heard or not.
                    let calls = (d.cops.as_mut())
                        .map(|c| c.take_calls())
                        .unwrap_or_default();
                    // Taken every frame too; heard where their recordings are read, and
                    // seen where their effects are.
                    let struck = d.fallen.take_struck();
                    self.world.throw(&struck, light);
                    let read = d.streaming.as_ref().and_then(|s| s.crashes.as_ref());
                    if let (Some(s), Some(read)) = (&self.speaker, read) {
                        for hit in &struck {
                            let Some(waves) = hit.crash.sound.and_then(|g| read.get(&g)) else {
                                continue;
                            };
                            let gain = crate::crash::gain(hit, d.car.position);
                            s.crash(crate::crash::Hit { waves, gain });
                        }
                    }
                    if let Some(s) = &self.speaker {
                        for call in calls {
                            s.radio(call);
                        }
                        s.set(d.car.rpm, input.throttle);
                        let braking = input.brake > input.throttle;
                        let speed = d.car.speed.hypot(d.car.slide);
                        s.effects(Skid::of(&d.car, &d.handling, braking), speed, blow);
                        if let Some(cops) = &mut d.cops {
                            s.sirens(cops.siren_cues(&d.car));
                            if let Some(h) = &cops.helicopter {
                                s.rotor(h.sound_cue(&d.car));
                            }
                        }
                    }
                    // The car picked in a safehouse, come: its engine.
                    if let (Some((sound, exhaust)), Some(s)) = (d.swap.sound.take(), &self.speaker)
                    {
                        let rpm = (d.handling.powertrain.idle, d.handling.powertrain.max_rpm);
                        s.engine(|rate| engine(sound, rpm, exhaust, rate));
                    }
                    // Moved every frame, still or not: a frame that isn't presented
                    // loses its moves.
                    d.move_in(&mut self.renderer.zone);
                    for (i, light) in d.lights() {
                        self.renderer.zone.move_light(i, &light);
                    }
                    let came = (d.streaming.as_mut())
                        .and_then(|s| s.draw(&mut self.renderer.zone))
                        .is_some();
                    d.fallen.draw(&mut self.renderer.zone, came);
                    d.chase(&mut self.camera);
                    let still = d.garage.is_some() || d.menu.is_some() || d.map_open();
                    let dt = if still { 0.0 } else { dt.as_secs_f32() };
                    self.world.tick(dt, Some(d), own, light);
                    if let Some(s) = &self.speaker {
                        s.rain(self.world.weather.amount);
                    }
                }
                None => fly::fly(&mut self.camera, self.keys, dt.as_secs_f32().min(0.1)),
            },
        }
        if self.driving.is_none() {
            self.world
                .tick(dt.as_secs_f32(), None, drive::Blows::default(), light);
        }
        let extent = self.swapchain.extent;
        if extent.width == 0 || extent.height == 0 {
            return Ok(dt);
        }
        (self.camera.width, self.camera.height) = (extent.width, extent.height);
        if let Some(fogs) = self.rain_fog.next(times, self.world.weather.look) {
            self.renderer.zone.set_fogs(fogs);
        }
        let moves = self.renderer.zone.take_moves();
        let overlay = overlay(self.driving.as_ref(), garage, extent);
        let surface = self.driving.as_ref().map(|d| &*d.surface);
        let particles = self.world.draw(self.camera.origin, light, surface);
        let (renderer, camera) = (&self.renderer, &self.camera);
        match self.frames.present(
            &self.swapchain,
            |cmd| {
                renderer.zone.upload_moves(cmd, &moves);
                renderer.zone.shadows(cmd, camera, &lit.light);
                renderer.upload_particles(cmd, particles);
            },
            |cmd, extent| renderer.zone.record(cmd, camera, extent, &lit.light),
            |cmd, extent, inputs| renderer.over(cmd, camera, extent, lit, &overlay, inputs),
        )? {
            Presented::Drawn { gpu_ms } => {
                self.shown.1.push(dt.as_secs_f64() * 1000.0);
                self.shown.2.extend(gpu_ms);
            }
            Presented::Resize => {
                // The frame's moves are lost: what fell is drawn so again.
                if let Some(d) = &mut self.driving {
                    d.fallen.again();
                }
                self.resize()?;
            }
        }
        if now - self.shown.0 >= TITLE_EVERY && !self.shown.1.is_empty() {
            self.window
                .set_title(&frame_title(title, &self.shown.1, &self.shown.2));
            self.shown = (now, Vec::new(), Vec::new());
        }
        Ok(dt)
    }

    fn resize(&mut self) -> nfsh_render::Result<()> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            // Minimised: nothing to draw until it comes back.
            self.swapchain.extent = Default::default();
            return Ok(());
        }
        self.frames.finish();
        self.swapchain.resize((size.width, size.height))
    }
}

/// The title with the frame rate, the mean frame time and the mean GPU time (when
/// the device has timestamps).
fn frame_title(title: &str, frame_ms: &[f64], gpu_ms: &[f32]) -> String {
    let mean = frame_ms.iter().sum::<f64>() / frame_ms.len().max(1) as f64;
    let gpu = match gpu_ms.len() {
        0 => String::new(),
        n => format!(
            " (GPU {:.2} ms)",
            gpu_ms.iter().map(|&g| f64::from(g)).sum::<f64>() / n as f64
        ),
    };
    format!(
        "{title} | {:.0} FPS, {mean:.2} ms{gpu}",
        1000.0 / mean.max(1e-3)
    )
}

fn grab_mouse(window: &Window) {
    // Locked keeps the cursor still (not on Windows); Confined keeps it in the window.
    let _ = window
        .set_cursor_grab(CursorGrabMode::Locked)
        .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
    window.set_cursor_visible(false);
}

impl ApplicationHandler for App<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.view.is_some() {
            return;
        }
        match self.open(event_loop) {
            Ok(view) => {
                grab_mouse(&view.window);
                self.view = Some(view);
            }
            Err(e) => self.fail(event_loop, e),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(view) = &mut self.view else { return };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) => {
                if let Err(e) = view.resize() {
                    self.fail(event_loop, e);
                }
            }
            WindowEvent::Focused(true) => grab_mouse(&view.window),
            WindowEvent::Focused(false) => {
                view.keys = Keys::default();
                view.window.set_cursor_visible(true);
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state,
                        repeat: false,
                        ..
                    },
                ..
            } => {
                let down = state == ElementState::Pressed;
                let k = &mut view.keys;
                let pick = match code {
                    KeyCode::ArrowUp => Some(Pick::Up),
                    KeyCode::ArrowDown => Some(Pick::Down),
                    KeyCode::ArrowLeft => Some(Pick::Less),
                    KeyCode::ArrowRight => Some(Pick::More),
                    KeyCode::Tab => Some(Pick::Setting),
                    KeyCode::Enter | KeyCode::NumpadEnter => Some(Pick::Enter),
                    KeyCode::KeyN => Some(Pick::Time),
                    KeyCode::KeyP => Some(Pick::Parts),
                    KeyCode::Backspace | KeyCode::Escape => Some(Pick::Leave),
                    _ => None,
                };
                if let (Some(d), Some(pick), true) = (
                    view.driving.as_mut().filter(|d| d.menu.is_some()),
                    pick,
                    down,
                ) {
                    if menu_pick(d, pick) {
                        event_loop.exit();
                    }
                    return;
                }
                if let (Some(d), Some(pick), true) = (
                    view.driving.as_mut().filter(|d| d.garage.is_some()),
                    pick,
                    down,
                ) {
                    return safehouse_pick(d, &mut self.clock, pick);
                }
                if let Some(d) = view.driving.as_mut().filter(|_| down) {
                    use crate::map::Do;
                    let what = match code {
                        KeyCode::KeyM => Some(Do::Toggle),
                        _ if !d.map_open() => None,
                        KeyCode::Escape => Some(Do::Close),
                        KeyCode::Enter | KeyCode::NumpadEnter => Some(Do::Set),
                        KeyCode::Backspace => Some(Do::Clear),
                        _ => None,
                    };
                    if let Some(what) = what {
                        let size = view.swapchain.extent;
                        return d.map_act(what, size.width as f32, size.height as f32);
                    }
                }
                // Escape ends a garage shown alone, but from its parts goes back.
                let parts = (self.garage.as_ref()).is_some_and(|g| g.workshop.is_some());
                let pick = pick.filter(|p| *p != Pick::Time && (parts || *p != Pick::Leave));
                if let (Some(g), Some(pick), true) = (&mut self.garage, pick, down) {
                    return garage_pick(g, pick);
                }
                match code {
                    // A drive pauses; a fly-through ends.
                    KeyCode::Escape if down => match &mut view.driving {
                        Some(d) => d.pause(),
                        None => event_loop.exit(),
                    },
                    KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Backspace if down => {
                        if let Some(d) = &mut view.driving {
                            let leaves = code == KeyCode::Backspace;
                            if leaves { Act::Leave } else { Act::Enter }.on(d);
                        }
                    }
                    KeyCode::KeyN if down => {
                        let before = self.clock;
                        self.clock = other_time(before);
                        night_ends(before, self.clock, view.driving.as_mut());
                    }
                    KeyCode::KeyW | KeyCode::ArrowUp => k.forward = down,
                    KeyCode::KeyS | KeyCode::ArrowDown => k.back = down,
                    KeyCode::KeyA | KeyCode::ArrowLeft => k.left = down,
                    KeyCode::KeyD | KeyCode::ArrowRight => k.right = down,
                    KeyCode::Space => k.up = down,
                    KeyCode::KeyC => k.down = down,
                    KeyCode::ControlLeft => (k.down, k.nitrous) = (down, down),
                    KeyCode::ShiftLeft | KeyCode::ShiftRight => k.fast = down,
                    _ => {}
                }
            }
            WindowEvent::RedrawRequested => {
                let mut at = self.times.at(self.clock, self.day_seconds);
                at.light.wet = view.world.weather.water;
                let title = format!("{} | {}", self.title, at.label);
                let now = Instant::now();
                let path = self
                    .path
                    .map(|p| (p, self.first_frame.map_or(now, |f| f.1)));
                if let (Some(g), Some(pads)) = (&mut self.garage, &mut view.pads) {
                    for pick in pads.menu() {
                        garage_pick(g, pick);
                    }
                }
                if let Some(d) = view.driving.as_mut().filter(|d| d.garage.is_some()) {
                    for pick in view.pads.iter_mut().flat_map(Pads::menu) {
                        safehouse_pick(d, &mut self.clock, pick);
                    }
                }
                if let Some(d) = view.driving.as_mut().filter(|d| d.menu.is_some())
                    && view
                        .pads
                        .iter_mut()
                        .flat_map(Pads::menu)
                        .any(|p| menu_pick(d, p))
                {
                    return event_loop.exit();
                }
                if let Some(e) = view.driving.as_mut().and_then(|d| d.events.as_mut()) {
                    e.night = is_night(self.clock);
                }
                if let (Some(d), Some(s)) = (&view.driving, &view.speaker) {
                    let (state, night) = (crate::music::State::of(d), is_night(self.clock));
                    s.music(crate::music::Cue { state, night });
                }
                view.renderer.zone.set_clock(self.day_seconds as f32);
                let dt = match view.frame(&title, &at, path, self.garage.as_ref(), self.times) {
                    Ok(dt) => dt,
                    Err(e) => return self.fail(event_loop, e),
                };
                let before = self.clock;
                // The clock stands still in a safehouse and a menu.
                if (view.driving.as_ref())
                    .is_none_or(|d| d.garage.is_none() && d.menu.is_none() && !d.map_open())
                {
                    self.clock =
                        clock_after(self.clock, self.options.day_minutes, dt.as_secs_f64());
                }
                self.day_seconds += dt.as_secs_f64();
                night_ends(before, self.clock, view.driving.as_mut());
                self.frames += 1;
                self.total += dt;
                if let Some(path) = self.path {
                    // The first frame ends the load and starts the path; each frame
                    // after it is timed until the path ends.
                    match self.first_frame {
                        None => self.first_frame = Some((Instant::now(), now)),
                        Some((_, began)) => {
                            self.path_ms.push(dt.as_secs_f64() * 1000.0);
                            if (now - began).as_secs_f64() >= path.duration() {
                                event_loop.exit();
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let (Some(view), DeviceEvent::MouseMotion { delta }) = (&mut self.view, event)
            && view.window.has_focus()
        {
            fly::look(&mut view.camera, delta.0, delta.1);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(view) = &self.view {
            event_loop.set_control_flow(ControlFlow::Poll);
            view.window.request_redraw();
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(view) = &self.view {
            view.frames.finish();
        }
        self.view = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_race_reads_its_clock_and_gates_at_the_top_centre() {
        use frostbite::level::Transform;
        use frostbite::race::Race;
        let gate = frostbite::race::Gate {
            at: Transform::IDENTITY,
            half_width: frostbite::race::HALF_WIDTH,
        };
        let race = Race {
            name: "r".into(),
            grid: Transform::IDENTITY,
            gates: vec![gate; 7],
            laps: 1,
            slots: Vec::new(),
            player: 0,
            racers: 1,
            path: Vec::new(),
        };
        let mut run = crate::race::Run::new(race);
        run.next = 2;
        run.ticks = (75.5 / f64::from(crate::drive::TICK)).round() as u64;
        let labels = race_hud(&run, None, 1280.0, 720.0);
        let texts: Vec<_> = labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["1:15.50", "GATE 2/7"]);
        assert!(
            labels
                .iter()
                .all(|l| l.align == Align::Center && l.at[0] == 640.0)
        );
        run.next = 7;
        run.finished = Some(90.0);
        let texts: Vec<_> = race_hud(&run, None, 1280.0, 720.0)
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert_eq!(texts, ["1:30.00", "FINISHED"]);
        // A circuit says its lap before the gate.
        run.race.laps = 3;
        (run.finished, run.next, run.laps_done) = (None, 4, 1);
        let texts: Vec<_> = race_hud(&run, None, 1280.0, 720.0)
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert_eq!(texts[1], "LAP 2/3  GATE 4/7");
        // The clock stands at 0 through the countdown, which is a screen of its own.
        let mut run = run.clone().with_countdown(4.5);
        (run.finished, run.ticks) = (None, (2.0 / f64::from(crate::drive::TICK)) as u64);
        let labels = race_hud(&run, None, 1280.0, 720.0);
        let texts: Vec<_> = labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["0:00.00", "LAP 2/3  GATE 4/7"]);
        // Against rivals, the place shows under the gates; alone, none.
        let texts: Vec<_> = race_hud(&run, Some((2, 4)), 1280.0, 720.0)
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert_eq!(texts, ["0:00.00", "LAP 2/3  GATE 4/7", "POS 2/4"]);
        assert_eq!(race_hud(&run, Some((1, 1)), 1280.0, 720.0).len(), 2);
    }

    #[test]
    fn a_drift_trial_shows_its_score_multiplier_and_target() {
        let mut t = crate::trial::tests::trial(50_000);
        let says = |t: &crate::trial::Trial, finished| -> Vec<String> {
            let labels = trial_hud(t, finished, 1280.0, 720.0);
            labels.into_iter().map(|l| l.text).collect()
        };
        assert_eq!(says(&t, false), ["SCORE 0 / 50,000", "X1"]);
        assert_eq!(says(&t, true), ["SCORE 0 / 50,000", "TARGET MISSED"]);
        (t.sum, t.multiplier) = (50_001.0, 3.0);
        assert_eq!(says(&t, false), ["SCORE 0 / 50,000", "X3  +50,001"]);
        t.bank();
        assert_eq!(
            says(&t, true),
            ["SCORE 50,001 / 50,000", "TARGET SCORE HIT"]
        );
    }

    /// d7_circuitrace_01's rivals on Palm City's own streets, from the store `NFSH_STORE`
    /// points at: placed on the grid behind the player, they drive away after GO along
    /// the race's path and through the gates in turn, the player driven as they are.
    /// `NFSH_RIVAL_SECONDS` runs it longer (default 60).
    #[test]
    fn rivals_drive_a_circuit_of_palm_city() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let race = Race::read(&store, "d7_circuitrace_01").unwrap();
        let props = frostbite::race::partition(&race.name);
        let (mut scene, _) = load(&store, &zone_bundle("544"), 1, Some(&props), None).unwrap();
        let start = race.start();
        let car = (
            frostbite::vehicle::DEFAULT_CAR,
            frostbite::vehicle::DEFAULT_CAR,
        );
        let mut d = Driving::new(&store, &mut scene, car, start.trans, race.heading()).unwrap();
        d.race = Some(crate::race::Run::new(race).with_countdown(4.5));
        let models = rival_models(None, car);
        d.add_rivals(&store, &mut scene, &models).unwrap();
        assert_eq!(d.rivals.len(), 3);
        assert_eq!(d.place(), Some((1, 4)));
        let seconds = std::env::var("NFSH_RIVAL_SECONDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(60.0f32);
        let mut t = 0.0;
        let mut unstick = crate::race::Unstick::default();
        let mut follow = crate::race::Follower::new(&d.race.as_ref().unwrap().race);
        let mut first_laps = vec![None; d.rivals.len()];
        while t < seconds {
            // The player driven as the rivals are.
            let input = follow.input(&d.car, &d.handling, d.race.as_ref().unwrap());
            let input = unstick.input(&d.car, input);
            d.step(input, 1.0 / 60.0);
            t += 1.0 / 60.0;
            for (lap, r) in first_laps.iter_mut().zip(&d.rivals) {
                if lap.is_none() && r.run.laps_done >= 1 {
                    *lap = Some(r.run.time());
                }
            }
        }
        eprintln!("first laps: {first_laps:?}");
        let gates = d.race.as_ref().unwrap().race.gates.len();
        let passed: Vec<usize> = (d.rivals.iter())
            .map(|r| r.run.laps_done as usize * gates + r.run.next)
            .collect();
        eprintln!(
            "after {seconds} s the rivals passed {passed:?} gates ({gates} a lap); finished {:?}",
            d.rivals.iter().map(|r| r.run.finished).collect::<Vec<_>>()
        );
        // On 2026-12-07, planning on their tyres' grip and paced by Heat's medium
        // racer (DECISIONS, "Rivals race at their tyres' grip"): the 3 laps in 4:11
        // to 4:24 (first laps 1:25 to 1:39, the player's 1:24); every rival laps in
        // about 1:41 before.
        assert!(passed.iter().all(|&p| p >= 5), "{passed:?}");
        if seconds >= 300.0 {
            assert!(
                d.rivals.iter().all(|r| r.run.finished.is_some()),
                "{passed:?}"
            );
        }
        assert!(d.place().is_some_and(|(_, of)| of == 4));
        eprintln!("peak memory: {}", peak_memory());
    }

    /// A free drive from zone 495 with Heat's traffic, from the store `NFSH_STORE` points
    /// at: the player, set 100 m further on along the roads once the zones round it are
    /// in, leaves the zones it started in, 1.5 km off, with ground under it all the way
    /// and traffic around it there. Prints the longest step, what a zone's coming or going
    /// costs a frame.
    #[test]
    fn a_free_drive_leaves_the_zones_it_started_in() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Arc::new(Store::open(std::path::Path::new(&dir)).unwrap());
        let name = zone_bundle("495");
        let roads = frostbite::roads::Roads::read(&store).unwrap();
        let streamer = crate::streaming::zones(&store).unwrap();
        let (mut scene, detail) = load(&store, &name, 1, None, Some(&streamer)).unwrap();
        let (lo, hi) = scene.bounds.unwrap();
        let middle = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let places = crate::traffic::places(&roads);
        // The place on the roads nearest to a point, in plan.
        let nearest = |x: f32, z: f32| {
            let gap = |p: &crate::traffic::Place| (p.at[0] - x).hypot(p.at[2] - z);
            (places.iter())
                .min_by(|a, b| gap(a).total_cmp(&gap(b)))
                .unwrap()
                .at
        };
        let car = (
            frostbite::vehicle::DEFAULT_CAR,
            frostbite::vehicle::DEFAULT_CAR,
        );
        let start = nearest(middle[0], middle[2]);
        let (home, surface) = crate::streaming::start(&scene, &streamer.outlines);
        assert_eq!(home.len(), 7, "{home:?}");
        let mut d = Driving::on(&store, &mut scene, car, surface, start, 90.0).unwrap();
        let mut fleet = Fleet::read(&store).unwrap();
        d.add_traffic(&mut fleet, &mut scene, roads.clone());
        drop(fleet);
        d.stream(&store, streamer, &home, detail, None);
        let (mut under, mut longest, mut around) = (0, Duration::ZERO, 0);
        let mut longest_parts = crate::drive::StepTimes::default();
        const STEPS: usize = 20;
        for k in 1..=STEPS {
            let at = nearest(start[0] + 100.0 * k as f32, start[2]);
            d.put(at, 90.0);
            // Until its zones are in: an unoptimized build takes 5 to 15 s over each.
            let (mut steps, put) = (0, Instant::now());
            while steps < 60 || d.streaming.as_ref().is_some_and(|s| s.reading()) {
                assert!(put.elapsed() < Duration::from_secs(300), "stuck at {at:?}");
                let (_, took) = timed(|| d.step(Input::default(), 1.0 / 60.0));
                if took > longest {
                    (longest, longest_parts) = (took, d.timed);
                }
                steps += 1;
                std::thread::sleep(Duration::from_millis(16));
            }
            under += usize::from(d.surface.height(at[0], at[2], at[1] + 2.0).is_some());
            around = d.traffic.as_ref().unwrap().near(d.car.position, 300.0);
        }
        eprintln!(
            "ground under {under} of {STEPS}, {around} traffic cars within 300 m at the end, longest step {:.2} ms ({}), peak memory {}",
            longest.as_secs_f64() * 1000.0,
            longest_parts.line(),
            peak_memory()
        );
        assert_eq!(under, STEPS);
        assert!(around > 0);
    }

    /// A street lamp of zone 495 hit at night in a free drive, drawn without a window from
    /// the store `NFSH_STORE` points at: down with its light out, its crash heard, still so as zones come,
    /// and up again once the player has been 3 km away. What is seen before, as it falls,
    /// after and back goes to the folder `NFSH_SHOTS`. Prints how many props break and
    /// what the frame loop's part took at most. On its own, as the next:
    /// `cargo test --release -- --ignored --nocapture a_lamp_hit_in_palm_city`.
    #[test]
    #[ignore = "draws Palm City: 4 GiB, minutes"]
    fn a_lamp_hit_in_palm_city_falls_until_its_zone_comes_back() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let shots = std::env::var_os("NFSH_SHOTS").map(PathBuf::from);
        let store = Arc::new(Store::open(std::path::Path::new(&dir)).unwrap());
        let gpu = Gpu::new_headless().unwrap();
        let mut target = Target::new(&gpu, SIZE.0, SIZE.1).unwrap();
        let streamer = crate::streaming::zones(&store).unwrap();
        let first = zone_bundle("495");
        let times = Times::read(&store, &first, None);
        let now = times.at(Clock::new(23.0), 0.0);
        let (mut scene, detail) = load(&store, &first, 1, None, Some(&streamer)).unwrap();
        scene.grades = times.grades.concat();
        (scene.fogs, scene.fog_gradients, scene.local_light) = times.fog(0.0);
        scene.sea = times.sea.clone();
        let places = crate::traffic::places(&frostbite::roads::Roads::read(&store).unwrap());
        let (home, surface) = crate::streaming::start(&scene, &streamer.outlines);
        let all = |s: &crate::drive::Surface| {
            let (lo, hi) = ([-20_000.0; 2], [20_000.0; 2]);
            s.props_in(lo, hi).cloned().collect::<Vec<_>>()
        };
        let props = all(&surface);
        let mut apart: Vec<_> = props.iter().map(|p| p.origin().map(f32::to_bits)).collect();
        apart.sort_unstable();
        apart.dedup();
        eprintln!("{} props break near the start", apart.len());
        // The lamp with a light that stands nearest to a road, and where a car on that road
        // would come from, 12 m before it.
        let lit = |p: &crate::props::Prop| scene.lights.iter().any(|l| l.model == p.origin());
        let (lamp, from) = (props.iter().filter(|p| lit(p)))
            .filter_map(|p| {
                let [x, _, z] = p.origin();
                let gap = |q: &[f32; 3]| (q[0] - x).hypot(q[2] - z);
                let near = places.iter().map(|q| q.at).filter(|q| gap(q) > 10.0);
                let at = near.min_by(|a, b| gap(a).total_cmp(&gap(b)))?;
                Some((p.clone(), at, gap(&at)))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(p, at, _)| (p, at))
            .unwrap();
        let [x, y, z] = lamp.origin();
        let way = [x - from[0], z - from[2]];
        let heading = way[0].atan2(way[1]).to_degrees();
        eprintln!("the lamp at [{x:.1}, {y:.1}, {z:.1}], hit from {from:?}");
        let car = "car_nissan_gtr_2017";
        let mut d = Driving::on(&store, &mut scene, (car, car), surface, from, heading).unwrap();
        d.stream(&store, streamer.clone(), &home, detail, None);
        let wanted = std::array::from_fn(|_| true);
        let mut r = renderer(&gpu, &store, &scene, Target::COLOR_FORMAT, &times, wanted).unwrap();
        (d.streaming.as_mut().unwrap())
            .draw_with(&mut r.zone, &scene)
            .unwrap();
        scene::shed_geometry(&mut scene);
        let len = way[0].hypot(way[1]);
        let [f, s] = [[way[0] / len, way[1] / len], [way[1] / len, -way[0] / len]];
        let eye = [
            x - 9.0 * f[0] + 14.0 * s[0],
            y + 5.0,
            z - 9.0 * f[1] + 14.0 * s[1],
        ];
        let yaw = (x - eye[0]).atan2(z - eye[2]).to_degrees();
        let camera = Camera::new(eye, yaw, 0.0, SIZE.0, SIZE.1);
        let extent = target.color.extent;
        let mut longest = [Duration::ZERO; 2];
        let mut frame = |d: &mut Driving, r: &mut Drawn| {
            let (_, ticked) = timed(|| d.step(Input::default(), 1.0 / 60.0));
            for (i, instance, local) in d.instances() {
                r.zone.move_instance(i, instance, &local);
            }
            let came = d.streaming.as_mut().unwrap().draw(&mut r.zone).is_some();
            let ((), fell) = timed(|| d.fallen.draw(&mut r.zone, came));
            for (l, t) in longest.iter_mut().zip([ticked, fell]) {
                *l = (*l).max(t);
            }
            let moves = r.zone.take_moves();
            let pixels = target
                .render_layered(
                    |cmd| {
                        r.zone.upload_moves(cmd, &moves);
                        r.zone.shadows(cmd, &camera, &now.light);
                    },
                    |cmd| r.zone.record(cmd, &camera, extent, &now.light),
                    |cmd, inputs| r.over(cmd, &camera, extent, &now, &Overlay::default(), inputs),
                )
                .unwrap();
            (pixels, longest)
        };
        let save = |name: &str, pixels: &[u8]| {
            if let Some(dir) = &shots {
                std::fs::create_dir_all(dir).unwrap();
                write_png(&dir.join(name), SIZE, pixels).unwrap();
            }
        };
        let settle = |d: &mut Driving, frame: &mut dyn FnMut(&mut Driving) -> Vec<u8>| {
            let (mut left, put) = (30, Instant::now());
            let mut pixels = Vec::new();
            while left > 0 {
                assert!(put.elapsed() < Duration::from_secs(300), "stuck");
                pixels = frame(d);
                let reading = d.streaming.as_ref().unwrap().reading();
                left = if reading { 30 } else { left - 1 };
            }
            pixels
        };
        save("before.png", &settle(&mut d, &mut |d| frame(d, &mut r).0));
        assert_eq!(d.fallen.count(), 0);
        d.put(from, heading);
        d.car.speed = 20.0;
        let mut took = Vec::new();
        for k in 0..180 {
            let ((pixels, longest), time) = timed(|| frame(&mut d, &mut r));
            took.push((time, longest));
            if k == 50 {
                save("falling.png", &pixels);
            }
            if k == 179 {
                save("after.png", &pixels);
            }
        }
        assert!(d.fallen.holds(&lamp), "{} fell", d.fallen.count());
        assert!(d.fallen.in_pieces(&lamp), "the lamp isn't in pieces");
        // Its crash told, its recording read by then, and heard.
        let struck = d.fallen.take_struck();
        let hit = (struck.iter().find(|s| s.at == lamp.origin())).expect("the lamp's hit told");
        let sound = hit.crash.sound.expect("the lamp's crash read");
        let read = (d.streaming.as_ref().unwrap().crashes.as_ref()).unwrap();
        let waves = read.get(&sound).expect("its recording read by the hit");
        let gain = crate::crash::gain(hit, d.car.position);
        let mut crashes = crate::crash::Crashes::new(48_000);
        crashes.start(crate::crash::Hit {
            waves: waves.clone(),
            gain,
        });
        let mut out = vec![0.0; 48_000];
        crashes.render(&mut out);
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        eprintln!(
            "its crash {}: {} variations, at {gain:.2}, peak {peak:.2}",
            store.partition_name(&sound).unwrap_or("?"),
            waves.len()
        );
        assert!(peak > 0.05 && peak <= 1.0, "{peak}");
        eprintln!(
            "{} fell; the longest frame {:?}, tick and fall at most {:?}",
            d.fallen.count(),
            took.iter().map(|t| t.0).max().unwrap(),
            took.last().unwrap().1
        );
        // Away, until its zone has gone, and back.
        let far = (places.iter().map(|p| p.at))
            .find(|p| (2500.0..3500.0).contains(&(p[0] - x).hypot(p[2] - z)))
            .unwrap();
        d.put(far, 0.0);
        settle(&mut d, &mut |d| frame(d, &mut r).0);
        assert_eq!(d.fallen.count(), 0, "its zone is still held");
        d.put(from, heading);
        save("back.png", &settle(&mut d, &mut |d| frame(d, &mut r).0));
        assert_eq!(d.fallen.count(), 0);
        eprintln!("peak memory {}", peak_memory());
    }

    /// A tree of zone 495 hit at midday in a free drive, drawn without a window from the
    /// store `NFSH_STORE` points at: its crash effect, read from its emitter graphs, throws
    /// its dust and wood chips, which fly, fall and go. What is seen before, just after the
    /// hit, as they fly and once they have gone goes to the folder `NFSH_SHOTS`. On its own:
    /// `cargo test --release -- --ignored --nocapture a_tree_hit_in_palm_city`.
    #[test]
    #[ignore = "draws Palm City: 4 GiB, minutes"]
    fn a_tree_hit_in_palm_city_throws_its_effect() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let shots = std::env::var_os("NFSH_SHOTS").map(PathBuf::from);
        let store = Arc::new(Store::open(std::path::Path::new(&dir)).unwrap());
        let gpu = Gpu::new_headless().unwrap();
        let mut target = Target::new(&gpu, SIZE.0, SIZE.1).unwrap();
        let streamer = crate::streaming::zones(&store).unwrap();
        let first = zone_bundle("495");
        let times = Times::read(&store, &first, None);
        let now = times.at(Clock::new(13.0), 0.0);
        let light = particle_light(&now.light);
        let (mut scene, detail) = load(&store, &first, 1, None, Some(&streamer)).unwrap();
        scene.grades = times.grades.concat();
        (scene.fogs, scene.fog_gradients, scene.local_light) = times.fog(0.0);
        scene.sea = times.sea.clone();
        let places = crate::traffic::places(&frostbite::roads::Roads::read(&store).unwrap());
        let (home, surface) = crate::streaming::start(&scene, &streamer.outlines);
        let (lo, hi) = ([-20_000.0; 2], [20_000.0; 2]);
        let props: Vec<_> = surface.props_in(lo, hi).cloned().collect();
        let read: HashMap<[u8; 16], frostbite::emitter::Effect> =
            scene.effects.iter().map(|e| (e.guid, e.clone())).collect();
        let with = props
            .iter()
            .filter(|p| p.crash().effect.is_some_and(|g| read.contains_key(&g)));
        eprintln!(
            "{} props break near the start, {} with an effect read; {} effects: {:?}",
            props.len(),
            with.clone().count(),
            read.len(),
            (read.keys())
                .map(|g| store.partition_name(g).unwrap_or("?"))
                .collect::<Vec<_>>()
        );
        // The one with an effect nearest a road, and where a car would come from, 12 m off.
        let (tree, from) = with
            .filter_map(|p| {
                let [x, _, z] = p.origin();
                let gap = |q: &[f32; 3]| (q[0] - x).hypot(q[2] - z);
                let near = places.iter().map(|q| q.at).filter(|q| gap(q) > 10.0);
                let at = near.min_by(|a, b| gap(a).total_cmp(&gap(b)))?;
                Some((p.clone(), at, gap(&at)))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(p, at, _)| (p, at))
            .expect("a prop with an effect near the start");
        let effect = &read[&tree.crash().effect.unwrap()];
        eprintln!(
            "its effect {}: {:?}, left out {:?}, not read {:?}",
            store.partition_name(&effect.guid).unwrap_or("?"),
            (effect.emitters.iter())
                .map(|e| (&e.name, e.count))
                .collect::<Vec<_>>(),
            effect.left_out,
            effect.unread
        );
        let [x, y, z] = tree.origin();
        let way = [x - from[0], z - from[2]];
        let heading = way[0].atan2(way[1]).to_degrees();
        eprintln!("the tree at [{x:.1}, {y:.1}, {z:.1}], hit from {from:?}");
        let car = "car_nissan_gtr_2017";
        let mut d = Driving::on(&store, &mut scene, (car, car), surface, from, heading).unwrap();
        d.stream(&store, streamer.clone(), &home, detail, None);
        let wanted = std::array::from_fn(|_| true);
        let mut r = renderer(&gpu, &store, &scene, Target::COLOR_FORMAT, &times, wanted).unwrap();
        (d.streaming.as_mut().unwrap())
            .draw_with(&mut r.zone, &scene)
            .unwrap();
        scene::shed_geometry(&mut scene);
        let len = way[0].hypot(way[1]);
        let [f, s] = [[way[0] / len, way[1] / len], [way[1] / len, -way[0] / len]];
        let eye = [
            x - 6.0 * f[0] + 10.0 * s[0],
            y + 3.0,
            z - 6.0 * f[1] + 10.0 * s[1],
        ];
        let yaw = (x - eye[0]).atan2(z - eye[2]).to_degrees();
        let camera = Camera::new(eye, yaw, -5.0, SIZE.0, SIZE.1);
        let mut world = World::new(frostbite::weather::Weather::held(
            frostbite::weather::Rules::HEAT,
            frostbite::weather::Rain::None,
        ));
        let mut frame = |d: &mut Driving, r: &mut Drawn, world: &mut World| {
            d.step(Input::default(), 1.0 / 60.0);
            for (i, instance, local) in d.instances() {
                r.zone.move_instance(i, instance, &local);
            }
            let came = d.streaming.as_mut().unwrap().draw(&mut r.zone).is_some();
            d.fallen.draw(&mut r.zone, came);
            let struck = d.fallen.take_struck();
            let thrown = struck.iter().any(|s| s.effect.is_some());
            world.throw(&struck, light);
            world.tick(1.0 / 60.0, Some(d), drive::Blows::default(), light);
            let moves = r.zone.take_moves();
            let particles = world.draw(camera.origin, light, Some(&d.surface)).to_vec();
            let pixels = r
                .render(
                    &mut target,
                    &camera,
                    &now,
                    &Overlay::default(),
                    &particles,
                    &moves,
                )
                .unwrap();
            (pixels, particles.len(), thrown)
        };
        let save = |name: &str, pixels: &[u8]| {
            if let Some(dir) = &shots {
                std::fs::create_dir_all(dir).unwrap();
                write_png(&dir.join(name), SIZE, pixels).unwrap();
            }
        };
        let (mut left, put) = (30, Instant::now());
        let mut pixels = Vec::new();
        while left > 0 {
            assert!(put.elapsed() < Duration::from_secs(300), "stuck");
            pixels = frame(&mut d, &mut r, &mut world).0;
            assert_eq!(d.fallen.count(), 0);
            let reading = d.streaming.as_ref().unwrap().reading();
            left = if reading { 30 } else { left - 1 };
        }
        save("tree-before.png", &pixels);
        d.put(from, heading);
        d.car.speed = 20.0;
        let (mut hit, mut most) = (None, 0);
        for k in 0..240 {
            let (pixels, n, thrown) = frame(&mut d, &mut r, &mut world);
            most = most.max(n);
            if hit.is_none() && thrown {
                hit = Some(k);
            }
            let since = hit.map(|h| k - h);
            match since {
                Some(3) => save("tree-hit.png", &pixels),
                Some(20) => save("tree-flying.png", &pixels),
                Some(150) => {
                    save("tree-after.png", &pixels);
                    // The chips are gone by 2 s; what is left is the dust, fading.
                    eprintln!("{n} particles 2.5 s after the hit");
                }
                _ => {}
            }
        }
        let hit = hit.expect("the tree hit, its effect thrown");
        eprintln!("hit at frame {hit}; at most {most} particles drawn");
        let count: u32 = effect.emitters.iter().map(|e| e.count).sum();
        assert!(most >= count as usize, "{most} of {count}");
    }

    /// A free drive from zone 495 as the window draws it, without one, from the store
    /// `NFSH_STORE` points at: the player, set 100 m further on along the roads once the
    /// zones round it are in, has the zones it reaches drawn and those behind dropped. Some
    /// of its frames, and the last place as loaded afresh, go to the folder `NFSH_SHOTS`.
    /// Prints what the frame loop's part took at most. It takes 4 GiB and some minutes, so
    /// it is run on its own: `cargo test --release -- --ignored --nocapture draws_the_zones`.
    #[test]
    #[ignore = "draws Palm City: 4 GiB, minutes"]
    fn a_free_drive_draws_the_zones_it_reaches() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let shots = std::env::var_os("NFSH_SHOTS").map(PathBuf::from);
        let store = Arc::new(Store::open(std::path::Path::new(&dir)).unwrap());
        let gpu = Gpu::new_headless().unwrap();
        let mut target = Target::new(&gpu, SIZE.0, SIZE.1).unwrap();
        let streamer = crate::streaming::zones(&store).unwrap();
        let first = zone_bundle("495");
        let times = Times::read(&store, &first, None);
        let now = times.at(Clock::new(13.0), 0.0);
        let open = |name: &str| {
            let (mut scene, detail) = load(&store, name, 1, None, Some(&streamer)).unwrap();
            scene.grades = times.grades.concat();
            (scene.fogs, scene.fog_gradients, scene.local_light) = times.fog(0.0);
            scene.sea = times.sea.clone();
            (scene, detail)
        };
        let drawn = |scene: &Scene| {
            let wanted = std::array::from_fn(|_| true);
            renderer(&gpu, &store, scene, Target::COLOR_FORMAT, &times, wanted).unwrap()
        };
        let save = |name: &str, pixels: &[u8]| {
            if let Some(dir) = &shots {
                std::fs::create_dir_all(dir).unwrap();
                write_png(&dir.join(name), SIZE, pixels).unwrap();
            }
        };
        let (mut scene, detail) = open(&first);
        let (lo, hi) = scene.bounds.unwrap();
        let places = crate::traffic::places(&frostbite::roads::Roads::read(&store).unwrap());
        let nearest = |x: f32, z: f32| {
            let gap = |p: &crate::traffic::Place| (p.at[0] - x).hypot(p.at[2] - z);
            let by = |a: &&_, b: &&_| gap(a).total_cmp(&gap(b));
            places.iter().min_by(by).unwrap().at
        };
        let start = nearest((lo[0] + hi[0]) / 2.0, (lo[2] + hi[2]) / 2.0);
        let car = "car_nissan_gtr_2017";
        let (home, surface) = crate::streaming::start(&scene, &streamer.outlines);
        let car = (car, car);
        let mut d = Driving::on(&store, &mut scene, car, surface, start, 90.0).unwrap();
        d.add_parked(&mut Fleet::read(&store).unwrap(), &mut scene, true);
        d.stream(&store, streamer.clone(), &home, detail, None);
        let mut r = drawn(&scene);
        (d.streaming.as_mut().unwrap())
            .draw_with(&mut r.zone, &scene)
            .unwrap();
        scene::shed_geometry(&mut scene);
        let mut camera = Camera::new([0.0; 3], 0.0, 0.0, SIZE.0, SIZE.1);
        // The longest tick, moving the cars, taking in or dropping a zone, and recording a piece.
        let mut longest = [Duration::ZERO; 4];
        let (mut came, mut most) = (Vec::new(), 0);
        const STEPS: usize = 20;
        for k in 0..=STEPS {
            let at = nearest(start[0] + 100.0 * k as f32, start[2]);
            d.put(at, 90.0);
            let (mut left, put) = (30, Instant::now());
            let mut pixels = Vec::new();
            while left > 0 {
                assert!(put.elapsed() < Duration::from_secs(300), "stuck at {at:?}");
                let (_, ticked) = timed(|| d.step(Input::default(), 1.0 / 60.0));
                let ((), moved) = timed(|| {
                    for (i, instance, local) in d.instances() {
                        r.zone.move_instance(i, instance, &local);
                    }
                });
                d.chase(&mut camera);
                let streaming = d.streaming.as_mut().unwrap();
                let (zone, taken) = timed(|| streaming.draw(&mut r.zone));
                came.extend(zone);
                let moves = r.zone.take_moves();
                let mut recorded = Duration::ZERO;
                let extent = target.color.extent;
                pixels = target
                    .render_layered(
                        |cmd| {
                            recorded = timed(|| r.zone.upload_moves(cmd, &moves)).1;
                            r.zone.shadows(cmd, &camera, &now.light);
                        },
                        |cmd| r.zone.record(cmd, &camera, extent, &now.light),
                        |cmd, inputs| {
                            r.over(cmd, &camera, extent, &now, &Overlay::default(), inputs)
                        },
                    )
                    .unwrap();
                for (l, t) in longest.iter_mut().zip([ticked, moved, taken, recorded]) {
                    *l = (*l).max(t);
                }
                left = if streaming.reading() { 30 } else { left - 1 };
            }
            let edge = |z: &u32| z & crate::streaming::EDGE != 0;
            let edges = r.zone.zones().filter(edge).count();
            let zones = r.zone.zones().count() - edges;
            let bytes: u64 = r.zone.part_bytes().iter().sum();
            most = most.max(zones);
            eprintln!(
                "{k}: {zones} zones and {edges} edges drawn, {} MiB without textures, after {:.1} s",
                bytes >> 20,
                put.elapsed().as_secs_f64()
            );
            if k % 5 == 0 {
                save(&format!("drive-{k:02}.png"), &pixels);
            }
            let gap = |c: &crate::drive::Car| crate::pursuit::distance(c.position, d.car.position);
            let parked: Vec<_> = d.parked.as_ref().unwrap().standing().copied().collect();
            let near = parked.iter().filter(|c| gap(c) < 300.0).count();
            eprintln!("  {} parked cars, {near} within 300 m", parked.len());
            // The nearest from 9 m, then run into from behind.
            let nearest = (parked.iter()).min_by(|a, b| gap(a).total_cmp(&gap(b)));
            if let (15, Some(c)) = (k, nearest) {
                let [x, y, z] = c.position;
                let beside = Camera::new([x - 6.5, y + 3.5, z - 6.5], 45.0, -15.0, SIZE.0, SIZE.1);
                let shot = r
                    .render(
                        &mut target,
                        &beside,
                        &now,
                        &Overlay::default(),
                        &[],
                        &Moves::default(),
                    )
                    .unwrap();
                save("parked.png", &shot);
                let (f, _) = c.axes();
                let behind = [0, 1, 2].map(|k| c.position[k] - 7.0 * f[k]);
                d.put(behind, f[0].atan2(f[2]).to_degrees());
                d.car.speed = 10.0;
                for _ in 0..120 {
                    d.step(Input::default(), 1.0 / 60.0);
                }
                let shoved = d.parked.as_ref().unwrap().shoved().next();
                let moved = shoved.map(|(s, _)| crate::pursuit::distance(s.position, c.position));
                eprintln!("  the nearest, hit from behind at 10 m/s, moved {moved:?} m");
                assert!(moved.is_some_and(|m| m > 0.3), "{moved:?}");
                for (i, instance, local) in d.instances() {
                    r.zone.move_instance(i, instance, &local);
                }
                let moves = r.zone.take_moves();
                let extent = target.color.extent;
                let shot = target
                    .render_layered(
                        |cmd| {
                            r.zone.upload_moves(cmd, &moves);
                            r.zone.shadows(cmd, &beside, &now.light);
                        },
                        |cmd| r.zone.record(cmd, &beside, extent, &now.light),
                        |cmd, inputs| {
                            r.over(cmd, &beside, extent, &now, &Overlay::default(), inputs)
                        },
                    )
                    .unwrap();
                save("shoved.png", &shot);
            }
        }
        let [ticked, moved, taken, recorded] = longest.map(|l| l.as_secs_f64() * 1000.0);
        eprintln!(
            "{} zones came, {most} held at most; longest tick {ticked:.2} ms, moving the cars {moved:.2} ms, taking in {taken:.2} ms, recording a piece {recorded:.2} ms; peak memory {}",
            came.len(),
            peak_memory()
        );
        let [x, _, z] = d.car.position;
        let here = (streamer.outlines.iter())
            .position(|o| o.distance(x, z) == 0.0)
            .unwrap();
        let drawn_now: Vec<u32> = r.zone.zones().collect();
        assert!(drawn_now.contains(&(here as u32)), "{here}: {drawn_now:?}");
        assert!(!drawn_now.contains(&(home[0] as u32)), "{drawn_now:?}");
        // Without the car, 10 km down.
        for (i, mut instance, local) in d.instances() {
            instance[7] -= 10_000.0;
            r.zone.move_instance(i, instance, &local);
        }
        let moves = r.zone.take_moves();
        let extent = target.color.extent;
        let streamed = target
            .render_layered(
                |cmd| {
                    r.zone.upload_moves(cmd, &moves);
                    r.zone.shadows(cmd, &camera, &now.light);
                },
                |cmd| r.zone.record(cmd, &camera, extent, &now.light),
                |cmd, inputs| r.over(cmd, &camera, extent, &now, &Overlay::default(), inputs),
            )
            .unwrap();
        save("streamed.png", &streamed);
        drop(r);
        drop(d);
        // The same place, loaded as a drive starts there; then without the roads and ground
        // of the zones two borders away, which a streamed zone doesn't bring.
        let (scene, _) = open(&streamer.zones[here]);
        let mut r = drawn(&scene);
        let whole = r
            .render(
                &mut target,
                &camera,
                &now,
                &Overlay::default(),
                &[],
                &Moves::default(),
            )
            .unwrap();
        save("fresh.png", &whole);
        let edges = scene::zones(&scene).into_iter();
        for edge in edges.filter(|z| z & crate::streaming::EDGE != 0) {
            r.zone.drop_zone(edge);
        }
        let fresh = r
            .render(
                &mut target,
                &camera,
                &now,
                &Overlay::default(),
                &[],
                &Moves::default(),
            )
            .unwrap();
        save("fresh-own.png", &fresh);
        let off: Vec<u8> = (streamed.as_chunks::<4>().0.iter())
            .zip(fresh.as_chunks::<4>().0)
            .map(|(a, b)| (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap_or(0))
            .filter(|&o| o > 0)
            .collect();
        eprintln!(
            "{} pixels not as loaded afresh, by {} at most",
            off.len(),
            off.iter().max().unwrap_or(&0)
        );
        assert!(off.iter().filter(|&&o| o > 8).count() < 1000);
    }

    /// This process's peak resident memory, as Linux reports it.
    fn peak_memory() -> String {
        (std::fs::read_to_string("/proc/self/status").ok())
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("VmHWM:"))
                    .map(|l| l[6..].trim().to_owned())
            })
            .unwrap_or_else(|| "unknown".into())
    }

    /// The race `name` as a drive in a window starts it: its grid's zones loaded, the rest to
    /// stream in, its rivals on the grid; and that zone's name.
    fn raced(store: &Arc<Store>, name: &str) -> (Scene, Driving, String) {
        let race = Race::read(store, name).unwrap();
        let props = frostbite::race::partition(&race.name);
        let streamer = crate::streaming::zones(store).unwrap();
        let start = race.start();
        let [x, _, z] = start.trans;
        let grid = crate::streaming::owner(&streamer.outlines, [x, z]) as usize;
        let first = streamer.zones[grid].clone();
        let (mut scene, detail) = load(store, &first, 1, Some(&props), Some(&streamer)).unwrap();
        let (home, surface) = crate::streaming::start(&scene, &streamer.outlines);
        let car = (
            frostbite::vehicle::DEFAULT_CAR,
            frostbite::vehicle::DEFAULT_CAR,
        );
        let mut d =
            Driving::on(store, &mut scene, car, surface, start.trans, race.heading()).unwrap();
        d.race = Some(crate::race::Run::new(race).with_countdown(4.5));
        d.add_rivals(store, &mut scene, &rival_models(None, car))
            .unwrap();
        assert!(!d.rivals.is_empty());
        d.stream(store, streamer, &home, detail, Some(props));
        (scene, d, first)
    }

    /// A free drive from zone 495 as a window starts it, that meets the race `name`, with a
    /// career; that zone's name, and where the race is started.
    fn met(store: &Arc<Store>, name: &str) -> (Scene, Driving, String, [f32; 3]) {
        let streamer = crate::streaming::zones(store).unwrap();
        let first = zone_bundle("495");
        let (mut scene, detail) = load(store, &first, 1, None, Some(&streamer)).unwrap();
        let (lo, hi) = scene.bounds.unwrap();
        let middle = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let (home, surface) = crate::streaming::start(&scene, &streamer.outlines);
        let car = (
            frostbite::vehicle::DEFAULT_CAR,
            frostbite::vehicle::DEFAULT_CAR,
        );
        let mut d = Driving::on(store, &mut scene, car, surface, middle, 90.0).unwrap();
        let found = crate::events::Found::read(store).unwrap();
        let start = (found.events.iter().find(|e| e.race == name))
            .unwrap()
            .start;
        let progression = frostbite::progression::Progression::read(store).unwrap();
        let career = crate::career::Career {
            save: crate::career::Save::new(&progression, car.1),
            path: None,
            progression,
            heat: None,
            store: None,
        };
        let models = rival_models(Some(&career), car);
        let before = (scene.positions.len(), scene.indices.len());
        d.add_events(store, &mut scene, found, &models).unwrap();
        eprintln!(
            "the rivals add {} vertices and {} indices; peak memory {}",
            scene.positions.len() - before.0,
            scene.indices.len() - before.1,
            peak_memory()
        );
        d.career = Some(career);
        d.stream(store, streamer, &home, detail, None);
        (scene, d, first, start)
    }

    /// The player driven as the rivals are, and what of the race ran without ground.
    struct Racer {
        follow: crate::race::Follower,
        unstick: crate::race::Unstick,
        recover: crate::race::Recover,
        seconds: f32,
        /// Seconds the player, and each rival, had no ground under it; the rivals rode
        /// their path then.
        bare: f32,
        rode: Vec<f32>,
        /// How far a rival got from the player, in metres.
        apart: f32,
    }

    impl Racer {
        fn new(d: &Driving) -> Self {
            Self {
                follow: crate::race::Follower::new(&d.race.as_ref().unwrap().race),
                unstick: Default::default(),
                recover: Default::default(),
                seconds: 0.0,
                bare: 0.0,
                rode: vec![0.0; d.rivals.len()],
                apart: 0.0,
            }
        }

        fn step(&mut self, d: &mut Driving, dt: f32) {
            let input = (self.follow).input(&d.car, &d.handling, d.race.as_ref().unwrap());
            let input = self.unstick.input(&d.car, input);
            let run = d.race.as_ref().unwrap();
            let ticks = (dt / crate::drive::TICK).round() as usize;
            let put = (0..ticks)
                .filter_map(|_| self.recover.tick(&mut self.follow, run))
                .last();
            if let Some((at, heading)) = put {
                eprintln!("  the player put back on its path at {at:.0?}");
                d.put(at, heading);
            }
            d.step(input, dt);
            self.seconds += dt;
            let on = |d: &Driving| d.surface.covers(d.car.position[0], d.car.position[2]);
            if !on(d) {
                self.bare += dt;
            }
            for (rode, r) in self.rode.iter_mut().zip(&d.rivals) {
                assert!(r.riding || on(&r.d), "no ground at {:?}", r.d.car.position);
                if r.riding {
                    *rode += dt;
                }
                let apart = crate::pursuit::distance(r.d.car.position, d.car.position);
                self.apart = self.apart.max(apart);
            }
        }

        /// Holds the clock while a zone is read: at a quarter of the frames' while it
        /// is, as the other tests hold the processor too, and stopped while the ground
        /// a second ahead of the player isn't in yet (on 2026-12-14 a loaded `local-ci`
        /// gathered zones three times slower than an idle machine, and the player drove
        /// off what had come).
        fn pace(d: &mut Driving, dt: f32) {
            let reading = |d: &Driving| d.streaming.as_ref().is_some_and(|s| s.reading());
            if !reading(d) {
                return;
            }
            std::thread::sleep(Duration::from_secs_f32(4.0 * dt));
            let (forward, _) = d.car.axes();
            let [x, _, z] = d.car.position;
            let ahead = d.car.speed.abs().max(10.0);
            let (x, z) = (x + forward[0] * ahead, z + forward[2] * ahead);
            let waited = Instant::now();
            while !d.surface.covers(x, z) && reading(d) {
                assert!(
                    waited.elapsed() < Duration::from_secs(120),
                    "no ground came"
                );
                std::thread::sleep(Duration::from_millis(50));
                // No time passes: only what was read is taken in.
                d.step(Input::default(), 0.0);
            }
        }

        /// Whether everyone has finished.
        fn done(&self, d: &Driving) -> bool {
            d.race.as_ref().is_some_and(|r| r.finished.is_some())
                && d.rivals.iter().all(|r| r.run.finished.is_some())
        }

        /// Prints how the race went, and checks that everyone finished with the player on
        /// the ground all the way.
        fn check(&self, d: &Driving) {
            let run = d.race.as_ref().unwrap();
            let gates = run.race.gates.len();
            let passed: Vec<usize> = d.rivals.iter().map(|r| r.run.next).collect();
            eprintln!(
                "after {:.0} s: the player passed {}/{gates} gates, finished {:?}; the rivals {passed:?}, finished {:?}; the player without ground {:.2} s, the rivals riding their path {:.0?} s, {:.0} m away at most; peak memory {}",
                self.seconds,
                run.next,
                run.finished,
                d.rivals.iter().map(|r| r.run.finished).collect::<Vec<_>>(),
                self.bare,
                self.rode,
                self.apart,
                peak_memory()
            );
            assert!(self.done(d));
            assert_eq!(self.bare, 0.0);
        }
    }

    /// d7_sprintrace_16, an 8.3 km sprint across Palm City, from the store
    /// `NFSH_STORE` points at: its zones streamed in round the player, it is driven to its
    /// finish by the player, driven as the rivals are, and by the rivals.
    #[test]
    fn a_sprint_across_palm_city_is_driven_to_its_finish() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Arc::new(Store::open(std::path::Path::new(&dir)).unwrap());
        let (scene, mut d, _) = raced(&store, "d7_sprintrace_16");
        drop(scene);
        let mut racer = Racer::new(&d);
        const DT: f32 = 1.0 / 60.0;
        while racer.seconds < 900.0 && !racer.done(&d) {
            racer.step(&mut d, DT);
            Racer::pace(&mut d, DT);
        }
        racer.check(&d);
        // 4:28 on 2026-12-11; 8:30 while lamps and hedges stopped the cars.
        let finished = d.race.as_ref().and_then(|r| r.finished);
        assert!(finished.is_some_and(|t| t < 360.0), "{finished:?}");
    }

    /// "INITIATION" (d7_sprintrace_21, 4 km by night, here to its
    /// second gate unless `NFSH_WHOLE_RACE` is set) met in a free drive from zone 495, from
    /// the store `NFSH_STORE` points at: at its start, 2 km from any zone in, its name shows;
    /// entered, the car is held till its grid is in, races three rivals to the finish, is paid,
    /// and drives on, the rivals taken away. Prints what they add to the load.
    #[test]
    fn south_enters_what_is_offered_and_fires_the_nitrous_elsewhere() {
        let mut fires = false;
        assert_eq!((south(false, &mut fires), fires), (None, true));
        assert_eq!((south(true, &mut fires), fires), (Some(Act::Enter), false));
    }

    #[test]
    fn the_hud_shows_the_nitrous_tank() {
        let mut d = crate::drive::tests::still();
        let extent = vk::Extent2D {
            width: 1280,
            height: 720,
        };
        let bars = |d: &Driving| overlay(Some(d), None, extent).shapes;
        assert!(bars(&d).is_empty(), "no tank, no map");
        let n = frostbite::nitrous::Nitrous::first();
        d.handling.nitrous = Some(n);
        let wide = |s: &Shape| s.to[0] - s.from[0];
        let full = bars(&d);
        assert_eq!(full.len(), 2);
        assert!((wide(&full[0]) - wide(&full[1])).abs() < 1e-3);
        d.car.tank.used = n.capacity / 2.0;
        let half = bars(&d);
        assert!((wide(&half[1]) - wide(&half[0]) / 2.0).abs() < 1e-3);
        assert_ne!(half[1].colour, full[1].colour);
        d.car.tank.used = n.capacity;
        assert_eq!(bars(&d).len(), 1);
        // A tank each, the last one emptied first.
        d.handling.nitrous = Some(frostbite::nitrous::Nitrous { tanks: 3.0, ..n });
        let three = bars(&d);
        assert_eq!(three.len(), 5);
        assert!(three.iter().all(|s| s.to[0] <= 1280.0 && s.to[1] <= 720.0));
    }

    #[test]
    fn a_race_is_entered_from_a_free_drive_and_driven_on_from() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Arc::new(Store::open(std::path::Path::new(&dir)).unwrap());
        let (scene, mut d, _, start) = met(&store, "d7_sprintrace_21");
        drop(scene);
        d.put(start, 0.0);
        assert!(d.offered().is_none(), "by day");
        d.events.as_mut().unwrap().night = true;
        let extent = vk::Extent2D {
            width: 1280,
            height: 720,
        };
        let says = |d: &Driving, what: &str| {
            let labels = hud(Some(d), None, extent);
            labels.iter().any(|l| l.text.contains(what))
        };
        assert!(says(&d, "INITIATION") && says(&d, "SPRINT RACE"));

        const DT: f32 = 1.0 / 60.0;
        d.start_race();
        let (entered, mut longest) = (Instant::now(), Duration::ZERO);
        while d.events.as_ref().unwrap().loading() {
            assert!(says(&d, "LOADING"));
            assert!(entered.elapsed() < Duration::from_secs(300));
            // Not by the clock: an unoptimized build takes longer than the hold lasts.
            let (_, took) = timed(|| d.step(Input::default(), DT / 10.0));
            longest = longest.max(took);
            std::thread::sleep(Duration::from_millis(16));
        }
        eprintln!(
            "on the grid after {:.1} s, the longest step {:.2} ms",
            entered.elapsed().as_secs_f32(),
            longest.as_secs_f64() * 1000.0
        );
        assert_eq!((d.rivals.len(), d.place().map(|p| p.1)), (3, Some(4)));
        let props = |d: &Driving| d.streaming.as_ref().unwrap().props_held();
        eprintln!("the zones held and the props' triangles: {:?}", props(&d));
        assert!(props(&d).1 > 0);
        let bank = d.career.as_ref().unwrap().save.bank;
        // The whole of it takes 8 minutes: run so on 2026-12-11, finished in 4:06
        // (2:00 since what breaks stops no car).
        if std::env::var_os("NFSH_WHOLE_RACE").is_none() {
            let runs = d.rivals.iter_mut().map(|r| &mut r.run);
            for run in runs.chain(d.race.as_mut()) {
                run.race.gates.truncate(2);
            }
        }
        let mut racer = Racer::new(&d);
        while racer.seconds < 600.0 && d.race.as_ref().is_some_and(|r| r.finished.is_none()) {
            racer.step(&mut d, DT);
            Racer::pace(&mut d, DT);
        }
        let run = d.race.as_ref().unwrap();
        eprintln!("finished {:?}, {:?}", run.finished, d.place());
        assert!(run.finished.is_some());
        assert_eq!(racer.bare, 0.0, "seconds the player had no ground under it");
        assert!(d.career.as_ref().unwrap().save.bank > bank);

        // On from the finish: the race goes, and its rivals once they are far.
        let steps = (crate::events::AFTER / DT) as usize + 2;
        (0..steps).for_each(|_| d.step(Input::default(), DT));
        assert!(d.race.is_none() && !says(&d, "FINISHED"));
        assert_eq!(props(&d).1, 0);
        // From the road it raced on: it coasted from the line into whatever was there.
        let path = &racer.follow.path;
        let k = racer.follow.along.min(path.len() - 2);
        let (at, to) = (path[k], path[k + 1]);
        d.put(at, (to[0] - at[0]).atan2(to[2] - at[2]).to_degrees());
        (0..120).for_each(|_| d.step(Input::keys(true, false, false, false), DT));
        assert!(crate::pursuit::distance(at, d.car.position) > 1.0);
        for r in &mut d.rivals {
            r.d.car.position[0] += 2.0 * crate::events::LEFT;
        }
        d.step(Input::default(), DT);
        assert!(d.rivals.is_empty());
        eprintln!("peak memory: {}", peak_memory());
    }

    /// The safehouse of Eden Shores (all 13 with `NFSH_WHOLE_RACE` set) driven into from a free drive, from the store
    /// `NFSH_STORE` points at: its name shows, the night's rep is banked, its garage picks a
    /// car and turns night into day, and the drive goes on from its door in that car, held
    /// with LOADING shown until it has come; gone into again, the first car is driven out.
    /// Prints how every safehouse's door stands.
    #[test]
    fn a_safehouse_is_driven_into_and_on_from() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Arc::new(Store::open(std::path::Path::new(&dir)).unwrap());
        let (scene, mut d, ..) = met(&store, "d7_sprintrace_21");
        drop(scene);
        let all = d.events.as_ref().unwrap().safehouses.clone();
        assert_eq!(all.len(), 13);
        const DT: f32 = 1.0 / 60.0;
        let extent = vk::Extent2D {
            width: 1280,
            height: 720,
        };
        let says = |d: &Driving, what: &str| {
            let labels = hud(Some(d), None, extent);
            labels.iter().any(|l| l.text.contains(what))
        };
        // The zones round `at` streamed in, the car held there.
        let arrive = |d: &mut Driving, at: [f32; 3], heading: f32| {
            d.put(at, heading);
            let began = Instant::now();
            let held = |d: &Driving| {
                let s = d.streaming.as_ref().unwrap();
                s.held_at([at[0], at[2]]) && d.surface.covers(at[0], at[2])
            };
            while !held(d) {
                assert!(began.elapsed() < Duration::from_secs(300), "{at:?}");
                d.step(Input::default(), DT / 10.0);
                std::thread::sleep(Duration::from_millis(16));
            }
            d.put(at, heading);
        };
        let some = if std::env::var_os("NFSH_WHOLE_RACE").is_some() {
            &all[..]
        } else {
            &all[10..11]
        };
        // The car picked, held at the door with LOADING shown until it has come; the frames
        // meanwhile never waiting on it.
        let came = |d: &mut Driving| {
            let (began, mut longest) = (Instant::now(), Duration::ZERO);
            while d.swap.coming.is_some() {
                assert!(says(d, "LOADING"));
                assert!(began.elapsed() < Duration::from_secs(300), "it never came");
                let (_, took) = timed(|| d.step(Input::default(), DT / 10.0));
                longest = longest.max(took);
                std::thread::sleep(Duration::from_millis(16));
            }
            eprintln!(
                "  {} came in {:.1} s, the longest step {:.1} ms",
                d.name,
                began.elapsed().as_secs_f64(),
                longest.as_secs_f64() * 1000.0
            );
        };
        let c = d.career.as_mut().unwrap();
        let rep = c.save.rep;
        let car = "car_bmw_m3e30evo2_1988".to_string();
        c.save.cars.push(car.clone());
        // Its pops all the way up: heard as it drives out.
        let loud = crate::career::Exhaust {
            steps: [crate::career::Exhaust::STEPS, 0, 0, 0],
        };
        c.save.exhausts.insert(car.clone(), loud);
        let mut clock = Clock::new(DAY_NIGHT.1);
        let mut heard = false;
        for s in some {
            let f = s.at.forward;
            // Driven in from 25 m out of its door.
            let out: [f32; 3] = std::array::from_fn(|k| s.at.trans[k] + 25.0 * f[k]);
            arrive(&mut d, out, s.heading() + 180.0);
            assert!(!says(&d, "SAFEHOUSE"), "{}", s.tag);
            let gas = Input::keys(true, false, false, false);
            let mut seconds = 0.0;
            while d.safehouse().is_none() && seconds < 10.0 {
                d.step(gas, DT);
                seconds += DT;
            }
            if d.safehouse().is_none() {
                // Something stands 25 m out of it: not the way in there.
                eprintln!("{}: not met straight on", s.tag);
                d.put(s.at.trans, s.heading());
            }
            let met = d.car.position;
            eprintln!(
                "{} ({}): met after {seconds:.1} s at {met:.1?}, its door {:.1?}",
                s.tag, s.district, s.at.trans
            );
            assert!(says(&d, &s.district) && says(&d, "SAFEHOUSE"), "{}", s.tag);

            let before = d.career.as_ref().unwrap().save.rep;
            d.career.as_mut().unwrap().save.unbanked = 1200;
            Act::Enter.on(&mut d);
            assert!(says(&d, "GARAGE") && says(&d, "BANKED") && !says(&d, "MPH"));
            assert_eq!(d.garage.as_ref().unwrap().career.save.rep, before + 1200);
            safehouse_pick(&mut d, &mut clock, Pick::Down);
            safehouse_pick(&mut d, &mut clock, Pick::Enter);
            let night = is_night(clock);
            safehouse_pick(&mut d, &mut clock, Pick::Time);
            assert!(is_night(clock) != night);
            d.step(gas, DT);
            safehouse_pick(&mut d, &mut clock, Pick::Leave);
            assert!(says(&d, "MPH") && !says(&d, "GARAGE"));
            came(&mut d);
            if let Some((_, exhaust)) = d.swap.sound.take() {
                assert_eq!(exhaust[0], 1.0, "{exhaust:?}");
                heard = true;
            }
            let door = d.car.position;
            (0..180).for_each(|_| d.step(gas, DT));
            let went = crate::pursuit::distance(door, d.car.position);
            eprintln!("  on from {door:.1?}, {went:.0} m in 3 s");
            assert!(went > 5.0, "{}: stuck at its door", s.tag);
        }
        let c = d.career.as_ref().unwrap();
        assert_eq!(c.save.rep, rep + 1200 * some.len() as i64);
        assert_eq!(c.save.car(), car);
        assert!(heard, "its engine never came");
        assert_eq!(
            d.name,
            c.progression.car(&car).map_or(&car, |o| &o.model).as_str()
        );
        // And back into the last, out in the first car: the second's part in the first's place.
        let first = d.swap.drawn_as;
        let s = some.last().unwrap();
        arrive(&mut d, s.at.trans, s.heading());
        Act::Enter.on(&mut d);
        let save = &mut d.garage.as_mut().unwrap().career.save;
        save.driven = Some(frostbite::vehicle::DEFAULT_CAR.into());
        safehouse_pick(&mut d, &mut clock, Pick::Leave);
        came(&mut d);
        assert_eq!(d.name, frostbite::vehicle::DEFAULT_CAR);
        assert!(d.swap.drawn_as.is_some() && d.swap.drawn_as != first);
        eprintln!("peak memory: {}", peak_memory());
    }

    /// A drive under the main menu, from the store `NFSH_STORE` points at: held with the
    /// menu shown; a new career started, its first starter brought and driven; paused by
    /// Start and resumed by it, paused again and quit.
    #[test]
    fn a_drive_starts_from_the_menu_pauses_and_quits() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Arc::new(Store::open(std::path::Path::new(&dir)).unwrap());
        let (scene, mut d, ..) = met(&store, "d7_sprintrace_21");
        drop(scene);
        const DT: f32 = 1.0 / 60.0;
        let extent = vk::Extent2D {
            width: 1280,
            height: 720,
        };
        let says = |d: &Driving, what: &str| {
            let labels = hud(Some(d), None, extent);
            labels.iter().any(|l| l.text.contains(what))
        };
        let (gas, back) = (
            Input::keys(true, false, false, false),
            Input::keys(false, true, false, false),
        );
        let drive = |d: &mut Driving, input: Input, seconds: f32| {
            let at = d.car.position;
            (0..(seconds / DT) as usize).for_each(|_| d.step(input, DT));
            crate::pursuit::distance(at, d.car.position)
        };
        d.menu = Some(crate::menu::Menu::main(true));
        assert!(says(&d, "> CONTINUE CAREER") && says(&d, "NEW CAREER") && !says(&d, "MPH"));
        assert_eq!(drive(&mut d, gas, 1.0), 0.0);
        assert!(!menu_pick(&mut d, Pick::Leave), "the main menu stays");
        assert!(!menu_pick(&mut d, Pick::Down));
        assert!(!menu_pick(&mut d, Pick::Enter));
        assert!(d.menu.is_none() && says(&d, "MPH"));
        let starter = crate::career::first_starter(&d.career.as_ref().unwrap().progression);
        let starter = starter.to_string();
        let began = Instant::now();
        while d.swap.coming.is_some() {
            assert!(began.elapsed() < Duration::from_secs(300), "it never came");
            d.step(Input::default(), DT / 10.0);
            std::thread::sleep(Duration::from_millis(16));
        }
        assert_eq!(d.career.as_ref().unwrap().save.car(), starter);
        let went = drive(&mut d, gas, 3.0);
        assert!(went > 1.0, "{went} m");
        Act::Pause.on(&mut d);
        assert!(says(&d, "PAUSED") && says(&d, "> RESUME") && !says(&d, "MPH"));
        assert_eq!(drive(&mut d, gas, 1.0), 0.0);
        assert!(!menu_pick(&mut d, Pick::Pause));
        assert!(d.menu.is_none());
        // Backed off whatever it drove into.
        let went = drive(&mut d, back, 3.0);
        assert!(went > 1.0, "{went} m");
        Act::Pause.on(&mut d);
        assert!(!menu_pick(&mut d, Pick::Down));
        assert!(menu_pick(&mut d, Pick::Enter), "quit");
    }

    /// The race `NFSH_RACE` names (d7_sprintrace_16 without it) raced and drawn by the
    /// clock as a window does, without one: as [`a_sprint_across_palm_city_is_driven_to_its_finish`],
    /// but each frame as long as the last took. Prints the longest frames, the zones
    /// held and the least memory the machine had left; a frame every 60 s goes to the
    /// folder `NFSH_SHOTS`, and one by the first gate. With `NFSH_ENTERED` the race is entered
    /// from a free drive, to the player's finish. As long as the race, so run on its own: `cargo test --release --
    /// --ignored --nocapture a_sprint_is_drawn`.
    #[test]
    #[ignore = "races across Palm City by the clock: 4 GiB, 10 minutes or more"]
    fn a_sprint_is_drawn_to_its_finish() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let shots = std::env::var_os("NFSH_SHOTS").map(PathBuf::from);
        let race = std::env::var("NFSH_RACE").unwrap_or_else(|_| "d7_sprintrace_16".into());
        let available = || -> u64 {
            let info = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
            (info.lines())
                .find_map(|l| l.strip_prefix("MemAvailable:")?.split_whitespace().next())
                .and_then(|kib| kib.parse::<u64>().ok())
                .map_or(0, |kib| kib >> 10)
        };
        // The program's own memory, without the GPU's.
        let own = || -> u64 {
            let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
            (status.lines())
                .find_map(|l| l.strip_prefix("RssAnon:")?.split_whitespace().next())
                .and_then(|kib| kib.parse::<u64>().ok())
                .map_or(0, |kib| kib >> 10)
        };
        crate::heap::give_back();
        let before = available();
        let loading = Instant::now();
        let store = Arc::new(Store::open(std::path::Path::new(&dir)).unwrap());
        let gpu = Gpu::new_headless().unwrap();
        let mut target = Target::new(&gpu, SIZE.0, SIZE.1).unwrap();
        let entered = std::env::var_os("NFSH_ENTERED").is_some();
        let (mut scene, mut d, first, start) = if entered {
            let (scene, d, first, start) = met(&store, &race);
            (scene, d, first, Some(start))
        } else {
            let (scene, d, first) = raced(&store, &race);
            (scene, d, first, None)
        };
        let mut fleet = Fleet::read(&store).unwrap();
        d.add_parked(&mut fleet, &mut scene, true);
        let roads = frostbite::roads::Roads::read(&store).unwrap();
        d.add_traffic(&mut fleet, &mut scene, roads);
        let times = Times::read(&store, &first, None);
        let now = times.at(Clock::new(13.0), 0.0);
        scene.grades = times.grades.concat();
        (scene.fogs, scene.fog_gradients, scene.local_light) = times.fog(0.0);
        scene.sea = times.sea.clone();
        let wanted = std::array::from_fn(|_| true);
        let mut r = renderer(&gpu, &store, &scene, Target::COLOR_FORMAT, &times, wanted).unwrap();
        (d.streaming.as_mut().unwrap())
            .draw_with(&mut r.zone, &scene)
            .unwrap();
        scene::shed_geometry(&mut scene);
        eprintln!(
            "ready to race in {:.1} s; the GPU has {} MiB",
            loading.elapsed().as_secs_f64(),
            gpu.room().1 >> 20
        );
        let mut camera = Camera::new([0.0; 3], 0.0, 0.0, SIZE.0, SIZE.1);
        if let Some(start) = start {
            d.put(start, 0.0);
            let events = d.events.as_mut().unwrap();
            events.night = !events.night;
            if d.offered().is_none() {
                d.events.as_mut().unwrap().night = false;
            }
            d.start_race();
            assert!(d.events.as_ref().unwrap().loading());
        }
        let mut racer = (!entered).then(|| Racer::new(&d));
        let over = |racer: &Option<Racer>, d: &Driving| match racer {
            Some(_) if entered => d.race.as_ref().is_none_or(|r| r.finished.is_some()),
            Some(r) => r.seconds >= 3600.0 || r.done(d),
            None => false,
        };
        let (began, mut at_gate) = (Instant::now(), false);
        let (mut frames, mut came, mut most, mut undrawn) = (Vec::new(), 0, 0, 0.0f32);
        let (mut least, mut shown) = (available(), 0.0f32);
        let mut dt = 1.0 / 60.0;
        while !over(&racer, &d) {
            let frame = Instant::now();
            assert!(began.elapsed() < Duration::from_secs(3600), "stuck");
            match &mut racer {
                Some(racer) => racer.step(&mut d, dt),
                None => {
                    d.step(Input::default(), dt);
                    if !d.events.as_ref().unwrap().loading() {
                        let longest = |f: &[f32]| f.iter().copied().fold(0.0, f32::max) * 1000.0;
                        eprintln!(
                            "on the grid after {:.1} s, the longest frame {:.1} ms; the zones held and the props' triangles: {:?}",
                            began.elapsed().as_secs_f32(),
                            longest(&frames),
                            d.streaming.as_ref().unwrap().props_held()
                        );
                        racer = Some(Racer::new(&d));
                    }
                }
            }
            for (i, instance, local) in d.instances() {
                r.zone.move_instance(i, instance, &local);
            }
            d.chase(&mut camera);
            came += usize::from(d.streaming.as_mut().unwrap().draw(&mut r.zone).is_some());
            let moves = r.zone.take_moves();
            let extent = target.color.extent;
            let pixels = target
                .render_layered(
                    |cmd| {
                        r.zone.upload_moves(cmd, &moves);
                        r.zone.shadows(cmd, &camera, &now.light);
                    },
                    |cmd| r.zone.record(cmd, &camera, extent, &now.light),
                    |cmd, inputs| r.over(cmd, &camera, extent, &now, &Overlay::default(), inputs),
                )
                .unwrap();
            let took = frame.elapsed().as_secs_f32();
            frames.push(took);
            dt = took.min(0.1);
            // The zone the player is in, drawn yet or not.
            let [x, _, z] = d.car.position;
            let here = (d.streaming.as_ref().unwrap()).zone_at([x, z]);
            let Some(racer) = &racer else {
                continue;
            };
            if !r.zone.zones().any(|n| n == here) {
                undrawn += dt;
            }
            let gate = d.race.as_ref().map(|r| r.race.gates[0].at.trans);
            let near = |g| crate::pursuit::distance(g, d.car.position) < 40.0;
            if !at_gate && gate.is_some_and(near) {
                at_gate = true;
                if let Some(dir) = &shots {
                    std::fs::create_dir_all(dir).unwrap();
                    write_png(&dir.join(format!("{race}-gate.png")), SIZE, &pixels).unwrap();
                }
            }
            if racer.seconds >= shown {
                shown += 60.0;
                let edge = |z: &u32| z & crate::streaming::EDGE == 0;
                let zones = r.zone.zones().filter(edge).count();
                most = most.max(zones);
                least = least.min(available());
                let (used, blocks) = gpu.memory();
                eprintln!(
                    "{:.0} s: {zones} zones drawn, {} MiB left (GPU {} MiB in blocks of {}, own {}, {} of it patches), at {:.0?}, {:.0} km/h",
                    racer.seconds,
                    available(),
                    used >> 20,
                    blocks >> 20,
                    own(),
                    d.streaming.as_ref().unwrap().bytes() >> 20,
                    d.car.position,
                    d.car.speed * 3.6
                );
                if let Some(dir) = &shots {
                    std::fs::create_dir_all(dir).unwrap();
                    let name = format!("{race}-{:04.0}.png", racer.seconds);
                    write_png(&dir.join(name), SIZE, &pixels).unwrap();
                }
            }
            if frames.len() % 60 == 0 {
                least = least.min(available());
            }
        }
        frames.sort_by(f32::total_cmp);
        let at = |share: f64| frames[(share * (frames.len() - 1) as f64) as usize] * 1000.0;
        eprintln!(
            "{race}: {came} zones came, {most} drawn at most, the player in one not drawn for {undrawn:.2} s; {} frames, median {:.1} ms, 99 in 100 under {:.1}, longest {:.1}; memory left {before} MiB before, {least} at the least",
            frames.len(),
            at(0.5),
            at(0.99),
            at(1.0)
        );
        if entered {
            assert!(d.race.as_ref().is_some_and(|r| r.finished.is_some()));
        } else {
            racer.unwrap().check(&d);
        }
        assert_eq!(undrawn, 0.0);
    }

    #[test]
    fn the_heat_level_shows_while_chased() {
        use crate::pursuit::{Phase, Pursuit};
        let mut p = Pursuit::default();
        let l = heat_hud(&p, 720.0).unwrap();
        assert_eq!(
            (l.text.as_str(), l.at, l.align),
            ("HEAT 1", [36.0, 72.0], Align::Left)
        );
        p.phase = Phase::Escaped;
        assert_eq!(heat_hud(&p, 720.0), None);
    }

    #[test]
    fn a_career_reads_its_bank_and_rep_at_the_top_right() {
        use crate::career::{Career, Save};
        use frostbite::progression::Progression;
        let progression = Progression {
            rep_thresholds: vec![0, 1000, 5000],
            bank_by_level: vec![0],
            rep_by_level: vec![0],
            place_scales: vec![],
            base_fine: 0,
            initial_bank: 123_456,
            cars: vec![],
            starters: vec![],
        };
        let mut save = Save::new(&progression, "car_nissan_gtr_2017");
        save.rep = 4200;
        let mut c = Career {
            save,
            path: None,
            progression,
            heat: None,
            store: None,
        };
        let labels = career_hud(&c, 1280.0, 720.0);
        let texts: Vec<_> = labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["$123,456", "REP 4,200  LV 2"]);
        assert!(
            labels
                .iter()
                .all(|l| l.align == Align::Right && l.at[0] == 1280.0 - 36.0)
        );
        c.save.bank = -1500;
        assert_eq!(career_hud(&c, 1280.0, 720.0)[0].text, "-$1,500");
    }

    #[test]
    fn the_car_driven_is_the_careers() {
        use crate::career::{Career, Save};
        use frostbite::progression::{Offer, Progression};
        let spider = Offer {
            car: "car_ferrari_458spider_2011".into(),
            folder: "car_ferrari_458italia_2014".into(),
            model: "car_ferrari_458spider_2011".into(),
            buy: 1,
            sell: 1,
            unlocks_at: 1,
        };
        let progression = Progression {
            rep_thresholds: vec![0],
            bank_by_level: vec![0],
            rep_by_level: vec![0],
            place_scales: vec![],
            base_fine: 0,
            initial_bank: 0,
            cars: vec![spider],
            starters: vec![],
        };
        let mut save = Save::new(&progression, "car_nissan_gtr_2017");
        save.cars.push("car_ferrari_458spider_2011".into());
        save.driven = Some("car_ferrari_458spider_2011".into());
        let c = Career {
            save,
            path: None,
            progression,
            heat: None,
            store: None,
        };
        let gtr = frostbite::vehicle::DEFAULT_CAR;
        let own = |s: &str| (s.to_string(), s.to_string(), s.to_string());
        // No career: the GT-R, or any car asked for, as its own model.
        assert_eq!(chosen_car(None, None), Ok(own(gtr)));
        assert_eq!(chosen_car(Some("car_a"), None), Ok(own("car_a")));
        let kept = (c, true);
        let spider = (
            "car_ferrari_458spider_2011".to_string(),
            "car_ferrari_458italia_2014".to_string(),
            "car_ferrari_458spider_2011".to_string(),
        );
        assert_eq!(chosen_car(None, Some(&kept)), Ok(spider));
        assert_eq!(chosen_car(Some(gtr), Some(&kept)), Ok(own(gtr)));
        let e = chosen_car(Some("car_ford_mustang_1965"), Some(&kept)).unwrap_err();
        assert!(e.contains("isn't owned"), "{e}");
        // A new career doesn't refuse, and drives its own car by default.
        let new = (kept.0, false);
        assert!(chosen_car(Some("car_ford_mustang_1965"), Some(&new)).is_ok());
        assert_eq!(
            chosen_car(None, Some(&new)).unwrap().0,
            "car_ferrari_458spider_2011"
        );
    }

    #[test]
    fn textures_upload_in_the_packs_order_those_not_found_last() {
        let at = |cas, offset| {
            Some(frostbite::Location {
                cas: frostbite::CasRef {
                    patch: false,
                    package: 0,
                    cas,
                },
                offset,
                size: 1,
            })
        };
        let chunks = [at(1, 0), None, at(0, 9), at(0, 2)];
        assert_eq!(pack_order(&chunks), [3, 2, 0, 1]);
    }

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn the_rain_looks_fog_is_sent_in_steps_with_its_sky_light_kept() {
        let night = lighting::Fog {
            enable: true,
            start: 50.0,
            end: 3200.0,
            curve: [0.0, 0.0, 1.0, 0.0],
            ..lighting::Fog::NONE
        };
        let rain = lighting::Fog {
            start: 25.0,
            end: 400.0,
            ..night
        };
        let mut fogs = [lighting::Fog::NONE; N];
        let mut rain_fogs = [lighting::Fog::NONE; N];
        (fogs[1], rain_fogs[1]) = (night, rain);
        let times = Times {
            names: lighting::TIMES.map(|t| t.0),
            lightings: [Lighting::FALLBACK; N],
            skies: [None, None, None, None],
            grades: std::array::from_fn(|_| Vec::new()),
            fogs,
            rain_fogs,
            probes: [None; N],
            bounces: [0.0; N],
            locals: [const { None }; N],
            day: None,
            sea: None,
        };
        let (mut dry, _, _) = times.fog(0.0);
        // The scene's sky light, which the blend must keep.
        dry[1].probe[0] = [0.5, 0.5, 0.5, 1.0];
        dry[1].grid_size = [2.0, 2.0, 2.0, 0.0];
        let mut r = RainFog::new(&dry);
        // The first frame sends them; then nothing until the look moves a step.
        let first = r.next(&times, 0.0).unwrap();
        assert_eq!(first, dry);
        assert!(r.next(&times, 0.0).is_none());
        assert!(r.next(&times, RainFog::STEP / 2.0).is_none());
        let half = r.next(&times, 0.5).unwrap();
        assert_eq!(half[1].ramp[..2], [37.5, 1800.0]);
        assert_eq!(
            (half[1].probe, half[1].grid_size),
            (dry[1].probe, dry[1].grid_size)
        );
        // Days with no rain fog stay as they were.
        assert_eq!(half[0], dry[0]);
        // Either end is always reached, however small the last move.
        assert!(r.next(&times, 1.0).is_some());
        assert!(r.next(&times, 1.0).is_none());
        let full = r.next(&times, 1.0 - RainFog::STEP / 2.0);
        assert!(full.is_none());
        assert_eq!(
            r.next(&times, f32::NAN).unwrap()[1].ramp[..2],
            [50.0, 3200.0]
        );
        // The full look's fog, as made at the start (a held `--weather`).
        let (wet, _, _) = times.fog(1.0);
        assert_eq!(wet[1].ramp[..2], [25.0, 400.0]);
    }

    #[test]
    fn by_day_heats_day_sets_the_look_and_by_night_the_clock_does() {
        use frostbite::daynight::{Day, Look};
        let look = |t: usize| Look {
            database: format!("Day{t}"),
            environment: lighting::TIMES[t].1.into(),
            weight: 1.0,
        };
        let day = Day::new(120.0, vec![look(3), look(0), look(2)]).unwrap();
        let seed = (0..).find(|&s| day.pick(s, 0) != day.pick(s, 1)).unwrap();
        let heat = HeatDay {
            day,
            times: vec![3, 0, 2],
            seed,
        };
        let times = Times {
            names: lighting::TIMES.map(|t| t.0),
            lightings: [Lighting::FALLBACK; N],
            skies: [None, None, None, None],
            grades: std::array::from_fn(|_| Vec::new()),
            fogs: [lighting::Fog::NONE; N],
            rain_fogs: [lighting::Fog::NONE; N],
            probes: [None; N],
            bounces: [0.0; N],
            locals: [const { None }; N],
            day: Some(heat),
            sea: None,
        };
        let first = times.day.as_ref().unwrap().at(0.0).0;
        let noon = times.at(Clock::new(13.0), 0.0);
        assert_eq!(noon.light.grade, (first as u32, first as u32, 0.0));
        assert_eq!(
            noon.label,
            format!("Heat's day, {}", lighting::TIMES[first].0)
        );
        // Two hours on, the next look; half a change before that, both.
        let next = times.day.as_ref().unwrap().at(7200.0).0;
        assert_ne!(next, first);
        assert_eq!(
            times.at(Clock::new(13.0), 7200.0).light.grade.0,
            next as u32
        );
        let changing = times.at(Clock::new(13.0), 7200.0 - 15.0);
        assert_eq!(changing.light.grade, (first as u32, next as u32, 0.5));
        // By night the clock's look, tealnight, whatever Heat's day would show; and a
        // pursuit started then reads the night's table.
        let night = times.at(Clock::new(2.0), 7200.0);
        let (shown, _, share) = night.light.grade;
        assert_eq!((shown, share, night.label.as_str()), (1, 0.0, "tealnight"));
        assert!(is_night(Clock::new(2.0)) && !is_night(Clock::new(13.0)));
    }

    #[test]
    fn the_clock_runs_a_game_day_in_its_minutes() {
        let noon = Clock::new(12.0);
        assert_eq!(clock_after(noon, 0.0, 1e6), noon);
        // Two real minutes a day: a real minute is twelve hours.
        assert!((clock_after(noon, 2.0, 60.0).hours - 0.0).abs() < 1e-4);
        assert!((clock_after(noon, 2.0, 30.0).hours - 18.0).abs() < 1e-4);
    }

    #[test]
    fn options_take_a_store_a_zone_and_flags() {
        let o = options(&args("D:/store 495 --shot z.png --vsync --night")).unwrap();
        assert_eq!(
            (o.store, o.zone.as_str()),
            (PathBuf::from("D:/store"), "495")
        );
        assert_eq!(
            (o.shot, o.vsync, o.clock),
            (Some(PathBuf::from("z.png")), true, Clock::new(2.0))
        );
        let o = options(&args("store levels/mainlevel/worldart_zs_12")).unwrap();
        assert_eq!(
            (o.shot, o.vsync, o.clock, o.camera),
            (None, false, Clock::new(13.0), None)
        );
        // One ring of zones around it unless told otherwise.
        assert_eq!(o.rings, 1);
        let o = options(&args("store 494 --rings 0")).unwrap();
        assert_eq!(o.rings, 0);
        assert_eq!(options(&args("store 494 --rings 2")).unwrap().rings, 2);
        assert!(options(&args("store 494 --rings -1")).is_none());
        assert!(options(&args("store 494 --rings")).is_none());
        let o = options(&args("store 495 --camera 1,2.5,-3,90,-10")).unwrap();
        assert_eq!(o.camera, Some([1.0, 2.5, -3.0, 90.0, -10.0]));
        assert!(options(&args("store 495 --camera 1,2,3,4")).is_none());
        assert!(options(&args("store 495 --camera 1,2,3,4,x")).is_none());
        assert!(options(&args("store 495 --camera 1,2,3,4,NaN")).is_none());
        // The sky is on unless turned off; a viewer that can switch times wants both.
        let o = options(&args("store 495 --night --no-sky")).unwrap();
        assert!(o.no_sky);
        assert_eq!(Times::wanted(&o, true), [false; N]);
        // Times are midday, tealnight, morning, overcast (lighting::TIMES).
        let o = options(&args("store 495 --night")).unwrap();
        assert!(!o.no_sky);
        assert_eq!(o.clock, Clock::new(2.0));
        assert_eq!(Times::wanted(&o, false), [false, true, false, false]);
        assert_eq!(Times::wanted(&o, true), [true; N]);
        let o = options(&args("store 495")).unwrap();
        assert_eq!((o.clock, o.day_minutes), (Clock::new(13.0), 0.0));
        assert_eq!(Times::wanted(&o, false), [true, false, false, false]);
        // Between two times, both their skies; a running clock wants them all.
        let o = options(&args("store 495 --time 17:00")).unwrap();
        assert_eq!(Times::wanted(&o, false), [true, false, true, false]);
        let o = options(&args("store 495 --time 17:00 --day-minutes 2")).unwrap();
        assert_eq!(o.day_minutes, 2.0);
        assert_eq!(Times::wanted(&o, false), [true; N]);
        // Heat's day picks any of its looks: all are wanted. It starts by day, or
        // by night with --night; it runs on its own hold, not a clock's.
        let o = options(&args("store 495 --heat-day 7")).unwrap();
        assert_eq!((o.heat_day, o.clock), (Some(7), Clock::new(13.0)));
        assert_eq!(Times::wanted(&o, false), [true; N]);
        let o = options(&args("store 495 --heat-day 7 --night")).unwrap();
        assert!(is_night(o.clock));
        for bad in [
            "--time 25:00",
            "--time",
            "--night --time 13:00",
            "--day-minutes -1",
            "--day-minutes NaN",
            "--heat-day",
            "--heat-day -1",
            "--heat-day 1 --time 13:00",
            "--heat-day 1 --day-minutes 2",
        ] {
            assert!(
                options(&args(&format!("store 495 {bad}"))).is_none(),
                "{bad}"
            );
        }
        let o = options(&args("store 495 --path p.path --headless --night")).unwrap();
        assert_eq!((o.path, o.headless), (Some(PathBuf::from("p.path")), true));
        let o = options(&args("store 495 --path p.path")).unwrap();
        assert_eq!((o.path, o.headless), (Some(PathBuf::from("p.path")), false));
        // A path is not a screenshot, and only a path is drawn headless.
        assert!(options(&args("store 495 --path p.path --shot z.png")).is_none());
        assert!(options(&args("store 495 --headless")).is_none());
        assert!(options(&args("store 495 --path")).is_none());
        // Frames are written by a headless path only.
        let o = options(&args("store 495 --path p.path --headless --frames out")).unwrap();
        assert_eq!(o.frames, Some(PathBuf::from("out")));
        assert!(options(&args("store 495 --path p.path --frames out")).is_none());
        assert!(options(&args("store 495 --shot z.png --frames out")).is_none());
        assert!(options(&args("store 495 --path p.path --headless --frames")).is_none());
        // A car is driven in the window or a shot, not along a path.
        assert!(
            options(&args("store 495 --drive --shot z.png"))
                .unwrap()
                .drive
        );
        assert!(!options(&args("store 495")).unwrap().drive);
        assert!(options(&args("store 495 --drive --path p.path")).is_none());
        // The chase camera swings round the car only when there is one.
        let o = options(&args("store 495 --drive --orbit 90 --shot z.png")).unwrap();
        assert_eq!(o.orbit, 90.0);
        assert!(!o.burst);
        assert!(
            options(&args("store 495 --drive --burst --shot z.png"))
                .unwrap()
                .burst
        );
        assert!(options(&args("store 495 --burst")).is_none());
        // The weather held by its name; only a driven car smokes.
        use frostbite::weather::Rain;
        assert_eq!(o.weather, None);
        let o = options(&args(
            "store 495 --drive --smoke --weather drizzle --shot z.png",
        ))
        .unwrap();
        assert_eq!((o.weather, o.smoke), (Some(Rain::Drizzle), true));
        assert!(!o.after_rain);
        let o = options(&args("store 495 --weather postrain --shot z.png")).unwrap();
        assert_eq!((o.weather, o.after_rain), (Some(Rain::None), true));
        assert!(options(&args("store 495 --weather snow")).is_none());
        assert!(options(&args("store 495 --smoke --shot z.png")).is_none());
        // Only a driven shot waits, and not for ever.
        let o = options(&args("store 495 --drive --after 3.5 --shot z.png")).unwrap();
        assert_eq!(o.after, 3.5);
        assert!(options(&args("store 495 --drive --after 3.5")).is_none());
        assert!(options(&args("store 495 --after 3.5 --shot z.png")).is_none());
        assert!(options(&args("store 495 --drive --after inf --shot z.png")).is_none());
        // A soak is a drive, seeded, neither a shot nor under the menu.
        let o = options(&args("store 495 --drive --cop --soak 90 --seed 4")).unwrap();
        assert_eq!((o.soak, o.seed), (Some(90.0), 4));
        assert_eq!(
            options(&args("store 495 --drive --soak 1")).unwrap().seed,
            1
        );
        assert!(options(&args("store 495 --soak 90")).is_none());
        assert!(options(&args("store 495 --drive --seed 4")).is_none());
        assert!(options(&args("store 495 --drive --soak 0")).is_none());
        assert!(options(&args("store 495 --drive --soak 5 --menu")).is_none());
        assert!(options(&args("store 495 --drive --soak 5 --shot z.png")).is_none());
        assert!(options(&args("store 495 --orbit 90")).is_none());
        assert!(options(&args("store 495 --drive --orbit x")).is_none());
        // A car is chosen only to drive it, by its name in lower case.
        let o = options(&args("store 495 --drive --car Car_Ford_Mustang_1965")).unwrap();
        assert_eq!(o.car.as_deref(), Some("car_ford_mustang_1965"));
        assert!(options(&args("store 495 --car car_a")).is_none());
        assert!(options(&args("store 495 --drive --car")).is_none());
        assert_eq!(options(&args("store 495 --drive")).unwrap().car, None);
        let o = options(&args(
            "store 544 --drive --race d7_circuitrace_01 --shot z.png",
        ))
        .unwrap();
        assert_eq!(o.race.as_deref(), Some("d7_circuitrace_01"));
        assert!(options(&args("store 544 --race d7_circuitrace_01")).is_some());
        assert!(options(&args("store 544 --race r --path p.path")).is_none());
        assert!(options(&args("store 544 --drive --race")).is_none());
        // Only a driven car is chased.
        assert!(
            options(&args("store 495 --drive --cop --shot z.png"))
                .unwrap()
                .cop
        );
        assert!(!options(&args("store 495 --drive")).unwrap().cop);
        // A pursuit's least heat, 1 to 5, with a chase only.
        let heat = |a: &str| options(&args(a)).map(|o| o.heat);
        assert_eq!(heat("store 495 --drive --cop --heat 5"), Some(Some(5)));
        assert_eq!(heat("store 495 --drive --cop"), Some(None));
        assert_eq!(heat("store 495 --drive --heat 3"), None);
        assert_eq!(heat("store 495 --drive --cop --heat 0"), None);
        assert_eq!(heat("store 495 --drive --cop --heat 6"), None);
        assert_eq!(heat("store 495 --drive --cop --heat"), None);
        assert!(
            options(&args("store 495 --garage --shot z.png"))
                .unwrap()
                .garage
        );
        assert!(!options(&args("store 495")).unwrap().garage);
        assert!(options(&args("store 495 --garage --drive")).is_none());
        assert!(options(&args("store 495 --garage --path p.path")).is_none());
        assert!(options(&args("store 494 --drive --menu")).unwrap().menu);
        assert!(!options(&args("store 494 --drive")).unwrap().menu);
        assert!(options(&args("store 494 --menu")).is_none());
        assert!(options(&args("store 494 --drive --map")).unwrap().map);
        assert!(options(&args("store 494 --map")).is_none());
        let o = options(&args("store 494 --drive --waypoint 10,-20.5")).unwrap();
        assert_eq!(o.waypoint, Some([10.0, -20.5]));
        assert!(options(&args("store 494 --waypoint 10,20")).is_none());
        assert!(options(&args("store 494 --drive --waypoint 10")).is_none());
        assert!(options(&args("store 495 --cop")).is_none());
        // A missing value, an unknown flag, or the wrong number of arguments.
        assert!(options(&args("store 495 --shot")).is_none());
        assert!(options(&args("store 495 --fast")).is_none());
        assert!(options(&args("store")).is_none());
        assert!(options(&args("store 495 extra")).is_none());
    }

    #[test]
    fn frames_are_named_in_order() {
        assert_eq!(
            [frame_name(0), frame_name(7), frame_name(1199)],
            ["00000.png", "00007.png", "01199.png"]
        );
    }

    #[test]
    fn the_disk_line_gives_mebibytes_and_reads() {
        assert_eq!(
            disk_line(3 << 19, 7),
            "1.5 MiB read from the store in 7 reads"
        );
    }

    #[test]
    fn the_title_shows_rate_and_times() {
        assert_eq!(
            frame_title("nfsh: z", &[4.0, 6.0], &[1.0, 2.0]),
            "nfsh: z | 200 FPS, 5.00 ms (GPU 1.50 ms)"
        );
        assert_eq!(frame_title("t", &[10.0], &[]), "t | 100 FPS, 10.00 ms");
    }
}
