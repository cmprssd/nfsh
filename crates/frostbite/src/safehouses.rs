//! Palm City's safehouses: where each one is entered, from Heat's gameplay info collection
//! and the prefab that stands at each (see `docs/FORMATS.md`, "Safehouses").

use std::collections::HashMap;

use crate::ebx::{Partition, Ref, Value};
use crate::level::{Transform, class_ref, elements, field, instance_object, transform, vec3};
use crate::race::{INFO_COLLECTION, dot, each_value, read_ebx, sub};
use crate::store::Store;
use crate::{Result, bail};

/// The keys of a place's pose and of a safehouse's tags.
const PLACE: &str = "gameplay/gameplayinfo/poilocation";
const TAGS: &str = "gameplay/gameplayinfo/safehousetags";
/// What stands at each, with the box a car enters it from.
const PREFAB: &str = "gameplay/garage/garageentrylocationprefab";
/// How a safehouse's own tag starts, and the one that names the part of the city it is in.
const DISTRICT: &str = "gameplay/collectibles/";

/// A safehouse of Palm City.
#[derive(Debug, Clone, PartialEq)]
pub struct Safehouse {
    /// Its tag (`d7_z1_safehouse_1`).
    pub tag: String,
    /// The part of the city it is in (`EDEN SHORES`).
    pub district: String,
    /// Where it stands, +z its way out.
    pub at: Transform,
    /// Half its box's sides, in metres, about `at`.
    pub half: [f32; 3],
}

impl Safehouse {
    /// Whether a car at `p` is in its box.
    pub fn contains(&self, p: [f32; 3]) -> bool {
        let t = &self.at;
        let d = sub(p, t.trans);
        (self.half.iter().zip([t.right, t.up, t.forward]))
            .all(|(half, axis)| dot(d, axis).abs() <= *half)
    }

    /// The way out of it, as a car's heading in degrees.
    pub fn heading(&self) -> f32 {
        self.at.forward[0].atan2(self.at.forward[2]).to_degrees()
    }
}

/// Every safehouse of `store`, by tag.
pub fn read(store: &Store) -> Result<Vec<Safehouse>> {
    let half = entry_box(&Partition::parse(&read_ebx(store, PREFAB)?)?)?;
    let data = read_ebx(store, INFO_COLLECTION)?;
    let p = Partition::parse(&data)?;
    let key = |name| Ok::<_, crate::Error>(Partition::parse(&read_ebx(store, name)?)?.header.guid);
    let mut tags = HashMap::new();
    each_value(&p, "GameplayInfoTagCollectionData", key(TAGS)?, |id, d| {
        let named = |r: Ref| match r {
            Ref::Import(k) => (p.imports.get(k)).and_then(|i| store.partition_name(&i.partition)),
            _ => None,
        };
        let tag = named(class_ref(&p, d, "UniqueTag")?);
        let district = (elements(&p, d, "Tags")?.into_iter())
            .filter_map(|v| match v {
                Value::Class(r) => named(r),
                _ => None,
            })
            .find(|n| n.to_ascii_lowercase().starts_with(DISTRICT));
        if let (Some(tag), Some(district)) = (tag, district) {
            // The partition's own name has its capitals, which part the words.
            let data = read_ebx(store, district)?;
            let own = Partition::parse(&data)?;
            let name = match field(&own, instance_object(&own, 0)?, "Name")? {
                Some(Value::String(Some(s))) => s.to_owned(),
                _ => district.to_owned(),
            };
            let last = tag.rsplit('/').next().unwrap_or(tag).to_ascii_lowercase();
            tags.insert(id, (last, words(&name)));
        }
        Ok(())
    })?;
    let mut out = Vec::new();
    each_value(&p, "GameplayInfoLocationData", key(PLACE)?, |id, d| {
        if let Some((tag, district)) = tags.get(&id) {
            let at = transform(&p, field(&p, d, "Location")?)?;
            if at.trans.iter().all(|x| x.is_finite()) {
                out.push(Safehouse {
                    tag: tag.clone(),
                    district: district.clone(),
                    at,
                    half,
                });
            }
        }
        Ok(())
    })?;
    if out.is_empty() {
        bail!("{INFO_COLLECTION}: no safehouses");
    }
    out.sort_by(|a, b| a.tag.cmp(&b.tag));
    Ok(out)
}

/// Half the sides of the prefab's one `OBBData`, which is centred on it.
fn entry_box(p: &Partition) -> Result<[f32; 3]> {
    for (i, inst) in p.instances.iter().enumerate() {
        if p.type_name(inst.type_index) != "OBBData" {
            continue;
        }
        let half = vec3(p, field(p, instance_object(p, i)?, "HalfExtents")?)?;
        if half.iter().all(|x| x.is_finite() && *x > 0.0) {
            return Ok(half);
        }
    }
    bail!("{PREFAB}: no box");
}

/// The words of a tag's last name after its district and zone, in capitals:
/// `Gameplay/Collectibles/D7_Z1_EdenShores` is `EDEN SHORES`.
fn words(name: &str) -> String {
    let last = name.rsplit(['/', '_']).next().unwrap_or(name);
    let mut out = String::new();
    for c in last.chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_reads_as_its_words() {
        assert_eq!(
            words("Gameplay/Collectibles/D7_Z1_EdenShores"),
            "EDEN SHORES"
        );
        assert_eq!(words("D4_Z3_Rockville"), "ROCKVILLE");
        assert_eq!(words(""), "");
    }

    #[test]
    fn a_car_is_in_its_turned_box() {
        // Facing +x: its 20 m to the sides are along z.
        let s = Safehouse {
            tag: "d1_z1_safehouse_1".into(),
            district: "PALM CITY RACEWAY".into(),
            at: Transform {
                right: [0.0, 0.0, -1.0],
                up: [0.0, 1.0, 0.0],
                forward: [1.0, 0.0, 0.0],
                trans: [100.0, 10.0, 200.0],
            },
            half: [20.0, 5.0, 8.0],
        };
        assert!(s.contains([107.0, 14.0, 181.0]));
        assert!(!s.contains([109.0, 10.0, 200.0]));
        assert!(!s.contains([100.0, 10.0, 221.0]));
        assert!(!s.contains([100.0, 16.0, 200.0]));
        assert!((s.heading() - 90.0).abs() < 1e-3);
    }

    /// Palm City's, from the store `NFSH_STORE` points at, counted by hand from the
    /// collection's text (2026-12-11).
    #[test]
    fn reads_palm_citys_safehouses() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let all = read(&store).unwrap();
        assert_eq!(all.len(), 13);
        let s = all.iter().find(|s| s.tag == "d7_z1_safehouse_1").unwrap();
        assert_eq!(
            (s.district.as_str(), s.half),
            ("EDEN SHORES", [20.0, 5.0, 20.0])
        );
        assert!(crate::race::dist(s.at.trans, [5309.5, 63.6, 1111.8]) < 1.0);
        for s in &all {
            assert!(!s.district.is_empty(), "{s:?}");
        }
    }
}
