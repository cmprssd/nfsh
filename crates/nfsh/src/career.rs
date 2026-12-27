//! The player's career: bank, rep and the cars owned, kept in nfsh's own small save
//! file (`~/.nfsh/career.txt`, or `$NFSH_SAVE`) and earned by Heat's progression
//! values ([`frostbite::progression`]): a race finished pays its level's bank and rep,
//! an escape its level's rep, a bust costs the base fine. By night the heat carries from
//! one pursuit to the next and an escape's rep waits unbanked, banked with the heat
//! level's bonus at a safehouse (`nfsh career STORE bank`) or when the night ends, and
//! lost to a bust ([`Career::escaped`], [`Career::bank`], [`Career::busted`]).
//!
//! The file is text, one `key value` a line (`bank 11000`, `rep 1000`, `car
//! car_nissan_gtr_2017`, `driven car_nissan_gtr_2017`, and by night `heat 3400` and
//! `unbanked 1200`, and a car's exhaust customisation when it isn't stock, `exhaust
//! car_nissan_gtr_2017 10 0 3 0`, [`Exhaust`], and each part bought for a car, `part
//! car_nissan_gtr_2017 brakes items/performanceitems/brakes/brakes_3`); written whole to a temporary file and renamed over the old
//! one, so a crash mid-write leaves the last save. A file that can't be read starts a
//! new career, saying so, and is kept beside as `.bad` rather than overwritten.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use frostbite::fitting::Bought;
use frostbite::heat::Heat;
use frostbite::parts::{Item, Kind, Stock};
use frostbite::progression::{Offer, Payout, Progression};
use frostbite::store::Store;

/// What a career holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Save {
    pub bank: i64,
    pub rep: i64,
    /// The cars owned, by name, in the order bought; never empty once started.
    pub cars: Vec<String>,
    /// The car last driven, if one was.
    pub driven: Option<String>,
    /// The heat score the night's pursuits have built, carried into the next one.
    pub heat: i64,
    /// The night's rep not yet banked.
    pub unbanked: i64,
    /// Each owned car's exhaust customisation, those not stock.
    pub exhausts: BTreeMap<String, Exhaust>,
    /// The parts bought for each owned car and on it, for those that aren't all stock.
    pub parts: BTreeMap<String, Bought>,
}

/// A car's exhaust customisation: Heat's four settings (its `ExhaustCustom_…`
/// tweakables, which the engine graph takes as `IN_ExhaustCustom…`), each in
/// [`Exhaust::STEPS`] steps from 0 (stock) to 1. Heat's own steps aren't in the data
/// read: tenths (decided by Claude).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Exhaust {
    /// The steps of each setting, in [`Exhaust::NAMES`]' order.
    pub steps: [u8; 4],
}

impl Exhaust {
    pub const STEPS: u8 = 10;
    /// The settings: how often it pops and backfires (`Overrun`), which of the noise
    /// tiers it plays (`Timbre`), its EQ's frequencies (`Tone`) and its resonance.
    pub const NAMES: [&str; 4] = ["OVERRUN", "TIMBRE", "TONE", "RESONANCE"];

    /// Setting `k`, 0 to 1.
    pub fn value(&self, k: usize) -> f32 {
        f32::from(self.steps.get(k).copied().unwrap_or(0).min(Self::STEPS)) / f32::from(Self::STEPS)
    }

    /// Moves setting `k` `by` steps, held at 0 and [`Exhaust::STEPS`].
    pub fn step(&mut self, k: usize, by: i32) {
        if let Some(s) = self.steps.get_mut(k) {
            *s = (i32::from(*s) + by).clamp(0, i32::from(Self::STEPS)) as u8;
        }
    }

    pub fn is_stock(&self) -> bool {
        self.steps == [0; 4]
    }
}

/// The longest save file read: a few hundred cars with all their parts at most.
const MAX_BYTES: u64 = 1024 * 1024;

impl Save {
    /// A new career: Heat's opening bank, no rep, and `car`.
    pub fn new(p: &Progression, car: &str) -> Self {
        Self {
            bank: p.initial_bank.max(0),
            rep: 0,
            cars: vec![car.to_string()],
            driven: None,
            heat: 0,
            unbanked: 0,
            exhausts: BTreeMap::new(),
            parts: BTreeMap::new(),
        }
    }

    /// The parts bought for `car` and on it.
    pub fn bought(&self, car: &str) -> Bought {
        self.parts.get(car).cloned().unwrap_or_default()
    }

    /// Buys `item` at `level` for `car`, which has the parts `on` and takes what `stock`
    /// says, and puts it on. Bought parts it replaces are sold for their sell price, an
    /// engine's own with it (decided by Claude); a stock part is put back for nothing.
    /// Returns what it cost, less what was sold.
    pub fn buy_part(
        &mut self,
        level: u32,
        car: &str,
        stock: &Stock,
        on: &[Item],
        item: &Item,
    ) -> Result<i64, String> {
        let name = item.name.rsplit('/').next().unwrap_or(&item.name);
        if !self.owns(car) {
            return Err(format!("{car}: not owned"));
        }
        let parts = self.bought(car);
        let own = is_own(stock, item);
        if on.iter().any(|i| i.name == item.name) {
            return Err(format!("{name}: on the car already"));
        }
        if !own {
            if !item.sold || !stock.takes(item) {
                return Err(format!("{name}: not sold for {car}"));
            }
            if i64::from(level) < item.unlocks_at {
                return Err(format!(
                    "{name}: unlocks at level {}, the career is at {level}",
                    item.unlocks_at
                ));
            }
        }
        let back: i64 = (on.iter())
            .filter(|i| replaces(item, i.kind) && parts.get(&i.kind) == Some(&i.name))
            .map(|i| i.sell.max(0))
            .sum();
        let cost = if own { 0 } else { item.buy.max(0) } - back;
        if cost > self.bank {
            return Err(format!(
                "{name}: costs ${cost}, the bank holds ${}",
                self.bank
            ));
        }
        let parts = with_part(&parts, stock, item);
        self.bank -= cost;
        if parts.is_empty() {
            self.parts.remove(car);
        } else {
            self.parts.insert(car.to_string(), parts);
        }
        Ok(cost)
    }

