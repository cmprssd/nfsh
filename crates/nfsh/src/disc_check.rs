//! `nfsh disc check`: a recorded read trace (`NFSH_READ_TRACE`) played against a model
//! of the disc's drive, each read where the disc plan puts its file, so that playing
//! from the disc is offered only when no frame would go over budget (cmprssd's "On a
//! disc"; `docs/DECISIONS.md`, "The disc and installer, in steps", step 5).
//!
//! The drive spins at one speed (CAV), so it reads faster the further out a sector
//! lies: its rate grows with the radius, from `inner` at the data area's start to
//! `outer` at its end. A read that does not follow on from the last one, or lies more
//! than [`READ_THROUGH`] past it, costs a seek. The reads before the trace's first
//! frame are the load; each frame after it waits for the reads it asked for, as nfsh's
//! frame loop would with no read-ahead. A read of bytes the trace already read costs
//! nothing: the system's file cache keeps them (a load reads under 1 GiB; the
//! target has 8).
//!
//! A drive's zones are read on a thread of their own, so a slow disc shows there as
//! ground that comes too late, not as a long frame: the reads in play are also queued on
//! the drive one after another, and the longest any waits is held to [`LATE_BUDGET`].

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use frostbite::copy::PLACEMENT;
use frostbite::store::{INDEX, Store, pack_name};

use crate::disc::{self, DISCS, Plan, SECTOR};
use crate::disc_root;
use crate::replay::{Read, parse_timed};

/// A drive reading one kind of disc.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drive {
    pub name: &'static str,
    /// MiB/s at the data area's start and end.
    pub inner: f64,
    pub outer: f64,
    /// Seconds a seek costs, the spin's wait included.
    pub seek: f64,
}

/// The data area's radii in millimetres, the same on a CD, DVD and BD.
const RADII: (f64, f64) = (24.0, 58.0);

/// A gap the drive reads through rather than seek over: at the inner rate, 1 MiB takes
/// half of a seek.
pub const READ_THROUGH: u64 = 1 << 20;

/// The drive for each of [`DISCS`]: a 52x CD drive, a 16x DVD drive (a dual-layer disc
/// at its first layer's speeds) and a 6x BD drive.
pub fn drive(disc: usize) -> Drive {
    match disc {
        0 => Drive {
            name: "52x CD",
            inner: 3.4,
            outer: 7.4,
            seek: 0.1,
        },
        1 | 2 => Drive {
            name: "16x DVD",
            inner: 8.7,
            outer: 21.1,
            seek: 0.1,
        },
        _ => Drive {
            name: "6x BD",
            inner: 10.3,
            outer: 25.7,
            seek: 0.2,
        },
    }
}

impl Drive {
    /// MiB/s at byte `at` of a disc holding `capacity` bytes: the sectors fill rings of
    /// equal area outwards, and the rate goes with the radius.
    pub fn rate(&self, at: u64, capacity: u64) -> f64 {
        let f = (at as f64 / capacity.max(1) as f64).clamp(0.0, 1.0);
        let (r0, r1) = RADII;
        let r = (r0 * r0 + f * (r1 * r1 - r0 * r0)).sqrt();
        self.inner + (self.outer - self.inner) * (r - r0) / (r1 - r0)
    }
}

/// The file cache's page: a read is served from memory when all its pages were read.
const PAGE: u64 = 4096;

/// The drive's head: where the last read ended, how many seeks it made, and the pages
/// it has read, which the file cache holds.
#[derive(Debug, Clone, Default)]
struct Head {
    at: Option<u64>,
    seeks: usize,
    cached: std::collections::HashSet<u64>,
}

impl Head {
    /// Seconds to read `size` bytes at disc byte `at`, from where the head is; none
    /// when the file cache holds them.
    fn read(&mut self, drive: &Drive, capacity: u64, at: u64, size: u64) -> f64 {
        let pages = at / PAGE..(at + size).div_ceil(PAGE);
        if size > 0 && pages.clone().all(|p| self.cached.contains(&p)) {
            return 0.0;
        }
        self.cached.extend(pages);
        let mib = |b: u64| b as f64 / f64::from(1 << 20);
        let mut seconds = match self.at {
            Some(end) if at >= end && at - end <= READ_THROUGH => {
                mib(at - end) / drive.rate(end, capacity)
            }
            _ => {
                self.seeks += 1;
                drive.seek
            }
        };
        seconds += mib(size) / drive.rate(at, capacity);
        self.at = Some(at + size);
        seconds
    }
}

