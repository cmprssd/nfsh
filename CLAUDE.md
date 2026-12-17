# CLAUDE.md

nfsh is a new engine for **Need for Speed: Heat** in Rust (Vulkan 1.3 via `ash`), written
clean-room: Heat's code was never released, so file formats and behaviour are reverse
engineered. Same game, same look, much smaller on disk, much faster, more reliable; the
same nature as `cmprssd/swjkja` (`~/organizations/cmprssd/swjkja`), whose tooling is copied
and adapted here. It ships no game data: it reads the owner's install, which on the devbox is at
`~/nfsh-data/Need for Speed Heat`, with the store imported from it at
`~/nfsh-data/nfsh-store` (`$NFSH_INSTALL`, `$NFSH_STORE`; copies of the owner's USB drive,
`vol_003`, which now holds only that store's copy and the Steam install: the older stores
were deleted on 2026-12-11).

Where each format, decoder, system and tool lives is `docs/MAP.md`: read it before
searching the tree, and update it in any PR that adds, moves or renames a module.
How it all works is `docs/OVERVIEW.md`. The spec is `docs/BRIEF.md`; decisions are in
`docs/DECISIONS.md` (dated `##` entries, newest last; mid-build ones marked "decided by
Claude, pending review").

## Autopilot

nfsh is built unattended by `autopilot` on the devbox (`thinkcentrem710q`: Arch Linux,
Intel HD 630, 4 threads, 7.6 GiB), one headless session after another, until the finish
line. The owner gives no input. This overrides the workspace's ask-the-owner defaults:

- **Finish line:** Heat's open world playable in nfsh: driving with cars, physics,
  keyboard/mouse and gamepad, audio, races, police, progression and day and night, looking
  like the original; measured smaller and faster than Heat; the disc and installer built;
  no known crash. When it is reached, the last session writes the final report as a
  `docs/DECISIONS.md` entry and a GitHub issue titled "nfsh: finish line reached", saves no
  handoff and leaves the later file empty.
- **Never block, never wait for the owner.** No `Blocked:` line, no `[needs …]` tag.
  Every question, OK, review or design choice the owner would get, Claude decides: the
  safest choice that keeps the project small, fast and reliable, written in DECISIONS as
  "decided by Claude, pending review", and work goes on. The only exceptions are the public
  repo rule and the "Not doing" list below, which no decision overrides.
- **No original running.** Heat isn't run. Where a task wanted screenshots or traces of the
  original, compare against what the game's own data says (bakes, shader programs and
  their defaults, ebx values, the executable's code read for behaviour) and say so in the
  entry; a task that truly can't be settled that way is closed with a DECISIONS entry
  saying why, not parked.
- **The later file is the road to the finish line.** Each handoff takes the task that
  moves the finish line most, not only the next polish item: when what's left is mostly
  look, start the next system (input and driving, physics, audio, gameplay). When the later
  file runs low, add the next steps toward the finish line to it.
- **Stuck:** a task that fails twice the same way is split smaller or put aside with a
  DECISIONS note, and the next task is taken.
- **The devbox is the build and test machine:** builds, tests and renders are Linux-native,
  on its HD 630, the integrated-GPU target itself. `scripts/cargo-msvc.sh` belongs to the
  old WSL setup.

## Not doing

- Shipping any EA code or game data: the owner's install supplies the assets.
- Connecting to EA's online services.

## Constraints

- Development costs $0 (workspace rule); checks run locally with `local-ci`.
- Testing happens on the devbox, whose Intel HD 630 is the integrated-GPU target.
- It must not crash: robustness is a coding priority even without a dedicated check.

## Measuring

- Long jobs and timings go on autopilot's queue (`autopilot add`, `--timing` for a
  measurement); never wait for a result, park the task in the night handoff. Heavy jobs run under
  `machine-guard run`. A job's worktree and build folder are removed when its result is
  written (a `trap … EXIT` in its script); builds that outlive a job share
  `~/.cache/claude-worktrees/nfsh-target`, which `scripts/disk.sh prune` keeps under budget.
- `bench/baseline.sh` builds nfsh and flies a camera path (headless by default;
  `MODE=window` opens a window on the devbox's desktop, so it refuses unless
  `NFSH_ALLOW_WINDOW=1`). `RINGS=0` keeps numbers comparable across releases. Warm loads need the PC
  idle and about 4 GB free; cold ones come after reading something big enough to push the
  store out of the file cache. Results go in `docs/BASELINE.md` and `bench/results.tsv`.

## Rules

- **The repo is public.** Never commit game data, decompiled or disassembled EA code, or
  anything that bypasses the executable's protection. Only our own descriptions of
  formats and behaviour go in.
- Self-merge once `local-ci` passes (workspace default).
- **The numbers are counted, not typed.** `docs/OVERVIEW.md`'s `<!-- progress:… -->`
  blocks come from `python3 scripts/progress.py` (git, the tree, `docs/INVENTORY.md`);
  `.local-ci` fails when they are stale, so run it before pushing.
- **Refresh the progress page after each merge** (https://nfsh.ntfifwyb.workers.dev/, a
  Cloudflare Worker of static files): after a release, `bench/history.sh` renders the history views with
  it (one build, headless; work folder `~/.nfsh`), and `TAG=<release> bench/media.sh` its
  gallery and fly-through videos (about 25 minutes, headless); then
  `scripts/publish-progress.sh` from the updated main builds the page and deploys it with
  wrangler (signed in on the devbox). A new measurement in BASELINE.md or SIZES.md gets its line
  in `bench/results.tsv`, which the page charts. The page is monochrome (cmprssd's rule):
  only the renders and videos keep their colour.
