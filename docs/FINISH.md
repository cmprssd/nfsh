# The finish line

nfsh is finished when every box here is ticked. Each open item says what to build and the
check that ticks it; a check that can't be met is closed with a line here saying why, not
left open. **Every task closes, or is a step of, one of these items.** An idea that isn't
goes under "After the finish line" and is not worked on before it. F1 to F19 make Heat's
open world playable and are done; what is open is F20 on, "Looks like Heat".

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

The ranked gaps (DECISIONS "The look's gaps, ranked") are drawn. The owner played 0.227.2
and it still looks nothing like Heat: that is "Looks like Heat", below.

- [x] **F12 The wet road** (0.224.0)**:** the asphalt's occlusion (28 materials, too faint to draw), the post-rain look and puddles. *Check:* drawn as the programs and ebx say, seen at the speedway view.
- [x] **F13 The freeway signs' lettering** (0.225.0)**.** *Check:* read in a shot of `sgn_brk_fw_i34_west_ahead`.
- [x] **F14 Light and exposure** (0.226.0)**:** the road close up and the sky's light on surfaces settled from the game's data. *Check:* one entry with the values and shots of the gallery's views.

## Looks like Heat

The owner played 0.227.2: unpolished everywhere, the UI too. Every layout, colour, size,
timing and effect here is Heat's, read from its files. Where they don't say, trace it (the
shader programs, the executable) or add a line to "Not settled", below; never invent it. The
only freedom is in making it smaller and faster. In this order; the story stays out. **Every check is a render
the session opens and looks at**, next to the values it was drawn from.

Partitions are named as `nfsh ebx` takes them. A screen's own imports lead to the rest.

### The UI

nfsh's screens are its own text in Heat's font. Heat's are `RimeWidgetBlueprint`s: elements
placed by anchors and offsets, timelines, and small logic entities joined by property, link
and event connections. nfsh's own layouts go as each screen's real one is drawn.

- [x] **F20 A Rime reader:** a widget's elements (`Rime*ElementData`, `LayoutItemElementData`, `StackPanelElementData`, `GridPanelElementData`) with their layout, colours (`ui/core/colors/*`), alphas (`ui/core/alphas/*`), textures and fonts, its timelines, its connections, and the widgets it refers to; described in FORMATS. *Check:* every `RimeWidgetBlueprint` under `ui/` reads without an error, element types not understood are counted by name, and `ui/hud/hud_eventcountdown_screen`'s tree is printed.
- [x] **F21 A Rime renderer:** layout at any resolution and safe zone (`ui/stretchedfullscreennosafezone`), textures, fills (`RimeFillStyle`), blend modes, masks, circular meters, stacks and grids, text in its `RimeFontStyle` with the effects of `ui/fonts/effects/*`, and the timelines' tracks. *Check:* `ui/hud/hud_eventcountdown_screen` drawn headless at each step's time, 3 to GO, and in a race (0.232.0).
- [x] **F22 The screens' logic:** the entities that decide what shows (math, compare, conditional, tween, delay, localization with its units), fed by nfsh's state through the names Heat's screens ask for (`ui/presentationcontextkeys/*`, `ui/uivehiclepropertieschannel`, `ui/uivisibilitychannel`). *Check:* `ui/hud/hud_positiontimewidget` drawn from a race's own time and place, changing as they do.
- [x] **F23 The speedometer:** `ui/hud/instruments/hud_instruments_speedo` (dial, rev bar, digits, warning), `hud_instruments_nos` and `hud_instruments_nostanks`. *Check:* drawn standing, at speed, at the limiter, with nitrous full, burning and empty, in mph and km/h (0.238.0).
- [ ] **F24 The minimap:** `ui/hud/hud_minimap_screen`, `hud_minimap_widget`, `hud_minimap_pois`, their mask, shades and border, the tiled map under it, the route, and the icons of `ui/map/poiwidgets/minimap*`. *Check:* drawn in a free drive with a route, by a safehouse, in a race and in a pursuit.
- [ ] **F25 An event's HUD:** `ui/hud/eventstart` and its widgets, `ui/hud/hud_eventintrooutro` (`eventintro/hud_eventintro`, `eventoutro/hud_eventoutro_rob`), `ui/hud/hud_sprintrace`, `participanttrackerlistwidget`, `ui/hud/event/hud_drifttrial_screen`. *Check:* a circuit, a sprint and a drift trial, each drawn offered, at its intro, half way and at its result.
- [ ] **F26 Rep, heat and the police:** `ui/hud/repbarlogic` (`hud_repscoring`, `hud_heatmeter`), `ui/hud/hud_copescape`, `ui/hud/hud_warnings`, the cars' tags (`ui/hud/cartags/*`), `ui/hud/hud_entergarage` and `hud_districtspecifier`. *Check:* rep earned, a heat level gained, a chase, an escape, a bust and a safehouse's entrance drawn; no text of nfsh's own is left in a drive.
- [ ] **F27 The main menu:** `ui/menu/bootflow/splashscreen`, then `ui/menu/bootflow/mainmenubootflowlogic` with `ui/menu/common/menutabheaderscreen` and `ui/menu/mainmenu/mm_play_menucontainer`, over its 3D scene (`gameplay/virtualspace/mainmenuvirtualspace_spatialprops`, its lights, camera and the car). *Check:* the splash and the menu drawn and worked by keys and gamepad.
- [ ] **F28 The pause menu:** `ui/menu/mainmenu/mainmenulogic` and its tabs (`mm_play_layout`, `mm_garage_layout`, `mm_profile_layout`), and `ui/menu/settings/settingsmenuwidget`. An entry for what nfsh hasn't got (the story, online, the store) is drawn as Heat draws it when it can't be used. *Check:* drawn in a free drive, a race and a pursuit, and each entry nfsh has works.
- [ ] **F29 The map:** `ui/map/menu/worldmapmenu` and `worldmap` (`ui/textures/map/mainlevel-worldmap`, 1,360 pieces under `ui/textures/map/tiledtexture`), its cursor, icons (`ui/map/poiwidgets/worldmap*`), route and information panels (`ui/map/infopanels/eventinfopanel`, `locationinfopanel`). *Check:* drawn whole, zoomed in, on an event with its panel, and with a route, by day and night.
- [ ] **F30 The garage, with the car in it:** the room (`lighting/garage/prefabs/playergarage_*`), its lights and look (`playergarage_lighting_lights`, `lighting/garage/ve/playergarage_ve`, `playergarage_night_ve`), and Heat's cameras round the car. *Check:* two cars drawn in it, by day and night; changing car changes the one shown.
- [ ] **F31 The garage's menus:** `ui/garage/menu/garagemenucontainer` with its header bar, car contexts, parts (`performancecustomizationmenus`), exhaust (`exhausttuningmenus`) and way out (`garage_quickexit_menu`), and the dealership (`ui/customization/menu/dealerships/dealershipshowroommenucontainer`). *Check:* a car bought, driven and sold, a part bought and the exhaust set, each screen drawn; no text of nfsh's own is left anywhere in the game.

