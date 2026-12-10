//! `view --drive` without a race: the ground and walls under the car, streamed by zone.
//! The art zones near the car, and near where it is heading, are read and decoded on a
//! thread of their own, one at a time, nearest first, each into a [`Patch`]; those left
//! behind are dropped. The frame loop only asks and takes what is done
//! ([`Streaming::tick`]): it never waits on a read. What is drawn doesn't stream yet:
//! DECISIONS "The world streams round the car".

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use frostbite::level::{ART_ZONE, Level, Streamer, WORLD_ART, Zone, add_within};
use frostbite::mesh::Meshes;
use frostbite::store::Store;
use frostbite::terrain::{Chunks, GroundWalk, Tree};
use frostbite::zonegrid::Outline;
use nfsh_render::scene;

use crate::drive::{Patch, Surface};
use crate::level::SUPERBUNDLE;
use crate::view::{GROUND_SPACING, ROAD_MARGIN, build};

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

/// What the frame loop asks of the thread.
enum Ask {
    /// To read this zone.
    Zone(usize),
    /// To drop this: freeing a zone's patch takes milliseconds.
    Free(Arc<Surface>),
}

/// A patch held, and the zones it covers.
struct Held {
    zones: Vec<usize>,
    patch: Arc<Patch>,
}

/// The zones' patches round the car.
pub struct Streaming {
    /// Every zone's outline, by its index in the streamer.
    outlines: Vec<Outline>,
    held: Vec<Held>,
    /// The zones that couldn't be read: not asked for again.
    lost: Vec<usize>,
    /// The zone being read.
    asked: Option<usize>,
    /// Where the last look was from.
    looked: Option<[f32; 2]>,
    ask: Sender<Ask>,
    done: Receiver<(usize, Result<Patch, String>)>,
}

impl Streaming {
    /// Streams the zones of `outlines` with `load` on a thread of its own, starting with
    /// what `surface` holds, which covers the zones `home` (dropped once the car is off it and
    /// they are all behind). The
    /// thread ends with the `Streaming`, once the zone it is on is read.
    pub fn new(
        outlines: Vec<Outline>,
        surface: &Surface,
        home: &[usize],
        mut load: impl FnMut(usize) -> Result<Patch, String> + Send + 'static,
    ) -> Self {
        let (ask, asked) = mpsc::channel::<Ask>();
        let (tell, done) = mpsc::channel();
        std::thread::spawn(move || {
            for ask in asked {
                match ask {
                    Ask::Zone(zone) => {
                        if tell.send((zone, load(zone))).is_err() {
                            break;
                        }
                    }
                    Ask::Free(surface) => drop(surface),
                }
            }
        });
        let held = (surface.patches().iter())
            .map(|p| Held {
                zones: home.to_vec(),
                patch: p.clone(),
            })
            .collect();
        Self {
            outlines,
            held,
            lost: Vec::new(),
            asked: None,
            looked: None,
            ask,
            done,
        }
    }

    /// The car is at `at` (x, z), moving at `velocity` m/s: takes the zone that has been
    /// read, drops those left behind and asks for the next. The new surface when any came
    /// or went, for every car to stand on.
    pub fn tick(&mut self, at: [f32; 2], velocity: [f32; 2]) -> Option<Surface> {
        if !at.iter().chain(&velocity).all(|v| v.is_finite()) {
            return None;
        }
        let mut changed = false;
        match self.done.try_recv() {
            Ok((zone, read)) => {
                self.asked = None;
                self.looked = None;
                match read {
                    Ok(patch) => {
                        self.held.push(Held {
                            zones: vec![zone],
                            patch: Arc::new(patch),
                        });
                        changed = true;
                    }
                    Err(e) => {
                        eprintln!("  zone {zone}'s ground left out: {e}");
                        self.lost.push(zone);
                    }
                }
            }
            // The thread panicked on it: no more come.
            Err(TryRecvError::Disconnected) => return None,
            Err(TryRecvError::Empty) => {}
        }
        let moved = |from: [f32; 2]| (at[0] - from[0]).hypot(at[1] - from[1]);
        if self.looked.is_some_and(|l| moved(l) < LOOK_EVERY) {
            return None;
        }
        self.looked = Some(at);
        let ahead = [0, 1].map(|k| at[k] + velocity[k] * LOOK);
        let gaps: Vec<f32> = (self.outlines.iter())
            .map(|o| o.distance(at[0], at[1]).min(o.distance(ahead[0], ahead[1])))
            .collect();
        let before = self.held.len();
        self.held.retain(|h| {
            let near = |z: &usize| gaps.get(*z).is_some_and(|g| *g <= BEHIND);
            h.patch.holds(at[0], at[1]) || h.zones.iter().any(near)
        });
        changed |= self.held.len() != before;
        if self.asked.is_none()
            && let Some(zone) = self.next(&gaps)
            && self.ask.send(Ask::Zone(zone)).is_ok()
        {
            self.asked = Some(zone);
        }
        changed.then(|| Surface::of(self.held.iter().map(|h| h.patch.clone()).collect()))
    }

