//! Heat's roadblocks: the spots the level places them on, each of one kind, and the
//! chance each kind is raised at each cop escalation level, by day and by night; each
//! spot's heat group, and the groups each level raises (`docs/FORMATS.md`, "Roadblocks").

use std::collections::{HashMap, HashSet};

use crate::ebx::{Partition, Ref, Value};
use crate::heat::{DAY_TABLE, NIGHT_TABLE};
use crate::level::{Transform, class_ref, elements, field, instance_object, transform};
use crate::progression::ebx;
use crate::store::Store;
use crate::{Result, bail};

/// The level's layers placing the roadblocks: the city's, then the three other
/// districts'.
pub const LAYERS: [&str; 4] = [
    "levels/mainlevel/roadblocks_spatial_content",
    "levels/mainlevel/roadblocks_d2_spatial_content",
    "levels/mainlevel/roadblocks_d3_spatial_content",
    "levels/mainlevel/roadblocks_d4_spatial_content",
];

/// The level's layers holding the spots' logic and the heat group providers, the city's
/// then the three other districts'.
pub const SCHEMATICS: [&str; 4] = [
    "levels/mainlevel/roadblocks_schematic",
    "levels/mainlevel/roadblocks_d2_spatial_content_schematic",
    "levels/mainlevel/roadblocks_d3_spatial_content_schematic",
    "levels/mainlevel/roadblocks_d4_spatial_content_schematic",
];

/// The sub world placing every roadblock layer, whose links wire a provider to each
/// spot's logic and the logic to the spot.
pub const WIRING: &str = "levels/mainlevel/roadblocks";

/// A heat group tag (`RoadblockGroupTag`), by its partition's GUID: the spots its
/// providers feed are raised only at the escalation levels listing it.
pub type Group = [u8; 16];

/// A roadblock's kind, as Heat's escalation tables give each its chance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Parked vans behind barriers.
    Static,
    /// Cones, sawhorses and barriers before an armoured truck, to be driven through.
    Smashable,
    /// A spike strip between barriers and cones.
    Spikestrip,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Static, Kind::Smashable, Kind::Spikestrip];

    /// The prefab its spots place.
    pub fn blueprint(self) -> &'static str {
        match self {
            Kind::Static => "worldassets_hashtag/conversion/roadblocks/staticroadblock",
            Kind::Smashable => "worldassets_hashtag/conversion/roadblocks/smashableroadblock",
            Kind::Spikestrip => "worldassets_hashtag/conversion/roadblocks/spikestriproadblock",
        }
    }

    /// Its escalation entries' chance field.
    fn chance_field(self) -> &'static str {
        match self {
            Kind::Static => "StaticRoadblockSpawnProbability",
            Kind::Smashable => "SmashableRoadblockSpawnProbability",
            Kind::Spikestrip => "SpikestripRoadblockSpawnProbability",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Static => "static",
            Kind::Smashable => "smashable",
            Kind::Spikestrip => "spike strip",
        }
    }

    /// The kind whose prefab is the partition `name` (any case).
    pub fn of(name: &str) -> Option<Kind> {
        let name = name.to_ascii_lowercase();
        Kind::ALL.into_iter().find(|k| k.blueprint() == name)
    }
}

/// A place the level may raise a roadblock: its kind and where its prefab goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub kind: Kind,
    pub transform: Transform,
    /// Its provider's heat group; `None` when no provider is wired to it (or the wiring
    /// couldn't be read), and then it may rise at any level.
    pub group: Option<Group>,
}

