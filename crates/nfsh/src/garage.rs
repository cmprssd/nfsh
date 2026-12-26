//! The garage: the career's cars owned and the dealership's offers as one list over
//! the frame (`nfsh view STORE ZONE --garage`), a row selected. Enter on an owned car
//! makes it the one driven next (`--drive` takes it); on an offer it buys it. An owned
//! car's exhaust customisation is set under the list: Tab picks the setting, Left and
//! Right step it ([`crate::career::Exhaust`]); P, or a gamepad's right shoulder, opens its
//! performance parts ([`crate::workshop`]). Each is saved at once.
//!
//! A safehouse driven into opens it too ([`crate::safehouse`]).
//!
//! Heat's own garage (its Rime UI) isn't read: a plain list in its HUD font, the
//! locked offers tagged with the level they unlock at (decided by Claude).

use std::ops::Range;

use nfsh_render::{Align, Label};

use crate::career::{Career, Exhaust, grouped};
use crate::workshop::Workshop;

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Owned {
        car: String,
        driven: bool,
    },
    Offer {
        car: String,
        price: i64,
        unlocks_at: u32,
    },
}

impl Row {
    pub fn car(&self) -> &str {
        match self {
            Row::Owned { car, .. } | Row::Offer { car, .. } => car,
        }
    }
}

/// The rows shown at once; the rest scroll.
pub const SHOWN: usize = 14;

pub struct Garage {
    pub career: Career,
    pub rows: Vec<Row>,
    pub selected: usize,
    /// The exhaust setting Left and Right step, one of [`Exhaust::NAMES`].
    pub setting: usize,
    /// What the last Enter did (or why it was refused), shown under the list.
    pub said: String,
    /// Whether it is a safehouse's, driven into ([`crate::safehouse`]): it is left by day
    /// or by night.
    pub safehouse: bool,
    /// The parts menu of an owned car, over the list while it is open.
    pub workshop: Option<Workshop>,
}

impl Garage {
    /// The garage of `career`, its first row selected.
    pub fn new(career: Career) -> Self {
        let rows = rows(&career);
        Self {
            career,
            rows,
            selected: 0,
            setting: 0,
            said: String::new(),
            safehouse: false,
            workshop: None,
        }
    }

    /// Moves the selection `by` rows, stopping at either end.
    pub fn select(&mut self, by: i32) {
        if let Some(w) = &mut self.workshop {
            return w.select(&self.career, by);
        }
        let last = self.rows.len().saturating_sub(1) as i64;
        self.selected = (self.selected as i64 + i64::from(by)).clamp(0, last) as usize;
    }

    /// Opens the parts of the selected owned car; nothing on an offer. Returns why it
    /// can't, also kept in `said`.
    pub fn parts(&mut self) -> String {
        let Some(Row::Owned { car, .. }) = self.rows.get(self.selected) else {
            return String::new();
        };
        if self.workshop.is_some() {
            return String::new();
        }
        let opened = (self.career.store.as_ref())
            .ok_or_else(|| "no parts to read".to_string())
            .and_then(|store| Workshop::open(store, &self.career, car));
        self.said = match opened {
            Ok(w) => {
                self.workshop = Some(w);
                String::new()
            }
            Err(why) => why.to_ascii_uppercase(),
        };
        self.said.clone()
    }

    /// Back a step in the parts menu, out of it from its slots; false when it isn't open.
    pub fn back(&mut self) -> bool {
        let Some(w) = &mut self.workshop else {
            return false;
        };
        if !w.back() {
            self.workshop = None;
        }
        self.said.clear();
        true
    }

