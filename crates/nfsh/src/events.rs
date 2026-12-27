//! `view --drive`: the races a free drive meets ([`frostbite::events`]): at one's start its
//! name shows ([`Driving::offered`]), [`Driving::start_race`] puts the car on its grid among
//! rivals, and some seconds after the finish, or on [`Driving::leave_race`], the drive goes
//! on. The race is read on a thread and its rivals are placed at the load, out of sight till
//! then, so no frame waits.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use frostbite::drift::Scoring;
use frostbite::events::{Event, Kind};
use frostbite::race::{Info, Race};
use frostbite::safehouses::Safehouse;
use frostbite::store::Store;
use nfsh_render::cull::Bounds;
use nfsh_render::scene::{Instance, Scene};

use crate::drive::{Driving, PARKED_DEPTH};
use crate::pursuit::distance;
use crate::race::{Pacer, Run};
use crate::trial::Trial;

/// How near a race's start the car is offered it, in metres (decided by Claude: Heat's trigger there isn't read).
pub const OFFERED_WITHIN: f32 = 25.0;
/// Rivals placed at the load: every race a free drive meets has a grid of four.
pub const POOL: usize = 3;
/// Seconds from the finish to the drive going on, the result read meanwhile.
pub const AFTER: f32 = 8.0;
/// How far a rival of a race that is over must be to be taken away, in metres.
pub const LEFT: f32 = 200.0;
/// How near a grid slot, or a safehouse's door, other cars are taken off it, in metres.
pub(crate) const CLEAR: f32 = 10.0;
/// Seconds the car is held for a grid's zones at most.
const HOLD_MOST: f32 = 60.0;

/// What is read beside the load: the races met and what reading one of them takes, and
/// the safehouses.
pub struct Found {
    pub events: Vec<Event>,
    pub safehouses: Vec<Safehouse>,
    info: Info,
}

impl Found {
    /// From `store`; named by their races where its text can't be read.
    pub fn read(store: &Store) -> Result<Self, String> {
        let text = frostbite::text::Text::read(store, frostbite::text::ENGLISH)
            .inspect_err(|e| eprintln!("  races: unnamed ({e})"))
            .ok();
        let mut events =
            frostbite::events::read(store, text.as_ref()).map_err(|e| e.to_string())?;
        events.retain(Event::in_free_drive);
        let safehouses = frostbite::safehouses::read(store)
            .inspect_err(|e| eprintln!("  safehouses: none ({e})"))
            .unwrap_or_default();
        Ok(Self {
            events,
            safehouses,
            info: Info::read(store).map_err(|e| e.to_string())?,
        })
    }
}

/// How far into a race the drive is.
enum Stage {
    /// In none; the last one's rivals may still be about.
    Free,
    /// Its race is being read.
    Reading(Receiver<Result<Run, String>>),
    /// Held, these seconds so far, until there is ground where the car was put; where it
    /// goes back to if none comes, with its heading (none once it is back there).
    Held(f32, Option<([f32; 3], f32)>),
    /// In it, finished this many seconds ago (0 until then).
    Racing(f32),
}

/// The races of a free drive.
pub struct Events {
    events: Vec<Event>,
    /// Those a drive can go into ([`crate::safehouse`]).
    pub(crate) safehouses: Vec<Safehouse>,
    /// Whether the clock is at night: only its own races are offered.
    pub night: bool,
    store: Option<(Arc<Store>, Arc<Info>)>,
    countdown: f64,
    pacing: Option<frostbite::pacing::Pacing>,
    /// The rivals' cars not racing, out of sight.
    pub(crate) pool: Vec<Driving>,
    stage: Stage,
}

impl Events {
    /// The races a free drive meets at this time of day: the night's by night.
    pub fn starts(&self) -> impl Iterator<Item = &Event> {
        (self.events.iter()).filter(|e| e.night == self.night)
    }

    /// Whether a race is on its way: being read, or its grid's zones are.
    pub fn loading(&self) -> bool {
        matches!(self.stage, Stage::Reading(_) | Stage::Held(..))
    }

    /// The pool's instances, [`PARKED_DEPTH`] below.
    pub fn instances(&self) -> impl Iterator<Item = (usize, Instance, Bounds)> {
        (self.pool.iter())
            .flat_map(Driving::instances)
            .map(|(i, mut instance, local)| {
                // The translation's y.
                instance[7] -= PARKED_DEPTH;
                (i, instance, local)
            })
    }
}