/// Every roadblock spot the level's [`LAYERS`] place, each with its heat group from
/// [`groups`]; a layer that can't be read is left out (said on stderr), an error only if
/// none can. Wiring that can't be read leaves the spots without a group (said too).
pub fn spots(store: &Store) -> Result<Vec<Spot>> {
    let groups = groups(store).unwrap_or_else(|e| {
        eprintln!("  roadblocks: heat groups not read, every spot from heat 1 ({e})");
        HashMap::new()
    });
    let mut out = Vec::new();
    let mut read = 0;
    for name in LAYERS {
        let parsed = ebx(store, name).and_then(|data| {
            let p = Partition::parse(&data)?;
            layer_spots(store, &p, &groups)
        });
        match parsed {
            Ok(s) => {
                out.extend(s);
                read += 1;
            }
            Err(e) => eprintln!("  roadblocks: {name} left out ({e})"),
        }
    }
    if read == 0 {
        bail!("no roadblock layer read");
    }
    Ok(out)
}

/// The spots one layer places: each `SpatialPrefabReferenceObjectData` whose blueprint
/// is a roadblock kind's prefab, at its `BlueprintTransform`, with its group in `groups`
/// by its instance GUID.
fn layer_spots(
    store: &Store,
    p: &Partition,
    groups: &HashMap<[u8; 16], Group>,
) -> Result<Vec<Spot>> {
    let mut out = Vec::new();
    for i in &p.instances {
        if p.type_name(i.type_index) != "SpatialPrefabReferenceObjectData" {
            continue;
        }
        let o = p.object(i);
        let kind = match field(p, o, "Blueprint")? {
            Some(Value::Class(Ref::Import(k))) => (p.imports.get(k))
                .and_then(|im| store.partition_name(&im.partition))
                .and_then(Kind::of),
            _ => None,
        };
        let Some(kind) = kind else { continue };
        let transform = transform(p, field(p, o, "BlueprintTransform")?)?;
        if transform.trans.iter().all(|v| v.is_finite()) {
            let group = i.guid.and_then(|g| groups.get(&g)).copied();
            out.push(Spot {
                kind,
                transform,
                group,
            });
        }
    }
    Ok(out)
}

/// Each spot's heat group, by the spot's instance GUID: the [`SCHEMATICS`] hold the
/// spots' logic prefabs and the `TaggedRoadblockProviderEntityData`s with their
/// `GroupTags`; [`WIRING`]'s links run from a provider to a logic prefab and from that
/// to its spot. A provider's first tag is its group (each feeding spots has one); one
/// fed only other providers has none and is left out.
pub fn groups(store: &Store) -> Result<HashMap<[u8; 16], Group>> {
    let mut providers: HashMap<[u8; 16], Group> = HashMap::new();
    let mut logic: HashSet<[u8; 16]> = HashSet::new();
    for name in SCHEMATICS {
        let data = ebx(store, name)?;
        let p = Partition::parse(&data)?;
        for i in &p.instances {
            let Some(guid) = i.guid else { continue };
            match p.type_name(i.type_index).as_str() {
                "LogicPrefabReferenceObjectData" => {
                    logic.insert(guid);
                }
                "TaggedRoadblockProviderEntityData" => {
                    let tag = elements(&p, p.object(i), "GroupTags")?
                        .into_iter()
                        .find_map(|t| match t {
                            Value::Class(Ref::Import(k)) => p.imports.get(k).map(|im| im.partition),
                            _ => None,
                        });
                    if let Some(tag) = tag {
                        providers.insert(guid, tag);
                    }
                }
                _ => {}
            }
        }
    }
    let data = ebx(store, WIRING)?;
    let p = Partition::parse(&data)?;
    let o = instance_object(&p, 0)?;
    let end = |c, name| match class_ref(&p, c, name) {
        Ok(Ref::Import(k)) => p.imports.get(k).map(|im| im.instance),
        _ => None,
    };
    let mut fed: HashMap<[u8; 16], Group> = HashMap::new();
    let mut spot_of: Vec<([u8; 16], [u8; 16])> = Vec::new();
    for c in elements(&p, o, "LinkConnections")? {
        let Value::Struct(c) = c else { continue };
        let (Some(source), Some(target)) = (end(c, "Source"), end(c, "Target")) else {
            continue;
        };
        if let Some(&g) = providers.get(&source)
            && logic.contains(&target)
        {
            fed.insert(target, g);
        } else if logic.contains(&source) {
            spot_of.push((source, target));
        }
    }
    let out: HashMap<[u8; 16], Group> = spot_of
        .into_iter()
        .filter_map(|(l, spot)| fed.get(&l).map(|&g| (spot, g)))
        .collect();
    if out.is_empty() {
        bail!("{WIRING}: no spot wired to a heat group");
    }
    Ok(out)
}

