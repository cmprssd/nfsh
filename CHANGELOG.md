# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.238.1] - 2027-01-02

### Fixed

- The full map has north up, as Heat's own map: it was upside down.

## [0.238.0] - 2027-01-02

### Added

- A drive shows Heat's own speedometer: the dial with its hand, rev bar and red zone, the speed and
  the gear, leaning back as the car goes faster, and under it the nitrous, a gauge for each tank.
- `nfsh view --drive --kmh` shows the speed in km/h, on Heat's own dial for it.

### Removed

- nfsh's own speed and nitrous bars.

## [0.237.0] - 2027-01-02

### Added

- Heat's screens run the rest of the logic their instruments need: values that slide to what they
  are given, hubs that events switch, counts, and texts in units (`300 m`, `100 yd`, `42%`, `1st`).
  `nfsh ui` draws the heat meter and the cops' health bars from a heat and a health.

### Fixed

- A choice between texts whose inputs have names (`Show`, `Hide`) gives what those inputs hold, not
  their names.

## [0.236.0] - 2027-01-02

### Added

- `nfsh ui STORE NAME SECONDS PNG CHANNEL.FIELD=VALUE...` gives a screen what the game's vehicle
  query and channels hold (`vehiclequery.Speed=30`). Heat's speedometer draws from a speed, an
  rpm, a gear and the nitrous left, in mph or km/h (`useimperialunits=false`). The game still
  shows nfsh's own.

## [0.235.0] - 2027-01-02

### Changed

- Heat's screens run the logic that keeps state from frame to frame: events, tweens, delays,
  gates, compares and the timelines they start. In a race, `FINAL LAP` starts its blinking as
  the final lap does, as its file says, not at a moment left over from the race's clock.

## [0.234.0] - 2027-01-02

### Added

- `nfsh ui STORE NAME SECONDS PNG FIELD=VALUE...` runs the logic of the widgets in a screen too,
  and takes context keys (`position=3`) and how many race (`participants=8`).

### Changed

- A race shows Heat's own HUD: the place and how many race at the top left; the time, a
  circuit's lap (`FINAL LAP` on the last) and how much of the race is done at the top right.
  nfsh's own clock, gates and place are gone but for a drift trial's. The bank, rep and heat
  level stand under it during a race.

## [0.233.0] - 2027-01-02

### Added

- `nfsh ui STORE NAME SECONDS PNG FIELD=VALUE...` runs a screen's own logic on the values it is
  given: its math, conditions, and texts for times, numbers and places. Heat's position and
  time widget draws from a race's clock, laps and place. The game still shows nfsh's own HUD
  but for the countdown.

## [0.232.0] - 2027-01-02

### Added

- `nfsh view … --shot PNG --size WxH` draws the shot at any size (1280x720 without it).

### Changed

- A race counts down on Heat's own screen: its glowing 3, 2 and 1 and its GO!, sliding in and
  out as its timeline has them, at any resolution. nfsh's own numbers are gone.

## [0.231.0] - 2026-12-30

### Added

- `nfsh ui STORE NAME SECONDS PNG` draws a screen's texts: Heat's English strings in its own
  fonts and sizes, lined up, wrapped, squashed or cut as each asks, with their shadows, glows
  and outlines. The race countdown's GO! draws. The game still shows nfsh's own HUD.

## [0.230.0] - 2026-12-29

### Added

- `nfsh ui STORE NAME SECONDS PNG` draws a screen's masks, circular meters, letterboxes and
  hard-light blends, and its stacks wrap and share out their room. The speedometer's dial, rev
  and nitrous bars draw whole but for their text. `METERS` after the PNG fills every meter to
  that value, 0 to 1. The game still shows nfsh's own HUD.

### Fixed

- A screen's stacks go from their last listed item, as Heat's do: they were drawn back to
  front, a heading after what it heads.

## [0.229.0] - 2026-12-29

### Added

- `nfsh ui STORE NAME SECONDS PNG` draws one of Heat's screens as it is that many seconds
  after its animations start: its textures, fills and blend modes, laid out and moved as the
  game's own files say. The race countdown's 3, 2 and 1 draw whole. Text, masks and meters
  aren't drawn yet, and the game still shows nfsh's own HUD.

## [0.228.0] - 2026-12-29

### Added

- `nfsh ui` prints any of Heat's 973 screens and widgets as a tree, read from the game's own
  files: elements with their layout, colours, textures and fonts, animations, and
  connections. With a `*` it reads every match and counts what it doesn't understand. This
  is the reader the HUD and menus will be drawn from.

## [0.227.2] - 2026-12-28

### Fixed

- Cars no longer stop dead against what Heat gives no collision: rows of grass, fallen
  branches, cables, awnings and the like. Rivals wedged on a row of grass at one gate of
  `d3_offroad_circuitrace_08`, and before another, and never finished it.

## [0.227.1] - 2026-12-28

### Fixed

- A race entered from a free drive could hold the car on its grid for a minute and then send
  it back, when the graphics memory was full as the car was moved there: its zone was never
  asked for again while the car stood still. It now is, as soon as there is room.

## [0.227.0] - 2026-12-27

### Changed

- The disc's setup copies the game to the local drive and no longer offers to play from
  the disc: driving through the city, a disc brings it minutes too late. An install on a
  local drive still plays in place.
- `nfsh disc check` also measures how late the disc brings what streams while driving, and
  a `view --drive --soak` trace can be checked.

## [0.226.0] - 2026-12-27

### Changed

- Shade is lit as Heat's own bake lights it: the sky's light is about three times brighter
  than before, and walls and undersides take the light Heat baked for the way they face, the
  ground's and the floodlights' glow included.
- Between two times of day, each one's baked light is shown at its own exposure, so mornings
  and evenings keep their shadows.

## [0.225.0] - 2026-12-27

### Added

- The freeway signs carry their words, arrows and route shields, which shine from afar at
  night, and the freeway entrances' signs take their own colours.

## [0.224.0] - 2026-12-27

### Changed

- In rain and after it, the road's lines, cracks, tyre marks and manholes are wet with the
  road: darkened by the film, and hidden under the water's colour where a puddle stands.
- The brightest asphalt is a little darker, held where Heat's own shader holds it.

### Added

- `bench/window.sh` plays nfsh in a window by itself, with injected keys and a gamepad and
  away from the desktop: the menu, a safehouse, a free drive, the pause menu, a race, a
  pursuit and quitting, each step's picture and sound checked and a screenshot kept.

## [0.223.0] - 2026-12-27

### Added

- Heat's songs, in stereo: the garage's playlist in the main menu and the garage, the day's
  or the night's on a free drive, a race's intro from its countdown on and then its playlist,
  and a pursuit's music, which changes while the cops search. Each list is shuffled and moves
  on to the next song. The pause menu and the map leave the song playing. An install without
  the music tier plays everything else as before.

## [0.222.0] - 2026-12-27

### Added

- Drift trials: a free drive meets the open world's 10, 6 by day and 4 by night, beside its
  78 races. The name, kind and target score show at the start; the trial is driven alone,
  scored by Heat's rules (speed, angle, how long the drift lasts, other cars close by, a
  multiplier up to X4 that a crash takes back to X1), and the score, multiplier and target
  show under the clock. Finishing above the target pays what a race won does; below it,
  nothing. `nfsh view STORE ZONE --drive --race d4_drifttrial_11` starts in one.

### Fixed

- The player's car faces along the road on the grid of four events whose grid marker faces
  another way (three circuits and a drift trial), as the rivals' already did.

## [0.221.0] - 2026-12-26

### Added

- The garage's parts menu: P, or a gamepad's right shoulder, on an owned car lists its 13
  slots and what is in each, then every part Heat sells that fits, with its price or the
  level it unlocks at. Enter buys it and puts it on. The car's power, 0-60 mph and 60-0 mph
  show as they are and as they would be with the part selected.

### Fixed

- A car whose dealership entry has another name (the 911 Turbo S and others) keeps its
  exhaust customisation when a drive starts, not only when it is picked in a safehouse.

## [0.220.0] - 2026-12-26

### Added

- Performance parts: `nfsh career STORE fit PART` buys one for the career's car by Heat's
  price, level lock and fit, and puts it on; the career keeps each car's. A menu for them
  in the garage comes next.

### Changed

- The car driven and its rivals have their stock parts on, as Heat's data lists them: a
  turbocharged car has its boost (the GT-R 562 hp, not 481), and each car its own tank.

### Fixed

- Cars whose dealership entry has another name (the 911 Turbo S, the Aventador SVJ, the
  458 Spider and others) wear their own stock parts and paint, not their base model's.

## [0.219.0] - 2026-12-26

### Added

- Nitrous: left Ctrl, or a gamepad's A away from a race's start or a safehouse, fires it.
  Its push, its boost to the engine, how long it burns and its refill are Heat's own for the
  first tank it sells, which every car carries until the garage sells them. A bar under the
  speed shows what is left.

## [0.218.0] - 2026-12-23

### Added

- Puddles, and roads that stay wet after the rain: water stands on asphalt and pavements
  where Heat's shaders say they are low, over a film that half dries once the rain stops.
  `--weather postrain` shows the roads as rain leaves them.

### Fixed

- Wet roads and ground are darkened as Heat's shaders darken them, not by half, and
  walls and props keep their colour in rain, only a little shinier.

## [0.217.0] - 2026-12-20

### Fixed

- Street lamps light as their IES profiles shape them: each lamp's light is masked
  by the profile its blueprint names, bright along the road, dim behind and below,
  dark above. nfsh had lit each lamp's whole 179° cone at its peak, which washed the
  road and the buildings by the speedway out white at night (45% of a shot white,
  now 1%).

## [0.216.0] - 2026-12-20

### Fixed

- Two-layer surfaces (the speedway jump's metal frame) take their coordinates as
  their vertex programs hand them on: the background (the painted metal and its
  normal map) at the mesh's first coordinates and the foreground (the decal sheet's
  rust drips and graffiti) at its second. nfsh had drawn the foreground at the first
  and the background at the wider of the second and third, which stretched the
  drips along the frame.

### Added

- Shader programs' input and output signatures, and the inputs a texture read's
  coordinates come from.

## [0.215.0] - 2026-12-20

### Changed

- Tree trunks take their weights as their vertex programs hand them on: on the
  palms in the wind (`CVS_TreeWind`), the second vertex colour's blue packs the
  tiling layer's blend in its two low bits and the break weight in the two above,
  unpacked per vertex, where nfsh read the whole blue as the blend. The palms'
  lower trunks now take their tiling bark by those bits.

### Added

- The trunks' break surface (`tree_breaksurface_c`, `_ns`, which the shader binds
  itself), mixed in by ⌊u⌋ times the break weight where a material turns on
  `brk_UseBreakageBlending`, tinted by `brk_BreakSurfaceColor` and read at
  `brk_breakUvMutiplier`, where the meshes' bits mark it (on the beach palms and
  the Mexican fan palms).
- The level's shader database's vertex programs (4,154), and each permutation's.

## [0.214.0] - 2026-12-20

### Added

- The roads' cat's eyes are drawn as their programs draw them, left out since
  0.102.0: past 50 to 80 m (their vertex alpha says which) the studs' cards blend
  over the road, their `SMD`'s blue times the vertex colour, by their `Normal`'s
  alpha; and at night they glint out to 150 m, at the night's
  `RetroRefIntensity_VE` (0.01, from its visual environment; the days set none)
  times `retroReflectiveSwitch` (15,000 cd/m²). They are still not solid.

## [0.213.0] - 2026-12-20

### Changed

- Manholes (`rd_dcl_base_parallax`) blend over the road as their program blends
  them: by their colour's alpha or their `SMD`'s blue, as `alphaSelector` picks,
  times `Opacity`, drawn after everything opaque, instead of standing as opaque
  squares. Both parallax shaders now tint the colour by the material's `Tint` (the
  manholes' greys, 0.39 to 0.81), which nfsh had left out.

## [0.212.0] - 2026-12-19

### Changed

- Wet asphalt (`rd_drv_basesurface_wetness`, 768 materials on 403 road meshes across
  Palm City) lays its dirt layer as its program does: `Dirt_BG_Diffuse`'s gravel,
  tinted, with `Dirt_BG_Normal`'s relief, where the road's mask and the layers'
  height say: on the roads, the cracks fill with pale gravel instead of staying dark.

## [0.211.0] - 2026-12-19

### Changed

- Two-layer surfaces (`generic_2basecolor_2uv_tint`: the speedway jump's metal frame)
  are drawn as their program draws them: the decal sheet (`foregroundBasecolor`) over
  the jump's own painted metal (`backgroundBasecolor`, at the other coordinates) by
  the decal's alpha, with the background's normal map, instead of the decal sheet
  alone: the frame is pale painted metal with rust drips and graffiti.

## [0.210.0] - 2026-12-19

### Changed

- Vista structures' far LODs (`vista_structures_alpha`: the speedway gate's and bridge's)
  are drawn as their program draws them, their `_CA` colour cut out at half alpha and
  their `_NS` normal map, instead of plain grey: the gate seen from past 100 m shows its
  brick pillars and sign.

## [0.209.0] - 2026-12-19

### Changed

- Surfaces whose shader colours them by their material alone (`generic_tintonly`: the
  barrier poles, the gas station's ceiling lights, the tube lights' bezels) are drawn
  in their material's colour, as their program writes it, instead of plain grey: the
  speedway's bollards yellow.

## [0.208.0] - 2026-12-19

### Changed

- Tree trunks are drawn as their shader's program draws them: their bark overlaid by
  the material's tint (the urban trees' darker), and the palms' and urban trees' tiling
  bark and its fine relief blended in by the trunk's vertex colour.

## [0.207.0] - 2026-12-19

### Changed

- The progress page shows every release's gallery and films, not only the newest twenty
  galleries and every tenth release's films, within Cloudflare's 20,000 files. Its "same
  film" row plays the picked film as any release drew it, beside the newest.

## [0.206.0] - 2026-12-17

### Changed

- The sea follows its mask (`ocean_masks_global`): it is drawn only where the mask's red
  says, with a smooth edge inside its 16 m squares, and its ripples are as strong as the
  mask's blue says, so harbours and the water by the shore lie calmer than the open sea.
- The sea's ripples are the size water_ocean's programs give them: two tiles of 10 m and
  13.6 m drifting apart, the second mirrored.
- `nfsh texture` writes uncompressed 8-bit and 10-bit textures as .dds too.

## [0.205.0] - 2026-12-17

### Changed

- The progress page moved to <https://nfsh.ntfifwyb.workers.dev/>, served by Cloudflare;
  cmprssd.github.io/nfsh redirects there. Its size cap is Cloudflare's (20,000 files,
  25 MiB a file) instead of GitHub Pages' 1 GB.

## [0.204.0] - 2026-12-17

### Added

- The progress page tells everything the repo's docs say, in full, folded a line at a
  time: the finish line and where nfsh stands against each criterion, the look's gaps
  ranked, every release's notes, every decision, every format of Heat's that nfsh reads,
  every measurement and the code map, each searchable and linked to GitHub.

## [0.203.0] - 2026-12-17

### Changed

- The progress page is titled just "nfsh", in the tab and on the page.
- Every film plays at once on the progress page, silent, looping and with no controls
  (each plays while on screen); the films are encoded with no sound track.
