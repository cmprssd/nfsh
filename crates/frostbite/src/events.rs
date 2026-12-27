//! Palm City's race events as a free drive meets them: where each one is started, what it
//! is called, and whether it is the day's or the night's, from Heat's gameplay info
//! collection (see `docs/FORMATS.md`, "Gameplay info").

use std::collections::HashMap;

use crate::ebx::{Partition, Ref, Value};
use crate::level::{elements, field, transform};
use crate::race::{self, INFO_COLLECTION, each_value, event_id, parse_info, read_ebx};
use crate::store::Store;
use crate::text::Text;
use crate::{Result, bail};

/// The keys of an event's start, its tags and its name's text id.
const START: &str = "gameplay/gameplayinfo/eventstartlocation";
const TAGS: &str = "gameplay/gameplayinfo/eventtags";
const NAME: &str = "gameplay/gameplayinfo/eventname";
/// The key of the text id of what kind of event it is, and how those ids start.
const KIND: &str = "gameplay/gameplayinfo/eventtypename";
const KIND_ID: &str = "ID_GAMEMODES_EVENTTYPE_";

/// The key of the score a drift trial asks for.
const TARGET: &str = "gameplay/gameplayinfo/targetscoreint";

/// What an event asks of its driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Circuit,
    Sprint,
    OffroadCircuit,
    OffroadSprint,
    /// Alone against the clock (the `autolog` ones).
    TimeTrial,
    /// Scored by drifting.
    Drift,
}

impl Kind {
    /// The kind whose name's text id is `id`.
    fn of(id: &str) -> Option<Self> {
        Some(match id.strip_prefix(KIND_ID)? {
            "CIRCUITRACE" => Self::Circuit,
            "SPRINTRACE" => Self::Sprint,
            "OFFROAD_CIRCUITRACE" => Self::OffroadCircuit,
            "OFFROAD_SPRINTRACE" => Self::OffroadSprint,
            "TIMETRIAL" => Self::TimeTrial,
            "DRIFTTRIAL" => Self::Drift,
            _ => return None,
        })
    }
}

/// Where an event comes from, by its tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Origin {
    /// The open world's own (`genericevent`).
    World,
    /// One of the story's missions (`storyevent`, `genericevent+drivingstory`...).
    Story,
    /// A car pack's, sold apart (`carpack_02`).
    CarPack,
}

/// An event of Palm City with a route ([`race::names`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// The race ([`race::Race::read`]).
    pub race: String,
    /// Its name in Heat's text (`MCQUEEN`), or the race's without one.
    pub title: String,
    pub kind: Kind,
    pub origin: Origin,
    /// Whether it is the night's, else the day's.
    pub night: bool,
    /// Where it is started from: on its grid for most, up to 6.7 km from it.
    pub start: [f32; 3],
    /// The score a drift trial asks for, before its difficulty's scale
    /// ([`crate::drift::Scoring::target`]).
    pub target: Option<u32>,
}

impl Event {
    /// Whether a free drive meets it: the open world's own, but for the time trials, built
    /// round other players' times.
    pub fn in_free_drive(&self) -> bool {
        self.kind != Kind::TimeTrial && self.origin == Origin::World
    }
}

/// Every event of `store` with a route and an entry in the collection, by its race's
/// name, named by `text`.
pub fn read(store: &Store, text: Option<&Text>) -> Result<Vec<Event>> {
    let data = read_ebx(store, INFO_COLLECTION)?;
    let infos = Infos::parse(&Partition::parse(&data)?, store)?;
    let mut out = Vec::new();
    for race in race::names(store) {
        let Some(id) = event_id(store, &race)? else {
            continue;
        };
        out.extend(infos.event(race, id, text));
    }
    if out.is_empty() {
        bail!("{INFO_COLLECTION}: no events");
    }
    Ok(out)
}