/// One escalation table's entries: each one's chance per kind and the groups it raises.
type Table = (Vec<[f32; 3]>, Vec<Vec<Group>>);

/// Each escalation level's chance of raising a roadblock of each kind (in
/// [`Kind::ALL`]'s order), and the heat groups it raises, by day and by night; entry 0
/// is no pursuit's.
#[derive(Debug, Clone, PartialEq)]
pub struct Chances {
    pub day: Vec<[f32; 3]>,
    pub night: Vec<[f32; 3]>,
    pub day_groups: Vec<Vec<Group>>,
    pub night_groups: Vec<Vec<Group>>,
}

impl Chances {
    /// Reads both escalation tables from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let table = |name: &str| -> Result<Table> {
            let data = ebx(store, name)?;
            parse_chances(&Partition::parse(&data)?)
        };
        let (day, day_groups) = table(DAY_TABLE)?;
        let (night, night_groups) = table(NIGHT_TABLE)?;
        Ok(Self {
            day,
            night,
            day_groups,
            night_groups,
        })
    }

    /// Whether escalation `level` raises a spot of heat `group`, by night or by day: a
    /// spot with no group at every level, one with a group at the levels whose entry
    /// lists it.
    pub fn raises(&self, level: usize, night: bool, group: Option<Group>) -> bool {
        let Some(g) = group else { return true };
        let groups = if night {
            &self.night_groups
        } else {
            &self.day_groups
        };
        groups.get(level).is_some_and(|l| l.contains(&g))
    }

    /// The chance a `kind` roadblock is raised at escalation `level`, by night or by
    /// day; none at level 0 (no pursuit) or past the table.
    pub fn of(&self, level: usize, night: bool, kind: Kind) -> f32 {
        let table = if night { &self.night } else { &self.day };
        let k = Kind::ALL.iter().position(|&x| x == kind).unwrap_or(0);
        match table.get(level) {
            Some(c) if level > 0 => c[k],
            _ => 0.0,
        }
    }
}

