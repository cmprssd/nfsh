//! The player's career: bank, rep and the cars owned, kept in nfsh's own small save
//! file (`~/.nfsh/career.txt`, or `$NFSH_SAVE`) and earned by Heat's progression
//! values ([`frostbite::progression`]): a race finished pays its level's bank and rep,
//! an escape its level's rep, a bust costs the base fine.
//!
//! The file is text, one `key value` a line (`bank 11000`, `rep 1000`, `car
//! car_nissan_gtr_2017`); written whole to a temporary file and renamed over the old
//! one, so a crash mid-write leaves the last save. A file that can't be read starts a
//! new career, saying so, and is kept beside as `.bad` rather than overwritten.

use std::path::{Path, PathBuf};

use frostbite::progression::{Payout, Progression};

/// What a career holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Save {
    pub bank: i64,
    pub rep: i64,
    /// The cars owned, by name, in the order bought; never empty once started.
    pub cars: Vec<String>,
}

/// The longest save file read: a few hundred cars at most.
const MAX_BYTES: u64 = 64 * 1024;

impl Save {
    /// A new career: Heat's opening bank, no rep, and the car nfsh drives.
    pub fn new(p: &Progression, car: &str) -> Self {
        Self {
            bank: p.initial_bank.max(0),
            rep: 0,
            cars: vec![car.to_string()],
        }
    }

    pub fn to_text(&self) -> String {
        let mut s = format!("# nfsh career\nbank {}\nrep {}\n", self.bank, self.rep);
        for c in &self.cars {
            s += &format!("car {c}\n");
        }
        s
    }

    /// Parses a save; any line it doesn't understand, a negative or missing bank or
    /// rep, or no car, is an error.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (mut bank, mut rep, mut cars) = (None, None, Vec::new());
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
                _ => return Err(bad()),
            }
        }
        match (bank, rep) {
            (Some(bank), Some(rep)) if !cars.is_empty() => Ok(Self { bank, rep, cars }),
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

/// Where the save is: `$NFSH_SAVE`, else `~/.nfsh/career.txt`.
pub fn default_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("NFSH_SAVE") {
        return Some(PathBuf::from(p));
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(Path::new(&home).join(".nfsh").join("career.txt"))
}

/// The save at `path`, or a new career (`fresh`) when there is none or it can't be
/// read; a bad file is moved aside to `<path>.bad`. The second value says what
/// happened, for stderr.
pub fn load(path: &Path, fresh: impl FnOnce() -> Save) -> (Save, String) {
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
            Ok(s) => (s, format!("career: {shown}")),
            Err(e) => (fresh(), set_aside(path, &e)),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            (fresh(), format!("career: new, kept in {shown} once earned"))
        }
        Err(e) => (fresh(), set_aside(path, &e.to_string())),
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
        self.earn(pay, "race won")
    }

    /// A pursuit escaped: the level's rep, no bank (decided by Claude, pending review:
    /// Heat converts the night's heat into rep when it is banked).
    pub fn escaped(&mut self) -> String {
        let rep = self.progression.payout(self.level(), 1).rep;
        self.earn(Payout { bank: 0, rep }, "escaped")
    }

    /// Busted: the base fine, as far as the bank goes.
    pub fn busted(&mut self) -> String {
        let fine = self.progression.base_fine.min(self.save.bank);
        self.earn(
            Payout {
                bank: -fine,
                rep: 0,
            },
            "busted",
        )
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
        if let Some(path) = &self.path
            && let Err(e) = store(path, &self.save)
        {
            line += &format!("; not saved to {}: {e}", path.display());
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progression() -> Progression {
        Progression {
            rep_thresholds: vec![0, 300, 2950],
            bank_by_level: vec![0, 11000, 11750, 12250],
            rep_by_level: vec![0, 1000, 1250, 1500],
            place_scales: vec![0.9, 0.8, 0.7, 0.6, 0.5, 0.4],
            base_fine: 10000,
            initial_bank: 0,
            cars: vec![],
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
        c.busted();
        assert_eq!(c.save.bank, 0, "the fine stops at an empty bank");
        c.escaped();
        assert_eq!((c.save.bank, c.save.rep), (0, 1000));
        c.save.bank = 25000;
        c.busted();
        assert_eq!(c.save.bank, 15000);
    }

    #[test]
    fn the_save_round_trips() {
        let path = scratch("round");
        let mut c = career(Some(path.clone()));
        c.save.cars.push("car_ford_mustang_1965".into());
        c.finished(1);
        let (loaded, said) = load(&path, || panic!("should read"));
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
            let (s, said) = load(&path, fresh);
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
        assert!(load(&path, fresh).1.contains("unreadable"));
        std::fs::write(&path, vec![b'#'; MAX_BYTES as usize + 1]).unwrap();
        assert!(load(&path, fresh).1.contains("unreadable"));
        let (s, said) = load(&path.with_file_name("none.txt"), fresh);
        assert_eq!(s, fresh());
        assert!(said.contains("new"), "{said}");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