    /// `car`'s exhaust customisation; stock when none is kept.
    pub fn exhaust(&self, car: &str) -> Exhaust {
        self.exhausts.get(car).copied().unwrap_or_default()
    }

    /// Keeps `car`'s exhaust customisation (stock forgets it); refused when the car
    /// isn't owned.
    pub fn set_exhaust(&mut self, car: &str, e: Exhaust) -> Result<(), String> {
        if !self.owns(car) {
            return Err(format!("{car}: not owned"));
        }
        if e.is_stock() {
            self.exhausts.remove(car);
        } else {
            self.exhausts.insert(car.to_string(), e);
        }
        Ok(())
    }

    /// A new career started with the starter `car`: refused when a career is kept
    /// (`kept`) or `car` isn't one of Heat's starters.
    pub fn start(p: &Progression, kept: bool, car: &str) -> Result<Self, String> {
        if kept {
            return Err("a career is kept already; move its save aside to start anew".into());
        }
        let Some(o) = p.starter(car) else {
            let names: Vec<&str> = p.starters.iter().map(|o| o.car.as_str()).collect();
            return Err(format!(
                "{car}: not a starter car (the starters: {})",
                names.join(", ")
            ));
        };
        Ok(Self::new(p, &o.car))
    }

    pub fn owns(&self, car: &str) -> bool {
        self.cars.iter().any(|c| c.eq_ignore_ascii_case(car))
    }

    /// The car driven when none is asked for: the last driven, if still owned, else
    /// the first owned.
    pub fn car(&self) -> &str {
        (self.driven.as_deref())
            .filter(|d| self.owns(d))
            .unwrap_or(&self.cars[0])
    }

    /// Buys `car` from the dealership at `level`: refused when it isn't sold, is
    /// owned already, unlocks at a later level or costs more than the bank holds.
    pub fn buy<'p>(
        &mut self,
        p: &'p Progression,
        level: u32,
        car: &str,
    ) -> Result<&'p Offer, String> {
        let o = p
            .offer(car)
            .ok_or_else(|| format!("{car}: the dealership doesn't sell it"))?;
        if self.owns(&o.car) {
            return Err(format!("{}: owned already", o.car));
        }
        if level < o.unlocks_at {
            return Err(format!(
                "{}: unlocks at level {}, the career is at {level}",
                o.car, o.unlocks_at
            ));
        }
        if o.buy > self.bank {
            return Err(format!(
                "{}: costs ${}, the bank holds ${}",
                o.car, o.buy, self.bank
            ));
        }
        self.bank -= o.buy;
        self.cars.push(o.car.clone());
        Ok(o)
    }

    /// Sells `car` back to the dealership for its sell price: refused when it isn't
    /// owned, the dealership doesn't buy it, or it is the last car.
    pub fn sell<'p>(&mut self, p: &'p Progression, car: &str) -> Result<&'p Offer, String> {
        let Some(at) = self.cars.iter().position(|c| c.eq_ignore_ascii_case(car)) else {
            return Err(format!("{car}: not owned"));
        };
        if self.cars.len() == 1 {
            return Err(format!("{car}: the last car can't be sold"));
        }
        let o = p
            .car(car)
            .ok_or_else(|| format!("{car}: the dealership doesn't buy it"))?;
        let sold = self.cars.remove(at);
        if self.driven.as_deref() == Some(sold.as_str()) {
            self.driven = None;
        }
        self.exhausts.remove(&sold);
        self.parts.remove(&sold);
        self.bank = self.bank.saturating_add(o.sell.max(0));
        Ok(o)
    }

    pub fn to_text(&self) -> String {
        let mut s = format!("# nfsh career\nbank {}\nrep {}\n", self.bank, self.rep);
        for c in &self.cars {
            s += &format!("car {c}\n");
        }
        if let Some(d) = &self.driven {
            s += &format!("driven {d}\n");
        }
        if self.heat > 0 || self.unbanked > 0 {
            s += &format!("heat {}\nunbanked {}\n", self.heat, self.unbanked);
        }
        for (car, e) in &self.exhausts {
            let [a, b, c, d] = e.steps;
            s += &format!("exhaust {car} {a} {b} {c} {d}\n");
        }
        for (car, parts) in &self.parts {
            for (kind, item) in parts {
                s += &format!("part {car} {} {item}\n", kind.key());
            }
        }
        s
    }

    /// Parses a save; any line it doesn't understand, a negative or missing bank or
    /// rep, a negative heat or unbanked rep, or no car, is an error (no heat or
    /// unbanked rep is none).
    pub fn parse(text: &str) -> Result<Self, String> {
        let (mut bank, mut rep, mut cars, mut driven) = (None, None, Vec::new(), None);
        let (mut heat, mut unbanked) = (0, 0);
        let mut exhausts = BTreeMap::new();
        let mut parts: BTreeMap<String, Bought> = BTreeMap::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let bad = || format!("line {}: {line:?}", n + 1);
            let (key, value) = line.split_once(' ').ok_or_else(bad)?;
            let value = value.trim();
            match key {
                "bank" | "rep" => {
                    let v: i64 = value.parse().map_err(|_| bad())?;
                    if v < 0 {
                        return Err(bad());
                    }
                    *(if key == "bank" { &mut bank } else { &mut rep }) = Some(v);
                }
                "heat" | "unbanked" => {
                    let v: i64 = value.parse().map_err(|_| bad())?;
                    if v < 0 {
                        return Err(bad());
                    }
                    *(if key == "heat" {
                        &mut heat
                    } else {
                        &mut unbanked
                    }) = v;
                }
                "car" if is_name(value) => cars.push(value.to_string()),
                "driven" if is_name(value) => driven = Some(value.to_string()),
                "exhaust" => {
                    let (car, e) = parse_exhaust(value).ok_or_else(bad)?;
                    exhausts.insert(car.to_string(), e);
                }
                "part" => {
                    let (car, kind, item) = parse_part(value).ok_or_else(bad)?;
                    (parts.entry(car.to_string()).or_default()).insert(kind, item.to_string());
                }
                _ => return Err(bad()),
            }
        }
        match (bank, rep) {
            (Some(bank), Some(rep)) if !cars.is_empty() => {
                // A car no longer owned forgets its exhaust; stock needs no line.
                exhausts.retain(|car, e: &mut Exhaust| cars.contains(car) && !e.is_stock());
                parts.retain(|car, _| cars.contains(car));
                Ok(Self {
                    bank,
                    rep,
                    cars,
                    driven,
                    heat,
                    unbanked,
                    exhausts,
                    parts,
                })
            }
            _ => Err("bank, rep or a car missing".into()),
        }
    }
}

