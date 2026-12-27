//! A race event's route: where its grid stands and the checkpoint gates in the order
//! they are driven, read from the event's `gameplay/gamemodes/<race>_spatials`
//! partition, and its laps from Heat's gameplay info collection (see `docs/FORMATS.md`,
//! "Races").

use std::collections::HashMap;

use crate::ebx::{Partition, Ref, Value};
use crate::level::{Transform, class_ref, elements, field, float, instance_object, transform};
use crate::route::{Route, along_path};
use crate::store::Store;
use crate::{Result, bail};

/// Where the races' route partitions are, and how their names end.
pub const PREFIX: &str = "gameplay/gamemodes/";
pub const SUFFIX: &str = "_spatials";
/// The event's own partition, whose `GameplayInfoEntityData` names its gameplay info.
pub const EVENT_SUFFIX: &str = "_esp";

/// Heat's one collection of every event's gameplay info (its values by key: name,
/// checkpoints, lap count...), and the key of a circuit's lap count.
pub const INFO_COLLECTION: &str =
    "levels/test_levels/hashtaggameplayintegration_level/robotgameplayinfocollection";
pub const LAP_COUNT: &str = "gameplay/gameplayinfo/lapcount";
/// The key of an event's starting grid (`GameplayInfoGridData`, its `GridSize`: how
/// many cars race, the player's among them).
pub const STARTING_GRID: &str = "gameplay/gameplayinfo/startinggrid";

/// The key of an event's path (`GameplayInfoSplinesData`, its `Beziers`): the road
/// the race takes from its grid, as cubic Béziers end to end.
pub const EVENT_SPLINES: &str = "gameplay/gameplayinfo/eventsplines";
/// Metres between the points a race's path is sampled at, at most.
pub const PATH_STEP: f32 = 5.0;

/// Where the route's spawn grids are (`locatorgrid_2x2_compact`, `_1x1`...): prefabs of
/// one `LocatorEntityData` per car, and the name's end of those that put the player
/// in the last spot.
pub const GRID_PREFIX: &str = "gameplay/gamemodes/spawnlocators/locatorgrid";
pub const PLAYER_LAST: &str = "_playerlastspot";
/// How far from the race's grid locator a spawn grid may be placed and still be its
/// grid, metres (Heat's stand on it; another grid elsewhere in the route is not it).
pub const GRID_NEAR: f32 = 20.0;
/// How far from the race's grid locator a grid of several cars may be and still be its
/// start, metres, where none is within [`GRID_NEAR`]: three circuits keep theirs 58 m to
/// 209 m along the route from the locator; d7_sprintrace_22's two are 1.6 km from where
/// its route begins.
pub const GRID_FAR: f32 = 250.0;
/// The name's part of a spawn grid for one car (`locatorgrid_1x1`).
pub const ONE_CAR: &str = "_1x1";
/// The grid a race whose route places none of several cars starts on, at its locator:
/// Heat's most used, four cars staggered.
pub const FALLBACK: &str = "gameplay/gamemodes/spawnlocators/locatorgrid_2x2_compact";

/// A checkpoint's trigger box, half its size across the road and up: the checkpoint
/// blueprint's `checkpointutility_scaleableobb` (its main box), unscaled.
pub const HALF_WIDTH: f32 = 25.0;
pub const HALF_HEIGHT: f32 = 15.0;

/// One checkpoint: its placement. `right` is the way the road is driven through it,
/// `forward` across the road (where its two flags stand, 22 m either side).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gate {
    pub at: Transform,
    /// How far either side of its middle it counts, metres: [`HALF_WIDTH`], or out to a
    /// path that passes it wide ([`crate::route`]).
    pub half_width: f32,
}

impl Gate {
    /// How far `p` is past the gate's line, along the way it is driven.
    pub fn past(&self, p: [f32; 3]) -> f32 {
        dot(sub(p, self.at.trans), self.at.right)
    }

    /// Whether driving from `from` to `to` goes through the gate: across its line,
    /// either way (Heat's checkpoint counts on entering its box; a few face against
    /// the route), within its box.
    pub fn crossed(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        self.meets(from, to)
            .is_some_and(|(across, up)| across <= self.half_width && up <= HALF_HEIGHT)
    }

    /// Where the step from `from` to `to` meets the gate's line carried on: how far
    /// from its middle across the road and up; none if it doesn't.
    pub fn meets(&self, from: [f32; 3], to: [f32; 3]) -> Option<(f32, f32)> {
        let (a, b) = (self.past(from), self.past(to));
        if (a < 0.0) == (b < 0.0) {
            return None;
        }
        let t = a / (a - b);
        let q: [f32; 3] = std::array::from_fn(|k| from[k] + t * (to[k] - from[k]));
        let d = sub(q, self.at.trans);
        Some((dot(d, self.at.forward).abs(), dot(d, self.at.up).abs()))
    }
}

/// A race: its name (`d7_circuitrace_01`), its grid and its gates in driving order;
/// the last gate is the finish.
#[derive(Debug, Clone, PartialEq)]
pub struct Race {
    pub name: String,
    /// The grid's locator: the leading car's place, `forward` the way it faces.
    pub grid: Transform,
    pub gates: Vec<Gate>,
    /// Times round the gates: a circuit's lap count, 1 for a sprint (or a race the
    /// collection gives none).
    pub laps: u32,
    /// The grid's car places, front to back, in the world: the route's spawn grid's
    /// locators; empty without one.
    pub slots: Vec<Transform>,
    /// The player's place among [`Race::slots`]: the front, or the last on a grid
    /// named for it ([`PLAYER_LAST`]).
    pub player: usize,
    /// How many cars race, the player's among them: the event's starting grid size, 1
    /// where the collection gives none.
    pub racers: u32,
    /// The road the race takes, from the grid on, as points [`PATH_STEP`] apart at
    /// most: the event's path from the collection; empty where it gives none.
    pub path: Vec<[f32; 3]>,
}

impl Race {
    /// The race `name` from `store`.
    pub fn read(store: &Store, name: &str) -> Result<Self> {
        Self::read_with(store, name, &Info::read(store)?)
    }

