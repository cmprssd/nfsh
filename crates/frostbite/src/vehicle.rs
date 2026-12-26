//! A car's ebx: its body mesh and the handling values driving it takes. Each car has
//! a folder of player assets (`vehicles/player/<car>/`, its `<car>_mesh` the body,
//! less the parts a player swaps: bumpers, wheels, spoilers) and one of tuning
//! assets (`vehicles/tuning/<car>/`, a partition per system: chassis, engine,
//! aerodynamics, steering and so on), which its `RaceVehicleConfig` brings together.
//!
//! The parts a car is sold with are the sub-items of its item (`items/<car>/<car>`):
//! bumpers, lights, mirrors, wheels, tyres and so on, each naming the blueprints of
//! its meshes by GUID, and for a wheel the corner it goes on. The car's blueprint
//! (`vehicles/player/<car>/<car>`) has a customisation slot for each part, listing
//! the meshes that can go there (`CustomizableMeshInfo`s, each with its blueprint's
//! GUID and bundle), and its wheels (`RaceWheelComponentData`, their centres); a
//! link joins each wheel's rim, tyre, brake disc and caliper slots to their wheel.

use std::collections::HashMap;

use crate::ebx::{Partition, Ref, Value};
use crate::level::{Mesh, Transform, class_ref, elements, field, float, transform, vec3};
use crate::lights::Light;
use crate::nitrous::Nitrous;
use crate::powertrain::{MPH, Powertrain, Tuning};
use crate::store::Store;
use crate::suspension::Suspension;
use crate::{Result, bail};

/// The car `nfsh view --drive` drives: a Nissan GT-R (2017), the first of the player
/// cars whose body mesh, tuning and textures the store was seen to hold whole.
pub const DEFAULT_CAR: &str = "car_nissan_gtr_2017";
/// The car the police chase in (`nfsh view --drive --cop`): the Ford Crown Victoria
/// Police Interceptor, Heat's lowest-heat patrol car (`vehicletags/cop_crownvic_*`),
/// laid out as a player car (`vehicles/player/<car>/`, `vehicles/tuning/<car>/`).
pub const COP_CAR: &str = "car_ford_crownvictoriapoliceinterceptor_2008";
/// The Charger the police chase in from heat 2 (`vehicletags/cop_dodgecharger_*`), as
/// its folder and model: the Dodge Charger SRT8 (2013), whose only item is its cop's.
pub const COP_CHARGER: (&str, &str) = ("car_dodge_chargersrt8_2013", "car_dodge_chargersrt8_2013");
/// The Corvette the police chase in from heat 3 (`vehicletags/cop_corvette_*`), as its
/// folder and model: a model of its own in the Corvette Grand Sport's (2017) folder.
/// The police helicopter (`vehicletags/helicoptervehicletag`), which joins a pursuit
/// in the second half of heat 5: `vehicles/player/ai_helicopter/`, laid out as a player
/// car (its blueprint a `RaceVehicleBlueprint` with a `HelicopterComponentData`), its
/// item `items/helicopter/ai_helicopter_cop`.
pub const HELICOPTER: (&str, &str) = ("ai_helicopter", "ai_helicopter");
pub const COP_CORVETTE: (&str, &str) = (
    "car_chevrolet_corvettegs_2017",
    "car_chevrolet_corvettegscop_2017",
);
/// The half track of a car whose wheels aren't known, metres: a road car's.
/// Heat's traffic cars: those with an item (`items/trafficcars/traffic<car>`) and a
/// vehicle under `vehicles/traffic/<car>/`, which the parked cars are drawn from.
pub const TRAFFIC_CARS: [&str; 10] = [
    "car_bmw_128i_2009",
    "car_bmw_e46328i_1999",
    "car_chevrolet_express_2003",
    "car_dodge_caliber_2007",
    "car_ford_f150_2009",
    "car_generic_flatbedtruck_2003",
    "car_gmc_topkick_2003",
    "car_gmc_topkickambulance_2003",
    "car_gmc_yukondenali_2015",
    "car_infinity_g35coupe_2003",
];

pub const HALF_TRACK: f32 = 0.8;

/// What driving takes from a car's tuning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Handling {
    /// `ChassisConfig.Mass`, in kilograms.
    pub mass: f32,
    /// `ChassisConfig.WheelBase`, from front axle to rear, in metres.
    pub wheelbase: f32,
    /// `AerodynamicsConfig.TopSpeed`, read as mph and given in m/s: a ceiling (230 mph
    /// for nearly every car), not the speed the car's power reaches.
    pub top_speed: f32,
    /// `SteeringConfig.MaxSteeringAngle`, the front wheels' furthest turn, in degrees.
    pub max_steer: f32,
    /// Half the distance between its left and right wheels, metres: from its wheels'
    /// centres, [`HALF_TRACK`] for a car without them.
    pub half_track: f32,
    /// Its engine, gearbox, brakes, grip and drag.
    pub powertrain: Powertrain,
    /// Its springs, dampers and anti-roll bars.
    pub suspension: Suspension,
    /// The nitrous tank fitted; none on a car as sold.
    pub nitrous: Option<Nitrous>,
}

/// A drivable car: its name (`car_nissan_gtr_2017`), body mesh, handling, and the
/// parts and wheels it is sold with.
#[derive(Debug, Clone, PartialEq)]
pub struct Car {
    pub name: String,
    pub mesh: Mesh,
    pub handling: Handling,
    pub parts: Vec<Part>,
    pub wheels: Vec<Wheel>,
    /// The parts that couldn't be fitted, and why.
    pub left_out: Vec<String>,
    /// Its paint as sold, linear RGB: the item's `DefaultPaint`, which the paint
    /// shaders take as `Ext_Carpaint_Diffuse`; `None` when the item has none.
    pub paint: Option<[f32; 3]>,
    /// Its paint's type: the item's `Material`, which the paint shaders take as
    /// `Ext_Carpaint_Material` (x × 16 is the row that picks the paint's metal and
    /// smoothness: 0, 0.125 or 0.19 on Heat's cars); `None` when the item has none.
    pub paint_material: Option<[f32; 3]>,
    /// The livery over its paint, its colour map's partition (`…_d`); `None` for
    /// none, as every car is sold ([`police_livery`] gives a cop's).
    pub livery: Option<[u8; 16]>,
    /// How much light its windows let through (0 to 1), which the glass shader takes
    /// as `Ext_WindowTint`: the item's `WindowTint` (0.9 on most cars), else its
    /// customisation's `DefaultWindowTint` ([`window_tint`]); `None` when neither
    /// is set.
    pub window_tint: Option<f32>,
    /// Its voice-over label's `NameHash` ([`voice_label`]), which the cops' radio names
    /// it by; `None` when it has none.
    pub voice: Option<u32>,
}

/// One of a car's parts: its mesh and where it goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub mesh: Mesh,
    /// In the car's space; for a wheel's part, in its wheel's (centred on it, x along
    /// the axle), turned and scaled as it is fitted.
    pub transform: Transform,
    /// The wheel (an index into [`Car::wheels`]) the part goes round with, if any.
    pub wheel: Option<usize>,
    /// Whether it turns about the axle as the wheel rolls (a rim, tyre or brake disc;
    /// not a caliper).
    pub spins: bool,
}