/// The collection's values an [`Event`] is made of, by gameplay info id.
#[derive(Debug, Default)]
struct Infos {
    starts: HashMap<u64, [f32; 3]>,
    tags: HashMap<u64, Vec<String>>,
    names: HashMap<u64, String>,
    kinds: HashMap<u64, Kind>,
    targets: HashMap<u64, u32>,
}

impl Infos {
    fn parse(p: &Partition, store: &Store) -> Result<Self> {
        let key =
            |name| Ok::<_, crate::Error>(Partition::parse(&read_ebx(store, name)?)?.header.guid);
        let mut out = Self::default();
        each_value(p, "GameplayInfoLocationData", key(START)?, |id, d| {
            let at = transform(p, field(p, d, "Location")?)?.trans;
            if at.iter().all(|x| x.is_finite()) {
                out.starts.insert(id, at);
            }
            Ok(())
        })?;
        each_value(p, "GameplayInfoStringData", key(NAME)?, |id, d| {
            if let Some(Value::String(Some(s))) = field(p, d, "Value")? {
                out.names.insert(id, s.to_owned());
            }
            Ok(())
        })?;
        each_value(p, "GameplayInfoStringData", key(KIND)?, |id, d| {
            if let Some(Value::String(Some(s))) = field(p, d, "Value")?
                && let Some(kind) = Kind::of(s)
            {
                out.kinds.insert(id, kind);
            }
            Ok(())
        })?;
        each_value(p, "GameplayInfoEventDetailsData", key(TAGS)?, |id, d| {
            let mut tags = Vec::new();
            for v in elements(p, d, "Tags")? {
                let Value::Class(Ref::Import(k)) = v else {
                    continue;
                };
                let name = p.imports.get(k).map(|i| store.partition_name(&i.partition));
                if let Some(Some(name)) = name {
                    let last = name.rsplit('/').next().unwrap_or(name);
                    tags.push(last.to_ascii_lowercase());
                }
            }
            out.tags.insert(id, tags);
            Ok(())
        })?;
        out.targets = parse_info(p, "GameplayInfoIntData", key(TARGET)?, "Value")?;
        Ok(out)
    }

    /// The event of `race`, whose gameplay info id is `id`; none where its start, its
    /// kind or its tags aren't all there.
    fn event(&self, race: String, id: u64, text: Option<&Text>) -> Option<Event> {
        let tags = self.tags.get(&id)?;
        let (night, origin) = tagged(tags)?;
        let title = self.names.get(&id).and_then(|n| text?.get(n));
        Some(Event {
            title: title.unwrap_or_else(|| race.to_ascii_uppercase()),
            kind: *self.kinds.get(&id)?,
            origin,
            night,
            start: *self.starts.get(&id)?,
            target: self.targets.get(&id).copied(),
            race,
        })
    }
}

