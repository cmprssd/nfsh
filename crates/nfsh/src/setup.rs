//! `nfsh setup`: the setup screen of a complete install, such as the disc's. The player
//! picks the languages and one Look (or, in the advanced section, each tier), sees
//! every file the copy keeps with its exact size and the running total, and copies it
//! to the local drive or plays from the disc. The screen is text, drawn in the terminal
//! and driven by typed lines, so a test plays it with no window or terminal.

use std::io::{self, BufRead, Write};
use std::path::Path;

use frostbite::copy::{self, Choice, PartFile, Planned};
use frostbite::plan::tier;
use frostbite::store::Store;
use frostbite::{Error, Result};

use crate::install::BARE_MINIMUM;
use crate::inventory::size;

/// The Look choice, which sets every tier at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Everything, as Heat draws it.
    Original,
    /// The textures' top mip and the meshes' LOD 0 left out.
    Reduced,
    /// The bare minimum (`nfsh install --bare-minimum`).
    Minimum,
}

pub const LOOKS: [Look; 3] = [Look::Original, Look::Reduced, Look::Minimum];

impl Look {
    /// The tiers it leaves out, sorted.
    pub fn cut(self) -> Vec<u8> {
        let slugs: &[&str] = match self {
            Look::Original => &[],
            Look::Reduced => &["mip0", "lod0"],
            Look::Minimum => &BARE_MINIMUM,
        };
        let mut cut: Vec<u8> = slugs.iter().filter_map(|s| tier::of_slug(s)).collect();
        cut.sort_unstable();
        cut
    }

    fn name(self) -> &'static str {
        match self {
            Look::Original => "Original",
            Look::Reduced => "Reduced",
            Look::Minimum => "Minimum",
        }
    }

    fn says(self) -> &'static str {
        match self {
            Look::Original => "everything, as Heat draws it",
            Look::Reduced => "the textures' top mip and the meshes' LOD 0 left out",
            Look::Minimum => {
                "the textures' top three mips, the meshes' LOD 0 and 1, cutscene video, \
                 voices and music left out"
            }
        }
    }
}

/// Where the game is played from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The chosen files copied to a folder on the local drive.
    Copy,
    /// Straight from the source (the disc), nothing copied.
    Play,
}

/// What the player went with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Copy(Choice),
    Play(Choice),
    Quit,
}

/// A row the player can pick by its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Language(usize),
    Look(Look),
    Tier(u8),
    Mode(Mode),
}

/// What copying a choice writes: [`frostbite::copy::planned`] on the source install,
/// or a stand-in in the tests.
pub type Plan<'a> = Box<dyn Fn(&Choice) -> Result<Planned> + 'a>;

/// The setup screen's state.
pub struct Setup<'a> {
    /// The source install's files and its parts' names.
    files: Vec<PartFile>,
    parts: Vec<String>,
    plan: Plan<'a>,
    source: String,
    /// The folder a copy goes to; without one only playing from the disc is offered.
    dest: Option<String>,
    /// The languages the source holds, and whether each is kept.
    languages: Vec<(String, bool)>,
    cut: Vec<u8>,
    mode: Mode,
    advanced: bool,
    /// Why the last line typed did nothing, shown once.
    note: Option<String>,
    /// Whether the source's files are in its load's order, as `nfsh disc check` passed.
    in_load_order: bool,
}

impl<'a> Setup<'a> {
    /// The screen over an install's `files` (`parts` naming their parts), English kept
    /// if it holds it (else its first language), the original look, copying when there
    /// is a `dest`.
    pub fn new(
        files: Vec<PartFile>,
        parts: Vec<String>,
        plan: Plan<'a>,
        source: String,
        dest: Option<String>,
    ) -> Self {
        let mut names: Vec<String> = Vec::new();
        for f in &files {
            let Some(p) = parts.get(usize::from(f.part)) else {
                continue;
            };
            if p != "base" && p != "others" && !names.contains(p) {
                names.push(p.clone());
            }
        }
        let english = names.iter().any(|n| n == "en");
        let languages = (names.into_iter().enumerate())
            .map(|(i, n)| {
                let keep = if english { n == "en" } else { i == 0 };
                (n, keep)
            })
            .collect();
        let mode = if dest.is_some() {
            Mode::Copy
        } else {
            Mode::Play
        };
        Self {
            files,
            parts,
            plan,
            source,
            dest,
            languages,
            cut: Vec::new(),
            mode,
            advanced: false,
            note: None,
            in_load_order: false,
        }
    }

