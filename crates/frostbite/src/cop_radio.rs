//! The cops' radio: Heat's police voice-over, as its sentence database and wave banks
//! say. An event (`ROADBLOCK_SPIKE_STRIPS_HIT`) has sentences, each a run of phrases;
//! a phrase is a wave asset whose chunk holds many recorded lines back to back, and
//! whose res of the same name sorts them by selection keys (`patrol_car_ID`,
//! `day_or_night`, `city`), with fallback levels that drop the last key. Described in
//! `docs/FORMATS.md`, "The cops' radio".

use std::collections::HashMap;
use std::ops::Range;

use crate::audio::{Wave, decode_sps};
use crate::ebx::{Partition, Ref, Value, name_hash};
use crate::level::{class_ref, elements, field};
use crate::store::{Entries, Store};
use crate::{Result, bail};

/// The sentence database of a language's lines, `{l}` the language (`en`).
pub const LINES: &str = "audio/vo/cops/ctxtfiles/{l}/cops_{l}";

/// The selection keys nfsh gives a value, by name.
pub const PATROL_CAR: &str = "patrol_car_ID";
pub const DAY_OR_NIGHT: &str = "day_or_night";
pub const CITY: &str = "city";
/// The helicopter's lines are keyed by the lead unit, as a unit's by its patrol car.
pub const LEAD_UNIT: &str = "lead_unit_ID";
/// Why a patrol car is out of the pursuit (`LOST_PC`): its lines' banks take
/// [`FELL_BEHIND`] or [`TAKEN_OUT`] (no enum names them: read from the banks' keys,
/// `blost_fall_behind_out`'s and `blost_take_out`'s one value each); 0, the
/// default, leaves only the generic line.
pub const LOST_REASON: &str = "lost_reason";
pub const FELL_BEHIND: u32 = 1;
pub const TAKEN_OUT: u32 = 2;
/// The place keys nfsh gives a value, the player's heading, district and location
/// ([`Place`]), each through a table (`Key::mapped`).
pub const DIRECTION: &str = "direction_of_travel";
pub const DISTRICT: &str = "district_ID";
pub const LOCATION: &str = "location_ID";
/// The car's make, through a table of the cars' voice-over labels ([`Place::vehicle`]).
pub const VEHICLE: &str = "vehicle_ID";
/// The bits of a voice-over label's `NameHash` that `vehicle_ID` takes: its table holds
/// the hashes with the top bit clear (FORMATS "The car the radio names").
pub const VEHICLE_BITS: u32 = 0x7FFF_FFFF;
/// Every key nfsh gives a value ([`values_at`]): a wave keyed through a table by any
/// other (`road_ID`) isn't read.
const GIVEN: [&str; 9] = [
    PATROL_CAR,
    LEAD_UNIT,
    DAY_OR_NIGHT,
    CITY,
    LOST_REASON,
    DIRECTION,
    DISTRICT,
    LOCATION,
    VEHICLE,
];
/// `direction_of_travel`'s values, as its parameter description's enum names them.
pub const NORTH: u32 = 1;
pub const EAST: u32 = 2;
pub const SOUTH: u32 = 3;
pub const WEST: u32 = 4;
/// The key every bank's levels start with, which no parameter names: one value per
/// bank (0 in English's, 2 in German's pursuit lines), which it always takes.
pub const UNNAMED: u32 = 0xE6CE_A7B7;
/// `day_or_night`'s values, as its parameter description's enum names them.
pub const NIGHT: u32 = 1;
pub const DAY: u32 = 2;

/// A selection key of a level: its name hash, how many values it takes and the first;
/// a key through a table, the values it takes, rising (FORMATS "Keys through a
/// table").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub hash: u32,
    pub count: u32,
    pub min: u32,
    pub table: Vec<u32>,
}

impl Key {
    /// How many values it takes: the low 24 bits of the record's count.
    pub fn values(&self) -> u32 {
        self.count & 0xFF_FFFF
    }

    /// Whether its values go through a table: the count's top byte set, the width of
    /// the table's entries (the pursuit's direction, district and location keys).
    pub fn mapped(&self) -> bool {
        self.count >> 24 != 0
    }

    /// The group `value` falls in: its place in the table, or its offset from the
    /// first value; none when it isn't one the key takes.
    pub fn index(&self, value: u32) -> Option<usize> {
        if self.mapped() {
            self.table.iter().position(|&t| t == value)
        } else {
            let v = value.wrapping_sub(self.min);
            (v < self.values()).then_some(v as usize)
        }
    }
}

/// One level of a bank's selection: its keys (the last one varying fastest) and where
/// each of their combinations' rows start, the last entry the row count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Level {
    pub keys: Vec<Key>,
    pub bounds: Vec<u32>,
}

/// A wave asset's recorded lines and how they are selected: its chunk, each line's
/// SPS stream in it, the sorted rows' streams and the levels over the rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Bank {
    chunk: Vec<u8>,
    streams: Vec<Range<usize>>,
    rows: Vec<u32>,
    levels: Vec<Level>,
}

/// The dataset tag (`TESD`), the row table's stream column and the 24-byte field and
/// key records and 32-byte level records (FORMATS "The cops' radio").
const DATASET: &[u8; 4] = b"TESD";
const STREAM_COLUMN: u32 = 0x6AC4_E4EA;
const FIELD: usize = 24;
const LEVEL: usize = 32;
/// The most rows, levels and keys read: far above any bank's (89 rows, 3 levels).
const MOST_ROWS: usize = 4096;
const MOST_LEVELS: usize = 8;
const MOST_KEYS: usize = 8;
/// The most groups a level's keys make: far above any (60).
const MOST_GROUPS: usize = 65_536;

fn u16_at(d: &[u8], at: usize) -> Result<u32> {
    match d.get(at..at + 2) {
        Some(b) => Ok(u32::from(u16::from_le_bytes([b[0], b[1]]))),
        None => bail!("radio res: {at:#x} past its end"),
    }
}

fn u32_at(d: &[u8], at: usize) -> Result<u32> {
    match d.get(at..at + 4) {
        Some(b) => Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        None => bail!("radio res: {at:#x} past its end"),
    }
}