/// One of a car's wheels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wheel {
    /// Its centre in the car's space (which faces +z, its left at +x).
    pub centre: [f32; 3],
    /// Whether it steers.
    pub front: bool,
    /// Its rolling radius, the tyre's outside, in metres.
    pub radius: f32,
    /// Its rim's radius, in metres, where the tyre's inside sits (0 when no rim was
    /// found).
    pub rim: f32,
}

/// The rolling radius taken for a wheel whose tyre isn't found: a road car's.
pub const DEFAULT_RADIUS: f32 = 0.33;

/// The wheel (an index into `wheels`) a traffic car's mesh part is: parts 1 to 4 are
/// its front left, front right, rear left and rear right, each modelled about its own
/// centre (the order of the blueprints' wheels by `ClientIndex`; a car mesh's +x is its
/// left). `None` for the body, part 0, or a corner with no wheel.
pub fn wheel_of_part(part: u16, wheels: &[Wheel]) -> Option<usize> {
    let (front, left) = match part {
        1 => (true, true),
        2 => (true, false),
        3 => (false, true),
        4 => (false, false),
        _ => return None,
    };
    (wheels.iter()).position(|w| w.front == front && (w.centre[0] > 0.0) == left)
}

impl Car {
    /// How far above the ground the car's origin stands: its wheels' radius less
    /// their centres' height, on average; none for a car without wheels.
    pub fn ride_height(&self) -> f32 {
        if self.wheels.is_empty() {
            return 0.0;
        }
        let sum: f32 = self.wheels.iter().map(|w| w.radius - w.centre[1]).sum();
        (sum / self.wheels.len() as f32).max(0.0)
    }
}

impl Handling {
    /// The handling in a car's chassis, aerodynamics and steering partitions, each
    /// read from its first instance, with its `powertrain`.
    pub fn parse(
        chassis: &Partition,
        aero: &Partition,
        steering: &Partition,
        powertrain: Powertrain,
        suspension: Suspension,
    ) -> Result<Self> {
        let value = |p: &Partition, name: &str| -> Result<f32> {
            let Some(i) = p.instances.first() else {
                bail!("{}: no instances", p.name);
            };
            let v = float(p, p.object(i), name)?;
            if !v.is_finite() || v <= 0.0 {
                bail!("{}: {name} is {v}", p.name);
            }
            Ok(v)
        };
        Ok(Self {
            mass: value(chassis, "Mass")?,
            wheelbase: value(chassis, "WheelBase")?,
            top_speed: value(aero, "TopSpeed")? * MPH,
            max_steer: value(steering, "MaxSteeringAngle")?,
            half_track: HALF_TRACK,
            powertrain,
            suspension,
            nitrous: None,
        })
    }
}

/// The ebx `name` of `store`, decompressed.
pub(crate) fn ebx(store: &Store, name: &str) -> Result<Vec<u8>> {
    let Some(asset) = store.ebx(name) else {
        bail!("no ebx named {name} in the store");
    };
    store
        .entries()?
        .read(asset.location)
        .map_err(|e| crate::Error(format!("{name}: {e}")))
}

/// The mesh asset in the partition `p`: its first instance whose type is a mesh
/// asset's.
fn mesh_of(p: &Partition) -> Result<Mesh> {
    for i in &p.instances {
        let kind = p.type_name(i.type_index);
        if kind.ends_with("MeshAsset") {
            return Ok(Mesh {
                name: p.name.to_lowercase(),
                kind,
                partition: p.header.guid,
            });
        }
    }
    bail!("{}: no mesh asset", p.name)
}

/// The partition `guid` of `store`, decompressed, and its name.
pub(crate) fn ebx_by_guid(store: &Store, guid: &[u8; 16]) -> Result<(String, Vec<u8>)> {
    let Some(at) = store.partitions(guid)?.next() else {
        bail!("no partition {guid:02x?} in the store");
    };
    let Some((_, asset)) = store.ebx_at(at) else {
        bail!("partition {guid:02x?} is listed but not held");
    };
    let data = store.entries()?.read(asset.location)?;
    Ok((asset.name.clone(), data))
}

/// The partition GUID of import `r` of `p`, if `r` is an import.
pub(crate) fn imported(p: &Partition, r: Ref) -> Option<[u8; 16]> {
    match r {
        Ref::Import(i) => p.imports.get(i).map(|i| i.partition),
        _ => None,
    }
}

/// A mesh blueprint an item fits: its GUID, the corner it goes on (the tag's
/// partition) if it names one, and whether it is turned half round (the mesh made
/// for the other side).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub blueprint: [u8; 16],
    pub tag: Option<[u8; 16]>,
    pub turned: bool,
}

/// What an item is, for fitting it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Role {
    Body,
    /// A rim: front or rear, and its diameter in metres.
    Rim {
        front: bool,
        diameter: f32,
    },
    /// A tyre: front or rear, its meshes' widths and diameters (inside, outside).
    Tyre {
        front: bool,
        inner: f32,
        outer: f32,
        width: f32,
    },
}

/// One of a car's stock items: what it fits and what it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub fits: Vec<Fit>,
    pub role: Role,
}

/// The meshes of one `MeshDescription` array.
fn fits(p: &Partition, descriptions: &[Value]) -> Result<Vec<Fit>> {
    let mut out = Vec::new();
    for d in descriptions {
        let Value::Struct(o) = *d else { continue };
        let Some(Value::Guid(blueprint)) = field(p, o, "MeshGuid")? else {
            continue;
        };
        let tag = match field(p, o, "Tag")? {
            Some(Value::Class(r)) => imported(p, r),
            _ => None,
        };
        let turned = matches!(field(p, o, "Rotate")?, Some(Value::Bool(true)));
        out.push(Fit {
            blueprint,
            tag,
            turned,
        });
    }
    Ok(out)
}

impl Item {
    /// The item in `p` (its first instance), `None` when it fits no mesh (an engine,
    /// a tag, a slider). A tyre fits the meshes of its size whose inside is nearest
    /// `rim` (the rim's diameter on its axle), else its first.
    pub fn parse(p: &Partition, rim: impl Fn(bool) -> Option<f32>) -> Result<Option<Self>> {
        let Some(i) = p.instances.first() else {
            return Ok(None);
        };
        let o = p.object(i);
        let front = match field(p, o, "Location")? {
            Some(Value::Enum(v, ty)) => p.enum_member(ty, v) != Some("ItemPosition_Rear"),
            _ => true,
        };
        let kind = p.type_name(i.type_index);
        let first = || -> Result<Vec<Fit>> {
            let Ok(permutations) = elements(p, o, "MeshBlueprintPermutations") else {
                return Ok(Vec::new());
            };
            let Some(Value::Struct(m)) = permutations.first().copied() else {
                return Ok(Vec::new());
            };
            fits(p, &elements(p, m, "Meshes")?)
        };
        let item = if kind == "TiresItemData" {
            let mut best: Option<(f32, Item)> = None;
            for info in elements(p, o, "TireMeshInfos")? {
                let Value::Struct(t) = info else { continue };
                let inner = float(p, t, "InnerDiameter")?;
                let item = Item {
                    fits: fits(p, &elements(p, t, "Meshes")?)?,
                    role: Role::Tyre {
                        front,
                        inner,
                        outer: float(p, t, "OuterDiameter")?,
                        width: float(p, t, "Width")?,
                    },
                };
                let off = rim(front).map_or(0.0, |d| (d - inner).abs());
                if best.as_ref().is_none_or(|(b, _)| off < *b) {
                    best = Some((off, item));
                }
            }
            best.map(|(_, item)| item)
        } else if kind == "RimsItemData" {
            Some(Item {
                fits: first()?,
                role: Role::Rim {
                    front,
                    diameter: float(p, o, "Diameter")?,
                },
            })
        } else {
            Some(Item {
                fits: first()?,
                role: Role::Body,
            })
        };
        Ok(item.filter(|i| !i.fits.is_empty()))
    }
}