    /// The screen, for a source whose files are in its load's order (or not).
    pub fn in_load_order(mut self, ordered: bool) -> Self {
        self.in_load_order = ordered;
        self
    }

    /// The choice as it stands.
    pub fn choice(&self) -> Choice {
        self.choice_cutting(self.cut.clone())
    }

    fn choice_cutting(&self, cut: Vec<u8>) -> Choice {
        let languages = (self.languages.iter())
            .filter(|(_, keep)| *keep)
            .map(|(n, _)| n.clone())
            .collect();
        Choice {
            languages: Some(languages),
            cut,
        }
    }

    /// The Look the tiers cut make, if they make one.
    pub fn look(&self) -> Option<Look> {
        LOOKS.into_iter().find(|l| l.cut() == self.cut)
    }

    /// The tiers the source's files hold that can be cut, in order.
    fn tiers(&self) -> Vec<u8> {
        let mut tiers: Vec<u8> = (self.files.iter())
            .map(|f| f.tier)
            .filter(|&t| tier::slug(t).is_some())
            .collect();
        tiers.sort_unstable();
        tiers.dedup();
        tiers
    }

    /// The rows the player picks from, in the order they are numbered.
    fn items(&self) -> Vec<Item> {
        let mut items: Vec<Item> = (0..self.languages.len()).map(Item::Language).collect();
        items.extend(LOOKS.map(Item::Look));
        if self.advanced {
            items.extend(self.tiers().into_iter().map(Item::Tier));
        }
        items.extend([Item::Mode(Mode::Copy), Item::Mode(Mode::Play)]);
        items
    }

    /// Picks row `n` (from 1): a language kept or not, a Look, a tier kept or not, or
    /// where to play from.
    pub fn pick(&mut self, n: usize) {
        let Some(item) = n.checked_sub(1).and_then(|i| self.items().get(i).copied()) else {
            self.note = Some(format!("no row {n}"));
            return;
        };
        match item {
            Item::Language(i) => self.languages[i].1 ^= true,
            Item::Look(l) => self.cut = l.cut(),
            Item::Tier(t) => {
                match self.cut.iter().position(|&c| c == t) {
                    Some(at) => {
                        self.cut.remove(at);
                    }
                    None => self.cut.push(t),
                }
                self.cut.sort_unstable();
            }
            Item::Mode(Mode::Copy) if self.dest.is_none() => {
                self.note = Some("copying needs a folder: nfsh setup SOURCE DEST".into());
            }
            Item::Mode(m) => self.mode = m,
        }
    }

    /// Takes one typed line: a row's number, `a` for the advanced section, `g` to go,
    /// `q` to quit. `Some` once the player has gone or quit.
    pub fn line(&mut self, line: &str) -> Option<Outcome> {
        let line = line.trim();
        if let Ok(n) = line.parse::<usize>() {
            self.pick(n);
            return None;
        }
        match line {
            "a" => self.advanced ^= true,
            "q" => return Some(Outcome::Quit),
            "g" if !self.languages.iter().any(|(_, k)| *k) => {
                self.note = Some("keep at least one language".into());
            }
            "g" => {
                return Some(match self.mode {
                    Mode::Copy => Outcome::Copy(self.choice()),
                    Mode::Play => Outcome::Play(self.choice()),
                });
            }
            "" => {}
            _ => self.note = Some(format!("{line:?}: type a row's number, a, g or q")),
        }
        None
    }

