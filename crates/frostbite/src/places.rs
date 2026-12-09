//! Where the player is, as the cops' radio names it: Palm City's districts and
//! locations, each a voice-over tag (`HashId`, the value the radio's `district_ID` and
//! `location_ID` keys take) and an outline on the ground, and the heading as a compass
//! point. Heat wires each `RaceVoiceOverLocationEntityData` (its tag and kind) to a
//! `RaceVolumeVectorShapeData` (its outline) by the link connections of
//! [`WORLD`]; described in `docs/FORMATS.md`, "Where the radio says the player is".

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use crate::cop_radio::{EAST, NORTH, SOUTH, WEST};
use crate::ebx::{Partition, Ref, Value};
use crate::level::{elements, field, vec3};
use crate::store::{Entries, Store};
use crate::zonegrid::Outline;
use crate::{Result, bail};

/// The sub-world whose link connections join each district's and location's
/// voice-over entity to its shape.
pub const WORLD: &str = "levels/mainlevel/world_spatialdistricts";

/// The most places read: far above Heat's 18 districts and 15 locations.
const MOST_PLACES: usize = 256;
/// The most points an outline has: far above any (the largest about 60).
const MOST_POINTS: usize = 4096;

/// What a place is: a district (`district_ID`) or a location in one (`location_ID`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    District,
    Location,
}

/// A district or location: its voice-over tag's `HashId` and name, its outline on the
/// ground (x, z) and how far past it still counts (`PerimeterSize`, metres).
#[derive(Debug, Clone)]
pub struct Place {
    pub tag: u32,
    pub name: String,
    pub kind: Kind,
    pub outline: Outline,
    pub perimeter: f32,
}

/// Every district and location.
#[derive(Debug, Clone, Default)]
pub struct Places {
    pub districts: Vec<Place>,
    pub locations: Vec<Place>,
}

impl Places {
    /// Reads them from [`WORLD`] in `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let mut entries = store.entries()?;
        let world = bytes_named(store, &mut entries, WORLD)?;
        let w = Partition::parse(&world)?;
        let Some(sub) = w.instances.first().map(|i| w.object(i)) else {
            bail!("{WORLD}: no instances");
        };
        let mut cache: HashMap<[u8; 16], Vec<u8>> = HashMap::new();
        let mut out = Self::default();
        for link in elements(&w, sub, "LinkConnections")? {
            let Value::Struct(link) = link else {
                bail!("{WORLD}: a link connection that isn't a struct");
            };
            let end = |name| match field(&w, link, name)? {
                Some(Value::Class(Ref::Import(i))) => match w.imports.get(i) {
                    Some(import) => Ok(Some(*import)),
                    None => bail!("{WORLD}: import {i} out of range"),
                },
                _ => Ok(None),
            };
            let (Some(source), Some(target)) = (end("Source")?, end("Target")?) else {
                continue;
            };
            for import in [source, target] {
                if let Entry::Vacant(e) = cache.entry(import.partition) {
                    e.insert(bytes_of(store, &mut entries, import.partition)?);
                }
            }
            let s = Partition::parse(&cache[&source.partition])?;
            let Some(entity) = object(&s, source.instance) else {
                continue;
            };
            if s.type_name(entity.type_index) != "RaceVoiceOverLocationEntityData" {
                continue;
            }
            let t = Partition::parse(&cache[&target.partition])?;
            let Some(shape) = object(&t, target.instance) else {
                bail!(
                    "{WORLD}: a voice-over location linked to nothing in {}",
                    t.name
                );
            };
            if t.type_name(shape.type_index) != "RaceVolumeVectorShapeData" {
                continue;
            }
            let kind = match field(&s, entity, "LocationType")? {
                Some(Value::Enum(v, ty)) => match s.enum_member(ty, v) {
                    Some("RaceVoiceOverLocationType_District") => Kind::District,
                    Some("RaceVoiceOverLocationType_Location") => Kind::Location,
                    _ => continue,
                },
                other => bail!("{}: LocationType is {other:?}", s.name),
            };
            let perimeter = match field(&s, entity, "PerimeterSize")? {
                Some(Value::Float32(x)) if x.is_finite() && x >= 0.0 => x,
                other => bail!("{}: PerimeterSize is {other:?}", s.name),
            };
            let Ref::Import(tag) = crate::level::class_ref(&s, entity, "VoiceOverTag")? else {
                bail!("{}: a voice-over location with no tag", s.name);
            };
            let Some(tag) = s.imports.get(tag) else {
                bail!("{}: import {tag} out of range", s.name);
            };
            let (tag, name) = voice_over_tag(store, &mut entries, tag.partition)?;
            let outline = outline(&t, shape)?;
            let place = Place {
                tag,
                name,
                kind,
                outline,
                perimeter,
            };
            match kind {
                Kind::District => out.districts.push(place),
                Kind::Location => out.locations.push(place),
            }
            if out.districts.len() + out.locations.len() > MOST_PLACES {
                bail!("{WORLD}: over {MOST_PLACES} places");
            }
        }
        if out.districts.is_empty() {
            bail!("{WORLD}: no districts");
        }
        Ok(out)
    }

    /// The district at (`x`, `z`): see [`at`].
    pub fn district_at(&self, x: f32, z: f32) -> Option<&Place> {
        at(&self.districts, x, z)
    }

    /// The location at (`x`, `z`): see [`at`].
    pub fn location_at(&self, x: f32, z: f32) -> Option<&Place> {
        at(&self.locations, x, z)
    }
}