### The light

- [ ] **F32 Trees and shadows aren't black:** in 0.227.2 trees, and what stands in the shade, are near black by day (`~/.nfsh/window/shots`, 3 to 8). Read how `shaders/world/vegetation/veg_ss_leaves_ca_nts_*` and `veg_ss_trunk_ao_vertex` take the sky's light and the light through a leaf, and follow the baked probes' light in the shade to what is drawn. *Check:* the free drive's and the race's shots with each term's cd/m² beside the data's, leaves and shade showing their colours.
- [ ] **F33 Headlights at night:** each car's `RaceVehicleLightComponentData` names a light set (`vehicles/sharedlightsets/*`): beams masked by `lighting/projection/headlightgobolowbeam`, tail and brake lights, lens flares (`shaders/vfx/lensflares/*`); switched by `vehicles/carlightsystem`. *Check:* the player's, traffic's and police's drawn at night and braking, the beams on the road ahead, and by day as the data says.
- [ ] **F34 The flat grey ground:** the ground in and near zone 494 is blurred brown or plain grey, and a pavement by the road is a blank slab (`~/.nfsh/window/shots`, 1, 2 and 8). Find which layer, decal or texture is missing. *Check:* the same places drawn with their own textures, and a list of every surface in the city's zones still drawn without one.
- [ ] **F35 The camera's effects:** the day, morning, overcast and night looks (`levels/mainlevel/lighting/visualenvironments/lighting_mainlevel_*`) set ambient occlusion, vignette, film grain, sun and lens flares, anti-aliasing, depth of field, motion blur and tonemapping (`DynamicAOComponentData`, `VignetteComponentData` and the like); nfsh reads none but the exposure, grading, fog and sky. Each is drawn as its values say, or listed as off in the data. *Check:* each on and off in the same view, with its values and its cost in ms.
- [ ] **F36 Reflections:** the cars, glass and wet roads reflect only the sky. Read the screen's reflections (`ScreenSpaceRaytraceComponentData`), the environment map (`DynamicEnvmapComponentData`) and the reflection volumes. *Check:* a car by day, at night under the lamps, in the rain and in the garage.

### The rest

- [ ] **F37 Details:** each view of `bench/gallery.txt`, each shot of `bench/window.sh` and six more places of the city by day, night and rain, gone over for what the data says and nfsh doesn't draw, listed here first and then drawn, the largest on screen first. Known: the sea's hard edge at the horizon (garage-overview), the ground missing past the shore (garage-night), rain's rings on standing water, signs' glint in headlights (`generic_retroreflective`), nitrous' flames. *Check:* the list, every line drawn or settled, with its shot.
- [ ] **F38 Still smaller, faster and solid:** `bench/game.sh`, `bench/soak.sh` (120 minutes) and `docs/SIZES.md` on the release with all of the above. *Check:* F15's and F16's numbers still beat Heat's, the soak is clean, and the disc still fits a BD-R 25.
- [ ] **F39 Side by side with Heat:** Heat itself run on the devbox, only to take exact screenshots: each HUD state, menu, the garage, the map, and the gallery's places by day, night and rain. *Check:* nfsh's own of the same scenes beside them, each difference fixed from the files, "Not settled" emptied, and F38 run again. Heat's screenshots stay off the repo.