/// The longest the load's reads may take on the disc, in seconds.
pub const LOAD_BUDGET: f64 = 60.0;

/// The longest a read in play may take to come from the disc, in seconds: the world is
/// asked for where the car will be this long from now (`streaming.rs`'s `LOOK`).
pub const LATE_BUDGET: f64 = 5.0;

/// What the trace costs on the disc.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub drive: Drive,
    /// The load's reads, seeks, bytes, and seconds traced and of reads on the disc.
    pub load_reads: usize,
    pub load_seeks: usize,
    pub load_bytes: u64,
    pub load_traced: f64,
    pub load_disc: f64,
    /// Frames timed, those that asked for reads, those over budget as traced, and those
    /// the disc's reads put over it.
    pub frames: usize,
    pub frames_reading: usize,
    pub over_traced: usize,
    pub over_disc: usize,
    /// The longest frame on the disc, in milliseconds.
    pub worst_ms: f64,
    pub budget_ms: f64,
    /// The bytes read in play, and the longest a read there took to come, in seconds,
    /// those asked for before it read first.
    pub play_bytes: u64,
    pub late: f64,
}

impl Checked {
    /// Playing from the disc doesn't stutter and loads within [`LOAD_BUDGET`]: no
    /// frame over budget because of the disc, and no read in play later than
    /// [`LATE_BUDGET`].
    pub fn passes(&self) -> bool {
        self.frames > 0
            && self.over_disc == 0
            && self.load_disc <= LOAD_BUDGET
            && self.late <= LATE_BUDGET
    }
}

/// Plays `lines` (from [`parse_timed`]) against `drive`; `place` gives a read's byte on
/// the disc, `start` the files read whole before the trace began (the index, the
/// placement) as disc byte and size. The load runs to the second frame's start: the
/// first frame warms the pipelines up, and `nfsh view` counts it in the load too.
pub fn check(
    lines: &[(f64, Option<Read>)],
    place: impl Fn(&Read) -> Option<u64>,
    start: &[(u64, u64)],
    drive: Drive,
    capacity: u64,
    budget_ms: f64,
) -> Result<Checked, String> {
    let mut head = Head::default();
    let load_disc = start
        .iter()
        .map(|&(at, size)| head.read(&drive, capacity, at, size))
        .sum();
    let mut c = Checked {
        drive,
        load_reads: start.len(),
        load_seeks: 0,
        load_bytes: start.iter().map(|s| s.1).sum(),
        load_traced: 0.0,
        load_disc,
        frames: 0,
        frames_reading: 0,
        over_traced: 0,
        over_disc: 0,
        worst_ms: 0.0,
        budget_ms,
        play_bytes: 0,
        late: 0.0,
    };
    // When the drive is done with the reads in play so far, on the trace's clock.
    let mut done = 0.0f64;
    let marks: Vec<f64> = lines
        .iter()
        .filter(|(_, r)| r.is_none())
        .map(|l| l.0)
        .collect();
    // Each frame's reads, numbered by the mark that starts it; the last mark only ends
    // the frame before it.
    let mut reading = vec![0.0f64; marks.len()];
    let mut asked = vec![false; marks.len()];
    let mut frame: Option<usize> = None;
    for (ms, line) in lines {
        let Some(read) = line else {
            frame = Some(frame.map_or(0, |f| f + 1));
            continue;
        };
        let at = place(read).ok_or_else(|| {
            format!(
                "the trace reads file {}, which the disc doesn't hold",
                read.file
            )
        })?;
        let seconds = head.read(&drive, capacity, at, u64::from(read.size));
        match frame {
            None | Some(0) => {
                c.load_reads += 1;
                c.load_bytes += u64::from(read.size);
                c.load_disc += seconds;
                c.load_seeks = head.seeks;
                c.load_traced = c.load_traced.max(*ms / 1000.0);
            }
            Some(f) => {
                reading[f] += seconds;
                asked[f] = true;
                let now = ms / 1000.0;
                done = done.max(now) + seconds;
                c.late = c.late.max(done - now);
                c.play_bytes += u64::from(read.size);
            }
        }
    }
    if let Some(&end) = marks.get(1).or(marks.first()) {
        c.load_traced = end / 1000.0;
    }
    for (f, pair) in marks.windows(2).enumerate().skip(1) {
        let traced = pair[1] - pair[0];
        let on_disc = traced + reading[f] * 1000.0;
        c.frames += 1;
        c.frames_reading += usize::from(asked[f]);
        c.worst_ms = c.worst_ms.max(on_disc);
        if traced > budget_ms {
            c.over_traced += 1;
        } else if on_disc > budget_ms {
            c.over_disc += 1;
        }
    }
    Ok(c)
}

