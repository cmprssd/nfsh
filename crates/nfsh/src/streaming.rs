//! `view --drive`: the world round the car, streamed by zone. The art zones
//! near the car, and near where it is heading, are read and decoded on a thread of their
//! own, one at a time, nearest first, each into a [`Patch`] to drive on and then, once a
//! window draws them ([`Streaming::draw_with`]), what draws it; those left behind are
//! dropped. The frame loop only asks and takes what is done ([`Streaming::tick`],
//! [`Streaming::draw`]): it never waits on a read. DECISIONS "The world streams round the
//! car". A race entered on the way has its props read there too, for the zones held and
//! those that come ([`Streaming::race`]), and a car picked in a safehouse its parts and
//! sound ([`Streaming::car`]).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::Instant;

use frostbite::audio::EngineSound;
use frostbite::fitting::Bought;
use frostbite::level::{ART_ZONE, Level, Streamer, WORLD_ART, Zone, add_within};
use frostbite::mesh::Meshes;
use frostbite::store::Store;
use frostbite::terrain::{Chunks, GroundWalk, Tree};
use frostbite::texture::{Asset, Textures};
use frostbite::zonegrid::Outline;
use nfsh_render::scene::{self, Scene};
use nfsh_render::zone::{DetailTextures, Loaded, Trash, ZoneMaker, ZoneRenderer};

use crate::career::Exhaust;
use crate::drive::{Fitted, Patch, Surface};
use crate::level::SUPERBUNDLE;
use crate::view::{GROUND_SPACING, ROAD_MARGIN, build, pack_order};

/// How near a zone's outline comes to the car, or to where it will be in [`LOOK`]
/// seconds, for its ground to be asked for, in metres.
const AHEAD: f32 = 500.0;
/// How far from both it is dropped: past [`AHEAD`], so a car turning about on a
/// border doesn't load a zone again and again.
const BEHIND: f32 = 750.0;
/// How far ahead of the car, in seconds at its speed, the zones are asked for.
const LOOK: f32 = 5.0;
/// How far the car moves between two looks at which zones are near, in metres.
const LOOK_EVERY: f32 = 16.0;
/// The threads that decode a streamed zone's meshes: one, the game needing the rest.
const WORKERS: usize = 1;

/// The most zones held, the farthest dropped first: what 7.6 GiB shared with the GPU has
/// room for (DECISIONS "The zones round the start are drawn each from its own buffers").
const MOST: usize = 12;
/// The room in the GPU's memory a zone is asked for with, in bytes: most take less; the
/// densest met took 558 MiB, which what [`full`] leaves has room for.
const NEXT: u64 = 400 << 20;
/// The frames after a zone is dropped for its memory until that has come back: no frame
/// in flight reads it, and the thread has freed it.
const SETTLE: u32 = 30;
/// How much nearer than the farthest of those held a zone is to take its place, in
/// metres, so that two as far don't take turns.
const NEARER: f32 = 100.0;

/// What the frame loop asks of the thread.
enum Ask {
    /// To read this zone, and to draw it beside those held, with a maker.
    Zone(usize, Vec<u32>),
    /// To read a race's props over these patches, and the first time to draw them beside
    /// the zones held.
    Props(Props, Vec<(usize, Arc<Patch>)>, Vec<u32>),
    /// To read a car, and to draw it as this beside those held.
    Car(u32, Wanted, Vec<u32>),
    /// To make what draws the zones from now on.
    Draw(Box<ZoneMaker>),
    /// To drop this: freeing a zone's patch, or what drew it, takes milliseconds.
    Free(Arc<Surface>),
    Trash(Vec<Trash>),
}

/// What the thread tells of the zone asked for.
enum Done {
    Ground(Result<Arc<Patch>, String>),
    /// The props of the race drawn as this, over each zone asked for.
    Props(u32, Result<Over, String>),
    /// The car asked for as this.
    Car(u32, Result<Box<NewCar>, String>),
    /// No more comes of it: drawn, or why not.
    Over(Result<(), String>),
}

/// A race's props: the partition that places them ([`frostbite::race::partition`]), and
/// what they are drawn as beside the zones, [`RACE`] and the race's number in the drive.
#[derive(Clone)]
pub struct Props {
    partition: String,
    key: u32,
}

/// A car to drive from now on: its model's folder and model
/// ([`frostbite::vehicle::read_in`]), the exhaust customisation a career keeps for it
/// and the parts bought for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    pub folder: String,
    pub model: String,
    pub kept: Option<Exhaust>,
    pub bought: Bought,
}

/// A car read to drive from now on ([`Streaming::car`]): put together, its instances
/// those of the part it is drawn as; and its engine's sound with its exhaust
/// customisation ([`crate::view::exhaust_of`]), where that could be read.
#[derive(Debug)]
pub struct NewCar {
    pub fitted: Fitted,
    pub sound: Option<(EngineSound, [f32; 4])>,
}

/// The patch of a race's props over each zone.
type Over = Vec<(usize, Patch)>;

/// What the thread was asked for and is on.
#[derive(Clone, Copy, PartialEq)]
enum Asked {
    Zone(usize),
    Props,
    Car(u32),
}

/// Reads zones, and makes what draws them, on the [`Streaming`]'s thread.
pub trait Zones: Send + 'static {
    /// The zone's patch, and what it draws when it is to be `drawn`.
    fn read(&mut self, zone: usize, drawn: bool) -> Result<(Patch, Option<Scene>), String>;
    /// The patch of `props` over each of `under`, and what draws all of them when they are
    /// to be `drawn` and haven't been.
    fn props(
        &mut self,
        props: &Props,
        under: &[(usize, Arc<Patch>)],
        drawn: bool,
    ) -> Result<(Over, Option<Scene>), String>;
    /// The car `wanted`, and what draws it when it is to be `drawn`; none read here.
    fn car(&mut self, wanted: &Wanted, drawn: bool) -> Result<(NewCar, Option<Scene>), String> {
        let _ = (wanted, drawn);
        Err("no cars read here".into())
    }
    /// Hands what `scene` draws to the renderer, beside the zones `held`.
    fn draw(
        &mut self,
        maker: &mut ZoneMaker,
        zone: usize,
        scene: Scene,
        held: &[u32],
    ) -> Result<(), String>;
}

/// A zone held, and its patch.
struct Held {
    zone: usize,
    patch: Arc<Patch>,
    /// The race's props over it, once read; without a race, none.
    props: Option<Arc<Patch>>,
}

/// The car picked to drive from now on, on its way ([`Streaming::car`]).
#[derive(Default)]
struct Cars {
    /// How many were asked for: each is drawn as [`CAR`] and its number.
    count: u32,
    /// What draws the car driven, when it is one of these; the one asked for and not yet
    /// come; one not yet asked of the thread.
    drawn: Option<u32>,
    coming: Option<u32>,
    wanted: Option<(u32, Wanted)>,
    /// The car read, until its part is taken in; whether it has been.
    read: Option<NewCar>,
    landed: bool,
    /// The car come, and what draws it, or why it didn't, for the drive to take.
    done: Option<Result<(u32, NewCar), String>>,
}

/// The zones round the car.
pub struct Streaming {
    /// Every zone's outline, by its index in the streamer.
    outlines: Vec<Outline>,
    /// The zones bordering each ([`Streamer::borders`]): as near as [`AHEAD`] from within
    /// it, however far, as a drive's start draws them.
    borders: Vec<Vec<usize>>,
    /// Those the drive started with, and those held now.
    home: Vec<usize>,
    held: Vec<Held>,
    /// The zones that couldn't be read: not asked for again.
    lost: Vec<usize>,
    /// The zone, or the props, being read or made.
    asked: Option<Asked>,
    /// The race whose props are in, or to come, how many races had theirs, and whether the
    /// surface is to be made again for the last one's having gone.
    race: Option<Props>,
    races: u32,
    left: bool,
    cars: Cars,
    /// Where the last look was from.
    looked: Option<[f32; 2]>,
    /// Whether the zones are drawn as they come ([`Streaming::draw_with`]), and the
    /// start's [`EDGE`] parts still drawn.
    drawing: bool,
    edges: Vec<u32>,
    /// Whether the GPU has no room for another zone ([`full`]), and the frames left until
    /// that is known again after one came, or was dropped to make room.
    full: bool,
    settling: u32,
    ask: Sender<Ask>,
    done: Receiver<Done>,
    /// The crash recordings of what breaks in the zones held, read as they come.
    pub crashes: Option<crate::crash::Recordings>,
    thread: Option<JoinHandle<()>>,
}