/// Whether an event of these `tags` is the night's, and where it comes from; none if
/// they don't say.
fn tagged(tags: &[String]) -> Option<(bool, Origin)> {
    let has = |t: &str| tags.iter().any(|x| x == t);
    let night = match (has("nightevent"), has("dayevent")) {
        (night, day) if night != day => night,
        _ => return None,
    };
    let origin = if tags.iter().any(|t| t.starts_with("carpack_")) {
        Origin::CarPack
    } else if tags
        .iter()
        .any(|t| t.ends_with("story") || t.ends_with("storyevent"))
    {
        Origin::Story
    } else if has("genericevent") {
        Origin::World
    } else {
        return None;
    };
    Some((night, origin))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn an_events_tags_say_its_time_and_where_it_comes_from() {
        let of = |s| tagged(&tags(s));
        assert_eq!(
            of("authoredevent circuitrace nightevent genericevent d7_circuitrace_01"),
            Some((true, Origin::World))
        );
        assert_eq!(
            of("sprintrace dayevent genericevent+drivingstory"),
            Some((false, Origin::Story))
        );
        assert_eq!(of("nightevent storyevent"), Some((true, Origin::Story)));
        assert_eq!(of("dayevent carpack_02"), Some((false, Origin::CarPack)));
        assert_eq!(of("genericevent"), None);
        assert_eq!(of("dayevent nightevent genericevent"), None);
        assert_eq!(of("dayevent circuitrace"), None);
    }

    #[test]
    fn an_event_wants_its_start_and_its_kind_but_not_its_name() {
        let mut infos = Infos::default();
        infos.tags.insert(7, tags("dayevent genericevent"));
        infos.kinds.insert(7, Kind::Sprint);
        assert_eq!(infos.event("d1_sprintrace_26".into(), 7, None), None);
        infos.starts.insert(7, [1.0, 2.0, 3.0]);
        let e = infos.event("d1_sprintrace_26".into(), 7, None).unwrap();
        assert_eq!(e.title, "D1_SPRINTRACE_26");
        assert!(e.in_free_drive() && !e.night);
        infos.kinds.insert(7, Kind::Drift);
        let e = infos.event("d1_sprintrace_26".into(), 7, None).unwrap();
        assert!(e.in_free_drive());
        infos.kinds.insert(7, Kind::TimeTrial);
        let e = infos.event("d1_sprintrace_26".into(), 7, None).unwrap();
        assert!(!e.in_free_drive());
    }

    /// Palm City's events from the store `NFSH_STORE` points at, counted by hand from the
    /// collection's text (2026-12-11).
    #[test]
    fn reads_palm_citys_events() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let text = Text::read(&store, crate::text::ENGLISH).unwrap();
        let began = std::time::Instant::now();
        let events = read(&store, Some(&text)).unwrap();
        eprintln!("{} events in {:.2?}", events.len(), began.elapsed());
        assert_eq!(events.len(), 154);
        let met: Vec<_> = events.iter().filter(|e| e.in_free_drive()).collect();
        let night = met.iter().filter(|e| e.night).count();
        assert_eq!((met.len() - night, night), (46, 42));
        let unnamed = |e: &&&Event| e.title.eq_ignore_ascii_case(&e.race);
        assert_eq!(met.iter().filter(unnamed).count(), 0);

        let c = events.iter().find(|e| e.race == "d7_circuitrace_01");
        let c = c.unwrap();
        assert_eq!((c.title.as_str(), c.kind), ("MCQUEEN", Kind::Circuit));
        assert!(c.night && c.in_free_drive());
        let off = race::dist(c.start, [5423.8, 63.4, -670.4]);
        assert!(off < 1.0, "{:?}", c.start);
        assert_eq!(c.target, None);

        // The drift trials: the score each asks for and its laps, none from one place to
        // another.
        let laps = race::Info::read(&store).unwrap().laps;
        let mut drifts: Vec<_> = (events.iter().filter(|e| e.kind == Kind::Drift))
            .map(|e| {
                let id = event_id(&store, &e.race).unwrap().unwrap();
                let name = e.race.replace("_drifttrial_", " ");
                (name, e.target.unwrap(), laps.get(&id).copied())
            })
            .collect();
        drifts.sort();
        let want = [
            ("d1 10", 175_000, Some(3)),
            ("d1 12", 175_000, Some(3)),
            ("d2 12", 75_000, None),
            ("d2 13", 110_000, Some(3)),
            ("d3 02", 90_000, Some(2)),
            ("d3 07", 90_000, Some(3)),
            ("d3 08", 60_000, Some(3)),
            ("d3 09", 100_000, Some(2)),
            ("d4 11", 90_000, Some(3)),
            ("d4 12", 70_000, Some(3)),
            ("d4 13", 140_000, None),
            ("d4 14", 50_000, None),
            ("d4 15", 140_000, None),
            ("d4 16", 50_000, None),
            ("d4 17", 100_000, None),
            ("d4 18", 200_000, None),
            ("d4 19", 200_000, Some(3)),
            ("d7 09", 125_000, Some(3)),
        ];
        assert_eq!(drifts, want.map(|(n, t, l)| (n.to_owned(), t, l)));
    }
}
