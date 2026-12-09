//! Heat's parked cars: the spots the level parks a traffic car on, each with the car
//! it names if any, and each traffic car's colour palette (`docs/FORMATS.md`, "Parked
//! cars").

use crate::ebx::{Partition, Ref, Value};
use crate::level::{Transform, elements, field, transform, vec3};
use crate::progression::ebx;
use crate::store::Store;
use crate::vehicle::TRAFFIC_CARS;
use crate::{Result, bail};

/// The level's layers placing the parked cars, one a district (Heat has none in
/// districts 5 and 6).
pub const LAYERS: [&str; 5] = [
    "levels/mainlevel/d1_parkedcars",
    "levels/mainlevel/d2_parkedcars",
    "levels/mainlevel/d3_parkedcars",
    "levels/mainlevel/d4_parkedcars",
    "levels/mainlevel/d7_parkedcars",
];

/// A place the level parks a car: where it stands and which car, if it names one.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    /// Its locator's instance GUID (one not exported has none: its position's bytes),
    /// which nfsh picks its car and colour by.
    pub id: [u8; 16],
    pub transform: Transform,
    /// The traffic car its `VehicleTag` names ([`car_of_tag`]); `None` for no tag (most
    /// spots) or one naming no car in [`TRAFFIC_CARS`].
    pub car: Option<&'static str>,
}

/// Every spot the [`LAYERS`] place; a layer that can't be read is left out (said on
/// stderr), an error only if none can.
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
            Err(e) => eprintln!("  parked cars: {name} left out ({e})"),
        }
    }
    if read == 0 {
        bail!("no parked car layer read");
    }
    Ok(out)
}

/// The spots one layer places: each `ParkedCarLocatorEntityData` at its `Transform`,
/// with the car its `VehicleTag` import names.
fn layer_spots(store: &Store, p: &Partition) -> Result<Vec<Spot>> {
    let mut out = Vec::new();
    for i in &p.instances {
        if p.type_name(i.type_index) != "ParkedCarLocatorEntityData" {
            continue;
        }
        let o = p.object(i);
        let transform = transform(p, field(p, o, "Transform")?)?;
        if !transform.trans.iter().all(|v| v.is_finite()) {
            continue;
        }
        // A locator not exported has no GUID: its place stands in for one.
        let id = i.guid.unwrap_or_else(|| {
            let mut id = [0u8; 16];
            for (k, v) in transform.trans.iter().enumerate() {
                id[4 * k..4 * k + 4].copy_from_slice(&v.to_le_bytes());
            }
            id
        });
        let car = match field(p, o, "VehicleTag")? {
            Some(Value::Class(Ref::Import(k))) => (p.imports.get(k))
                .and_then(|im| store.partition_name(&im.partition))
                .and_then(car_of_tag),
            _ => None,
        };
        out.push(Spot { id, transform, car });
    }
    Ok(out)
}

/// The traffic car a vehicle tag's partition (`vehicles/vehicletags/traffic_bmw_128i_vehicletag`,
/// any case) names: the one of [`TRAFFIC_CARS`] whose name holds the tag's own words
/// (`bmw_128i`); `None` for a tag naming none of them (`traffic_garbagetruck`: Heat's
/// garbage truck has no traffic item).
pub fn car_of_tag(tag: &str) -> Option<&'static str> {
    let tag = tag.to_ascii_lowercase();
    let tag = tag.rsplit('/').next()?;
    let words = tag.strip_prefix("traffic_")?;
    let words = words.strip_suffix("_vehicletag").unwrap_or(words);
    if words.is_empty() {
        return None;
    }
    TRAFFIC_CARS.into_iter().find(|c| c.contains(words))
}

/// One colour a traffic car may be painted, and how often.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    /// Linear RGB, as the paint shaders take `Ext_Carpaint_Diffuse`.
    pub colour: [f32; 3],
    /// Its weight among the palette's entries.
    pub weight: f32,
}

/// The traffic car `car`'s colour palette
/// (`vehicles/traffic/<car>/<car>_colorpalette`): its `TrafficColorPaletteEntityData`'s
/// entries, each colour with its `Probability` (those of weight 0 or less left out).
pub fn palette(store: &Store, car: &str) -> Result<Vec<Paint>> {
    let car = car.to_ascii_lowercase();
    let data = ebx(store, &format!("vehicles/traffic/{car}/{car}_colorpalette"))?;
    let p = Partition::parse(&data)?;
    let Some(i) =
        (p.instances.iter()).find(|i| p.type_name(i.type_index) == "TrafficColorPaletteEntityData")
    else {
        bail!("{}: no TrafficColorPaletteEntityData", p.name);
    };
    let mut out = Vec::new();
    for e in elements(&p, p.object(i), "PaletteEntries")? {
        let Value::Struct(o) = e else { continue };
        let colour = vec3(&p, field(&p, o, "Color")?)?;
        let weight = match field(&p, o, "Probability")? {
            Some(Value::Float32(w)) => w,
            Some(Value::Int(w)) => w as f32,
            Some(Value::UInt(w)) => w as f32,
            other => bail!("{}: Probability is {other:?}", p.name),
        };
        if weight > 0.0 && colour.iter().all(|c| c.is_finite()) {
            out.push(Paint { colour, weight });
        }
    }
    Ok(out)
}