    /// The race `name` from `store`, its laps and grid size from `info` ([`Info::read`],
    /// read once for many races).
    pub fn read_with(store: &Store, name: &str, info: &Info) -> Result<Self> {
        let name = name.to_ascii_lowercase();
        let partition = partition(&name);
        let Some(asset) = store.ebx(&partition) else {
            bail!("no race {name} (no ebx {partition})");
        };
        let data = store
            .entries()?
            .read(asset.location)
            .map_err(|e| crate::Error(format!("{partition}: {e}")))?;
        let p = Partition::parse(&data)?;
        let (grid, gates) = parse(&p)?;
        let (slots, player) = slots(store, &p, &grid)?;
        let id = event_id(store, &name)?;
        let of = |m: &HashMap<u64, u32>| id.and_then(|id| m.get(&id).copied()).unwrap_or(1);
        let path = id.and_then(|id| info.paths.get(&id).cloned());
        let Route { gates, path, laps } =
            along_path(&grid, gates, path.unwrap_or_default(), of(&info.laps));
        Ok(Self {
            name,
            grid,
            gates,
            laps,
            slots,
            player,
            racers: of(&info.grids),
            path,
        })
    }

    /// Where the player starts: its grid slot, else the grid's locator.
    pub fn start(&self) -> Transform {
        self.slots.get(self.player).copied().unwrap_or(self.grid)
    }

    /// The grid slots the rivals start in, front to back: as many as the grid holds
    /// past the player's, at most the racers less one.
    pub fn rival_slots(&self) -> Vec<Transform> {
        let most = self.racers.saturating_sub(1) as usize;
        (self.slots.iter().enumerate())
            .filter(|&(k, _)| k != self.player)
            .map(|(_, t)| *t)
            .take(most)
            .collect()
    }

    /// The player's heading on the grid in degrees, as the cars take it: 0 faces +z, 90 +x.
    /// The slot's own: the locator of a few races faces across the road.
    pub fn heading(&self) -> f32 {
        let f = self.start().forward;
        f[0].atan2(f[2]).to_degrees()
    }

    /// How long the route is through its gates from the grid, in metres.
    pub fn length(&self) -> f32 {
        let mut at = self.grid.trans;
        let mut sum = 0.0;
        for g in &self.gates {
            sum += dist(at, g.at.trans);
            at = g.at.trans;
        }
        sum
    }
}

/// The bytes of the ebx partition `name` in `store`.
pub(crate) fn read_ebx(store: &Store, name: &str) -> Result<Vec<u8>> {
    let Some(asset) = store.ebx(name) else {
        bail!("no ebx {name}");
    };
    (store.entries()?.read(asset.location)).map_err(|e| crate::Error(format!("{name}: {e}")))
}

/// The `TweakableVarAsset` giving a race's countdown, in seconds from its start to GO.
pub const COUNTDOWN: &str = "gameplay/gamemodes/tweakable_eventcountdownlength";

/// A race's countdown in seconds, from its start to GO ([`COUNTDOWN`]: 4.5).
pub fn countdown(store: &Store) -> Result<f32> {
    let s = crate::progression::tweakable(store, COUNTDOWN)?;
    match s.parse::<f32>() {
        Ok(v) if v.is_finite() && (0.0..=60.0).contains(&v) => Ok(v),
        _ => bail!("{COUNTDOWN}: {s:?} is not a countdown in seconds"),
    }
}

/// What nfsh reads of every event's gameplay info ([`INFO_COLLECTION`]), by its
/// gameplay info id: its lap count, its starting grid's size and its path.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub laps: HashMap<u64, u32>,
    pub grids: HashMap<u64, u32>,
    pub paths: HashMap<u64, Vec<[f32; 3]>>,
}

impl Info {
    /// Read from `store`'s collection by [`parse_info`].
    pub fn read(store: &Store) -> Result<Self> {
        let key =
            |name| Ok::<_, crate::Error>(Partition::parse(&read_ebx(store, name)?)?.header.guid);
        let data = read_ebx(store, INFO_COLLECTION)?;
        let p = Partition::parse(&data)?;
        Ok(Self {
            laps: parse_info(&p, "GameplayInfoIntData", key(LAP_COUNT)?, "Value")?,
            grids: parse_info(&p, "GameplayInfoGridData", key(STARTING_GRID)?, "GridSize")?,
            paths: parse_paths(&p, key(EVENT_SPLINES)?)?,
        })
    }
}

/// The gameplay info id the race `name`'s event partition names, if it has one.
pub fn event_id(store: &Store, name: &str) -> Result<Option<u64>> {
    let event = format!("{PREFIX}{name}{EVENT_SUFFIX}");
    if store.ebx(&event).is_none() {
        return Ok(None);
    }
    info_id(&Partition::parse(&read_ebx(store, &event)?)?)
}

/// The gameplay info id an event partition's `GameplayInfoEntityData` names
/// (`InfoEntityId`), if it has one.
pub fn info_id(p: &Partition) -> Result<Option<u64>> {
    for (i, inst) in p.instances.iter().enumerate() {
        if p.type_name(inst.type_index) != "GameplayInfoEntityData" {
            continue;
        }
        return Ok(bits(field(p, instance_object(p, i)?, "InfoEntityId")?));
    }
    Ok(None)
}

/// One whole number per event in a `GameplayInfoCollectionAsset` partition, by
/// gameplay info id: each `GameplayInfoEntry` (its `SourceInfoEntityId`) whose
/// `InfoData` holds a value of the type `kind` (`GameplayInfoIntData`) keyed by the
/// partition `key` (the lap count's), its field `value` when at least 1.
pub fn parse_info(
    p: &Partition,
    kind: &str,
    key: [u8; 16],
    value: &str,
) -> Result<HashMap<u64, u32>> {
    let mut out = HashMap::new();
    each_value(p, kind, key, |id, d| {
        // An Int32 in Heat's data: its bits read back as a signed count.
        if let Some(n) = bits(field(p, d, value)?).map(|n| n as i64 as i32)
            && n >= 1
        {
            out.insert(id, n as u32);
        }
        Ok(())
    })?;
    Ok(out)
}

