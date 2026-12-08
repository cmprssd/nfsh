//! `nfsh disc plan`: what a store or an install takes on a recordable disc, the smallest
//! disc that holds it, and the order its files go on the disc; `nfsh disc image` writes
//! that disc's UDF image ([`crate::udf`]) in that order (`docs/DECISIONS.md`, "The disc
//! and installer, in steps").
//!
//! A disc is written from its centre outwards, and a drive reads its outer tracks about
//! two and a half times as fast as its inner ones, so the order is the layout: what is
//! read once at start and the languages' voices go first, the city's data last, and
//! last of all the files an install's recorded load reads ([`load_order`]).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use frostbite::Result;
use frostbite::copy::PLACEMENT;
use frostbite::plan::{BASE, tier};
use frostbite::store::{INDEX, Store, pack_name};

use crate::disc_root;
use crate::inventory::size;
use crate::udf::{self, Layout};

/// A disc's sector: every file starts on one and takes whole ones.
pub const SECTOR: u64 = udf::SECTOR;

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

/// One file the disc holds, and where in the layout it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscFile {
    pub name: String,
    pub size: u64,
    /// Where it is read from.
    pub path: PathBuf,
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

/// Where the files a recorded load reads go, given the bytes it read of each: after
/// every other file, the one it read most last, on the fastest tracks (an install's
/// load reads the frames first in each file, so the load lies on the outer tracks).
/// `None` for a file it didn't read, which keeps its [`order`].
pub fn load_order(read: &[u64]) -> Vec<Option<(u8, u8, u8)>> {
    let mut ranked: Vec<(u64, usize)> = (read.iter().copied().enumerate())
        .filter(|&(_, b)| b > 0)
        .map(|(n, b)| (b, n))
        .collect();
    ranked.sort_unstable();
    let mut out = vec![None; read.len()];
    for (rank, (_, n)) in ranked.into_iter().enumerate() {
        out[n] = Some((5, rank.min(255) as u8, 0));
    }
    out
}

/// The disc's files in layout order and what they take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub files: Vec<DiscFile>,
    /// Where the image puts each file, and its file system's own sectors.
    pub layout: Layout,
    /// The image's bytes: the files', each rounded up to whole sectors, and UDF's.
    pub needs: u64,
    /// The smallest of [`DISCS`] that holds it; `None` when none does.
    pub disc: Option<usize>,
}

pub fn plan(mut files: Vec<DiscFile>) -> Result<Plan> {
    files.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.name.cmp(&b.name)));
    let names: Vec<_> = files.iter().map(|f| (f.name.clone(), f.size)).collect();
    let layout = Layout::new(&names)?;
    let needs = layout.sectors * SECTOR;
    let disc = DISCS.iter().position(|&(_, holds)| needs <= holds);
    Ok(Plan {
        files,
        layout,
        needs,
        disc,
    })
}