/// Whether `item` is the part a car that takes `stock` came with.
pub fn is_own(stock: &Stock, item: &Item) -> bool {
    match item.kind {
        Kind::Engine => stock.engine.as_ref() == Some(&item.name),
        kind => stock.part(kind).is_some_and(|i| i.name == item.name),
    }
}

/// Whether putting `item` on takes off the part of `kind`.
fn replaces(item: &Item, kind: Kind) -> bool {
    kind == item.kind || (item.kind == Kind::Engine && kind.in_engine())
}

/// The parts `bought` for a car that takes `stock`, with `item` put on.
pub fn with_part(bought: &Bought, stock: &Stock, item: &Item) -> Bought {
    let mut parts = bought.clone();
    parts.retain(|kind, _| !replaces(item, *kind));
    if !is_own(stock, item) {
        parts.insert(item.kind, item.name.clone());
    }
    parts
}

/// An `exhaust` line's value: a car and its four settings' steps, each at most
/// [`Exhaust::STEPS`].
fn parse_exhaust(value: &str) -> Option<(&str, Exhaust)> {
    let mut words = value.split_whitespace();
    let car = words.next().filter(|c| is_name(c))?;
    let mut steps = [0u8; 4];
    for s in &mut steps {
        *s = words
            .next()?
            .parse()
            .ok()
            .filter(|&v| v <= Exhaust::STEPS)?;
    }
    words.next().is_none().then_some((car, Exhaust { steps }))
}

/// A `part` line's value: a car, a part's kind ([`Kind::key`]) and its item's name.
fn parse_part(value: &str) -> Option<(&str, Kind, &str)> {
    let mut words = value.split_whitespace();
    let car = words.next().filter(|c| is_name(c))?;
    let key = words.next()?;
    let kind = Kind::ALL.into_iter().find(|k| k.key() == key)?;
    let item = words.next().filter(|i| {
        i.starts_with("items/performanceitems/")
            && i.len() <= 256
            && i.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_/-.".contains(&b))
    })?;
    words.next().is_none().then_some((car, kind, item))
}

/// A car's name as Heat writes it: `car_` then letters, digits and underscores.
fn is_name(s: &str) -> bool {
    s.starts_with("car_")
        && s.len() <= 128
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The car a career made without a choice starts with: Heat's first starter, by name
/// (decided by Claude), else [`frostbite::vehicle::DEFAULT_CAR`].
pub fn first_starter(p: &Progression) -> &str {
    p.starters
        .first()
        .map_or(frostbite::vehicle::DEFAULT_CAR, |o| o.car.as_str())
}

/// Where the save is: `$NFSH_SAVE`, else `~/.nfsh/career.txt`.
pub fn default_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("NFSH_SAVE") {
        return Some(PathBuf::from(p));
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(Path::new(&home).join(".nfsh").join("career.txt"))
}

/// The save at `path`, or a new career (`fresh`) when there is none or it can't be
/// read; a bad file is moved aside to `<path>.bad`. The second value says whether
/// it was read from the file (a career kept), the third what happened, for stderr.
pub fn load(path: &Path, fresh: impl FnOnce() -> Save) -> (Save, bool, String) {
    let shown = path.display();
    let read = std::fs::metadata(path).and_then(|m| {
        if m.len() > MAX_BYTES {
            Err(std::io::Error::other(format!("{} bytes", m.len())))
        } else {
            std::fs::read_to_string(path)
        }
    });
    match read {
        Ok(text) => match Save::parse(&text) {
            Ok(s) => (s, true, format!("career: {shown}")),
            Err(e) => (fresh(), false, set_aside(path, &e)),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
            fresh(),
            false,
            format!("career: new, kept in {shown} once earned"),
        ),
        Err(e) => (fresh(), false, set_aside(path, &e.to_string())),
    }
}

fn set_aside(path: &Path, why: &str) -> String {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    let kept = match std::fs::rename(path, &bad) {
        Ok(()) => format!("kept as {}", Path::new(&bad).display()),
        Err(e) => format!("not moved: {e}"),
    };
    format!(
        "career: {} unreadable ({why}), {kept}; a new one starts",
        path.display()
    )
}

/// Writes `save` to `path` whole: to `<path>.tmp`, then renamed over it.
pub fn store(path: &Path, save: &Save) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, save.to_text())?;
    std::fs::rename(&tmp, path)
}

/// `n` with its thousands grouped by commas, as Heat's HUD shows money and rep
/// (`123,456`; `-1,500`).
pub fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut s = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if n < 0 {
        s.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            s.push(',');
        }
        s.push(c);
    }
    s
}

/// A career being played: the save, where it is kept, and Heat's values (its heat
/// values, if read: without them a night's rep banks with no bonus).
pub struct Career {
    pub save: Save,
    pub path: Option<PathBuf>,
    pub progression: Progression,
    pub heat: Option<Heat>,
    /// What the garage reads the cars' parts from; without it, it has no parts menu.
    pub store: Option<Arc<Store>>,
}