    /// Enter on the selected row: drive an owned car next, or buy an offer; saved. In the
    /// parts menu, its own ([`Workshop::enter`]).
    /// Returns what happened, also kept in `said`.
    pub fn enter(&mut self) -> String {
        if let Some(w) = &mut self.workshop {
            self.said = w.enter(&mut self.career).to_ascii_uppercase();
            return self.said.clone();
        }
        let Some(row) = self.rows.get(self.selected).cloned() else {
            return String::new();
        };
        let c = &mut self.career;
        let mut said = match &row {
            Row::Owned { car, .. } => {
                let err = c.drove(car);
                format!("{} drives next", title(car))
                    + &err.map(|e| format!("; {e}")).unwrap_or_default()
            }
            Row::Offer { car, .. } => {
                let level = c.level();
                match c.save.buy(&c.progression, level, car) {
                    Ok(o) => {
                        let line = format!("bought {} for ${}", title(&o.car), grouped(o.buy));
                        match c.keep() {
                            Some(e) => format!("{line}; {e}"),
                            None => line,
                        }
                    }
                    Err(e) => e,
                }
            }
        };
        self.rows = rows(&self.career);
        // The car stays selected where it moved (an offer bought joins the owned).
        if let Some(i) = self.rows.iter().position(|r| r.car() == row.car()) {
            self.selected = i;
        }
        said = said.to_ascii_uppercase();
        self.said.clone_from(&said);
        said
    }

    /// The next exhaust setting, round to the first after the last.
    pub fn next_setting(&mut self) {
        if self.workshop.is_some() {
            return;
        }
        self.setting = (self.setting + 1) % Exhaust::NAMES.len();
    }

    /// Steps the selected owned car's exhaust setting `by`; saved. Returns what
    /// happened, also kept in `said`; nothing on an offer or at either end.
    pub fn adjust(&mut self, by: i32) -> String {
        if self.workshop.is_some() {
            return String::new();
        }
        let Some(Row::Owned { car, .. }) = self.rows.get(self.selected).cloned() else {
            return String::new();
        };
        let c = &mut self.career;
        let mut e = c.save.exhaust(&car);
        let before = e;
        e.step(self.setting, by);
        if e == before {
            return String::new();
        }
        let mut said = format!(
            "{} {} {}",
            title(&car),
            Exhaust::NAMES[self.setting],
            e.steps[self.setting]
        );
        match c.save.set_exhaust(&car, e) {
            Ok(()) => {
                if let Some(err) = c.keep() {
                    said += &format!("; {err}");
                }
            }
            Err(err) => said = err,
        }
        said = said.to_ascii_uppercase();
        self.said.clone_from(&said);
        said
    }

    /// The list over a frame `w` by `h`: a title at the top left, the rows in view
    /// under it (the selected one marked `>`), each with what it is at the right of
    /// the column (`DRIVEN`, `OWNED`, a price, or the level it unlocks at), and under
    /// them what Enter does and what it last did.
    pub fn labels(&self, w: f32, h: f32) -> Vec<Label> {
        if let Some(parts) = &self.workshop {
            return parts.labels(&self.career, &self.said, w, h);
        }
        let (left, size) = (h * 0.06, h * 0.032);
        let line = size * 1.35;
        let label = |text: String, x: f32, y: f32, size: f32, align| Label {
            text,
            at: [x, y],
            size,
            align,
        };
        let level = self.career.level();
        let rows: Vec<_> = (self.rows.iter())
            .map(|row| (title(row.car()), tag(row, level)))
            .collect();
        let (mut out, mut y) = listed("GARAGE".into(), &rows, self.selected, w, h);
        if let Some(Row::Owned { car, .. }) = self.rows.get(self.selected) {
            let e = self.career.save.exhaust(car);
            let settings: Vec<String> = (Exhaust::NAMES.iter().enumerate())
                .map(|(k, name)| {
                    let mark = if k == self.setting { ">" } else { "" };
                    format!("{mark}{name} {}", e.steps[k])
                })
                .collect();
            let text = format!("EXHAUST  {}", settings.join("  "));
            out.push(label(text, left, y, size * 0.8, Align::Left));
            y += line;
        }
        let what = match self.rows.get(self.selected) {
            Some(Row::Owned { .. }) => {
                "UP/DOWN  ENTER: DRIVE NEXT  TAB, LEFT/RIGHT: EXHAUST  P OR (RB): PARTS"
            }
            Some(Row::Offer { unlocks_at, .. }) if *unlocks_at > level => "UP/DOWN  LOCKED",
            Some(Row::Offer { .. }) => "UP/DOWN  ENTER: BUY",
            None => "",
        };
        out.push(label(what.into(), left, y, size * 0.8, Align::Left));
        if self.safehouse {
            y += line;
            let what = "N OR (Y): DAY OR NIGHT  BACKSPACE OR (B): DRIVE ON";
            out.push(label(what.into(), left, y, size * 0.8, Align::Left));
        }
        if !self.said.is_empty() {
            out.push(label(
                self.said.clone(),
                left,
                y + line,
                size * 0.8,
                Align::Left,
            ));
        }
        out
    }
}

