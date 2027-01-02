# How nfsh works

A guided tour of the project: what it builds, how the code is laid out, how each step is
checked against the original game's files, and how the work itself is run.
[DECISIONS.md](DECISIONS.md) holds every choice with its reason,
[FORMATS.md](FORMATS.md) the file formats as we read them, and
[INVENTORY.md](INVENTORY.md) what the owner's install holds. The same numbers, as
charts, are on the [progress page](#progress-page).

<!-- progress:asof -->
Numbers in the generated parts below are as of 2027-01-02 (307 merged PRs), counted by
`scripts/progress.py`.
<!-- /progress -->
The hand-written parts give their own dates.

## What it is

nfsh is a new engine for **Need for Speed: Heat** (Ghost Games / EA, 2019), written in
Rust with Vulkan 1.3 (`ash`). It reads the player's own Steam install (`Data/` and
`Patch/`) and aims to show the same game with the same look, while taking much less disk
space, running much faster and never crashing.

It is written **clean-room**. Heat's code was never released, so unlike swjkja (whose
reference is the original's published source) there is no code to read: file formats
and behaviour are worked out from the files themselves and from watching the game run.
The repository is public and holds only our own descriptions and code; no game data, no
EA code, nothing decompiled.

## The idea in one picture

Every reader is proven against the whole install, not a sample: a test opens the owner's
copy and reads every file of its kind. What is learned goes into FORMATS.md, and the
inventory turns it into numbers that decide what to build next.

```mermaid
flowchart LR
    data[("The owner's install<br/>Data/ + Patch/<br/>.toc, .sb, .cas")]
    look["Read the bytes<br/>(hex, counts, patterns)"]
    fmt["FORMATS.md<br/>our description"]
    rd["crates/frostbite<br/>bounds-checked readers,<br/>no panics"]
    test{"every retail file<br/>reads, totals<br/>add up?"}
    inv["nfsh inventory<br/>INVENTORY.md"]
    next["next step:<br/>recompress, viewer"]
    data --> look --> fmt --> rd --> test
    data --> test
    test -- no --> look
    test -- yes --> inv --> next
```

Once something renders, the loop gains swjkja's second half: the original game and nfsh
draw the same camera path on the same PC, and screenshots and frame times are compared
([BASELINE.md](BASELINE.md): frame times of both on the original's recorded drive since
0.33.0; the screenshots not yet).

## Architecture

<!-- progress:code -->
3 crates in one Cargo workspace, 115,531 lines of Rust (sources and tests), 1027 tests.
<!-- /progress -->

```mermaid
flowchart BT
    fb["<b>frostbite</b><br/>layout.toc, .toc, .sb,<br/>DbObject, Patch over Data,<br/>cas blocks, nfsh's store,<br/>ebx partitions, level graph,<br/>mesh geometry, textures,<br/>time-of-day lighting, terrain"]
    oo["oo2core_6_win64.dll<br/>(the install's own,<br/>loaded at run time)"]
    render["<b>render</b> (nfsh-render)<br/>Vulkan 1.3 via ash:<br/>device, swapchain, frames,<br/>a zone textured and lit"]
    app["<b>nfsh</b><br/>the commands:<br/>nfsh inventory, nfsh verify,<br/>nfsh import, nfsh install,<br/>nfsh reindex, nfsh ebx, nfsh ui, nfsh level,<br/>nfsh mesh, nfsh texture,<br/>nfsh sizes, nfsh sizes-trial,<br/>nfsh view (window, fly camera),<br/>nfsh camera (reads the original's),<br/>nfsh replay (reads, past the cache)"]
    oo --> fb
    fb --> render
    fb --> app
    render --> app
```