/// What a race is called under its title.
pub fn kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Circuit => "CIRCUIT RACE",
        Kind::Sprint => "SPRINT RACE",
        Kind::OffroadCircuit => "OFF-ROAD CIRCUIT",
        Kind::OffroadSprint => "OFF-ROAD SPRINT",
        Kind::TimeTrial => "TIME TRIAL",
        Kind::Drift => "DRIFT TRIAL",
    }
}

/// The run of `event`'s race, with its score to be if it is a drift trial.
fn read(store: &Store, info: &Info, event: &Event) -> Result<Run, String> {
    let race = Race::read_with(store, &event.race, info).map_err(|e| e.to_string())?;
    let trial = match (event.kind, event.target) {
        (Kind::Drift, Some(target)) => {
            let scoring = Scoring::read(store).map_err(|e| e.to_string())?;
            Some(Trial::new(Arc::new(scoring), &race, target))
        }
        (Kind::Drift, None) => return Err(format!("{}: no target score", event.race)),
        _ => None,
    };
    let mut run = Run::new(race);
    run.trial = trial;
    Ok(run)
}

impl Driving {
    /// The races `found` are met from now on, against rivals driving `models` placed in
    /// `scene` out of sight; with no models the starts only show their names.
    pub fn add_events(
        &mut self,
        store: &Arc<Store>,
        scene: &mut Scene,
        found: Found,
        models: &[(String, String)],
    ) -> Result<(), String> {
        let began = std::time::Instant::now();
        let heading = self.car.heading;
        let pool = self.rival_cars(store, scene, models, &[(self.car.position, heading); POOL])?;
        let countdown = frostbite::race::countdown(store)
            .inspect_err(|e| eprintln!("  races: no countdown ({e})"))
            .map_or(0.0, f64::from);
        let pacing = frostbite::pacing::Pacing::read(store)
            .inspect_err(|e| eprintln!("  races: Heat's pacing unread, rivals go all out ({e})"))
            .ok();
        let events = Events {
            events: found.events,
            safehouses: found.safehouses,
            night: false,
            store: (!models.is_empty()).then(|| (Arc::clone(store), Arc::new(found.info))),
            countdown,
            pacing,
            pool,
            stage: Stage::Free,
        };
        for (i, instance, _) in events.instances() {
            if let Some(at) = scene.instances.get_mut(i) {
                *at = instance;
            }
        }
        eprintln!(
            "  races: {} to meet, {} safehouses, {} rivals waiting, placed in {:.2} s",
            events.events.len(),
            events.safehouses.len(),
            events.pool.len(),
            began.elapsed().as_secs_f64()
        );
        self.events = Some(Box::new(events));
        Ok(())
    }

    /// What the drive meets, while it may stop for it: not in a race, one on its way, a
    /// pursuit or the garage.
    pub(crate) fn roaming(&self) -> Option<&Events> {
        let e = self.events.as_deref()?;
        let chased = (self.cops.as_ref()).is_some_and(|c| !c.pursuit.over());
        let free =
            matches!(e.stage, Stage::Free) && self.garage.is_none() && self.swap.coming.is_none();
        (free && self.race.is_none() && !chased).then_some(e)
    }

    /// Where the races of the clock's time of day start, while the drive may stop for
    /// one ([`Driving::roaming`]).
    pub fn race_starts(&self) -> Vec<[f32; 3]> {
        (self.roaming().iter())
            .flat_map(|e| e.events.iter().filter(|of| of.night == e.night))
            .map(|of| of.start)
            .collect()
    }

    /// The race offered where the car is: the nearest start within [`OFFERED_WITHIN`], of
    /// the clock's time of day; none in a race or a pursuit.
    pub fn offered(&self) -> Option<&Event> {
        let e = self.roaming()?;
        let gap = |of: &Event| distance(of.start, self.car.position);
        (e.events.iter())
            .filter(|of| of.night == e.night && gap(of) <= OFFERED_WITHIN)
            .min_by(|a, b| gap(a).total_cmp(&gap(b)))
    }