    /// The screen as text; why it can't be sized, if the source refuses the choice.
    pub fn screen(&mut self) -> String {
        let mut out = format!("nfsh setup: {}\n", self.source);
        let all = (self.plan)(&self.choice_cutting(Vec::new()));
        let planned = (self.plan)(&self.choice());
        let mut n = 0;
        let mut row = |out: &mut String, mark: &str, text: String| {
            n += 1;
            out.push_str(&format!("{n:>3} {mark} {text}\n"));
        };
        out.push_str("\nLanguages\n");
        for (name, keep) in self.languages.clone() {
            let bytes: u64 = (self.files.iter())
                .filter(|f| self.parts.get(usize::from(f.part)) == Some(&name))
                .filter(|f| !self.cut.contains(&f.tier))
                .map(|f| f.size)
                .sum();
            let mark = if keep { "[x]" } else { "[ ]" };
            row(&mut out, mark, format!("{name:<10} {:>11}", size(bytes)));
        }
        out.push_str("\nLook\n");
        for l in LOOKS {
            let total = (self.plan)(&self.choice_cutting(l.cut()));
            let mark = if self.look() == Some(l) { "(o)" } else { "( )" };
            let total = total.map_or_else(|_| "?".into(), |p| size(p.total()));
            row(
                &mut out,
                mark,
                format!("{:<10} {total:>11}  {}", l.name(), l.says()),
            );
        }
        if self.look().is_none() {
            out.push_str("        (the advanced section's own choice)\n");
        }
        if self.advanced {
            out.push_str("\nAdvanced: each tier, in the kept languages (a to hide)\n");
            for t in self.tiers() {
                let bytes: u64 = (all.iter().flat_map(|p| &p.files))
                    .filter(|f| f.tier == t)
                    .map(|f| f.size)
                    .sum();
                let mark = if self.cut.contains(&t) { "[ ]" } else { "[x]" };
                row(
                    &mut out,
                    mark,
                    format!("{:<16} {:>11}", tier::name(t), size(bytes)),
                );
            }
        } else {
            out.push_str("\nAdvanced: each tier on its own (a to show)\n");
        }
        out.push_str("\nWhere\n");
        let copy = match &self.dest {
            Some(d) => format!("copy to {d}, then play from there"),
            None => "copy to the local drive (give a folder: nfsh setup SOURCE DEST)".into(),
        };
        let mark = |m| if self.mode == m { "(o)" } else { "( )" };
        let (copy_mark, play_mark) = (mark(Mode::Copy), mark(Mode::Play));
        row(&mut out, copy_mark, copy);
        let play = if self.in_load_order {
            "play from the disc, nothing copied (checked: loads in time, plays without stutter)"
        } else {
            "play from the disc, nothing copied (slow to load: not in its load's order)"
        };
        row(&mut out, play_mark, play.into());
        match &planned {
            Ok(p) => {
                out.push_str("\nWhat the copy holds\n");
                out.push_str(&format!(
                    "    {:<24} {:>11} {:>11}\n",
                    "file", "size", "total"
                ));
                let mut total = p.index;
                out.push_str(&format!(
                    "    {:<24} {:>11} {:>11}\n",
                    "index and placement",
                    size(p.index),
                    size(total)
                ));
                for f in &p.files {
                    total += f.size;
                    out.push_str(&format!(
                        "    {:<24} {:>11} {:>11}\n",
                        f.name,
                        size(f.size),
                        size(total)
                    ));
                }
                out.push_str(&format!("    Total: {} ({} bytes)\n", size(total), total));
            }
            Err(e) => out.push_str(&format!("\nThis choice can't be copied: {e}\n")),
        }
        if let Some(note) = self.note.take() {
            out.push_str(&format!("\n{note}\n"));
        }
        let go = match self.mode {
            Mode::Copy => "copy",
            Mode::Play => "play",
        };
        out.push_str(&format!(
            "\nType a row's number to change it, a for the advanced section, g to {go}, q to quit.\n"
        ));
        out
    }

    /// Shows the screen on `out` and takes `input`'s lines until the player goes or
    /// quits; the end of `input` quits.
    pub fn interact(&mut self, input: impl BufRead, out: &mut impl Write) -> io::Result<Outcome> {
        write!(out, "{}> ", self.screen())?;
        out.flush()?;
        for line in input.lines() {
            if let Some(outcome) = self.line(&line?) {
                writeln!(out)?;
                return Ok(outcome);
            }
            write!(out, "\n{}> ", self.screen())?;
            out.flush()?;
        }
        writeln!(out)?;
        Ok(Outcome::Quit)
    }
}