impl Career {
    /// The exhaust customisation kept for the car of `model`, the one driven's first: two
    /// cars can share a model.
    pub fn exhaust_of_model(&self, model: &str) -> Option<Exhaust> {
        let is = |car: &str| self.progression.car(car).map_or(car, |o| &o.model) == model;
        let driven = self.save.car();
        if is(driven) {
            return self.save.exhausts.get(driven).copied();
        }
        (self.save.exhausts.iter())
            .find(|(car, _)| is(car))
            .map(|(_, e)| *e)
    }

    /// The level the rep has reached.
    pub fn level(&self) -> u32 {
        self.progression.level(self.save.rep)
    }

    /// A race finished in `place`: its payout at the level reached before it.
    pub fn finished(&mut self, place: u32) -> String {
        let pay = self.progression.payout(self.level(), place);
        let what = if place <= 1 {
            "race won".to_string()
        } else {
            format!(
                "race finished {}",
                crate::race::ordinal(place as usize).to_lowercase()
            )
        };
        self.earn(pay, &what)
    }

    /// A drift trial finished above its target: it pays what a race won does
    /// (`gameplay/tweakables/cash_drifttrialmultiplier` and `rep_…` are 1).
    pub fn trial_won(&mut self) -> String {
        let pay = self.progression.payout(self.level(), 1);
        self.earn(pay, "drift trial won")
    }

    /// A pursuit escaped at heat `heat` with its heat score at `score`, earning `rep`
    /// (the escape's and the heat built converted,
    /// [`crate::pursuit::Pursuit::escape_rep`]), no bank. By day it is banked now; by
    /// `night` it waits unbanked and the heat score is carried into the next pursuit,
    /// both banked at a safehouse or the night's end ([`Career::bank`]).
    pub fn escaped(&mut self, rep: i64, score: i64, heat: u32, night: bool) -> String {
        if !night {
            return self.earn(Payout { bank: 0, rep }, &format!("escaped at heat {heat}"));
        }
        self.save.unbanked = self.save.unbanked.saturating_add(rep.max(0));
        self.save.heat = score.max(0);
        let mut line = format!(
            "career: escaped at heat {heat}: rep {:+} unbanked = {}, heat {} carried \
             (x{} when banked)",
            rep.max(0),
            self.save.unbanked,
            self.save.heat,
            self.multiplier()
        );
        if let Some(e) = self.keep() {
            line += &format!("; {e}");
        }
        line
    }

    /// The heat level the night's carried heat has reached.
    pub fn night_level(&self) -> u32 {
        self.heat.as_ref().map_or(1, |h| h.level(self.save.heat))
    }

    /// The multiplier the night's rep banks at, as Heat shows it (`1.5`).
    pub fn multiplier(&self) -> f32 {
        1.0 + self
            .heat
            .as_ref()
            .map_or(0.0, |h| h.bonus(self.night_level()))
    }

    /// Banks the night (`why`: at a safehouse, at the night's end): the unbanked rep
    /// with the carried heat level's bonus ([`Heat::banked`]) into the rep, and the
    /// heat back to none. None when there is nothing to bank.
    pub fn bank(&mut self, why: &str) -> Option<String> {
        if self.save.heat == 0 && self.save.unbanked == 0 {
            return None;
        }
        let (unbanked, level) = (self.save.unbanked, self.night_level());
        let rep = (self.heat.as_ref()).map_or(unbanked, |h| h.banked(unbanked, level));
        self.save.heat = 0;
        self.save.unbanked = 0;
        Some(self.earn(
            Payout { bank: 0, rep },
            &format!("banked {why}, {unbanked} rep at heat {level}"),
        ))
    }

    /// Busted at heat `heat`: the base fine times the heat level
    /// ([`frostbite::heat::Heat::fine`]), as far as the bank goes; the heat built and the
    /// night's unbanked rep are lost.
    pub fn busted(&mut self, heat: u32) -> String {
        let fine =
            frostbite::heat::Heat::fine(self.progression.base_fine, heat).min(self.save.bank);
        let lost = std::mem::take(&mut self.save.unbanked);
        self.save.heat = 0;
        let what = match lost {
            0 => format!("busted at heat {heat}"),
            n => format!("busted at heat {heat}, {n} unbanked rep lost"),
        };
        self.earn(
            Payout {
                bank: -fine,
                rep: 0,
            },
            &what,
        )
    }

    /// Keeps `car` as the one last driven, saved now.
    pub fn drove(&mut self, car: &str) -> Option<String> {
        if self.save.driven.as_deref() == Some(car) {
            return None;
        }
        self.save.driven = Some(car.to_string());
        self.keep()
    }

    /// Writes the save, if it has a place; says why not when it can't.
    pub fn keep(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        store(path, &self.save)
            .err()
            .map(|e| format!("career: not saved to {}: {e}", path.display()))
    }

    fn earn(&mut self, pay: Payout, what: &str) -> String {
        let before = self.level();
        self.save.bank = self.save.bank.saturating_add(pay.bank).max(0);
        self.save.rep = self.save.rep.saturating_add(pay.rep).max(0);
        let after = self.level();
        let mut line = format!(
            "career: {what}: bank {:+} = ${}, rep {:+} = {} (level {after})",
            pay.bank, self.save.bank, pay.rep, self.save.rep
        );
        if after > before {
            line += &format!(", level up from {before}");
        }
        if let Some(e) = self.keep() {
            line += &format!("; {e}");
        }
        line
    }
}

