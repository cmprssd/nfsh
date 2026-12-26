//! The garage's parts menu for one owned car ([`crate::garage::Garage::parts`]): its 13
//! slots with what is in each, then what Heat sells that fits the one picked, with its
//! price or the level it unlocks at. Enter buys a part and puts it on
//! ([`crate::career::Save::buy_part`]), saved at once. Under the list, what the car does
//! now and with the part selected: its peak power and, run on level road by the driven
//! car's own physics, its sprint and its stop ([`Figures`]).

use std::sync::Arc;

use frostbite::fitting::{Bought, Kit};
use frostbite::parts::{Item, Kind, Stock};
use frostbite::powertrain::MPH;
use frostbite::store::Store;
use frostbite::vehicle::{Handling, read_in};
use nfsh_render::{Align, Label};

use crate::career::{Career, grouped, is_own, with_part};
use crate::drive::{Car, Input, TICK};
use crate::garage::{listed, title};

/// What a car does, measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Figures {
    /// Its engine's peak power, hp.
    pub power: f32,
    /// Seconds from rest to 60 mph, and metres from there to rest; none for a car that
    /// doesn't in [`Figures::MOST`].
    pub sprint: Option<f32>,
    pub stop: Option<f32>,
}

impl Figures {
    /// The seconds a run is given.
    const MOST: f32 = 60.0;

    pub fn of(h: &Handling) -> Self {
        let mut car = Car::new([0.0; 3], 0.0);
        let steps = (Self::MOST / TICK) as usize;
        let mut run = |input: Input, done: fn(f32) -> bool| {
            let from = car.position[2];
            (1..=steps)
                .find(|_| {
                    car.step(h, input, TICK);
                    done(car.speed)
                })
                .map(|n| (n as f32 * TICK, car.position[2] - from))
        };
        let gas = Input {
            throttle: 1.0,
            ..Input::default()
        };
        let brake = Input {
            brake: 1.0,
            ..Input::default()
        };
        let sprint = run(gas, |v| v >= 60.0 * MPH);
        let stop = sprint.and_then(|_| run(brake, |v| v <= 0.1));
        Self {
            power: h.powertrain.power(),
            sprint: sprint.map(|(s, _)| s),
            stop: stop.map(|(_, m)| m),
        }
    }

    fn texts(&self) -> [String; 3] {
        let or = |v: Option<String>| v.unwrap_or_else(|| "-".into());
        [
            format!("{:.0} HP", self.power),
            or(self.sprint.map(|s| format!("{s:.2} S"))),
            or(self.stop.map(|m| format!("{m:.1} M"))),
        ]
    }

    /// As the menu reads them, with what they become `then`, where that is another.
    fn line(&self, then: Option<&Self>) -> String {
        let (now, then) = (self.texts(), then.unwrap_or(self).texts());
        let each: Vec<String> = (["POWER", "0-60 MPH", "60-0 MPH"].iter())
            .zip(now.iter().zip(&then))
            .map(|(name, (a, b))| match a == b {
                true => format!("{name} {a}"),
                false => format!("{name} {a} > {b}"),
            })
            .collect();
        each.join("   ")
    }
}

/// A car's parts, being picked.
pub struct Workshop {
    store: Arc<Store>,
    pub car: String,
    folder: String,
    model: String,
    /// Every part Heat has ([`frostbite::parts::catalog`]).
    items: Vec<Item>,
    /// The car's tuning with no parts on.
    bare: Handling,
    /// What it comes with and takes, with the engine it has.
    pub stock: Stock,
    /// The parts on it.
    pub on: Vec<Item>,
    pub now: Figures,
    /// The slot picked, with what goes in it, its own part first; none while the slots
    /// are listed.
    pub slot: Option<(Kind, Vec<Item>)>,
    pub selected: usize,
    /// What the car does with the part selected on.
    pub then: Option<Figures>,
}

impl Workshop {
    /// The parts of `car`, owned in `career`.
    pub fn open(store: &Arc<Store>, career: &Career, car: &str) -> Result<Self, String> {
        let text = |e: frostbite::Error| e.to_string();
        let (folder, model) = (career.progression.car(car))
            .map_or((car, car), |o| (o.folder.as_str(), o.model.as_str()));
        let (items, bad) = frostbite::parts::catalog(store).map_err(text)?;
        for why in bad {
            eprintln!("  part left out: {why}");
        }
        let bare = read_in(store, folder, model).map_err(text)?.handling;
        let (stock, kit) = fitted(store, folder, model, &career.save.bought(car))?;
        Ok(Self {
            store: store.clone(),
            car: car.to_string(),
            folder: folder.to_string(),
            model: model.to_string(),
            items,
            now: Figures::of(&kit.fit(&bare)),
            bare,
            stock,
            on: kit.parts,
            slot: None,
            selected: 0,
            then: None,
        })
    }