/// The rows in view of `n`: [`SHOWN`] of them, the `selected` one kept inside.
fn in_view(selected: usize, n: usize) -> Range<usize> {
    let start = selected
        .saturating_sub(SHOWN / 2)
        .min(n.saturating_sub(SHOWN));
    start..(start + SHOWN).min(n)
}

/// A list over a frame `w` by `h`: its `name` at the top left, the `rows` in view under it
/// (the `selected` one marked `>`), each with its tag at the right of the column, and which
/// they are when there are more; with the height the next line goes at.
pub fn listed(
    name: String,
    rows: &[(String, String)],
    selected: usize,
    w: f32,
    h: f32,
) -> (Vec<Label>, f32) {
    let (left, size) = (h * 0.06, h * 0.032);
    let right = left + (w * 0.6).min(h * 1.1);
    let line = size * 1.35;
    let label = |text: String, x: f32, y: f32, size: f32, align| Label {
        text,
        at: [x, y],
        size,
        align,
    };
    let mut out = vec![label(name, left, h * 0.1, h * 0.05, Align::Left)];
    let range = in_view(selected, rows.len());
    let mut y = h * 0.17;
    for i in range.clone() {
        let (row, tag) = &rows[i];
        let mark = if i == selected { "> " } else { "  " };
        out.push(label(format!("{mark}{row}"), left, y, size, Align::Left));
        out.push(label(tag.clone(), right, y, size, Align::Right));
        y += line;
    }
    y += line * 0.5;
    if range.len() < rows.len() {
        let text = format!("{}-{} OF {}", range.start + 1, range.end, rows.len());
        out.push(label(text, right, y, size * 0.8, Align::Right));
        y += line;
    }
    (out, y)
}

/// The career's rows: the cars owned in the order bought, then the offers not owned,
/// those open at its level first, cheapest first, then the locked by the level they
/// unlock at.
pub fn rows(c: &Career) -> Vec<Row> {
    let level = c.level();
    let driven = c.save.car();
    let mut rows: Vec<Row> = (c.save.cars.iter())
        .map(|car| Row::Owned {
            car: car.clone(),
            driven: car == driven,
        })
        .collect();
    let mut offers: Vec<_> = (c.progression.cars.iter())
        .filter(|o| !c.save.owns(&o.car))
        .collect();
    offers.sort_by_key(|o| {
        let locked = o.unlocks_at > level;
        (
            locked,
            if locked { o.unlocks_at } else { 0 },
            o.buy,
            o.car.clone(),
        )
    });
    rows.extend(offers.into_iter().map(|o| Row::Offer {
        car: o.car.clone(),
        price: o.buy,
        unlocks_at: o.unlocks_at,
    }));
    rows
}

/// A car's name as the list reads it: `car_ford_mustang_1965` is `FORD MUSTANG 1965`.
pub fn title(car: &str) -> String {
    let name = car.strip_prefix("car_").unwrap_or(car);
    name.replace('_', " ").to_ascii_uppercase()
}