/// A `HeatEscalationTableAsset`'s entries' roadblock chances, each held to 0..=1, and
/// their `GroupTags`.
fn parse_chances(p: &Partition) -> Result<Table> {
    let mut out = Vec::new();
    let mut groups = Vec::new();
    for entry in elements(p, instance_object(p, 0)?, "Entries")? {
        let Value::Struct(e) = entry else {
            bail!("{}: an entry is {entry:?}", p.name);
        };
        let mut c = [0.0; 3];
        for (k, kind) in Kind::ALL.into_iter().enumerate() {
            c[k] = match field(p, e, kind.chance_field())? {
                Some(Value::Float32(x)) if x.is_finite() => x.clamp(0.0, 1.0),
                other => bail!("{}: {} is {other:?}", p.name, kind.chance_field()),
            };
        }
        out.push(c);
        let tags = elements(p, e, "GroupTags")?;
        groups.push(
            (tags.into_iter())
                .filter_map(|t| match t {
                    Value::Class(Ref::Import(k)) => p.imports.get(k).map(|im| im.partition),
                    _ => None,
                })
                .collect(),
        );
    }
    if out.len() < 2 {
        bail!("{}: {} entries, too few", p.name, out.len());
    }
    Ok((out, groups))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_is_known_by_its_prefab_in_any_case() {
        assert_eq!(
            Kind::of("WorldAssets_Hashtag/Conversion/Roadblocks/SpikestripRoadblock"),
            Some(Kind::Spikestrip)
        );
        assert_eq!(
            Kind::of("worldassets_hashtag/conversion/roadblocks/smashableroadblock"),
            Some(Kind::Smashable)
        );
        assert_eq!(
            Kind::of("worldassets_hashtag/gameplay/cops/prop_bollards"),
            None
        );
    }

    #[test]
    fn no_roadblock_without_a_pursuit_or_past_the_table() {
        let c = Chances {
            day: vec![[1.0; 3], [0.0; 3]],
            night: vec![[1.0; 3], [0.1, 0.2, 0.3], [0.2; 3]],
            day_groups: Vec::new(),
            night_groups: Vec::new(),
        };
        assert_eq!(c.of(0, true, Kind::Static), 0.0);
        assert_eq!(c.of(1, true, Kind::Smashable), 0.2);
        assert_eq!(c.of(1, true, Kind::Spikestrip), 0.3);
        assert_eq!(c.of(1, false, Kind::Spikestrip), 0.0);
        assert_eq!(c.of(9, true, Kind::Static), 0.0);
    }

    #[test]
    fn a_spot_rises_only_at_the_levels_listing_its_group() {
        let (h1, h5) = ([1; 16], [5; 16]);
        let c = Chances {
            day: vec![[0.0; 3]; 3],
            night: vec![[0.0; 3]; 3],
            day_groups: vec![vec![], vec![h1], vec![h1]],
            night_groups: vec![vec![], vec![h1], vec![h1, h5]],
        };
        assert!(c.raises(1, true, Some(h1)));
        assert!(!c.raises(1, true, Some(h5)), "heat 5's spot at level 1");
        assert!(c.raises(2, true, Some(h5)));
        assert!(
            !c.raises(2, false, Some(h5)),
            "the day's level 2 doesn't list it"
        );
        assert!(!c.raises(7, true, Some(h1)), "past the table");
        assert!(c.raises(1, false, None), "an unwired spot at any level");
    }

    /// The store `NFSH_STORE` points at: the level's spots, of the two kinds its
    /// layers place, and the night table's chances (Heat sends none by day).
    #[test]
    fn heats_spots_and_chances() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).expect("store");
        let s = spots(&store).expect("spots");
        assert!(s.len() > 300, "{} spots", s.len());
        assert!(s.iter().any(|s| s.kind == Kind::Smashable));
        assert!(s.iter().any(|s| s.kind == Kind::Spikestrip));
        let c = Chances::read(&store).expect("chances");
        assert_eq!(c.night.len(), 10);
        assert_eq!(c.of(1, true, Kind::Static), 0.1);
        assert_eq!(c.of(5, true, Kind::Spikestrip), 0.2);
        assert_eq!(c.of(3, false, Kind::Smashable), 0.0);
        // Every spot is fed by a provider tagged heat 5, 7, 8 or 9; each night level
        // from 5 on raises its own group and those below, none below 5.
        assert!(s.iter().all(|s| s.group.is_some()), "every spot wired");
        let tag = |n: u32| -> Group {
            let name = format!("gameplay/cops/gamemodes/roadblocks/roadblockgrouptag_heat{n}");
            let data = ebx(&store, &name).expect("tag");
            Partition::parse(&data).expect("tag").header.guid
        };
        let mut by_heat = [0usize; 11];
        for s in &s {
            let n = (1..=10)
                .find(|&n| s.group == Some(tag(n)))
                .expect("a heat tag");
            by_heat[n as usize] += 1;
        }
        eprintln!("spots by heat group: {by_heat:?}");
        assert_eq!(by_heat[1..5], [0; 4], "no spot below heat 5");
        assert!(by_heat[5] > 0 && by_heat[7] > 0 && by_heat[8] > 0 && by_heat[9] > 0);
        for level in 1..=9 {
            for n in [5, 7, 8, 9] {
                let raised = c.raises(level, true, Some(tag(n)));
                assert_eq!(raised, level >= n as usize, "night level {level}, heat {n}");
                assert_eq!(c.raises(level, false, Some(tag(n))), raised, "by day");
            }
        }
    }
}