/// A customisation slot of a car's blueprint: where its mesh goes, the corner it is
/// on, the meshes that can go there (imports of the blueprint), and the wheel it goes
/// round with.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub transform: Transform,
    pub tag: Option<[u8; 16]>,
    pub infos: Vec<[u8; 16]>,
    pub wheel: Option<usize>,
    pub spins: bool,
    /// Whether it is a body slot (`MeshCustomizationComponentData`, not `Excluded`):
    /// one that keeps its first mesh when no item fills it.
    pub body: bool,
}

/// The slots and wheels of a car's blueprint `p`, the wheels' radii left at
/// [`DEFAULT_RADIUS`].
pub fn slots(p: &Partition) -> Result<(Vec<Slot>, Vec<Wheel>)> {
    let n = p.instances.len();
    // Each instance's parent, the instance whose Components list it.
    let mut parent = vec![None; n];
    for (k, i) in p.instances.iter().enumerate() {
        if let Ok(children) = elements(p, p.object(i), "Components") {
            for c in children {
                if let Value::Class(Ref::Internal(c)) = c
                    && c < n
                    && c != k
                {
                    parent[c] = Some(k);
                }
            }
        }
    }
    let own = |k: usize| -> Transform {
        let o = p.object(&p.instances[k]);
        field(p, o, "Transform")
            .ok()
            .flatten()
            .and_then(|v| transform(p, Some(v)).ok())
            .unwrap_or(Transform::IDENTITY)
    };
    // Its transform in the car's space, up its parents (at most n of them: a cycle
    // stops there).
    let placed = |k: usize| {
        let mut t = own(k);
        let mut at = parent[k];
        for _ in 0..n {
            let Some(up) = at else { break };
            t = t.then(&own(up));
            at = parent[up];
        }
        t
    };
    let mut wheels = Vec::new();
    let mut wheel_of = vec![None; n];
    for (k, i) in p.instances.iter().enumerate() {
        if p.type_name(i.type_index) == "RaceWheelComponentData" {
            let centre = placed(k).trans;
            wheel_of[k] = Some(wheels.len());
            wheels.push(Wheel {
                centre,
                front: centre[2] > 0.0,
                radius: DEFAULT_RADIUS,
                rim: 0.0,
            });
        }
    }
    // Links from a slot to its wheel.
    let mut linked = vec![None; n];
    if let Some(root) = p.instances.first()
        && let Ok(links) = elements(p, p.object(root), "LinkConnections")
    {
        for l in links {
            let Value::Struct(o) = l else { continue };
            let (Ok(Ref::Internal(s)), Ok(Ref::Internal(t))) =
                (class_ref(p, o, "Source"), class_ref(p, o, "Target"))
            else {
                continue;
            };
            if s < n && t < n && wheel_of[t].is_some() {
                linked[s] = wheel_of[t];
            }
        }
    }
    let mut slots = Vec::new();
    for (k, i) in p.instances.iter().enumerate() {
        let o = p.object(i);
        let Ok(infos) = elements(p, o, "CustomizableMeshInfos") else {
            continue;
        };
        let infos = infos
            .into_iter()
            .filter_map(|v| match v {
                Value::Class(r) => imported(p, r),
                _ => None,
            })
            .collect();
        let tag = match field(p, o, "Tag")? {
            Some(Value::Class(r)) => imported(p, r),
            _ => None,
        };
        let kind = p.type_name(i.type_index);
        let excluded = matches!(field(p, o, "Excluded"), Ok(Some(Value::Bool(true))));
        slots.push(Slot {
            // A wheel's parts are placed by their wheel, from its centre.
            transform: if linked[k].is_some() {
                own(k)
            } else {
                placed(k)
            },
            tag,
            infos,
            wheel: linked[k],
            spins: kind != "CaliperCustomizationComponentData",
            body: kind == "MeshCustomizationComponentData" && !excluded,
        });
    }
    Ok((slots, wheels))
}

/// A `CustomizableMeshInfo`'s blueprint: its GUID and the blueprint's name (its
/// owning bundle's, less `_Bundle`).
fn info(store: &Store, guid: &[u8; 16]) -> Result<([u8; 16], String)> {
    let (name, data) = ebx_by_guid(store, guid)?;
    let p = Partition::parse(&data)?;
    let Some(i) = p.instances.first() else {
        bail!("{name}: no instances");
    };
    let o = p.object(i);
    let Some(Value::Guid(blueprint)) = field(&p, o, "BlueprintGuid")? else {
        bail!("{name}: no BlueprintGuid");
    };
    let Some(Value::Struct(bundle)) = field(&p, o, "OwningBundleReference")? else {
        bail!("{name}: no OwningBundleReference");
    };
    let Some(Value::String(Some(bundle))) = field(&p, bundle, "Name")? else {
        bail!("{name}: its bundle has no name");
    };
    let len = bundle.len();
    let named = bundle
        .get(len.saturating_sub(7)..)
        .is_some_and(|s| s.eq_ignore_ascii_case("_bundle"));
    if !named {
        bail!("{name}: bundle {bundle} doesn't end in _Bundle");
    }
    Ok((blueprint, bundle[..len - 7].to_string()))
}

/// The mesh the blueprint `name` (whose instance is `guid`) shows.
fn blueprint_mesh(store: &Store, name: &str, guid: &[u8; 16]) -> Result<Mesh> {
    let data = ebx(store, name)?;
    let p = Partition::parse(&data)?;
    if p.instances.first().and_then(|i| i.guid) != Some(*guid) {
        bail!("{name} is not blueprint {guid:02x?}");
    }
    for i in &p.instances {
        if let Ok(Ref::Import(m)) = class_ref(&p, p.object(i), "Mesh")
            && let Some(import) = p.imports.get(m)
        {
            let (_, data) = ebx_by_guid(store, &import.partition)?;
            return mesh_of(&Partition::parse(&data)?);
        }
    }
    bail!("{name}: no mesh")
}

/// The ebx `vehicles/player/<folder>/<car><suffix>`, else the folder's own
/// (`<folder>/<folder><suffix>`): a variant (`car_porsche_9912gts_2018` in
/// `car_porsche_carreras_2014`) keeps its own mesh, blueprint and config in its model's
/// folder where it has them. A traffic car ([`TRAFFIC_CARS`]) is under
/// `vehicles/traffic/` instead.
pub(crate) fn player(store: &Store, folder: &str, car: &str, suffix: &str) -> Result<Vec<u8>> {
    if TRAFFIC_CARS.contains(&car) {
        return ebx(store, &format!("vehicles/traffic/{car}/{car}{suffix}"));
    }
    let own = ebx(store, &format!("vehicles/player/{folder}/{car}{suffix}"));
    if own.is_ok() || folder == car {
        return own;
    }
    ebx(store, &format!("vehicles/player/{folder}/{folder}{suffix}"))
}