/// What playing runs: `nfsh view SOURCE` with these, the car on the road in zone 494 (the
/// zone the loads are measured on), under the main menu.
pub const PLAY: [&str; 3] = ["494", "--drive", "--menu"];

/// `nfsh setup SOURCE [DEST]`: the screen over the install in `source` on the terminal,
/// then the copy into `dest` or the game played from `source`; what was done, as text.
pub fn run(source: &Path, dest: Option<&Path>) -> Result<String> {
    let store = Store::open(source)?;
    let Some(placement) = &store.placement else {
        return Err(Error(format!(
            "{}: a store, not an install; nfsh setup reads a complete install, such as the disc's",
            source.display()
        )));
    };
    let plan: Plan = Box::new(|c: &Choice| copy::planned(&store, c));
    let mut setup = Setup::new(
        placement.files.clone(),
        store.parts.clone(),
        plan,
        source.display().to_string(),
        dest.map(|d| d.display().to_string()),
    )
    .in_load_order(placement.in_load_order());
    let outcome = setup
        .interact(io::stdin().lock(), &mut io::stdout())
        .map_err(|e| Error(format!("the terminal: {e}")))?;
    drop(setup);
    match (outcome, dest) {
        (Outcome::Copy(choice), Some(dest)) => {
            let copied = copy::copy(&store, dest, &choice, &mut |s| eprintln!("{s}"))?;
            Ok(crate::install::markdown(&copied))
        }
        (Outcome::Play(_), _) => {
            drop(store);
            let exe =
                std::env::current_exe().map_err(|e| Error(format!("nfsh's own path: {e}")))?;
            let status = std::process::Command::new(exe)
                .arg("view")
                .arg(source)
                .args(PLAY)
                .status()
                .map_err(|e| Error(format!("starting the game: {e}")))?;
            if !status.success() {
                return Err(Error(format!("the game ended with {status}")));
            }
            Ok(String::new())
        }
        _ => Ok("nothing copied\n".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    fn file(name: &str, part: u8, tier: u8, mib: u64) -> PartFile {
        PartFile {
            name: name.into(),
            part,
            tier,
            size: mib * MIB,
        }
    }

    /// A complete install's files: base with a top mip, LOD 0 and music; English and
    /// German, each with voices.
    fn files() -> Vec<PartFile> {
        vec![
            file("base.nfsh", 0, tier::WHOLE, 100),
            file("base.mip0.nfsh", 0, tier::TOP, 50),
            file("base.lod0.nfsh", 0, tier::LOD, 20),
            file("base.music.nfsh", 0, tier::MUSIC, 10),
            file("en.nfsh", 1, tier::WHOLE, 1),
            file("en.voices.nfsh", 1, tier::VOICES, 5),
            file("de.nfsh", 2, tier::WHOLE, 1),
            file("de.voices.nfsh", 2, tier::VOICES, 4),
        ]
    }

    fn setup(dest: Option<&str>) -> Setup<'static> {
        let parts: Vec<String> = ["base", "en", "de"].map(String::from).to_vec();
        let (all, names) = (files(), parts.clone());
        // As the copy keeps them: the base and the chosen languages, but the tiers cut.
        let plan: Plan = Box::new(move |c: &Choice| {
            let langs = c.languages.clone().unwrap_or_default();
            let files = (all.iter())
                .filter(|f| f.part == 0 || langs.contains(&names[usize::from(f.part)]))
                .filter(|f| !c.cut.contains(&f.tier))
                .cloned()
                .collect();
            Ok(Planned { files, index: MIB })
        });
        Setup::new(files(), parts, plan, "D:/".into(), dest.map(String::from))
    }

    /// The total line's bytes.
    fn total(screen: &str) -> u64 {
        let line = screen.lines().find(|l| l.contains("Total:")).unwrap();
        let bytes = line.split('(').nth(1).unwrap().split(' ').next().unwrap();
        bytes.parse().unwrap()
    }

    #[test]
    fn it_starts_with_english_the_original_look_and_its_exact_sizes() {
        let mut s = setup(Some("C:/nfsh"));
        assert_eq!(s.look(), Some(Look::Original));
        let screen = s.screen();
        assert!(screen.contains("[x] en"), "{screen}");
        assert!(screen.contains("[ ] de"), "{screen}");
        // Index, base's four files and English's two, each with the running total.
        assert_eq!(total(&screen), (1 + 180 + 6) * MIB);
        assert!(screen.contains("en.voices.nfsh"), "{screen}");
        assert!(!screen.contains("de.nfsh "), "{screen}");
        let row = screen
            .lines()
            .find(|l| l.contains("base.mip0.nfsh"))
            .unwrap();
        assert!(row.ends_with("151.00 MiB"), "{row}");
        assert_eq!(s.line("g"), Some(Outcome::Copy(s.choice())));
        assert_eq!(s.choice().languages, Some(vec!["en".into()]));
    }

    #[test]
    fn a_look_sets_the_tiers_and_the_advanced_section_one_at_a_time() {
        let mut s = setup(Some("C:/nfsh"));
        // Rows: 1 en, 2 de, 3 to 5 the looks.
        s.line("4");
        assert_eq!(s.look(), Some(Look::Reduced));
        assert_eq!(total(&s.screen()), (1 + 110 + 6) * MIB);
        s.line("5");
        assert_eq!(s.look(), Some(Look::Minimum));
        assert_eq!(total(&s.screen()), (1 + 100 + 1) * MIB);
        // Advanced: rows 6 to 9 the tiers (top mip, voices, music, LOD 0).
        s.line("a");
        let screen = s.screen();
        assert!(screen.contains("[ ] music"), "{screen}");
        s.line("8");
        assert_eq!(s.look(), None);
        let screen = s.screen();
        assert!(screen.contains("[x] music"), "{screen}");
        assert!(screen.contains("advanced section's own choice"), "{screen}");
        assert_eq!(total(&screen), (1 + 110 + 1) * MIB);
        s.line("3");
        assert_eq!(s.look(), Some(Look::Original));
    }

    #[test]
    fn languages_add_their_files_and_one_must_stay() {
        let mut s = setup(Some("C:/nfsh"));
        s.line("2");
        assert_eq!(total(&s.screen()), (1 + 180 + 6 + 5) * MIB);
        s.line("1");
        s.line("2");
        assert_eq!(s.line("g"), None);
        assert!(s.screen().contains("keep at least one language"));
        s.line("1");
        assert!(s.line("g").is_some());
    }

    #[test]
    fn with_no_folder_it_only_plays_from_the_disc() {
        let mut s = setup(None);
        // Rows: 6 copy, 7 play.
        s.line("6");
        let screen = s.screen();
        assert!(screen.contains("copying needs a folder"), "{screen}");
        assert!(screen.contains("(o) play from the disc"), "{screen}");
        assert!(
            screen.contains("slow to load: not in its load's order"),
            "{screen}"
        );
        let checked = setup(None).in_load_order(true).screen();
        assert!(checked.contains("(checked: loads in time"), "{checked}");
        assert!(matches!(s.line("g"), Some(Outcome::Play(_))));
        let mut s = setup(Some("C:/nfsh"));
        s.line("7");
        assert!(matches!(s.line("g"), Some(Outcome::Play(_))));
    }

    #[test]
    fn typed_lines_play_the_screen_to_its_end() {
        let mut s = setup(Some("C:/nfsh"));
        let mut out = Vec::new();
        let outcome = s.interact(&b"2\nx\n99\n5\ng\n"[..], &mut out).unwrap();
        let Outcome::Copy(choice) = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(choice.languages, Some(vec!["en".into(), "de".into()]));
        assert_eq!(choice.cut, Look::Minimum.cut());
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("\"x\": type a row's number"), "{out}");
        assert!(out.contains("no row 99"), "{out}");
        // The end of the input quits.
        let mut s = setup(None);
        assert_eq!(
            s.interact(&b"2\n"[..], &mut Vec::new()).unwrap(),
            Outcome::Quit
        );
        assert_eq!(setup(None).line("q"), Some(Outcome::Quit));
    }

    #[test]
    fn the_looks_cut_what_they_say() {
        assert!(Look::Original.cut().is_empty());
        assert_eq!(Look::Reduced.cut(), [tier::TOP, tier::LOD]);
        assert_eq!(Look::Minimum.cut().len(), BARE_MINIMUM.len());
    }
}
