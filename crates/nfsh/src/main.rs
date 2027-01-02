//! nfsh: a new engine for Need for Speed: Heat. With no command it plays; it has fourteen commands: an
//! inventory of the owner's install, a check that every entry of the install or of a
//! store decompresses, the import into nfsh's own store, the copy of a store into an
//! install of the parts and tiers a player keeps, its setup screen, the store's partition GUIDs
//! listed again, an ebx partition printed as text, Palm City's level graph, one
//! mesh's geometry, one texture, what a store's bytes are, a window to fly through one zone, a reader of the original's camera, and a
//! replay of a store's reads past the file cache.

mod camera;
mod career;
mod crash;
mod disc;
mod disc_check;
mod disc_root;
mod drive;
mod ebx;
mod effects;
mod engine;
mod events;
mod exhaust_fx;
mod fleet;
mod fly;
mod garage;
mod heap;
mod heli;
mod import;
mod install;
mod inventory;
mod level;
mod map;
mod menu;
mod mesh;
mod minimap;
mod music;
mod parked;
mod particles;
mod path;
mod props;
mod pursuit;
mod race;
mod radio;
mod rain;
mod replay;
mod roadblock;
mod rotor;
mod safehouse;
mod screens;
mod setup;
mod shake;
mod shards;
mod shots;
mod sirens;
mod sizes;
mod soak;
mod sound;
mod streaming;
mod texture;
mod traffic;
mod trial;
mod udf;
mod ui;
mod ui_shot;
mod verify;
mod view;
mod workshop;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "usage: nfsh
  Plays: the store in $NFSH_STORE, else the folder nfsh itself is in, driven from its main
  menu (as nfsh view STORE 494 --drive --menu).
usage: nfsh inventory [INSTALL]
  Lists what a Need for Speed: Heat install holds, as Markdown on stdout.