/// The ebx name of the car's item: `items/<folder>/<car>` (`items/<car>/<car>` for a
/// player car that is its own model), else the folder's that drives as `car`
/// (`car_porsche_991turbos_2018_icon` as `car_porsche_991turbos_2018`); a police
/// car's folder holds one item as a cop and one as a player car instead
/// (`items/car_ford_crownvictoriapoliceinterceptor_2008/car_ford_crownvictoria_2008_cop`),
/// and the cop one is taken, else the first the folder holds.
pub(crate) fn item_name(store: &Store, folder: &str, car: &str) -> String {
    if TRAFFIC_CARS.contains(&car) {
        return format!("items/trafficcars/traffic{car}");
    }
    let own = format!("items/{folder}/{car}");
    if store.ebx(&own).is_some() {
        return own;
    }
    let model = folder;
    let folder = format!("items/{model}/");
    let mut found: Vec<String> = (store.superbundles.iter())
        .flat_map(|sb| &sb.bundles)
        .flat_map(|b| &b.bundle.ebx)
        .filter_map(|e| {
            let n = e.name.to_ascii_lowercase();
            let rest = n.strip_prefix(&folder)?;
            (!rest.contains('/')).then_some(n)
        })
        .collect();
    found.sort();
    found.dedup();
    let drives_as = |n: &str| {
        let data = ebx(store, n).ok()?;
        crate::progression::model_of(store, &Partition::parse(&data).ok()?, model)
    };
    let own_name: Vec<String> = (found.iter())
        .filter(|n| found.len() > 1 && drives_as(n).as_deref() == Some(car))
        .cloned()
        .collect();
    if !own_name.is_empty() {
        found = own_name;
    }
    (found.iter().find(|n| n.ends_with("_cop")))
        .or(found.first())
        .cloned()
        .unwrap_or(own)
}

/// The car's stock parts and its wheels, from its item and blueprint. A part whose
/// mesh can't be found is left out, and listed in the second value.
pub fn fit(store: &Store, folder: &str, car: &str) -> Result<(Vec<Part>, Vec<Wheel>, Vec<String>)> {
    let item = ebx(store, &item_name(store, folder, car))?;
    let item = Partition::parse(&item)?;
    let Some(root) = item.instances.first() else {
        bail!("{}: no instances", item.name);
    };
    let mut parsed = Vec::new();
    for sub in elements(&item, item.object(root), "SubItems")? {
        let Value::Class(r) = sub else { continue };
        if let Some(guid) = imported(&item, r)
            && let Ok((_, data)) = ebx_by_guid(store, &guid)
        {
            parsed.push(data);
        }
    }
    let partitions: Vec<Partition> = parsed
        .iter()
        .filter_map(|d| Partition::parse(d).ok())
        .collect();
    // Rims first: a tyre is chosen for its rim.
    let mut rims: HashMap<bool, f32> = HashMap::new();
    let mut items = Vec::new();
    for p in &partitions {
        if let Some(i) = Item::parse(p, |_| None)?
            && let Role::Rim { front, diameter } = i.role
        {
            rims.insert(front, diameter);
        }
    }
    for p in &partitions {
        if let Some(i) = Item::parse(p, |front| rims.get(&front).copied())? {
            items.push(i);
        }
    }

    let blueprint = player(store, folder, car, "")?;
    let blueprint = Partition::parse(&blueprint)?;
    let (slots, mut wheels) = slots(&blueprint)?;
    let mut infos: HashMap<[u8; 16], Option<([u8; 16], String)>> = HashMap::new();
    let mut parts = Vec::new();
    let mut missing = Vec::new();
    let mut filled = vec![false; slots.len()];
    for item in &items {
        for f in &item.fits {
            let mut found = None;
            'slots: for (k, s) in slots.iter().enumerate() {
                if f.tag.is_some() && s.tag != f.tag {
                    continue;
                }
                for g in &s.infos {
                    let i = infos.entry(*g).or_insert_with(|| info(store, g).ok());
                    if let Some((bp, name)) = i
                        && *bp == f.blueprint
                    {
                        found = Some((s, name.clone()));
                        filled[k] = true;
                        break 'slots;
                    }
                }
            }
            let Some((slot, name)) = found else {
                missing.push(format!("blueprint {:02x?}: no slot lists it", f.blueprint));
                continue;
            };
            let mesh = match blueprint_mesh(store, &name, &f.blueprint) {
                Ok(m) => m,
                Err(e) => {
                    missing.push(e.to_string());
                    continue;
                }
            };
            let fitted = fitted(item.role, f.turned, &rims);
            if let (Role::Tyre { front, .. }, Some(w)) = (item.role, slot.wheel)
                && let Some(wheel) = wheels.get_mut(w)
            {
                wheel.radius = fitted.1;
                wheel.rim = rims.get(&front).map_or(0.0, |d| d / 2.0);
            }
            parts.push(Part {
                mesh,
                transform: fitted.0.then(&slot.transform),
                wheel: slot.wheel,
                spins: slot.spins,
            });
        }
    }
    // A car whose item names no body part (a cop's names its wheels alone) keeps
    // each body slot's first mesh: its hood, bumpers, doors and light bar (decided by
    // Claude: the slot's mesh index taken to start at 0). A player
    // car's item names its body, and its other slots' first meshes are add-ons
    // (canards, spoilers) it isn't sold with.
    let bare = !items.iter().any(|i| matches!(i.role, Role::Body));
    for (s, _) in (slots.iter().zip(&filled)).filter(|(s, f)| bare && s.body && !**f) {
        let Some(g) = s.infos.first() else { continue };
        let mesh = info(store, g).and_then(|(bp, name)| blueprint_mesh(store, &name, &bp));
        match mesh {
            Ok(mesh) => parts.push(Part {
                mesh,
                transform: s.transform,
                wheel: s.wheel,
                spins: s.spins,
            }),
            Err(e) => missing.push(e.to_string()),
        }
    }
    Ok((parts, wheels, missing))
}

/// How a mesh of `role` is fitted: turned half round about up if `turned`, a tyre
/// scaled to its rim (its inside to the rim's diameter, its width with it, decided
/// by Claude); and a tyre's rolling radius (else [`DEFAULT_RADIUS`]).
pub fn fitted(role: Role, turned: bool, rims: &HashMap<bool, f32>) -> (Transform, f32) {
    let mut t = Transform::IDENTITY;
    let mut radius = DEFAULT_RADIUS;
    if let Role::Tyre {
        front,
        inner,
        outer,
        ..
    } = role
        && inner > 0.0
    {
        let scale = rims.get(&front).map_or(1.0, |d| d / inner);
        t.right = [scale, 0.0, 0.0];
        t.up = [0.0, scale, 0.0];
        t.forward = [0.0, 0.0, scale];
        radius = outer / 2.0 * scale;
    }
    if turned {
        t.right = t.right.map(|x| -x);
        t.forward = t.forward.map(|x| -x);
    }
    (t, radius)
}

/// The tuning systems [`read`] takes, in its order: the `RaceVehicleConfigData`
/// field naming each, and the suffix its partition has in a player car's tuning folder.
const SYSTEMS: [(&str, &str); 8] = [
    ("Chassis", "chassisconfig"),
    ("Aerodynamics", "aerodynamicsconfig"),
    ("Steering", "steeringconfig"),
    ("Engine", "engineconfig"),
    ("Transmission", "transmissionconfig"),
    ("Brakes", "brakesconfig"),
    ("Tire", "tireconfig"),
    ("Suspension", "suspensionconfig"),
];

