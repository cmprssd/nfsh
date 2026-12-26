//! `view --drive`: the safehouses a free drive can go into ([`frostbite::safehouses`]): in
//! one's box its name shows ([`Driving::safehouse`]); entered
//! ([`Driving::enter_safehouse`]), the night's rep is banked and the garage opens over the
//! frame, nothing moving; left ([`Driving::leave_safehouse`]), the drive goes on from its
//! door, by day or by night, in the car picked there: read and drawn on the streaming
//! thread ([`crate::streaming::Streaming::car`]) while it is held, `LOADING` shown.

use frostbite::safehouses::Safehouse;

use crate::drive::Driving;
use crate::events::CLEAR;
use crate::garage::Garage;
use crate::streaming::Wanted;

impl Driving {
    /// The safehouse the car is at; none in a race, a pursuit or a garage.
    pub fn safehouse(&self) -> Option<&Safehouse> {
        (self.roaming()?.safehouses.iter()).find(|s| s.contains(self.car.position))
    }

    /// Goes into the safehouse the car is at, if it is at one: it stops at its door, facing
    /// out, the night is banked and the garage opens.
    pub fn enter_safehouse(&mut self) {
        let Some((at, heading, district)) = self
            .safehouse()
            .map(|s| (s.at.trans, s.heading(), s.district.clone()))
        else {
            return;
        };
        let Some(mut career) = self.career.take() else {
            eprintln!("  safehouse: no career to open its garage with");
            return;
        };
        eprintln!("  safehouse: {}", district.to_lowercase());
        let banked = career.bank("at the safehouse");
        let mut garage = Garage::new(career);
        garage.safehouse = true;
        if let Some(line) = banked {
            eprintln!("{line}");
            garage.said = "THE NIGHT'S REP IS BANKED".into();
        }
        self.garage = Some(Box::new(garage));
        self.put(at, heading);
    }

    /// Leaves the garage, if the car is in one, and drives on: in the car picked there,
    /// held until it has come, when the world streams; else from the next start.
    pub fn leave_safehouse(&mut self) {
        let Some(garage) = self.garage.take() else {
            return;
        };
        let career = garage.career;
        self.drive_career_car(&career);
        self.career = Some(career);
        // What came to the door before it was gone into.
        let door = [self.car.position];
        if let Some(traffic) = &mut self.traffic {
            traffic.clear(&door, CLEAR);
        }
        if let Some(parked) = &mut self.parked {
            parked.clear(&door, CLEAR);
        }
    }

