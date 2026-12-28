//! A level's graph, read from nfsh's store: the bundles a level loads (sub-levels and
//! streaming zones, found by name) and what a zone places, each mesh with where it
//! goes in the world. See `docs/FORMATS.md`, "Palm City".
//!
//! Two kinds of link hold a level together. A sub-level is a *bundle*, named by a
//! `BundleName` string; its root partition has the bundle's name. Everything else is a
//! class reference, often into another partition (an import), found by partition GUID
//! with [`Store::partitions`]; a partition copied into several bundles is taken from
//! the level's own superbundle when it has a copy.
//!
//! What is followed is listed by type name; every other object is counted in
//! [`Zone::skipped`], so the report shows what the walk does not yet draw.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;

use crate::ebx::{Object, Partition, Ref, Value};
use crate::emitter::Effect;
use crate::lights::{Interface, Light};
use crate::store::{EbxRef, Entries, Store};
use crate::{Location, Result, bail};

/// How deep blueprints may nest inside each other before the walk gives up on a
/// branch (real ones nest a few levels; this only stops a cycle the walk missed).
const MAX_DEPTH: usize = 32;
/// How many of each kind of thing broken a zone draws in pieces at once: the next
/// takes the place of the oldest.
pub const PIECES_HELD: usize = 4;
/// The most parts a [`Debris`] is read with.
const MAX_PIECES: usize = 64;
/// How long pieces last where their data doesn't say, seconds: a lamp's.
const DEBRIS_LIFETIME: f32 = 6.0;

/// The bundles a sub-level link names are listed with this prefix.
const PLATFORM: &str = "win32/";

/// A drivable-surface zone's bundle is this and its number: the roads, kerbs and
/// bridges of a coarser grid than the art zones' (`worldart_zs_<n>`), walked the same way.
pub const DRIVABLE: &str = "levels/mainlevel/drivablesurfaces_zs_";

/// Objects that link to a sub-level bundle by its `BundleName`.
const SUB_LEVEL_LINKS: &[&str] = &["SubWorldReferenceObjectData", "ZoneStreamerSubWorldRod"];

/// Objects that place a blueprint (`Blueprint`) at `BlueprintTransform`.
const BLUEPRINT_REFERENCES: &[&str] = &[
    "ObjectReferenceObjectData",
    "SpatialPrefabReferenceObjectData",
    "LayerReferenceObjectData",
    "CheckpointReferenceObjectData",
];

/// Blueprints whose content is a list of objects (`Objects`).
const OBJECT_LISTS: &[&str] = &[
    "SubWorldData",
    "LayerData",
    "SpatialPrefabBlueprint",
    "PrefabBlueprint",
    "CheckpointSpatialPrefabBlueprint",
];

/// A Frostbite `LinearTransform`: the local axes and the origin, in the parent's
/// space. A point (x, y, z) goes to x·right + y·up + z·forward + trans.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub forward: [f32; 3],
    pub trans: [f32; 3],
}

impl Transform {
    pub const IDENTITY: Self = Self {
        right: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        forward: [0.0, 0.0, 1.0],
        trans: [0.0, 0.0, 0.0],
    };

    /// A direction in the parent's space.
    pub fn rotate(&self, v: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| v[0] * self.right[i] + v[1] * self.up[i] + v[2] * self.forward[i])
    }

    /// A point in the parent's space.
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let r = self.rotate(p);
        std::array::from_fn(|i| r[i] + self.trans[i])
    }

    /// This transform, given in `parent`'s space, in the space `parent` is given in.
    pub fn then(&self, parent: &Self) -> Self {
        Self {
            right: parent.rotate(self.right),
            up: parent.rotate(self.up),
            forward: parent.rotate(self.forward),
            trans: parent.apply(self.trans),
        }
    }
}

/// A mesh a zone places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mesh {
    /// The ebx it is in.
    pub name: String,
    /// Its type, e.g. `RigidMeshAsset`.
    pub kind: String,
    pub partition: [u8; 16],
}

/// One mesh in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Index into [`Zone::meshes`].
    pub mesh: usize,
    pub transform: Transform,
    /// What a car that meets it does ([`meets`]).
    pub meets: Meets,
}

/// What becomes of a car that drives into a placed object, and of the object.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Meets {
    /// The car is stopped.
    #[default]
    Stops,
    /// The object breaks, and the car goes on: street lamps, trees, benches, fences.
    Breaks(Crash),
    /// The car goes through it as it stands: only debris meets it, as hedges.
    Through,
    /// One of what something breaks into ([`Debris`]): its part `part` of the pieces
    /// blueprint `pieces`, drawn only once something has broken. Never in a zone's
    /// placements: a scene's spare instances for them.
    Piece { pieces: [u8; 16], part: u16 },
}

/// What is heard and seen when a placed object breaks (FORMATS "What a car goes through").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Crash {
    /// The partition GUID of the wave asset its crash plays: the one its broken health
    /// state's sound names, or else its broken pieces' collision sound map. None where
    /// neither is read.
    pub sound: Option<[u8; 16]>,
    /// The partition GUID of the blueprint of the pieces it breaks into (`…_dc`), whose
    /// [`Debris`] the zone has. None where it names none.
    pub pieces: Option<[u8; 16]>,
    /// The partition GUID of the effect it starts as it breaks (a tree's
    /// `fx_car_col_wood_m`), whose [`Effect`] the zone has, and where in the object's space,
    /// in centimetres (so a crash stays hashable). None where it names none.
    pub effect: Option<[u8; 16]>,
    pub effect_at: [i16; 3],
}

impl Crash {
    /// Where its effect starts in the object's space, metres.
    pub fn effect_offset(&self) -> [f32; 3] {
        self.effect_at.map(|c| f32::from(c) / 100.0)
    }
}

/// What something breaks into, from its pieces blueprint's `DebrisClusterData`
/// (FORMATS "What breaking sounds like"): a composite mesh whose parts, already in
/// place, are the whole object, each thrown on its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Debris {
    /// The pieces blueprint's partition GUID ([`Crash::pieces`]).
    pub pieces: [u8; 16],
    /// Index into [`Zone::meshes`]: the `…_dc_mesh`, placed nowhere.
    pub mesh: usize,
    /// One per composite part, by its index.
    pub parts: Vec<DebrisPart>,
    /// How much of the velocity of what hit it each piece takes, along x, y and z.
    pub push: [f32; 3],
    /// How long the pieces last, seconds (`RuntimeClusterLifetime`).
    pub lifetime: f32,
}

/// One part of [`Debris`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DebrisPart {
    /// Its box in the mesh's space (`PartBoundingBoxes`).
    pub bounds: [[f32; 3]; 2],
    /// The velocity it starts with besides the push, m/s and rad/s, in the object's
    /// space (`PartHierarchy`'s `LinearVelocity` and `AngularVelocity`).
    pub velocity: [f32; 3],
    pub spin: [f32; 3],
}

/// What one zone places.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Zone {
    /// Every mesh placed, each once, and those [`Zone::debris`] names.
    pub meshes: Vec<Mesh>,
    pub placements: Vec<Placement>,
    /// What its breaking placements break into, one per pieces blueprint.
    pub debris: Vec<Debris>,
    /// The effects its breaking placements start ([`Crash::effect`]), each once.
    pub effects: Vec<Effect>,
    /// Every light placed ([`crate::lights`]).
    pub lights: Vec<Light>,
    /// Objects the walk met but does not follow, by type name.
    pub skipped: BTreeMap<String, usize>,
    /// References the store can't resolve: the partition or the instance is missing.
    pub missing: usize,
}

/// A bundle a level loads, and the link that names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubLevel {
    /// As the link names it, lowercased (`levels/mainlevel/worldart_zs_495`).
    pub name: String,
    /// 0 for the level itself.
    pub depth: usize,
    /// The ebx whose link names it; empty for the level itself.
    pub from: String,
    /// Whether the store has the bundle.
    pub found: bool,
}

/// The least and greatest x and z of a zone's placements; `None` for an empty zone.
pub fn xz_bounds(zone: &Zone) -> Option<([f32; 2], [f32; 2])> {
    zone.placements.iter().fold(None, |b, p| {
        let [x, _, z] = p.transform.trans;
        let (lo, hi) = b.unwrap_or(([x, z], [x, z]));
        Some(([lo[0].min(x), lo[1].min(z)], [hi[0].max(x), hi[1].max(z)]))
    })
}

/// Adds to `zone` the placements of `other` whose origin lies within `lo`..`hi` in x
/// and z, each mesh listed once (by partition); returns how many.
pub fn add_within(zone: &mut Zone, other: &Zone, lo: [f32; 2], hi: [f32; 2]) -> usize {
    let mut index: HashMap<[u8; 16], usize> = zone
        .meshes
        .iter()
        .enumerate()
        .map(|(i, m)| (m.partition, i))
        .collect();
    let mut added = 0;
    for p in &other.placements {
        let [x, _, z] = p.transform.trans;
        if !(lo[0] <= x && x <= hi[0] && lo[1] <= z && z <= hi[1]) {
            continue;
        }
        let Some(m) = other.meshes.get(p.mesh) else {
            continue;
        };
        let mesh = *index.entry(m.partition).or_insert_with(|| {
            zone.meshes.push(m.clone());
            zone.meshes.len() - 1
        });
        zone.placements.push(Placement {
            mesh,
            transform: p.transform,
            meets: p.meets,
        });
        added += 1;
    }
    for l in &other.lights {
        let [x, _, z] = l.position;
        if lo[0] <= x && x <= hi[0] && lo[1] <= z && z <= hi[1] {
            zone.lights.push(*l);
        }
    }
    // What the pieces taken are of.
    for d in &other.debris {
        let had = zone.debris.iter().any(|z| z.pieces == d.pieces);
        let taken = (zone.placements.iter())
            .any(|p| matches!(p.meets, Meets::Piece { pieces, .. } if pieces == d.pieces));
        let mesh = other
            .meshes
            .get(d.mesh)
            .and_then(|m| index.get(&m.partition));
        if let (false, true, Some(&mesh)) = (had, taken, mesh) {
            zone.debris.push(Debris { mesh, ..d.clone() });
        }
    }
    added
}

/// The bundle whose partitions hold the art zones' streamer.
pub const WORLD_ART: &str = "levels/mainlevel/worldart";

/// The art zones' bundles are this and their number (`worldart_zs_495`).
pub const ART_ZONE: &str = "levels/mainlevel/worldart_zs_";

/// A zone streamer's zones, and which border which, as the game streams them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Streamer {
    /// Each zone's bundle, lowercased (`levels/mainlevel/worldart_zs_495`); the
    /// streamer's regions follow its zones.
    pub zones: Vec<String>,
    /// For each of the first `neighbours.len()` zones, the zones bordering it, by
    /// index into `zones` (only valid indices are kept).
    pub neighbours: Vec<Vec<usize>>,
    /// Each zone's outline on the ground, from the streamer's grid, in `zones`' order;
    /// empty when the grid can't be read.
    pub outlines: Vec<crate::zonegrid::Outline>,
}

impl Streamer {
    /// The zones bordering each, either way: a few neighbour lists are one-sided.
    pub fn borders(&self) -> Vec<Vec<usize>> {
        let mut borders: Vec<Vec<usize>> = vec![Vec::new(); self.zones.len()];
        for (a, list) in self.neighbours.iter().enumerate() {
            for &b in list {
                borders[a].push(b);
                borders[b].push(a);
            }
        }
        borders
    }

    /// `name` and the zones up to `rings` borders away from it, nearest first, each
    /// once; `None` when the streamer has no zone `name`. A ring is every zone
    /// bordering the one before ([`Streamer::borders`]).
    pub fn around(&self, name: &str, rings: usize) -> Option<Vec<&str>> {
        let start = self.zones.iter().position(|z| z == name)?;
        let borders = self.borders();
        let mut seen = vec![false; self.zones.len()];
        seen[start] = true;
        let (mut out, mut ring) = (vec![start], vec![start]);
        for _ in 0..rings {
            let mut next = Vec::new();
            for &z in &ring {
                for &b in &borders[z] {
                    if !seen[b] {
                        seen[b] = true;
                        next.push(b);
                    }
                }
            }
            next.sort_unstable();
            out.extend(&next);
            ring = next;
        }
        Some(out.into_iter().map(|z| self.zones[z].as_str()).collect())
    }
}