/// The partition the first instance of `p` points at through its field `name`.
pub(crate) fn linked(store: &Store, p: &Partition, name: &str) -> Result<Vec<u8>> {
    let Some(i) = p.instances.first() else {
        bail!("{}: no instances", p.name);
    };
    let Ref::Import(k) = class_ref(p, p.object(i), name)? else {
        bail!("{}: {name} is not another partition", p.name);
    };
    let Some(import) = p.imports.get(k) else {
        bail!("{}: {name}'s import {k} is past the table", p.name);
    };
    Ok(ebx_by_guid(store, &import.partition)?.1)
}

/// The car's tuning partitions: the [`SYSTEMS`], then the front and rear tyres.
/// Each is the one its `RaceVehicleConfig` (`vehicles/player/<car>/<car>_racevehicleconfig`)
/// points at, the tyres the ones its tyre config does: the police cars' partitions
/// don't all follow the player cars' names (`_steering`, not `_steeringconfig`). Where
/// a link isn't there, the player cars' name is taken.
fn tuning(store: &Store, folder: &str, car: &str) -> Result<Vec<Vec<u8>>> {
    let named = |suffix: &str| {
        ebx(store, &format!("vehicles/tuning/{car}/{car}_{suffix}")).or_else(|_| {
            ebx(
                store,
                &format!("vehicles/tuning/{folder}/{folder}_{suffix}"),
            )
        })
    };
    let config = player(store, folder, car, "_racevehicleconfig");
    let config = match &config {
        Ok(d) => Some(Partition::parse(d)?),
        Err(_) => None,
    };
    let mut out = Vec::new();
    for (field, suffix) in SYSTEMS {
        match config.as_ref().map(|c| linked(store, c, field)) {
            Some(Ok(d)) => out.push(d),
            _ => out.push(named(suffix)?),
        }
    }
    let tire = Partition::parse(&out[6])?;
    let mut tyres = Vec::new();
    for (field, suffix) in [
        ("AnalyticalTireDataFront", "analyticaltireconfigfront"),
        ("AnalyticalTireDataRear", "analyticaltireconfigrear"),
    ] {
        match linked(store, &tire, field) {
            Ok(d) => tyres.push(d),
            Err(_) => tyres.push(named(suffix)?),
        }
    }
    out.extend(tyres);
    Ok(out)
}

/// The searchlight of the vehicle `car` in its model's `folder` (the police
/// helicopter's), in its own space: [`crate::lights::searchlight`] of its blueprint.
pub fn searchlight(store: &Store, folder: &str, car: &str) -> Result<Option<Light>> {
    let (folder, car) = (folder.to_lowercase(), car.to_lowercase());
    let data = player(store, &folder, &car, "")?;
    crate::lights::searchlight(&Partition::parse(&data)?)
}

/// A composite mesh's part number and where its blueprint places it.
pub type PlacedPart = (u16, Transform);

/// The parts of the vehicle `car` in its model's `folder` (the police helicopter's
/// composite mesh) and how fast its rotor turns: [`placed_parts`] and [`rotor_spin`]
/// of its blueprint.
pub fn parts(store: &Store, folder: &str, car: &str) -> Result<(Vec<PlacedPart>, Option<f32>)> {
    let (folder, car) = (folder.to_lowercase(), car.to_lowercase());
    let data = player(store, &folder, &car, "")?;
    let p = Partition::parse(&data)?;
    Ok((placed_parts(&p)?, rotor_spin(&p)?))
}

/// Where a blueprint places its composite mesh's parts: each `PartComponentData`'s
/// `Transform`, by the part its health states name (`HealthStateData`'s `PartIndex`,
/// the part a vertex carries, [`crate::mesh::PART_INDEX`]).
pub fn placed_parts(p: &Partition) -> Result<Vec<PlacedPart>> {
    let mut out = Vec::new();
    for o in p.instances.iter().map(|i| p.object(i)) {
        if p.type_name(o.type_index) != "PartComponentData" {
            continue;
        }
        let at = transform(p, field(p, o, "Transform")?)?;
        for state in elements(p, o, "HealthStates")? {
            let Value::Class(Ref::Internal(k)) = state else {
                continue;
            };
            let Some(h) = p.instances.get(k).map(|x| p.object(x)) else {
                continue;
            };
            let part = match field(p, h, "PartIndex")? {
                Some(Value::Int(n)) => u16::try_from(n).ok(),
                Some(Value::UInt(n)) => u16::try_from(n).ok(),
                _ => None,
            };
            out.extend(part.map(|n| (n, at)));
        }
    }
    Ok(out)
}

/// How fast a blueprint's rotor turns, degrees a second: the rise over its time of
/// the first `RotationY` curve of a `KeyedTransformLayerData` that rises (the police
/// helicopter's, 0 to 560 in its looping timeline's one second); `None` without one.
pub fn rotor_spin(p: &Partition) -> Result<Option<f32>> {
    let internal = |o, name| match field(p, o, name) {
        Ok(Some(Value::Class(Ref::Internal(k)))) => p.instances.get(k).map(|x| p.object(x)),
        _ => None,
    };
    let floats = |o, name| -> Vec<f32> {
        (elements(p, o, name).unwrap_or_default().into_iter())
            .filter_map(|v| match v {
                Value::Float32(x) => Some(x),
                _ => None,
            })
            .collect()
    };
    for o in p.instances.iter().map(|i| p.object(i)) {
        if p.type_name(o.type_index) != "KeyedTransformLayerData" {
            continue;
        }
        let Some(curve) = internal(o, "RotationY").and_then(|t| internal(t, "CurveData")) else {
            continue;
        };
        let (time, value) = (floats(curve, "Time"), floats(curve, "Value"));
        let (Some(t0), Some(t1), Some(v0), Some(v1)) =
            (time.first(), time.last(), value.first(), value.last())
        else {
            continue;
        };
        let rate = (v1 - v0) / (t1 - t0);
        if time.len() == value.len() && t1 > t0 && rate.is_finite() && rate != 0.0 {
            return Ok(Some(rate));
        }
    }
    Ok(None)
}

/// Reads the car `car` (e.g. [`DEFAULT_CAR`]) from `store`, a model of its own.
pub fn read(store: &Store, car: &str) -> Result<Car> {
    read_in(store, car, car)
}

