//! `nfsh install`: copies a store, or a complete install such as the disc's, into an
//! install with only the languages and tiers the player keeps (see
//! [`frostbite::copy`]), and reports what it holds.

use std::fmt::Write as _;
use std::path::PathBuf;

use frostbite::Result;
use frostbite::copy::{self, Choice, Copied};
use frostbite::plan::tier;
use frostbite::store::Store;

use crate::inventory::size;
use crate::replay::parse;

/// What `nfsh install` was asked: the store or install to copy, the install's folder and the choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub store: PathBuf,
    pub dest: PathBuf,
    pub choice: Choice,
    /// A read trace of a load from the install SOURCE, whose frames go first.
    pub order: Option<PathBuf>,
}

/// The cuts `--bare-minimum` stands for: the top three mips, the meshes' LOD 0 and 1,
/// cutscene video, voices and music, as `docs/DECISIONS.md` ("One disc, stripping
/// down") lists them.
pub const BARE_MINIMUM: [&str; 8] = [
    "mip0", "mip1", "mip2", "lod0", "lod1", "video", "voices", "music",
];

/// Reads `SOURCE DEST [--languages L,…] [--cut TIER,…] [--bare-minimum] [--order
/// TRACE]`; `None` when they aren't that.
pub fn options(args: &[String]) -> Option<Options> {
    let [store, dest, rest @ ..] = args else {
        return None;
    };
    let mut choice = Choice::default();
    let mut order = None;
    let mut rest = rest.iter();
    let list = |v: &String| v.split(',').map(str::to_owned).collect::<Vec<_>>();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--languages" => choice.languages = Some(list(rest.next()?)),
            "--cut" => {
                for slug in list(rest.next()?) {
                    choice.cut.push(tier::of_slug(&slug)?);
                }
            }
            "--bare-minimum" => {
                choice
                    .cut
                    .extend(BARE_MINIMUM.iter().filter_map(|s| tier::of_slug(s)));
            }
            "--order" => order = Some(rest.next()?.into()),
            _ => return None,
        }
    }
    choice.cut.sort_unstable();
    choice.cut.dedup();
    Some(Options {
        store: store.into(),
        dest: dest.into(),
        choice,
        order,
    })
}

pub fn run(o: &Options) -> Result<Copied> {
    let store = Store::open(&o.store)?;
    let load = match &o.order {
        None => Vec::new(),
        Some(trace) => {
            let text = std::fs::read_to_string(trace)
                .map_err(|e| frostbite::Error(format!("{}: {e}", trace.display())))?;
            parse(&text)
                .map_err(|e| frostbite::Error(format!("{}: {e}", trace.display())))?
                .into_iter()
                .map(|r| (r.file, r.offset, u64::from(r.size)))
                .collect()
        }
    };
    copy::copy_in_order(&store, &o.dest, &o.choice, &load, &mut |s| eprintln!("{s}"))
}

pub fn markdown(c: &Copied) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "| file | part | tier | size |\n|------|------|------|-----:|"
    );
    for f in &c.files {
        let part = c.parts.get(usize::from(f.part)).map_or("?", String::as_str);
        let _ = writeln!(
            out,
            "| {} | {part} | {} | {} |",
            f.name,
            tier::name(f.tier),
            size(f.size)
        );
    }
    let total = c.bytes + c.index;
    let _ = writeln!(
        out,
        "\nThe install takes {} ({} bytes, with its index and placement), against the \
         store's {}; {} of the store's {} frames are left out.",
        size(total),
        total,
        size(c.store_bytes),
        c.frames_cut,
        c.frames
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn options_name_the_languages_and_the_tiers_to_cut() {
        let o = options(&args("S D --languages en,de --cut lod0,mip0")).unwrap();
        assert_eq!(o.store, PathBuf::from("S"));
        assert_eq!(o.dest, PathBuf::from("D"));
        assert_eq!(o.choice.languages, Some(vec!["en".into(), "de".into()]));
        assert_eq!(o.choice.cut, [tier::TOP, tier::LOD]);
        let all = options(&args("S D")).unwrap();
        assert_eq!((all.choice, all.order), (Choice::default(), None));
        let ordered = options(&args("S D --order load.trace")).unwrap();
        assert_eq!(ordered.order, Some(PathBuf::from("load.trace")));
        assert!(options(&args("S D --order")).is_none());
        let bare = options(&args("S D --bare-minimum --cut mip0")).unwrap();
        assert_eq!(
            bare.choice.cut,
            [
                tier::TOP,
                tier::SECOND,
                tier::THIRD,
                tier::VIDEO,
                tier::VOICES,
                tier::MUSIC,
                tier::LOD,
                tier::LOD + 1
            ]
        );
        assert_eq!(options(&args("S D --cut whole")), None);
        assert_eq!(options(&args("S D --languages")), None);
        assert_eq!(options(&args("S D --other")), None);
        assert_eq!(options(&args("S")), None);
    }
}