impl Streaming {
    /// Streams the zones of `outlines`, bordering each other as `borders` says, read by `zones` on a thread of its own, starting
    /// with `surface`'s patches, of the zones `home` in their order ([`start`]). Dropped,
    /// it waits for the thread to be done with the zone it is on: drop the renderer
    /// first, which a zone being made would otherwise wait for.
    pub fn new(
        outlines: Vec<Outline>,
        borders: Vec<Vec<usize>>,
        surface: &Surface,
        home: &[usize],
        mut zones: impl Zones,
    ) -> Self {
        let (ask, asked) = mpsc::channel::<Ask>();
        let (tell, done) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut maker = None;
            for ask in asked {
                match ask {
                    Ask::Zone(zone, held) => {
                        let (patch, scene) = match zones.read(zone, maker.is_some()) {
                            Ok((patch, scene)) => (Ok(Arc::new(patch)), scene),
                            Err(e) => (Err(e), None),
                        };
                        // Driven on before it is drawn.
                        let _ = tell.send(Done::Ground(patch));
                        let drawn = match (&mut maker, scene) {
                            (Some(m), Some(scene)) => zones.draw(m, zone, scene, &held),
                            _ => Ok(()),
                        };
                        let _ = tell.send(Done::Over(drawn));
                    }
                    Ask::Props(props, under, held) => {
                        let (patches, scene) = match zones.props(&props, &under, maker.is_some()) {
                            Ok((patches, scene)) => (Ok(patches), scene),
                            Err(e) => (Err(e), None),
                        };
                        let _ = tell.send(Done::Props(props.key, patches));
                        let drawn = match (&mut maker, scene) {
                            (Some(m), Some(scene)) => {
                                zones.draw(m, props.key as usize, scene, &held)
                            }
                            _ => Ok(()),
                        };
                        let _ = tell.send(Done::Over(drawn));
                    }
                    Ask::Car(key, wanted, held) => {
                        let (car, scene) = match zones.car(&wanted, maker.is_some()) {
                            Ok((car, scene)) => (Ok(car), scene),
                            Err(e) => (Err(e), None),
                        };
                        let _ = tell.send(Done::Car(key, car.map(Box::new)));
                        let drawn = match (&mut maker, scene) {
                            (Some(m), Some(scene)) => zones.draw(m, key as usize, scene, &held),
                            _ => Ok(()),
                        };
                        let _ = tell.send(Done::Over(drawn));
                    }
                    Ask::Draw(m) => maker = Some(*m),
                    Ask::Free(surface) => drop(surface),
                    Ask::Trash(trash) => drop(trash),
                }
            }
        });
        let held = (home.iter().zip(surface.patches()))
            .map(|(&zone, patch)| Held {
                zone,
                patch: patch.clone(),
                props: None,
            })
            .collect();
        Self {
            outlines,
            borders,
            home: home.to_vec(),
            held,
            lost: Vec::new(),
            asked: None,
            race: None,
            races: 0,
            left: false,
            cars: Cars::default(),
            looked: None,
            drawing: false,
            edges: Vec::new(),
            full: false,
            settling: 0,
            ask,
            done,
            crashes: None,
            thread: Some(thread),
        }
    }

    /// Draws the zones that come from now on in `renderer`, which draws `scene`, the one
    /// the drive started with: before the first [`Streaming::tick`].
    pub fn draw_with(
        &mut self,
        renderer: &mut ZoneRenderer,
        scene: &Scene,
    ) -> nfsh_render::Result<()> {
        let maker = renderer.zone_maker(scene, scene::lights_by_zone(scene))?;
        self.edges = renderer.zones().filter(|z| z & EDGE != 0).collect();
        self.drawing = self.ask.send(Ask::Draw(Box::new(maker))).is_ok();
        Ok(())
    }

    /// From the next [`Streaming::tick`] on, the props the partition `race` places stand in
    /// the zones held and those that come, once read; with none, the last race's go.
    pub fn race(&mut self, race: Option<String>) {
        for h in &mut self.held {
            self.left |= h.props.take().is_some();
        }
        self.race = race.map(|partition| {
            self.races += 1;
            Props {
                partition,
                key: RACE | self.races,
            }
        });
    }

    /// From the next [`Streaming::tick`] on, reads the car `wanted` and makes what draws it
    /// beside the zones; once it is drawn, [`Streaming::take_car`] gives it, and what drew
    /// the car before, if it was one of these, is dropped. A car asked for before that
    /// one came is not given.
    pub fn car(&mut self, wanted: Wanted) {
        self.cars.count += 1;
        self.cars.wanted = Some((CAR | self.cars.count, wanted));
    }

    /// The car asked for, and what draws it ([`Self::move_in`]), once it has come; or why
    /// it couldn't.
    pub fn take_car(&mut self) -> Option<Result<(u32, NewCar), String>> {
        self.cars.done.take()
    }

    /// The car read, once what draws it has been taken in: given.
    fn land(&mut self) {
        let c = &mut self.cars;
        if c.landed && c.read.is_some() {
            let (Some(car), Some(key)) = (c.read.take(), c.coming.take()) else {
                return;
            };
            c.landed = false;
            c.drawn = Some(key);
            c.done = Some(Ok((key, car)));
        }
    }

    /// Once a frame, after the tick and before the frame's moves are taken: `renderer`
    /// takes in a piece of the zone that is coming and draws no more those left behind.
    /// The zone drawn from this frame on, if one came.
    pub fn draw(&mut self, renderer: &mut ZoneRenderer) -> Option<u32> {
        if !self.drawing {
            return None;
        }
        let (came, trash) = renderer.advance();
        if let Some(zone) = came {
            // The start's share of it, which it draws itself.
            self.edges.retain(|&e| e != zone | EDGE);
            if self.cars.coming == Some(zone) {
                self.cars.landed = true;
                self.land();
            }
        }
        let drawn = self.drawn();
        let gone: Vec<u32> = (renderer.zones()).filter(|z| !drawn.contains(z)).collect();
        for zone in gone {
            renderer.drop_zone(zone);
        }
        let (held, has) = renderer.room();
        self.full = full(held, has);
        if !trash.is_empty() {
            // With the thread gone it is dropped here.
            let _ = self.ask.send(Ask::Trash(trash));
        }
        came
    }

    /// What is drawn, or is to be once it has come: the zones held, the start's edges and
    /// the race's props.
    fn drawn(&self) -> Vec<u32> {
        (self.held.iter().map(|h| h.zone as u32))
            .chain(self.edges.iter().copied())
            .chain(self.race.as_ref().map(|r| r.key))
            .chain(self.cars.drawn)
            .chain(self.cars.coming)
            .collect()
    }

    /// Asks for the car wanted, if one is.
    fn ask_car(&mut self) {
        let Some((key, wanted)) = self.cars.wanted.take() else {
            return;
        };
        let held = self.drawn();
        if self.ask.send(Ask::Car(key, wanted, held)).is_ok() {
            self.asked = Some(Asked::Car(key));
            self.cars.coming = Some(key);
            (self.cars.read, self.cars.landed) = (None, false);
        } else {
            self.cars.done = Some(Err("the streaming thread is gone".into()));
        }
    }

    /// Asks for the race's props over the zones held without them.
    fn ask_props(&mut self) {
        let Some(race) = &self.race else {
            return;
        };
        let bare: Vec<_> = (self.held.iter().filter(|h| h.props.is_none()))
            .map(|h| (h.zone, h.patch.clone()))
            .collect();
        if bare.is_empty() {
            return;
        }
        let ask = Ask::Props(race.clone(), bare, self.drawn());
        if self.ask.send(ask).is_ok() {
            self.asked = Some(Asked::Props);
        }
    }

    /// The car is at `at` (x, z), moving at `velocity` m/s: takes the zone that has been
    /// read, drops those left behind and asks for the next. The new surface when any came
    /// or went, for every car to stand on.
    pub fn tick(&mut self, at: [f32; 2], velocity: [f32; 2]) -> Option<Surface> {
        if !at.iter().chain(&velocity).all(|v| v.is_finite()) {
            return None;
        }
        let mut changed = std::mem::take(&mut self.left);
        if changed {
            self.looked = None;
        }
        loop {
            match (self.done.try_recv(), self.asked) {
                (Ok(Done::Ground(Ok(patch))), Some(Asked::Zone(zone))) => {
                    if let Some(c) = &self.crashes {
                        c.want(patch.crash_sounds());
                    }
                    self.held.push(Held {
                        zone,
                        patch,
                        props: None,
                    });
                    self.looked = None;
                    changed = true;
                }
                (Ok(Done::Ground(Err(e))), Some(Asked::Zone(zone))) => {
                    eprintln!("  zone {zone} left out: {e}");
                    self.lost.push(zone);
                }
                (Ok(Done::Props(key, patches)), _) => {
                    // Of a race left since, they are dropped.
                    if self.race.as_ref().is_some_and(|r| r.key == key) {
                        match patches {
                            Ok(patches) => {
                                for (zone, patch) in patches {
                                    if let Some(c) = &self.crashes {
                                        c.want(patch.crash_sounds());
                                    }
                                    if let Some(h) = self.held.iter_mut().find(|h| h.zone == zone) {
                                        h.props = Some(Arc::new(patch));
                                    }
                                }
                                self.looked = None;
                                changed = true;
                            }
                            Err(e) => {
                                eprintln!("  the race's props left out: {e}");
                                self.race = None;
                            }
                        }
                    }
                }
                (Ok(Done::Car(key, car)), _) if self.cars.coming == Some(key) => match car {
                    // Given once what draws it is taken in.
                    Ok(car) if self.drawing => self.cars.read = Some(*car),
                    Ok(car) => {
                        self.cars.coming = None;
                        self.cars.done = Some(Ok((key, *car)));
                    }
                    Err(e) => {
                        self.cars.coming = None;
                        self.cars.done = Some(Err(e));
                    }
                },
                (Ok(Done::Over(drawn)), Some(asked)) => {
                    if let Err(e) = drawn {
                        match asked {
                            Asked::Zone(zone) => eprintln!("  zone {zone} not drawn: {e}"),
                            Asked::Props => eprintln!("  the race's props not drawn: {e}"),
                            Asked::Car(key) => {
                                if self.cars.coming == Some(key) {
                                    self.cars.read = None;
                                    self.cars.coming = None;
                                    self.cars.done = Some(Err(format!("not drawn: {e}")));
                                }
                            }
                        }
                    }
                    self.asked = None;
                    self.looked = None;
                    if self.drawing {
                        // Until [`Streaming::draw`] has seen what it took.
                        self.settling = 2;
                    }
                }
                (Ok(_), _) => {}
                // The thread panicked on it: no more come.
                (Err(TryRecvError::Disconnected), _) if !changed => return None,
                (Err(_), _) => break,
            }
        }
        self.land();
        // Before the next zone: the car is waited for; the props are few, and wanted
        // where the race is.
        if self.asked.is_none() {
            self.ask_car();
        }
        if self.asked.is_none() {
            self.ask_props();
        }
        if self.settling > 0 {
            self.settling -= 1;
            // Looked again once it has.
            self.looked = None;
            if !changed {
                return None;
            }
        }
        let moved = |from: [f32; 2]| (at[0] - from[0]).hypot(at[1] - from[1]);
        if self.looked.is_some_and(|l| moved(l) < LOOK_EVERY) {
            return None;
        }
        self.looked = Some(at);
        let ahead = [0, 1].map(|k| at[k] + velocity[k] * LOOK);
        let own: Vec<f32> = (self.outlines.iter())
            .map(|o| o.distance(at[0], at[1]).min(o.distance(ahead[0], ahead[1])))
            .collect();
        let mut gaps = own.clone();
        for (gap, borders) in own.iter().zip(&self.borders) {
            for &b in borders {
                if let Some(g) = gaps.get_mut(b) {
                    *g = g.min(gap + AHEAD);
                }
            }
        }
        let gap = |zone: usize| gaps.get(zone).copied().unwrap_or(f32::INFINITY);
        let before = self.held.len();
        self.held.retain(|h| gap(h.zone) <= BEHIND);
        // The start's edges go with the last of its zones.
        if !(self.held.iter()).any(|h| self.home.contains(&h.zone)) {
            self.edges.clear();
        }
        if self.asked.is_none()
            && self.settling == 0
            && let Some(zone) = self.next(&gaps)
            && self.room(&gap, gap(zone))
        {
            let mut held = self.drawn();
            held.retain(|e| *e != zone as u32 | EDGE);
            if self.ask.send(Ask::Zone(zone, held)).is_ok() {
                self.asked = Some(Asked::Zone(zone));
            }
        }
        changed |= self.held.len() != before;
        changed.then(|| {
            let props = self.held.iter().filter_map(|h| h.props.as_ref());
            let patches =
                (self.held.iter().map(|h| &h.patch)).chain(props.filter(|p| !p.is_empty()));
            Surface::of(patches.cloned().collect())
        })
    }

    /// Whether there is room, among [`MOST`] and in the GPU's memory, for a zone `near`
    /// metres away, the farthest by `gap` dropped for it if it is [`NEARER`]. For memory one
    /// is dropped at a time, and the zone asked for once it has come back ([`SETTLE`]);
    /// with none to drop it is tried again after as long.
    fn room(&mut self, gap: &impl Fn(usize) -> f32, near: f32) -> bool {
        while self.held.len() >= MOST || self.full {
            let far = (self.held.iter().map(|h| gap(h.zone)).enumerate())
                .max_by(|a, b| a.1.total_cmp(&b.1));
            match far {
                Some((i, far)) if far >= near + NEARER => {
                    self.held.remove(i);
                    if self.full {
                        self.settling = SETTLE;
                        return false;
                    }
                }
                _ => {
                    // Asked again in a while: what was left behind may not be freed yet, and
                    // a car held still doesn't move to have the zones looked at.
                    if self.full {
                        self.settling = SETTLE;
                    }
                    return false;
                }
            }
        }
        true
    }

    /// Whether the zone at (`x`, `z`) ([`owner`]) is in, with the race's props if there is
    /// one, and drawn if they are.
    pub fn held_at(&self, at: [f32; 2]) -> bool {
        let zone = owner(&self.outlines, at) as usize;
        let whole = |h: &Held| h.zone == zone && (self.race.is_none() || h.props.is_some());
        self.asked != Some(Asked::Zone(zone))
            && (self.race.is_none() || self.asked != Some(Asked::Props))
            && self.held.iter().any(whole)
    }

    /// How many zones are held, and how many triangles and walls the race's props are in
    /// them.
    #[cfg(test)]
    pub fn props_held(&self) -> (usize, usize) {
        let props = self.held.iter().filter_map(|h| h.props.clone()).collect();
        let props = Surface::of(props);
        (self.held.len(), props.len() + props.wall_count())
    }

    /// The zone that draws what stands at (`x`, `z`) ([`owner`]).
    #[cfg(test)]
    pub fn zone_at(&self, at: [f32; 2]) -> u32 {
        owner(&self.outlines, at)
    }

    /// What the patches held take, in bytes.
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.held.iter().map(|h| h.patch.bytes()).sum()
    }

    /// Whether a zone asked for hasn't come yet.
    pub fn reading(&self) -> bool {
        self.asked.is_some()
    }

    /// Drops the surface the cars stood on before the last [`Streaming::tick`]'s, off the
    /// frame loop's thread.
    pub fn free(&self, surface: Arc<Surface>) {
        // With the thread gone it is dropped here.
        let _ = self.ask.send(Ask::Free(surface));
    }

    /// The nearest zone within [`AHEAD`] neither held nor lost, by each zone's gap.
    fn next(&self, gaps: &[f32]) -> Option<usize> {
        (gaps.iter().copied().enumerate())
            .filter(|&(z, gap)| {
                gap <= AHEAD && !self.lost.contains(&z) && !self.held.iter().any(|h| h.zone == z)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(z, _)| z)
    }
}