    /// The part named `name`, or whose name ends in it (`brakes_3`).
    pub fn item(&self, name: &str) -> Option<&Item> {
        let end = format!("/{name}");
        (self.items.iter()).find(|i| i.name == name || i.name.ends_with(&end))
    }

    /// Buys `item` in `career` and puts it on, not saved yet; what it cost, less what the
    /// part it replaces sold for.
    pub fn buy(&mut self, career: &mut Career, item: &Item) -> Result<i64, String> {
        let level = career.level();
        // Read before anything is paid: a part that can't be put on isn't bought.
        let bought = with_part(&career.save.bought(&self.car), &self.stock, item);
        let (stock, kit) = fitted(&self.store, &self.folder, &self.model, &bought)?;
        let cost = (career.save).buy_part(level, &self.car, &self.stock, &self.on, item)?;
        self.now = Figures::of(&kit.fit(&self.bare));
        (self.stock, self.on) = (stock, kit.parts);
        Ok(cost)
    }

    fn rows(&self) -> usize {
        (self.slot.as_ref()).map_or(Kind::ALL.len(), |(_, items)| items.len())
    }

    /// Moves the selection `by` rows, stopping at either end.
    pub fn select(&mut self, career: &Career, by: i32) {
        let last = self.rows().saturating_sub(1) as i64;
        self.selected = (self.selected as i64 + i64::from(by)).clamp(0, last) as usize;
        self.try_on(career);
    }

    /// Measures the car with the part selected on.
    fn try_on(&mut self, career: &Career) {
        let picked = (self.slot.as_ref()).and_then(|(_, items)| items.get(self.selected));
        self.then = picked.filter(|i| !self.has(i)).and_then(|item| {
            let bought = with_part(&career.save.bought(&self.car), &self.stock, item);
            let kit = fitted(&self.store, &self.folder, &self.model, &bought);
            kit.ok().map(|(_, kit)| Figures::of(&kit.fit(&self.bare)))
        });
    }

    /// Enter: opens the slot selected, or buys the part selected, saved. Returns what was
    /// bought, or why it wasn't.
    pub fn enter(&mut self, career: &mut Career) -> String {
        let Some((_, items)) = &self.slot else {
            let kind = Kind::ALL[self.selected.min(Kind::ALL.len() - 1)];
            let offers = self.offers(kind);
            if offers.is_empty() {
                return format!("nothing to buy for the {}", kind.key());
            }
            self.selected = offers.iter().position(|i| self.has(i)).unwrap_or(0);
            self.slot = Some((kind, offers));
            self.then = None;
            return String::new();
        };
        let Some(item) = items.get(self.selected).cloned() else {
            return String::new();
        };
        let cost = match self.buy(career, &item) {
            Ok(cost) => cost,
            Err(why) => return why,
        };
        self.try_on(career);
        let name = label(&item);
        let said = match cost {
            ..0 => format!("fitted {name}, ${} back", grouped(-cost)),
            _ => format!("fitted {name} for ${}", grouped(cost)),
        };
        match career.keep() {
            Some(e) => format!("{said}; {e}"),
            None => said,
        }
    }

    /// Back from a slot's parts to the slots; false when it was there already.
    pub fn back(&mut self) -> bool {
        let Some((kind, _)) = self.slot.take() else {
            return false;
        };
        self.selected = Kind::ALL.iter().position(|k| *k == kind).unwrap_or(0);
        self.then = None;
        true
    }

    fn has(&self, item: &Item) -> bool {
        self.on.iter().any(|i| i.name == item.name)
    }