/// Each SPS stream of `chunk`, one after another: a header block, data blocks and an
/// end block each.
pub fn split_streams(chunk: &[u8]) -> Result<Vec<Range<usize>>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < chunk.len() {
        let start = at;
        if chunk[at] != 0x48 {
            bail!(
                "radio chunk: block {:#04x} at {at}, not a header",
                chunk[at]
            );
        }
        loop {
            let Some(b) = chunk.get(at..at + 4) else {
                bail!("radio chunk: a stream at {start} runs past the end");
            };
            let size = u32::from_be_bytes([0, b[1], b[2], b[3]]) as usize;
            if size < 4 {
                bail!("radio chunk: a block of {size} bytes at {at}");
            }
            at += size;
            if b[0] == 0x45 {
                break;
            }
        }
        if at > chunk.len() {
            bail!("radio chunk: a stream at {start} runs past the end");
        }
        out.push(start..at);
    }
    Ok(out)
}

impl Bank {
    /// The bank of a wave asset's `chunk` and its `res`.
    pub fn parse(chunk: Vec<u8>, res: &[u8]) -> Result<Self> {
        let streams = split_streams(&chunk)?;
        let (rows, levels) = selection(res)?;
        if let Some(r) = rows.iter().find(|&&r| r as usize >= streams.len()) {
            bail!("radio res: row stream {r}, the chunk has {}", streams.len());
        }
        Ok(Self {
            chunk,
            streams,
            rows,
            levels,
        })
    }

    pub fn len(&self) -> usize {
        self.streams.len()
    }

    pub fn is_empty(&self) -> bool {
        self.streams.is_empty()
    }

    /// The streams of the lines `value` selects (a key not given takes 0, as Heat's
    /// parameters default), and the level that found them: the first level whose
    /// keys' values are all in range and whose rows for them aren't empty.
    pub fn lines(&self, value: &dyn Fn(u32) -> u32) -> Option<(usize, Vec<u32>)> {
        'levels: for (k, level) in self.levels.iter().enumerate() {
            let mut group = 0usize;
            for key in &level.keys {
                let v = if key.hash == UNNAMED && key.values() == 1 {
                    Some(0)
                } else {
                    key.index(value(key.hash))
                };
                let Some(v) = v else { continue 'levels };
                group = group * key.values() as usize + v;
            }
            let (a, b) = (
                level.bounds[group] as usize,
                level.bounds[group + 1] as usize,
            );
            if a < b {
                return Some((k, self.rows[a..b].to_vec()));
            }
        }
        None
    }

    /// Whether its lines name a place: its first level has a key through a table.
    pub fn placed(&self) -> bool {
        (self.levels.first()).is_some_and(|l| l.keys.iter().any(Key::mapped))
    }

    /// Line `stream` decoded.
    pub fn decode(&self, stream: u32) -> Result<Wave> {
        match self.streams.get(stream as usize) {
            Some(r) => decode_sps(&self.chunk[r.clone()]),
            None => bail!("radio: no line {stream} of {}", self.streams.len()),
        }
    }
}