- Every release's gallery and films are kept on the devbox (`scripts/disk.sh prune` no
  longer removes them; `NFSH_MEDIA_KEEP=N` keeps only the newest N), and the page keeps
  every tenth release's films: under "The same film, every tenth release" one film plays
  as each of them drew it.

## [0.202.0] - 2026-12-17

### Changed

- **The progress page restyled and richer:** black and greys only in lix's layout (a
  sticky bar to each section, two columns on wide screens, long lists folded). The
  gallery keeps each of the newest 20 releases' shots with how much each changed, and
  flips to the release before; two more films (the garage drive at night, the beach),
  encoded at 960x540, a few MB each; releases are picked on a slider or a grouped
  dropdown; the merged PRs show the newest ten and fold the rest by week, with a search;
  the milestones fold their steps. The page is a quarter of its height on a desktop and
  a sixth on a phone (docs/DECISIONS.md, "The progress page restyled").

## [0.201.0] - 2026-12-16

### Added

- **The shore's waves:** the east coast's beaches now have Heat's breaking waves: the
  110 shoreline strips the sea's layer places, their wash animated from Heat's 64 frames
  and its foam drawn over the wet sand and the sea's edge, as the game's program draws
  them (docs/DECISIONS.md, "The shore's waves"). The gallery has a beach view.

## [0.200.0] - 2026-12-16

### Added