    /// Asks for `career`'s car, when it isn't the one driven or its parts aren't those on it: held until it has come, when
    /// the world streams; else driven from the next start.
    pub fn drive_career_car(&mut self, career: &crate::career::Career) {
        let next = career.save.car();
        let wanted = match career.progression.car(next) {
            Some(o) => (o.folder.clone(), o.model.clone()),
            None => (next.to_string(), next.to_string()),
        };
        let bought = career.save.bought(next);
        if wanted.1 != self.name || bought != self.bought {
            match &mut self.streaming {
                Some(s) => {
                    eprintln!("  {next} on its way");
                    s.car(Wanted {
                        kept: career.save.exhausts.get(next).copied(),
                        folder: wanted.0,
                        model: wanted.1.clone(),
                        bought,
                    });
                    self.swap.coming = Some(wanted.1);
                }
                None => eprintln!("  {next} is driven from the next start"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Input;
    use crate::events::tests::free;
    use frostbite::fitting::Bought;
    use frostbite::level::Transform;
    use frostbite::parts::Kind;

    const GAS: Input = Input {
        throttle: 1.0,
        brake: 0.0,
        steer: 0.0,
        nitrous: false,
    };

    /// A drive at the origin, a safehouse's door 10 m ahead facing +x, with a night's rep
    /// to bank.
    fn near() -> Driving {
        let mut d = free(Vec::new());
        d.events.as_mut().unwrap().safehouses = vec![Safehouse {
            tag: "d7_z1_safehouse_1".into(),
            district: "EDEN SHORES".into(),
            at: Transform {
                right: [0.0, 0.0, -1.0],
                up: [0.0, 1.0, 0.0],
                forward: [1.0, 0.0, 0.0],
                trans: [0.0, 0.0, 10.0],
            },
            half: [20.0, 5.0, 20.0],
        }];
        let mut c = crate::garage::tests::garage(None).career;
        (c.save.unbanked, c.save.heat) = (500, 100);
        d.career = Some(c);
        d
    }

    #[test]
    fn a_safehouse_banks_the_night_holds_the_car_and_lets_it_go() {
        let mut d = near();
        d.enter_safehouse();
        let g = d.garage.as_ref().unwrap();
        let save = &g.career.save;
        assert_eq!((save.rep, save.unbanked, save.heat), (500, 0, 0));
        assert!(d.safehouse().is_none() && d.career.is_none());
        for _ in 0..60 {
            d.step(GAS, 1.0 / 60.0);
        }
        assert_eq!(d.car.position, [0.0, 0.0, 10.0]);
        d.leave_safehouse();
        assert!(d.garage.is_none() && d.career.as_ref().unwrap().save.rep == 500);
        // Out of the door, the way it faces.
        for _ in 0..60 {
            d.step(GAS, 1.0 / 60.0);
        }
        assert!(d.car.position[0] > 1.0, "{:?}", d.car.position);
        assert!((d.car.position[2] - 10.0).abs() < 0.1);
        assert!(d.safehouse().is_some(), "offered again");
    }

    /// The car picked in the garage is held at the door until it has come, then driven
    /// from there; one that can't be read leaves the last one driving.
    #[test]
    fn the_car_picked_is_driven_from_the_door_once_it_has_come() {
        use crate::streaming::Streaming;
        use crate::streaming::tests::{flat, row};
        use std::sync::Arc;
        let mut d = near();
        let home = crate::drive::Surface::of(vec![Arc::new(flat(0))]);
        d.streaming = Some(Streaming::new(row(2), Vec::new(), &home, &[0], |z| {
            Ok(flat(z))
        }));
        let picked = |d: &mut Driving, car: &str| {
            d.enter_safehouse();
            let save = &mut d.garage.as_mut().unwrap().career.save;
            save.cars.push(car.into());
            save.driven = Some(car.into());
            d.leave_safehouse();
        };
        picked(&mut d, "car_bmw_m3_2018");
        assert_eq!(d.swap.coming.as_deref(), Some("car_bmw_m3_2018"));
        assert!(d.safehouse().is_none(), "none offered while it comes");
        let mut steps = 0;
        while d.swap.coming.is_some() {
            assert_eq!(d.car.position, [0.0, 0.0, 10.0], "held");
            d.step(GAS, 1.0 / 60.0);
            steps += 1;
            assert!(steps < 100_000, "it never came");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!((d.name.as_str(), d.voice), ("car_bmw_m3_2018", 7));
        for _ in 0..60 {
            d.step(GAS, 1.0 / 60.0);
        }
        assert!(d.car.position[0] > 1.0, "{:?}", d.car.position);
        // The same car with a part bought comes again, with it on.
        d.put([0.0, 0.0, 10.0], 90.0);
        d.enter_safehouse();
        let bought = Bought::from([(Kind::Brakes, "items/performanceitems/brakes/b".into())]);
        let save = &mut d.garage.as_mut().unwrap().career.save;
        save.parts.insert("car_bmw_m3_2018".into(), bought.clone());
        d.leave_safehouse();
        assert!(d.swap.coming.is_some());
        while d.swap.coming.is_some() {
            d.step(GAS, 1.0 / 60.0);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(d.bought, bought);
        d.put([0.0, 0.0, 10.0], 90.0);
        picked(&mut d, "broken");
        while d.swap.coming.is_some() {
            d.step(GAS, 1.0 / 60.0);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(d.name, "car_bmw_m3_2018");
    }

    #[test]
    fn none_is_entered_chased_far_from_it_or_without_a_career() {
        let mut d = near();
        d.cops = Some(Box::new(crate::drive::tests::chased_by(
            crate::drive::tests::still(),
        )));
        d.enter_safehouse();
        assert!(d.garage.is_none() && d.career.as_ref().unwrap().save.unbanked == 500);
        d.cops = None;
        d.car.position[2] = -20.0;
        assert!(d.safehouse().is_none());
        d.enter_safehouse();
        assert!(d.garage.is_none());
        d.car.position[2] = 0.0;
        d.career = None;
        d.enter_safehouse();
        assert!(d.garage.is_none() && d.safehouse().is_some());
    }
}
