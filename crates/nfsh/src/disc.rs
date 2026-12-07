//! `nfsh disc plan`: what a store or an install takes on a recordable disc, the smallest
//! disc that holds it, and the order its files go on the disc (`docs/DECISIONS.md`,
//! "The disc and installer, in steps").
//!
//! A disc is written from its centre outwards, and a drive reads its outer tracks about
//! two and a half times as fast as its inner ones, so the order is the layout: what is
//! read once at start and the languages' voices go first, the city's data last.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use frostbite::Result;
use frostbite::copy::PLACEMENT;
use frostbite::plan::{BASE, tier};
use frostbite::store::{INDEX, Store, pack_name};

use crate::inventory::size;

/// A disc's sector: every file starts on one and takes whole ones.
pub const SECTOR: u64 = 2048;

/// The recordable discs, smallest first, with the bytes a blank one holds (its sectors
/// as the media's standards give them, times [`SECTOR`]).
pub const DISCS: [(&str, u64); 6] = [
    ("CD-R 700 MB", 360_000 * SECTOR),
    ("DVD±R 4.7 GB", 2_295_104 * SECTOR),
    ("DVD+R DL 8.5 GB", 4_173_824 * SECTOR),
    ("BD-R 25 GB", 12_219_392 * SECTOR),
    ("BD-R DL 50 GB", 24_438_784 * SECTOR),
    ("BD-R XL 100 GB", 48_878_592 * SECTOR),
];

/// The file system's own sectors, an allowance until the image writer measures them:
/// UDF's volume structures and anchors at both ends of the disc.
pub const FILE_SYSTEM: u64 = 2 << 20;
/// And for each file: its entry and its name in the folder.
pub const PER_FILE: u64 = 2 * SECTOR;

/// One file the disc holds, and where in the layout it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscFile {
    pub name: String,
    pub size: u64,
    /// Smaller goes nearer the centre; see [`order`].
    pub order: (u8, u8, u8),
    /// What the file is, for the plan's table.
    pub what: String,
}

/// Where a file goes: first what is read once at start (the extra files, the index and
/// the placement), then each language's part, then the base's cutscenes, voices and
/// music, then the rest of the base, its main file last, on the fastest tracks.
pub fn order(part: Option<u8>, file_tier: u8) -> (u8, u8, u8) {
    match part {
        None => (0, 0, 0),
        Some(p) if p != BASE => (1, p, file_tier),
        Some(_) if (tier::VIDEO..=tier::MUSIC).contains(&file_tier) => (2, 0, file_tier),
        Some(_) if file_tier == tier::WHOLE => (4, 0, 0),
        Some(_) => (3, 0, file_tier),
    }
}

/// The disc's files in layout order and what they take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub files: Vec<DiscFile>,
    /// The files' bytes, each rounded up to whole sectors, plus the file system's.
    pub needs: u64,
    /// The smallest of [`DISCS`] that holds it; `None` when none does.
    pub disc: Option<usize>,
}

pub fn plan(mut files: Vec<DiscFile>) -> Plan {
    files.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.name.cmp(&b.name)));
    let needs = FILE_SYSTEM
        + files
            .iter()
            .map(|f| f.size.div_ceil(SECTOR) * SECTOR + PER_FILE)
            .sum::<u64>();
    let disc = DISCS.iter().position(|&(_, holds)| needs <= holds);
    Plan { files, needs, disc }
}

/// The files of the store or install in `dir`, with `extra` files (nfsh's programs, a
/// read-me) to go first.
pub fn files(dir: &Path, extra: &[PathBuf]) -> Result<Vec<DiscFile>> {
    let store = Store::open(dir)?;
    let mut files = Vec::new();
    let mut add = |name: String, size: u64, order, what: String| {
        files.push(DiscFile {
            name,
            size,
            order,
            what,
        });
    };
    for path in extra {
        let len = std::fs::metadata(path)
            .map_err(|e| frostbite::Error(format!("{}: {e}", path.display())))?
            .len();
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        add(name, len, order(None, 0), "extra".into());
    }
    let len = |name: &str| -> Result<u64> {
        let path = dir.join(name);
        Ok(std::fs::metadata(&path)
            .map_err(|e| frostbite::Error(format!("{}: {e}", path.display())))?
            .len())
    };
    add(INDEX.into(), len(INDEX)?, order(None, 0), "index".into());
    match &store.placement {
        Some(placement) => {
            add(
                PLACEMENT.into(),
                len(PLACEMENT)?,
                order(None, 0),
                "placement".into(),
            );
            for f in &placement.files {
                let part = store
                    .parts
                    .get(usize::from(f.part))
                    .map_or("?", String::as_str);
                add(
                    f.name.clone(),
                    f.size,
                    order(Some(f.part), f.tier),
                    format!("{part}, {}", tier::name(f.tier)),
                );
            }
        }
        // A store's packs mix every part, in the import's order.
        None => {
            for (n, &size) in store.packs.iter().enumerate() {
                add(
                    pack_name(n as u8),
                    size,
                    order(Some(BASE), tier::WHOLE),
                    "pack".into(),
                );
            }
        }
    }
    Ok(files)
}

