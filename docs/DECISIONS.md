# Decisions

Dated entries, newest last. Each says what was asked, what was chosen and why. Entries
made mid-build by Claude are marked "decided by Claude, pending review".

## 2026-10-30: Project direction (chosen by the owner)

Settled while writing the brief (`docs/BRIEF.md`), over six rounds of questions.

- **Goal.** Need for Speed: Heat, but "heavily optimized, extremely quick, using the
  fastest tech stack possible": smaller on disk, faster, more reliable. Same nature as
  `cmprssd/swjkja`. Why: the owner remembers the original as heavily bloated, with nearly
  no optimization.
- **Approach: a clean-room engine** that reads the owner's installed Heat data, like
  OpenMW for Morrowind. Why: unlike Jedi Academy, Heat's Frostbite engine and code were
  never released, so there is nothing to port.
- **Reverse engineering covers the data files and the game executable** (disassembly
  allowed, to match physics and logic). Only the project's own descriptions of formats
  and behaviour go in the repo: never decompiled EA code, game data, or anything that
  bypasses the executable's protection.
- **Stack: Rust, Vulkan 1.3 via `ash`, as swjkja.** Why: fastest path with full control,
  and swjkja's tooling and lessons carry over.
- **Platforms: Windows and Linux.**
- **Reuse of swjkja: copy and adapt** (bench scripts, progress page, `.local-ci`,
  renderer setup), not a shared library. Why: the two projects evolve independently and
  neither can break the other.
- **License: GPLv3, public repo from day one.** No EA code is used, so the license is
  free to choose.
- **Progress page on GitHub Pages and `docs/OVERVIEW.md`**, both like swjkja's.

## 2026-10-30: Measuring "faster", "smaller" and "more reliable" (chosen by the owner)

- **Faster: same scene, same PC.** Frame time (average and 1% low) and load time on a
  recorded camera path vs. the original, recorded in `docs/BASELINE.md`. The target is
  to beat the original with the same look (automated screenshot comparison), with no
  fixed multiplier.
- **Smaller: an import step converts Heat's data into nfsh's own compact format**, after
  which the original install can be removed. Size is measured against the original
  install. Why: nfsh reads the install, which would otherwise stay the same size.
- **More reliable: no dedicated check, but it must not crash.** Robustness is a coding
  priority.
- **Minimum hardware: integrated GPUs (Intel HD 630 / Steam Deck class), if possible.**
  Testing is limited to the owner's PC.

## 2026-10-30: Scope and order (chosen by the owner)

- **MVP: a Palm City viewer** that flies through the map from the install, shows frame
  rate and frame time, and toggles day and night (both in the MVP). No audio.
- **First session: a data inventory tool** that opens the install, lists its bundles and
  assets with sizes, and records what's there in the docs. Why: the foundation for the
  import step and the viewer.
- **After the viewer: one drivable car** in free roam, measured against the original's
  feel; then races, police, campaign. Audio arrives with the car.
- **Later:** garage and customization (after driving); asset mods only, no code-mod
  interface; the project's own multiplayer (never EA's servers); importing the owner's
  original save games once the campaign exists.
- **Input: keyboard and mouse, plus gamepad** from the first drivable car.
- **Look: the original's.** A render-scale/upscaler setting for weak GPUs is allowed
  (benchmarks vs. the original stay at native resolution). Visual extras, such as the
  graphics/shader mod the owner remembers, are researched only when the project is
  basically finished, and would be optional settings.

## 2026-10-30: The owner's install

- The owner's copy is the Steam version, at
  `D:\SteamLibrary\steamapps\common\Need for Speed Heat`
  (`/mnt/d/SteamLibrary/steamapps/common/Need for Speed Heat` from WSL). Found on disk
  when the repo was created.

## 2026-10-30: The inventory tool (decided by Claude, pending review)

- **One command, `nfsh inventory [INSTALL]`, printing Markdown.** The same output reads
  in a terminal and goes into `docs/INVENTORY.md` unedited, so the doc is a real run's
  numbers rather than typed ones. Why: one format to keep correct.
- **The install path is an argument (or `NFSH_INSTALL`), with no built-in default.**
  Why: the owner's path is not everyone's, and local-ci already passes it as
  `NFSH_INSTALL`.
- **"Live" bytes are the union of the archive extents that current entries (patch
  applied) point at.** Overlapping or shared extents count once. Why: it measures
  exactly how much of each archive is still read, and so how much the patch left dead.
- **Resource type names appear only when confirmed** (the type hash matches the name
  and the assets carrying it fit); the others show the hash and one example asset.
  Why: guessed names would mislead the import step.
- **Two PRs: the format readers (`crates/frostbite`), then the command.** Why: each
  stays reviewable, and the readers are the base for the import step and the viewer.

## 2026-10-31: The overview and the progress page (decided by Claude, pending review)

- **docs/OVERVIEW.md and its counted numbers follow swjkja's** (`scripts/progress.py`,
  checked by `.local-ci`). The install's numbers are read from `docs/INVENTORY.md`, the
  recorded `nfsh inventory` run, rather than by scanning the install. Why: the check
  stays fast and runs without the game, and OVERVIEW.md can never disagree with
  INVENTORY.md.
- **The page is numbers only for now** (the install, milestones, PRs per day, lines and
  tests, crates, merged PRs), a static `index.html` plus `data.json`, without swjkja's
  `progress_page.py` image step. Why: nothing renders yet, so there is no imagery to
  convert; standard-library Python is enough. The screenshot comparisons arrive with the
  viewer, still only on `gh-pages`.
- **Served from the `gh-pages` branch, one commit force-pushed per publish**, run by
  hand after each merge (`scripts/publish-progress.sh`, which refuses unless HEAD is
  `origin/main`). Why: as swjkja; the page always matches main as merged, and the repo
  doesn't grow with each refresh.

## 2026-10-31: Releases (chosen by the owner)

- **Each shipped version gets a tag and a GitHub Release**, starting with `v0.1.0` (on
  PR #3's merge), with the CHANGELOG section as notes. Made locally, at no cost.

## 2026-10-31: Decompressing the cas blocks (chosen by the owner)

- **Oodle blocks are decompressed by the install's own `oo2core_6_win64.dll`**, loaded
  at run time from the game folder and never shipped, rather than a clean-room Rust
  decoder. Why: exact output from the start, for a fraction of the work. The cost: only
  Windows can load it, so on Linux nfsh can't read compressed entries yet (a native
  decoder, or Wine, can come later), and the tests that decompress real data run on
  the Windows side of local-ci.

## 2026-10-31: `nfsh verify` (decided by Claude, pending review)

- **A command that decompresses every distinct entry the patched tables point at** and
  checks its size: ebx and res their listed size, a bundle's chunk entry the
  blocks covering its logical range (see `docs/FORMATS.md`), and a
  chunk listed only in a `.toc` just has to decompress. It exits non-zero on any failure and lists the first 20. Why:
  it proves the block format and the decoder against the whole install, not a sample,
  and the import step will read everything the same way.
- **SHA-1s are not checked yet.** Why: no hashing code exists, and the size checks
  already catch a wrong decoder; worth adding with the import step.

## 2026-10-31: The import step's format (chosen by the owner)

- **The first import PR only drops the dead data**: live entries are copied into nfsh's
  store with their blocks unchanged (still Oodle). Why: quick and certain; recompressing
  follows in its own PR, where its size is measured against this one.
- **The recompression codec will be zstd.** Why: it reads on Linux and Windows without
  the install's Oodle library (a pure-Rust decoder exists), decodes fast, and at high
  levels with a long window is close to Oodle in size; importing is slow, but runs once.
- **A few large packs plus one index.** Why: easy to copy, few open files, and packs can
  be memory-mapped by the readers.

## 2026-10-31: The store in detail (decided by Claude, pending review)

- **Packs close at 1 GiB.** Why: about 30 packs for the install, each easy to copy, and
  every offset fits the 32-bit location the readers already use.
- **The index is our own big-endian binary format, read with the same bounds-checked
  reader as Heat's tables**, and keeps everything the bundles held: names, SHA-1s,
  sizes, res type, metadata and id, chunk ranges and the bundle's metadata DbObject
  (the readers now keep the last three, which they used to skip). Why: the install can
  go once the store replaces it, so nothing in the tables may be lost; no dependency
  is needed.
- **A store location reuses `Location`, with the pack number as the archive.** Why:
  verify, the viewer and everything else that reads entries works on a store unchanged.
- **Every import checks itself**: it reopens the store, compares the index with the
  tables it came from, and compares each copied entry byte for byte with the archive.
  Why: the install may be deleted afterwards, so the copy must be proven, and the
  check reads only, which costs a second pass but no hashing code.
- **The import refuses a folder holding anything but an earlier store**, which it
  replaces, index first. Why: it deletes files, so it must never touch the owner's.

## 2026-10-31: Recompressing the store with zstd (chosen by the owner)

Measured first, on a sample of every 4th bundle of `Win32/levels/mainlevel/mainlevel`
(its ebx, res and chunks) and every 50th chunk of `Win32/chunks0`: 696 MiB stored as
Oodle, 1,493 MiB decompressed. One zstd frame per
entry, against the Oodle blocks it replaces; decode speeds single-threaded on the
owner's PC:

| zstd | size vs Oodle | encode MB/s | C zstd decode MB/s | ruzstd decode MB/s |
|------|--------------:|------------:|-------------------:|-------------------:|
| level 3 | +12.3% | 61 | 550 | 164 |
| level 9 | +8.9% | 21 | 570 | 167 |
| level 15 | +5.3% | 7.3 | 485 | 152 |
| level 19 | +1.5% | 3.1 | 407 | 131 |
| level 19, ebx dictionary | +0.9% | 4.4 | 420 | 131 |
| one frame per bundle, level 19 | -10.6% | 3.1 | 459 | 157 |

Oodle decoded the same entries at 482 MB/s. Level 22 came out the same size as 19. By
part, level 19 with the dictionary: ebx -16.1%, res +6.5%, a bundle's chunks +4.8%,
`chunks0`'s chunks -2.2%. A frame per bundle wins on ebx (-74%) but needs the whole
bundle decoded to read one entry, and entries shared by several bundles can be in
only one frame.

- **Level 19, one frame per entry, ebx with a dictionary.** The owner chose it knowing
  the store comes out about the same size as the Oodle one: what it buys is a store
  that reads anywhere, without the install's Oodle library, at an import of about 80
  minutes instead of 27. On the whole install it did better than the sample: 28.07 GiB
  against 29.49 GiB with the Oodle blocks (-4.8%), in 117 minutes.
- **Decoded with the C zstd library (the `zstd` crate), not a pure-Rust decoder.**
  Why: it decodes about as fast as Oodle, where ruzstd is 3-4 times slower, and the
  import needs the C encoder anyway. The cost: building needs a C compiler on Linux too.
  This replaces "a pure-Rust decoder" in the entry above.

## 2026-10-31: The zstd store in detail (decided by Claude, pending review)

- **Each frame carries its decompressed size and zstd's content checksum**, and a
  reader refuses a location that isn't exactly one frame. Why: a damaged pack is
  reported, never decoded into wrong data or a huge allocation (frames over 1 GiB are
  refused); the checksum costs 4 bytes an entry.
- **The dictionary is 256 KiB, trained at import on up to 8,000 ebx spread evenly over
  the install's**, and kept in the index; a frame names its dictionary by id. Why: the
  size measured best on the sample; storing it in the index keeps the store one index
  plus packs, and the frame header already says which frames need it.
- **The import uses every core**, decompressing and compressing in batches of 256 MiB
  stored, which are then written in archive order. Why: level 19 runs at about 3 MB/s
  a core, so on one core the import would take hours.
- **The self-check decompresses both sides**: every entry from the install (Oodle)
  and from the store (zstd) must be identical. Why: the install may be deleted
  afterwards, and this proves the copy end to end, the codec included.
- **`nfsh verify` accepts a store as well as an install**, checking the same sizes.
  Why: it is the way to check a store on a machine without the game, Linux included.

## 2026-10-31: The Palm City viewer's first steps (chosen by the owner)

Reading the level first showed its shape (FORMATS.md, "Palm City"): a root partition
with the roads and sub-level references, and 232 streaming zones, each with four
lighting variants.

- **One zone first, complete (meshes and textures), then zones outward**, rather than
  the whole city untextured. Why: it looks like Heat early, so the screenshot
  comparison with the original can start before the whole map loads.
- **The day/night toggle switches midday and tealnight**, the zones' day and night
  lighting; overcast and sunset can come later as extras. Why: the brief asks for a
  toggle, and two lighting setups are half the matching work of four.
- **The viewer reads nfsh's store only**, not the install. Why: it works on Linux
  without Oodle, there is one read path to test, and load time is measured on our
  own format.

The plan, one PR each (decided by Claude, pending review):

1. An ebx reader in `crates/frostbite`: a partition's types, instances, fields,
   arrays and references, bounds-checked; a test reads every ebx in the store, and
   `nfsh ebx` prints a partition as text.
2. The level graph: from `levels/mainlevel/mainlevel` to the zones and what each
   places (meshes, transforms), reported by a command.
3. Meshes: a `RigidMeshAsset`'s geometry from its res and chunks.
4. Textures: the `Texture` res header and its chunk's pixels (block-compressed
   formats).
5. The viewer: a Vulkan window, fly camera, frame time shown, one zone drawn untextured.
6. Textured and lit, with the midday/tealnight toggle; then zones outward.

## 2026-10-31: The ebx reader (decided by Claude, pending review)

- **`Partition::parse` checks the whole layout before anything is read**: sections end
  at the meta size, every type's fields are in range, every instance fits the
  instance data, every array's stored count matches its record and its elements fit.
  Reading a value afterwards can still fail (a string, array or instance index out of
  range), and returns an error. Why: the viewer reads tens of thousands of partitions;
  a bad one should be found at once, with a message, and never crash.
- **Values are read on demand, not decoded into a tree**: a partition borrows its
  bytes, and `value`/`element` read one field at a time. Why: the level root has
  23,599 instances and the viewer needs a handful of fields from most of them.
- **Kinds not worked out are reported, not guessed**: their values come back as
  `Value::Other(kind, bytes)`, with the bytes only where the width is measured (0x09,
  0x16). Why: a wrong meaning would misread quietly; an explicit "not worked out" shows
  where the format still needs work.
- **The store test reads every value of every ebx** (Windows side, `NFSH_STORE`, like
  the install test) and checks the rules `parse` does not enforce (class references
  land on instances of the field's class, non-empty arrays have the field's type,
  fields fit their types, the header counts). Why: the rules were found on a sample of
  2,379 partitions; the test proves them on all 725,119.

## 2026-10-31: The level graph (decided by Claude, pending review)

- **Each ebx's partition GUID is kept in the store's index** (version 3: a list after
  the superbundles, 16 bytes an ebx, 11.6 MB on 155 MB), and `nfsh reindex` adds it to
  a version 2 store. Why: resolving an import means finding a partition by GUID, and
  reading every ebx's header to find one takes 80-90 seconds; a stored list opens with
  the index. The alternatives were a scan at every start (too slow for the viewer) or a
  separate cache file next to the store (two files to keep in step, against "one
  index plus packs"). The import fills the list by reading the packs back, the same
  code as `reindex`, so there is one way it is made; it adds about a minute and a half
  to a two-hour import. Version 2 stays readable so the owner's store needed no new
  import.
- **Every copy is listed; the level's own superbundle's copy is preferred.** Why:
  221,738 partitions are stored 725,215 times, nearly always identical; preferring the
  level's superbundle reads what the game would load for that level, and any copy
  serves otherwise.
- **Sub-levels are followed by `BundleName`, in every ebx of a bundle**, not only its
  root partition. Why: the WorldArt bundle's zone links are in a second partition
  (`overridenassets/…_subworlddata`), not in `worldart` itself; scanning every ebx
  reaches all 232 zones, and `ZoneStreamerNotificationEntityData`, whose `BundleName`
  names no bundle, is left out by type.
- **What is followed is a list of type names; everything else is counted, not
  guessed.** Why: the report then says what the viewer will not draw yet (lights,
  volumes, cloth: about 10,000 objects city-wide) instead of hiding it; an explicit
  list is easy to extend as the viewer grows.
- **An imported blueprint is walked once and its placements reused** wherever it is
  placed; a blueprint inside itself is cut off and counted, as is nesting past 32
  levels. Why: the same props are placed thousands of times, and damaged or unexpected
  data must never loop or crash.
- **`nfsh level STORE [ZONE]`** prints the bundle tree, or one zone's placements as
  one line each (position, axes, mesh). Why: text is what the next PRs (meshes, then
  the viewer) need to check against, and it can be diffed.

## 2026-10-31: Meshes (decided by Claude, pending review)

- **A composite mesh is drawn as one rigid mesh, its parts left in place.** Why: its
  geometry is already assembled (a palm tree, a lap counter, rendered from the decoded
  vertices, look whole), and the part data only matters once something breaks it,
  which the viewer does not do. The 6,738 per-zone uses then need no separate path.
- **Only positions and the first texture coordinates are decoded**; the other vertex
  elements are listed by usage and format, not guessed. Why: the viewer's next steps
  need positions (PR 5) and texture coordinates (PR 6); normals can be computed from
  the triangles until the tangent frame's packing is worked out, and a wrong guess
  would light everything wrongly without an error.
- **Inline geometry (character meshes) is reported as not read yet.** Why: no zone
  places one; the 322 LODs that have it are all characters.
- **The mesh reader keeps its own index of mesh set res and chunks by id**, built
  from the store's index when it opens (about 400,000 chunks, under a second), not a
  new store format. Why: the store already lists every res and chunk with its id; a
  lookup table in memory is enough, and the store format stays as it is.
- **`nfsh mesh STORE NAME [OBJ]`** prints a mesh's LODs and sections and decodes its
  first LOD; with OBJ it writes that LOD as a Wavefront .obj. Why: text can be diffed,
  and an .obj opens in any viewer for a look before nfsh has a window of its own.

## 2026-10-31: Textures (decided by Claude, pending review)

- **Pixels are kept block-compressed, as stored**, not decoded to RGBA. Why: Vulkan
  samples BC1-BC7 directly on every desktop GPU, so the viewer uploads the chunk's
  mips as they are; decoding would take memory and time for nothing. The reader's job
  is to say where each mip of each layer is.
- **The whole mip chain is read from the whole chunk** (a superbundle's chunk, or a
  bundle's chunk entry from offset 0), and a bundle's tail-only entry is not used.
  Why: every texture a placed mesh uses has its whole chunk in the store; the tail
  (the small mips) is what the game loads first while streaming, which the viewer can
  add later if load times call for it. The store test checks that the tail is the
  whole chunk's end, so either source gives the same bytes.
- **Only formats worked out are named; the rest are read but reported.** Why: the
  eleven block-compressed formats cover every texture a placed mesh uses and are
  confirmed by mip sizes and by decoding; the ~70 uncompressed look-up tables and
  noise textures are not needed yet, and a wrong guess would show wrong colours
  without an error.
- **The store's chunk and res lookups are shared** (`Store::whole_chunks`,
  `Store::res_of_type`), used by both the mesh and texture readers. Why: both need
  the same id → location maps, and the viewer will hold one of each.
- **`nfsh texture STORE NAME [DDS]`** prints the header and writes a .dds (DX10
  header, layers regrouped as .dds wants them). Why: a .dds opens in common tools for
  a visual check before nfsh has a window, and keeps the exact compressed bytes.

## 2026-10-31: The viewer's window (decided by Claude, pending review)

- **The renderer is its own crate, `crates/render` (`nfsh-render`)**, with the device,
  swapchain and frame loop adapted from swjkja's, and the window (winit) in `nfsh view`.
  Why: the readers in `frostbite` stay free of Vulkan, and the renderer can be tested
  headless without the command.
- **A zone is packed into one vertex, one index and one instance buffer, with one
  instanced indexed draw per mesh** (199 draws for zone 495's 2,171 placements). Why:
  it is the fewest draws and buffers that keep each mesh once; culling and LODs can
  come when zones outward need them.
- **Normals come from the triangles in the fragment shader** (the screen-space
  derivatives of the world position, turned to face the eye), not from the vertices.
  Why: the tangent frame's packing is not worked out (FORMATS.md, "Meshes"), and a
  face normal needs no memory and no guess; transforms may mirror, so nothing is
  culled and both sides are lit.
- **Frame time is shown in the window's title**, with the frame rate and the GPU's
  timestamps, every half second. Why: it needs no text rendering, and swjkja showed
  it is enough to read performance while flying.
- **`--shot PNG` draws a frame without a window**, from above one corner of the zone
  looking at its middle. Why: a screenshot can be checked on Linux (lavapipe) and on
  the owner's PC without opening anything on the desktop.
- **The overview frames where meshes are placed, not their vertices.** Why: some
  meshes are authored with their vertices already in world space (the speedway
  stand's steps, `bldn_cmp_speedway_stand_01_steps_02_mesh`, bounds near (3917, 96,
  3254)), and their placements then move them about 4 km away; framing the vertices
  showed the zone as a few dots. They are drawn where the data puts them.
- **The frame is sRGB** (window and screenshot alike), so the shader works in linear
  colour; a UNORM window is accepted if it has no sRGB format.

## 2026-10-31: Textured and lit (decided by Claude, pending review)

- **One draw per mesh section, each with its material's colour texture**, the mesh's
  placements shared as instances (780 draws for zone 495, from 199). Why: a section is
  what names a material; merging sections that share a texture can come with culling.
- **A material's colour is the first of `Diffuse`, `ColorAlpha`, `Diffuse_Tiling`,
  `foregroundBasecolor` it names; `ColorAlpha` (the trees and bushes) is cut out where
  its alpha is under a half.** Why: these are the colour parameters zone 495's
  materials use (722 sections name `Diffuse`, 20 `ColorAlpha`); other textures (normal,
  `SMD`, masks) wait for their shaders. Whether a `Diffuse` alpha means anything is not
  known, so it is drawn opaque. A section without texture coordinates (207 of 780, the
  position-only sections) is drawn grey.
- **A texture that can't be read, isn't flat, has an unknown format or can't be sampled
  is drawn grey and listed**, never an error. Why: the viewer must not crash, and the
  list says what is missing. Block-compressed formats are used where the device
  supports them (lavapipe and the HD 630 both do).
- **One descriptor set per texture, bound per draw**, not a bindless array. Why: it needs
  no Vulkan feature beyond 1.0 and no limit on the texture count; the draws are sorted
  by texture, so a zone binds each texture once.
- **Midday and tealnight are the visual environments `lighting_mainlevel_day_02v03_neutral_ve`
  (bundle `tod_day3`) and `lighting_mainlevel_twilight_02_neutral_ve` (`tod_night3`)**,
  and the zones' `_midday`/`_tealnight` bundles (Enlighten's precomputed light) are not
  read yet. Why: the visual environments hold the sun, sky and exposure in plain
  fields; `tod_day3` also holds the midday tunnel lighting and `tod_night3` the
  tealnight radiosity, which ties each to its time of day. Enlighten's data is a format
  of its own.
- **Light is physical where the data says so**: the sun's illuminance (lux) and colour,
  a light meter's exposure (a grey card in the sun, the compensation, then clamped to
  `MinEV`/`MaxEV`), and a filmic tonemap for `FilmicNeutral`. The sky's brightness is
  not in known units (`LuminanceScale` is 983 at midday, 30 at night), so `SkyColor`
  and `GroundColor` are used as they are, after exposure. Why: guessing a unit would
  hide that it is a guess; the image this gives looks right at both times (checked by
  screenshot), and the comparison with the original will tell.
- **The sun's `SunRotationX` is taken as the bearing from +z towards +x, and
  `SunRotationY` as its elevation.** Not checked against the game: without shadows the
  bearing barely shows. The baseline comparison will check it.
- **N switches between midday and tealnight; `--night` starts at tealnight; `--camera
  X,Y,Z,YAW,PITCH` starts somewhere other than the overview.** Why: the toggle is one
  key, and a fixed camera lets a screenshot look closely (it showed the textures'
  orientation) and will be the baseline's camera positions.

## 2026-11-01: The ground under a zone (decided by Claude, pending review)

- **The viewer adds the drivable surfaces near the zone: from all 66 drivable-surface
  zones, the placements whose origin lies within 150 m of the zone's own placements.**
  Why: roads are on their own coarser grid, and nothing found says which art zones a
  drivable zone covers; walking all 66 takes 1.5 s. A piece's origin is its middle
  (road meshes span up to ~300 m), so 150 m reaches the pieces that overlap the zone.
- **Road materials are drawn with the first colour texture, like every other mesh**,
  which draws them pale: their shaders blend layers by masks over several texture
  coordinate sets, which wait for a road shader.
- **This release draws the roads, not the terrain.** Why: the terrain's tree, tiles and
  heights are worked out (docs/FORMATS.md, "Terrain"), but not which nodes own a tile
  record; matching tiles by their samples places only part of the city, and the viewer
  must not depend on a guess. The terrain is the next task.

## 2026-11-01: Drawing the terrain (decided by Claude, pending review)

- **The ground is drawn under the zone's placements and 150 m around them, the same
  margin as the roads, with a vertex every 2 m.** Why: the tiles have a sample every
  metre, which is 2.3 million triangles under zone 495; every second sample keeps the
  hills' shape at a quarter of that (1.2 million). The spacing is one constant in the
  viewer.
- **Each leaf tile is drawn from its own heights, or its nearest ancestor's when its
  chunk has none**; holes (height 0) are left out. Where a tile meets a neighbour of
  coarser detail the edges don't share vertices, so small cracks can show; stitching
  waits for streaming the terrain by distance. (Superseded 2026-11-18, "The ground's
  seams closed": the cracks are closed now.)
- **The ground is one draw in plain grey**: the colour comes from the terrain's layers,
  which are in the blocks and the layer-combinations res not read yet.


## 2026-11-01: Road materials (decided by Claude, pending review)

Supersedes "Road materials are drawn with the first colour texture" above.

- **A material's look is chosen by its shader and parameters**: shaders named
  `…transparentdcl…` are decals; a material naming `Tarmac_FG_Diffuse` is asphalt;
  anything else takes its first colour texture as before. Why: the shader's name says
  what kind of surface it is (docs/FORMATS.md, "Road materials"), and matching
  parameter names alone would turn the manholes (`rd_dcl_base_parallax`, which also
  has an `alphaSelector`) into decals.
- **Asphalt is its clean layer only**: `Tarmac_FG_Diffuse`'s red, read as
  sRGB-encoded, times `Tarmac_Tint_FG`. The damaged layer, dirt, the `detailMask` and
  its colours are not drawn. Why: the read gives 0.05, the material's own
  `detailColor1`, and dark asphalt in the screenshot; how the layers blend
  (`Tarmac_Blend_Offset`, `…_Contrast`, the mask's channels) is not worked out, and a
  guessed blend would hide that.
- **A decal is blended over the road after everything opaque**: its opacity is its
  texture weighted by `alphaSelector`, times `Opacity` and its vertex colour's red;
  its colour is `lineColor`, or else its texture's red (sRGB-encoded) times its
  vertex colour. It writes no depth and is pulled slightly towards the eye (depth
  bias), and decals keep the scene's order among themselves. Why: these are the
  parameters the decal materials set; the vertex colour is what tells white lines
  from yellow ones, and its red runs 0 to 255 along cracks and tyre marks like a
  fade. Blending happens after the tonemap, in the frame's linear colour.
- **A draw's look reaches the shader as a dynamic uniform** (one 256-byte slot per
  distinct look, a few dozen a zone), the push constants staying the camera and the
  light. Why: the push constants are already the 128 bytes Vulkan guarantees; a
  dynamic offset needs no feature beyond Vulkan 1.0.

## 2026-11-01: The ground's colour (chosen by the owner)

Supersedes "The ground is one draw in plain grey" above.

- **The ground is coloured by each tile's own colour image**, not by blending its
  layers: every terrain tile's chunk ends in a 68 × 68 BC1 image of its ground, the
  layers already blended (docs/FORMATS.md, "Terrain"). The owner chose this over
  reconstructing the layer blend first. Why: it gives the original's colours exactly
  and seamlessly in a small change; the blend (the per-tile masks, the layer-
  combinations res, each layer's textures) has several unknowns and comes later, as
  the detail up close.
- **The colour reaches the shader as vertex colour** (decided by Claude, pending
  review): each ground vertex takes its leaf tile's colour, blended between the four
  nearest texels' middles, or its nearest ancestor's when the leaf's chunk can't be
  read. Why: the ground has a vertex every 2 m, the finest tiles a texel every 2 m,
  so a texture per tile would add 143 images and descriptor sets for no visible
  gain; the vertex colour slot was already there.
- **The colour is read as sRGB-encoded** (decided by Claude, pending review), like
  the meshes' colour textures. Why: read that way, the speedway's grass and asphalt
  come out as in the colour mosaic and match the road meshes' own asphalt beside them.

## 2026-11-01: The ground's detail up close (chosen by the owner)

- **Each layer's tiling is read from the terrain shaders' bytecode**: Heat stores no
  `Tiling` constant for the terrain's `__2d` shaders; the tiling is compiled in
  (docs/FORMATS.md, "Terrain layers"). The owner chose reading it over one fixed
  tiling tuned by eye. Why: it is the original's value. Only the numbers we find and
  our own description of where they are go into the repo, never the bytecode or a
  disassembly of it (the public-repo rule).
- **The layer textures are detail over the colour image**: the tile's colour stays
  the ground's base, and each layer's diffuse, divided by its own average colour and
  weighted by its page, adds the fine detail. The owner chose this over mixing the
  layer textures alone. Why: from afar the colours stay exactly the original's, and
  the tints and blend that are compiled into the shaders don't have to be guessed.
- **Each layer takes its primary scale** (owner, 2026-11-01): its diffuse is drawn
  once, at the finest scale at which every shader with the layer samples it straight
  from the world position (mega grass 0.2 per metre for layer 1), or the finest
  turned one when it has no direct one; the shaders' far-scale and turned extra
  samples are left out (docs/FORMATS.md, "Shader programs"). Why: one sample per
  layer keeps the ground's shader small and fast, and the primary scale is the one
  that sets the look up close.
- **A shared texture's scale is the layer's, not the texture's** (decided by Claude,
  pending review): a scale counts for a layer only when all its shaders sample the
  diffuse at it, so mega grass is 0.2 for layer 1 and 0.25 for layer 4, and a layer
  whose shaders bind a diffuse without sampling it (layer 28) gets none. Why: two
  layers sharing one bound texture sample it at their own scales, and going by the
  texture would give one of them the other's.

## 2026-11-01: The ground's detail as drawn (decided by Claude, pending review)

- **A layer's weight is its share of the tile's pages**: the pages don't sum to 255,
  so each vertex takes each layer's page value over the sum of all the tile's pages
  there (none: no detail). Why: it is the weighted mean the colour evidence used
  (docs/FORMATS.md, "Terrain"), and it needs no guess at the shaders' blend.
- **Detail is `colour × (1 + Σ wᵢ (diffuseᵢ ÷ averageᵢ − 1))`**, the average being
  of the diffuse's 64 × 64 mip, linear. A layer drawn without detail (a road set, no
  scale, or not given a slot) counts as 1, so its share keeps the colour as it is.
  Why: from afar each detail averages to 1 and the tile's colour stays exactly the
  original's.
- **Weights per vertex, eight slots per area**: the ground's vertices (every 2 m)
  carry eight weights in the bytes the meshes use for texture coordinates; the slots
  go to the eight layers with the most area over the drawn ground (leaf tiles, by the
  pages they are drawn with), and the textures are one BC1 array. Why: no extra
  vertex buffer, image per tile or descriptor; the masks are 1 m, the colour 2 m,
  so 2 m blends lose little.
- **One diffuse per layer: its finest scaled one**, ties by name; the road sets'
  `drv_…_d` maps are left out (their channels are not plain colour). Why: the
  owner's one-sample rule, applied to the layers that have two diffuse maps.

## 2026-11-01: The asphalt's layers (decided by Claude, pending review)

The owner chose the road layers as the next task. Supersedes "Asphalt is its clean
layer only" above.

- **Asphalt is drawn as its shader draws it, as far as the colour goes**: the clean
  and damaged layers blended by the road's mask, the five detail colours laid over
  them, the wheel paths tinted (docs/FORMATS.md, "Asphalt"). Why: it is how the
  original gets its patches, cracks and worn lanes; a road was a flat grey before.
  Reading the programs to learn it follows the terrain's precedent: only our own
  description and the numbers go into the repo.
- **Left out for now**: the blend into the terrain's colour at the road's edges, the
  wet look, occlusion, the normal maps and `Dirt_Height_*`. Why: the terrain blend
  needs the ground's colour where the road is drawn (a texture nfsh doesn't have:
  the ground's colour is per vertex), and nfsh draws no normal maps anywhere yet.
- **The layers' grey stays sRGB-encoded** (as in "Road materials"), and the other
  channels (the amounts, the height, the mask) are read as they are. Why: the grey
  was checked against the screenshot; the textures are stored unorm, so whether the
  game decodes any of them is not settled, and a mask is a weight, not a colour.
- **Asphalt without all of its layers is its clean layer's grey**, as before: a
  material missing the damaged layer or the mask, or a section without the mask's
  coordinates. A material without a noise takes the shader's (`drv_road_detail_d`).
  Why: a half-drawn blend with a grey stand-in would look wrong in a new way.
- **A draw binds up to five textures**: its colour, and for asphalt its other four,
  in one descriptor set per combination of textures used (grey where a draw has
  none). The look's uniform slot grows to 512 bytes. Why: the fewest changes to
  how draws are made, sorted and bound; a zone uses a few dozen combinations.

## 2026-11-01: The asphalt's edges (decided by Claude, pending review)

The owner chose the road edges as the next task. Supersedes "Left out for now: the
blend into the terrain's colour" in "The asphalt's layers" above.

- **Asphalt gives way to the ground as its shader says**: only with
  `rd_drv_blendwithterrain` and a `Shoulder_NH`, by the shoulder's blue in the third
  texture coordinates, the vertex colour's red and the dirt (the mask's green times
  the layers' height under `Dirt_Height_Offset`) (docs/FORMATS.md, "Asphalt", step 5).
  Why: it is the original's rule, read from its programs like the layers before it;
  the wet road's shader has no such step, so those roads keep their hard edge.
- **What shows through is nfsh's own ground, exactly as drawn**: the walk that makes
  the ground's vertices also fills a map of its colour and detail weights over the
  same area, a texel every 2 m (larger when the area is over 8 km, keeping it at most
  4,096 a side), and asphalt draws the ground's colour and detail from it at each
  pixel. Why: the original samples its terrain's virtual texture, which nfsh doesn't
  have; drawing the same ground the same way leaves no seam where the road's mesh
  ends. Per-vertex colours on the road meshes would be too coarse along a road and
  can't follow an instanced mesh.
- **The clamp to 0.04 to 0.5 covers the ground's share too**, as in the original.
  Why: it is the shader's order; the ground's colours sit inside that range.
- **A road mesh without vertex colours keeps its road** (their red counts as 1).
  Why: nfsh fills a missing vertex colour with white, which decals need; no asphalt
  near zone 495 lacks them.

## 2026-11-01: The meshes' own normals

The owner chose the normal maps as the next task, and to decode the meshes' stored
tangent frame first (over a tangent frame built per pixel from screen-space
derivatives), the normal maps to follow with it.

- **Meshes are lit by their own normals** (element 0x34, docs/FORMATS.md, "Meshes"),
  smooth across a curved surface as the art made them; a section without the element
  and the ground keep the triangle's own. Why: it is the original's shading, and the normal maps need
  the same frame's tangents next. (decided by Claude, pending review: what follows)
- **Decoded on the CPU when a zone loads, uploaded as four signed bytes a vertex**,
  the fourth saying whether there is one. Why: the same four bytes a vertex as the
  packed frame, one tested decoder in `frostbite::mesh` rather than one in Rust and
  one in the shader; the tangent waits for the normal maps.
- **A placement turns a normal by its transform's cofactor**, with the sign of its
  determinant: right under any scale and under mirroring. The side a pixel is seen
  from is still the triangle's: the mesh's normal is turned to that side. Why:
  triangles are drawn from both sides, and a smooth normal can point away from the
  eye on a triangle that faces it, near a silhouette.

## 2026-11-01: Normal maps

The owner chose to draw the meshes' and the asphalt's normal maps in this step (over
the meshes' alone), the ground's layers to follow.

- **A mesh's `Normal` bends its own normal**, by the frame's tangent and bitangent
  (docs/FORMATS.md, "Normal maps": red along u, green along v decreasing, z made up),
  at the colour's coordinates. Only where the section has a frame: without one there
  is no tangent to bend along, and the triangle's normal is drawn as before. Why: it
  is how the original's surfaces get their fine relief, and the frame decoded in
  0.18.0 was for this. (decided by Claude, pending review: what follows)
- **Green's direction was settled from the maps, not the programs**, by which way
  their slopes have no curl. Why: it needs no bytecode, and it agrees with the frame
  read from the meshes; a GPU test pins it.
- **The tangent goes up as four more signed bytes a vertex**, its fourth the
  bitangent's sign; the bitangent is made in the pixel shader from the normal and the
  tangent, turned over under a mirroring placement. Why: the usual layout, the same
  four bytes as the normal; one decoder (`frostbite::mesh::Frame`) for both.
- **A draw binds its normal map at binding 10, the grey stand-in where it has none**:
  grey's red and green are a half, a flat normal, so a missing or failed map draws the
  mesh's own normal with no flag. Why: no new look field or shader branch.
- **Only `Normal`**: the other normal maps (`Dirt_BG_Normal`, `ParallaxNH`, `_NT`,
  `Normal_Tiling`, `Normal02`, `backgroundNormal`, graffiti's in its second
  coordinates) and blue are left out. Why: they appear about a hundred times among
  zone 495's 1,081 materials, beside a `Normal` or in place of it, and what each does
  needs its shader read. (Since 2026-11-19 `_NT` is drawn: "Far vegetation";
  since 2026-11-20 `ParallaxNH`'s height: "Parallax"; since 2026-12-19 `Normal_Tiling`:
  "Tree trunks", and `backgroundNormal`: "Two-layer surfaces".)
- **Asphalt blends its two layers' normal maps as its colour**: as much of the clean
  one as its colour shows, each at its layer's tiling, flat where the ground shows
  through at its edges. The shoulder's red and green (also a normal) are left out.
  Why: the same split as the colour and the heights; how the original mixes them was
  not read from its programs. (Since 2026-11-18 drawn: "The shoulder's normal".)

## 2026-11-01: The progress page's before and after

The owner asked for the before-and-after comparisons on the progress page, and for the
page to be monochrome, as a rule for every cmprssd project (`~/projects/cmprssd/CLAUDE.md`).

- **Monochrome**: greys only, in light and dark; bars are told apart by lightness and
  hatching, the growth chart's two lines by dashes and markers, the milestones' states
  by fill, outline and dashed outline. Only the renders keep their colour.
- **Every release since 0.10.0, at five fixed views of zone 495** (`bench/history-views.txt`),
  each release rebuilt from its tag. Why: 0.10.0 is the first with `--camera`; tags
  name every visible step already, so there is no milestones list to keep up, and a
  release's label comes from this repo's milestone table. (decided by Claude, pending
  review: which views)
- **Rendered on Windows, headless, on the real GPU** with the Windows toolchain. Why:
  lavapipe takes about 6.5 minutes a shot from WSL; no window opens either way. Old
  releases read today's store: its format has only gained readers since 0.10.0.
- **A release is compared with the one before it**, any earlier one on request, and
  each shows the share of pixels it changed (more than 8 in a channel). There is no
  original to compare against until milestone 5's baseline.

## 2026-11-02: The ground's normal maps (decided by Claude, pending review)

Follows "Normal maps" above, which left the ground's layers for next.

- **Each detail layer's normal map is its diffuse's name with `_n`**, drawn at the
  diffuse's coordinates: every scaled diffuse has one at the same scale
  (docs/FORMATS.md, "Each layer's normal maps"). Why: one sample coordinate a layer,
  the owner's one-sample rule; a store test pins the pairing.
- **The ground is bent in a world-aligned frame**: its coordinates are world x and z
  times the scale, so the tangent is x and green runs towards v decreasing, -z, the
  convention the curl of all 17 maps agrees with. The normal bent is the triangle's.
  Why: the ground has no frame of its own and needs none; normals from its heights
  are a separate step.
- **The layers' red and green are weighted as their colours**: a half plus each
  layer's weight times its offset from a half, a layer without a normal map counting
  as flat. Why: the same split as the colour and as asphalt's two layers; how the
  original mixes them is compiled into its shaders and was not read.
- **Their own array at binding 11, a flag a slot**: a second BC1 array beside the
  diffuse one, and 1 in the look's `inverse_mean[i].w` where a slot has a normal map;
  a map that fails is listed and its slot drawn flat. Why: the zeros a missing slot
  holds are not a flat normal in BC1, and the flag also skips the sample.
- **Asphalt's edges take the ground's normal where the ground shows**, mixed with the
  road's by how much of the road shows. Why: the ground under the edge would
  otherwise be the only flat ground, along every road.
- **Left out**: the far detail normals (`t_vrg_wheelerdam_rock_02_n`,
  `t_terrain_mid_distance_details_n`), the layers drawn without detail (the road
  sets', the sand waves') and the SMD maps. Whether the original's coordinates swap
  x and z is not settled (its `__2d` programs sample at `r0.yx`, and which of r0's
  components is world x is not worked out); the diffuse and normal maps are drawn
  the same way, so they agree either way.

## 2026-11-02: The ground's smooth normals

Follows "The ground's normal maps" above, which bent the triangle's normal.

- **Each vertex's normal is the slope of its heights**, a central difference over the
  samples one vertex apart either side (the vertex spacing, so it is the slope the
  drawn mesh has), one-sided beside a hole or past the border, level along an axis
  with neither. Why: the smallest step that is smooth; averaging the triangles'
  normals would give the same away from tile edges but needs the neighbours' vertices.
- **Across tile edges from the heightfield's own border**: the 4 samples past each
  edge are the neighbour's (and its 4 the tile's), on all 14,852 edges between tiles of a size (a store test
  pins it; docs/FORMATS.md, "Terrain"), so both sides of an edge get the same normal
  without looking up the neighbour. A vertex spacing over 4 samples takes the
  one-sided slope at the edge.
- **Sent as the meshes' normals are** (signed bytes, w marking one present), and the
  ground's shader falls back to the triangle's where w is 0. Why: the same buffer
  and attribute the meshes use; no new binding.
- **Left out**: asphalt's edges still bend the road's own normal where the ground
  shows through, not the ground's (the ground map carries no normals).


## 2026-11-02: The sky's light follows the sun's

The night view was barely darker than midday in every release. The sun (the moon at
night, 6 lux) was exposed, but the sky's light was `SkyColor` as it is, about 0.35
at both times: at night's exposure (EV 2.25) as bright as the moon itself.

- **The sky's light is `SkyColor` (and `GroundColor`) times the sun's exposed light
  over midday's** (170,000 lux at EV 15): `SkyColor` stays what the sky gives back
  at midday, and both scale with the sun from there. Asked of the owner: keep midday
  as it is, rather than read `SkyColor` as a share of the sun's light (which brightens
  midday's shade by about 37%). Why scale with the sun: both times' skies are
  procedural, scattering the sun or moon through the same atmosphere; the sky's
  `LuminanceScale` (983 and 30) is not in known units, so it is not used.
- **Left out**: street lights, the night's colour grading and sky, Enlighten's light.
  The moon is straight overhead, so open flat ground stays moonlit.

## 2026-11-02: Asphalt's edges take the ground's normal

Follows "The ground's smooth normals" above, which left this out.

- **The ground's map carries its normals as a fourth layer** (bytes, -1 to 1 as 0 to
  255, alpha 255 where there is one), each texel's from its nearest height sample
  with the same step as the vertices', so the edge is lit as the ground beside it.
  Where the map has none (no heights, a hole), the road's own normal stands in. Why:
  the map is already sampled there; one more layer costs 4 bytes a texel and no new
  binding.
- Measured on the road-edge view (zone 495, midday): 13% of pixels change, by at
  most 5 of 255, as the speedway's ground is nearly level.

## 2026-11-02: The ground layers' axes

Follows "The ground's normal maps" above, which left open whether the original's
layer coordinates swap x and z (its `__2d` programs sample at `r0.yx`).

- **They do not: a layer's u is world x and its v world z, as nfsh draws them.** The
  programs read their input swapped into `r0`, so `r0.yx` undoes it; the ground's
  normal they build from the heightfield is (along the first, up, along the second),
  and the layers' normal maps are turned by it with red going to x and green to -z
  (docs/FORMATS.md, "Shader programs"). Why it settles it: Frostbite's world is
  (x, up, z), and the heightfield's columns run along x in nfsh's own reading, which
  the meshes and roads line up with.
- **No change to the drawing.** Not confirmed with a shot: the drawing does not
  change, and with no screenshot of the original to compare against (docs/BASELINE.md
  is not done) a shot would only show nfsh's own. Each axis's direction (whether v grows with z)
  rests on the runtime constants, which were not read; the normal maps' curl agrees
  with v growing with z.

## 2026-11-02: The ground's far detail

Follows "The ground's normal maps" above, which left the far detail normals out.

- **One far sample a layer** (owner): each weighted layer samples its own far detail
  map at its own scale, as Heat's programs do, rather than one sample a pixel for the
  heaviest layer. Why: exact where layers mix; the owner took the cost, up to 8 more
  samples a ground pixel (24 at most, from 16).
- **On the colour too** (owner): the far map's channel is overlaid on the layer's
  diffuse as on its normal map, from the same sample. Why: no extra cost, and it is
  Heat's large-scale light and dark. The colour then drifts from the tile's colour
  image by that overlay; the average used to divide the diffuse stays the diffuse's
  own.
- **Read from the programs, not typed in**: the far map, scale, channel and strength
  are what every shader with the layer overlays on that layer's diffuse and normal
  map (docs/FORMATS.md, "Shader programs"); a layer whose shaders disagree gets none.
  Where the diffuse's and the normal map's far detail are of different maps or
  scales the normal's is left out (none on the owner's store).
- **The far maps go up once each**, as a third texture array (binding 12), with each
  slot's scale, map, strengths and channel in its look; a far map that fails leaves
  its layers without far detail, and is listed. Why: two 4096² maps serve every
  layer; one per slot would be up to eight copies.
- **The overlay is done before the detail's average is divided out**, so the far
  detail changes the layer's detail as Heat changes the layer's map. A layer without
  a normal map takes the far map's red and green over a flat half, as Heat's overlay
  on a half gives.
- Measured against 0.21.2 on the history views (zone 495, the HD 630): 12% of the
  speedway view's pixels change by more than 2 of 255, at most 18; the road-edge view
  13%, at most 11; the night view by at most 8. The speedway's layers mix their far
  detail gently (colour 0.05 to 0.2, normal 0.1 to 0.3).
- **Left out**: the SMD maps and macro colour the same far sample is overlaid on, the
  blue mask hiding the turned copies' repeats (nfsh draws no turned copies), and the
  road sets' layers.

## 2026-11-03: Culling: only what is in view is drawn

Where a frame's time went on the HD 630 (1280x720, zone 495, the history views,
median GPU time over 60 frames, headless): 30 to 32 ms whatever the view, of which
the opaque meshes (5.08 million triangles) took about 21, asphalt 3 to 6, the
ground (1.17 million) 3.5 to 5, cut out and decals under 1. Drawn at 64x36, with
almost no pixels, it still took 24.5 ms: about 80% of the frame was the vertices,
and only 20 to 58% of the triangles were in view.

- **Frustum culling first, LODs after** (owner, over culling and the game's LODs
  together). Why: it changes nothing on screen, and its saving is measured; the
  LODs' switch distances are not read from the data yet.
- **Per placement, by a box made once**: each instance's box in world space is the
  union of its mesh's sections' vertices as it is placed (the sections share their
  mesh's placements), tested against the view's left, right, top, bottom and near
  planes each frame on the CPU; consecutive visible instances of a draw go in one
  draw call. A box that cannot be read is always drawn. Why: one test per
  placement (a few thousand) costs next to nothing, and the instance buffer stays as
  it is, with nothing written per frame.
- **The ground in 128 m blocks**, each triangle in the block of its middle, each
  block a draw of its own. Why: as one draw the whole ground was always in view; a
  block is about a zone tile's size.
- Measured as above, against 0.22.1: barrels 30.5 to 12.7 ms, speedway 31.4 to
  10.5, asphalt 32.4 to 19.8, road-edge 31.2 to 7.8, night 31.3 to 10.5. The five
  views' shots are identical to 0.22.0's, to the pixel. The asphalt view, which
  looks along the track at the stands, still sees 58% of the triangles: the LODs
  are for that.
- **Left out**: occlusion culling (what a building hides is still drawn), and the
  CPU's time per frame, not measured (one test per placement; the draws only become
  fewer than before, or split where a draw's visible placements are not
  consecutive).

## 2026-11-03: LODs

The asphalt view still saw 58% of the triangles after culling, mostly 150 to 400 m
away, all at their first LOD. The data says when each mesh's LODs take over: every
mesh asset names a `MeshLodGroup` (28 in zone 495) with six switch distances and a
screen-area cut, scaled by the asset's `LodScale` (see `docs/FORMATS.md`, "LOD
groups").

- **The switches are read from the data** (owner, over picking by on-screen size).
  Why: the game's own switches, so the same LOD at the same place.
- **The screen-area cut is applied too** (owner): a mesh covering less of the screen
  than its group's `CullScreenArea` is not drawn.
- **A hard switch** (owner, over a dithered cross-fade): one LOD per placement per
  frame. Why: simplest and cheapest; a pop can show when flying.
- **The distance is to the nearest point of the placement's box** (decided by Claude,
  pending review). Why: measured to its middle, a 200 m road piece under the camera
  was already past its 75 m switch and drawn at its far LOD; the game's road under the
  car is surely its first.
- **`CullScreenArea` is a percentage of the screen**, covered by the sphere around the
  box at that distance, with `CullScale` scaling its radius (decided by Claude,
  pending review). Why: read as a fraction, a barrel (`props_m`, 0.005) would vanish
  14 m away and an armco 38 m away; as a percentage, 143 m and 381 m, a small bush
  47 m, a palm 1.7 km.
- **A road's far LODs are drawn with their baked colour** (`vista_texture`, `_DS`;
  decided by Claude, pending review). Why: it is what the game draws there. It is
  lighter than nfsh's near asphalt: the bake's mean albedo is 0.139 (linear), the
  asphalt layers' red decoded as sRGB 0.12 to 0.14 before their tint, which nfsh
  multiplies by `Tarmac_Tint_FG` (0.57), so the near asphalt is likely too dark (the
  tint may not be a plain multiply); left for the asphalt.
- **Every LOD is uploaded** (2,067,181 vertices for zone 495 instead of 1,356,354),
  each draw tagged with its LOD; each frame each placement chooses one LOD or none,
  and each draw takes the placements that chose its LOD. A mesh whose group can't be
  read keeps its first LOD at any distance.
- Measured on the HD 630 (1280x720, zone 495, 60 frames, headless) against 0.23.0,
  alternating the two builds three times: the medians varied by up to a factor of 2
  between rounds (the GPU was shared or changing clocks), so these are each view's
  fastest frame over the three rounds, which matched 0.23.0's recorded medians on
  main: barrels 12.1 to 9.2 ms, speedway 10.5 to 7.1, asphalt 20.2 to 12.3,
  road-edge 7.4 to 7.4, night 10.5 to 6.9. Pixels differing by more than 16 of 255
  from 0.23.0's shots: barrels 1.5%, speedway 11.8% (the far track, now its baked
  colour), asphalt 1.0%, road-edge 0%, night 11.3% (by more than 64: 0.5%).

## 2026-11-06: The road textures' greys are linear

Follows "LODs" above, whose far-roads bullet left the near asphalt too dark.
Supersedes "Asphalt is its clean layer only" on reading the red as sRGB-encoded.

- **The asphalt's and decals' greys go in as they stand**, not decoded as sRGB. Why:
  the textures are unorm (both layer diffuses of all 88 asphalt materials in zone 495;
  ordinary diffuses are mostly sRGB, so the format is a deliberate difference), and the
  programs that draw the layers (64 of `rd_drv_blendwithterrain`'s 66, 32 of
  `rd_drv_basesurface_wetness`'s 34; the others are not read) multiply the sample by the
  tint with no decoding. The earlier match with `detailColor1` (0.05) was a coincidence.
- **A decal's colour is its texture's red times `lineColor`**, not `lineColor` alone.
  Why: the program's own multiply, with `lineColor`'s default 1 in the same register.
- Measured on the speedway view (median luminance of the shot, after the tonemap):
  the near road was 0.06 to 0.08 against the far road's baked 0.32; it is now 0.27 to
  0.29. The rest, 10 to 15%, is not worked out; the seam no longer shows.
- **Not known**: whether the whole picture is too bright. The road and its bake now
  agree under nfsh's light; there is no baseline from the original to compare the
  light itself against.

## 2026-11-06: Measuring the store (decided by Claude, pending review)

The method; the results and what they allow are in [SIZES.md](SIZES.md). The store's
format is unchanged: none of the savings is built yet.

- **Sizes are counted per stored location**, so the tables add up to the packs (27.92 GiB,
  matching the files), and each saving is applied in turn with identical entries keeping
  one copy while any is needed, so no byte is counted twice.
- **A chunk's owner is whatever names it**, found by searching every ebx and res for chunk
  ids at every byte offset. Why every offset: at multiples of four the terrain's tile
  records were missed, 180 MiB of them.
- **"Nothing names it" is not called unused.** It is reported separately, with the evidence
  for and against, and removing those chunks waits for the owner.
- **The drives are a model, not a replay**: straight lines at about 400 km/h, ignoring
  roads, because the game's own streaming distances are in a `GridResource` not read yet.
  The check `cmprssd`'s rules ask for, a recorded path at the disc's throttled speed,
  still has to be built.


## 2026-11-06: Choosing what gets installed, and what goes on the disc (proposed by Claude, pending review)

Nothing here is built. The owner's request: the installer lets each player choose what gets
installed, such as only the English voice-over when the game is in English, so each setting
makes the install smaller. The question it raises: does the disc hold everything to choose
from, or should a second, smaller disc hold the setup most people want? Sizes are from
[SIZES.md](SIZES.md) and include the store's index unless they say otherwise; "about" marks
sums of its separately measured rows.

**Recommendation: one complete disc, and the choice made when copying.** No second disc.

- **The disc is the source; the choice is the copy.** Everyone gets the same screen, which
  lists each option with its size and the running total. Play from the disc and nothing has
  to be chosen: language is a setting in the game, and nothing is copied except the cache.
- **A smaller disc saves nothing.** There is no size between a dual-layer DVD (7.92 GiB) and
  a BD-25 (23.28 GiB), and both setups need the BD-25:

  | Setup | Size | Disc |
  |---|---:|---|
  | Every language | 23.01 GiB; about 22.35 with block fields gathered | BD-25 |
  | One language | 19.40 GiB; about 18.40 with movie tracks rewritten and block fields gathered | BD-25 |
  | One language, the top mip of every texture and all movie video gone | about 8.8 GiB | still over a dual-layer DVD, and no longer the same look |

  A smaller image also fills only the inner, slower part of the disc, so it is no faster.
- **A disc for "most people" isn't something that can exist.** Org rule: each owner burns
  their own disc from their own install, and it is never published. So there is no stock
  disc to tailor to an audience, and each owner's own burn already fits that owner.
- **The burner uses the same screen, defaulting to everything.** Free space on a disc is worth
  nothing, and keeping every language lets anyone in the household change their mind. Trimming
  is there for when the complete set doesn't fit.
- **The screen preselects the language of Windows, then English.** Most people then just press
  on. It serves a Spanish player as well as an English one, which a fixed English setup wouldn't.
- **The choice can change later.** Adding or removing a language copies or deletes one file,
  from the disc or the install, with no new import. A trimmed install isn't a dead end.

### The data's shape

The store is split into **parts**, each its own pack files, listed in a small manifest with
their sizes and checksums. The installer is then only a copy of the chosen files.

- **Base**, plus **one part per language**. An entry goes in a language's part only if that
  language alone uses it; anything shared, even by two languages, stays in base. Storing
  identical bytes once decides this, so it is built together with that.
- **A check instead of trust:** every entry that base plus any one language refers to must be
  found in those parts. A test runs this for each language, because a missing chunk would
  otherwise show up only as a crash or silence mid-game. `nfsh verify` checks the installed
  parts only, and the game offers only the languages installed.
- **On the disc, the language parts go on the inner tracks and the world on the outer ones.**
  A 6x drive reads about 10.3 MiB/s at the centre and 25.7 at the edge (specifications, not
  measured). Voices need little speed and the city's zones need a lot, so a full disc gives
  the world its fastest tracks. The cost is a seek when a voice is needed mid-drive, so the
  org's throttled check has to include voices, and the chosen language may have to live in the
  local cache.
- **Copying:** 19.40 GiB takes between 13 and 32 minutes at those speeds; not measured.

### Which settings are worth offering

| Setting | Saves | Proposal |
|---|---:|---|
| Voice language | about 0.50 to 0.66 GiB per language (voices 316 to 474 MiB, about 147 of cinematics, about 51 of movies; assuming each language has an equal share); 3.95 GiB from all to one | Offer |
| Text language | at most 0.54 GiB (all of "everything else"); not measured | Measure first; keep all if small. Separate from voice, as subtitles need it |
| Top mip of the 4096 textures | at most about 1.03 GiB; an estimate | Only as the owner's A/B with a comparison, since it loses quality. Not built until chosen |
| Top mip of every texture | about 8.16 GiB | No: `SIZES.md` already rules it out |
| Graphics settings | nothing | Chosen at run time from the same data, except the mips above |
| Movies, characters, cars, one time of day | | No: it is the same game, and the rest is needed |

### What has to be found out first

These decide how many bytes a language part can really hold:

- **Is English needed by the other languages?** 217 MiB of English sit directly in `content/`,
  with no language folder, and may be what the game falls back to. Until that's known, this
  217 MiB stays in base and only `en/` (199 MiB) is removable. The installer can't offer "no
  English" for less than that.
- **Which of a cinematic's 8 audio chunks is which language?** Until then its 1.01 GiB saving
  isn't available, so one language is about 20.41 GiB, which still fits the BD-25.
  (Answered for English in "The cinematics' lines by language", 2026-11-10.)
- **Movie tracks** need a WebM rewrite for 0.34 GiB. They can stay whole at first, as the
  saving isn't needed to fit.
- **Do other owners' installs hold all 8 languages?** Only this install has been read. The
  screen lists what it finds rather than a fixed list.

### What it leaves open

The chunks nothing names (2.72 GiB) are not a player's choice, as nobody could judge them, and
parts don't remove the need to settle them. With them, every language comes to 25.73 GiB, 2.45
over a BD-25. Proposal: leave them out of the disc and the install; the import can run again
from the install. So the original install should not be offered for removal until the original's
chunk reads, or nfsh playing the game, show they are unused. If they turn out to be needed, the
choices are a BD-50 or a disc burned without four or five of the languages.

## 2026-11-07: One disc, stripping down to the bare minimum (decided by the owner)

Settles "Choosing what gets installed" above, and replaces its table of settings: the
owner wants far more offered than that table did.

- **One complete disc.** Approved as proposed.
- **A lot of configurability, down to the true bare minimum.** Why: a player with a very
  weak PC should be able to run the game with nothing they don't need. The settings with
  the biggest effect on size and FPS, and the easiest to understand, are the easy ones to
  reach; the rest go in an advanced section.
- **Screenshots, FPS and size for each choice in the advanced section.** Why: so a player
  can see what a cut costs before making it.
- **The chunks nothing names are deleted, not kept aside, if they aren't needed at all.**
  Why: zero bloat. The store never holds them and no way back is built. The steps are below.

The rest of this entry is Claude's design, pending review. **It looks feasible**, with the
limits stated below. Figures marked "about" are sums and shares of [SIZES.md](SIZES.md), not
measurements of a store built this way.

### Why it isn't the industry's habit

Parts of it are common: Steam's per-language downloads, optional high-resolution texture
packs, and the minimal, typical and full installs of older PC games. Choosing this finely is
rare mostly for reasons of cost: every combination is a configuration to test across many
machines, and patches have to work on all of them. Two of those don't apply here: Heat is
finished, so there are no patches, and nothing online checks the files. The test burden
does apply, and is handled below.

### Size and FPS are mostly different settings

| What it changes | Disk | FPS | Memory |
|---|---|---|---|
| Voices, cutscene video, music | large | none | little |
| Texture detail | large | little, unless memory runs out | large |
| Mesh detail | medium | medium | medium |
| Resolution, draw distance, effects | none | large | some |

So a choice belongs in one of two places:

- **Run-time settings, in the game**, for anything that needs no data removed: no reason to
  fix it at install, and it can change at any moment.
- **Install settings** only for what removes data. Changing one later means copying from
  the disc or the install again.

Texture and mesh detail are in both: the game can avoid using the data without it being
removed, and the installer removes it to save disk.

### The settings

**Easy, on the first screen:** the languages, one **Look** choice (original, reduced,
minimum) that sets everything below, and a test of this PC. The default is the original look.

**Advanced, on data:**

| Setting | Saves | Left after each row, about |
|---|---:|---:|
| One language, everything lossless | | 18.4 GiB |
| Top mip of every texture | about 8.16 GiB | 10.2 GiB |
| Second mip | about 2.0 GiB | 8.2 GiB |
| Third mip | about 0.5 GiB | 7.7 GiB |
| Meshes' LOD 0 and 1 | 2.82 GiB | 4.9 GiB |
| Cutscene video | 1.46 GiB | 3.4 GiB |
| All voices (the one language's voices, cinematics and movie audio) | about 0.6 GiB | 2.8 GiB |
| Music | 0.37 GiB | 2.4 GiB |

**The bare minimum is therefore about 3 GiB**, against the install's 34.45: the last figure
plus most of the 0.66 GiB of gathered block fields, which shrink as textures go. It would
look far from the original, with 4096 textures at 512 and 2048 at 256. Whether it works is
not known until each cut is tried: dropping voices needs subtitles, and removing a video
means skipping it.

**Not offered:** anything the game's rules need, such as collision, missions and cars,
because a save or a mission could then refer to something absent.

### Screenshots, FPS and size

- **Size: exact.** The manifest holds each part's size, so nothing needs estimating.
- **Screenshots: rendered by nfsh on the PC that builds the disc,** from fixed views at each
  setting's levels, and kept on the disc only. Game imagery stays out of the public repo. The
  tool exists: `bench/history.sh` already renders fixed views headless. The progress page's
  100 images take 16.6 MB, so 150 would be about 25 MB. One image per level of one setting,
  never one for every combination, which would be impossible.
- **FPS: measured on the player's PC, not estimated.** A table of FPS from one PC would be
  wrong for every other. A **Test this setup** button loads a small fixed scene with the
  exact settings chosen, draws it for a few seconds, and shows the frame time and that very
  picture. It tests the real combination, so no table of combinations is needed. The first
  screen runs it for the three Look choices. Until that test has run, the screen shows no FPS.
- **The limit:** a fixed scene measures the graphics card. Traffic, physics and streaming only
  count once there is a recorded drive through a playable game, so it reads as "about".

### Where it's hard

- **The game doesn't exist yet.** nfsh flies through one zone, with no driving, traffic or
  missions, and has few effects to turn off. So the FPS half can't be built now. **Each new
  rendering feature ships with its off switch and its test**, so the settings grow with it.
- **Testing every combination is impossible, so the data must make most of them safe.** Every
  cut only shortens a chain the engine already walks: fewer mips, fewer LODs, no voice line.
  The engine treats everything cuttable as possibly absent. A recorded path then runs with each
  setting alone at its lowest, all lowest, all highest, and pairs of settings, not all of their
  combinations. It must not crash under any of them.
- **It can't be tested on a truly weak PC.** Only the owner's PC is available, and its HD 630
  is the weakest GPU here. The engine can imitate weaker hardware with memory limits and low
  resolutions; a real one could still behave differently, and that won't be known.
- **Vulkan 1.3 sets the floor,** whatever the settings: `crates/render/src/gpu.rs` refuses
  anything older, which rules out older GPUs and drivers. Removing data can't help them. Going
  lower means rewriting rendering for dynamic rendering and synchronization2 and is left for
  later: the brief's minimum stays the HD 630 and Steam Deck class.
- **The store's format has to allow it now.** See below. It is the only part with a deadline.

### The store's format

The tiers above would need texture mips and mesh LODs in parts, as well as languages. But
keeping a texture's mips in different places on the disc would add seeks, the very thing that
makes a disc stutter. So:

- **Every frame in the index is tagged with its part and tier,** and a texture's chunk is
  stored as a frame per tier: top mip, second, third, the rest. This extends the two frames of
  [SIZES.md](SIZES.md).
- **The disc's order and the install's are independent.** The disc is laid out for reading in
  sequence. The copy reads the frames the player chose and writes one file per part, so adding
  or removing a tier later is a matter of whole files.
- **To measure first:** what splitting chunks into more frames costs. `SIZES.md` expects
  little from two frames, and more frames compress worse. Extend `nfsh sizes-trial` before
  building. The trial also gives the second and third mips' real sizes in place of the
  estimates above.

### Deleting the chunks nothing names

- **Before the first disc is burned,** because a BD-R can't be changed afterwards.
- **What would count as proof:** the search for their ids is done; then a trace of the
  original's file reads, mapped to chunks, while the owner plays. A read proves a chunk is used
  and it stays. No read over one session can't prove the opposite, so this needs a long session
  covering the game's parts, and is then still strong evidence, not certainty. What remains is
  covered by the install, or by Steam downloading it again: a mistake costs a re-import and a
  new disc, not the data.
- **Until then** the next store leaves them out, and the original install stays.

## 2026-11-07: A frame per tier, measured (decided by Claude, pending review)

The trial "One disc, stripping down" asked for is in [SIZES.md](SIZES.md) ("A frame per
tier"): splitting a texture's chunk costs +0.65%, so the store does it.

- **A texture always keeps its smallest mip.** Its last frame is never in a tier that can be
  cut, so a texture of few mips has empty tiers before it. Why: otherwise cutting the top mip
  would remove every one-mip texture altogether.
- **The bare minimum is nearer 4 GiB than 3.** The top mip saves about 6.9 GiB, not 8.16, and
  the rest of that table's rows follow: one language 18.4 GiB, then without the top mip 11.5,
  second 9.6, third 9.1, meshes' LOD 0 and 1 6.3, cutscene video 4.8, voices 4.2, music 3.8.
  The gathered block fields still come off that.

## 2026-11-07: The smaller store, as built (decided by Claude, pending review)

nfsh 0.26.0 builds the store "One disc, stripping down" describes: 23.08 GiB, under a BD-25's
23.28 GiB ([SIZES.md](SIZES.md), "The store as built"). Choices made while building it:

- **Which part an entry belongs to.** A localized wave goes in its folder's language, and one
  in a folder naming no language in English. A sentence group whose waves are all one
  language goes in that language. A wave that any other base partition imports goes in the
  base, because the base must find everything it refers to. A wave's res of the same name
  follows the wave. Content that different parts share is stored once, in the base. Why: the
  base plus any one language must be complete, and these rules are what make `nfsh verify`'s
  part check pass with every language kept apart.
- **24 references from the base to a language are allowed.** They all come from the
  per-language voice-over loaders (`Audio/VO/LoadVoiceOver_XX`), which the game uses only
  with their language. Moving them into their language would change nothing the player sees,
  so they stay in the base, and `nfsh verify` reports them without failing.
- **A bundle's copy of a chunk's end is read from the whole chunk** wherever the whole chunk
  ends with exactly those bytes (66,474 of them, 1.05 GiB), as SIZES.md proposed. The small
  mips sit in the chunk's last frame, so reading them doesn't decode the top mip.
- **The chunks nothing names are left out of the store,** as "Deleting the chunks nothing
  names" says for the next store. The install stays, so they can come back with a re-import.
- **Releases before 0.26.0 can't read the new store,** whose index is version 4. 0.26.0 still
  reads the old one. `bench/history.sh` keeps the views old releases already drew; a view
  added later is "not drawn" by them.

## 2026-11-09: The copy step, `nfsh install` (decided by Claude, pending review)

The copy "One disc, stripping down" asks for: `nfsh install STORE DEST` copies the
frames a player keeps into one file per part and tier ([FORMATS.md](FORMATS.md), "nfsh's
installs"). Every command reads an install as it does a store. Choices made while
building it:

- **The install keeps the store's index unchanged, plus a placement.** Its locations still
  name the store's packs; `install.nfsh` says where each frame went, or that it was left
  out. Why: no second index format to keep in step, and an install's index is the
  store's byte for byte, so nothing about entries can differ between them.
- **One file per part and tier, not split at 1 GiB.** Offsets in the placement are 64-bit.
  Why: adding or removing a tier is then adding or removing whole files, as decided, and
  the files only go to the player's own drive.
- **A mesh keeps its last LOD**, as a texture keeps its smallest mip. The store tags a mesh
  chunk with its best LOD, so a mesh with one LOD would lose it to a LOD 0 cut; the install
  reads every mesh set again and never cuts a chunk that is some mesh's last LOD. Why: a
  cut must make things coarser, never make them vanish. Re-importing to tag them right
  would take 106 minutes for the same result.
- **What a cut leaves is drawn in its place.** A texture without its top mips is read as
  the smaller texture its other mips make; a mesh without its first LODs draws the first it
  has at their distances too. A LOD the store can't read for another reason (inline
  geometry) still fails as before, so a store draws exactly what it did.
- **`--bare-minimum` cuts the top three mips and the meshes' LOD 0 and 1**, the data rows
  of the settings table that are tiers today. Cutscene video, voices and music are not
  tiers yet, so they can't be cut; they stay in the bare minimum's size below.
- **An install is copied from a store only, not from another install.** Why: the store is
  what the disc will hold; an install missing frames can't give them to another.

Measured ([SIZES.md](SIZES.md), "Installs"): base plus English is 20.46 GiB with every
tier and draws the history views exactly as the store does; at the bare minimum it is
8.49 GiB, softer and coarser, with nothing drawn grey.

## 2026-11-10: Cutscene video, voices and music as install tiers (decided by Claude, pending review)

The rest of the settings table in "One disc, stripping down" that removes data: `nfsh
install` can cut `video`, `voices` and `music`, and `--bare-minimum` cuts all three. They
are tiers the install decides from the assets' names and types, as it decides which mesh
chunks are a last LOD; the store doesn't tag them, so no re-import. Choices made:

- **Cutscene video is the movies under `cinematics/`** (`MovieTexture2Asset`, 18 of them).
  The UI's movies (`ui/movies/`, `ui/revealvideos/`: the intro, the map reveals, a banner,
  0.26 GiB) stay. Why: the setting is named for cutscenes, and a menu that shows nothing
  where a video was is a visible hole the cut wasn't meant to make.
- **Voices are the spoken lines and the cinematics' audio:** `LocalizedWaveAsset` under
  `audio/vo/` (in the language's part) and under `audio/cinematics/` (in the base, every
  language in one asset). The crowds' localized walla and the cinematics' other sounds
  (`NewWaveAsset`) stay. A movie's audio is inside its WebM, so it goes with the video, not
  with the voices.
- **Music is the waves under `audio/music/`** (`NewWaveAsset`).
- **A chunk is cut only if nothing else needs it:** every ebx naming it must be one tier's
  media, and no other entry (another chunk, an ebx, a res) may be stored in its frames.
  Why: a cut must never take something a non-media asset uses. Which chunks an ebx names is
  found by scanning its bytes for chunk ids, as the import does; res are not scanned, but no
  res's location may overlap a cut frame.
- **The cut tiers go in their part's file of that tier** (`base.video.nfsh`,
  `en.voices.nfsh`, `base.music.nfsh`), like the mip and LOD tiers.
- **Nothing in nfsh plays sound or video yet**, so "skipping what is absent" is today
  `nfsh verify` counting the cut entries apart. When playback comes, a missing video is
  skipped and a missing line plays nothing, with subtitles carrying it.

## 2026-11-10: The cinematics' lines by language

A cinematic's dialogue wave holds 8 chunks, one per language, in the base; an English
install kept all 8 (1.15 GiB, [SIZES.md](SIZES.md), "Against the estimate"). How each
chunk's language is known is in [FORMATS.md](FORMATS.md), "Cinematic dialogue": the
`Win32/loc/<language>` table lists its own language's chunk, and the owner's install has
only `loc/en`.

- **Each chunk goes in its language's part when a `loc` table names it; the other
  languages' chunks go in one part, `others`** (the owner's choice, over waiting until each
  chunk is named). An install keeps `others` with any language the store has no `loc` table
  for, so an English install leaves out 7 of the 8 and a German one keeps all 8. Why: the
  tables name English for certain and no other language, and an English install is the one
  the owner plays. Naming the other 7 would take a decoded listening of each of the 490
  chunks; nfsh doesn't decode EALayer3.
- **The proof that the 8 are 8 languages is outside the repo:** four assets' 32 chunks
  decoded with vgmstream and named with offline speech recognition (faster-whisper), 8
  languages in each, the English always the one `loc/en` lists. Neither tool is part of
  nfsh or its checks.
- **The rule is the tables', not English's:** an install with more `loc` tables would put
  those languages' chunks in their own parts on import, and `others` would hold only the
  rest.

## 2026-11-11: Gathered block fields in the store (decided by Claude, pending review)

The largest saving left without loss in [SIZES.md](SIZES.md) ("The sample of lossless
recompression"), built in nfsh 0.30.0.

- **Which formats:** BC1, BC2, BC3 and BC5. BC4 gained 1.8% in the trial on 0.4 MiB, and
  BC6H and BC7 have no fixed fields, so they stay as they are.
- **Gathered within each frame, not across the chunk.** A tier cut from an install takes its
  frame with it, so every frame has to read back alone.
- **Each gathered frame says so itself,** in a 9-byte zstd skippable frame before it, not in
  the index's frame table. Why: every reader (a store, an install, a copy) decodes from the
  frame's bytes alone, with no table to look up, and an install copies the marker with the
  frame. It costs 9 bytes a frame.
- **The index is version 5, its layout unchanged,** so a release before 0.30.0 refuses the
  store instead of reading gathered blocks as they are. 0.30.0 still reads version 4.
- **Measured:** the store is 22.50 GiB, 0.58 GiB less than 0.29.0's 23.08, all of it in the
  textures' tiers; base plus English with every tier is 18.89 GiB ([SIZES.md](SIZES.md),
  "Installs"). The import took about 130 minutes.

## 2026-11-11: The baseline, nfsh's half first (chosen by the owner)

The original Heat has never run on this PC: the Steam version needs the EA app and an EA
sign-in, and its first start opens on the prologue, not free roam. It has no free camera or
console.

- **nfsh's half ships first:** a camera path played by `nfsh view --path`, its frame times
  and the time to the first frame, in [BASELINE.md](BASELINE.md). The original's half
  waits until the owner has installed the EA app and played to free roam.
- **The original's camera is read from its memory, never written.** A small tool reads the
  camera's position and angles while the owner drives or uses photo mode and writes the
  path; nfsh plays it. Only our description of where the camera sits goes in the repo.
  Why: an exact path gives a frame-time and screenshot comparison on the same views, which
  standing at spots by hand would not.
- **A path is text, `T X Y Z YAW PITCH` a key, interpolated linearly, angles as written**
  (decided by Claude, pending review). Why: the format `--camera` already takes, readable
  and diffable; a recorded path has a key per frame, so curves between keys add nothing.
- **1% low is the mean of the slowest 1% of frames,** as swjkja reports it (decided by
  Claude, pending review).
- **Headless mode draws a frame every 1/60 s of path time, one at a time** (decided by
  Claude, pending review). Why: every run draws the same 2,400 frames, and no window
  takes over the owner's screen; the window mode is the one compared with the original.
- **The first frame is the load, not part of the path's times.** It builds the
  pipelines and is far slower than any after it.

## 2026-11-12: The original measured, driven by Claude (the owner's choice)

Heat now runs on this PC (Steam, through the EA app). The owner asked Claude to drive it:
no computer-use tools were in the session, so Claude drove it from WSL with PowerShell,
taking screenshots and sending keys and mouse input, the owner's PC not in use meanwhile.

- **Solo, Low, windowed 1280x720** (the owner's choice). A first Enter in the lobby
  started Play Online by mistake; Claude quit to the lobby before reading any memory.
- **Not the speedway path, noted as such** (the owner's fallback): at 9 FPS and driving
  blind, the car stayed by the garage east of the raceway. The recorded drive is
  `bench/paths/garage-drive.path`.
- **The camera reader looks down the matrix's -z** (decided by Claude, pending review).
  Why: measured in the game (BASELINE.md, "How the original's camera is read"); the
  reader as first written had the camera looking backwards.
- **A recorded key more than 100 m from the last is skipped** (decided by Claude, pending
  review). Why: a copy of the camera read as cleared for one poll, which the recorder
  took for the first move. A real camera never moves that far between 1 ms polls.
- **Load is timed from Play Solo to the garage's menu** (decided by Claude, pending
  review). Why: it is the game's own load into Palm City, the garage is in it, and a
  pixel of the menu tells exactly when it is up; the title screen and lobby before it
  are menus, not the world.


## 2026-11-13: Cold loads read in the packs' order, in rounds

Zone 494's cold read stage was 9,889 small reads in the order the readers asked for
them; on the owner's USB hard disk each costs a seek (BASELINE.md, "Seeks, not reads").
Sorted, the same bytes read in under a third of the time, but sorting needs the list
before reading.

- **Prefetch in rounds** (the owner's choice, over a list recorded from the last load of
  a zone). Each step collects what it needs and reads that batch in the packs' order
  into the reader's own memory. Why: fast on the first cold load too, and nothing to
  write next to a store that may be on a read-only disc.
- **The textures in the next PR** (the owner's choice): this one does the read stage
  and the measurements.
- **Only the meshes' rounds in this PR** (decided by Claude, pending review). Why: they
  were 13.4 s of the 21 s; the zone's and the roads' walks follow blueprints, so their
  rounds mean walking again each time a blueprint is found, which costs warm loads
  time; they are 4.7 s cold and come after the textures.
- **Neighbours closer than 64 KiB are read in one go** (decided by Claude, pending
  review). Why: 4 KiB to 1 MiB gaps all read the meshes in about the same time; 64 KiB
  makes about half as many reads as 4 KiB, which matters more where a seek costs more
  (a disc), for 1.3 times the bytes.
- **An install's files are read as asked** (decided by Claude, pending review). Why: an
  install is copied to the local drive to be played from; a store is what sits on the
  USB disk or a disc. Its pieces can be sorted the same way when a disc needs it.
- **`NFSH_READ_TRACE` and `nfsh replay`** (decided by Claude, pending review): every
  store read written to a file, and read again past Windows' file cache. Why: the only
  repeatable cold measurement without an administrator; the disc check (org rules)
  needs the same trace of a recorded path.

## 2026-11-13: The textures read in the packs' order, on a second thread

0.35.0's rounds left zone 494's texture stage reading 1,800 pieces in the renderer's
order: 17 to 20 s cold, against 9.2 s for the same bytes sorted (BASELINE.md, "The
textures in the packs' order").

- **Upload the scene's textures in the order of their chunks in the packs, but number
  them in the scene's** (decided by Claude, pending review). Why: the read-ahead then
  goes through the packs once, front to back; numbered as before, the draws keep their
  order, and the picture is byte for byte the same (draws that tie in depth showed it
  when they were numbered in upload order).
- **Read the chunks on a second thread while the first decodes and uploads** (decided
  by Claude, pending review). Why: sorted reads made before each batch is used saved
  nothing in a real cold load, because reading and uploading took turns; overlapped,
  the stage went from 19 to 20 s to 11 s.
- **64 MiB batches, each chunk dropped once used** (decided by Claude, pending review).
  Why: holding the zone's 609 MiB of chunks at once was the risk the handoff named; one
  batch read, one waiting and one in use cost 62 MiB of peak working set, and gave the
  same 570 reads as sorting all of them at once.

## 2026-11-15: The textures decoded on threads

Warm, zone 494's texture stage was 4.3 to 4.5 s, 3.0 to 3.2 s of it decoding on the
thread that uploads (BASELINE.md, "The textures decoded on threads").

- **Decode each batch read ahead on all but one of the processor's threads, and hand
  it over whole** (decided by Claude, pending review). Why: decoding is independent per
  chunk, and the uploading thread keeps one core; whole batches keep the read-ahead's
  bookkeeping as it was. The upload order is unchanged, so the picture is byte for byte
  the same; warm, the stage went to 2.2 to 2.3 s, and cold it is still the disk's time.
- **The largest chunk left goes next** (decided by Claude, pending review). Why: a
  zone's chunks range from a few KiB to 16 MiB; taken in order, one thread could be
  left decoding a large one while the others wait.

## 2026-11-15: The store's index decoded on every core

Opening the store decoded its 0.16 GiB index on the main thread, 0.38 to 0.51 s on
Windows, before anything else started (BASELINE.md, "The store's index decoded on every
core").

- **Step over the index once without allocating, then decode the bundles on every core**
  (decided by Claude, pending review). Why: the bundles are nearly all of the work (a
  string per name) and independent once each one's start is known; the step costs
  0.03 s, and the index's format, and so every store and install, stays as it is. An
  offset table in the index would save the step but needs a new version and a reindex.
- **Accept about 6 MiB more peak working set** (decided by Claude, pending review).
  Why: 0.3% of the peak, against 0.2 s warm and 0.3 s cold at the start of every load.

## 2026-11-15: The progress page rehauled

The owner asked for more images, videos and data on the progress page, and chose:

- **Fly-throughs rendered by nfsh** rather than timelapses of the existing renders:
  `nfsh view --path --headless --frames DIR` writes 30 frames a second, which
  `bench/media.sh` encodes to H.264 with imageio-ffmpeg's static ffmpeg ($0, no install).
  Why: something moving through the world shows the engine; the frames cost one viewer
  option.
- **A gallery drawn by the newest release only**, not new history views. Why: a new
  history view would mean rebuilding some 40 releases, and those before 0.26.0 can't read
  the store anyway.
- **All the data:** load time and peak memory by release, nfsh against Heat, and the
  sizes from the install to the discs.

And, decided by Claude, pending review:

- **The measurements live in `bench/results.tsv`, copied from BASELINE.md and SIZES.md**,
  one value a line with its section. Why: those docs' tables differ from section to
  section, so parsing them would break with the next one; a line per value is easy to
  add with each measurement.
- **The frame time set against Heat's is nfsh's in a window** (6.76 ms, 0.33.0), not a
  later headless one. Why: Heat's was taken in a window; BASELINE.md compares them so.
- **The Rust lines and tests are two charts**, no longer one chart with two scales. Why: a
  second scale invites reading the crossing of the lines as meaning something.
- **The videos are H.264 MP4 at CRF 28**, about 15 MB for the 40 s speedway film. Why:
  every browser plays them; at CRF 22 that film was 47 MB, and CRF 28 looked the same
  side by side on the asphalt (the finest detail drawn).

## 2026-11-15: The sky (decided by Claude, pending review)

The viewer cleared to black above the horizon. The owner chose drawing the sky as the
next thing while timing runs wait on the PC's idle queue.

- **The sky is Heat's own panorama, gradient and mask, not a simulated atmosphere.**
  Why: both times' `SkyComponentData` name a photographed 4096×1024 HDR panorama
  (`docs/FORMATS.md`, "Sky"), which is what the game shows; the atmosphere's
  coefficients are there too, but drawing it would be a second, guessed sky.
- **The textures' values times `LuminanceScale` are luminance in cd/m², exposed like
  the rest.** Why: midday's panorama then gives a 4,300 cd/m² zenith and 42,000 lux from
  the sky, a clear afternoon's, next to a photograph its name says was taken at 133,000
  lux; no scale is tuned by eye. This settles the 2026-10-31 entry's "not in known
  units" for the sky drawn; the light it casts on surfaces still follows `SkyColor` (the
  2026-11-02 entry) and could come from the panorama later.
- **`PanoramicRotation` is in turns, the bearing of the panorama's left edge, and u
  grows with the bearing** (from +z towards +x, as the sun's). Why: read so, midday's
  glow lands 5° from the sun. Which way u grows is not shown by that: a mirrored sky
  would match as well. The screenshot comparison with the original settles it.
- **`PanoramicUVMin/Max` map the dome to the texture:** v runs from `MinY` at the zenith
  to `MaxY` at the horizon, so -0.02 lifts the panorama's top 2% past the zenith
  (clamped). Why: the plainest reading of a UV range; the other (stretching the horizon
  1.8° below it) is within the same check.
- **The gradient fills below the horizon, and above it where the mask is dark** (both
  times' masks are nearly white, so the panorama shows). **The sun's disc** is `SunSize`
  radians in radius, `SunScale` cd/m² times the sun's colour, and at least one pixel wide
  so it doesn't flicker; the moon's (50 cd/m², straight overhead) is drawn too.
- **Drawn after the zone, one triangle at infinite depth, where the depth is still
  cleared**: nothing is drawn under it twice. Its textures (5.6 MiB a time of day, nearly
  all the panorama) are read ahead after the zone's, through the zone's texture loader,
  and uploaded after the zone; a viewer that can't switch times loads only its own.
  Loading them through a loader of their own first cost 0.28 s a load on the owner's PC:
  making one indexes every texture's res and chunk again.
- **`--no-sky` turns it off** (black, nothing loaded), the first rendering feature to
  ship with its off switch (2026-11-07).
- **Left for later:** distant geometry's haze still fades to the colour of the sky's
  light (`SkyColor` with the sun), not the panorama's horizon behind it; the clouds don't
  move (`FlowPeriod`); the lens flares and sun glare are not drawn.

## 2026-11-15: The textures decoded into the staging memory (decided by Claude, pending review)

A probe (BASELINE.md, "What limits decoding the textures") showed decoding into memory
that is already there runs at 345 to 822 MiB/s on 1 to 3 threads against 266 to 554
MiB/s into a new buffer per chunk, and that the uploader's staging memory (`CpuToGpu`,
write-combined on the owner's integrated GPU) decodes about 8 times slower, while memory
the processor caches (`GpuToCpu`, `HOST_CACHED`) decodes as fast as its own.

- **The chunks are decoded straight into a ring of cached, GPU-visible memory, and copied
  to their images from there**, not decoded into a buffer of their own and copied again
  into a staging half. Why: it saves the new buffers' page faults and the upload
  thread's copy of every byte (0.8 s of uploading down to 0.4 s in rough loads).
- **No ring where the device has no cached host-visible memory**: the chunks then go
  through the halves as before. Why: decoding into write-combined memory is the 8 times
  slower case.
- **Slots are handed out in the order the chunks are used**, by the thread that hands a
  batch to the decoders, so the ring is given back about as it fills; a slot is given
  back when its copy's submit is done (or at once when it is copied elsewhere).
- **A full ring never makes anything wait: that chunk goes into memory of its own**, as
  before. Why: the upload thread can be waiting for the very batch a decoder would wait
  on, and a deadlock would hang the load; the load prints how many bytes went each way.
- **The ring is 128 MiB** (2026-11-17, decided by Claude, pending review). The first
  guess was 256 MiB, about the three decoded batches the load holds at once; measured
  (BASELINE.md, "Decoding into the staging memory"), 64, 128 and 256 MiB all load
  warm about 0.2 to 0.3 s faster and cold the same, but cost +75, +106 and +192 MiB at
  the peak. 128 MiB has the clearest warm win (every load faster than its pair, 3.56 s
  against 3.88 s) for 106 MiB; 64 MiB's loads overlap the main's. About 60% of the
  decoded bytes still go through the ring; the rest go into memory of their own.
- **The ground's detail layers are uploaded before the scene's textures**, not after.
  Why: their chunks are read first, so they would hold the start of the ring until the
  end; the images keep their numbers, and the picture is byte for byte the same.

## 2026-11-16: The normal without a frame (decided by Claude, pending review)

1,646 sections store their normal as element 0x06, four halves, and no tangent frame;
nfsh lit them with the triangle's normal.

- **0x06 in four halves is a normal and lights its section**, as the frame's normal
  does. Why: every one is unit length with its fourth half 1, and 97% agree with their
  triangles (docs/FORMATS.md, "Meshes"); a section with a frame takes the frame's.
- **No tangent, so no normal map**: the tangent is left 0, which the shader already
  reads as none. A normal far from unit length (never seen) takes the triangle's.
- **No off switch**: it is how the meshes' own normals are read (2026-11-01), not a new
  feature.
- **What it changes is small**: the cables are flat ribbons whose normal is their face's,
  so they look the same; the trunks, cloth and leaves among the rest are shaded smoothly.
- **Found on the way:** 251 of the sections are vegetation's shadow casters
  (`shaders/shadowmeshalpha`), which nfsh draws as if they were seen. Leaving them out
  is the next task.

## 2026-11-16: Shadow casters left out (decided by Claude, pending review)

251 sections (vegetation, material shader `shaders/shadowmeshalpha`) only cast the
tree's shadow, and nfsh, which draws no shadows, drew them as if they were seen.

- **Left out by their shader's name**, before they are decoded: not drawn, not
  uploaded. Why: it is the only shader in the city whose name has "shadow" in it, and
  every one of its sections is unnamed, the same in every LOD (docs/FORMATS.md,
  "Meshes"). When nfsh draws shadows, these are what should cast them.
- **No off switch**: leaving out geometry that is never seen is a fix, not a feature.
- **The unnamed positions-only sections stay**: 16,723 of them, and their materials are
  ordinary surfaces' (buildings, `generic`, vista), so the shader can't tell them apart;
  whether they are shadow geometry is still open.

## 2026-11-16: `nfsh level STORE X,Z` keeps the zones' extents

Finding the zones that hold a point read all 205 zones on every call (17 s warm, 43 s
cold). Decided by Claude, pending review.

- **Kept in `zone-extents.nfsh` in the store's folder**, a text file of one line per zone.
  Why `.nfsh`: writing a new store into a folder clears only files with that ending and
  refuses others, so the cache goes with the store it belongs to.
- **Keyed on the index's size and modification time and each pack's size**: a re-imported
  store misses the key and is read again. A cache that is missing, from another store, cut
  off, or has a line that doesn't read is ignored and rebuilt; a folder that can't be
  written to just goes without. It is written aside and renamed, so no reader sees half
  of it. Nothing about it can fail the command.
- **No release**: the command's output is the same.
- Measured on the owner's store (D:, USB; one run, not the timing queue): first call 64 s,
  repeat 1.2 s, same output; a damaged file is rebuilt.

## 2026-11-16: Zones outward

The art zones' streamer (`ZoneStreamerEntityData` in `levels/mainlevel/worldart`, its
`SubLevelPath` `levels/mainlevel/worldart_ZS_`) lists each of its 232 zones' neighbours
(docs/FORMATS.md, "The zones' neighbours"): a hexagonal grid, six around most zones.

- **"Around" is the game's own neighbour lists, by rings** (a ring is every zone bordering
  the one before), not distance from the zone's middle (decided by Claude, pending
  review). Why: the zones' places are known only by walking all
  of them (50 s over the store) or by guessing a grid from their numbers, which fits
  badly (the zones are staggered and their extents ragged); the lists are one small
  partition and are what Heat itself streams by.
- **One ring by default, `--rings N` for more, 0 for the zone alone** (chosen by the
  owner). Zone 494 and one ring are 7 zones; two rings are 19. Why: a single zone was the
  first step's scope, not the viewer's; the 0 keeps the comparisons.
- **The baseline and the history views keep the zone alone** (`bench/baseline.sh`'s
  `RINGS`, default 0; `bench/history.sh` passes `--rings 0` to builds that know it), so
  their numbers stay comparable across releases. The gallery and the fly-throughs
  (`bench/media.sh`) show the default (decided by Claude, pending review).
- **The zones are merged into one scene, as the roads already were**: one walk each,
  their placements added to the named zone's (each mesh listed once), then the roads and
  the ground under all of them, the ground over the box that holds them. Why: the scene,
  culling and LODs already handle a zone of any size; streaming zones in and out as the
  camera moves is a later step (decided by Claude, pending review).
- **A zone around the named one that fails to walk is left out and printed**; only the
  named zone must load. A zone the streamer doesn't list (a drivable-surface zone named
  on the command line) or a streamer that can't be read draws the zone alone.
- Measured once while building (not a timing; on the owner's PC in use, store partly in
  the file cache): zone 494 with one ring is 12,742 placements of 1,524 meshes, 35 million
  triangles in 14,955 draws, 1,606 textures (1,685 MiB uploaded), 46 s to the screenshot.
  The load and frame times are measured on an idle PC (nightq).
- **Measured** (docs/BASELINE.md, "The zones around one"): one ring is 1.5 times the warm
  load (19.6 to 29.5 s), 1.8 times cold, twice the peak (2.0 to 4.4 GiB), and the path's
  1% low falls from 60 to 28 FPS on the integrated GPU. Decided by Claude, pending
  review: the baseline stays at 0 rings (as above) and the viewer's default one ring
  stays as the owner chose; streaming zones by the camera is the way to take the cost off.

## 2026-11-17

- **`D:\nfsh-store-0.4.0` (28 GiB, the old v3 store) is kept, by the owner's choice
  (2026-11-09).** Don't delete it when cleaning up `D:`; `nfsh-store` is the current one.
  The bench procedure now lives in CLAUDE.md ("Measuring") and `bench/baseline.sh`.
  Later: the owner had it deleted on 2026-12-11 as unused; `vol_003` now holds only the
  current store's copy and the Steam install (2026-12-14, "Old media pruned").

## 2026-11-17: SHA-1s checked (decided by Claude, pending review)

- **Heat's SHA-1s are of an entry's stored bytes, as its archive holds them**, not of what
  they decompress to: 45 of 45 decompressed entries didn't match, 30 of 30 stored ones did
  (ebx, res and chunks, both layers). **A bundle's copy of a chunk's end lists the whole
  chunk's SHA-1**, of the stored bytes of the copy a `.toc` lists (206 of 206 sampled;
  a first full verify that held tails to their own bytes failed 62,000 of them), so it is
  checked against the whole chunk; a whole chunk no bundle names in part has none to
  check.
- **`nfsh verify` checks them for an install, and `nfsh import` on its first read of each
  entry, failing on a mismatch** (decided by Claude, pending review). Why: the import's
  byte-for-byte check only proves the copy matches the install; a damaged install would be
  copied faithfully, and the install may be deleted afterwards. A store isn't checked
  against them: its frames are recompressed and carry zstd's own checksums.
- **Overlapping archive entries need nothing more**: every overlap in the install
  (186 pairs, 76 MB) is a bundle's copy of a chunk's end inside the whole chunk, ending
  where it ends, which the store already reads from the whole chunk (0.26.0, `plan.rs`).

## 2026-11-16: The ground walked as its chunks come (decided by Claude, pending review)

Cold, the ground's walk (0.2 to 0.3 s) followed the last of its tiles' reads (1.2 to
1.3 s). The tiles' chunks lie in the packs in no order the walk could follow: walked
depth first, the first tenth of the walk already needs chunks from the end of the
packs' order, so handing them over in that order to the same walk would hide nothing.

- **Each leaf is drawn once its own chunk and its ancestors' have come**, into a piece
  of its own; the pieces are joined in the tree's order at the end. Why: the leaves'
  squares and their texels in the ground's map don't overlap, so the ground (positions,
  indices, map, the failed tiles' list) is the same whatever order the chunks came in,
  and the picture is byte for byte the same. Drawing straight into one mesh would number
  the vertices by arrival.
- **Read on one thread in the packs' order, decompressed and walked on another.** Why:
  the reads are the same 169 merged reads as before, and the disk never waits for the
  walk; parsing a chunk is cheap (3 ms for 142), drawing is the walk's cost.
- **Leaves wait for the detail layers**, which weight their vertices; those are usually
  done first (1.0 s against the tiles' 1.2 s after the meshes' reads).
- **No switch**: the same ground, sooner; `ground()` itself is the walk fed in order.
- **Measured** (docs/BASELINE.md, "The ground walked as its chunks come"): cold, waiting
  for the ground falls from 0.95 to 0.7 s and the load from 21.6 to 21.1 s; warm is the
  same (3.68 against 3.67 s).

## 2026-11-18: The ground's seams closed (decided by Claude, pending review)

Where a leaf meets one drawn coarser (a 512 m tile next to 256 m ones at the 2 m
spacing, or a leaf drawn from an ancestor's heights), the finer side's vertices between
the coarser side's left the coarser side's straight lines, by up to 2.9 m (docs/FORMATS.md,
"Where detail changes"). This supersedes 2026-11-01's "stitching waits".

- **Every vertex on a leaf's side takes the height the ground is drawn at there on the
  side of the leaf that ranks first**: the coarsest-drawn, then the first in the tree's
  order. So a finer side lies on its coarser neighbour's lines (a vertex between two of
  the neighbour's takes the line between them), and two vertices in one place agree.
  Why: it closes every crack without new triangles or a skirt, and moves only what was
  off the line; the coarser side never moves, so the hills keep their drawn shape.
- **Done once every leaf is drawn** (`close_seams`, in `GroundWalk::finish`), from the
  drawn vertices, not the heights. Why: the leaves are drawn as their chunks come, in
  any order, and a neighbour's side may not be drawn yet; the pass works in rank
  order, so each leaf reads its neighbours' sides already closed.
- **Normals stay as they were drawn** from each leaf's own heights: the vertices move
  at most a few metres on a slope, and lighting a moved vertex by its own tile's slope
  shows no seam in the shading.
- **The finer chunks' heights are not drawn**: drawing every leaf at its finest would
  also close the cracks (the data are made for it), but is new drawn data; that is the
  owner's call.

## 2026-11-18: what the layer textures' channels go into (decided by Claude, pending review)

- **Read from the programs, not the pixels**: a channel's use is the layer targets its
  value reaches (`dxbc::output_sources`), across every shader with the layer. Why: the
  programs say what a channel *is for*; the pixels of BC1 and BC7 maps say only what
  it holds, and the blue and alpha no program reads don't matter for drawing.
- **Both arms of a branch**, for `output_sources` only: each layer is drawn in an `if`
  on its weight, with zeros in the `else`, so the last write alone missed every
  program's first layer. The scale and overlay finders keep the last write, so the
  scales and far details already pinned do not move.
- **A channel reaching the coverage is a weight, and only that**: it reaches every
  target, so its other uses can't be told apart.

## 2026-11-18: road decals cover by their blue and alpha (decided by Claude, pending review)

- **Off, the alpha whole; on, `alphaSelector.xy` on the blue and alpha times
  `Opacity`**, chosen in `scene::look` from the material's `BoolParameters`, so the
  shader only weighs two channels. Why: that is what all 29 colour programs do
  (FORMATS, "A decal's programs"); the default selector is the shader's, (1, 0), the
  blue, not the alpha nfsh assumed.
- **The vertex term stays the vertex colour's red, applied always**, though the
  programs apply (1 − the vertex's first input)^`vertexColorSharpener` only with
  `VertexColorOpacity`. Why: which vertex input that is isn't settled (the vertex
  program would tell), and guessing could hide decals that show today.
- **Measured on the speedway's views**: only the road lines' edges change (0.5–0.8% of
  pixels, all darker: the lines narrow to their alpha's stripes). The pale strips
  where cracks lie keep their luminance (median 153 before and after in `track-low`),
  so their paleness is the asphalt's, not decal coverage.


## 2026-11-18: The near road and its bake agree (decided by Claude, pending review)

Follows "The road textures' greys are linear" (2026-11-06), which left the near road
10 to 15% under the far road's bake.

- **No change to the asphalt**: there is no gap left to close. Measured on the same
  pixels drawn both ways (a throwaway build forcing every placement to its LOD 1, not
  kept), in the views `track-low`, `speedway` and `asphalt`, on road pixels only (told
  by which program drew them): the albedo before light is 0.197 near against 0.202
  baked, 0.172 against 0.172, 0.186 against 0.188; lit and tonemapped, 0.302 against
  0.305, 0.289 against 0.288, 0.301 against 0.299 (mean linear luminance). Within 2%
  everywhere.
- **Why the earlier numbers differed**: they compared the near oval with the far
  infield circuit, other roads with other tints (`Tarmac_Tint_FG` 0.27 to 0.68 across
  the speedway's 88 asphalt sections); in the `speedway` view these are 0.162 and
  0.212 before light. The dark band ahead in `track-low` is likewise a darker road
  piece drawn near, not a LOD seam.
- **Checked against the programs**, a `rd_drv_blendwithterrain` program with a colour
  output, step by step: the layers' greys times their tints blended by the damaged
  height times the mask's red, the five overlays, the occlusion factor (1 at the
  defaults), the tyre tint, the blend into the terrain's colour, the clamp to 0.04 to
  0.5, then the wet darkening; nfsh does each as the program does. The detail colours
  and tyre tint move the speedway's road little (0.159 after the layers, 0.162 after
  all). LOD 1's program (`rd_drv_basesurface_lod1`) writes its bake's colour as it
  stands when dry, as nfsh draws it.

## 2026-11-18: No lighter line where a road gives way to the ground (decided by Claude, pending review)

Follows "The near road and its bake agree" above. A faint lighter line had been noted
where a road mesh ends over the ground in zone 495; the plan was to tell which side it
sits on (the road's share fading to the ground's colour, the ground mesh under it, or
the shoulder atlas's sampling) with a throwaway build writing one term to a channel.

- **No change: main draws no such line**, so there is no term to tell apart. Measured
  on headless shots from main (0.66.0's build), midday:
  - `road-edge` (3739,82.5,2978,20,-60): luminance averaged across the edge along all
    720 rows (each row aligned on its first green pixel) is 0.58 on the asphalt up to
    the edge (within 1.5%), falls to the grass's 0.48 within 2 to 4 pixels, and stays
    there out to 20 pixels; no lighter step on either side. 0.59.0's history render of
    the view measures the same.
  - `pipe` (3815,90,3030,40,-20), the right edge: the grass is 0.44 from the first
    pixel out to 80 pixels (140 rows averaged); no band.
  - A fine high-pass (Gaussian 0.8 less 4 pixels) of both edges in `pipe` and a coarse
    one of `road-edge` show no line in the grass, where the road mesh's outer triangles
    end: there the road draws `ground_under` with the ground map's normal, and it
    matches the ground mesh beside it. The light band a coarse high-pass shows on the
    asphalt side is the filter's own overshoot at a step, absent in the plain profile.
  - The lighter strip beyond the painted edge line in `pipe` and `track-low` is the
    asphalt's own shoulder, inside the road's share (the shoulder atlas's blue), not
    where the mesh ends.
- **What would bring it back**: the road blends into nfsh's own ground (its map's colour
  and normal), where the game blends into its terrain virtual texture, squared (FORMATS
  "Asphalt", step 5). If the ground's drawing changes and the map does not follow, the
  road mesh's outer band would differ from the ground beside it; the `road-edge` profile
  above is the check.

## 2026-11-18: The shoulder's normal (decided by Claude, pending review)

Follows "Normal maps" (2026-11-01), which left `Shoulder_NH`'s red and green out.

- **Joined to the layers' normal as the program joins them**: read in two
  `rd_drv_blendwithterrain` programs with a colour output, one sampling the shoulder
  at the third coordinates times `Shoulder_Tiling`, one at (0, 0). Both add its red
  and green to the layers' (mixed by the clean layer's share) as stored, 0 to 1, with
  3 (1 − shoulder · layers) as the third component, make that unit length and only
  then unpack its x and y (FORMATS "Asphalt"). nfsh does the same in `shouldered`
  (zone.wgsl), only where the shader is `rd_drv_blendwithterrain`. Why: it is what the
  game draws; drawing the layers alone made their relief steeper than the game's.
- **Its consequences kept, not corrected**: flat maps tilt the normal slightly (−0.03
  on both axes once unpacked), and a layer's slope comes out about 0.6 as steep as it
  did. Why: they are the program's, on every road with this shader.
- **The third component stays nfsh's √(1 − x² − y²)**, where the program writes
  1 − xy. Why: the shared `bent` serves every normal map, and for the asphalt's slopes
  (x and y under about 0.2) the two tilt the normal within about a degree of each
  other (16.4° against 15.2° at 0.2 and −0.2).
- **Measured** on the `road-edge` history view (3739,82.5,2978,20,-60, headless,
  0.66.0's build against this one): 711k of the 922k pixels change, by 4 levels on
  average (of 255; 95% within 9), the road's mean 1 level darker and its fine relief
  7% softer (high-pass rms 13.8 → 12.8 over the road); the band along the edge, where
  the shoulder's own normal tilts, changes most (5.8 on average, 95% within 18, at
  most 70).

## 2026-11-19: Far vegetation (decided by Claude, pending review)

Follows "Normal maps" (2026-11-01), which left the other normal maps out.

- **`_NT` first, of the six left**: near zone 495, `_NT` is on 23 materials over 557
  placements, against `ParallaxNH` (18 materials, 61 placements: road decals beside a
  `Normal`), `Normal_Tiling` (tree trunks, 42), `Dirt_BG_Normal` (wet asphalt, 30),
  `backgroundNormal` (11) and `Normal02` (4). Why: the most placed, and the only one
  standing in place of a `Normal`, so the only one whose surfaces drew no relief.
- **Its colour too**: the same materials name `_CA` and nothing else, which nfsh read
  as no colour: every far tree and bush was a solid grey slab. Drawn as the program
  draws it (FORMATS "Far vegetation"): `_CA`'s colour, cut out by its alpha. Why: a
  normal map on a grey slab shows nothing; the colour is what changes the picture.
- **The dither at its middle**: the program cuts where alpha (0.76 + 0.24 noise) is
  under 0.585; nfsh cuts under 0.665, the noise taken as a half. Why: no noise
  texture or new binding for a threshold the textures barely test (no texel of the
  urban tree's alpha lies between 0.5 and 0.665).
- **Blue as stored and the mirror behind**, as the program: its normals point either
  side of the card (blue under a half on up to 46% of it), and seen from behind it
  mirrors them across the card, keeping their sideways part. In `vista` (zone.wgsl),
  reached from `fs_cutout` by the draw's look (`cut.y`), so no new pipeline. Why: a
  made-up blue would face every leaf towards the card's front, and turning the normal
  around (as every other draw is) would light the far side of a crown from the wrong
  side.
- **Left out**: `_NT`'s alpha (1 − a/4 into the G-buffer, not worked out),
  `TerrainNormalSoften` and `Color` (no material sets them; their defaults change
  nothing), and vista structures (`_CA` with `_NS`, still grey: their program unread).
- **Measured** on the gallery's six zone 495 views (headless, 0.67.0's renders against
  this build; a pixel changed when a channel moves more than 8): speedway-overview
  5.26%, track-wide 2.94%, grandstand 1.59%, track-low 0.71%, pipe 0.39%,
  barrels-night 0.07%, by 54 to 97 levels on average where they change (24 at night).
  The grey slabs on the skyline become trees; a few light specks show at the crowns'
  edges, where the filtered alpha passes the cut over a light colour.

## 2026-11-19: Shader presets (decided by Claude, pending review)

Follows "Far vegetation" (2026-11-19), whose next step was vista structures.

- **Shader presets before vista structures**: counting what nfsh still draws grey near
  zone 495 for lack of a colour it knows, vista structures
  (`vista_structures_alpha`, `_CA` with `_NS`) are 2 materials on 2 placements (the
  bridge's and the gate's far LODs), against the wood walls' (13 materials on four
  meshes, placed 105 times), whose `Shader` names a `SurfaceShaderPreset` (FORMATS "Shader presets").
  Why: the most placed, and not a program to read but a reference nfsh didn't follow.
- **Joined where materials are read** (`Meshes::materials`, each preset partition
  read once): the preset's shader, then the material's parameters over the preset's,
  a texture parameter set to null leaving the preset's; a preset naming a preset is
  followed up to four steps, and one that can't be read leaves the material as it
  was. Why: every user of a material (look, normal map, asphalt layers, tints) then
  sees the real shader and its textures without knowing presets exist. Null not
  overriding is what the walls need: the wood preset's `Normal` and `SMD` are null
  and the wall sets them; the wall's `Diffuse` is null and the preset sets it.
- **Left out**: `bldn_walls_macro_4xdiffusetint_dirt`'s per-quarter tints
  (`_TintColor_Q1`…`Q4`, `UseUVTint`; the plaster's fourth is red) and its dirt,
  which nfsh reads for no wall; the wall decals (`dcl_wall_dsmdn`), drawn opaque with
  their colour as nfsh draws that shader elsewhere, not blended.
- **Measured** (headless, 0.68.0's build against this one, a pixel changed when a
  channel moves more than 8): on the gallery's six zone 495 views, track-wide 0.01%
  and the rest under 0.01% (the walls are barely in them); on a view of the walls
  (3640,95,3075,140,-18), 0.30% (2,732 pixels), the walls' posts from grey (99, 102,
  111 on average) to wood (66, 57, 42). Vista structures and `ParallaxNH` are next.

## 2026-11-20: Parallax (decided by Claude, pending review)

Follows "Shader presets" (2026-11-19), which named vista structures and `ParallaxNH`
next.

- **`ParallaxNH` before vista structures**: 18 materials on 61 placements near zone
  495 (manholes, the grass of planters and plots), against vista structures' 2 on 2.
  Why: the most placed of what is left, and a program to read, as the handoff asked.
- **A move of the coordinates, not a second normal**: the programs (FORMATS
  "Parallax") step through `ParallaxNH`'s blue, a height, and sample the colour, the
  normal map and `SMD` where the steps end. Drawn so, step for step, as
  `Shading::Parallax`, in `fs_main` (no new pipeline). Why: what the programs do; a
  guessed offset (one sample, no steps) would slide the manholes' rims at a slant.
- **The height from the normal map nfsh binds**: in all 18, `ParallaxNH` is the same
  texture as `Normal`; a material where they differ (none seen) is drawn flat, as
  before. Why: no new texture binding for a case that isn't there.
- **The frame's v as nfsh's**: the programs take the direction of v increasing as
  tangent × normal, ignoring the bitangent's sign; nfsh takes it from the bitangent
  (`bent`), sign and mirroring included. Why: the same where the sign is positive,
  and right under mirrored placements, where the programs' own frame would move the
  coordinates across v the wrong way.
- **Guards the programs don't have**: no move where the eye is behind the surface or
  straight along its normal, and at most 64 steps (the materials ask for 8 to 32).
  Why: nfsh must not crash or hang on a material that asks for more.
- **Left out**: their blending (`alphaSelector` over the colour's alpha and `SMD`'s
  blue, times `Opacity`: drawn opaque as before), `Tiling` (set by none) and
  `Parallax` (0.009 on 4, named by no program's block).
- **Measured** (headless, 0.69.0's build against this one, a pixel changed when a
  channel moves more than 8): on the gallery's six zone 495 views, nothing (2
  pixels on track-wide; the manholes are too small in them); on close views of the
  manholes (`dcl_drv_manhole_07` from 3 m, 4179.1,81.6,2739.6,0,-28, and
  `…_03_dark`, 4019.9,81.6,2652.2,0,-28), 9.14% and 9.56%, by 27 and 26 levels on
  average where they change: the lids sink into their patches, the far rim's lip
  showing, and the patches' gravel takes its relief; low over `…_07` (5 m, pitch
  −13), 1.51%.

## 2026-12-03: The devbox

- **nfsh moves from the owner's Windows PC (WSL) to the devbox** (`thinkcentrem710q`,
  Arch Linux, Intel HD 630) and is built unattended there by `autopilot` until the finish
  line in `CLAUDE.md`. Why: the owner asked for an autopilot with no input from them; the
  devbox is always on, and its GPU is the project's integrated-GPU target.
- **The install and the store are copied to `~/nfsh-data`** from the owner's USB drive.
  Why: the internal SSD reads faster than the USB drive, and a session never finds the
  data gone when the drive is unplugged.
- **`local-ci` runs Linux only**: clippy and tests with the retail-data tests on the
  devbox's copies. Why: there is no Windows on the devbox; the Windows build stays in the
  code (`ash` and `winit` are portable) but isn't checked until a Windows machine is back.
  The two install tests that need the install's Oodle library (`oo2core_6_win64.dll`)
  skip off Windows, so importing an install isn't checked on the devbox either (the store
  on it is already imported; "Oodle on Linux" stays in the later tasks).
- **The owner's decisions are Claude's** while the autopilot runs (decided by the owner).

## 2026-12-03: The bench scripts on the devbox

- **`bench/baseline.sh`, `history.sh`, `media.sh` and `scripts/publish-progress.sh`
  build and run the Linux nfsh**, with `~/.nfsh` as their work folder and
  `~/nfsh-data/nfsh-store` as the default store; their outputs and the page are
  unchanged. baseline and media build into `~/.nfsh/target-bench` (pruned by
  `scripts/disk.sh` like `target/`), so a tag's worktree doesn't start a build from
  nothing. media.sh encodes with the system ffmpeg when there is one. Decided by Claude,
  pending review.
- **`MODE=window` refuses unless `NFSH_ALLOW_WINDOW=1`**, with no idle check: the
  Windows one read the last input through `user32`, and Wayland gives no portable
  equivalent. Why: a window on the owner's desktop needs their say (workspace rule), and
  the autopilot measures headless anyway. Decided by Claude, pending review.
- **The history views are rendered again from scratch on the devbox**: the renders made
  on the Windows PC stayed there. Every release since 0.10.0 is built once on Linux;
  one that no longer builds with today's toolchain is "build failed" and its views are
  left out of the page, as a release that couldn't read the store already was.
  Decided by Claude, pending review.

## 2026-12-04: Driving, the first step

- **`nfsh view --drive` drives a Nissan GT-R (2017)** (`car_nissan_gtr_2017`): its body
  mesh (`vehicles/player/<car>/<car>_mesh`) through the zone's own mesh and material
  path, and its handling from its tuning partitions (`vehicles/tuning/<car>/`):
  `ChassisConfig.Mass` and `WheelBase`, `AerodynamicsConfig.TopSpeed`,
  `SteeringConfig.MaxSteeringAngle`. Why: the first player car whose body, tuning and
  textures were all found in the store; one car keeps the first PR small. Decided by
  Claude, pending review.
- **`TopSpeed` is read as km/h** (230 for the GT-R). Heat's tuning mixes units (its
  torque curve peaks at 458, the GT-R's torque in lb-ft), and 230 mph would be beyond
  the real car; km/h is the slower, safer reading until the engine and gears give
  the speed. Decided by Claude, pending review.
- **Arcade kinematics first, no physics**: 7 m/s² at full throttle from rest, fading
  to none at the top speed; 12 m/s² braking, 1.5 m/s² coasting, reverse up to 8 m/s;
  steering about the rear axle (a bicycle with the car's wheelbase), the lock halved
  at 15 m/s and turned at 120°/s. These constants are ours, not the game's, until the
  torque curve, gears, tyres and brakes drive the car. Decided by Claude, pending review.
- **The car follows the roads and the ground only**: their triangles (asphalt and the
  terrain, at each placement's first LOD, none near vertical) within 1 km of the start,
  in 8 m cells; the highest at most 0.6 m above the car carries it, so it climbs a kerb
  step but not onto a bridge or a roof. Pavements, kerbs and walls wait for collision
  with physics. Around the speedway: 2.1 million triangles, gathered in 0.34 s. Every
  solid draw was 15.5 million, too much memory for one car. Decided by Claude, pending
  review.
- **A moved instance is written into the instance buffer with a buffer update
  recorded before each frame's rendering**, so the frames still in flight draw it
  where it was. Its box moves too, for culling. Why: the zone's buffers stay
  GPU-only, and nothing else changes. Decided by Claude, pending review.
- **Checked headless, no window**: a `--drive --shot` on the speedway (zone 495,
  `--camera 3780,83.5,3010,40,-4`) shows the car on the track from behind, and a draw
  test on the device moves an instance and finds it drawn and culled where it moved.
  Driving in the window wasn't tried: it needs the owner's desktop.

## 2026-12-04: The car's parts and wheels

- **The stock parts are the car item's sub-items** (`items/<car>/<car>`), each fitted
  by the first of its `MeshBlueprintPermutations`, matched to the blueprint's slot
  whose `CustomizableMeshInfos` list a mesh with the item's `MeshGuid` as its
  `BlueprintGuid` (and, for a wheel's part, the same corner tag). The permutations'
  offsets and restrictions (a bumper moved a few millimetres when another part is
  fitted) are not applied yet. Why: the item is what the game sells the car with; the
  first permutation is its own default. Decided by Claude, pending review.
- **A mesh blueprint is found by its bundle's name less `_Bundle`**, and checked by
  its instance's GUID: the store indexes partitions by their own GUID, while items
  name the blueprint's instance. Every one of the GT-R's 37 parts resolves this way.
  Decided by Claude, pending review.
- **The wheels are where `RaceWheelComponentData` puts them**, and a slot's wheel is
  the one its `LinkConnection` targets. A front wheel is one ahead of the origin
  (z > 0). Rims, tyres and discs turn with the distance rolled over the tyre's radius;
  calipers only steer. Decided by Claude, pending review.
- **A tyre is scaled to its rim**: of its sizes (`TireMeshInfos`), the one whose
  inside is nearest the rim's diameter, scaled evenly so its inside is the rim's
  (0.497 → 0.54 m on the GT-R, outside 0.68 m). Heat may instead keep the sidewall
  and stretch only the inside; the shot looks right, and the executable's code would
  settle it. Decided by Claude, pending review.
- **The car stands at its wheels' radius less their centres' height** (0.15 m on the
  GT-R, its body 0.11 m off the ground), rather than its origin on the road. Decided
  by Claude, pending review.
- **The car's right is −x in its own space** (its rear-right parts link to the wheel
  at x −0.80), while nfsh's camera puts +x on the right. The car is placed as its data
  says, as the zones' meshes are; whether the world itself is shown mirrored is a
  separate check, added to the later tasks.
- **Checked headless**: `--drive --shot` on the speedway (zone 495, `--camera
  3780,83.5,3010,40,-4`) from behind, and with `--orbit 90` and `--orbit 200`, shows the
  bumpers, lights, mirrors, spoiler, exhausts, rims with their spokes, tyres and
  calipers on the body, the wheels on the ground. Still grey: the materials are the
  next PR.

## 2026-12-04: The car's materials

- **The cars' shader database is read with its own offsets** (programs' count at
  0xB4590, permutations' at 0xBD840), as Palm City's is with its own: the sections
  between the blocks and the programs are still not worked out. Found by where its
  permutations' name records start (each shader's name hash 32 bytes apart) and the
  program count that fits before them. Decided by Claude, pending review.
- **A material takes its shader's fullest block**: the constants it doesn't set at their
  defaults, and the textures the shader binds named as the texture is
  (`shared_car_chassis_d`), since blocks bind textures by name hash, not by parameter.
  Decided by Claude, pending review.
- **The paint is the item's `DefaultPaint`, linear**, drawn as one colour over the
  whole paint section: the program's swatch branch (where the vertex's selector is
  under 0.99: the body's black trim) and the paint types are left for later. Decided
  by Claude, pending review.
- **Light glass is coloured by its material's name** (red, orange, else clear), not by
  the program's per-vertex index, whose input the vertex program would tell; the
  vertex colour's alpha was tried and is the light's function (left and right
  differ). Decided by Claude, pending review.
- **Windows are opaque and near black** (0.02), **tyres a rubber 0.03**, both linear:
  Heat's windows are see-through and its tyres take their `_m` map; a blend pass and
  the material maps are later work. Decided by Claude, pending review.
- **Metal swatches are drawn as their colour**, lighter than Heat draws them (its
  metals take their colour as reflectance, `swatches_m` the metalness). Decided by
  Claude, pending review.
- **Checked headless** (`--drive --shot`, zone 495, `--camera 3780,83.5,3010,40,-4`,
  with `--orbit 0`, `90` and `200`; the original not run): the body orange, the
  windows dark, the tail lights red, the side markers amber, the headlights clear,
  rims silver, calipers bronze, badges and plate textured; the lower trim and exhaust
  tips light grey.

## 2026-12-04: The gamepad

- **gilrs reads the gamepads** (0.11, default features off, `xinput` on: its Linux
  backend is evdev through udev and inotify, its Windows one XInput, smaller than its
  default Windows Gaming Input, which pulls the `windows` crate). The only new
  dependency, as the handoff asked. Decided by Claude, pending review.
- **Left stick across steers, right trigger is the throttle, left trigger the brake**,
  the usual layout of driving games (Heat's own bindings not read yet). Other buttons (handbrake, nitrous, camera)
  wait for the systems they drive.
- **`drive::Input` is analog**: throttle and brake 0..1, steer -1..1. The two pedals
  act as one, throttle minus brake, so both floored coast as both keys held did, and a
  light pedal scales the keys' acceleration and braking. The top speed stays the same
  at any throttle (arcade, until the engine's torque curve drives it). Decided by
  Claude, pending review.
- **A dead zone of 12% of each stick's and trigger's travel**, the rest scaled back to
  the full range so the pedal rises from 0 without a step. Out-of-range and NaN values
  are clamped (NaN as 0): a misbehaving pad must not stop the game. Decided by Claude,
  pending review.
- **Keys and pad together**: each pedal as far as either presses it, the steering
  summed within the lock. The pad last touched drives (the first connected one until
  then). No gamepad support on the system (no udev) leaves the keys alone.
- **Checked**: the mapping and the analog driving by unit tests; `--drive --shot`
  headless on zone 495 as before. No gamepad is attached to the devbox, so a live pad
  wasn't driven; nor was the Windows build checked (the cross check fails on main
  already, at zstd-sys's C build).

## 2026-12-04: The driven car's powertrain

- **Units settled from the data, not the original running**: torque in lb-ft (the
  2000 Civic Type R's `Torque` peak is 118 and the McLaren F1's 479.5, their makers'
  figures in lb-ft; in N·m they would be 26% low), speeds in mph. `TopSpeed` is 230 on
  nearly every car, a Bel Air's as a Ferrari's, so it is a ceiling, not the car's top
  speed; the Regera's 255 is its claimed 410 km/h. The earlier reading of it as km/h
  (0.71.0) was wrong and is replaced.
- **Curves are cubic splines**, z each point's second derivative: the GT-R's torque
  points satisfy the spline's continuity equations to four figures.
- **The model** (decided by Claude, pending review): one dimension along the heading.
  Engine speed from the wheels through the gear and final drive, never under idle
  (the clutch slips at launch); the torque times the pedal through the gear's ratio
  and efficiency to the driven wheels' rolling radius, cut at `MaxRpm`; an automatic
  gearbox up at `GearUpRPM` under throttle and down under `GearDownRPM`, each change
  `GearChangeTime` with no drive. Off the throttle, `EngineFrictionTorque` times
  `EngineBrakingVsGear` slows it through the gears. The brakes are four wheels' torque
  from `…BrakeTorqueVsSpeed`. Drive is held to the driven tyres' peak longitudinal
  grip times their load (all four for four-wheel drive, else the axle's share from
  `FrontWeightBias`), braking and engine friction to the braking grip times the
  weight. Drag is `DragCoefficient` times the physics box's width and height (the
  GT-R's 0.65 m²) in sea-level air; rolling resistance a road tyre's 0.015 of the
  weight (the tuning's `RollingResistanceScalarVSpeed` scales a base not found). Tyre
  slip, load transfer, the clutch and differentials, nitrous, and the shift curves
  (`UpShiftThrottle` and the like) are later work; steering is unchanged.
- **What it gives the GT-R**: 0-100 km/h in about 3 s (the real car's is 2.9 s), top
  speed about 330 km/h in sixth, held by drag short of the limiter's 349 km/h (the
  real car's is 315 km/h), braking about 1.6 g from the brakes' torque, under the
  tyres' 1.8. Reverse runs to its limiter, about 80 km/h.
- **Checked**: unit tests of the curves, gears and driving against the GT-R's tuning
  numbers; a store test reads the GT-R's powertrain from the owner's data; `--drive
  --shot` headless on zone 495 as before. Not driven live (no window, no pad).


## 2026-12-04: The driven car's tyres and body

- **Split** (decided by Claude, pending review): this step makes the car a rigid body
  on four tyres on the level. Suspension (springs, dampers, pitch and roll) and
  collision with the zone's kerbs and walls are the next steps.
- **The body** is planar: position, velocity along and across the heading, heading
  and yaw rate. Its turning inertia is that of a box of `InertiaBoxVehiclePhysics`'
  width and length (the GT-R's 3700 kg·m²). The wheels sit half the track either side
  (from the wheels' centres, 0.79 m on the GT-R) and the axles so that the centre of
  mass carries `FrontWeightBias` on the front. The drawn car's origin is taken to be
  the centre of mass (0.08 m out on the GT-R).
- **Fixed time step**: 1/120 s ticks, the frame time carried over, so a drive is the
  same at any frame rate (tested at 30 and 120 frames a second).
- **How the curves' numbers draw a curve** (our reading of their names, decided by
  Claude, pending review): a `LongGripCurve` is straight from 0 to `PeakGrip` at
  `SpinRatioForPeakGrip`, straight on to `FinalGrip` at `SpinRatioForFinalGrip`, then
  flat. A `LateralGripCurve` is a cubic from 0 to `PeakGrip` at
  `SlipAngleForPeakGrip` degrees, arriving flat and leaving 0 at `InitialGripRate`
  times the straight line's slope, then flat (`SlipForPeakGrip`, 0.5 on every curve
  seen, unused). So the GT-R's front tyre is soft (0.225, peak at 20°) and its rear
  stiff (0.85, peak at 10°): it understeers into a corner and stays straight under
  power, which the other reading (the rate dividing the slope) would reverse. An
  influence is 0 below its minimum, `Maximum…Influence` at its large end, rising as
  its `…InfluencePower` between; it blends a grip between its zero-slip and its
  large-slip curve.
- **The wheels aren't spun up and down by their inertia** (stiff at 120 Hz, decided
  by Claude, pending review): each tick a tyre is asked for its torque over its
  radius and settles at the least spin ratio that gives it; asked for more than its
  most, it spins (or locks) up from its peak by one spin ratio per
  `TorqueRatioToSlipRatioConstant` of the share it can't take, and gives that spin
  ratio's grip. The engine's speed still comes from the road speed (a spinning wheel
  doesn't rev it). Slip angles are taken against at least 2 m/s, so a car barely
  moving doesn't see huge angles; `LateralRelaxationLength` isn't used yet. Each
  tyre's resistance (brake, rolling, engine friction) and lateral force are held to
  what stops its quarter of the car in a tick, so the car comes to rest instead of
  shaking.
- **Anti-lock brakes**: each brake is held to what the tyre's most braking grip
  leaves after the engine's friction and rolling, as Heat's default ABS
  (`ABSTorqueRatioLowerBound` 0.98 to `…UpperBound` 1.02 of the torque the tyre can
  take) does. Traction control and ESC are off in Heat's defaults, and off here.
- **The drive is split by `TorqueSplit`** between the axles and evenly between left
  and right (open differentials; the tuning's differential settings are later work).
- **No load transfer** (decided by Claude, pending review): each tyre carries its
  share of the weight by `FrontWeightBias` at the car's speed, not shifted by the
  acceleration. With transfer through a centre of mass 0.39 m up (`TumbleLocalCOG`'s
  0.236 m over the origin, plus the 0.15 m ride), the GT-R at full lock and 25 m/s
  off the throttle spun round within two seconds: the engine's friction and the
  steered wheels' drag move enough load forward that its front tyres out-turn its
  rear, and Heat's cars don't spin under a held key. Heat sets each car's balance
  in `FrontWeightBias` by speed, and its body motion (`xcarconfig`'s dive, squat and
  roll) looks visual. Load transfer can come back with the suspension, if that
  step's own springs and the aids make it stable.
- **What it gives the GT-R**: 0-100 km/h and top speed as before (about 3 s, 330
  km/h); braking about 1.6 g, no tyre locked; at 25 m/s on full lock it turns at up
  to about 1.7 g and settles into a steady turn, at 60 m/s (lock closed to 7.6°)
  likewise; thrown sideways it straightens in under two seconds; pushed at rest it
  stops.
- **Checked**: unit tests of the curves, the influences, where a tyre settles, and the
  driving (cornering, mirror symmetry, a slide dying away, braking, frame-rate
  independence); a store test reads both GT-R tyres from the owner's data and matches
  the numbers above; `--drive --shot` headless on zone 495 (`--camera
  3780,83.5,3010,40,-4 --orbit 90`), the car drawn as before. Not driven live (no
  window, no pad); the original not run (the curves' shapes are settled from the
  data's values, not compared with Heat driving).

## 2026-12-04: The driven car's walls and kerbs

The car in `nfsh view --drive` now meets the zone: walls stop it and kerbs lift it
(`Car::collide`, `Surface` in `crates/nfsh/src/drive.rs`). Suspension is the next step,
apart. The calls below were decided by Claude, pending review.

- **What is solid**: every placement drawn as a road, the ground, a textured surface
  or a parallax one; not leaves and far trees (cut out), decals, or the car. Of these,
  triangles not near vertical are driven on (the highest within 0.6 m above the car,
  as before), and near-vertical ones (normal under 0.3 up) are walls. So kerbs and
  pavements, which only roads and ground were before, now lift the car.
- **Detail**: roads and the ground at their first LOD, as before; everything else at
  its third LOD (or its last), and only where it starts within 2 m of the road or
  ground under it. At full detail zone 495's square of 2 km held 16 million
  triangles, gathered in 32 s with 2.2 GB peak; this way 4.2 million (1.4 million
  walls) in 2.4 s. Upper floors, roofs and signs are left out: the car can't reach
  them.
- **The car's shape** is the drawn body and its parts as fitted, a box in plan (the
  GT-R's 2.00 × 4.71 m, mirrors included), from 0.25 m above the ground (`CLIMB`: a
  kerb's face lower than that is driven over) to its roof. A wall is that triangle
  cut to this height band, seen in plan: a segment. The tuning's `InertiaBoxCollision`
  (2.5 × 1 × 5 m) is not the shape: by its name and size it is the inertia the body
  turns with in a blow, and is used so.
- **The response**: each tick after the tyres, every wall the box overlaps pushes the
  car out the shortest way, always to the side its centre is on, so it is never
  pushed through (that would take moving half its width in one 1/120 s tick, over
  400 km/h sideways). The velocity into the wall at the deepest point is taken away
  with an impulse, 0.1 of it given back (`RESTITUTION`: Heat's
  `VehicleVsVehicleBounceScalar` is 0.125 between cars; no wall value was found),
  and friction along the wall up to 0.3 of that impulse (`WALL_FRICTION`), both turning
  the car about its centre of mass. Heat's damage, scrape effects and breakable props
  (cones, signs) are later work: for now a small prop's trunk is as solid as a wall.
- **Checked**: unit tests on test tracks: at 25 m/s into a wall the nose goes no more
  than a tick's travel past it, never through, and the car stops within 3 m/s, staying
  put when driven on into it; at 15° into a wall it slides on along it at 10 to 25
  m/s, turned towards it; a 0.15 m kerb lifts it onto its top and a beam 2 m up is
  passed under, while a 0.4 m step stops it; the cut and the shortest way out alone.
  `--drive --shot` headless on zone 495 as before. Not driven into a real wall of the
  zone (no headless driving input yet; no window), and the original not run.
- **Not yet**: the surfaces are gathered once around the start, 1 km each way; beyond,
  the car keeps its height and meets nothing. Regathering as the car moves is later
  work.

## 2026-12-04: The driven car's suspension

The car in `nfsh view --drive` now rides on springs, dampers and anti-roll bars
(`Car::suspend` in `crates/nfsh/src/drive.rs`, read by `crates/frostbite/src/suspension.rs`).
The calls below were decided by Claude, pending review.

- **Units** (our reading; the original wasn't run): `SpringSpecs` and `SwaySpecs` in
  lb/in, `ShockSpecs` and `ShockExtSpecs` in lb·s/in, `ShockValving` in mm/s,
  `TravelSpecs` in cm, as a car setup sheet gives them. With these the GT-R's front
  corner (about 460 kg) springs at 1.8 Hz, its dampers at about 0.45 of critical
  compressing and 0.8 extending, and a hard turn rolls it about 3°: what a road
  sports car does. Springs are 333 to 414 on every car seen whatever its mass (a
  739 kg Beetle and a 2200 kg Raptor alike), so a light car rides stiff; taken as
  the data says.
- **The model**: the body heaves, pitches and rolls (three degrees of freedom) over
  four wheel contacts, the ground under each wheel found as the body's height was
  before. Each spring is preloaded with its wheel's share of the weight (so the body
  stands at the same height as before at rest), grows stiffer by
  `SpringProgression` per inch compressed; the anti-roll bar pushes by the
  difference between an axle's two wheels; the dampers work against the body's own
  motion at each corner, not the ground's (a kerb's face is a step in one tick: a
  damper on the ground's rate would kick the body), digressive past their knee. A
  wheel extended past half its travel hangs; compressed past it, the body is lifted
  to it. The body turns against `InertiaBoxVehiclePhysics`' box about its width and
  length, and its acceleration acts at the centre of mass's height (`TumbleLocalCOG`
  plus the ride height, 0.39 m on the GT-R) over the ground, not over a roll centre
  (`RollCenter` isn't read yet). Pitch and roll are held within 0.5 rad (no
  tipping over); a state that isn't a number resets onto the ground.
- **Load transfer stays out** ("No load transfer" above): the tyres still carry
  their fixed shares of the weight, so the driving is the same as 0.77.0's and a
  wheel in the air still grips. The springs' forces are there to take as loads when
  the aids that keep it stable are in.
- **Drawn**: the body's transform takes its pitch and roll; each wheel's parts rise
  into the body by its spring's compression (within its travel). `xcarconfig`'s
  visual dive, squat and roll scalars aren't applied on top.
- **Checked**: unit tests of the units and forces; a store test reads the GT-R's
  suspension from the owner's data; on test tracks the body stands still at rest,
  a 0.15 m kerb taken at 10 m/s pitches it 1° to 6° nose up then down and it
  settles level within 2 s, braking from 25 m/s dips the nose 0.5° to 3°, full
  throttle squats it, a hard turn rolls it 1° to 6° out of the turn (mirror
  symmetric), and on a 1 in 20 ramp it settles at the ramp's slope. `--drive --shot`
  headless on zone 495 draws the car as before. Not driven live (no window, no pad).

## 2026-12-04: The driven car's engine sound

`nfsh view --drive` plays the GT-R's engine (`crates/nfsh/src/engine.rs`), from its
recordings read by `crates/frostbite/src/audio.rs` (FORMATS "Engine sound"). The calls
below were decided by Claude, pending review.

- **The audio backend is cpal** (0.18, ALSA on Linux, through PipeWire's ALSA plugin on the
  devbox; WASAPI on Windows), output only, with our own mixer: the smallest cross-platform
  crate that opens the default output, no decoder or mixer pulled in. The device's thread
  renders; the frame loop only sets two atomics. No device, or one that won't open, is
  a line on stderr and a silent drive; `--shot` never opens one.
- **Granular playback, our own**: each Octane layer plays whole grains (engine cycles),
  at the end of each picking the grain recorded nearest the engine's rpm, carried on
  where it follows, otherwise jumped to with a 4 ms crossfade, and resampled (linearly)
  by the rpm over the grain's rpm, so the pitch is the engine's exactly; beyond a
  layer's sweep its end grain is stretched up to twice.
- **The mix is ours, not the patch's yet**: the patch's graph (`nfs20_engineexhaust`,
  name-hashed parameters, rpm and load curves, wave switchers) isn't read. Until it
  is, every layer has the same weight; the throttle (smoothed over 30 ms) blends the
  `accel` layers against the `decel` ones; the idle renders (looped, pitched by rpm over
  the tuning's idle) give way to the Octane layers between the idle rpm and the lowest
  sweep's start, by a smoothstep; the sum is limited by `tanh`. The overrun pops,
  rev-limiter clicks, ignition and shutdown aren't played.
- **The rpm is the drivetrain's** (`Car::rpm`: from the wheels, at least the idle). At
  rest the throttle doesn't rev the engine, as the driving model has no clutch slip.
- **Checked**: unit tests of the codec, SPS and Octane readers; a store test decodes the
  GT-R's ten layers and idle renders from the owner's data; a sine sweep plays at
  exactly rpm / 120 Hz, and the GT-R's mix repeats once a cycle (2880 samples at 2000
  rpm, 1152 at 5000, within 5%). `--drive --shot` headless on zone 495 is unchanged.
  Not heard live (no window opened unattended).

## 2026-12-04: The first race

`nfsh view --race RACE` reads a race's route (`crates/frostbite/src/race.rs`, FORMATS
"Races") and times a drive through it (`crates/nfsh/src/race.rs`). The calls below were
decided by Claude, pending review.

- **The first race is `d7_circuitrace_01`**, a 2.1 km night circuit by the docks in zone
  544: compact enough for the zone and its ring to hold all of it, so it can be driven
  start to finish. Sprints run for kilometres across zones nfsh doesn't stream yet
  (`d7_sprintrace_16` is 8.3 km).
- **The order comes from the list, mended** (FORMATS "Races"): the data numbers no gate.
  The blueprint's `Objects` order, strays inserted where they lengthen the route least,
  then single gates moved while that lowers length plus going against the gates' facing,
  the finish kept last. 96% of gates then face their step; races whose list is badly out
  of order (`d1_circuitrace_03`) may still be off. Heat may route between gates through
  its road network instead; that isn't read.
- **A gate counts when the car crosses its line either way, within its trigger box**
  (2.5 m along, 15 m up, 25 m across: the checkpoint's `scaleableobb` main box, unscaled;
  the per-gate scale isn't read). Either way, as the checkpoint is Heat's "on enter" kind
  and a few gates face against the route. Only the next gate counts.
- **One lap, the clock from the first tick, results on stderr.** The lap count is a
  gameplay-info value not followed yet; no countdown, rivals, traffic or on-screen timer
  (nfsh draws no text yet). The car starts on the grid's locator, facing its `forward`.
- **Checked**: unit tests of the gate crossing, the order (strays, swaps, a turned
  gate), the route partition read from a built partition, and a recorded full-throttle
  drive through three gates whose clock stops at the finish (about 12 s for 400 m); a
  store test reads both races from the owner's data, and every one of the 157 routes.
  Headless `--drive --race --shot` on zone 544 puts the car on the grid on the road, and
  a shot at the first gate shows Heat's flags either side of the road. Not driven live
  (no window opened unattended).

## 2026-12-04: The first police car

`nfsh view --drive --cop` sets a police car behind the driven car and has it chase
(`crates/nfsh/src/pursuit.rs`, FORMATS "Police cars"). The calls below were decided by
Claude, pending review.

- **The Crown Victoria first.** Of Heat's three cop cars (Crown Victoria, Charger SRT8,
  Corvette Grand Sport) it is the low-heat patrol car, and the only one laid out whole
  as a player car under its own name; the Corvette's police tuning hides in the road
  car's folder. Its cop blueprint and cop item are taken, not the `_player` build.
- **Tuning by link, names as fallback.** `vehicle::read` follows the
  `RaceVehicleConfig`'s imports to each system's partition rather than building names,
  since the Crown Vic's `_steering`, `_engine` and others drop `config`; where the
  config or a link is missing the old names are tried, so nothing that read before
  stops reading.
- **A simple controller, not Heat's AI.** Steer at the target with full lock at 20°
  off; ask for the target's speed plus 0.5 m/s per metre past 8 m behind, at most 15
  m/s while more than 45° off; throttle or brake by 5 m/s of error per full pedal,
  never brake from a stop (it would select reverse). Heat's `gameplay/cops/` prefabs,
  heat escalation tables and cop driving traits are listed but not read: they are
  schematics and tables whose behaviour would take the executable's code to read, a
  later step.
- **Behind `--cop`, not in every drive**, so `--drive` shots, the page's renders and
  timings stay as they were. The cop starts 30 m behind along the car's heading,
  dropped from 2 m above onto the surface; it shares the driven car's surfaces (one
  gather, an `Arc`).
- **Not yet**: car-to-car collisions (the cop can drive through the player), its
  livery, light bar and siren, pathing round walls (it steers straight at the target
  and slides along a wall it meets), busting and escape, heat levels, more cops.
- **Checked**: unit tests step the chaser on the real physics toward a target moving
  across its path at 20 m/s (it comes within 15 m and follows behind at its speed) and
  toward one behind it (it turns round and closes to within 14 m); the pedals stay in
  range and a NaN target gives no input. A store test reads the Crown Vic from the
  owner's data (1700 kg, 487 lb-ft, 8 parts, 4 wheels). Headless `--drive --race
  d7_circuitrace_01 --cop --shot` on zone 544 shows it on the road 30 m behind the
  GT-R. Not driven live (no window opened unattended).

## 2026-12-04: Cars colliding, and a pursuit's end

With `--cop` the driven car and the cop collide (`drive::collide_cars`), and the pursuit
ends in a bust or an escape (`pursuit::Pursuit`, FORMATS "Police cars"). Values are
Heat's where its data has them; the rules joining them were decided by Claude, pending
review, since how Heat applies them is in its executable.

- **Two boxes, one impulse.** Each car's `Body` box in plan, where their height bands
  overlap; the separating axes are the boxes' four; they are pushed apart by the
  shallowest overlap, the heavier moving less; the blow lands amid the corners of
  either box inside the other (two square faces give their middle, so a head-on hit
  doesn't spin them); the impulse along the normal takes `VehicleVsVehicleBounceScalar`
  (0.125) of the closing speed back, with friction 0.3 across, equal and opposite on the
  two, each turning against its collision inertia box. The cop's tick runs, then the
  collision, then the pursuit's tick.
- **Busting.** Heat's start and end bands are taken as a hysteresis: busting starts
  within 7 m below 9 m/s and goes on within 10 m below 13 m/s; it runs up to 5.2 s and
  runs back down at 1× (`AcceleratingTimeToEscapeBusting`) out of the band; full, the
  player is busted. Not used yet: `ChaseFarBustDistance`, `BustingMovementTrackerRadius`,
  `BustingTimeLimitInCrash`, `BustTransitionDelay`, `Chase_SurrenderTimeLimit` (a
  voluntary surrender), `PlayerMinSpeedForChaseStart` (the pursuit still starts at once).
- **Escape.** Out of range for `PursuitOutOfRangeTimeLimit` (5 s) the cop has lost the
  player and searches for `CopSearchDuration` (30 s); back in range at any point the
  chase goes on; the search run out, they have escaped. The range is 150 m: no distance
  was found in the data (about three times `ChaseFarBustDistance`). Line of sight isn't
  checked (no visibility test against the world yet); the 3 s
  `PursuitOutOfLineOfSightTimeLimit` waits for it.
- **After the end** the pursuit's clock stops and the cop brakes to a stop and stays
  there; nothing else changes (no heat, rep or fine yet).
- **Checked**: unit tests: two cars head on push apart and stop each other without
  overlapping after any tick or turning; a rear-end hit keeps momentum and returns 0.125
  of the speed between them; an off-centre T-bone turns the car hit; cars apart or on
  different levels don't meet, and a NaN speed is left alone. A player held still by the
  cop is busted at 5.2 s; busting needs them slow and close and runs back down; one out
  of range escapes after 35 s of it, a return to range resets that, and a NaN distance
  counts as out of range. Headless `--drive --race d7_circuitrace_01 --cop --shot` on
  zone 544 still draws (14.5 s). Not driven live (no window opened unattended).

## 2026-12-04: a clock that blends Heat's times of day (decided by Claude, pending review)

Heat's data has four Palm City looks (midday, low sun, overcast, tealnight) and no
hours: the game switches between day and night, it doesn't run a clock. nfsh runs one,
as the finish line's "day and night" asks:

- **Keys**: tealnight 02:00 and 22:00, the low sun (`day_05_morning`, whose bundle also
  lights the sunset tunnels) 06:30 and 19:30, midday 13:00; smoothstep between
  neighbours, so the look rests at each key. Overcast is weather, not a time: left out.
- **Blend**: colours, EV range and compensation linear; the sun's illuminance
  geometric (6 to 170,000 lux); its bearing the short way round, elevation linear (the
  night's moon stands at 90°).
- **Skies**: both times' domes are drawn, each exposed for its own time, weighted and
  added (the sky pipeline now blends one-plus-one over the black clear). Exposing both
  for the blended light was tried first and washed midday's panorama to grey at 17:00.
  All three domes are uploaded when the clock runs or a window can switch; a still
  clock loads only the one or two it shows.
- **Not blended yet**: the zones' precomputed indirect light (`worldart_zs_<n>_*`
  bundles) and fog, colour grading; the ground's look changes with the sun only.
- **Checked**: unit tests: a blend ends on its two times, stays finite for any t (NaN
  and infinities too), crosses north the short way; the clock parses `HH:MM`, wraps,
  and every minute of the day blends two real times by a fraction in [0, 1]; a game day
  in N minutes advances as it should; two half shares of a sky dome draw the whole dome
  on the device. Headless `--shot` at 06:30, 13:00, 17:00, 19:30, 21:00 and 02:00 on
  zone 494 draw (the sky goes from midday's blue through the golden low sun to
  tealnight); a headless path with `--day-minutes 0.5` from 18:00 draws at 7.2 ms
  mean. Not compared with the original (Heat isn't run; values from its ebx).

## 2026-12-04: Tyre skids and blows

`nfsh view --drive` plays the driven car's skids and blows beside its engine
(`crates/nfsh/src/effects.rs`), from Heat's shared recordings read by
`frostbite::audio::CarEffects` (FORMATS "Tyres and blows"). The calls below were
decided by Claude, pending review.

- **The recordings are dry asphalt's**: `wheel_asphalt_dry_lat1` for the sideways
  slide, `_peel` for wheelspin, `_lock` for a locked wheel. The surface under the
  tyres isn't told apart yet, nor are `lat2`/`lat3` (Heat's patch likely picks
  between them by slip; its graph isn't read).
- **The levels are simple rules, not the patch's curves**: the slide is a smoothstep
  of the tyres' largest slip angle from 0.6 to 1.3 times their tuning's angle for peak
  grip, times a smoothstep of the speed from 1 to 6 m/s; the spin a smoothstep of the
  largest spin ratio from 0.1 to 0.5, played as the lock when the brake is held more
  than the throttle, otherwise as the peel. Each loop's level is smoothed over 40 ms
  and its pitch rises by up to 15% with it; at full voice a loop is 0.45 of full
  scale. Engine and effects are summed and clamped.
- **A blow is its closing speed**: the fastest a point of the car closed on a wall or
  the other car (m/s, before the impulse), recorded by `Car::collide`'s `hit` and by
  `collide_cars`, taken once a frame (`Driving::take_blow`). Its gain is a smoothstep
  from 1 to 12 m/s, at most 0.8 of full scale. A softer blow within 120 ms of the last
  starts no new sound (a car pressed along a wall is struck every tick); four play at
  most; variations go in turn. The cop's wall blows are heard softened by distance,
  half as loud at 10 m.
- **The blow sound is the low thump `impact_lfe`** (PCM), not the metal impacts:
  `imp_car`, the guardrail's barrier sounds and the scrapes are all in EA's layer 3
  codec (SPS codec 6). Decoding it is its own task (on the later list); until then the
  blows are felt more than heard on small speakers.
- **Checked**: unit tests on the mix (silent with no slip and no blow, finite and
  bounded at any input, a blow's loudness rising with its speed, a softer repeat not
  restarting, a voice ending with its recording), on the skid rule (a still car or a
  straight run doesn't skid, a hard turn at 30 m/s does) and on the wall test's blow
  speed; a store test decodes the three loops and nine thumps from the owner's data.
  A headless `--drive --shot` opens no sound device, so it doesn't read them (as for
  the engine); the store test stands for that run. Not heard live (no window opened
  unattended).

## 2026-12-04: Metal blows, and EA's layer 3 (decided by Claude, pending review)

Blows now play Heat's metal impacts, decoded from EA's layer 3 (SPS codec 6, FORMATS
"EA layer 3"). The calls below were decided by Claude, pending review.

- **The layer III maths come from a crate, `symphonia-bundle-mp3`** (MPL-2.0, pure
  Rust, with `symphonia-core`; default features off but `mp3`), not written here:
  the Huffman tables, requantising and filter bank are a standard's tables, bulky and
  easy to get wrong by hand, and the crate is maintained and fuzzed. nfsh's own code
  is the part that is EA's: reading EA's frames and rebuilding standard ones
  (`frostbite::ealayer3`, about 300 lines). The rebuilt frames are always at the top
  bitrate, so the bit reservoir is used only when a pair of granules overflows one.
  `puremp3` (smaller, MIT) was passed over as unmaintained since 2019.
- **The PCM prefetch stands in for its granules' decoded output.** No impact has an
  offset mode but 0, and with that rule each decodes to the header's count (cut from
  whole granules) with no seam where the PCM ends; other offset modes are refused
  rather than guessed. Heat wasn't run; the check is the decoded audio's continuity
  and counts against the stream headers.
- **A blow is told apart by what it struck**: `Car::blow` holds the fastest blow
  against a wall and against a car separately (`drive::Blows`), and the sound thread
  takes both. A wall blow plays the guardrail's `_low_speed` impacts below 6 m/s and
  `_high_speed` from it (Heat's own switch is in its sound graph, not read; 6 m/s is
  the middle of the blows' 1 to 12 m/s range); a car blow plays `imp_car`. Every blow
  keeps `impact_lfe` under its impact, at 0.5 of full scale to the impact's 0.8, both
  scaled by the blow's gain. The 120 ms gap is per kind, so a wall scrape doesn't
  swallow a hit from the cop; eight sounds play at most (a blow is two).
- **16 of `imp_car`'s 79 variations are read**: in turn they don't repeat within a
  pursuit's run of hits, at a fifth of the memory (each is about 100 KB decoded) and
  load time. All four slow and nine fast guardrail impacts are read.
- **Checked**: unit tests on the decoder (a hand-built stream: the PCM in place of
  the first two granules and silence after; a stream ending on a first granule; a
  wrong size or a cut frame refused) and on the standard header rebuilt; a store test
  decoding the wall and car impacts (rate, lengths, levels); the mix tests (each kind
  plays its impact over a thump, the thumps take turns, a kind with no recordings
  still thumps). All 92 wall and car impacts were decoded once, by hand, without an
  error. Not heard: the devbox has no listener; the next step for the blows is the
  scrapes (`audio/collisions/scrapes`) along a wall.

## 2026-12-04: Wind and wall scrapes (decided by Claude, pending review)

The driven car now has wind past it and a scrape along a wall (FORMATS "Tyres and
blows"). Heat wasn't run: the wind's curves are read from its sound graph, and the
rest are simple rules. The calls below were decided by Claude, pending review.

- **The wind is `veh_aero_intense`, by `AerodynamicsPatch`'s own curves**: amplitude
  the square of 10 to 150 mph mapped to 0 to 1, pitch 0.9 to 1.1 over 10 to 200 mph,
  at 0.4 of full scale. The patch's LFO, which shakes both faster and harder with
  speed, is left out: its output range (0 to its amplitude, or either side of 0)
  can't be told from the graph's data, and the wrong one halves the pitch at rest.
  The dB value the patch receives from elsewhere is taken as 0 dB, and its grain
  player (grains of 0.5 s down to 0.1 s) is a plain loop with a crossfade. The four
  channels are averaged to one, like every effect here; the loop is about 1 MB in
  memory.
- **A scrape is `impact_scrape_vehiclemetaltometal`, the guardrail's metal on the
  car's**, matching the guardrail impacts the wall blows play. It sounds by how fast
  the touching point still slides along the wall after the blow's friction
  (`Blows::scrape`), from 0.5 to 12 m/s, at 0.5 of full scale, and goes on 0.1 s after
  the last touch so the buffers between touches don't break it. A car-on-car scrape
  (`scrapes_car_on_car_wb`) is left for later.
- **A seekable prefix may run to 4 KB** before the header block (it was 256 bytes): the
  scrapes' seek tables run 300 and 752 bytes. The search still stops at the first
  header block.
- **Checked**: a store test decoding the wind (502,740 samples at 48,000 Hz) and the
  scrape (21,360); a unit test mixing down two channels of PCM; mix tests (the wind
  silent when still, rising with speed and bounded; the scrape heard only while
  sliding along a wall and silent after; everything at once finite and bounded); a
  drive test (a car steered into a wall scrapes it tick after tick, a square blow
  barely). Not heard: the devbox has no listener.

## 2026-12-04: A career from Heat's progression values (decided by Claude, pending review)

nfsh keeps a career: bank, rep and the cars owned (FORMATS "Progression"). Heat wasn't
run; the values are its data's, the rules below are simple ones, decided by Claude,
pending review.

- **Our own save file, text**, `~/.nfsh/career.txt` (`$NFSH_SAVE` overrides), one `key
  value` a line, written to a `.tmp` and renamed over. Heat's own save isn't read or
  written. A file that can't be read (bad line, negative value, no car, over 64 KB, not
  UTF-8) starts a new career and is moved to `.bad`, never overwritten.
- **A new career** opens with the bank currency's `InitialBalance` ($0), no rep, and the
  car nfsh drives (`DEFAULT_CAR`, the 2017 GT-R), not one of Heat's three starter cars:
  nfsh can't yet drive another car or choose one.
- **A race finished pays as a win**: the level's `LevelBasedBankRewardTable` and
  `LevelBasedRepRewardTable` values, indexed by the rep level before the race, at the
  first place's scale (1); a run is alone against the clock. The place scales are read
  for when there are rivals. Heat's diminishing returns for replays, party and clan
  multipliers are left out.
- **An escape pays the level's event rep and no bank; a bust costs the base fine**
  ($10,000), down to an empty bank. Heat banks heat as rep at the night's end and works
  the fine in `finecalculationplb`, neither followed yet.
- **A career is kept only with `--race` or `--cop`**, the drives that can earn; a free
  drive or a screenshot doesn't touch the file.
- **Checked**: a store test reading every value (thresholds, tables, scales, fine, 115
  cars, the Mustang's prices by hand); unit tests for levels, payouts by level and
  place, a finish paying and levelling up, a bust and an escape, the save round-tripping
  and six bad files plus bad bytes and an oversized file starting afresh; and a headless
  shot with `--race` loading a new career, then setting a bad file aside.

## 2026-12-04: Any dealership car driven, bought and sold (decided by Claude, pending review)

`nfsh view --drive --car CAR` drives any dealership car and `nfsh career STORE [buy CAR |
sell CAR]` keeps the garage. Heat wasn't run; the values are its data's, the rules are
simple ones.

- **Every dealership car reads** (store test `reads_every_dealership_car_from_the_store`:
  115 of 115). 41 failed first: 36 for gears with `GearEfficiency` above 1, which nfsh
  had refused as a loss over 100%; Heat writes it as a per-gear torque scale (1.03), so
  it is taken as written up to 2. Five Porsche 991 variants failed for their mesh: a
  variant's mesh, blueprint and config are named for its model inside its folder
  (`car_porsche_carreras_2014/car_porsche_9912gts_2018_mesh`), and the model is the one
  its item's `_reference` import names (the `_icon` cars drive as the plain ones). None
  are left out.
- **The car driven by default** is the save's last driven one if still owned, else its
  first car, else (no career kept) the GT-R. The save gains a `driven` line.
- **A kept career drives only its own cars**: `--car` naming one not owned is refused
  with how to buy it. A career not yet on disk refuses nothing and isn't written by a
  free drive; a drive with a kept career saves the car driven.
- **Buying**: the car must be on sale, not owned, unlocked at the career's level
  (`UnlocksAtRepLevel`) and its `BuyPrice` within the bank. **Selling** gives its
  `SellPrice` and is refused for the last car. Heat's own rules for trading in,
  discounts and the starter-car choice aren't followed.
- **A car without its own engine sound** plays the GT-R's rather than none.
- **Checked**: unit tests (buy refused when locked, short or owned; buy and sell round
  the bank; the last car can't be sold; the save keeps the driven car; the listing; the
  car chosen from a kept, new or no career); live with a scratch save: a buy refused at
  level 1, then bought and sold at level 26, the GT-R refused once sold, and headless
  shots driving the career's Mustang and, with no career, the 991 Turbo S icon.

## 2026-12-04: A career starts with a starter car (decided by Claude, pending review)

`nfsh career STORE start CAR` begins a career with one of Heat's three starter cars.
Heat wasn't run; the cars come from its starter templates, the rules are simple ones.

- **Which car a template names**: the `items/<car>/` folder most of its imported parts
  sit in (the template imports no car item); each read from its car item for its model
  and prices. The template's `BuyPrice` 200 and `SellPrice` 100 look like placeholders,
  so the car item's prices are used (a starter sells back as the dealership's car).
- **Refused** when a career is kept (its save must be moved aside first, so no career
  is lost to a typo) or the car isn't a starter.
- **A career made without a choice** (a race won or pursuit ended with none kept)
  starts with the first starter by car name, the M3 E30 Evo 2; Heat asks the player,
  nfsh has no menu yet. With no starters read it falls back to the GT-R. A drive with
  no career kept drives that new career's car, so what is earned matches the car
  driven; the GT-R stays the car when no progression reads.
- **Starter-only items** (the `_starter` engine structures, drivetrains and the 180SX's
  forced induction) aren't applied: the car drives with its stock tuning.
- **Checked**: store test `reads_heats_progression` reads the three starters and each
  with `vehicle::read_in`; unit tests (start refused when kept or not a starter, a new
  career owns the chosen starter, the first starter by default, a starter sells back);
  live with a scratch save: the GT-R refused, the 180SX started and saved, then a second
  start refused.

## 2026-12-04: Text in Heat's own font, rasterized by fontdue (decided by Claude, pending review)

nfsh draws text over the frame, starting with the speed when driving.

- **Heat's font, not a built-in one**: the store holds Heat's UI fonts as plain TrueType
  files (FORMATS "UI fonts"), so the HUD is set in DIN Pro Cond Black as Heat's is. The
  built-in bitmap font planned as a fallback isn't needed; with no font read, no text
  is drawn and stderr says why.
- **fontdue** (MIT/Apache/Zlib, pure Rust, no default features) rasterizes it, once at
  64 px, printable ASCII only, into a 512-wide coverage atlas; larger text is magnified
  from it. Other characters draw as `?` until a screen needs them. No kerning: HUD text
  is mostly numbers, whose digits are tabular.
- **One draw per glyph**, its quad in push constants: a HUD is tens of glyphs, so no
  per-frame vertex buffer (and no frames-in-flight bookkeeping) is needed.
- **Heat's text effects** (`ui/fonts/effects/`) aren't read; a soft drop shadow keeps
  white text legible on bright ground.
- **Where the speed goes**: bottom right, the number large and `MPH` small after it, as
  Heat's speedometer reads; its exact layout (a Rime UI screen) isn't read. Camera paths
  draw no HUD, so the bench numbers stay comparable.
- **Checked**: unit tests on glyph layout (pen, baseline, scale, right alignment, `?` for
  unknown characters); store tests read the font and rasterize it (tabular digits,
  capitals on the baseline); a headless `view STORE 495 --drive --shot` shows "0 MPH"
  legibly at the bottom right.

## 2026-12-04: A race's clock and gates at the top centre (decided by Claude, pending review)

`view --drive --race` shows the race clock and the gate count over the frame.

- **Where**: the clock top centre, large, and `GATE n/N` small under it, as Heat's race
  HUD puts its timer; its exact layout (a Rime UI screen) isn't read. `n` counts the gates
  driven through; once the last is, the clock stops and `FINISHED` replaces the count.
- **Centred text**: `Label` gains `Align::Center`. The digits are tabular, so a centred
  clock doesn't shift as it runs.
- **Checked**: unit tests on the labels' text and place and on centred layout; a
  headless `view STORE 544 --drive --race d7_circuitrace_01 --shot` shows "0:00.00" and
  "GATE 0/13" legibly at the top centre, the speed unchanged at the bottom right.

## 2026-12-04: The career's bank and rep at the top right (decided by Claude, pending review)

`view --drive` shows the career over the frame whenever one is in play.

- **Where**: the bank top right, large, and `REP n  LV l` small under it, right-aligned
  with the speed below; Heat's own layout (a Rime UI screen) isn't read.
- **When**: only when `Driving::career` holds one: a kept save, or a new career during
  a race or chase (the case where it can earn). A free drive with no save shows none.
- **Numbers**: thousands grouped by commas (`career::grouped`), a debt as `-$1,500`.
- **Checked**: unit tests on the labels' text and place and on the grouping; a headless
  `NFSH_SAVE=… view STORE 495 --drive --shot` with bank 123456 and rep 4200 shows
  "$123,456" and "REP 4,200  LV 3" legibly at the top right.

## 2026-12-04: A garage list over the zone (decided by Claude, pending review)

`view --garage` shows the career's cars and the dealership's as one list.

- **Layout**: a plain list in Heat's HUD font at the left, title `GARAGE`, the bank and
  rep top right as when driving; Heat's own garage (a Rime UI screen) isn't read.
- **Order**: owned in the order bought, then offers open at the career's level cheapest
  first, then locked ones by unlock level, then price. Fourteen rows show, scrolling
  around the selection, with `1-14 OF n` under them.
- **Locked offers** are tagged `LV n` beside their price rather than dimmed: labels have
  no colour or alpha, and a tag reads on any background.
- **Names**: `car_ford_mustang_1965` reads `FORD MUSTANG 1965` (the store's names, not
  Heat's localized ones, which aren't decoded yet).
- **Enter on an owned car** sets `Save::driven`, saved, for the next `--drive`; it
  doesn't swap the car inside a running drive (that needs the car's model streamed in
  mid-session). Enter on an offer is `Save::buy`, saved; a refusal (locked, short)
  is shown under the list and changes nothing.
- **Input**: Up/Down and Enter on the keyboard (the arrows don't fly in the garage),
  the d-pad and South (A) on a gamepad.
- **Checked**: unit tests on the rows' order, the labels' text with the first row
  picked, scrolling, and buying and driving through Enter with the save re-read; a
  headless `NFSH_SAVE=… view STORE 495 --garage --shot` (bank 45000, rep 4200, two
  cars) shows the list legibly, 115 rows, locked ones tagged from LV 4.

## 2026-12-05: Heat level (decided by Claude, pending review)

A chase builds heat and the escape or bust settles it by heat, from the ebx (Heat isn't
run; `docs/FORMATS.md`, "Heat").

- **The heat level** is the count of `heatlevelthresholdtable` values reached, capped at
  5 (Heat's heat goes to 5; the table's sixth value ends heat 5's bar).
- **What *x* is**: the chase's heat is 20 × *x*^1.75 and the fine base fine × a
  participant property; neither prefab names its input, and both are read as the heat
  level, the one value both logics have at hand that the game is known to scale by.
- **When it builds**: once a second while the cop has the player, in range or out of
  it before the search starts (`Phase::Chase`, `OutOfRange`); not while it searches.
- **Banked on the escape**: Heat banks heat at a safehouse at the night's end; nfsh has
  no safehouse yet, so an escape banks at once: the escape's rep (100 per 30 s chased)
  plus the heat score converted at 1:1. A long chase is worth far more than a race
  (5 minutes reaches heat 3, about 10,000 rep); that is the data's scale, kept.
- **Bust**: the fine is $10,000 × heat level, as far as the bank goes; the heat is lost
  and no rep is kept (the banking logic zeroes it when busted).
- **Not yet**: cop collisions' heat (120) and rep (20), takedowns, more cops by heat
  (`copescalationlevelthresholdtable`, the escalation tables), the heat carried across
  chases through a night.
- **HUD**: `HEAT n` at the top left while the pursuit goes on, in Heat's HUD font.
- **Checked**: unit tests on the level by score, the chase's rate, the escape's rep and
  the conversion, the fine and the label; the store's values read and compared; a
  headless `--drive --race d7_circuitrace_01 --cop --night --shot` on zone 544 shows
  `HEAT 1` at the top left. Not driven live (no window opened unattended).

## 2026-12-05: More cops by heat (decided by Claude, pending review)

The cops a chase sends come from Heat's escalation tables, read from the ebx (Heat isn't
run; `docs/FORMATS.md`, "Heat").

- **The escalation level** is the count of `copescalationlevelthresholdtable` values
  reached (1 at the start, as the first is 0), held to the tables' last entry; entry 0,
  with no cops and no reward or penalty, is read as no pursuit's. So heat 1 sends two
  Crown Vics, heat 3 two Chargers and a Crown Vic, and the helicopter comes in the
  second half of heat 5 (117,550), the one place it can in a five-heat game.
- **Night or day**: the night table when the pursuit starts between 20:00 and 06:00 on
  the view's clock, else the day's; Heat's own switch isn't read yet. The two tables
  differ in waves, ranges and roadblocks, not in which cars chase.
- **The chasing cops are `ChaseCopsStructure`**; `NumberOfWaveCops` and
  `TimeBetweenWaves` (reinforcements arriving over time), roadblocks, killswitch timing
  and the manoeuvre probabilities are later steps.
- **Placed up front, parked out of sight**: the scene is fixed once drawn, so every car
  any level sends (six by either table, the helicopter not being a car) is placed at the
  start, the ones not chasing 10 km below the world, and moved behind the player when
  the heat brings them in: 30 m behind, 10 m further for each one joining at once.
  The Crown Vic is read once and placed six times (start-up not timed separately).
- **Every tag drives the Crown Vic** (`drive::cop_model`) until the Charger, the
  Corvette and the killswitch car read; the join line names the tag.
- **The pursuit runs on the nearest cop**: busting and range by its distance, as with
  one; cops collide with each other as with the player. Cops never leave as the heat
  only climbs.
- **Checked**: unit tests on the level and the cars by score (the night table's values),
  the store's two tables read and compared, and cops joining by score in `drive.rs`
  (behind the player, held to those placed, none after the end, one without the
  tables); a headless `--drive --race d7_circuitrace_01 --cop --night --orbit 180
  --shot` on zone 544 shows two Crown Vics behind the car, 30 and 40 m back, and no
  parked one in sight. Not driven live (no window opened unattended).

## 2026-12-05: The Charger and Corvette cops (decided by Claude, pending review)

The escalation tables' tags now drive their own cars (`drive::cop_model`).

- **No ebx ties a tag to a car**: the `vehicles/vehicletags/` partitions hold a name and
  a hash only, and the cop items, blueprints and `gameplay/cops/copsprefab` don't name
  them (the link is likely in level or code data not read). So the tag maps by its name
  to the one cop car of that make the store holds: `cop_dodgecharger_*` to
  `car_dodge_chargersrt8_2013` (its folder holds no item but `..._cop`, with cop wheels),
  `cop_corvette_*` to `car_chevrolet_corvettegscop_2017` in the Corvette GS folder (item
  `..._cop`, cop bumpers, roof and diffuser), anything else the Crown Vic.
- **The killswitch cops drive the Charger**: `killswitchvehicletag_*` names a trait
  (`gameplay/ai/killswitchtrait`), not a car; they first come at level 5 among three
  Chargers, so the Charger. The Rhino (`car_generic_armouredtruck_2009`) isn't in the
  chase tables and isn't read.
- **Read once each, or the Crown Vic**: a model that doesn't read prints
  `pursuit: <model> unread, its cops drive the Crown Vic (…)` and is not tried again.
- **Not yet**: the cop liveries and lights (both read with a near-black paint), their
  own health profiles (`copdodgechargerhealthprofile`, `copcorvettegshealthprofile`).
- **Checked**: a store test reads both (Charger 1,900 kg, wheelbase 3.05 m, 8 parts;
  Corvette 1,380 kg, 2.71 m, 41 parts; 4 wheels each, nothing left out); a unit test maps
  each tag; a headless `--drive --race d7_circuitrace_01 --cop --night --orbit 180
  --shot` on zone 544 still shows the heat-1 Crown Vics behind the car, with the Charger
  and Corvette read and parked. Not driven live (no window opened unattended).

## 2026-12-05: Cop collisions' heat and rep (decided by Claude, pending review)

Hitting a cop in a chase raises the heat and scores rep, by Heat's
`addheatoncopcollision` prefab read from the ebx (Heat isn't run; `docs/FORMATS.md`,
"Heat").

- **The amounts**: heat `120 × level^2.1 × 1` at the heat level reached, rounded (120 at
  heat 1, 514 at 2, 3,524 at 5), as the chase's own score is `20 × level^1.75`; rep
  `20 × 1`. Only above 5 m/s (`playerminspeedforchasestart`, the prefab's speed test),
  either way, whoever rams whom: the prefab doesn't tell.
- **Once per contact**: the prefab has no cooldown; its event is read as a contact's
  start. A cop counts again only after a tick apart from the player (`Cops::touching`).
- **The rep is banked with the escape's** (`Pursuit::escape_rep`) and lost on a bust, as
  Heat's banking zeroes the converted heat when busted; the hit's own banking path isn't
  followed further.
- **Not read**: the prefab's `Level == 0` branch (a hit before any pursuit; nfsh's
  pursuit starts at heat 1), cop-to-cop and traffic collisions, takedowns.
- **Checked**: unit tests on the collision's heat by level and its multipliers, a hit's
  heat and rep, the speed test, nothing once over or without Heat's values, and one hit
  per contact through `Cops::tick`; the store test reads 120, 20, 1, 1 and 5; a headless
  `--drive --race d7_circuitrace_01 --cop --night --shot` on zone 544 still runs and
  shows `HEAT 1`. Not driven live (no window opened unattended).

## 2026-12-05: Cop takedowns (decided by Claude, pending review)

Chasing cops are worn by the player's blows and a wrecked one leaves the chase and
scores a takedown, by Heat's health profiles, police damage graph and
`takedownscoringlogic` read from the ebx (Heat isn't run; `docs/FORMATS.md`, "Heat"
and "Damage").

- **Health by name**: no ebx read ties a cop car to its profile; the Charger takes
  `copdodgechargerhealthprofile` (40), the Corvette `copcorvettegshealthprofile` (40),
  the Crown Vic `cophealthprofile` (35). A profile not read leaves that car unwreckable.
- **Damage**: the police graph's curve for the blow's kind at the contact's closing
  speed, read as km/h (its scales, 110 to 240, are car speeds in km/h), straight lines
  between its points (the smoothing term isn't followed). The kind comes from which
  face of each car the contact's normal meets (front or rear within 45°, else side):
  rear-ended, rear-ending, head-on, T-boned, T-boning, side slam, else general. A blow
  counts on a contact's start, at least 1 damage (`MinimumGameplayDamageToCount`), and
  no sooner than 0.7 s after the cop's last (`MinTimeBetweenHitsWithSameEntity`).
- **Only the player wears cops**: walls (the crashing rule's world damage is disabled;
  the `WorldDamage` curve isn't applied) and cop-to-cop blows don't, nor blows after
  the pursuit ends. The player's own health isn't kept yet.
- **Takedown**: heat `600 × level^2.2 × 1` at the heat level reached, rounded, rep
  `100 × 0.25` = 25, banked with the escape's like a hit's (lost on a bust); the hit
  that wrecks also scores as a hit.
- **Leaving the chase**: the wrecked car stops being driven and is drawn out of sight
  where it stopped. Heat's reinforcement logic sends a cop when fewer chase than the
  escalation wants, with no delay in the data; nfsh holds every reinforcement back 10 s
  after a takedown (`REJOIN_TIME`), so a spare placed car doesn't replace it at once,
  then sends the next placed car (it may be the wrecked one) repaired, 30 m behind.
- **Checked**: unit tests on the curve's damage by speed, a graph's curve by kind,
  each cop car's profile, the takedown's heat by level and rep, `Pursuit::takedown`,
  the blow's kind by the faces meeting, and through `Cops::tick` a cop worn by two blows
  (the second within 0.7 s not counting), wrecked, out of the chase, nobody for 10 s,
  then one at full health, and none worn without the graph; the store tests read 35,
  40, 40, 45, the side slam's points, 0.7 s, and 600, 1, 100, 0.25. A headless
  `--drive --race d7_circuitrace_01 --cop --night --shot` on zone 544 still runs with
  the graph and profiles read. Not driven live (no window opened unattended).

## 2026-12-05: Circuits run their laps (decided by Claude, pending review)

A circuit is driven round its gates as many times as Heat's data says, read from the
gameplay info collection (Heat isn't run; `docs/FORMATS.md`, "Gameplay info").

- **Where the count is**: not in the race's partitions but in
  `robotgameplayinfocollection`, the one partition holding every event's
  `InfoEntityId`, despite its test-level path; found by scanning every ebx and res in
  the store for `d7_circuitrace_01`'s id. Read once per race start (the store test reads it and all 157 races in 0.7 s).
- **None is one lap**: a race the collection gives no count (every sprint race) is
  driven once; a count below 1 is ignored. Drift trials and autolog sprints carry counts
  too and get them, though nfsh doesn't play their modes yet.
- **A lap ends at the last gate**, the start line behind the grid, as the route reader
  already took it; the next lap starts at the first gate again. The clock runs on across
  laps (no lap times kept or shown yet).
- **HUD**: `LAP n/N  GATE g/G` under the clock on a circuit, `GATE g/G` alone on a
  one-lap race, so sprints look as before.
- **Checked**: unit tests on the collection read (the lap key picked by its partition,
  other keys and counts of 0 left out) and on runs of 1, 2 and 3 laps; the store test
  reads 3 laps for `d7_circuitrace_01`, 1 for `d7_sprintrace_16`, and every circuit's
  count; a headless `--drive --race d7_circuitrace_01 --night --shot` on zone 544 shows
  `LAP 1/3  GATE 0/13`. Not driven live (no window opened unattended).

## 2026-12-05: Races start on a countdown (decided by Claude, pending review)

A race starts with the car held on the grid while 3, 2, 1 show, the clock from GO, by
Heat's data (Heat isn't run; `docs/FORMATS.md`, "Countdown").

- **The length**: 4.5 s from the race's start to GO, Heat's
  `tweakable_eventcountdownlength`, one value for every race. Not read (no store, a bad
  value): no countdown, the race starts at once, as before.
- **The steps**: `3`, `2`, `1` a second each and `GO` for one, as Heat's countdown
  screen's timeline shows them. What starts that screen wasn't followed, so GO is taken
  at the countdown's end and the steps as its last three seconds; the first 1.5 s show
  nothing (Heat plays its intro camera then, not done here). The 0.0167 s lead of each
  step in the screen is dropped.
- **Held**: throttle and brake out until GO, the steering free (a held brake would
  select reverse at rest). The engine doesn't rev on the grid yet. Gates don't count
  before GO; the clock is counted in whole ticks from it, so it reads 0 exactly.
- **HUD**: the step big (16% of the height) in Heat's DIN font at the top centre under
  the clock, `GO` in our text, not Heat's localized string or its textures.
- **A race's `--shot`** steps the held car to the `3`, so shots show the count.
- **Checked**: unit tests on a run held through the countdown (the car stays put at
  full throttle, the clock at 0, no gate counted, each step about a second, then it
  drives and times from GO) and on the HUD's count; the store test reads 4.5; a headless
  `--drive --race d7_circuitrace_01 --shot` on zone 544 shows `3` under `0:00.00`. Not
  driven live (no window opened unattended).

## 2026-12-05: Races have rivals (decided by Claude, pending review)

Rivals start on the race's grid and race the player along the event's path; the
player's place is shown and paid (Heat isn't run; `docs/FORMATS.md`, "Races" and
"Gameplay info").

- **The grid**: the spawn grid prefab the route places on its grid locator; its slots
  front to back. The data doesn't say which slot is the player's (the `_playerlastspot`
  grid holds the same as the plain one), so the player takes the front slot, or the
  last on a `_playerlastspot` grid. The race's own locator, between the slots, is no
  longer where the player starts.
- **How many**: Heat's starting grid size less the player, at most the grid's other
  slots: `d7_circuitrace_01` races 8 on 4 slots, so 3 rivals. No cars beyond the slots
  (Heat's other 4 must come from elsewhere; not followed).
- **Their cars**: the dealership's three cars nearest the player's in price, in turn
  (each model read once: memory and load time on the HD 630 box); the player's own car
  without Heat's progression values. Their own physics, the player's model.
- **Driving**: the event's path (Heat's event splines, evened to 5 m points), else the
  line from the grid through the gates. Pure pursuit: aim 8 m or 0.6 s ahead along it, at
  the speed from which it can brake at 6 m/s² to each bend ahead's speed (7 m/s² of grip
  on its radius). Heat's racing AI (its rubber band, lines, overtaking) isn't read.
  On a circuit the path wraps round: its end may come after the line.
- **Stuck**: pressing on under 1 m/s for 1.5 s, a rival backs off for 1.5 s (at most
  4 m/s) with the steering turned round.
- **Places**: finished first by time, then gates passed (laps and all), then nearest
  the next gate. The player's finish is placed behind the rivals already finished (ties
  on the same tick to the player) and pays `Career::finished(place)`, Heat's payout by
  place; the career line says "race finished 2nd" below first.
- **HUD**: `POS 2/4` under the gates, in Heat's DIN font; not with no rivals.
- **Known limit**: on `d7_circuitrace_01`'s streets rivals stall for a while against low
  walls and posts at the tighter corners (one ran a lap in 3 minutes; Heat's par is near
  a minute). Small placements made passable (footprint under 1.5 m) changed nothing
  there, so it was left out; the walls on the racing line are the next step.
- **Checked**: unit tests on the grid read (front to back, the origin left out, the
  slots turned with the grid), the event paths read and evened out, a rival round a
  right-angle corner (gates in turn, finish, pulls up, placed), a rival's three laps,
  places and the HUD's `POS`; the store test reads every race's grid, size and path
  (`d7_circuitrace_01`: 8 racers, 4 slots 5 m apart, the player in front, a 2.4 km
  path); a store test on zone 544 runs the 3 rivals 60 s along the real streets (3, 2
  and 3 gates); a headless `--drive --race d7_circuitrace_01 --orbit 180 --shot` on zone
  544 shows the 3 rivals staggered behind the player and `POS 1/4`. Not driven live (no
  window opened unattended).

## 2026-12-05: Rivals round Palm City's corners (decided by Claude, pending review)

The "known limit" of "Races have rivals" (rivals stalling at the tight corners of
`d7_circuitrace_01`) is settled from Heat's data, without running Heat.

- **What they stalled on**: not walls or posts. Each stall (after gate 1 near
  (5569, -844), near gate 3 at (5572, -670) and (5590, -646), at gate 4 near
  (5582, -518)) was 2.6 m in front of the car on flat asphalt: two crossed vertical
  quads, 0.65 m wide, 0.21 m tall, 2 to 3 cm off the road, whose top reached 0.1 m
  into the band the car collides in (from 0.25 m over its ground). They are the
  `CatEye` section of the roads' `ln_c_…` meshes, shader
  `wstroads/cateyes_retroreflective_tintd_opacity` (`docs/FORMATS.md`, "Meshes"):
  cards for a stud's glint, never meant to be touched. With no look read for that
  shader they were drawn plain grey and gathered as solid.
- **The fix**: cat's-eye sections are left out at load like the shadow casters: not
  decoded, not drawn, not solid. Their glint at night is not drawn (a later look item;
  the grey crosses were wrong anyway). No change to the follower or to `Unstick`: with
  them gone no rival backs off once in a lap.
- **Not done**: the wider line or offset after an Unstick the handoff suggested; the
  stalls weren't the line's fault.
- **Checked**: `NFSH_RIVAL_SECONDS=300` on the store test
  `view::tests::rivals_drive_a_circuit_of_palm_city`: every rival 37 gates (2 laps and
  11 gates, about 1:41 a lap, the player driven alike the same); it asserts each laps
  at 300 s, and 5 gates or more each at its default 60 s (7 now; 3, 2 and 3 before).
  Heat's par is nearer a minute: the follower's speeds are cautious (bends at 7 m/s²
  of grip), a separate step.

## 2026-12-05: A sprint is loaded along its route (decided by Claude, pending review)

`view --drive --race` loaded one zone and its ring, with the car's surfaces gathered
1 km around the start, so a sprint that left that zone ran off the world. Now the race's
route decides what is loaded, settled from Heat's data:

- **Which zones a route crosses**: from the art zones' streamer grid (`GridResource`,
  read now: `docs/FORMATS.md`, "The zones' outlines"), each zone's outline on the
  ground. The zones loaded are those whose outlines come within 150 m of a point the
  race passes (`Race::route`: its grid slots, its event path, its gates), in the order
  the route reaches them; ZONE and `--rings` are then unused. `d7_sprintrace_16`
  (8.3 km): 24 zones (16 at 0 m; the 150 m keeps what stands across a border beside
  the road, for 0.5 GB more).
- **Loaded up front, not streamed**: no read in the frame loop, so no stall; the cost
  is load time and memory. The car's surfaces are gathered along the route, 250 m
  either side (`Surface::along`), not 1 km round the start; the ground is read only
  under the route's zones (a tile within 150 m of their outlines), not their whole
  bounding rectangle (809 tiles, 7.0 million triangles, against 1,486 and 12.8
  million).
- **A drawbridge's deck**: `d7_sprintrace_16` starts on Palmera Beach's drawbridge,
  whose deck (`plot_drv_pbh_infra_drawbridge_02_mesh`) has a concrete shader, not a
  road's, so it was dropped as overhead (30 m over the water's ground) and the grid
  stood in a hole. Meshes Heat names `plot_drv_…` (drivable plots) are now gathered
  with the roads whatever their shader.
- **Memory on the devbox**: the store test's peak is 3.5 to 3.7 GB (the circuit's, one zone
  and its ring: 1.4 GB); load 9.8 s, surfaces 8.1 s. A window uploads the scene to the
  HD 630, whose memory is the same RAM, so the scene's vertices and indices (2.0 GiB
  here) are now freed once uploaded (`scene::shed_geometry`), not held twice. Not
  measured in a window (none opened unattended; a headless path can't be raced): if a
  windowed sprint is still too big for 7.6 GiB, the next step is streaming the route's
  zones round the car.
- **Checked**: unit tests on the grid read (outlines, inside, distance, a bad grid), a
  ground walk kept to some tiles, the surface along a route (on it, beside it, off it)
  and a drivable plot's deck; store tests: the outlines (232, neighbours touching, zone
  494's placements inside its own) and `view::tests::a_sprint_across_palm_city_is_driven_to_its_finish`,
  where the player, driven as the rivals are, and the 3 rivals all finish
  `d7_sprintrace_16` (rivals 10:25 to 11:10, the player 11:35, 4th): the follower's
  cautious speeds, as on the circuit. `rivals_drive_a_circuit_of_palm_city` unchanged.

## 2026-12-05: Palm City's street lamps, and their light at night (decided by Claude, pending review)

nfsh drew no street lamps, and nothing lit a street at night but the moon. Settled from
Heat's data (Heat not run; `docs/FORMATS.md`, "Objects only the zone's connections name"
and "Lights"):

- **The lamps were never placed**: a zone's layer lists only some of its objects
  (zone 494: 44 of 110 object references); the rest, the lamps among them, are named
  only by the zone's `SubWorldData` connections, which route each lamp's colour and
  intensity from the zone's interface. The walk now places every blueprint reference a
  connection names in one of the zone's layers, once, unless the layer lists it: 15,551
  meshes more across the city (275,550), the speedway's zone 143 (2,314 placements, 4.61
  million triangles at the first LODs against 3.93). Its frame time, timed after:
  12.88 ms mean against 0.103.0's 12.66 (1.7% more; `docs/BASELINE.md`, "The street
  lamps on the speedway path").
- **A lamp's light**: the spot or sphere light in its model's intact health state, as
  its `LightControllerEntityData` sets it from the blueprint's interface: a 10 m street
  lamp gives 13,000 lm out to 40 m in a 179° cone, not its light's own 1,500 lm and
  10 m. Lumens become candela over π for a spot and 4π for a sphere, as Frostbite's
  physically based lights do; the falloff is Frostbite's, the inverse square windowed to
  nothing at the reach, and the cone's edge smooth between its inner and outer angles.
  The beam points along the light's -forward, as every lamp's has forward straight up.
  The IES profiles (masks shaping a lamp's spread along the road) are not read: a lamp
  lights its whole cone evenly, so pools are rounder than Heat's.
- **When they are on**: the zone's interface values that would switch and tint them are
  left null in the data (set as the level runs, by logic not read yet), so the lamps
  are on fully under 1,000 lux of sun (dusk, the low sun's 800, night) and fade out by
  10,000 (`zone::lamps_on`): by day they would add at most 2 levels of 255 near a
  lamp, and the shader skips them.
- **Drawing them**: each light once in a storage buffer, and a grid over the ground
  (32 m cells) listing the lights reaching each cell, at most the 32 brightest; a pixel
  sums its cell's (`render::lamps`). The lamps' scale (the exposure over π, or 0) rides
  in the push constants' spare `sky.w`.
- **Checked**: unit tests on reading a blueprint's interface values, a light moved,
  objects only a connection names placed once, the grid (every light reaching a point
  listed, a crowded cell keeping its brightest, none, a city-wide spread), the lamps
  coming on with the sun's fall; store tests: zone 494 places its eleven 10 m lamps with
  their lights 9.88 m up their posts, 13,000 lm, 40 m, beams down (126 lights in all),
  and the city and speedway counts above. A headless `--night` shot of zone 494 shows
  the lamps standing along the roads and pools of light under them (the night's grading
  and fog, which would darken around them, are the next pieces).

## 2026-12-05: colour grading (decided by Claude, pending review)

Heat's grading for each time of day is in its post-effects visual environment, which
wins over the neutral one by priority (20 over 10): a 33³ LUT and saturation and
contrast (`docs/FORMATS.md`, "Colour grading"). Heat isn't run, so where the data
doesn't say, decided:

- **Where the LUT is read**: after the filmic tonemap, on the colour sRGB-encoded (0 to
  1). `ColorGradingMaxHdrValue` 1 says the LUT spans 0 to 1, and its shape fits an
  encoded colour: an S-curve about 0.5 with the identity's ends.
- **Brightness, contrast, saturation** come before the LUT, in the same encoded colour:
  multiplied, stretched about 0.5, moved from the Rec. 709 luma. They are baked into
  each time's LUT on the CPU (`Grading::bake`), so the shaders read one LUT a time.
- **Between times**: the zone reads both times' LUTs and blends them by the clock's
  share; each sky dome is graded by its own time's and weighted as before.
- **On the GPU**: the LUTs as a texture array, 33 layers a time (one per blue step),
  read twice and blended across blue, since an array doesn't filter across layers
  (`render::grade`). The two times and the share ride in the push constants' spare
  `eye.w` and `sun.w`, which stay at 128 bytes.

A time whose grading or LUT can't be read is drawn ungraded and the log says so.
Checked: unit tests on the LUT's layout (green up the rows), the bake (neutral is the
identity, saturation and contrast), real-device draws (a red-green swap LUT turning a
sky green, a mesh graded by two LUTs and their blend), and a store test reading the
three gradings and their LUTs' values above. A headless `--night` shot of zone 494
(camera 4095,88,2650,10,-12) shows the lamps' pools with the night's teal shadows:
mean colour (96, 107, 92) before, (92, 106, 91) after; midday's whites go warm and
a little dim.

## 2026-12-05: a stuck rival is put back on its path (decided by Claude, pending review)

With the 15,551 placements the street-lamp PR adds, one of d7_sprintrace_16's three
rivals stopped at gate 13 of 27 and never left: backing away (`Unstick`) for 1.5 s and
pressing on again only brought it back to the same props. Heat's racing AI, and how it
recovers a car, isn't read. Decided: a rival that reaches no new point of its path for
10 s of racing (`RECOVER_TIME`; never before GO or after its finish) is put back on the
path two points past the last it reached, facing along it, at rest, and the log says
where. The player is never moved. Safest choice: a race always ends, whatever a car
meets, and a rival that never sticks is untouched.


## 2026-12-06: fog (decided by Claude, pending review)

nfsh's made-up distance haze (`1 - e^(-d / 5000 m)`) is replaced by each time's
`FogComponentData` (FORMATS "Fog"), read by `frostbite::lighting::Fog` and reckoned in
`zone.wgsl`'s `fog_of`. Heat isn't run, so how its values are turned into fog is
ours, chosen to follow what the data itself shows:

- **Layers**: each field comes from the highest-priority environment whose fog lists
  it in `PropertyOverrides`, else from the neutral one. Today the post effects list
  only `Enable`, so this changes nothing, but a later environment that sets more
  will be read correctly.
- **Curves** are x t³ + y t² + z t + w of the ramp from start to end, kept in [0, 1]:
  all three times' curves then rise from 0 to about 1 over their ramp, and the default
  (0, 0, 0, 1) is a flat 1. Read the other way round (x + y t + …) they would not.
- **The height fog** is full below its altitude and thins linearly to nothing over its
  depth; a line through it fades as e^(-3.912 d ρ̄ / visibility range), with ρ̄ the
  layer's mean density along the line (worked out exactly), so the visibility range
  is where a dark object keeps 2% of its contrast (Koschmieder). `HeightFogFollowCamera`
  (1 at every time) raises the altitude by the eye's height. Its curve multiplies it.
- **Depth and height fog are combined** as two layers of air: what one lets through,
  the other fogs, `1 - (1 - a)(1 - b)`.
- **Its colour stays the light in the air** (sky light and sun, as the haze's was):
  no time enables `FogColor`, and `FogGradientEnable` reads as the fog taking the sky's
  colour, which the zone shader doesn't have yet. At night this washes the far city
  towards grey where the sky's horizon is teal; the sky's gradient as the fog's colour
  is the next task.
- **The sky isn't fogged**: at its infinite distance the depth fog would cover the
  panorama with the fog's colour, and its photograph already holds the far haze.
- **On the GPU**: the three times' fogs are a storage buffer beside the lamps (4
  vec4 each, `render::fog`), indexed by the same two times and share as the grading,
  so the push constants stay at 128 bytes and nothing is uploaded per frame.

Checked: unit tests (the fog grows with distance, the layer's mean density, nonsense
in gives no fog, the shader's packing) and a store test reading the three times'
values. Headless shots of zone 494: at the camera 4095,88,2650,10,-12 the nearby
streets change little (mean absolute difference 1.2% at night, 0.6% at midday, as
the old haze took about as much at 400 m); from 250 m up (4095,250,2650,10,-6, two
rings) the night's layer hides the far hills and the sea's edge (5.0%), midday's
lies faint along the ground (0.4%).


## 2026-12-06: fog gradient (decided by Claude, pending review)

The fog of 0.106.0 faded to the light in the air, so at night the far city went grey
under a teal horizon. Every time sets `FogGradientEnable` (FORMATS "Fog"), read here as
the fog taking the sky gradient's colour where the view ray meets the dome. Heat isn't
run; this is the reading that the data supports (the gradient is the one texture that
covers the dome below the horizon, where the fogged ground is seen):

- **Colour**: `zone.wgsl`'s `fog_colour` samples the time's `SkyGradientTexture` as
  `sky.wgsl` does (u from the ray's bearing less `PanoramicRotation`, v = 0.5 -
  elevation/π), times that time's `LuminanceScale` × exposure (`sky::Look::scale`). The
  clock's two times each get their own colour and amount, blended by the grading's
  share, as the domes are.
- **On the GPU**: the gradients are one texture array beside the lamps, a layer per
  time, each its top mip (`render::fog::gradients`); the fog entry gains a vec4 (scale,
  bearing, on). A time whose fog doesn't ask for it, or whose gradient is missing,
  can't be sampled or isn't the first one's format and size, is a black layer with the
  flag off and takes the light in the air, listed in `missing`. The push constants stay
  at 128 bytes.
- **Not the panorama**: above the horizon the sky shows the photographed panorama, but
  fogged surfaces are seen at or below it, where the dome is the gradient alone, so the
  fog meets the sky without a seam where it matters. The fog is sampled at mip 0
  (128×64, smooth), so no derivatives are needed.

Checked: a unit test (`with_sky` colours only a fog that asks, and nothing broken),
two draw tests on the real device (a full fog takes an all-red gradient's red; no
gradient or a failed one takes the air's light and is listed). Headless shots of zone
494 against 0.106.0 (`compare -metric MAE`): from 250 m up at night
(4095,250,2650,10,-6, two rings) the far hills go from grey (50, 57, 57%) to teal (44,
64, 58%), 4.7% over the frame; at midday 3.0%; from 88 m (4095,88,2650,10,-12) 0.9% at
night and 0.04% at midday. Settles the later file's "distant haze" item.

## 2026-12-06: The engine's mix from its patch

`nfsh view --drive` mixes the car's engine recordings as its `_engineexhaust` patch says
(`crates/frostbite/src/engine_patch.rs`, FORMATS "The mix"), in place of 0.79.0's equal
weights (2026-12-04 "The driven car's engine sound"). Heat isn't run: the wiring was read
from the shared graph's nodes and every number comes from the car's configuration over
it. The calls below were decided by Claude, pending review.

- **The wiring is written out, the numbers are read.** The graph has 1,163 nodes; nfsh
  doesn't run it. Each layer's gain path (trims, rpm curves in decibels, load curve, fade
  in) was traced once and is coded per layer, reading the curves by their node GUIDs and
  the values by name hash, so another car's curves and trims come through unchanged. A
  car whose recordings the patch doesn't name plays them at 0 dB.
- **The load is the throttle when open, -1 when shut**: Heat's game code sets
  `IN_EngineLoad` and isn't read. Overrun at a shut throttle is what the decel curves
  expect (full at -1, gone near +0.5). The speed term the patch adds to it isn't fed (the
  engine isn't given the speed). The load follows at the patch's rates (up 15, down 50 a
  second).
- **The curves are Béziers** with handles a third of the tangent times the segment
  (FORMATS): the one reading under which the GT-R's designed curves (a steep end
  tangent of 3.2) stay inside 0..1.
- **Left at their defaults**: the unnamed "tier" parameter (0), the noise-tier switch (the
  car's own exhaust noise only), the mixer and master gains common to every layer, the
  trigger envelopes (at sustain), the exhaust side-chain and the intake's jitter (0 dB).
- **The level**: the sum is scaled by 0.5 and limited by `tanh` as before; the GT-R at
  redline and full throttle has an rms of 0.17, room left for the skids and blows.
- **Checked**: unit tests of the curves (a line, flat tangents easing, held ends), the
  layer names and the hashes; a store test reads the GT-R's mix (1,100 to 6,400 rpm, idle
  fade 0.2, idle pitch 0.1; the accel engine tone at -1 dB at the top, -13 at idle and
  silent with no load; the decel exhaust tone at 0 dB at the top off the throttle, -5 at
  idle, gone under load); a synthetic engine follows its load curves (full throttle the
  accel layer alone, half three to one, shut the decel layer alone). The GT-R rendered
  headless into a buffer (`the_gtrs_mix_at_idle_mid_and_redline`):

  | rpm, throttle | rms | layers |
  |---------------|-----|--------|
  | 1,100, 0 | 0.019 | idle renders only (eng 0.22, exh 0.56) |
  | 3,750, 1 | 0.123 | accel: eng 0.54, exh tone 0.75, exh noise 0.63, intake 1.0 |
  | 3,750, 0 | 0.055 | decel: eng 0.46, exh tone 0.75, exh noise 0.39; accel exh tone 0.15 |
  | 6,400, 1 | 0.174 | accel: eng 0.89, exh tone 1.0, exh noise 0.71, intake 1.0 |
  | 6,400, 0 | 0.097 | decel: eng 0.63, exh tone 1.0, exh noise 0.56; accel exh tone 0.20 |

  Not heard live (no window or device opened unattended).

## 2026-12-06: The engine's one-shots from its patch

`nfsh view --drive` plays the engine's one-shots as the car's `_engineexhaust` patch
configures them (`crates/frostbite/src/engine_shots.rs`, `crates/nfsh/src/shots.rs`,
FORMATS "The one-shots"): the ignition when the drive starts, the rev limiter's click
at each cut, and the pops and backfires on the limiter and on a lift. Heat isn't run:
the wiring was traced from the shared graph (a throwaway tracer over `nfsh ebx`'s dump,
following each port's `ValueIndex`), the parameters' names found by their hashes, and
every number and recording is the car's configuration over the graph. The calls below
were decided by Claude, pending review.

- **Stock cars don't pop.** The patch multiplies every pop and backfire chance by a
  scale-clamp of `IN_ExhaustCustomOverrun`, the player's exhaust customisation; the
  GT-R's maps 0 onto 0. nfsh has no such customisation yet, so it plays 0 and a stock
  GT-R only clicks at the limiter, as Heat's data says it should. `Engine::set_overrun`
  takes the setting for when the garage offers it (the later file).
- **Upgrades are 0**: `IN_UpgradeLevelOverrun` is the car's overrun upgrade, which nfsh
  doesn't have; band 0 picks the patch's first recordings (the GT-R: the Subaru WRX's
  pops and backfires, at -5 dB).
- **The events are made from what nfsh renders.** The limiter holds when the throttle is
  open and the rpm is within 1 % of the tuning's limit; Heat's game code sends a cut
  event, nfsh one every 80 ms while it holds. The graph's updates, each a chance for
  each overrun event, are every 1,024 samples at 48 kHz (an audio frame), a reading:
  the graph's event spammer fires once an update. Overrun is the raw load (the
  throttle when open, -1 when shut) under -0.1, as the graph reads it.
- **Left out**: the bite (its chance is 0 in the base and its asset silence), the
  upshift backfire (chance 0, silence; nfsh has no clutch signal for the sound), the
  shutdown (the drive doesn't end with the engine off), the ducking of one-shots under
  other sounds, the cop's selector (`IN_IsCop`, the player's path taken), the output
  events for the exhaust's flames.
- **Memory**: up to 12 variations of each recording are read (the GT-R's pops have 19).

Checked: unit tests of the chances (customisation, rpm, clamping, NaN), the player
(a click a cut, pops with them only when customised, backfires only overrunning above
the patch's rpm and half a second after the limiter, the ignition once), and a store
test that reads the GT-R's one-shots (chances 0 stock, 1 at the limiter and 0.23 at the
top on a lift customised; -20 dB click, -4 dB ignition, -18 dB burble; every recording
decodes, the pops in variations). A headless render of the GT-R (no audio device), one
second each: on the limiter stock, 13 clicks, rms 0.200, peak 0.505; customised, 13
pops, rms 0.221, peak 0.726; three seconds lifted at 6,000 rpm customised, 18 pops and
backfires, rms 0.126, peak 0.586.

## 2026-12-06: The cops' sirens from their patch

`nfsh view --drive --cop` plays a siren from each chasing police car as Heat's siren
patch says (`crates/frostbite/src/siren.rs`, `crates/nfsh/src/sirens.rs`, FORMATS
"The siren"). Heat isn't run: the wiring was traced from the graph
`sirenpatch_nfs18_legacy` with the same throwaway tracer over `nfsh ebx` as the
engine's one-shots, the names `Start`, `Stop`, `Distance` and `LocalPlayer` found by
their hashes, and the recordings, mode count, speed decibels, attenuation curve and
loudness are read from the configuration `siren_z3_config` (the one the cops' prefab
`sirenaudio_player` plays) and the curve collection. The calls below were decided by
Claude, pending review.

- **On and off.** A cop's siren starts when it joins the chase (Heat's `Start`, sent by
  game code not read) and stops when it leaves it or the pursuit is over (`Stop`); a
  parked cop is silent. Each start picks one of the patch's four modes at random, as
  the graph's draw modulo 4 does: wail, yelp, wail again, hyperlo.
- **A wreck winds down.** A cop wrecked while its siren is on stops its loop and plays
  its mode's wind-down once (the graph's third event; taken as the wreck, which is what
  its recordings, `sirendeaths`, are named for).
- **Level.** The siren sits under the engine by the graphs' loudness, 82 against 88:
  6 dB under the engine's level. Then the patch's -3 to 0 dB by the speed between the
  cop and the player (3 to 20 m/s, low-passed at 1 Hz), and the attenuation curve by
  distance: about -2 dB at 5 m (its steep start), -3.5 at 10 m, -9.8 from 95 m on.
  The curve read as cubic Béziers through the tangent offsets, a reading.
- **Far sounds duller.** The cops' distancing entity's low-pass, read as falling
  evenly in octaves from 24 kHz at 7 m to 1 kHz (between its far 800 and 1,200 Hz) at
  180 m; its own curve shape (sensitivities, bias) isn't read.
- **Doppler** by the closing speed (the configuration's factor is 1), kept within an
  octave either way.
- **Mixed to one channel.** The recordings are four channels of EA layer 3, two stereo
  streams taking turns frame by frame (now read by `ealayer3::decode_streams`); the
  fourth channel is silent throughout and is left out of the average, which would
  otherwise drop the level by half.
- **Left out**: the second loop the ADSR crossfades in (hyperyelp, airhorn: its trigger
  isn't traced), the mode-change event, the ducking under other sounds, the minimum
  distance switch (3 m, 50 m after the wind-down), reverb sends, panning (nfsh's sound
  is mono).

Checked: unit tests of the attenuation curve (held outside, falling all along), the
speed decibels, the Doppler and low-pass, the sirens (on near louder than far by the
curve, faster past 3 dB louder, parked silent, a wreck's wind-down once and done, off
silent at once, forgotten when no longer cued, nonsense cues finite), the cues from
`Cops` (on while chasing, off when parked, wrecked after the takedown, the distance), the
four-channel mix-down; store tests that read the patch (four modes, the wail first,
-3..0 dB over 3..20 m/s, loudness 82, the curve 0 dB near and -9.78 dB far) and decode
every mode's loop and wind-down. A headless render of Heat's siren from a cop five
seconds (no audio device): rms 0.0112 at 10 m, 0.0053 at 100 m; each mode's loop rms
0.095 at full scale. Not heard live (no window or device opened unattended).


## 2026-12-06: The cops' liveries (decided by Claude, pending review)

The chasing police cars wear Heat's police liveries over the paint their livery's template
sets (`vehicle::police_livery`, `drive::liveried`, `Shading::Livery`; FORMATS "Police
liveries"). Heat isn't run: the layout was settled from the data (the liveries' colour maps
against the body's texture coordinates) and the program wasn't read.

- **Day teal, night black and white.** Each cop car has two liveries
  (`items/templateitems/{police,cops}/police_livery_01_<car>` and `_02_`), and no ebx read
  says which one a cop wears. The first is teal (with gold trim on the Crown Vic and
  Charger, white and gold on the Corvette), the second black and white, so nfsh puts on
  the first by day and the second by night, by the pursuit's clock.
- **The paint under it** is the template's `DefaultPaint`, linear as the car items' paint
  is taken: the Crown Vic's 0.62 grey (near white once lit) where its livery's alpha is 0.
  The templates' `PrimaryPaint` and `SecondaryPaint` are on their wheel modifications and
  are left to the rims.
- **Colour over paint by its alpha**, at the third texture coordinates (`TEXCOORD2`): the
  roof's and doors' panels land on their islands in the colour map there and nowhere else.
  Every car's paint is now drawn this way: the others' livery is `default_black`, whose
  alpha is 0, so they look as before. The livery's material map (`_m`, red and green: the
  panels and the livery's cover) isn't used.
- **A cop's body from its slots.** A cop car's item names its wheels and tyres alone, so
  the Crown Vic and the Charger were drawn with no hood, bumpers, fenders or doors (8
  parts): the dark engine bay showed through. A car whose item names no body part now
  takes each body slot's first mesh (`MeshCustomizationComponentData`, not `Excluded`):
  the Crown Vic gets 24 more, among them the push bar (`bumperchassisf_setb`), the cop
  doors and the light bar (`roof_setf`). Every slot with several meshes lists a cop one
  first, which is taken as the default (index 0). Player cars' items name their body,
  and their slots' first meshes are add-ons they aren't sold with (canards, splitters,
  spoilers: 5 on the GT-R), so they are left as they were.
- **Found: every car is drawn mirrored.** The liveries' lettering ("POLICE", "911") reads
  backwards on both sides, the hood and the boot. The Crown Vic's steering wheel is at
  the mesh's +x (interior vertices at the dashboard's height cluster at x 0.2 to 0.6, none
  on the other side), so a car mesh's +x is its left, while nfsh draws it as its right
  (`Car::transform`); the world's roads are the right way round (traffic keeps to the
  right of the yellow line). Not fixed here: it touches every car's placement, its wheels
  and steering; taken as the next task.

Checked: unit tests (the livery filled into a paint material and no other, a paint
material with a livery drawn as `Livery`, a template's paint text), store tests (the
Crown Vic's day and night liveries differ, its day paint 0.6235 grey, every cop car's two
liveries read with a paint, none for the GT-R; the Crown Vic fitted with its hood and
light bar, over 20 parts). Headless `--drive --cop --orbit 168 --shot` on zone 544 by
day and with `--night`, against 0.110.0 (near-black cops with no hood): the two chasing
Crown Vics are white with teal by day and black and white by night, push bars and light
bars on. A debug build driving the Crown Vic in its livery, seen close from four sides,
shows the panels as the colour maps lay them out, the lettering mirrored as above. Not
driven live (no window opened unattended).

## 2026-12-07: Cars drawn the right way round (decided by Claude, pending review)

A car mesh's +x is the car's left (DECISIONS "The cops' liveries", FORMATS "Handedness"),
and nfsh drew it as the car's right, so every car was mirrored. Heat isn't run: settled
from the data, the Crown Vic's steering wheel at +0.4 m and its livery's lettering.

- **One mirror, where the car is drawn.** `drive::drawn` is `Car::transform` raised by
  the ride height with its x axis reversed (diag(-1, 1, 1) in the mesh's space). The
  physics keeps its own space (+x the car's right: `Car::axes`, `Wheels`), and the meshes,
  their parts and the wheels' centres stay as the blueprint has them, in the mesh's space.
  Mirroring the meshes' vertices on load instead would have meant rewriting normals,
  tangents and winding for every car part; one transform does it.
- **What reads the mesh's space turns its x over**: a wheel's corner of the springs
  (`corner`: the wheel at -x is a right one), the front wheels' steer (`place_part`: a
  turn right is towards the mesh's -x) and the body's box for walls and other cars
  (`Body`'s centre, from the parts' box with its x reversed). Spin about the axle is
  unchanged by a mirror in x.
- **The renderer needed nothing**: it culls no faces (`zone.rs`) and turns normals and
  tangents back where an instance's transform mirrors (`zone.wgsl`).

Checked: unit tests (a car mesh's +x drawn to the car's left, the GT-R's wheel at +x its
front left and the one at -x its rear right, a turn right steering the front wheels
towards the mesh's -x, rolled right side up the mesh's -x side rising). Headless shots on
zone 544: the Crown Vic, driven in its day livery with a local patch not committed, from
both sides, front and back, "POLICE", "911", "TO PROTECT & SERVE" and the hood's and boot's
lettering read the right way, the Ford badge on the grille, lit as before; the chasing cops
by day and with `--night` (`--cop --orbit 168`), and the GT-R and the M3, drawn and lit
as before but for the mirror. Not driven live (no window opened unattended).

## 2026-12-07: The cops' lights (decided by Claude, pending review)

A chasing police car's lights glow red and blue in turn (`drive::Bar`, `bar`,
`Shading::CopLight`; FORMATS "Car materials", "Police cars"). Heat isn't run: the
colours, the channels and the timing come from the cop light shader's constants and
program and from the cop blueprint's `CopLightComponentData`.

- **What glows.** Every `cs_pbr_coplight_max` section: the bar's bulbs, the push bar's
  and the rear doors' lights. Each vertex colour channel takes one of the shader's four
  colours (r `Color3`, g `Color4`, b `Color1`, a `Color2`) times its level in
  `EXT_CopLights`, at `EmissiveStrenght` (20000 cd/m²) and the time of day's exposure
  (carried to the shader in each time's fog, `Fog::with_exposure`). The bulbs' colour map
  is drawn and lit under the glow. The `_e` map, which scales the glow in Heat, isn't
  read: the whole bulb glows.
- **The flash**: red (`RedCycleEmissivenessColor`, 3 on r and g) for `CycleInterval`
  0.15 s, then blue (3 on b and a), over and over; dark (`LightsDisabled`) while a cop
  isn't chasing or once wrecked. The data doesn't say which comes first: red. A cop's
  bar starts as it joins the chase, every other cop a cycle on, so two side by side
  show opposite colours.
- **One phase shown at a time.** The scene is fixed once drawn and only instances move,
  so each car's bulbs are placed once per phase (dark, red, blue: a few hundred
  triangles each) and the phases not shown are moved out of sight as parked cops are
  (`Driving::instances`). No per-frame data goes to the GPU.
- **Hue kept**: a lit bulb is thousands of times white at night, which the tonemap,
  channel by channel, turns white. Each channel's glow is held to 4 times its colour
  once exposed (`GLOW_MAX`), so a red stays red; by day it is about 1.5 times. How
  Heat keeps the hue (bloom, its tonemap) isn't read.
- **The bar's glass isn't drawn.** The Crown Vic's bar glass covers its bulbs and nfsh
  draws light glass opaque; its shader draws it a tenth opaque (`GlassOpacitySmooth`
  0.1), so a light glass its material tints blue (`HeadLightColor`) is left out
  (`car_light_bar_glass`) and the bulbs show.
- **Not done**: the lights the bar casts on the road and cars around it (six lights,
  `IntensityMultiplier` 0.2) and its lens flares.

Checked: unit tests (the flash's phases and levels, one phase's bulbs shown at a time);
headless shots on zone 544 with a local patch not committed driving the Crown Vic with its
bar lit, at night: the red phase lights the bar's left half red and leaves the blue dark,
the blue phase the other way round; `--drive --cop --orbit 168 --shot` by day and with
`--night`: the first cop's bar red, the second's blue. Not driven live (no window opened
unattended).


## 2026-12-07: Roadblocks (decided by Claude, pending review)

During a pursuit, Heat's roadblocks rise ahead of the player on the spots its level
places them (`roadblock::Roadblocks`, `frostbite::roadblock`; FORMATS "Roadblocks").
Heat isn't run: the spots, kinds, props and chances come from the level's roadblock
layers, the roadblock prefabs and the escalation tables.

- **Heat's spots, not ones made up.** A roadblock rises only on a spot the level places
  (over 300; the city's 111 are spike strips and smashable ones), as its prefab lays it
  out: barriers, cones, sawhorses, spikes, lamps, bollards, the armoured truck. The
  handoff asked for police cars parked across the road; Heat's world roadblocks hold
  none (the static kind's vans are placed by no layer), so none are added.
- **When**: a spot 80 to 300 m from the player, within 45° of its heading, is rolled
  for once per approach, raised at its kind's chance for the escalation level by night
  or day (0.1 at heat 1 to 2, 0.2 from heat 3 by night; never by day, the day table's
  chances being 0). The spot is forgotten, lowered, past 500 m, and rolled for again on
  the next approach. Distances and the angle are ours: Heat's spawning logic isn't in
  the data read.
- **Which heat**: every spot may rise from heat 1. The schematics tie spots to heat
  group tags through providers whose wiring isn't read; the escalation entries' tag
  lists all start at `heat1`, so taking every spot from heat 1 errs toward more
  roadblocks.
- **Solid or knocked**: barriers, bollards and vehicles stop the car (a prop is a
  10,000 t body to `collide_cars`, with the thump a wall gives); the breakable props
  (`prop_brk_*`: cones, sawhorses, signs), spikes and lamps are driven through and
  vanish, as knocked away. The cops drive through roadblocks (their AI doesn't path
  round yet).
- **Hit or avoided**: touching any of a raised roadblock's props is a hit; being within
  25 m of it and 40 m past it untouched an avoidance; each printed, counted once per
  approach. Heat's heat and rep for them aren't in the scoring read (the challenge
  `challenge_avoidxroadblocks` counts avoidances), so neither changes the score.
- **Placed up front.** The scene is fixed once drawn, so every spot within 1 km of the
  start is placed when the pursuit starts, its props out of sight until raised, as
  parked cops are; each prop is its own placement (about 600 props, 20 spots, on zone
  544), each distinct mesh decoded once.
- **Not done**: a spike strip's spikes popping tyres; the static kind; the props'
  physics when hit; the cops' radio lines (`audio/vo/cops/content/broadblock_*`).
- **`view --roadblock`** (with `--cop`) raises every spot rolled for, to look at them.

Checked: unit tests (a kind by its prefab's name, the chances by level and day or night,
the roll window, a spot raised by its chance and rolled once per approach, a barrier
stopping the car and counting a hit, a cone knocked without slowing it, passing beside
one an avoidance); a store test (over 300 spots of both kinds, the night table's 0.1
and 0.2, none by day). Headless `view 544 --night --drive --cop --roadblock --camera
4732.1,74.6,-935.0,0,0 --shot`: a smashable roadblock's barriers and truck across the
road 85 m ahead (22 spots placed, 586 props, 84 solid). Not driven live (no window
opened unattended).

## 2026-12-07: Waves of cops (decided by Claude, pending review)

A pursuit sends reinforcements as Heat's escalation tables say, each entry's
`NumberOfWaveCops` and `TimeBetweenWaves` read with its cars (FORMATS, "Heat").

- **When**: a clock runs while the pursuit does; each time it reaches the level's
  `TimeBetweenWaves` a wave comes and the clock restarts. A level whose entry sends
  none (0 cops or 0 s) holds the clock at 0. The level's period is read each tick, so
  a climb mid-wait takes the new one.
- **How many**: the data gives a wave's size and period, not whether waves pile up. A
  wave brings the chase back up to the level's cars and `NumberOfWaveCops` more: the
  first adds them, later ones replace the wrecked. Read as additive (not a total),
  since night level 8's wave (3) is fewer than its own cars (5); refilling rather than
  piling keeps a long chase hard without an endless swarm on the HD 630.
- **Who**: no ebx names a wave's cars, so it takes the level's car tags in turn
  (night heat 1: two more Crown Vics; heat 9: six cars and seven more).
- **After a takedown**: a wave comes even within `REJOIN_TIME` of one, so the wrecked
  car's place is filled by the wave as Heat's reinforcement would.
- **Leaving**: nothing in the entry says a wave's cars leave; they stay while the
  pursuit lasts, and drop out only when wrecked.
- **Placed up front**: the pool now holds each level's cars and its wave's (night: 13
  cars, was 6). A night `view 544 --drive --cop --shot` loads in 21.8 s against 19.7 s
  before, with the same shot.

Checked: unit tests (each level's wave and its cars, taken in turn; none before the
time between waves, two joining behind and apart after it, a wrecked cop back with the
next wave before its rejoin time, no growth past the level's and the wave's, none once
the pursuit is over); store tests (both tables' waves; with Heat's night table and its
13-car pool, a wave of two Crown Vics comes at 40 s, stderr: `pursuit: heat 1, a wave
of 2 cops sent after 40 s` and their two joins). Not driven live (no window opened
unattended).

## 2026-12-07: Night heat carried (decided by Claude, pending review)

By night, a pursuit's heat and rep carry through the night and are banked later, as
Heat's banking prefabs say (FORMATS, "Heat": `heatconversionplb`, `sec2sec_scorebanking`,
`robotoheatbuildinglogic`). Heat isn't run; read from the data, the rest guessed:

- **The multiplier** is the data's: the bonus by heat level, 0.5, 1, 2, 3, 4 at heat 1
  to 5 (shown as ×1.5 to ×5), read from the heat-building prefab's interface defaults,
  boxed values the ebx reader now decodes. Banked: the unbanked rep plus
  `round(unbanked × bonus)` (the `ConvertedHeatReward`), at the carried heat's level.
- **What waits unbanked**: an escape's whole rep (the time chased, the heat this pursuit
  built converted, hits and takedowns). The heat carried in isn't converted again by
  the next pursuit: only the heat each one builds.
- **Carried**: the heat score the last escape ended at, saved in the career (`heat`,
  `unbanked` lines, written only when not 0, so older saves still read). A night
  pursuit starts at it; its cops climb to that level on the first tick.
- **Banked when**: `nfsh career STORE bank` stands for driving into a safehouse
  (`entergaragesummaryeventrelay`; nfsh has no safehouse to drive to yet), and the clock
  passing from night (20:00 to 06:00, nfsh's existing split) into day, which is
  `blocktransitionfromnight`. A drive started by day banks what a past night left.
- **A bust** fines at the pursuit's level (now including the carried heat) and loses the
  unbanked rep and the heat: the prefab zeroes the conversion when busted, and Heat's
  night is known for losing it all; the unbanked rep itself going too is our reading.
- **By day** nothing changes: an escape banks at once with no bonus (hub input 0 is 0).
- `unbankedreptable` (unbanked rep levelled in 10,000s) isn't read: no use found yet.

Checked: unit tests (a pursuit started at carried heat, converting only its own; the
night's escapes carried and unbanked, a day's banked; banking ×3 at heat 3, ×1.5 at heat
1, ×1 without Heat's values; a bust losing it; the save lines round-tripping; boxed
values none and out of range); store test (the bonus table 0, 0.5, 1, 2, 3, 4 read from
the data). Live, headless on zone 544 with a save carrying heat 8000 and 1,000 unbanked:
by night stderr `pursuit: the night's heat carried, 8000 (heat 3)` and the HUD `HEAT 3`;
by day `career: banked at the night's end, 1000 rep at heat 3: ... rep +3000`;
`nfsh career STORE bank` banks the same and then says `nothing to bank`. No pursuit
driven to an escape live (no window opened unattended).

## 2026-12-07: Spike strips (decided by Claude, pending review)

A raised spike strip roadblock's spikes burst the tyres that roll over them, and a
burst tyre's wheel rolls on its rim until it reinflates (`roadblock::meet`,
`drive::Car::burst_tyre`, `frostbite::rim`; FORMATS "Burst tyres"). Heat isn't run:
the grip comes from the material grid's relation between the wheels' rim and the
asphalt.

- **Which tyres**: each wheel's contact point (half the track either side, the axles
  by the weight bias) over a spike prop's box seen from above, within 0.1 m, bursts
  that tyre, once; the strip stays (no longer knocked away), so the rear tyres meet it
  after the front. Touching it is the roadblock's hit, as before.
- **The rim's grip**: a burst wheel's grip along and across is the tyre's times the
  rim's `SurfaceGripLong` 0.2 and `SurfaceGripLat` 0.3 (read against a tyre's 1: nfsh
  doesn't model surface grip yet, and Heat's road tyres on asphalt are 1 to 1.05). Its
  drag, `MinDrag` 9 to `MaxDrag` 12 over 0 to 15 degrees of slip, is read as
  hundredths of the wheel's load, against its rolling: four rims coasting slow the car
  about 0.09 g more (0.12 sliding). The unit isn't in the data; this keeps a spiked car drivable but
  slow, as a pursuit wants. `VelocityDrag` (1.5) and the rim's rolling resistance (0.01,
  under nfsh's 0.015) aren't applied.
- **Repaired**: by reinflating, 15 s after the burst. Heat's tyres reinflate, its
  reinflatable-tyres items cutting the time by 0.4 and 0.8, but the base time wasn't
  found in any ebx; 15 s makes the best item's 3 s. Items aren't equipped in nfsh yet,
  so neither cut applies.
- **Not done**: the wheel sitting lower on its rim (no radius found), the burst's
  sound (`spikestrip_deflate`), effect (`fx_spikestrip_hit`) and camera shake, the
  cops' spike lines (`broadblock_spike_strips_hit`), cops bursting their own tyres.
- **`nfsh ebx STORE GLOB TEXT`** searches every matching ebx for a text, to find
  which assets carry a field (the whole store in about 9 minutes).

Checked: unit tests (a strip under the front left tyre bursts it alone, the rear left
next and none twice, the car not slowed or the strip knocked; a burst car corners
under 0.3 of its grip, brakes later and coasts to a stop sooner; a tyre reinflates
after 15 s); store tests (the rim's material 0x703488, grip 0.2 and 0.3, drag 9 to 12
over 0 to 15 degrees, matching `drive::RIM_GRIP` and `RIM_DRAG`). Not looked at: the
change shows only in driving, and no window is opened unattended.


## 2026-12-07: Rivals race at their tyres' grip (decided by Claude, pending review)

Rivals lapped `d7_circuitrace_01` in 1:41, planning every bend on a fixed 7 m/s² of grip
and braking at 6 m/s². They now plan on their own car's tyres and are paced by Heat's
racing AI tuning, read from its data (Heat isn't run; `docs/FORMATS.md`, "Racing AI").

- **What Heat's data gives**: the race spawner asks for `DifficultyLevel` 1, read as
  the medium racer's `PacingTrait` (easy, medium, hard exist; nothing names the link).
  Its catch-up: by a pace from 0 (well ahead of where it paces against, 15 m ahead of
  the human) to 1 (well behind), the share of its bend-taking skill (0.8 to 0.95) and of
  its speed (0.8 to 1.0), times 1.02 behind that point and 0.98 ahead of it. The data
  has no grip or braking an AI plans on, and no rubber band besides this.
- **How it is applied**: the pace is 0.5 at 15 m ahead of the player, 0.1 more per metre
  further behind, 0 to 1 (the trait's `ScaleFactor` 0.1 read as per metre); the gap is
  measured along the race's path (laps and all). The curves go straight between their
  keys: their slopes, read as Hermite tangents, overshoot the keys. A rival plans its
  bends on 0.7 of its weaker axle's peak lateral grip (the GT-R's 2.15 g: 14.8 m/s²) and
  brakes on 0.7 of its tyres' braking grip (1.8 g: 12.4 m/s²), both times the pace's
  bend share; its speed then times the pace's speed share. With no pacing read, or with
  no player tracked, it goes all out.
- **Why 0.7**: the headless 3-lap race on zone 544 at 0.5, 0.6, 0.7 and 0.8: 0.7 was
  quickest (the rivals' 3 laps in 4:11 to 4:24, first laps 1:25 to 1:39); at 0.8 they
  run wide into walls (one put back on its path) and finish later (4:40 to 4:50). Pure
  pursuit steers late, so the tyres' peak isn't held through a bend.
- **Par not reached**: a lap is about 1:24 now (player driven alike: 1:24, 1:23,
  1:23). The handoff's "par near a minute" is about 40 m/s round Palm City's 2.4 km of
  streets; the limit now is the steering (pure pursuit, late into bends, wide on exits),
  not the speeds planned. A racing line (`RaceLineSkill` 0.5) is the next step.
- **Checked**: unit tests (a rival round a 50 m circle at the speed its tyres' grip
  holds there, all out and held back by medium pacing; the metres it has come round a
  circuit; the pacing curves and the pace ahead and behind); a store test reads the
  medium racer's values; the store test `rivals_drive_a_circuit_of_palm_city` with
  `NFSH_RIVAL_SECONDS=300` now asserts every rival finishes the 3 laps.


## 2026-12-07: Heat's own day (decided by Claude, pending review)

The handoff asked for Heat's time-of-day clock. Heat's data has none: night is a mode
the player enters, and by day a selector holds one of three looks for a while and then
picks again (`docs/FORMATS.md`, "Day and night"). Heat isn't run; all of this is read
from its ebx.

- **What Heat does by day**: every `TimeOfDay_ChangeRateMinutes` (120) real minutes it
  picks Day4 (midday), Day8 (low sun) or Day9 (overcast), weights 33/33/34, and shows
  each once before any repeats. `nfsh view --heat-day SEED` does that
  (`frostbite::daynight::Day`): the picks drawn by weight without putting back, from
  a seeded generator so a run can be repeated; the first look at the start.
- **The change between looks**: Heat streams the new database's sublevel in; how long
  its look blends isn't in the data read. nfsh eases over the hold's last 30 s.
- **Overcast** is drawn now, a fourth look beside midday, tealnight and the low sun
  (light, sky, grading, fog), off the 24-hour clock: only Heat's day picks it. The
  earlier call that it was weather, not a time, is reversed: it is one of the three
  day looks. Its fog is Heat's (400 m of height fog following the camera, 900 m below
  it, 300 m deep), which from the 950 m overview hides most of the city.
- **The 24-hour clock stays**, as nfsh's own (`--time`, `--day-minutes`): it is what
  blends the day into night for the views and films. `--heat-day` doesn't run with it.
  The default view is unchanged (13:00), so the history and bench stay comparable.
- **Night, the cops and the rep follow the mode**: by night (`--night`, or `N`)
  tealnight is drawn whatever Heat's day would show, a pursuit reads the night's
  escalation table, the heat carries, and switching to day banks the night, as before.
  Heat's day only ever dresses the day, so it never changes which table the cops read.
- **Not done**: the weather variants (rain, post-rain) each database also carries; the
  6-input selector beside the day's (always 5).
- **Checked**: unit tests (each look shown once a round, for 200 seeds by 20 rounds;
  each comes first about a third of the time; a look holds its 120 minutes then eases
  to the next, 0 to 1 and never back; bad input; by day Heat's day sets the look and
  its change, by night the clock's tealnight); store tests (Heat's day: 120 minutes,
  Day4, Day8, Day9 and their neutral environments, weights 33, 33, 34; the overcast
  grading's LUT and its neutral values, its fog). Headless `--shot` of zone 494 with
  `--heat-day 0` (overcast: grey sky, the city in fog) and `--heat-day 1` (the low sun).


## 2026-12-07: Heat's baked sky light (decided by Claude, pending review)

The handoff asked for each zone's precomputed indirect light in place of the flat sky
ambient. Heat isn't run; everything here is read from its ebx (`docs/FORMATS.md`,
"GI grid").

- **What is drawn**: each time of day's GI grid default probe, the open-sky light Heat
  baked, as first-order spherical harmonics, lights every surface by its normal
  (`frostbite::gigrid`, zone.wgsl's `ambient_of`), blended between the two looks shown
  like the grading and fog, at the blended exposure. A time whose probe can't be read
  keeps the old sky-colour ambient, and says so.
- **The reading of the probe** (basis, axis order, units) is settled by the data: its
  lobes point at each time's sun and its light is sky-like in lux (FORMATS' table). The
  default probe is one per time for the whole city; the zones' own probes (the packed
  cells) and the Enlighten lightmaps are not decoded, so shade under a bridge or in a
  tunnel is not darker yet. That is the next task, split off here because the packed
  format is a sparse brick tree of its own.
- **Bounce from the ground**: the open-sky probe leaves shade facing away from the
  sun at about 1% of the sun (1,600 lux on a wall at midday), much darker than the
  bounce Heat bakes into its lightmaps would leave it. Until those are read, the sun's
  light on level ground comes back up at an 18% grey ground's albedo (the grey card
  the exposure meters) times the time's own `BounceScale` (0.65 midday, 1 at night),
  half on a wall, nothing on a roof. The albedo is a guess.
- **What changes**: by day, shade is darker and bluer than the old flat ambient (which
  gave about 58,000 lux from above at midday, against the bake's 15,000); at night the
  sky light is the bake's dim teal, 0.3 lux, against the old 2 lux of grey, so the moon
  and the lamps light the night.
- **Checked**: unit tests (the irradiance of a uniform sky is π, midday's 15,000 lux
  facing up, never below 0; midday's lobe within 3° of the sun's bearing; the shader's
  terms add up to the irradiance; bad probes refused; the fog entry's probe and
  bounce); a store test (zone 494's four variants' grids and their probes, midday's
  exactly, tealnight teal, sunset warm from +x, overcast; `BounceScale`). Headless
  `--shot` of zone 494 at 13:00 and 02:00 from the gallery's palms and garage-high
  cameras: by day the shaded faces of the towers grey-blue and the water side of the
  breakwater in shade, at night a dark teal city under its lamps.


## 2026-12-07: Heat's baked local light (decided by Claude, pending review)

The handoff asked for the zones' own GI grid probes, so shade darkens where Heat baked
it. Heat isn't run; the format is read from the data alone (`docs/FORMATS.md`, "The
packed probes").

- **Settled by the data**: the cell table, the `PIPC` tree (3×3×3 nodes with 27-bit
  child and probe masks, four levels, probes on the children's near corners), the
  `PBPC` pages (512 probes of 16 bytes), the probe addresses (page, slot), the
  constant term as R11G11B10 in the default probe's cd/m² (cell 44's sky-side root
  probe within 10% of the default), and probes inside walls (first u32 below 512).
  The corner placing won over the centre one by how well parent and child probes at
  one place agree (6 to 9% against 20 to 23%).
- **Not settled, so not drawn**: the 12 bytes after the constant term, which look like
  the x, y and z terms (a signed byte and three near 128 each) but whose scale doesn't
  give the sun's direction as the default probe's does. Only the constant term is
  used: each time's default probe keeps its direction and colour, scaled per channel
  by the local constant term over the default's (at most 16×). The sun's ground
  bounce is scaled the same way, shade taking it down too.
- **Sampling** (nfsh's rule): the finest level whose eight probes round a point are
  lit for more than a third of their weight. The CPU puts that on a grid a point
  every 19 m (the third level's lattice; 57 m where a zone would need over 524,288
  points) at load (0.4 s for zone 494's four times, 126,280 points each, 8 MB of
  storage buffer), and zone.wgsl's `local_of` reads it trilinearly, eight storage
  reads a time shown. Points no probe reaches (the air above the towers, three fifths
  of the grid in zone 494) leave the default probe's light, so the open sky is as
  before.
- **Only the zone's own groups**: a cell shared by zones keeps its pages in each one's
  group (zone 494 holds cell 44's pages 1 to 4 of 24); probes on pages not loaded are
  missing and the coarser level stands in. The neighbours' groups are not read yet.
- **What changes**: by day a few percent (shade by the airfield's buildings and under
  the trees darker, 0.63 to 1.34 of the default); by night the lamp-lit lots and roads
  brighter, as the night bake holds the city's lamps (3.7× the moonlit default at the
  median), the open ground a little darker.
- **Checked**: unit tests (a built group: tree, pages, a left-out probe, the finest
  level round a point, the grid on the lattice, broken and looping groups refused or
  ended); a store test (zone 494's midday: its six cells, cell 44's 2,737 probes and
  pages, two probes' exact values, sky-like light 150 m up in cell 51, the grid's
  size). Headless `--shot` of zone 494 at 13:00 and 02:00 from (4150, 110, 2350)
  against 0.120.0: by day RMSE 0.5%, at night 1.6%, the lots by the hangars lit.
- **Cost**: eight more storage reads a time per lit pixel: 2.96 ms a frame more on the
  speedway path (17.56 → 20.52 ms mean, 1% low 21.92 → 25.68; autopilot job
  2026-12-07-022, BASELINE.md "Heat's baked local light on the speedway path"). Paid in
  `zone.wgsl` per shaded fragment, overdraw included; the next task moves fog and grading
  to one pass per pixel, and the probe lookup is a candidate for the same (or a coarser
  per-object fetch) if the frame stays over budget.


## 2026-12-07: Fog, tonemap and grading in one pass after the scene (0.122.0)

Decided by Claude, pending review.

- **What moved**: fog (`fog_of`, `fog_colour`, now in `fogged`), the filmic tonemap and
  the grading's LUTs leave every fragment shader of `zone.wgsl` for one full-screen pass
  (`fs_post`), run once a pixel after the scene. The scene's draws give their exposed
  light (sun, sky light with the local probes, lamps, glow) into a light buffer
  (`frame.rs`, `Layers`); the pass reads it and the depth, and gets each pixel's point
  back from the depth (relative to the eye, from the camera's rays, so f32 keeps its
  precision far from the origin). Its triangle sits at depth 0 tested *less* than the
  scene's, so it runs only where the scene drew; the sky then fills the rest with its
  own `EQUAL` test against the same depth, attached read-only, and the text goes on top.
- **The light buffer is `B10G11R11_UFLOAT`**: 32 bits a pixel, as the swapchain's, the
  least memory traffic for a float target on the HD 630 (light goes above 1 before the
  tonemap, so 8-bit unorm can't hold it). Its rounding (6- and 5-bit mantissas) moves a
  channel by at most one step of 8 bits after the tonemap and grading; `RGBA16F` would
  double the traffic for no visible change.
- **Decals blend before the tonemap**: road lines and marks are mixed into the scene's
  light by their alpha, as Frostbite's decals blend into its light buffers, instead of
  over the already graded colour. Fog is a linear mix, so where it sits doesn't matter;
  the tonemap's curve does, and paint over asphalt now comes out a little lighter (the
  half-paint test: 175 where it was 156). Taken as the more faithful of the two.
- **Intel's driver and unbound sets**: ANV reads every set in a pipeline's layout when
  it draws, bound or not, and crashed on the pass's draw in a frame where the scene drew
  nothing (sets 0 and 1 never bound). The pass binds a real image set and the looks'
  set too, and is skipped when the zone has none (nothing drawn: every pixel is the
  sky's). A layout of its own with empty sets 0 and 1 drew black on the same driver, so
  it shares the zone's.
- **Checked**: render tests (24, on the HD 630) through the two renderings, one
  expectation loosened by a step for the buffer's rounding and the decal test's threshold
  for the blend; headless `--shot` of zone 494 at 13:00 and 02:00 against 0.121.0: RMSE
  1.05 and 0.66 of 255, the differences the road lines and a ±1 grain elsewhere.
- **Still per fragment**: the baked local light's probe lookup (`local_of`, 2.96 ms on
  the speedway path at 0.121.0) stays in the scene's shaders, as ambient light needs each
  surface's normal. It is the next per-fragment cost to cut: fetched per object, on a
  coarser grid, or with the scene drawn depth-first so each pixel shades once.
- **Cost**: 2.72 ms a frame less on the speedway path (20.51 to 17.79 ms mean, median
  20.87 to 18.06, 1% low 25.61 to 22.22; autopilot job 2026-12-07-025, BASELINE.md):
  fog, tonemap and grading no longer run for overdrawn fragments. Still above 60 FPS's
  16.7 ms; the probe lookup above is the next cut.

## 2026-12-07: The disc and installer, in steps (0.123.0)

Decided by Claude, pending review. The finish line asks for the disc and installer
(cmprssd's "On a disc"). What is settled already: one complete disc, the choice made when
copying ("One disc, stripping down", 2026-11-07), `nfsh install` copying a store into one
file per part and tier (2026-11-09). The steps from there, each a PR:

1. **`nfsh disc plan DIR [EXTRA…]`** (this release): a store's or install's files in the
   order they go on the disc, each rounded to 2 KiB sectors, an allowance for the file
   system, and the smallest of CD-R, DVD±R, DVD+R DL, BD-R 25, 50 and 100 that holds it.
   The devbox's store (0.30.0's, every language and tier, with nfsh itself as the extra
   file) needs 22.51 GiB: a **BD-R 25**, 816 MiB left.
2. **The disc image, written by nfsh**: `nfsh disc image DIR OUT.iso`, UDF in the plan's
   order, with a reader test and its real file system overhead replacing the allowance.
   Why nfsh's own writer: the import runs on the owner's Windows PC, which has no
   `mkudffs` or `xorriso`, and Windows burns an image with its own tools; UDF because the
   install's base file is over ISO 9660's 4 GiB a file.
3. **The disc holds a complete install, not the store**: the same frames, one file per
   part and tier, so the player's copy is whole files and the plan can order by part.
   `nfsh install` then accepts a complete install as its source, copying the chosen
   files and writing their placement (today it copies from a store only).
4. **The setup screen**: languages and the Look choice with each file's exact size and
   the running total, from the placement; copy to the local drive or play from the disc.
5. **The throttled check** (`nfsh disc check`): a recorded drive's read trace
   (`NFSH_READ_TRACE`) replayed against the disc's model, each read's rate by where the
   plan put its file (a 6x BD drive's 10.3 MiB/s at the centre to 25.7 at the edge, 0.2 s
   a seek), reporting frames over budget. Playing from the disc is offered only once it
   passes.
6. **Read-ahead and the local cache for play from the disc**, if step 5 fails without
   them, and the layout order revised by what it measures.
7. **The disc's root**: a read-me and a start file for each system, both ways to play;
   burning is the owner's own act with their own drive, written down as steps.

Choices in step 1:

- **The layout order**: what is read once at start (extra files, index, placement) first,
  then each language's part, then the base's cutscenes, voices and music, then the rest of
  the base, its main file last, on the fastest tracks. Why: as "Choosing what gets
  installed" proposed, voices need little speed and the city a lot. Provisional until the
  throttled check measures it; a store's packs mix every part, so only an install can be
  ordered this way.
- **The file system's allowance is 2 MiB plus two sectors a file**: UDF's anchors and
  volume structures at both ends, and each file's entry and name. An estimate until step 2
  writes a real image.
- **The discs' sizes are the sectors of the media's standards**, times 2048 bytes (a BD-R
  25 holds 12,219,392 sectors, 23.31 GiB). Free space past the smallest disc that holds it
  is worth nothing, so the plan never picks a bigger one.

## 2026-12-07: The disc image, written by nfsh (0.124.0)

Decided by Claude, pending review. Step 2 of "The disc and installer, in steps":
`nfsh disc image DIR OUT [EXTRA…]` writes the plan's disc as an image file.

- **UDF 1.02, one folder.** Every system that reads UDF reads 1.02 (Windows since 98,
  macOS, Linux); it holds files over 4 GiB, each as extents of up to 1 GiB in its entry.
  One root folder for now: the disc's root (step 7) can add folders when it needs them.
- **Read-only and mastered:** a read-only partition with no free-space bitmap, anchors at
  sector 256 and the last sector, descriptors and their reserve copy, a closed integrity
  record. All the files' entries sit together after the directory, then the data back
  to back in the plan's order, so reading a file never seeks.
- **The plan counts the image.** The 2 MiB-plus-two-sectors-a-file allowance is gone:
  the plan's size is the image's, sector for sector (a test writes the image and
  compares). The devbox's store needs 287 sectors of UDF's, 574 KiB: still 22.51 GiB,
  a BD-R 25 with 818 MiB left.
- **The same files make the same image:** every descriptor records the newest file's
  time. The image is written as `OUT.part`, read back (every descriptor's tag and CRC,
  each file's name, size and first sector against the plan) and only then renamed; a
  failure, or a file that changed size since the plan, leaves no image. No image is
  written when no disc holds it.
- **How it was checked:** nfsh's own reader in the tests, every byte of every file read
  back through the image's extents; util-linux's `blkid` reads the test image as UDF
  1.02 (its volume, logical volume and block size). Not checked on the devbox: the
  kernel's mount (no root, and udisks refuses a headless loop device), `udfinfo` (not
  installed) and Windows' own reader; the owner's first burn is the check of the last.

## 2026-12-07: The disc holds a complete install (0.125.0)

Decided by Claude, pending review. Step 3 of "The disc and installer, in steps".

- **The complete install is `nfsh install STORE DEST` with no choice**: every language
  and tier, one file per part and tier. No `--all` flag: keeping everything was already
  the default. The disc image is made from that folder (`nfsh disc image COMPLETE OUT`),
  so the disc holds whole files ordered by part (0.123.0's order), not the store's packs.
- **`nfsh install` takes an install as its source**: the copy is the chosen whole files
  and a new placement renumbering them; no frame is read, tiered or placed again, so
  installing from the disc costs what copying the files does and skips the store's ebx
  and mesh-set scan. Why not re-split frames: an install's files are already one part
  and tier each, so every choice is a set of whole files.
- **A chosen language the source doesn't hold is refused**; a tier it lacks stays left
  out, as the source has it (the result's table lists every file it holds). Why: a
  missing language is a wrong source, while copying from a stripped install to a more
  stripped one is a fair use.
- **How it was checked:** the store test copies a complete install into a smaller one
  and back to complete, every entry reading as from the store, and a language the source
  lacks refused. The devbox's complete install, a subset from it and the disc plan on it
  are a queued job (`install-from-install`); its numbers go in `docs/SIZES.md` with the
  next PR.

## 2026-12-07: The setup screen (0.126.0)

Decided by Claude, pending review. Step 4 of "The disc and installer, in steps":
`nfsh setup SOURCE [DEST]` over a complete install.

- **Text in the terminal, driven by typed lines** (a row's number, `a`, `g`, `q`). Why:
  the model is plain state a test plays line by line with no window or terminal, it needs
  no new dependency, and it runs the same on every system from the disc's start file
  (step 7). A windowed screen in Heat's font can draw the same rows later.
- **Sizes are the copy's, to the byte:** `copy::planned` decides the files with the same
  code the copy uses and counts the index and the new placement, so the total shown is
  what lands on the drive. Checked on the devbox's complete install: the Minimum look in
  English shows 5,268,543,049 bytes, the copy through the screen wrote that, and `du -sb`
  of the folder says that.
- **The Looks:** Original keeps everything; **Reduced** leaves out the textures' top mip
  and the meshes' LOD 0 (English: 10.75 GiB of 18.89); **Minimum** is `--bare-minimum`
  (4.91 GiB). Why Reduced cuts only those two: they are the largest tiers (8.14 GiB) and
  the ones a screen at 1080p or below shows least; video, voices and music change what
  the game has, not how it looks, so they stay in the advanced section.
- **English is kept by default** when the source holds it, else its first language; at
  least one language must stay. A language without its own cinematic lines brings
  `others` in, as the copy does.
- **Playing from the disc is offered but marked unchecked** until step 5's throttled
  check exists, and it runs `nfsh view SOURCE 494 --drive` (the game has no one entry
  point yet). The Look chosen applies only to a copy for now: playing from the disc reads
  every tier. Without DEST only playing is offered.
- **Not in this step:** screenshots per Look (rendered when the disc is built, kept on the
  disc only) and the Test this setup button (a fixed scene timed on the player's PC), as
  "One disc, stripping down" planned them; both are in the later file. Free space on the
  drive isn't shown yet.


## 2026-12-08: The disc's root (0.127.0)

Decided by Claude, pending review. Step 7 of "The disc and installer, in steps": the
disc's root holds a read-me and a start file for each system, and burning is written
down as the owner's own steps.

- **Added by `nfsh disc plan` and `image`, not given as EXTRA**: `README.txt`,
  `start-windows.cmd`, `start-linux.sh` (`crates/nfsh/src/disc_root.rs`), staged in a
  temporary folder and read first on the disc. Why: the plan counts them, so the plan is
  still the image to the sector, and every disc gets the same, current ones. Their time
  is left out of the image's, so the same install still makes the same image. Still one
  root folder: three small files don't need another.
- **A start file opens `nfsh setup DISC LOCAL`** with the local folder
  `%LOCALAPPDATA%\nfsh\heat` or `${XDG_DATA_HOME:-~/.local/share}/nfsh/heat`, so the
  screen offers both ways to play. After a copy it puts nfsh beside it, and from then on
  plays the copy (`nfsh view LOCAL 494 --drive`, setup's own play command) without the
  screen; to choose again, the folder is deleted or `nfsh setup` run by hand. Why: the
  copy is only data, so nfsh must travel with it to play without the disc, and the most
  common second start is playing, not choosing again.
- **Linux runs `sh start-linux.sh`**; when the disc is mounted without execute rights,
  nfsh is copied to `~/.cache/nfsh` and run from there, still reading the disc. Windows'
  start file has CR LF line ends (cmd.exe misreads labels without them), so has the
  read-me; the Linux one LF.
- **The programs are the owner's EXTRA** (`nfsh.exe`, `nfsh`): the plan says which is
  missing rather than failing, since a plan of the data alone is still useful.
- **Burning**: the read-me and `nfsh disc image`'s output give the steps: Windows' Disc
  Image Burner ("Burn disc image", verify ticked), Linux's
  `growisofs -use-the-force-luke=spare:none -Z /dev/sr0=nfsh.iso` (no defect-management
  spare area, which would eat the BD-R 25's margin), then `cmp` of the disc against the
  image. The disc stays the owner's, never published.
- **How it was checked:** a test writes an image with the root files and reads each back
  byte for byte; a test reads the start files' commands; `shellcheck` passes the Linux
  start file, and a run with a stub nfsh showed its three paths (the screen, the copy
  played, the cache when the disc can't execute). The devbox's complete install plans
  with them on a BD-R 25. Not checked: the Windows start file under cmd.exe (win-sandbox
  not run for three lines of batch) and either start file on a burned disc; the owner's
  first disc is that check.

## 2026-12-08: The disc check (0.128.0)

Decided by Claude, pending review. Step 5 of "The disc and installer, in steps":
`nfsh disc check DIR TRACE [EXTRA…]` (`crates/nfsh/src/disc_check.rs`) plays a recorded
read trace against a model of the disc's drive.

- **The drive model**: the drive spins at one speed, so its rate goes with the radius,
  from the data area's 24 mm to its 58 mm, and the plan's sectors fill rings of equal
  area outwards. A BD-R is read by a 6x BD drive, 10.3 to 25.7 MiB/s, 0.2 s a seek; a
  DVD by a 16x drive (8.7 to 21.1, 0.1 s), a CD by a 52x one (3.4 to 7.4, 0.1 s). A gap
  up to 1 MiB ahead is read through, anything else seeks. A dual-layer disc is modelled
  at its first layer's speeds. Why: the published speeds of common drives; no drive was
  measured, so the model errs slow on seeks rather than fast.
- **The trace gets a time and frame marks**: each read line ends in its time in ms and
  each frame's start is a `# frame MS` line (`frostbite::cas::trace_frame`, called by
  the headless and windowed frame loops). The first frame counts in the load, as `nfsh
  view` counts it. Each later frame is charged its own reads in full, as if it waited on
  them: nfsh has no read-ahead in play yet, so that is what would happen.
- **Two budgets**: no frame over 16.7 ms because of the disc (a frame already over it as
  traced is the GPU's, counted apart), and **the load's reads within 60 s** on the disc.
  Why 60 s: the org rule speaks of frames only, but a load that takes half an hour is not
  playable either; a minute is about what a disc game's first load takes, and the reads
  alone are a floor under the load's time, so going over it is certain, not estimated.
- **The result on the devbox's complete install** (`~/nfsh-data/nfsh-complete`, a BD-R
  25), the speedway path headless (zone 495, rings 0, 2,400 frames): **the frames pass**,
  no frame reads (nfsh loads everything before the first frame), and **the load fails**:
  14,375 reads of 742.7 MiB with 10,208 seeks, 2,108 s of reads on the disc against 11.4 s
  traced from the local drive. The seeks are the whole cost: the same bytes read in one
  pass near the edge would take about 35 s. Why so many: an install's files are read as
  asked ("An install's files are read as asked", 2026-11-12), not sorted as a store's.
- **So play from the disc stays off-limits**: setup's row now says the check fails it.
  Step 6 is next: the load's reads of an install sorted and merged as a store's are (the
  64 KiB rule), the layout revised by what the check shows, then a new trace checked.
- **How it was checked:** synthetic traces in the tests (a frame waiting on a seek fails,
  a load of 400 seeks fails, a frame over budget as traced is not the disc's, reads in
  sequence cost no seek, the rate at the centre and edge), and the devbox's trace above.
  Not checked: a real drive's speeds and seeks, and the windowed loop's marks (only the
  headless trace was recorded; one windowed run started by mistake without
  `--headless` opened a window briefly on the devbox's desktop).

## 2026-12-08: An install's load reads sorted and merged (0.129.0)

Decided by Claude, pending review. Step 6 of "The disc and installer, in steps", its
first half: the reads `nfsh disc check` failed on (0.128.0) were an install's, read as
asked ("An install's files are read as asked", 2026-11-12), so this revises that entry.

- **An install reads ahead as a store does** (`frostbite::copy::Placed::each_whole`,
  used by `Entries::prefetch`, `Entries::stream` and `Store::read_behind`): the pieces
  of every entry asked for, sorted by file and offset, neighbours up to 64 KiB apart
  (`SPAN_GAP`) merged into one read; an entry whose frames are in several files (a
  texture's mip tiers) is held until its last piece is read, then handed on whole. Why:
  the same rule a store's reads already follow, measured on a hard disk; nothing new to
  tune.
- **An entry left out in part is still read as asked** (a texture without its top
  mips). Why: what the read-ahead hands on is taken as the whole entry by every reader;
  carrying "left out" through it would touch them all for installs that are smaller,
  and the disc's install is the complete one.
- **The result** on the devbox's complete install, the speedway path headless (zone
  495, rings 0, a trace each before and after): **14,373 reads to 2,291, 10,208 seeks
  to 1,272, 2,108 s of reads on a 6x BD to 315 s**: still over the check's 60 s, so
  play from the disc stays off. From the local drive the load went from 12.6 s to 11.0 s
  to the first frame (one run each, warm, not a queued timing); the textures stage from
  3.4 s to 1.5 s, now read on their own thread as a store's are. A store's reads are
  unchanged, so BASELINE's warm loads (all of a store) cannot regress.
- **What is left is the layout**: the load reads 777 MiB scattered over 22 GB, because an
  install's files keep the store's frame order (Heat's own bundle order). Of the 1,272
  seeks, 565 are within `base.nfsh`, 396 within the three mip files and 262 within the
  mesh LOD files; about half are jumps of 1 to 4 MiB. Merging across 4 MiB gaps was
  weighed and not taken: on the 6x BD reading a 2.5 MiB gap costs about as much as the
  0.2 s seek it saves, and it would read more from the local drive too. Next (step 6b):
  an install whose frames are in the order the load reads them, so the load is one pass
  through each file.
- **How it was checked:** the store tests (an install streams and prefetches its whole
  entries in order and each once, leaves one left out in part to be read as asked, reads
  behind on a thread; a texture in two tiers' files streams back whole and in order), and
  the devbox's traces above with `nfsh disc check`.

## 2026-12-08: An install in its load's order; play from the disc passes (0.130.0)

Decided by Claude, pending review. Step 6b of "The disc and installer, in steps": the
layout the 0.129.0 entry left as what remained.

- **An install's files hold a recorded load's frames first** (`nfsh install SOURCE DEST
  --order TRACE`, placement version 2): the frames wholly inside the trace's reads, in
  the order first read, then each file's other frames in the store's order. Only frames
  move within their own file, so a tier is still one whole file and a smaller copy is
  still a copy of whole files, which keeps the order. Version 1 placements still open.
  Why: the smallest change that makes the load one pass through each file, with no new
  file kind and nothing to tune. The order comes from one recorded load (the speedway
  path, zone 495, rings 0, headless); another zone's load reads its frames in the
  store's order after it, unchecked.
- **The disc puts the files the load reads last** (`disc::load_order`), the one it reads
  most outermost: on the complete install `base.mip0.nfsh` (387 MiB of the load) goes
  last, then `base.mip1`, `base.nfsh`, `base.mip2` and the mesh LOD files; this revises
  "base's main file last" for an install in its load's order, and an install without one
  is laid out as before. Why: the drive reads the edge 2.5 times as fast as the centre.
- **`nfsh disc check` counts the file cache**: a read whose 4 KiB pages the trace already
  read costs nothing. Why: the load reads the same small entries again (up to four
  times each, and runs of neighbours within the same pages), and the system serves those from memory; a
  load reads under 1 GiB and the target has 8. Without it the check charged 54 seeks for
  bytes already in memory.
- **The result**, a new trace of the reordered complete install: **292 reads, 51 seeks,
  54.9 s of reads on a 6x BD, under the 60 s budget**, and no frame in play waits on the
  disc: the check passes, and setup's play-from-disc row says so for an install in its
  load's order. The same model on the old layout: 2,291 reads, 1,186 seeks, 297 s.
  Writing the reordered install from the complete one took 91 s.
- **What is left**: 5 s of margin. The next lever is the index (162 MiB read whole at
  start, on the innermost tracks, about 15 s): on the outer tracks it would take about 7.
  From the local drive the load went from 11.0 s to 11.5 s to the first frame, one run
  each, not a timing; a queued timing compares the two installs warm
  (`warm-load-ordered-install`).
- **How it was checked:** the placement's round trip and a version 1 placement read
  back; the store test (an install copied in a load's order holds the frames the load
  read first, reads every entry as the store does, and a smaller copy of it keeps the
  order and the size planned); the disc order's and the drive's file-cache tests; and
  the devbox's traces above with `nfsh disc check`.

## 2026-12-08: The paint's trim

- **The paint program's selector is the vertex colour's red**, found by reading
  `cs_pbr_carpaint_max`'s pixel program (the branch on its first texture
  coordinate's x at 0.99) against the GT-R's paint section's vertex elements: only
  `COLOUR0`'s red is 1.0 on most vertices and a constant just under (1/255) on the
  rest. The vertex program that would say so isn't in the cars' shader database;
  the original was not run.
- **Drawn in the fragment shader as the program does it**, from the interpolated
  selector: cell ⌊selector × `SwatchNum`⌋ of `trimswatches_da`, read at its centre
  (mip 0), under the livery as the paint is. The swatch atlas rides in the draw's
  first asphalt slot, which a car's paint doesn't use, and its count in the look's
  spare `cut.z`, rather than a new binding. The trim's paint type (its row) is left
  with the paint types. Decided by Claude, pending review.
- **Heat's format 0x14 is taken as 8-bit RGBA sRGB** (decided by Claude, pending
  review): its textures are colour maps (the swatches, UI logos, HUD art, drop
  shadows) while 0x12, the same size a pixel, holds tables and normals; and the
  block formats pair UNORM then sRGB codes (0x36/0x37, 0x42/0x43), which 0x12/0x14
  doesn't settle. A paint without its swatches' atlas stays all paint.
- **Checked headless** (`view 495 --drive --car car_nissan_gtr_2017 --shot`,
  `--camera 3780,83.5,3010,40,-4`, `--orbit 0`, `90`, `200`, against 0.130.0): the
  sills, the window surround and the front intake's surround go from orange to
  black; nothing else changes. The career's own car (a BMW) has no trim vertices in
  view and draws the same.

## 2026-12-08: The car's windows

- **Windows are drawn as `cs_pbr_glass_max`'s pixel program draws clean glass**,
  read from the cars' shader database (no original running): what is behind shows
  through by (1 − (1 − n·v)⁵) × the vertex colour's green × `Ext_WindowTint`, and the
  glass adds what it reflects. The program's transmittance is one grey (o1's three
  channels are one value), so a plain premultiplied blend (`ONE`,
  `ONE_MINUS_SRC_ALPHA`, alpha = 1 − transmittance) draws it, without dual-source
  blending. The windows draw in their own pass after the decals, testing depth but
  not writing it.
- **`TEXCOORD0.y` is taken as the vertex colour's green**, as the paint's selector
  (`TEXCOORD0.x`) is its red; the vertex program isn't in the database. The GT-R's
  windows' green is 0 only on a band at their edge, which then lets nothing
  through: the black frit. Decided by Claude, pending review.
- **The tint is the car item's `WindowTint`, else the vehicle's
  `DefaultWindowTint`**, taken as how much light gets through, as the shader's
  default of 1 is clear glass. Most items say 0.9 and most vehicles 0.6; which one the
  game passes, and whether it maps the value first, would need the executable.
  The item's is taken, and a 0 (traffic cars, bikes) counts as unset. Decided by
  Claude, pending review.
- **Left out**: the dust, dirt, rain and damage layers (nfsh sets none of their
  amounts, so the program's cover is 0); the sun's highlight (the program's lobe
  isn't read, and a sharp Blinn-Phong one over a flat rear window turned the whole of
  it white at midday); lamplight in the reflection. What the glass reflects is the
  sky light nfsh has from the mirrored direction (`ambient_of`) at glass's
  reflectance (0.04 face on, rising with Schlick's term). Decided by Claude, pending
  review.
- **Checked headless** (`view 495 --drive --car car_nissan_gtr_2017 --shot`,
  `--camera 3780,83.5,3010,40,-4`, `--orbit 0`, `90`, `200`, against 0.131.0). The
  windscreen, side and rear windows go from near black to see-through. The seats,
  steering wheel and rear shelf show behind them, darkened by the tint, inside the
  black band at the glass's edge, and the side glass reflects the sky. Nothing else
  changes. Glass without a texture had fallen back to plain grey in the scene's
  packing until it was let through like the other one-colour looks.

## 2026-12-08: The trim's metal

- **The trim reads its metal map as `cs_pbr_opaque_max`'s programs do** (read from
  the cars' shader database, no original running): `swatches_m`'s red is the
  metalness and its green the smoothness, at the swatch's coordinates, and the base
  colour is 0.6 × the swatch's colour. This replaces "metal swatches are drawn as
  their colour" (2026-12-04). Every car shader whose one colour map is `swatches_d`
  and which binds `swatches_m` is drawn so (`M_Opaque_ChromeSmooth_Max` and the
  like); only `cs_pbr_opaque_max`'s programs were read. Decided by Claude, pending
  review.
- **Lit the way the windows are**: a metal diffuses nothing, the rest diffuses its
  base colour; both reflect the sky light nfsh has from the mirrored direction
  (`ambient_of`) at F0 = mix(0.04, base, metal), rising towards the smoothness
  edge on (Schlick's term with the smoothness as its top). The sun's highlight and
  a sharper reflection (Heat's reflection probes) are left out, as on the glass:
  chrome shows the sky's colour, not the world around it. Decided by Claude, pending
  review.
- **The metal map rides in the draw's first asphalt slot**, as the paint's trim
  swatches do, and the look's tint `w` 4 says so; a trim without the map draws its
  swatch's colour as before.
- **Left out**: the wear map, scratches, dirt, dust and rain (all 0 on a clean car,
  which nfsh draws).
- **Checked headless** (`view 495 --drive --car car_nissan_gtr_2017 --shot`,
  `--camera 3780,83.5,3010,40,-4`, `--orbit 0`, `90`, `200`, against 0.132.0): the
  exhaust tips, the chrome strip under the grille and the badge go from flat white
  to the sky they reflect, darker and bluish; under 600 pixels of 921,600 change, and
  nothing else.

## 2026-12-08: The tyres

- **A tyre is drawn as `cs_pbr_tire_max`'s deferred program draws a clean one**
  (read from the cars' shader database, no original running): base colour
  0.6 × (0.0103, 0.0103, 0.0110), no metal, smoothness the metal map's green and
  reflectance half its red (F0 = 0.16 × reflectance², 4% at 1), lit as the trim is
  (the sky from the mirrored direction, rising to the smoothness edge on; no sun
  highlight). The map is the material's `A_Smoothness`, else the shader's
  `shared_tire_01_m`. This replaces "a tyre's rubber is 0.03 grey" (decided by
  Claude, pending review). The forward program (552 instructions) was not read.
- **Left out**: the reflectance's two factors from the vertex (its colour's green
  and 1 − ((`TEXCOORD0`.y + 1) / 2)⁸), whose meaning on the meshes is not worked
  out (taken as 1); the normal maps (`A_normal`, the tread and lettering), the blur at
  speed, the tyrebomb lettering, dirt and dust. Decided by Claude, pending review.
- **Checked headless** (`view 495 --drive --car car_nissan_gtr_2017 --shot`,
  `--camera 3780,83.5,3010,40,-4`, `--orbit 0`, `90`, `200`, against 0.133.0): the
  tyres go darker, with a soft sky sheen where they curve away; 2, 1,084 and 732
  pixels of 921,600 change, all on the tyres.

## 2026-12-08: The paint's type

- **The paint is drawn from `cs_pbr_carpaint_max`'s deferred program** (read from the
  cars' shader database for behaviour, no original running): the paint's row
  (⌊16 × the item's `Material`.x⌋, now read into `Ext_Carpaint_Material`; a trim
  cell's row where the selector says trim) picks how metal its flakes are (none on
  rows 0 and 17, else full; the GT-R's row 3 is full). Read literally (base colour
  0.6 × the paint, metal 1, nothing diffused) the GT-R goes near black, so the
  program's fifth output, 0.98 × the paint with the geometric normal, is taken as the
  paint's diffuse colour under the flakes and a clear coat: diffused 0.98 × the paint
  (× clamp(green² × …, 0.2, 1)), plus the flakes reflecting the sky at metal ×
  0.6 × the paint, plus the coat reflecting 4% face on, all of it edge on
  (Schlick's term, its smoothness 1). How Heat's lighting pass lights the paint (its
  material 195) isn't read. Decided by Claude, pending review.
- **Left out**: the flakes' normal map (`paintnormalarray`, each pixel's normal and
  metal; layer 0's metal averages 0.75, taken as the row's 1), the smoothness the row
  picks (0.6 on the GT-R; nfsh's sky reflection has no blur to take it), the view's
  hue shift (y 0 on every car item: none), the wet coat, dirt, dust, damage and the
  sun's highlight.
- **Checked headless** (`view 495 --drive --car car_nissan_gtr_2017 --shot`,
  `--camera 3780,83.5,3010,40,-4`, `--orbit 0`, `90`, `200`, against 0.134.0): the
  GT-R's orange goes a little deeper, with the sky's sheen on its roof, bonnet and
  boot lid and a lighter shaded flank; 625, 1,239 and 885 pixels of 921,600 change
  by over 1%, all on the paint.

## 2026-12-08: A car's tangent frames and its tyres' normal maps

- **A car's tangent frame is read** (vertex element 0x34 in format 0x19, eight bytes;
  `docs/FORMATS.md`, "Meshes"): the four-byte frame's layout with 16 bits a part,
  worked out from the GT-R's meshes (the flags pick the right axis on 95% of vertices,
  the tangent runs along u within 10° on 91%). The cars were lit by their triangles'
  normals; now they are lit by the art's own, so curved panels shade smoothly.
- **A tyre is bent by its normal map**, `A_normal` (its mesh's shader override's),
  else `cs_pbr_tire_max`'s own `shared_tire_01_regular_n`, at the second texture
  coordinates as the metal map, read as the deferred program reads it (BC5, along the
  frame). No original running: the program was read from the cars' shader database.
- **Left out**: the blurred normal at speed (`Ext_TireBlur`, 0 when still), the
  tyrebomb lettering and dirt, as before. Decided by Claude, pending review.
- **Checked headless** (`view 495 --drive --car car_nissan_gtr_2017 --shot`,
  `--camera 3780,83.5,3010,40,-4`, `--orbit 0`, `90`, `200`, against 0.135.0): the
  GT-R's paint shades smoothly across its flanks and bonnet, the tyres' sidewalls
  take faint rings; 14,342, 12,208 and 16,612 pixels of 921,600 change by over 1%,
  all on the car. The career's BMW (`--orbit 90`) likewise, with no stray patches.
  The city's meshes are unchanged (no 0x19 frames there).

## 2026-12-08: The paint's flakes

- **The flakes are drawn from `cs_pbr_carpaint_max`'s deferred program** (read for
  behaviour, no original running): from row 3 up, `paintnormalarray`'s layer row − 3
  at `TileMultiply` (0.02) × the layer's tiling (the program's immediate constant
  buffer, 45 for layer 0) bends the flakes' normal, and its blue scales the clear
  coat's reflectance. The flakes' metal reflects the sky along that normal; the coat
  and the diffused colour keep the mesh's normal, as the program's fifth output
  keeps the geometric one. Decided by Claude, pending review.
- **The flakes are read at the second texture coordinates** (element 0x22), as the
  vertex program that would say which input feeds `TEXCOORD7`.zw isn't in the
  database: of the paint's four sets, only 0x22 puts a texel at a flake's size
  (0.07 mm; 0x24 would make them 20 cm). Decided by Claude, pending review.
- **Only layer 0 is uploaded** (5.6 MB with its mips, of the array's 56 MB): every
  car item's type is row 0, 2 or 3 (FORMATS "Car materials"), so it is the only layer
  a car item reaches; a trim cell on row 4 or more, which would read another, is
  drawn flat. Format 0x12 is now read as 8-bit unorm, and any array a draw names
  draws as its first layer. Decided by Claude, pending review.
- **Checked headless** (`view 495 --drive --car car_nissan_gtr_2017 --shot`,
  `--camera 3780,83.5,3010,40,-4`, `--orbit 0`, `90`, `200`, against 0.136.0): fewer
  than 35 pixels of 921,600 change at all and none by over 1%. At that distance a
  pixel covers dozens of texels, so the mips average the flakes to flat, and what
  they reflect, nfsh's sky light, changes little with direction. A render with the
  tiling 100 times coarser and the coordinates drawn as colour showed the map and
  the box-mapped coordinates reaching the paint. The flakes will show once the
  paint has the sun's highlight, which is still left out.

## 2026-12-08: The progress page's size

- **The page keeps only the newest release's gallery and fly-throughs**, the ones it
  shows, rather than re-encoding the videos smaller: the 1.54 GB site was 1.3 GB of
  earlier releases' videos and 63 MB of their gallery that `progress_page.py` left in
  its reused output folder and no page linked. Dropping them builds 135 MB (the
  history views, 96 MB, grow about 1 MB a release), so the films keep their
  quality. Decided by Claude, pending review.
- **A page over 800 MB isn't published**: `progress_page.py` exits with an error
  above it, leaving room under Pages' 1 GB limit, so a publish fails here before an
  upload instead of timing out at GitHub. Decided by Claude, pending review.

## 2026-12-08: The engine load takes the car's speed (decided by Claude, pending review)

- **The speed is in m/s**: the shared engine graph's `PhysicsNodeData` `Velocity` goes
  straight into a `ScaleClamp` of 0 to 60 onto 0 to 1, to the fourth power, times 0.5,
  added to `IN_EngineLoad` and clamped to -1..1 before the load's slew (FORMATS "The
  mix"). The wind patch reads the same port and turns it into mph with a ×2.23694 node,
  so the port is m/s; with 60 read as mph the term would be full at 27 m/s, against
  60 m/s (134 mph) here. Settled from the graph, as Heat isn't run. Decided by Claude,
  pending review.
- **The speed is the car's over the ground**, its forward speed and slide together,
  the one the wind takes, and either way: the port is a speed the graph never signs.
  Decided by Claude, pending review.
- **Not taken**: the graph's other use of the same velocity, a `ScaleClamp` of 0 to
  10 m/s onto a received value down to 0, feeding a product elsewhere in the graph, is
  left for the layer it belongs to.
- **Checked**: a unit test of the term (none at rest, -0.5 shut at 60 m/s and above,
  1/32 at 30 m/s, the open throttle held at 1, NaN taken as rest) and a mix test (shut
  at 60 m/s, the accelerating and decelerating layers a quarter against three
  quarters). Not heard: the devbox has no listener.

## 2026-12-08: The police helicopter (decided by Claude, pending review)

The escalation tables' `helicoptervehicletag` now sends the helicopter (`heli.rs`).
Heat isn't run; what the data doesn't say is ruled here.

- **When**: while the escalation level reached has a non-car chaser (the last entry by
  either table, from 117,550, the second half of heat 5); none joins once the pursuit
  is over. Its car is `vehicles/player/ai_helicopter` (a `RaceVehicleBlueprint` with a
  `HelicopterComponentData`), read as a car is, its mesh alone drawn.
- **How it flies**: its `HelicopterComponentData` and `gameplay/ai/helitrait` hold no
  flight values, so: it joins 150 m further back than its place, which is 25 m above
  and 30 m behind the player along its heading; it moves at the player's own velocity
  plus 0.8 times the gap per second, at most 110 m/s (faster than any car, so it keeps
  up), and turns at most 90° a second toward where it goes, the player's heading once
  close. It flies level, through whatever is in the way (no collision). Once the
  pursuit is over it climbs away for 12 s and is parked again.
- **Its rotors**: the mesh's main rotor blur (`RotorBlurred_*`) is a square whose colour
  map's alpha makes it a disc; nfsh's car shading draws it opaque, a dark square over
  the helicopter, so it is left out with the tail rotor's (modelled at the origin, for
  a bone not read) and the slow-motion blades: the blades modelled in its parts are
  drawn, still. Its paint is the car paint shading with no `DefaultPaint` (its item's
  is 0, 0, 0): dark. Its livery, sound (`audio/gameplay/helicopter/nfs20_helicopter_patch`),
  searchlight (`SearchLightComponentData`, a 40° `PbrSpotLightEntityData`) and the
  rotors turning are later steps.
- **Shots**: a race's shot now moves the cars to where its countdown left them, and a
  driven shot keeps a `--camera` given.
- **Checked**: unit tests of its joining, flying in, keeping its place as the player
  drives and turns round, its speed limit and leaving (`heli.rs`), of `Cops` sending
  it at its level (`drive.rs`), of the tables' helicopter level (`heat.rs`) and of the
  rotor blurs left out; the store test reads it as a car; a headless
  `--drive --car car_nissan_gtr_2017 --race d7_circuitrace_01 --cop --night` shot on
  zone 544 with a save carrying 120,000 heat (`NFSH_SAVE`) and `--camera
  5440,80,-640,-20,6` shows it flying in behind the player, its blades drawn. Not
  driven live (no window opened unattended).

## 2026-12-08: The helicopter's sound (decided by Claude, pending review)

- **What plays**: the helicopter's own patch, read as the sirens' is (FORMATS "The
  helicopter"): its eight loops at their trims, distance curves, facing weights, pulses
  and pitches, the 1.5 s fades, the -8 dB settle after 10 s, the output's attenuation
  curve and the low-pass by distance, with the configuration's values over the graph's.
  It sounds while the helicopter flies (following, and climbing away after the pursuit)
  and fades out once it is parked.
- **Simple rules where the data is unread**: the LFOs, which name no waveform, are sines;
  the game input that quietens the wash and closes the low-pass (hash 3587014963, not
  traced to its source) stays at its default 0; `TowardsListenerAngle` is the angle
  between the helicopter's flat heading and the line to the player; the speed its
  pitches follow is its own; the Doppler shift is the sirens' (the configuration's
  `DopplerFactor` 1); the level sits under the engine's by the graph's `Loudness` (82
  against 88), as the sirens' does. Heard mono, as the rest of nfsh's sound, with no
  panning, and the tweet, trimmed to -100 dB, is not decoded.
- **Stereo EA-XAS**: the `_st` recordings are two-channel; their frames were read as
  coming one channel at a time, and the store test checks each decodes to sound, not
  noise (its sample-to-sample step against its level).
- **Checked**: unit tests of the renderer (silent parked, the fade in and out, quieter
  far, the settle, nonsense cues finite), of the helicopter's cue (`drive.rs`: off
  parked, on at its place 39 m off and 40° off its heading, on while leaving), and the
  store tests read the patch and play Heat's helicopter at 40 and 400 m. Not heard live
  (no window or sound device opened unattended).

## 2026-12-08: The helicopter's searchlight (decided by Claude, pending review)

- **What lights**: the helicopter's own spot light, read from its blueprint
  (`SearchLightComponentData` → `LightComponentData` → `PbrSpotLightEntityData`,
  FORMATS "Lights"): white, 550,000 lm over π candela, a 40° cone with no inner cone,
  reaching 100 m, at the helicopter's origin (its transforms are the identity).
- **Simple rules where the data is silent**: the beam points at the player's car
  (its origin) from wherever the helicopter is; it is dark while the helicopter is
  parked, and on while it follows and while it climbs away. Like the lamps it shows
  by night only (lit by the same switch, `lamps_on`), with no shadows, volumetric
  cone or lens flare, as the data turns those off or nfsh doesn't draw them yet.
- **Moving lights in the renderer**: a scene's `moving_lights` (at most four) follow
  the zone's lamps in the same buffer and are summed at every pixel within their
  reach rather than listed in the lamps' grid, so moving one costs a 48-byte buffer
  update a frame (`ZoneRenderer::move_light`, recorded beside the moved instances).
  A light with a value that isn't finite is uploaded dark.
- **The rotors turning** are split off as the next task: they need the blades as
  pieces of their own, which this change doesn't touch.
- **Checked**: unit tests of the aim (dark parked, on the car while flying, from its
  place on the helicopter, within its reach, dark with nothing to aim at; `heli.rs`),
  of the moving lights' place in the buffer and a light gone wrong (`lamps.rs`), a
  real-device draw of a moving light lighting a square, turned away, gone wrong and
  back (`tests/draw.rs`), and the store test reads Heat's searchlight (and none on a
  car). A headless `--drive --car car_nissan_gtr_2017 --race d7_circuitrace_01 --cop
  --night --orbit 100` shot with a save carrying 120,000 heat, against the same shot
  with the beam off, shows the car and road lit from behind (up to 57 of 255 brighter)
  by the helicopter flying in 80 m off at the countdown's end. Not seen live (no
  window opened unattended).

## 2026-12-08: The helicopter's rotors turn (decided by Claude, pending review)

- **Which parts**: its mesh is composite, each vertex on a part (FORMATS "The
  helicopter", "Its parts"). The main rotor's hub and blades (parts 1 to 3) and the tail
  rotor's blades (6) are taken out of the model and drawn as two pieces of their own;
  the body and the rest stay one. Each piece goes where the blueprint's
  `PartComponentData` places its part: the tail rotor, modelled at the origin, now sits
  at the tail's end instead of inside the cabin.
- **About what**: no bone or pivot is read; each rotor turns about the middle of its
  own vertices' box, on the box's thinnest side (the main rotor about its up, through
  the mast; the tail rotor about its side).
- **How fast**: the main rotor at 560° a second, the rise of the blueprint's looping
  one-second `RotationY` curve (its flat tangents and the 200° jump at each loop are
  not copied: it turns steadily); the tail rotor five times as fast (Heat's data gives
  it no rate; a real tail rotor turns about five times as fast as the main one). Both
  turn while the helicopter flies, and stand still when it is parked.
- **Still left out**: the blurred discs and slow-motion blades (shading their alpha is a
  later task), and the livery.
- **Checked**: unit tests of the split by part (`mesh.rs`), of a rotor's axis and hub
  and its turning about them, and of the rotors turning only while it flies
  (`heli.rs`); `nfsh mesh` lists the helicopter's parts as above. Two headless
  `--drive --car car_nissan_gtr_2017 --race d7_circuitrace_01 --cop --night` shots on
  zone 544 (a save at 120,000 heat, `--camera 5440,80,-640,-20,6`), one built with the
  rotors held still, show the same body with its blades at another angle, and the tail
  rotor on the tail. Not seen live (no window opened unattended).

## 2026-12-08: The helicopter's rotor blurs and its livery (decided by Claude, pending review)

- **Its livery was already worn**: the handoff took its dark look for a missing paint
  (its item's `DefaultPaint` is 0, 0, 0). Its body's shader, `hs_pbr_paint_max`, is
  the helicopter's own, not the cars' paint: it names its livery as its own `Diffuse`
  (`helicopter_coplivery_d`, white with dark blue POLICE bands) and reads no
  `DefaultPaint`, and nfsh already draws that map (FORMATS "The helicopter"). It
  looks dark in the night shot because it is seen from below, against the sky, lit by
  the street lamps; seen from above it is its white and blue. Its `Smoothness` (0.87)
  and `MetalMask` are not read yet (drawn as a plain colour map).
- **The blurs**: `hs_pbr_rotor_max`'s materials name a colour map alone, its alpha
  what is seen of the blur. Heat isn't run, and the shader program's blending isn't
  read, so they are drawn as the data's alpha says: a new `Shading::Blend`, the map's
  own colour, lit, blended by its alpha in the decal pass (after everything opaque,
  writing no depth), with the vertex colour unread. A cut-out was not used: the main
  disc's alpha is about a quarter almost everywhere, so a cut at a half would leave
  nearly nothing.
- **Which and when**: the main rotor's blurred disc (`RotorBlurred_*`, on part 1)
  turns with the main rotor's piece; the tail rotor's (`TailRotorBlurred_*`, part 5,
  modelled at the origin) is a piece of its own at part 5's placement (0, 1.685,
  -9.285, 1.4 cm off the tail blades' part 6) turning at the tail rotor's rate. Both
  are drawn whenever the helicopter is, beside the turning blades: nothing in its
  blueprint switches blades and blurs by speed (its health states and parts only
  place them). The slow-motion blades (`RotorSlowmotionBlur_*`, part 3) stay left out:
  by their name they are for slow motion, which nfsh has none of.
- **Checked**: unit tests of the rotor shader's look and the slow-motion blades left
  out (`scene.rs`), and a real-device draw of a blended square (opaque texel in its
  own colour over grey, a clear one leaving the grey whole, a black vertex colour
  weighing nothing; `tests/draw.rs`). The headless `--drive --car car_nissan_gtr_2017
  --race d7_circuitrace_01 --cop --night` shot on zone 544 (a save at 120,000 heat,
  `--camera 5440,80,-640,-20,6`) sees the disc nearly edge-on, faint, no dark square;
  the same shot from above (`--camera 5440,130,-640,-20,-25`) shows the disc
  see-through over the road, its hub ring and dark streaks, with the blades turning
  in it. Not seen live (no window opened unattended).


## 2026-12-08: A burst tyre heard and seen (decided by Claude, pending review)

A tyre burst by a spike strip now plays its deflate, plays the reinflate when it is
whole again, and its wheel sinks onto its rim (`frostbite::burst_sound`,
`effects::Effects::strike`, `drive::flats`; FORMATS "Burst tyres"). Heat isn't run:
all of it is read from the burst-and-reinflate patch and the cars' rims.

- **What the patch says**: the racer's configuration plays the deflate at 0 dB and
  the reinflate at −3 dB, each once per event, each at a pitch drawn at random from 1
  to 1.2 on every start; the deflate picks one of its 5 variations at random, never
  the last one again. nfsh reads those numbers and assets from the store, not
  constants.
- **When**: one deflate per tyre burst (the rear meeting the strip after the front
  is a second one), one reinflate per tyre whole again (15 s later, `REINFLATE`). Only
  the driven car's own tyres are heard; at most 4 of each start in one buffer.
- **How loud**: 0 dB is played at a blow's impact at full voice (`BLOW_LEVEL`, 0.8 of
  full scale): the patch's loudness (80) is the default every patch has, so nothing
  ranks it against the blows.
- **The wheel on its rim**: a burst wheel sinks by 0.8 of its sidewall (the tyre's
  radius less the rim's: `RimsItemData`'s diameter, which every dealership car has;
  the GT-R's 0.34 − 0.254 m, so 6.9 cm), treated in the suspension as ground that
  much lower under that corner: the wheel drops the full amount, the body leans onto
  it on its spring (about two thirds of it at rest). The 0.2 left is the flattened
  rubber under the rim; the data has no flat tyre's shape. The tyre mesh isn't
  squashed: its bottom sinks into the road by that much.
- **Not done**: the burst's effect (`fx_spikestrip_hit`, the rim sparks: nfsh has no
  particles yet) and the chase camera's shake (`chasecamera_bursttiresshake`, a logic
  prefab whose wiring isn't read yet), both in the later file; the cops' spike lines
  and cops bursting their own tyres, as before.
- **`nfsh view --drive --burst`** starts the car with its left tyres burst; a shot lets
  it settle 2 s first.

Checked: a store test decodes the 5 deflates and the reinflate (stereo mixed down,
each a fraction of a second to a few seconds) and reads 0 dB, −3 dB and 1 to 1.2;
every dealership car's tyres sit round a rim of 0.15 m or more; unit tests (a burst
plays one deflate per tyre in the patch's pitch range, never the same variation twice
running in 200 bursts, the reinflate once whole, nothing otherwise; a burst counted
once and its reinflate once; the GT-R's sag, the burst wheel down by it and the body
leaning onto that corner, all back once whole). Headless: `view 544 --drive --car
car_nissan_gtr_2017 --race d7_circuitrace_01 --orbit 120 --burst --shot` against the
same shot without `--burst`: the car sits lower on its left side, its sill nearer the
road and its wheels sunk to their rims. Not heard live (no sound device opened
unattended).

## 2026-12-08: The cops' radio on roadblocks (decided by Claude, pending review)

A roadblock raised, hit or avoided is now called in on the cops' radio, said as Heat's
own sentences (`frostbite::cop_radio`, `radio.rs`, `roadblock::Call`; FORMATS "The cops'
radio"). Heat isn't run: the events, sentences, lines and how a line is chosen are read
from the sentence database, the language's sentence file and each wave asset's res.

- **Which event**: a roadblock raised says its kind's `…_SETUP`, touched its `…_HIT`,
  passed untouched its `…_AVOIDED` (static `ROADBLOCK_STATIC_*`, smashable
  `ROADBLOCK_PROPS_*`, spike strip `ROADBLOCK_SPIKE_STRIPS_*`), each once per approach.
  A smashable one touched is called in a second later (`HIT_VERDICT`): `…_HIT_SLOWED`
  when the car has lost half its speed since it touched (`SLOWED`), else
  `…_HIT_STILL_GOING`; the data has the two events, not when Heat sends which. A spike
  strip is one hit however many tyres it bursts.
- **Not said**: `ROADBLOCK_STATIC_SETUP_ADDITIONAL` (a second static roadblock; nfsh
  raises each spot alone) and `ROADBLOCK_SPIKE_STRIPS_HIT_LOUDHAILER` (the loudhailer
  needs its own patch, `vo_loudhailer`), nor the radio's own patch (the sentence
  database's `SentenceSoundPatchMapping`, by `patch_mapping_ID`) or its
  `PursuitRadioOn`/`Off` messages: the lines play as recorded.
- **Who says it**: each raised roadblock rolls its patrol car, 1 to 4 (the lines'
  `patrol_car_ID` takes 4 values), kept for its hit or avoidance and the unit's
  confirmation in its setup; `day_or_night` is the drive's (1 night, 2 day, as the
  parameter's enum names them); `city` is 1, the city's dispatch lines (nfsh doesn't
  know a highway from a street; the highway patrol's are 2).
- **Which sentence and line**: a sentence of the event drawn at random (every roadblock
  sentence has probability 100, priority 1), among those whose every wave has lines for
  the keys at its first level (so the highway patrol's aren't said in the city), else
  among those with lines at any level; in each wave a line drawn at random from the
  first level that has any (the full key, then one key fewer, as the res orders them),
  never the same line twice running.
- **Heard**: one sentence at a time at 0.6 of full scale (`LEVEL`), mono, not placed:
  it is the radio. Sentences wait their turn, at most 2 (the oldest give way), and one
  not begun 4 s after it was called in is dropped (`STALE`). A thread of its own picks
  and decodes each sentence (EA layer 3, 2 to 6 s), so neither the frame loop nor the
  sound thread waits on it. The banks are read when the speaker opens with roadblocks
  about, about 20 MiB of compressed lines kept; a line is decoded when it is said.
- **Language**: the first, in nfsh's order, whose sentence file and lines the store
  holds: English on the devbox.

Checked: a store test reads the 10 roadblock events' sentences and decodes every line
of the 17 wave assets they name (the silences and confirmations among them), finds lines for each of the 4 cars by night and day for
every event, and the city's setup sentences only; unit tests (a chunk split into its
streams, lines selected by car and time with the fallback, a sentence said never
repeating a line, a bad res refused; each roadblock called in once on setup, once on a
hit held for many ticks, once avoided for each kind, a smashable hit by whether it
slowed the car, a spike strip once for two bursts; sentences played whole one after
another with stale ones dropped, a line resampled to the output). Not heard live (no
sound device opened unattended). Which spots each heat raises (the
`TaggedRoadblockProviderEntityData` wiring) stays in the later file.

## 2026-12-08: Roadblocks by heat group (decided by Claude, pending review)

Which roadblock spots each heat raises now comes from Heat's wiring, not every spot
from heat 1 (as "Roadblocks" had it). Heat isn't run: it is read from the level's
roadblock schematics, the sub world `levels/mainlevel/roadblocks`' links and the
escalation tables (FORMATS "Roadblocks").

- **The data**: each of the 379 spots is fed by one `TaggedRoadblockProviderEntityData`
  whose one `GroupTags` entry is `roadblockgrouptag_heat5` (154 spots), `_heat7` (81),
  `_heat8` (27) or `_heat9` (117). Escalation entry *n* lists `heat1` to `heat<n>`, by
  day and by night. So a heat 5 spot is rolled for from level 5, a heat 9 one at level 9
  alone; below heat 5 no roadblock rises. The kind's chance is unchanged (night 0.1 or
  0.2, day 0).
- **The rule**: a spot is rolled for at a level whose entry lists its provider's tag.
  That the entry's list gates its providers is our reading of the names (the escalation
  logic isn't in the data read); the tags line up with the entries one to one, so it is
  the simplest reading that uses them.
- **Unwired**: a spot no provider feeds, or every spot when the wiring can't be read
  (said on stderr), may rise at any level, as before; Heat's data has none. A provider
  with several tags would take its first; none has more than one.
- **The untagged provider** that links to the 13 tagged ones (fed from the sub world's
  interface) is left out: it feeds no spot itself.
- **`view --roadblock`** still raises every spot rolled for, at any heat, to look at
  them.

Checked: a store test (every spot wired; 154, 81, 27 and 117 spots in heat 5, 7, 8 and 9's
groups, none below; each night and day level from 1 to 9 raising exactly the groups up
to its own); unit tests (a group raised only at the levels listing it, by night or day,
not past the table, an unwired spot at any level; a heat 5 spot certain by its chance
left down at levels 1 and 4, raised at 5 and 6). Not driven live (no window opened
unattended; a pursuit reaching heat 5 headless isn't scripted).

## 2026-12-08: The cops' radio in the pursuit (decided by Claude, pending review)

The pursuit's moments are now called in on the cops' radio as Heat's own sentences, as
roadblocks were in 0.146.0 (`radio.rs`'s events, `drive.rs`'s `Cops::take_calls`;
FORMATS "The cops' radio"). Heat isn't run: which event fits which moment is read from
the events' names and their lines; when Heat sends each is nfsh's call.

- **When**: the pursuit's first tick says `PURSUIT_START_GENERIC`; the cops starting to
  search (the pursuit's search phase) `SEARCH_STARTED`; a cop back in range while
  searching `PURSUIT_START_AFTER_SEARCH`; busted `BUSTED_GENERIC`; escaped
  `ESCAPED_GENERIC`; cars joining in one tick `PATROL_CAR_ARRIVED` once, in the last
  one's voice (not the pursuit's first cars); a cop wrecked `PATROL_CAR_DISABLED` in its
  voice; the helicopter sent `HELICOPTER_DISPATCHED`, within 30 m of its place over the
  player `HELICOPTER_ARRIVES` (`heli::ARRIVED_WITHIN`, a fifth of the 150 m it flies
  in), leaving `HELICOPTER_DEPARTS`. Each once at its moment.
- **Who**: each cop speaks with one of the four patrol car voices by its own number
  (`radio::voice`: 1 to 4 in turn); the pursuit's own calls and the helicopter's are the
  lead unit's, the first car's. `lead_unit_ID` takes the same value as `patrol_car_ID`.
- **Not said**: the place and car lines. The sentences naming a direction, location,
  street, district or vehicle are keyed by tables nfsh doesn't follow (FORMATS "Keys
  through a table"), and nfsh has no district or street names for the player's place;
  they are left out before their lines are read (about 60 MiB), so every event keeps
  only its generic sentences. Nor `LOST_PC`, `BUSTING`, `ESCALATION`, the ram and
  collision events, which need moments nfsh doesn't have yet (later file).
- **Fixed on the way**: the radio read German lines for the roadblocks' and pursuit's
  shared waves (one partition for every language): each wave is now its language's own
  by path, and the store tests check every bank is English's. Levels with more groups
  than rows (sparse keys) are read.
- **Loaded**: the radio is read whenever there are cops, the roadblocks' events added
  when there are roadblocks: about 21 MiB of compressed lines for the pursuit.

Checked: a store test reads the ten events' sentences in English, decodes every line,
says each for every car by night and day, the night's start with the night line;
unit tests (a key through a table passed over, more groups than rows; each moment
called in once: start, search, found, search, escaped, then silence; busted; a car
joining in its voice; a wreck; the helicopter sent, arriving and leaving). Not heard
live (no sound device opened unattended).

## 2026-12-08: The exhaust noise tiers (decided by Claude, pending review)

The engine's exhaust noise now follows the patch's tier switch
(`crates/frostbite/src/engine_patch.rs`'s `NoiseTiers`, `audio.rs`, `crates/nfsh/src/engine.rs`;
FORMATS "The noise tiers"). Heat isn't run: the switch was traced from the shared graph
with the same throwaway tracer over `nfsh ebx` as the one-shots, and the recordings, the
control's parameters and the crossfader's groups are the GT-R's configuration over it.

- **The stock car plays its own noise**: the control is the tier parameter plus a fifth
  of another, and neither the GT-R nor its ancestors set either, so it is 0, the first
  group: the car's own `accel/decel_exh_noise` at full weight, as nfsh already played.
  What sets them in Heat (an exhaust part, likely) is game code; nfsh plays 0 until the
  garage's customisation offers one (the later file).
- **The crossfade, a reading**: Heat's `MultiCrossfaderGroup` semantics aren't in the
  data. nfsh takes a group as full at its `FadeBegin`, crossfading linearly with the
  next one to its `FadeEnd` (the GT-R's groups meet: 0, 0.5, 1) and holding the last
  above its begin, rather than fading the race tier out to silence by 2. The graph's two
  voices (the two loudest tiers, kept on their tier by `SimilarOrder`) are played as
  every tier at its weight: with neighbouring groups at most two weigh anything, so it is
  the same sound.
- **Read only when played**: a tier at weight 0 isn't read; the stock GT-R loads no ramp
  (four Octane assets of about a third of a megabyte each, kept off the load). `read_octane` reads
  one by name for when the tier changes.
- **Octane 2.0**: the ramps are `Gnsu20` assets, the 2.1 layout with flags 0; the parser
  takes both.

Checked: a store test reads the GT-R's tiers (control 0, weights 1, 0, 0; its own two
recordings and the four ramps by name; the groups 0..0.5, 0.5..1, 1..2), finds the ramps
unread in its engine sound and decodes each (over 300 grains at 48 kHz, 1,000 to 6,000
rpm and more); unit tests of the weights (between neighbours, held at the ends, NaN, no
groups, a recording's weight) and of the engine playing two tiers three to one a quarter
of the way across. Not heard live (no sound device opened unattended).

## 2026-12-09: The exhaust customisation (decided by Claude, pending review)

The garage sets each owned car's exhaust customisation, saved in the career and taken by
the engine sound when the car is driven (`crates/nfsh/src/garage.rs`, `career.rs`'s
`Exhaust`, `view.rs`'s `exhaust`; `crates/frostbite/src/engine_patch.rs`'s
`EXHAUST_CUSTOM`, `exhaust_stock`, `NoiseTiers::set_timbre`; FORMATS "The exhaust
customisation"). Heat isn't run: the item is read from its data.

- **Heat's item is four tweakables**: no customisation item in `gameplay/customization`
  holds the exhaust's sound (that folder only unlocks the visual exhaust); a search of
  every ebx for `ExhaustCustom` finds `audio/system/tweakables/exhaustcustom_overrun`,
  `_timbre`, `_tone` and `_resonance` (floats, default 0) and the menu's mixer. Their
  names hashed are the shared engine graph's inputs `IN_ExhaustCustomOverrun`,
  `…Timbre` (the noise tiers' "fifth of another", now named), `…Tone` and `…Resonance`,
  each scaled from 0..1 in the graph, so nfsh's settings run 0 (stock) to 1.
- **Ten steps each**: the slider's steps are in Heat's UI (Rime), not read. Tenths, the
  value saved as steps (`exhaust CAR 10 0 3 0`, stock left out, a car sold forgotten).
- **What is heard**: the overrun goes to `Engine::set_overrun` (the pops and backfires,
  0.149.0's one-shots); the timbre moves the noise tiers' control by up to 0.2, so at the
  top the sport ramp plays at 0.4 beside the car's own at 0.6 (the race tier needs the
  unnamed tier parameter, which the timbre doesn't reach). The sound is read once, when
  the drive starts, at the car's setting, so only the tiers it plays are read; changing
  it in the garage applies to the next drive (the garage and the drive are separate
  modes), so `read_octane` isn't needed mid-drive yet.
- **Tone and resonance are kept, not heard**: traced from the graph, the tone (squared)
  moves a cascade of EQ bands and a low shelf between 200 and 600 Hz and their
  amplitudes, and the resonance (to the 0.3) a delay line's time, a feedback send and a
  low-pass's cutoff (500 to 2,000 Hz). nfsh's engine has no EQ or delay stage yet; they
  are saved now so the garage needn't change when it does (the later file).
- **Keys**: Tab picks the setting, Left and Right step it; on a gamepad West (X,
  square) and the d-pad's left and right. Each step is saved at once, as Enter is.
- **No career**: a drive without a career, or a car without a line, plays Heat's stock,
  the tweakables' defaults.

Checked: a store test reads the four tweakables' defaults (all 0) and the GT-R's sound
at timbre 1 (control 0.2, the sport ramps read, the race ones not); unit tests of the
hashes, of `set_timbre` (clamped, NaN stock), of the save (round trip, stock and sold
forgotten, bad lines refused, a car not owned forgotten) and of the garage (stepped,
held at stock, round the settings, saved, none on an offer). Not heard live (no sound
device opened unattended).

## 2026-12-09: The exhaust's tone and resonance (decided by Claude, pending review)

All four exhaust settings are now heard: the tone, resonance and timbre's filters run
on the engine's exhaust (`crates/nfsh/src/exhaust_fx.rs`, `engine.rs`'s `Bus` and
`set_custom`; `crates/frostbite/src/engine_patch.rs`'s `ExhaustFilters`; FORMATS "The
exhaust customisation"). Heat isn't run: the stages, their wiring and the car's values
are read from the shared graph and the GT-R's patch.

- **Where they sit**: the graph's audio routing is read from its voices and sends. The
  tone's EQs are on the exhaust's tone voice (its tone layers and idle renders), the
  timbre's shelf and gain on the exhaust noise's voice, the comb on the voice both feed;
  the engine and intake recordings are left alone. nfsh classes a recording by its name
  (`exh`, `noise`). The one-shots (pops, backfires) stay outside the filters: their
  voices take another path that is not traced.
- **Standard forms**: the peaks and shelves are the audio EQ cookbook's biquads; a shelf
  the graph gives no Q is a Butterworth one (0.707), as is the comb's 2nd-order
  low-pass. Cascading EQ mode 1 is read as a peak (Q 6 as given).
- **The tone's shelves and gain are left out**: read literally, the graph cuts with a
  low shelf at twice the fundamental and a high shelf at 11 times by the six peaks' sum
  (88 dB on the GT-R) and adds as much back with a gain after. With standard shelves
  that buries the band (about 40 dB down at the third harmonic) or, with the gain,
  raises it 88 dB: neither can be meant, so the modes 4 and 5 (read as the shelves) or
  their amplitudes mean something not yet understood. Since the cut and the gain are
  equal and opposite, both are left out and the six peaks play (9 to 18 dB at Q 6 on
  the GT-R). The tone's level switches on at 0.05, as the range mapper does, so every
  tone step from 0.1 plays the peaks; the steps move the fundamental.
- **The comb**: what the resonance's voice puts out is fed back, delayed by the comb's
  period, low-passed and shelved, at the feedback (0.707 at most, held under 0.95), with
  the delay read with linear interpolation; Frostbite's feedback send may add a block's
  delay, not modelled. The voice's gain before it (the resonance's trim, the timbre's
  fifth) is applied.
- **Timbre's mixer value**: the noise's gain is multiplied by a mixer's value
  (`MixerReceiveEntry`, not read); read as 1.
- **Clicks**: a change of setting keeps each filter's state (only the coefficients move);
  settings change between drives today, so this is for safety.

Checked: unit tests of the filters (untouched at stock, the third harmonic's peak up by
its 16 dB with the sound well below the fundamental unchanged, the timbre's 11.5 dB on
the noise above the shelf, the comb's tooth louder than between its teeth, bounded
through changes and bad numbers) and of the engine (the exhaust untouched at stock and
lifted at tone 0.1, an engine recording untouched at 1); a store test reads the GT-R's
ranges (115 to 500 Hz, the boosts, the comb's 100 to 400 Hz, its cutoff and feedback).
Not heard live (no sound device opened unattended).

## 2026-12-09: More of the pursuit on the cops' radio (decided by Claude, pending review)

The cops' radio now calls in more of the pursuit's moments, after "The cops' radio in
the pursuit" (FORMATS "The pursuit's later moments"). Heat isn't run: which event fits
which moment is read from the events' names, their lines and the banks' keys; when and
how often Heat sends each is nfsh's call.

- **The busting**: the player entering the busting band says `BUSTING`; the busting
  run back down to nothing without a bust, `BUSTING_FAILED`; held again, `BUSTING`
  again. In the lead unit's voice.
- **A heat level up**: `ESCALATION`, once per level, the lead unit's (by the pursuit's
  heat level, `Pursuit::level`).
- **A car lost** (`LOST_PC`, by `lost_reason`): a chasing cop more than the range
  (150 m) from the player while the nearest is within it calls itself lost, fallen
  behind (1), once until it is back within half the range. nfsh's cops don't leave the
  chase by falling behind, so this is the moment that fits. A wreck alternates: the
  night's odd takedowns stay `PATROL_CAR_DISABLED`, the even ones are `LOST_PC` taken
  out (2), in the wrecked car's voice; both at once would say the same thing twice.
- **Collisions**: a new contact with a cop at 5 m/s (18 km/h) or more is called by its
  blow (`collision_call`): a front smash `COLLISION_COP_HEAD_ON`, a side slam
  `COLLISION_COP_SIDE`, the player's front into the cop's side or rear
  `COLLISION_PLAYER_TO_COP_AGGRESSION`, the cop's front into the player
  `COLLISION_COP_TO_PLAYER_AGGRESSION`; a glancing blow isn't. In the hit cop's voice.
- **Health low**: a cop whose health falls under 30% of its full health without being
  wrecked says `COLLISION_HEALTH_LOW_COP`, once while it chases, in place of that
  hit's collision call.
- **Rate**: the side calls (collisions, a car lost behind) keep `CHATTER_GAP`, 6 s, from
  the last side call; one waiting for the gap is dropped (a car lost behind tries again
  next tick). Health low ignores the gap but restarts it. The moments (busting, a level
  up, wrecks) are each said once when they come. The radio's own queue still drops
  stale sentences and keeps two waiting.
- **Not said**: the ram, PIT, side slam, block and kill switch attempts (nfsh's cops
  only chase), the player's health (nfsh doesn't track it in the pursuit), traffic and
  world collisions, and the place lines (no district or heading names for the player's
  place: later file).
- **Loaded**: about 24 MiB more compressed lines, read with the pursuit's whenever
  there are cops (45 MiB with the first ten events).
- **Fixed on the way**: a cop's blow was read with the contact's normal turned the
  wrong way (`Contact::normal` already points from the second car, the cop, to the
  first), so a rear-ending counted as `RearEndInstigator` and a head-on as `General`;
  the damage graph's kinds and the calls now follow the hit.

Checked: a store test reads the nine events' sentences in English, decodes every line,
says each for every car by night and day with each lost reason, and finds `LOST_PC`'s
generic line alone for reason 0, with the fall-behind or take-out line for 1 or 2;
unit tests (each blow kind's call; busting, its failing, busting again; busted after
busting; a level up once; a car lost behind once until back; a hit inside the gap not
called and one after it called by its blow; health low once; the second wreck taken
out). Not heard live (no sound device opened unattended).

## 2026-12-09: A burst tyre shakes the chase camera (decided by Claude, pending review)

A tyre bursting while driving now shakes the chase camera, as Heat's
`ChaseCamera_BurstTiresShake` prefab wires it (`frostbite::camera_shake`, `shake.rs`,
`Driving::chase`; FORMATS "The chase camera's shake"). Heat isn't run: the wiring was
read from the prefab and from the race chase camera that places it, and every number
is read from the store.

- **When**: any of the driven car's four wheels bursting (Heat wires all four
  `OnBurstTire`s to the prefab), each burst restarting the 0.1 s hold, so the rear
  tyres meeting a strip after the front keep it on. A car started with burst tyres
  (`--burst`) isn't shaken: that's a start state, not a burst. Cops' and rivals'
  bursts don't shake the player's camera.
- **How**: the hold's flag, as 0 or 1, is eased by the damper's 0.05 s as an
  exponential approach (the damper's curve isn't in the data); its
  `DeadZoneTimeThreshold` (0.1333) and the unnamed event the gate sends it are not
  modelled. The noise is a smooth 1D gradient noise per axis at the prefab's 30 Hz, one
  octave (roughness weighs further octaves), peak 0.2 taken as metres on the camera's
  target; the target's move across the view turns the camera (yaw and pitch, the
  target at the chase camera's 7.4 m), along the view it changes nothing. About 1.5
  degrees at most; the shake lasts about a quarter of a second.
- **Still otherwise**: the scale is set to exactly 0 once settled, so a drive without
  a burst puts the camera exactly where the car's chase does.
- **Not done**: the burst's effect (`fx_spikestrip_hit`, the rim sparks): nfsh has no
  particle system yet; left in the later file.

Checked: a store test reads the prefab's values (0.2 m on each axis, 30 Hz, 1 octave,
roughness 0.01, hold 0.1 s, damp 0.05 s); unit tests (a burst shakes near full scale
within its 0.2 m and is still again within a second; a second burst holds it on;
the noise smooth, within -1 to 1 and repeating; the camera turned toward the moved
target by under 2 degrees; a drive's camera shaken after a burst, not for one before
it, and exactly the car's chase once settled). Headless: the `--burst` shot is
unchanged by this (no burst while driving), checked by comparing it against 0.152.0's.

## 2026-12-09: The cops' radio names where the player is (decided by Claude, pending review)

The cops' radio now says the place lines the earlier entries left out ("The cops'
radio in the pursuit", "More of the pursuit on the cops' radio"): the player's heading
and the district or location they are in (FORMATS "Keys through a table", "Where the
radio says the player is"). Heat isn't run: the keys' tables, the places' outlines
and which tag each outline is are read from the data; the compass and when the
location update is said are nfsh's call.

- **The keys' tables followed**: a key through a table selects its group by the
  value's place in the table (entries are offsets from the key's first value). A
  sentence is left out, its lines unread, only when a wave is keyed through a table
  nfsh gives no value: the street (`road_ID`; the road tags have no `HashId` and
  nothing found places them) and the car's make (`vehicle_ID`, not the place lines'
  task: later file).
- **The place**: each call carries the player's heading and district and location
  (`Cops::place`, from the car the last tick met). The district and location are
  Heat's own outlines joined to their voice-over tags by `world_spatialdistricts`'s
  link connections: the one holding the car, else the nearest within its
  `PerimeterSize` (50 m), else none. The heading is the nearest compass point of the
  way the car goes (backwards in reverse), with east at +z and north at -x, read
  from where the districts lie (Westside west of Downtown, the cape and the port
  east, the Keys south); no compass was found in the data, so this is inferred.
- **Said**: the sentences naming a place are chosen among the generic ones when the
  place has lines (each event's own sentence weights aren't followed, as before);
  falling back never names a place a wave wasn't selected for, so with no district
  or location (or by night, for the start) only the generic sentences are said. The
  busting run out (`BUSTING_FAILED`) is told as Heat's location update when the place
  has lines: the unit's `BUSTING_FAILED_LOCATION_UPDATE_P1`, then `…_P2`, dispatch
  asking and the unit answering with its heading and place, said as one; else as
  before. The found-again and search-started calls gain their place sentences too.
- **Loaded**: about 46 MiB of compressed lines for the pursuit's first ten events
  (21 MiB before), plus the moments' 24 MiB, read whenever there are cops; the
  places themselves are 33 outlines, read with the cops.

Checked: a store test reads the 18 districts and 15 locations, finds Downtown's and
Westside's map labels in their districts, and their tags span a location bank's
table; one says the pursuit's start by day and the location update for every place
and heading, the heading's own recordings each time, nothing placed by night's start
or with no place; unit tests (a key through a table selecting by its place, a table
that doesn't rise refused; a place holding a point inside or within its perimeter;
the compass; a call naming the heading, district and location, backing up; the
busting run out told as the location update). Not heard live (no sound device opened
unattended).

## 2026-12-09: The cops' radio names the player's car (decided by Claude, pending review)

The pursuit's start now names the car's make, the last part of it left unsaid ("The
cops' radio names where the player is"; FORMATS "The car the radio names"). Heat isn't
run: which label a car has and how the key's table holds it are read from the data.

- **The car's label**, never a hand-made list: the first `VoiceOverLabel` its vehicle
  partition's `RaceVehicleEntityData` names through `VoiceOverInfo`, read with the car
  (`vehicle::Car::voice`) and carried to the radio with the place (`Place::vehicle`,
  `Cops::vehicle`). `vehicle_ID` takes its `NameHash` with the top bit clear: 96 of
  the 102 labels match the table that way, and the two entries left over are hashes
  of names no label has; nothing else was found that matches.
- **A car not in the table keeps the other sentences**, as a place with no lines does:
  a wave keyed through a table counts only at its first level, so the make is never
  said for a car it wasn't recorded for. The base GT-R (`Nissan_GT_R`) is one: Heat
  recorded the Nismo's name, not its. So are bikes and any car whose label can't be
  read.
- **Said**: by day after the heading and place, by night on its own, as the data's
  sentences are; among the sayable sentences, picked uniformly as before.
- **Loaded**: `vpursuit_start_vehicle` holds every car's lines, 23 MiB of the
  pursuit's 66 MiB of compressed lines, read whole whenever there are cops (off the
  frame loop, on the radio's thread). Trimming it to the driven car's lines is a later
  task.

Checked: a store test reads the BMW's and the GT-R's labels from their vehicle
partitions, finds the BMW in the 98-entry table and not the GT-R; the BMW's make is
said by day after a place and by night alone, the GT-R's and no car's never; the
pursuit's 19 start sentences are all kept and decoded. A unit test passes the car's
label through `Cops::place` with and without a place. Not heard live (no sound device
opened unattended).

## 2026-12-09: Parked cars (decided by Claude, pending review)

The streets get their first traffic: Heat's parked cars (FORMATS "Parked cars"), the
step before cars driving the roads. Heat isn't run: the spots, cars and palettes are
read from the data; where it doesn't say, nfsh picks as below.

- **Where**: every `ParkedCarLocatorEntityData` of the five district layers, the
  nearest 32 within 400 m of the driven car's start, over ground the drive
  loaded; none farther, so a long race's route has them near its grid alone. Placed
  once at the start, with the car (streaming them with the zones comes with moving
  traffic).
- **Which car**: the one a spot's tag names, by the tag's words (`bmw_128i` in
  `car_bmw_128i_2009`); a spot with no tag (439 of 461), or the garbage truck's (no
  traffic item), parks one of Heat's ten traffic cars picked by its locator's GUID, each
  as likely. Where Heat picks for an untagged spot isn't in the partitions read; the
  traffic manager's own tables, when found, replace this.
- **Which colour**: one of the car's palette entries, picked by the GUID at their
  `Probability` weights; the entry's `Material` isn't read (its four values aren't the
  item's `Material` row the paint shader takes), so the paint's type stays the item's.
  The spot's dirt, dust and wear aren't drawn yet.
- **Solid, and holding**: the driven car meets each as it meets a car
  (`collide_cars`), the parked one ten thousand tonnes and put back where it stood, so
  it stops the car as a wall does. Heat's are shoved; pushing them (and the cops and
  rivals meeting them) is a later step.
- **The road graph for moving traffic** wasn't found: `levels/mainlevel/roadnetwork*`
  are empty layers in the shipped data (no res or chunk in their bundles), though the
  executable names `RoadNetwork*`, `RoadLane` and `WorldSplinesRoads` types; finding
  where Heat's lanes are stored is the next traffic task.

Checked: a store test reads the 461 spots (20 naming a traffic car) and every traffic
car's palette (the BMW 128i's 44 entries of weight over 0); unit tests pick a tagged
spot's car, spread the untagged over all ten, pick colours at their weights, keep the
nearest 32 within reach, and stop a car against a parked one that holds. Seen headless
(`--drive --shot`, zone 496, `--camera 4335,100,3890,25,-30`): 8 cars of 4 models in a
lot's bays, square to their lines, red, blue and white.

## 2026-12-09: Heat's road lanes (decided by Claude, pending review)

Moving traffic needs the lanes. They ship whole, in the level's own partition (FORMATS
"The road network"), which "Parked cars" had not searched: a scan of every partition's
type table found them. Nothing is derived from the road meshes.

- **Read as Heat has it**: edges, nodes and intersections by index, every lane's own
  curve. An index out of range or a value with no name fails the read, so traffic never
  follows a broken link. Reading takes 0.9 s in a release build; traffic will read it off
  the main thread or bake what it needs.
- **Only continuous links lead on** (`Roads::onward`): the others join lanes driven
  against each other. 94 of the 14,547 road lanes have no way on; traffic ends there.
- **The race AI's ground is left for later**: its polygons say where paved road, dirt and
  open ground are, which cops and rivals could use; traffic doesn't need it.
- **Found: nfsh draws the whole world mirrored.** Forward lanes keep right only in a
  right-handed space, and nfsh's camera takes the space as left-handed, so roads would
  drive on the left. Its own renders agree: the speedway pylon's "GAS" boards read
  backwards (gallery `track-low`). This answers the check left open in "The car's parts and wheels";
  the cars' own mirror (`drive::drawn`) then hid it for cars alone. The fix is its own
  PR, before moving traffic: the camera's right, steering, the sky, `drawn`, and the
  radio's compass, which was argued from a left-handed world.

Checked by a store test: the counts, the curves meeting their nodes and each other, the
lanes at their offsets, and every way on starting within 0.1 m of where its lane ends.
No change to what nfsh shows, so no release.

## 2026-12-09: The world right-handed (decided by Claude, pending review)

nfsh took Heat's space as left-handed, so it drew Palm City mirrored ("Heat's road
lanes"). It is right-handed: y up, and looking along +z, +x is on the left.

- **Fixed at the camera, bearings kept.** `Camera::axes` gives the right as -x at yaw 0.
  Yaw and heading stay degrees from +z towards +x, the direction Heat's `SunRotationX`
  and our recorded paths and bench views use, so each still looks where it did; a bearing
  now falls turning right. Reversing the angle instead would have changed every path,
  view and sun for nothing. No mesh, normal or tangent is touched: the renderer culls no
  faces and turns the triangles' normals to the eye.
- **A car needs no mirror of its own.** `Car::axes` gives the true right, and
  `Car::transform` is a plain turn whose +x is the car's left, as its mesh has it. The
  tyres' physics is unchanged, turning right positive within `Car::step` and the heading
  falling by it. The same goes for the helicopter. A roadblock prop seen as a car
  (`as_car`) turns its box's middle over, its +x being that car's left.
- **The sky's panorama runs to the right** (u = `PanoramicRotation` less the bearing):
  the glow of both suns fits that better, 0.010 to 0.030 and 0.500 to 0.506 against the
  suns' 0.015 and 0.507 (with the bearing: 0.985 and 0.493). This settles the direction
  the 2026-11-15 entry on the sky left open.
- **The radio's compass is the freeway signs'**: north -z, east +x (FORMATS "Where the
  radio says the player is"). The signs also show the handedness by themselves: "north,
  left" stands where traffic drives +x, and -z is on the left there in a right-handed
  space only. The earlier compass came from the districts' names alone.
- **Heat's own camera agrees**: its matrix, read in the running game as "left, up, back",
  is the usual right, up, back of a right-handed space (`nfsh camera`).
- **Found: the direction signs' lettering isn't drawn**, only their green panels; left
  for later. Sounds have no left or right yet, so nothing changes there.

Checked: unit tests (steering right goes right on screen and a car's +x is on its left
there, the axes and the projection, the panorama's halves left and right, the compass, a
spike strip under the left tyres, a cop steering to a target on its left). Headless shots:
the speedway pylon's "GAS" and "LAP" boards read right (`track-low`); the Crown Vic in its
livery (a local patch, not committed) reads "POLICE" on both sides; two freeway signs
stand on the right of their road, facing the traffic that comes up to them. Not driven
live (no window opened unattended).

## 2026-12-09: The first traffic car (decided by Claude, pending review)

One traffic car drives Heat's lanes near the driven car's start, from the network read in
"Heat's road lanes". Heat isn't run: the lanes and links are its data, the rest is below.

- **On rails, riding its springs.** The car's place and heading come from its lane's curve,
  not from its tyres: traffic must hold its lane at any frame rate and cost little, as many
  more cars follow. Its body still rides its springs over the road, its wheels roll by the
  distance driven and the front ones turn by the bend. It turns no tighter than a 4 m
  radius: a few lanes' curves kink (edges 1506 and 4814 among 200 routes tried).
- **Where it starts and goes**: the nearest place 25 to 400 m from the start, on a road lane
  open that way, of an edge with a density over 0, with ground loaded under it. At a node
  it rolls for a way on, each as likely; ways onto dirt (`RoadLayer_Offroad`) aren't taken,
  nor stubs ending at one while another leads on. Where the way or the loaded ground ends,
  the car goes out of sight for good: cars coming and going around the player are next.
- **Speed**: 11, 18 and 27 m/s (25, 40 and 60 mph) for slow, medium and fast edges, pulling
  away at 2 m/s² and braking at 5. Heat's aren't in its data: `TrafficManager2EntityData`
  holds a global density alone and the `TrafficTrait`s a chance of using the horn. It
  doesn't slow for bends or junctions yet.
- **It meets the driven car**: it stops 3 m short of one ahead in its way, and is solid as
  a parked car is, holding its way. Cops and rivals pass through it, as through parked
  cars, until traffic can be shoved.
- **The roads are read beside the zones**, on a thread of their own while the scene loads.
- **The traffic cars' wheels** are parts of their body mesh modelled at the origin (FORMATS
  "Parked cars"), so 0.156.0's parked cars had all four heaped in their middle. Both now
  take them out and place them; a wheel's radius is its mesh's, which also sets the car's
  height (a pickup's is 0.39 m, not the 0.33 m assumed).

Checked: unit tests (through segments and a node onto a lane driven against its curve,
closed lanes, dead ends, starts, stopping, a car's speed, wheels and corner); a store test
drives 200 cars 600 m each over 1,469 nodes: no jump, 6 ran out of road. Headless
(`--drive --after N --shot`, zone 496): a van crosses a junction in its right-hand lane
between 1 and 4 s, an ambulance turns through it, a hatchback steers into its bend; the
parked cars stand on their wheels. Not driven live (no window opened unattended).

## 2026-12-09: Traffic around the player (decided by Claude, pending review)

A pool of traffic cars drives the lanes around the driven car, where one drove off for good.
Heat isn't run: the lanes and each edge's `TrafficDensityScale` are its data, the rest is below.

- **24 cars, placed up front and used again**, since the scene is fixed once drawn: Heat's
  ten in turn, each in a colour from its palette, kept as it comes and goes.
- **How many are on the road**: one per 80 m of lane within 230 m of the player at density
  1, fewer at less, at most the pool. Heat's data give the roads' shares, not a count.
- **Where one joins**: 25 to 230 m off, 25 m clear of every other car, on ground loaded,
  rolled with the denser roads, the nearer and those ahead of a moving player likelier. It
  must be out of view: over 60° off the chase camera's way, or behind a wall. Only 300 to
  380 m off, a few pixels high, may one join in view, so a long road ahead isn't empty.
- **When one leaves**: out of view, once past 250 m, held up 15 s, or its way or ground has
  ended (until then it stands there); in view, only past 420 m.
- **Distance**: each looks along the way it is going to take, round bends and over nodes, as
  far as it needs to stop in, and keeps 3 m and 1 s behind what is there, at its speed when
  it drives on. This also covers the player. Of two cars crossing, the later in the pool
  gives way, for 5 s at most, so two can't wait on each other for good.
- **Not yet**: traffic doesn't slow for bends, stop at signals or yield by Heat's
  intersections, so cars can brush through each other at a junction; nor do cops and rivals
  meet it.

Checked: unit tests (where cars join and leave, how many, the spacing straight on, round a
corner and in a queue, giving way). Headless in zone 496, the player standing in a lane: over
90 s 21 to 24 cars were on the road, and at 5 s steps at most one pair was within 3 m of each
other (3 of 18 looks); over 180 s every car held up was queued behind the player. Shots at 2
and 6 s show cars on both sides of the road, moved on between them. The pool loads in 0.9 s and
its tick took 0.13 to 0.20 ms on average, 1.2 ms at worst, at 120 ticks a second. Not driven
live (no window opened unattended), so joining while the player drives is covered by tests only.

## 2026-12-09: Traffic slows for bends and gives way (decided by Claude, pending review)

Traffic cars took every bend at full speed and could brush through each other at junctions.
Heat isn't run: the ways across, `YieldToTheLeft` and each road's speed are its data, the rest
is below.

- **Bends**: the turn over each 8 m of the way ahead gives a radius, taken at 3 m/s² sideways,
  and a car slows for it at 3 m/s² (the hard 5 m/s² is left for what stands in its way).
  The same holds for a slower road ahead.
- **One way across at a time**: a car asks for the right of way about when it must otherwise
  start to brake, and keeps it until its tail is across. It gets it when no car whose way comes
  within a body's width of its own has it. Cars whose ways don't meet cross together.
  Intersections with no room for a car between them count as one, so nobody stops in the
  middle of the first.
- **Who goes first**: the car on the faster road, then the one from the right (from the left
  where `YieldToTheLeft` is set, 15 of 1,007; that the others yield to the right is read from
  its name), then the one not turning left, then its place in the pool. Only cars within 2 s
  past their stopping distance count.
- **Never for good**: past 5 s the one waiting longest goes next, whatever the rules, since
  they can go round in a circle with a car at each arm. A car with something standing right
  ahead of it doesn't ask, and loses a right of way it hasn't used.
- **Joining**: no car joins within the distance one coming up behind needs to slow to its
  speed, nor on a way across. Found here: one that joined at 8 m/s 30 m ahead of another at
  27 m/s was run into.
- **Not yet**: traffic signals. A large junction passes cars whose ways meet one after
  another, so a car may wait 20 to 35 s there, about a red light. A car that enters a
  junction and is then stopped by a queue past it (behind the player, say) keeps the others
  waiting until it moves. Cars merging outside an intersection still only keep their distance.

Checked: unit tests (speed in a bend, before a slower road, who goes first at each kind of
meeting in either pool order, lanes merging, a car at each arm, 12 cars at a crossroads for
5 minutes with no two touching and none standing for a minute). Headless in zone 496, the
player standing in a lane: over 300 s at each of two places, looking ten times a second, no
two traffic cars' boxes overlapped, and no pair was within 3 m at the 5 s steps printed
(before: one pair in 3 of 18 looks). The tick took 0.23 to 0.24 ms on average and 0.5 ms at
worst, against 0.13 to 0.20 and 1.2 before; neither was timed on an idle machine. Not driven
live.

## 2026-12-10: Traffic is shoved and recovers (decided by Claude, pending review)

A traffic car held its lane like a wall on rails when hit. Heat isn't run and its data
don't say how its traffic recovers; each car's mass, tyres and body are its data, the rest
is below.

- **Any touch by the driven car takes it off its lane**, with the collision the cops and the
  player already have, by both masses (cars of 1,490 kg and vans of 3,000 against the
  GT-R's 1,740). From there it is a car like the driven one: tyres, springs, walls, and
  solid to parked cars. Its driver brakes after 0.4 s.
- **It shoves what it slides into**, which leaves its lane too. Cars on their lanes still
  only keep their distance to each other.
- **Back to a lane**: 1.5 s after it has come to rest it picks the nearest place to join
  within 40 m that no wall hides, one going its way and ahead of it counting as nearer. It
  lets those coming up behind it by (5 s at most), drives there at 5 m/s, and is on its lane
  again within 1 m and 15°; the rest is drawn in over the next metres, so it never jumps.
  Getting nowhere for 2 s, it backs up for 1.5.
- **Or it stands**: with no lane in reach, or after 20 s of trying. It tries again every
  15 s, as what was in its way may have gone, and leaves the road once out of view.
- **It holds no right of way** off its lane, and the others see it as something in their
  way. A car stuck behind one on an intersection for 15 s loses its right of way too, so
  those whose ways are clear drive on. One whose way is blocked still waits behind it:
  nobody drives round a wreck yet.
- **Not yet**: cops and rivals pass through traffic; hitting it costs no damage, heat or rep.

Checked: unit tests (the momentum shared, sliding to rest and back with no jump, turning
round, a wall, no lane in reach, trying again, shoving another, a wreck at a crossroads, one
left behind). Headless in zone 496 with a temporary hook, not committed, that drove the GT-R
at the traffic for 150 s: at 8 m/s 7 hits on 5 cars, at 12 m/s 4 hits. Knocked cars were back
on a lane 3 to 17 s later, except the last van of each run: the GT-R stayed stopped right in
front of it, and it was still trying when the run ended. At 16 m/s the GT-R hit nothing. Not driven live (no window opened unattended), and the tick's cost
wasn't timed.

## 2026-12-10: Cops and rivals hit traffic (decided by Claude, pending review)

They drove through traffic, and traffic didn't see them.

- **Every car driven freely is one kind to traffic**: the player, the chasing cops and the
  rivals are met by the same collision, by both masses, and any touch knocks the traffic car
  off its lane as before. The player is met first, so its hits are what they were.
- **Traffic sees them as it sees the player**: it keeps its distance, waits behind one
  standing in its lane, and doesn't join where one is near or comes up fast behind. At the
  start it is placed after the rivals and the first cop, clear of them.
- **Only chasing cops count**: those held for later are out of sight below the world.
- **Not yet**: cops and rivals don't steer round traffic, they run into it; a cop can join
  the chase on top of a traffic car, which is then pushed clear; they still pass through
  parked cars; traffic doesn't see roadblocks.

Checked: unit tests (a cop and a rival each into a car of 1,490 kg and a van of 3,000, the
speeds after being those the masses give; traffic stopping behind one that stands in its
lane; the player's hit as before). Headless in zone 544's circuit by night for 90 s, with a
temporary hook, not committed, that drove the player along the race's path: a cop of
1,700 kg hit a standing van and went from 19.9 to 6.9 m/s, a rival of 1,540 kg hit one
driving at 14.0 m/s and went from 31.5 to 20.8. In another run of 150 s without rivals no
cop hit any. Two rivals were put back on their path in the 90 s; whether traffic was why
wasn't checked. Not driven live (no window opened unattended), and the tick's cost wasn't
timed.

## 2026-12-10: Parked cars are shoved (decided by Claude, pending review)

They held like walls to the player, and cops and rivals drove through them. Heat's are
shoved; Heat isn't run and its data don't say how they come to rest, so nfsh picks as below.

- **The same collision as traffic's, by both masses**: the player, the chasing cops, the
  rivals, knocked traffic and other shoved parked cars all shove the one they touch.
- **It slides as any car does**, on its own tyres, springs and mass and off the walls, its
  brakes held from the first moment: nobody sits in it to react. Under 0.5 m/s it is at
  rest, and it stays where it stopped for the rest of the drive.
- **Leaning on one isn't a shove**: a touch that would set a resting one going at under
  0.1 m/s leaves it there, so cars resting against each other come to rest too.
- **Traffic sees only the shoved ones**: it waits behind one left on its lane and runs into
  one sliding across it. One still where Heat parked it is beside the road and is passed by.
- **An untouched one costs a distance check** per car driven, and is drawn where the scene
  placed it.
- **Not yet**: hitting one costs no damage, heat or rep; cops and rivals don't steer round
  one; streaming them with the zones, and their dirt, are later steps.

Checked: unit tests (the speeds after a hit at half, equal and twice the mass; sliding to
rest and staying; an untouched or leant-on one not moving; one shoving the next; a wall; the
player, a cop, a rival and a knocked traffic car each shoving one; traffic waiting behind
one). Headless in zone 496 with a temporary hook, not committed, that set the career's BMW
(1,200 kg) 9 m from a parked BMW of 1,490: into its tail at 9.8 m/s it moved 0.6 m, the
player stopping against it, seen in the shots before and after; into its side it moved
0.3 m, rocked 14 degrees onto two wheels and settled. Eight untouched cars and the player
took 0.06 us a tick (one run, not on the idle queue). Not driven live (no window opened
unattended); a cop and a rival hitting one were not seen in a real zone.

## 2026-12-10: The world streams round the car (decided by Claude, pending review)

A free drive held one zone and its ring and ran off the world past them. Palm City's 232
art zones are to come and go round the car. The design, and its first step, 0.163.0:

- **The unit is the art zone**, near by its outline in the streamer's grid, as for a
  sprint. With it come the drivable surfaces within 150 m of the outline and the terrain
  tiles that touch it, so neighbours overlap a little and no seam is left open.
- **The frame loop never waits on a read.** One thread reads and decodes one zone at a
  time; the loop asks for the nearest one missing and takes it when it is done. Nothing
  is cancelled: a zone left behind meanwhile is dropped when it comes.
- **Asked for within 500 m** of the car or of where it will be in 5 s, so a fast car gets
  what it is heading for first; **dropped past 750 m** of both, so turning about on a
  border doesn't read a zone twice. The slowest zone took 2.1 s, 210 m at 100 m/s.
- **The car's surface is a set of patches**, one a zone, never changed once gathered. A
  zone coming or going makes a new set sharing the rest, given to every car (player, cops,
  traffic, parked), so nothing is locked. The old set is freed on the streaming thread:
  freeing it on the frame loop took up to 8 ms.
- **The zones drawn at the start keep their one patch**, 1 km round the start, dropped
  when the car is off it and all the zones wholly in it are behind. A zone partly in it is read again whole.
  This goes once the drawn world streams too.
- **A car that outruns the thread** keeps its height, as off any surface, and nothing
  stops it at walls until the zone comes. A zone that can't be read is said once and left out.
- **Races are as before**: loaded whole along their route.

What is left, each a step of its own, in this order:

1. `ZoneRenderer` draws several zones, each with its own vertex, index, instance and lamp
   buffers and ground map, sharing pipelines and textures; the zones around the start
   loaded so, nothing looking different.
2. The streaming thread keeps the scene it already builds for the surface, with its ground
   detail, and the loop uploads it a bounded number of bytes a frame; dropped once no
   frame in flight uses it. The first patch goes.
3. Textures shared by the zones that use them, counted, uploaded smallest mips first.
4. Parked cars come and go with their zones; then sprints stream too, for their memory.

**Memory**, the limit on 7.6 GiB shared with the HD 630: the patches of a 3 km drive from
zone 495 took 371 MiB at most (489 before their spare room was given back). What a drawn
zone takes isn't measured yet; step 1 measures it and sets how many are drawn.

Checked on the devbox with the owner's store, one run each, not on the idle queue: 26
zones read in 0.1 to 2.1 s each, ground under all 30 points of that drive; a free drive
moved 2 km along the roads from zone 495, ground under all 20 points and 7 traffic cars
within 300 m at the end. A zone coming or going cost the frame 0.7 to 1.2 ms, down from up
to 29. The longest steps, 6.6 to 8.9 ms over three runs, were in the driving tick itself, their cause not looked into.
Unit tests: zones coming ahead and dropped behind, a fast car's, one that can't be read, a
slow and a panicking thread. Not driven live: no window is opened unattended.

## 2026-12-10: The zones round the start are drawn each from its own buffers (decided by Claude, pending review)

Step 1 of "The world streams round the car". `ZoneRenderer` draws a list of parts: one for
what is in no zone (the cars, moved by the same instance index as before), then one a zone,
each with its vertices, indices, instances, looks, descriptor sets and ground map, freed
with it. Pipelines, textures, the ground's detail layers and the times of day are shared.

- **The lamps stay one grid over all the zones**, not one a zone as first planned: a lamp
  by a border lights the road on both sides, and a grid a zone would end its light at the
  line or list it twice. A zone coming will mean a new grid, some hundreds of KiB, made on
  the streaming thread.
- **Every pass goes over all the zones before the next pass**, the cars last: windows and
  decals blend over a neighbour's walls as over their own zone's.
- **The scene is still loaded whole, then split** by where each placement's middle lies
  (in a zone's outline, or nearest to it), so nothing about it changes but its buffers.
  Splitting costs 0.9 s of loading (14.0 s for a shot of zone 495, 13.1 before). Step 2
  takes that back: zones then come built apart.
- **A zone's ten buffers go up through one staging buffer**: one each cost some 25 ms a
  buffer, 300 ms a zone, however small.
- **A zone's ground map is only what lies under its blending asphalt**, its one reader.
- Races are drawn whole, as they are loaded.

**The same picture:** zone 495's six gallery views: two identical, the others differ in 23
to 45 pixels of 921,600, by 2 levels of 255 at most, where surfaces lie at the same depth.
Zone 494's overview and two drives (by day; by night with a cop): identical.

**Memory**, on the HD 630, with the zones one border away (7 in all):

| | zone 495 | zone 494 |
|---|---|---|
| drawn whole, without textures | 581 MiB | 877 MiB |
| by zone | 773 MiB (36 to 158 each) | 1,028 MiB (49 to 287 each) |
| most taken from the machine while loading, whole | 4.5 to 4.6 GiB | 5.6 to 5.7 GiB |
| by zone | 4.3 to 4.4 GiB | 5.1 to 5.2 GiB |

What is added is meshes several zones use, copied into each. Zone 495's textures are 1,575
MiB over its seven zones, so a zone is about 335 MiB with its share. Of 7.6 GiB, the system
takes 0.7, the cars up to 0.4, the streamed surfaces 0.4, and 1.5 is kept for the zone being
read and the file cache: 4.6 GiB, **about 13 zones drawn at once**, an estimate until step 3
counts textures by zone. Step 2 caps the zones drawn at 12, the farthest dropped first.

**Frame time**, the speedway path with the zones one border away (`RINGS=1`, headless, midday,
HD 630; autopilot jobs 2026-12-10-012 for the first two rows and 016 for the last, each two
rounds of three runs; 0.163.0 took 23.52 to 23.55 in 016, so the last row gains no more than
0.1 ms on it). Not in `bench/results.tsv`, whose frame times are one zone's alone.

| | Mean (ms) | p99 | Recording a frame, CPU |
|---|---|---|---|
| drawn whole (0.163.0) | 23.57 | 32.0 to 32.1 | 1.75 |
| by zone, as first written | 24.13 to 24.14 | 32.2 to 32.3 | 2.2 |
| by zone, compact draws | 23.45 to 23.47 | 31.4 to 31.5 | not measured |

- **The 0.57 ms lost was the CPU's, not the GPU's.** A mesh standing in several zones is a
  draw in each, and every draw, seen or not, is gone over each frame: the whole `Draw`
  copied, its shading too, and a list of its runs allocated. A part now keeps only what recording reads
  (`PartDraw`, 32 bytes) and the runs are walked without a list (`cull::runs`).
- **Drawing the nearest zone first was tried and not kept**: 24.3 to 24.5 ms, against 24.2
  in the zones' order in the same build.

## 2026-12-10: A zone comes in pieces (decided by Claude, pending review)

Step 2 of "The world streams round the car", its renderer half: `ZoneRenderer` takes in a
zone made on another thread and drops one, while frames go on. Nothing uses it yet, so
nothing changes to play; `view --drive` takes it up next.

- **The thread does all but the recording.** A `ZoneMaker` makes the zone's buffers, images
  and sets and fills staging memory; the frame loop records one piece's copies a frame, at
  most 8 MiB, and draws the zone from the frame after its last. It never waits: a frame
  without a piece ready goes on without.
- **Pieces reuse four staging buffers**, 32 MiB in all, however big the zone: the thread
  waits for one to come back, not the frame. A texture larger than a piece is cut by rows.
- **Textures are counted now, not in step 3.** Each part holds those it draws, a coming zone
  takes those a drawn one has, and the last to let go frees them. Without it every zone
  passed would have left its textures behind, 1.5 GiB for seven. Step 3 keeps only
  uploading the smallest mips first.
- **Each zone has its own ground detail**, the same one shared where two zones' layers are
  the same. What that costs in memory is to be measured with the streaming itself.
- **The lamps' grid comes with the zone**, over all the zones held when it was asked for. A
  dropped zone's lamps stay lit until the next zone comes: they stand far behind by then.
- **What is dropped is handed back** once no frame in flight reads it, to be freed on the
  streaming thread.

Checked on the HD 630: six shots by this build and by the one before are the same in every
pixel (zone 495's overview, pipe and barrels by night, zone 494's overview, a drive, a
drive by night with a cop), each with one ring of zones; loads and peak memory within 0.3 s
and 80 MiB, one run each. Tests: a zone with a 32 MiB texture and a lamp, coming in pieces,
isn't seen until it is whole, then looks as loaded with the rest; dropped and come again;
a maker whose renderer is gone fails rather than waits. How long recording a piece takes
isn't measured yet.

Drawing as before costs nothing more: the speedway path with one ring took 23.47 to 23.49 ms
(p99 31.4 to 31.6), against 23.45 to 23.47 before (job 2026-12-10-016, two rounds of three
runs each, the builds' hashes checked to differ).

## 2026-12-10: Each road and block of ground is drawn by one zone (decided by Claude, pending review)

Step 2 of "The world streams round the car", before the frame loop takes zones in. Zones are
read with the roads and ground round them, so neighbours overlap; drawn so, a road's blended
asphalt would be laid twice, and a zone come back would double what the start gave its
neighbour. Who draws what is now the same whether a zone is loaded at the start or streamed:

- **What a zone's bundle places is that zone's**, wherever it stands (it was by where its
  middle lay). **A road goes to the zone whose outline its origin is in or nearest to, a 128 m
  block of ground to its middle's**, among all 232 zones, not only those loaded.
- **The start's roads and ground that are a zone's not loaded** are parts of their own
  (`streaming::EDGE` and the zone's number), to be drawn until that zone comes: 18 of them
  round zone 495, 0.6 to 24 MiB each.
- **Zones are numbered as in the streamer**, at the start too.
- **The start's one 1 km patch is gone**: each of its zones has its own, over the same
  rectangle as a streamed one's, dropped like any other. No zone is read again at the start.
- **Only a free drive is split by zone.** What else is drawn (a path, a fly-through, a race)
  never drops a zone, so it is drawn whole again, without the split's load time.

Checked on the HD 630: a drive from zone 495, the same by night with a cop, and its plain view,
one ring each: not a pixel differs from the build before. Memory without textures: 767 MiB in
the drive, 773 before; 581 in the plain view. One run each, not on the idle queue: the plain
view 13.5 s, 14.8 before; the drive 20.1 s, 19.4 before (25 parts to split off, not 7). The
store's drives: ground under all 30 and all 20 points, the longest step 7.9 ms.

**Next, the frame loop's half**, as designed:

- The thread sends a zone's patch first, then makes its drawing with the `ZoneMaker`, which waits
  for frames. Its scene to draw is what `owners` gives it, so its terrain is read 91 m (half a
  block's diagonal) further than its patch needs, or a block by its edge would lack tiles.
- When a zone comes, the start's `EDGE` part of it is dropped in the same frame.
- The start's lights go by bundle too, counted as `load` merges the zones; the roads' by the
  nearest outline.
- `Streaming`'s drop stops and joins its thread, after the renderer is dropped: a `make` waiting
  for frames would never end otherwise, and the GPU must outlive it.

## 2026-12-10: The zones are drawn as the car drives (decided by Claude, pending review)

Step 2 of "The world streams round the car", its last part, 0.164.0: a free drive in a window
draws the zones it reaches and drops those behind. As designed above, with these settled on
the way:

- **A zone bordering the one the car is in counts as 500 m away at most**, however far its
  outline, and so is held until the car is 250 m out of it. By distance alone the first
  tick dropped zones the start had drawn, and a zone bordering the car's was left out.
- **The start's edge parts stay until their zone comes or the last of the start's zones
  goes**, not by distance, so the first frames look as the start does.
- **At most 12 zones are held**, patch and drawing together; a full set gives up its farthest
  for a zone 100 m nearer or more, so that two as far don't take turns. The drive below
  reached 12 for a third of its way, and held 8 at the least.
- **The ground layers' detail comes from the start's load**: worked out again on the thread,
  it held the first zone up 8 s.
- **The thread is joined when the drive ends**, after the renderer and window are gone: up to
  the 2 s a zone takes to read.

**Checked** on the HD 630 without a window, by a test run on its own
(`a_free_drive_draws_the_zones_it_reaches`, ignored by default: it takes 4 GiB): a car set on
every 100 m along the roads, 2 km from zone 495. Four runs, not on the idle queue:

- 13 zones came, and the start's zone 495 was dropped. In the last place the picture is that
  of a load made there, less its edge parts: 10,757 of 921,600 pixels differ, by 15 levels
  of 255 at most, all but a few along one strip where asphalt gives way to the ground.
- **No frame waits on a read or a whole upload.** At the longest, taking a zone in or dropping
  it took 0.05 to 0.3 ms, recording a piece 1.8 to 2.3 ms, the driving tick 2.8 to 6.6 ms
  (no traffic in it).
- A zone took 0.6 to 2.3 s to read and 0.5 to 1.3 s more to be made.
- **Each zone's ground detail takes 32 to 59 MiB**, nothing where a zone drawn has the same
  layers (1 of 13). Sharing the maps one by one would save most of it; not done.
- The machine had 5.9 GiB free before and never less than 1.5 on the way (one run). The
  patches alone take up to 522 MiB on the 3 km drive, 371 before: more zones are held, and
  each has its ground 91 m further.
- The start looks as before: a drive from zone 495 by day, and by night with a cop, differ
  in no pixel from the build before.

**Not driven live**: no window is opened unattended.

**What still shows:** a road is drawn by the zone its origin is nearest to, so a bridge seen
from a zone two borders away has its piers and no deck until that zone comes. A start draws
it, as an edge part.

**The start's load.** The split by zone cost a drive's shot 0.7 s (20.1 s, 19.4 before). That
is the 18 edge parts' upload: each takes 41 ms or more however small, 0.6 MiB as long as 10.
Not won back yet: they should go up together. This build takes 0.7 s more again (20.4 to
20.7 s, 19.7 to 20.0 before, 4 runs each), all in working out the ground's layers (8.1 s,
7.4 before), whose code is unchanged. The same sources give the same binary and the same
time from either folder, so it comes with how this program is compiled; which change brings
it wasn't found. That stage is over a third of the load and the one to shorten.

## 2026-12-11: Parked cars come and go (decided by Claude, pending review)

Step 4 of "The world streams round the car", its first half, 0.165.0: a free drive in a window
has Heat's parked cars on the streets it reaches. Before, they stood near the start alone.

- **A pool, used again**, as traffic's: the scene's cars are fixed at the load, so a car left
  behind is parked on the next spot. The pool is the start's cars, filled up to 24 of the ten
  models in turn, which wait out of sight. Of points on a 50 m grid within 400 m of Heat's
  461 spots, 99 in 100 have 19 spots or fewer in reach; the most is 29. Where the pool runs
  out, the farthest spots stay empty.
- **By the player's distance, not by zone**: a spot within 400 m that has ground under it gets
  a car, the nearest first, one each 0.1 s. A car is taken away past 450 m. Zones are asked for
  from 500 m, so the ground is mostly there first.
- **None appears in plain view close by**: nearer than 300 m a spot is filled only out of the
  camera's view, by traffic's own check. One whose ground came late stays empty while seen.
- **A spot gets the model picked for it if one waits**, else any; the 20 that name a car get
  that one or none. So a street come back to may have other cars than before. Heat's own pick
  isn't known either.
- **A shoved car stays where it stopped** while within 450 m; its spot, and any within 6 m of
  it or of a car driven, stays empty.
- **Races and shots are as before**: their cars are placed once.

Checked on the HD 630 without a window by the streamed drive test (`draws_the_zones`, 2 km from
zone 495, set 100 m on at a time), which has no parked car at its start: 1 to 10 cars stand
from 800 m on, up to 7 within 300 m, square to their bays in the picture. The nearest at
1.5 km, hit from behind at 10 m/s, moved 1.0 m. Unit tests: which spots are filled and when, a
shoved car staying and then used again, nothing meeting one out of sight. The shots of zones
495 and 496 at their start are the same files as the build before.

Cost, five runs with the pool and one without, not on the idle queue:

- **97 MiB of buffers** (123.8 in no zone, 27.1 without), as each car has its own copy of its
  model's meshes. The machine had 1.6 to 1.7 GiB free at the least either way. The load takes 0.75 s
  more.
- The longest tick was 4.0 to 5.1 ms, 2.9 without; the four runs of 0.164.0 had 2.8 to 6.6, so
  what of it is the cars isn't settled. Moving the cars took 0.13 to
  0.35 ms a frame at most, 0.07 without.

**Not done**: cars of one model sharing their meshes; their dirt. **Not driven live**: no
window is opened unattended.

## 2026-12-11: Cars of one model share their meshes (decided by Claude, pending review)

0.166.0. Parked and traffic cars are Heat's same ten models, and each car had its own copy of
its model's vertices and indices.

- **One `Fleet` places both**: the first car of a model is read as before; each one after is
  that car placed again (`scene::place_again`), its own instances and draws over the same
  vertices and indices. So the pools, how cars are moved and how they are culled stay as they
  were.
- **The paint stays each car's own**: a draw knows whether its colour is a car's paint
  (`Draw::painted`), and the car placed again takes its own there. Nothing else about cars of
  one model differs: their livery, windows and paint type are the model's.
- **The player's, rivals' and cops' cars aren't shared**: they are other models, some with
  liveries.
- **Moving the cars** no longer searches the whole list of moved instances for each one.

On the HD 630, the old build against the new, one run each, not on the idle queue:

| | 0.165.0 | 0.166.0 |
|---|---|---|
| in no zone, zone 495 (24 traffic cars, the player's) | 123.8 MiB | 67.5 MiB |
| zone 496 (10 parked cars too) | 171.3 MiB | 67.5 MiB |
| parked and traffic cars placed, zone 495 | 1.07 s | 0.45 s |
| zone 496 | 1.40 s | 0.47 s |
| the whole shot, zone 495 / 496 | 20.9 / 20.4 s | 20.5 / 20.1 s |

The new times leave out opening the mesh and shader tables, now once for both and before
either is timed, so the whole shot is the fairer measure of the load; one run of it is
within what runs differ by. The 67.5 MiB no longer grows with the number of cars, so a bigger
pool would cost next to nothing in meshes.

**The same pictures**: zones 495 and 496 with `--drive` are the same files as 0.165.0's, but
face no other car. So a car was also put by the parked ones of zone 496, in builds of both
whose camera follows it: the same file again, with a red and a blue BMW E46, one model, and a
truck in view. The streamed drive test passes, moving the cars in 0.14 ms at most (0.13 to 0.35
before). Unit test: a car placed again adds no vertices, takes its own paint and leaves its
trim's colour. **Not compared**: traffic close up; it is placed by the same code.

## 2026-12-11: Races stream their zones (decided by Claude, pending review)

Step 4 of "The world streams round the car", its second half, 0.167.0: a race in a window loads
its grid's zone and ring, as a free drive does its start's, and the rest comes and goes round
the player. This replaces "A sprint is loaded along its route".

- **Loading whole didn't fit.** Of Heat's 157 races 34 pass 24 zones or more; the longest,
  `dx_sprintrace_01`, 43.6 km through 89. `d7_sprintrace_16`, 8.1 km through 24, held to 6.2
  GiB on this PC, was killed for memory after 27 s, before its first frame.
- **Every race streams**, circuits too: one way to load the world, and the code that loaded and
  gathered along a route is gone.
- **The race's props** (gates, flags, barriers) are read as the roads are and come with the
  zone each stands in.
- **Zones are held round the player alone, not the rivals.** A rival off them rides its path at
  the path's own height, with no walls, and is set down on its road once that is in. Reading
  zones for each rival too would cost the one thread and the memory up to four times over for
  cars nobody sees.
- **Past 300 m from the player it also rides where the ground is over 3 m under its path**: at
  the edge of the zones held, what lies under a bridge can be in before its deck.
- **A shot loads the grid's zone and ring alone**, so one of a long race now fits too. A race
  looked at without `--drive` is drawn round ZONE, which it ignored before.

- **Zones are held by the GPU's memory, not only by count.** The first drawn runs were killed
  at 6.2 GiB, `d7_sprintrace_16` after 4:45 and `dx_sprintrace_01` within 30 s: in the dense
  city 8 zones take 3.6 GiB of the GPU's memory, so 12 were too many (a free drive there too).
  Now a zone is asked for only while what is allocated, and 400 MiB for it, stay within two
  thirds of the GPU's memory (5.7 GiB here, so 3.8); else the farthest goes first if it is
  100 m farther or more, or the zone waits. Fewer zones are then drawn far off: 5 at the
  least in the first 210 s of `dx_sprintrace_01`. The densest zone met (547) took 558 MiB.
- **Memory freed goes back.** The GPU's blocks were 256 MiB each, and a race held up to 1 GiB
  in them that nothing used; they are 32 MiB now, with anything of 8 MiB or more in memory of
  its own. The heap kept what the load and each zone freed: glibc is told to give allocations
  of 1 MiB or more back (`heap.rs`). `d7_sprintrace_16` at 60 s: 2833 MiB of blocks for 2691
  used (3200 before) and 1010 MiB of its own (1462 before).

- **Checked, drawn by the clock** on this PC under a 6.2 GiB limit, driven as the rivals are
  (`a_sprint_is_drawn_to_its_finish`):
  - `d7_sprintrace_16`: ready in 18.3 s; driven to its finish in 11:28, 46 zones in, 11 drawn
    at most; frames 31.4 ms median, 99 in 100 under 46.0, longest 88.5; 2.1 GiB of the PC's
    memory left at the least.
  - `dx_sprintrace_01`: ready in 22.2 s; its 43 km driven in about 30 minutes and the race
    held an hour, 165 zones in, 11 drawn at most; 31.6 ms median, 99 in 100 under 45.2,
    longest 91.0; 1.6 GiB left at the least.
  - In both the player was never without ground nor in a zone not drawn, and the pictures,
    one a minute, show no hole near the car.
  - Undrawn, `d7_sprintrace_16` peaks at 1.7 GiB (3.5 to 3.7 before).
- **`dx_sprintrace_01` did not finish**: its cars came to the path's end with 1 of 78 gates
  counted. Not the streaming: the gates' order is our guess ("The order comes from the list,
  mended"), and checked against the events' own paths it is wrong in many races. That is the
  next fix.
- **A circuit looks the same**: `d7_circuitrace_01`'s grid against 0.166.0's differs in 39 pixels,
  at the far left edge, where the ring brings more of what stands far off.
  Its load takes 19.9 s for 17.9, as the whole ring is read and not only the route's 3 zones.
- Not driven live in a window.

## 2026-12-11: The ground's layers are worked out in one pass (decided by Claude, pending review)

Every drive and race waited on this stage (`layers::textures`, 7.1 s on its own here). 6.5 s of it
went on one question, asked of 282 shader programs: which texture channels each output is
made from. For every value met on the way back from an output, the program was read again from
its start, and each program was gone through twice, once per permutation.

- **One pass forward per program instead** (`dxbc::outputs_sources`): what each temporary is made
  from is carried along as a set of bits, an `if`'s arms joined at its end. Each program is
  gone through once for all its permutations.
- **The same answer**: what the stage returns, written out as text (2,409 lines), is the same
  byte for byte. It takes 0.6 s.
- **No cache file**, as the handoff preferred: nothing to go stale, and 0.6 s is less than the
  meshes take beside it, so nothing waits for the ground any more.

- **A drive's whole load**, means of 4 runs after one not counted, files in the cache, on this PC:
  zone 495 in 13.1 s from 20.4, zone 496 in 12.3 s from 19.8. The scene is read in 1.8 to 1.9 s
  from 9.0 to 9.3. The pictures are the same in both zones.

## 2026-12-11: The gates come in the order of the event's path (decided by Claude, pending review)

Replaces "The order comes from the list, mended" for the 154 races with a path: driving Heat's
path past the mended list's gates, only 51 passed them all in turn. `frostbite::route` now
orders them by where the path crosses them (FORMATS "Races"); the 3 without a path
(`dx_sprintrace_01_a2`, `_b2`, `_c2`) keep the list's order.

- **A circuit's line is the gate nearest its grid**, not the list's last: 33 circuits agree, and
  in the others the list's last is up to 1.5 km round the lap. Heat's own choice isn't in the
  data read.
- **A circuit's path is cut to one lap**, its end meeting its start. Uncut it overlapped by up to
  191 points, and a rival at its end, looking 40 points in from the start for its place, could
  turn back.
- **A path that starts over 30 m from its grid starts at the grid** where it passes it. For
  `d7_sprintrace_22` that leaves out the six gates before the grid.
- **Gates the path passes wide (seven, 26 to 38 m out) get a box out to the path and 10 m more.**
  The checkpoint also has a 200 m wide box whose use isn't known; widening only these
  keeps the rest strict.
- **A finish past the path's end is kept** and the path taken straight on through it, up to 110 m.
- **Gates nowhere near the path are left out** (20 in three races): they can't be reached
  by it, and would stop the race.
- **A gate crossed twice counts once**, where that spreads the gates most evenly.
- **2 laps on a path that doesn't come round count as 1** (`d3_autologsprint_03`).
- **Checked**: a store test drives every path, laps and all: 154 of 154 pass every gate in turn.
  `d7_circuitrace_01` keeps its order.
- **The whole drive of `dx_sprintrace_01`** (`a_sprint_is_drawn_to_its_finish`): its three rivals
  passed all 78 gates and finished, in 18:40, 21:55 and 23:47. The player's car, driven as
  they are, passed 68 and then missed one: the next entry.

## 2026-12-11: A car that misses a gate is put back before it (decided by Claude, pending review)

The player's car in the drive above left a bridge between gates 68 and 69 and drove on along
the river bed, 20 m under its road, beneath gate 69. It went on to the path's end, where it
was put back every 10 s until the hour was up. A rival could be lost the same way.

- **50 m past a gate it didn't go through, a car driven along the path is put back on it just
  before that gate** (`race::Recover`). Where each gate is on the path is worked out once, in
  the order a run counts them; a store test places every gate of the 154 races with a path.
- **A stuck car is no longer put past its next gate**: it was set down 10 m on, which could skip
  one, or the finish at the path's end.
- **Being put somewhere goes through no gate**: the jump there isn't counted as driving.
- **The 3 races without a path** keep what they had where a gate can't be placed.
- **Only rivals are put back.** The player who misses a gate turns round for it, as before.
- **The whole drive of `dx_sprintrace_01` again** (`a_sprint_is_drawn_to_its_finish`, this PC):
  everyone finishes. The rivals pass all 78 gates in 19:05, 20:25 and 20:26 and the player's
  car, driven as they are, in 27:18. 165 zones came, 12 drawn at most; frames 28.6 ms median,
  99 in 100 under 44.4, longest 95.7; the player was never without ground.

## 2026-12-11: Which races a free drive meets (decided by Claude, pending review)

The first half of starting a race from a free drive: where the starts are and what they are
called, read from the data (FORMATS "Gameplay info", "Text"). Nothing uses it yet; the drive does
next.

- **The start is Heat's `eventstartlocation`**, not the grid: 24 of 154 stand away from it, up to
  6.7 km, so the car will be put on the grid when the race is entered.
- **Offered: the 78 races against rivals that are the open world's own**, 40 by day and 38 by
  night, each at its own time of day only.
- **Not offered**: drift trials (nfsh doesn't score drifting), time trials (built round other
  players' times, from EA's servers), the story's missions (no story yet) and the car packs'
  events (sold apart: whether the owner has the pack isn't in the data read).
- **Names in English alone**: the HUD's font atlas holds ASCII only.
- **Checked**: the counts against a separate count from the collection's text.
  `d7_circuitrace_01` reads as "MCQUEEN", a night circuit started on its grid. The 154 read in
  0.3 s.

## 2026-12-11: A race is entered from a free drive (decided by Claude, pending review)

At a race's start its name shows; Enter or the gamepad's A puts the car on its grid, and after the
finish the drive goes on (`crates/nfsh/src/events.rs`).

- **Offered within 25 m of the start**, the nearest one, of the clock's time of day, not in a race
  or a pursuit. Heat's own trigger isn't read.
- **No frame waits**: the race is read on a thread. The longest step of entering one is 0.12 ms.
- **Three rivals are placed at the load, out of sight**, and used again by every race: the scene
  can't grow once drawn. They add 1.5 s to the load, 1.06 million vertices and 3.16 million
  indices (release build, devbox). A shot places none.
- **A grid away from the loaded zones holds the car**, with LOADING shown, until the ground is in
  under every car: 1.1 s from 2 km off. With none after 60 s the car goes back where it was.
- **The grid is cleared**: traffic and parked cars within 10 m of a slot, and the cops of a pursuit
  that is over.
- **8 s after the finish, or on Backspace or Select, the race is over**: its rivals drive on or pull
  up, and are taken away once 200 m off.
- **A free drive in a window now keeps its career**, as it can earn (before, only `--race` and
  `--cop` did).
- **Five of the 78 had no rivals at first** (`d7_sprintrace_22`, `d7_circuitrace_11`,
  `d7_circuitrace_04`, `d3_offroad_circuitrace_10`, `d4_sprintrace_21`): the first four keep their
  2x2 spawn grid over 20 m from the grid's locator, and the last places none. Fixed in 0.180.1
  ("A race's grid away from its locator").
- **Checked**: a store test enters "INITIATION" from a free drive 2 km off, drives it to the finish
  with three rivals (all 14 gates once, in 4:06; the first two in `local-ci`), is paid and drives
  on. A shot shows the name at the start. The keys, the gamepad and a race drawn after entering
  weren't seen in a window: none is opened unattended.

## 2026-12-11: A race entered from a free drive has its props streamed in (decided by Claude, pending review)

The gates, flags and barriers of a race entered on the way are read on the streaming thread and
stand in the zones held and in those that come; when it is over they go (`Streaming::race`).

- **Drawn as one part beside the zones**, whole, not split by zone: d7_sprintrace_21 has 84
  placements, 56 lights and 2,764 triangles, read in 0.1 s (release build, devbox). Those of
  zones not in stand there too, far off.
- **Solid over each zone's own ground**, as a patch beside the zone's: a zone held isn't read
  again, and what hangs overhead is left out as it is elsewhere.
- **The hold lasts until the grid's props are in**: 2.6 s from 2 km off, drawn. The longest frame
  of it was 36 ms, of the whole race 90 ms (median 31).
- **They vanish with the race**, 8 s after the finish or when it is left; their lamps' light stays
  until the next zone comes, as a dropped zone's does.
- **`--race` is as it was**: its props load with its first zones, so a shot has them.
- **The cars still get stuck** in d7_sprintrace_21 between [3906, 64, 1100] and [3925, 64, 1452]: the
  player, driven as the rivals are, was put back on its path seven times there, the three rivals five times.
  It isn't for want of the props. To be looked into next.
- **Checked**: a store test enters the race from a free drive and has its props in the zones held,
  then none after it; a headless run by the clock drew it to the finish, its first gate in a shot.
  Not seen in a window.

## 2026-12-11: What breaks in Heat doesn't stop a car (decided by Claude, pending review)

The cars got stuck in d7_sprintrace_21 on lamps, bins, trees, benches and hedges: Heat's path runs
straight through them, since there they break. The path and the follower were right; the walls
weren't. `level::soft` now reads from each blueprint whether a car goes through it (FORMATS "What
a car goes through"), and the car's surfaces leave those out.

- **By the data, not by name**: a second health state, or a body only debris meets. It finds all
  the `_brk_` meshes but two, and the fences and hedges that names miss. Two placements of three.
- **They neither fall nor slow the car yet**: it drives through a lamp that stays up. That looks
  wrong, but cars stuck for good were worse; making them fall is the next task.
- **The cops see through them too**, as their sight is checked against the same walls.
- **d7_sprintrace_21** (release build, devbox, without drawing): put-backs from 15 to none; the
  player, driven as the rivals are, finishes in 2:00 instead of 3:19, the rivals in 2:05 to 2:06
  instead of 3:39 to 3:46.
- **d7_sprintrace_16**: put-backs from 31 to 2, the player in 4:28 instead of 8:30. The two left
  are on the bridge at [3409, 109, -1211] and [3419, 109, -1147], where no wall stands on the path:
  not looked into.
- **The load**: a first zone's walk reads 13,132 partitions instead of 6,703, in 0.6 s instead of
  0.3 (one run each, warm, not a timing job), in 3 more reads; its walls go from 3.06 to 1.66
  million triangles.
- **Not seen in a window or drawn**: what is drawn hasn't changed.

## 2026-12-11: What a car hits falls (decided by Claude, pending review)

What breaks in Heat (FORMATS "What a car goes through") now tips over when the player, a chasing
cop or a rival runs into it (`props.rs`), instead of standing there as the car passes through it.

- **It falls whole**: Heat swaps it for broken pieces (`…_dc`), with an effect and a sound. Those
  come later; a pole that goes over reads as hit, one that vanishes doesn't.
- **What counts as hit** is the mesh within 1.5 m of its base, as a box seen in plan: a lamp's
  post, not its arm over the road; a trunk, not the crown. Any speed over 0.5 m/s breaks it, as its
  second health state starts 0.2 below its first.
- **How it falls** is ours, not Heat's: as a rod about its foot, the way the car goes, faster the
  faster it is hit, until it lies along the ground under its top. A foot over twice as long as it is deep (a fence)
  falls on its face.
- **The car loses no speed** and no blow is heard: races stay as they were.
- **A lamp's light goes out with it**: a light now knows the model it is part of (`Light::model`).
- **It stands again when its zone has gone and come back**, with nothing saved. A zone that comes
  brings every zone's lights anew, so all that fell is drawn fallen again then.
- **Hedges stay up**: only debris meets them. Traffic and parked cars knock nothing down.
- **Not found, so never falls**: what stands tilted by more than about 27 degrees, or over 1.5 m from its own
  placement's origin. A car still goes through it.
- **Checked**: unit tests (the fall, under the arm, a fence, a slope, a cop, a rival), a drawn one
  (gone from where it stood, its light out), and, in zone 495 at night on the devbox without a window,
  a lamp hit at 20 m/s: down and dark, then up and lit after a trip 3 km away. 6,560 props break
  round that start. The driving tick and the fall's part of the frame took at most 0.23 and 0.11 ms there;
  the longest whole frame, with its picture read back, was 25 ms. Not a timing job, and not seen in
  a window.

## 2026-12-11: Safehouses (decided by Claude, pending review)

A free drive goes into Heat's 13 safehouses (FORMATS "Safehouses"), which bank the night, open the
garage and switch day and night, as Heat's garage does (`safehouse.rs`).

- **Offered in the box Heat's prefab has**, 40 by 40 m and 10 m high about the door, by a label as a
  race's start is. Where a race starts in it too, the race is offered first.
- **Not while chased**: what Heat's data says sets that (`canentergarage`) wasn't found, so this
  follows how Heat is known to play.
- **All 13 are open from the start**: Heat opens them as its story goes, which nfsh doesn't have yet.
- **The garage is nfsh's own list** over the frame, not Heat's room: the car stands at the door, the
  clock and everything else held. Its N (Y on a gamepad) puts the clock at 13:00 or 02:00, as N
  does while driving. The night is banked on the way in, so switching to day banks nothing more.
- **A car picked is driven from the next start**: this one drives on. Swapping it at the door needs
  its meshes made on the streaming thread; that is the next step.
- **Named by its part of the city**, from its tag's words: Heat's text id for it wasn't found, so
  one may read slightly otherwise there ("BAY VIEW PARK").
- **Checked**: unit tests (the box, banking, held, let go; not chased, far or without a career), and
  a store test of all 13 on the devbox: driven in from 25 m out for 11; at Rockville and Cloudbank
  something stands that way, so the car was put at the door. Each banked, switched the time and drove on 22
  to 48 m in 3 s. The label seen in a headless shot by day and by night, at Eden Shores, where
  it stands before a garage door. The keys and gamepad weren't tried in a window.

## 2026-12-11: The car picked in a safehouse, driven from its door (decided by Claude, pending review)

Leaving a safehouse's garage in another car swaps it in at the door (`safehouse.rs`,
`streaming.rs`'s `Streaming::car`, `drive.rs`'s `Swap`), in place of "driven from the next start".

- **Read and made on the streaming thread**, as a race's props are: the car alone in a scene of its
  own, drawn as a part beside the zones (`CAR` and its number), its pieces moved by that part and
  index (`ZoneRenderer::move_in`). The drawn scene can't take it: its geometry is freed once drawn.
- **Held at the door with LOADING** until its part has been taken in, not only read, so it is never
  driven unseen. It waits behind a zone being read (2.4 s in all on the devbox). No frame waits: the
  longest step meanwhile was 0.3 ms.
- **The first car goes out of sight**, its instances moved under the world each frame as the parked
  cops are; its memory stays, being the scene's. A car drawn as a part goes with its part when the
  next comes, so the memory of the one before is given back. Going back to the first car makes it
  again as a part rather than showing the hidden one: one path, at the cost of a car's memory.
- **Its engine sound and exhaust setting** are read on the same thread and handed to the sound thread,
  which takes the new engine at its next buffer; the old engine is dropped there.
- **One that can't be read** (or drawn) leaves the old car driving, said on stderr.
- **Without streaming** (a drive gathered whole), the car picked is still driven from the next start.
- **Checked**: unit tests (the swap, the held car and one that can't be read, the part given and the
  one before dropped on a GPU, a part's instance moved in a draw test) and the store test at Eden
  Shores: out in the BMW M3 E30 with its exhaust pops kept, then back in and out in the GT-R. Not seen
  or heard in a window.

## 2026-12-11: A main menu and a pause menu (decided by Claude, pending review)

`nfsh` with no command plays, under a main menu; a drive pauses (`menu.rs`, `view.rs`'s `menu_pick`,
`main.rs`'s `play_store`).

- **Over the drive, not before it**: the world and the career's car load as `view STORE 494 --drive`
  always did, held under the menu, as a safehouse's garage holds it. One path into the game; the
  menu shows over the city rather than a blank screen.
- **nfsh's own list**, in the HUD font as the garage's, not Heat's Rime screens (unread).
- **Main**: Continue career (only when a save is kept), New career, Quit. **Pause** (Esc, or a
  gamepad's Start): Resume, Quit; Esc or Start again resumes. Esc in a drive used to quit at once;
  now it pauses everywhere a car is driven (a fly-through still quits).
- **New career** never deletes: the save kept is moved to `<save>.before-new` (one kept, the older
  replaced), the first starter is driven (brought as a safehouse's pick is), and the new career is
  kept once it earns, as any new one.
- **Where `nfsh` alone finds the game**: `$NFSH_STORE`, else the folder nfsh is in when it holds a
  store's index (an install or the disc); else it says so with the usage, exit 2. The disc's start
  files and the setup screen's play add `--menu` (`setup.rs`'s `PLAY`).
- **Checked**: unit tests (rows, selection, held and let go, a new career setting the save aside)
  and a store test: held under the menu, New career brings the BMW M3 E30 and drives it, paused by
  Start and resumed by it, paused and quit. Not seen in a window (no window unattended).

## 2026-12-11: The map from the road network (decided by Claude, pending review)

A minimap in the drive's HUD and a full map on a key, with a waypoint (`map.rs`; lines and boxes
added to the text pass, `text.rs`'s `Shape`).

- **What Heat's data holds**: its minimap and map are Rime UI (`ui/hud/hud_minimap*`, `ui/map/*`:
  widgets, POI widgets, info panels), which nfsh doesn't read (as the menus). The roads come from
  its road network (`frostbite::roads`, 6,418 edges: 49,698 lines every 12 m at most; 9,507 for
  the full map, straightened to within 6 m), the places from its events and safehouses.
- **Plan**: east is -x and north +z (the world is right-handed, y up); the minimap turns with the
  car, the way ahead up, 260 m from its middle to its edge; the full map is north up and fits the
  roads in the frame.
- **Marks**: the races a free drive meets at this time of day (blue), the safehouses (green), the
  chasing cops (red), the waypoint (yellow, kept at the minimap's edge when off it, its distance in
  miles or feet above). Heat's own icons aren't drawn (Rime); squares and the player's arrow are.
- **Keys**: M or a gamepad's Y (North, free while driving) opens it; held like the menus (nothing
  moves, the clock stands still). The cursor moves with the arrows, WASD, the left stick or the
  d-pad; Enter or A sets the waypoint on the race or safehouse within 18 px, else the road, else
  where the cursor is; Backspace or X clears it; M, Esc, B or Start close it.
- **No route** along the roads to the waypoint yet: the mark and its straight-line distance only
  (a route since 0.181.0: "The waypoint's route").
- **Checked**: unit tests (plan, the minimap's turn, the full map's fit, straightening, roads near
  a point and the nearest, the picks, the cursor, marks kept at the edge, distances, the scissor),
  a store test of Heat's roads, and headless shots of zone 495 with the minimap and with `--map`.
  Not seen in a window (no window unattended).

## 2026-12-12: Weather, wet roads and particles (decided by Claude, pending review)

Rain and wet roads as Heat's weather controller runs them, tyre smoke, sparks and spray, in a
small particle pass (`frostbite::weather`, `particles.rs`, render `particles.rs`; FORMATS "Weather").

- **The weather is Heat's controller, read** (`AllDriveWeatherController`): its two state machines,
  its rolls (half stop the rain, a sixth raise it a step, a third to a downpour), its waits (60 to
  300 s dry, 30 s raining), each state's rain and wetness (0, 0.3, 0.7, 1), the wetness's second
  step after 10, 20, 10 or 180 s, the eases (rain 5 s, wetness 10 s). It rains about a seventh of
  the time. A window's drive or flight starts dry as Heat's does; shots and headless paths stay dry
  unless `--weather` holds a state, so the history views and timings stay comparable. The seed is
  `--heat-day`'s, else the clock.
- **Wet roads** (`zone.wgsl`'s `wet_shade`): what faces up, as wet as the wetness, is darkened by
  up to half and reflects the sky as water does, Schlick from 2% to Heat's rain `Smoothness_`
  (0.45, its `_wetness_rain_ve` environments), with a sun highlight; ground, asphalt and opaque
  meshes, not cars or decals. Heat's deferred programs' use of `Smoothness_` isn't read, nor its
  post-rain (0.9) and `WaterCycle` values, nor puddles. The wetness rides in the push constants'
  `eye.w` fraction (they are at 128 bytes, the HD 630's limit).
- **Not yet**: the sky and light in rain stay the time of day's (Heat's rain environments only set an
  EV of 13.75 and shader values; which look Heat lays under rain isn't followed); rain falls under
  roofs (kept off them since 0.188.0, "Rain kept off what is under a roof"); the rain's sound (since 0.182.0, "The rain heard"); the wind's roll. Each is a later task.
- **Particles**: one instanced draw over the graded frame, after the sky, depth-tested against the
  scene (read only) and blended premultiplied, so a spark adds light and smoke covers; a fixed pool of
  768 (the oldest replaced) and 1,536 raindrops, one 48-byte instance each, written by
  `vkCmdUpdateBuffer` before the frame's rendering: no allocation per frame. Not fogged or graded,
  lit by one brightness from the time's sky and sun. Heat's emitters are emitter graphs (FORMATS);
  their rates, sizes and colours here are ours.
- **Smoke** from each tyre by its slide or spin (`Skid::by_tyre`, the skid sound's thresholds), up
  to 60 puffs a second a tyre, rising, growing to about 2.5 m and fading over 2 s; none on a wet
  road, where the rear tyres throw **spray** as fast as the car goes. **Sparks** from a blow (from
  3 m/s closing, two per m/s, at most 40) where it struck (`Blows::at`, the hardest touch), and along
  a wall while scraping; the driven car's only.
- **Rain** as streaks in a 24 m box round the camera, each drop placed by its index and the time
  (no state), on the world's grid so it doesn't slide with the camera; none within 1.5 m of it.
- **Checked**: unit tests (the rules, the machines over hours, holding; the pool's size and
  replacement, ageing, rates at any frame rate, soft blows, spray, the rain), a store test reading
  the controller (equal to its values above), a device test (a particle drawn in front, hidden
  behind), and headless shots of race d7_circuitrace_01's grid with `--smoke` (dry) and in a
  downpour. Frame time on the HD 630 queued as a timing job (the speedway path dry and in a
  downpour). Not seen in a window (no window unattended).

## 2026-12-12: The crash check, a headless soak (decided by Claude, pending review)

The finish line needs "no known crash"; nothing had driven nfsh for longer than a test's few
minutes. The check is `view --drive --soak MINUTES [--seed N]` (`soak.rs`, `view.rs`'s `soak`)
and `bench/soak.sh`, run as an autopilot job, never in a window (no window unattended).

- **The window's frame, headless**: the same steps as `View::frame` while driving (the car,
  cops and rivals stepped, moves and lights uploaded, zones streamed in and drawn, the fallen
  props, the chase camera, the weather and particles, the HUD) rendered into an offscreen target
  at 1280x720 each frame and read back, the clock running as `--day-minutes` says and the night
  banked at dawn. Sound is left out (no device unattended; the radio and engine threads are not
  soaked: a later task if they ever show a fault). `Drawn::render` now uploads the frame's moves,
  as a window's frame does (shots and paths pass none).
- **The pilot** (seeded xorshift; the weather's run takes the same seed): toward a road place 80 to
  400 m off at 22 m/s with the cops' `toward`, `Unstick` backing off walls; a met race is entered
  (at most one a minute) and driven on its path by the rivals' `Follower`, left after 8 minutes;
  stuck within 10 m for 20 s, it is put on the nearest road 30 m or more away; every 3 minutes it
  jumps, alternately 400 to 1,500 m off and to a race start of the time of day, held still while
  the zones come (at most a minute). Its straight-line driving gets stuck often: it is a stress of
  the systems, not a driver, and the jumps carry the streaming.
- **What is logged**: a line a minute (frames, longest frame, longest car step, resident and peak
  memory from `/proc/self/status`, where, racing/chased/roaming, the time and wetness, jumps,
  races, rescues), and a summary whose memory trend compares the least resident memory of the
  first and last quarters (the floor each settles to as zones come and go), as MiB an hour.
- **A hang** is no frame for 2 minutes: a watchdog thread says so and exits 3. A crash is the
  process's own exit; `soak.sh` reports either and runs the next leg.
- **The legs**: a day free drive (`MINUTES`, 120 by default, a game day every 24 minutes, Heat's
  weather running), a night chase in a downpour (`--cop --night`), and race d1_circuitrace_07
  in the rain, a third as long each. The career is a fresh file each leg (`NFSH_SAVE`), never the
  owner's.
- **Checked**: unit tests (the trend, a leak shown, the minute lines, the seed, the rescue and
  jump picks, the options) and short live soaks on the devbox: 4 to 8 minutes each, a race met and
  driven (d1_circuitrace_07's gates and laps), a chase to a bust, the clock through a night,
  rain coming; about 20 to 35 frames a second, longest frame under 100 ms, resident memory 0.6 to
  1.1 GiB after a load peak of 1.9 to 3.0 GiB. Two pilot faults found by them and fixed: a stuck
  car whose backing kept resetting a speed-based timer (now by distance moved), and a rescue
  sampling far places when none was near (now the nearest). The multi-hour run is queued; its
  result is the next entry.

## 2026-12-12: The crash check's first soak (decided by Claude, pending review)

`bench/soak.sh` at 013da9e, seed 1, headless on the devbox's HD 630 (job
2026-12-12-006-soak-013da9e, 3 h 23 min of wall time for 200 minutes of driving):

| leg | minutes | frames | longest frame | longest car step | peak | resident floor, first → last quarter | trend |
|---|---|---|---|---|---|---|---|
| day, clock and weather running | 120 | 175,941 | 335 ms | 51.3 ms | 1,867 MiB | 730 → 724 MiB | −4 MiB/h |
| night chase, downpour | 40 | 59,974 | 110 ms | 36.5 ms | 2,387 MiB | 689 → 688 MiB | −2 MiB/h |
| race d1_circuitrace_07, rain | 40 | 79,678 | 377 ms | 37.0 ms | 3,017 MiB | 616 → 644 MiB | +57 MiB/h |

- **No crash, no hang, no panic** in any leg; every leg exited 0. The day leg went through five
  game days (night and day, dry to wet 1.00), 28 jumps, 14 races entered and 10 rescues.
- **No memory growth.** The day and chase legs are flat. The race leg's +57 MiB an hour is 28 MiB
  over 40 minutes, inside the minute-to-minute swing of every leg (resident memory moves by 100 to
  400 MiB as zones come and go); the 2-hour day leg, the one long enough to show a leak, shows
  none. Peak memory is the load (the first minute), never reached again.
- **Hitches, not stalls:** two frames over 300 ms (day minute 7, race minute 14), both just after
  a jump, when a block of zones arrives; every other minute's longest frame is under 120 ms. Left
  as they are: a jump is a teleport no player makes, and driving never showed one.
- **Coverage gaps found, not faults:**
  - Three met races were left with "its grid's ground didn't come" (the grid's zones not streamed
    in time after a jump): the race is given up cleanly, as designed.
  - The chase leg's cop busted the pilot at 93 s, and no new pursuit came for the remaining 38
    minutes; the leg was mostly a night drive in a downpour (with 5 races). A later task re-arms
    the pursuit in the soak so a chase leg chases throughout.
  - The race leg's race was finished (1st of 4 at 4:48) and, as a `--race` drive's race stays,
    nothing else was met for the other 35 minutes, which were a rain drive. Its minute lines kept
    saying "racing"; they now say "roaming after <race>" once it is finished.
- **What to do with it:** nothing to fix in the engine. The soak stays the crash check; it is rerun
  after a release that touches streaming, physics or the frame loop.

## 2026-12-12: The car step's cost (decided by Claude, pending review)

The whole game timed (0.178.0) found the car step reaching 27 to 41.5 ms. `Driving::step` now
times its parts (`StepTimes`; the soak prints the longest step's), and temporary timers inside
the traffic split it further, in 2- and 3-minute race legs (d1_circuitrace_07, rivals, traffic,
a cop; release build, headless on the HD 630, seed 1):

- **Named and fixed:**
  - *New ground taken* (`Traffic::stand_on` → `keep`): 41 to 48 ms, once per zone in or out.
    `Surface::covers` read each cell's list for every place within 800 m; each patch now keeps a
    bit per cell (`filled`), and it is ~0.
  - *Two traffic cars at an intersection* (`give_way` → `Crossing::meets`): up to 16 ms, every
    point of one path against every point of the other's (~300 each). Each path keeps its
    square, and only its points near the other's are compared: 0.16 ms at most.
  - *Ground under each traffic car's lane* (`Vehicle::tick`): a full height lookup a car a tick,
    up to 10.6 ms a step; `covers` says as much for whether its lane has ground, ~0.04 ms.
  - *A car joining* (`joins`' sight checks): up to 22 ms, every patch walked along each line,
    allocating and sorting each cell's walls. A patch the line misses is skipped, a cell's
    walls are read in place, once per line, and walls wholly below or above the line (kerbs)
    are passed over: 13 to 17 ms at most now.
- **Remaining, not fixed here:**
  - *The traffic's wheels* (`Car::suspend` → `Surface::height`): 0.3 to 3 ms a tick for ~24
    cars. A lookup reads ~70 triangles a cell (up to 6,099) in each of the up to 3 overlapping
    zone patches holding the point, at ~10 ns each even with the data in cache: 1 to 4 µs a
    lookup, 450 a tick. Tried and dropped, as they didn't move it: 4 m cells (27 triangles a cell),
    a cell's triangles stored side by side, a quick extent test before each triangle's, and a
    per-car cache of the triangles round it (slower: thousands in the dense spots, scanned
    whole). What would: a finer index in the dense cells, or one patch per point instead of
    overlapping ones. That is the next task.
  - *The sight checks when a car joins* (up to 8 tries of 5 lines each): 13 to 17 ms at most,
    once every 0.25 s at most.
  - *Ticks per step:* a headless frame takes ~45 ms in a race, so a step runs 6 to 12 ticks
    (`TICK` is 1/120 s); in a 60 FPS window it is 2. A step's time is that many ticks' worth.
- **After** (3-minute race leg, 4-minute free leg): the race's longest step per minute is
  41.9, 30.4 and 33.1 ms (traffic 36.5 ms of the first, in the start's dense blocks), its median
  frame 50.4 ms (44 to 47 ms in the runs before; a single run, not a timing). The free leg's
  longest step per minute is 0.8, 0.8 and 2.1 ms (15 ms once in 4 minutes). The zones test
  (`a_free_drive_leaves_the_zones_it_started_in`, unoptimized) has its longest step at 28.7 ms,
  20.5 ms of it the player's own step just after being put elsewhere.
- **Why it is decided so:** the goal was under 2 ms in a race; the spikes found are gone, and
  what is left is one structure (the surface's lookups) whose fix touches every car's physics
  and needs its own measurement, so it is its own task rather than this one grown.

## 2026-12-12: The wheels' ground lookups (decided by Claude, pending review)

The car step's cost (0.179.0) left the traffic's wheel heights (`Car::suspend` →
`Surface::height`) as its largest part. Measured with the race leg (`view 495 --drive --soak 3
--race d1_circuitrace_07 --cop`, seed 1, release, headless on the HD 630), with a timer round
every lookup (a temporary patch, not committed). These are single runs, not timings; the same
build varies by about 20% from run to run:

- **What a lookup does:** it reads about 270 triangles over 2.6 patches. The zones' patches
  overlap by their 150 m margins, and about 10 of those triangles hold the point (roads, ground
  and decks in layers, repeated in each patch). On main it took 6.8 µs, about 500 lookups a step.
  Run twice in a row, the second (cached) pass took 2/3 of the first's time. So the arithmetic
  over so many triangles costs more than the memory reads.
- **Changed:**
  - Each patch lists the triangles over each cell one after another (`Patch::lay_out`), with
    each one's square in the cell in 4 bytes (`Boxed`, rounded outward and widened by 10 cm,
    past `on`'s slack). A lookup scans the squares, building a mask 64 at a time, and reads only
    the triangles whose square holds the point (about 1 in 6). Lookups now take 3.8 to 4.6 µs,
    and heights take 1.8 to 2.6 ms of a 6 to 8-tick step instead of 3.4. A test checks that the
    heights are the same as the lists found, including on the triangles' edges.
  - The triangles are kept once and named by number in the lists. Copying them into each cell
    instead (1.7 copies each) was no faster (3.83 against 3.87 µs) and took 60% more memory.
    Numbers cost 4 bytes per entry more than before, minus a list header per cell: about 15% more
    memory per patch, ~6 MB for a zone of ~850,000 triangles (counted from the patches' sizes).
  - *Traffic's join places near the player* (`Traffic::keep`, when new ground comes): this read all
    74,825 of the city's places. After a race's load had pushed them out of memory (to zram),
    that took 15 to 36 ms the first time, against 0.8 ms right after. `Rows` sorts the places'
    numbers by 800 m rows and then x, and `keep` reads only the three rows' stretches near the
    player. This step now peaks at 15.5 ms.
- **Tried and dropped:**
  - The box test with branches (6.6 µs).
  - The mask without the boxes changed nothing: the cost is per triangle tested.
  - One patch per point, which would cut the 2.6 patches to 1: not exact. A zone's patch
    lacks a neighbour's buildings that reach over the border. Patches are gathered from
    different scenes, so a triangle's copies can't be told apart cheaply, and heights must
    stay the same.
  - Finer cells: the triangles' squares are about 5 m across, so 2 m sub-cells would list
    each triangle about 14 times (3 to 8 times the memory) to scan about 3 times fewer.
- **Left, and why the 2 ms goal isn't reached:** the race's longest step per minute is still
  35.5 ms and 20.4 ms (main 37.0 and 25.7 in the same run). Most of the 35 ms is a traffic car's
  sight checks as it joins, which 0.179.0 already named (13 to 26 ms, `joins` →
  `Surface::sees`, once every 0.25 s at most). The rest comes from the 6 to 12 ticks a ~45 ms
  headless frame holds, where a 60 FPS window has 2: at 2 ticks, the same work is about 1.5 ms of
  heights a step. The next step toward the goal is the sight checks (walls by cell are already
  read in place); the goal stays a windowed one.

## 2026-12-12: A race's grid away from its locator (decided by Claude, pending review)

Five of the 78 races a free drive meets placed no rivals, because `race::slots` looked for
a spawn grid only within 20 m of the race's grid locator. The routes' ebx do not name one
grid as the start by reference: the route's interface links into its grids (one field's name
found by its hash, `GridLocators`, others not), its 2x2 grids being the start's and its 1x1
grids linked from the checkpoints, the places a car is put back along the way. So the grid is still chosen by place, in this order:

- **A grid within 20 m of the locator**, as before.
- **Else the nearest grid of several cars within 250 m** (`GRID_FAR`): `d7_circuitrace_11`
  (58 m), `d7_circuitrace_04` (84 m) and `d3_offroad_circuitrace_10` (206 m) keep their 2x2 grid
  along their circuit, near the start of its path. 1x1 grids never count here: they are put-back
  places along the route.
- **Else a 2x2 compact grid on the locator** (`FALLBACK`): `d4_sprintrace_21` places no grid at
  all. `d7_sprintrace_22` also gets it: its two 2x2 grids stand 1.6 km south of where its gates
  and its path from the gameplay info collection begin, so starting there would mean a 1.6 km
  drive before the first gate. Its event's start is at those grids (Heat may drive the cars
  from there to the route; nothing read so far says so), so entering it puts the car on the
  route's start instead.
- **Rivals pick up the path where they start**: a `Follower` now begins at the path point
  nearest the player's slot within the path's first half (before, at its first point; a rival
  over 200 m along could not find its place).

Checked: a store test reads every free-drive race and requires its rival slots (up to three,
as many as the grid allows by its racers) and a start within 50 m of its path; the five
drove a headless race soak each, 8 minutes at seed 1: each put 3 rivals on its grid (4 slots;
8 racers by Heat's grid, 12 for `d3_offroad_circuitrace_10`), none failed or crashed, the
longest frame 82 ms.

## 2026-12-12: The waypoint's route (decided by Claude, pending review)

A set waypoint shows the shortest way to it along Heat's roads, on the minimap and the full map
(`map.rs`'s `Roadmap::route`, `Map::follow`).

- **The graph is Heat's own**: a way is a road edge driven one way, there where one of its road
  lanes (`LaneKind::Road`, `Layer::Roads`) is driven that way; it leads on where those lanes'
  continuous links (`Roads::onward`) go. One-way roads stay one way. A car may change lanes
  along an edge, so a turn open from any of its lanes driven that way counts (Heat's lane
  choice for a turn isn't followed). Offroad, illegal and plot layers aren't routed through:
  the city's roads only.
- **Only the joined part**: the largest part where every way reaches every other (9,822 of the
  11,538 ways; the rest are stubs and lanes that lead nowhere or only into other layers).
  Routes start and end on it, so a route is always found between two snapped points.
- **Shortest by length in plan** (Dijkstra), not by time: Heat's GPS weighting (speed classes,
  turns) isn't read. From and to the nearest point on such a road within 300 m; farther, no
  route (the straight-line distance as before).
- **Kept up as the car drives**: what is behind is dropped; over 40 m off it, it is found again,
  at most once a second. The distance over the minimap is the route's when there is one.
- **Checked**: unit tests on a square with a one-way side (the way round, along one road either
  way, kept, found again off it, dropped with the waypoint) and on the store's network (a route
  across the city, 6.5 km straight, 7.7 km driven, about 10 ms in a debug build; 20 one-way
  roads driven against are never driven down); headless shots of zone 495 with `--waypoint
  400,900`, minimap and `--map` (an 8.7 km route along the roads). Not seen in a window.

## 2026-12-12: The rain heard (decided by Claude, pending review)

The rain is heard as Heat's two weather patches play it (`frostbite::rain_sound`, `rain.rs`;
docs/FORMATS.md, "The rain's sound"): the world's rain bed, light into medium, and the rain
hitting the car, light into medium, louder the harder it rains and quieter the faster the car
goes. Both follow the weather's eased amount (`Weather::amount`), so they fade in and out
with the weather's 5 s ease.

- **`Rain` and `RainIntensity` are the weather's amount**: both patches' controls are mixer
  values and parameters the game sets; nfsh gives both the eased rain amount, 0 to 1 (0.3 a
  drizzle, 0.7 rain, 1 a downpour). So the bed reaches all medium at 0.5 and half level at a
  downpour, and the hits' heavy group (from 2) is never reached; it plays the medium
  recording anyway.
- **The crossfade, a reading**: a `MultiCrossfaderGroup` is full at its `FadeBegin` and
  crossfades into the next group by that one's begin, cosine (equal power); the first holds
  below its begin, the last above. It agrees with the engine's noise tiers' reading where
  groups meet. Two groups playing the same recording add by power, being two voices out of step.
  The bed's `CrossfaderNodeData` is taken as light at 0 and medium at 1 (its inputs are audio
  connections not followed).
- **The hits stop while dry**: at a rain of 0 the patch would play the light recording 12 dB
  down; Heat starts and stops it by game code not read, so nfsh plays the hits only while it
  rains, fading out over 40 ms at the end of the weather's ease.
- **The bed's speed scale is left at 0 dB**: its speeds are unconfigured parameters (0 to 0),
  a range of nothing, read as its low end as nfsh's other scale-clamps are; the configured
  -12 dB is the top it would reach.
- **Not played**: the bed's wind (`bed_wind_strength` by `WindStrength`: nfsh's weather has no
  wind strength), the `Tunnel` duck (nfsh knows no tunnels: never ducked), the jump and
  onboarding mixers, the quad bed's four channels' placement (mixed down to one, as all
  nfsh's sound is mono), the hits' 3D position on the car and the reverb sends.
- **Levels**: each patch at its graph's loudness against the engine's (88), as the siren
  and helicopter are: the bed 18 dB, the hits 13 dB under the engine's level at 0 dB.
- **Read with the engine sound**, at the drive's start, whatever the weather: the rain may
  come later. Four recordings, decoded once.
- **Checked**: unit tests on the crossfade, the gains (silent dry, a downpour's medium at 0 dB
  standing, 18 dB down at 100 mph) and the player (silent dry, louder with the rain, fading
  out, quieter at speed, finite on bad input); a store test reading both patches and their
  four recordings from the owner's data. Not heard on a sound device (the devbox runs headless).

## 2026-12-12: The crash heard (decided by Claude, pending review)

What a car knocks over (DECISIONS "What a car hits falls") is now heard as it breaks, with the
recording Heat's own data names for it (FORMATS "What breaking sounds like"; `level.rs`'s
`Crash`, `crash.rs`).

- **Which recording**: the sound in the broken health state's `Objects` where there is one (trees),
  else the one the broken pieces' (`…_dc`) collision sound map names, followed up its parents
  (lamps, signs, bins). 118,590 of the city's 173,948 breaking placements are heard so, by 78
  recordings; the rest name neither and stay silent.
- **Read as the zones come**, on a thread of their own (`Recordings`), so a hit never waits: the
  start's zones at once, each later zone's when its ground arrives. In the zone 495 test the lamp's
  recording was in before the car reached it. Reading what breaks sounds like adds about 10 ms to
  that zone's walk (~300 to ~310 ms, three runs each, not a queued timing).
- **How loud**: as a blow, by how fast the car hit it (`blow_gain`), at the blows' level; another
  car's crash fades with distance as the square of the way, to nothing 60 m off. Heat's own
  crash parameters (the patch's 556 parameter configs) aren't read. Variations take turns; at
  most six play at once.
- **EA layer 3 fixed on the way**: three of the 78 (tree trunks, a stone wall) code granules above
  the rebuilt frames' 320 kbit/s; the main data is now laid out as one stream with the full bit
  reservoir, so they decode. Every earlier store test still passes.
- **The car loses no speed**, from the data: the standing part is fixed and massless (a lamp's on
  the debris layer, which cars pass through), and its pieces are 1.7 kg each for a lamp. Nothing
  found says otherwise.
- **Not yet**: the broken pieces (`DebrisClusterData`: the `…_dc_mesh` parts, their velocities and
  6 s lifetime) are not drawn, the prop still tips over whole; the crash's effect
  (`EffectReferenceObjectData`, `fx_car_col_wood_l` for a tree) isn't shown; the pieces' contact
  sounds as they land aren't played.
- **Checked**: unit tests (the gain by speed and distance, the player plays once, takes turns,
  ends, refuses silent or empty, caps; a hit told once with its crash and whether the player's;
  cops' and rivals' told as not); store tests (the whole city's crash counts, the lamp's and the
  tree's recordings decoding); and the zone 495 lamp hit headless: its hit told, the street-light
  pole's recording read (8 variations), playing at 0.80 with a peak of 0.77. Not heard on a sound
  device (the devbox runs headless).

## 2026-12-13: What is hit breaks into its pieces (decided by Claude, pending review)

What a car knocks over (DECISIONS "What a car hits falls") is now drawn as the pieces Heat's
data breaks it into, thrown by the hit and lying on the ground, instead of tipping over whole
(FORMATS "What breaking leaves"; `level.rs`'s `Debris`, `shards.rs`, `props.rs`).

- **Which pieces**: the broken health state's pieces blueprint (`…_dc`): its `DebrisClusterData`'s
  composite mesh, each part drawn on its own. A lamp's broken state holds nothing else, so the
  whole lamp becomes its head and its post. 169,827 of the city's 173,948 breaking placements
  break so, by 766 pieces blueprints; the rest still tip over whole.
- **Held, not loaded on the hit**: each zone holds 4 instances (`PIECES_HELD`) of each part of
  each pieces blueprint it has, placed nowhere and drawn only once used, so a hit never waits on a
  read. A fifth of the same kind in one zone takes the oldest's pieces. They are held at their
  finest LOD only: they are seen near the car, for seconds.
- **How they move is ours**: Heat's physics isn't read. Each part is a box of its
  `PartBoundingBoxes`, starts with its data's `LinearVelocity` and `AngularVelocity`, and a part
  that reaches down to the car's bumper (0.5 m) takes the car's velocity there times
  `PushVelocityMul`, as a push on a rigid body, so a post is knocked out at its foot and turns
  over. They fall, bounce (0.2) and slide (friction 0.6) on the ground by their corners, rock to a
  stop, and go after `RuntimeClusterLifetime` (6 s for a lamp), as the data says. The random
  parts (`PushVelocityRndMul`, `InitRotationRndMul`) aren't applied; pieces don't meet each
  other, walls or cars.
- **Gone after their lifetime, and the object with them**: nothing stands where it stood until
  its zone has gone and come back, as before.
- **Its effect isn't shown yet**: the broken state's `EffectReferenceObjectData` (a tree's
  `fx_car_col_wood_l`) names an emitter graph (`fx/nfs18/car/collision/emitters/…`), a format
  of its own; reading it is the next task, not guessed from its name here.
- **What it costs**: zones take 6 to 20% more GPU memory (zone 495 162 MiB, was 154; 494 114,
  was 101; 465 64, was 54), the pieces' meshes, held again in each zone that has them; the
  lamp test's peak memory 2.33 GB, was 2.14. Sharing them across zones is a later task. The
  fall's part of a frame took at most 0.28 and 0.39 ms in two runs, and 6.4 and 6.5 ms in two
  others, each time its first draw after the hit (was 0.10 ms on main); timed step by step on
  a rerun, giving the pieces their place and putting the lamp away took 0.08 and 0.11 ms on
  that first touch of memory after the load. The driving tick took at most 0.33 ms. Not a
  queued timing.
- **Checked**: unit tests (a lamp's head and post thrown, come to lie on the ground and gone at
  6 s; drawn where they stood before they move; no ground; what has pieces breaks into them,
  what has none it can read falls whole; a scene holds each part placed nowhere, after what
  stands); a GPU test (put away, its piece drawn where it stood looks as it did, one not held
  passed over); the whole city's counts; and the zone 495 lamp hit at night headless: in
  pieces, its post lying along the road with its head by it, its light out, and standing again
  after a trip 3 km away. Not seen in a window.

## 2026-12-13: What breaks throws its debris (decided by Claude, pending review)

What a car knocks over now throws its crash effect: the broken health state's
`EffectReferenceObjectData` (a tree's `fx_car_col_wood_m`), read from its emitters' own graphs
(FORMATS "What breaking throws"; `frostbite::emitter`, `particles.rs`'s `Pool::effect`), not
guessed from its name. Heat itself isn't run; this follows its data.

- **Read once, with the zone**: each zone reads the effects its breaking placements name, as it
  reads their pieces, so a hit never waits on a read. A hit carries its effect, placed by its
  `BlueprintTransform` in the object's space and turned as the object stands.
- **What is followed**: each emitter's count (its `SpawnRate` over its `Lifetime`, at most
  `MaxCount`, 64 at most of ours), `StartDelay`, `SpawnProbability`, the particles' life and its
  random share, size, speed, direction (turned as the object stands), the share of the car's
  velocity they take (`InheritSpeedAmount`), the sphere or box they start in, gravity, drag,
  colour (`SpawnColorRandomData` times `UpdateColorData`), opacity and size over their life,
  and the bounce off the ground (`Restitution`; below 0.7 m/s they lie, and slide to a stop,
  0.8 kept a bounce, ours). They are the particle pool's (`POOL`), drawn as its other
  particles are: soft quads of one colour.
- **A cubic is scaled, then clamped**: `PolynomialData`'s order isn't written; clamped first,
  the crash dust would grow tenfold, to 30 m. Spawn processors read their evaluator at 1
  (`EfOne`).
- **Textures aren't in the store**: the debris atlases (`tx_dbr_…`) and smoke textures the
  emitters name have no res in the store (the import kept none). A solid particle (constant
  opacity) is drawn at its colour times an 18% grey card (`SOLID_TEXTURE`), since Heat's debris
  colours (up to 2.5) multiply dark atlases; drawn at its colour alone, a palm's burst was a
  white blob. Dust and smoke keep their colour. Re-importing those textures is a later task.
- **Left out**: emitters on the camera's lens (`CameraSpace`), meshes animated by their
  vertices (the sparks, `UpdateVertexAnimData`), and the palms' `NeutrinoEmitterEntityData`
  branches and leaves (another format). Mesh emitters (splinters) are drawn as quads of their
  size. Rotation, texture frames, `UpdateClipScaleData` and `WorldWindData` aren't applied;
  a car's lights don't light them.
- **Checked**: unit tests of the cubic and of the pool (counts, delay, bounce, the way thrown,
  the car's speed carried); the birch's effect read from the store; a GPU test that drives
  into a palm in zone 495 at midday headless: its effect thrown at the hit, 51 particles at
  most, its chips gone by 2.5 s (shots seen: a dark burst round the palm). Around zone 495,
  9,795 of 92,445 breaking placements start one of 11 effects that read. Not seen in a window.

## 2026-12-13: The soak chases and races throughout (decided by Claude, pending review)

The first soak's chase leg was busted at 93 s and drove the other 38 minutes with no cop, and its
race leg finished its race at 4:48 and roamed for 35 minutes (2026-12-12, "The crash check's
first soak"). Both legs now keep doing what they are for:

- **A pursuit over starts again** `REARM_AFTER` (30 s) after it ends, busted or escaped, unless a
  race is being driven: long enough for the cops to pull up and the helicopter to leave, so those
  ends are soaked too. `Cops::rearm` parks the cars left standing, repairs every car, clears the
  waves, the takedown hold and the calls, and sends the new pursuit's first cops behind the car,
  as `add_cop` does (the cars placed at the start are reused; the scene is fixed once drawn).
- **An escape carries its heat, a bust doesn't:** the next pursuit starts at the escaped one's
  score (`Pursuit::carry`, Heat's night heat), so a long chase leg climbs the heat levels
  (more cops, waves, roadblocks, the helicopter) instead of replaying level 1; a bust starts from
  none. Heat clears the heat on a bust; whether its night keeps an escape's score exactly so is
  not read from its code, only from its heat values' naming (carried heat).
- **A `--race` race finished is raced again:** `RACE_GAP` (60 s) after the finish the car is put
  on the race's start, held there till its zones are in (as a jump is), then `Driving::regrid`
  puts each rival on its slot with a fresh run and the countdown runs again. A met race is still
  left after its finish, as before.
- **Seen in the minute lines** as "N pursuits again, N races again"; `bench/soak.sh` now keeps the
  pursuits' start and carried-heat lines.
- **Checked:** unit tests of `Cops::rearm` (nothing while running; after a bust a fresh pursuit,
  one cop behind, all repaired; after an escape its heat carried), the pilot's pause before it,
  and `Driving::regrid` (nothing unfinished; the car and rival back on their slots, fresh runs).
  Not yet soaked: `bench/soak.sh` is queued on autopilot after the release.

## 2026-12-13: The look in rain (decided by Claude, pending review)

The handoff asked which look Heat lays under its rain, and to darken the sky, sun and fog as
it says. Heat isn't run; all of this is read from its ebx (`docs/FORMATS.md`, "Weather": "How
the look is laid", "What the look changes").

- **Heat darkens nothing by day.** Each database lays its `_wetness_rain` look over its own
  neutral and post effects, blended by its visibility, and only the fields a component lists
  count. By day those are shader values (`IsRaining`, `Smoothness_`, `WaterCycle`), the bloom's
  sharpness, the wind and `EV` 13.75. `EV` is the manual exposure: every look runs automatic
  exposure clamped to its `MinEV` to `MaxEV`, which the rain look doesn't touch, and the
  midday post effects already set 13.75. So the day's sky, sun, light, fog and exposure stay as
  they are in rain, and nfsh leaves them. The overcast look stays one of Heat's day's picks, not
  a weather.
- **The night closes its fog in.** The night's rain look also sets its fog: 25 to 400 m
  (from 50 to 3,200), its own curve, the height fog's visibility 2,500 m (from 5,500).
  nfsh reads each time's fog with its rain look over it (`lighting::RAIN_LOOKS`) and blends
  the two (`Fog::blend`: numbers and curves linearly, switches at half way) by the look's
  visibility.
- **The visibility follows Heat's timelines** (`Weather::look`): when the eased rain is above
  0.1 the look waits about 34 s, then comes in over 42 s; once it is at or below 0.1 it goes
  over 28 s. The numbers are `tod_day09_schematic`'s (onset and drying timelines, their
  `PlaybackRate`s 0.03 and 0.06); the other databases' schematics weren't compared. nfsh's
  ramps are linear (Heat's curves ease in and out), and the drying starts at once (Heat's
  hold loop gates it; how its external time track places the drying wasn't followed). A held
  `--weather` rain has it in full from the start, so a shot shows it.
- **Sent when it moves**: the fogs live in one buffer read by the zone and post passes; the
  window and soak send them again (`ZoneRenderer::set_fogs`, recorded with the frame's moves)
  when the look has moved a 64th or reached either end, at most about 110 times in a rise.
- **Not done**: the post-rain look (its `Smoothness_` 0.9, wetter roads after the rain); the
  `WaterCycle` vector's animation; the bloom's sharpness and the wind (nfsh reads neither yet);
  the `Fog` amount the controller sends, which only Heat's debug sublevel shows.

## 2026-12-14: The soak at 0.186.0, chasing and racing throughout (decided by Claude, pending review)

`bench/soak.sh` at e695285 (0.186.0, the pursuits and races re-armed), seed 1, headless on the
devbox's HD 630 (job 2026-12-13-012-soak-e695285, 3 h 23 min of wall time for 200 minutes of
driving), against the first soak at 013da9e (2026-12-12, "The crash check's first soak"):

| leg | frames | longest frame | longest car step | peak | resident floor, first → last quarter | trend | then |
|---|---|---|---|---|---|---|---|
| day, 120 min | 182,225 | 390 ms | 29.3 ms | 2,121 MiB | 884 → 978 MiB | +63 MiB/h | 175,941 frames, −4 MiB/h |
| night chase, 40 min | 53,177 | 139 ms | 31.5 ms | 2,655 MiB | 690 → 698 MiB | +16 MiB/h | 59,974 frames, −2 MiB/h |
| race d1_circuitrace_07, 40 min | 65,316 | 454 ms | 26.3 ms | 3,231 MiB | 592 → 530 MiB | −124 MiB/h | 79,678 frames, +57 MiB/h |

- **No crash, no hang, no panic;** every leg exited 0.
- **The chase leg chased throughout:** 16 pursuits again in 40 minutes (15 busted, 2 escaped, one
  escape's heat carried), where the first soak's one pursuit ended at 93 s. Every pursuit stayed at
  heat 1: the pilot is busted before the score climbs, so the higher heat levels (waves,
  roadblocks, the helicopter) are still not soaked. Left so: the pilot is a crash check, not a
  getaway driver; a higher starting heat for the leg is a later task.
- **The race leg raced throughout:** 5 races again, finishing 2nd three times and 3rd twice, where
  the first soak's race was over at 4:48.
- **No memory growth.** Every trend is within the minute-to-minute swing (resident memory moves
  between 900 and 1,500 MiB in the day leg as zones come and go); the day leg's floors are two
  single minutes 94 MiB apart, and its last minutes are back at 1,000 to 1,250 MiB, where its
  first were. The race leg's peak (3,231 MiB, the load) is 214 MiB over the first soak's, its
  chase leg's 268 MiB: the pursuit and race re-arming keep more cars standing.
- **Hitches:** the day leg's 390 ms frame is the one just after a jump (minute 34), as before.
  The race leg's 431 ms (minute 9, mid-race, no jump) came with a 14 ms car step, so it is not
  the game's step: swap was 1,075 MiB used at the end, and a first pass over memory paged out to
  zram stalls like this (seen before). The other minutes' longest frames are under 150 ms.
- **Found:** one rival (the F-150 Raptor, also the 370Z twice) is put back on its path at the same
  spot of d1_circuitrace_07 ([3642.1, 67.2, 1774.0]) 31 times in the race leg: it leaves the
  path there every lap. A later task looks at that corner.
- **What to do with it:** nothing to fix for crashes. Nothing goes in BASELINE or results.tsv:
  the soak is a crash check, its frame times are those of a headless run with swap in use.

## 2026-12-14: Rain kept off what is under a roof (decided by Claude, pending review)

The rain fell through bridges, garages and tunnels: its streaks are placed round the camera with
nothing above them known (2026-12-12, "Weather, wet roads and particles").

- **Heat's own way isn't read.** Its rain is the emitter graphs `fx/nfs20/weather/emitters/eg_screen_rain_*`
  (FORMATS "Weather", not read); the only occlusion named among the emitter systems is the
  shader graph `systems/emitter/shaders/zocclusion`, whose ebx holds its name alone (the graph
  is compiled away). Nothing in the weather, the time-of-day databases or the render settings
  names a rain mask or height map. So nfsh keeps its own, as Heat's name suggests: a top-down
  height over the camera.
- **The roof:** each surface patch (`drive.rs`'s `Patch`, a zone's, gathered as the car drives)
  keeps the top of every solid triangle over each 2 m square's middle, in tenths of a metre
  (`Patch::raise_roof`, `Surface::roof`): the ground, roads and decks, and the overhead parts
  (roofs, upper floors, ceilings, signs) the driven surface leaves out. Leaves aren't solid, so
  trees don't shelter. A raindrop under the roof at its x, z isn't drawn (`particles::rain`):
  the rain stops on the top surface, wherever it is. 2 m squares leave at most a 2 m band of
  rain or dry at an edge; a 2 m square is 2 bytes, a zone's grid about 0.2 MB.
- **Where:** a drive (window and soak) and a still shot (with no car, the solid within 16 m of
  the camera is gathered for the shot). A camera path's flight has no surface and still rains
  through: it is dry unless `--weather` holds rain.
- **Cost:** gathering the start's 7 zones took 2.7 to 2.9 s with and without the roof (zone
  495, two runs each, the same build tree touched between); the rain's 1,536 drops each look the
  roof up once a frame.
- **Checked:** unit tests (a roof over the ground is the roof but not driven on, the ground
  beside it, nothing off the patch, a slope's height at the square's middle; no drop under a
  roof, all over the open ground, none indoors) and headless downpour shots in zone 459 under
  the highway ramps at [3409, 101, -1211] (no streaks under the deck) and 61 m east in the open
  (streaks). Not compared with Heat running (no original running); that Heat keeps its rain
  off what is under a roof is read only from that shader's name.
- **Under load:** the first `local-ci` failed one race test (`a_race_is_entered_from_a_free_drive_and_driven_on_from`):
  the player drove off the ground that had come. On a loaded run zones gathered about three times
  slower than on an idle machine (zone 514's 20.5 s against 6.3 s), and the roof added about
  23% to an unoptimized build's gather (180,000 small triangles: 0.81 s against 0.66 s). So
  `raise_roof` is plain arithmetic that leaves a triangle holding no square's middle before
  any division (0.76 s), and the race tests' pacing (`Racer::pace`) stops their clock while
  the ground a second ahead of the player is still being read, so they check the order zones
  come in, not how loaded the machine is. Alone, the test passes either way (186 s).

## 2026-12-14: A road's skirt is no wall on a climb (decided by Claude, pending review)

The 0.186.0 soak put a rival (the F-150 Raptor, the 370Z twice) back on d1_circuitrace_07's path
at [3642.1, 67.2, 1774.0] 31 times. That point is where `Recover` puts a car back before the race's
7th gate (path point 475). A headless 3-lap run of the race, with the put-back line now saying where
from and why (`race::Put`), showed the F-150 there 7 times, each time stuck for 10 s just before
that gate. It never missed the gate.

- **Why:** the gate stands at the foot of a hill (the road climbs 8 m in 60 m, up to 18%). There the
  road's strips meet at seams a hand's width apart, closed by near-vertical slivers: two corners
  on the road, one 1.4 m under it. `Car::collide` counted a wall from [`CLIMB`] above the car's own
  height. Under a car's nose on the climb the road is already 0.5 m higher than that, so the sliver's
  top edge counted as a wall. Every rival hit it, at 30 to 40 m/s down to 8. The others went on;
  the F-150, long and turned across the road, wedged against the kerbs and stalled.
- **Fixed:** a wall is measured from the ground just before it on the car's side (0.3 m toward the
  car, as the wheels could stand on it, up to `STEP` above them), where that is higher than the car:
  `drive::ground_before`. It takes the higher of the segment's two ends, because one end of a seam
  may lie over the gap, where the ground found is the terrain under the road. A barrier or kerb
  still counts from the road before it, so it stops a car as before. A unit test drives up a
  climb past a skirt and into a barrier standing on it.
- **Checked against the game's data, not the original** (it isn't run): the walls are the race's
  own road meshes as the store holds them, probed along the path. After the fix, a headless 3-lap
  run (`view --drive --soak 6 --seed 1 --race d1_circuitrace_07 --weather rain`) put no car back at
  the hill, and no rival lost speed within points 465 to 482 over two logged laps. The F-150 finished
  in 4:31 (6:13 before) and the soak's driver in 4:00 (4:55 to 6:16 before).
- **Seen, not fixed here:** other stalls on that race at points 159, 307 and 430 (one each a run, other
  cars), and the car model has no pull of gravity along a slope (a start up 25% is as quick as on
  the level). Both go to the later file.

## 2026-12-14: A car's weight pulls it down a slope (decided by Claude, pending review)

`Car::step` moved a car as if the ground were always level: a GT-R started up a 25% grade as fast
as on the level, and cars coasted up hills at full speed.

- **Done:** `Car::suspend` now keeps the ground's slope under the wheels (`Car::slope`: sines along
  the heading and across it, from the four wheels' ground heights, not from the body's pitch, so
  squat and dive don't count as a hill). `Car::step` takes g·sin of each off the car's velocity
  along and across itself *before* the tyres and brakes act, so they act against what is left:
  a car braked or rolling slowly enough is held where its tyres can hold it, rather than creeping.
  `Car::accel`, which pitches and rolls the body, stays the tyres' and drag's alone: gravity acts at
  the centre of mass and tips nothing.
- **Who:** every car moved by `Car::step`: the player's, rivals, cops, knocked traffic and shoved
  parked cars. Traffic on its lane keeps its lane speed, as drivers holding the throttle up a hill
  do; parked cars at rest stay parked (under `STOPPED` they are stilled, as before).
- **Across a slope** the pull goes to the tyres' slip angles: on a 10% side slope at 20 m/s a GT-R
  crabs at about 0.1 m/s and turns slowly downhill (its weight is forward), as a car does on a
  cambered road; unheld it would slide at 1 m/s after a second.
- **Heat's own data, not the original** (it isn't run): each tuning's chassis config has
  `GravityScale`, 1 in 159 tunings and 0.61 in the G63's. nfsh reads it (`Powertrain::gravity`, 1
  where missing or outside 0 to 4) and scales the pull by it. It isn't applied to the body's fall
  on its springs: the springs carry the weight shares the tuning gives, and scaling one without
  the other would change the G63's ride height.
- **Checked:** a unit test coasts a GT-R at 20 m/s for a second on the level, up a 10% grade and
  down it: the speeds differ by g·sin(slope) within 10%; across the grade its slide stays under
  0.2 m/s. The ramp, kerb and skirt tests pass unchanged. A headless 3-lap
  `view --drive --soak 6 --seed 1 --race d1_circuitrace_07 --weather rain` put no car back at all
  (the hill at point 474 included); the soak's driver won in 3:55, the Impreza 4:15, the F-150 4:19.

## 2026-12-14: The soak chases from heat 5 (decided by Claude, pending review)

The 0.186.0 soak's 16 pursuits all stayed at heat 1 ("The soak at 0.186.0"): the pilot is busted
before the score climbs, so waves past the first, roadblocks at their higher chances, the Corvettes,
the killswitch cars and the helicopter were never soaked.

- **Done:** `view --cop --heat LEVEL` (1 to 5) starts every pursuit, the first and each one the
  soak starts again (`Cops::rearm`), at the top of that heat at least (`pursuit::top_of`): just
  under the next heat's threshold, or at heat 5 the escalation table's last threshold (148,800 in
  the store), where its last cops and the helicopter come (it joins from 117,550, the second
  half of heat 5). The top rather than the start of a heat, so all that heat sends comes at once;
  the start of heat 5 (86,300) needs about 95 s more chase before the helicopter, longer than
  most of the soak's pursuits last. The heat so forced is carried heat (`Pursuit::carried`): it
  earns no rep on an escape, as the night's carried heat doesn't. An escape carries more, as before.
- **`bench/soak.sh`'s chase leg** now runs `--heat 5`. The day and race legs don't chase.
- **The soak's minute line** said "chased at heat N" with the escalation level (1 to 10) as N; it
  now says both: "chased at heat 5, escalation 9".
- **Checked:** unit tests for `Heat::least`, `top_of`, the rearm's floor and the option's parsing
  (1 to 5, with `--cop` only). A headless 2-minute `view --drive --soak 2 --seed 1 --night --cop
  --heat 5 --weather downpour`: the helicopter joined at once, waves of 7 cops every 30 s,
  escalation 9; the pilot escaped at 72 s (heat 162,828 carried into the next pursuit, the
  helicopter leaving and joining again); exit 0, longest frame 99 ms, cops' step 10.7 ms of 16.1.
  The full 40-minute leg runs with the next soak.

## 2026-12-14: Old media pruned (decided by Claude, pending review)

- **`scripts/disk.sh prune` keeps only the newest 2 releases' folders in `~/.nfsh/media`**
  (`NFSH_MEDIA_KEEP`): each release's gallery and films take about 51 MB, and the folder
  had grown to 28 releases (1.4 GB) while the progress page shows only the newest. The one
  before is kept as a fallback in case a render fails. `dev` and anything not named
  `vX.Y.Z` are left alone, as are the current store and install: prune touches only old
  media and build folders. `prune --dry-run` lists what would go.
- **The jobs' shared build folder, `~/.cache/claude-worktrees/nfsh-target`, gets the same
  3 GB budget** as the other build folders, and each job script removes its own worktree
  and build folder when its result is written.

## 2026-12-14: A rival slows to turn in to its line (decided by Claude, pending review)

The 0.190.0 run of d1_circuitrace_07 (3 laps in rain, seeds 1 to 3) still put rivals back as stuck
at points 441, 42 and 373, a different place each time.

- **Why:** none of them was against a wall. A trace of the rival's car each 0.15 s while it reached
  no new path point (seed 2) showed the 370Z 15 to 28 m off its path after a bump, at 14 m/s in
  first gear on full lock, its heading going steadily round: it circled the point it aimed for.
  `pursuit::toward` steers to full lock beyond 20° off and only slowed (to 15 m/s) beyond 45°;
  a point beside the car, nearer than the circle it turns at that speed, is never reached, and
  the nearest path point stays the same, so after 10 s `Recover` put it back.
- **Fixed, for every car `toward` drives (rivals, cops, the soak's driver):** at full lock, it goes
  no faster than it can turn the circle from where it is, along its heading, through the point
  (`pursuit::turns_within`): within its tyres' planned grip (`race::cornering`) and within its
  lock, which narrows with speed (`max_steer / (1 + v / STEER_HALVED_AT)`), taken 1.5 times wider
  than its geometry for understeer (1.35 measured at 7 m/s), and never under 4 m/s. Short of full
  lock it is still closing on its line and is not slowed: slowing it then (tried first) cost the
  rivals about 10% on every lap.
- **Checked against the game's data, not the original** (it isn't run): a unit test starts a GT-R
  at 14 m/s with the point 10 m to its side and 4 m ahead, and at 20 m/s with one behind and to
  the other side: it comes within 3 m of each (9.5 m at best before). Three headless 3-lap runs
  (`view --drive --soak 6 --seed N --race d1_circuitrace_07 --weather rain`, seeds 1 to 3) put no
  car back, and no rival went longer than 6.4 s without reaching a new path point. The 370Z
  finished seed 2 in 4:52 (5:36 before, after being put back); on seeds 1 and 3 it was still
  racing when the 6 minutes ended, as it was at 0.190.0. The soak's driver finished in 4:40, 4:31 and 4:30. The same runs vary run to
  run as much: main at 0.192.0 finished seed 1 in 4:40 (4:04 at 0.190.0) and seed 3 in 4:19, and
  put the 370Z back on seed 3 at point 438.
- **Left as it is:** a point inside the car's tightest circle at 4 m/s is still circled slowly,
  until `Recover` puts a rival back; none was in these runs.

## 2026-12-14: The look's gaps, ranked (decided by Claude, pending review)

Each of the gallery's views at 0.191.0 (`~/.nfsh/media/v0.191.0`: the speedway and garage
overviews, palms, track-low, barrels-night, garage-night) and bench/history.sh's fixed views,
held against what the game's own data says they should show (CLAUDE.md "Autopilot": Heat
isn't run). Ranked by how much of the screen, and how many of the views, each gap takes.

1. **The sea isn't drawn.** Where Palm City meets the water, nfsh shows the sea floor's
   terrain lit as land, and the breakwaters' and islands' faces run down to it as long
   vertical streaks (palms, garage-night, both overviews). Heat's sea is one
   `WaterSurfaceEntityData` (`levels/mainlevel/world_water`): a plane at y = 62 m, 16,384 m
   square (its transform's scale; its query box is ±8,192 m about the origin, so whether it
   starts at the origin or is centred on it is for the bitmap to settle), with a `VisibilityMap` of 10 levels (the finest 1024 × 1024 bits,
   16 m cells, 32 words a row) saying where it is drawn, `ShoreDepth` 2,
   `MaskTexture` `ocean_masks_global` (1024², format 0x14, 4 bytes a texel, not worked out).
   Its shader `shaders/world/water/water_ocean` binds `ut_oceanwater_n` (512², BC7) and
   `ocean_masks_tint` (1024², BC1 sRGB) and names only `Overall_NormalIntensity_VE` (1) besides
   its tile and clip constants: the colours are in the tint texture or the program.
   `levels/mainlevel/ocean_simulation` sets the waves (`WaterOceanSimulationEntityData`: wind
   5 m/s at 135°, choppiness 2, a 32 grid on PC); the shoreline's `slm_*` meshes (112 imports)
   are placed by the same layer. Not fixed here: it needs two textures, the bitmap and the
   post pass's bindings (`fs_post` can draw it as the view ray's crossing of y = 62 where the
   scene's depth is farther and the bitmap says water, so no new geometry).
   **Drawn in 0.194.0** ("The sea", below); its shoreline meshes, foam, waves and the sea past
   the streamed world's edge are still to come.
2. **No sun shadows.** Nothing casts one (nfsh has no shadow pass): the stands' roofs, the
   barrels, the cars and the trees sit on the ground unshaded in every daytime view
   (track-low). The casters Heat uses for vegetation are already known and left out
   (`shaders/shadowmeshalpha`, "Shadow casters left out"); the sun's direction is the clock's.
   **Drawn in 0.195.0** ("Sun shadows", below); the shadowmeshalpha casters stay left out, and
   nothing past 220 m casts one.
3. **The night is too saturated close up.** At `tealnight` the grass by the barrels is a flat
   olive and the stands orange (barrels-night), brighter and more coloured than the lamps and
   the baked night sky light alone would light them. To be checked against the night's grading
   LUT, exposure and baked sky light, which `fs_post` and `ambient_of` apply. *Settled
   2026-12-15 ("The night's sky light no longer glows orange"): the stands' orange was the
   moon's ground bounce multiplied by the lamp-lit night bake; the grass is the moon itself,
   as the data gives it.*
4. **Steep terrain faces stretch.** The ground's textures are laid in plan, so the breakwaters'
   and islands' faces show them as vertical streaks (palms). Most of it lies below 62 m and
   goes under the sea with gap 1; what stays above is to be looked at then. *Settled
   2026-12-15 ("Steep terrain faces, under the sea"): the sea hides them; what stays above is
   the coastal rocks' own skirts and slivers of ground at the waterline, laid in plan as
   Heat's programs lay it.*
5. **The streamed world ends in a straight cut** seen from above (both overviews): the sky
   shows past the last zones. The sea's plane will fill most of it; what's left is far
   terrain, seen only from the air.
   *The sea past it drawn in 0.197.0 ("The sea past the streamed world"); the far land is
   still to come.*

The look's lines already in the later file come after these, in this order: the left-out
normal maps and cat's eyes' glint; the asphalt's occlusion and the wet look's rest; the freeway
signs' lettering; the road's close-up light and the sky's panorama light (both waiting on a
baseline the game's data can give).

## 2026-12-14: The sea (decided by Claude, pending review)

Gap 1 of "The look's gaps, ranked". Heat's sea (docs/FORMATS.md, "The sea") is drawn by the pass
after the scene (`zone.wgsl`'s `sea_at`), with no new geometry: where the view ray from above
crosses the plane at 62 m nearer than what the scene drew, and the finest visibility map says
water there, that pixel is the sea, fogged over the way to it. Settled from the game's data, as
Heat isn't run:

- **Where the map lies:** centred on the origin, rows along +z, columns along +x. Held against
  the level's ground height grid, that placement marks none of the 2,610 squares of ground above
  the sea as water; the square starting at the origin, or the map turned, marks 401 to 760.
- **Its colour:** `ocean_masks_tint`, which covers the same square in the same layout, sampled
  at the point and lit as a surface facing up (baked sky light and sun). It is the water's own
  colour; what the sea floor sends up fades into it with the way the light travels under the
  surface (a little under 0.5 of red, 0.1 of green and blue taken each metre; the water's colour
  comes in at 0.15 a metre), so the shallows show the floor and deep water its tint.
- **Its surface:** Fresnel's term (Schlick's, 2% face on) mixes in the sky along the reflected
  ray, each time's fog gradient as the fog takes it, and a narrow sun highlight (normalised
  Blinn-Phong, exponent 600). `ut_oceanwater_n` is sampled twice, on 16 m and 43 m tiles,
  averaged (the program's `Overall_NormalIntensity` is 1), drifting with the ocean simulation's
  wind (5 m/s at 135°) at 0.6 and 0.3 m/s, its mip by the pixel's footprint on the plane. The
  tile sizes, drift and highlight are ours: the program's constants for them aren't read.
- **What it leaves out:** the waves' heights (the ocean simulation), the shore's foam and
  `slm_*` meshes, `ocean_masks_global`'s masks, the reflections of the city and lamps (only the
  sky's), anything seen from under the surface, and the sea past the last streamed zone, where
  the post pass doesn't run (gap 5). The ripples drift by the window's and the soak's clock; a
  shot is drawn at 0 s, so it comes out the same each time.

Cost: a few texture reads and one storage read per pixel the sea covers, the map 128 KiB and
the two textures 1.05 MiB on the GPU; its frame time not measured apart (the speedway's
baseline path sees little of the sea).

## 2026-12-15: Sun shadows (decided by Claude, pending review)

Gap 2 of "The look's gaps, ranked". By day, what stands in the sun now shadows what is behind
it. Heat isn't run, so the shape of the pass is ours. What the game's data gives is only the
sun's direction and brightness by the clock (lighting.rs).

- **A depth-only pass before the scene** (`ZoneRenderer::shadows`, called after
  `upload_moves` in every frame loop and shot). It draws the view's nearest 220 m into three
  slices (`shadow.rs`: ends at 15, 60 and 220 m). Each slice is seen from the sun by an
  orthographic view around its bounding sphere. The sphere's radius is rounded up to a metre and
  its centre moved by whole texels, so the edges don't crawl as the eye moves. The map is
  4096 × 4096 D16 (32 MiB): 2048-texel tiles, two to a row, within the 4096 every device can make.
  16 bits over a slice's few hundred metres of depth is about a centimetre. Why three slices: two
  left the far one at 20 cm a texel, and four would cost a fourth pass of draws on the HD 630.
- **Tested in `lit()` on the sun's term alone** (zone.wgsl, `sun_shadow`, and the wet
  highlight). The test uses the nearest slice that holds the point, offset 1.5 texels along the
  normal and 5 cm towards the sun, so a surface doesn't shadow itself. The draws also get a
  slope bias away from the sun. Four comparison taps between texels soften the edge. Shadows
  fade out over the last slice's last tenth. The baked sky light is left as it is: the bakes
  already darken under roofs.
- **What casts:** opaque draws, including cars, and cut-outs (`Shading::Cutout`) through their
  texture's alpha. Leaves cast their own shapes. The ground, roads, decals, windows and far
  vegetation's cards (`Vista`) don't. Their LOD is the one the eye sees. Each slice culls by its
  own box, which includes up to 300 m towards the sun for tall casters.
- **The shadowmeshalpha casters stay left out**, against what the handoff planned. The
  leaves' own cut-outs already cast the trees' shadows. Putting those 251 sections back would
  take a draw kind and an upload of their own, for the same look. Revisit if the frame cost
  shows the leaves' draws are what costs.
- **Night:** only a sun of 100 lux or more casts (`Light::shadows`, `SHADOW_LUX`). The low sun
  at dusk gives 800 and the moon 6, so the moon casts none, and the map is only cleared.
- **Checked** headless on the HD 630 in track-low, grandstand and palms against v0.191.0's
  gallery. The sawhorse, barrels, poles, fences, tyres, buildings and bushes cast shadows, and
  the stands' roofs shade their seats, with no acne or banding. Tested on lavapipe as well
  (tests/draw.rs, `what_stands_between_the_sun_and_a_surface_shadows_it`).
- **Cost:** at first 14.4 ms a frame at the median on the speedway path (20.98 to 35.40 ms,
  +69 %), far over the ~3 ms it was meant to cost: the three slices redrew most of the view's
  casters three times. Kept merged (decided by Claude, pending review: the look's gap it closes
  was ranked second) and made cheaper in 0.198.0, 37.30 to 23.01 ms at the median and 45.55 to
  28.60 at the 1% low (docs/BASELINE.md, "Sun shadows made cheaper"):
  - **Each slice culls its casters to its own view outline** (the view's frustum cut to the
    slice's depths, as the sun sees it, and up to 300 m towards it) instead of its whole box:
    4.8 ms. Edges now come from the slice for their depth; checked headless against v0.195.0's gallery, 0.2, 0.06 and 0.01 %
    of the pixels differ in grandstand, track-low and palms.
  - **The middle and far slices are drawn in turn,** each every other frame, their tiles kept
    while the view still fits what they were drawn for (`shadow::schedule`, `Cascade::holds`,
    the outline padded by a tenth of the radius, `REUSE_PAD`); a jump, a fast turn or a moved
    sun redraws them at once: 4.1 ms.
  - **The depth-only copies are left out** (below): 8.2 ms, part of it the scene's own.
- **Meshes' depth-only copies are left out** (`Section::depth_only`; scene.rs `lod_sections`).
  Many meshes carry an unnamed section with positions only (and a composite mesh's parts)
  beside their named ones. In zone 495 it is the LOD's named sections again, triangle for
  triangle: a floodlight's 8468 are its post, base and lamp's 7696 + 72 + 700, a tyre stack's
  4384 its rims'. It was drawn grey under the textured sections, winning the depth test in
  places (the floodlight posts drawn white, the stands' wooden board plain grey), and it cast
  in every shadow slice, so these meshes cast twice. It is the depth pass's copy in the game,
  by its shape; nfsh's shadow pass draws the named sections instead, as cut-outs need their
  own sections' alpha. A LOD with nothing else keeps it, so no mesh goes missing. The
  unnamed sections with more than positions are `shadowmeshalpha`'s, already left out.
  Checked headless against the branch before it (146a4de): 0.2 to 1.0 % of the gallery's
  pixels differ by more than 8 levels, all where the grey copy had shown (track-low 0.21,
  grandstand 0.37, palms 0.94, garage-overview 0.99).

## 2026-12-15: The night's sky light no longer glows orange (decided by Claude, pending review)

Gap 3 of "The look's gaps, ranked": at `tealnight` the stands by the barrels glowed orange
and the grass was a bright olive. Heat isn't run; the light was split instead. A debug build
wrote each term of `lit()` raw (no tonemap or grading) at barrels-night (zone 495, camera
3886,82,3141,20,-12), and each region's mean linear light was measured:

| region | all | baked sky (`ambient_of`) | moon | lamps | emission | albedo |
|---|---|---|---|---|---|---|
| grass in front | 0.064 0.066 0.033 | 0.006 0.014 0.004 | 0.057 0.052 0.030 | 0 | 0 | 0.175 0.156 0.089 |
| the stands' wall | 0.127 0.067 0.030 | 0.125 0.066 0.029 | 0 | 0.001 | 0 | 0.176 0.165 0.157 |

- **The term that was off: the sun's (here the moon's) ground bounce, multiplied by the
  local probes.** The stands' grey wall was lit orange, (0.71, 0.40, 0.18) of white, by the
  baked-sky term alone. 85% of it was the bounce (the moon's 0.33 of white, at
  `BounceScale` 1, half on a wall) times the local light grid's ratio to the default
  probe, which at the stands is (13.7, 6.8, 2.9): the night bake holds the floodlights'
  orange bounce, so where it is brighter than the open sky, that is lamp light, not more
  moonlight. "Heat's baked local light" scaled the bounce by the same ratio, so shade would
  darken it; above 1 it amplified the moon by the lamps' brightness instead.
- **Fixed** (`zone.wgsl`, `probe_light`): the bounce is scaled by the local ratio at most 1,
  per channel. Shade still darkens it; a lamp-lit bake no longer brightens it. The baked sky
  light itself keeps the full ratio, so the floodlights' baked bounce still lights the
  stands, in its own measure (the wall's light goes from 0.71 to about 0.26 of white).
- **The grass is right by the data**: 90% of its light is the moon, 6 lux of white straight
  overhead (`SunIntensity`, `SunColor`, `SunRotationY` 90), at the night's exposure, EV 2.25,
  the top of its `MinEV` to `MaxEV` (the metered 2.56 is clamped). Its olive is its own
  albedo. The lamps don't reach it and its bake is no bounce (it faces up), so nothing else
  is to be taken off. One reading stays open: whether `ExposureCompensation` (-1.1 at night)
  applies before the clamp, as nfsh has it, or after it; after would darken the night by 1.1
  stops but brighten midday by as much. That is a later task: the tonemap's exposure
  program, read for the order.
- **Checked**: a lavapipe test (tests/draw.rs,
  `the_local_light_darkens_the_suns_bounce_but_never_brightens_it`: a wall lit only by the
  bounce looks the same under a bake of 10× the open sky as of 1×, and darker under ¼×),
  failing on the old shader. Headless shots at barrels-night and the same camera at midday,
  before and after: the night's mean level 68.4 to 58.5 (RMSE 10.9%), the stands, walls and
  bushes no longer orange; the day's RMSE 1.2% (its local ratios stay between 0.63 and 1.34).
- **Cost**: none measurable: a `min` per pixel.

## 2026-12-15: Steep terrain faces, under the sea (decided by Claude, pending review)

Gap 4 of "The look's gaps, ranked": the breakwaters' and islands' faces ran down in long
vertical streaks (palms). Heat isn't run; settled from its data and headless shots, with no
change to the code.

- **The sea hid them.** The palms view at v0.193.0 (before "The sea") shows the breakwater's
  face falling to the sea floor in streaks across a third of the screen; at 0.196.0 it ends
  in the water. A debug build that paints ground steeper than n_y 0.6 above 62 m (the sea's
  plane) finds it on at most 0.23% of any gallery view's pixels by day: field 0.23, garage
  overview 0.09, track-wide 0.07, speedway overview 0.03, garage-high 0.02, palms 0.01, the
  rest none. It is the beach's shelf and slivers between the rocks at the waterline.
- **Laid as Heat lays it.** Heat's terrain programs sample every layer at the world's x and z
  times a scale (docs/FORMATS.md, "A layer's coordinates"), never along y, so a steep face
  streaks there too; drawing it any other way (triplanar) would be ours, not the game's, and
  three times the ground's samples. Under the water the faces show only faintly, through the
  sea's fade with depth.
- **The band at the breakwater's foot is no terrain**: it is the skirt of the
  `plot_drv_pby_coastalrock_*` meshes' `ground` section, about 1 m of it above the water,
  textured by its own UVs (`plot_drv_pby_coastalrock_01_d`; not stretched: its steep
  triangles' UVs are as even as its level ones, about 1.2 between their two directions). Its
  shader is `shaders/world/verges/verge_basergb_n_smd_terrainblend_vertex`, which nfsh draws
  as a plain colour map. Whether that blends the skirt into the ground's colour, and Heat's
  shoreline meshes (`slm_*`) and foam at the waterline, are a later task.


## 2026-12-15: The sea past the streamed world (decided by Claude, pending review)

Gap 5 of "The look's gaps, ranked", its first half. From the air (the speedway and garage
overviews), the world ended in a straight cut where the last streamed zone's ground ends,
and the sky showed past it. Heat isn't run; what the data says is there is the sea's plane
(`world_water`, 16,384 m square at 62 m) where its visibility map says water, and the
terrain's streaming tree, whose tiles cover the whole square down to 4,096 m ones with
heights and colour of their own (docs/FORMATS.md, "Terrain").

- **The sea is drawn past the scene too.** The post pass ran only where the scene drew,
  so the sea's plane stopped with the last zone's ground. Now the sky is drawn first, and
  the post pass runs over every pixel (its depth test `ALWAYS`): where the scene drew
  nothing, the view ray is taken 100 km out (`SKY_FAR`, past the plane's far corner from
  anywhere over it) and the sea drawn where it meets the plane over water, lit and fogged as
  before, with nothing under it; elsewhere the pixel is discarded and the sky stays. No new
  geometry; on the ground, the rays above the horizon leave `sea_at` at its first test.
- **The land past it is left for its own task:** the unstreamed land, where the map says
  no water, still shows the sky, in the land's shape now rather than a straight cut. Drawing
  it from the streaming tree's coarse tiles (a far ground under the streamed one) is queued
  next.
- **The plane's own edge** (8,192 m from the origin) still meets the sky in a straight line
  on the horizon from high up: it is where Heat's sea ends in the data, and anything past it
  (a far vista, the fog) is not known.
- **Checked** headless against v0.196.0's gallery: only the two overviews change (11 % of
  their pixels, all past the old edge); grandstand and palms differ on 0.02 % and 0.01 %,
  a few sky pixels at the horizon now sea; the other seven views are identical. Tested on
  lavapipe (tests/draw.rs, `the_sea_is_drawn_where_its_plane_is_nearer_and_its_map_says_water`:
  a pixel under the scene, where it drew nothing, is the sea over water and left alone over
  land). Frame cost not measured apart: the speedway path's sky is above the horizon.

## 2026-12-16: The land past the streamed world (decided by Claude, pending review)

Gap 5 of "The look's gaps, ranked", its second half. Since "The sea past the streamed
world", the sea went on past the last streamed zone but the land beyond still showed the
sky, in its shape. Heat isn't run, and what Heat itself draws there (a far level of detail,
an impostor, nothing under its fog) is not known; what the data has is the terrain's
streaming tree, whose tiles cover the whole 16 km square down to 2,048 m ones with heights
and colour of their own (docs/FORMATS.md, "Terrain").

- **The far ground** (`terrain::far_ground`) is the land at 2,048 m tiles (`FAR_TILE`; a
  larger leaf of open sea whole), a vertex every 64 m (33 × 33 a tile, 131,072 triangles
  over the world), coloured by the tile's own colour (32 m a texel), with no detail layers,
  drawn as the ground is (`Shading::FarGround`, the ground's pipeline) and fogged and
  covered by the sea as the scene is. It casts no shadow and is not solid: the car never
  meets it.
- **Always under the streamed ground.** Each vertex lies 2 m (`FAR_DROP`) under the least
  of the tile's samples (16 m apart) as far either side as the next vertex, so the far
  ground is under the ground drawn from them wherever both are, from any angle, and is
  seen only where nothing else is drawn. A store test checks it against the ground as
  `nfsh view` draws it (every leaf's finest heights, a vertex every 2 m) over every 40th
  leaf: of 921,821 vertices, none is under it. The cost is the skyline: a far peak stands
  lower by about the slope over 64 m, a few pixels at the kilometres it is seen from.
- **Left out where the streamed ground is.** In a view (`--shot`, a path) the tiles wholly
  under the near ground's rectangle are not read; in a drive the zones round the start are
  dropped as the car leaves, so all of it is loaded, once, and kept (no zone owns it). Its
  vertex shader sinks it 1 km within 400 m of the eye (across), where the ground streams
  in (500 m round the car): there its coarser heights could close a tunnel's mouth the
  finer tiles cut.
- **Checked** headless, against main's v0.198.0 build, over the gallery: the two overviews
  change on 10.0 % (garage) and 10.7 % (speedway) of their pixels, land where the sky
  showed; palms on 1.8 %, the hills behind downtown over its skyline, where the sky was;
  field on 0.03 %, a far shore under the bridge on the horizon; grandstand on 6 pixels; the
  other six views, and a drive shot, are identical.
- **Load:** the far ground is read on its own thread beside the ground, its tiles' chunks in 0.1 s;
  the gallery's loads read in the same time within 0.3 s. **Frame cost:** 0.13 to 0.15 ms at the
  median on the speedway path, compared at the same GPU clock level (docs/BASELINE.md, "The
  land past the streamed world"), well under the 0.5 ms that would have had it cut.

## 2026-12-16: The coastal rocks' skirts blend into the ground (decided by Claude, pending review)

The first half of the waterline task (handoff of 2026-12-16): the band at the coastal
rocks' foot, their `ground` skirt, was drawn in its own grey-brown where it meets the
grass. Heat isn't run; its program was read instead (docs/FORMATS.md, "A verge's blend
into the ground").

- **Drawn as the program blends** (`Shading::TerrainBlend`, zone.wgsl `verge_shows`):
  where the vertex colour's red is 1, the ground's colour and normal show from 0.3 m
  under the ground's height there up to the normal map's blue in metres above it, the
  skirt's own over that; red 0 is the skirt's own. Only
  `verge_basergb_n_smd_terrainblend_vertex` is drawn so; the five other `terrainblend`
  shaders keep their colour alone until their programs are read.
- **The reach's power is taken as 1.** The program raises a value from the vertex shader
  to a power by how flat the surface is; the vertex shaders aren't read, so the reach is
  the normal map's blue alone, at most 1 m, on every slope. If that value is larger on
  flat tops, the ground would reach further up them in Heat.
- **The ground's height comes from the ground map:** a fifth layer of the map the
  asphalt's edges already read, each texel's height packed in millimetres
  (`terrain::pack_height`), interpolated between the four nearest texels as they unpack.
  The map now also covers the verges, not only the asphalt that gives way to the ground.
- **Checked** headless against v0.199.0 over the gallery: palms changes on 0.46 % of its
  pixels (0.18 % by more than 8 levels), the grey band at the breakwater's top giving way
  to the grass; garage-high 0.39 %, garage-night 0.37 %, field 0.12 % (the beach rocks'
  feet take the sand's colour); the seven other views are identical. Tested on lavapipe
  (tests/draw.rs, `a_verge_gives_way_to_the_ground_near_it_where_its_red_says`).
- **The shoreline meshes (`slm_*`) and the foam** at the waterline are the next task.
- **Cost:** a texture read and four texel loads more per pixel of these skirts only, and
  a quarter more bytes for the ground map where it is uploaded (an RGBA8 layer).

## 2026-12-16: The shore's waves (decided by Claude, pending review)

The second half of the waterline task (handoff of 2026-12-16): Heat's shoreline meshes, the
`slm_*` strips the sea's layer places, drawn. Heat isn't run; its data and the
`ws_crashingwaves` programs were read instead (docs/FORMATS.md, "The shore's waves").

- **Where they are:** all 110 on the east coast's beaches, none within 1.7 km of the
  garage, so the palms and field views the task named show none: a beach view at Eden
  Shore (zone 576) is added to the gallery instead. `world_water` is read as a prefab
  (`Level::prefab`), as a race's props are: in a view, the strips placed within the zones'
  extent; in a drive, each zone streams the strips whose origin is its own, so none is drawn
  twice (they blend).
- **Drawn after the sea** (`Shading::Shore`, `Pass::Shore`, zone.wgsl `vs_shore`,
  `fs_shore`): recorded by `ZoneRenderer::post` after the pass that draws the sea, tested
  against the scene's depth, not written, blended by alpha into the graded frame. Placed by
  that pass's rays, which carry the clock. Not solid, casting no shadow.
- **As the program draws them:** the frame's cover, the foam where the pattern (green)
  rises over one less the frame's reach, the fade over the strip's last tenth towards the
  sea, the foam kept where the scene lies a metre behind, wet sand across the first third,
  white foam, lit with the sun's shadow, the frame's normal.
- **Ours, where the program isn't read or our sea differs:**
  - *The frames:* the vertex shader that picks them isn't in the shader database. Here
    they run at 8 a second (64 in 8 s), each segment from its vertex colour's red as its
    phase, the next frame blended in; the program's second frame, mirrored, and the
    intensity are not used (taken as 1). A shot is drawn at 0 s.
  - *Under the sea's plane* the strip is hidden, as if the sea were drawn first with its
    depth: its sea edge lies a few centimetres under 62 m in places.
  - *Its sea edge's colour:* the program grades to the sea's tint × 1.2, the colour of
    Heat's water there; nfsh's shallows show the sea floor more than that tint, and the
    1024² tint is dark where its 16 m texels meet land, so that grade drew an olive band
    over light shallows. The grade goes instead to what is drawn behind: the sea's light
    where the post pass drew the sea, else the ground's (a strip's sea edge on what nfsh
    has as land). The tint × 1.2 is kept only where nothing is behind.
- **Checked** headless against main's 0.200.0 build: the eleven gallery views are
  identical (none has a strip within reach); the beach view and one by the lifeguard tower
  show the wash and foam on the wet sand, blending into the sea. Tested on lavapipe
  (tests/draw.rs, `the_shore_is_drawn_over_the_sea_after_it_and_hidden_under_its_plane`;
  zone.rs, `an_array_is_laid_out_a_layer_after_another_with_its_mips`).
- **Left:** the sea's own shore foam (`ocean_masks_global`, format 0x14 not worked out,
  `ShoreDepth` 2), the waves' heights, and the shallows' colour against Heat's tint, each a
  later task.
- **Cost:** the frames 2.8 MB and the foam 5.6 MB on the GPU, the strips' LODs as any
  mesh's; nothing drawn where no strip is in view, as on the speedway's baseline path, so
  its frame time is not measured apart.

## 2026-12-17: The progress page restyled (decided by Claude, pending review)

The owner asked, 2026-12-12 and 2026-12-17, for lix's look, dark only, and "way more
information, more images, more videos", with the release-by-release view and the merged
PRs less of a hassle to scroll.

- **Lix's look:** black (#000), #0d0d0d panels, greys only, the system's sans at 14 px
  and its monospace for ids; no web fonts and no light theme. A sticky bar links each
  section; speed and size, the install and the milestones sit in two columns from 900 px.
- **Releases on one row:** a slider over every release with arrows, the newest six as
  chips and a dropdown grouped by ten minor versions, newest first, replace the grid of
  200 buttons; the strip of every release's picture and the change grid are folded. The
  view opens on the newest release that drew it (a release's renders come one job later).
- **Merged PRs:** the newest ten, then the rest folded by week (Monday first), with a
  search box over all of them. Milestone states with three or more steps fold under the
  newest one.
- **More pictures:** the gallery of each of the newest 20 releases bench/media.sh drew is
  kept (about 2 MB a release, so 40 MB at most), each shot with the share of its pixels
  changed since the release before that drew it (the history views' measure); the full
  view flips to that release with one button or B. Older galleries are pruned from the
  page's folder.
- **More films, smaller:** the garage drive at night and a 30 s flight over the beach at
  Eden Shore (bench/paths/beach.path, our own keys around the gallery's beach view)
  join the three; films are encoded at 960x540, CRF 30 (the speedway's 17 MB becomes
  about 5 MB), and load only when played (`preload="none"`, a poster frame shown).
  H.264 in MP4 stays: every phone and desktop browser plays it. Only the newest release's
  films are kept. Chases and weather wait for a film until `nfsh view` can draw them on
  a path.
- **Measured:** the page's height, built from the same data, went from 24,550 to
  5,788 px at 1366 px wide and from 43,921 to 7,656 px at 390 px (headless Firefox).
  This devbox's Chromium hangs on any screenshot, so the shots are Firefox's, from the
  page as Chromium laid it out.

## 2026-12-17: The progress page's films always play; every release's media kept (owner)

The owner asked (2026-12-17) for the page to be titled just "nfsh" (no "Progress", in
the tab or the heading), for its videos to always play with no controls and no sound,
and for old media to be kept rather than deleted.

- **Films:** every film of the newest release is on the page at once, each a `<video
  autoplay muted loop playsinline>` with no controls; an IntersectionObserver plays each
  while it is on screen and pauses it off screen, so a phone doesn't decode films nobody
  sees (decided by Claude, pending review), and a first touch starts any a browser
  refused to start (iOS in Low Power Mode). `bench/media.sh` encodes with `-an`: the
  films were already drawn from frames with no sound; now no track can be added.
- **Media kept:** `scripts/disk.sh prune` (run after every local-ci) removed all but the
  newest two releases' `~/.nfsh/media` folders. They are now kept (about 51 MB a release,
  88 GB free; rebuilding an old release's media takes about 45 minutes and may stop
  building as the toolchain moves); `NFSH_MEDIA_KEEP=N` keeps the newest N.
- **Every tenth release's films on the page** (0.200.0, 0.210.0, ...): "The same film,
  every tenth release" plays one picked film as each of them drew it, so the change over
  time shows, while the page stays under GitHub Pages' 1 GB. Releases before 0.200.0
  lost their films to the old pruning; the row starts with 0.200.0 and gains one every
  tenth release (decided by Claude, pending review).

## 2026-12-17: The progress page tells everything, folded (owner)

The owner asked (2026-12-17) for the page's information to be thorough and extensive,
not concise: every part of the project in full detail, folded rather than cut. The page
now carries the repo's own docs in full, rather than new prose written for it, so it
never disagrees with them: the finish line and the success criteria at the top, the
look's gaps ranked, and every release's notes, decision, format, measurement and module,
each a line until opened, searchable, linked to its place on GitHub (decided by Claude,
pending review: which docs, and their order). Bodies are put in the page only when
opened, so the page stays light on a phone; the data is about 1.3 MB.

## 2026-12-17: The progress page on Cloudflare (owner)

The owner decided (2026-12-17) that every site of theirs is published on Cloudflare: a
Worker serving static files at `<project>.ntfifwyb.workers.dev`, free plan only, ready to
be linked later from their portfolio's domain at a path (the page uses relative URLs
only). `scripts/publish-progress.sh` now deploys the built folder with `wrangler deploy
--assets` (the devbox is signed in; wrangler uploads only changed files) instead of
force-pushing `gh-pages`. Cloudflare takes 20,000 files and 25 MiB a file, with no total
size cap, so `progress_page.py` checks those instead of GitHub Pages' 1 GB; publishing
every release's films, not only every tenth's, is now possible and left for later. The
`gh-pages` branch keeps only a page that redirects to the new address, path included.

## 2026-12-17: The sea's mask, and no foam of its own (decided by Claude, pending review)

The waterline's last part (handoff of 2026-12-17): the sea's own shore foam from
`ocean_masks_global`. Heat isn't run; the mask's bytes and `water_ocean`'s programs were
read instead (docs/FORMATS.md, "The sea").

- **There is no such foam.** The mask's format, 0x14, was already known (8-bit RGBA,
  sRGB, as the car trims'). Its channels are the sea's visibility (red, the map again),
  the waves' amplitude (blue) and a region (green); none is foam. `water_ocean`'s
  programs write the sea into the G-buffer, opaque, without foam and without reading
  the scene's depth, so `ShoreDepth` reaches none of them. The foam where Heat's sea
  meets the land is the shore strips' (0.201.0); along breakwaters and rocks there is
  none to draw. The task's "foam where the sea meets land" is closed on that.
- **What the mask does, drawn** (zone.wgsl `sea_at`, `sea_mask`, `SEA_SHOWN`; sea.rs
  `HAS_MASK`): no sea where its red, filtered, is under 0.4, inside the map's cells, so
  its edge is smooth where the ground lies under the plane; the ripples taken from
  straight up as far as its blue says. That the programs' first and fourth inputs are
  the red and the blue is ours: the vertex shader that passes them isn't in the
  database; the entity names those two channels for visibility and amplitude, and the
  thresholds fit (red is 0 or 1). The blue is read through the format's sRGB view, as
  Heat's would be: 0.19 in the harbour by the garage, 0.4 just out of it, 0.72 at Eden
  Shore's beach view. The green's cut (with a value of the vertex shader's) is left out.
- **The ripples' tiles** are the programs' now, not ours: 10 m and 13.6 m (0.1 and
  0.07346 tiles a metre), drifting 0.1 tile a second apart along the diagonal, the
  second mirrored. Their blend (reoriented, with the ocean simulation's slopes) and the
  flattening past 1,500 m are not followed: averaged as before.
- **Checked** headless on the devbox against 0.205.0's gallery: the five views without
  sea are identical (the grandstand's one pixel level off by rounding); the palms and
  garage-high views show the harbour calm, its glints gone; the beach finer ripples.
  Tested on lavapipe (tests/draw.rs, `the_sea_is_drawn_only_where_its_mask_is_red`).
- **Cost:** the mask 4 MiB on the GPU (one mip, uncompressed, as stored) and one more
  texture read per pixel of sea.

## 2026-12-19: Every release's media on the page (owner; layout decided by Claude, pending review)

The owner asked (2026-12-17) for every release's films and gallery on the progress page,
not only the newest twenty galleries and every tenth release's films.

- **Every release in `~/.nfsh/media` is published** (scripts/progress_page.py `media`):
  its gallery and its films. The only limit left is Cloudflare's 20,000 files: the
  history views, data.json and index.html are counted first, and if every release's
  media would pass the cap the oldest releases' are left out, with a line saying so.
  Four releases with media take 120 of 1,942 files; a release adds about 34.
- **The same film, any release:** the row under the films shows the picked film as a
  picked release drew it (the oldest by default) beside the newest, with both sizes,
  instead of every tenth release's copies side by side: two films playing at once,
  however many releases there are, so phones keep up.
- **Old milestones' films** (0.100.0, 0.150.0) are rebuilt from their tags by an
  autopilot job after this merges, each kept if its tag still builds and draws.
- **Checked:** the page built from the four releases held (0.199.0, 0.200.0, 0.201.0,
  0.205.0), shot headless in Firefox at 1400 and 390 pixels wide.

## 2026-12-19: Tree trunks (decided by Claude, pending review)

The first of the left-out materials in the later file (`Normal_Tiling`, then
`Dirt_BG_Normal`, `backgroundNormal`, `Normal02`, vista structures, `generic_tintonly`,
the cat's eyes' glint and the parallax decals' blending), read from its programs as
"Parallax" was; Heat isn't run (CLAUDE.md "Autopilot").

- **Counted near zone 495 first** (each of its 271 meshes' materials, 3,190 placements):
  `veg_ss_trunk_ao_vertex` 14 materials over 86 placements, `generic_tintonly` 8 over 47,
  vista structures 2 over 2, `backgroundNormal` 1 over 1; `Dirt_BG_Normal` and
  `Normal02` none (they are on the roads and plots of other zones). So the trunks first.
- **The trunk as its program draws it unbroken** (FORMATS "Tree trunks";
  `Shading::Trunk`): `ColorTint`'s overlay on every trunk, and the tiling layer
  (`Diffuse_Tiling`, `Normal_Tiling` with its fine relief) mixed in by the second vertex
  colour's blue where the material turns it on and names both. Why: the overlay is on
  every trunk and is most of the change (the urban trees' 0.3 grey darkens their bark,
  0.33 to 0.47 on the others); the blend is what the palms' lower trunks are made of.
- **Which vertex colour is the blend was settled from the meshes**, not the vertex
  program (not read): the second colour's blue is the only channel that varies over
  the trunk on the four looked at, and the broken pieces, with one colour, have no blue.
  Why: the pixel program says only "v1"; the mesh's `CustomVertexShader` fragments
  were not read.
- **The break surface is left out** (decided by Claude, pending review): read as the
  second colour's green times ⌊u⌋ it would cover the standing trunks almost whole, so
  v1 is not that there, and what it is needs the vertex program. The trunks draw as
  unbroken, which is how the zones place them.
- **The normal's z as the program makes it** (1 − xy, then unit length) for the trunk
  only, not `bent`'s √(1 − x² − y²). Why: the program's own; the other shaders keep
  theirs.
- **Measured** headless on the devbox, 0.206.0's build against this one, at two close
  views: a coconut palm (4452,81.5,3047,35,15) changes 39,632 pixels, by 21 levels on
  average, its trunk brighter (43 to 55 over what changed) where its tiling layer shows;
  an urban tree in its own shade (3790,82.5,3175,37,-5) 128,519 pixels by 11, darker
  (7 to 2.5), as `ColorTint` 0.3 says. Tested by a unit test (`look`, `section_maps`)
  and a store test on the five programs.
- **The rest are split off** into the later file, one task each, in the order counted
  above. Why: one material's program a session keeps each change measured.

## 2026-12-19: Tint-only surfaces (decided by Claude, pending review)

The `generic_tintonly` task of the later file, read from its programs as "Tree trunks"
was; Heat isn't run (CLAUDE.md "Autopilot").

- **Drawn in their material's `BaseColor`**, linear, as it stands (`Shading::Tint`;
  FORMATS "Tint-only surfaces"). Why: all five of the shader's G-buffer programs move
  the constant into the colour target and nothing else; the target is the one the
  other world surfaces' linear colours go to, so no conversion. The default (a half
  grey) is what a texture-less draw already was, so a material that sets none is unchanged.
- **Its own variant, not `Shading::Solid`**: it is solid (driven on and hit, in
  `drive::solid`) where `Solid` is the cars' paint, rims and glass, which are not.
  Drawn by the same branch of the shader (one colour, `tint.w` 2).
- **What they are** was counted, not taken from the later file's note (tube lights,
  billboards, a gate, a bridge): in zone 495 and the zones around it, the barrier poles
  (33 placements), the gas station's ceiling lights (31) and the tube lights' bezels
  (61). The bezels are a 7 mm rim behind the lamps' glow panel, so they change no
  pixel at the views tried.
- **Measured** headless on the devbox, 0.208.0's build against this one, rings 1: a
  speedway bollard at 3 m (4376.8,81.9,2828.8,-90,-15) changes 14,690 pixels by 55
  levels on average, from grey (142,140,130) to yellow (165,152,0), the kerb's yellow
  beside it; at 4 m (4379,82.5,2828.8,-90,-10), 3,056 pixels by 54. Tested by a unit
  test (`tint_only`, `section_maps`), a lavapipe test (a red `BaseColor` drawn red, the
  default as the plain grey) and a store test on the five programs.

## 2026-12-19: Vista structures (decided by Claude, pending review)

The vista structures task of the later file, read from its programs as "Tint-only
surfaces" was; Heat isn't run (CLAUDE.md "Autopilot").

- **Drawn as their program draws them** (`Shading::Structure`; FORMATS "Vista
  structures"): `_CA`'s colour as it stands, cut out where its alpha is under a half,
  and `_NS`'s red and green as the normal, z made up as 1 − xy. Why: all five
  G-buffer programs do just that, with no constant; the block binds no texture, so
  the two slots are the material's, in its order.
- **Only under their own shader**: `_CA` with `_NS` is taken as a vista structure
  only when the shader is `vista_structures_alpha`, as the trunks are by theirs. Why:
  the two names alone say nothing of the program.
- **No shadow of their own**, as far vegetation: they are drawn only past 100 m (the
  gate) and 800 m (the bridge), where the nearer LODs' shadows are the ones that matter.
- **Measured** headless on the devbox, 0.209.0's build against this one, rings 1, the
  view aimed first with a build drawing them red: the speedway gate at 107 m
  (4375.8,88,2834,0,-2) changes 1,865 pixels around it by 91 levels on average, from a
  grey slab (161,160,143) to its brick pillars and sign (118,96,75). The bridge's LOD 3
  is past 800 m and was not shot. Tested by a unit test (`look`, `section_maps`), a
  lavapipe test (a flat `_NS` lit as a leaf's flat map, a tilted one not as a leaf's)
  and a store test on the five programs.

## 2026-12-19: Two-layer surfaces (decided by Claude, pending review)

The `backgroundNormal` task of the later file (`generic_2basecolor_2uv_tint`), read
from its programs as "Vista structures" was; Heat isn't run (CLAUDE.md "Autopilot").

- **What it is** was counted: near zone 495 one material, the speedway jump's metal
  frame, its foreground a decal sheet of rust drips and graffiti, its background the
  jump's own painted metal with its normal map.
- **Drawn as its program draws it** (`Shading::TwoLayer`; FORMATS "Two-layer
  surfaces"): the background tinted by its alpha, the foreground tinted over it by its
  alpha times `foregroundTransparency`, the normal from `backgroundNormal` with z
  made up as 1 − xy. Why: all five G-buffer programs do just that; the material's
  textures are told apart by the program, the three background ones read together at
  one set of coordinates, the foreground alone at the first.
- **The background's coordinates are the wider of the mesh's second and third
  sets.** Why: the jump's meshes hold the atlas's coordinates in the second at LOD 0
  and in the third at LODs 1 and 2, the other set a layout inside the unit square;
  read as the second at every LOD, the frame drew one flat brown at LOD 0. The vertex
  program, which would say how the engine picks, is not read; that is split off into
  the later file.
- **Left out**: `backgroundSMD` (smoothness and the metal mask; world surfaces draw
  none) and `Normal_Booster` (0 by default and in this material).
- **Measured** headless on the devbox, 0.210.0's build against this one, rings 1: the
  jump at 10 m (4034,87.5,3131.8,-36,-10) changes 46,150 pixels by 45 levels on
  average, the frame from the decal sheet's yellowish grey (145,131,104) to the pale
  painted metal (138,128,113) with the rust drips and graffiti over it; at 45 m
  (4058,92,3098,-36,-6), its coarser LODs, 2,518 pixels by 42. Tested by unit tests
  (`look`, `section_maps`, `background_uvs`), a lavapipe test (the background where
  the foreground is clear or weighed to nothing, its tint, the foreground alone
  without the second coordinates) and a store test on the five programs.

## 2026-12-19: Wet asphalt's dirt (decided by Claude, pending review)

The `Dirt_BG_Normal` task of the later file (it named `Normal02` first), read from its
programs as "Two-layer surfaces" was; Heat isn't run (CLAUDE.md "Autopilot").

- **Counted first, across Palm City** (ebx text searches by folder): `Dirt_BG_Normal`
  is named by 768 materials on 403 road meshes (`worldassets_roboto/roads/*`, every
  district); `Normal02` by none of the roads, only by a few buildings
  (`worldassets/architecture/*`). So the dirt first; `Normal02` stays in the later file.
- **What it is**: not a normal map alone but a third layer of
  `rd_drv_basesurface_wetness` (`Dirt_BG_Diffuse`, `…_Normal`, `…_SMD`, `Dirt_Tint_BG`,
  `Dirt_Tiling_BG`), laid where `rd_drv_blendwithterrain` gives way to the ground.
  `rd_drv_blendwithterrain` and `rd_drv_basesurface_lod1` name no dirt constant, so
  their materials' dirt textures are not read.
- **Drawn as its program draws it** (`Asphalt::dirt`, `Dirt`; FORMATS "Asphalt"): its
  colour tinted, mixed in before the wheel paths by the dirt's blend, its normal map's
  red and green mixed in as much. Why: all 15 of the shader's G-buffer programs do
  just that. Its colour takes the shoulder's slot (the shader has no shoulder) and its
  normal map the section's (asphalt had none), so no new binding.
- **Left out**: `Dirt_BG_SMD` (smoothness and reflectance; world surfaces draw none),
  the wet look's use of the dirt's height, and the shader's clamp to 0.4 (nfsh keeps
  0.5 for both road shaders; split off into the later file).
- **Measured** headless on the devbox, 0.211.0's build against this one, rings 1: a
  road south of the speedway at 30 m (4397,70,2145,0,-45) changes 4,179 pixels by 39
  levels on average, its cracks from dark asphalt (90,76,67) to pale gravel
  (128,109,90); straight down at 27 m (4085,90,2118,0,-89), 1,957 pixels by 24. The
  speedway zone's 30 wet sections lay it (two more textures) but show none in those
  views. Tested by a unit test
  (`asphalt_lays_its_dirt_only_under_its_wet_shader`), a lavapipe test (dirt where the
  mask's green is dark, kept by the vertex colour's red, let through at half green
  where the dirt stands high) and a store test on the 15 programs.

## 2026-12-20: The manholes' blending (decided by Claude, pending review)

The parallax half of the later file's "cat's eyes' glint and parallax decals'
blending", read from the programs as "Parallax" was; Heat isn't run (CLAUDE.md
"Autopilot"). The cat's eyes are left for their own PR.

- **Counted near zone 495 first** (each mesh's materials): 18 parallax materials, 14
  under `rd_dcl_base_parallax` (the manholes and the raceway roads'
  `drv_plot_manholes_01`), 4 under `…_noopacity` (planters' and plots' grass).
  `alphaSelector` is (1, 0) on 5 and (0, 1) on 9; `Opacity` 1 where set; `Tint` greys
  from 0.39 to 0.81 on the manholes, white on the rest.
- **Read in program 1204** (FORMATS "Parallax"): a = (colour alpha, `SMD` blue) ·
  `alphaSelector`.xy × `Opacity`, every target written times a with a in its alpha;
  the colour times `Tint` before that. A store test checks it on the 3 G-buffer
  programs of `rd_dcl_base_parallax` and the 15 of `…_noopacity` (Tint only, no cover).
- **Blended as decals, by a over the lit colour**: the blended ones move to the decal
  pass (after everything opaque, no depth written, pulled towards the eye). Why: nfsh
  is forward-lit, and the road decals already blend their lit colour so; Heat's G-buffer
  blend of normal, colour and `SMD` by the same a comes to the same where the light is
  even. They stay wet as before (`wet_shade`), unlike the road decals.
- **The `SMD` as the first layer, only where its blue is read**; a material asking
  for it without naming one is drawn opaque. Why: no new binding, and no guessed
  coverage.
- **Tint drawn on both shaders**: both programs multiply by it; nfsh had left it out.
- **Measured** (headless, 0.212.0's build against this one, rings 1, a pixel changed
  when a channel moves more than 8): `dcl_drv_manhole_07` from 3 m
  (4179.1,81.6,2739.6,0,-28) 15.4% of pixels, by 57 levels on average, its dark
  square patch gone, the round lid on the asphalt (the colour's alpha cuts it out);
  `…_03_dark` (4019.9,81.6,2652.2,0,-28) 16.1%, by 22, the gravel fringe round its
  slab gone and the slab a little darker (tint 0.81); the gallery's `track-low` and
  `grandstand` views, nothing.

## 2026-12-20: The cat's eyes' glint (decided by Claude, pending review)

The other half of the later file's "cat's eyes' glint and parallax decals'
blending", read from `wstroads/cateyes_retroreflective_tintd_opacity`'s five
programs; Heat isn't run (CLAUDE.md "Autopilot").

- **The glint needs no headlights**: program 4403 adds it from the eye's distance,
  the textures, the vertex colour and `RetroRefIntensity_VE`.w, which the night's
  visual environment sets to 0.01 through a `ShaderParamsComponentData` and the days
  leave at its default 0 (FORMATS "Cat's eyes"). So it is drawn, not closed.
- **Drawn as a decal**, blended after everything opaque like the manholes: the
  coverage and colour of the G-buffer program 4402, lit as nfsh lights decals, plus
  the glint as an emission, held to `GLOW_MAX` times the vertex colour as a cop
  bulb's glow is. Why: nfsh is forward-lit, and Heat's bloom and tonemap that keep a
  150 cd/m² stud yellow aren't read.
- **The night's share is carried per time of day** (`Lighting::retro_reflect`, the
  fog's `retro`), blended between the clock's two times as the exposure is.
- **Cat's eyes without their `SMD` and `Normal`, or coordinates, stay left out**, so
  none falls back to a grey solid cross; their shading is never solid
  (`drive::solid`).
- **Measured** (headless, 0.213.0's build against this one, rings 1, a pixel changed
  when a channel moves more than 8), along the road by the speedway at night
  (4204,81.6,2798,70,-3): 0.03% of pixels by 42 levels on average, yellow glints
  along the centre line and the far lane lines; the same view facing back (yaw 250)
  0.03% by 41; at midday (yaw 70) 358 pixels, by 54: the studs' cards past 80 m,
  which the G-buffer program draws at any hour. The asphalt there is washed out by the
  lamps at night, which this doesn't change.
- **Checked** by unit tests (the VE's parameter read, the look and maps, not solid), a
  store test on the glint program's constants and channels, the store's times (the
  night 0.01, the rest 0), and a lavapipe test (hidden near at alpha 0, shown at 1;
  shown past 80 m; glinting at night only; nothing past 150 m).

## 2026-12-20: The trunks' weights and break surface (decided by Claude, pending review)

The later file's "trunks' break surface", which the 2026-12-19 trunk entry left out
because the vertex program wasn't read; Heat isn't run (CLAUDE.md "Autopilot").

- **The vertex programs were found, not the fragments read.** `CVS_TreeWind`'s
  `VertexShaderFragmentAsset`s hold no source, but the level's shader database holds
  every permutation's vertex program (the 4,154-record table before the pixel
  programs, the u32 at 20 in a permutation; FORMATS "The shader database"), so the
  trunk's 108 vertex/pixel pairs were read. `ShaderDb` now reads that table
  (`vertex_programs`, `Permutation::vertex_program`) for the level; the cars' file's
  offset isn't worked out, so theirs stay empty.
- **The weights are unpacked per vertex on the CPU** (`Trunk::weights`) where the
  mesh is moved by the trees' wind (`Material::tree_wind`, from the mesh asset's
  `ProceduralAnimation`): break weight (b >> 2 & 3) / 3, blend (b & 3) / 3, of the
  second colour's blue b. Why: the vertex program unpacks per vertex and the pixel
  program gets them interpolated; unpacking in the pixel shader read noise between
  vertices (a first try drew the fan palms' whole trunks half broken). Other trunks
  keep the colour's green and blue as they are, a mesh with one colour that one, a
  wound mesh with one none.
- **The wind itself is not drawn**: the trunks stand still. Only what the wind's
  program hands the pixel program is taken.
- **The break surface is drawn** where a material turns it on, its two textures
  looked up once per store with asphalt's noise (`ShaderTextures`, which replaces the
  `noise` parameter through `lods`/`decode`/`build`), ⌊u⌋ × weight unclamped, as the
  program. Why: ⌊u⌋ runs 0 to 3 on the fan palms and the program clamps nothing.
- **Measured** headless on the devbox, 0.214.0's build against this one (a pixel
  changed when a channel moves more than 8): the coconut palm (4452,81.5,3047,35,15)
  3.44% of pixels by 31 levels, its tiling bark now by the blue's bits, not a hard
  ring where the gradient crossed; a Mexican fan palm (zone 494, 4284,81,2673,0,20)
  1.05% by 22, the break surface on the band its bits mark near the crown, the rest
  of the trunk as before.
- **Checked** by unit tests (`Trunk::of`, `section_maps`, `Trunk::weights`, the
  database's vertex table on a sample), store tests (every trunk pair hands on its
  weights in one of the ways read; the beach palm's bits all-or-nothing, its wind
  found, a stump's not), and a lavapipe test (packed blend, break surface by ⌊u⌋ and
  bits).

## 2026-12-20: The two-layer surfaces' coordinates (decided by Claude, pending review)

The later file's task left by the 2026-12-19 "Two-layer surfaces" entry, which took
the background's coordinates as the wider of the mesh's second and third sets
because the vertex program was not read; Heat isn't run (CLAUDE.md "Autopilot").

- **Read from the vertex programs**, found through the permutations as the trunks'
  were: each pixel program's texture reads traced to the pixel inputs they use, those
  matched by semantic to the vertex program's outputs (the containers' `ISGN` and
  `OSGN`, now read by `dxbc::signature`), and those to the vertex inputs they copy
  (FORMATS "Two-layer surfaces"). In all 89 pairs that trace (22 more end in a
  composite mesh's hiding arm) the background's three textures take the vertex's
  first two-component input and the foreground its second, copied as they are.
- **The vertex inputs are the mesh's elements in order.** Why: the inputs are named
  only `TEXCOORD`n, but there is one per element and their component masks match the
  elements' formats in the mesh's order on the jump's meshes (and on the trunks', the
  2026-12-20 entry). So the background is at `TEXCOORD0` and the foreground at
  `TEXCOORD1`, the reverse of what nfsh drew; the third set is not read. The wider-set
  rule is gone (`two_layer_uvs` replaces `background_uvs`).
- **The medium jump's LOD 0 is drawn as the program reads it**, its decal sheet at
  the one point (0, 1) its second set holds, though its third set holds the strip:
  the program never reads the third.
- **Measured** headless on the devbox, 0.215.0's build against this one, rings 1 (a
  pixel changed when a channel moves more than 8): the jump at 10 m
  (4034,87.5,3131.8,-36,-10) 45,834 pixels (4.97%) by 49 levels on average, the frame
  now its painted metal with faint grime where the drips and graffiti had been
  stretched along the bars; at 45 m (4058,92,3098,-36,-6) 2,439 pixels (0.26%) by
  44, darker on average ((121,111,101) to (110,98,84)).
- **Checked** by a unit test (`two_layer_uvs`) and a store test (every two-layer
  pair's coordinates traced through the signatures to the first and second
  two-component inputs, or hidden).

## 2026-12-20: Street lamps masked by their IES profiles (decided by Claude, pending review)

At night the road by the speedway (zone 495, 4204,81.6,2798,70,-3) was washed out
white, and the buildings and signs round it with it. Heat isn't run (CLAUDE.md
"Autopilot"), so the cause was found by turning terms off in a headless shot and
settled from the data:

- **The cause: the lamps lit their whole cones at their peak.** With the lamps off
  the shot is an ordinary night; with the baked local light capped it is as white as
  before. The lamps near the camera are 15 m dual street lamps, two heads of 66,000 lm
  (21,008 cd) reaching 60 m, 10 m lamps of 26,000 lm and ground lights, every cone
  179° wide; under the night's EV 2.25 the road summed 100 to 150 lux. Each of these
  lights names an IES profile with `UseIESProfileAsMask` true, which the 2026-12-05
  entry left unread.
- **The profiles are read** (FORMATS "Lights", "IES profiles"): a 128 × 128 table of
  each direction's share of the peak, rows 0 to 180° from the beam linear in angle,
  columns round it from facing away from the light's `right`. A street lamp's is
  about 0.3 straight down, 0.7 to 0.8 along the road both ways, low behind and
  nothing above about 90°.
- **As a mask on Φ/π:** the light's intensity stays its luminous power over π (the
  2026-12-05 entry), times the profile's value in the direction lit, times the cone
  as before. Why: every lamp's Φ/π is close to its profile's own peak (21,008 cd
  against 21,538; 4,138 against 4,994), so the artists set the power for the peak
  the profile scales. `IESMultiplier` (4 on the 10 m long lamps, 10 on some
  bollards) is not read: as an intensity factor it would put those lamps at four
  times their profile's peak.
- **The orientation is taken as Frostbite's light space** (Lagarde and de Rousiers'
  IES lookup as remembered, not checked against the paper here: the angle round the
  beam from atan2 over the light's up and right). Why: it puts the lamps' dim side behind them, toward the pole, as a road
  lamp is built, where the other ways round would light the pavement behind more
  than the road in front.
- **Drawn**: every profile in the store (25) is packed after the lamps' grid as
  16-bit unorms, about 820 KB on the GPU, once a renderer (streamed zones use the
  same); each lamp carries its `right` and where its profile starts (`Lamp::axis`),
  and `lamp_of` reads the profile bilinearly. A profile the store lacks leaves its
  lamps unmasked, as before. The frame time at night was not timed: four storage
  reads and an `acos` and `atan2` a lamp a pixel, under the 32-lamp cap a cell.
- **Measured** headless on the devbox, 0.216.0's build against this one, rings 1 (a
  pixel changed when a channel moves more than 8): the speedway shot changed 66.1% of
  its pixels, its mean level from 193.7 to 135.2, and the white ones (every channel
  over 240) from 45.2% to 1.1%: the road is grey asphalt with its lane paint showing,
  brightest along the road between the lamps.
- **Checked** by unit tests (a profile read, sampled and wrapped; a short or odd one
  an error; `right` kept square to the beam; profiles packed after the cells and
  found by their lamps), a store test (zone 494's 10 m lamps masked by the 70 W
  profile; 25 profiles of 128 × 128 peaking near 1) and a lavapipe test (a masked
  lamp lights only its profile's half, the other with `right` turned round; a
  profile not there leaves it unmasked).

## 2026-12-23: The roads' water, and their occlusion (decided by Claude, pending review)

The post-rain look, the puddles and the asphalt's occlusion, left open by "Weather, wet
roads and particles" and "The look in rain". Heat isn't run (CLAUDE.md "Autopilot"): all of
it is read from the shader programs, their defaults and the day's schematic.

- **The post-rain 0.9 draws nothing.** No shader of the level names `Smoothness_`, so
  neither it nor the rain's 0.45, which nfsh used, is Heat's look. Everything wet is
  `WaterCycle`'s x (FORMATS "Water on the roads").
- **The water follows Heat's timeline, not the wetness states** (`Weather::water`): 0 till
  the rain look comes in, 1 in rain, then 1.2 within 44 s of its end, where it stays till
  the next rain: the film half dries, the puddles stay. So a road once rained on doesn't
  dry in a drive. Heat's timeline ends there and what follows it isn't stated; the states
  only reach its debug screen. They still say how much spray the tyres throw.
  Not followed: the onset's 1.2 to 1 under the look's fade, and the drying's dip where the
  rain look goes before the post-rain one is in (a few seconds each).
- **Drawn as the programs say**: the film and the puddles' darkening, height, noise, level
  and flattened normal on asphalt, pavements, verges and the roads' far LODs
  (`Shading::Paved`), and the ground, which holds no puddles where it is level (its height
  is 1 there). Everything else keeps its colour and only gets smoother.
- **What it reflects is ours**: the baked sky light from the mirrored direction (Karis's
  fit) and the sun (GGX), by the programs' smoothness and reflectance, and only as much as
  the surface is wet, since nfsh draws no reflection on dry roads. That light is smooth, so
  a puddle brightens but mirrors nothing, and street lamps leave no streaks: a later task.
  The pavement's, verge's and ground's own smoothness (their SMD maps) are constants here.
- **The occlusion is not drawn**: the 28 materials that turn it on darken 0.05% of
  their texels, by 15% at most (measured on their normal maps).
- **Not done**: decals under water (`WaterColor`), the rain rings, the other terrain-blend
  verges and `rd_dcl_…` shaders.
- `--weather postrain` holds the roads as rain leaves them, for shots.
- **Measured** headless on the devbox, 0.217.0's build against this one, rings 1 (a pixel
  changed when a channel moves more than 8), the speedway (4204,81.6,2798,70,-3): dry, no
  pixel differs. In rain 51.2% change by 27 levels on average, the mean level from 100.4 to
  112.5 (dry 116.1): the road is no longer darkened by half. Post-rain against rain 18.2%
  change, by 14. Sampling the asphalt's maps, about half a road stands in water, 0.15 deep
  on average of the 0.62. The frame time wasn't measured.
- **Checked** by unit tests (the water over a rain, its drying and the next rain), a
  store test (`WaterCycle` in the programs' colour and smoothness; `Smoothness_` in none)
  and a lavapipe test (film, puddle, drying, noise).