/// Every event's path in a `GameplayInfoCollectionAsset` partition, by gameplay info
/// id: its `GameplayInfoSplinesData` keyed by `key`, each of its `Beziers` (a
/// `MatrixFormCubicBezier`, the point at `t` being the sum of the matrix's rows times
/// 1, t, t², t³; the fourth column the length along it) end to end, sampled
/// [`PATH_STEP`] apart along it ([`resample`]). A path with a point not finite is
/// left out.
pub fn parse_paths(p: &Partition, key: [u8; 16]) -> Result<HashMap<u64, Vec<[f32; 3]>>> {
    let mut out = HashMap::new();
    each_value(p, "GameplayInfoSplinesData", key, |id, d| {
        let mut path: Vec<[f32; 3]> = Vec::new();
        for b in elements(p, d, "Beziers")? {
            let Value::Struct(b) = b else { continue };
            let Some(Value::Struct(m)) = field(p, b, "MatrixForm")? else {
                continue;
            };
            let Some(Value::Struct(m)) = field(p, m, "Matrix")? else {
                continue;
            };
            let mut rows = [[0.0f32; 4]; 4];
            for (r, row) in rows.iter_mut().enumerate() {
                for (c, x) in row.iter_mut().enumerate() {
                    *x = float(p, m, &format!("m{}{}", r + 1, c + 1))?;
                }
            }
            let at = |t: f32| -> [f32; 3] {
                std::array::from_fn(|c| {
                    rows[0][c] + t * (rows[1][c] + t * (rows[2][c] + t * rows[3][c]))
                })
            };
            let length = (0..4).map(|r| rows[r][3]).sum::<f32>().abs();
            // Finely, as t doesn't go evenly along it; evened out after.
            let n = ((4.0 * length / PATH_STEP).ceil() as usize).clamp(1, 4000);
            if path.is_empty() {
                path.push(at(0.0));
            }
            path.extend((1..=n).map(|k| at(k as f32 / n as f32)));
        }
        if !path.is_empty() && path.iter().flatten().all(|x| x.is_finite()) {
            out.insert(id, resample(&path, PATH_STEP));
        }
        Ok(())
    })?;
    Ok(out)
}

/// The line through `points` as points `step` apart along it, from its first; its
/// last kept too.
pub fn resample(points: &[[f32; 3]], step: f32) -> Vec<[f32; 3]> {
    let Some(&first) = points.first() else {
        return Vec::new();
    };
    let mut out = vec![first];
    // How far along the current segment the next point falls.
    let mut need = step;
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = dist(a, b);
        let mut at = 0.0;
        while len - at >= need {
            at += need;
            let t = at / len;
            out.push(std::array::from_fn(|k| a[k] + t * (b[k] - a[k])));
            need = step;
        }
        need -= len - at;
    }
    if let Some(&last) = points.last()
        && out.last().is_some_and(|&l| dist(l, last) > 0.01)
    {
        out.push(last);
    }
    out
}

/// Calls `f` with each event's id and each value of its `InfoData` of the type
/// `kind` keyed by the partition `key`, in a `GameplayInfoCollectionAsset` partition.
pub(crate) fn each_value(
    p: &Partition,
    kind: &str,
    key: [u8; 16],
    mut f: impl FnMut(u64, crate::ebx::Object) -> Result<()>,
) -> Result<()> {
    for (i, inst) in p.instances.iter().enumerate() {
        if p.type_name(inst.type_index) != "GameplayInfoEntry" {
            continue;
        }
        let o = instance_object(p, i)?;
        let Some(id) = bits(field(p, o, "SourceInfoEntityId")?) else {
            continue;
        };
        for v in elements(p, o, "InfoData")? {
            let Value::Class(Ref::Internal(d)) = v else {
                continue;
            };
            let d = instance_object(p, d)?;
            if p.type_name(d.type_index) != kind {
                continue;
            }
            let Ref::Import(k) = class_ref(p, d, "Key")? else {
                continue;
            };
            if p.imports.get(k).map(|imp| imp.partition) == Some(key) {
                f(id, d)?;
            }
        }
    }
    Ok(())
}

/// A whole number field's bits, signed or not.
fn bits(v: Option<Value>) -> Option<u64> {
    match v? {
        Value::UInt(v) => Some(v),
        Value::Int(v) => Some(v as u64),
        _ => None,
    }
}

/// The partition holding the route of the race `name`.
pub fn partition(name: &str) -> String {
    format!("{PREFIX}{name}{SUFFIX}")
}