- **The coastal rocks' skirts blend into the ground:** the band at the breakwaters' and
  beach rocks' feet now takes the grass's or sand's colour where it meets them, as Heat's
  verge program blends it, instead of a grey band (docs/DECISIONS.md, "The coastal rocks'
  skirts blend into the ground").

### Changed

- **The far ground's frame cost is measured:** 0.13 to 0.15 ms on the speedway path
  (docs/BASELINE.md, "The land past the streamed world").

## [0.199.0] - 2026-12-16

### Added

- **The land past the streamed world:** from the air, the land beyond the last streamed
  zone is now drawn, coarse and in its own colours, where the sky showed in its shape
  before: the hills behind downtown, the far shores. It is drawn from the terrain's
  2,048 m tiles, a vertex every 64 m, always under the streamed ground, so nothing near
  changes (docs/DECISIONS.md, "The land past the streamed world").

## [0.198.0] - 2026-12-15

### Changed

- **Sun shadows cost far less:** 37.30 to 23.01 ms a frame at the median on the speedway
  path, 45.55 to 28.60 at the 1% low (27 to 43 FPS on the HD 630). Each shadow slice draws
  only what can shadow the view, and the middle and far slices are redrawn every other frame
  while the view holds (docs/BASELINE.md, "Sun shadows made cheaper").

### Fixed

- **Meshes' grey depth-only copies are no longer drawn:** they showed through in places
  (the floodlight posts white, the stands' boards plain grey) and made those meshes cast
  every shadow twice (docs/DECISIONS.md, "Sun shadows").

## [0.197.0] - 2026-12-15

### Added

- **The sea past the streamed world:** from the air, the sea's plane now goes on past
  the last streamed zone to its own edge, 8 km out, where the sky showed in a straight cut
  before. The unstreamed land beyond still shows the sky in its shape, until the far
  terrain is drawn (docs/DECISIONS.md, "The sea past the streamed world").

## [0.196.0] - 2026-12-15

### Fixed

- **The night's sky light no longer glows orange:** the moon's light off the ground was
  multiplied by the baked night light around it, which near the floodlights is the lamps'
  own bounce, up to 14 times the open sky; the stands and walls by the speedway glowed
  orange. The baked light now darkens that bounce in shade but never brightens it; by day
  nothing visible changes (docs/DECISIONS.md, "The night's sky light no longer glows
  orange").

### Changed

- Sun shadows' frame cost: 14.4 ms a frame at the median on the speedway path, 20.98 to
  35.40 ms (docs/BASELINE.md, "Sun shadows on the speedway path").

## [0.195.0] - 2026-12-15

### Added

- **Sun shadows:** what stands in the sun casts its shadow by day: stands, roofs, barrels, cars,
  walls and trees' leaves, on the ground and on each other. The sun's view of the nearest 220 m
  is drawn into a shadow map each frame in three slices (15, 60 and 220 m, 2048 texels a side
  each), softened at their edges, fading out at the far end; the moon casts none
  (docs/DECISIONS.md, "Sun shadows").

## [0.194.0] - 2026-12-14

### Added

- **The sea:** Heat's sea is drawn where Palm City meets the water, instead of the sea floor lit as
  land and the breakwaters' faces running down to it as streaks. It is the plane at 62 m that
  `levels/mainlevel/world_water` places, where its visibility map says, coloured by its tint
  texture, rippled by its normal map drifting with the wind, reflecting the sky and the sun by
  Fresnel's term and showing the floor through shallow water (docs/DECISIONS.md, "The sea").

## [0.193.0] - 2026-12-14

### Fixed

- **Rivals no longer circle a point beside them:** knocked off their line, they slowed only
  past 45° off and could go round the point they aimed for at 14 m/s until put back as stuck
  (d1_circuitrace_07, three times in three runs). At full lock a car driven by `toward` (rivals,
  cops, the soak's driver) now goes no faster than it can turn to the point, by its grip and its
  lock at speed (docs/DECISIONS.md, "A rival slows to turn in to its line").

## [0.192.0] - 2026-12-14

### Changed

- **`scripts/disk.sh prune` keeps only the newest 2 releases' media** in `~/.nfsh/media`
  (about 51 MB each; the page shows the newest), keeps the jobs' build folder
  (`~/.cache/claude-worktrees/nfsh-target`) under budget, and lists what it would remove
  with `--dry-run` (docs/DECISIONS.md, "Old media pruned").

## [0.191.0] - 2026-12-14

### Added

- **`view --cop --heat LEVEL`:** every pursuit starts at the top of that heat (1 to 5) at
  least: all its cops, waves and roadblocks, and at heat 5 the helicopter, at once. The soak's chase leg (`bench/soak.sh`) now chases
  from heat 5, so the higher heats are soaked too, where every pursuit used to stay at heat 1
  (docs/DECISIONS.md, "The soak chases from heat 5").

### Fixed

- The soak's minute line called the escalation level the heat; it says both now.

## [0.190.0] - 2026-12-14

### Added

- **A car's weight pulls it down a slope:** cars slow up a hill and gain speed down one, by
  g·sin(slope) (a 10% grade takes about 1 m/s off each second), and lean on their tyres across
  one; the player's car, rivals, cops and knocked traffic alike, each scaled by its tuning's
  `GravityScale` (docs/DECISIONS.md, "A car's weight pulls it down a slope").

## [0.189.0] - 2026-12-14

### Fixed

- **A road's skirt is no wall on a climb:** at the foot of d1_circuitrace_07's hill a long car
  (the F-150 Raptor) hit the skirts that hang under the road's own edge, stopped dead and was
  put back on its path every lap. A wall's height now counts from the ground just before it
  where that is higher than the car, not from the car's own height (docs/DECISIONS.md, "A
  road's skirt is no wall on a climb").

### Changed

- A rival put back on its path says where it was, the gate it had next, and why: stuck, or past
  that gate without going through it.

## [0.188.0] - 2026-12-14

### Added

- **Rain kept off what is under a roof:** under a bridge, a roof or in a tunnel the rain no
  longer falls; each zone keeps the top of everything solid over it on a 2 m grid (roofs,
  decks and ceilings too, which the car never reaches), and a raindrop under that top isn't
  drawn. On a drive and in a still shot; a camera path's flight still rains through. Heat's
  own rain is an emitter graph, not read (docs/DECISIONS.md, "Rain kept off what is under a
  roof").

### Changed

- docs/DECISIONS.md reads the soak at 0.186.0: no crash in 200 minutes, 16 pursuits and 5 races
  again, no memory growth ("The soak at 0.186.0, chasing and racing throughout").

## [0.187.0] - 2026-12-13

### Added

- **The night's fog in rain:** at night the rain closes the fog in as Heat's night rain look
  does (400 m instead of 3,200, the height fog's visibility halved), coming in about 34 s after
  the rain starts, over 42 s, and lifting over 28 s once it stops; a `--weather` shot at night
  shows it at once. By day Heat's rain looks change no sky, sun or fog, so neither does nfsh
  (docs/DECISIONS.md, "The look in rain").

## [0.186.0] - 2026-12-13

### Added

- **The soak chases and races throughout:** in `view --drive --soak`, a pursuit busted or
  escaped starts again 30 s later behind the car (an escape's heat carried into the next), and a
  `--race` race finished is raced again from its grid a minute later; the minute lines count
  both (docs/DECISIONS.md, "The soak chases and races throughout").

## [0.185.0] - 2026-12-13

### Added

- **What breaks throws its debris:** a tree or wooden prop knocked over throws the dust,
  wood chips and splinters its crash effect's emitters say, as many, as fast and as long-lived
  as Heat's data has them, falling and bouncing on the ground (docs/DECISIONS.md, "What breaks
  throws its debris").

## [0.184.0] - 2026-12-13

### Added

- **What is hit breaks into its pieces:** a lamp, tree, sign or fence knocked over is drawn as
  the pieces Heat's own data breaks it into, thrown by the hit, landing and lying on the
  ground until they go after their lifetime (docs/DECISIONS.md, "What is hit breaks into its
  pieces").

## [0.183.0] - 2026-12-13

### Added

- **The crash heard:** a lamp, tree, sign or bin knocked over by the player, a cop or a rival
  plays the crash Heat's own data names for it, louder the harder it was hit and fainter the
  further off another car's was (docs/DECISIONS.md, "The crash heard").

### Fixed

- EA layer 3 recordings coded above 320 kbit/s (some tree and wall crashes) now decode.

## [0.182.0] - 2026-12-12

### Added

- **The rain heard:** while it rains, the world's rain bed plays, from its light recording to
  its medium one as the rain grows, and the rain drums on the car, louder the harder it rains
  and quieter the faster the car goes, both from Heat's own weather patches and fading in and
  out with the weather (docs/DECISIONS.md, "The rain heard").

## [0.181.0] - 2026-12-12

### Added

- **The waypoint's route:** a waypoint set on the map now shows the shortest way to it along
  the city's roads, on the minimap and the full map, with one-way roads kept one way. It is
  found again when the car strays over 40 m from it, and the minimap's distance is the route's.
  `view --drive --waypoint X,Z` sets one from the start (docs/DECISIONS.md, "The waypoint's
  route").

## [0.180.1] - 2026-12-12

### Fixed

- **Every race met in a free drive has its rivals:** five races (`d7_sprintrace_22`,
  `d7_circuitrace_11`, `d7_circuitrace_04`, `d3_offroad_circuitrace_10`, `d4_sprintrace_21`)
  were driven alone, so any finish won. Three now start on their own grid up to 206 m from the
  route's marker; the other two start on a four-car grid at the route's start. Rivals that start
  partway along the race's path now follow it from there (docs/DECISIONS.md, "A race's grid away
  from its locator").

## [0.180.0] - 2026-12-12

### Changed

- **Quicker ground under the wheels:** a wheel's height is found about 1.8 times faster. Each cell's
  triangles are listed one after another with a 4-byte square each, and a triangle is read only
  when the wheel is inside its square. In a race through traffic on the HD 630 a lookup takes
  3.8 to 4.6 µs, against 6.8 µs before. Ground patches take about 15% more memory.
- **No longer stalls when a race's props come in:** traffic now reads only the join places near
  the player, not all 75,000 of the city's. Read after a load had pushed them out of memory,
  those took up to 35 ms to come back; that step now peaks at 15 ms.
  The longest step in a race is still about 35 ms, spent on a traffic car's sight checks as it
  joins and on the many ticks a slow headless frame holds (docs/DECISIONS.md, "The wheels'
  ground lookups").

## [0.179.0] - 2026-12-12

### Fixed

- **Fewer hitches in traffic:** the car step no longer stalls for up to 45 ms when new ground
  streams in, nor up to 16 ms when two traffic cars meet at an intersection, and a traffic car
  joining looks for walls in its way only on the ground near the line it looks along. A free
  drive's longest step is now 0.8 to 2.1 ms a minute on the HD 630; a race through traffic
  still reaches 30 to 42 ms (docs/DECISIONS.md, "The car step's cost").
- **The soak says where the time went:** each minute line, and the summary, give the longest
  step's parts (streaming, the player's car, traffic, cops, rivals and the rest) and its ticks.

## [0.178.0] - 2026-12-12

### Added

- **The whole game timed**: a soak now prints its load to the first frame and, at the end, every
  frame's times (mean, median, p99, 1% low, max). `bench/game.sh` times three legs with traffic
  and the zones streaming, at midday and dry: a free drive, a chase, and a race with a cop.
  On the HD 630 the free drive's median frame is 31.0 ms and its load 13.6 s, against Heat's
  114 ms and 88.8 s (docs/BASELINE.md, "The whole game timed").

## [0.177.0] - 2026-12-12

### Added

- **The crash check**: `view --drive --soak MINUTES [--seed N]` drives unattended without a
  window: a seeded pilot drives toward places on the roads, enters and drives the races it meets,
  backs off and is put back on a road when stuck, and jumps across the city every three minutes so
  the zones keep streaming; the clock, the weather, the traffic and any chase run as in a window
  (no sound). Each minute it prints the longest frame and car step and the memory held, and at the
  end the memory's trend; no frame for two minutes ends it as a hang (exit 3). `bench/soak.sh`
  runs it in three legs: a day with the clock and weather running, a night chase in a downpour,
  and a race in the rain.

## [0.176.0] - 2026-12-12

### Added

- **Weather, as Heat runs it**: in a window it starts dry, then rain comes and goes (a drizzle, rain
  or a downpour) on Heat's own rolls and waits, and the roads wet and dry with it: wet, they are
  darker and reflect the sky, with the sun's glare off them. Rain falls round the camera.
  `view --weather dry|drizzle|rain|downpour` holds one (shots and headless paths are dry without it).
- **Tyre smoke, sparks and spray**: a driven car's tyres smoke as they slide or spin on a dry road
  and throw spray on a wet one; its blows and scrapes along walls throw sparks. `--smoke` makes the
  rear tyres smoke, to look at it.

## [0.175.0] - 2026-12-11

### Added

- **A minimap and a full map**, drawn from Heat's road network: the minimap at the bottom left of
  a drive turns with the car and shows the roads within about 260 m, the races of this time of day
  (blue), the safehouses (green) and the chasing cops (red). M (or a gamepad's Y) opens the full map
  of Palm City, north up, with the drive held: the arrows, WASD, the left stick or the d-pad move its
  cursor, Enter (or A) sets a waypoint on the race, safehouse or road under it, Backspace (or X)
  clears it, and M, Esc, B or Start close it. The waypoint stays on the minimap, at its edge when
  far, with its distance above. `view --drive --map` opens a drive under the full map (for shots).

## [0.174.0] - 2026-12-11

### Added

- **A main menu and a pause menu**: run `nfsh` with nothing after it and the game starts (from
  `$NFSH_STORE`, or the folder nfsh is in), under a menu: Continue career (when one is saved), New
  career or Quit. A new career sets the old save aside as `career.txt.before-new` and drives the first
  starter car. While driving, Esc or a gamepad's Start pauses: Resume or Quit. Up and Down (or the
  d-pad) and Enter (or A) pick. The disc's start files and the setup screen's play open the menu too.

## [0.173.0] - 2026-12-11

### Added

- **The car picked in a safehouse is driven from its door**: leave the garage and the car you
  picked there takes the old one's place, with its own handling, looks and engine sound, and its
  exhaust setting. The car waits at the door with LOADING shown for the couple of seconds it takes
  to load; the game doesn't freeze. If it can't be loaded, the old car drives on and the log says why.

## [0.172.0] - 2026-12-11

### Added

- **Safehouses**: drive up to one of Heat's 13 safehouses in a free drive and its name shows; Enter
  (or A on a gamepad) goes in. The night's rep is banked, with its heat bonus, and the garage opens:
  pick or buy a car, switch between day and night (N or Y), then drive on from its door (Backspace
  or B). There is no going in while the cops are chasing you. A car picked there is driven from the
  next start, not yet from the door, and every safehouse is open from the beginning.

## [0.171.0] - 2026-12-11

### Added

- **What a car hits falls**: street lamps, trees, benches, fences and the like tip over when you,
  a rival or a cop runs into them, and a lamp's light goes out. They stand again once you have been
  far enough away for that part of the city to be dropped. They fall whole: Heat's broken pieces,
  the crash's sound and its sparks aren't there yet. Hedges stay up, as in Heat.

## [0.170.1] - 2026-12-11

### Fixed

- **Street lamps, trees, benches, fences and hedges no longer stop a car dead**: what breaks in
  Heat is driven through. Rivals no longer get stuck on them, so races are raced: in
  "INITIATION" no car is put back on its path any more, and its rivals finish within 7 seconds
  of each other. What is driven through doesn't fall yet.

## [0.170.0] - 2026-12-11

### Added

- **A race entered from a free drive shows its way**: its checkpoints, flags and barriers stand
  along the route from the moment you are on its grid, and are gone when the race is over. Before,
  they were only there with `--race`.

## [0.169.0] - 2026-12-11

### Added

- **Races are entered from a free drive**: at the start of one of Palm City's 78 open-world races,
  by day or by night as its own time is, its name shows; Enter (A on a gamepad) puts you on its
  grid against three rivals. The finish pays, and you drive on from there. Backspace (Select)
  leaves a race. Its checkpoints aren't drawn yet, only counted.

## [0.168.2] - 2026-12-11

### Fixed

- **Rivals no longer get lost in long races**: one that misses a checkpoint, off a bridge say, is
  put back on the road just before it instead of driving on and never finishing.

## [0.168.1] - 2026-12-11

### Fixed

- **Every race can be finished**: checkpoints come in the order the event's own path takes
  them. In two races out of three some came out of turn, and a few long sprints could not be
  finished at all.
- Circuits end their laps on the line by the grid, and rivals no longer turn back for the start
  at the end of a lap.

## [0.168.0] - 2026-12-11

### Changed

- **Drives and races load in about two thirds of the time**: working out the ground's layers
  takes 0.6 s instead of 7.1, so a drive is ready in 12 to 13 s instead of 20. It looks the
  same.

## [0.167.0] - 2026-12-11

### Changed

- **Races load as you drive**: a race in a window loads the zones round its grid, and the rest
  come and go with you, as in a free drive, so long sprints that ran out of memory can be raced.
- **Less memory while driving**: what zones leave behind goes back to the machine, and no more
  zones are held than the graphics memory has room for. In the densest city some far zones
  are drawn later for it.

## [0.166.0] - 2026-12-11

### Changed

- **The streets' cars take a third of the memory**: parked and traffic cars of one model are
  drawn from the same meshes, each in its own paint. With the car you drive they take 67.5
  MiB instead of 124 to 171, and are placed in about 0.5 s instead of 0.9 to 1.4.

## [0.165.0] - 2026-12-11

### Added

- **Parked cars on every street you reach**: in `view --drive` without a race, Heat's parked
  cars come and go as you drive, where the level parks them within 400 m, instead of only
  near the start. None appears in plain view closer than 300 m. One you shoved stays where
  it stopped until you are 450 m away. They take 97 MiB of memory.

## [0.164.0] - 2026-12-10

### Added

- **Palm City is drawn as you drive**: in `view --drive` without a race, the zones ahead
  appear with their buildings, roads, ground and lamps as you come near, and those behind
  are dropped, so a free drive goes on past the zones it started in. At most 12 zones are
  held at once. A bridge's deck far off may show only once its own zone is within 500 m.

## [0.163.0] - 2026-12-10

### Added

- **A free drive has ground all the way**: in `view --drive` without a race, the roads,
  ground and walls of the zones ahead are read while you drive and those behind dropped,
  so the car no longer leaves the world at the edge of what was loaded. Traffic comes
  along. The zones past the first ones are **not drawn yet**: that is the next step.

## [0.162.0] - 2026-12-10

### Added

- **Parked cars are shoved when hit**: by you, a chasing cop, a rival or a traffic car
  knocked off its lane. Each is thrown by its own weight and that of what hit it, slides to rest
  with its brakes on, stops at walls, shoves the parked cars it runs into and stays where
  it stops. Traffic waits behind one left on its lane.

### Changed

- Hitting a parked car no longer stops you like a wall, and cops and rivals no longer
  drive through them.

## [0.161.0] - 2026-12-10

### Added

- **Cops and rivals hit traffic as you do**: a chasing cop or a rival that runs into a
  traffic car shoves it off its lane and is slowed by its weight, instead of driving
  through it.
- Traffic keeps its distance to the cops and rivals on the road, and joins clear of them.

## [0.160.0] - 2026-12-10

### Added

- **Traffic is shoved when you hit it**: a traffic car you run into is thrown by its own
  weight and yours, slides to rest, stops at walls and shoves the cars it slides into. Then
  it drives back to a lane, backing up where it has to, or stands where it can't; the
  others drive on around what it doesn't block.

### Changed

- Hitting a traffic car no longer stops you like a wall: a light one gives way more than a
  van does.

## [0.159.0] - 2026-12-09

### Added

- **Traffic slows for bends**: each car brakes ahead of a bend or a slower road to a speed
  that suits it, and pulls away after it.
- **Traffic gives way at intersections**: cars on the faster road go first, then those from
  the right (from the left where Heat says so), and one turning left lets the oncoming ones
  by. Cars whose ways don't meet cross together, and one kept waiting gets its turn.

### Fixed

- A traffic car no longer joins the road right in front of a much faster one, which ran
  into it.

## [0.158.0] - 2026-12-09

### Added

- **Traffic all around you**: driving, up to 24 of Heat's traffic cars fill the roads near
  you, more on the roads Heat makes busier and fewer on the quiet ones. Those you leave
  behind come back on another road, out of your sight or too far off to notice.
- **Traffic keeps its distance**: each car follows the one ahead at its speed, round bends
  and through junctions, queues behind your car when you block its lane, and of two cars
  crossing one gives way.

## [0.157.0] - 2026-12-09

### Added

- **The first moving traffic**: driving, one of Heat's ten traffic cars starts on the lane
  nearest you and drives it on Heat's own roads, on the right, round the bends and through
  the junctions onto the roads beyond, its wheels turning and steering. It slows and stops
  behind your car, and is solid: you bounce off it, it holds its way. One car for now.
- **`--after SECONDS`** lets a drive run that long, no pedal held, before its `--shot`.

### Fixed

- **Parked cars stand on their wheels**: all four were drawn heaped inside the middle of the
  car, and tall ones (vans, pickups, trucks) stood too low.

## [0.156.1] - 2026-12-09

### Fixed

- **Palm City is no longer mirrored**: the whole world was drawn left for right, so signs
  read backwards and roads were laid out for driving on the left. Boards now read the
  right way, every turn goes the way it does in Heat, and the sky's photographed
  panorama runs the right way too. Steering, the mouse and the camera still turn the way
  you push them; a camera path or `--camera` looks the same way as before.
- **The cops name the right compass point** for where you are heading: north, east, south
  and west now match Heat's own freeway signs.

## [0.156.0] - 2026-12-09

### Added

- **Parked cars line the streets**: driving, Heat's parked cars stand where the level
  parks them (461 spots over five districts; the nearest 32 within 400 m of the start),
  each the traffic car its spot names or one of Heat's ten picked for it, painted from
  that car's own palette at its weights. They are solid: the car stops against them as
  against a wall (they don't move yet).

## [0.155.0] - 2026-12-09

### Added

- **The cops name your car**: at the start of a pursuit, dispatch asks what you are
  driving and the unit names its make, after your heading and place by day and on its
  own by night, as Heat's radio does, for the 96 cars Heat recorded a name for. A car
  it has no recording for (the GT-R, unlike its Nismo) keeps the other calls.

## [0.154.0] - 2026-12-09

### Added

- **The cops say where you are**: the pursuit's start by day, the cops finding you
  again and starting to search now name the way you are heading (north, east, south or
  west) and the district or landmark you are in, as Heat's radio does: "heading east
  in Downtown Palm City". When a busting runs out, the unit reports it and dispatch
  asks where you are, answered with your heading and place. The 18 districts and 15
  landmarks are the game's own outlines, read from your install.

## [0.153.0] - 2026-12-09

### Added

- **A burst tyre shakes the chase camera**: when one of the car's tyres bursts, the
  camera jolts for about a quarter of a second, as Heat's chase camera does: held a
  tenth of a second after the last burst, eased in and out over 0.05 s, its aim
  wandering by up to 0.2 m at 30 Hz. Every number is read from the game's own camera
  prefab.

## [0.152.0] - 2026-12-09

### Added

- **More of the pursuit on the cops' radio**: the cops now call in the busting as it
  starts and when the player gets away from it, each heat level up, a cop dropping
  more than 150 m behind while another has the player, and every other wreck as a cop
  taken out. A cop hit at 18 km/h or more says how: head on, on its side, rammed by
  the player or ramming the player; and a cop whose health runs low says so, once.
  These side calls keep 6 seconds apart.

### Fixed

- **Which way a blow is read**: a cop's blow was read with the contact turned the
  wrong way round, so a player rear-ending a cop counted as the cop ramming the player
  (and a head-on as a glancing blow). The damage each kind of blow does now matches
  the hit.

## [0.151.0] - 2026-12-09

### Added

- **The exhaust's tone and resonance heard**: all four exhaust settings now change the
  sound. Tone tunes peaks on the exhaust at a fundamental and its odd harmonics (from
  the car's own range, 115 to 500 Hz on the GT-R); resonance feeds the exhaust back
  through a short delay, so it rings between 100 and 400 Hz; timbre also brightens and
  lifts the exhaust noise. At stock the sound is unchanged.

## [0.150.0] - 2026-12-09

### Added

- **The exhaust customisation in the garage**: an owned car's exhaust now has Heat's
  four settings, overrun, timbre, tone and resonance, each in ten steps from stock,
  picked with Tab (X or square on a gamepad) and stepped with Left and Right. Each car
  keeps its own, saved in the career. When driven, the overrun sets how often the
  exhaust pops and backfires and the timbre blends in the sport exhaust noise; tone and
  resonance are kept for when nfsh plays them.

## [0.149.0] - 2026-12-08

### Added

- **The exhaust noise tiers**: the engine sound now reads the patch's exhaust noise
  tiers, the car's own exhaust noise or the shared sport and race noise recordings,
  crossfaded as the patch says. A stock car plays its own, as before; the shared ones are
  read only when a tier picks them, ready for the garage's exhaust customisation.

## [0.148.0] - 2026-12-08

### Added

- **The cops' radio through the pursuit**: the cops now call in the whole chase in
  Heat's own words: the pursuit starting, more units joining, a unit wrecked, the
  helicopter sent, arriving and leaving, losing the player and starting the search,
  finding them again, the bust over the loudhailer and calling it off after an escape.
  Each cop keeps its own voice.

### Fixed

- The cops' radio spoke some lines in German on an English install: every line is now
  the language's own.

## [0.147.0] - 2026-12-08

### Changed

- **Roadblocks by heat, as Heat wires them**: each roadblock spot now rises only from
  the heat its level wiring gives it: heat 5 for 154 of Palm City's 379 spots, heat 7
  for 81, heat 8 for 27, heat 9 for 117. Below heat 5 the cops set up no roadblocks;
  each heat from 5 on adds its own spots to those below.

## [0.146.0] - 2026-12-08

### Added

- **The cops' radio on roadblocks**: a roadblock set up, hit or avoided is called in on
  the cops' radio in Heat's own words: dispatch announcing it (a unit confirming, half
  the time), the unit reporting the hit (a smashable one by whether it slowed the car)
  or the miss. Each roadblock's patrol car is one of Heat's four voices, by night or
  day as the drive is, never the same line twice running; one sentence at a time.

## [0.145.0] - 2026-12-08

### Added

- **A burst tyre heard and seen**: a tyre burst by a spike strip plays Heat's deflate,
  one of its five recordings at random, never the same twice running, at a pitch
  drawn between 1 and 1.2, as its burst-and-reinflate patch says; the tyre whole again
  plays the reinflate, 3 dB down. The burst wheel sinks onto its rim, and the car
  leans onto that corner until it reinflates. `nfsh view --drive --burst` starts the
  car with its left tyres burst, to look at it.

## [0.144.0] - 2026-12-08

### Added

- **The police helicopter's rotor blurs**: its main rotor's blurred disc and its tail
  rotor's are drawn see-through, blended by their colour maps' alpha after everything
  opaque, and turn with their rotors; the tail's sits on the tail, where its blueprint
  places it. The slow-motion blades stay left out.

## [0.143.0] - 2026-12-08

### Added

- **The police helicopter's rotors turn**: while it flies, its main rotor turns at
  560° a second (its own timeline's rate) and its tail rotor five times as fast.
- **Composite mesh parts**: each vertex's part is read (`nfsh mesh` lists them), so a
  mesh's parts can be drawn apart.

### Fixed

- The helicopter's tail rotor is drawn on its tail, where its blueprint places it,
  not inside the cabin.

## [0.142.0] - 2026-12-08

### Added

- **The police helicopter's searchlight**: while it flies, its spot light (550,000 lm
  in a 40° cone, reaching 100 m, from its own data) follows the player's car, lighting
  it and the road around it by night.
- **Moving lights**: the renderer takes lights that move each frame (up to four),
  summed wherever they reach, beside the zone's lamps.

## [0.141.0] - 2026-12-08

### Added

- **The police helicopter is heard**: while it flies, its rotor chops, turbine, engine,
  tail rotor and downwash play from its own sound patch, louder nearer and fading with
  distance behind a closing low-pass, the chops pulsing; it fades in as it arrives and
  out once it is gone, and settles a little quieter after flying a while.
- **Stereo EA-XAS recordings are read** (mixed down to one channel), as the
  helicopter's engine, downwash and tweet are.

## [0.140.0] - 2026-12-08

### Added

- **The police helicopter**: when a pursuit reaches the escalation level that sends it
  (the last, the second half of heat 5, at 117,550 by Heat's tables), it flies in from
  180 m behind and keeps 25 m above and 30 m behind the player, turning to face its
  way, and climbs away once the pursuit is over. It is drawn with its own mesh, its
  rotor's blurs left out. Its sound and searchlight are later steps.

### Fixed

- **A race's shot shows the cops that joined during its countdown**: the cars moved
  while the countdown ran were drawn where they were first placed.
- **A driven shot keeps a camera given with `--camera`**, instead of the chase camera.

## [0.139.0] - 2026-12-08

### Changed

- **The engine's overrun is softer at speed**: the engine load takes the car's speed as
  Heat's engine patch adds it, half of (speed / 60 m/s)^4, so with the throttle shut the
  decelerating layers ease off from -1 toward -0.5 as the car nears 60 m/s (134 mph),
  and the accelerating ones come in under them.

## [0.138.0] - 2026-12-08

### Fixed

- **The progress page fits GitHub Pages again**: it shows only the newest release's
  gallery and fly-throughs, but the reused build folder kept every earlier release's
  copies (1.3 GB of videos), so the site reached 1.54 GB and its last publish failed.
  The build now drops them (135 MB built, about 1 MB more a release) and refuses to
  publish a page over 800 MB.

## [0.137.0] - 2026-12-08

### Changed

- **A car's paint has its flakes**: `paintnormalarray`'s first layer (format 0x12, now
  read) bends the flakes' reflection, at the paint's second texture coordinates times
  0.9, as `cs_pbr_carpaint_max`'s program reads it for the GT-R's type; its blue
  scales the clear coat. At driving distance they average out, so the car looks as
  it did.

## [0.136.0] - 2026-12-08

### Changed

- **Cars are lit by their own normals**: a car mesh's eight-byte tangent frame is now
  read, so curved panels shade smoothly instead of by their triangles, and **a car's
  tyres take their normal map** (`A_normal`), the tread and sidewall lettering, as
  `cs_pbr_tire_max`'s program reads it.

## [0.135.0] - 2026-12-08

### Changed

- **A car's paint has its type**: the item's `Material` (0.19 on the GT-R, 0 or
  0.125 on others) picks, as `cs_pbr_carpaint_max`'s program reads it, how metal the
  paint's flakes are; the paint is now its colour diffused, the flakes and a clear
  coat reflecting the sky (4% face on, all of it edge on). The GT-R's orange goes a
  little deeper, with a sky sheen on its roof, bonnet and boot lid.

## [0.134.0] - 2026-12-08

### Changed

- **A car's tyres are drawn as their program draws them**: `cs_pbr_tire_max`'s
  deferred program, read for behaviour, gives a clean tyre the base colour
  0.6 × (0.0103, 0.0103, 0.0110), no metal, and takes its smoothness (green) and
  reflectance (red, half of it, 4% at full) from the tyre's metal map: the
  material's `A_Smoothness` (a tyre's own, set by its mesh's shader override), else
  the shader's `shared_tire_01_m`. The GT-R's tyres are darker, with a soft sky sheen
  where they curve away; they were one grey (0.03).

## [0.133.0] - 2026-12-08

### Changed

- **A car's metal trim is metal**: the trim takes its swatch's metalness and
  smoothness from `swatches_m` (red and green), as `cs_pbr_opaque_max`'s programs
  read them, with 0.6 × the swatch's colour as its base colour. A metal diffuses no
  light and reflects the sky at its base colour; the rest diffuses it and reflects 4%.
  The GT-R's exhaust tips, the chrome strip under its grille and its badge reflect the
  sky, darker and bluish; they were flat white.

## [0.132.0] - 2026-12-08

### Changed

- **A car's windows are see-through**: drawn after everything opaque, blended over
  what is behind them as `cs_pbr_glass_max` draws clean glass. They let through
  (1 − F) × the vertex colour's green × the car's tint (F = (1 − n·v)⁵), and add the
  sky they reflect. The tint is the item's `WindowTint` (0.9 on most cars), else the
  car's `DefaultWindowTint`. The GT-R's seats and steering wheel show through its
  windscreen and rear window, behind the black band at the glass's edge; they were
  opaque, near black.

## [0.131.0] - 2026-12-08

### Changed

- **A car's paint has its trim**: where the paint program's selector (the vertex
  colour's red) is under 0.99, the body takes its trim swatch instead of the paint, as
  `cs_pbr_carpaint_max` reads it: the GT-R's sills, window surround and front intake
  are black, not orange.
- **Textures in Heat's format 0x14** (8-bit RGBA, sRGB) can be drawn: the trim swatches
  (they were grey).

## [0.130.0] - 2026-12-08

### Added

- **`nfsh install SOURCE DEST --order TRACE`**: from an install and a read trace of a
  load from it, writes each file with the frames the load read first, in the order it
  read them, so the load is one pass through each file. Installs made before still
  open; a smaller copy of an ordered install keeps its order.

### Changed

- **The disc puts what the load reads on its fastest tracks**: the files an ordered
  install's load reads go last on the disc, the one it reads most outermost.
- **`nfsh disc check` counts the file cache**: a read of bytes the trace already read
  costs nothing.
- **Playing from the disc passes its check**: on the devbox's complete install in the
  speedway load's order, the load takes 292 reads and 51 seeks, 54.9 s of reads on a 6x
  BD (was 2,291 reads, 1,186 seeks and 297 s), under the 60 s budget, and no frame
  waits on the disc. Setup's play-from-disc row says it is checked for an ordered
  install, and slow to load for one that isn't.

## [0.129.0] - 2026-12-08

### Changed

- **An install's load reads are sorted and merged**, as a store's are: what the view
  reads ahead (meshes, terrain, textures on their own thread) is read in the install
  files' order, neighbours up to 64 KiB apart in one read, a texture's tiers put back
  together from their files. An entry left out in part is still read as asked. On the
  devbox's complete install, the speedway path's load went from 14,373 reads to 2,291,
  from 10,208 seeks to 1,272 on a 6x BD (2,108 s of reads to 315 s, still over the
  check's 60 s), and from 12.6 s to 11.0 s to the first frame from the local drive.

## [0.128.0] - 2026-12-08

### Added

- **`nfsh disc check DIR TRACE [EXTRA…]`**: plays a recorded read trace against the
  disc's drive (a 6x BD for a BD-R: 10.3 MiB/s at the centre to 25.7 at the edge, 0.2 s
  a seek), each read where the disc plan puts its file. Reports the load's reads, seeks
  and seconds on the disc and the frames whose reads put them over 16.7 ms; fails when
  any does or the load's reads take over 60 s. On the devbox's complete install the
  speedway path passes its frames (nothing is read in play) and fails its load: 14,375
  reads, 10,208 seeks, 2,108 s on the disc.
- **The read trace's time and frames**: each `NFSH_READ_TRACE` line has its time in ms,
  and `# frame MS` marks each frame's start; `nfsh replay` reads both kinds of trace.

### Fixed

- A read trace of an install's base file, over 4 GiB, no longer fails to parse; a
  view's last frames' marks are written out at exit.
- Setup's play-from-disc row says the check fails it, instead of not yet checked.

## [0.127.0] - 2026-12-08

### Added

- **The disc's root**: `nfsh disc plan` and `nfsh disc image` add a `README.txt` and a
  start file for each system, `start-windows.cmd` and `start-linux.sh`. A start file
  opens `nfsh setup` on the disc, offering both ways to play (copy to the local drive,
  or play from the disc); once a copy is made it copies nfsh beside it and plays the
  copy from then on. On Linux, a disc mounted without execute rights runs nfsh from the
  cache. The plan notes when nfsh.exe or nfsh isn't among the EXTRA files.
- **Burning written down**: the read-me and `nfsh disc image`'s output give the owner's
  steps with their own drive (Windows' "Burn disc image", Linux's growisofs, and a check
  against the image).

## [0.126.0] - 2026-12-07

### Added

- **`nfsh setup SOURCE [DEST]`, the setup screen** of a complete install (the disc's), in
  the terminal: the languages, one Look (Original, Reduced, Minimum) or each tier in its
  advanced section, and every file the copy keeps with its exact size and the running
  total, which is the copy's size to the byte. It then copies the choice to DEST, or
  plays from SOURCE with nothing copied. Typed lines drive it, so a test plays it.
- The complete install's and the disc's sizes, measured, in `docs/SIZES.md`: 22.50 GiB,
  and a disc of 22.51 GiB on a BD-R 25 with 817 MiB to spare.

## [0.125.0] - 2026-12-07

### Added

- **`nfsh install` from an install**: a complete install (every language and tier,
  what `nfsh install STORE DEST` makes with no choice, and what the disc will hold) is a
  source too. The copy is the chosen whole files and a new placement, with no frame read
  or tiered again; a language the source doesn't hold is refused.

## [0.124.0] - 2026-12-07

### Added

- **`nfsh disc image DIR OUT`**: writes the disc as a UDF image, nfsh's own writer, the
  files in the plan's order and each in one run of sectors, then reads it back against
  the plan. Windows' own burner writes it to a blank disc; no other tool is needed.

### Changed

- `nfsh disc plan` counts UDF's real sectors (287 for the devbox's store) in place of the
  2 MiB allowance: the store still needs a BD-R 25, with 818 MiB left.

## [0.123.0] - 2026-12-07

### Added

- **`nfsh disc plan`**: what a store or an install takes on a recordable disc, file by
  file in the order they go on it (what is read at start and the languages near the
  centre, the city's data on the fast outer tracks), and the smallest disc that holds
  it, from a CD to a 100 GB Blu-ray. The first step towards the disc and its installer.

## [0.122.0] - 2026-12-07

### Changed

- **Fog and the colour grading paid once a pixel**: the scene is drawn into a light
  buffer first, then one pass over the screen fogs, tonemaps and grades each pixel,
  instead of every surface drawn doing it (overdraw included). The image is the same
  within a step of 8 bits, but for road lines and other decals, now blended before the
  tonemap as Frostbite blends them, which shows them a little lighter over dark asphalt.

## [0.121.0] - 2026-12-07

### Changed

- **Heat's baked local light**: the sky light now changes from place to place as
  Heat baked it, from its GI grid cells' own probes (19 m apart near the ground):
  dimmer in shade, and at night brighter round the lamps whose light the bake holds.
  Where no probe reaches (high in the air) the open-sky light stays.

## [0.120.0] - 2026-12-07

### Changed

- **Heat's baked sky light**: surfaces are lit by the sky as Heat baked it for each
  time of day (its GI grid's open-sky probe) instead of a flat sky colour. Shade turns
  away from the sun is darker by day and lit by the sun's light bounced off the
  ground; tealnight's sky light is a dim teal (0.3 lux from above). The two looks
  shown blend as the clock or Heat's day changes.

## [0.119.0] - 2026-12-07

### Added

- **Heat's own day**: `nfsh view --heat-day SEED` dresses the day as Heat does, read
  from its day and night logic: one of its three day looks (midday, low sun, overcast),
  picked at random and held for 120 minutes, each shown once before any repeats, a 30 s
  change between them. Night stays a mode (`--night`, or `N` in the window), as in Heat.
- **The overcast day** is drawn: its light, sky, grading and fog (thick: 400 m of
  height fog that follows the camera).

## [0.118.0] - 2026-12-07

### Changed

- **Rivals race harder**: they take bends and brake on their own tyres' grip instead of
  a cautious fixed 0.7 g, and Heat's medium racer pacing sets how hard they push by how
  far they are from you: all out behind, holding back well ahead. On
  `d7_circuitrace_01` a rival laps in about 1:25 (1:41 before).

## [0.117.0] - 2026-12-07

### Added

- **Spike strips**: a raised spike strip roadblock bursts each tyre that rolls over
  it, and the wheel rolls on its rim, with the grip Heat's material grid gives a rim on
  asphalt (0.2 along, 0.3 across) and its drag, until the tyre reinflates 15 s later.
- `nfsh ebx STORE GLOB TEXT` searches every matching ebx for a text.

## [0.116.0] - 2026-12-07

### Added

- **Night heat carried**: by night the heat a pursuit builds stays with the player. An
  escape no longer banks at once: its rep waits unbanked and the next pursuit starts at
  the heat reached (its level and cops from there). The night is banked, times Heat's
  heat multiplier (x1.5 at heat 1, x2, x3, x4, x5 at heat 5, read from the game's
  data), with `nfsh career STORE bank` (a safehouse) or when the clock passes into day;
  a bust loses it with the fine. `nfsh career` shows the night's heat and unbanked rep.
  By day an escape still banks at once.
- `nfsh ebx` prints boxed values (an interface field's default) as their values.

## [0.115.0] - 2026-12-07

### Added

- **Waves of cops**: a long pursuit keeps getting harder, as Heat's escalation tables
  say: every `TimeBetweenWaves` seconds at the heat reached (40 s at night heat 1, 50 by
  day, 30 from heat 3 or so), a wave of `NumberOfWaveCops` more cars (2 at heat 1, up to
  7 at the top) joins behind, the heat's own cars taken in turn. A wave refills the
  chase to the heat's cars and its own, so a wrecked cop comes back with it. Each wave
  is printed.

## [0.114.0] - 2026-12-07

### Added

- **Roadblocks**: in a night pursuit, Heat's roadblocks rise ahead on the spots its
  level places them, at the heat's chance (one in ten at heat 1 and 2, one in five from
  heat 3): spike strips and smashable ones, laid out as Heat's prefabs. Barriers,
  bollards and the truck stop the car; cones, sawhorses and spikes are knocked away.
  A roadblock hit or avoided is printed. `view --roadblock` raises every one ahead.

## [0.113.0] - 2026-12-07

### Added

- **The cops' lights flash**: a chasing police car's light bar, push bar and mirror
  lights glow red and blue in turn, every 0.15 s, as Heat's cop cars set them; dark
  while a cop isn't chasing. Two cops side by side flash opposite colours.

## [0.112.0] - 2026-12-07

### Fixed

- **Cars are drawn the right way round**: every car was drawn mirrored (a car mesh's +x
  is its left), so the cops' lettering read backwards and the steering wheel sat on the
  right. The wheels steer, and the body rolls and settles on its springs, as before.

## [0.111.0] - 2026-12-06

### Added

- **The cops' liveries**: the chasing police cars wear Heat's police liveries, the teal
  one by day and the black and white one by night, over the paint their livery sets.

### Fixed

- The Crown Vic and Charger cops have their hood, bumpers, fenders, doors, push bar and
  light bar: their items name only their wheels, so the rest now comes from their body
  slots' first meshes.

## [0.110.0] - 2026-12-06

### Added

- **The cops' sirens**: each police car chasing plays Heat's siren, one of its patch's
  four modes picked at random (wail, yelp, hyperlo), looped while it chases and wound
  down when it is wrecked; heard by distance as the patch's attenuation curve says,
  duller far off, a little louder the faster it moves past, Doppler-shifted, and 6 dB
  under the engine as their patches' loudness has it.
- Four-channel EA layer 3 recordings (two streams taking turns) decode, mixed to one.

## [0.109.0] - 2026-12-06

### Added

- **The engine's one-shots, as its sound patch says**: the ignition when the drive
  starts; at the rev limiter, the throttle click at each cut (the GT-R's at -20 dB);
  and the pops and backfires Heat's graph plays on the limiter and on a lift, by the
  car's chances and recordings for rpm, load and overrun level. A stock car has no
  pops: the patch scales every chance by the exhaust customisation, which is 0 until
  nfsh has one (the GT-R customised pops with each cut and about six times a second
  on a lift from 6,000 rpm).

## [0.108.0] - 2026-12-06

### Changed

- **The engine mixes as its sound patch says**: each of the car's engine and exhaust
  recordings plays at the gain Heat's patch gives it for the rpm and the engine load
  (the car's own trims and curves over the shared graph's), in place of every layer at
  the same weight. Off the throttle the overrun recordings take over, with a little of
  the exhaust left; the intake follows the throttle; near idle only the idle renders
  play, fading out over the first fifth of the rev range for the GT-R, and rising a
  tenth in pitch by twice the idle rpm.

## [0.107.0] - 2026-12-06

### Changed

- **The fog takes the sky's colour**: each time of day's fog is coloured by its sky
  gradient along the view ray (Heat's `FogGradientEnable`), exposed as the sky is, so
  at night the far hills and city fade into the teal of the sky's horizon instead of
  grey. A time without a gradient keeps the light in the air.
- The fog gradient costs 1.27 ms a frame on the speedway path (16.81 ms median, from
  15.57).

## [0.106.0] - 2026-12-06

### Changed

- **Heat's fog in place of nfsh's made-up haze**: each time of day's depth fog and
  height fog as its visual environment sets them, blended by the clock. Midday's
  thickens from 100 m to 8 km and lies low along the ground; the night's closes in by
  3.2 km, with a layer 150 m deep over the city that hides the far hills. Its colour is
  still the light in the air, not yet the sky's.
- The fog costs 0.86 ms a frame on the speedway path (15.54 ms median, from 14.68).

## [0.105.0] - 2026-12-05

### Added

- **Heat's colour grading**: each time of day is graded as its post effects set it, a
  33×33×33 LUT with its saturation and contrast: the night lifts its shadows towards
  teal and is a little less saturated and more contrasted, midday warms and softens
  its whites. Between two times, both are blended by the clock.

## [0.104.0] - 2026-12-05

### Added

- **Street lamps light Palm City at night.** Each lamp's light is read from Heat's
  data as its blueprint sets it (a 10 m street lamp: 13,000 lm reaching 40 m, beam
  down) and lights the road, walls and trees under it from dusk to dawn, with
  Frostbite's falloff; zone 494 has 126 lights. Shaped by their cones, not yet by their
  IES profiles.

### Fixed

- **The lamps and the rest a zone names only through its connections are drawn**:
  objects a zone's layer leaves out of its list, which the zone's own connections
  name, were never placed: Palm City's street lamps among them, 15,551 placements
  across the city.
- **A rival wedged among props is put back on its path**: after 10 s of racing
  without progress along its path, a rival is set back on it a few metres on, facing
  along it. With the newly placed props, one of d7_sprintrace_16's rivals backed into
  the same corner for good.

## [0.103.0] - 2026-12-05

### Added

- **A sprint is driven to its finish.** `view --drive --race` loads the zones along the
  race's route, read from Heat's own zone outlines (the streamer's grid), with the car's
  surfaces gathered along the road and the ground under those zones alone:
  `d7_sprintrace_16`, 8.3 km across Palm City, is raced to the line by the player and
  three rivals. Its start, on Palmera Beach's drawbridge, is solid now: drivable plots
  are driven on whatever their shader.
- In a window, the scene's vertices and indices are freed once uploaded (on the
  integrated GPU they were held twice).

## [0.102.0] - 2026-12-05

### Fixed

- **Rivals get round Palm City's corners.** What they stalled on was the roads' cat's
  eyes: Heat draws each stud as two crossed cards 0.65 m wide and 0.2 m tall, seen only
  as a headlight glint, and nfsh had made them solid. They are left out now, so cars
  drive over them: on `d7_circuitrace_01` the three rivals (and the player driven alike)
  lap in about 1:41 with no stall. The grey crosses they drew along lane lines are gone
  too.

## [0.101.0] - 2026-12-05

### Added

- **Races have rivals.** The player starts in the front slot of the race's spawn grid
  (Heat's `locatorgrid_*` prefab the route places on its grid; the last slot on a
  `_playerlastspot` grid), and rivals fill the slots behind, as many as Heat's starting
  grid size allows (`d7_circuitrace_01`: 8 racers, a staggered 2x2 grid, so 3 rivals).
  They drive the dealership's three cars nearest the player's car in price, are held
  on the countdown like the player, then follow the event's own path (Heat's event
  splines, read for 154 of 157 races) through the gates, slowing for its bends. They
  collide with the player and each other, and back off a wall they're stuck on.
- **Your place.** The HUD shows `POS 2/4` under the gates. A finish is placed behind the
  rivals already over the line and pays Heat's payout for that place; stderr says
  `race: finished 2nd of 4` and each rival's finish with its place.

### Known limits

- Rivals still stall a while against low walls and posts at some tight corners of the
  city's streets before they get round.

## [0.100.0] - 2026-12-05

### Added

- **Races start on Heat's countdown.** The car is held on the grid (pedals out, the
  steering free) for Heat's 4.5 s (`tweakable_eventcountdownlength`); `3`, `2` and `1`
  show big at the top centre a second each, as Heat's countdown screen times them,
  then `GO` for one. The clock stays at 0 and no gate counts until GO. A race's
  `--shot` is taken at the `3`, the car still on the grid.

## [0.99.0] - 2026-12-05

### Added

- **Circuits run their laps.** A race's lap count is read from Heat's gameplay info
  collection, by the id its event partition names (`d7_circuitrace_01`: 3 laps; 75
  circuits of 2 to 4, sprints 1). The last gate ends a lap and the clock stops when the
  last lap ends. The HUD shows `LAP 1/3  GATE 2/13` on a circuit, and stderr says
  `race: lap 1/3 at m:ss.cc` and each gate's lap.

## [0.98.0] - 2026-12-05

### Added

- **Cop takedowns.** Chasing cops have health, by Heat's health profiles (35 for the
  Crown Vic, 40 for the Charger and the Corvette), and the player's blows wear it down
  by Heat's police damage graph: by closing speed and by how the cars meet (rear-ended,
  T-boned, side slam, head-on), one blow per 0.7 s. A wrecked cop leaves the chase and
  scores Heat's takedown, 600 times the heat level to the power 2.2 in heat and 25 rep;
  the escalation sends another, repaired, 10 s later. The pursuit says
  `pursuit: <car> takes N (...), N left`, `pursuit: takedown N, heat +N, rep +N` and
  `pursuit: <car> wrecked, N cops chasing` on stderr.

## [0.97.0] - 2026-12-05

### Added

- **Ramming cops raises the heat.** Hitting a cop in a chase faster than 5 m/s adds
  Heat's collision heat, 120 times the heat level to the power 2.1 (120 at heat 1, 514
  at heat 2, 3,524 at heat 5), and 20 rep, banked with the escape's (lost on a bust).
  Each contact counts once: a cop held against the car scores one hit, not one a tick.
  The pursuit says `pursuit: cop hit, heat +N, rep +N` on stderr.

## [0.96.0] - 2026-12-05

### Added

- **The Charger and the Corvette cops.** From heat 2 the chase's Chargers drive as the
  Dodge Charger SRT8 (2013) and from heat 3 its Corvettes as the Corvette Grand Sport cop
  (2017), each with its own body, handling, wheels and parts, read once; the killswitch
  cops drive the Charger. A model that doesn't read leaves its cops on the Crown Vic,
  with a stderr line.

## [0.95.0] - 2026-12-05

### Added

- **More cops at higher heat.** A chase (`view --drive --cop`) sends the cops Heat's
  escalation tables name for its heat, by night or by day: two at the start, a third
  at 5,300 heat, up to six at heat 5. Each joins 30 m behind the player and says so on
  stderr (`pursuit: heat 2, cop_dodgecharger_night_vehicletag joins …`). The cops
  collide with each other as with the player; the pursuit runs on the nearest one.
  Every car is a Crown Vic until the Charger's and the Corvette's models read.

## [0.94.0] - 2026-12-05

### Added

- **Heat.** A chase (`view --drive --cop`) builds heat by Heat's own values: each
  second the cop has the player adds 20 heat times the heat level to the power 1.75,
  and the heat level climbs Heat's table (3,000, 7,600, 23,700, 86,300) to heat 5.
  `HEAT n` shows at the top left while chased, and the distance lines on stderr say
  the heat and its score.

### Changed

- **Escapes and busts by heat.** An escape banks 100 rep for each 30 s of the chase
  plus the heat score converted to rep, in place of the level's race rep; a bust fines
  the base fine ($10,000) times the heat level, as far as the bank goes, in place of
  the flat base fine.

## [0.93.0] - 2026-12-04

### Added

- **A garage.** `nfsh view STORE ZONE --garage` lists the career's cars over the zone:
  those owned (the one driven marked), then the dealership's, open ones cheapest first
  and locked ones tagged with the level they unlock at, the bank and rep at the top
  right. Up and Down (or a gamepad's d-pad) pick a row; Enter (or A) makes an owned car
  the one `--drive` takes next, or buys an offer, saved at once. With `--shot`, the
  list with its first row picked.

## [0.92.0] - 2026-12-04

### Added

- **The career on screen.** When a career is played (`view --drive` with a kept save,
  or a race or chase), its bank (`$123,456`) and rep with the level reached
  (`REP 4,200  LV 3`) show at the top right in Heat's HUD font.

## [0.91.0] - 2026-12-04

### Added

- **A race's clock on screen.** `view --drive --race RACE` shows the race clock
  (`m:ss.cc`) at the top centre and the gates driven through under it (`GATE 2/13`,
  `FINISHED` once the last is), in Heat's HUD font, in the window and in a headless shot.

## [0.90.0] - 2026-12-04

### Added

- **Text on screen, in Heat's own font.** nfsh reads Heat's HUD font (DIN Pro Cond
  Black, a TrueType file in a `RimeTtfAsset`'s res) and draws text over the frame: a
  font atlas, glyph layout and a drop shadow. `view --drive` shows the car's speed in mph
  at the bottom right, in the window and in a headless shot.

## [0.89.0] - 2026-12-04

### Added

- **A career starts with Heat's starter-car choice.** `nfsh career STORE start CAR`
  begins a new career owning one of Heat's three starter cars, read from its starter
  templates: the 1988 M3 E30 Evo 2, the 1965 Mustang or the 1996 180SX Type X. Refused
  when a career is kept or the car isn't a starter. A career made by a race or pursuit
  starts with the first (the M3), and a drive with no career kept drives that career's
  car rather than the GT-R.

## [0.88.0] - 2026-12-04

### Added

- **Any dealership car driven.** `nfsh view --drive --car CAR` drives any of the 115
  cars Heat's dealerships sell (`car_ford_mustang_1965`); by default the career's last
  driven car, else the GT-R. With a career kept, only its own cars, saying how to buy
  one. The car's own engine sound plays where it has one, else the GT-R's.
- **`nfsh career STORE [buy CAR | sell CAR]`**: the bank, rep, level and cars owned,
  and the cars unlocked at that level with their prices; buy pays from the bank if the
  car is unlocked and affordable, sell gives its sell price back, never the last car.
  The save keeps the car last driven.

### Fixed

- 41 dealership cars didn't read: gears whose efficiency Heat writes above 1 (36 cars,
  1.03 for the 370Z's first) were refused, and variants that keep their own mesh and
  config in their model's folder (the Porsche 991s in `car_porsche_carreras_2014`)
  were looked for in a folder of their own name. All 115 read now.

## [0.87.0] - 2026-12-04

### Added

- **A career.** `nfsh view --drive` with `--race` or `--cop` keeps a bank, rep and the
  cars owned in `~/.nfsh/career.txt` (or `$NFSH_SAVE`): a race finished pays its rep
  level's bank and rep from Heat's tables ($11,000 and 1,000 rep at level 1), an escape
  the level's rep, a bust Heat's base fine ($10,000); levels by Heat's rep table. A save
  that can't be read starts a new career and is kept as `.bad`.
- `frostbite::progression` reads the rep levels, payouts, place scales, base fine,
  opening bank and the dealership's 115 cars with their prices and unlock levels.

## [0.86.0] - 2026-12-04

### Added

- **Wind and scrapes.** `nfsh view --drive` plays Heat's wind past the car
  (`aerodynamics/veh_aero_intense`), silent below 10 mph and at full voice from 150 by
  the square, its pitch 0.9 to 1.1 from 10 to 200 mph, as Heat's `AerodynamicsPatch`
  says; and the metal scraping along a guardrail
  (`scrapes/impact_scrape_vehiclemetaltometal`) while the car slides along a wall, by
  how fast it slides.
- SPS streams in PCM with several channels are read, mixed down to one; a seekable
  wave's prefix may run to 4 KB (the scrapes' seek tables run past 256 bytes).

## [0.85.0] - 2026-12-04

### Added

- **Metal blows.** A blow in `nfsh view --drive` now plays Heat's metal impact over
  the low thump: against a wall the guardrail's
  (`propimpact_metal_solid_barrier_low_speed` below 6 m/s, `_high_speed` from it),
  against the cop's car the car-on-car impacts (`impacts_car/imp_car`, 16 of its 79
  variations), each kind with its own variations in turn and its own 120 ms gap.
- SPS streams in EA's layer 3 (codec 6, `frostbite::ealayer3`): EA's granules are put
  back into standard MPEG layer III frames and decoded with `symphonia-bundle-mp3`;
  the PCM the first two granules carry stands in for their decoded output.

## [0.84.0] - 2026-12-04

### Added

- **Tyre skids and blows.** `nfsh view --drive` plays Heat's dry-asphalt tyre loops
  beside the engine: the sideways slide (`wheel_asphalt_dry_lat1`) rising with the
  tyres' slip angles past their angle for peak grip, and the wheelspin (`_peel`) or,
  braking, the lock (`_lock`) with their spin ratios, each pitched up a little as it
  grows. A blow against a wall or the cop's car (or the cop's against a wall, softer
  with its distance) plays a one-shot as loud as the blow closed fast, from 1 to
  12 m/s. The blow is Heat's low thump (`impact_lfe`) for now: its metal impacts are
  in EA's layer 3 codec, not read yet.
- `nfsh ebx STORE 'audio/*skid*'`: the ebx names a `*` glob matches, one a line.
- SPS streams in 16-bit PCM, and seekable waves' chunks (a prefix before the stream).

## [0.83.0] - 2026-12-04

### Added

- **Day and night.** `nfsh view --time HH:MM` sets the clock and `--day-minutes N` runs
  it, one game day every N real minutes (headless paths too, on path time). The light
  and sky are blended between Heat's three Palm City times of day: tealnight at 02:00
  and 22:00, the low golden sun (`day_05_morning`, 800 lux, 20° up) at 06:30 and 19:30,
  midday at 13:00. The sun's strength is blended geometrically, its bearing the short
  way round, the exposure's range linearly; the two times' skies cross-fade, each
  exposed for its own time. Between two keys the title and the printed line say where
  the clock is (`17:00 midday to morning`). N jumps to 02:00 by day and 13:00 by night.
  `--night` still starts at tealnight; by default the clock stands at midday.

## [0.82.0] - 2026-12-04

### Added

- **The cop and the driven car collide.** With `--cop` the two cars' bodies meet as
  boxes: they are pushed apart and bounce off each other, the impulse the walls give
  but between two moving cars (an eighth of the speed between them comes back, the
  tuning's `VehicleVsVehicleBounceScalar`), turning each as the blow's place says.
- **A pursuit ends in a bust or an escape**, on Heat's own values
  (`gameplay/tweakables/chase_*`, `gameplay/cops/pursuitoutofrangetimelimit`,
  `copsearchduration`): held within 7 m of the cop below 9 m/s (kept up within 10 m
  below 13 m/s) for 5.2 s, the player is busted; more than 150 m away for 5 s, then
  30 s more while the cop searches, they have escaped. `pursuit: busted at 23.4 s` or
  `pursuit: escaped at 61.0 s` is printed and the cop pulls up.

## [0.81.0] - 2026-12-04

### Added

- **The first police car.** `nfsh view STORE ZONE --drive --cop` sets Heat's Ford Crown
  Victoria Police Interceptor 30 m behind the driven car, and it gives chase on the
  same physics: it steers toward the car and holds a speed that closes to 8 m behind
  it, slowing to come round where it is facing away. The pursuit's start and, every
  5 s, the distance are printed (`pursuit: 10 s, cop 9.2 m away`). No livery, sirens
  or lights yet; the cars don't collide with each other; Heat's own pursuit AI and
  heat levels aren't read yet.

### Changed

- A car's tuning is found through its `RaceVehicleConfig`, as the police cars' tuning
  partitions don't follow the player cars' names; a car whose item isn't
  `items/<car>/<car>` takes its folder's cop item.

## [0.80.0] - 2026-12-04

### Added

- **The first race.** `nfsh view STORE 544 --drive --race d7_circuitrace_01` puts the
  GT-R on the grid of one of Heat's night circuits by the docks, draws its 13
  checkpoints with Heat's own flags, and times the run: each gate driven through in
  turn and the finish are printed with the clock (`race: gate 3/13 at m:ss.cc`,
  then `race: d7_circuitrace_01 finished in m:ss.cc`). Any of the 157 races with a route
  can be named, each in the zone around its grid; without `--drive`, `--race` just
  draws the checkpoints. One lap, no rivals, no countdown or on-screen timer yet.

## [0.79.0] - 2026-12-04

### Added

- **The driven car sounds like its engine.** In `nfsh view --drive`, the GT-R plays its
  own engine recordings from the owner's install on the default sound output: the
  engine, exhaust and intake rise and fall in pitch with the rpm, cycle by cycle, the
  throttle blends the recordings made on and off the throttle, and at rest it idles.
  With no sound device, or with `--shot`, it drives in silence as before. No
  ignition, gear-change or tyre sounds yet.

## [0.78.0] - 2026-12-04

### Changed

- **The driven car rides on its suspension.** In `nfsh view --drive`, the GT-R's body
  sits on four springs, dampers and anti-roll bars as its tuning sets them: it dips
  its nose under braking, squats under power, leans out of a hard turn (about 3°),
  pitches over kerbs and bumps and settles back, and its wheels rise into the arches
  as the springs compress. Grip is unchanged: the tyres still carry fixed shares of
  the weight.

## [0.77.0] - 2026-12-04

### Changed

- **The driven car hits walls and rides up kerbs.** In `nfsh view --drive`, walls,
  barriers, fences' posts, buildings and tree trunks stop the GT-R: it is pushed back
  out, loses its speed into the wall with a small bounce, scrapes along it when it
  hits at an angle, and is turned by where the blow lands. Kerbs, pavements and other
  surfaces lower than a quarter of a metre are driven up onto. Beams and signs above
  the roof are passed under. No suspension yet.

## [0.76.0] - 2026-12-04

### Changed

- **The driven car grips and slides on four tyres.** In `nfsh view --drive`, the GT-R
  is a rigid body: each tyre pushes along and across itself as its tuning's grip
  curves allow, by how much it spins and how far it slips sideways, each taking from
  the other. It corners at up to about 1.7 g, slides when pushed past that and
  straightens out when released. The front tyres steer, the drive is split 40/60
  front to rear, and the brakes are anti-lock. The physics runs in fixed 1/120 s
  steps, so a drive comes out the same at any frame rate. No suspension or collision
  yet.

## [0.75.0] - 2026-12-04

### Changed

- **The driven car accelerates, shifts and brakes as its tuning says.** In
  `nfsh view --drive`, the GT-R's engine torque curve drives it through its six gears
  and final drive, an automatic gearbox shifting at the tuning's engine speeds; its
  brakes' torque stops it; both are held to the tyres' grip, against drag and, off the
  throttle, the engine's friction. It reaches 100 km/h in about 3 s and tops out near
  330 km/h, where drag holds it. Stopped, the brake held selects reverse, as before.
  The arcade constants are gone.

## [0.74.0] - 2026-12-04

### Added

- **A gamepad drives the car beside the keys.** In `nfsh view --drive`, the left stick
  steers and the right and left triggers are the throttle and brake, in proportion: a
  light pedal accelerates or brakes gently, half a stick turns the wheels half way.
  The pad last touched drives; keys and pad work together. Where the system has no
  gamepads, the keys drive as before.

## [0.73.0] - 2026-12-04

### Added

- **The driven car is drawn in its colours.** The GT-R takes its paint as sold (its
  item's `DefaultPaint`, a burnt orange), its badges, engine bay, interior, light
  housings, brake discs and licence plate their own textures, the chassis and the trim
  the maps their shaders bind (the trim from Heat's swatch atlas), calipers their
  bronze, grilles, rims and tyres their shaders' colours, the tail lights red, the side
  markers amber and the headlights clear. Read from the cars' own shader database,
  whose defaults the materials leave to it. Windows are drawn opaque and near black,
  metal trim lighter than in Heat (no metalness yet), and the paint covers the body's
  black trim too: those are next.

## [0.72.0] - 2026-12-04

### Added

- **The driven car has its parts and wheels.** The GT-R's stock parts, read from its
  item's sub-items and matched to its blueprint's customisation slots (bumpers,
  fenders, skirts, hood, boot, mirrors, spoiler, diffuser, exhausts, lights, rims,
  tyres, brake discs and calipers: 37 meshes), are placed on its body, and its four
  wheels at the centres its blueprint gives. The wheels turn as the car rolls (the
  distance over the tyre's radius, 0.34 m) and the front ones as it steers; the car
  stands on them, 0.15 m up. Tyres are sized to their rims. Still drawn grey: the car's
  materials are next.
- `nfsh view --drive --orbit DEG` swings the chase camera round the car (90: at its
  side), for shots of it.
- `nfsh ebx` takes a partition's GUID as well as its name.

### Fixed

- The car drove on a rotated road or ground placement as if it were turned the other
  way: the surface under it applied the placement's rotation transposed.

## [0.71.0] - 2026-12-04

### Added

- `nfsh view --drive`: a car to drive. The Nissan GT-R (2017)'s body, read from its
  ebx with the same mesh and material path as the zone's meshes, is set on the road
  where the camera starts (`--camera`), and W A S D (or the arrows) drive it:
  throttle, brake and reverse, steering about its rear axle with its wheelbase and
  steering lock, up to its top speed, from its tuning (mass 1740 kg, top speed
  230 km/h, wheelbase 2.78 m, 35°). It follows the roads and the ground under it,
  pitching and rolling with them, and the camera follows it. With `--shot`, the
  screenshot shows it from behind. Arcade kinematics: no physics, wheels, bumpers or
  car paint yet (the car is drawn grey).

## [0.70.0] - 2026-11-20

### Changed

- Manholes and the grass of planters and plots (`rd_dcl_base_parallax` and `…_noopacity`, 18
  materials near the speedway) stand out of their surface as in the game: the height
  in their normal map's blue moves their colour and normal map towards the eye, in
  16 to 32 steps as the game's programs take them, instead of lying flat.

## [0.69.0] - 2026-11-19

### Fixed

- Materials that name a shader preset (`SurfaceShaderPreset`) in place of a shader
  take its shader, textures and settings, their own going over them. They were drawn
  grey: the speedway's wood walls, and 43 materials on 1,044 placements across Palm
  City (barriers, fences, wall decals), now have their wood and plaster colours.

## [0.68.0] - 2026-11-19

### Fixed

- Far trees and bushes are drawn as trees: their last LOD (`veg_ss_vista_lodfade_ao_vertex`)
  was solid grey slabs, as nfsh read no colour from it. They now take their `_CA`
  colour, cut out by its alpha, and are lit by their `_NT` normal map as the game's
  programs light them: all three channels the normal, mirrored across the card when
  it is seen from behind.

## [0.67.0] - 2026-11-18

### Added

- The asphalt's shoulder normal: `Shoulder_NH`'s red and green now bend the road where
  it gives way to the ground, joined to the two layers' normal maps as the game's
  `rd_drv_blendwithterrain` programs join them (added before unpacking, then made unit
  length). The road's relief is a little softer as a result (as the game's), and its
  edge takes the shoulder's own slope.

## [0.66.0] - 2026-11-18

### Fixed

- Road decals cover as the game's programs make them: by the colour texture's alpha
  alone, or, when the material turns on `diffuseRGBAOpacity`, by its blue and alpha
  weighed by `alphaSelector` (default the blue) times `Opacity`. They no longer take
  the red or green, so the road lines are as wide as their stripes, not wider
  (on the speedway, 77 of 130 decals turn it on). Materials' `BoolParameters` are now
  read (`Material::bool`).

## [0.65.0] - 2026-11-18

### Added

- The road decals' programs are all read: the last two (433 and 442, one program
  sampling the engine's wetness and dirt texture at a fixed point or at the mesh's
  coordinates) paint the colour texture's red times `lineColor` like the other 27,
  darkened when wet and, in `…_lerp`, mixed toward `WaterColor` in puddles. Their
  coverage is the texture's blue and alpha weighed by `alphaSelector`, never its red
  or green; nfsh's renderer still weighs all four, so its road decals cover more than
  the game's (docs/FORMATS.md, "Road materials"). `shaderdb::Constant` gives each
  constant's default value. A store test checks all 29.

## [0.64.0] - 2026-11-18

### Added

- Layer 3's sand waves get a scale: they are sampled at 0.08 turned by a right angle,
  which the compiler writes as a `mad` by zero. A shader's coordinates are now read
  as their coefficients on the world position (through `mul`, `mad`, `add` and `dp2`,
  negated sources included), so a turn is told from a mirror; no other layer's scale
  changed. FORMATS also says how the waves are mixed with the footprints, and what the
  road sets (layers 8 and 9) draw: a warm grey from their diffuse's red overlaid on
  the global colour's luminance, never their purple (docs/FORMATS.md, "Shader
  programs"). The layers store test checks them.

## [0.63.0] - 2026-11-18

### Added

- What each channel of the terrain layers' textures goes into, read from all 282
  layer programs: an SMD map's red is the smoothness and its green scales the global
  colour (and in five layers gives target 1's value); no program reads its blue or
  alpha. A normal map's blue is a height that weights the layers or gives target 1's
  value, and a road set's diffuse green is its smoothness. Tracing an output now
  follows both arms of a program's branches, so each program's first layer counts
  (docs/FORMATS.md, "Shader programs"). A store test checks them.

## [0.62.0] - 2026-11-18

### Added

- What the textures the engine supplies to the terrain decals hold: the shader
  database's parameter blocks name their constants, and the transform a texture's
  coordinates go through tells it apart. The one fetched at 16 texels is the terrain's
  heightfield (9 decal programs build the ground's normal from it, as the layers do),
  the one sampled once its global colour (17 programs); the layer shaders are
  supplied the same two and their masks. Target 2's second value is the smoothness;
  target 1's stays unnamed (docs/FORMATS.md, "Terrain decals"). Store tests check
  them.

## [0.61.0] - 2026-11-18

### Fixed

- The ground no longer cracks where a tile meets one drawn coarser: the finer tile's
  vertices along their shared side are moved onto the coarser side's straight lines,
  and vertices in the same place agree. A store test checks the ground under zone 495
  has no crack.

## [0.60.0] - 2026-11-18

### Changed

- The ground's tiles are walked as their chunks come off the disk, each leaf drawn once
  its own chunk and its ancestors' have come, instead of after the last read: cold,
  waiting for the ground falls from 0.95 to 0.7 s and zone 494 loads in 21.1 s instead
  of 21.6 s; warm is the same, and the picture byte for byte the same
  (docs/BASELINE.md, "The ground walked as its chunks come").

## [0.59.0] - 2026-11-18

### Added

- How the terrain's tiles join where detail changes is read (docs/FORMATS.md,
  "Terrain", "Where detail changes"; `Heightfield::edge`, `terrain::edge_gap`): with
  each leaf at its finest (its finer chunk's heights when it has them), a tile's edge
  next to a larger tile lies on the larger edge's straight lines, within 2 units
  (1/16 m) on 252 of 278 edges and within 5 on all but 2, so a crack there is at most
  a few centimetres. A store test checks every edge.

## [0.58.0] - 2026-11-18

### Added

- How the terrain decals' programs use their textures is read (docs/FORMATS.md,
  "Terrain decals"; `Decals::coverage`, `dxbc::output_sources`): the decals write the
  terrain layer shaders' own targets, packed the same way (normal, colour as its
  square root, two values, premultiplied by the coverage), and each one's coverage is
  one channel of its own textures, scaled by the vertex's opacity on 36 of the 49
  shaders. The three tyre-track shaders pick red, green or blue of one shared mask. A
  store test checks every program.

## [0.57.0] - 2026-11-18

### Added

- The terrain decals' shaders' textures are read (docs/FORMATS.md, "Terrain decals";
  `Decals::textures`): all 49 shaders the decals name are in Palm City's shader
  database, binding 65 textures by slot (diffuse, normal, masks, a shared noise), each
  named by its ebx. A store test checks them.

## [0.56.0] - 2026-11-18

### Added

- The terrain's decals are read (docs/FORMATS.md, "Terrain decals"; `decals::Decals`):
  the res the terrain entity's `DecalsResource` names holds 2,678 meshes laid on the
  ground (tyre tracks, dirt roads, rivers, fields, road cracks and the like), each with
  its colour, scatter mask and displacement shaders, its bounds and its vertices (x and
  z, the ground's normal and a tangent, texture coordinates and opacity) and
  triangles. A store test checks that they lie on the ground: their heights span the
  ground's under them and their normals are the ground's.

## [0.55.0] - 2026-11-17

### Added

- The level's ground height grid is read (docs/FORMATS.md, "Terrain";
  `terrain::GroundHeights`): the `GroundHeightData` in `levels/mainlevel/default`
  holds the least height of the ground in each of 64 × 64 squares of 256 m, scaled to
  its `HeightSpan`. A store test checks it against the tiles' height bounds: all of
  the sea floor and 3,292 of 3,305 squares of land are within 0.1 m.

## [0.54.0] - 2026-11-17

### Added

- The surface table's last two bytes are read (docs/FORMATS.md, "Terrain";
  `terrain::property`): a packed material is a pair, the material and a modifier, the
  modifier another row of the level's material grid that holds race physics alone
  (`VstFairlySlow`, `VstSlow`, `VstFairlyFast` or `VstMedium` on the ground). A store
  test checks every entry's modifier row.

## [0.53.0] - 2026-11-17

### Added

- The terrain's surface map is named (docs/FORMATS.md, "Terrain"; `Surfaces::table`,
  `terrain::material`): its 16 values are the ground's physics materials, each entry a
  material of the level's material grid (race physics, tyre and debris sounds: dirt,
  grass, forest floor, sugarcane, asphalt...), and the trailing value its default. A
  store test checks the table against the `MaterialGridData` ebx.

## [0.52.0] - 2026-11-17

### Added

- The terrain's scattering is read (docs/FORMATS.md, "Scattering";
  `scatter::Scattering`): the 69 meshes Palm City's 31 terrain layers scatter over the
  ground (grass, bushes, flowers, rocks, twigs, lily pads), each with its mesh set,
  density per quality level, scale range, wind and dissolve settings, and four
  distances. A store test checks every type against the terrain's ebx and its mesh.
  nfsh does not draw them yet.

### Fixed

- docs/FORMATS.md: a terrain layer's index is its bit in the shader names (and its
  place in the scattering), not its place in the `TerrainData`'s `TerrainLayers`, as
  the scattering showed. Also what was found about the 35 × 35 grid after a
  heightfield's coarse heights (it follows the ground's curvature; not decoded).

## [0.51.0] - 2026-11-17

### Added

- The terrain readers read the streaming tree's last three blocks (docs/FORMATS.md,
  "Terrain"). Kind 3 is a surface map: 4-bit values every 2 m over the land, likely the
  ground's surface kinds, indexing a 16-entry table, in run-length coded rows
  (`terrain::Surfaces`). Kinds 2 and 4 are quadtrees with no data of their own
  (`terrain::Outline`); what they are for is not known. A store test checks all three
  and decodes every row of the surface map. nfsh does not use them yet.

## [0.50.0] - 2026-11-17

### Added

- The terrain readers read each layer record's cell pyramid (docs/FORMATS.md,
  "Terrain"): which of the square's 1 + 4 + 16 + 64 cells the layer touches
  (`LayerRecord::touches`), with a tile's pages readable one by one (`Pages::mask`).
  A store test checks it against every page. It also settles that a tile's pages
  come in their layers' ascending order, which nfsh already assumed. nfsh does not
  use the cells yet.

## [0.49.0] - 2026-11-17

### Added

- The terrain readers read each heightfield's coarse heights (docs/FORMATS.md, "After
  the heights"): five grids from 2 × 2 to 17 × 17 points over the tile, each closer to
  the heights than the last and leaning below them (`terrain::coarse_heights`). A store
  test checks them on every heightfield. What Heat uses them for is not known yet, and
  nfsh does not use them.

## [0.48.0] - 2026-11-17

### Added

- The terrain readers read two more of Palm City's terrain parts (docs/FORMATS.md,
  "Terrain"): each heightfield's height bounds, the least and greatest heights over the
  tile and its 4, 16 and 64 blocks (`terrain::height_bounds`), and a tile's finer
  chunk, its four quadrants' heights, pages and colour at twice its detail
  (`terrain::Finer`, `Tile::finer`, `Tree::finer_pages`). A store test checks them on
  every tile. nfsh does not draw the finer chunks yet.

## [0.47.0] - 2026-11-17

### Added

- `nfsh verify` checks every entry of an install against the SHA-1 its bundles list, a
  new "SHA-1 checked" column, and `nfsh import` refuses an install whose bytes don't
  match, so a damaged install is reported instead of copied into the store. Heat's SHA-1s
  are of the stored, still compressed bytes (a bundle's copy of a chunk's end lists the
  whole chunk's); a store's frames keep their own checksums.

## [0.46.0] - 2026-11-17

### Changed

- The load decodes the textures straight into a 128 MiB ring of cached GPU-visible memory
  that the GPU copies from, instead of into buffers of their own and then a staging copy:
  the warm load of zone 494 is about 0.3 s faster (3.56 s against 3.88 s), the cold one
  unchanged, the peak working set 106 MiB higher (docs/BASELINE.md). Devices without
  cached host-visible memory keep the old path.

## [0.45.0] - 2026-11-17

### Added

- `nfsh view` draws the zones around the one named: one ring by default, `--rings N` for
  more, `--rings 0` for the zone alone. The neighbours come from the game's own zone
  streamer lists (docs/FORMATS.md). One ring costs about 1.5 times the load and twice
  the memory (docs/BASELINE.md).

### Changed

- `nfsh level STORE X,Z` keeps the zones' extents in the store (`zone-extents.nfsh`): a
  repeat call takes about a second instead of reading all 205 zones again.

## [0.44.2] - 2026-11-16

### Fixed

- **Trees no longer draw their shadow casters.** 251 sections of the city's vegetation
  (material shader `shaders/shadowmeshalpha`) are geometry that only casts the tree's
  shadow; nfsh drew them as if they were seen, as extra leaf cards inside the canopy.
  They are now left out: not decoded, not drawn, not uploaded (at the speedway, 75
  draws and 55,508 triangles fewer).

## [0.44.1] - 2026-11-16

### Fixed

- **Meshes that store a normal without a tangent are lit by it** (vertex element 0x06,
  four halves; 1,646 sections of the city, mostly cables, then vegetation's trunks,
  cloth and leaves), where they took their triangles' normal. The cables look the same
  (they are flat ribbons); the rest are shaded smoothly.

## [0.44.0] - 2026-11-16

### Added

- **The sky.** `nfsh view` draws the time of day's sky behind everything, where the
  viewer used to clear to black: Heat's own photographed panorama of the upper half of
  the sky, over its gradient below the horizon, and the sun's disc, as bright as the
  data says (its textures times `LuminanceScale` are cd/m²) and exposed like the rest.
  Midday is a clear blue sky with cumulus near the horizon, tealnight a teal sky with
  stars. `--no-sky` leaves it out (black, its textures not loaded), the first of the
  rendering features' off switches. It costs nothing measurable in a load, and about
  4 MiB at the peak (`docs/BASELINE.md`, "The sky").
- **`nfsh ebx` names each import's partition**, where the store lists it.

## [0.43.0] - 2026-11-15

### Added

- **`nfsh view --path FILE --headless --frames DIR`** writes the path's frames to the
  folder DIR as PNGs, 30 a second of path time (`00000.png` onwards), for a video. The
  frame times printed at the end are the frames' own: each is written after it is timed.
- **The progress page is rehauled**: fly-through videos of the speedway by day and night
  and of the drive recorded from Heat, a gallery of eleven views, every release's picture
  of a history view in a strip, a grid of how much each view changed at each release,
  nfsh against Heat, load time and peak memory by release, and the sizes from Heat's
  install to nfsh's installs against the discs. `bench/media.sh` renders the videos and
  gallery; `bench/results.tsv` holds the measurements the page charts.

## [0.42.0] - 2026-11-15

### Changed

- **The store's index is decoded on every core.** Opening the store, at the start of
  every load, decodes its bundles on all the processor's threads and sorts its
  partitions on them too, instead of on one thread: alone, decoding went from 0.38 to
  0.51 s to 0.20 to 0.28 s. Zone 494 loads about 0.2 s faster warm (median 4.02 to
  3.83 s) and 0.3 s faster cold, with the same picture, byte for byte, and the same
  reads; the peak memory is about 6 MiB higher. `nfsh view` prints how long opening the
  store took.

## [0.41.0] - 2026-11-15

### Changed

- **The ground's tiles are read while its layers are worked out, and walked faster.**
  `nfsh view` reads the ground tiles under a zone as soon as the zone's extent is known,
  no longer waiting for the ground's detail layers, which only weight them. The walk
  that turns the tiles into the ground's mesh no longer allocates for each vertex. Zone
  494's read stage no longer waits for the ground when warm (0.2 s before) and waits
  0.3 s less when cold. The picture is the same, byte for byte, with the same reads
  and peak memory.

## [0.40.0] - 2026-11-15

### Changed

- **A zone's meshes are built on threads.** `nfsh view` decompresses and decodes each
  mesh's LODs on all but one of the processor's threads, while the main thread adds
  them to the scene in order. Building zone 494's meshes went from 1.1 s to 0.5 s warm,
  and its whole warm load from about 4.56 s to 4.10 s. Cold loads take as long as
  before (the disk is the limit), with the same reads. The picture is the same, byte for
  byte, and the load's peak memory is unchanged.

## [0.39.0] - 2026-11-15

### Changed

- **A zone's textures are uploaded in batches.** `nfsh view` copies them through one
  reused staging buffer in two halves, several textures to a submit, while the GPU copies
  the other half. It no longer makes a staging buffer and waits for the GPU for each
  texture. Uploading zone 494's 600 textures went from 1.2 to 1.3 s to 0.6 to 0.7 s warm.
  The texture stage saves only 0.1 to 0.2 s, because it now waits on decoding. Cold loads
  take as long as before. The load's peak memory is about 35 MiB lower, and the picture is
  the same, byte for byte.

## [0.38.0] - 2026-11-15

### Changed

- **A warm load decodes a zone's textures on threads.** `nfsh view` decodes each batch
  of textures read ahead on all but one of the processor's threads while the last one
  uploads them. Zone 494's texture stage went from 4.3 to 4.5 s to 2.2 to 2.3 s warm,
  and its whole warm load from about 7.1 s to 4.9 s; cold loads take as long as before
  (the disk is the limit). The picture is the same, byte for byte; the load's peak memory
  grows by about 60 MiB.
- `nfsh view` prints the texture stage's parts: finding the textures, waiting for their
  chunks, decoding, uploading.

## [0.37.0] - 2026-11-14

### Changed

- **A cold load walks a zone's blueprints from memory, and works out the ground on
  threads.** `nfsh view` reads every partition the walk of the zone and of the roads near
  it may need first, in rounds, each in the packs' order; the ground's shader programs
  and tiles are sorted the same way; and the ground's layers and tiles are worked out on
  threads while the zone is read and its meshes built. Zone 494's read stage went from
  7,549 reads to 1,280, and from 12.2 to 14.0 s to 8.0 to 8.2 s replayed on a cold disk;
  in the viewer, loads alternating with 0.36.0's on a busy PC took 8.1 to 9.7 s against
  14.6 to 19.5 s. The picture is the same, byte for byte.
- `nfsh view` prints the read stage's parts and how long each took.

## [0.36.0] - 2026-11-13

### Changed

- **A cold load reads a zone's textures in the packs' order, while it uploads them.**
  `nfsh view` finds every texture first, uploads them in the order they lie in the packs,
  and reads them on a second thread 64 MiB at a time: zone 494's textures went from 1,800
  reads and 19 to 21 s on a cold cache to 570 reads and 11 s, and its whole cold load
  from 35 to 39 s to about 28.5 s. The picture is the same, byte for byte; warm loads take
  as long as before, and the load's peak memory grows by about 60 MiB.

## [0.35.0] - 2026-11-13

### Changed

- **A cold load reads a zone's meshes in the packs' order.** `nfsh view` reads them in
  three rounds (their partitions, then mesh sets and lod groups, then every LOD's
  chunk), merging neighbours into one read: zone 494's meshes went from 3,169 reads and
  13.4 s to 829 reads and 5.0 s on a cold cache, and its read stage from about 21 s to
  14 s. Warm loads take as long as before, about 8 s.

### Added

- `nfsh replay STORE TRACE [--gap BYTES]` reads again what a read trace holds, past
  Windows' file cache, and times it: a cold disk's cost, as often as wanted. nfsh writes
  the trace (a `FILE OFFSET SIZE` line for each store read) to the file
  `NFSH_READ_TRACE` names.
- Why cold loads were slow (docs/BASELINE.md, "Seeks, not reads"): D: is a hard disk,
  about 9 ms a random read, and the readers hopped between packs.
- Three headless runs on an idle PC: 6.3 to 6.6 ms by the median on garage-drive.path;
  0.32.0's 17.0 ms was the PC that day.

## [0.34.0] - 2026-11-13

### Added

- `nfsh view` says how much it read from the store, and in how many reads, for the
  zone's meshes and ground and for its textures.
- nfsh's window run on `bench/paths/garage-drive.path` (docs/BASELINE.md, "The same
  path"): 6.76 ms median a frame and 16.2 ms 1% low, against Heat's 114.0 ms at Low.
- Where zone 494's load goes: about 12 s warm, near zone 495's; its ~42 s are a cold
  file cache, most of it 9,889 small reads for 37 MiB of meshes and ground.

## [0.33.0] - 2026-11-12

### Added

- `nfsh level STORE X,Z` lists the streaming zones whose placements span the point
  (x and z in metres, as a camera path's), smallest first, or the nearest five when
  none does.
- nfsh's numbers on the original's recorded drive, `bench/paths/garage-drive.path`, in
  zone 494 (docs/BASELINE.md, "The same path"): 17.0 ms median a frame headless on the
  HD 630, against Heat's 114.0 ms at Low; load about 50 s.

## [0.32.0] - 2026-11-12

### Added

- `nfsh camera scan|changed|same|show|record`: reads the running original game's camera
  from its memory (read only, Windows) and records it as a camera path, for the baseline.
- The original's half of the baseline (docs/BASELINE.md): Heat's frame times at Low,
  1280x720 (median 96-114 ms on the HD 630), its load from Play Solo to the garage
  (88.8 s), and a recorded drive, `bench/paths/garage-drive.path`.

### Fixed

- The camera reader looks down the game's camera matrix's -z, as Heat stores it, and a
  recording skips a read that jumps over 100 m (a copy cleared for one poll) and starts
  just before the first move.
- Making or destroying a GPU device is done one thread at a time: the Vulkan loader on
  Linux crashed when several did it at once (the draw tests, about one run in eight
  under load).

## [0.31.0] - 2026-11-11

### Added

- `nfsh view --path FILE` flies a recorded camera path (`T X Y Z YAW PITCH` a line)
  instead of the keys, closes at its end, and prints the time to the first frame and the
  frame times along it: mean, median, p99, 1% low and max. `--headless` draws the path
  without a window, a frame every 1/60 s of path time.
- `bench/baseline.sh` measures nfsh on `bench/paths/speedway.path` (zone 495, 40 s),
  headless or in a window, and `docs/BASELINE.md` has the first numbers: 11.6 ms a frame
  on average, 20.6 ms 1% low, on the owner's HD 630. The original Heat is not measured yet.

## [0.30.0] - 2026-11-11

### Changed

- The import stores BC1, BC2, BC3 and BC5 textures with each block's fields gathered (end
  points together, indices together), which zstd compresses better; reading puts the
  blocks back, byte for byte. Still a frame per tier. The store's index is version 5,
  which older releases refuse; 0.30.0 still reads a version 4 store. Needs a re-import.

## [0.29.0] - 2026-11-10

### Changed

- The import puts each of a cinematic's 8 dialogue chunks in its language's part: the
  language whose `Win32/loc` table lists it (English, in the owner's install), or the new
  part `others`, the languages the install has no table for. An English install now leaves
  out the other 7 languages' cinematic lines; an install of any language without a table
  keeps `others` too. Needs a re-import.

## [0.28.0] - 2026-11-10

### Added

- `nfsh install` can cut cutscene video (`--cut video`), voices (`voices`: the spoken
  lines and the cinematics' audio) and music (`music`), each into its own files, and
  `--bare-minimum` cuts all three as well. A chunk is cut only when nothing else uses it.
  The store is unchanged: no re-import.
- Measured: base plus English at the bare minimum is 4.97 GiB, down from 8.49; with every
  tier it is still 20.46 GiB (`docs/SIZES.md`, "Installs").

## [0.27.0] - 2026-11-09

### Added

- `nfsh install STORE DEST` copies the store into an install with only what the player
  keeps: the base, the languages chosen (`--languages en,de`), and every tier but the ones
  cut (`--cut mip0,lod0`, or `--bare-minimum` for the top three texture mips and the meshes'
  LOD 0 and 1). It writes one file per part and tier, so a tier can be added or removed
  later as whole files.
- Every command reads an install as it reads a store. A texture missing its top mips is
  drawn from the mips it has, and a mesh missing its first LODs from the first it has; a
  texture keeps its smallest mip and a mesh its last LOD.
- `nfsh verify` checks an install, listing the entries it leaves out apart from failures.
- Measured: base plus English is 20.46 GiB with every tier and 8.49 GiB at the bare
  minimum, which draws the speedway with 1.2 million triangles instead of 6.4 and 11.7 MiB
  of textures instead of 694 (`docs/SIZES.md`, "Installs").

## [0.26.0] - 2026-11-07

### Changed

- `nfsh import` writes a smaller store: 23.08 GiB instead of 28.07, which fits a 25 GB
  Blu-ray with every language kept and nothing lost. Identical content is stored once, a
  bundle's copy of a chunk's end is read from the whole chunk, and the chunks nothing names
  are left out. Every entry is still checked byte for byte against the install.
- Each texture's chunk is stored as a frame per tier (top mip, second, third, the rest) and
  each frame in the index is tagged with its part (the base or a language) and its tier, so
  a later install can choose what to copy. The import reports the size of each part and tier.
- The store's index is version 4. Releases before 0.26.0 can't read a store made by this
  one; this one still reads older stores. Re-import to get the smaller store.
- `nfsh verify` on a store also checks that the base plus each language finds everything it
  refers to.
- `nfsh sizes-trial` measures a frame per tier, with the tiers' sizes by texture size.

## [0.25.0] - 2026-11-06

### Added

- `nfsh sizes STORE` reports what a store's bytes are: by kind, textures by format and
  size, meshes by LOD, identical bytes, chunks nothing names, and what streaming Palm
  City takes. It reads every entry, about 16 minutes on the owner's PC.
- `nfsh sizes-trial STORE` recompresses a sample of the textures and meshes with their
  fields gathered and compares the sizes, writing nothing.
- `docs/SIZES.md`: the results. The game can fit a 25 GB Blu-ray without losing
  quality; none of those savings are built yet.

## [0.24.1] - 2026-11-06

### Fixed

- `nfsh view` draws near roads at their true brightness, so they no longer turn
  abruptly lighter about 75 m away, where the far roads' baked colour takes over.
  The road's greys were being decoded as sRGB, which the game doesn't do, and made
  them 4 to 5 times too dark. Cracks and road markings follow the same fix.

## [0.24.0] - 2026-11-03

### Changed

- `nfsh view` draws each placed mesh at the level of detail the game's data gives
  for its distance (its lod group's switch distances, times the mesh's own scale),
  and leaves out meshes too small on screen to matter, by the same data. Far roads
  take their baked colour, as the game draws them. On an Intel HD 630 at 1280x720
  the speedway's views take 6.9 to 12.3 ms of GPU time instead of 7.4 to 20.2 (the
  asphalt view 39% less); near meshes look as before, far ones are their simpler
  versions.

## [0.23.0] - 2026-11-03

### Changed

- `nfsh view` draws only what the camera can see: each frame it leaves out the
  placed meshes, and the 128 m blocks of ground, that lie wholly outside the view.
  The picture is unchanged (the history views are identical to the pixel), and on
  an Intel HD 630 at 1280x720 a frame of the speedway takes 7.8 to 19.8 ms of GPU
  time instead of about 31, by view: 1.6 to 4 times faster.

## [0.22.1] - 2026-11-03

### Fixed

- `nfsh view`'s title no longer shows an absurd GPU time (once read as 10¹⁴ ms) when
  the GPU's timestamp counter wraps between a frame's start and end: the counter is
  read only as wide as the GPU says it is, and a reading longer than a frame can last
  is left out of the mean.

## [0.22.0] - 2026-11-02

### Added

- `nfsh view` lays each ground layer's far detail over it, as the game does: a large
  map (repeating every 50 m to 1 km, by layer) overlaid on the layer's colour and on
  its normal map, at the scale and strength the game's own shaders use for that
  layer. It adds faint large-scale light and dark patches and undulation; on the
  speedway's gentle layers about 12% of the ground's pixels change slightly.

## [0.21.2] - 2026-11-02

### Fixed

- Where a road gives way to the ground at its edges, `nfsh view` lights that ground by
  the ground's own slope, as the ground beside it is lit, instead of the road's. On
  the flat speedway the change is slight; it shows where a road meets a bank.

## [0.21.1] - 2026-11-02

### Fixed

- `nfsh view`'s night is night: the sky's light now dims with the moon as it does
  with the sun, instead of staying as bright as at midday, so the night view is about
  a third darker overall and what faces away from the moon goes dark. Midday is
  unchanged.

### Not yet

- Street lights, the night's own sky and colour grading, and the precomputed light
  (Enlighten) the game adds at night.

## [0.21.0] - 2026-11-02

### Changed

- `nfsh view` lights the ground by normals taken from its heights: hills and banks
  shade smoothly instead of in facets 2 m across, with no seam where one terrain tile
  meets the next, and the layers' normal maps bend those normals.

## [0.20.0] - 2026-11-02

### Changed

- `nfsh view` draws the ground's normal maps: each of its layers' grass, gravel,
  sand and forest floor has its own fine relief, which catches the sun as in the
  game, blended between layers as their colours are, and carried on under the road's
  edges where the asphalt gives way to the ground.

### Not yet

- The far detail normals most of the ground's layers also sample (a large rock's and
  a "mid distance details" map), and the road sets' layers.

## [0.19.0] - 2026-11-01

### Changed

- `nfsh view` draws the normal maps on the meshes and the roads: the fine relief the
  art paints in (seams and bolts on metal, grain on wood, the joints in concrete, the
  cracks and grit of the asphalt) now catches the sun and the sky as in the game,
  where those surfaces were flat before.

### Not yet

- The ground's layers have normal maps too; they come next. The ground is still lit
  by its triangles, a vertex every 2 m.

## [0.18.0] - 2026-11-01

### Changed

- `nfsh view` lights the meshes by their own normals, read from the game's meshes,
  instead of each triangle's: barrels, tyres, poles, tanks and every other curved
  shape are now smooth, as in the game, rather than faceted, and edges the art
  rounded off catch the light as it meant them to.

### Not yet

- The normal maps (the fine bumps and grooves in the asphalt, the ground and the
  meshes) come next. The ground is still lit by its triangles, a vertex every 2 m.

## [0.17.0] - 2026-11-01

### Changed

- `nfsh view` blends the roads into the ground at their edges, as the game does: the
  asphalt now ends in a ragged, crumbling edge where the grass and dirt take over,
  instead of a straight line, and the ground shows through in the low spots of
  worn asphalt. The ground seen there is the same grass and earth, with the same
  detail, as just beside the road.

### Not yet

- The asphalt's wet look and its normal maps are not drawn yet. Roads drawn with the
  game's wet-road shader keep their straight edge: that shader has no such blend.

## [0.16.0] - 2026-11-01

### Changed

- `nfsh view` draws the roads' asphalt as the game layers it, instead of one flat
  grey: worn and damaged patches where each road's own mask says, cracks and lighter
  repairs from its detail colours, and the tyre-polished wheel paths. The speedway's
  older inner track and its new lanes now look different.

### Not yet

- The asphalt's blend into the grass at a road's edges, its wet look and its normal
  maps are not drawn yet.

## [0.15.0] - 2026-11-01

### Changed

- `nfsh view` draws the ground sharp up close: each terrain layer's own texture
  (dry grass, earth, gravel, sand) is laid over the ground's colours as detail,
  weighted by the layer's masks and repeated at the scale the game's own terrain
  shaders use (field grass every 10 m, mega grass every 5 m). From afar the colours
  stay the same as before.

### Not yet

- The roads' terrain layers (their own maps hold something other than plain colour),
  the layers' normal maps, and the ground's scattered grass and bushes are not drawn
  yet; at most eight layers get detail in one view.

## [0.14.0] - 2026-11-01

### Changed

- `nfsh view` draws the ground in its own colours instead of plain grey: the dry
  grass and earth around the speedway, its worn infield, sand and the sea's edge, from
  the colour each terrain tile carries (one texel every 2 m on the finest tiles).

### Not yet

- Up close the ground is soft: the sharp detail of its layers (grass, gravel, sand
  textures blended by their masks) and the ground's scattered grass and bushes are not
  drawn yet.

## [0.13.0] - 2026-11-01

### Changed

- `nfsh view` draws the roads in their own colours: the asphalt is dark, from its
  road layer and tint, and road lines, arrows, cracks and tyre marks are laid over it
  as decals, white or yellow as each line says, instead of pale grey roads with pink
  marks.

### Not yet

- The asphalt shows one layer: the damaged layer, dirt, puddles and the mask that
  places them over each road, and the road normal maps, are not drawn yet.

## [0.12.0] - 2026-11-01

### Added

- `nfsh view` draws the ground under the zone and 150 m around it: Palm City's
  terrain heights, so the infield, the hills and the ground between the roads are no
  longer black. It is drawn in plain grey for now, a vertex every 2 m.

### Not yet

- The terrain's colours (its layers and their masks), and where tiles of different
  detail meet, small cracks can show.

## [0.11.0] - 2026-11-01

### Added

- `nfsh view` draws the roads under and around the zone: the speedway's track, the
  streets, car parks and bridges come from Palm City's drivable-surface zones (zone
  495 gains 341 pieces). Their asphalt is drawn paler than in the game for now.

### Not yet

- The terrain (the grass and earth between the roads) is still black: its format is
  partly worked out (docs/FORMATS.md, "Terrain").

## [0.10.0] - 2026-10-31

### Added

- `nfsh view` draws the zone textured: each mesh section with its material's colour
  texture, uploaded block-compressed as stored. Trees and bushes are cut out where
  their texture is clear. A texture that can't be read or sampled is drawn grey and
  listed when the viewer starts, never a crash.
- Lit by Palm City's own time of day: the sun's direction, colour and strength, the
  sky's colours and the camera's exposure come from the game's midday and night
  lighting. N switches between midday and tealnight; `--night` starts at tealnight.
- `--camera X,Y,Z,YAW,PITCH` starts the window, or takes the screenshot, from a given
  point rather than above the zone.

## [0.9.0] - 2026-10-31

### Added

- `nfsh view STORE ZONE` opens a window on one streaming zone of Palm City (a number
  such as 495, as `nfsh level` takes it) and flies through it: mouse to look, W A S D
  to move, Space and C up and down, Shift to go faster, Esc to quit. The title shows
  the frame rate, the frame time and the GPU's time per frame. `--vsync` waits for the
  display; without it frames come as fast as the GPU draws them.
- `nfsh view STORE ZONE --shot PNG` draws one frame of the whole zone without a window
  and writes it as a PNG.
- The renderer behind it (`nfsh-render`, Vulkan 1.3): every mesh the zone places is
  drawn from its first LOD, untextured and lit by a fixed sun, with one instanced draw
  per mesh. A mesh that cannot be read is listed and left out, never a crash.

## [0.8.0] - 2026-10-31

### Added

- `nfsh texture STORE NAME` prints a texture (a `TextureAsset`, as a mesh's materials
  name them): its kind, size, format, texture group and each mip's size.
  `nfsh texture STORE NAME DDS` also writes it, every mip and layer, to the file DDS
  as a .dds, which opens in common image viewers and tools.
- The texture reader behind it (`frostbite::texture`) reads a texture's header and
  its pixels from the store, block-compressed as stored (BC1, BC3, BC4, BC5, BC6H,
  BC7), and lists the textures each of a mesh's materials names (diffuse, normal and
  so on). It checks every header and mip size and never panics on damaged data. A
  test reads every texture Palm City's placed meshes use: 8,015 textures, 4.7 GiB of
  pixels, all their mips.

## [0.7.0] - 2026-10-31

### Added

- `nfsh mesh STORE NAME` prints a mesh (a `RigidMeshAsset` or `CompositeMeshAsset`,
  as `nfsh level` lists them): its LODs, each LOD's sections with their materials,
  triangle and vertex counts, vertex layout and bounds, and decodes the first LOD.
  `nfsh mesh STORE NAME OBJ` also writes that LOD to the file OBJ as a Wavefront
  .obj, which opens in any 3D viewer.
- The mesh reader behind it (`frostbite::mesh`) reads a mesh's geometry from the
  store: positions, the first texture coordinates and triangles, for every LOD. It
  checks every pointer, stream and index and never panics on damaged data. A test
  reads every mesh Palm City places: 5,475 meshes, 14,112 LODs, 48.8 million
  triangles. Breakable props (composite meshes) are read whole, as they stand before
  anything breaks them.

## [0.6.0] - 2026-10-31

### Added

- `nfsh level STORE` prints Palm City's level graph: the 2,034 bundles the level loads,
  found by following its sub-level links, and its 232 streaming zones.
- `nfsh level STORE ZONE` (a zone number such as `495`) prints what that zone places:
  every mesh with its position and axes in world space, following mesh groups,
  layers, prefabs and blueprints across partitions, plus a count of the objects not
  drawn yet (lights, volumes, effects). Across the whole city that is 259,999 placed
  meshes, with every reference resolved.
- `nfsh reindex STORE` adds every ebx's partition GUID to a store's index, so a
  reference into another partition is found at once. Stores made by 0.4.0 and 0.5.0
  still open; run it on them once (about 90 seconds). New imports do it themselves.

## [0.5.0] - 2026-10-31

### Added

- `nfsh ebx STORE NAME` prints one ebx partition from a store as text: its imports,
  then every instance with its fields, structs, arrays, enums by member name, and
  references to other instances or imports. It reads the store only, so it works on
  any system.
- The ebx reader behind it (`frostbite::ebx`) checks a partition's whole layout before
  anything is read and never panics on damaged data. A test reads every value of all
  725,119 ebx partitions in the owner's store.

## [0.4.0] - 2026-10-31

### Changed

- `nfsh import` now recompresses: every entry is decompressed with the install's
  Oodle library and stored as one zstd frame (level 19; ebx with a dictionary trained
  during the import), on every core. The owner's install comes out at 28.07 GiB, down
  from 29.49 GiB with the Oodle blocks kept, in about two hours. The self-check now
  decompresses both sides and compares every entry. The import runs on Windows only,
  since it needs Oodle, and prints its progress pack by pack. Stores written by 0.3.0
  (version 1) are refused; import again.

### Added

- `nfsh verify STORE` checks an nfsh store the way it checks an install, on any system
  and without the game's files.

## [0.3.0] - 2026-10-31

### Added

- `nfsh import [INSTALL] STORE`: copies every entry the patched install still uses into
  nfsh's own store in the folder STORE (an index and packs of about 1 GiB, format in
  `docs/FORMATS.md`), leaving behind the data the patch replaced. Entries keep their
  blocks as is. The import then reopens the store and checks it against the install,
  entry by entry, and prints its size. It runs on Linux and Windows (no decompression
  needed), and refuses a folder that holds anything but an earlier store.

## [0.2.0] - 2026-10-31

### Added

- `nfsh verify [INSTALL]` (Windows): decompresses every entry the install's tables
  point at, using the install's own Oodle library (`oo2core_6_win64.dll`, never
  shipped), checks each against its listed size, and prints a table of entries, stored
  and decompressed bytes and failures.

## [0.1.0] - 2026-10-30

### Added

- `nfsh inventory [INSTALL]`: reads a Need for Speed: Heat install (Data/ with Patch/
  applied) and prints, as Markdown, what it holds: files on disk by kind, how much of
  each cas archive current entries still use, every superbundle's bundles and
  entries, and resource types with stored and decompressed sizes. The owner's install
  is recorded in `docs/INVENTORY.md`.