impl Drop for Streaming {
    fn drop(&mut self) {
        // The thread ends once nothing more can be asked of it.
        self.ask = mpsc::channel().0;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Whether a GPU with `has` bytes, `held` of them allocated, has no room for another zone:
/// two thirds are the zones' to fill. The rest is for an integrated GPU's sake, whose
/// memory the program and all others share.
fn full(held: u64, has: u64) -> bool {
    held.saturating_add(NEXT) > has / 3 * 2
}

/// Palm City's art zones and their outlines, from `store`.
pub fn zones(store: &Store) -> Result<Streamer, String> {
    let streamer = Level::new(store, SUPERBUNDLE)
        .and_then(|mut l| l.streamer(WORLD_ART, ART_ZONE))
        .map_err(|e| e.to_string())?;
    if streamer.outlines.is_empty() {
        return Err("the zones' outlines not read".into());
    }
    Ok(streamer)
}

/// Streams the zones of `streamer` from `store` under a car on `surface`, the patches of
/// the zones `home` ([`start`]), their ground in each layer's `detail`, with a race's
/// `props` ([`frostbite::race::partition`]) in each.
pub fn palm_city(
    store: &Arc<Store>,
    streamer: Streamer,
    surface: &Surface,
    home: &[usize],
    detail: BTreeMap<u16, scene::Detail>,
    props: Option<String>,
) -> Streaming {
    let zones = PalmCity {
        store: store.clone(),
        streamer: streamer.clone(),
        roads: None,
        props,
        shore: None,
        race: None,
        detail,
        shared: None,
    };
    let borders = streamer.borders();
    let mut streaming = Streaming::new(streamer.outlines, borders, surface, home, zones);
    let crashes = crate::crash::Recordings::open(store.clone());
    crashes.want(surface.patches().iter().flat_map(|p| p.crash_sounds()));
    streaming.crashes = Some(crashes);
    streaming
}

/// In [`Scene::zones`], beside a zone's number in the streamer: the roads and ground by
/// the start's edge that are a zone's not loaded with it, to be drawn until it comes.
pub const EDGE: u32 = 1 << 31;

/// What a race's props are drawn as: this and the race's number in the drive, no zone's.
const RACE: u32 = 1 << 30;

/// What a car picked to drive is drawn as: this and its number in the drive.
const CAR: u32 = 1 << 29;

/// The zone whose outline (`x`, `z`) is in or nearest to, the first of those as near: the
/// one that draws a road placed there or a block of ground about it, though its
/// neighbours' patches hold them too.
pub fn owner(outlines: &[Outline], [x, z]: [f32; 2]) -> u32 {
    let gaps = outlines.iter().map(|o| o.distance(x, z)).zip(0..);
    gaps.min_by(|a, b| a.0.total_cmp(&b.0)).map_or(0, |g| g.1)
}

/// The [`owner`] of what stands at `at`, as [`EDGE`] where none of `bundles` is its.
fn shared(bundles: &[u32], outlines: &[Outline], at: [f32; 2]) -> u32 {
    let z = owner(outlines, at);
    if bundles.contains(&z) { z } else { z | EDGE }
}

/// The zone each of `zone`'s lights goes with ([`Scene::light_zones`]): the first are of
/// the zones' own bundles, `of` each one's, the rest the roads', their [`owner`]'s among the
/// zones loaded, `home`.
pub fn light_owners(zone: &Zone, of: &[u32], home: &[u32], outlines: &[Outline]) -> Vec<u32> {
    let lights = zone.lights.iter().enumerate();
    lights
        .map(|(i, l)| {
            let [x, _, z] = l.position;
            (of.get(i).copied()).unwrap_or_else(|| shared(home, outlines, [x, z]))
        })
        .collect()
}

/// The zone that draws each of `scene`'s instances ([`Scene::zones`]), `scene` being built
/// of `zone` and its ground: of the placements the first are of the zones' own bundles, `bundles`
/// each one's; the rest, roads, and the ground's blocks go to their [`owner`], as
/// [`EDGE`] where none of `bundles` is its.
pub fn owners(scene: &Scene, zone: &Zone, bundles: &[u32], outlines: &[Outline]) -> Vec<u32> {
    let shared = |at: [f32; 2]| shared(bundles, outlines, at);
    let placed = scene.placed.iter().map(|&p| {
        let at = |p: usize| zone.placements.get(p).map(|p| p.transform.trans);
        let p = p as usize;
        (bundles.get(p).copied()).unwrap_or_else(|| {
            let [x, _, z] = at(p).unwrap_or_default();
            shared([x, z])
        })
    });
    let boxes = nfsh_render::cull::instance_bounds(scene);
    // A block's middle, not its triangles': those of one cut by the edge lie off it.
    let blocks = boxes.iter().skip(scene.placed.len()).map(|b| {
        let [lo, hi] = b.unwrap_or_default();
        shared([0, 2].map(|k| {
            let block = ((lo[k] + hi[k]) / 2.0 / scene::GROUND_BLOCK).floor();
            (block + 0.5) * scene::GROUND_BLOCK
        }))
    });
    placed.chain(blocks).collect()
}

/// The zones `scene` was loaded with, by their [`Scene::zones`], and a patch of each, with
/// what `scene` has of its neighbours by it.
pub fn start(scene: &Scene, outlines: &[Outline]) -> (Vec<usize>, Surface) {
    let home: Vec<usize> = (scene::zones(scene).into_iter())
        .filter(|z| z & EDGE == 0)
        .map(|z| z as usize)
        .collect();
    let patches = std::thread::scope(|s| {
        let made: Vec<_> = (home.iter())
            .map(|&z| s.spawn(move || over(scene, outlines.get(z)?)))
            .collect();
        (made.into_iter().zip(&home))
            .filter_map(|(p, &z)| Some((z, Arc::new(p.join().ok()??))))
            .collect::<Vec<_>>()
    });
    let (home, patches) = patches.into_iter().unzip();
    (home, Surface::of(patches))
}

/// `scene`'s patch over `outline`'s rectangle and [`ROAD_MARGIN`] round it.
fn over(scene: &Scene, outline: &Outline) -> Option<Patch> {
    let [lo, hi] = square(outline)?;
    let grown = |v: [f32; 2], by: f32| v.map(|v| v + by);
    let (lo, hi) = (grown(lo, -ROAD_MARGIN), grown(hi, ROAD_MARGIN));
    Some(Patch::over(scene, lo, hi))
}

/// How much further than the outline the ground is read, in metres: half a
/// [`scene::GROUND_BLOCK`]'s diagonal, so that a block drawn is whole.
const BLOCK_REACH: f32 = scene::GROUND_BLOCK * std::f32::consts::FRAC_1_SQRT_2;

/// Palm City's zones, read from the store.
struct PalmCity {
    store: Arc<Store>,
    streamer: Streamer,
    /// Every drivable surface's place, and each of the race's `props`, read once.
    roads: Option<Zone>,
    props: Option<String>,
    /// The shore's waves the sea's layer places, read once (none where it can't be).
    shore: Option<Zone>,
    /// The props of the race entered last, by what they are drawn as, and whether they
    /// were handed over to be drawn.
    race: Option<(u32, Scene, bool)>,
    /// Each ground layer's detail.
    detail: BTreeMap<u16, scene::Detail>,
    /// The textures shaders bind themselves, looked up once.
    shared: Option<scene::ShaderTextures>,
}

impl Zones for PalmCity {
    /// The ground and walls of the zone: what its bundle places, the roads within
    /// [`ROAD_MARGIN`] of its outline and the terrain under it, over its outline's
    /// rectangle and that margin. Drawn, what of it is its own ([`owners`]).
    fn read(&mut self, zone: usize, drawn: bool) -> Result<(Patch, Option<Scene>), String> {
        let started = Instant::now();
        let (store, streamer) = (&*self.store, &self.streamer);
        let (name, outline) = (streamer.zones.get(zone))
            .zip(streamer.outlines.get(zone))
            .ok_or("no such zone")?;
        let [lo, hi] = square(outline).ok_or("no outline")?;
        let text = |e: frostbite::Error| e.to_string();
        // Each zone's readers are its own: they keep what they read ahead.
        let mut level = Level::new(store, SUPERBUNDLE).map_err(text)?;
        let roads = match &mut self.roads {
            Some(r) => r,
            none => {
                let names = level.drivable_zones();
                level.prefetch(&names);
                let mut all = Zone::default();
                for n in &names {
                    let z = level.zone(n).map_err(text)?;
                    add_within(&mut all, &z, [f32::MIN; 2], [f32::MAX; 2]);
                }
                if let Some(props) = &self.props {
                    match level.prefab(props) {
                        Ok(z) => _ = add_within(&mut all, &z, [f32::MIN; 2], [f32::MAX; 2]),
                        Err(e) => eprintln!("  {props} left out: {e}"),
                    }
                }
                none.insert(all)
            }
        };
        level.prefetch(std::slice::from_ref(name));
        let mut placed = level.zone(name).map_err(text)?;
        let shore = self.shore.get_or_insert_with(|| {
            level
                .prefab(frostbite::water::WORLD_WATER)
                .unwrap_or_else(|e| {
                    eprintln!("  the shore's waves left out: {e}");
                    Zone::default()
                })
        });
        drop(level);
        let own = zone as u32;
        let bundles = vec![own; placed.placements.len()];
        let by_it = |[x, _, z]: [f32; 3]| outline.distance(x, z) <= ROAD_MARGIN;
        let near = Zone {
            meshes: roads.meshes.clone(),
            placements: (roads.placements.iter())
                .filter(|p| by_it(p.transform.trans))
                .cloned()
                .collect(),
            lights: (roads.lights.iter())
                .filter(|l| by_it(l.position))
                .filter(|l| owner(&streamer.outlines, [l.position[0], l.position[2]]) == own)
                .copied()
                .collect(),
            ..Zone::default()
        };
        add_within(&mut placed, &near, [f32::MIN; 2], [f32::MAX; 2]);
        // The shore's waves whose place is the zone's own: each drawn once, as they blend.
        let own_shore = Zone {
            meshes: shore.meshes.clone(),
            placements: (shore.placements.iter())
                .filter(|p| {
                    let [x, _, z] = p.transform.trans;
                    owner(&streamer.outlines, [x, z]) == own
                })
                .cloned()
                .collect(),
            ..Zone::default()
        };
        add_within(&mut placed, &own_shore, [f32::MIN; 2], [f32::MAX; 2]);
        let walked = started.elapsed();
        let mut meshes = Meshes::new(store).map_err(text)?;
        let partitions: Vec<[u8; 16]> = placed.meshes.iter().map(|m| m.partition).collect();
        meshes.prefetch(&partitions);
        let shared = *(self.shared).get_or_insert_with(|| scene::ShaderTextures::of(store));
        let mut scene = build(store, &placed, &mut meshes, shared, WORKERS);
        drop(meshes);
        let built = started.elapsed();
        let tree = Tree::read(store).map_err(text)?;
        // The tiles that may be under a block of its own.
        let keep = |min: [f32; 2], size: f32| {
            let reach = size * std::f32::consts::FRAC_1_SQRT_2 + BLOCK_REACH;
            outline.distance(min[0] + size / 2.0, min[1] + size / 2.0) <= reach
        };
        let (lo, hi) = (lo.map(|v| v - BLOCK_REACH), hi.map(|v| v + BLOCK_REACH));
        let mut walk = GroundWalk::new_where(&tree, lo, hi, GROUND_SPACING, &keep);
        if drawn {
            walk.detail(&self.detail.keys().copied().collect::<Vec<u16>>());
        }
        let mut chunks = Chunks::new(store).map_err(text)?;
        chunks.prefetch(&walk.chunks());
        let ground = walk.finish(|id| chunks.read(id));
        let slots = (ground.detail.iter())
            .filter_map(|l| self.detail.get(l).cloned())
            .collect();
        scene::add_ground(&mut scene, &ground, slots);
        let grounded = started.elapsed();
        let patch = over(&scene, outline).ok_or("no outline")?;
        let gathered = started.elapsed();
        let shown = drawn.then(|| {
            scene.zones = owners(&scene, &placed, &bundles, &streamer.outlines);
            // Its own roads and ground, its bundle placing nothing.
            for z in scene.zones.iter_mut().filter(|z| **z == own | EDGE) {
                *z = own;
            }
            let mut part = scene::part(&scene, Some(own));
            scene::only_used(&mut part);
            part.detail = std::mem::take(&mut scene.detail);
            part.lights = std::mem::take(&mut scene.lights);
            part
        });
        eprintln!(
            "  {}'s ground: {} placements, {} MiB, in {:.1} s (walk {:.1}, meshes {:.1}, terrain {:.1}, gathered {:.1}, its own {:.1})",
            short(name),
            placed.placements.len(),
            patch.bytes() >> 20,
            started.elapsed().as_secs_f64(),
            walked.as_secs_f64(),
            (built - walked).as_secs_f64(),
            (grounded - built).as_secs_f64(),
            (gathered - grounded).as_secs_f64(),
            (started.elapsed() - gathered).as_secs_f64(),
        );
        Ok((patch, shown))
    }

    fn props(
        &mut self,
        props: &Props,
        under: &[(usize, Arc<Patch>)],
        drawn: bool,
    ) -> Result<(Over, Option<Scene>), String> {
        let started = Instant::now();
        if self.race.as_ref().is_none_or(|(key, ..)| *key != props.key) {
            // The last race's go first.
            self.race = None;
            let text = |e: frostbite::Error| e.to_string();
            let mut level = Level::new(&self.store, SUPERBUNDLE).map_err(text)?;
            let zone = level.prefab(&props.partition).map_err(text)?;
            drop(level);
            let mut meshes = Meshes::new(&self.store).map_err(text)?;
            let partitions: Vec<[u8; 16]> = zone.meshes.iter().map(|m| m.partition).collect();
            meshes.prefetch(&partitions);
            let shared =
                *(self.shared).get_or_insert_with(|| scene::ShaderTextures::of(&self.store));
            let mut scene = build(&self.store, &zone, &mut meshes, shared, WORKERS);
            scene.zones = vec![props.key; scene.instances.len()];
            eprintln!(
                "  {}: {} placements, {} lights, {} triangles, read in {:.1} s",
                props.partition,
                zone.placements.len(),
                scene.lights.len(),
                scene.indices.len() / 3,
                started.elapsed().as_secs_f64()
            );
            self.race = Some((props.key, scene, false));
        }
        let (_, scene, handed) = self.race.as_mut().ok_or("no props")?;
        let patches = (under.iter())
            .map(|(zone, patch)| (*zone, Patch::on(scene, patch)))
            .collect();
        let shown = (drawn && !std::mem::replace(handed, drawn)).then(|| {
            let mut part = scene::part(scene, Some(props.key));
            scene::only_used(&mut part);
            part.lights = std::mem::take(&mut scene.lights);
            part
        });
        Ok((patches, shown))
    }

    /// The car read and put together as the drive's first car is ([`Fitted::new`]), alone in
    /// a scene of its own, and its engine's sound, the GT-R's where it has none.
    fn car(&mut self, wanted: &Wanted, drawn: bool) -> Result<(NewCar, Option<Scene>), String> {
        let started = Instant::now();
        let store = &*self.store;
        let text = |e: frostbite::Error| e.to_string();
        let mut car =
            frostbite::vehicle::read_in(store, &wanted.folder, &wanted.model).map_err(text)?;
        crate::drive::fit_parts(store, &wanted.folder, &mut car, &wanted.bought);
        let mut meshes = Meshes::new(store).map_err(text)?;
        // Without the cars' shaders the car is drawn as its materials name it alone.
        let mut shaders = frostbite::carshaders::Shaders::read(store)
            .inspect_err(|e| eprintln!("  car shaders: {e}"))
            .ok();
        let mut scene = Scene::default();
        let mut fitted = Fitted::new(&mut meshes, shaders.as_mut(), &mut scene, &car)?;
        fitted.bought.clone_from(&wanted.bought);
        drop(meshes);
        for why in &car.left_out {
            eprintln!("  car part left out: {why}");
        }
        let exhaust = crate::view::exhaust_of(store, wanted.kept);
        let sound = EngineSound::read(store, &car.name, exhaust[1])
            .or_else(|e| {
                eprintln!("  engine sound of {}: {e}; the GT-R's instead", car.name);
                EngineSound::read(store, frostbite::vehicle::DEFAULT_CAR, exhaust[1])
            })
            .inspect_err(|e| eprintln!("  engine sound: {e}"))
            .ok()
            .map(|s| (s, exhaust));
        eprintln!(
            "  {}: {} parts, {} triangles, read in {:.1} s",
            car.name,
            car.parts.len(),
            scene.indices.len() / 3,
            started.elapsed().as_secs_f64()
        );
        let shown = drawn.then(|| {
            scene::only_used(&mut scene);
            scene
        });
        Ok((NewCar { fitted, sound }, shown))
    }

    fn draw(
        &mut self,
        maker: &mut ZoneMaker,
        zone: usize,
        scene: Scene,
        held: &[u32],
    ) -> Result<(), String> {
        let started = Instant::now();
        let text = |e: frostbite::Error| e.to_string();
        let mut textures = Textures::new(&self.store).map_err(text)?;
        // In the packs' order, for a disk's sake.
        let assets: Vec<Asset> = scene.textures.iter().map(Asset::Partition).collect();
        let order = pack_order(&textures.locate(&assets));
        let found = started.elapsed();
        let textures = RefCell::new(textures);
        let by_name = |name: &str| -> frostbite::Result<Loaded> {
            let mut t = textures.borrow_mut();
            let texture = t.by_name(name)?;
            let (texture, pixels) = t.pixels(&texture)?;
            Ok((name.to_owned(), texture, pixels))
        };
        let load = |guid: &[u8; 16]| -> frostbite::Result<Loaded> {
            let mut t = textures.borrow_mut();
            let (name, texture) = t.by_partition(guid)?;
            let (texture, pixels) =
                (t.pixels(&texture)).map_err(|e| frostbite::Error(format!("{name}: {e}")))?;
            Ok((name, texture, pixels))
        };
        let detail = || {
            let layers = scene.detail.iter().map(|d| DetailTextures {
                diffuse: by_name(&d.texture),
                normal: d.normal.as_deref().map(by_name),
            });
            let far = scene::far_maps(&scene.detail);
            (layers.collect(), far.iter().map(|n| by_name(n)).collect())
        };
        let made = (maker.make(zone as u32, &scene, held, load, &order, detail))
            .map_err(|e| e.to_string())?;
        let name = match self.streamer.zones.get(zone) {
            Some(n) => short(n),
            None if zone as u32 & CAR != 0 => "the car",
            None => "the race's props",
        };
        for (texture, why) in &made.missing {
            eprintln!("  {name} drawn grey: {texture}: {why}");
        }
        let mib = |b: u64| b as f64 / f64::from(1 << 20);
        eprintln!(
            "  {name} made to draw in {:.1} s ({:.1} finding its textures): {:.0} MiB, {:.0} of new textures, {:.0} of ground detail",
            started.elapsed().as_secs_f64(),
            found.as_secs_f64(),
            mib(made.bytes),
            mib(made.texture_bytes),
            mib(made.detail_bytes),
        );
        Ok(())
    }
}

/// A zone bundle's own part of its name.
fn short(name: &str) -> &str {
    name.strip_prefix(ART_ZONE).unwrap_or(name)
}

/// The least and greatest x and z of `outline`'s edges; none without any.
fn square(outline: &Outline) -> Option<[[f32; 2]; 2]> {
    (outline.edges.iter()).fold(None, |b, &[x, z, dx, dz]| {
        let [lo, hi] = b.unwrap_or([[x, z]; 2]);
        let ends = [[x, z], [x + dx, z + dz]];
        Some([
            [0, 1].map(|k| ends.iter().fold(lo[k], |m, e| m.min(e[k]))),
            [0, 1].map(|k| ends.iter().fold(hi[k], |m, e| m.max(e[k]))),
        ])
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::drive::tests::{fitted, quads};
    use nfsh_render::scene::Shading;
    use std::time::Duration;

    /// Zones that are only driven on.
    impl<F: FnMut(usize) -> Result<Patch, String> + Send + 'static> Zones for F {
        fn read(&mut self, zone: usize, _: bool) -> Result<(Patch, Option<Scene>), String> {
            Ok((self(zone)?, None))
        }

        fn props(
            &mut self,
            _: &Props,
            under: &[(usize, Arc<Patch>)],
            _: bool,
        ) -> Result<(Over, Option<Scene>), String> {
            Ok((posts(under), None))
        }

        fn car(&mut self, wanted: &Wanted, _: bool) -> Result<(NewCar, Option<Scene>), String> {
            Ok((car(wanted)?, None))
        }

        fn draw(&mut self, _: &mut ZoneMaker, _: usize, _: Scene, _: &[u32]) -> Result<(), String> {
            Ok(())
        }
    }

    /// The car `wanted`, of one piece; a model named `broken` can't be read.
    fn car(wanted: &Wanted) -> Result<NewCar, String> {
        if wanted.model == "broken" {
            return Err("torn".into());
        }
        let mut fitted = fitted(&wanted.model, &[0]);
        fitted.bought.clone_from(&wanted.bought);
        Ok(NewCar {
            fitted,
            sound: None,
        })
    }

    /// The car `model`, in its own folder, stock.
    pub(crate) fn wanted(model: &str) -> Wanted {
        Wanted {
            folder: model.into(),
            model: model.into(),
            kept: None,
            bought: Bought::new(),
        }
    }

    /// A row of zones 400 m square along x, the first's corner at the origin.
    pub(crate) fn row(n: usize) -> Vec<Outline> {
        (0..n)
            .map(|k| {
                let x = 400.0 * k as f32;
                Outline {
                    edges: vec![
                        [x, 0.0, 400.0, 0.0],
                        [x + 400.0, 0.0, 0.0, 400.0],
                        [x + 400.0, 400.0, -400.0, 0.0],
                        [x, 400.0, 0.0, -400.0],
                    ],
                    ..Outline::default()
                }
            })
            .collect()
    }

    /// Flat ground under the `zone`th of [`row`], as high as its number.
    pub(crate) fn flat(zone: usize) -> Patch {
        let (x, y) = (400.0 * zone as f32, zone as f32);
        let quad = [
            [x, y, 0.0],
            [x + 400.0, y, 0.0],
            [x + 400.0, y, 400.0],
            [x, y, 400.0],
        ];
        Patch::over(
            &quads(&[(quad, Shading::Ground)]),
            [x, 0.0],
            [x + 400.0, 400.0],
        )
    }

    /// A race's props over [`flat`] zones: a slab 1 m up in the middle of each, and one 5 m
    /// up, overhead, which is left out.
    fn posts(under: &[(usize, Arc<Patch>)]) -> Over {
        let slab = |zone: usize, up: f32| {
            let (x, y) = (400.0 * zone as f32 + 190.0, zone as f32 + up);
            let quad = [
                [x, y, 190.0],
                [x + 20.0, y, 190.0],
                [x + 20.0, y, 210.0],
                [x, y, 210.0],
            ];
            (quad, Shading::Colour)
        };
        let over = |(zone, patch): &(usize, Arc<Patch>)| {
            let scene = quads(&[slab(*zone, 1.0), slab(*zone, 5.0)]);
            (*zone, Patch::on(&scene, patch))
        };
        under.iter().map(over).collect()
    }

    /// Ticks with the car still at `at` until nothing is being read; the last surface.
    fn settled(s: &mut Streaming, at: [f32; 2], velocity: [f32; 2]) -> Option<Surface> {
        let (mut last, started) = (None, Instant::now());
        loop {
            last = s.tick(at, velocity).or(last);
            if s.asked.is_none() {
                return last;
            }
            assert!(started.elapsed() < Duration::from_secs(300), "stuck");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn height(s: &Surface, zone: usize) -> Option<f32> {
        s.height(400.0 * zone as f32 + 200.0, 200.0, 100.0)
    }

    #[test]
    fn zones_come_ahead_of_the_car_and_go_behind_it() {
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let mut s = Streaming::new(row(8), Vec::new(), &home, &[0], |z| Ok(flat(z)));
        // Zone 1's outline is 200 m away, zone 2's 600.
        let near = settled(&mut s, [200.0, 200.0], [0.0; 2]).unwrap();
        assert_eq!(
            [0, 1, 2].map(|z| height(&near, z)),
            [Some(0.0), Some(1.0), None]
        );
        // Far along: those over 750 m behind are gone, the first's own patch with them.
        let far = settled(&mut s, [1800.0, 200.0], [0.0; 2]).unwrap();
        let heights = [0, 1, 2, 3, 4, 5, 6].map(|z| height(&far, z));
        assert_eq!(
            heights,
            [None, None, None, Some(3.0), Some(4.0), Some(5.0), None]
        );
        // And back: read again.
        let back = settled(&mut s, [200.0, 200.0], [0.0; 2]).unwrap();
        assert_eq!(
            [0, 1, 4].map(|z| height(&back, z)),
            [Some(0.0), Some(1.0), None]
        );
    }

    /// Two zones side by side, the first loaded: what its bundle places is its own wherever
    /// it stands; a road and a block of ground go with the zone they are in, so that the
    /// second, when it comes, takes over its own.
    #[test]
    fn a_road_or_a_block_of_ground_is_drawn_by_one_zone() {
        let placed = |x: f32| {
            let mut p = frostbite::level::Placement {
                mesh: 0,
                transform: frostbite::level::Transform::IDENTITY,
                meets: Default::default(),
            };
            p.transform.trans = [x, 0.0, 200.0];
            p
        };
        let zone = Zone {
            placements: [500.0, 300.0, 500.0].map(placed).to_vec(),
            ..Zone::default()
        };
        // Instances in another order than the placements, then two blocks: their triangles
        // are in 256..384 and 384..512 along x, the second's at its near edge.
        let block = |x: f32| {
            let quad = [
                [x, 0.0, 140.0],
                [x + 8.0, 0.0, 140.0],
                [x + 8.0, 0.0, 148.0],
                [x, 0.0, 148.0],
            ];
            (quad, Shading::Ground)
        };
        let mut scene = quads(&[block(300.0), block(385.0)]);
        for (i, d) in (3u32..).zip(&mut scene.draws) {
            d.first_instance = i;
        }
        scene.instances = vec![scene.instances[0]; 5];
        scene.placed = vec![2, 0, 1];
        let owned = owners(&scene, &zone, &[0], &row(2));
        assert_eq!(owned, [1 | EDGE, 0, 0, 0, 1 | EDGE]);
        // The zones loaded, without those only at the edge.
        scene.zones = owned;
        assert_eq!(start(&scene, &row(2)).0, [0]);
    }

    /// [`row`]'s zones, each drawn as its flat ground.
    struct Drawn;

    impl Zones for Drawn {
        fn read(&mut self, zone: usize, drawn: bool) -> Result<(Patch, Option<Scene>), String> {
            Ok((flat(zone), drawn.then(|| ground(&[zone]))))
        }

        fn props(
            &mut self,
            _: &Props,
            under: &[(usize, Arc<Patch>)],
            drawn: bool,
        ) -> Result<(Over, Option<Scene>), String> {
            Ok((posts(under), drawn.then(|| ground(&[0]))))
        }

        fn car(&mut self, wanted: &Wanted, drawn: bool) -> Result<(NewCar, Option<Scene>), String> {
            Ok((car(wanted)?, drawn.then(|| ground(&[0]))))
        }

        fn draw(
            &mut self,
            maker: &mut ZoneMaker,
            zone: usize,
            scene: Scene,
            held: &[u32],
        ) -> Result<(), String> {
            let load = |_: &[u8; 16]| Err(frostbite::Error("no textures".into()));
            let detail = || (Vec::new(), Vec::new());
            let made = maker.make(zone as u32, &scene, held, load, &[], detail);
            made.map(|_| ()).map_err(|e| e.to_string())
        }
    }

    /// The ground of [`row`]'s `zones`, each an instance and a draw.
    fn ground(zones: &[usize]) -> Scene {
        let quad = |&zone: &usize| {
            let x = 400.0 * zone as f32;
            let far = x + 400.0;
            let q = [
                [x, 0.0, 0.0],
                [far, 0.0, 0.0],
                [far, 0.0, 400.0],
                [x, 0.0, 400.0],
            ];
            (q, Shading::Ground)
        };
        let mut scene = quads(&zones.iter().map(quad).collect::<Vec<_>>());
        for (i, d) in (0u32..).zip(&mut scene.draws) {
            d.first_instance = i;
        }
        scene.instances = vec![scene.instances[0]; zones.len()];
        scene.lods = vec![scene.lods[0]; zones.len()];
        scene
    }

    /// The zones drawn follow the car as its ground does: the start's share of a zone goes
    /// when the zone comes, what is left behind is dropped, and dropping it all while a
    /// zone is being made ends.
    #[test]
    fn the_zones_drawn_come_and_go_with_the_car() {
        use nfsh_render::resource::Target;
        let gpu = nfsh_render::gpu::Gpu::new_headless().unwrap();
        let mut scene = ground(&[0, 1, 2]);
        scene.zones = vec![0, 1 | EDGE, 2 | EDGE];
        let load = |_: &[u8; 16]| Err(frostbite::Error("no textures".into()));
        let format = Target::COLOR_FORMAT;
        let (detail, far) = (Vec::new(), Vec::new());
        let mut r = ZoneRenderer::new(&gpu, &scene, format, load, &[], detail, far).unwrap();
        let mut target = Target::new(&gpu, 16, 16).unwrap();
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let mut s = Streaming::new(row(8), Vec::new(), &home, &[0], Drawn);
        s.draw_with(&mut r, &scene).unwrap();
        let mut drawn_at = |s: &mut Streaming, r: &mut ZoneRenderer, x: f32| {
            let started = Instant::now();
            // Some frames more for what came last to be taken in.
            let mut left = 10;
            while left > 0 {
                s.tick([x, 200.0], [0.0; 2]);
                s.draw(r);
                let moves = r.take_moves();
                let r = &*r;
                (target.render_layered(|cmd| r.upload_moves(cmd, &moves), |_| {}, |_, _| {}))
                    .unwrap();
                left = if s.reading() { 10 } else { left - 1 };
                assert!(started.elapsed() < Duration::from_secs(300), "stuck");
            }
            let mut zones: Vec<u32> = r.zones().collect();
            zones.sort_unstable();
            zones
        };
        assert_eq!(drawn_at(&mut s, &mut r, 200.0), [0, 1, 2 | EDGE]);
        // The start's share of zone 2 stays as long as zone 0, the start's.
        assert_eq!(drawn_at(&mut s, &mut r, 1800.0), [3, 4, 5]);
        assert_eq!(drawn_at(&mut s, &mut r, 200.0), [0, 1]);
        // A race's props are drawn beside them, the next race's in their place.
        s.race(Some("a race".into()));
        assert_eq!(drawn_at(&mut s, &mut r, 200.0), [0, 1, RACE | 1]);
        s.race(Some("another".into()));
        assert_eq!(drawn_at(&mut s, &mut r, 200.0), [0, 1, RACE | 2]);
        s.race(None);
        assert_eq!(drawn_at(&mut s, &mut r, 200.0), [0, 1]);
        // A car picked is drawn beside them once it has come, the next in its place: the
        // first's part goes. One that can't be read leaves the last.
        let taken = |s: &mut Streaming| {
            s.take_car()
                .map(|c| c.map(|(key, c)| (key, c.fitted.name().to_string())))
        };
        s.car(wanted("car_a"));
        assert_eq!(drawn_at(&mut s, &mut r, 200.0), [0, 1, CAR | 1]);
        assert_eq!(taken(&mut s), Some(Ok((CAR | 1, "car_a".into()))));
        s.car(wanted("car_b"));
        assert_eq!(drawn_at(&mut s, &mut r, 200.0), [0, 1, CAR | 2]);
        assert_eq!(taken(&mut s), Some(Ok((CAR | 2, "car_b".into()))));
        s.car(wanted("broken"));
        assert_eq!(drawn_at(&mut s, &mut r, 200.0), [0, 1, CAR | 2]);
        assert_eq!(taken(&mut s), Some(Err("torn".into())));
        assert_eq!(taken(&mut s), None);
        s.tick([1800.0, 200.0], [0.0; 2]);
        assert!(s.reading());
        drop(r);
        drop(s);
    }

    /// A race's props stand in the zones held when it is entered and in those that come, not
    /// what hangs overhead; the next race's take their place, and after it there are none.
    #[test]
    fn a_races_props_come_and_go_with_it() {
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let mut s = Streaming::new(row(8), Vec::new(), &home, &[0], |z| Ok(flat(z)));
        let heights = |s: &Surface| [0, 1, 2].map(|z| height(s, z));
        let bare = settled(&mut s, [200.0, 200.0], [0.0; 2]).unwrap();
        assert_eq!(heights(&bare), [Some(0.0), Some(1.0), None]);
        s.race(Some("a race".into()));
        assert!(!s.held_at([200.0, 200.0]));
        let with = settled(&mut s, [200.0, 200.0], [0.0; 2]).unwrap();
        assert_eq!(heights(&with), [Some(1.0), Some(2.0), None]);
        assert!(s.held_at([200.0, 200.0]));
        let on = settled(&mut s, [700.0, 200.0], [0.0; 2]).unwrap();
        assert_eq!(heights(&on), [Some(1.0), Some(2.0), Some(3.0)]);
        // Left while the next one's are asked for: what comes of the first is dropped.
        s.race(Some("another".into()));
        let after = s.tick([700.0, 200.0], [0.0; 2]).unwrap();
        assert_eq!(heights(&after), [Some(0.0), Some(1.0), Some(2.0)]);
        s.race(None);
        assert!(settled(&mut s, [700.0, 200.0], [0.0; 2]).is_none());
        assert_eq!(s.props_held(), (s.held.len(), 0));
    }

    /// Without a renderer a car asked for is given once read, the zones going on meanwhile;
    /// the last asked for before it was asked of the thread is the one read.
    #[test]
    fn a_car_asked_for_comes_once_read() {
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let mut s = Streaming::new(row(8), Vec::new(), &home, &[0], |z| Ok(flat(z)));
        s.car(wanted("car_a"));
        s.car(wanted("car_b"));
        settled(&mut s, [200.0, 200.0], [0.0; 2]);
        let came = s.take_car().unwrap().unwrap();
        assert_eq!((came.0, came.1.fitted.name()), (CAR | 2, "car_b"));
        assert!(s.take_car().is_none());
        s.car(wanted("broken"));
        settled(&mut s, [200.0, 200.0], [0.0; 2]);
        assert_eq!(s.take_car().unwrap().err(), Some("torn".into()));
    }

    /// Past [`MOST`] zones the farthest goes for one much nearer, and for no other.
    #[test]
    fn no_more_than_the_most_zones_are_held() {
        // Zones 20 m wide: 25 are within 500 m ahead of the first.
        let narrow = |n: usize| -> Vec<Outline> {
            let mut zones = row(n);
            for (k, o) in zones.iter_mut().enumerate() {
                let x = 20.0 * k as f32;
                o.edges = vec![
                    [x, 0.0, 20.0, 0.0],
                    [x + 20.0, 0.0, 0.0, 400.0],
                    [x + 20.0, 400.0, -20.0, 0.0],
                    [x, 400.0, 0.0, -400.0],
                ];
            }
            zones
        };
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let mut s = Streaming::new(narrow(60), Vec::new(), &home, &[0], |z| Ok(flat(z)));
        let mut held = |x: f32| {
            settled(&mut s, [x, 200.0], [0.0; 2]);
            let mut zones: Vec<usize> = s.held.iter().map(|h| h.zone).collect();
            zones.sort_unstable();
            zones
        };
        assert_eq!(held(10.0), (0..MOST).collect::<Vec<_>>());
        let on = held(410.0);
        assert!(
            on.len() == MOST && on.contains(&20) && !on.contains(&0),
            "{on:?}"
        );
    }

    /// With the GPU's memory full a zone much nearer takes the farthest's place, one at a
    /// time, and no other comes.
    #[test]
    fn a_full_gpu_holds_no_more_zones() {
        const GIB: u64 = 1 << 30;
        assert!(!full(3 * GIB, 6 * GIB) && full(4 * GIB, 6 * GIB));
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let mut s = Streaming::new(row(8), Vec::new(), &home, &[0], |z| Ok(flat(z)));
        // A GPU with room for two.
        let mut held = |x: f32| {
            let started = Instant::now();
            let mut still = 0;
            while still < 2 * SETTLE {
                // What is being read counts: its memory is taken before it comes.
                s.full = s.held.len() + usize::from(s.reading()) >= 2;
                s.tick([x, 200.0], [0.0; 2]);
                still = if s.reading() { 0 } else { still + 1 };
                assert!(started.elapsed() < Duration::from_secs(300), "stuck");
            }
            let mut zones: Vec<usize> = s.held.iter().map(|h| h.zone).collect();
            zones.sort_unstable();
            zones
        };
        assert_eq!(held(200.0), [0, 1]);
        // Zone 2 is 100 m ahead, zone 0 300 m behind: it goes first. Zone 3, as near as
        // [`AHEAD`], finds none farther.
        assert_eq!(held(700.0), [1, 2]);
    }

    /// A car put far off while the GPU is full, and held still there, gets its ground once
    /// what it left has been freed, though it never moves to have the zones looked at again.
    #[test]
    fn a_still_car_put_far_off_gets_its_ground_once_a_full_gpu_has_room() {
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let mut s = Streaming::new(row(8), Vec::new(), &home, &[0], |z| Ok(flat(z)));
        let far = [2600.0, 200.0];
        // The memory of the zones dropped comes back some frames after them.
        s.full = true;
        for _ in 0..5 {
            s.tick(far, [0.0; 2]);
        }
        assert!(s.held.is_empty() && !s.reading());
        s.full = false;
        let started = Instant::now();
        while !s.held_at(far) {
            s.tick(far, [0.0; 2]);
            assert!(started.elapsed() < Duration::from_secs(10), "stuck");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A zone bordering the car's comes however far its outline is, as at a drive's start,
    /// and stays until the car is well out of the one it borders.
    #[test]
    fn a_zone_bordering_the_cars_is_held() {
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let mut borders = vec![Vec::new(); 8];
        borders[0] = vec![4];
        let mut s = Streaming::new(row(8), borders, &home, &[0], |z| Ok(flat(z)));
        let mut held = |x: f32| {
            settled(&mut s, [x, 200.0], [0.0; 2]);
            let mut zones: Vec<usize> = s.held.iter().map(|h| h.zone).collect();
            zones.sort_unstable();
            zones
        };
        assert_eq!(held(200.0), [0, 1, 4]);
        // Zone 4's outline is 1,000 m from here, zone 0's 200; then 800 and 400.
        assert_eq!(held(600.0), [0, 1, 2, 4]);
        assert_eq!(held(800.0), [0, 1, 2, 3]);
    }

    #[test]
    fn a_fast_car_gets_the_zones_it_is_heading_for() {
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let mut s = Streaming::new(row(8), Vec::new(), &home, &[0], |z| Ok(flat(z)));
        // At 80 m/s it is in zone 1 in five seconds, 600 m on: zone 2 is 200 m from there.
        let got = settled(&mut s, [200.0, 200.0], [80.0, 0.0]).unwrap();
        assert_eq!(
            [1, 2, 3].map(|z| height(&got, z)),
            [Some(1.0), Some(2.0), None]
        );
    }

    #[test]
    fn a_zone_that_cannot_be_read_is_asked_for_once() {
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        let mut s = Streaming::new(row(2), Vec::new(), &home, &[0], move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Err("torn".into())
        });
        for x in [200.0, 250.0, 300.0] {
            assert!(settled(&mut s, [x, 200.0], [0.0; 2]).is_none());
        }
        assert_eq!(asked.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn the_frame_loop_goes_on_while_a_zone_is_read_or_its_thread_is_gone() {
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let (go, wait) = mpsc::channel::<()>();
        let mut s = Streaming::new(row(2), Vec::new(), &home, &[0], move |z| {
            wait.recv().map_err(|e| e.to_string())?;
            Ok(flat(z))
        });
        for x in 0..100 {
            assert!(s.tick([x as f32, 200.0], [0.0; 2]).is_none());
        }
        go.send(()).unwrap();
        assert!(settled(&mut s, [99.0, 200.0], [0.0; 2]).is_some());
        let mut s = Streaming::new(row(2), Vec::new(), &home, &[0], |_| {
            panic!("a bug in a reader")
        });
        s.tick([200.0, 200.0], [0.0; 2]);
        for x in 0..20 {
            std::thread::sleep(Duration::from_millis(1));
            assert!(s.tick([x as f32 * 20.0, 200.0], [0.0; 2]).is_none());
        }
    }

    /// Palm City's zones, from the store `NFSH_STORE` points at: from zone 495, with
    /// nothing gathered, a car driven 3 km along +x at 60 m/s has ground under it as it
    /// goes, and what it left behind is dropped. Prints what each zone took.
    #[test]
    fn palm_citys_ground_streams_under_a_car_crossing_it() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Arc::new(Store::open(std::path::Path::new(&dir)).unwrap());
        let outlines = zones(&store).unwrap();
        let name = crate::level::zone_bundle("495");
        let zone = outlines.zones.iter().position(|z| *z == name).unwrap();
        let [lo, hi] = square(&outlines.outlines[zone]).unwrap();
        let start = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let mut s = palm_city(
            &store,
            outlines,
            &Surface::default(),
            &[],
            BTreeMap::new(),
            None,
        );
        let mut surface = settled(&mut s, start, [60.0, 0.0]).unwrap();
        let (mut under, mut most) = (0, 0);
        const STEPS: usize = 30;
        for k in 1..=STEPS {
            let at = [start[0] + 100.0 * k as f32, start[1]];
            let began = Instant::now();
            surface = settled(&mut s, at, [60.0, 0.0]).unwrap_or(surface);
            let bytes: usize = surface.patches().iter().map(|p| p.bytes()).sum();
            most = most.max(bytes >> 20);
            let found = surface.height(at[0], at[1], f32::INFINITY);
            under += usize::from(found.is_some());
            eprintln!(
                "{at:.0?}: {found:?} in {} patches, {} MiB, {:.1} s",
                surface.patches().len(),
                bytes >> 20,
                began.elapsed().as_secs_f64()
            );
        }
        eprintln!("ground under {under} of {STEPS}, {most} MiB at most");
        assert!(surface.height(start[0], start[1], f32::INFINITY).is_none());
        assert!(under == STEPS, "{under} of {STEPS}");
    }
}