/// Reads the car `car` from its model's `folder` (a dealership offer's
/// [`crate::progression::Offer::folder`]): its own mesh, config and item there where it
/// has them, else the folder's.
pub fn read_in(store: &Store, folder: &str, car: &str) -> Result<Car> {
    let (folder, car) = (folder.to_lowercase(), car.to_lowercase());
    let mesh_data = player(store, &folder, &car, "_mesh")?;
    let mesh = mesh_of(&Partition::parse(&mesh_data)?)?;
    let data = tuning(store, &folder, &car)?;
    let mut parsed = Vec::new();
    for d in &data {
        parsed.push(Partition::parse(d)?);
    }
    let [
        chassis,
        aero,
        steering,
        engine,
        transmission,
        brakes,
        tire,
        suspension,
        front,
        rear,
    ] = &parsed[..]
    else {
        bail!("{car}: tuning partitions missing");
    };
    let powertrain = Powertrain::parse(&Tuning {
        chassis,
        aero,
        engine,
        transmission,
        brakes,
        tire,
        tire_front: front,
        tire_rear: rear,
    })?;
    let suspension = Suspension::parse(suspension, chassis)?;
    let mut handling = Handling::parse(chassis, aero, steering, powertrain, suspension)?;
    // The parts and paint are for the look: a car without them still drives.
    let (parts, wheels, left_out) =
        fit(store, &folder, &car).unwrap_or_else(|e| (Vec::new(), Vec::new(), vec![e.to_string()]));
    let across: Vec<f32> = wheels.iter().map(|w| w.centre[0].abs()).collect();
    let half_track = across.iter().sum::<f32>() / across.len().max(1) as f32;
    if half_track > 0.3 && half_track < 2.0 {
        handling.half_track = half_track;
    }
    let item = ebx(store, &item_name(store, &folder, &car)).ok();
    let item = item.as_deref().and_then(|d| Partition::parse(d).ok());
    let paint = item.as_ref().and_then(default_paint);
    let paint_material = item.as_ref().and_then(paint_material);
    let vehicle = player(store, &folder, &car, "").ok();
    let vehicle = vehicle.as_deref().and_then(|d| Partition::parse(d).ok());
    let window_tint = window_tint(item.as_ref(), vehicle.as_ref());
    let voice = vehicle.as_ref().and_then(|v| voice_label(store, v));
    Ok(Car {
        name: car,
        mesh,
        handling,
        parts,
        wheels,
        left_out,
        paint,
        paint_material,
        livery: None,
        window_tint,
        voice,
    })
}

/// A police car's livery: the paint under it and its colour map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Livery {
    /// The template item's `DefaultPaint`, linear RGB, if it sets one.
    pub paint: Option<[f32; 3]>,
    /// The colour map's partition (`…_d`: the livery's colour, its alpha how much of
    /// it covers the paint).
    pub diffuse: [u8; 16],
}

/// Where the police car `model`'s liveries are, as their folder under
/// `staticliveries/` and the car's name in theirs; `None` for a car with none.
fn livery_name(model: &str) -> Option<(&'static str, &'static str)> {
    match model {
        COP_CAR => Some(("police", "ford_crownvictoriapoliceinterceptor_2008")),
        "car_dodge_chargersrt8_2013" => Some(("cops", "dodge_chargersrt8_2013")),
        "car_chevrolet_corvettegscop_2017" => Some(("police", "chevrolet_corvettegspolice_2017")),
        _ => None,
    }
}

/// The livery the police car `model` wears by day (Heat's first, the teal one) or by
/// night (its second, black and white): its colour map
/// (`vehicles/customization/liveries/staticliveries/<folder>/police_livery_0N_<car>_d`)
/// and its template item's paint (`items/templateitems/<folder>/police_livery_0N_<car>`).
/// Heat's data don't say which a cop wears; by the clock is nfsh's choice.
/// `None` when the car has none or the store lacks its colour map.
pub fn police_livery(store: &Store, model: &str, night: bool) -> Option<Livery> {
    let (folder, car) = livery_name(model)?;
    let n = if night { 2 } else { 1 };
    let name = format!("police_livery_{n:02}_{car}");
    let texture = format!("vehicles/customization/liveries/staticliveries/{folder}/{name}_d");
    let read = |name: &str| -> Option<Vec<u8>> {
        let asset = store.ebx(name)?;
        store.entries().ok()?.read(asset.location).ok()
    };
    let diffuse = Partition::parse(&read(&texture)?).ok()?.header.guid;
    let paint = read(&format!("items/templateitems/{folder}/{name}"))
        .and_then(|d| template_paint(&Partition::parse(&d).ok()?));
    Some(Livery { paint, diffuse })
}

/// The `DefaultPaint` a template item in `p` (its first instance) sets among its
/// `PropertyModifications`, written `(r, g, b)`.
pub fn template_paint(p: &Partition) -> Option<[f32; 3]> {
    let o = p.object(p.instances.first()?);
    for m in elements(p, o, "PropertyModifications").ok()? {
        let Value::Struct(m) = m else { continue };
        for info in elements(p, m, "Modifications").unwrap_or_default() {
            let Value::Struct(info) = info else { continue };
            let text = |f| match field(p, info, f) {
                Ok(Some(Value::String(s))) => s,
                _ => None,
            };
            if text("PropertyName") == Some("DefaultPaint") {
                return parse_vec3(text("PropertyValue")?);
            }
        }
    }
    None
}