/// Every race in `store` with a route partition, by name, sorted.
pub fn names(store: &Store) -> Vec<String> {
    let mut out: Vec<String> = (store.superbundles.iter())
        .flat_map(|sb| &sb.bundles)
        .flat_map(|b| &b.bundle.ebx)
        .filter_map(|e| {
            let n = e.name.to_ascii_lowercase();
            let race = n.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
            (!race.contains('/')).then(|| race.to_owned())
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The grid and the gates in driving order from a route partition: its blueprint's
/// `LocatorEntityData` and `CheckpointReferenceObjectData`, as [`route`] orders them.
pub fn parse(p: &Partition) -> Result<(Transform, Vec<Gate>)> {
    let Some(root) = p.instances.first() else {
        bail!("{}: no instances", p.name);
    };
    let mut grid = None;
    let mut listed = Vec::new();
    for v in elements(p, p.object(root), "Objects")? {
        let Value::Class(Ref::Internal(i)) = v else {
            listed.push(None);
            continue;
        };
        let o = instance_object(p, i)?;
        match p.type_name(o.type_index).as_str() {
            "CheckpointReferenceObjectData" => {
                class_ref(p, o, "Blueprint")?;
                let at = transform(p, field(p, o, "BlueprintTransform")?)?;
                // One of Heat's checkpoints is placed at NaN: it can't be reached, and
                // is left out as if never listed.
                if finite(&at) {
                    listed.push(Some(Gate {
                        at,
                        half_width: HALF_WIDTH,
                    }));
                }
            }
            "LocatorEntityData" => {
                grid.get_or_insert(transform(p, field(p, o, "Transform")?)?);
                listed.push(None);
            }
            _ => listed.push(None),
        }
    }
    let Some(grid) = grid else {
        bail!("{}: no grid locator", p.name);
    };
    let gates = route(grid.trans, &listed);
    if gates.is_empty() {
        bail!("{}: no checkpoints", p.name);
    }
    if !finite(&grid) {
        bail!("{}: the grid at {:?}", p.name, grid.trans);
    }
    Ok((grid, gates))
}

/// The prefabs a route partition's blueprint places (`SpatialPrefabReferenceObjectData`
/// whose `Blueprint` is imported): each import's partition and where it stands.
pub fn placed_prefabs(p: &Partition) -> Result<Vec<([u8; 16], Transform)>> {
    let Some(root) = p.instances.first() else {
        bail!("{}: no instances", p.name);
    };
    let mut out = Vec::new();
    for v in elements(p, p.object(root), "Objects")? {
        let Value::Class(Ref::Internal(i)) = v else {
            continue;
        };
        let o = instance_object(p, i)?;
        if p.type_name(o.type_index) != "SpatialPrefabReferenceObjectData" {
            continue;
        }
        let Ref::Import(k) = class_ref(p, o, "Blueprint")? else {
            continue;
        };
        let Some(imp) = p.imports.get(k) else {
            continue;
        };
        let at = transform(p, field(p, o, "BlueprintTransform")?)?;
        if finite(&at) {
            out.push((imp.partition, at));
        }
    }
    Ok(out)
}

/// A spawn grid prefab's car places in its own space, front to back (the most `+z`
/// first, then left to right): its blueprint's `LocatorEntityData`. A grid of several
/// also has one at its origin, between the cars (its reference, not a car's place),
/// left out.
pub fn grid_slots(p: &Partition) -> Result<Vec<Transform>> {
    let Some(root) = p.instances.first() else {
        bail!("{}: no instances", p.name);
    };
    let mut slots = Vec::new();
    for v in elements(p, p.object(root), "Objects")? {
        let Value::Class(Ref::Internal(i)) = v else {
            continue;
        };
        let o = instance_object(p, i)?;
        if p.type_name(o.type_index) == "LocatorEntityData" {
            let at = transform(p, field(p, o, "Transform")?)?;
            if finite(&at) {
                slots.push(at);
            }
        }
    }
    if slots.len() > 1 {
        slots.retain(|t| dot(t.trans, t.trans) > 0.01);
    }
    slots.sort_by(|a, b| {
        (b.trans[2].total_cmp(&a.trans[2])).then(a.trans[0].total_cmp(&b.trans[0]))
    });
    Ok(slots)
}

/// The race's grid slots in the world, front to back, and the player's among them,
/// from the spawn grid the route partition `p` places for its start: the one nearest
/// the race's `grid` locator within [`GRID_NEAR`], else (a few routes keep their start
/// grid farther from the locator) the nearest grid of several cars within [`GRID_FAR`]: a
/// route's one-car grids ([`ONE_CAR`]) are where a car is put back along the way, not
/// its start. A route that places no grid of several cars gets the [`FALLBACK`] grid on
/// its locator.
pub fn slots(store: &Store, p: &Partition, grid: &Transform) -> Result<(Vec<Transform>, usize)> {
    let mut near: Option<(f32, String, Transform)> = None;
    let mut far: Option<(f32, String, Transform)> = None;
    for (guid, at) in placed_prefabs(p)? {
        let Some(name) = store.partition_name(&guid) else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        if !name.starts_with(GRID_PREFIX) {
            continue;
        }
        let d = dist(at.trans, grid.trans);
        let closer =
            |best: &Option<(f32, String, Transform)>| best.as_ref().is_none_or(|(b, _, _)| d < *b);
        if d <= GRID_NEAR && closer(&near) {
            near = Some((d, name.clone(), at));
        }
        if d <= GRID_FAR && !name.contains(ONE_CAR) && closer(&far) {
            far = Some((d, name, at));
        }
    }
    let (name, at) = match near.or(far) {
        Some((_, name, at)) => (name, at),
        None => (FALLBACK.to_owned(), *grid),
    };
    let data = read_ebx(store, &name)?;
    let prefab = Partition::parse(&data)?;
    let slots: Vec<Transform> = grid_slots(&prefab)?.iter().map(|t| t.then(&at)).collect();
    let player = if name.ends_with(PLAYER_LAST) {
        slots.len().saturating_sub(1)
    } else {
        0
    };
    Ok((slots, player))
}

/// The gates in driving order, from the blueprint's object list (`None` for what is
/// not a gate). The list holds them nearly in order as one run, the longest; any
/// listed apart from it (added later, as it looks) goes where it lengthens the route
/// from `grid` least, before one of the run's gates: the run's last gate stays the
/// finish. Then [`refine`] mends the run's few swaps.
pub fn route(grid: [f32; 3], listed: &[Option<Gate>]) -> Vec<Gate> {
    let (mut best, mut start) = ((0, 0), 0);
    for (k, g) in listed.iter().enumerate() {
        if g.is_none() {
            start = k + 1;
        } else if k + 1 - start > best.1 - best.0 {
            best = (start, k + 1);
        }
    }
    let mut gates: Vec<Gate> = listed[best.0..best.1].iter().flatten().copied().collect();
    let apart = (listed[..best.0].iter()).chain(&listed[best.1..]).flatten();
    for g in apart {
        let p = g.at.trans;
        let cost = |k: usize| {
            let before = if k == 0 { grid } else { gates[k - 1].at.trans };
            let after = gates[k].at.trans;
            dist(before, p) + dist(p, after) - dist(before, after)
        };
        let Some(k) = (0..gates.len()).min_by(|&a, &b| cost(a).total_cmp(&cost(b))) else {
            continue;
        };
        gates.insert(k, *g);
    }
    refine(grid, &mut gates);
    gates
}

/// What driving from `from` to the gate `g` costs the route: the step's length, and
/// as much again less how far it goes the way the gate faces (`right`), so a step
/// straight through costs its length and one against the gate three times it.
fn step_cost(from: [f32; 3], g: &Gate) -> f32 {
    let step = sub(g.at.trans, from);
    2.0 * dot(step, step).sqrt() - dot(step, g.at.right)
}

fn route_cost(grid: [f32; 3], gates: &[Gate]) -> f32 {
    let mut at = grid;
    let mut sum = 0.0;
    for g in gates {
        sum += step_cost(at, g);
        at = g.at.trans;
    }
    sum
}

/// Moves single gates, the finish kept last, while a move lowers the route's cost
/// ([`step_cost`]): Heat's lists have a few gates out of turn (d7_circuitrace_01's
/// first two are swapped: the second stands straight ahead of the grid, facing the way
/// it faces).
pub fn refine(grid: [f32; 3], gates: &mut Vec<Gate>) {
    let n = gates.len();
    if n < 3 {
        return;
    }
    let mut cost = route_cost(grid, gates);
    for _ in 0..n {
        let mut moved = false;
        for from in 0..n - 1 {
            let g = gates.remove(from);
            let (mut best, mut best_cost) = (from, cost);
            for to in 0..n - 1 {
                gates.insert(to, g);
                let c = route_cost(grid, gates);
                if c < best_cost - 1e-3 {
                    (best, best_cost) = (to, c);
                }
                gates.remove(to);
            }
            gates.insert(best, g);
            if best != from {
                (cost, moved) = (best_cost, true);
            }
        }
        if !moved {
            break;
        }
    }
}

fn finite(t: &Transform) -> bool {
    [t.right, t.up, t.forward, t.trans]
        .iter()
        .flatten()
        .all(|x| x.is_finite())
}

pub(crate) fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}

pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    dot(sub(a, b), sub(a, b)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ebx::tests::{Builder, F, V};

    /// A gate at (x, 0, z) driven through towards +x (`right`), its flags across z.
    fn gate(x: f32, z: f32) -> Gate {
        Gate {
            at: Transform {
                right: [1.0, 0.0, 0.0],
                up: [0.0, 1.0, 0.0],
                forward: [0.0, 0.0, 1.0],
                trans: [x, 0.0, z],
            },
            half_width: HALF_WIDTH,
        }
    }

    #[test]
    fn a_gate_is_crossed_within_its_box() {
        let g = gate(10.0, 0.0);
        assert!(g.crossed([9.0, 0.0, 0.0], [10.0, 0.0, 0.0]));
        assert!(g.crossed([9.5, 1.0, 24.0], [10.5, 1.0, 24.0]));
        assert!(g.crossed([11.0, 0.0, 0.0], [9.0, 0.0, 0.0]));
        // Short of it, beside it, over it.
        assert!(!g.crossed([8.0, 0.0, 0.0], [9.9, 0.0, 0.0]));
        assert!(!g.crossed([9.0, 0.0, 26.0], [11.0, 0.0, 26.0]));
        assert!(!g.crossed([9.0, 16.0, 0.0], [11.0, 16.0, 0.0]));
        // Already past it: no second crossing.
        assert!(!g.crossed([10.0, 0.0, 0.0], [11.0, 0.0, 0.0]));
        assert_eq!(g.past([12.0, 5.0, 3.0]), 2.0);
    }

    #[test]
    fn the_longest_run_is_the_route_and_strays_go_where_they_fit() {
        let (a, b, c, d) = (
            gate(100.0, 0.0),
            gate(200.0, 0.0),
            gate(300.0, 0.0),
            gate(400.0, 0.0),
        );
        // c listed apart, after something else: it goes between b and d.
        let listed = [None, Some(a), Some(b), Some(d), None, Some(c)];
        assert_eq!(route([0.0; 3], &listed), vec![a, b, c, d]);
        // One beyond the finish still comes before it: the run's last gate finishes.
        let listed = [Some(a), Some(b), None, Some(c)];
        assert_eq!(route([0.0; 3], &listed), vec![a, c, b]);
        // One behind the first goes first.
        let listed = [Some(b), Some(c), None, Some(a)];
        assert_eq!(route([0.0; 3], &listed), vec![a, b, c]);
        assert!(route([0.0; 3], &[None, None]).is_empty());
        // Two listed out of turn are put back, the finish kept last; one gate facing
        // against the way is kept where the route is shortest.
        let listed = [Some(b), Some(a), Some(c), Some(d)];
        assert_eq!(route([0.0; 3], &listed), vec![a, b, c, d]);
        let mut turned = b;
        turned.at.right = [-1.0, 0.0, 0.0];
        let listed = [Some(a), Some(turned), Some(c)];
        assert_eq!(route([0.0; 3], &listed), vec![a, turned, c]);
    }

    fn v3(v: [f32; 3]) -> V {
        V::Struct(v.map(V::F32).to_vec())
    }

    fn lt(t: Transform) -> V {
        V::Struct(vec![v3(t.right), v3(t.up), v3(t.forward), v3(t.trans)])
    }

    /// A route partition as Heat lays one out: the blueprint, its objects, a spline
    /// between the grid and the gates.
    fn route_partition(gates: &[Gate], grid: Transform) -> Vec<u8> {
        let ltf = F::Struct("LinearTransform");
        let mut b = Builder::default()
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
            .ty(
                "SpatialPrefabBlueprint",
                true,
                &[("Objects", F::Array("DataContainer[]"))],
            )
            .ty(
                "CheckpointReferenceObjectData",
                true,
                &[("BlueprintTransform", ltf), ("Blueprint", F::Ref)],
            )
            .ty("LocatorEntityData", true, &[("Transform", ltf)])
            .ty("ScriptedSplineEntityData", true, &[])
            .import([7; 16], [8; 16]);
        // Instances 1..: the locator, the spline, then the gates.
        let mut objects = vec![V::Ref(2), V::Ref(3)];
        objects.extend((0..gates.len()).map(|k| V::Ref(4 + k as u32)));
        b = b
            .instance("SpatialPrefabBlueprint", [1; 16], vec![V::Array(objects)])
            .instance("LocatorEntityData", [2; 16], vec![lt(grid)])
            .instance("ScriptedSplineEntityData", [3; 16], vec![]);
        for (k, g) in gates.iter().enumerate() {
            let guid = [10 + k as u8; 16];
            b = b.instance(
                "CheckpointReferenceObjectData",
                guid,
                vec![lt(g.at), V::Ref(0x8000_0000)],
            );
        }
        b.build("Gameplay/GameModes/Test_Spatials", [9; 16])
    }

    /// A gameplay info collection: entry 7 with a lap count of 3 (and another int
    /// beside it), entry 8 with a count of 0, entry 9 with an int of another key.
    fn info_collection(lap_key: [u8; 16]) -> Vec<u8> {
        let mut b = Builder::default()
            .array("DataContainer[]", F::Ref)
            .ty(
                "GameplayInfoCollectionAsset",
                true,
                &[("InfoEntries", F::Array("DataContainer[]"))],
            )
            .ty(
                "GameplayInfoEntry",
                true,
                &[
                    ("InfoData", F::Array("DataContainer[]")),
                    ("SourceInfoEntityId", F::U32),
                ],
            )
            .ty(
                "GameplayInfoIntData",
                true,
                &[("Key", F::Ref), ("Value", F::U32)],
            )
            .ty(
                "GameplayInfoStringData",
                true,
                &[("Key", F::Ref), ("Value", F::Str)],
            )
            .import(lap_key, [1; 16])
            .import([2; 16], [3; 16]);
        let (lap, other) = (0x8000_0000, 0x8000_0001);
        b = b
            .instance(
                "GameplayInfoCollectionAsset",
                [1; 16],
                vec![V::Array(vec![V::Ref(2), V::Ref(3), V::Ref(4)])],
            )
            .instance(
                "GameplayInfoEntry",
                [2; 16],
                vec![V::Array(vec![V::Ref(5), V::Ref(6), V::Ref(7)]), V::U32(7)],
            )
            .instance(
                "GameplayInfoEntry",
                [3; 16],
                vec![V::Array(vec![V::Ref(8)]), V::U32(8)],
            )
            .instance(
                "GameplayInfoEntry",
                [4; 16],
                vec![V::Array(vec![V::Ref(9)]), V::U32(9)],
            )
            .instance(
                "GameplayInfoStringData",
                [5; 16],
                vec![V::Ref(lap), V::Str("x")],
            )
            .instance(
                "GameplayInfoIntData",
                [6; 16],
                vec![V::Ref(other), V::U32(5)],
            )
            .instance("GameplayInfoIntData", [7; 16], vec![V::Ref(lap), V::U32(3)])
            .instance("GameplayInfoIntData", [8; 16], vec![V::Ref(lap), V::U32(0)])
            .instance(
                "GameplayInfoIntData",
                [9; 16],
                vec![V::Ref(other), V::U32(2)],
            );
        b.build("Test/GameplayInfoCollection", [9; 16])
    }

    #[test]
    fn reads_lap_counts_by_gameplay_info_id() {
        let key = [0x1e; 16];
        let data = info_collection(key);
        let p = Partition::parse(&data).unwrap();
        let laps = |key| parse_info(&p, "GameplayInfoIntData", key, "Value").unwrap();
        assert_eq!(laps(key), HashMap::from([(7, 3)]));
        // Keyed by another partition, nothing is a lap count.
        assert!(laps([0x55; 16]).is_empty());
        // Nor is a value of another type.
        assert!(
            parse_info(&p, "GameplayInfoGridData", key, "Value")
                .unwrap()
                .is_empty()
        );
        // An event partition names its info by its GameplayInfoEntityData's id.
        let event = Builder::default()
            .array("DataContainer[]", F::Ref)
            .ty(
                "GameplayInfoEntityData",
                true,
                &[("Flags", F::U32), ("InfoEntityId", F::U32)],
            )
            .ty("EventDetailsEntityData", true, &[("Flags", F::U32)])
            .instance("EventDetailsEntityData", [2; 16], vec![V::U32(1)])
            .instance(
                "GameplayInfoEntityData",
                [1; 16],
                vec![V::U32(1), V::U32(7)],
            )
            .build("Test/Event_ESP", [4; 16]);
        assert_eq!(
            info_id(&Partition::parse(&event).unwrap()).unwrap(),
            Some(7)
        );
        assert_eq!(info_id(&p).unwrap(), None);
    }

    #[test]
    fn reads_the_grid_and_the_gates_from_a_route_partition() {
        let gates = [gate(100.0, 5.0), gate(200.0, -5.0)];
        let grid = Transform {
            right: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            trans: [0.0, 1.0, 0.0],
        };
        let data = route_partition(&gates, grid);
        let p = Partition::parse(&data).unwrap();
        let (read_grid, read) = parse(&p).unwrap();
        assert_eq!(read_grid, grid);
        assert_eq!(read, gates.to_vec());
        let race = Race {
            name: "test".into(),
            grid,
            gates: read,
            laps: 1,
            slots: Vec::new(),
            player: 0,
            racers: 1,
            path: Vec::new(),
        };
        assert_eq!(race.heading(), 90.0);
        let expected = (100.0f32 * 100.0 + 1.0 + 25.0).sqrt() + 100.0f32.hypot(10.0);
        assert!((race.length() - expected).abs() < 1e-2, "{}", race.length());
        // Without gates, it is no race.
        let data = route_partition(&[], grid);
        assert!(parse(&Partition::parse(&data).unwrap()).is_err());
    }

    /// A spawn grid prefab: its blueprint and locators at `places` (x, z).
    fn grid_prefab(places: &[[f32; 2]]) -> Vec<u8> {
        let ltf = F::Struct("LinearTransform");
        let mut b = Builder::default()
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
            .ty(
                "SpatialPrefabBlueprint",
                true,
                &[("Objects", F::Array("DataContainer[]"))],
            )
            .ty("LocatorEntityData", true, &[("Transform", ltf)])
            .ty("StartAreaDirectionEntityData", true, &[("Transform", ltf)]);
        let mut objects: Vec<V> = (0..places.len()).map(|k| V::Ref(2 + k as u32)).collect();
        objects.push(V::Ref(2 + places.len() as u32));
        b = b.instance("SpatialPrefabBlueprint", [1; 16], vec![V::Array(objects)]);
        let at = |[x, z]: [f32; 2]| Transform {
            trans: [x, 0.0, z],
            ..Transform::IDENTITY
        };
        for (k, &p) in places.iter().enumerate() {
            b = b.instance("LocatorEntityData", [10 + k as u8; 16], vec![lt(at(p))]);
        }
        b = b.instance(
            "StartAreaDirectionEntityData",
            [2; 16],
            vec![lt(at([9.0, 9.0]))],
        );
        b.build("Gameplay/GameModes/SpawnLocators/LocatorGrid_Test", [9; 16])
    }

    #[test]
    fn a_line_is_resampled_evenly_along_it() {
        let line = [[0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 0.0, 9.0]];
        let out = resample(&line, 5.0);
        assert_eq!(
            out,
            [
                [0.0, 0.0, 0.0],
                [3.0, 0.0, 2.0],
                [3.0, 0.0, 7.0],
                [3.0, 0.0, 9.0]
            ]
        );
        assert!(resample(&[], 5.0).is_empty());
        assert_eq!(resample(&[[1.0; 3]], 5.0), [[1.0; 3]]);
    }

    #[test]
    fn a_spawn_grid_is_read_front_to_back_without_its_origin() {
        // Heat's 2x2 compact grid, listed as its blueprint lists it.
        let data = grid_prefab(&[
            [2.25, 2.5],
            [-2.25, -2.5],
            [-2.25, 7.5],
            [2.25, -7.5],
            [0.0, 0.0],
        ]);
        let slots = grid_slots(&Partition::parse(&data).unwrap()).unwrap();
        let at: Vec<[f32; 2]> = slots.iter().map(|t| [t.trans[0], t.trans[2]]).collect();
        assert_eq!(at, [[-2.25, 7.5], [2.25, 2.5], [-2.25, -2.5], [2.25, -7.5]]);
        // A row side by side goes left to right; a lone locator at the origin is the slot.
        let data = grid_prefab(&[[2.0, 12.0], [-2.0, 12.0], [2.0, 4.0]]);
        let slots = grid_slots(&Partition::parse(&data).unwrap()).unwrap();
        let x: Vec<f32> = slots.iter().map(|t| t.trans[0]).collect();
        assert_eq!(x, [-2.0, 2.0, 2.0]);
        let data = grid_prefab(&[[0.0, 0.0]]);
        assert_eq!(
            grid_slots(&Partition::parse(&data).unwrap()).unwrap().len(),
            1
        );
        // Placed, the slots turn with the grid; the rivals take the rest, as many as race.
        let grid = Transform {
            right: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            trans: [100.0, 0.0, 0.0],
        };
        let mut race = Race {
            name: "test".into(),
            grid,
            gates: vec![gate(200.0, 0.0)],
            laps: 1,
            slots: [[0.0, 7.5], [0.0, 2.5], [0.0, -2.5]]
                .map(|[x, z]| {
                    Transform {
                        trans: [x, 0.0, z],
                        ..Transform::IDENTITY
                    }
                    .then(&grid)
                })
                .to_vec(),
            player: 0,
            racers: 8,
            path: Vec::new(),
        };
        assert_eq!(race.start().trans, [107.5, 0.0, 0.0]);
        assert_eq!(race.start().forward, [1.0, 0.0, 0.0]);
        assert_eq!(race.rival_slots().len(), 2);
        race.racers = 2;
        assert_eq!(race.rival_slots(), vec![race.slots[1]]);
        race.player = 2;
        assert_eq!(race.rival_slots(), vec![race.slots[0]]);
        race.racers = 1;
        assert!(race.rival_slots().is_empty());
        // Without slots, the player starts on the grid's locator, alone.
        race.slots.clear();
        race.racers = 8;
        assert_eq!(race.start(), grid);
        assert!(race.rival_slots().is_empty());
    }

    /// Reads the races from the store `NFSH_STORE` points at: two checked by hand
    /// against their partitions (2026-12-04), then every route partition.
    #[test]
    fn reads_the_races_of_palm_city() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let near = |a: [f32; 3], b: [f32; 3]| dist(a, b) < 1.0;

        // A night circuit by the docks: the grid faces south (-z); twelve gates in one
        // run, the thirteenth listed after the splines.
        let c = Race::read(&store, "D7_CircuitRace_01").unwrap();
        assert_eq!(c.gates.len(), 13);
        // Three laps, by its entry in the gameplay info collection.
        assert_eq!(c.laps, 3);
        // Eight racers by its starting grid, on a staggered 2x2 grid (2.25 m either side
        // of the locator, 5 m apart) facing the grid's way: the player in front.
        assert_eq!(c.racers, 8);
        assert_eq!(c.slots.len(), 4);
        assert_eq!(c.player, 0);
        let ahead = |t: &Transform| dot(sub(t.trans, c.grid.trans), c.grid.forward);
        let along: Vec<f32> = c.slots.iter().map(ahead).collect();
        for (a, b) in along.iter().zip([7.5, 2.5, -2.5, -7.5]) {
            assert!((a - b).abs() < 0.05, "{along:?}");
        }
        assert!(
            c.slots
                .iter()
                .all(|t| dot(t.forward, c.grid.forward) > 0.99)
        );
        assert_eq!(c.start(), c.slots[0]);
        // Its path, from the collection: from the grid round to the line.
        let (first, last) = (c.path[0], c.path[c.path.len() - 1]);
        let gaps = c.path.windows(2).map(|w| dist(w[0], w[1]));
        eprintln!(
            "d7_circuitrace_01 path: {} points, {:.0} m, from {first:?} to {last:?}",
            c.path.len(),
            gaps.clone().sum::<f32>()
        );
        assert!(gaps.clone().all(|g| g <= PATH_STEP + 0.01));
        // One lap, from 12 m behind the grid round past the line to where it began.
        assert!(near(first, [5423.0, 63.5, -658.6]));
        assert!(dist(last, first) < 15.0, "{last:?}");
        let length: f32 = gaps.sum();
        assert!((length - 2270.0).abs() < 10.0, "{length}");
        assert_eq!(c.rival_slots(), c.slots[1..].to_vec());
        // Every race starts on Heat's 4.5 s countdown.
        assert_eq!(countdown(&store).unwrap(), 4.5);
        assert!(
            near(c.grid.trans, [5424.0, 63.0, -670.0]),
            "{:?}",
            c.grid.trans
        );
        assert!((c.heading().abs() - 178.3).abs() < 0.5, "{}", c.heading());
        // The first, 147 m straight ahead and facing that way, though listed second.
        assert!(near(c.gates[0].at.trans, [5411.0, 64.0, -817.0]));
        assert!(near(c.gates[1].at.trans, [5535.0, 64.0, -857.0]));
        // The finish, 33 m behind the grid: the line a lap ends on.
        assert!(near(c.gates[12].at.trans, [5421.0, 64.0, -637.0]));
        // The stray goes between the eleventh's neighbours, not at the end.
        let stray = c
            .gates
            .iter()
            .position(|g| near(g.at.trans, [5254.0, 64.0, -323.0]));
        assert_eq!(stray, Some(10));

        // A sprint from the east of the city to the speedway: 27 gates, 8.3 km.
        let s = Race::read(&store, "d7_sprintrace_16").unwrap();
        assert_eq!(s.gates.len(), 27);
        assert_eq!(s.laps, 1);
        assert!(near(s.grid.trans, [4908.8, 75.7, -1731.1]));
        assert!(near(s.gates[0].at.trans, [4611.0, 64.0, -1763.0]));
        assert!(near(s.gates[26].at.trans, [3809.0, 80.0, 3277.0]));
        let length = s.length();
        assert!(length > 8000.0 && length < 8700.0, "{length}");

        // Every event a free drive meets has its rivals' places (78 races on 2026-12-12; five
        // had none by the locator alone), the player's start near its route's path: the
        // four whose grid is away from the locator 58 m to 209 m along it, and
        // d4_sprintrace_21's, which places none, on the fallback grid.
        let free: Vec<_> = (crate::events::read(&store, None).unwrap().into_iter())
            .filter(|e| e.in_free_drive())
            .collect();
        assert!(free.len() >= 88, "{}", free.len());
        for e in &free {
            let r = Race::read(&store, &e.race).unwrap();
            let want = (r.racers as usize - 1).min(3);
            assert!(r.rival_slots().len() >= want, "{}: {:?}", e.race, r.slots);
            // The player's place: some grids' back rows stand up to 41 m behind where
            // the path begins.
            let at = r.start().trans;
            let off = (r.path.iter())
                .map(|p| dist(*p, at))
                .fold(f32::MAX, f32::min);
            assert!(off < 50.0, "{}: the start {off:.0} m off its path", e.race);
            // Facing along the path there, or as near it further on: some cross themselves.
            let (sin, cos) = r.heading().to_radians().sin_cos();
            let faces = r.path.windows(3).any(|w| {
                let (dx, dz) = (w[2][0] - w[0][0], w[2][2] - w[0][2]);
                dist(w[0], at) < off + 10.0 && dx * sin + dz * cos > 0.8 * dx.hypot(dz)
            });
            assert!(faces, "{}: starts facing {:.0}", e.race, r.heading());
        }
        let away = Race::read(&store, "d3_offroad_circuitrace_10").unwrap();
        let d = dist(away.grid.trans, away.start().trans);
        assert!((150.0..GRID_FAR).contains(&d), "{d}");
        let none = Race::read(&store, "d4_sprintrace_21").unwrap();
        assert_eq!(none.slots.len(), 4);
        assert!(dist(none.grid.trans, none.start().trans) < 10.0);

        // Every route partition: a grid and gates, nearly all facing the way the route
        // goes to them (`right` within 90° of the step): 2,741 of 2,841 on 2026-12-04,
        // from 2,486 in the lists' own order.
        let names = names(&store);
        assert!(names.len() > 100, "{}", names.len());
        let (mut read, mut gates, mut along, mut failed) = (0, 0, 0, Vec::new());
        let mut grids = std::collections::BTreeMap::new();
        let mut pathed = 0;
        let info = Info::read(&store).unwrap();
        let mut circuits = std::collections::BTreeMap::new();
        for n in &names {
            match Race::read_with(&store, n, &info) {
                Ok(r) => {
                    read += 1;
                    *grids.entry((r.slots.len(), r.racers)).or_insert(0) += 1;
                    pathed += usize::from(!r.path.is_empty());
                    if r.player >= r.slots.len().max(1) {
                        failed.push(format!("{n}: player in slot {}", r.player));
                    }
                    // Laps: circuits' (and drift trials' and autolog sprints'),
                    // never a sprint race's.
                    if n.contains("circuit") {
                        circuits
                            .entry(r.laps)
                            .or_insert_with(Vec::new)
                            .push(n.clone());
                    } else if n.contains("sprintrace") && r.laps != 1 {
                        failed.push(format!("{n}: {} laps", r.laps));
                    }
                    gates += r.gates.len();
                    let mut at = r.grid.trans;
                    for g in &r.gates {
                        along += usize::from(dot(sub(g.at.trans, at), g.at.right) > 0.0);
                        at = g.at.trans;
                    }
                }
                Err(e) => failed.push(format!("{n}: {e}")),
            }
        }
        eprintln!(
            "{read} of {} races read, {gates} gates, {along} met the way they face; circuits by laps {circuits:?}; (slots, racers): races {grids:?}; {pathed} with a path; failed: {failed:?}",
            names.len()
        );
        // On 2026-12-05: 19 circuits of 2 laps, 52 of 3, 3 of 4, and one of 1.
        let count = |laps| circuits.get(&laps).map_or(0, Vec::len);
        assert!(count(1) <= 1 && count(3) > 40, "{circuits:?}");
        // On 2026-12-05: 136 races on a grid of 4 or 6 slots (115 of 4 for 8 racers),
        // 13 on one, 11 on none placed by their locator.
        let multi: usize = (grids.iter())
            .filter(|((slots, _), _)| *slots > 1)
            .map(|(_, n)| n)
            .sum();
        assert!(multi > 120, "{grids:?}");
        // 154 of 157 with a path, on 2026-12-05.
        assert!(pathed > 150, "{pathed}");
        assert!(failed.is_empty(), "{failed:?}");
        assert!(along * 100 >= gates * 95, "{along} of {gates}");
    }
}