pub fn report(c: &Checked) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Load: {} reads of {:.1} MiB, {} seeks; {:.1} s traced, {:.1} s of reads on a {} \
         drive (at most {LOAD_BUDGET:.0} s).",
        c.load_reads,
        c.load_bytes as f64 / f64::from(1 << 20),
        c.load_seeks,
        c.load_traced,
        c.load_disc,
        c.drive.name
    );
    let _ = writeln!(
        out,
        "Play: {} frames, {} of them reading; over {:.1} ms: {} as traced, {} more \
         from the disc; the longest {:.1} ms on the disc.",
        c.frames, c.frames_reading, c.budget_ms, c.over_traced, c.over_disc, c.worst_ms
    );
    let _ = writeln!(
        out,
        "Streamed in play: {:.1} MiB, the latest {:.1} s after it was asked for (at most \
         {LATE_BUDGET:.0} s).",
        c.play_bytes as f64 / f64::from(1 << 20),
        c.late
    );
    let verdict = if c.frames == 0 {
        "No frames in the trace: record it with a path (`nfsh view … --path`)."
    } else if c.passes() {
        "Passed: playing from the disc loads in time and puts no frame over budget."
    } else if c.over_disc > 0 {
        "Failed: playing from the disc puts frames over budget."
    } else if c.late > LATE_BUDGET {
        "Failed: playing from the disc brings the world too late."
    } else {
        "Failed: playing from the disc loads too slowly."
    };
    let _ = writeln!(out, "{verdict}");
    out
}

/// `nfsh disc check DIR TRACE [EXTRA…]`.
#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub dir: PathBuf,
    pub trace: PathBuf,
    pub extra: Vec<PathBuf>,
}

pub fn options(args: &[String]) -> Option<Options> {
    match args {
        [cmd, dir, trace, rest @ ..] if cmd == "check" => Some(Options {
            dir: dir.into(),
            trace: trace.into(),
            extra: rest.iter().map(PathBuf::from).collect(),
        }),
        _ => None,
    }
}

/// A frame's budget at 60 frames a second.
pub const BUDGET_MS: f64 = 1000.0 / 60.0;

/// The report, and 1 when the check fails or the trace has no frames.
pub fn run(o: &Options) -> frostbite::Result<(String, u64)> {
    let staged = std::env::temp_dir().join(format!("nfsh-disc-check-{}", std::process::id()));
    let result = run_staged(o, &staged);
    let _ = std::fs::remove_dir_all(&staged);
    result
}

fn run_staged(o: &Options, staged: &Path) -> frostbite::Result<(String, u64)> {
    let err = |e: String| frostbite::Error(e);
    let text = std::fs::read_to_string(&o.trace)
        .map_err(|e| err(format!("{}: {e}", o.trace.display())))?;
    let lines = parse_timed(&text).map_err(err)?;
    let mut all = disc::files(&o.dir, &o.extra)?;
    all.extend(disc_root::stage(staged)?);
    let p = disc::plan(all)?;
    let Some(n) = p.disc else {
        return Err(err(format!("no recordable disc holds {}", o.dir.display())));
    };
    let store = Store::open(&o.dir)?;
    let names: Vec<String> = match &store.placement {
        Some(placement) => placement.files.iter().map(|f| f.name.clone()).collect(),
        None => (0..store.packs.len()).map(|i| pack_name(i as u8)).collect(),
    };
    let starts = starts(&p);
    let place = |r: &Read| {
        let name = names.get(usize::from(r.file))?;
        Some(starts.get(name.as_str())? + r.offset)
    };
    let start: Vec<(u64, u64)> = [INDEX, PLACEMENT]
        .iter()
        .filter_map(|name| {
            let i = p.files.iter().position(|f| f.name == *name)?;
            Some((p.layout.starts[i] * SECTOR, p.files[i].size))
        })
        .collect();
    let c = check(&lines, place, &start, drive(n), DISCS[n].1, BUDGET_MS).map_err(err)?;
    let mut out = format!(
        "{} on a {} ({}), read by a {} drive ({:.1} to {:.1} MiB/s, {:.1} s a seek).\n",
        o.dir.display(),
        DISCS[n].0,
        crate::inventory::size(p.needs),
        c.drive.name,
        c.drive.inner,
        c.drive.outer,
        c.drive.seek
    );
    out.push_str(&report(&c));
    Ok((out, u64::from(!c.passes())))
}