    /// What goes in the slot `kind`: the car's own part, then those sold that fit it by
    /// the level they unlock at, cheapest first. Those locked past any level a career
    /// reaches aren't sold; the free ones are empty slots.
    fn offers(&self, kind: Kind) -> Vec<Item> {
        let own = |i: &Item| is_own(&self.stock, i);
        let sold = |i: &Item| i.sold && i.buy > 0 && i.unlocks_at < 100 && self.stock.takes(i);
        let mut out: Vec<Item> = (self.items.iter())
            .filter(|i| i.kind == kind && (own(i) || sold(i)))
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            let key = |i: &Item| (!own(i), i.unlocks_at, i.buy, i.grade);
            key(a).cmp(&key(b)).then_with(|| a.name.cmp(&b.name))
        });
        out
    }

    /// The menu over a frame `w` by `h`, as [`crate::garage::Garage::labels`] draws its
    /// list: and `said`, what Enter last did.
    pub fn labels(&self, career: &Career, said: &str, w: f32, h: f32) -> Vec<Label> {
        let level = i64::from(career.level());
        let car = title(&self.car);
        let (name, rows, what) = match &self.slot {
            None => {
                let rows: Vec<_> = (Kind::ALL.iter())
                    .map(|k| {
                        let on = self.on.iter().find(|i| i.kind == *k);
                        let on = on.map_or("NONE".into(), |i| self.named(i));
                        (k.key().to_ascii_uppercase(), on)
                    })
                    .collect();
                (car, rows, "UP/DOWN  ENTER: ITS PARTS")
            }
            Some((kind, items)) => {
                let tag = |i: &Item| match () {
                    () if self.has(i) => "ON".into(),
                    () if is_own(&self.stock, i) => "$0".into(),
                    () if i.unlocks_at > level => {
                        format!("LV {}  ${}", i.unlocks_at, grouped(i.buy))
                    }
                    () => format!("${}", grouped(i.buy)),
                };
                let rows = items.iter().map(|i| (self.named(i), tag(i))).collect();
                let name = format!("{car}  {}", kind.key().to_ascii_uppercase());
                (name, rows, "UP/DOWN  ENTER: BUY AND FIT")
            }
        };
        let (mut out, mut y) = listed(name, &rows, self.selected, w, h);
        let (left, size) = (h * 0.06, h * 0.032);
        let under = [
            self.now.line(self.then.as_ref()),
            format!("{what}  BACKSPACE OR (B): BACK"),
            said.to_string(),
        ];
        for text in under.into_iter().filter(|t| !t.is_empty()) {
            out.push(Label {
                text,
                at: [left, y],
                size: size * 0.8,
                align: Align::Left,
            });
            y += size * 1.35;
        }
        out
    }

    /// A part as the menu names it: the car's own is `STOCK`.
    fn named(&self, item: &Item) -> String {
        if is_own(&self.stock, item) {
            "STOCK".into()
        } else {
            label(item).to_ascii_uppercase()
        }
    }
}

/// The car `model` in its `folder` with the parts `bought` on: what it takes and its kit.
/// An error if any of them can't be put on.
fn fitted(
    store: &Store,
    folder: &str,
    model: &str,
    bought: &Bought,
) -> Result<(Stock, Kit), String> {
    let engine = bought.get(&Kind::Engine).map(String::as_str);
    let stock = Stock::read(store, folder, model, engine).map_err(|e| e.to_string())?;
    let (kit, left_out) = Kit::of(store, folder, model, bought).map_err(|e| e.to_string())?;
    match left_out.into_iter().next() {
        Some(why) => Err(why),
        None => Ok((stock, kit)),
    }
}