/// The row table's stream per row and its levels: the dataset holding the stream
/// column.
fn selection(d: &[u8]) -> Result<(Vec<u32>, Vec<Level>)> {
    if d.get(..4) != Some(b"SBle") {
        bail!("radio res: not a sound bank");
    }
    let mut from = 0;
    while let Some(k) = (d[from..].windows(4)).position(|w| w == DATASET) {
        let o = from + k;
        from = o + 4;
        let rows = u32_at(d, o + 0x38)? as usize;
        let (fields, levels) = (u16_at(d, o + 0x3C)? as usize, u16_at(d, o + 0x3E)? as usize);
        let (field_at, level_at) = (u16_at(d, o + 0x40)? as usize, u16_at(d, o + 0x42)? as usize);
        let key_at = u32_at(d, o + 0x44)? as usize;
        if rows > MOST_ROWS || levels > MOST_LEVELS {
            bail!("radio res: {rows} rows, {levels} levels");
        }
        let mut column = None;
        for f in 0..fields {
            let r = o + field_at + FIELD * f;
            if u32_at(d, r)? == STREAM_COLUMN {
                column = Some((u32_at(d, r + 4)?, u32_at(d, r + 8)?, u32_at(d, r + 16)?));
            }
        }
        let Some((ty, constant, at)) = column else {
            continue;
        };
        let width = (ty >> 24) as usize;
        let stream: Vec<u32> = match (at, width) {
            // Stored: one value per row, of 1, 2 or 4 bytes.
            (at, 1 | 2 | 4) if at != 0 => (0..rows)
                .map(|r| {
                    let p = at as usize + r * width;
                    match width {
                        1 => d.get(p).map(|&b| u32::from(b)).ok_or(()),
                        2 => u16_at(d, p).map_err(|_| ()),
                        _ => u32_at(d, p).map_err(|_| ()),
                    }
                })
                .collect::<std::result::Result<_, _>>()
                .map_err(|()| {
                    crate::Error("radio res: the stream column runs past the end".into())
                })?,
            // Not stored: each row its own stream, or one for all.
            (0, _) if ty & 0x00FF_FF00 == 0x0001_0100 => (0..rows as u32).collect(),
            (0, _) => vec![constant; rows],
            _ => bail!("radio res: a stream column of type {ty:#010x}"),
        };
        let mut out = Vec::new();
        for l in 0..levels {
            let r = o + level_at + LEVEL * l;
            let bounds_at = u32_at(d, r)? as usize;
            let packed = u32_at(d, r + 28)?;
            let (count, first) = ((packed >> 24) as usize, (packed & 0xFF_FFFF) as usize);
            if count > MOST_KEYS {
                bail!("radio res: a level of {count} keys");
            }
            let keys = (first..first + count)
                .map(|k| {
                    let at = o + key_at + FIELD * k;
                    let (count, min) = (u32_at(d, at + 4)?, u32_at(d, at + 8)?);
                    let table = if count >> 24 == 0 {
                        Vec::new()
                    } else {
                        table(d, at, count, min)?
                    };
                    Ok(Key {
                        hash: u32_at(d, at)?,
                        count,
                        min,
                        table,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            let groups = (keys.iter()).try_fold(1usize, |n, k| n.checked_mul(k.values() as usize));
            // More groups than rows is fine: a sparse key (a location of 15) leaves
            // some groups empty.
            let Some(groups) = groups.filter(|&g| (1..=MOST_GROUPS).contains(&g)) else {
                bail!("radio res: a level's keys make no groups over {rows} rows");
            };
            let bounds: Vec<u32> = if bounds_at == 0 {
                // No bounds: every group has the same rows, as many as the record says.
                let each = u32_at(d, r + 24)? as usize;
                if each * groups != rows {
                    bail!("radio res: {groups} groups of {each} rows, not {rows}");
                }
                (0..=groups).map(|g| (g * each) as u32).collect()
            } else {
                bounds(d, bounds_at, groups, rows)?
            };
            out.push(Level { keys, bounds });
        }
        if out.is_empty() {
            bail!("radio res: no levels");
        }
        return Ok((stream, out));
    }
    bail!("radio res: no row table")
}

/// The values of the key through a table whose record is at `at`: its count's low 24
/// bits entries at the record's fifth word, each the count's top byte wide and an
/// offset from the first value `min`, rising from 0 to the last value (the record's
/// fourth word).
fn table(d: &[u8], at: usize, count: u32, min: u32) -> Result<Vec<u32>> {
    let (width, n) = ((count >> 24) as usize, (count & 0xFF_FFFF) as usize);
    let (last, from) = (u32_at(d, at + 12)?, u32_at(d, at + 16)? as usize);
    if n == 0 || n > MOST_ROWS || ![1, 2, 4].contains(&width) {
        bail!("radio res: a table of {n} entries {width} bytes wide");
    }
    let entry = |k: usize| {
        let p = from + k * width;
        match width {
            1 => d.get(p).map(|&b| u32::from(b)).ok_or(()),
            2 => u16_at(d, p).map_err(|_| ()),
            _ => u32_at(d, p).map_err(|_| ()),
        }
    };
    let offsets: Vec<u32> = (0..n)
        .map(entry)
        .collect::<std::result::Result<_, _>>()
        .map_err(|()| crate::Error("radio res: a key's table runs past the end".into()))?;
    if offsets[0] != 0
        || offsets.windows(2).any(|w| w[0] >= w[1])
        || min.wrapping_add(offsets[n - 1]) != last
    {
        bail!("radio res: a key's table {offsets:?} from {min} to {last}");
    }
    Ok(offsets.iter().map(|o| min.wrapping_add(*o)).collect())
}

/// A level's bounds at `at`: `groups + 1` entries rising from 0 to `rows`, of a byte
/// each when that many rows fit one, else two.
fn bounds(d: &[u8], at: usize, groups: usize, rows: usize) -> Result<Vec<u32>> {
    let b: Vec<u32> = if rows < 256 {
        match d.get(at..at + groups + 1) {
            Some(b) => b.iter().map(|&x| u32::from(x)).collect(),
            None => bail!("radio res: bounds past the end"),
        }
    } else {
        (0..=groups)
            .map(|g| u16_at(d, at + 2 * g))
            .collect::<Result<_>>()?
    };
    if b[0] != 0 || b[groups] as usize != rows || b.windows(2).any(|w| w[0] > w[1]) {
        bail!("radio res: bounds {b:?} over {rows} rows");
    }
    Ok(b)
}

/// The cops' radio for some events: each event's sentences (each its waves' names, in
/// order) and the banks they name.
#[derive(Debug, Clone, Default)]
pub struct Radio {
    pub language: String,
    pub events: HashMap<String, Vec<Vec<String>>>,
    pub banks: HashMap<String, Bank>,
}

impl Radio {
    /// The radio of `events` in the first language, in nfsh's order, whose lines the
    /// store holds.
    pub fn read(store: &Store, events: &[&str]) -> Result<Self> {
        let mut last = None;
        for l in crate::plan::LANGUAGES {
            if store.ebx(&LINES.replace("{l}", l)).is_none() {
                continue;
            }
            match Self::read_in(store, l, events) {
                Ok(r) => return Ok(r),
                Err(e) => drop(last.get_or_insert(crate::Error(format!("{l}: {e}")))),
            }
        }
        Err(last.unwrap_or_else(|| crate::Error("no cops' radio lines in the store".into())))
    }

    /// The radio of `events` in `language`.
    pub fn read_in(store: &Store, language: &str, events: &[&str]) -> Result<Self> {
        let name = LINES.replace("{l}", language);
        let mut entries = store.entries()?;
        let Some(asset) = store.ebx(&name) else {
            bail!("no ebx named {name}");
        };
        let data = entries.read(asset.location)?;
        let p = Partition::parse(&data)?;
        // The event names, from the partition the group's events are in.
        let mut named: HashMap<[u8; 16], String> = HashMap::new();
        let mut sentences = HashMap::new();
        for i in &p.instances {
            if p.type_name(i.type_index) != "SentenceGroupEventData" {
                continue;
            }
            let o = p.object(i);
            let Ref::Import(e) = class_ref(&p, o, "SentenceEvent")? else {
                continue;
            };
            let Some(import) = p.imports.get(e) else {
                bail!("{name}: import {e} out of range");
            };
            if !named.contains_key(&import.instance) {
                named.extend(names(store, &mut entries, import.partition)?);
            }
            let Some(event) = named.get(&import.instance) else {
                continue;
            };
            if !events.contains(&event.as_str()) {
                continue;
            }
            let mut list = Vec::new();
            for s in elements(&p, o, "Sentences")? {
                let s = instance(&p, &s)?;
                let mut waves = Vec::new();
                for ph in elements(&p, s, "Phrases")? {
                    let ph = instance(&p, &ph)?;
                    let Ref::Import(w) = class_ref(&p, ph, "NewWave")? else {
                        bail!("{name}: a phrase with no wave");
                    };
                    let wave = (p.imports.get(w)).and_then(|i| store.partition_name(&i.partition));
                    match wave {
                        Some(w) => waves.push(localized(store, w, language)),
                        None => bail!("{name}: a phrase's wave isn't in the store"),
                    }
                }
                if !waves.is_empty() {
                    list.push(waves);
                }
            }
            sentences.insert(event.clone(), list);
        }
        // Each wave's res, read before its lines: a sentence naming a wave keyed first
        // through a table by a key nfsh gives no value (a street: not
        // `GIVEN`) is left out, and its lines aren't read.
        let given = GIVEN.map(name_hash);
        let mut reses: HashMap<String, Option<Vec<u8>>> = HashMap::new();
        for wave in sentences.values().flatten().flatten() {
            if reses.contains_key(wave) {
                continue;
            }
            let Some(res) = store.res(wave) else {
                bail!("{wave}: no res");
            };
            let res = entries.read(res.location)?;
            let (_, levels) = selection(&res).map_err(|e| crate::Error(format!("{wave}: {e}")))?;
            let followed = (levels[0].keys.iter()).all(|k| !k.mapped() || given.contains(&k.hash));
            reses.insert(wave.clone(), followed.then_some(res));
        }
        for list in sentences.values_mut() {
            list.retain(|s| s.iter().all(|w| matches!(reses.get(w), Some(Some(_)))));
        }
        if let Some(e) = (events.iter()).find(|e| sentences.get(**e).is_none_or(Vec::is_empty)) {
            bail!("{name}: no sentences for {e}");
        }
        let chunks = store.whole_chunks();
        let mut banks = HashMap::new();
        for wave in sentences.values().flatten().flatten() {
            if banks.contains_key(wave) {
                continue;
            }
            let Some(Some(res)) = reses.get(wave) else {
                bail!("{wave}: no res");
            };
            let chunk = crate::audio::variations(store, &mut entries, &chunks, wave, 1)
                .map_err(|e| crate::Error(format!("{wave}: {e}")))?
                .swap_remove(0);
            let bank = Bank::parse(chunk, res).map_err(|e| crate::Error(format!("{wave}: {e}")))?;
            banks.insert(wave.clone(), bank);
        }
        Ok(Self {
            language: language.to_owned(),
            events: sentences,
            banks,
        })
    }

    /// The sentences of `event` that can be said with `value`: those whose every wave
    /// has lines at its first level; if none, those whose every wave has lines at all,
    /// a place's at its first level.
    pub fn sayable(&self, event: &str, value: &dyn Fn(u32) -> u32) -> Vec<&[String]> {
        let Some(list) = self.events.get(event) else {
            return Vec::new();
        };
        let found = |w: &String| self.banks.get(w).and_then(|b| b.lines(value));
        let strict: Vec<&[String]> = (list.iter())
            .filter(|s| {
                s.iter()
                    .all(|w| found(w).is_some_and(|(level, _)| level == 0))
            })
            .map(Vec::as_slice)
            .collect();
        if !strict.is_empty() {
            return strict;
        }
        // Falling back never names a place: a wave keyed through a table (a heading,
        // district or location) counts only at its first level.
        let placed = |w: &String| (self.banks.get(w)).is_some_and(Bank::placed);
        (list.iter())
            .filter(|s| {
                s.iter()
                    .all(|w| found(w).is_some_and(|(level, _)| level == 0 || !placed(w)))
            })
            .map(Vec::as_slice)
            .collect()
    }

    /// One sentence of `event` said with `value`, its lines decoded one after another:
    /// a sentence and each wave's line drawn by `roll` (uniform in 0..1), never the
    /// line `last` holds for its wave (when it has another), which it then holds.
    pub fn say(
        &self,
        event: &str,
        value: &dyn Fn(u32) -> u32,
        roll: &mut dyn FnMut() -> f32,
        last: &mut HashMap<String, u32>,
    ) -> Result<Vec<Wave>> {
        let sayable = self.sayable(event, value);
        if sayable.is_empty() {
            bail!("radio: nothing to say for {event}");
        }
        let pick = |n: usize, u: f32| ((u * n as f32) as usize).min(n - 1);
        let sentence = sayable[pick(sayable.len(), roll())];
        let mut out = Vec::new();
        for wave in sentence {
            let Some(bank) = self.banks.get(wave) else {
                bail!("radio: no bank {wave}");
            };
            let Some((_, mut lines)) = bank.lines(value) else {
                bail!("radio: no lines of {wave}");
            };
            if lines.len() > 1
                && let Some(l) = last.get(wave)
            {
                lines.retain(|x| x != l);
            }
            let line = lines[pick(lines.len(), roll())];
            last.insert(wave.clone(), line);
            out.push(bank.decode(line)?);
        }
        Ok(out)
    }
}

/// The wave asset `wave` in `language`: every language's copy of a line has the same
/// partition, so the name the store finds for it may be another language's
/// (`content/de/bbusted` for `content/bbusted`). English is in `content/` itself, the
/// others in `content/<l>/`; a copy the store lacks keeps the name found.
fn localized(store: &Store, wave: &str, language: &str) -> String {
    let Some((folder, file)) = wave.rsplit_once('/') else {
        return wave.to_owned();
    };
    let base = match folder.rsplit_once('/') {
        Some((up, l)) if crate::plan::LANGUAGES.contains(&l) => up,
        _ => folder,
    };
    let want = if language == "en" {
        format!("{base}/{file}")
    } else {
        format!("{base}/{language}/{file}")
    };
    if store.ebx(&want).is_some() {
        want
    } else {
        wave.to_owned()
    }
}

/// Where the player is, as the radio's place keys take it: heading ([`NORTH`] to
/// [`WEST`]), district and location (their voice-over tags' `HashId`s); and the car
/// they drive, its voice-over label's `NameHash` (`vehicle::Car::voice`); 0 for none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Place {
    pub direction: u32,
    pub district: u32,
    pub location: u32,
    pub vehicle: u32,
}

/// The values of the selection keys nfsh gives, by name hash, others 0: the patrol
/// car (the lead unit too, for the helicopter's lines), day or night, the city.
pub fn values(patrol_car: u32, night: bool) -> impl Fn(u32) -> u32 {
    values_at(patrol_car, night, 0, Place::default())
}

/// [`values`], with why the patrol car is out of the pursuit ([`LOST_REASON`]).
pub fn values_lost(patrol_car: u32, night: bool, lost_reason: u32) -> impl Fn(u32) -> u32 {
    values_at(patrol_car, night, lost_reason, Place::default())
}

/// [`values_lost`], with where the player is.
pub fn values_at(
    patrol_car: u32,
    night: bool,
    lost_reason: u32,
    place: Place,
) -> impl Fn(u32) -> u32 {
    let (patrol, lead, dn, city, lost) = (
        name_hash(PATROL_CAR),
        name_hash(LEAD_UNIT),
        name_hash(DAY_OR_NIGHT),
        name_hash(CITY),
        name_hash(LOST_REASON),
    );
    let (direction, district, location, vehicle) = (
        name_hash(DIRECTION),
        name_hash(DISTRICT),
        name_hash(LOCATION),
        name_hash(VEHICLE),
    );
    move |h| {
        if h == patrol || h == lead {
            patrol_car
        } else if h == dn {
            if night { NIGHT } else { DAY }
        } else if h == city {
            1
        } else if h == lost {
            lost_reason
        } else if h == direction {
            place.direction
        } else if h == district {
            place.district
        } else if h == location {
            place.location
        } else if h == vehicle {
            place.vehicle & VEHICLE_BITS
        } else {
            0
        }
    }
}

/// An internal reference's instance's fields.
fn instance(p: &Partition, v: &Value) -> Result<crate::ebx::Object> {
    match v {
        Value::Class(Ref::Internal(k)) => match p.instances.get(*k) {
            Some(i) => Ok(p.object(i)),
            None => bail!("{}: instance {k} out of range", p.name),
        },
        other => bail!("{}: {other:?}, not an instance of its own", p.name),
    }
}

/// Every named instance of the partition `guid`, by its GUID: the sentence events.
fn names(
    store: &Store,
    entries: &mut Entries,
    guid: [u8; 16],
) -> Result<HashMap<[u8; 16], String>> {
    let Some(name) = store.partition_name(&guid) else {
        bail!("radio: a partition not in the store");
    };
    let Some(asset) = store.ebx(name) else {
        bail!("no ebx named {name}");
    };
    let data = entries.read(asset.location)?;
    let p = Partition::parse(&data)?;
    let mut out = HashMap::new();
    for i in &p.instances {
        let Some(g) = i.guid else { continue };
        if let Some(Value::String(Some(n))) = field(&p, p.object(i), "Name")? {
            out.insert(g, n.to_owned());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One SPS stream of `samples` 16-bit PCM samples at 48 kHz, mono.
    fn stream(samples: &[i16]) -> Vec<u8> {
        let mut s = vec![0x48, 0, 0, 12];
        let format: u32 = (2 << 24) | 48_000;
        s.extend(format.to_be_bytes());
        s.extend((samples.len() as u32).to_be_bytes());
        let size = 8 + 2 * samples.len();
        s.extend([0x44, (size >> 16) as u8, (size >> 8) as u8, size as u8]);
        s.extend((samples.len() as u32).to_be_bytes());
        s.extend(samples.iter().flat_map(|x| x.to_be_bytes()));
        s.extend([0x45, 0, 0, 4]);
        s
    }

    /// Where the test res keeps its keys' tables.
    const TABLES: usize = 0x3C0;

    /// A res of `rows` rows whose streams are `column` (a byte each), with a full
    /// level of `keys` over `bounds`, and a catch-all level.
    fn res(column: &[u8], keys: &[Key], bounds: &[u8]) -> Vec<u8> {
        let rows = column.len();
        let mut d = vec![0u8; 0x400];
        d[..4].copy_from_slice(b"SBle");
        let o = 0x40;
        d[o..o + 4].copy_from_slice(DATASET);
        let put =
            |d: &mut Vec<u8>, at: usize, v: u32| d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut d, o + 0x38, rows as u32);
        d[o + 0x3C] = 1; // fields
        d[o + 0x3E] = 2; // levels
        d[o + 0x40] = 0x48; // fields at
        d[o + 0x42] = 0x60; // levels at
        put(&mut d, o + 0x44, 0xA0); // keys at
        put(&mut d, o + 0x48, STREAM_COLUMN);
        put(&mut d, o + 0x4C, 0x0100_0202);
        put(&mut d, o + 0x48 + 16, 0x300);
        d[0x300..0x300 + rows].copy_from_slice(column);
        // The full level, then the catch-all of its first key.
        put(&mut d, o + 0x60, 0x380);
        put(&mut d, o + 0x60 + 28, (keys.len() as u32) << 24);
        put(&mut d, o + 0x80 + 28, (1 << 24) | keys.len() as u32);
        put(&mut d, o + 0x80 + 24, rows as u32);
        d[0x380..0x380 + bounds.len()].copy_from_slice(bounds);
        for (k, key) in keys.iter().chain(&keys[..1]).enumerate() {
            let at = o + 0xA0 + FIELD * k;
            put(&mut d, at, key.hash);
            put(&mut d, at + 4, key.count);
            put(&mut d, at + 8, key.min);
            if key.mapped() {
                // Its table: offsets from the first value, the count's top byte wide.
                let (width, from) = ((key.count >> 24) as usize, TABLES + 0x10 * k);
                put(&mut d, at + 12, *key.table.last().unwrap());
                put(&mut d, at + 16, from as u32);
                for (e, v) in key.table.iter().enumerate() {
                    let b = (v - key.min).to_le_bytes();
                    d[from + e * width..from + (e + 1) * width].copy_from_slice(&b[..width]);
                }
            }
        }
        d
    }

    fn bank() -> Bank {
        // Six lines; rows sorted by (always 0, patrol car 1..2, night 1 / day 2).
        let chunk: Vec<u8> = (0..6).flat_map(|k| stream(&[k as i16 * 100; 8])).collect();
        let keys = [
            Key {
                hash: UNNAMED,
                count: 1,
                min: 0,
                table: Vec::new(),
            },
            Key {
                hash: name_hash(PATROL_CAR),
                count: 2,
                min: 1,
                table: Vec::new(),
            },
            Key {
                hash: name_hash(DAY_OR_NIGHT),
                count: 2,
                min: 1,
                table: Vec::new(),
            },
        ];
        Bank::parse(chunk, &res(&[3, 0, 5, 1, 2, 4], &keys, &[0, 2, 2, 3, 6])).unwrap()
    }

    #[test]
    fn the_keys_hash_to_the_ids_the_data_names() {
        assert_eq!(name_hash(PATROL_CAR), 2_158_830_572);
        assert_eq!(name_hash(DAY_OR_NIGHT), 1_865_832_408);
        assert_eq!(name_hash(CITY), 0x7C70_E462);
    }

    #[test]
    fn a_chunk_splits_into_its_streams_and_each_decodes() {
        let b = bank();
        assert_eq!(b.len(), 6);
        assert_eq!(b.decode(4).unwrap().samples, vec![400; 8]);
        assert!(b.decode(6).is_err());
    }

    #[test]
    fn lines_are_selected_by_patrol_car_and_time_falling_back_when_none() {
        let b = bank();
        // Car 1 by night: rows 0..2; car 2 by night: row 2; by day: rows 3..6.
        assert_eq!(b.lines(&values(1, true)), Some((0, vec![3, 0])));
        assert_eq!(b.lines(&values(2, true)), Some((0, vec![5])));
        assert_eq!(b.lines(&values(2, false)), Some((0, vec![1, 2, 4])));
        // Car 1 has no day lines, nor is there a car 3: every line.
        assert_eq!(
            b.lines(&values(1, false)),
            Some((1, vec![3, 0, 5, 1, 2, 4]))
        );
        assert_eq!(b.lines(&values(3, true)).map(|l| l.0), Some(1));
    }

    #[test]
    fn a_key_through_a_table_takes_its_place_in_the_table_and_the_unnamed_key_its_one_value() {
        // Rows by (unnamed, its one value 2; the heading through a table of east and
        // west, a byte each): east's line, then west's two.
        let chunk: Vec<u8> = (0..3).flat_map(|k| stream(&[k as i16; 8])).collect();
        let keys = [
            Key {
                hash: UNNAMED,
                count: 1,
                min: 2,
                table: Vec::new(),
            },
            Key {
                hash: name_hash(DIRECTION),
                count: 0x0100_0002,
                min: EAST,
                table: vec![EAST, WEST],
            },
        ];
        assert!(keys[1].mapped() && keys[1].values() == 2 && !keys[0].mapped());
        let b = Bank::parse(chunk, &res(&[0, 1, 2], &keys, &[0, 1, 3])).unwrap();
        assert_eq!(b.levels[0].keys[1].table, [EAST, WEST]);
        let heading = |direction| Place {
            direction,
            ..Place::default()
        };
        let at = |p| values_at(1, true, 0, p);
        assert_eq!(b.lines(&at(heading(EAST))), Some((0, vec![0])));
        assert_eq!(b.lines(&at(heading(WEST))), Some((0, vec![1, 2])));
        // North isn't in the table, nor is no heading: the catch-all.
        assert_eq!(b.lines(&at(heading(NORTH))), Some((1, vec![0, 1, 2])));
        assert_eq!(b.lines(&values(1, true)), Some((1, vec![0, 1, 2])));
    }

    #[test]
    fn a_table_that_doesnt_rise_to_the_last_value_is_refused() {
        let chunk: Vec<u8> = (0..3).flat_map(|k| stream(&[k as i16; 8])).collect();
        let key = |table: Vec<u32>| Key {
            hash: name_hash(LOCATION),
            count: 0x0400_0002,
            min: 1000,
            table,
        };
        let unnamed = Key {
            hash: UNNAMED,
            count: 1,
            min: 0,
            table: Vec::new(),
        };
        let ok = res(&[0, 1, 2], &[unnamed, key(vec![1000, 9000])], &[0, 1, 3]);
        assert!(Bank::parse(chunk.clone(), &ok).is_ok());
        let mut bad = ok.clone();
        // The location key's second entry past the last value.
        bad[TABLES + 0x10 + 4] = 0xFF;
        assert!(Bank::parse(chunk, &bad).is_err());
    }

    #[test]
    fn a_sentence_is_said_from_lines_its_keys_select_never_the_same_line_twice_running() {
        let mut radio = Radio::default();
        radio.banks.insert("w".into(), bank());
        radio.events.insert("E".into(), vec![vec!["w".into()]]);
        let (mut seed, mut last) = (7u32, HashMap::new());
        let mut roll = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32
        };
        let mut previous = None;
        for _ in 0..50 {
            let said = radio
                .say("E", &values(2, false), &mut roll, &mut last)
                .unwrap();
            let line = said[0].samples[0] / 100;
            assert!([1, 2, 4].contains(&line), "{line}");
            assert_ne!(Some(line), previous);
            previous = Some(line);
        }
        assert!(
            radio
                .say("F", &values(2, false), &mut roll, &mut last)
                .is_err()
        );
    }

    #[test]
    fn a_bad_res_is_refused() {
        let chunk = stream(&[0; 4]);
        assert!(Bank::parse(chunk.clone(), b"nope").is_err());
        let keys = [Key {
            hash: 1,
            count: 2,
            min: 1,
            table: Vec::new(),
        }];
        // Bounds not reaching the rows, and a row naming a stream the chunk lacks.
        assert!(Bank::parse(chunk.clone(), &res(&[0], &keys, &[0, 0, 0])).is_err());
        assert!(Bank::parse(chunk, &res(&[1], &keys, &[0, 1, 1])).is_err());
    }

    /// The roadblock events' sentences read and every line of their banks decodes,
    /// from the store `NFSH_STORE` points at.
    #[test]
    fn reads_and_decodes_the_roadblock_lines_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let events = [
            "ROADBLOCK_SPIKE_STRIPS_SETUP",
            "ROADBLOCK_SPIKE_STRIPS_HIT",
            "ROADBLOCK_SPIKE_STRIPS_AVOIDED",
            "ROADBLOCK_PROPS_SETUP",
            "ROADBLOCK_PROPS_HIT_SLOWED",
            "ROADBLOCK_PROPS_HIT_STILL_GOING",
            "ROADBLOCK_PROPS_AVOIDED",
            "ROADBLOCK_STATIC_SETUP",
            "ROADBLOCK_STATIC_HIT",
            "ROADBLOCK_STATIC_AVOIDED",
        ];
        let radio = Radio::read(&store, &events).unwrap();
        assert_eq!(radio.language, "en");
        // English's own lines, not another language's copy of the same partition.
        assert!(
            (radio.banks.keys()).all(|w| w.rsplit_once('/').unwrap().0 == "audio/vo/cops/content"),
            "{:?}",
            radio.banks.keys()
        );
        let hit = &radio.events["ROADBLOCK_SPIKE_STRIPS_HIT"];
        assert_eq!(hit.len(), 2);
        assert_eq!(
            hit[0].last().unwrap(),
            "audio/vo/cops/content/broadblock_spike_strips_hit"
        );
        assert_eq!(radio.events["ROADBLOCK_PROPS_SETUP"].len(), 4);
        assert_eq!(
            radio.banks["audio/vo/cops/content/broadblock_spike_strips_hit"].len(),
            77
        );
        for (name, bank) in &radio.banks {
            for k in 0..bank.len() as u32 {
                let w = bank.decode(k).unwrap_or_else(|e| panic!("{name} {k}: {e}"));
                let seconds = w.samples.len() as f32 / w.rate as f32;
                assert!(
                    w.rate == 48_000 && (0.2..12.0).contains(&seconds),
                    "{name} {k}"
                );
            }
        }
        // Every car's lines by night and day; in the city the highway patrol's
        // setup sentences aren't said.
        for car in 1..=4 {
            for night in [true, false] {
                for e in events {
                    assert!(!radio.sayable(e, &values(car, night)).is_empty(), "{e}");
                }
            }
        }
        let setup = radio.sayable("ROADBLOCK_PROPS_SETUP", &values(1, true));
        assert!(
            setup
                .iter()
                .all(|s| !s.iter().any(|w| w.contains("highway")))
        );
        assert_eq!(setup.len(), 2);
        // A line picked by its keys is a car's own: car 1's night lines are its rows.
        let b = &radio.banks["audio/vo/cops/content/broadblock_spike_strips_hit"];
        assert_eq!(
            b.lines(&values(1, true)).map(|(l, s)| (l, s.len())),
            Some((0, 10))
        );
    }

    /// The pursuit's events: their sentences read, those naming a street left out,
    /// every line decoded, each sayable by every car by night and day.
    #[test]
    fn reads_and_decodes_the_pursuit_lines_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let events = [
            "PURSUIT_START_GENERIC",
            "PURSUIT_START_AFTER_SEARCH",
            "SEARCH_STARTED",
            "BUSTED_GENERIC",
            "ESCAPED_GENERIC",
            "PATROL_CAR_ARRIVED",
            "PATROL_CAR_DISABLED",
            "HELICOPTER_DISPATCHED",
            "HELICOPTER_ARRIVES",
            "HELICOPTER_DEPARTS",
        ];
        let radio = Radio::read(&store, &events).unwrap();
        // Every one of the 19 pursuit start sentences is kept: the two generic ones,
        // eight naming the heading and the location or district, eight adding the
        // car's make, and the night's naming the make alone.
        assert_eq!(radio.events["PURSUIT_START_GENERIC"].len(), 19);
        assert_eq!(radio.events["SEARCH_STARTED"].len(), 9);
        // Every line is English's own, in `content/` itself.
        assert!(
            (radio.banks.keys()).all(|w| w.rsplit_once('/').unwrap().0 == "audio/vo/cops/content"),
            "{:?}",
            radio.banks.keys()
        );
        assert!(
            !radio.banks.keys().any(|w| w.contains("street")),
            "{:?}",
            radio.banks.keys()
        );
        for (name, bank) in &radio.banks {
            for k in 0..bank.len() as u32 {
                let w = bank.decode(k).unwrap_or_else(|e| panic!("{name} {k}: {e}"));
                let seconds = w.samples.len() as f32 / w.rate as f32;
                // The loudhailer's clicks are the shortest, about a tenth of a
                // second, and recorded at 44.1 kHz.
                assert!(
                    [44_100, 48_000].contains(&w.rate) && (0.05..12.0).contains(&seconds),
                    "{name} {k}: {seconds} s at {} Hz",
                    w.rate
                );
            }
        }
        for car in 1..=4 {
            for night in [true, false] {
                for e in events {
                    let s = radio.sayable(e, &values(car, night));
                    assert!(!s.is_empty(), "{e} car {car} night {night}");
                    let mut last = HashMap::new();
                    let mut x = 0.3f32;
                    let mut roll = || {
                        x = (x + 0.37).fract();
                        x
                    };
                    assert!(
                        radio
                            .say(e, &values(car, night), &mut roll, &mut last)
                            .is_ok()
                    );
                }
            }
        }
        // The night's start is dispatch's night line; the day's, the day line.
        let night = radio.sayable("PURSUIT_START_GENERIC", &values(1, true));
        assert!(night.iter().all(|s| s.last().unwrap().ends_with("_night")));
        let day = radio.sayable("PURSUIT_START_GENERIC", &values(1, false));
        assert!(day.iter().all(|s| !s.last().unwrap().ends_with("_night")));
        let bytes: usize = radio.banks.values().map(|b| b.chunk.len()).sum();
        // About 66 MiB of compressed lines kept (the cars' makes 23 of them), the
        // streets' unread.
        eprintln!("pursuit lines: {bytes} bytes");
        assert!(bytes < 72 << 20, "{bytes}");
        // Car 1's night lines are found at the first level.
        let b = &radio.banks["audio/vo/cops/content/bbusted"];
        assert_eq!(b.lines(&values(1, true)).map(|(l, _)| l), Some(0));
    }

    /// The place lines: for every district and location Heat outlines, and every
    /// heading, the pursuit's start by day and the busting run out's location update
    /// say them, the heading's own recordings (east and west `_st`, north and south
    /// `_th`); with no place, none is said.
    #[test]
    fn says_the_players_heading_and_district_or_location() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let places = crate::places::Places::read(&store).unwrap();
        let events = ["PURSUIT_START_GENERIC", "BUSTING_FAILED_LOCATION_UPDATE_P2"];
        let radio = Radio::read(&store, &events).unwrap();
        let named = |s: &[String], what: &str| s.iter().any(|w| w.contains(what));
        let (mut missing, mut heard) = (Vec::new(), std::collections::HashSet::new());
        for (list, what) in [
            (&places.districts, "district"),
            (&places.locations, "location"),
        ] {
            for p in list {
                for direction in [NORTH, EAST, SOUTH, WEST] {
                    let place = match what {
                        "district" => Place {
                            direction,
                            district: p.tag,
                            ..Place::default()
                        },
                        _ => Place {
                            direction,
                            location: p.tag,
                            ..Place::default()
                        },
                    };
                    let half = if [EAST, WEST].contains(&direction) {
                        "_st"
                    } else {
                        "_th"
                    };
                    for e in events {
                        for night in [true, false] {
                            let v = values_at(1, night, 0, place);
                            let said = radio.sayable(e, &v);
                            let placed: Vec<_> = said.iter().filter(|s| named(s, what)).collect();
                            if placed.is_empty() {
                                missing.push(format!("{e} {} {direction} {night}", p.name));
                                continue;
                            }
                            heard.insert(p.tag);
                            assert!(
                                placed.iter().all(|s| (s.iter())
                                    .filter(|w| w.contains("direction"))
                                    .all(|w| w.contains(half))),
                                "{e} {} {direction}: {placed:?}",
                                p.name
                            );
                            let mut x = 0.1f32;
                            let mut roll = || {
                                x = (x + 0.61).fract();
                                x
                            };
                            radio.say(e, &v, &mut roll, &mut HashMap::new()).unwrap();
                        }
                    }
                }
            }
        }
        // Every place is said with every heading, but for the start by night: its
        // one night sentence is generic.
        assert_eq!(heard.len(), places.districts.len() + places.locations.len());
        assert_eq!(missing.len(), heard.len() * 4, "{missing:#?}");
        assert!(
            (missing.iter())
                .all(|m| m.starts_with("PURSUIT_START_GENERIC ") && m.ends_with(" true")),
            "{missing:#?}"
        );
        // No place: the start's generic sentences alone, and no location update.
        let none = values_at(1, false, 0, Place::default());
        let start = radio.sayable("PURSUIT_START_GENERIC", &none);
        assert!(!start.is_empty() && start.iter().all(|s| !named(s, "direction")));
        assert!(
            radio
                .sayable("BUSTING_FAILED_LOCATION_UPDATE_P2", &none)
                .is_empty()
        );
        // A heading with no district or location is no place either.
        let heading = values_at(
            1,
            false,
            0,
            Place {
                direction: EAST,
                ..Place::default()
            },
        );
        assert!(
            radio
                .sayable("BUSTING_FAILED_LOCATION_UPDATE_P2", &heading)
                .is_empty()
        );
    }

    /// The start names the car's make: the cars' voice-over labels, read from their
    /// vehicle partitions, through `vehicle_ID`'s table; by day after the heading and
    /// place, by night alone. The career's BMW (`BMW_M3`) is in it; the GT-R
    /// (`Nissan_GT_R`, unlike its Nismo) isn't and keeps the other sentences.
    #[test]
    fn names_the_cars_make_through_its_voice_over_label() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let mut entries = store.entries().unwrap();
        let mut label = |car: &str| {
            let name = format!("vehicles/player/{car}/{car}");
            let data = entries.read(store.ebx(&name).unwrap().location).unwrap();
            crate::vehicle::voice_label(&store, &Partition::parse(&data).unwrap())
        };
        let bmw = label("car_bmw_m3e30evo2_1988").unwrap();
        let gtr = label("car_nissan_gtr_2017").unwrap();
        assert_eq!((bmw, gtr), (2_641_076_732, 2_235_871_436));
        let radio = Radio::read(&store, &["PURSUIT_START_GENERIC"]).unwrap();
        let places = crate::places::Places::read(&store).unwrap();
        let district = places.districts[0].tag;
        let makes = |vehicle: u32, night: bool, district: u32| {
            let place = Place {
                direction: EAST,
                district,
                vehicle,
                ..Place::default()
            };
            let v = values_at(1, night, 0, place);
            let said = radio.sayable("PURSUIT_START_GENERIC", &v);
            assert!(!said.is_empty());
            let mut x = 0.3f32;
            let mut roll = || {
                x = (x + 0.37).fract();
                x
            };
            radio
                .say("PURSUIT_START_GENERIC", &v, &mut roll, &mut HashMap::new())
                .unwrap();
            (said.iter())
                .filter(|s| s.iter().any(|w| w.contains("vehicle")))
                .count()
        };
        assert!(makes(bmw, false, district) > 0, "the BMW's make by day");
        assert_eq!(makes(bmw, false, 0), 0, "by day only after the place");
        assert_eq!(makes(bmw, true, 0), 1, "by night alone");
        for night in [false, true] {
            assert_eq!(makes(gtr, night, district), 0, "the GT-R has no lines");
            assert_eq!(makes(0, night, district), 0, "no car, no make");
        }
        // The bank's table is the labels' hashes with the top bit clear.
        let bank = (radio.banks.iter())
            .find(|(w, _)| w.ends_with("vpursuit_start_vehicle"))
            .map(|(_, b)| b)
            .unwrap();
        let key = (bank.levels[0].keys.iter())
            .find(|k| k.hash == name_hash(VEHICLE))
            .unwrap();
        assert_eq!(key.table.len(), 98);
        assert!(key.index(bmw & VEHICLE_BITS).is_some() && key.index(gtr & VEHICLE_BITS).is_none());
    }

    /// The pursuit's later moments: busting, the busting run out, a heat level up, a
    /// patrol car lost (by why), and the cops' collisions; every line decoded, each
    /// sayable by every car by night and day, a lost car's lines by its reason.
    #[test]
    fn reads_the_pursuits_moments_and_a_lost_car_by_its_reason() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let events = [
            "BUSTING",
            "BUSTING_FAILED",
            "ESCALATION",
            "LOST_PC",
            "COLLISION_COP_HEAD_ON",
            "COLLISION_COP_SIDE",
            "COLLISION_PLAYER_TO_COP_AGGRESSION",
            "COLLISION_COP_TO_PLAYER_AGGRESSION",
            "COLLISION_HEALTH_LOW_COP",
        ];
        let radio = Radio::read(&store, &events).unwrap();
        assert_eq!(radio.events["LOST_PC"].len(), 3);
        for (name, bank) in &radio.banks {
            for k in 0..bank.len() as u32 {
                let w = bank.decode(k).unwrap_or_else(|e| panic!("{name} {k}: {e}"));
                let seconds = w.samples.len() as f32 / w.rate as f32;
                assert!(
                    [44_100, 48_000].contains(&w.rate) && (0.05..12.0).contains(&seconds),
                    "{name} {k}: {seconds} s at {} Hz",
                    w.rate
                );
            }
        }
        for car in 1..=4 {
            for night in [true, false] {
                for e in events {
                    for reason in [0, FELL_BEHIND, TAKEN_OUT] {
                        let v = values_lost(car, night, reason);
                        let mut last = HashMap::new();
                        let mut roll = || 0.5;
                        let said = radio.say(e, &v, &mut roll, &mut last);
                        assert!(said.is_ok(), "{e} car {car} night {night} reason {reason}");
                    }
                }
            }
        }
        // A lost car's sentences: the generic one, and its reason's.
        let lost = |reason| -> Vec<String> {
            let v = values_lost(2, true, reason);
            let mut s: Vec<String> = (radio.sayable("LOST_PC", &v).iter())
                .map(|s| s.last().unwrap().rsplit('/').next().unwrap().to_owned())
                .collect();
            s.sort();
            s
        };
        assert_eq!(lost(0), ["blost_generic"]);
        assert_eq!(
            lost(FELL_BEHIND),
            ["blost_fall_behind_out", "blost_generic"]
        );
        assert_eq!(lost(TAKEN_OUT), ["blost_generic", "blost_take_out"]);
        let bytes: usize = radio.banks.values().map(|b| b.chunk.len()).sum();
        eprintln!("moments' lines: {bytes} bytes");
        assert!(bytes < 32 << 20, "{bytes}");
    }

    #[test]
    fn the_lost_reason_is_given_with_the_car_and_the_time() {
        let v = values_lost(3, false, TAKEN_OUT);
        assert_eq!(v(name_hash(LOST_REASON)), TAKEN_OUT);
        assert_eq!(v(name_hash(PATROL_CAR)), 3);
        assert_eq!(v(name_hash(DAY_OR_NIGHT)), DAY);
        assert_eq!(values(3, false)(name_hash(LOST_REASON)), 0);
    }
}