/// The place of `places` whose outline holds (`x`, `z`), else the nearest within its
/// perimeter of it; none when there is neither.
pub fn at(places: &[Place], x: f32, z: f32) -> Option<&Place> {
    if let Some(p) = places.iter().find(|p| p.outline.contains(x, z)) {
        return Some(p);
    }
    (places.iter())
        .map(|p| (p, p.outline.distance(x, z)))
        .filter(|(p, d)| *d <= p.perimeter)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(p, _)| p)
}

/// The compass point (`direction_of_travel`'s [`NORTH`] to [`WEST`]) nearest the way
/// a car heading `heading` degrees (from +z towards +x) goes, moving forward or, with
/// `reverse`, backward. Heat's freeway signs have north at -z and east at +x
/// (FORMATS "Where the radio says the player is"): heading 0 is south, 90 east.
pub fn direction(heading: f32, reverse: bool) -> u32 {
    let travel = if reverse { heading + 180.0 } else { heading };
    if !travel.is_finite() {
        return 0;
    }
    let quarter = (travel / 90.0).round().rem_euclid(4.0) as u32;
    [SOUTH, EAST, NORTH, WEST][quarter as usize]
}

/// The outline of the shape `o`: its points on the ground, closed.
fn outline(p: &Partition, o: crate::ebx::Object) -> Result<Outline> {
    let points = elements(p, o, "Points")?;
    if points.len() < 3 || points.len() > MOST_POINTS {
        bail!("{}: a shape of {} points", p.name, points.len());
    }
    let points = (points.into_iter())
        .map(|v| vec3(p, Some(v)).map(|[x, _, z]| [x, z]))
        .collect::<Result<Vec<_>>>()?;
    if points.iter().flatten().any(|v| !v.is_finite()) {
        bail!("{}: a shape's point isn't finite", p.name);
    }
    let edges = (0..points.len())
        .map(|k| {
            let ([x0, z0], [x1, z1]) = (points[k], points[(k + 1) % points.len()]);
            [x0, z0, x1 - x0, z1 - z0]
        })
        .collect();
    Ok(Outline {
        near: 0.0,
        far: 0.0,
        edges,
    })
}

/// The voice-over tag in partition `guid`: its `HashId` and name.
fn voice_over_tag(store: &Store, entries: &mut Entries, guid: [u8; 16]) -> Result<(u32, String)> {
    let bytes = bytes_of(store, entries, guid)?;
    let p = Partition::parse(&bytes)?;
    let Some(o) = p.instances.first().map(|i| p.object(i)) else {
        bail!("{}: no instances", p.name);
    };
    let hash = match field(&p, o, "HashId")? {
        Some(Value::UInt(h)) => u32::try_from(h).ok(),
        Some(Value::Int(h)) => Some(h as u32),
        _ => None,
    };
    match hash {
        Some(h) if h != 0 => Ok((h, p.name.to_owned())),
        _ => bail!("{}: no HashId", p.name),
    }
}

