//! A car with its performance parts on: what each part's changes ([`crate::parts`]) do
//! to its tuning. A car's own tuning is it without any: the parts it comes with count
//! too (the GT-R's engine gives 481 hp by its tuning alone, 562 with its stock turbo's
//! boost; its maker says 565).

use std::collections::BTreeMap;

use crate::nitrous::Nitrous;
use crate::parts::{Buckets, Change, Engine, Induction, Item, Kind, Modification, Stock};
use crate::store::Store;
use crate::vehicle::Handling;
use crate::{Result, bail};

/// Where a transmission's `Gears` has its first forward gear, after reverse and neutral:
/// `GearEfficiency<n>` is read as its element `n`.
const FIRST_GEAR: usize = 2;

/// Every change to a car's attributes, summed up.
#[derive(Debug, Clone, Default, PartialEq)]
struct Changes(BTreeMap<String, Sum>);

#[derive(Debug, Clone, Copy, PartialEq)]
struct Sum {
    set: Option<f32>,
    scale: f32,
    add: f32,
}

impl Changes {
    /// Takes `changes` in at `share` of their full effect, 0 to 1.
    fn take(&mut self, changes: &[Modification], share: f32) {
        if share <= 0.0 {
            return;
        }
        for m in changes {
            let none = Sum {
                set: None,
                scale: 1.0,
                add: 0.0,
            };
            let sum = self.0.entry(m.attribute.clone()).or_insert(none);
            match m.change {
                Change::Set => sum.set = Some(m.value),
                Change::Scale => sum.scale *= 1.0 + (m.value - 1.0) * share,
                Change::Add => sum.add += m.value * share,
            }
        }
    }

    /// What `attribute` becomes, `was` before: the value set, scaled, then added to.
    fn on(&self, attribute: &str, was: f32) -> f32 {
        (self.0.get(attribute)).map_or(was, |s| s.set.unwrap_or(was) * s.scale + s.add)
    }
}

/// The parts bought for a car and on it, by their items' names; of every other kind it
/// has its stock part.
pub type Bought = BTreeMap<Kind, String>;

/// The parts on a car, with the tunings they name.
#[derive(Debug, Clone, PartialEq)]
pub struct Kit {
    pub parts: Vec<Item>,
    pub engine: Option<Engine>,
    pub induction: Induction,
    /// `None` without a tank.
    pub nitrous: Option<Nitrous>,
    pub buckets: Buckets,
}

impl Kit {
    /// The car `car` in its model's `folder` with the parts `bought` for it, the rest
    /// stock. One that can't be read or no longer fits leaves the stock part on, and is
    /// listed in the second value.
    pub fn of(
        store: &Store,
        folder: &str,
        car: &str,
        bought: &Bought,
    ) -> Result<(Self, Vec<String>)> {
        let mut left_out = Vec::new();
        let mut stock = Stock::read(store, folder, car, None)?;
        for (kind, name) in bought {
            // An engine first (as `Bought` has them): the others are its.
            let put = Item::read(store, name).and_then(|item| {
                if item.kind != *kind || !stock.takes(&item) {
                    bail!("{name} doesn't fit {car}");
                }
                if *kind == Kind::Engine {
                    stock = Stock::read(store, folder, car, Some(name))?;
                } else {
                    stock.parts.retain(|i| i.kind != *kind);
                    stock.parts.push(item);
                }
                Ok(())
            });
            if let Err(e) = put {
                left_out.push(e.to_string());
            }
        }
        Ok((Self::read(store, folder, car, stock.parts)?, left_out))
    }

    /// `parts` (one of each kind) on the car `car` in its model's `folder`.
    pub fn read(store: &Store, folder: &str, car: &str, parts: Vec<Item>) -> Result<Self> {
        let part = |kind| parts.iter().find(|i| i.kind == kind);
        let tuning = |kind| part(kind).and_then(|i| i.tuning);
        Ok(Self {
            engine: match part(Kind::Engine) {
                Some(i) => Some(Engine::read(store, &i.name)?),
                None => None,
            },
            induction: match tuning(Kind::Induction) {
                Some(i) => Induction::read(store, i)?,
                None => Induction::default(),
            },
            nitrous: match tuning(Kind::Nitrous) {
                Some(i) => crate::parts::tank(store, i)?,
                None => None,
            },
            buckets: Buckets::read(store, folder, car)?,
            parts,
        })
    }

    /// The level of the part of `kind`; 0 without one.
    fn grade(&self, kind: Kind) -> i64 {
        (self.parts.iter().find(|i| i.kind == kind)).map_or(0, |i| i.grade)
    }