/// The files of the store or install in `dir`, with `extra` files (nfsh's programs, a
/// read-me) to go first.
pub fn files(dir: &Path, extra: &[PathBuf]) -> Result<Vec<DiscFile>> {
    let store = Store::open(dir)?;
    let mut files = Vec::new();
    let mut add = |name: String, size: u64, path: PathBuf, order, what: String| {
        files.push(DiscFile {
            name,
            size,
            path,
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
        add(name, len, path.clone(), order(None, 0), "extra".into());
    }
    let len = |name: &str| -> Result<u64> {
        let path = dir.join(name);
        Ok(std::fs::metadata(&path)
            .map_err(|e| frostbite::Error(format!("{}: {e}", path.display())))?
            .len())
    };
    add(
        INDEX.into(),
        len(INDEX)?,
        dir.join(INDEX),
        order(None, 0),
        "index".into(),
    );
    match &store.placement {
        Some(placement) => {
            add(
                PLACEMENT.into(),
                len(PLACEMENT)?,
                dir.join(PLACEMENT),
                order(None, 0),
                "placement".into(),
            );
            let last = load_order(&placement.lead_bytes());
            for (f, last) in placement.files.iter().zip(last) {
                let part = store
                    .parts
                    .get(usize::from(f.part))
                    .map_or("?", String::as_str);
                add(
                    f.name.clone(),
                    f.size,
                    dir.join(&f.name),
                    last.unwrap_or_else(|| order(Some(f.part), f.tier)),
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
                    dir.join(pack_name(n as u8)),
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
    for (n, f) in p.files.iter().enumerate() {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            n + 1,
            f.name,
            f.what,
            size(f.size),
            size(p.layout.starts[n] * SECTOR)
        );
    }
    let _ = writeln!(
        out,
        "\nThe disc needs {} ({} bytes: {} files rounded to whole sectors, and {} \
         sectors of UDF's).\n",
        size(p.needs),
        p.needs,
        p.files.len(),
        p.layout.overhead()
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

/// `nfsh disc plan DIR [EXTRA…]` or `nfsh disc image DIR OUT [EXTRA…]`.
#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub dir: PathBuf,
    /// Where `image` writes the image; `None` for `plan`.
    pub image: Option<PathBuf>,
    pub extra: Vec<PathBuf>,
}

/// Reads the options; `None` when they aren't `plan` or `image`'s.
pub fn options(args: &[String]) -> Option<Options> {
    let extra = |e: &[String]| e.iter().map(PathBuf::from).collect();
    match args {
        [cmd, dir, rest @ ..] if cmd == "plan" => Some(Options {
            dir: dir.into(),
            image: None,
            extra: extra(rest),
        }),
        [cmd, dir, out, rest @ ..] if cmd == "image" => Some(Options {
            dir: dir.into(),
            image: Some(out.into()),
            extra: extra(rest),
        }),
        _ => None,
    }
}

/// The plan as Markdown, and with `image`, the image written and read back; counts a
/// failure when no disc holds it.
pub fn run(o: &Options) -> Result<(String, u64)> {
    // The root's files are staged for the image to read, and gone afterwards.
    let staged = std::env::temp_dir().join(format!("nfsh-disc-root-{}", std::process::id()));
    let result = run_staged(o, &staged);
    let _ = std::fs::remove_dir_all(&staged);
    result
}

fn run_staged(o: &Options, staged: &Path) -> Result<(String, u64)> {
    let mut all = files(&o.dir, &o.extra)?;
    all.extend(disc_root::stage(staged)?);
    let p = plan(all)?;
    let mut out = markdown(&p);
    let missing: Vec<_> = disc_root::PROGRAMS
        .iter()
        .filter(|&&name| !p.files.iter().any(|f| f.name == name))
        .collect();
    if !missing.is_empty() {
        let _ = writeln!(
            out,
            "\nThe start files run nfsh.exe and nfsh from the disc's root; missing: {} \
             (give them as EXTRA).",
            missing
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if let Some(image) = &o.image {
        if p.disc.is_none() {
            return Err(frostbite::Error(format!(
                "no recordable disc holds {} ({}): no image written",
                o.dir.display(),
                size(p.needs)
            )));
        }
        write_image(&p, image)?;
        let _ = writeln!(
            out,
            "\nWrote {} ({} bytes), read back: {} files where the plan put them.",
            image.display(),
            p.needs,
            p.files.len()
        );
        let _ = write!(out, "\n{}", disc_root::BURNING);
    }
    Ok((out, u64::from(p.disc.is_none())))
}

/// Writes the plan's image next to `out`, reads its listing back against the plan, then
/// gives it its name; a failed write leaves no image.
pub fn write_image(p: &Plan, out: &Path) -> Result<()> {
    let mut part = out.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let sources: Vec<&Path> = p.files.iter().map(|f| f.path.as_path()).collect();
    // Every descriptor records the newest file's time, so the same files make the same
    // image; the root's files are staged anew each time, so theirs doesn't count.
    let unix = p
        .files
        .iter()
        .filter(|f| f.what != disc_root::ROOT)
        .map(|f| f.path.as_path())
        .filter_map(|s| std::fs::metadata(s).and_then(|m| m.modified()).ok())
        .filter_map(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .max()
        .unwrap_or(0);
    let checked = udf::write(&part, &p.layout, &sources, unix).and_then(|()| {
        let mut f = std::fs::File::open(&part)
            .map_err(|e| frostbite::Error(format!("{}: {e}", part.display())))?;
        let listed = udf::list(&mut f)?;
        let same = listed.len() == p.files.len()
            && listed.iter().zip(&p.files).enumerate().all(|(n, (l, f))| {
                l.name == f.name
                    && l.size == f.size
                    && l.extents
                        .first()
                        .is_none_or(|e| e.0 == p.layout.starts[n] * SECTOR)
            });
        if same {
            Ok(())
        } else {
            Err(frostbite::Error(format!(
                "{}: the image read back doesn't match the plan",
                part.display()
            )))
        }
    });
    if let Err(e) = checked {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, out).map_err(|e| frostbite::Error(format!("{}: {e}", out.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64, order: (u8, u8, u8)) -> DiscFile {
        DiscFile {
            name: name.into(),
            size,
            path: PathBuf::new(),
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
    fn what_the_load_reads_goes_last_the_most_read_outermost() {
        let last = load_order(&[68, 387, 0, 102]);
        assert_eq!(last[2], None);
        let base = order(Some(BASE), tier::WHOLE);
        let mut all = [last[1].unwrap(), base, last[0].unwrap(), last[3].unwrap()];
        all.sort();
        assert_eq!(
            all,
            [base, last[0].unwrap(), last[3].unwrap(), last[1].unwrap()]
        );
    }

    #[test]
    fn the_smallest_disc_that_holds_the_files_with_sectors_and_file_system() {
        // UDF's own sectors for one file named "a".
        let udf = plan(vec![file("a", 0, (4, 0, 0))]).unwrap().needs;
        assert!(udf < 300 * SECTOR, "{udf}");
        // Exactly a DVD's sectors with UDF's: a DVD.
        let dvd = DISCS[1].1 - udf;
        let p = plan(vec![file("a", dvd, (4, 0, 0))]).unwrap();
        assert_eq!(p.needs, DISCS[1].1);
        assert_eq!(p.disc, Some(1));
        // One byte more takes a whole sector more: a dual-layer DVD.
        let p = plan(vec![file("a", dvd + 1, (4, 0, 0))]).unwrap();
        assert_eq!(p.needs, DISCS[1].1 + SECTOR);
        assert_eq!(p.disc, Some(2));
        // A small file still takes a sector.
        let p = plan(vec![file("a", 1, (0, 0, 0))]).unwrap();
        assert_eq!(p.needs, udf + SECTOR);
        assert_eq!(p.disc, Some(0));
        // More than any disc holds.
        let p = plan(vec![file("a", DISCS[5].1, (4, 0, 0))]).unwrap();
        assert_eq!(p.disc, None);
        assert!(markdown(&p).contains("No recordable disc holds it."));
    }

    #[test]
    fn the_image_holds_the_files_where_the_plan_put_them() {
        let dir = std::env::temp_dir().join(format!("nfsh-disc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut files = Vec::new();
        for (name, size, o) in [
            ("base.nfsh", 5000, order(Some(BASE), tier::WHOLE)),
            ("en.nfsh", 2048, order(Some(1), tier::WHOLE)),
            ("index.nfsh", 3, order(None, 0)),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, vec![name.len() as u8; size]).unwrap();
            files.push(DiscFile {
                path,
                ..file(name, size as u64, o)
            });
        }
        let p = plan(files).unwrap();
        let out = dir.join("disc.iso");
        write_image(&p, &out).unwrap();
        assert_eq!(std::fs::metadata(&out).unwrap().len(), p.needs);
        let listed = udf::list(&mut std::fs::File::open(&out).unwrap()).unwrap();
        let names: Vec<_> = listed.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["index.nfsh", "en.nfsh", "base.nfsh"]);
        let image = std::fs::read(&out).unwrap();
        let at = listed[2].extents[0].0 as usize;
        assert_eq!(&image[at..at + 5000], &[9u8; 5000][..]);
        assert!(!dir.join("disc.iso.part").exists());
        // A file that changed since the plan leaves no image.
        std::fs::write(dir.join("en.nfsh"), [0u8; 10]).unwrap();
        let out2 = dir.join("again.iso");
        assert!(write_image(&p, &out2).is_err());
        assert!(!out2.exists() && !dir.join("again.iso.part").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_image_holds_the_read_me_and_start_files_at_its_root() {
        let dir = std::env::temp_dir().join(format!("nfsh-disc-root-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut files = disc_root::stage(&dir.join("root")).unwrap();
        let base = dir.join("base.nfsh");
        std::fs::write(&base, [7u8; 3000]).unwrap();
        files.push(DiscFile {
            path: base,
            ..file("base.nfsh", 3000, order(Some(BASE), tier::WHOLE))
        });
        let p = plan(files).unwrap();
        let out = dir.join("disc.iso");
        write_image(&p, &out).unwrap();
        let image = std::fs::read(&out).unwrap();
        let listed = udf::list(&mut std::io::Cursor::new(&image)).unwrap();
        let names: Vec<_> = listed.iter().map(|l| l.name.as_str()).collect();
        // Read at start, so first; then the data.
        assert_eq!(
            names,
            [
                disc_root::README,
                disc_root::LINUX,
                disc_root::WINDOWS,
                "base.nfsh"
            ]
        );
        for (name, text) in disc_root::files() {
            let l = listed.iter().find(|l| l.name == name).unwrap();
            let at = l.extents[0].0 as usize;
            assert_eq!(&image[at..at + l.size as usize], text.as_bytes(), "{name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_are_laid_out_in_order_then_by_name() {
        let p = plan(vec![
            file("base.nfsh", 9, order(Some(BASE), tier::WHOLE)),
            file("index.nfsh", 3, order(None, 0)),
            file("en.nfsh", 2, order(Some(1), tier::WHOLE)),
            file("base.mip0.nfsh", 5, order(Some(BASE), tier::TOP)),
            file("README.txt", 1, order(None, 0)),
        ])
        .unwrap();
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
        let o = options(&args("plan S nfsh nfsh.exe")).unwrap();
        assert_eq!(o.dir, PathBuf::from("S"));
        assert_eq!(o.image, None);
        assert_eq!(o.extra, [PathBuf::from("nfsh"), PathBuf::from("nfsh.exe")]);
        let o = options(&args("image S out.iso nfsh")).unwrap();
        assert_eq!(o.image, Some(PathBuf::from("out.iso")));
        assert_eq!(o.extra, [PathBuf::from("nfsh")]);
        assert_eq!(options(&args("plan")), None);
        assert_eq!(options(&args("image S")), None);
        assert_eq!(options(&args("burn S")), None);
    }
}