usage: nfsh verify [INSTALL | STORE]
  Decompresses every entry of an install or an nfsh store and checks its size
  (an install only on Windows: it uses the install's own Oodle library). For a store,
  also checks that the base and any one language find every chunk they name.
usage: nfsh import [INSTALL] STORE
  Recompresses the data the install still uses into nfsh's own store in the folder
  STORE (created if missing; an earlier store there is replaced): identical content
  once, chunks nothing names left out, every frame tagged with its part and tier.
  Checks the copy and prints its size. Windows only, like verifying an install.
usage: nfsh install SOURCE DEST [--languages L,...] [--cut TIER,...] [--bare-minimum] [--order TRACE]
  Copies the store or install in the folder SOURCE into an install in the folder DEST (created
  if missing; an earlier store or install there is replaced), one file per part and
  tier: the base, the languages L (en, de, es, fr, it, jp, pl, ru; default: every
  one the store has), and every tier but the ones cut: mip0, mip1 and mip2 for a
  texture's top three mips, lod0, lod1, ... for a mesh's LODs, video for the
  cutscenes' movies, voices for the spoken lines and the cinematics' audio, music.
  A texture keeps its smallest mip and a mesh its last LOD. A language the store
  has no Win32/loc table for also keeps the part others: the cinematics' lines in
  the languages without one. --bare-minimum cuts mip0 to mip2, lod0, lod1, video,
  voices and music. With no choice the install is complete: every language and
  tier, the disc's install. From an install the copy is its whole files, with no
  frame read again; a language it doesn't hold is refused. --order TRACE, a read
  trace of a load from the install SOURCE ($NFSH_READ_TRACE), writes each file again
  with the frames the load read first, in the order read, so the load is one pass
  through each file (the disc's install). Every other command reads an install as
  it does a store.
usage: nfsh disc plan DIR [EXTRA...]
  What the store or install in the folder DIR takes on a recordable disc, with the
  files EXTRA (nfsh's programs, a read-me) first: each file in the order it goes on
  the disc, from the centre out, rounded to whole sectors, with the UDF file
  system's own sectors, and the smallest disc that holds it (CD, DVD, dual-layer
  DVD, BD-R 25, 50 or 100). Fails when no disc holds it.
usage: nfsh disc image DIR OUT [EXTRA...]
  Writes that disc as a UDF 1.02 image to the file OUT, the files in the plan's
  order, and reads it back against the plan; any system's own burning tool writes it
  to a blank disc. Writes nothing when no disc holds it. Both add the disc's root:
  README.txt (how to play, and burning the image), start-windows.cmd and
  start-linux.sh, which open nfsh setup on the disc and play the local copy once
  made; the start files run nfsh.exe and nfsh, given as EXTRA.
usage: nfsh disc check DIR TRACE [EXTRA...]
  Plays the read trace TRACE (nfsh writes one to the file $NFSH_READ_TRACE, with a
  mark at each frame's start) against that disc's drive: each read where the plan
  puts its file, read faster further out, a seek when it jumps. Reports the load's
  reads on the disc, the frames whose reads put them over 16.7 ms and how late what
  streams in play comes; fails when a frame does, the load takes over 60 s, the world
  comes over 5 s late, or the trace has no frames.
usage: nfsh setup SOURCE [DEST]
  The setup screen of the complete install in the folder SOURCE (the disc's), on the
  terminal: the languages, one Look (Original, Reduced, Minimum) or, in its advanced
  section, each tier, with every file the copy keeps, its exact size and the running
  total. Typed lines drive it (a row's number, a, g, q). Then it copies the choice
  into the folder DEST as nfsh install does. Without DEST it plays from SOURCE with
  nothing copied (nfsh view SOURCE 494 --drive --menu): for an install on a local
  drive, as a disc is too slow to play from.
usage: nfsh reindex STORE
  Lists every ebx's partition GUID in the index of the store in the folder STORE
  (the import does it; this adds them to a store made before nfsh 0.6.0).
usage: nfsh ebx STORE NAME
  Prints the ebx partition NAME (e.g. levels/mainlevel/staticworld) from the store
  in the folder STORE as text: its imports (with their partitions' names, where the
  store lists them), then each instance with its fields.
  NAME may be a partition's GUID as this prints them (32 hex digits), or a glob
  with `*` (e.g. 'audio/*skid*'): the names it matches, one a line.
usage: nfsh ebx STORE GLOB TEXT
  Searches every ebx matching GLOB for TEXT (ignoring case): each one holding it,
  with its lines that do and their instances (e.g. 'gameplay/*' reinflate).
usage: nfsh ui STORE NAME
  Prints one of Heat's screens or widgets (e.g. ui/hud/hud_eventcountdown_screen) from
  the store in the folder STORE as a tree: its elements with their layout, colours,
  textures and fonts, its timelines, and its connections. NAME may be a glob
  with `*` (e.g. 'ui/*'): every widget it matches is read, and what isn't
  understood is counted by name; fails when one doesn't read.
usage: nfsh ui STORE NAME SECONDS PNG [METERS] [FIELD=VALUE...]
  Draws that screen without a window, as it is SECONDS after all its timelines start,
  and writes it to the file PNG. Its circular meters, empty in Heat's files, are filled to
  METERS, 0 to 1, where given. Its logic runs on the FIELDs of its interface and the
  context keys given (TimePassed=6.5 position=3), and on how many race (participants=8).
  A channel's or query's field is CHANNEL.FIELD (vehiclequery.Speed=30), a field whose name
  isn't known its id; the screen is then played from its start, by its events, for SECONDS.
usage: nfsh level STORE [ZONE | X,Z]
  Palm City's level graph from the store in the folder STORE: without ZONE, the
  bundles the level loads and its streaming zones; with ZONE (a zone number such as
  495, or a bundle name), every mesh the zone places and where; with a point X,Z (in
  metres, as a camera path's), the zones whose placements span it, smallest first.
usage: nfsh mesh STORE NAME [OBJ]
  The mesh asset NAME (a RigidMeshAsset or CompositeMeshAsset ebx, as nfsh level
  lists them) from the store in the folder STORE: its LODs and their sections, with
  the first LOD decoded; written to the file OBJ as a Wavefront .obj when given.
usage: nfsh texture STORE NAME [DDS]
  The texture asset NAME (a TextureAsset ebx) from the store in the folder STORE:
  its kind, size, format and mips; written to the file DDS as a .dds when given.
usage: nfsh sizes STORE
  What the store in the folder STORE holds, by kind, and what streaming it takes,
  as Markdown: reads every entry, once.
usage: nfsh sizes-trial STORE
  Recompresses a sample of the texture and mesh chunks with their fields gathered, and
  the textures split into a frame per tier (top mip, second, third, the rest), and
  compares with what they store now. Nothing is written.
usage: nfsh view STORE ZONE [--rings N] [--shot PNG [--size WxH]] [--vsync] [--night | --time HH:MM]
                 [--day-minutes N | --heat-day SEED] [--no-sky]
                 [--camera X,Y,Z,YAW,PITCH] [--path FILE [--headless [--frames DIR]]]
                 [--weather dry|drizzle|rain|downpour|postrain]
                 [--drive [--car CAR] [--orbit DEG] [--burst] [--smoke] [--kmh] [--after SECONDS] [--cop [--roadblock] [--heat LEVEL]] [--menu] [--map]] [--race RACE]
                 [--garage]
  Palm City's zone ZONE (as nfsh level takes it) and the zones up to N borders away
  (default 1: the zones around it; 0: the zone alone), the roads near them and the
  ground under them from the store in the folder STORE, textured and lit, with the time of
  day's sky behind them, in a window: mouse
  to look, W A S D to move, Space and C up and down, Shift to go faster, N to switch
  between day and night, Esc to quit (a drive: to pause);
  the title shows the time of day, the frame rate and frame time. With --shot, one
  frame of the whole of them is drawn without a window and written to the file PNG.
  --vsync waits for the display; --time starts the clock at HH:MM (default 13:00,
  midday), --night at 02:00 (tealnight), and --day-minutes runs it, a game day every N
  real minutes, the light and sky blended between Heat's times of day; --heat-day
  dresses the day as Heat does instead, one of midday, low sun and overcast held 120
  minutes each, picked at random from SEED; --no-sky leaves the
  sky out (black, its textures not loaded); --camera starts at the
  point X,Y,Z turned YAW degrees from +z towards +x (to the left) and PITCH up, rather than above
  the zone. --path flies the camera path in FILE (lines of T X Y Z YAW PITCH, time
  in seconds) and closes at its end, printing the time to the first frame and the
  frame times along it (mean, median, p99, 1% low, max); --headless draws that path
  without a window, a frame every 1/60 s of path time, one at a time; --frames also
  writes every second one to the folder DIR as PNGs (00000.png onwards, 30 a second).
  --drive sets a car (the Nissan GT-R) on the road where the camera starts, facing
  its yaw: W A S D or the arrows drive it (throttle, brake and reverse, steer), the
  camera following it, and left Ctrl (or a gamepad's A) fires its nitrous when the tank
  is full; with --shot, the shot is from behind it. --orbit swings the
  camera DEG degrees round the car (90: at its left side, 180: in front). Heat's parked
  cars stand where the level parks them within 400 m (the nearest 32), shoved when hit
  (a drive in a window parks up to 24 or as many as at its start, as it goes), and up to 24 traffic cars drive Heat's roads around it, more where Heat has more.
  Not with --path.
  Near the start of one of Heat's races of the clock's time of day, its name shows: Enter (or
  a gamepad's A) enters it in a window, on its grid among three rivals (a drift trial alone), and Backspace (or
  Select) leaves it; 8 s after the finish the drive goes on. Not in a pursuit, nor with
  --race. Such a drive keeps its career, as it can earn.
  In a window the same keys go into a safehouse the car is at, unless it is chased:
  its night is banked and its garage opens (as --garage; N or Y switches day and
  night, Backspace or B drives on).
  Esc (or a gamepad's Start) pauses the drive: Resume or Quit, picked with Up and Down
  (or the d-pad) and Enter (or A); Esc or Start again resumes.
  M (or a gamepad's Y) opens the full map, the drive held: the arrows or the left stick
  move its cursor, Enter (or A) sets a waypoint there, Backspace (or X) clears it, M or Esc
  (or B) closes it; a minimap at the bottom left shows the roads, races, safehouses, cops
  and the waypoint. --map opens the drive under the full map. With --drive only.
  --menu opens the drive under the main menu: Continue career (when one is kept), New
  career (the one kept moved to its save's name with .before-new, and the first starter
  driven) or Quit. With --drive only.
  --burst starts it with its left tyres burst, on their rims (a shot lets it settle 2 s
  first). With --drive only.
  The weather runs as Heat's does in a window: dry at first, then rain coming and going
  (drizzle, rain or a downpour), the roads wetting and drying; a shot or a headless path is
  dry. --weather holds it at one of them, the roads as wet as it leaves them (postrain: dry, after rain). A driven car's
  tyres smoke as they slip on a dry road and throw spray on a wet one, and its blows and
  scrapes throw sparks; --smoke makes its rear tyres smoke as at full slip (to look at it,
  with --drive only).
  --kmh shows the speed in km/h rather than mph. With --drive only.
  --after lets the drive run SECONDS, no pedal held, before its --shot.
  --cop sets a police car (the Ford Crown Victoria) 30 m behind it, which chases it:
  it steers toward the car and closes to 8 m behind; the pursuit's start and, every
  5 s, the distance and the heat built are printed, and HEAT n shows at the top left.
  More cops join as the heat climbs, and in waves every so often as Heat's tables
  say; each wave is printed. By night, Heat's roadblocks rise ahead at the heat's chance; one hit or avoided is
  printed. With --drive only.
  --roadblock raises every roadblock spot ahead, to look at them. With --cop only.
  --heat starts every pursuit at the top of heat LEVEL (1 to 5) at least, as if that heat
  were carried in, so all its cops, waves, roadblocks and (at 5) the helicopter come at
  once. With --cop only.
  --race draws the checkpoints of the race RACE (d7_circuitrace_01, in zone 544); with
  --drive the car starts on its grid rather than at the camera and the run is timed:
  each gate driven through in turn and the finish are printed with the clock, from
  GO. Rivals start on the grid's other slots and race the event's path; the player's
  place shows as POS n/m, and a finish pays for it. It starts in its grid's zone (ZONE then
  unused), and in a window the others come and go as you drive, to its finish. Not
  with --path.
  --car drives the car CAR, any the dealership sells (car_ford_mustang_1965; nfsh
  career lists them); default: the career's last driven, else its starter car. With
  a career kept, only its own cars. With --drive only.
  --garage lists the career's cars owned, then the dealership's (open ones cheapest
  first, the locked tagged with the level they unlock at) over the zone: Up and Down
  (or a gamepad's d-pad) pick a row, Enter makes an owned car the one --drive takes
  next or buys an offer, saved at once. P (or RB) opens an owned car's performance
  parts: a slot, then a part to buy and fit, Backspace or B back. With --shot, the list with its first row
  picked. Not with --drive or --path.
usage: nfsh career STORE [start CAR | buy CAR | sell CAR | fit PART | bank]
  The career kept in ~/.nfsh/career.txt (or $NFSH_SAVE): bank, rep, level, the cars
  owned, and the dealership's cars unlocked at its level with their prices, from
  Heat's values in the store in the folder STORE. start begins a new career owning
  CAR, one of Heat's three starter cars (car_bmw_m3e30evo2_1988,
  car_ford_mustang_1965, car_nissan_180sxtypex_1996), if none is kept; one made by
  a race or pursuit starts with the first. buy pays for CAR from the bank, if it is
  unlocked and affordable; sell gives its sell price back (not the last car).
  fit buys the performance part PART (brakes_3) for the career's car and puts it on, if
  it fits and is unlocked; the bought part it replaces is sold, and naming a stock part
  puts that back.
  Races finished and pursuits ended with --drive earn into it. By night a pursuit
  escaped leaves its rep unbanked and its heat carried into the next; bank (at a
  safehouse), or the clock passing into day, banks it times the heat's multiplier
  (x1.5 at heat 1 to x5 at heat 5); a bust loses it.
usage: nfsh camera scan FILE --near X,Y,Z [--radius M]
       nfsh camera changed FILE | same FILE | show FILE
       nfsh camera record ADDRESS LAYOUT PATH --seconds S
  Reads the running original game's camera, for the baseline; it only reads its
  memory (Windows only). scan writes to FILE every matrix in the game's memory that
  could be a camera within M metres (default 2000) of X,Y,Z; changed keeps those that
  turned or moved since the last look, same those that held still, show lists them.
  record polls the camera at ADDRESS read as LAYOUT (as the listing names them) and
  writes a path to PATH, from its first move for S seconds.
usage: nfsh replay STORE TRACE [--gap BYTES]
  Reads again what a read trace holds (nfsh writes one to the file $NFSH_READ_TRACE:
  a FILE OFFSET SIZE line for each read of the store) from the packs of the store in
  the folder STORE, past Windows' file cache, and times it: the trace's reads on a
  cold disk. With --gap, they are first sorted by place and merged when no more than
  BYTES lie between them.
INSTALL is the game folder (with Data/ and Patch/); default: $NFSH_INSTALL.";

fn main() -> ExitCode {
    heap::give_back();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        match play_store() {
            Some(store) => {
                args = std::iter::once("view".into())
                    .chain(std::iter::once(store.display().to_string()))
                    .chain(setup::PLAY.iter().map(|a| a.to_string()))
                    .collect();
            }
            None => {
                eprintln!(
                    "nfsh: no game to play: set NFSH_STORE to a store, or run nfsh from its folder\n{USAGE}"
                );
                return ExitCode::from(2);
            }
        }
    }
    if let Some(("view", rest)) = args.split_first().map(|(c, r)| (c.as_str(), r)) {
        let Some(options) = view::options(rest) else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        let start = Instant::now();
        let result = view::run(&options);
        // The frames' marks come after the load's last flush.
        frostbite::cas::flush_trace();
        return match result {
            Ok(text) => {
                print!("{text}");
                eprintln!("view took {:.1} s", start.elapsed().as_secs_f64());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("nfsh: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if let Some(("career", rest)) = args.split_first().map(|(c, r)| (c.as_str(), r)) {
        let (store, action) = match rest {
            [store] => (store, None),
            [store, what, car] if ["start", "buy", "sell", "fit"].contains(&what.as_str()) => {
                (store, Some((what.as_str(), car.as_str())))
            }
            [store, what] if what == "bank" => (store, Some(("bank", ""))),
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        };
        return match career::run(store.as_ref(), action) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("nfsh: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if let Some(("camera", rest)) = args.split_first().map(|(c, r)| (c.as_str(), r)) {
        return match camera::run(rest) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("nfsh: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if let Some(("replay", rest)) = args.split_first().map(|(c, r)| (c.as_str(), r)) {
        let gap = match rest {
            [_, _] => None,
            [_, _, flag, bytes] if flag == "--gap" => match bytes.parse() {
                Ok(b) => Some(b),
                Err(_) => {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                }
            },
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        };
        return match replay::run(rest[0].as_ref(), rest[1].as_ref(), gap) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("nfsh: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if let Some(("disc", rest)) = args.split_first().map(|(c, r)| (c.as_str(), r)) {
        if let Some(options) = disc_check::options(rest) {
            return finish("disc check", Instant::now(), disc_check::run(&options));
        }
        let Some(options) = disc::options(rest) else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        let cmd = if options.image.is_some() {
            "disc image"
        } else {
            "disc plan"
        };
        return finish(cmd, Instant::now(), disc::run(&options));
    }
    if let Some(("setup", rest)) = args.split_first().map(|(c, r)| (c.as_str(), r)) {
        let (source, dest) = match rest {
            [source] => (source, None),
            [source, dest] => (source, Some(PathBuf::from(dest))),
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        };
        let start = Instant::now();
        let result = setup::run(source.as_ref(), dest.as_deref()).map(|text| (text, 0));
        return finish("setup", start, result);
    }
    if let Some(("install", rest)) = args.split_first().map(|(c, r)| (c.as_str(), r)) {
        let Some(options) = install::options(rest) else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        let start = Instant::now();
        let result = install::run(&options).map(|c| (install::markdown(&c), 0));
        return finish("install", start, result);
    }
    let env_install = || std::env::var_os("NFSH_INSTALL").map(PathBuf::from);
    // The import's last argument is the store; the install may come before it.
    let (cmd, install, store) = match args.as_slice() {
        [cmd, store] if cmd == "import" => (cmd.as_str(), env_install(), Some(store)),
        [cmd, path, store]
            if ["import", "ebx", "ui", "level", "mesh", "texture"].contains(&cmd.as_str()) =>
        {
            (cmd.as_str(), Some(path.into()), Some(store))
        }
        [cmd] => (cmd.as_str(), env_install(), None),
        [cmd, path] => (cmd.as_str(), Some(PathBuf::from(path)), None),
        [cmd, path, glob, needle] if cmd == "ebx" => {
            let start = Instant::now();
            let result = ebx::search(path.as_ref(), glob, needle);
            return finish(cmd, start, result.map(|text| (text, 0)));
        }
        [cmd, path, name, seconds, png, rest @ ..] if cmd == "ui" => {
            let start = Instant::now();
            let number = |text: &String| {
                (text.parse::<f32>()).map_err(|e| frostbite::Error(format!("{text}: {e}")))
            };
            let result = number(seconds).and_then(|seconds| {
                let (mut meters, mut fields) = (None, Vec::new());
                for argument in rest {
                    match ui_shot::given(argument) {
                        Some(field) => fields.push(field),
                        None => meters = Some(number(argument)?),
                    }
                }
                ui_shot::run(path.as_ref(), name, seconds, meters, &fields, png.as_ref())
            });
            return finish(cmd, start, result.map(|text| (text, 0)));
        }
        [cmd, path, name, file] if cmd == "mesh" || cmd == "texture" => {
            let start = Instant::now();
            let result = match cmd.as_str() {
                "mesh" => mesh::run(path.as_ref(), name, Some(file.as_ref())),
                _ => texture::run(path.as_ref(), name, Some(file.as_ref())),
            };
            return finish(cmd, start, result.map(|text| (text, 0)));
        }
        _ => ("", None, None),
    };
    let start = Instant::now();
    let result = match (cmd, install, store) {
        ("inventory", Some(install), None) => {
            inventory::scan(&install).map(|report| (report.markdown(), 0))
        }
        ("verify", Some(install), None) => {
            verify::run(&install).map(|report| (report.markdown(), report.failed()))
        }
        ("import", Some(install), Some(store)) => {
            import::run(&install, store.as_ref()).map(|imported| (import::markdown(&imported), 0))
        }
        ("reindex", Some(store), None) => frostbite::store::reindex(&store).map(|size| {
            (
                format!("index rewritten with the partition GUIDs: {size} bytes\n"),
                0,
            )
        }),
        ("sizes", Some(store), None) => sizes::run(&store).map(|text| (text, 0)),
        ("sizes-trial", Some(store), None) => sizes::trial(&store).map(|text| (text, 0)),
        ("ebx", Some(store), Some(name)) => ebx::run(&store, name).map(|text| (text, 0)),
        ("ui", Some(store), Some(name)) => ui::run(&store, name),
        ("level", Some(store), zone) => {
            level::run(&store, zone.map(String::as_str)).map(|text| (text, 0))
        }
        ("mesh", Some(store), Some(name)) => mesh::run(&store, name, None).map(|text| (text, 0)),
        ("texture", Some(store), Some(name)) => {
            texture::run(&store, name, None).map(|text| (text, 0))
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    finish(cmd, start, result)
}

/// The store `nfsh` plays with no command: `$NFSH_STORE`, else the folder nfsh is in when
/// it holds a store's index (an install, or the disc).
fn play_store() -> Option<PathBuf> {
    if let Some(s) = std::env::var_os("NFSH_STORE") {
        return Some(PathBuf::from(s));
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join(frostbite::store::INDEX)
        .exists()
        .then(|| dir.to_path_buf())
}

/// Prints a command's output and how long it took; fails when it failed or reported
/// failures.
fn finish(cmd: &str, start: Instant, result: frostbite::Result<(String, u64)>) -> ExitCode {
    match result {
        Ok((markdown, failed)) => {
            print!("{markdown}");
            eprintln!("{cmd} took {:.1} s", start.elapsed().as_secs_f64());
            if failed == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("nfsh: {e}");
            ExitCode::FAILURE
        }
    }
}
