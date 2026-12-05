//! The player's career: bank, rep and the cars owned, kept in nfsh's own small save
//! file (`~/.nfsh/career.txt`, or `$NFSH_SAVE`) and earned by Heat's progression
//! values ([`frostbite::progression`]): a race finished pays its level's bank and rep,
//! an escape its level's rep, a bust costs the base fine.
//!
//! The file is text, one `key value` a line (`bank 11000`, `rep 1000`, `car
//! car_nissan_gtr_2017`, `driven car_nissan_gtr_2017`); written whole to a temporary file and renamed over the old
//! one, so a crash mid-write leaves the last save. A file that can't be read starts a
//! new career, saying so, and is kept beside as `.bad` rather than overwritten.

use std::path::{Path, PathBuf};

use frostbite::progression::{Offer, Payout, Progression};

/// What a career holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Save {
    pub bank: i64,
    pub rep: i64,
    /// The cars owned, by name, in the order bought; never empty once started.
    pub cars: Vec<String>,
    /// The car last driven, if one was.
    pub driven: Option<String>,
}

/// The longest save file read: a few hundred cars at most.
const MAX_BYTES: u64 = 64 * 1024;

impl Save {
    /// A new career: Heat's opening bank, no rep, and `car`.
    pub fn new(p: &Progression, car: &str) -> Self {
        Self {
            bank: p.initial_bank.max(0),
            rep: 0,
            cars: vec![car.to_string()],
            driven: None,
        }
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
        s
    }

    /// Parses a save; any line it doesn't understand, a negative or missing bank or
    /// rep, or no car, is an error.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (mut bank, mut rep, mut cars, mut driven) = (None, None, Vec::new(), None);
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
                "car" if is_name(value) => cars.push(value.to_string()),
                "driven" if is_name(value) => driven = Some(value.to_string()),
                _ => return Err(bad()),
            }
        }
        match (bank, rep) {
            (Some(bank), Some(rep)) if !cars.is_empty() => Ok(Self {
                bank,
                rep,
                cars,
                driven,
            }),
            _ => Err("bank, rep or a car missing".into()),
        }
    }
}

/// A car's name as Heat writes it: `car_` then letters, digits and underscores.
fn is_name(s: &str) -> bool {
    s.starts_with("car_")
        && s.len() <= 128
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The car a career made without a choice starts with: Heat's first starter, by name
/// (decided by Claude, pending review), else [`frostbite::vehicle::DEFAULT_CAR`].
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

/// A career being played: the save, where it is kept, and Heat's values.
pub struct Career {
    pub save: Save,
    pub path: Option<PathBuf>,
    pub progression: Progression,
}

impl Career {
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

    /// A pursuit escaped at heat `heat`: `rep` banked (the escape's and the heat score
    /// converted, [`crate::pursuit::Pursuit::escape_rep`]), no bank.
    pub fn escaped(&mut self, rep: i64, heat: u32) -> String {
        self.earn(Payout { bank: 0, rep }, &format!("escaped at heat {heat}"))
    }

    /// Busted at heat `heat`: the base fine times the heat level
    /// ([`frostbite::heat::Heat::fine`]), as far as the bank goes; the heat built is lost.
    pub fn busted(&mut self, heat: u32) -> String {
        let fine =
            frostbite::heat::Heat::fine(self.progression.base_fine, heat).min(self.save.bank);
        self.earn(
            Payout {
                bank: -fine,
                rep: 0,
            },
            &format!("busted at heat {heat}"),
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

/// `nfsh career STORE [start CAR | buy CAR | sell CAR]`: the career kept in
/// [`default_path`], with Heat's values from the store: its bank, rep, level and cars,
/// and what the dealership sells at its level; starting a new one with a starter car,
/// or buying or selling a car, first, saved.
pub fn run(store: &Path, action: Option<(&str, &str)>) -> Result<String, String> {
    let store = frostbite::store::Store::open(store).map_err(|e| e.to_string())?;
    let progression = Progression::read(&store).map_err(|e| e.to_string())?;
    let path = default_path().ok_or("career: no home folder to keep it in")?;
    let (save, kept, said) = load(&path, || {
        Save::new(&progression, first_starter(&progression))
    });
    eprintln!("{said}");
    let mut c = Career {
        save,
        path: Some(path),
        progression,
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
            _ => Err(format!("{what}: not start, buy or sell")),
        }?;
        if let Some(e) = c.keep() {
            return Err(e);
        }
        out += &format!("{done}\n\n");
    }
    out += &listing(&c);
    Ok(out)
}

/// The career as text: bank, rep, level, the cars owned (the one driven marked), then
/// the dealership's offers unlocked at its level, cheapest first.
pub fn listing(c: &Career) -> String {
    let level = c.level();
    let mut s = format!(
        "bank ${}, rep {}, level {level}\n\nowned ({}):\n",
        c.save.bank,
        c.save.rep,
        c.save.cars.len()
    );
    for car in &c.save.cars {
        let mark = if car == c.save.car() { " (driven)" } else { "" };
        let sell = (c.progression.offer(car))
            .map(|o| format!(", sells for ${}", o.sell))
            .unwrap_or_default();
        s += &format!("  {car}{sell}{mark}\n");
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
mod tests {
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

    fn career(path: Option<PathBuf>) -> Career {
        let progression = progression();
        Career {
            save: Save::new(&progression, "car_nissan_gtr_2017"),
            path,
            progression,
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
        let line = c.escaped(4321, 2);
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
    }
}