### Not settled

What Heat's files don't say, and its programs or executable didn't either: one line each, with
what was looked at.

- **Rime** (all 973 widgets' values, FORMATS "Rime widgets"; no Rime shader is named in the store):
  - Blending in linear or sRGB values. nfsh: linear, as the files' colours are.
  - A hidden item's place in a stack. nfsh: none, as the `dynamic…buttonprompts` stacks hold up to nine prompts, most hidden.
  - What a container's colour (1 widget) and blend mode (7) do to its children. nfsh: nothing.
  - A layered transform's rotations: degrees or radians. nfsh: degrees, as sequences' are.
  - `UseFuzzyEdge` (21 meters): how wide the edge is. nfsh: softened over one pixel; a hard cut without it.
  - A `GrowBothDirections` meter's sweep: to each side, or shared by the two. nfsh: each, as the level-up rings then close.
  - A time label's last digit: cut or rounded. nfsh: cut.
  - Several connections to one field: which wins. nfsh: the last listed that gives a value.
  - What a letterbox covers. nfsh: the whole frame, as six are 0 × 0 and dim a dialog's background.
  - A stack's `Proportionally` (1, its one item as long as it). nfsh: resizes, as `Equally` does.
  - A letterbox's bars where `PortionToDraw` isn't 1 (all are). nfsh: that share of the frame, half from each side.
  - What `ShaderProgram_MiniMapRoad` makes of the map's three channels and its parameters: the executable names it, but neither it nor `initfs` holds a readable program (no `DXBC`, `SHEX` or `DXIL`). nfsh: to be chosen from the channels and recorded here.
- **Rime's text** (all 1,421 texts' values, EAText's published source):
  - `GlyphTop` (19) and `Baseline` (6). nfsh: the first line's highest glyph on the field's top; the last line's baseline on its bottom.
  - `Squash` (35) and `ProportionalSquash` (97). nfsh: to the field's width only, the second lowering the letters as much.
  - `GrowField` (147, most of them not told to fit). nfsh: the field is never shorter than its text.
  - `AutoScroll` (33): its speed and pauses. nfsh: cut at the field's edge, not scrolled.
  - Hinting, kerning and an effect's size at other resolutions. nfsh: neither of the first two; the effect as wide in pixels at any.
  - An effect's colours, sRGB or linear. nfsh: sRGB.

## Small, fast, solid

- [x] **F15 Smaller:** 22.50 GiB for everything, 18.89 GiB for one language, against Heat's 34.45 GiB (docs/SIZES.md).
- [x] **F16 Faster:** 59.0 ms a frame and a 13.1 s load in a free drive, against Heat's 114.0 ms and 88.8 s on the same PC (0.227.2, docs/BASELINE.md; 31.0 ms at 0.178.0, before the later look).
- [x] **F17 The disc and its setup:** a complete install fits a BD-R 25, and its setup copies the game to the local drive (0.123.0 to 0.130.0). Play from the disc passed its check then, without streaming; checked on a real drive it fails, so it isn't offered (0.227.0).
- [x] **F18 Windows builds** (`scripts/cargo-windows.sh`)**:** the whole workspace, cross-compiled from the devbox. *Check:* `.local-ci` builds it for `x86_64-pc-windows-gnu` or `-msvc`; running it is the owner's.
- [x] **F19 The last release, measured** (0.227.2)**:** once F7 to F14 and F18 are ticked, `bench/game.sh`, `bench/soak.sh` (120 minutes, no crash, hang or memory growth) and `nfsh disc check` on that release. *Check:* F16's numbers still beat Heat's, the soak is clean, and the disc image is written. A failure is fixed and F19 run again.

## After the finish line

Not worked on until every box above is ticked, and then only if the owner asks: the story
and its missions, visual customisation, time trials and the car packs' events, importing
Heat's saves, multiplayer, mods, upscaling, further savings on the store, nitrous' sound and what drifts and near misses add to its tank, the pursuit music's overlays, the playing song's title shown, a turbo's lag and spin-down, the baked light's frame cost (BASELINE.md, 0.226.0), the frame time added since 0.178.0 (BASELINE.md, 0.227.2), rivals running wide into the live oak at point 494 of `d3_offroad_circuitrace_08`, the rival wedged at point 1639 of `d3_sprintrace_21`, and play from the disc (DECISIONS "The disc is copied from, not played from").