/// The exported instance `guid` of `p`.
fn object<'a>(p: &Partition<'a>, guid: [u8; 16]) -> Option<crate::ebx::Object> {
    (p.instances.iter())
        .find(|i| i.guid == Some(guid))
        .map(|i| p.object(i))
}

fn bytes_named(store: &Store, entries: &mut Entries, name: &str) -> Result<Vec<u8>> {
    let Some(asset) = store.ebx(name) else {
        bail!("no ebx named {name} in the store");
    };
    entries
        .read(asset.location)
        .map_err(|e| crate::Error(format!("{name}: {e}")))
}

fn bytes_of(store: &Store, entries: &mut Entries, guid: [u8; 16]) -> Result<Vec<u8>> {
    match store.partition_name(&guid) {
        Some(name) => bytes_named(store, entries, name),
        None => bail!("{WORLD}: a partition not in the store"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(tag: u32, kind: Kind, [x, z]: [f32; 2], side: f32) -> Place {
        let edges = vec![
            [x, z, side, 0.0],
            [x + side, z, 0.0, side],
            [x + side, z + side, -side, 0.0],
            [x, z + side, 0.0, -side],
        ];
        Place {
            tag,
            name: format!("{tag}"),
            kind,
            outline: Outline {
                near: 0.0,
                far: 0.0,
                edges,
            },
            perimeter: 50.0,
        }
    }

    #[test]
    fn a_place_holds_what_is_inside_it_or_within_its_perimeter() {
        let places = [
            square(1, Kind::Location, [0.0, 0.0], 100.0),
            square(2, Kind::Location, [300.0, 0.0], 100.0),
        ];
        assert_eq!(at(&places, 50.0, 50.0).map(|p| p.tag), Some(1));
        assert_eq!(at(&places, 350.0, 50.0).map(|p| p.tag), Some(2));
        // 40 m past the first's edge: within its 50 m perimeter.
        assert_eq!(at(&places, 140.0, 50.0).map(|p| p.tag), Some(1));
        // Between them, nearer the second.
        assert_eq!(at(&places, 260.0, 50.0).map(|p| p.tag), Some(2));
        // 100 m from either.
        assert_eq!(at(&places, 200.0, 50.0).map(|p| p.tag), None);
        assert!(at(&[], 0.0, 0.0).is_none());
    }

    #[test]
    fn the_heading_is_named_by_the_nearest_compass_point() {
        // South is +z (heading 0), east +x (90), north -z, west -x.
        assert_eq!(direction(0.0, false), SOUTH);
        assert_eq!(direction(30.0, false), SOUTH);
        assert_eq!(direction(60.0, false), EAST);
        assert_eq!(direction(180.0, false), NORTH);
        assert_eq!(direction(-90.0, false), WEST);
        assert_eq!(direction(630.0, false), WEST);
        // Reversing heading south goes north.
        assert_eq!(direction(0.0, true), NORTH);
        assert_eq!(direction(f32::NAN, false), 0);
    }

    /// Heat's 18 districts and 15 locations, each with its tag and outline; Downtown
    /// Palm City's map label lies in its district, and the places a radio bank's table
    /// names are these.
    #[test]
    fn reads_the_districts_and_locations_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let places = Places::read(&store).unwrap();
        assert_eq!(places.districts.len(), 18);
        assert_eq!(places.locations.len(), 15);
        let name = |p: Option<&Place>| p.map(|p| p.name.to_lowercase());
        // The map's label for Downtown Palm City (`ID_DOWNTOWN_PALM_CITY`) and for
        // Westside, at their `MapBasicPoiEntityData`s' positions.
        assert_eq!(
            name(places.district_at(4455.0, 1111.0)).as_deref(),
            Some("gameplay/world/voiceovertags/district_downtownpalmcity_vo")
        );
        assert_eq!(
            name(places.district_at(3729.0, -507.0)).as_deref(),
            Some("gameplay/world/voiceovertags/district_westside_vo")
        );
        // The tags are the values the location bank's table takes, its first and
        // last: Rockview Light and Hawking Spaceport.
        let mut tags: Vec<u32> = places.locations.iter().map(|p| p.tag).collect();
        tags.sort_unstable();
        assert_eq!((tags[0], tags[14]), (0x0018_2F39, 0x7F17_F966));
        assert!(places.districts.iter().all(|p| p.perimeter == 50.0));
    }
}