<!-- progress:crates -->
| Crate | Rust lines | Tests | What it does |
|------|------:|------:|------|
| `frostbite` | 51,256 | 433 | readers for the install's tables: `layout.toc`, superbundle `.toc` and `.sb`, DbObject trees, cas references; resolves `Patch/` over `Data/`; checks entries against their SHA-1s and decompresses them (Oodle through the install's own library); writes, checks and reads nfsh's store, with every ebx's partition GUID, and copies it into an install of the parts and tiers a player keeps, which it reads as a store; reads ebx partitions (types, instances, fields, arrays, references); walks a level's sub-levels and what each zone places (meshes in world space); reads mesh sets and decodes their geometry (LODs, sections, positions, texture coordinates, tangent frames, triangles), and when each mesh's LODs take over (its lod group's distances and screen-area cut); reads texture headers and their pixels (block-compressed mips, layers), and what each material names (its shader, textures, vector and boolean parameters); reads a time of day's sun, sky and exposure from its visual environment, and the sky drawn behind everything (its panorama, gradient and mask, and the sun's disc); reads the terrain's quadtree of tiles, their heightfields and height bounds, colours and pages, and each tile's finer chunk (its quadrants at twice its detail), and builds the ground's mesh under an area, with normals from its heights, coloured and weighted by its layers, with a map of the same colour and weights for what lies over it; reads the terrain's layer tree (which layers each tile's pages are for), its scattering (each layer's meshes, grass to rocks, and their settings), its decals (tyre tracks to rivers: meshes laid on the ground, with their shaders) and its surface map (the ground's physics material every 2 or 4 m, as the level's material grid names them), the level's shader database (each shader permutation's parameter block, the textures it binds and its program) and so each terrain layer's own diffuse maps; reads a shader program's instructions far enough to find the scale each terrain layer's diffuse is drawn at, and the far detail its programs overlay on its diffuse and normal maps; averages a BC1 texture's colour |
| `nfsh` | 43,570 | 410 | the `nfsh` command: `inventory` lists what the install holds, `verify` checks every entry's SHA-1 and decompresses it to check its size, `import` copies the live data into nfsh's store, `install` copies the store into an install of the languages and tiers kept, `reindex` lists its partition GUIDs, `ebx` prints a partition as text, `ui` prints one of Heat's screens as a tree, `level` prints Palm City's bundles or one zone's placements, `mesh` prints a mesh's LODs and writes one as an .obj, `texture` prints a texture and writes it as a .dds, `view` flies through one zone in a window, textured and lit at midday or tealnight (or writes a screenshot), `camera` reads the original's camera, `replay` times a trace of the store's reads past the file cache |
| `render` | 20,705 | 184 | the Vulkan renderer (`nfsh-render`, Vulkan 1.3 through `ash`): device bring-up, a window's swapchain and frame loop with GPU timing, an offscreen target read back for screenshots and tests; packs a zone's placed meshes (every LOD) into one vertex, index and instance buffer and draws them with one instanced draw per section, each frame only the placements whose box is in view, each at the LOD its distance chooses from its lod group and none that cover too little of the screen, each with its colour texture uploaded block-compressed as stored, several to a submit through one reused staging buffer (grey when one can't be read), road asphalt as its clean and damaged layers blended by the road's mask with its detail colours over them, giving way to the ground at its edges as its shoulder texture says (up to eight textures a draw, and the ground's map of its colour, detail weights and normals) and road lines, cracks and tyre marks blended over it as decals, lit by the time of day's sun and sky, exposed and tonemapped, with each mesh's own normals bent by its normal map, and asphalt's by its layers' (the triangle's where it has none), far trees and bushes cut out of their own colour and lit by their own normal maps, mirrored across their cards from behind, manholes and the grass of planters and plots standing out of their surface as their normal map's height moves their coordinates towards the eye; the ground under the zone as one more draw per 128 m block (culled likewise), in its tiles' colours with up to eight of its layers' diffuse maps (one texture array) laid over them as detail, weighted by each layer's share of the tiles' pages, and its normals (from its heights, smooth across its tiles' edges) bent by those layers' normal maps (another array; also under asphalt where it gives way to the ground), each layer's far detail map overlaid on both at its own scale and strength (a third array); a car's parts in their shaders' colours (one colour, or their own map or the one their shader binds), its windows blended over what is behind them by their tint; and behind everything the time of day's sky, its photographed panorama over its gradient and the sun's disc, in cd/m² and exposed like the rest, drawn where nothing else was |
<!-- /progress -->

Every reader checks bounds and returns an error on malformed input, so a damaged or
unexpected file is reported, never a crash. The tests that read the real install and
the store run on the Windows side, where local-ci passes `NFSH_INSTALL` and `NFSH_STORE`;
the store tests read every value of all 725,119 ebx (221,974 distinct partitions) and walk all 232 zones of
Palm City (259,999 placed meshes, every reference resolved), then read the geometry of
every mesh placed there (5,475 meshes, 48.8 million triangles in all their LODs) and
every texture their materials name (8,015 textures, 4.7 GiB of pixels). The renderer's
tests draw on the real device (lavapipe on Linux, the GPU on Windows) and read the pixels
back; a store test builds zone 495 (the speedway: 2,171 placements of 199 meshes, 780
sections with 129 textures, 4.0 million triangles), every mesh drawn. The tests run in
parallel, each with its own device; making and destroying devices takes a lock, since
the Linux Vulkan loader crashes when threads do that at once.

## The process

The owner steers; Claude (Claude Code) does the engineering, one task per session.

```mermaid
flowchart TD
    h["Saved handoff<br/>~/.claude/handoffs/cmprssd/nfsh.md"] --> s["New session:<br/>goal shown, owner confirms"]
    s --> q["Two-option questions<br/>(only what changes the result)"]
    q --> read["Read the files and<br/>the docs so far"]
    read --> branch["Branch feat/… or fix/…"]
    branch --> build["Implement + unit tests<br/>(literal expected values)"]
    build --> verify["Check against the<br/>owner's whole install"]
    verify --> docs["FORMATS.md: formats<br/>DECISIONS.md: choices<br/>INVENTORY.md: numbers"]
    docs --> push["local-ci push:<br/>fmt, overview numbers, committed tree builds,<br/>Linux clippy and tests,<br/>Windows clippy and build"]
    push --> ok{"local-ci green<br/>on the head commit?"}
    ok -- no --> build
    ok -- yes --> merge["Self-merge (squash)"]
    merge --> pub["Publish the progress page"]
    pub --> next["Write the next handoff"] --> h
```

Rules that shape it:

- **Two-option questions.** Before building, Claude asks the owner only what changes the
  result, with a recommendation. Choices that come up mid-build are made by Claude,
  marked *decided by Claude* in DECISIONS.md, and listed in the PR.
  <!-- progress:process -->
  So far: 242 decision entries, 11 chosen by the owner, 163 made by Claude.
  <!-- /progress -->
- **$0 development.** No GitHub Actions: `.local-ci` runs on this machine (format, shell
  and Python syntax, this overview's numbers, a build of exactly the committed tree, then
  clippy and tests on Linux, clippy and a build for Windows) and posts a `local-ci`
  status to the PR. A PR merges only when that status is green on its head commit.
- **No game data in the repository.** A whitelist `.gitignore` admits only the kinds of
  files the project writes, so a `.toc` or `.cas` cannot be committed by accident.
- **The numbers are counted, not typed.** The generated parts of this page come from
  `scripts/progress.py`, and local-ci fails when they are stale.
- **Short sessions, saved handoffs.** Each session ends with a self-contained prompt for
  the next one, so context is rebuilt from the docs, not from a long chat.

## Statistics

### History

<!-- progress:history -->
308 commits, 307 merged PRs from 2026-10-30 to 2027-01-02, on 42 working days: 242 feat,
29 docs, 22 fix, 9 perf, 2 ci, 2 chore, 1 The. About 155,766 lines added and 13,900
removed; 203 tracked files.

```mermaid
xychart-beta
    title "PRs merged per working day"
    x-axis ["Oct 30", "Oct 31", "Nov 1", "Nov 2", "Nov 3", "Nov 6", "Nov 7", "Nov 9", "Nov 10", "Nov 11", "Nov 12", "Nov 13", "Nov 14", "Nov 15", "Nov 16", "Nov 17", "Nov 18", "Nov 19", "Nov 20", "Dec 3", "Dec 4", "Dec 5", "Dec 6", "Dec 7", "Dec 8", "Dec 9", "Dec 10", "Dec 11", "Dec 12", "Dec 13", "Dec 14", "Dec 15", "Dec 16", "Dec 17", "Dec 19", "Dec 20", "Dec 23", "Dec 26", "Dec 27", "Dec 28", "Dec 29", "Jan 2"]
    y-axis "PRs" 0 --> 26
    bar [1, 13, 15, 6, 3, 3, 3, 1, 3, 2, 5, 3, 2, 12, 7, 11, 15, 2, 1, 1, 23, 12, 6, 15, 24, 12, 8, 15, 9, 4, 8, 5, 3, 4, 6, 5, 3, 6, 10, 7, 3, 10]
```
<!-- /progress -->

### The install, read

<!-- progress:install -->
Measured by `nfsh inventory` on 2026-10-30 ([INVENTORY.md](INVENTORY.md)):

| What | Count | Size |
|------|------:|------:|
| Files in the install | 392 | 34.45 GiB |
| cas archives (stored asset bytes) | | 33.15 GiB |
| ... still read after the patch | | 29.28 GiB (88.3%) |
| ... replaced by the patch, dead | | 3.87 GiB |
| Superbundles, bundles | 22, 20,739 | |
| Ebx, res, chunk references | 725,215, 260,398, 411,889 | |
| ... distinct | 221,745, 108,281, 242,640 | |
<!-- /progress -->

What it means: almost all of the 34 GiB is cas archives, so "smaller" is decided by how
the archived data is stored, and dropping the dead data alone is a free first saving
that nfsh's own format has to beat. Palm City is
`Win32/levels/mainlevel/mainlevel`, confirmed by reading its root partition: 232
streaming zones, each with four lighting variants (midday, overcast, sunset,
tealnight). Details in [INVENTORY.md](INVENTORY.md) and [FORMATS.md](FORMATS.md).

### The store

`nfsh import` writes the 1,317,687 distinct entries the patched tables use into nfsh's
store, each recompressed from Heat's Oodle blocks into one zstd frame (level 19, the
ebx with a dictionary), and checks every entry against the install. Measured on the
owner's install, 2026-10-31:

| Store | Packs | Index | Total | Import |
|-------|------:|------:|------:|-------:|
| cas archives (the install) | | | 33.15 GiB | |
| 0.3.0: live entries copied, Oodle blocks kept | 30, 29.35 GiB | 148 MiB | 29.49 GiB | 27 min |
| 0.4.0: recompressed with zstd | 29, 27.92 GiB | 148 MiB | 28.07 GiB | 117 min |
| 0.26.0: identical content once, unnamed chunks dropped, a frame per tier | 24, 22.92 GiB | 162 MiB | 23.08 GiB | 106 min |
| **0.30.0: and textures' block fields gathered (from 0.29.0, the cinematics' lines by language)** | 23, 22.34 GiB | 162 MiB | **22.50 GiB** | about 130 min |

zstd ends up 4.8% smaller than Oodle (the sample predicted about the same size) and
makes the store readable anywhere: `nfsh verify` decodes all 65.4 GiB from it in 5
minutes with no game files. How the level was chosen, with the sample measured, is in
[DECISIONS.md](DECISIONS.md). The 0.3.0 packs were about 70 MiB above the 29.28 GiB of
live bytes because some distinct entries overlap in the archives; each is still stored
whole.

### What the store's bytes are

`nfsh sizes` reads every entry and works out who owns each chunk;
[SIZES.md](SIZES.md) has the tables. Measured 2026-11-06: of the 27.92 GiB of packs,
textures are 42%, audio 21%, meshes 14%, video 7%, and 10% is chunks nothing names. A
25 GB Blu-ray holds 23.28 GiB. Since 0.26.0 the store fits one with no loss of quality:
identical content is stored once, a bundle's copy of a chunk's end is read from the whole
chunk, and the chunks nothing names are left out. Every frame in the index is tagged with
its part (the base, or one of 8 languages, 0.32 to 0.57 GiB each, and since 0.29.0
`others`, the cinematics' lines in the languages the install has no table for) and its tier (a texture's
top, second and third mip and the rest, a mesh's LODs), so the player can choose what to
copy off the disc ([DECISIONS.md](DECISIONS.md), "One disc, stripping down").

Since 0.27.0 `nfsh install` makes that copy: one file per part and tier, and every command
reads it as it does a store, a texture without its top mips drawn from the ones it has and
a mesh without its first LODs from the first it has. Base plus English is 18.89 GiB with
every tier since 0.30.0 stores textures' blocks with their fields gathered (19.47 in
0.29.0, 20.46 before it left out the cinematics' 7 other languages), drawing
exactly as the store does. Since 0.28.0 it can also cut cutscene
video, voices and music: the bare minimum (no top three mips, no LOD 0 or 1, none of
those three) is 4.91 GiB, softer, coarser and silent ([SIZES.md](SIZES.md), "Installs").

## Where it is going

From [BRIEF.md](BRIEF.md) and [DECISIONS.md](DECISIONS.md) (2026-10-31):

| # | Milestone | State |
|---|------|------|
| 1 | Data inventory: read the install's tables | done (0.1.0) |
| 2 | Read entry contents: decompress the cas blocks | done (0.2.0) |
| 3 | Import step: nfsh's own compact copy of the data | done (0.3.0: dead data dropped; 0.4.0: zstd) |
| 4 | Palm City viewer: fly-through, frame time, day/night | done: ebx reader (0.5.0); level graph, every zone's placed meshes (0.6.0); mesh geometry (0.7.0); textures (0.8.0); a window flying through one zone, untextured (0.9.0); textured and lit, midday and tealnight (0.10.0); the roads under it (0.11.0); the terrain (0.12.0); road materials (0.13.0); the terrain's colours (0.14.0); the ground's detail (0.15.0); the asphalt's layers (0.16.0); the roads' edges (0.17.0); the meshes' own normals (0.18.0); normal maps (0.19.0); the ground's normal maps (0.20.0); the ground's smooth normals (0.21.0); the ground's far detail (0.22.0); culling (0.23.0); LODs (0.24.0); the look's last gaps closed (0.226.0) |
| 5 | Baseline against the original: same camera path, same PC, screenshots | partly: nfsh flies a recorded camera path and times it (0.31.0); the original's frame times, load and camera path measured, not yet on the same path (0.32.0); both timed on the original's recorded drive (0.33.0); the whole game timed (0.178.0, 0.227.2); the screenshots not compared, as the original isn't run on the devbox |
| 6 | One drivable car, then races, police, campaign | partly: a car's body on the road, driven with the keys (arcade, its tuning's values) and followed by the camera (0.71.0); its stock parts and wheels, turning and steering (0.72.0); in its colours (0.73.0); a gamepad (0.74.0); its engine, gears and brakes as tuned (0.75.0); its tyres gripping and sliding (0.76.0); walls and kerbs (0.77.0); its suspension (0.78.0); its engine sound (0.79.0); the first race timed through its checkpoints (0.80.0); a police car chasing it (0.81.0); the cars colliding, and a pursuit ending in a bust or an escape (0.82.0); a career, bank and rep earned by Heat's payouts and saved (0.87.0); a garage to pick and buy cars (0.93.0); heat built by the chase, banked as rep or fined (0.94.0); races against rivals on the grid, placed and paid (0.101.0); Heat's parked cars on the streets (0.156.0); a traffic car driving Heat's road lanes (0.157.0); traffic all around the player (0.158.0); slowing for bends and giving way at intersections (0.159.0); shoved when hit, and driving back (0.160.0); hit by cops and rivals too (0.161.0); parked cars shoved when hit (0.162.0); a free drive's ground streamed by zone, not drawn yet (0.163.0); the zones drawn as they come (0.164.0); parked cars on the streets it reaches (0.165.0); the streets' cars of one model sharing their meshes (0.166.0); races streaming their zones, to the longest (0.167.0); races entered from a free drive, and driven on from (0.169.0), its gates, flags and barriers along it (0.170.0); lamps, trees, fences and hedges no longer stopping a car (0.170.1), and falling when hit (0.171.0); safehouses to drive into (0.172.0), the car picked there driven from its door (0.173.0); a main menu and a pause menu, `nfsh` alone playing (0.174.0); the rest of the open world to the finish line (0.227.2); the story not made |

## Progress page

The [progress page](https://nfsh.ntfifwyb.workers.dev/) tells the same story in pictures.
It is built outside the repository, so the game's imagery stays off main, and served by
Cloudflare (a Worker of static files; cmprssd.github.io/nfsh redirects there). It is titled just "nfsh". Like every cmprssd page it is monochrome and dark only: black,
greys only, the renders alone in colour, in lix's layout (a sticky bar to each section,
two columns on wide screens, long lists folded to a line each).

- **Fly-throughs:** videos of camera paths (`bench/films.txt`: the speedway by day and
  night, the drive recorded from Heat by the garage by day and night, and the beach at
  Eden Shore), drawn headless by the newest release at 30 frames a second (`nfsh view
  --path --headless --frames`), encoded at 960x540 with no sound by `bench/media.sh`;
  all of them play at once, silent, looping, with no controls (each while on screen).
  Below them, one film (picked) as any release drew it (picked), beside the newest.
- **Gallery:** seven shots with cars (a race's grid, pursuits, rain, the garage's list)
  and twelve views of the speedway, the garage and the beach (`bench/gallery.txt`), as every release with media drew them, each
  with the share of it changed since the release before; full size on a click, where one
  button flips to the release before.
- **Before and after:** the history views (`bench/history-views.txt`: the speedway's
  barrels, the speedway from above at midday and at night, asphalt up close, a road's
  edge) as every release since 0.10.0 drew them, rendered by `bench/history.sh`, with a
  slider between a release and the one before it; releases are picked on a slider, from
  the newest six or from a dropdown grouped by ten minor versions; a strip of every
  release's picture and a grid of the share of pixels each release changed in each view
  are folded.
- **How fast and how small:** nfsh against Heat (load and frame time), zone 494's load
  and peak memory by release, and the sizes from Heat's install to nfsh's installs
  against the discs, all from `bench/results.tsv`, copied from BASELINE.md and SIZES.md.
- **The install:** where its bytes are, and what the patch left dead.
- **The milestones:** this document's table, below.
- **The long reads**, from the docs in full, each item one line until opened, with a
  search: the finish line (CLAUDE.md) and BASELINE.md's success criteria at the top,
  with DECISIONS.md's "The look's gaps, ranked"; then CHANGELOG.md's every release,
  DECISIONS.md's every entry, FORMATS.md, BASELINE.md's measurements and MAP.md. They
  are read by heading: `.local-ci` checks they still are.
- **The numbers:** PRs per day, Rust lines and tests after every PR (each its own
  chart), the crates, and the merged PRs: the newest ten, the rest folded by week, with
  a search box.

`scripts/progress_page.py` builds it from these and from `scripts/progress.py`'s
counts, and `scripts/publish-progress.sh` publishes it after each merge (see
CLAUDE.md).

## Reproducing the numbers

    NFSH_INSTALL=~/nfsh-data/'Need for Speed Heat' NFSH_STORE=~/nfsh-data/nfsh-store \
        cargo test --workspace                                    # with the install and store
    cargo run --release -- inventory "<install>" > out.md         # INVENTORY.md
    bench/history.sh                                              # each release's renders
    bench/media.sh                                                # the gallery and videos
    python3 scripts/progress.py                                   # this page's numbers