/// A partition read from the store, with the bytes it borrows.
struct Loaded {
    data: Vec<u8>,
    name: String,
}

/// Reads a level's graph from a store.
pub struct Level<'s> {
    store: &'s Store,
    entries: Entries<'s>,
    /// The superbundle whose copies of a partition are preferred.
    home: Option<u32>,
    /// Lowercased bundle name without the platform prefix → where it is.
    bundles: HashMap<String, (u32, u32)>,
    /// A blueprint's walk in its own space, by (partition, instance) GUID.
    blueprints: HashMap<([u8; 16], [u8; 16]), Rc<Walk>>,
    meshes: HashMap<([u8; 16], [u8; 16]), Option<Mesh>>,
    /// What [`meets`] says of the blueprints that group members name, with their crash.
    meets: HashMap<[u8; 16], Meets>,
    /// The crash of a breaking blueprint, by its partition's name.
    crashes: HashMap<String, Crash>,
    /// What a pieces blueprint breaks into, by its partition GUID, with its mesh.
    debris: HashMap<[u8; 16], Option<(Mesh, Debris)>>,
    /// An effect, by its partition GUID.
    effects: HashMap<[u8; 16], Option<Effect>>,
    /// Blueprints being expanded, to stop a cycle.
    open: HashSet<([u8; 16], [u8; 16])>,
}

/// What one walk collects; a blueprint's walk starts its own.
#[derive(Default)]
struct Walk {
    /// Each mesh, where, and what it does to a car.
    placed: Vec<(Mesh, Transform, Meets)>,
    lights: Vec<Light>,
    /// The interface of the blueprint being walked, which its lights' controllers read.
    interface: Rc<Interface>,
    skipped: BTreeMap<String, usize>,
    missing: usize,
}

impl Walk {
    fn skip(&mut self, what: impl Into<String>) {
        *self.skipped.entry(what.into()).or_default() += 1;
    }

    /// What was placed, each mesh listed once.
    fn into_zone(self) -> Zone {
        let mut zone = Zone {
            skipped: self.skipped,
            missing: self.missing,
            lights: self.lights,
            ..Zone::default()
        };
        let mut index: HashMap<[u8; 16], usize> = HashMap::new();
        for (mesh, transform, meets) in self.placed {
            let mesh = *index.entry(mesh.partition).or_insert_with(|| {
                zone.meshes.push(mesh);
                zone.meshes.len() - 1
            });
            zone.placements.push(Placement {
                mesh,
                transform,
                meets,
            });
        }
        zone
    }
}

/// The bundle name a link names, as the store lists it: lowercased, without the
/// platform prefix.
pub fn bundle_key(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    match name.strip_prefix(PLATFORM) {
        Some(rest) => rest.to_owned(),
        None => name,
    }
}

/// The value of the field `name` of `o`, if its type has one.
pub(crate) fn field<'a>(p: &Partition<'a>, o: Object, name: &str) -> Result<Option<Value<'a>>> {
    for f in p.fields_of(o.type_index)? {
        if p.name(f.name_hash) == Some(name) {
            return Ok(Some(p.value(f, o.base)?));
        }
    }
    Ok(None)
}

pub(crate) fn class_ref(p: &Partition, o: Object, name: &str) -> Result<Ref> {
    match field(p, o, name)? {
        Some(Value::Class(r)) => Ok(r),
        Some(other) => bail!("{}: {name} is {other:?}, not a reference", p.name),
        None => bail!("{}: {} has no {name}", p.name, p.type_name(o.type_index)),
    }
}

/// The elements of the array field `name` of `o`.
pub(crate) fn elements<'a>(p: &Partition<'a>, o: Object, name: &str) -> Result<Vec<Value<'a>>> {
    let Some(Value::Array(i, _)) = field(p, o, name)? else {
        bail!(
            "{}: {} has no array {name}",
            p.name,
            p.type_name(o.type_index)
        );
    };
    let Some(&array) = p.arrays.get(i) else {
        bail!("{}: array {i} is out of range", p.name);
    };
    (0..array.count).map(|e| p.element(&array, e)).collect()
}

pub(crate) fn float(p: &Partition, o: Object, name: &str) -> Result<f32> {
    match field(p, o, name)? {
        Some(Value::Float32(x)) => Ok(x),
        other => bail!("{}: {name} is {other:?}, not a float", p.name),
    }
}

pub(crate) fn vec3(p: &Partition, v: Option<Value>) -> Result<[f32; 3]> {
    let Some(Value::Struct(o)) = v else {
        bail!("{}: {v:?} is not a Vec3", p.name);
    };
    Ok([float(p, o, "x")?, float(p, o, "y")?, float(p, o, "z")?])
}

/// A `LinearTransform` value.
pub(crate) fn transform(p: &Partition, v: Option<Value>) -> Result<Transform> {
    let Some(Value::Struct(o)) = v else {
        bail!("{}: {v:?} is not a LinearTransform", p.name);
    };
    Ok(Transform {
        right: vec3(p, field(p, o, "right")?)?,
        up: vec3(p, field(p, o, "up")?)?,
        forward: vec3(p, field(p, o, "forward")?)?,
        trans: vec3(p, field(p, o, "trans")?)?,
    })
}

pub(crate) fn instance_object(p: &Partition, index: usize) -> Result<Object> {
    match p.instances.get(index) {
        Some(i) => Ok(p.object(i)),
        None => bail!("{}: instance {index} is out of range", p.name),
    }
}

/// What a car does that meets what the blueprint partition `p` places: it breaks (a part
/// has a health state to fall to, as street lamps, trees and benches have), or nothing but
/// debris collides with it (hedges), or nothing at all: an object without a rigid body
/// (rows of grass, cables, wall lights, the `_nc_` props). What can't be read stops it.
fn meets(p: &Partition) -> Meets {
    let (mut bodies, mut debris) = (0, 0);
    let (mut object, mut unread) = (false, false);
    for index in 0..p.instances.len() {
        let Ok(o) = instance_object(p, index) else {
            unread = true;
            continue;
        };
        match p.type_name(o.type_index).as_str() {
            "PartComponentData" => {
                if elements(p, o, "HealthStates").is_ok_and(|s| s.len() > 1) {
                    return Meets::Breaks(Crash::default());
                }
            }
            "RigidBodyData" => {
                bodies += 1;
                if let Ok(Some(Value::Enum(v, ty))) = field(p, o, "CollisionLayer")
                    && p.enum_member(ty, v) == Some("RigidBodyCollisionLayer_FastDebrisLayer")
                {
                    debris += 1;
                }
            }
            "ObjectBlueprint" => object = true,
            _ => {}
        }
    }
    let bodiless = object && !unread && bodies == 0;
    if bodiless || (bodies > 0 && debris == bodies) {
        Meets::Through
    } else {
        Meets::Stops
    }
}