/// What a row is, at the right of the list.
fn tag(row: &Row, level: u32) -> String {
    match row {
        Row::Owned { driven: true, .. } => "DRIVEN".into(),
        Row::Owned { .. } => "OWNED".into(),
        Row::Offer {
            price, unlocks_at, ..
        } if *unlocks_at > level => {
            format!("LV {unlocks_at}  ${}", grouped(*price))
        }
        Row::Offer { price, .. } => format!("${}", grouped(*price)),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::career::Save;
    use frostbite::progression::{Offer, Progression};

    fn offer(car: &str, unlocks_at: u32, buy: i64) -> Offer {
        Offer {
            car: car.into(),
            folder: car.into(),
            model: car.into(),
            buy,
            sell: buy / 2,
            unlocks_at,
        }
    }

    pub(crate) fn garage(path: Option<std::path::PathBuf>) -> Garage {
        let progression = Progression {
            rep_thresholds: vec![0, 300, 2950],
            bank_by_level: vec![0, 11000, 11750, 12250],
            rep_by_level: vec![0, 1000, 1250, 1500],
            place_scales: vec![0.9, 0.8, 0.7, 0.6, 0.5, 0.4],
            base_fine: 10000,
            initial_bank: 0,
            cars: vec![
                offer("car_nissan_gtr_2017", 1, 30000),
                offer("car_ford_mustang_1965", 2, 23500),
                offer("car_porsche_991turbos_2018_icon", 1, 9000),
                offer("car_bmw_m3_2018", 1, 12000),
            ],
            starters: vec![],
        };
        let mut save = Save::new(&progression, "car_nissan_gtr_2017");
        save.bank = 10000;
        Garage::new(Career {
            save,
            path,
            progression,
            heat: None,
            store: None,
        })
    }

    #[test]
    fn the_rows_are_the_owned_then_the_open_then_the_locked() {
        let g = garage(None);
        let cars: Vec<&str> = g.rows.iter().map(Row::car).collect();
        assert_eq!(
            cars,
            [
                "car_nissan_gtr_2017",
                "car_porsche_991turbos_2018_icon",
                "car_bmw_m3_2018",
                "car_ford_mustang_1965"
            ]
        );
        assert_eq!(title("car_ford_mustang_1965"), "FORD MUSTANG 1965");
    }

    #[test]
    fn the_list_reads_its_rows_with_the_first_selected() {
        let g = garage(None);
        let texts: Vec<String> = g
            .labels(1280.0, 720.0)
            .into_iter()
            .map(|l| l.text)
            .collect();
        let want = [
            "GARAGE",
            "> NISSAN GTR 2017",
            "DRIVEN",
            "  PORSCHE 991TURBOS 2018 ICON",
            "$9,000",
            "  BMW M3 2018",
            "$12,000",
            "  FORD MUSTANG 1965",
            "LV 2  $23,500",
            "EXHAUST  >OVERRUN 0  TIMBRE 0  TONE 0  RESONANCE 0",
            "UP/DOWN  ENTER: DRIVE NEXT  TAB, LEFT/RIGHT: EXHAUST  P OR (RB): PARTS",
        ];
        assert_eq!(texts, want);
        // Everything is on the frame and in ASCII, which the font has.
        for l in g.labels(1280.0, 720.0) {
            assert!(l.text.is_ascii());
            assert!((0.0..1280.0).contains(&l.at[0]) && (0.0..720.0).contains(&l.at[1]));
        }
    }

    #[test]
    fn a_safehouses_says_how_it_is_left() {
        let mut g = garage(None);
        let says = |g: &Garage| {
            (g.labels(1280.0, 720.0).iter()).any(|l| l.text.ends_with("BACKSPACE OR (B): DRIVE ON"))
        };
        assert!(!says(&g));
        g.safehouse = true;
        assert!(says(&g));
    }

    #[test]
    fn the_selection_stops_at_the_ends_and_scrolls() {
        let mut g = garage(None);
        g.select(-1);
        assert_eq!(g.selected, 0);
        g.select(10);
        assert_eq!(g.selected, 3);
        assert_eq!(in_view(g.selected, g.rows.len()), 0..4);
        // A long list keeps the selected row in view.
        let car = |i| format!("car_{i:02}");
        g.rows = (0..40)
            .map(|i| Row::Owned {
                car: car(i),
                driven: false,
            })
            .collect();
        for at in [0, 5, 20, 39] {
            g.selected = at;
            let r = in_view(g.selected, g.rows.len());
            assert!(r.contains(&at) && r.len() == SHOWN, "{at}: {r:?}");
        }
        let texts: Vec<String> = g
            .labels(1280.0, 720.0)
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert!(texts.contains(&"27-40 OF 40".to_string()), "{texts:?}");
    }

    #[test]
    fn enter_buys_an_offer_and_drives_an_owned_car() {
        let dir = std::env::temp_dir().join(format!("nfsh-garage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("career.txt");
        let mut g = garage(Some(path.clone()));
        // Too dear, then locked: refused, nothing changes.
        g.selected = 2;
        assert!(g.enter().contains("COSTS $12000"), "{}", g.said);
        g.select(1);
        assert!(g.enter().contains("UNLOCKS AT LEVEL 2"));
        assert_eq!((g.career.save.bank, g.career.save.cars.len()), (10000, 1));
        assert!(!path.exists(), "a refusal saves nothing");
        // Bought: joins the owned, still selected, saved.
        g.selected = 1;
        assert_eq!(g.enter(), "BOUGHT PORSCHE 991TURBOS 2018 ICON FOR $9,000");
        assert_eq!(g.career.save.bank, 1000);
        assert_eq!(g.selected, 1);
        assert_eq!(
            g.rows[1],
            Row::Owned {
                car: "car_porsche_991turbos_2018_icon".into(),
                driven: false
            }
        );
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(
            saved.contains("car car_porsche_991turbos_2018_icon"),
            "{saved}"
        );
        // Driven next: marked, and saved for `--drive`.
        assert_eq!(g.enter(), "PORSCHE 991TURBOS 2018 ICON DRIVES NEXT");
        assert_eq!(
            g.rows[0],
            Row::Owned {
                car: "car_nissan_gtr_2017".into(),
                driven: false
            }
        );
        assert_eq!(tag(&g.rows[1], 1), "DRIVEN");
        let (loaded, kept, _) = crate::career::load(&path, || panic!("should read"));
        assert!(kept);
        assert_eq!(loaded.car(), "car_porsche_991turbos_2018_icon");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_exhaust_is_stepped_on_an_owned_car_and_saved() {
        let dir = std::env::temp_dir().join(format!("nfsh-garage-ex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("career.txt");
        let mut g = garage(Some(path.clone()));
        assert_eq!(g.adjust(-1), "", "already stock");
        assert_eq!(g.adjust(1), "NISSAN GTR 2017 OVERRUN 1");
        g.adjust(1);
        g.next_setting();
        g.next_setting();
        assert_eq!(g.adjust(1), "NISSAN GTR 2017 TONE 1");
        let texts: Vec<String> = (g.labels(1280.0, 720.0).into_iter())
            .map(|l| l.text)
            .collect();
        assert!(
            texts.contains(&"EXHAUST  OVERRUN 2  TIMBRE 0  >TONE 1  RESONANCE 0".to_string()),
            "{texts:?}"
        );
        let (loaded, _, _) = crate::career::load(&path, || panic!("should read"));
        assert_eq!(loaded.exhaust("car_nissan_gtr_2017").steps, [2, 0, 1, 0]);
        // Round from the last setting to the first; an offer has no exhaust.
        g.next_setting();
        g.next_setting();
        assert_eq!(g.setting, 0);
        g.selected = 1;
        assert_eq!(g.adjust(1), "");
        assert!(!(g.labels(1280.0, 720.0).iter()).any(|l| l.text.starts_with("EXHAUST")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
