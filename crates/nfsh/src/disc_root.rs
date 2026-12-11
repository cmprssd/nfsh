//! The disc's root beside the install (`docs/DECISIONS.md`, "The disc's root"): a read-me
//! and a start file for each system, which run `nfsh setup` on the disc to copy the game
//! to the local drive or play it from the disc, then play the local copy from then on.
//! `nfsh disc plan` and `image` add them, so the plan counts them and the image holds them.

use std::path::Path;

use frostbite::Result;
use frostbite::store::INDEX;

use crate::disc::{DiscFile, order};
use crate::setup::PLAY;

pub const README: &str = "README.txt";
pub const WINDOWS: &str = "start-windows.cmd";
pub const LINUX: &str = "start-linux.sh";
/// The programs the start files run from the disc's root, given as `disc image`'s EXTRA.
pub const PROGRAMS: [&str; 2] = ["nfsh.exe", "nfsh"];

/// How the owner burns the image with their own drive; in the read-me and printed by
/// `nfsh disc image`.
pub const BURNING: &str = "\
Burning the image to a disc

The image file `nfsh disc image` wrote goes on the smallest blank disc `nfsh disc
plan` names (a BD-R 25 for a complete install), with your own drive. The disc holds
the game data converted from your own install: it is for you, not for sharing.

On Windows 10 or 11:
1. Put a blank disc in the drive.
2. Right-click the image file and choose \"Burn disc image\" (Windows Disc Image
   Burner; on Windows 11 it is under \"Show more options\").
3. Choose the drive, tick \"Verify disc after burning\", then Burn.

On Linux, with growisofs (the dvd+rw-tools package):
1. Put a blank disc in the drive (here /dev/sr0; `lsblk` lists the drives).
2. growisofs -use-the-force-luke=spare:none -Z /dev/sr0=nfsh.iso
   (spare:none keeps the whole disc for the data: no defect-management area).
3. Check it against the image:
   cmp -n \"$(stat -c %s nfsh.iso)\" nfsh.iso /dev/sr0 && echo the disc is the image
";

const README_TEXT: &str = "\
Need for Speed Heat on nfsh @VERSION@

This disc holds nfsh, a new engine for Need for Speed Heat, and the game's data
converted from your own install of Heat. Neither EA's code nor any online service is
used. It is for you, not for sharing.

Two ways to play

- Copy the game to this computer, then play from the local drive: the setup screen
  shows each file with its exact size and the total, by language and Look (Original,
  Reduced, Minimum), and copies what you keep.
- Play straight from the disc, with nothing copied. (Not yet checked for stutter at a
  drive's speed: the setup screen marks it so.)

Starting

- Windows: open the disc and double-click start-windows.cmd.
- Linux: open a terminal on the disc's folder and run: sh start-linux.sh

The start file opens the setup screen in the terminal: type a row's number to change
it, g to go, q to quit. A copy goes to
  Windows: %LOCALAPPDATA%\\nfsh\\heat
  Linux:   ~/.local/share/nfsh/heat (or $XDG_DATA_HOME/nfsh/heat)
together with nfsh itself. Once it is there, the start file plays the copy without
asking; to choose again, delete that folder, or run nfsh setup DISC FOLDER yourself.

What is on the disc

- nfsh.exe (Windows) and nfsh (Linux): the engine; nfsh --help lists its commands.
- index.nfsh, placement and the *.nfsh files: the game's data, one file per part
  (the base and each language) and tier (a texture's top mips, a mesh's finer LODs,
  video, voices, music), laid out so the disc reads them in sequence.
- start-windows.cmd, start-linux.sh and this file.

@BURNING@";

/// Runs from the disc's root (`%~dp0`). The local copy's folder holds the game and
/// nfsh.exe once a copy is made; until then the setup screen runs from the disc.
const WINDOWS_TEXT: &str = "\
@echo off
rem Need for Speed Heat on nfsh @VERSION@: the setup screen, or the local copy once made.
setlocal
set \"GAME=%LOCALAPPDATA%\\nfsh\\heat\"
if exist \"%GAME%\\@INDEX@\" if exist \"%GAME%\\nfsh.exe\" (
  \"%GAME%\\nfsh.exe\" view \"%GAME%\" @PLAY@
  goto end
)
\"%~dp0nfsh.exe\" setup \"%~dp0.\" \"%GAME%\"
if errorlevel 1 goto end
if exist \"%GAME%\\@INDEX@\" copy /y \"%~dp0nfsh.exe\" \"%GAME%\\nfsh.exe\" >nul
:end
pause
";