    /// Enters the race offered, if one is: it is read on a thread, and begins once it is.
    pub fn start_race(&mut self) {
        let Some(event) = self.offered().cloned() else {
            return;
        };
        let Some(events) = &mut self.events else {
            return;
        };
        let Some((store, info)) = events.store.clone() else {
            return;
        };
        let (tell, told) = mpsc::channel();
        std::thread::spawn(move || {
            // With the drive gone nobody listens.
            let _ = tell.send(read(&store, &info, &event));
        });
        events.stage = Stage::Reading(told);
    }

    /// Leaves the race the drive entered, driven on from where the car is.
    pub fn leave_race(&mut self) {
        if let Some(e) = &mut self.events
            && let Stage::Racing(_) = e.stage
        {
            e.stage = Stage::Free;
            (self.race, self.pacer) = (None, None);
            self.stream_props(None);
            eprintln!("  race: over, driving on");
        }
    }

    /// A frame of `dt` seconds of the races, before the car's ticks: one read is entered,
    /// one finished a while ago left, and its rivals taken away once far. Whether the car
    /// is held, nothing moving, its grid's zones still to come.
    pub(crate) fn race_events(&mut self, dt: f32) -> bool {
        let Some(events) = &mut self.events else {
            return false;
        };
        match &mut events.stage {
            Stage::Free => {
                let at = self.car.position;
                self.take_away(|r| distance(r, at) > LEFT);
            }
            Stage::Reading(told) => match told.try_recv() {
                Ok(Ok(run)) => self.enter(run),
                Ok(Err(e)) => {
                    eprintln!("  race: not entered ({e})");
                    events.stage = Stage::Free;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    eprintln!("  race: not entered (its reading failed)");
                    events.stage = Stage::Free;
                }
            },
            Stage::Held(..) => {}
            Stage::Racing(since) => {
                if self.race.as_ref().is_none_or(|r| r.finished.is_some()) {
                    *since += dt;
                    if *since > AFTER {
                        self.leave_race();
                    }
                }
            }
        }
        self.hold(dt)
    }

    /// Streams the props of `race` from now on, or with none takes the last one's away.
    fn stream_props(&mut self, race: Option<&Race>) {
        if let Some(s) = &mut self.streaming {
            s.race(race.map(|r| frostbite::race::partition(&r.name)));
        }
    }

    /// Puts the car, and the pool's but in a drift trial, on the grid of `run`'s race, held
    /// until it has ground.
    fn enter(&mut self, run: Run) {
        self.take_away(|_| true);
        let race = &run.race;
        self.stream_props(Some(race));
        let back = (self.car.position, self.car.heading);
        let Some(events) = &mut self.events else {
            return;
        };
        events.stage = Stage::Held(0.0, Some(back));
        let slots = match run.trial {
            Some(_) => Vec::new(),
            None => race.rival_slots(),
        };
        let (start, heading) = (race.start().trans, race.heading());
        let run = run.with_countdown(events.countdown);
        self.pacer = (events.pacing.clone()).map(|p| Pacer::new(p, &run.race));
        let racing = slots.len().min(events.pool.len());
        for (mut d, slot) in events.pool.drain(..racing).zip(&slots) {
            let f = slot.forward;
            d.put(slot.trans, f[0].atan2(f[2]).to_degrees());
            self.rivals.push(crate::race::Rival::new(d, run.clone()));
        }
        eprintln!(
            "  race: {}, {} gates, {} lap(s), {racing} rivals",
            run.race.name,
            run.race.gates.len(),
            run.race.laps
        );
        self.race = Some(run);
        self.put(start, heading);
        // A pursuit over leaves its cops standing about: not on the grid.
        if let Some(cops) = &mut self.cops {
            cops.chasing = 0;
        }
    }

