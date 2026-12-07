//! Heat's roadblocks: the spots the level places them on, each of one kind, and the
//! chance each kind is raised at each cop escalation level, by day and by night
//! (`docs/FORMATS.md`, "Roadblocks").

use crate::ebx::{Partition, Ref, Value};
use crate::heat::{DAY_TABLE, NIGHT_TABLE};
use crate::level::{Transform, elements, field, instance_object, transform};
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
}

/// Every roadblock spot the level's [`LAYERS`] place; a layer that can't be read is
/// left out (said on stderr), an error only if none can.
pub fn spots(store: &Store) -> Result<Vec<Spot>> {
    let mut out = Vec::new();
    let mut read = 0;
    for name in LAYERS {
        let parsed = ebx(store, name).and_then(|data| {
            let p = Partition::parse(&data)?;
            layer_spots(store, &p)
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
/// is a roadblock kind's prefab, at its `BlueprintTransform`.
fn layer_spots(store: &Store, p: &Partition) -> Result<Vec<Spot>> {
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
            out.push(Spot { kind, transform });
        }
    }
    Ok(out)
}

/// Each escalation level's chance of raising a roadblock of each kind (in
/// [`Kind::ALL`]'s order), by day and by night; entry 0 is no pursuit's.
#[derive(Debug, Clone, PartialEq)]
pub struct Chances {
    pub day: Vec<[f32; 3]>,
    pub night: Vec<[f32; 3]>,
}

impl Chances {
    /// Reads both escalation tables from `store`.
    pub fn read(store: &Store) -> Result<Self> {
        let table = |name: &str| -> Result<Vec<[f32; 3]>> {
            let data = ebx(store, name)?;
            parse_chances(&Partition::parse(&data)?)
        };
        Ok(Self {
            day: table(DAY_TABLE)?,
            night: table(NIGHT_TABLE)?,
        })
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

/// A `HeatEscalationTableAsset`'s entries' roadblock chances, each held to 0..=1.
fn parse_chances(p: &Partition) -> Result<Vec<[f32; 3]>> {
    let mut out = Vec::new();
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
    }
    if out.len() < 2 {
        bail!("{}: {} entries, too few", p.name, out.len());
    }
    Ok(out)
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
        };
        assert_eq!(c.of(0, true, Kind::Static), 0.0);
        assert_eq!(c.of(1, true, Kind::Smashable), 0.2);
        assert_eq!(c.of(1, true, Kind::Spikestrip), 0.3);
        assert_eq!(c.of(1, false, Kind::Spikestrip), 0.0);
        assert_eq!(c.of(9, true, Kind::Static), 0.0);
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
    }
}