pub fn markdown(p: &Plan) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "| # | file | what | size | starts at |\n|--:|------|------|-----:|----------:|"
    );
    let mut at = FILE_SYSTEM / 2;
    for (n, f) in p.files.iter().enumerate() {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            n + 1,
            f.name,
            f.what,
            size(f.size),
            size(at)
        );
        at += f.size.div_ceil(SECTOR) * SECTOR + PER_FILE;
    }
    let _ = writeln!(
        out,
        "\nThe disc needs {} ({} bytes: {} files rounded to whole sectors, and an \
         allowance of {} for the file system).\n",
        size(p.needs),
        p.needs,
        p.files.len(),
        size(FILE_SYSTEM + PER_FILE * p.files.len() as u64)
    );
    let _ = writeln!(out, "| disc | holds | left |\n|------|------:|-----:|");
    for (n, &(name, holds)) in DISCS.iter().enumerate() {
        let left = if holds >= p.needs {
            size(holds - p.needs)
        } else {
            format!("{} short", size(p.needs - holds))
        };
        let pick = if Some(n) == p.disc {
            " **(this one)**"
        } else {
            ""
        };
        let _ = writeln!(out, "| {name}{pick} | {} | {left} |", size(holds));
    }
    match p.disc {
        Some(n) => {
            let _ = writeln!(out, "\nThe smallest disc that holds it: {}.", DISCS[n].0);
        }
        None => {
            let _ = writeln!(out, "\nNo recordable disc holds it.");
        }
    }
    out
}

/// Reads `plan DIR [EXTRA…]`; `None` when it isn't that.
pub fn options(args: &[String]) -> Option<(PathBuf, Vec<PathBuf>)> {
    match args {
        [cmd, dir, extra @ ..] if cmd == "plan" => {
            Some((dir.into(), extra.iter().map(PathBuf::from).collect()))
        }
        _ => None,
    }
}

/// `nfsh disc plan`: the plan as Markdown; counts a failure when no disc holds it.
pub fn run(dir: &Path, extra: &[PathBuf]) -> Result<(String, u64)> {
    let p = plan(files(dir, extra)?);
    Ok((markdown(&p), u64::from(p.disc.is_none())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64, order: (u8, u8, u8)) -> DiscFile {
        DiscFile {
            name: name.into(),
            size,
            order,
            what: String::new(),
        }
    }

    #[test]
    fn discs_are_smallest_first() {
        assert!(DISCS.windows(2).all(|w| w[0].1 < w[1].1));
        assert_eq!(DISCS[1].1, 4_700_372_992);
        assert_eq!(DISCS[3].1, 25_025_314_816);
    }

    #[test]
    fn the_start_then_languages_then_media_then_the_base_its_main_file_last() {
        let start = order(None, 0);
        let en = order(Some(1), tier::WHOLE);
        let en_voices = order(Some(1), tier::VOICES);
        let de = order(Some(2), tier::WHOLE);
        let video = order(Some(BASE), tier::VIDEO);
        let music = order(Some(BASE), tier::MUSIC);
        let top = order(Some(BASE), tier::TOP);
        let lod0 = order(Some(BASE), tier::LOD);
        let base = order(Some(BASE), tier::WHOLE);
        let mut all = [base, lod0, top, music, video, de, en_voices, en, start];
        all.sort();
        assert_eq!(
            all,
            [start, en, en_voices, de, video, music, top, lod0, base]
        );
    }

    #[test]
    fn the_smallest_disc_that_holds_the_files_with_sectors_and_file_system() {
        // Exactly a DVD's sectors less the allowance: a DVD.
        let dvd = DISCS[1].1 - FILE_SYSTEM - PER_FILE;
        let p = plan(vec![file("a", dvd, (4, 0, 0))]);
        assert_eq!(p.needs, DISCS[1].1);
        assert_eq!(p.disc, Some(1));
        // One byte more takes a whole sector more: a dual-layer DVD.
        let p = plan(vec![file("a", dvd + 1, (4, 0, 0))]);
        assert_eq!(p.needs, DISCS[1].1 + SECTOR);
        assert_eq!(p.disc, Some(2));
        // A small file still takes a sector, and its entry.
        let p = plan(vec![file("a", 1, (0, 0, 0))]);
        assert_eq!(p.needs, FILE_SYSTEM + SECTOR + PER_FILE);
        assert_eq!(p.disc, Some(0));
        // More than any disc holds.
        let p = plan(vec![file("a", DISCS[5].1, (4, 0, 0))]);
        assert_eq!(p.disc, None);
        assert!(markdown(&p).contains("No recordable disc holds it."));
    }

    #[test]
    fn files_are_laid_out_in_order_then_by_name() {
        let p = plan(vec![
            file("base.nfsh", 9, order(Some(BASE), tier::WHOLE)),
            file("index.nfsh", 3, order(None, 0)),
            file("en.nfsh", 2, order(Some(1), tier::WHOLE)),
            file("base.mip0.nfsh", 5, order(Some(BASE), tier::TOP)),
            file("README.txt", 1, order(None, 0)),
        ]);
        let names: Vec<_> = p.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "README.txt",
                "index.nfsh",
                "en.nfsh",
                "base.mip0.nfsh",
                "base.nfsh"
            ]
        );
        let text = markdown(&p);
        assert!(text.contains("| 5 | base.nfsh |"));
        assert!(text.contains("CD-R 700 MB **(this one)**"));
    }

    #[test]
    fn options_are_plan_a_folder_and_extra_files() {
        let args = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let (dir, extra) = options(&args("plan S nfsh nfsh.exe")).unwrap();
        assert_eq!(dir, PathBuf::from("S"));
        assert_eq!(extra, [PathBuf::from("nfsh"), PathBuf::from("nfsh.exe")]);
        assert_eq!(options(&args("plan")), None);
        assert_eq!(options(&args("burn S")), None);
    }
}