/// `nfsh career STORE [start CAR | buy CAR | sell CAR | fit PART | bank]`: the career kept in
/// [`default_path`], with Heat's values from the store: its bank, rep, level and cars,
/// the night's heat and unbanked rep, and what the dealership sells at its level;
/// starting a new one with a starter car, buying or selling a car, or banking the
/// night at a safehouse, first, saved.
pub fn run(store: &Path, action: Option<(&str, &str)>) -> Result<String, String> {
    let store = Arc::new(Store::open(store).map_err(|e| e.to_string())?);
    let progression = Progression::read(&store).map_err(|e| e.to_string())?;
    let heat = Heat::read(&store)
        .inspect_err(|e| eprintln!("career: no heat values, banked with no bonus ({e})"))
        .ok();
    let path = default_path().ok_or("career: no home folder to keep it in")?;
    let (save, kept, said) = load(&path, || {
        Save::new(&progression, first_starter(&progression))
    });
    eprintln!("{said}");
    let mut c = Career {
        save,
        path: Some(path),
        progression,
        heat,
        store: Some(store.clone()),
    };
    let mut out = String::new();
    if let Some((what, car)) = action {
        let car = car.to_ascii_lowercase();
        let level = c.level();
        let done = match what {
            "start" => Save::start(&c.progression, kept, &car).map(|s| {
                c.save = s;
                format!("started a career with {car}")
            }),
            "buy" => c
                .save
                .buy(&c.progression, level, &car)
                .map(|o| format!("bought {} for ${}", o.car, o.buy)),
            "sell" => c
                .save
                .sell(&c.progression, &car)
                .map(|o| format!("sold {} for ${}", o.car, o.sell)),
            "fit" => {
                let on = c.save.car().to_string();
                buy_named(&store, &mut c, &on, &car)
            }
            "bank" => Ok(c
                .bank("at the safehouse")
                .unwrap_or_else(|| "nothing to bank".into())),
            _ => Err(format!("{what}: not start, buy, sell, fit or bank")),
        }?;
        if let Some(e) = c.keep() {
            return Err(e);
        }
        out += &format!("{done}\n\n");
    }
    out += &listing(&c);
    Ok(out)
}

/// Buys the part `name` (its item's, or the end of it: `brakes_3`) for `car` and puts it
/// on ([`Save::buy_part`]).
fn buy_named(store: &Arc<Store>, c: &mut Career, car: &str, name: &str) -> Result<String, String> {
    let mut parts = crate::workshop::Workshop::open(store, c, car)?;
    let item = (parts.item(name).cloned()).ok_or_else(|| format!("{name}: no such part"))?;
    let cost = parts.buy(c, &item)?;
    Ok(format!("fitted {name} to {car} for ${cost}"))
}