/// A disc mounted without execute rights can't run nfsh in place: it is copied to the
/// cache and run from there, still reading the disc.
const LINUX_TEXT: &str = "\
#!/bin/sh
# Need for Speed Heat on nfsh @VERSION@: the setup screen, or the local copy once made.
set -e
disc=$(cd \"$(dirname \"$0\")\" && pwd)
game=\"${XDG_DATA_HOME:-$HOME/.local/share}/nfsh/heat\"
if [ -f \"$game/@INDEX@\" ] && [ -x \"$game/nfsh\" ]; then
  exec \"$game/nfsh\" view \"$game\" @PLAY@
fi
nfsh=\"$disc/nfsh\"
if [ ! -x \"$nfsh\" ]; then
  cache=\"${XDG_CACHE_HOME:-$HOME/.cache}/nfsh\"
  mkdir -p \"$cache\"
  cp \"$disc/nfsh\" \"$cache/nfsh\"
  chmod +x \"$cache/nfsh\"
  nfsh=\"$cache/nfsh\"
fi
\"$nfsh\" setup \"$disc\" \"$game\"
if [ -f \"$game/@INDEX@\" ]; then
  cp \"$nfsh\" \"$game/nfsh\"
  chmod +x \"$game/nfsh\"
fi
";

fn fill(text: &str) -> String {
    text.replace("@VERSION@", env!("CARGO_PKG_VERSION"))
        .replace("@INDEX@", INDEX)
        .replace("@PLAY@", &PLAY.join(" "))
        .replace("@BURNING@", BURNING)
}

/// Windows' lines end in CR LF (cmd.exe reads labels wrong without them).
fn crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

/// The root's files, name and bytes.
pub fn files() -> [(&'static str, String); 3] {
    [
        (README, crlf(&fill(README_TEXT))),
        (WINDOWS, crlf(&fill(WINDOWS_TEXT))),
        (LINUX, fill(LINUX_TEXT)),
    ]
}

/// Writes the root's files into `dir` for the image to read, as disc files read first.
pub fn stage(dir: &Path) -> Result<Vec<DiscFile>> {
    std::fs::create_dir_all(dir)
        .map_err(|e| frostbite::Error(format!("{}: {e}", dir.display())))?;
    files()
        .into_iter()
        .map(|(name, text)| {
            let path = dir.join(name);
            std::fs::write(&path, &text)
                .map_err(|e| frostbite::Error(format!("{}: {e}", path.display())))?;
            Ok(DiscFile {
                name: name.into(),
                size: text.len() as u64,
                path,
                order: order(None, 0),
                what: ROOT.into(),
            })
        })
        .collect()
}

/// A root file's `what`: its time is left out of the image's, so the same install makes
/// the same image whenever it is staged.
pub const ROOT: &str = "the disc's root";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_files_run_setup_on_the_disc_then_play_the_copy() {
        let [(_, readme), (_, windows), (_, linux)] = files();
        assert!(windows.contains("\"%~dp0nfsh.exe\" setup \"%~dp0.\" \"%GAME%\"\r\n"));
        assert!(windows.contains("view \"%GAME%\" 494 --drive --menu\r\n"));
        assert!(!windows.replace("\r\n", "").contains('\n'));
        assert!(linux.starts_with("#!/bin/sh\n") && !linux.contains('\r'));
        assert!(linux.contains("\"$nfsh\" setup \"$disc\" \"$game\"\n"));
        assert!(linux.contains("view \"$game\" 494 --drive --menu\n"));
        assert!(linux.contains("[ -f \"$game/index.nfsh\" ]"));
        for name in [WINDOWS, LINUX] {
            assert!(readme.contains(name));
        }
        assert!(readme.contains("growisofs -use-the-force-luke=spare:none -Z /dev/sr0=nfsh.iso"));
        assert!(readme.contains("Burn disc image"));
        assert!(readme.contains(env!("CARGO_PKG_VERSION")));
        assert!(!readme.contains('@'));
    }
}