/// `(r, g, b)` as three numbers.
fn parse_vec3(text: &str) -> Option<[f32; 3]> {
    let inner = text.trim().strip_prefix('(')?.strip_suffix(')')?;
    let mut parts = inner.split(',').map(|v| v.trim().parse::<f32>().ok());
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

/// The `DefaultPaint` of the car item in `p` (its first instance), if it has one.
pub fn default_paint(p: &Partition) -> Option<[f32; 3]> {
    let o = p.object(p.instances.first()?);
    let v = field(p, o, "DefaultPaint").ok()??;
    vec3(p, Some(v)).ok()
}

/// The `Material` of the car item in `p` (its first instance), its paint's type, if it
/// has one.
pub fn paint_material(p: &Partition) -> Option<[f32; 3]> {
    let o = p.object(p.instances.first()?);
    let v = field(p, o, "Material").ok()??;
    vec3(p, Some(v)).ok()
}

/// How much light a car's windows let through: the `WindowTint` of its item `item`
/// (its first instance) when above 0, else the `DefaultWindowTint` of the
/// `RaceVehicleCustomizationComponentData` in its vehicle partition `vehicle` when
/// above 0. Traffic cars, bikes and test items set 0, which is taken as unset
/// (decided by Claude).
pub fn window_tint(item: Option<&Partition>, vehicle: Option<&Partition>) -> Option<f32> {
    let set = |t: f32| (t > 0.0 && t <= 1.0).then_some(t);
    let own = item.and_then(|p| float(p, p.object(p.instances.first()?), "WindowTint").ok());
    own.and_then(set).or_else(|| {
        let p = vehicle?;
        p.instances
            .iter()
            .filter(|i| p.type_name(i.type_index) == "RaceVehicleCustomizationComponentData")
            .find_map(|i| float(p, p.object(i), "DefaultWindowTint").ok())
            .and_then(set)
    })
}

/// A car's voice-over label: the `NameHash` of the first `VoiceOverLabel` (in
/// `audio/vo/vo_system_hp2`: `BMW_M3`, `Nissan_GT_R`) its vehicle partition `vehicle`'s
/// `RaceVehicleEntityData` names through its `VoiceOverInfo`'s `Labels`; the cops'
/// radio's `vehicle_ID` takes it (FORMATS "The car the radio names"). `None` when it
/// names none (bikes, the helicopter) or the label can't be read.
pub fn voice_label(store: &Store, vehicle: &Partition) -> Option<u32> {
    let p = vehicle;
    let car =
        (p.instances.iter()).find(|i| p.type_name(i.type_index) == "RaceVehicleEntityData")?;
    let Ref::Internal(info) = class_ref(p, p.object(car), "VoiceOverInfo").ok()? else {
        return None;
    };
    let info = p.object(p.instances.get(info)?);
    let Some(Value::Class(Ref::Import(label))) =
        elements(p, info, "Labels").ok()?.into_iter().next()
    else {
        return None;
    };
    let import = p.imports.get(label)?;
    let (_, data) = ebx_by_guid(store, &import.partition).ok()?;
    let labels = Partition::parse(&data).ok()?;
    let o = (labels.instances.iter()).find(|i| i.guid == Some(import.instance))?;
    match field(&labels, labels.object(o), "NameHash").ok()? {
        Some(Value::UInt(h)) => u32::try_from(h).ok(),
        Some(Value::Int(h)) => Some(h as u32),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ebx::tests::{Builder, F, V};

    fn partition(ty: &'static str, fields: &[(&'static str, f32)], name: &str) -> Vec<u8> {
        let types: Vec<(&'static str, F)> = fields.iter().map(|&(n, _)| (n, F::F32)).collect();
        // The builder's shared empty array names type 2: two structs come first.
        Builder::default()
            .ty("Vec2", false, &[("x", F::F32), ("y", F::F32)])
            .ty(
                "Vec3",
                false,
                &[("x", F::F32), ("y", F::F32), ("z", F::F32)],
            )
            .ty(ty, true, &types)
            .instance(
                ty,
                [1; 16],
                fields.iter().map(|&(_, v)| V::F32(v)).collect(),
            )
            .build(name, [2; 16])
    }

    #[test]
    fn a_traffic_cars_parts_are_its_wheels_front_then_rear_left_then_right() {
        // The BMW 128i's wheels, in its blueprint's order.
        let wheels =
            [[0.72, -1.34], [-0.72, 1.33], [-0.72, -1.34], [0.72, 1.33]].map(|[x, z]| Wheel {
                centre: [x, 0.12, z],
                front: z > 0.0,
                radius: DEFAULT_RADIUS,
                rim: 0.0,
            });
        let of = [0, 1, 2, 3, 4, 5].map(|p| wheel_of_part(p, &wheels));
        assert_eq!(of, [None, Some(3), Some(1), Some(0), Some(2), None]);
        assert_eq!(wheel_of_part(1, &wheels[..2]), None);
    }

    #[test]
    fn reads_the_handling_from_the_tuning() {
        let chassis = partition(
            "RaceVehicleChassisConfigData",
            &[("Mass", 1740.0), ("WheelBase", 2.782)],
            "tuning/chassis",
        );
        let aero = partition(
            "RaceVehicleAerodynamicsConfigData",
            &[("TopSpeed", 230.0)],
            "a",
        );
        let steering = partition(
            "RaceVehicleSteeringConfigData",
            &[("MaxSteeringAngle", 35.0)],
            "s",
        );
        let parse = |c: &[u8], a: &[u8], s: &[u8]| {
            Handling::parse(
                &Partition::parse(c).unwrap(),
                &Partition::parse(a).unwrap(),
                &Partition::parse(s).unwrap(),
                Powertrain::gtr(),
                Suspension::gtr(),
            )
        };
        let h = parse(&chassis, &aero, &steering).unwrap();
        assert_eq!(h.mass, 1740.0);
        assert_eq!(h.wheelbase, 2.782);
        // 230 mph.
        assert!((h.top_speed - 102.82).abs() < 0.01);
        assert_eq!(h.max_steer, 35.0);
        // A missing or nonsensical value is an error, not a car that can't move.
        let still = partition(
            "RaceVehicleAerodynamicsConfigData",
            &[("TopSpeed", 0.0)],
            "a",
        );
        assert!(parse(&chassis, &still, &steering).is_err());
        assert!(parse(&chassis, &steering, &steering).is_err());
    }

    #[test]
    fn a_tyre_fits_its_rim_and_a_turned_part_faces_the_other_way() {
        let rims = HashMap::from([(true, 0.54), (false, 0.54)]);
        let tyre = Role::Tyre {
            front: true,
            inner: 0.497,
            outer: 0.626,
            width: 0.254,
        };
        // Its inside grows to the rim's 0.54 m, and its outside with it.
        let (t, radius) = fitted(tyre, false, &rims);
        let scale = 0.54 / 0.497;
        assert!((t.up[1] - scale).abs() < 1e-6 && (t.right[0] - scale).abs() < 1e-6);
        assert!((radius - 0.313 * scale).abs() < 1e-5);
        // Turned half round about up: right and forward reversed, up kept.
        let (t, radius) = fitted(Role::Body, true, &rims);
        assert_eq!(
            (t.right, t.up, t.forward),
            ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0])
        );
        assert_eq!(radius, DEFAULT_RADIUS);
    }

    #[test]
    fn the_car_stands_on_its_wheels() {
        let wheel = |y: f32, radius: f32| Wheel {
            centre: [0.8, y, 1.4],
            front: true,
            radius,
            rim: 0.0,
        };
        let mut car = Car {
            name: "car".into(),
            mesh: Mesh {
                name: "body".into(),
                kind: "CompositeMeshAsset".into(),
                partition: [0; 16],
            },
            handling: Handling {
                mass: 1.0,
                wheelbase: 1.0,
                top_speed: 1.0,
                max_steer: 1.0,
                half_track: HALF_TRACK,
                powertrain: Powertrain::gtr(),
                suspension: Suspension::gtr(),
                nitrous: None,
            },
            parts: Vec::new(),
            wheels: vec![wheel(0.19, 0.34), wheel(0.21, 0.34)],
            left_out: Vec::new(),
            paint: None,
            paint_material: None,
            livery: None,
            window_tint: None,
            voice: None,
        };
        assert!((car.ride_height() - 0.14).abs() < 1e-6);
        car.wheels.clear();
        assert_eq!(car.ride_height(), 0.0);
    }

    /// Every car the dealership sells reads from the store `NFSH_STORE` points at, by
    /// the folder and model its offer names: body, handling and four wheels, each tyre
    /// round its rim. The ones that don't
    /// are listed in DECISIONS ("Any dealership car driven").
    #[test]
    fn reads_every_dealership_car_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = crate::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let p = crate::progression::Progression::read(&store).unwrap();
        let mut failed = Vec::new();
        for o in &p.cars {
            match read_in(&store, &o.folder, &o.model) {
                Ok(car) if car.wheels.len() == 4 && car.handling.mass > 0.0 => {
                    // Each tyre round its rim (a burst wheel sinks to it).
                    if let Some(w) = car
                        .wheels
                        .iter()
                        .find(|w| !(0.15..w.radius).contains(&w.rim))
                    {
                        failed.push(format!("{}: rim {} in a tyre {}", o.car, w.rim, w.radius));
                    }
                }
                Ok(car) => failed.push(format!("{}: {} wheels", o.car, car.wheels.len())),
                Err(e) => failed.push(format!("{}: {e}", o.car)),
            }
        }
        eprintln!(
            "{} of {} cars read; failed: {failed:#?}",
            p.cars.len() - failed.len(),
            p.cars.len()
        );
        assert!(failed.is_empty(), "{failed:#?}");
    }

    /// The police car as the store `NFSH_STORE` points at holds it: it reads as a
    /// player car does, body, handling, parts and wheels, its tuning found through
    /// its `RaceVehicleConfig`.
    #[test]
    fn reads_the_police_car_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = crate::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let car = read(&store, COP_CAR).unwrap();
        let h = car.handling;
        eprintln!(
            "{}: {} kg, wheelbase {} m, steer {}°, top {} m/s, {} lb-ft, {} parts, {} wheels, left out {:?}",
            car.name,
            h.mass,
            h.wheelbase,
            h.max_steer,
            h.top_speed,
            h.powertrain.torque.peak(),
            car.parts.len(),
            car.wheels.len(),
            car.left_out
        );
        assert!(car.mesh.name.ends_with("_mesh"), "{}", car.mesh.name);
        assert!(h.mass > 1500.0 && h.mass < 2500.0, "{}", h.mass);
        assert!(h.wheelbase > 2.5 && h.wheelbase < 3.3, "{}", h.wheelbase);
        assert_eq!(car.wheels.len(), 4);
        // Its body from its slots: the hood and the light bar's roof among them.
        let has = |part: &str| car.parts.iter().any(|p| p.mesh.name.contains(part));
        assert!(
            has("_hood_seta_mesh") && has("_roof_setf_mesh"),
            "{:?}",
            car.parts
        );
        assert!(car.parts.len() > 20, "{}", car.parts.len());
    }

    /// The police helicopter as the store `NFSH_STORE` points at holds it: it reads as
    /// a car does, its one body mesh (rotors, blurred discs, in it) and its tuning the
    /// default car's through its `RaceVehicleConfig`.
    #[test]
    fn reads_the_helicopter_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = crate::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let (folder, model) = HELICOPTER;
        let car = read_in(&store, folder, model).unwrap();
        eprintln!(
            "{}: mesh {}, {} parts, {} wheels, paint {:?}, left out {:?}",
            car.name,
            car.mesh.name,
            car.parts.len(),
            car.wheels.len(),
            car.paint,
            car.left_out
        );
        for p in &car.parts {
            eprintln!("  part {} at {:?}", p.mesh.name, p.transform.trans);
        }
        assert_eq!(
            car.mesh.name,
            "vehicles/player/ai_helicopter/ai_helicopter_mesh"
        );
        // Its searchlight: 550,000 lm over pi in a 40 degree cone, reaching 100 m.
        let l = searchlight(&store, folder, model)
            .unwrap()
            .expect("a searchlight");
        assert!(
            (l.candela - 550_000.0 / std::f32::consts::PI).abs() < 1.0,
            "{l:?}"
        );
        assert_eq!(l.radius, 100.0);
        assert!((l.cos_outer - 20f32.to_radians().cos()).abs() < 1e-5);
        assert_eq!(l.cos_inner, 1.0);
        assert_eq!(l.colour, [1.0; 3]);
        // A car has none.
        let (f, c) = (DEFAULT_CAR, DEFAULT_CAR);
        assert_eq!(searchlight(&store, f, c).unwrap(), None);
        // Its seven parts, the tail rotor's moved to the tail's end; its rotor's rate.
        let (placed, spin) = parts(&store, folder, model).unwrap();
        let mut indices: Vec<u16> = placed.iter().map(|p| p.0).collect();
        indices.sort();
        assert_eq!(indices, (0..7).collect::<Vec<u16>>());
        let tail = placed.iter().find(|p| p.0 == 6).unwrap().1.trans;
        assert!(
            (tail[1] - 1.671).abs() < 1e-3 && (tail[2] + 9.285).abs() < 1e-3,
            "{tail:?}"
        );
        let body = placed.iter().find(|p| p.0 == 0).unwrap().1;
        assert_eq!(body.trans, [0.0; 3]);
        assert_eq!(spin, Some(560.0));
    }

    #[test]
    fn a_templates_paint_is_read_from_its_text() {
        assert_eq!(parse_vec3("(0.5, 0.25, 1)"), Some([0.5, 0.25, 1.0]));
        assert_eq!(parse_vec3(" (0, 0, 0) "), Some([0.0; 3]));
        assert_eq!(parse_vec3("(1, 2)"), None);
        assert_eq!(parse_vec3("(1, 2, 3, 4)"), None);
        assert_eq!(parse_vec3("1, 2, 3"), None);
    }

    /// A car's windows let through its item's `WindowTint`; where the item sets 0
    /// (traffic cars), its customisation's `DefaultWindowTint`; else nothing is set.
    #[test]
    fn the_window_tint_is_the_items_else_the_cars_default() {
        let item = |t| partition("RaceVehicleItemData", &[("WindowTint", t)], "items/car");
        let custom = partition(
            "RaceVehicleCustomizationComponentData",
            &[("DefaultWindowTint", 0.6)],
            "vehicles/player/car",
        );
        let (gtr, traffic) = (item(0.9), item(0.0));
        let (gtr, traffic, custom) = (
            Partition::parse(&gtr).unwrap(),
            Partition::parse(&traffic).unwrap(),
            Partition::parse(&custom).unwrap(),
        );
        assert_eq!(window_tint(Some(&gtr), Some(&custom)), Some(0.9));
        assert_eq!(window_tint(Some(&traffic), Some(&custom)), Some(0.6));
        assert_eq!(window_tint(Some(&traffic), None), None);
        assert_eq!(window_tint(None, None), None);
    }

    /// Each police car's day and night liveries, from the store `NFSH_STORE` points
    /// at: the Crown Vic's teal one over light grey by day, its black and white one by
    /// night.
    #[test]
    fn reads_the_police_liveries_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = crate::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let day = police_livery(&store, COP_CAR, false).unwrap();
        let night = police_livery(&store, COP_CAR, true).unwrap();
        assert_ne!(day.diffuse, night.diffuse);
        let grey = day.paint.unwrap();
        assert!(
            (grey[0] - 0.6235).abs() < 1e-3 && grey[0] == grey[2],
            "{grey:?}"
        );
        for (_, model) in [COP_CHARGER, COP_CORVETTE] {
            for night in [false, true] {
                let l = police_livery(&store, model, night);
                assert!(l.is_some_and(|l| l.paint.is_some()), "{model} {night}");
            }
        }
        assert_eq!(police_livery(&store, DEFAULT_CAR, false), None);
    }

    /// The Charger and the Corvette the police chase in at higher heat, as the store
    /// `NFSH_STORE` points at holds them: each reads as the Crown Vic does, with its
    /// own body, handling, wheels and parts.
    #[test]
    fn reads_the_charger_and_corvette_cops_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = crate::store::Store::open(std::path::Path::new(&dir)).unwrap();
        for (folder, model) in [COP_CHARGER, COP_CORVETTE] {
            let car = read_in(&store, folder, model).unwrap();
            let h = car.handling;
            eprintln!(
                "{}: {} kg, wheelbase {} m, top {} m/s, {} parts, {} wheels, paint {:?}, left out {:?}",
                car.name,
                h.mass,
                h.wheelbase,
                h.top_speed,
                car.parts.len(),
                car.wheels.len(),
                car.paint,
                car.left_out
            );
            assert!(car.mesh.name.ends_with("_mesh"), "{}", car.mesh.name);
            assert!(h.mass > 1200.0 && h.mass < 2500.0, "{model}: {}", h.mass);
            assert!(
                h.wheelbase > 2.3 && h.wheelbase < 3.3,
                "{model}: {}",
                h.wheelbase
            );
            assert_eq!(car.wheels.len(), 4, "{model}");
            assert!(!car.parts.is_empty(), "{model}");
        }
    }
}