/// The career as text: bank, rep, level, the cars owned (the one driven marked), then
/// the dealership's offers unlocked at its level, cheapest first.
pub fn listing(c: &Career) -> String {
    let level = c.level();
    let mut s = format!("bank ${}, rep {}, level {level}\n", c.save.bank, c.save.rep);
    if c.save.heat > 0 || c.save.unbanked > 0 {
        s += &format!(
            "tonight: heat {} ({} carried), {} rep unbanked, x{} when banked\n",
            c.night_level(),
            c.save.heat,
            c.save.unbanked,
            c.multiplier()
        );
    }
    s += &format!("\nowned ({}):\n", c.save.cars.len());
    for car in &c.save.cars {
        let mark = if car == c.save.car() { " (driven)" } else { "" };
        let sell = (c.progression.offer(car))
            .map(|o| format!(", sells for ${}", o.sell))
            .unwrap_or_default();
        s += &format!("  {car}{sell}{mark}\n");
        for item in c.save.bought(car).values() {
            s += &format!("    with {}\n", item.rsplit('/').next().unwrap_or(item));
        }
    }
    let mut open: Vec<&Offer> = (c.progression.cars.iter())
        .filter(|o| o.unlocks_at <= level && !c.save.owns(&o.car))
        .collect();
    open.sort_by(|a, b| (a.buy, &a.car).cmp(&(b.buy, &b.car)));
    let locked = (c.progression.cars.iter())
        .filter(|o| o.unlocks_at > level && !c.save.owns(&o.car))
        .count();
    s += &format!("\nfor sale at level {level} ({}):\n", open.len());
    for o in open {
        let afford = if o.buy <= c.save.bank { "" } else { " (short)" };
        s += &format!("  {} ${}{afford}\n", o.car, o.buy);
    }
    s += &format!("{locked} more unlock at later levels\n");
    s
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn numbers_group_their_thousands() {
        let cases = [
            (0, "0"),
            (999, "999"),
            (1000, "1,000"),
            (123_456, "123,456"),
        ];
        for (n, text) in cases {
            assert_eq!(grouped(n), text);
        }
        assert_eq!(grouped(-1_234_567), "-1,234,567");
        assert_eq!(grouped(i64::MIN), "-9,223,372,036,854,775,808");
    }

    fn progression() -> Progression {
        Progression {
            rep_thresholds: vec![0, 300, 2950],
            bank_by_level: vec![0, 11000, 11750, 12250],
            rep_by_level: vec![0, 1000, 1250, 1500],
            place_scales: vec![0.9, 0.8, 0.7, 0.6, 0.5, 0.4],
            base_fine: 10000,
            initial_bank: 0,
            cars: vec![
                offer("car_nissan_gtr_2017", 1, 30000, 20000),
                offer("car_ford_mustang_1965", 2, 23500, 15500),
                offer("car_porsche_991turbos_2018_icon", 1, 9000, 6000),
            ],
            starters: vec![
                offer("car_bmw_m3e30evo2_1988", 0, 200, 100),
                offer("car_ford_mustang_1965", 2, 23500, 15500),
            ],
        }
    }

    fn offer(car: &str, unlocks_at: u32, buy: i64, sell: i64) -> Offer {
        Offer {
            car: car.into(),
            folder: car.into(),
            model: car.into(),
            buy,
            sell,
            unlocks_at,
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nfsh-career-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("career.txt")
    }

    pub(crate) fn career(path: Option<PathBuf>) -> Career {
        let progression = progression();
        Career {
            save: Save::new(&progression, "car_nissan_gtr_2017"),
            path,
            progression,
            heat: Some(crate::pursuit::tests::rules()),
            store: None,
        }
    }

    #[test]
    fn a_finish_pays_and_levels_up() {
        let mut c = career(None);
        let line = c.finished(1);
        assert_eq!((c.save.bank, c.save.rep), (11000, 1000));
        assert!(line.contains("level up from 1"), "{line}");
        // Now level 2: its payout.
        c.finished(1);
        assert_eq!((c.save.bank, c.save.rep), (22750, 2250));
        c.finished(2);
        assert_eq!(c.save.bank, 22750 + 10575);
    }

    #[test]
    fn a_bust_fines_and_an_escape_earns_rep() {
        let mut c = career(None);
        c.busted(1);
        assert_eq!(c.save.bank, 0, "the fine stops at an empty bank");
        let line = c.escaped(4321, 3400, 2, false);
        assert_eq!((c.save.bank, c.save.rep), (0, 4321));
        assert!(line.contains("escaped at heat 2"), "{line}");
        c.save.bank = 25000;
        c.busted(1);
        assert_eq!(c.save.bank, 15000);
        // At heat 3, three times the base fine; at heat 5, past the bank.
        c.save.bank = 100_000;
        let line = c.busted(3);
        assert_eq!(c.save.bank, 70_000);
        assert!(line.contains("busted at heat 3"), "{line}");
        c.busted(5);
        assert_eq!(c.save.bank, 20_000);
    }

    #[test]
    fn a_nights_escapes_carry_heat_and_wait_unbanked() {
        let mut c = career(None);
        let line = c.escaped(1200, 3400, 2, true);
        assert_eq!((c.save.rep, c.save.unbanked, c.save.heat), (0, 1200, 3400));
        assert!(line.contains("rep +1200 unbanked = 1200"), "{line}");
        assert!(
            line.contains("heat 3400 carried (x2 when banked)"),
            "{line}"
        );
        // The next escape adds its rep; the heat is the score it ended at.
        c.escaped(800, 8000, 3, true);
        assert_eq!((c.save.unbanked, c.save.heat), (2000, 8000));
        assert_eq!((c.night_level(), c.multiplier()), (3, 3.0));
        // By day an escape banks at once and carries nothing.
        let mut day = career(None);
        day.escaped(1200, 3400, 2, false);
        assert_eq!(
            (day.save.rep, day.save.unbanked, day.save.heat),
            (1200, 0, 0)
        );
    }

    #[test]
    fn banking_pays_the_night_times_its_heat() {
        let mut c = career(None);
        assert_eq!(c.bank("at the safehouse"), None, "nothing to bank");
        c.escaped(1000, 8000, 3, true);
        let line = c.bank("at the safehouse").unwrap();
        // Heat 3: x3.
        assert_eq!((c.save.rep, c.save.unbanked, c.save.heat), (3000, 0, 0));
        assert!(
            line.contains("banked at the safehouse, 1000 rep at heat 3"),
            "{line}"
        );
        assert!(line.contains("rep +3000"), "{line}");
        assert_eq!(c.bank("at the night's end"), None);
        // Heat 1: x1.5; without Heat's values, no bonus.
        c.escaped(100, 50, 1, true);
        c.bank("at the night's end");
        assert_eq!(c.save.rep, 3150);
        c.heat = None;
        c.escaped(100, 90_000, 5, true);
        assert_eq!(c.multiplier(), 1.0);
        c.bank("at the safehouse");
        assert_eq!(c.save.rep, 3250);
    }

    #[test]
    fn a_bust_loses_the_nights_heat_and_rep() {
        let mut c = career(None);
        c.save.bank = 50_000;
        c.escaped(1000, 8000, 3, true);
        let line = c.busted(3);
        assert_eq!(
            (c.save.bank, c.save.rep, c.save.unbanked, c.save.heat),
            (20_000, 0, 0, 0)
        );
        assert!(
            line.contains("busted at heat 3, 1000 unbanked rep lost"),
            "{line}"
        );
        assert_eq!(c.bank("at the safehouse"), None);
    }

    #[test]
    fn the_nights_heat_is_saved() {
        let mut s = Save::new(&progression(), "car_nissan_gtr_2017");
        assert!(!s.to_text().contains("heat"), "none, not written");
        s.heat = 8000;
        s.unbanked = 1200;
        assert!(s.to_text().contains("heat 8000\nunbanked 1200\n"));
        assert_eq!(Save::parse(&s.to_text()), Ok(s.clone()));
        assert!(Save::parse("bank 0\nrep 0\ncar car_a\nheat -1\n").is_err());
        assert!(Save::parse("bank 0\nrep 0\ncar car_a\nunbanked x\n").is_err());
    }

    #[test]
    fn the_save_round_trips() {
        let path = scratch("round");
        let mut c = career(Some(path.clone()));
        c.save.cars.push("car_ford_mustang_1965".into());
        c.finished(1);
        let (loaded, kept, said) = load(&path, || panic!("should read"));
        assert!(kept);
        assert_eq!(loaded, c.save);
        assert!(said.contains("career.txt"));
        assert_eq!(Save::parse(&c.save.to_text()), Ok(c.save.clone()));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_bad_save_starts_afresh_and_is_kept() {
        let fresh = || Save::new(&progression(), "car_nissan_gtr_2017");
        for (i, bad) in [
            "bank lots\nrep 0\ncar car_a\n",
            "bank -5\nrep 0\ncar car_a\n",
            "bank 5\nrep 0\n",
            "bank 5\nrep 0\ncar ../../etc\n",
            "\u{0}\u{1}\u{2}",
            "",
        ]
        .iter()
        .enumerate()
        {
            let path = scratch(&format!("bad{i}"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bad).unwrap();
            let (s, kept, said) = load(&path, fresh);
            assert!(!kept);
            assert_eq!(s, fresh(), "{bad:?}");
            assert!(said.contains("unreadable"), "{said}");
            assert!(!path.exists());
            assert_eq!(
                std::fs::read_to_string(path.with_extension("txt.bad")).unwrap(),
                *bad
            );
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
        // Not valid UTF-8, and too long, are bad too; no file is a new career.
        let path = scratch("bytes");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(load(&path, fresh).2.contains("unreadable"));
        std::fs::write(&path, vec![b'#'; MAX_BYTES as usize + 1]).unwrap();
        assert!(load(&path, fresh).2.contains("unreadable"));
        let (s, kept, said) = load(&path.with_file_name("none.txt"), fresh);
        assert!(!kept);
        assert_eq!(s, fresh());
        assert!(said.contains("new"), "{said}");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_buy_is_refused_when_locked_or_short() {
        let p = progression();
        let mut s = Save::new(&p, "car_nissan_gtr_2017");
        s.bank = 25000;
        let e = s.buy(&p, 1, "car_ford_mustang_1965").unwrap_err();
        assert!(e.contains("unlocks at level 2"), "{e}");
        s.bank = 20000;
        let e = s.buy(&p, 2, "car_ford_mustang_1965").unwrap_err();
        assert!(e.contains("costs $23500"), "{e}");
        assert!(
            s.buy(&p, 9, "car_nissan_gtr_2017")
                .unwrap_err()
                .contains("owned")
        );
        assert!(
            s.buy(&p, 9, "car_none")
                .unwrap_err()
                .contains("doesn't sell")
        );
        assert_eq!((s.bank, s.cars.len()), (20000, 1), "nothing changed");
    }

    #[test]
    fn buy_and_sell_round_the_bank() {
        let p = progression();
        let mut s = Save::new(&p, "car_nissan_gtr_2017");
        s.bank = 30000;
        s.buy(&p, 2, "car_ford_mustang_1965").unwrap();
        assert_eq!(s.bank, 6500);
        assert!(s.owns("car_ford_mustang_1965"));
        s.driven = Some("car_ford_mustang_1965".into());
        s.sell(&p, "car_ford_mustang_1965").unwrap();
        assert_eq!(s.bank, 22000);
        assert_eq!(s.cars, ["car_nissan_gtr_2017"]);
        assert_eq!(
            (s.driven.as_deref(), s.car()),
            (None, "car_nissan_gtr_2017")
        );
        assert!(
            s.sell(&p, "car_ford_mustang_1965")
                .unwrap_err()
                .contains("not owned")
        );
    }

    #[test]
    fn the_last_car_cant_be_sold() {
        let p = progression();
        let mut s = Save::new(&p, "car_nissan_gtr_2017");
        let e = s.sell(&p, "car_nissan_gtr_2017").unwrap_err();
        assert!(e.contains("last car"), "{e}");
        assert_eq!((s.bank, s.cars.len()), (0, 1));
    }

    #[test]
    fn the_save_keeps_the_driven_car() {
        let path = scratch("driven");
        let mut c = career(Some(path.clone()));
        c.save.cars.push("car_ford_mustang_1965".into());
        assert_eq!(
            c.save.car(),
            "car_nissan_gtr_2017",
            "none driven: the first"
        );
        assert_eq!(c.drove("car_ford_mustang_1965"), None);
        let (loaded, kept, _) = load(&path, || panic!("should read"));
        assert!(kept);
        assert_eq!(loaded.driven.as_deref(), Some("car_ford_mustang_1965"));
        assert_eq!(loaded.car(), "car_ford_mustang_1965");
        // A driven car no longer owned isn't the default.
        let mut sold = loaded.clone();
        sold.cars.pop();
        assert_eq!(sold.car(), "car_nissan_gtr_2017");
        assert!(Save::parse("bank 0\nrep 0\ncar car_a\ndriven ../x\n").is_err());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// F8: a part bought in a kept career, on the car after a reload, makes it faster.
    #[test]
    fn a_part_bought_is_kept_and_quickens_the_car() {
        use frostbite::fitting::Kit;
        use frostbite::vehicle::read_in;
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(Path::new(&dir)).unwrap();
        let car = "car_nissan_gtr_2017";
        let bare = read_in(&store, car, car).unwrap().handling;
        let base = format!("bank 60000\nrep 0\ncar {car}\n");
        let mut s = Save::parse(&base).unwrap();
        assert_eq!(s.bought(car), Bought::new());
        let stock = Stock::read(&store, car, car, None).unwrap();
        // The seconds from rest to 45 m/s with what the save has on the car.
        let sprint = |s: &Save| {
            let (kit, left) = Kit::of(&store, car, car, &s.bought(car)).unwrap();
            assert!(left.is_empty(), "{left:?}");
            let h = kit.fit(&bare);
            let mut c = crate::drive::Car::new([0.0; 3], 0.0);
            let input = crate::drive::Input {
                throttle: 1.0,
                ..Default::default()
            };
            let ticks = (1..6000).find(|_| {
                c.step(&h, input, crate::drive::TICK);
                c.speed >= 45.0
            });
            (ticks.unwrap(), kit.parts)
        };
        let (before, on) = sprint(&s);
        let (items, _) = frostbite::parts::catalog(&store).unwrap();
        let turbo = (items.into_iter())
            .filter(|i| i.kind == Kind::Induction && i.sold && i.unlocks_at <= 50)
            .filter(|i| stock.takes(i) && i.name.ends_with("turbocharger"))
            .max_by_key(|i| i.buy)
            .unwrap();
        let late = s.buy_part(1, car, &stock, &on, &turbo).unwrap_err();
        assert!(late.contains("unlocks at level"), "{late}");
        assert!(
            s.buy_part(50, "car_bmw_m3_2018", &stock, &on, &turbo)
                .is_err()
        );
        let cost = s.buy_part(50, car, &stock, &on, &turbo).unwrap();
        assert_eq!((cost, s.bank), (turbo.buy, 60000 - turbo.buy));
        let kept = Save::parse(&s.to_text()).unwrap();
        assert_eq!(kept, s);
        let (after, on) = sprint(&kept);
        assert!(after < before, "{after} ticks, {before} stock");
        assert!(
            s.buy_part(50, car, &stock, &on, &turbo).is_err(),
            "on already"
        );
        // Its own part again: the bought one sold.
        let own = stock.part(Kind::Induction).unwrap();
        assert_eq!(s.buy_part(1, car, &stock, &on, own), Ok(-turbo.sell));
        assert!(s.parts.is_empty());
        for bad in [
            "part car_a brakes",
            "part car_a wings items/performanceitems/x",
            "part car_a brakes ../x",
        ] {
            assert!(Save::parse(&format!("{base}{bad}\n")).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_cars_exhaust_is_found_by_its_model() {
        let mut c = career(None);
        let (gtr, porsche) = ("car_nissan_gtr_2017", "car_porsche_991turbos_2018_icon");
        c.progression.cars[2].model = "car_porsche_991turbos_2018".into();
        c.save.cars.push(porsche.into());
        let e = Exhaust {
            steps: [3, 0, 0, 0],
        };
        c.save.set_exhaust(porsche, e).unwrap();
        assert_eq!(c.exhaust_of_model("car_porsche_991turbos_2018"), Some(e));
        assert_eq!(c.exhaust_of_model(gtr), None);
        // The one driven first, of two cars of one model.
        c.progression.cars[0].model = "car_porsche_991turbos_2018".into();
        c.save.driven = Some(gtr.into());
        assert_eq!(c.exhaust_of_model("car_porsche_991turbos_2018"), None);
    }

    #[test]
    fn the_save_keeps_each_cars_exhaust() {
        let path = scratch("exhaust");
        let mut c = career(Some(path.clone()));
        let gtr = "car_nissan_gtr_2017";
        let mut e = Exhaust::default();
        e.step(0, 99);
        e.step(2, 3);
        e.step(1, -1);
        assert_eq!(e.steps, [10, 0, 3, 0]);
        assert_eq!((e.value(0), e.value(2)), (1.0, 0.3));
        assert!(
            c.save.set_exhaust("car_bmw_m3_2018", e).is_err(),
            "not owned"
        );
        c.save.set_exhaust(gtr, e).unwrap();
        assert_eq!(c.keep(), None);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("exhaust car_nissan_gtr_2017 10 0 3 0\n"),
            "{text}"
        );
        let (loaded, kept, _) = load(&path, || panic!("should read"));
        assert!(kept);
        assert_eq!(loaded.exhaust(gtr), e);
        assert_eq!(loaded, c.save);
        // Stock is forgotten, and so is a car's exhaust once it's sold.
        c.save.set_exhaust(gtr, Exhaust::default()).unwrap();
        assert!(!c.save.to_text().contains("exhaust"));
        c.save.cars.push("car_ford_mustang_1965".into());
        c.save.set_exhaust("car_ford_mustang_1965", e).unwrap();
        c.save
            .sell(&c.progression, "car_ford_mustang_1965")
            .unwrap();
        assert!(c.save.exhausts.is_empty());
        // Steps past the top, a missing step, a stray word or a bad car are refused.
        let base = "bank 0\nrep 0\ncar car_a\n";
        for bad in [
            "exhaust car_a 11 0 0 0",
            "exhaust car_a 1 0 0",
            "exhaust car_a 1 0 0 0 0",
            "exhaust ../x 1 0 0 0",
            "exhaust car_a -1 0 0 0",
        ] {
            assert!(Save::parse(&format!("{base}{bad}\n")).is_err(), "{bad}");
        }
        // A car not owned forgets its line.
        let s = Save::parse(&format!("{base}exhaust car_b 1 0 0 0\n")).unwrap();
        assert!(s.exhausts.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_career_starts_with_a_starter_only() {
        let p = progression();
        let s = Save::start(&p, false, "car_ford_mustang_1965").unwrap();
        assert_eq!((s.bank, s.rep), (0, 0));
        assert_eq!(s.cars, ["car_ford_mustang_1965"]);
        let e = Save::start(&p, false, "car_nissan_gtr_2017").unwrap_err();
        assert!(e.contains("not a starter"), "{e}");
        assert!(e.contains("car_bmw_m3e30evo2_1988"), "{e}");
        let e = Save::start(&p, true, "car_ford_mustang_1965").unwrap_err();
        assert!(e.contains("kept already"), "{e}");
        // Made without a choice: the first starter; none read: the GT-R.
        assert_eq!(first_starter(&p), "car_bmw_m3e30evo2_1988");
        let none = Progression {
            starters: vec![],
            ..p.clone()
        };
        assert_eq!(first_starter(&none), frostbite::vehicle::DEFAULT_CAR);
        // A starter the dealership doesn't sell still sells back.
        let mut s = Save::start(&p, false, "car_bmw_m3e30evo2_1988").unwrap();
        s.cars.push("car_nissan_gtr_2017".into());
        assert_eq!(s.sell(&p, "car_bmw_m3e30evo2_1988").unwrap().sell, 100);
    }

    #[test]
    fn the_listing_shows_what_is_for_sale() {
        let mut c = career(None);
        c.save.bank = 10000;
        let text = listing(&c);
        assert!(text.contains("bank $10000, rep 0, level 1"), "{text}");
        assert!(
            text.contains("car_nissan_gtr_2017, sells for $20000 (driven)"),
            "{text}"
        );
        assert!(
            text.contains("car_porsche_991turbos_2018_icon $9000\n"),
            "{text}"
        );
        assert!(!text.contains("car_ford_mustang_1965"), "{text}");
        assert!(text.contains("1 more unlock"), "{text}");
        assert!(!text.contains("tonight"), "{text}");
        c.escaped(1000, 8000, 3, true);
        let text = listing(&c);
        assert!(
            text.contains("tonight: heat 3 (8000 carried), 1000 rep unbanked, x3 when banked"),
            "{text}"
        );
    }
}