    /// While held: whether still so after `dt` seconds more. With the zones under every car
    /// in, the race's props in them, they are stood on the ground, the grid cleared of other cars; with none in
    /// [`HOLD_MOST`], the car goes back to where it was.
    fn hold(&mut self, dt: f32) -> bool {
        let Some(events) = &mut self.events else {
            return false;
        };
        let Stage::Held(waited, back) = &mut events.stage else {
            return false;
        };
        *waited += dt;
        let late = *waited > HOLD_MOST;
        let back = *back;
        let cars = || std::iter::once(&self.car).chain(self.rivals.iter().map(|r| &r.d.car));
        let at: Vec<[f32; 3]> = cars().map(|c| c.position).collect();
        let streamed = |[x, _, z]: [f32; 3]| {
            (self.streaming.as_ref()).is_none_or(|s| s.held_at([x, z])) && self.surface.covers(x, z)
        };
        if at.iter().all(|&p| streamed(p)) || (late && back.is_none()) {
            events.stage = match self.race {
                Some(_) => Stage::Racing(0.0),
                None => Stage::Free,
            };
            self.put(self.car.position, self.car.heading);
            for r in &mut self.rivals {
                r.d.put(r.d.car.position, r.d.car.heading);
            }
            if let Some(traffic) = &mut self.traffic {
                traffic.clear(&at, CLEAR);
            }
            if let Some(parked) = &mut self.parked {
                parked.clear(&at, CLEAR);
            }
            return false;
        }
        if late && let Some((from, heading)) = back {
            eprintln!("  race: left, its grid's ground didn't come");
            events.stage = Stage::Held(0.0, None);
            (self.race, self.pacer) = (None, None);
            self.stream_props(None);
            self.take_away(|_| true);
            self.put(from, heading);
        }
        true
    }