/// Each file's first byte on the disc, by name.
fn starts(p: &Plan) -> HashMap<&str, u64> {
    p.files
        .iter()
        .zip(&p.layout.starts)
        .map(|(f, &s)| (f.name.as_str(), s * SECTOR))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;

    fn r(file: u8, offset: u64, size: u32) -> Read {
        Read { file, offset, size }
    }

    #[test]
    fn the_rate_grows_from_the_centre_to_the_edge() {
        let bd = drive(3);
        let cap = DISCS[3].1;
        assert!((bd.rate(0, cap) - 10.3).abs() < 1e-9);
        assert!((bd.rate(cap, cap) - 25.7).abs() < 1e-9);
        // Half the sectors lie within the radius whose ring holds half the area,
        // 44.3 mm: past the middle of the rates.
        let half = bd.rate(cap / 2, cap);
        assert!(half > 18.0 && half < 20.0, "{half}");
        assert_eq!(drive(0).name, "52x CD");
        assert_eq!(drive(2).name, "16x DVD");
        assert_eq!(drive(5).name, "6x BD");
    }

    #[test]
    fn reads_in_sequence_cost_no_seek_and_jumps_do() {
        let bd = drive(3);
        let cap = DISCS[3].1;
        let mut head = Head::default();
        // The first read seeks: 0.2 s, then 10.3 MiB at 10.3 MiB/s.
        let first = head.read(&bd, cap, 0, (10.3 * MIB as f64) as u64);
        assert!((first - 1.2).abs() < 0.01, "{first}");
        let at = head.at.unwrap();
        // Following on: no seek.
        assert!(head.read(&bd, cap, at, 4096) < 0.001);
        // A small gap is read through.
        let at = head.at.unwrap();
        assert!(head.read(&bd, cap, at + MIB / 2, 4096) < 0.06);
        // A jump far ahead or back seeks.
        assert!(head.read(&bd, cap, 10 * GIB, 4096) >= 0.2);
        assert!(head.read(&bd, cap, 5 * GIB, 4096) >= 0.2);
        // Bytes already read come from the file cache: no seek, no time, the head stays.
        let (seeks, at) = (head.seeks, head.at);
        assert_eq!(head.read(&bd, cap, 4096, 8192), 0.0);
        assert_eq!((head.seeks, head.at), (seeks, at));
        // Partly read is read again.
        assert!(head.read(&bd, cap, 10 * GIB, 8192) >= 0.2);
    }

    /// A synthetic trace: two reads in the load, frames 10 ms apart, one frame asking
    /// for a read.
    fn trace(frame_read: Option<u32>) -> Vec<(f64, Option<Read>)> {
        let mut t = vec![
            (1.0, Some(r(0, 0, 5 * MIB as u32))),
            (900.0, Some(r(1, 0, 4096))),
        ];
        for f in 0..5 {
            t.push((1000.0 + 10.0 * f as f64, None));
            if f == 2
                && let Some(size) = frame_read
            {
                t.push((1021.0, Some(r(1, 8 * MIB, size))));
            }
        }
        t
    }

    fn place(r: &Read) -> Option<u64> {
        match r.file {
            0 => Some(r.offset),
            1 => Some(GIB + r.offset),
            _ => None,
        }
    }

    #[test]
    fn a_trace_without_reads_in_play_passes() {
        let c = check(&trace(None), place, &[], drive(3), DISCS[3].1, BUDGET_MS).unwrap();
        // The first frame is the load's.
        assert_eq!((c.load_reads, c.frames, c.frames_reading), (2, 3, 0));
        assert!((c.load_traced - 1.01).abs() < 1e-9);
        // Two seeks and 5 MiB near the centre.
        assert_eq!(c.load_seeks, 2);
        assert!(c.load_disc > 0.8 && c.load_disc < 0.95, "{}", c.load_disc);
        assert_eq!((c.over_traced, c.over_disc), (0, 0));
        assert!((c.worst_ms - 10.0).abs() < 1e-9);
        assert!(c.passes());
        assert!(report(&c).contains("Passed"));
    }

    #[test]
    fn a_frame_waiting_on_a_seek_goes_over_budget() {
        // 8 MiB past the last read: a seek, 200 ms, in a 10 ms frame.
        let c = check(
            &trace(Some(4096)),
            place,
            &[],
            drive(3),
            DISCS[3].1,
            BUDGET_MS,
        )
        .unwrap();
        assert_eq!((c.frames_reading, c.over_disc), (1, 1));
        assert!(c.worst_ms > 200.0);
        assert!(!c.passes());
        assert!(report(&c).contains("Failed"));
    }

    #[test]
    fn a_frame_already_over_budget_is_not_the_disc_s() {
        let t = vec![(0.0, None), (10.0, None), (50.0, None), (60.0, None)];
        let c = check(&t, place, &[], drive(3), DISCS[3].1, BUDGET_MS).unwrap();
        assert_eq!((c.frames, c.over_traced, c.over_disc), (2, 1, 0));
    }

    #[test]
    fn a_world_that_comes_too_late_fails_on_a_slow_gpu_too() {
        // Frames of 50 ms, over budget as traced; the second asks for 30 reads, each a
        // seek: 6 s, longer than the world is asked for ahead.
        let mut t = vec![(0.0, None), (50.0, None)];
        t.extend((0..30u64).map(|i| (60.0, Some(r(1, (30 - i) * 4 * MIB, 4096)))));
        t.extend([(100.0, None), (150.0, None)]);
        let c = check(&t, place, &[], drive(3), DISCS[3].1, BUDGET_MS).unwrap();
        assert_eq!((c.over_traced, c.over_disc), (2, 0));
        assert_eq!(c.play_bytes, 30 * 4096);
        assert!(c.late > 6.0 && c.late < 6.1, "{}", c.late);
        assert!(!c.passes());
        assert!(report(&c).contains("too late"));
    }

    #[test]
    fn a_load_over_its_budget_fails() {
        // 400 reads, each a seek: 80 s.
        let mut t: Vec<_> = (0..400u64)
            .map(|i| (0.0, Some(r(1, (400 - i) * 4 * MIB, 4096))))
            .collect();
        t.extend([(1.0, None), (2.0, None), (3.0, None)]);
        let c = check(&t, place, &[], drive(3), DISCS[3].1, BUDGET_MS).unwrap();
        assert_eq!((c.load_seeks, c.over_disc), (400, 0));
        assert!(c.load_disc > LOAD_BUDGET);
        assert!(!c.passes());
        assert!(report(&c).contains("loads too slowly"));
    }

    #[test]
    fn the_files_read_at_open_count_in_the_load() {
        let start = [(0, 64 * 1024), (64 * 1024, 4096)];
        let c = check(&trace(None), place, &start, drive(3), DISCS[3].1, BUDGET_MS).unwrap();
        assert_eq!(c.load_reads, 4);
        assert_eq!(c.load_bytes, 64 * 1024 + 4096 + 5 * MIB + 4096);
    }

    #[test]
    fn a_read_of_a_file_off_the_disc_is_an_error() {
        let t = vec![(0.0, Some(r(9, 0, 1)))];
        assert!(check(&t, place, &[], drive(3), DISCS[3].1, BUDGET_MS).is_err());
    }

    #[test]
    fn options_are_check_a_folder_a_trace_and_extra_files() {
        let a = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            options(&a(&["check", "d", "t", "nfsh"])),
            Some(Options {
                dir: "d".into(),
                trace: "t".into(),
                extra: vec!["nfsh".into()],
            })
        );
        assert_eq!(options(&a(&["check", "d"])), None);
        assert_eq!(options(&a(&["plan", "d", "t"])), None);
    }
}