    /// Whether a zone asked for hasn't come yet.
    #[cfg(test)]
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
                gap <= AHEAD
                    && !self.lost.contains(&z)
                    && !self.held.iter().any(|h| h.zones.contains(&z))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(z, _)| z)
    }
}

/// Streams Palm City's art zones from `store` under a car whose `surface` was gathered
/// `reach` metres round `start` from the zones `loaded` (their bundles): those of them
/// wholly within it are its own, the rest are read again whole.
pub fn palm_city(
    store: &Arc<Store>,
    surface: &Surface,
    loaded: &[String],
    start: [f32; 2],
    reach: f32,
) -> Result<Streaming, String> {
    let streamer = Level::new(store, SUPERBUNDLE)
        .and_then(|mut l| l.streamer(WORLD_ART, ART_ZONE))
        .map_err(|e| e.to_string())?;
    if streamer.outlines.is_empty() {
        return Err("the zones' outlines not read".into());
    }
    let within =
        |o: &Outline| (o.edges.iter()).all(|e| (0..2).all(|k| (e[k] - start[k]).abs() <= reach));
    let home: Vec<usize> = (streamer.zones.iter().zip(&streamer.outlines))
        .enumerate()
        .filter(|(_, (name, o))| loaded.contains(name) && within(o))
        .map(|(z, _)| z)
        .collect();
    let (store, outlines) = (store.clone(), streamer.outlines.clone());
    let roads = OnceLock::new();
    Ok(Streaming::new(outlines, surface, &home, move |zone| {
        load(&store, &streamer, &roads, zone)
    }))
}