/// A part's name from its item's: `items/…/induction_2_turbocharger` is `induction 2
/// turbocharger`, `…/cooling3` `cooling 3`, and an engine's is its car's.
fn label(item: &Item) -> String {
    let name = item.name.rsplit('/').next().unwrap_or(&item.name);
    let name = name.strip_suffix("_enginestructure").unwrap_or(name);
    let name = name.strip_prefix("car_").unwrap_or(name);
    let mut out = String::new();
    for c in name.chars() {
        let before = out.chars().last();
        if c == '_' {
            out.push(' ');
            continue;
        }
        if c.is_ascii_digit() && before.is_some_and(|b| b.is_ascii_alphabetic()) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::career::Save;
    use crate::garage::Garage;

    /// F8: a part bought through the garage's menu changes the car's figures and is kept.
    #[test]
    fn a_part_is_bought_in_the_menu_changes_the_car_and_is_kept() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Arc::new(Store::open(std::path::Path::new(&dir)).unwrap());
        let car = "car_nissan_gtr_2017";
        let kept = std::env::temp_dir().join(format!("nfsh-workshop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&kept);
        let path = kept.join("career.txt");
        let progression = frostbite::progression::Progression::read(&store).unwrap();
        let mut save = Save::new(&progression, car);
        save.bank = 1_000_000;
        let mut g = Garage::new(Career {
            save,
            path: Some(path.clone()),
            progression,
            heat: None,
            store: None,
        });
        assert_eq!(g.parts(), "NO PARTS TO READ");
        g.career.store = Some(store);
        let opening = std::time::Instant::now();
        assert_eq!(g.parts(), "");
        eprintln!("opened in {:.0?}", opening.elapsed());
        let texts = |g: &Garage| -> Vec<String> {
            let labels = g.labels(1280.0, 720.0);
            assert!(labels.iter().all(|l| l.text.is_ascii()));
            assert!(labels.iter().all(|l| l.at[1] < 720.0));
            labels.into_iter().map(|l| l.text).collect()
        };
        let stock = g.workshop.as_ref().unwrap().now;
        assert!((stock.power - 562.0).abs() < 2.0, "{stock:?}");
        // Every slot opens, with the car's own part and what is sold for it.
        for (k, kind) in Kind::ALL.into_iter().enumerate() {
            g.enter();
            texts(&g);
            let w = g.workshop.as_ref().unwrap();
            let (slot, items) = w.slot.as_ref().unwrap();
            assert_eq!(*slot, kind);
            assert!(items.len() > 1, "{kind:?}: {}", items.len());
            assert!(is_own(&w.stock, &items[0]) && w.has(&items[0]), "{kind:?}");
            assert!(g.back());
            assert_eq!(g.workshop.as_ref().unwrap().selected, k);
            g.select(1);
        }
        // The best induction sold: locked at first, nothing paid or saved.
        g.select(-100);
        let slot = Kind::ALL
            .iter()
            .position(|k| *k == Kind::Induction)
            .unwrap();
        g.select(slot as i32);
        g.enter();
        g.select(100);
        let moving = std::time::Instant::now();
        g.select(-1);
        g.select(1);
        eprintln!("moved in {:.0?}", moving.elapsed() / 2);
        let then = g.workshop.as_ref().unwrap().then.unwrap();
        assert!(then.power > stock.power + 20.0, "{then:?}, {stock:?}");
        assert!(g.enter().contains("UNLOCKS AT LEVEL"), "{}", g.said);
        assert!(g.career.save.bank == 1_000_000 && !path.exists());
        // At the level: on the car, which does what was shown, and kept.
        g.career.save.rep = 100_000_000;
        assert!(g.enter().starts_with("FITTED INDUCTION"), "{}", g.said);
        let w = g.workshop.as_ref().unwrap();
        assert_eq!((w.now, w.then), (then, None));
        assert!(w.now.sprint.unwrap() < stock.sprint.unwrap(), "{then:?}");
        assert!(g.career.save.bank < 1_000_000);
        assert!(g.enter().contains("ON THE CAR ALREADY"));
        let (loaded, was_kept, _) = crate::career::load(&path, || panic!("should read"));
        assert!(was_kept && loaded == g.career.save);
        assert_eq!(loaded.bought(car).len(), 1);
        // Its own again: the bought one sold.
        let bank = g.career.save.bank;
        g.select(-100);
        assert!(g.enter().ends_with("BACK"), "{}", g.said);
        assert!(g.career.save.bank > bank && g.career.save.parts.is_empty());
        assert_eq!(g.workshop.as_ref().unwrap().now, stock);
        // Grippier tyres stop it shorter.
        assert!(g.back());
        let slot = Kind::ALL.iter().position(|k| *k == Kind::Tyres).unwrap();
        g.select(-100);
        g.select(slot as i32);
        g.enter();
        let (_, items) = g.workshop.as_ref().unwrap().slot.as_ref().unwrap();
        let grippy = items.iter().position(|i| i.name.ends_with("/tires_4"));
        g.select(-100);
        g.select(grippy.unwrap() as i32);
        g.enter();
        let now = g.workshop.as_ref().unwrap().now;
        assert!(
            now.stop.unwrap() < stock.stop.unwrap(),
            "{now:?}, {stock:?}"
        );
        // Out: a step at a time, the list again.
        assert!(g.back() && g.back() && !g.back());
        assert_eq!(texts(&g)[0], "GARAGE");
        let _ = std::fs::remove_dir_all(&kept);
    }

    #[test]
    fn a_part_is_named_by_its_item() {
        let named = |name: &str| {
            label(&Item {
                name: name.into(),
                id: 0,
                kind: Kind::Brakes,
                buy: 0,
                sell: 0,
                unlocks_at: 0,
                grade: 0,
                sold: true,
                changes: Vec::new(),
                styles: [0.0; 5],
                fits: Vec::new(),
                tuning: None,
            })
        };
        assert_eq!(named("items/x/induction_2_turbo"), "induction 2 turbo");
        assert_eq!(named("items/x/cooling12"), "cooling 12");
        assert_eq!(named("items/x/clutchitem_035"), "clutchitem 035");
        let engine = named("items/x/car_ford_gt_2017_enginestructure");
        assert_eq!(engine, "ford gt 2017");
    }
}