/// The partitions the walk may read from `p`: those its blueprint references, object
/// lists and placed meshes import, each with whether it is followed further (a
/// blueprint) or not (a mesh, whose type is all the walk reads). Every instance of a
/// followed type counts, reached by the walk or not, so this is what the walk reads
/// and a little more; what fails to decode is left out.
fn links(p: &Partition) -> Vec<([u8; 16], bool)> {
    let mut out = Vec::new();
    let mut add = |r: Result<Ref>, follow: bool| {
        if let Ok(Ref::Import(i)) = r
            && let Some(import) = p.imports.get(i)
        {
            out.push((import.partition, follow));
        }
    };
    for index in 0..p.instances.len() {
        let Ok(o) = instance_object(p, index) else {
            continue;
        };
        let ty = p.type_name(o.type_index);
        match ty.as_str() {
            "ObjectBlueprint" => add(class_ref(p, o, "Object"), true),
            "StaticModelEntityData" => add(class_ref(p, o, "Mesh"), false),
            "StaticModelGroupEntityData" => {
                for member in elements(p, o, "MemberDatas").unwrap_or_default() {
                    if let Value::Struct(m) = member {
                        add(class_ref(p, m, "MeshAsset"), false);
                        add(class_ref(p, m, "MemberType"), false);
                    }
                }
            }
            t if BLUEPRINT_REFERENCES.contains(&t) => add(class_ref(p, o, "Blueprint"), true),
            t if OBJECT_LISTS.contains(&t) => {
                for v in elements(p, o, "Objects").unwrap_or_default() {
                    if let Value::Class(r) = v {
                        add(Ok(r), true);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

impl<'s> Level<'s> {
    /// A reader for the levels in `store`, preferring copies of partitions in the
    /// superbundle `home` (e.g. `Win32/levels/mainlevel/mainlevel`).
    pub fn new(store: &'s Store, home: &str) -> Result<Self> {
        let mut bundles = HashMap::new();
        for (sb, s) in store.superbundles.iter().zip(0..) {
            for (b, n) in sb.bundles.iter().zip(0..) {
                bundles.entry(bundle_key(&b.name)).or_insert((s, n));
            }
        }
        let home = store
            .superbundles
            .iter()
            .position(|sb| sb.name.eq_ignore_ascii_case(home))
            .map(|i| i as u32);
        Ok(Self {
            store,
            entries: store.entries()?,
            home,
            bundles,
            blueprints: HashMap::new(),
            meshes: HashMap::new(),
            meets: HashMap::new(),
            crashes: HashMap::new(),
            debris: HashMap::new(),
            effects: HashMap::new(),
            open: HashSet::new(),
        })
    }

    fn bundle(&self, name: &str) -> Option<&'s crate::install::BundleEntry> {
        let &(s, n) = self.bundles.get(&bundle_key(name))?;
        Some(&self.store.superbundles[s as usize].bundles[n as usize])
    }

    /// Every bundle the level `root` (e.g. `levels/mainlevel/mainlevel`) loads, found
    /// by following the sub-level links in every ebx of each bundle, breadth first;
    /// each listed once, at the depth it is first reached.
    pub fn sub_levels(&mut self, root: &str) -> Result<Vec<SubLevel>> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut queue = VecDeque::from([(bundle_key(root), 0, String::new())]);
        while let Some((name, depth, from)) = queue.pop_front() {
            if !seen.insert(name.clone()) {
                continue;
            }
            let bundle = self.bundle(&name);
            out.push(SubLevel {
                name,
                depth,
                from,
                found: bundle.is_some(),
            });
            let Some(bundle) = bundle else { continue };
            for asset in &bundle.bundle.ebx {
                let data = self.entries.read(asset.location)?;
                let p = Partition::parse(&data)
                    .map_err(|e| crate::Error(format!("{}: {e}", asset.name)))?;
                for (i, instance) in p.instances.iter().enumerate() {
                    if !SUB_LEVEL_LINKS.contains(&p.type_name(instance.type_index).as_str()) {
                        continue;
                    }
                    match field(&p, instance_object(&p, i)?, "BundleName")? {
                        Some(Value::String(Some(link))) => {
                            queue.push_back((bundle_key(link), depth + 1, asset.name.clone()))
                        }
                        other => bail!("{}: a sub-level link to {other:?}", p.name),
                    }
                }
            }
        }
        Ok(out)
    }

    /// What the zone bundle `name` places: the objects of its root partition's
    /// `SubWorldData`, followed through blueprints, in world space.
    pub fn zone(&mut self, name: &str) -> Result<Zone> {
        let asset = self.root(name)?;
        let data = self.entries.read(asset.location)?;
        let p =
            Partition::parse(&data).map_err(|e| crate::Error(format!("{}: {e}", asset.name)))?;
        let Some(root) = p
            .instances
            .iter()
            .position(|i| p.type_name(i.type_index) == "SubWorldData")
        else {
            bail!("{}: no SubWorldData", asset.name);
        };
        let mut walk = Walk::default();
        self.blueprint(&p, root, Transform::IDENTITY, &mut walk, 0)?;
        self.connected(&p, root, &mut walk)?;
        let mut zone = walk.into_zone();
        self.add_debris(&mut zone);
        self.add_effects(&mut zone);
        Ok(zone)
    }

    /// Adds to `zone` what its breaking placements break into, each pieces blueprint
    /// once, with its mesh, and [`PIECES_HELD`] placements of each of its parts
    /// ([`Meets::Piece`]) where the first that breaks into it stands, to be drawn when
    /// one breaks. Those that don't read are left out (they fall whole).
    fn add_debris(&mut self, zone: &mut Zone) {
        let mut named: Vec<([u8; 16], Transform)> = Vec::new();
        for p in &zone.placements {
            if let Meets::Breaks(Crash {
                pieces: Some(g), ..
            }) = p.meets
                && !named.iter().any(|(n, _)| *n == g)
            {
                named.push((g, p.transform));
            }
        }
        for (guid, transform) in named {
            let Some((mesh, debris)) = self.debris(&guid) else {
                continue;
            };
            let at = match zone.meshes.iter().position(|m| *m == mesh) {
                Some(at) => at,
                None => {
                    zone.meshes.push(mesh);
                    zone.meshes.len() - 1
                }
            };
            for part in 0..debris.parts.len() as u16 {
                for _ in 0..PIECES_HELD {
                    zone.placements.push(Placement {
                        mesh: at,
                        transform,
                        meets: Meets::Piece { pieces: guid, part },
                    });
                }
            }
            zone.debris.push(Debris { mesh: at, ..debris });
        }
    }

    /// Adds to `zone` the effects its breaking placements start, each once; those that
    /// don't read are left out.
    fn add_effects(&mut self, zone: &mut Zone) {
        for p in &zone.placements {
            let Meets::Breaks(Crash {
                effect: Some(g), ..
            }) = p.meets
            else {
                continue;
            };
            if zone.effects.iter().any(|e| e.guid == g) {
                continue;
            }
            if let Some(e) = self.effect(&g) {
                zone.effects.push(e);
            }
        }
    }

    /// The effect `guid`, read once.
    pub fn effect(&mut self, guid: &[u8; 16]) -> Option<Effect> {
        if let Some(known) = self.effects.get(guid) {
            return known.clone();
        }
        let read = crate::emitter::read(guid, &mut |g| self.load(g).ok().flatten().map(|l| l.data));
        self.effects.insert(*guid, read.clone());
        read
    }

    /// What the pieces blueprint `guid` breaks into, and its mesh (its [`Debris::mesh`]
    /// left 0); none where it has no `DebrisClusterData` that reads.
    fn debris(&mut self, guid: &[u8; 16]) -> Option<(Mesh, Debris)> {
        if let Some(known) = self.debris.get(guid) {
            return known.clone();
        }
        let read = self.read_debris(guid);
        self.debris.insert(*guid, read.clone());
        read
    }

    fn read_debris(&mut self, guid: &[u8; 16]) -> Option<(Mesh, Debris)> {
        let loaded = self.load(guid).ok()??;
        let p = Partition::parse(&loaded.data).ok()?;
        let o = (p.instances.iter().map(|i| p.object(i)))
            .find(|o| p.type_name(o.type_index) == "DebrisClusterData")?;
        let count = match field(&p, o, "CompositePartCount").ok()?? {
            Value::Int(n) => usize::try_from(n).ok()?,
            Value::UInt(n) => usize::try_from(n).ok()?,
            _ => return None,
        };
        // A lamp's two, a fence's handful; more is not something that was read right.
        if count == 0 || count > MAX_PIECES {
            return None;
        }
        let boxes = elements(&p, o, "PartBoundingBoxes").ok()?;
        let mut parts = Vec::with_capacity(count);
        for b in boxes.iter().take(count) {
            let Value::Struct(b) = *b else { return None };
            let bounds = [
                vec3(&p, field(&p, b, "min").ok()?).ok()?,
                vec3(&p, field(&p, b, "max").ok()?).ok()?,
            ];
            parts.push(DebrisPart {
                bounds,
                velocity: [0.0; 3],
                spin: [0.0; 3],
            });
        }
        if parts.len() != count
            || !parts
                .iter()
                .flat_map(|d| d.bounds)
                .flatten()
                .all(|v| v.is_finite())
        {
            return None;
        }
        // The hierarchy's leaves are the parts; its inner nodes hold the rest.
        for e in elements(&p, o, "PartHierarchy").unwrap_or_default() {
            let Value::Struct(e) = e else { continue };
            let int = |name: &str| match field(&p, e, name).ok().flatten() {
                Some(Value::Int(n)) => Some(n),
                Some(Value::UInt(n)) => i64::try_from(n).ok(),
                _ => None,
            };
            if int("NumberOfChildren") != Some(0) {
                continue;
            }
            let Some(part) = int("PartIndex").and_then(|i| usize::try_from(i).ok()) else {
                continue;
            };
            let read = |name: &str| vec3(&p, field(&p, e, name).ok()?).ok();
            if let Some(d) = parts.get_mut(part) {
                d.velocity = read("LinearVelocity").unwrap_or_default();
                d.spin = read("AngularVelocity").unwrap_or_default();
            }
        }
        let push = vec3(&p, field(&p, o, "PushVelocityMul").ok()?).unwrap_or([1.0; 3]);
        let lifetime = float(&p, o, "RuntimeClusterLifetime").unwrap_or(DEBRIS_LIFETIME);
        let r = class_ref(&p, o, "Mesh").ok()?;
        let mesh = self.mesh(&p, r, &mut Walk::default()).ok()??;
        let finite = (push.iter().chain(&[lifetime])).all(|v| v.is_finite())
            && (parts.iter().flat_map(|d| d.velocity.iter().chain(&d.spin))).all(|v| v.is_finite());
        finite.then_some((
            mesh,
            Debris {
                pieces: *guid,
                mesh: 0,
                parts,
                push,
                lifetime: if lifetime > 0.0 {
                    lifetime.min(60.0)
                } else {
                    DEBRIS_LIFETIME
                },
            },
        ))
    }

    /// Places what only the sub world `root`'s connections name: objects of its
    /// layers that the layer's own list leaves out (Palm City's street lamps, whose
    /// colour and intensity the zone's interface routes to them), each once, where
    /// the layer is placed.
    fn connected(&mut self, p: &Partition, root: usize, walk: &mut Walk) -> Result<()> {
        let o = instance_object(p, root)?;
        // The layers the sub world places, and where.
        let mut layers: HashMap<[u8; 16], Transform> = HashMap::new();
        for v in elements(p, o, "Objects")? {
            let Value::Class(Ref::Internal(i)) = v else {
                continue;
            };
            let r = instance_object(p, i)?;
            if p.type_name(r.type_index) != "LayerReferenceObjectData" {
                continue;
            }
            if let Ref::Import(b) = class_ref(p, r, "Blueprint")?
                && let Some(import) = p.imports.get(b)
            {
                let t = transform(p, field(p, r, "BlueprintTransform")?)?;
                layers.insert(import.partition, t);
            }
        }
        // Each connection's ends that are in one of them, by layer, in order, once.
        let mut named: Vec<([u8; 16], Vec<[u8; 16]>)> = Vec::new();
        for list in ["PropertyConnections", "LinkConnections", "EventConnections"] {
            for c in elements(p, o, list).unwrap_or_default() {
                let Value::Struct(c) = c else { continue };
                for end in ["Target", "Source"] {
                    let Ok(Ref::Import(i)) = class_ref(p, c, end) else {
                        continue;
                    };
                    let Some(import) = p.imports.get(i) else {
                        continue;
                    };
                    if !layers.contains_key(&import.partition) {
                        continue;
                    }
                    let at = match named.iter().position(|(l, _)| *l == import.partition) {
                        Some(at) => at,
                        None => {
                            named.push((import.partition, Vec::new()));
                            named.len() - 1
                        }
                    };
                    if !named[at].1.contains(&import.instance) {
                        named[at].1.push(import.instance);
                    }
                }
            }
        }
        for (layer, instances) in named {
            let Some(loaded) = self.load(&layer)? else {
                walk.missing += 1;
                continue;
            };
            let q = Partition::parse(&loaded.data)
                .map_err(|e| crate::Error(format!("{}: {e}", loaded.name)))?;
            // What the layer lists, which the walk has placed already.
            let mut listed = HashSet::new();
            for (i, x) in q.instances.iter().enumerate() {
                let lo = q.object(x);
                if OBJECT_LISTS.contains(&q.type_name(lo.type_index).as_str()) {
                    listed.insert(i);
                    for v in elements(&q, lo, "Objects").unwrap_or_default() {
                        if let Value::Class(Ref::Internal(j)) = v {
                            listed.insert(j);
                        }
                    }
                }
            }
            for guid in instances {
                let Some(i) = q.instances.iter().position(|x| x.guid == Some(guid)) else {
                    walk.missing += 1;
                    continue;
                };
                let ty = q.type_name(q.instances[i].type_index);
                if !listed.contains(&i) && BLUEPRINT_REFERENCES.contains(&ty.as_str()) {
                    self.object(&q, i, layers[&layer], walk, 1)?;
                }
            }
        }
        Ok(())
    }

    /// What the partition `name`'s blueprint (its first instance) places, followed
    /// as a zone's objects are, in the space it is placed in: a race's checkpoints and
    /// their flags, say.
    pub fn prefab(&mut self, name: &str) -> Result<Zone> {
        let Some(asset) = self.store.ebx(name) else {
            bail!("no ebx named {name} in the store");
        };
        let data = self.entries.read(asset.location)?;
        let p = Partition::parse(&data).map_err(|e| crate::Error(format!("{name}: {e}")))?;
        if p.instances.is_empty() {
            bail!("{name}: no instances");
        }
        let mut walk = Walk::default();
        self.blueprint(&p, 0, Transform::IDENTITY, &mut walk, 0)?;
        Ok(walk.into_zone())
    }

    /// Every drivable-surface zone in the store (`drivablesurfaces_zs_<n>`, not its
    /// lighting variants), by number.
    pub fn drivable_zones(&self) -> Vec<String> {
        let mut zones: Vec<(u32, &String)> = self
            .bundles
            .keys()
            .filter_map(|k| Some((k.strip_prefix(DRIVABLE)?.parse().ok()?, k)))
            .collect();
        zones.sort();
        zones.into_iter().map(|(_, k)| k.clone()).collect()
    }

    /// Adds to `zone` the drivable surfaces placed within `margin` metres of its own
    /// placements (in x and z), from every drivable-surface zone; returns how many.
    /// Roads belong to their own grid of zones, not to the art zone they run through.
    pub fn add_drivable_surfaces(&mut self, zone: &mut Zone, margin: f32) -> Result<usize> {
        let Some((lo, hi)) = xz_bounds(zone) else {
            return Ok(0);
        };
        let (lo, hi) = (
            [lo[0] - margin, lo[1] - margin],
            [hi[0] + margin, hi[1] + margin],
        );
        let mut added = 0;
        for name in self.drivable_zones() {
            let other = self.zone(&name)?;
            added += add_within(zone, &other, lo, hi);
        }
        Ok(added)
    }

    /// The zone streamer in the bundle `bundle` whose zones are the bundles
    /// `prefix<name>` (any case), e.g. [`WORLD_ART`] and [`ART_ZONE`]: its
    /// `ZoneStreamerEntityData`'s `BundleNames` and each zone's `Neighbours`.
    pub fn streamer(&mut self, bundle: &str, prefix: &str) -> Result<Streamer> {
        let Some(entry) = self.bundle(bundle) else {
            bail!("no bundle {bundle} in the store");
        };
        for asset in &entry.bundle.ebx {
            let data = self.entries.read(asset.location)?;
            let p = Partition::parse(&data)
                .map_err(|e| crate::Error(format!("{}: {e}", asset.name)))?;
            for i in 0..p.instances.len() {
                let o = instance_object(&p, i)?;
                if p.type_name(o.type_index) != "ZoneStreamerEntityData" {
                    continue;
                }
                let Some(Value::Struct(info)) = field(&p, o, "Info")? else {
                    bail!("{}: a zone streamer without its Info", p.name);
                };
                let path = match field(&p, info, "SubLevelPath")? {
                    Some(Value::String(Some(path))) => path.to_ascii_lowercase(),
                    _ => continue,
                };
                if path != prefix {
                    continue;
                }
                let zones: Vec<String> = elements(&p, info, "BundleNames")?
                    .into_iter()
                    .map(|v| match v {
                        Value::String(Some(n)) => Ok(format!("{prefix}{}", n.to_ascii_lowercase())),
                        other => bail!("{}: a zone named {other:?}", p.name),
                    })
                    .collect::<Result<_>>()?;
                let mut neighbours = Vec::new();
                for v in elements(&p, info, "ZoneInfos")? {
                    let Value::Struct(z) = v else {
                        bail!("{}: a zone info {v:?}", p.name);
                    };
                    let list = elements(&p, z, "Neighbours")?
                        .into_iter()
                        .filter_map(|n| match n {
                            Value::Int(n) => usize::try_from(n).ok(),
                            Value::UInt(n) => usize::try_from(n).ok(),
                            _ => None,
                        })
                        .filter(|&n| n < zones.len())
                        .collect();
                    neighbours.push(list);
                }
                neighbours.truncate(zones.len());
                let outlines = match field(&p, info, "GridResource")? {
                    Some(Value::ResourceRef(id)) => self.outlines(id, neighbours.len()),
                    _ => Vec::new(),
                };
                return Ok(Streamer {
                    zones,
                    neighbours,
                    outlines,
                });
            }
        }
        bail!("{bundle}: no zone streamer of {prefix}<n>")
    }

    /// The zones' outlines in the grid resource `id`, if it reads and has one for each
    /// of the `zones` zones with a neighbour list (the regions have neither); else none.
    fn outlines(&mut self, id: u64, zones: usize) -> Vec<crate::zonegrid::Outline> {
        let Some(at) = self.store.res_by_id(id) else {
            return Vec::new();
        };
        match self
            .entries
            .read(at)
            .and_then(|d| crate::zonegrid::parse(&d))
        {
            Ok(o) if o.len() == zones => o,
            _ => Vec::new(),
        }
    }

    /// Reads the partition `guid`, preferring the home superbundle's copy; `None` if
    /// the store has none.
    fn load(&mut self, guid: &[u8; 16]) -> Result<Option<Loaded>> {
        let Some(asset) = self.locate(guid)? else {
            return Ok(None);
        };
        Ok(Some(Loaded {
            data: self.entries.read(asset.location)?,
            name: asset.name.clone(),
        }))
    }

    /// The copy of the partition `guid` [`Level::load`] reads, if the store has one.
    fn locate(&self, guid: &[u8; 16]) -> Result<Option<&'s crate::sb::Asset>> {
        let copies: Vec<EbxRef> = self.store.partitions(guid)?.collect();
        let pick = copies
            .iter()
            .find(|c| Some(c.superbundle) == self.home)
            .or(copies.first());
        Ok(pick.and_then(|&c| self.store.ebx_at(c)).map(|(_, a)| a))
    }

    /// The root partition of the zone bundle `name`, which has the bundle's name.
    fn root(&self, name: &str) -> Result<&'s crate::sb::Asset> {
        let Some(bundle) = self.bundle(name) else {
            bail!("no bundle {name} in the store");
        };
        let key = bundle_key(name);
        match bundle
            .bundle
            .ebx
            .iter()
            .find(|a| bundle_key(&a.name) == key)
        {
            Some(asset) => Ok(asset),
            None => bail!("bundle {name} has no root partition {key}"),
        }
    }

    /// Reads ahead the root partitions of the zone bundles `names` and every partition
    /// their walks may reach, so that [`Level::zone`] then reads them from memory: in
    /// rounds, each in the packs' order, a round being what the last one links to
    /// ([`links`]). Walked as found, they cost a hard disk a seek each. Returns how
    /// many partitions were read; what fails to read or parse is left for the walk to
    /// report.
    pub fn prefetch(&mut self, names: &[String]) -> usize {
        // A partition is followed when reached as a blueprint, not as a mesh.
        let mut followed: HashMap<[u8; 16], bool> = HashMap::new();
        let mut round: Vec<(Location, bool)> = names
            .iter()
            .filter_map(|n| self.root(n).ok())
            .map(|a| (a.location, true))
            .collect();
        let mut read = 0;
        while !round.is_empty() {
            let fresh: Vec<Location> = round
                .iter()
                .map(|r| r.0)
                .filter(|&l| !self.entries.is_ahead(l))
                .collect();
            read += fresh.len();
            self.entries.prefetch(fresh);
            let mut next = Vec::new();
            for (location, follow) in round {
                if !follow {
                    continue;
                }
                let Ok(data) = self.entries.read(location) else {
                    continue;
                };
                let Ok(p) = Partition::parse(&data) else {
                    continue;
                };
                for (guid, follow) in links(&p) {
                    let was = followed.get(&guid).copied();
                    if was == Some(true) || (was.is_some() && !follow) {
                        continue;
                    }
                    followed.insert(guid, follow);
                    if let Ok(Some(asset)) = self.locate(&guid) {
                        next.push((asset.location, follow));
                    }
                }
            }
            round = next;
        }
        read
    }

    /// Places the objects of the instance `index` of `p` (an object list or an
    /// `ObjectBlueprint`) at `at`.
    fn blueprint(
        &mut self,
        p: &Partition,
        index: usize,
        at: Transform,
        walk: &mut Walk,
        depth: usize,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            walk.skip("(nested too deep)");
            return Ok(());
        }
        let o = instance_object(p, index)?;
        let ty = p.type_name(o.type_index);
        if ty == "ObjectBlueprint" {
            let outer =
                std::mem::replace(&mut walk.interface, Rc::new(crate::lights::interface(p, o)));
            let result = self.reference(p, class_ref(p, o, "Object")?, at, walk, depth);
            walk.interface = outer;
            return result;
        }
        if !OBJECT_LISTS.contains(&ty.as_str()) {
            walk.skip(ty);
            return Ok(());
        }
        for v in elements(p, o, "Objects")? {
            match v {
                Value::Class(r) => self.reference(p, r, at, walk, depth)?,
                other => bail!("{}: an object list holds {other:?}", p.name),
            }
        }
        Ok(())
    }

    /// Places the object `r` refers to, from `p`.
    fn reference(
        &mut self,
        p: &Partition,
        r: Ref,
        at: Transform,
        walk: &mut Walk,
        depth: usize,
    ) -> Result<()> {
        match r {
            Ref::Null => Ok(()),
            Ref::Internal(i) => self.object(p, i, at, walk, depth),
            Ref::Import(i) => {
                let import = p.imports[i];
                let Some(loaded) = self.load(&import.partition)? else {
                    walk.missing += 1;
                    return Ok(());
                };
                let q = Partition::parse(&loaded.data)
                    .map_err(|e| crate::Error(format!("{}: {e}", loaded.name)))?;
                match q
                    .instances
                    .iter()
                    .position(|x| x.guid == Some(import.instance))
                {
                    Some(i) => self.object(&q, i, at, walk, depth),
                    None => {
                        walk.missing += 1;
                        Ok(())
                    }
                }
            }
        }
    }

    /// Places the instance `index` of `p` at `at`, if it is something drawn.
    fn object(
        &mut self,
        p: &Partition,
        index: usize,
        at: Transform,
        walk: &mut Walk,
        depth: usize,
    ) -> Result<()> {
        let o = instance_object(p, index)?;
        let ty = p.type_name(o.type_index);
        match ty.as_str() {
            "StaticModelGroupEntityData" => {
                let group = transform(p, field(p, o, "Transform")?)?.then(&at);
                for member in elements(p, o, "MemberDatas")? {
                    let Value::Struct(m) = member else {
                        bail!("{}: a group member is {member:?}", p.name);
                    };
                    let Some(mesh) = self.mesh(p, class_ref(p, m, "MeshAsset")?, walk)? else {
                        continue;
                    };
                    let blueprint = class_ref(p, m, "MemberType").unwrap_or(Ref::Null);
                    let meets = self.member_meets(p, blueprint)?;
                    let transforms = elements(p, m, "InstanceTransforms")?;
                    let count = field(p, m, "InstanceCount")?;
                    if count != Some(Value::UInt(transforms.len() as u64)) {
                        bail!(
                            "{}: a group member of {} instances has {} transforms",
                            p.name,
                            count.map_or("?".into(), |c| format!("{c:?}")),
                            transforms.len()
                        );
                    }
                    for t in transforms {
                        let t = transform(p, Some(t))?.then(&group);
                        walk.placed.push((mesh.clone(), t, meets));
                    }
                }
            }
            "StaticModelEntityData" => {
                let t = transform(p, field(p, o, "Transform")?)?.then(&at);
                if let Some(mesh) = self.mesh(p, class_ref(p, o, "Mesh")?, walk)? {
                    let meets = self.meets_heard(p);
                    walk.placed.push((mesh, t, meets));
                }
                // A light that can't be read is left out, never the zone.
                match crate::lights::of_model(p, o, &t, &walk.interface) {
                    Ok(lights) => walk.lights.extend(lights),
                    Err(_) => walk.skip("(light unread)"),
                }
            }
            _ if crate::lights::KINDS.contains(&ty.as_str()) => {
                match crate::lights::light(p, o, None, &at) {
                    Ok(Some(l)) => walk.lights.push(l),
                    Ok(None) => {}
                    Err(_) => walk.skip(ty),
                }
            }
            _ if BLUEPRINT_REFERENCES.contains(&ty.as_str()) => {
                let t = transform(p, field(p, o, "BlueprintTransform")?)?.then(&at);
                let r = class_ref(p, o, "Blueprint")?;
                self.placed_blueprint(p, r, t, walk, depth + 1)?;
            }
            _ if OBJECT_LISTS.contains(&ty.as_str()) || ty == "ObjectBlueprint" => {
                self.blueprint(p, index, at, walk, depth + 1)?;
            }
            // Bundles, which `sub_levels` follows.
            _ if SUB_LEVEL_LINKS.contains(&ty.as_str()) => {}
            _ => walk.skip(ty),
        }
        Ok(())
    }

    /// Places the blueprint `r` (from `p`) at `at`. An imported blueprint is walked
    /// once, in its own space, and its placements reused wherever it is placed.
    fn placed_blueprint(
        &mut self,
        p: &Partition,
        r: Ref,
        at: Transform,
        walk: &mut Walk,
        depth: usize,
    ) -> Result<()> {
        let import = match r {
            Ref::Null => return Ok(()),
            Ref::Internal(i) => return self.blueprint(p, i, at, walk, depth),
            Ref::Import(i) => p.imports[i],
        };
        let key = (import.partition, import.instance);
        if !self.blueprints.contains_key(&key) {
            if !self.open.insert(key) {
                walk.skip("(blueprint cycle)");
                return Ok(());
            }
            let mut inner = Walk::default();
            let result = self.walk_import(key, &mut inner, depth);
            self.open.remove(&key);
            result?;
            self.blueprints.insert(key, Rc::new(inner));
        }
        // Skips and misses count once per placement of the blueprint, like its meshes.
        let inner = Rc::clone(&self.blueprints[&key]);
        for (mesh, t, meets) in &inner.placed {
            walk.placed.push((mesh.clone(), t.then(&at), *meets));
        }
        walk.lights.extend(inner.lights.iter().map(|l| l.then(&at)));
        for (what, n) in &inner.skipped {
            *walk.skipped.entry(what.clone()).or_default() += n;
        }
        walk.missing += inner.missing;
        Ok(())
    }

    fn walk_import(
        &mut self,
        (partition, instance): ([u8; 16], [u8; 16]),
        walk: &mut Walk,
        depth: usize,
    ) -> Result<()> {
        let Some(loaded) = self.load(&partition)? else {
            walk.missing += 1;
            return Ok(());
        };
        let q = Partition::parse(&loaded.data)
            .map_err(|e| crate::Error(format!("{}: {e}", loaded.name)))?;
        match q.instances.iter().position(|x| x.guid == Some(instance)) {
            Some(i) => self.blueprint(&q, i, Transform::IDENTITY, walk, depth),
            None => {
                walk.missing += 1;
                Ok(())
            }
        }
    }

    /// What [`meets`] says of the blueprint whose entity `r` (from `p`) is a group member's;
    /// one the store lacks stops a car.
    fn member_meets(&mut self, p: &Partition, r: Ref) -> Result<Meets> {
        let partition = match r {
            Ref::Null => return Ok(Meets::Stops),
            Ref::Internal(_) => return Ok(self.meets_heard(p)),
            Ref::Import(i) => p.imports[i].partition,
        };
        if let Some(&known) = self.meets.get(&partition) {
            return Ok(known);
        }
        let is = match self.load(&partition)? {
            Some(loaded) => match Partition::parse(&loaded.data) {
                Ok(q) => self.meets_heard(&q),
                Err(_) => Meets::Stops,
            },
            None => Meets::Stops,
        };
        self.meets.insert(partition, is);
        Ok(is)
    }

    /// [`meets`] of the blueprint partition `p`, with its [`Crash`] where it breaks.
    fn meets_heard(&mut self, p: &Partition) -> Meets {
        match meets(p) {
            Meets::Breaks(_) => Meets::Breaks(self.crash(p)),
            other => other,
        }
    }

    /// What is heard when the breaking blueprint `p` breaks: the recording a sound in its
    /// broken health states' `Objects` plays (a tree's), or else the one its broken
    /// pieces' (`…_dc`) collision sound map names (a lamp's). Nothing where neither reads.
    fn crash(&mut self, p: &Partition) -> Crash {
        if let Some(&known) = self.crashes.get(p.name) {
            return known;
        }
        let internal = |v: &Value| match v {
            Value::Class(Ref::Internal(i)) => p.instances.get(*i).map(|x| p.object(x)),
            _ => None,
        };
        let import = |o: Object, name: &str| match class_ref(p, o, name) {
            Ok(Ref::Import(i)) => p.imports.get(i).map(|i| i.partition),
            _ => None,
        };
        let (mut sounds, mut pieces, mut effects) = (Vec::new(), Vec::new(), Vec::new());
        for index in 0..p.instances.len() {
            let Ok(part) = instance_object(p, index) else {
                continue;
            };
            if p.type_name(part.type_index) != "PartComponentData" {
                continue;
            }
            let states = elements(p, part, "HealthStates").unwrap_or_default();
            for state in states.iter().skip(1).filter_map(internal) {
                let objects = elements(p, state, "Objects").unwrap_or_default();
                for o in objects.iter().filter_map(internal) {
                    match p.type_name(o.type_index).as_str() {
                        "SoundEffectEntityData" => sounds.extend(import(o, "Sound")),
                        "ObjectReferenceObjectData" => pieces.extend(import(o, "Blueprint")),
                        "EffectReferenceObjectData" => {
                            let at = transform(p, field(p, o, "BlueprintTransform").ok().flatten())
                                .map_or([0.0; 3], |t| t.trans);
                            effects.extend(import(o, "Blueprint").map(|g| (g, at)));
                        }
                        _ => {}
                    }
                }
            }
        }
        let sound = (sounds.iter().find_map(|c| self.patch_wave(c)))
            .or_else(|| pieces.iter().find_map(|d| self.pieces_wave(d)));
        let (effect, at) = effects.first().copied().unzip();
        let cm = |v: f32| (v * 100.0).round().clamp(-30_000.0, 30_000.0) as i16;
        let crash = Crash {
            sound,
            pieces: pieces.first().copied(),
            effect,
            effect_at: at
                .filter(|a| a.iter().all(|v| v.is_finite()))
                .map_or([0; 3], |a| a.map(cm)),
        };
        self.crashes.insert(p.name.to_string(), crash);
        crash
    }

    /// The partition `guid` parsed, if the store has it and it reads.
    fn with<T>(&mut self, guid: &[u8; 16], f: impl FnOnce(&Partition) -> Option<T>) -> Option<T> {
        let loaded = self.load(guid).ok()??;
        f(&Partition::parse(&loaded.data).ok()?)
    }

    /// The wave asset the sound patch configuration `guid` plays: its first
    /// `ReferencedData`'s `SoundData`.
    fn patch_wave(&mut self, guid: &[u8; 16]) -> Option<[u8; 16]> {
        self.with(guid, |q| {
            let o = q.object(q.instances.first()?);
            let first = elements(q, o, "ReferencedData").ok()?.into_iter().next()?;
            let Value::Struct(r) = first else {
                return None;
            };
            match class_ref(q, r, "SoundData").ok()? {
                Ref::Import(i) => Some(q.imports.get(i)?.partition),
                _ => None,
            }
        })
    }

    /// The wave asset a broken pieces' blueprint `guid` plays as it lands: its
    /// `RaceCollisionSoundEffectSpawnComponentData`'s `CollisionSoundMap`, followed up
    /// its `Parent`s to the first that names a `CollisionSound` patch.
    fn pieces_wave(&mut self, guid: &[u8; 16]) -> Option<[u8; 16]> {
        let import = |q: &Partition, o: Object, name: &str| match class_ref(q, o, name) {
            Ok(Ref::Import(i)) => q.imports.get(i).map(|i| i.partition),
            _ => None,
        };
        let mut map = self.with(guid, |q| {
            let spawn = (q.instances.iter().map(|i| q.object(i))).find(|o| {
                q.type_name(o.type_index) == "RaceCollisionSoundEffectSpawnComponentData"
            })?;
            import(q, spawn, "CollisionSoundMap")
        })?;
        // A map's parents are a few deep; this only stops a cycle.
        for _ in 0..MAX_DEPTH {
            let (patch, parent) = self.with(&map, |q| {
                let o = q.object(q.instances.first()?);
                Some((import(q, o, "CollisionSound"), import(q, o, "Parent")))
            })?;
            if let Some(patch) = patch {
                return self.patch_wave(&patch);
            }
            map = parent?;
        }
        None
    }

    /// The mesh `r` (from `p`) refers to; `None`, counted as missing, if the store
    /// lacks it.
    fn mesh(&mut self, p: &Partition, r: Ref, walk: &mut Walk) -> Result<Option<Mesh>> {
        let (partition, instance) = match r {
            Ref::Null => return Ok(None),
            Ref::Internal(i) => {
                let ty = p.type_name(p.instances[i].type_index);
                return Ok(Some(Mesh {
                    name: p.name.to_owned(),
                    kind: ty,
                    partition: p.header.guid,
                }));
            }
            Ref::Import(i) => (p.imports[i].partition, p.imports[i].instance),
        };
        if !self.meshes.contains_key(&(partition, instance)) {
            let mesh = match self.load(&partition)? {
                Some(loaded) => {
                    let q = Partition::parse(&loaded.data)
                        .map_err(|e| crate::Error(format!("{}: {e}", loaded.name)))?;
                    q.instances
                        .iter()
                        .find(|x| x.guid == Some(instance))
                        .map(|x| Mesh {
                            name: loaded.name.clone(),
                            kind: q.type_name(x.type_index),
                            partition,
                        })
                }
                None => None,
            };
            self.meshes.insert((partition, instance), mesh);
        }
        let mesh = self.meshes[&(partition, instance)].clone();
        if mesh.is_none() {
            walk.missing += 1;
        }
        Ok(mesh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use crate::ebx::tests::{Builder, F, V};
    use crate::frames::FrameEncoder;
    use crate::install::{BundleEntry, Layer, Superbundle};
    use crate::sb::{Asset, Bundle};
    use crate::store::{INDEX, Index, encode, pack_name, reindex};
    use crate::{CasRef, Location};

    const ROOT: &str = "levels/mainlevel/mainlevel";
    const HOME: &str = "Win32/levels/mainlevel/mainlevel";

    /// Every type the walk reads, declared the way Heat's partitions do.
    fn types() -> Builder {
        let lt = F::Struct("LinearTransform");
        let placed = [("BlueprintTransform", lt), ("Blueprint", F::Ref)];
        let objects = [("Objects", F::Array("DataContainer[]"))];
        Builder::default()
            .ty(
                "Vec3",
                false,
                &[("x", F::F32), ("y", F::F32), ("z", F::F32)],
            )
            .ty(
                "LinearTransform",
                false,
                &[
                    ("right", F::Struct("Vec3")),
                    ("up", F::Struct("Vec3")),
                    ("forward", F::Struct("Vec3")),
                    ("trans", F::Struct("Vec3")),
                ],
            )
            .array("DataContainer[]", F::Ref)
            .array("LinearTransform[]", lt)
            .ty(
                "StaticModelGroupMemberData",
                false,
                &[
                    ("MeshAsset", F::Ref),
                    ("InstanceTransforms", F::Array("LinearTransform[]")),
                    ("InstanceCount", F::U32),
                ],
            )
            .array(
                "StaticModelGroupMemberData[]",
                F::Struct("StaticModelGroupMemberData"),
            )
            .ty("SubWorldData", true, &objects)
            .ty("LayerData", true, &objects)
            .ty("SpatialPrefabBlueprint", true, &objects)
            .ty("LayerReferenceObjectData", true, &placed)
            .ty("ObjectReferenceObjectData", true, &placed)
            .ty("ObjectBlueprint", true, &[("Object", F::Ref)])
            .ty(
                "StaticModelEntityData",
                true,
                &[("Transform", lt), ("Mesh", F::Ref)],
            )
            .ty(
                "StaticModelGroupEntityData",
                true,
                &[
                    ("Transform", lt),
                    ("MemberDatas", F::Array("StaticModelGroupMemberData[]")),
                ],
            )
            .ty("RigidMeshAsset", true, &[("Name", F::Str)])
            .ty("PbrSpotLightEntityData", true, &[])
            .ty("ZoneStreamerSubWorldRod", true, &[("BundleName", F::Str)])
    }

    fn v3(v: [f32; 3]) -> V {
        V::Struct(v.map(V::F32).to_vec())
    }

    fn lt(t: Transform) -> V {
        V::Struct(vec![v3(t.right), v3(t.up), v3(t.forward), v3(t.trans)])
    }

    fn at(x: f32, y: f32, z: f32) -> Transform {
        Transform {
            trans: [x, y, z],
            ..Transform::IDENTITY
        }
    }

    /// A quarter turn about up (+y), then a move to (x, y, z).
    fn turned(x: f32, y: f32, z: f32) -> Transform {
        Transform {
            right: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            trans: [x, y, z],
        }
    }

    fn import(i: u32) -> V {
        V::Ref(0x8000_0000 | i)
    }

    fn objects(refs: &[u32]) -> Vec<V> {
        vec![V::Array(refs.iter().map(|&r| V::Ref(r)).collect())]
    }

    /// A bundle's partitions: name and bytes.
    type Partitions<'a> = Vec<(&'a str, Vec<u8>)>;

    /// A store in a fresh temporary folder (`name` keeps tests apart) with one
    /// superbundle, the level's, holding `bundles` of (name, partitions), GUIDs listed.
    fn store(name: &str, bundles: &[(&str, Partitions)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nfsh-level-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut encoder = FrameEncoder::new(None).unwrap();
        let mut pack = Vec::new();
        let mut entries = Vec::new();
        for (bundle, partitions) in bundles {
            let mut ebx = Vec::new();
            for (name, data) in partitions {
                let frame = encoder.encode(data, true).unwrap();
                let location = Location {
                    cas: CasRef {
                        patch: false,
                        package: 0,
                        cas: 0,
                    },
                    offset: pack.len() as u32,
                    size: frame.len() as u32,
                };
                pack.extend(frame);
                ebx.push(Asset {
                    name: name.to_string(),
                    sha1: [0; 20],
                    original_size: data.len() as u32,
                    location,
                });
            }
            entries.push(BundleEntry {
                name: bundle.to_string(),
                layer: Layer::Data,
                bundle: Bundle {
                    ebx,
                    res: Vec::new(),
                    chunks: Vec::new(),
                    meta: Vec::new(),
                },
            });
        }
        std::fs::write(dir.join(pack_name(0)), &pack).unwrap();
        let index = Index {
            packs: vec![pack.len() as u64],
            dictionary: Vec::new(),
            superbundles: vec![Superbundle {
                name: HOME.into(),
                bundles: entries,
                chunks: Vec::new(),
            }],
            partitions: Vec::new(),
            parts: Vec::new(),
            frames: Vec::new(),
        };
        std::fs::write(dir.join(INDEX), encode(&index)).unwrap();
        reindex(&dir).unwrap();
        dir
    }

    fn mesh(name: &str, guid: u8) -> (&str, Vec<u8>) {
        let data = types()
            .instance("RigidMeshAsset", [guid + 1; 16], vec![V::Str("mesh")])
            .build(name, [guid; 16]);
        (name, data)
    }

    #[test]
    fn transforms_compose_child_into_parent() {
        let child = turned(1.0, 2.0, 3.0);
        let parent = turned(10.0, 0.0, 0.0);
        let both = child.then(&parent);
        // Two quarter turns: right goes to -x, forward to -z.
        assert_eq!(both.right, [-1.0, 0.0, 0.0]);
        assert_eq!(both.forward, [0.0, 0.0, -1.0]);
        // (1, 2, 3) turned: x·right + y·up + z·forward = (3, 2, -1), then moved.
        assert_eq!(both.trans, [13.0, 2.0, -1.0]);
        assert_eq!(child.then(&Transform::IDENTITY), child);
        assert_eq!(Transform::IDENTITY.then(&parent), parent);
    }

    #[test]
    fn bundle_names_compare_without_case_or_platform() {
        assert_eq!(
            bundle_key("Win32/Levels/MainLevel/WorldArt"),
            "levels/mainlevel/worldart"
        );
        assert_eq!(
            bundle_key("levels/mainlevel/worldart"),
            "levels/mainlevel/worldart"
        );
    }

    /// A zone with a layer placing one blueprint twice (turned, and moved), a mesh
    /// group of two instances, a light, a rod, and two references the store can't
    /// resolve.
    #[test]
    fn a_zone_places_its_groups_and_blueprints_in_world_space() {
        let dir = zone_store("zone");
        let store = Store::open(&dir).unwrap();
        let mut level = Level::new(&store, HOME).unwrap();
        assert_zone_1(&level.zone("Levels/Test/Zone_1").unwrap());
        assert!(level.zone("levels/test/zone_2").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Read ahead, a zone's walk reads nothing more: it gives the same zone with the
    /// packs emptied.
    #[test]
    fn a_prefetched_zone_is_walked_from_memory() {
        let dir = zone_store("prefetch");
        let store = Store::open(&dir).unwrap();
        let mut level = Level::new(&store, HOME).unwrap();
        // The zone, its layer, the barrel and both meshes; not the missing partition,
        // and the barrel once although the layer imports it twice.
        let names = [
            "levels/test/zone_1".to_owned(),
            "levels/test/nowhere".to_owned(),
        ];
        assert_eq!(level.prefetch(&names), 5);
        std::fs::File::options()
            .write(true)
            .open(dir.join(pack_name(0)))
            .unwrap()
            .set_len(0)
            .unwrap();
        assert_zone_1(&level.zone("levels/test/zone_1").unwrap());
        // Read again, nothing new.
        assert_eq!(level.prefetch(&names), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A zone bundle `levels/test/zone_1` whose layer places a blueprint (a barrel)
    /// twice and a group of two instances; see [`assert_zone_1`].
    fn zone_store(name: &str) -> PathBuf {
        let zone = types()
            .import([0x20; 16], [0x21; 16])
            .import([0x40; 16], [0x41; 16])
            .instance("SubWorldData", [0x11; 16], objects(&[2, 3, 4, 5]))
            .instance(
                "LayerReferenceObjectData",
                [0x12; 16],
                vec![lt(at(0.0, 10.0, 0.0)), import(0)],
            )
            .instance(
                "StaticModelGroupEntityData",
                [0x13; 16],
                vec![
                    lt(at(1000.0, 0.0, 0.0)),
                    V::Array(vec![V::Struct(vec![
                        import(1),
                        V::Array(vec![lt(at(1.0, 0.0, 0.0)), lt(at(2.0, 0.0, 0.0))]),
                        V::U32(2),
                    ])]),
                ],
            )
            .instance("PbrSpotLightEntityData", [0x14; 16], vec![])
            .instance(
                "ZoneStreamerSubWorldRod",
                [0x15; 16],
                vec![V::Str("levels/test/zone_1_midday")],
            )
            .build("levels/test/zone_1", [0x10; 16]);
        let layer = types()
            .import([0x30; 16], [0x31; 16])
            .import([0x99; 16], [0x99; 16]) // no such partition
            .import([0x30; 16], [0x77; 16]) // no such instance in it
            .instance("LayerData", [0x21; 16], objects(&[2, 3, 4, 5]))
            .instance(
                "ObjectReferenceObjectData",
                [0x22; 16],
                vec![lt(turned(5.0, 0.0, 0.0)), import(0)],
            )
            .instance(
                "ObjectReferenceObjectData",
                [0x23; 16],
                vec![lt(at(0.0, 0.0, 7.0)), import(0)],
            )
            .instance(
                "ObjectReferenceObjectData",
                [0x24; 16],
                vec![lt(Transform::IDENTITY), import(1)],
            )
            .instance(
                "ObjectReferenceObjectData",
                [0x25; 16],
                vec![lt(Transform::IDENTITY), import(2)],
            )
            .build("levels/test/zone_1_layer", [0x20; 16]);
        let barrel = types()
            .import([0x50; 16], [0x51; 16])
            .instance("ObjectBlueprint", [0x31; 16], vec![V::Ref(2)])
            .instance(
                "StaticModelEntityData",
                [0x32; 16],
                vec![lt(at(0.0, 1.0, 0.0)), import(0)],
            )
            .build("props/barrel", [0x30; 16]);
        store(
            name,
            &[
                (
                    "win32/levels/test/zone_1",
                    vec![
                        ("levels/test/zone_1", zone),
                        ("levels/test/zone_1_layer", layer),
                    ],
                ),
                (
                    "win32/props",
                    vec![
                        ("props/barrel", barrel),
                        mesh("meshes/a", 0x40),
                        mesh("meshes/b", 0x50),
                    ],
                ),
            ],
        )
    }

    fn assert_zone_1(zone: &Zone) {
        let names: Vec<&str> = zone.meshes.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["meshes/b", "meshes/a"]);
        assert!(zone.meshes.iter().all(|m| m.kind == "RigidMeshAsset"));
        let placed: Vec<(usize, Transform)> = zone
            .placements
            .iter()
            .map(|p| (p.mesh, p.transform))
            .collect();
        assert_eq!(
            placed,
            [
                // The barrel's mesh, 1 up in the blueprint, under each reference
                // and the layer's 10 up.
                (0, turned(5.0, 11.0, 0.0)),
                (0, at(0.0, 11.0, 7.0)),
                (1, at(1001.0, 0.0, 0.0)),
                (1, at(1002.0, 0.0, 0.0)),
            ]
        );
        assert_eq!(zone.missing, 2);
        // The rod is a bundle, followed by sub_levels, so not listed.
        assert_eq!(
            zone.skipped,
            BTreeMap::from([("PbrSpotLightEntityData".to_owned(), 1)])
        );
    }

    /// A street lamp's part stands, then lies broken; a planter's has one state for good.
    #[test]
    fn a_car_goes_through_what_has_a_state_to_break_to() {
        let blueprint = |states: &[u32]| {
            let states = V::Array(states.iter().map(|&r| V::Ref(r)).collect());
            types()
                .ty(
                    "PartComponentData",
                    true,
                    &[("HealthStates", F::Array("DataContainer[]"))],
                )
                .ty("HealthStateData", true, &[("Health", F::F32)])
                .instance("PartComponentData", [1; 16], vec![states])
                .instance("HealthStateData", [2; 16], vec![V::F32(100.0)])
                .instance("HealthStateData", [3; 16], vec![V::F32(99.8)])
                .build("props/lamp", [0x60; 16])
        };
        for (states, want) in [
            (&[2, 3][..], Meets::Breaks(Crash::default())),
            (&[2], Meets::Stops),
            (&[], Meets::Stops),
        ] {
            let data = blueprint(states);
            assert_eq!(meets(&Partition::parse(&data).unwrap()), want, "{states:?}");
        }
    }

    /// A row of grass is an object with no rigid body, a barrier one with a body; what
    /// holds neither isn't known to be either, and stops a car.
    #[test]
    fn a_car_goes_through_an_object_without_a_body() {
        let partition = |of: &[&'static str]| {
            let mut t = types().ty("RigidBodyData", true, &[("Flags", F::U32)]).ty(
                "HealthStateData",
                true,
                &[("Flags", F::U32)],
            );
            for (k, ty) in of.iter().enumerate() {
                let value = match *ty {
                    "ObjectBlueprint" => V::Ref(0),
                    _ => V::U32(0),
                };
                t = t.instance(ty, [k as u8 + 1; 16], vec![value]);
            }
            t.build("props/row", [0x61; 16])
        };
        for (of, want) in [
            (&["ObjectBlueprint", "HealthStateData"][..], Meets::Through),
            (&["ObjectBlueprint", "RigidBodyData"], Meets::Stops),
            (&["HealthStateData"], Meets::Stops),
        ] {
            let data = partition(of);
            assert_eq!(meets(&Partition::parse(&data).unwrap()), want, "{of:?}");
        }
    }

    /// A prefab that places itself, and an object list that lists itself: each is cut
    /// off and reported, never followed forever.
    #[test]
    fn drivable_surfaces_near_a_zone_are_added_once_per_mesh() {
        let mesh = |n: u8| Mesh {
            name: format!("m{n}"),
            kind: "RigidMeshAsset".into(),
            partition: [n; 16],
        };
        let at = |mesh, x, z| Placement {
            mesh,
            transform: Transform {
                trans: [x, 5.0, z],
                ..Transform::IDENTITY
            },
            meets: Meets::Stops,
        };
        let mut zone = Zone {
            meshes: vec![mesh(1)],
            placements: vec![at(0, 0.0, 0.0), at(0, 100.0, 50.0)],
            ..Zone::default()
        };
        let roads = Zone {
            meshes: vec![mesh(2), mesh(1), mesh(3)],
            placements: vec![
                at(0, -10.0, 0.0),
                at(1, 50.0, 60.0),
                at(2, 300.0, 0.0),
                at(0, 110.0, -10.0),
            ],
            ..Zone::default()
        };
        let (lo, hi) = xz_bounds(&zone).unwrap();
        assert_eq!((lo, hi), ([0.0, 0.0], [100.0, 50.0]));
        // Within 20 m: the first, second and fourth; the third is 200 m out.
        let added = add_within(&mut zone, &roads, [-20.0, -20.0], [120.0, 70.0]);
        assert_eq!(added, 3);
        let names: Vec<&str> = zone.meshes.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["m1", "m2"]);
        let placed: Vec<(usize, [f32; 3])> = zone
            .placements
            .iter()
            .map(|p| (p.mesh, p.transform.trans))
            .collect();
        assert_eq!(
            placed,
            [
                (0, [0.0, 5.0, 0.0]),
                (0, [100.0, 5.0, 50.0]),
                (1, [-10.0, 5.0, 0.0]),
                (0, [50.0, 5.0, 60.0]),
                (1, [110.0, 5.0, -10.0]),
            ]
        );
        assert_eq!(xz_bounds(&Zone::default()), None);
    }

    #[test]
    fn cycles_are_cut_off() {
        let zone = types()
            .import([0x70; 16], [0x71; 16])
            .instance("SubWorldData", [0x61; 16], objects(&[2]))
            .instance(
                "ObjectReferenceObjectData",
                [0x62; 16],
                vec![lt(Transform::IDENTITY), import(0)],
            )
            .build("levels/test/loop", [0x60; 16]);
        let prefab = types()
            .import([0x70; 16], [0x71; 16])
            .instance("SpatialPrefabBlueprint", [0x71; 16], objects(&[2]))
            .instance(
                "ObjectReferenceObjectData",
                [0x72; 16],
                vec![lt(Transform::IDENTITY), import(0)],
            )
            .build("props/loop", [0x70; 16]);
        let itself = types()
            .instance("SubWorldData", [0x91; 16], objects(&[1]))
            .build("levels/test/itself", [0x90; 16]);
        let dir = store(
            "cycle",
            &[
                (
                    "win32/levels/test/loop",
                    vec![("levels/test/loop", zone), ("props/loop", prefab)],
                ),
                (
                    "win32/levels/test/itself",
                    vec![("levels/test/itself", itself)],
                ),
            ],
        );
        let store = Store::open(&dir).unwrap();
        let mut level = Level::new(&store, HOME).unwrap();
        let mut skipped = |name| {
            let zone = level.zone(name).unwrap();
            assert!(zone.placements.is_empty());
            zone.skipped.into_iter().collect::<Vec<_>>()
        };
        assert_eq!(
            skipped("levels/test/loop"),
            [("(blueprint cycle)".to_owned(), 1)]
        );
        assert_eq!(
            skipped("levels/test/itself"),
            [("(nested too deep)".to_owned(), 1)]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sub_levels_follow_bundle_names_breadth_first() {
        let rod = |name| V::Str(name);
        let root = types()
            .instance("SubWorldData", [1; 16], objects(&[]))
            .instance(
                "ZoneStreamerSubWorldRod",
                [2; 16],
                vec![rod("Levels/Test/Zone_1")],
            )
            .instance(
                "ZoneStreamerSubWorldRod",
                [3; 16],
                vec![rod("levels/test/gone")],
            )
            .build("levels/test/root", [0x80; 16]);
        let zone = types()
            .instance(
                "ZoneStreamerSubWorldRod",
                [4; 16],
                vec![rod("levels/test/zone_1_midday")],
            )
            .instance(
                "ZoneStreamerSubWorldRod",
                [5; 16],
                vec![rod("levels/test/root")],
            )
            .build("levels/test/zone_1", [0x81; 16]);
        let dir = store(
            "sub",
            &[
                ("Win32/Levels/Test/Root", vec![("levels/test/root", root)]),
                (
                    "win32/levels/test/zone_1",
                    vec![("levels/test/zone_1", zone)],
                ),
            ],
        );
        let store = Store::open(&dir).unwrap();
        let mut level = Level::new(&store, HOME).unwrap();
        let all = level.sub_levels("levels/test/root").unwrap();
        let got: Vec<(&str, usize, &str, bool)> = all
            .iter()
            .map(|s| (s.name.as_str(), s.depth, s.from.as_str(), s.found))
            .collect();
        assert_eq!(
            got,
            [
                ("levels/test/root", 0, "", true),
                ("levels/test/zone_1", 1, "levels/test/root", true),
                ("levels/test/gone", 1, "levels/test/root", false),
                ("levels/test/zone_1_midday", 2, "levels/test/zone_1", false),
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Walks Palm City in the store `NFSH_STORE` points at (local-ci sets it on the
    /// Windows side): every zone the level links to, and everything each one places.
    #[test]
    fn walks_every_zone_of_palm_city() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(Path::new(&dir)).unwrap();
        let mut level = Level::new(&store, HOME).unwrap();
        let all = level.sub_levels(ROOT).unwrap();
        let zones: Vec<&SubLevel> = all
            .iter()
            .filter(|s| {
                s.name
                    .strip_prefix("levels/mainlevel/worldart_zs_")
                    .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
            })
            .collect();
        let (mut placements, mut meshes, mut missing) = (0, 0, 0);
        // What a car goes through, and the meshes of them and of the rest.
        let (mut yielding, mut breaking) = (0, 0);
        // The breaking ones heard, and the recordings they play.
        let (mut heard, mut sounds) = (0, BTreeSet::new());
        let mut named = [BTreeSet::new(), BTreeSet::new()];
        // Those that break into pieces read, the pieces held, and the pieces blueprints.
        let (mut in_pieces, mut held, mut debris) = (0, 0, BTreeSet::new());
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
        for z in &zones {
            let zone = level.zone(&z.name).unwrap();
            // The meshes placed standing, as before pieces were held.
            let standing: BTreeSet<usize> = (zone.placements.iter())
                .filter(|q| !matches!(q.meets, Meets::Piece { .. }))
                .map(|q| q.mesh)
                .collect();
            meshes += standing.len();
            missing += zone.missing;
            for d in &zone.debris {
                debris.insert(d.pieces);
                assert!(!d.parts.is_empty());
                assert!(
                    zone.meshes[d.mesh].name.contains("_dc"),
                    "{}",
                    zone.meshes[d.mesh].name
                );
            }
            for q in &zone.placements {
                if matches!(q.meets, Meets::Piece { .. }) {
                    held += 1;
                    continue;
                }
                placements += 1;
                if let Meets::Breaks(Crash {
                    pieces: Some(g), ..
                }) = q.meets
                    && zone.debris.iter().any(|d| d.pieces == g)
                {
                    in_pieces += 1;
                }
                let soft = q.meets != Meets::Stops;
                yielding += usize::from(soft);
                breaking += usize::from(matches!(q.meets, Meets::Breaks(_)));
                if let Meets::Breaks(Crash { sound: Some(s), .. }) = q.meets {
                    heard += 1;
                    sounds.insert(s);
                }
                let name = &zone.meshes[q.mesh].name;
                let file = name.rsplit('/').next().unwrap_or(name);
                named[usize::from(soft)].insert(file.to_owned());
            }
            for &m in &standing {
                *kinds.entry(zone.meshes[m].kind.clone()).or_default() += 1;
            }
            for (what, n) in zone.skipped {
                *skipped.entry(what).or_default() += n;
            }
        }
        eprintln!("{placements} placements of {meshes} meshes, {missing} missing");
        eprintln!("meshes {kinds:?}");
        eprintln!("not followed {skipped:?}");
        let names: BTreeSet<&str> = sounds
            .iter()
            .filter_map(|g| store.partition_name(g))
            .collect();
        eprintln!(
            "{breaking} break, {heard} heard, {} recordings: {names:?}",
            sounds.len()
        );
        eprintln!(
            "{in_pieces} break into pieces, {} pieces blueprints, {held} pieces held",
            debris.len()
        );
        assert_eq!(all.iter().filter(|s| s.found).count(), 2034);
        assert!(all.iter().all(|s| s.found));
        assert_eq!(zones.len(), 232);
        assert_eq!(missing, 0);
        // Counted on the whole install, 2026-10-31 (meshes once per zone); with what
        // only the zones' connections name (the street lamps and more), 2026-12-05.
        assert_eq!(placements, 275_550);
        assert_eq!(meshes, 28_902);
        // Three of four: 188,236 break or are on the debris layer (2026-12-11: breakables,
        // fences, bushes), and 23,030 have no body (2026-12-28).
        assert_eq!(yielding, 211_266);
        // Heard when they break (2026-12-12): by their broken state's sound or their pieces'.
        assert_eq!((heard, sounds.len()), (118_590, 78));
        // The rest meet only debris.
        assert_eq!(breaking, 173_948);
        // In pieces (2026-12-13): all but those whose pieces name no DebrisClusterData,
        // each pieces blueprint's parts held PIECES_HELD times in each zone that has it.
        assert_eq!((in_pieces, debris.len(), held), (169_827, 766, 131_160));
        let [solid, soft] = named;
        let breakable = solid.iter().filter(|n| n.contains("_brk_"));
        assert_eq!(
            breakable.collect::<Vec<_>>(),
            ["prop_brk_chainlink_gate_pillar_01_mesh"]
        );
        assert!(soft.contains("bush_hedgesmall_250cmx100cm_mesh"));
        // Never a barrier but the parts Heat gives no body (nor a `.physics` partition).
        let barriers = soft.iter().filter(|n| n.starts_with("barr_"));
        let mut bodiless = vec!["barr_concrete_retainer_beam_mesh".to_owned()];
        bodiless.extend((1..=7).map(|n| format!("barr_speedway_fence_section_0{n}_mesh")));
        assert!(barriers.eq(&bodiless), "{soft:?}");
        let kinds: Vec<(&str, usize)> = kinds.iter().map(|(k, &n)| (k.as_str(), n)).collect();
        assert_eq!(
            kinds,
            [("CompositeMeshAsset", 7439), ("RigidMeshAsset", 21_463)]
        );
    }

    /// A sub world whose connections name two of its layer's objects: the one the
    /// layer lists is placed once, the one it leaves out is placed too, where the
    /// layer is placed, and a connection to the sub world itself places nothing.
    #[test]
    fn objects_only_connections_name_are_placed_once() {
        let connections = [
            ("Objects", F::Array("DataContainer[]")),
            ("PropertyConnections", F::Array("PropertyConnection[]")),
        ];
        // SubWorldData is declared again with its connections; the first declaration
        // of a name is the one used, so this builder declares it first.
        let root_types = Builder::default()
            .ty("SubWorldData", true, &connections)
            .array("DataContainer[]", F::Ref);
        let mut b = root_types;
        for (name, class, fields) in [
            (
                "Vec3",
                false,
                vec![("x", F::F32), ("y", F::F32), ("z", F::F32)],
            ),
            (
                "LinearTransform",
                false,
                vec![
                    ("right", F::Struct("Vec3")),
                    ("up", F::Struct("Vec3")),
                    ("forward", F::Struct("Vec3")),
                    ("trans", F::Struct("Vec3")),
                ],
            ),
            (
                "LayerReferenceObjectData",
                true,
                vec![
                    ("BlueprintTransform", F::Struct("LinearTransform")),
                    ("Blueprint", F::Ref),
                ],
            ),
            (
                "PropertyConnection",
                false,
                vec![("Target", F::Ref), ("Source", F::Ref)],
            ),
        ] {
            b = b.ty(name, class, &fields);
        }
        let root = b
            .array("PropertyConnection[]", F::Struct("PropertyConnection"))
            .import([0x20; 16], [0x21; 16]) // the layer
            .import([0x20; 16], [0x22; 16]) // listed
            .import([0x20; 16], [0x23; 16]) // left out of the list
            .instance(
                "SubWorldData",
                [0x11; 16],
                vec![
                    V::Array(vec![V::Ref(2)]),
                    V::Array(vec![
                        V::Struct(vec![import(1), V::Ref(1)]),
                        V::Struct(vec![import(2), V::Ref(1)]),
                        V::Struct(vec![import(2), import(1)]),
                    ]),
                ],
            )
            .instance(
                "LayerReferenceObjectData",
                [0x12; 16],
                vec![lt(at(0.0, 10.0, 0.0)), import(0)],
            )
            .build("levels/test/zone_c", [0x10; 16]);
        let layer = types()
            .import([0x30; 16], [0x31; 16])
            .instance("LayerData", [0x21; 16], objects(&[2]))
            .instance(
                "ObjectReferenceObjectData",
                [0x22; 16],
                vec![lt(at(1.0, 0.0, 0.0)), import(0)],
            )
            .instance(
                "ObjectReferenceObjectData",
                [0x23; 16],
                vec![lt(at(2.0, 0.0, 0.0)), import(0)],
            )
            .build("levels/test/zone_c_layer", [0x20; 16]);
        let barrel = types()
            .import([0x50; 16], [0x51; 16])
            .instance("ObjectBlueprint", [0x31; 16], vec![V::Ref(2)])
            .instance(
                "StaticModelEntityData",
                [0x32; 16],
                vec![lt(at(0.0, 1.0, 0.0)), import(0)],
            )
            .build("props/barrel", [0x30; 16]);
        let dir = store(
            "connected",
            &[
                (
                    "win32/levels/test/zone_c",
                    vec![
                        ("levels/test/zone_c", root),
                        ("levels/test/zone_c_layer", layer),
                    ],
                ),
                (
                    "win32/props",
                    vec![("props/barrel", barrel), mesh("meshes/b", 0x50)],
                ),
            ],
        );
        let store = Store::open(&dir).unwrap();
        let mut level = Level::new(&store, HOME).unwrap();
        let zone = level.zone("levels/test/zone_c").unwrap();
        let placed: Vec<[f32; 3]> = zone.placements.iter().map(|p| p.transform.trans).collect();
        assert_eq!(placed, [[1.0, 11.0, 0.0], [2.0, 11.0, 0.0]]);
        assert_eq!(zone.missing, 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A strip of zones a-b-c-d, with c listing b but not the other way round.
    fn strip() -> Streamer {
        Streamer {
            zones: ["a", "b", "c", "d", "region"].map(String::from).to_vec(),
            neighbours: vec![vec![1], vec![0], vec![1, 3], vec![2]],
            outlines: Vec::new(),
        }
    }

    #[test]
    fn rings_come_nearest_first_each_zone_once() {
        let s = strip();
        assert_eq!(s.around("a", 0), Some(vec!["a"]));
        assert_eq!(s.around("a", 1), Some(vec!["a", "b"]));
        // b reaches c only through c's own list.
        assert_eq!(s.around("a", 2), Some(vec!["a", "b", "c"]));
        assert_eq!(s.around("c", 1), Some(vec!["c", "b", "d"]));
        assert_eq!(s.around("b", 9), Some(vec!["b", "a", "c", "d"]));
        assert_eq!(s.around("nowhere", 1), None);
        // A region has no list and borders nothing.
        assert_eq!(s.around("region", 3), Some(vec!["region"]));
    }

    #[test]
    fn reads_the_art_zones_streamer() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(Path::new(&dir)).unwrap();
        let mut level = Level::new(&store, HOME).unwrap();
        let s = level.streamer(WORLD_ART, ART_ZONE).unwrap();
        // 232 zones, then the four regions, which border nothing.
        assert_eq!((s.zones.len(), s.neighbours.len()), (236, 232));
        assert_eq!(s.zones[0], "levels/mainlevel/worldart_zs_212");
        let near = |n: &str, rings| s.around(&format!("{ART_ZONE}{n}"), rings).unwrap();
        // Read 2026-11-16: the garage's zone and the six around it, which its
        // placements' extents confirm (one each side of a hexagon).
        let ring: Vec<&str> = near("494", 1)
            .iter()
            .map(|z| &z[ART_ZONE.len()..])
            .collect();
        assert_eq!(ring, ["494", "466", "493", "495", "521", "522", "523"]);
        assert_eq!(near("494", 2).len(), 19);
        // Each zone's outline, read 2026-12-05: about 800 m across, touching each
        // neighbour's, and the garage zone's placements stand mostly inside its own.
        assert_eq!(s.outlines.len(), 232);
        assert!(s.outlines.iter().all(|o| (3..=12).contains(&o.edges.len())));
        let touch = |a: usize, b: usize| {
            (s.outlines[a].edges.iter())
                .map(|e| s.outlines[b].distance(e[0], e[1]))
                .fold(f32::INFINITY, f32::min)
        };
        // Of the 1,252 listed borders, the few whose outlines don't touch are two
        // near misses in the city (80 m) and the 614 to 630 zones' (far-off pieces,
        // whose lists name zones kilometres away).
        let (mut pairs, mut apart) = (0, 0);
        for (a, list) in s.neighbours.iter().enumerate() {
            for &b in list {
                pairs += 1;
                apart += usize::from(touch(a, b) >= 1.0);
            }
        }
        assert!(
            pairs > 1200 && apart * 20 < pairs,
            "{apart} of {pairs} apart"
        );
        let garage = s.zones.iter().position(|z| z.ends_with("_494")).unwrap();
        let zone = level.zone(&s.zones[garage]).unwrap();
        let inside = (zone.placements.iter())
            .filter(|p| s.outlines[garage].contains(p.transform.trans[0], p.transform.trans[2]))
            .count();
        assert!(
            inside * 10 > zone.placements.len() * 8,
            "{inside} of {}",
            zone.placements.len()
        );
    }

    #[test]
    fn walks_every_drivable_surface_zone() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(Path::new(&dir)).unwrap();
        let mut level = Level::new(&store, HOME).unwrap();
        let zones = level.drivable_zones();
        assert_eq!(zones.len(), 66);
        assert_eq!(zones[0], "levels/mainlevel/drivablesurfaces_zs_24");
        let (mut placements, mut missing) = (0, 0);
        for name in &zones {
            let zone = level.zone(name).unwrap();
            placements += zone.placements.len();
            missing += zone.missing;
        }
        assert_eq!(missing, 0);
        // Counted on the whole install, 2026-11-01; with the pieces of what breaks
        // ([`Meets::Piece`]), 2026-12-13.
        assert_eq!(placements, 11_920);
        let mut speedway = level.zone("levels/mainlevel/worldart_zs_495").unwrap();
        // 2,314 placed and 876 pieces ([`PIECES_HELD`] of each part), 2026-12-13.
        let pieces = (speedway.placements.iter())
            .filter(|p| matches!(p.meets, Meets::Piece { .. }))
            .count();
        assert_eq!((speedway.placements.len() - pieces, pieces), (2_314, 876));
        assert_eq!(
            level.add_drivable_surfaces(&mut speedway, 150.0).unwrap(),
            413 // 341 before the pieces, 2026-12-13
        );
    }
}

#[cfg(test)]
mod light_store_tests {
    use super::*;
    use std::path::Path;

    /// Zone 494 from the store `NFSH_STORE` points at (read 2026-12-05): its layer
    /// places eleven 10 m street lamps (`lgt_brk_streetlights_single_03_10m`) that only
    /// the zone's connections name, each lit as its blueprint's interface sets its
    /// controller: 13,000 lm, fading out by 40 m, its beam straight down, 179° wide.
    #[test]
    fn zone_494_places_its_street_lamps_and_their_lights() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(Path::new(&dir)).unwrap();
        let mut level = Level::new(&store, "Win32/levels/mainlevel/mainlevel").unwrap();
        let zone = level.zone("levels/mainlevel/worldart_zs_494").unwrap();
        let lamp = "lgt_brk_streetlights_single_03_10m_mesh";
        let lamps: Vec<&Placement> = zone
            .placements
            .iter()
            .filter(|p| zone.meshes[p.mesh].name.ends_with(lamp))
            .collect();
        assert_eq!(lamps.len(), 11);
        let lit: Vec<&Light> = zone
            .lights
            .iter()
            .filter(|l| {
                l.radius == 40.0 && (l.candela * std::f32::consts::PI - 13_000.0).abs() < 1.0
            })
            .collect();
        assert_eq!(lit.len(), 11);
        for l in &lit {
            assert!(l.direction[1] < -0.999, "{l:?}");
            assert!((l.cos_outer - (89.5f32).to_radians().cos()).abs() < 1e-4);
            assert_eq!(l.colour, [1.0; 3]);
            // 9.88 m up its post, which stands on one of the lamps placed.
            let post = lamps.iter().any(|p| {
                let [x, y, z] = p.transform.trans;
                let d = ((l.position[0] - x).powi(2) + (l.position[2] - z).powi(2)).sqrt();
                (l.position[1] - y - 9.88).abs() < 0.01 && d < 2.3
            });
            assert!(post, "{l:?}");
            // Masked by the 70 W profile, whose peak its 13,000 lm over π (4,138 cd)
            // nearly is: 4,994 cd.
            let name = l.profile.and_then(|g| store.partition_name(&g));
            assert_eq!(
                name.map(str::to_ascii_lowercase).as_deref(),
                Some("iesprofile/10m/ies_hps_70w_115_07s_r2_dg")
            );
            let right = l.right;
            let dot: f32 = (0..3).map(|k| right[k] * l.direction[k]).sum();
            let len: f32 = right.iter().map(|x| x * x).sum();
            assert!(dot.abs() < 1e-4 && (len - 1.0).abs() < 1e-4, "{l:?}");
        }
        assert!(zone.lights.len() >= 100, "{}", zone.lights.len());
        // Every profile in the store: 25, each 128 by 128, peaking at about 1.
        let profiles = crate::lights::profiles(&store);
        assert_eq!(profiles.len(), 25);
        let g = lit[0].profile.unwrap();
        let (_, ies) = profiles.iter().find(|(p, _)| *p == g).unwrap();
        assert_eq!((ies.columns, ies.rows), (128, 128));
        assert_eq!((ies.lumens, ies.peak.round()), (4186.0, 4994.0));
        // The nadir row is one value; past 90° from the beam, under 3%; nothing
        // straight up.
        assert!(
            ies.values[..128]
                .iter()
                .all(|&x| x == ies.values[0] && x > 0.2)
        );
        assert!(ies.values[65 * 128..].iter().all(|&x| x < 0.03));
        assert!(ies.values[120 * 128..].iter().all(|&x| x == 0.0));
        let top = ies.values.iter().copied().fold(0.0, f32::max);
        assert!((0.95..=1.0).contains(&top), "{top}");
        for (p, ies) in &profiles {
            let top = ies.values.iter().copied().fold(0.0, f32::max);
            assert!((0.9..=1.001).contains(&top), "{p:?}: {top}");
        }
    }
}

#[cfg(test)]
mod effect_store_tests {
    use super::*;
    use std::path::Path;

    fn guid(hex: &str) -> [u8; 16] {
        let mut g = [0; 16];
        for (k, b) in g.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[2 * k..2 * k + 2], 16).unwrap();
        }
        g
    }

    /// The effect a birch's broken state starts (`fx/nfs18/car/collision/fx_car_col_wood_m`,
    /// read 2026-12-13): its emitters as their graphs say.
    #[test]
    fn a_trees_crash_effect_reads_from_its_emitter_graphs() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(Path::new(&dir)).unwrap();
        let mut level = Level::new(&store, "Win32/levels/mainlevel/mainlevel").unwrap();
        let effect = level
            .effect(&guid("6cc10c665a047148b809fcdcce4f4dad"))
            .unwrap();
        let names: Vec<&str> = effect.emitters.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "em_CAR_Col_SmokePuff_M",
                "em_CAR_Col_WoodDebris_M",
                "EM_CAR_Col_WoodSplinter_MeshP_M"
            ]
        );
        assert_eq!(effect.left_out.len(), 2, "{:?}", effect.left_out);
        let [smoke, debris, splinters] = &effect.emitters[..] else {
            unreachable!()
        };
        // Two puffs of dust, 1 to 1.9 m across, that rise slowly (gravity -1.2) and are
        // held back by the air, living 3 s; half-clear at most.
        assert_eq!(
            (smoke.count, smoke.life, smoke.gravity, smoke.drag),
            (2, 3.0, -1.2, 2.0)
        );
        assert_eq!(smoke.size, [0.999, 1.875]);
        assert_eq!(smoke.spread, [0.33; 3]);
        assert!(smoke.opacity.at(0.33, 0.0) < 0.2 && !smoke.mesh);
        // Ten chips of wood and ten splinters, thrown at 10.9 m/s back along -z, falling
        // at 18 m/s², bouncing (0.4) and gone in 2 s.
        for e in [debris, splinters] {
            assert_eq!(
                (e.count, e.life, e.gravity, e.bounce),
                (10, 2.0, 18.0, Some(0.4))
            );
            assert!((e.speed[0] - 10.94).abs() < 0.01, "{:?}", e.speed);
            assert!(e.direction[2][1] < 0.0);
        }
        assert_eq!(debris.colour[1], [0.465, 0.331, 0.249]);
        assert!(splinters.mesh);
    }
}
