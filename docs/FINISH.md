# The finish line

nfsh is finished when every box here is ticked. Each open item says what to build and the
check that ticks it; a check that can't be met is closed with a line here saying why, not
left open. **Every task closes, or is a step of, one of these items.** An idea that isn't
goes under "After the finish line" and is not worked on before it. Adding an item needs a
gap that stops Heat's open world being played, never one more detail of the look.

## Play

- [x] **F1 Driving:** keyboard and gamepad, engine, tyres, suspension, walls (0.71.0 to 0.78.0).
- [x] **F2 The city:** zones, traffic, parked cars and props stream as the car drives (0.158.0 to 0.171.0).
- [x] **F3 Races:** the open world's 78 circuits and sprints entered from a free drive, with rivals, placed and paid (0.169.0 to 0.180.1).
- [x] **F4 Police:** pursuits by heat, roadblocks, spike strips, the helicopter, busts and escapes (0.82.0 to 0.153.0).
- [x] **F5 Day, night and weather:** the clock, rep banked at a safehouse, rain and wet roads (0.83.0, 0.172.0, 0.176.0).
- [x] **F6 Menus and map:** main and pause menus, minimap, map with a routed waypoint (0.174.0 to 0.181.0).
- [x] **F7 Nitrous:** fired by key and button, with Heat's values for the push, the tank and its refill (0.219.0).
- [x] **F8 Performance parts:** bought and fitted in the garage, by Heat's prices and level locks, each changing the car as its data says. *Check:* a test buys a part, and the car's figures and its measured acceleration change; a kept career keeps it.
- [x] **F9 Drift trials:** the open world's own offered at their starts, scored by Heat's rules and paid (0.222.0). *Check:* a test enters one from a free drive, scores, is paid and drives on.
- [x] **F10 Music:** Heat's own plays in the menus, a drive, a race and a pursuit, and is skipped cleanly in an install without that tier. *Check:* tests that each state picks a track and moves to the next, and that a store without music plays on.
- [x] **F11 In a window** (`bench/window.sh`, on 0.223.0)**:** menu, free drive, race, pursuit, safehouse, pause and quit, by injected keys and gamepad, with sound to a null sink, in a nested or headless compositor (never on the owner's desktop). *Check:* a script does it all, exits 0 and keeps a screenshot of each.

## Look

The ranked gaps (DECISIONS "The look's gaps, ranked") are drawn. What is left is this list
and no more; a new gap goes under "After the finish line".

- [x] **F12 The wet road** (0.224.0)**:** the asphalt's occlusion (28 materials, too faint to draw), the post-rain look and puddles. *Check:* drawn as the programs and ebx say, seen at the speedway view.
- [x] **F13 The freeway signs' lettering** (0.225.0)**.** *Check:* read in a shot of `sgn_brk_fw_i34_west_ahead`.
- [x] **F14 Light and exposure** (0.226.0)**:** the road close up and the sky's light on surfaces settled from the game's data. *Check:* one entry with the values and shots of the gallery's views.

## Small, fast, solid

- [x] **F15 Smaller:** 22.50 GiB for everything, 18.89 GiB for one language, against Heat's 34.45 GiB (docs/SIZES.md).
- [x] **F16 Faster:** 59.0 ms a frame and a 13.1 s load in a free drive, against Heat's 114.0 ms and 88.8 s on the same PC (0.227.2, docs/BASELINE.md; 31.0 ms at 0.178.0, before the later look).
- [x] **F17 The disc and its setup:** a complete install fits a BD-R 25, and its setup copies the game to the local drive (0.123.0 to 0.130.0). Play from the disc passed its check then, without streaming; checked on a real drive it fails, so it isn't offered (0.227.0).
- [x] **F18 Windows builds** (`scripts/cargo-windows.sh`)**:** the whole workspace, cross-compiled from the devbox. *Check:* `.local-ci` builds it for `x86_64-pc-windows-gnu` or `-msvc`; running it is the owner's.
- [x] **F19 The last release, measured** (0.227.2)**:** once F7 to F14 and F18 are ticked, `bench/game.sh`, `bench/soak.sh` (120 minutes, no crash, hang or memory growth) and `nfsh disc check` on that release. *Check:* F16's numbers still beat Heat's, the soak is clean, and the disc image is written. A failure is fixed and F19 run again.

## After the finish line

Not worked on until every box above is ticked, and then only if the owner asks: the story
and its missions, visual customisation, time trials and the car packs' events, importing
Heat's saves, multiplayer, mods, upscaling, further savings on the store, nitrous' sound and
flames and what drifts and near misses add to its tank, the pursuit music's overlays, the playing song's title shown, a turbo's lag and spin-down, the rain's rings on standing water, the other signs' and posts' glint in headlights (`generic_retroreflective`), the baked light's frame cost (BASELINE.md, 0.226.0), the frame time added since 0.178.0 (BASELINE.md, 0.227.2), rivals running wide into the live oak at point 494 of `d3_offroad_circuitrace_08`, the rival wedged at point 1639 of `d3_sprintrace_21`, play from the disc (DECISIONS "The disc is copied from, not played from"), and every other detail of the look.