    fn changes(&self) -> Changes {
        let mut changes = Changes::default();
        for part in &self.parts {
            changes.take(&part.changes, 1.0);
        }
        // The styles' shares add up over the parts, to all of a bucket at most.
        for (k, bucket) in self.buckets.0.iter().enumerate() {
            let share: f32 = self.parts.iter().map(|i| i.styles[k]).sum();
            changes.take(bucket, share.min(1.0));
        }
        changes
    }

    /// The car whose own tuning is `h` with these parts on. What nfsh's cars don't
    /// have (Heat's drift aids, steering rates, downforce, extra brake strength) is
    /// left alone.
    pub fn fit(&self, h: &Handling) -> Handling {
        let mut h = *h;
        let changes = self.changes();
        let on = |name: &str, was: f32| changes.on(name, was);
        let p = &mut h.powertrain;
        if let Some(e) = &self.engine {
            // Another engine revs otherwise: the gears change at the same share of it.
            let revs = e.max_rpm / p.max_rpm;
            for g in &mut p.gears {
                g.up_rpm *= revs;
                g.down_rpm *= revs;
            }
            (p.torque, p.friction, p.engine_braking) = (e.torque, e.friction, e.braking);
            (p.idle, p.max_rpm) = (e.idle, e.max_rpm);
            let tuners = [Kind::Cooling, Kind::Crankshaft, Kind::Ecu, Kind::Manifold];
            p.added = e.added * e.share(tuners.map(|k| self.grade(k)));
        }
        p.added = on("EngineTorque", p.added);
        p.induction = self.induction;
        h.nitrous = self.nitrous;

        p.change_time = on("GearChangeTime", p.change_time).max(0.0);
        // A gearbox of more gears than the tuning lists has those it lists.
        p.forward = (on("TopGear", p.forward as f32).max(1.0) as usize).min(p.listed.max(1));
        for (n, g) in p.gears.iter_mut().enumerate() {
            let name = format!("GearEfficiency{}", n + FIRST_GEAR);
            g.efficiency = on(&name, g.efficiency).max(0.0);
        }
        // The share stays one: an axle never drives more than all of it.
        p.front_drive = on("TorqueSplit", p.front_drive).clamp(0.0, 1.0);

        let factor = |name: &str| on(name, 1.0).max(0.0);
        p.front_brake = p.front_brake.scaled(factor("FrontBrakeTorqueVsSpeed"));
        p.rear_brake = p.rear_brake.scaled(factor("RearBrakeTorqueVsSpeed"));
        let ends = ["Front", "Rear"];
        let long = ends.map(|e| factor(&format!("LongitudinalFrictionScale{e}")));
        let lateral = ends.map(|e| factor(&format!("LateralFrictionScale{e}")));
        for (k, tyre) in p.tyres.iter_mut().enumerate() {
            *tyre = tyre.scaled(long[k], lateral[k]);
        }
        p.traction *= long[usize::from(p.front_drive < 1.0)];
        p.braking *= (long[0] + long[1]) / 2.0;
        p.drag_area *= factor("FrontDrag");
        p.inertia_box[2] *= factor("InertiaBoxScaleZ").max(0.1);
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parts::catalog;
    use crate::powertrain::Powertrain;
    use crate::suspension::Suspension;

    fn car() -> Handling {
        Handling {
            mass: 1770.0,
            wheelbase: 2.78,
            top_speed: 100.0,
            max_steer: 35.0,
            half_track: 0.8,
            powertrain: Powertrain::gtr(),
            suspension: Suspension::gtr(),
            nitrous: None,
        }
    }

    fn modification(attribute: &str, change: Change, value: f32) -> Modification {
        Modification {
            attribute: attribute.into(),
            change,
            value,
        }
    }

    fn item(kind: Kind, grade: i64, changes: Vec<Modification>, styles: [f32; 5]) -> Item {
        Item {
            name: String::new(),
            id: 0,
            kind,
            buy: 0,
            sell: 0,
            unlocks_at: 0,
            grade,
            sold: true,
            changes,
            styles,
            fits: Vec::new(),
            tuning: None,
        }
    }

    fn kit(parts: Vec<Item>) -> Kit {
        Kit {
            parts,
            engine: None,
            induction: Induction::default(),
            nitrous: None,
            buckets: Buckets(Default::default()),
        }
    }

    #[test]
    fn no_parts_change_nothing() {
        assert_eq!(kit(Vec::new()).fit(&car()), car());
    }

    #[test]
    fn a_part_changes_what_it_names() {
        use Change::{Add, Scale, Set};
        let changes = |m: &[(&str, Change, f32)]| -> Vec<Modification> {
            m.iter().map(|&(a, c, v)| modification(a, c, v)).collect()
        };
        let fitted = kit(vec![
            item(
                Kind::Brakes,
                1,
                changes(&[("RearBrakeTorqueVsSpeed", Scale, 1.1)]),
                [0.0; 5],
            ),
            item(
                Kind::Tyres,
                1,
                changes(&[
                    ("LongitudinalFrictionScaleRear", Scale, 1.2),
                    ("LateralFrictionScaleFront", Scale, 1.1),
                ]),
                [0.0; 5],
            ),
            item(
                Kind::Clutch,
                1,
                changes(&[("GearChangeTime", Set, 0.05)]),
                [0.0; 5],
            ),
            item(
                Kind::Gearbox,
                4,
                changes(&[("TopGear", Set, 4.0), ("EngineTorque", Add, 20.0)]),
                [0.0; 5],
            ),
        ])
        .fit(&car());
        let (p, was) = (fitted.powertrain, Powertrain::gtr());
        assert!((p.rear_brake.at(50.0) - 1705.0).abs() < 0.01);
        assert_eq!(p.front_brake, was.front_brake);
        assert_eq!((p.change_time, p.forward, p.added), (0.05, 4, 20.0));
        assert!((p.pull(3300.0) - 478.0).abs() < 0.01, "{}", p.pull(3300.0));
        assert!((p.traction - 1.7 * 1.2).abs() < 1e-5);
        assert!((p.braking - 1.8 * 1.1).abs() < 1e-5);
        let most = |p: &Powertrain, k: usize| p.tyres[k].most(0.0, false);
        assert!((most(&p, 1) / most(&was, 1) - 1.2).abs() < 1e-5);
        assert_eq!(most(&p, 0), most(&was, 0));
        let across = |p: &Powertrain, k: usize| p.tyres[k].across(30.0, 0.0, false);
        assert!((across(&p, 0) / across(&was, 0) - 1.1).abs() < 1e-5);
        assert_eq!(across(&p, 1), across(&was, 1));
    }

    #[test]
    fn a_gearbox_has_no_more_gears_than_the_tuning_lists() {
        let mut h = car();
        h.powertrain.gears[6] = h.powertrain.gears[5];
        h.powertrain.listed = 7;
        let top = vec![modification("TopGear", Change::Set, 8.0)];
        let fitted = kit(vec![item(Kind::Gearbox, 8, top, [0.0; 5])]).fit(&h);
        assert_eq!(fitted.powertrain.forward, 7);
    }

    #[test]
    fn the_styles_shares_add_up_to_a_bucket_at_most() {
        let with = |shares: [f32; 3]| {
            let kinds = [Kind::Tyres, Kind::Suspension, Kind::Differential];
            let parts = kinds.into_iter().zip(shares);
            let mut k = kit(parts
                .map(|(kind, s)| item(kind, 1, Vec::new(), [0.0, 0.0, 0.0, s, 0.0]))
                .collect());
            k.buckets.0[3] = vec![
                modification("TorqueSplit", Change::Add, 0.2),
                modification("FrontDrag", Change::Scale, 0.8),
                modification("GearEfficiency4", Change::Scale, 0.5),
            ];
            k.fit(&car()).powertrain
        };
        let was = Powertrain::gtr();
        let half = with([0.1, 0.4, 0.0]);
        assert!((half.front_drive - 0.5).abs() < 1e-6);
        assert!((half.drag_area / was.drag_area - 0.9).abs() < 1e-5);
        // `Gears`' element 4 is third gear.
        assert!((half.gears[2].efficiency - 0.91 * 0.75).abs() < 1e-5);
        assert_eq!(half.gears[1], was.gears[1]);
        let all = with([0.4, 0.4, 0.4]);
        assert!((all.front_drive - 0.6).abs() < 1e-6);
    }

    #[test]
    fn an_engine_brings_its_torque_and_its_revs() {
        let was = Powertrain::gtr();
        let engine = Engine {
            config: String::new(),
            torque: was.torque.scaled(0.5),
            max_rpm: was.max_rpm / 2.0,
            friction: was.friction,
            braking: was.engine_braking,
            idle: 800.0,
            added: 100.0,
            changes: Vec::new(),
            levels: [0, 10],
            potential: 0,
        };
        let mut k = kit(vec![
            item(Kind::Cooling, 10, Vec::new(), [0.0; 5]),
            item(Kind::Ecu, 10, Vec::new(), [0.0; 5]),
        ]);
        k.engine = Some(engine);
        k.induction = Induction {
            low: 0.1,
            high: 0.1,
            ..Default::default()
        };
        let p = k.fit(&car()).powertrain;
        assert_eq!((p.idle, p.added), (800.0, 50.0));
        assert!((p.pull(3300.0) - (229.0 + 50.0) * 1.1).abs() < 0.01);
        assert_eq!(p.gears[0].up_rpm, 3475.0);
    }

    /// The parts Heat's cars come with, and one bought, from the store `NFSH_STORE`
    /// points at.
    #[test]
    fn fits_the_parts_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let power = |p: &Powertrain| {
            (1..=200)
                .map(|i| p.max_rpm * i as f32 / 200.0)
                .map(|rpm| p.pull(rpm) * rpm / 5252.0)
                .fold(0.0, f32::max)
        };
        // Their makers' figures: 565, 903 and 333 hp.
        for (car, hp) in [
            ("car_nissan_gtr_2017", 565.0),
            ("car_mclaren_p1_2014", 903.0),
            ("car_bmw_m3e46_2003", 333.0),
        ] {
            let bare = crate::vehicle::read(&store, car).unwrap().handling;
            let stock = Stock::read(&store, car, car, None).unwrap();
            let kit = Kit::read(&store, car, car, stock.parts.clone()).unwrap();
            let fitted = kit.fit(&bare);
            let got = power(&fitted.powertrain);
            assert!((got / hp - 1.0).abs() < 0.03, "{car}: {got} hp");
            // Its engine item names its own tuning's engine.
            assert_eq!(fitted.powertrain.torque, bare.powertrain.torque, "{car}");
            assert_eq!(fitted.powertrain.gears, bare.powertrain.gears, "{car}");
            assert!(fitted.nitrous.is_some(), "{car}");
        }

        // Seven gears for the GT-R's six: its tuning lists a seventh.
        let car = "car_nissan_gtr_2017";
        let bare = crate::vehicle::read(&store, car).unwrap().handling;
        let mut parts = Stock::read(&store, car, car, None).unwrap().parts;
        let (items, _) = catalog(&store).unwrap();
        let seven = (items.iter()).find(|i| i.name.ends_with("/transmission7gear"));
        parts.retain(|i| i.kind != Kind::Gearbox);
        parts.extend(seven.cloned());
        let kit = Kit::read(&store, car, car, parts).unwrap();
        let p = kit.fit(&bare).powertrain;
        assert_eq!((p.forward, p.gear(7).ratio), (7, 0.65));

        // A model whose item has another name has its own parts, not its folder's first.
        let (folder, car) = ("car_porsche_carreras_2014", "car_porsche_991turbos_2018");
        let bare = (crate::vehicle::read_in(&store, folder, car).unwrap()).handling;
        let (kit, left) = Kit::of(&store, folder, car, &Bought::new()).unwrap();
        assert_eq!(left, Vec::<String>::new());
        let fitted = kit.fit(&bare).powertrain;
        assert_eq!(fitted.torque, bare.powertrain.torque);
        assert!(power(&fitted) >= power(&bare.powertrain));
        let cop = crate::vehicle::COP_CAR;
        assert!(crate::vehicle::item_name(&store, cop, cop).ends_with("_cop"));

        // Another engine brings its own parts; what doesn't fit is left out.
        let car = "car_nissan_gtr_2017";
        let stock = Stock::read(&store, car, car, None).unwrap();
        let own = stock.engine.clone().unwrap();
        let other = (items.iter())
            .find(|i| i.kind == Kind::Engine && i.name != own && stock.takes(i))
            .unwrap();
        let brakes = "items/performanceitems/brakes/brakes_3".to_string();
        let bought = Bought::from([
            (Kind::Engine, other.name.clone()),
            (Kind::Brakes, brakes.clone()),
            (Kind::Tyres, brakes.clone()),
        ]);
        let (kit, left) = Kit::of(&store, car, car, &bought).unwrap();
        assert_eq!(left, [format!("{brakes} doesn't fit {car}")]);
        assert_eq!(kit.parts.len(), 13);
        let on = |kind| kit.parts.iter().find(|i| i.kind == kind).unwrap();
        assert_eq!(
            (&on(Kind::Engine).name, &on(Kind::Brakes).name),
            (&other.name, &brakes)
        );
        assert_eq!(kit.engine, Some(Engine::read(&store, &other.name).unwrap()));

        // `nos_0_none` is no tank.
        assert_eq!(crate::parts::tank(&store, 31).unwrap(), None);
    }
}