/// A number from 0 to 1 drawn from `id` and `salt` (FNV-1a), the same each run: how a
/// spot's car and colour are picked.
pub fn roll(id: &[u8; 16], salt: u8) -> f32 {
    let mut h: u32 = 0x811c_9dc5;
    for &b in id.iter().chain([salt].iter()) {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    // The top 24 bits, which a float holds exactly.
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// The car a spot parks: the one it names, else one of [`TRAFFIC_CARS`] picked by its
/// id, each as likely (Heat's data don't say how it picks for a spot naming none).
pub fn car_of(spot: &Spot) -> &'static str {
    spot.car.unwrap_or_else(|| {
        let k = (roll(&spot.id, 0) * TRAFFIC_CARS.len() as f32) as usize;
        TRAFFIC_CARS[k.min(TRAFFIC_CARS.len() - 1)]
    })
}

/// The palette's colour a spot's car is painted, picked by its id at the entries'
/// weights; `None` for an empty palette.
pub fn paint_of(id: &[u8; 16], palette: &[Paint]) -> Option<[f32; 3]> {
    let total: f32 = palette.iter().map(|p| p.weight).sum();
    let mut at = roll(id, 1) * total;
    for p in palette {
        if at < p.weight {
            return Some(p.colour);
        }
        at -= p.weight;
    }
    palette.last().map(|p| p.colour)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_names_its_traffic_car_by_its_words() {
        let tag = |t: &str| car_of_tag(&format!("vehicles/vehicletags/{t}"));
        assert_eq!(
            tag("traffic_bmw_128i_vehicletag"),
            Some("car_bmw_128i_2009")
        );
        assert_eq!(
            tag("Traffic_BMW_E46328i_VehicleTag"),
            Some("car_bmw_e46328i_1999")
        );
        assert_eq!(
            tag("traffic_flatbedtruck"),
            Some("car_generic_flatbedtruck_2003")
        );
        assert_eq!(tag("traffic_garbagetruck"), None);
        assert_eq!(tag("trafficvehicletag"), None);
        assert_eq!(tag("lighttrafficvehicletag"), None);
    }

    #[test]
    fn a_roll_is_the_same_each_time_and_within_0_and_1() {
        let id = [7u8; 16];
        assert_eq!(roll(&id, 0), roll(&id, 0));
        assert_ne!(roll(&id, 0), roll(&id, 1));
        for k in 0..=255u8 {
            let r = roll(&[k; 16], k);
            assert!((0.0..1.0).contains(&r), "{r}");
        }
    }

    #[test]
    fn a_spot_naming_a_car_parks_it_and_the_rest_spread_over_the_traffic_cars() {
        let spot = |k: u8, car| Spot {
            id: [
                k,
                k.wrapping_mul(31),
                3,
                4,
                5,
                6,
                7,
                8,
                9,
                10,
                11,
                12,
                13,
                14,
                15,
                k,
            ],
            transform: Transform::IDENTITY,
            car,
        };
        assert_eq!(
            car_of(&spot(1, Some("car_bmw_128i_2009"))),
            "car_bmw_128i_2009"
        );
        let mut seen = std::collections::HashSet::new();
        for k in 0..=255 {
            seen.insert(car_of(&spot(k, None)));
        }
        assert_eq!(seen.len(), TRAFFIC_CARS.len());
    }

    #[test]
    fn a_paint_is_picked_at_the_entries_weights() {
        let palette = [
            Paint {
                colour: [1.0, 0.0, 0.0],
                weight: 30.0,
            },
            Paint {
                colour: [0.0, 1.0, 0.0],
                weight: 10.0,
            },
        ];
        let mut red = 0;
        for k in 0..4000u32 {
            let mut id = [0u8; 16];
            id[..4].copy_from_slice(&k.to_le_bytes());
            if paint_of(&id, &palette) == Some([1.0, 0.0, 0.0]) {
                red += 1;
            }
        }
        // Three in four, within a few percent.
        assert!((2850..3150).contains(&red), "{red}");
        assert_eq!(paint_of(&[0; 16], &[]), None);
    }

    /// The store `NFSH_STORE` points at: Heat's 461 spots over five districts, 22 of
    /// them tagged (the garbage truck's two naming no traffic car), and every traffic
    /// car's palette.
    #[test]
    fn heats_spots_and_palettes() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).expect("store");
        let s = spots(&store).expect("spots");
        assert_eq!(s.len(), 461);
        assert_eq!(s.iter().filter(|s| s.car.is_some()).count(), 20);
        assert!(s.iter().all(|s| s.transform.trans[1] > -50.0));
        for car in TRAFFIC_CARS {
            let p = palette(&store, car).expect(car);
            assert!(!p.is_empty(), "{car}");
        }
        let bmw = palette(&store, "car_bmw_128i_2009").expect("palette");
        // 52 entries, 8 of them never picked (probability 0).
        assert_eq!(bmw.len(), 44);
        assert_eq!(bmw[0].colour, [0.012, 0.012, 0.016]);
        assert_eq!(bmw[0].weight, 10.0);
    }
}