    /// Takes the rivals whose place is `far` back to the pool, out of sight.
    fn take_away(&mut self, far: impl Fn([f32; 3]) -> bool) {
        let Some(events) = &mut self.events else {
            return;
        };
        let gone = (self.rivals).extract_if(.., |r| far(r.d.car.position));
        events.pool.extend(gone.map(|r| r.d));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::drive::Input;
    use crate::drive::tests::{ground, quads, still};
    use crate::race::tests::sprint;

    fn event(race: &str, z: f32, night: bool) -> Event {
        Event {
            race: race.into(),
            title: race.to_uppercase(),
            kind: Kind::Sprint,
            origin: frostbite::events::Origin::World,
            night,
            start: [0.0, 0.0, z],
            target: None,
        }
    }

    /// A drive at the origin on flat ground, `events` about it and two cars in the pool.
    pub(crate) fn free(events: Vec<Event>) -> Driving {
        let mut d = still();
        let surface = crate::drive::Surface::new(&quads(&[ground()]), [0.0; 2], 400.0);
        d.surface = Arc::new(surface);
        let pool = (0..2).map(|_| {
            let mut car = still();
            car.surface = Arc::clone(&d.surface);
            car
        });
        d.events = Some(Box::new(Events {
            events,
            safehouses: Vec::new(),
            night: false,
            store: None,
            countdown: 1.0,
            pacing: None,
            pool: pool.collect(),
            stage: Stage::Free,
        }));
        d
    }

    /// [`sprint`] as the reading thread hands it over, its rivals' slots beside the car's.
    fn read(d: &mut Driving) {
        read_as(d, None);
    }

    /// [`read`], a drift trial with one.
    fn read_as(d: &mut Driving, trial: Option<Trial>) {
        let mut race = sprint();
        let slot = |x: f32| {
            let mut t = race.grid;
            t.trans[0] += x;
            t
        };
        race.slots = vec![slot(0.0), slot(-5.0), slot(5.0)];
        (race.player, race.racers) = (0, 3);
        let (tell, told) = mpsc::channel();
        let mut run = Run::new(race);
        run.trial = trial;
        tell.send(Ok(run)).unwrap();
        d.events.as_mut().unwrap().stage = Stage::Reading(told);
    }

    fn pooled(d: &Driving) -> usize {
        d.events.as_ref().unwrap().pool.len()
    }

    #[test]
    fn the_nearest_start_of_the_clocks_time_is_offered_out_of_a_pursuit() {
        let mut d = free(vec![
            event("far", 40.0, false),
            event("near", 20.0, false),
            event("nearer", 10.0, true),
        ]);
        let offered = |d: &Driving| d.offered().map(|e| e.race.clone());
        assert_eq!(offered(&d).as_deref(), Some("near"));
        d.events.as_mut().unwrap().night = true;
        assert_eq!(offered(&d).as_deref(), Some("nearer"));
        d.car.position[2] = -100.0;
        assert_eq!(offered(&d), None);
        d.car.position[2] = 0.0;
        d.cops = Some(Box::new(crate::drive::tests::chased_by(still())));
        assert_eq!(offered(&d), None);
    }

    #[test]
    fn a_race_is_entered_finished_and_driven_on_from() {
        let mut d = free(vec![event("near", 0.0, false)]);
        read(&mut d);
        assert!(d.offered().is_none() && d.events.as_ref().unwrap().loading());
        d.step(Input::default(), 1.0 / 60.0);
        assert!(d.race.is_some() && !d.events.as_ref().unwrap().loading());
        assert_eq!((d.rivals.len(), pooled(&d)), (2, 0));
        assert_eq!(d.place().map(|p| p.1), Some(3));
        // Over the line: the race stays a while, then is left; the rivals near stay about.
        d.race.as_mut().unwrap().finished = Some(1.0);
        for _ in 0..7 * 60 {
            d.step(Input::default(), 1.0 / 60.0);
        }
        assert!(d.race.is_some());
        for _ in 0..2 * 60 {
            d.step(Input::default(), 1.0 / 60.0);
        }
        assert!(d.race.is_none());
        assert_eq!(d.rivals.len() + pooled(&d), 2);
        // Far from them they are taken away.
        d.rivals
            .iter_mut()
            .for_each(|r| r.d.car.position[2] += 300.0);
        d.step(Input::default(), 1.0 / 60.0);
        assert_eq!((d.rivals.len(), pooled(&d)), (0, 2));
        assert!(d.offered().is_some());
    }

    #[test]
    fn a_drift_trial_is_driven_alone_scored_paid_and_driven_on_from() {
        use crate::career::tests::career;
        for (target, pays) in [(50, true), (1_000_000, false)] {
            let mut d = free(vec![event("near", 0.0, false)]);
            d.career = Some(career(None));
            let bank = d.career.as_ref().unwrap().save.bank;
            read_as(&mut d, Some(crate::trial::tests::trial(target)));
            d.step(Input::default(), 1.0 / 60.0);
            assert_eq!((d.rivals.len(), pooled(&d)), (0, 2));
            assert_eq!(d.place(), Some((1, 1)));
            // Up the road to the finish, sliding from GO.
            for _ in 0..40 * 60 {
                let run = d.race.as_ref().unwrap();
                if run.finished.is_some() {
                    break;
                }
                if run.started() {
                    (d.car.speed, d.car.slide, d.car.yaw_rate) = (20.0, 5.0, 0.0);
                    (d.car.heading, d.car.position[0]) = (0.0, 0.0);
                }
                d.step(Input::default(), 1.0 / 60.0);
            }
            let run = d.race.as_ref().unwrap();
            let trial = run.trial.as_ref().unwrap();
            assert!(run.finished.is_some() && trial.score() > 1000, "{trial:?}");
            assert_eq!(trial.won(), pays);
            let paid = d.career.as_ref().unwrap().save.bank - bank;
            assert_eq!(paid > 0, pays, "{paid}");
            for _ in 0..9 * 60 {
                d.step(Input::default(), 1.0 / 60.0);
            }
            assert!(d.race.is_none());
        }
    }

    #[test]
    fn a_race_can_be_left_and_entered_again() {
        let mut d = free(vec![event("near", 0.0, false)]);
        for _ in 0..2 {
            read(&mut d);
            d.step(Input::default(), 1.0 / 60.0);
            assert_eq!((d.rivals.len(), pooled(&d)), (2, 0));
            assert!(d.race.as_ref().is_some_and(|r| r.next == 0));
            d.leave_race();
            assert!(d.race.is_none() && d.offered().is_some());
        }
    }

    #[test]
    fn a_grid_with_no_ground_holds_the_car_then_gives_it_back() {
        let mut d = free(vec![event("near", 0.0, false)]);
        read(&mut d);
        let bare = Arc::new(crate::drive::Surface::of(Vec::new()));
        let whole = std::mem::replace(&mut d.surface, bare);
        d.car.position = [3.0, 0.0, 4.0];
        d.step(Input::default(), 0.1);
        assert!(d.race.is_some() && d.events.as_ref().unwrap().loading());
        let held = d.car.position;
        let gas = Input::keys(true, false, false, false);
        for _ in 0..300 {
            d.step(gas, 0.1);
        }
        assert_eq!(d.car.position, held);
        assert_eq!(d.race.as_ref().unwrap().ticks, 0);
        for _ in 0..310 {
            d.step(gas, 0.1);
        }
        assert!(d.race.is_none());
        assert_eq!((d.car.position, pooled(&d)), ([3.0, 0.0, 4.0], 2));
        d.surface = whole;
        d.step(gas, 0.1);
        assert!(!d.events.as_ref().unwrap().loading());
        d.step(gas, 0.1);
        assert!(d.car.speed > 0.0);
    }
}