/// The ground and walls of `streamer`'s zone `zone`: what its bundle places, the roads
/// within [`ROAD_MARGIN`] of its outline and the terrain under it, over its outline's
/// rectangle and that margin. `roads` keeps every drivable surface's place, read once.
fn load(
    store: &Store,
    streamer: &Streamer,
    roads: &OnceLock<Zone>,
    zone: usize,
) -> Result<Patch, String> {
    let started = Instant::now();
    let (name, outline) = (streamer.zones.get(zone))
        .zip(streamer.outlines.get(zone))
        .ok_or("no such zone")?;
    let [lo, hi] = square(outline).ok_or("no outline")?;
    let text = |e: frostbite::Error| e.to_string();
    // Each zone's readers are its own: they keep what they read ahead.
    let mut level = Level::new(store, SUPERBUNDLE).map_err(text)?;
    let roads = match roads.get() {
        Some(r) => r,
        None => {
            let names = level.drivable_zones();
            level.prefetch(&names);
            let mut all = Zone::default();
            for n in &names {
                let z = level.zone(n).map_err(text)?;
                add_within(&mut all, &z, [f32::MIN; 2], [f32::MAX; 2]);
            }
            roads.get_or_init(|| all)
        }
    };
    level.prefetch(std::slice::from_ref(name));
    let mut placed = level.zone(name).map_err(text)?;
    drop(level);
    let near = Zone {
        meshes: roads.meshes.clone(),
        placements: (roads.placements.iter())
            .filter(|p| {
                let [x, _, z] = p.transform.trans;
                outline.distance(x, z) <= ROAD_MARGIN
            })
            .cloned()
            .collect(),
        ..Zone::default()
    };
    add_within(&mut placed, &near, [f32::MIN; 2], [f32::MAX; 2]);
    let walked = started.elapsed();
    let mut meshes = Meshes::new(store).map_err(text)?;
    let partitions: Vec<[u8; 16]> = placed.meshes.iter().map(|m| m.partition).collect();
    meshes.prefetch(&partitions);
    let mut scene = build(store, &placed, &mut meshes, None, WORKERS);
    drop(meshes);
    let built = started.elapsed();
    let tree = Tree::read(store).map_err(text)?;
    // The tiles that may touch the outline.
    let keep = |min: [f32; 2], size: f32| {
        let reach = size * std::f32::consts::FRAC_1_SQRT_2;
        outline.distance(min[0] + size / 2.0, min[1] + size / 2.0) <= reach
    };
    let walk = GroundWalk::new_where(&tree, lo, hi, GROUND_SPACING, &keep);
    let mut chunks = Chunks::new(store).map_err(text)?;
    chunks.prefetch(&walk.chunks());
    let ground = walk.finish(|id| chunks.read(id));
    scene::add_ground(&mut scene, &ground, Vec::new());
    let grounded = started.elapsed();
    let grown = |v: [f32; 2], by: f32| v.map(|v| v + by);
    let patch = Patch::over(&scene, grown(lo, -ROAD_MARGIN), grown(hi, ROAD_MARGIN));
    eprintln!(
        "  {}'s ground: {} placements, {} MiB, in {:.1} s (walk {:.1}, meshes {:.1}, terrain {:.1}, gathered {:.1})",
        name.strip_prefix(ART_ZONE).unwrap_or(name),
        placed.placements.len(),
        patch.bytes() >> 20,
        started.elapsed().as_secs_f64(),
        walked.as_secs_f64(),
        (built - walked).as_secs_f64(),
        (grounded - built).as_secs_f64(),
        (started.elapsed() - grounded).as_secs_f64(),
    );
    Ok(patch)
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
mod tests {
    use super::*;
    use crate::drive::tests::quads;
    use nfsh_render::scene::Shading;
    use std::time::Duration;

    /// A row of zones 400 m square along x, the first's corner at the origin.
    fn row(n: usize) -> Vec<Outline> {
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
    fn flat(zone: usize) -> Patch {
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
        let mut s = Streaming::new(row(8), &home, &[0], |z| Ok(flat(z)));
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

    #[test]
    fn the_first_patch_stays_under_the_car_though_it_covers_no_zone_whole() {
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let (go, wait) = mpsc::channel::<()>();
        let mut s = Streaming::new(row(8), &home, &[], move |z| {
            wait.recv().map_err(|e| e.to_string())?;
            Ok(flat(z))
        });
        // Nothing read yet: still on it.
        assert!(s.tick([200.0, 200.0], [0.0; 2]).is_none());
        assert_eq!(s.held.len(), 1);
        drop(go);
        assert!(s.tick([600.0, 200.0], [0.0; 2]).is_some(), "off it");
        assert!(s.held.is_empty());
    }

    #[test]
    fn a_fast_car_gets_the_zones_it_is_heading_for() {
        let home = Surface::of(vec![Arc::new(flat(0))]);
        let mut s = Streaming::new(row(8), &home, &[0], |z| Ok(flat(z)));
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
        let mut s = Streaming::new(row(2), &home, &[0], move |_| {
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
        let mut s = Streaming::new(row(2), &home, &[0], move |z| {
            wait.recv().map_err(|e| e.to_string())?;
            Ok(flat(z))
        });
        for x in 0..100 {
            assert!(s.tick([x as f32, 200.0], [0.0; 2]).is_none());
        }
        go.send(()).unwrap();
        assert!(settled(&mut s, [99.0, 200.0], [0.0; 2]).is_some());
        let mut s = Streaming::new(row(2), &home, &[0], |_| panic!("a bug in a reader"));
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
        let outlines = Level::new(&store, SUPERBUNDLE)
            .and_then(|mut l| l.streamer(WORLD_ART, ART_ZONE))
            .unwrap();
        let name = crate::level::zone_bundle("495");
        let zone = outlines.zones.iter().position(|z| *z == name).unwrap();
        let [lo, hi] = square(&outlines.outlines[zone]).unwrap();
        let start = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let mut s = palm_city(&store, &Surface::default(), &[], start, 0.0).unwrap();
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
