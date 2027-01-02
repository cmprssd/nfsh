# Code map

Where things live, one line each. Read this before searching the tree. Keep it under ~150
lines: a map, not documentation (the tour is `OVERVIEW.md`). A PR that adds, moves or
renames a module updates it.

Workspace (`Cargo.toml`, edition 2024): three crates, no `[[bin]]` or `[[bench]]` entries.
Tests are inline `#[cfg(test)]` modules plus `crates/render/tests/`.

- `crates/frostbite`: lib `frostbite`, readers for Heat's formats and nfsh's store; no Vulkan.
- `crates/render`: lib `nfsh-render`, Vulkan 1.3 via `ash`.
- `crates/nfsh`: bin `nfsh`, the commands; depends on both.

## Entry points (`crates/nfsh/src`)

- `main.rs`: command dispatch (inventory, verify, import, install, setup, disc, reindex, ebx, ui, level, mesh,
  texture, sizes, sizes-trial, view, camera, replay).
- `inventory.rs`: `nfsh inventory`, counts and bytes per superbundle and resource type.
- `verify.rs`: `nfsh verify`, decompress every entry of an install or store, check sizes.
- `import.rs`: `nfsh import`, recompress the install's data into the store.
- `install.rs`: `nfsh install`, copy a store or a complete install into an install of kept languages and tiers.
- `setup.rs`: `nfsh setup`, the setup screen of a complete install: languages, Look (`LOOKS`), tiers, exact sizes, copy, or play in place without a folder (`Setup`: `line`, `screen`, `interact`).
- `disc.rs`: `nfsh disc plan`/`image`, a store's or install's files in disc layout order (`order`, `load_order`), the smallest disc (`DISCS`).
- `disc_check.rs`: `nfsh disc check`, a read trace played against the disc's drive model (`Drive`, `check`, `LOAD_BUDGET`, `LATE_BUDGET`).
- `disc_root.rs`: the disc's root, read-me and start files (`files`, `stage`) and the burning steps (`BURNING`).
- `udf.rs`: UDF 1.02 disc image writer (`Layout`, `write`) and reader (`list`).
- `ebx.rs`: `nfsh ebx`, one ebx partition as text, by name or partition GUID; names by `*` glob; a text searched for across a glob (`search`).
- `ui.rs`: `nfsh ui`, one of Heat's screens as a tree, or a glob's widgets read and what isn't understood counted.
- `screens.rs`: Heat's screens with the textures and fonts they share (`Kit`: `load`, `layout`), each given values and posed at a time, or step by step with its events (`Screen`: `give`, `hold`, `pose`, `step`, `restart`); those a drive shows, the car's instruments, a race's HUD and countdown (`Hud`, `Instruments`, `Race`), which `view.rs`'s `Drawn::over` draws.
- `ui_shot.rs`: `nfsh ui STORE NAME SECONDS PNG`, such a screen drawn without a window.
- `level.rs`: `nfsh level`, Palm City bundles or one zone's placements as text.
- `mesh.rs`: `nfsh mesh`, mesh LODs and sections as text, optional .obj.
- `texture.rs`: `nfsh texture`, a texture's header as text, pixels to .dds.
- `sizes.rs`: `nfsh sizes` and `sizes-trial`, what the store's bytes are, streaming cost.
- `view.rs`: `nfsh view`, windowed fly-through of one zone, or a screenshot; the look by the clock or by Heat's day (`Times::at`, `HeatDay`); the fog in the rain look (`Times::fog`, `RainFog`, sent through `zone.rs`'s `ZoneRenderer::set_fogs`); a race started in its grid's zone; the HUD's labels (`hud`: `race_hud`, `career_hud`, `heat_hud`).
- `fly.rs`: free-flying camera controller for `view`.
- `soak.rs`: `view --drive --soak MINUTES [--seed N]`, the crash check: a long headless drive (`view.rs`'s `soak`, the window's frame without sound) by a seeded `Pilot` (toward road places, `Follower` in races, `Unstick`, put back on a road when stuck, a jump every `JUMP_EVERY`, every other to a race's start: `Driving::race_starts`; a pursuit over started again, `Cops::rearm`, after `REARM_AFTER`; a `--race` race finished gridded again, `Driving::regrid`); `Log` a line a minute (longest frame and step, where that step's time went: `drive.rs`'s `StepTimes`, `memory`), `trend`; `watchdog` exits 3 on a hang.
- `engine.rs`: the driven car's engine sound rendered into a buffer (`Engine::render`: grains by
  rpm, each layer at its patch gain by rpm and engine load, idle below the sweeps; the load by
  throttle and speed, `load_target`, `set_speed`; `start`, the ignition; `set_overrun`, the
  exhaust customisation's overrun, `set_custom` its timbre, tone and resonance, from
  `view.rs`'s `exhaust`; each recording on its `Bus`).
- `events.rs`: `view --drive`: the races a free drive meets (`Found::read` beside the load;
  `Driving::add_events`, `offered` at a start, `start_race`, `leave_race`), each frame
  (`race_events`: read on a thread, entered, held until its grid's ground and props are in, left after the finish), its rivals kept out
  of sight between races (`Events::pool`); the label `view.rs`'s `offer_hud`, the keys its `Act`.
- `safehouse.rs`: `view --drive`: the safehouse a free drive is at (`Driving::safehouse`), gone into (`enter_safehouse`: banks, opens `Driving::garage`, all held) and left (`leave_safehouse`, the career's car asked for by `drive_career_car`: the car picked asked of `Streaming::car`, held till it comes, `drive.rs`'s `Swap`, `car_came`, `swap_to`); its keys `view.rs`'s `safehouse_pick`, its places in `Events`.
- `menu.rs`: the main and pause menus over a drive (`Menu`, `Choice`; `Driving::menu`, `pause`, `choose`, a new career); keys `view.rs`'s `menu_pick`, `--menu`; `nfsh` alone plays (`main.rs`'s `play_store`, `setup.rs`'s `PLAY`).
- `map.rs`: the minimap and the full map from Heat's roads (`Roadmap`: lines in plan by grid cell, `near`, `snap`, fewer for the full map, `straighten`; `View`, `plan`; `Map`: open, cursor `steer`, waypoint `act`, `pick`; its route along the roads `Roadmap::route`, kept by `Map::follow`, `to_go`; `Driving::places`, `map_overlay`, `map_act`); keys in `view.rs`, gamepad `Pads::map`; drawn as the text pass's `Shape`s.
- `particles.rs`: the driven car's particles and the rain (`World`: the weather run, `tick`, `draw`; `Pool`, a fixed pool: tyre `smoke` by `effects.rs`'s `Skid::by_tyre`, blow `sparks` and wall `scrape` at `drive.rs`'s `Blows::at`, wet `spray`; `rain`, stateless streaks round the camera, none under the roof `Surface::roof` says; `brightness`), drawn by `view.rs`'s `Drawn::upload_particles`; what breaks throws (`Pool::effect`, `World::throw`, from `props.rs`'s `Struck`); `--weather`, `--smoke`.
- `exhaust_fx.rs`: the exhaust customisation's filters (`ExhaustFx`: the tone's peaks, the
  timbre's noise shelf and gain, the resonance's comb; cookbook `Biquad`s).
- `shots.rs`: the engine's one-shots played (`Player`): the limiter's cuts (click, pops), a
  lift's pops and backfires by chance each graph update, the ignition.
- `race.rs`: `view --race`: a run against the clock (`Run::tick` each `TICK`: the next gate,
  a lap, the finish), held until GO (`held`, the step shown `count`), its lines on stderr;
  the rivals (`Rival`: driven along the race's path by `Follower` at their tyres' grip,
  `cornering`, `stopping`, paced by `Pacer`; `Unstick` off walls, `Recover` back on the path when stuck or past a missed gate, said as a `Put`; on their path's height off the zones in, `Rival::ride`) and
  places (`Standing`, `place`, `ordinal`); placed and ticked by `drive.rs` (`add_rivals`).
- `career.rs`: bank, rep, cars owned and the one driven (`Save`, our text file
  `~/.nfsh/career.txt` or `$NFSH_SAVE`; `start` with a starter, `buy`, `sell`; each car's `Exhaust`, `set_exhaust`; the parts bought for each, `bought`, `buy_part`), earned on a race finish, bust or
  escape (`Career`), the night's carried heat and unbanked rep (`escaped`, `bank`, `busted`), fed by `drive.rs`; `nfsh career` (`run`, `listing`). `view.rs`'s
  `chosen_car` picks the car driven.
- `garage.rs`: `view --garage`: the owned cars and offers as one list (`rows`, `Garage`: `select`,
  `enter` drives or buys, an owned car's exhaust `next_setting`, `adjust`, `labels`); keys and d-pad in `view.rs` (`garage_pick`, `Pads::menu`).
- `trial.rs`: a drift trial driven (`Trial`, a `Run`'s `trial`): drifts told, scored while it gets on along the route, banked, a crash; ticked and paid by `drive.rs`'s `tick`, made by `events.rs`'s `read` or for `--race` by `Trial::read`; the label `view.rs`'s `trial_hud`.
- `workshop.rs`: the garage's parts menu for an owned car (`Workshop`: `open`, `select`, `enter`, `back`, `buy`, also `nfsh career fit`'s; what fits a slot, `offers`; `Figures`: power, 0-60 and 60-0 mph run by `Car::step`), held by `Garage::workshop`, opened by `Garage::parts`.
- `pursuit.rs`: `view --drive --cop`: the pursuit controller (`chase`: steer toward the
  target, close to `FOLLOW` behind; `toward` a point at a speed, the rivals' too, slowed at full lock to `turns_within` the circle to it) and the pursuit's clock, bust and escape (`Pursuit`,
  `Phase`), the heat it builds (`Pursuit::score`, `level`, `escape_rep`, a cop hit `hit`, a cop wrecked `takedown`), its lines on stderr; `view --heat` its least heat, `Pursuit::least`, at a heat's top, `top_of`. Car-to-car collisions are `drive::collide_cars`.
- `effects.rs`: the driven car's skids by its tyres' slip (`Skid::of`), blows by their closing
  speed and kind (`Effects::strike`: a guardrail or car impact over a thump), the wind by its speed
  (`wind`), the scrape along a wall and a tyre's deflate and reinflate (`play_drawn`), rendered beside the engine.
- `roadblock.rs`: `view --drive --cop`: Heat's roadblocks raised ahead (`Roadblocks`: placed up
  front, `place`; rolled for by `in_window` and the chances, `tick`; props `solid` or knocked;
  spike strips bursting the tyres over them, `spikes`, `meet`; hits and avoidances; each called in on the radio, `Call`, `event`, `take_calls`), held by `drive.rs`'s `Cops` (`Driving::add_roadblocks`).
- `parked.rs`: `view --drive`: Heat's parked cars near the start (`Parked`: `near`, `place`, each
  painted from its palette), shoved by what hits them and sliding to rest (`tick`, `meet`, `Standing::slide`; those moved, `shoved`),
  in a streamed drive a pool of them parked again on the spots the player reaches (`follow`, `POOL`), held by `drive.rs`'s `Driving::add_parked`.
- `traffic.rs`: `view --drive`: a pool of traffic cars on Heat's lanes around the player (`Traffic`: `place`, `tick`, `stand_on` a streamed surface; `OnLane`: `pose`,
  `advance` through segments and nodes, `ways_on`; where they join and leave: `places`, `wanted`, `joins`, `View`, `Vehicle::leaves`;
  their spacing: `Vehicle::most`, `keeping`; `cruise`, bends and slower roads: `Vehicle::road`; intersections: `Crossing`, `goes_first`, `give_way`; a tick of them all, with what they run into, the player, cops and rivals (`free`) included: `drive`, `meet`), held by `Driving::add_traffic`; the places near the player kept by `Rows`; sight is `drive.rs`'s `Surface::sees`.
- `props.rs`: `view --drive`: what breaks (lamps, trees, benches, fences): each zone patch's `Prop`s (`of`: a mesh's foot)
  and those the player, cops and rivals hit (`Fallen`: `tick`, `keep` until their zone goes, `draw` through `ZoneRenderer::fell`, in pieces through `place_shard`, `Down`; each hit told, `Struck`, `take_struck`).
- `shards.rs`: `view --drive`: what is hit breaks into (`Shatter`: each part of its `Debris` a box pushed where the car met it, falling, bouncing and sliding on the ground by its corners, gone after its lifetime).
- `crash.rs`: `view --drive`: what breaks heard (`Recordings`: each zone's crash recordings read on a thread of their own as it comes, held by `Streaming::crashes`; `gain` by speed and distance; `Crashes`, played on the sound thread).
- `fleet.rs`: the streets'' cars, parked and traffic, placed in the scene (`Fleet::add`): each model read once (`drive.rs`'s `Fitted`), its other cars sharing its meshes (`scene::place_again`) in their own paint.
- `traffic/knocked.rs`: a traffic car hit off its lane (`Knocked`, `Vehicle::knock`): sliding to rest (`slide`), back to a lane (`way_back`, `drive_back`) or left standing.
- `radio.rs`: the cops' radio heard (`Radio`: a thread saying each call as a sentence, `join`; `Voice`: one at a time on the sound thread, stale ones dropped); the pursuit's events (`PURSUIT_EVENTS`), called in by `drive.rs`'s `Cops::tick` (side calls `CHATTER_GAP` apart, `collision_call`) with the player's place (`Cops::place`); the busting run out told as its location update (`said_as`).
- `heap.rs`: the heap told to give large frees back to the machine (`give_back`, glibc only), first thing in `main`.
- `heli.rs`: `view --drive --cop`: the police helicopter (`Helicopter`: placed parked, joins at the
  level that sends it, flies above and behind the player, `place_by`, leaves after; its `searchlight` on the car; its rotors and their blurred discs turning, `Rotor`), held by `drive.rs`'s `Cops`.
- `sirens.rs`: the chasing cops' sirens (`Sirens`: a mode picked per cop, its loop, the wind-down
  when wrecked; louder nearer, low-passed far, Doppler), cued by `drive.rs`'s `Cops::siren_cues`.
- `rotor.rs`: the police helicopter heard (`Rotor`: its eight loops while it flies, by distance and
  facing, pulsing, faded in and out, settling; low-passed far, Doppler), cued by `Helicopter::sound_cue`.
- `rain.rs`: the rain heard (`Rain`: the bed, light into medium, its level eased toward half the rain; the hits on the car by the rain and the speed; silent dry), rendered beside the engine.
- `music.rs`: Heat's songs heard: what the drive is in (`State::of`), what plays next (`Director`: shuffled `Bag`s, a race's intro, a pursuit's variant), a thread decoding it a second ahead (`Player`, `Track`), and its blocks on the sound thread (`Voice`).
- `sound.rs`: the sound device through cpal (`Speaker`; mono but for the songs), fed rpm, throttle, skid, speed, the rain's amount, blows, scrape, crashes (`Speaker::crash`), the sirens' and helicopter's cues the radio's calls and the music's cue (`Speaker::music`) by `view.rs`.
- `drive.rs`: `view --drive`: the car as a rigid body on four tyres (`Car::step`, fixed `TICK`s: powertrain, tyre forces, yaw, the pull down the ground's `slope` set by `Car::suspend`; burst tyres on their rims, `burst_tyre`, `RIM_GRIP`, `REINFLATE`, sunk by `flats`), the solid surfaces around it or over its zones (`Surface` of `Patch`es, `over`: heights by each cell's triangle numbers laid out one after another with their squares, `lay_out`, `Boxed`; walls, `covers` by each patch's `filled` bits, sight `sees`, the top of all that is solid for the rain, `roof`, `Patch::raise_roof`) and its collisions with walls (`Car::collide`, `Body`; a wall's height from the ground before it, `ground_before`), its body on its springs (`Car::suspend`: heave, pitch, roll), chase camera (`Driving::chase`), where each `Driving::step` spends its time (`StepTimes`, `Driving::timed`),
  the car's parts and wheels placed each frame (`place_part`; a car mesh's +x its left, `Car::transform`, `drawn`), its materials dressed (`dressed`), a cop's light bar flashing (`Bar`, `bar`, `BAR_CYCLE`: its bulbs placed once per phase, one shown),
  its nitrous (`Tank`, stepped in `Car::step`; its bar `view.rs`'s `nitrous_hud`, its pad button `south`),
  analog `Input` from keys and the gamepad mapping (`pad`; gilrs read in `view.rs`'s `Pads`), the chasing
  police cars (`Cops`: placed up front, `pool`, parked, joining by heat and in waves, `Cops::wave`; `Driving::add_cop`; each tag's car, `cop_model`; worn by the player's blows and wrecked out of the chase, `Wear`, `blow`).
- `streaming.rs`: `view --drive`: the world, with a race's props, streamed by art zone (`Streaming`: `tick` asks for the nearest zone, takes what is read, drops those behind, at most `MOST` held and no more than the GPU has room for, `full`; `draw_with` and `draw`, once a frame, have a `ZoneRenderer` take them in and drop them; `free`); a zone read and made on its thread (`Zones`, `PalmCity`, set up by `palm_city`), which zone draws what (`owners`, `light_owners`, `EDGE`) and the start's patches (`start`); a race entered on the way has its props over the zones held and those that come, drawn as one part (`race`, `Zones::props`, `RACE`); a car picked in a safehouse read, with its engine sound, and drawn as a part of its own (`car`, `take_car`, `Zones::car`, `NewCar`, `CAR`), moved by `Driving::move_in` through `ZoneRenderer::move_in`; held by `Driving::stream`, handed to every car by `stream_on`.
- `shake.rs`: the chase camera's shake on a burst tyre (`Shake`: held, eased, a gradient noise turning the camera).
- `camera.rs`: `nfsh camera`, reads the original game's camera from its memory (read-only).
- `path.rs`: camera path files (record, play) and frame-time statistics.
- `replay.rs`: `nfsh replay`, re-reads an `NFSH_READ_TRACE` trace past the file cache, timed; parses traces (`parse_timed`: reads and frame marks).

## Heat's formats (`crates/frostbite/src`)

Every reader is bounds-checked and returns `Error`; none panics. Formats are described in
`docs/FORMATS.md`.

- `lib.rs`: crate root, `Error`, module list.
- `reader.rs`: bounds-checked byte cursor.
- `toc.rs`: superbundle `.toc` and the signed header shared with layout.toc and initfs.
- `dbobject.rs`: Frostbite's tagged binary tree (layout.toc, chunkmanifest).
- `sb.rs`: bundles inside a superbundle `.sb`, location records.
- `cas.rs`: `cas_NN.cas` entries, chains of blocks with 8-byte BE headers.
- `oodle.rs`: Oodle decompression through the install's own oo2core DLL (Windows only).
- `install.rs`: an installed game, `Data/` with `Patch/` over it.
- `ebx.rs`: ebx partitions, types, instances, fields, arrays, references, boxed values (`Partition::boxed`).
- `emitter.rs`: an effect's emitters from their graphs (`read`, `Effect`, `Emitter`, `Curve`): what a breaking prop throws; read per zone by `level.rs`'s `Level::effect` (`Zone::effects`, `Crash::effect`).
- `mesh.rs`: RigidMesh/CompositeMesh assets, MeshSetResource, LOD chunks; tangent frames (four bytes, cars' eight: `Frame`); a composite mesh's parts (`PART_INDEX`, `Geometry::of_parts`).
- `texture.rs`: texture res header, block-compressed mips and layers, material references,
  shader presets.
- `terrain.rs`: terrain quadtree tiles, layer records and their cells, outlines, surface map and its physics materials, heightfields and their edges, height bounds, coarse heights, colour, finer chunks,
  ground mesh and its seams closed (`close_seams`), its map's packed heights (`pack_height`), the far ground past it (`far_ground`, `FAR_TILE`), the level's ground height grid.
- `layers.rs`: terrain layer tree, per-layer textures, shader bindings, what each channel goes into.
- `scatter.rs`: terrain scattering (VisualResource), each layer's meshes and their settings.
- `decals.rs`: terrain decals (`DecalsResource`), meshes laid on the ground, their shaders'
  textures, coverage and supplied textures.
- `shaderdb.rs`: level and cars' shader databases (`Layout`; pixel and vertex programs per permutation), parameter blocks and their constants (with defaults),
  permutations, texture names, what the engine supplies (`supplied`).
- `dxbc.rs`: DXBC (SM5) bytecode: terrain texture sample scales (direct or turned), all outputs' sources in one pass (`outputs_sources`),
  overlays, what an output is made from, the constants and inputs a read or an output comes from (`read_inputs`), input and output signatures (`signature`).
- `lighting.rs`: time-of-day sun, sky and exposure, the cat's eyes' glint (`retro_reflect`); sky panorama and gradient; the clock
  (`Clock`) and its blend between times (`KEYS`, `Lighting::blend`), the overcast look off the clock (`OVERCAST`), each time's rain look (`RAIN_LOOKS`); each time's colour
  grading (`Grading`, `GRADINGS`), its LUT (`read_lut`, `decode_lut`) and the bake; each
  time's fog (`Fog`: read over its layers, `blend`, `amount`).
- `lights.rs`: the lights a zone places (`Light`): a lamp's spot or sphere light as its
  blueprint's interface sets its controller (`of_model`), in candela, reach and cone; a vehicle's `searchlight`;
  the IES profiles that mask them (`Ies`, `profiles`).
- `level.rs`: level graph, sub-level bundles, zones, placed meshes and lights in world space,
  with the layer objects only the zone's connections name (`connected`); what a car that meets it does (`Meets`, `meets`), what breaking is heard as (`Crash`, `Level::crash`: `patch_wave`, `pieces_wave`), what it breaks into (`Debris`, `Level::add_debris`, `read_debris`; `PIECES_HELD` placements of each part, `Meets::Piece`); a
  partition's blueprint placed on its own (`Level::prefab`: a race's checkpoints); the
  zone streamer (`Streamer`: `around`, the zones a route passes `along`).
- `zonegrid.rs`: a zone streamer's grid resource, each zone's outline (`Outline`: `contains`, `distance`).
- `vehicle.rs`: a car's ebx: its body mesh, handling (mass, wheelbase, top speed, steering lock),
  its tuning through its RaceVehicleConfig (`tuning`), stock parts and wheels (`fit`: item
  sub-items matched to the blueprint's slots; a cop's bare body slots their first mesh), paint;
  the cops' liveries (`police_livery`, `template_paint`); the cars driven (`DEFAULT_CAR`, `COP_CAR`, `COP_CHARGER`, `COP_CORVETTE`);
  a traffic car's wheels among its mesh's parts (`wheel_of_part`; taken out by `drive.rs`'s `baked_wheels`);
  `read_in` for a variant in its model's folder; the helicopter's part placements and rotor rate (`parts`, `placed_parts`, `rotor_spin`); the voice-over label the radio names it by (`voice_label`).
- `nitrous.rs`: a nitrous tank's tuning (`Nitrous`: capacity, flow, refill, push, torque).
- `parts.rs`: performance parts (`catalog`: every part `Item`, its price, level lock, grade and
  `Modification`s; `Stock`: a car's own parts, or another engine's, and what fits it; `Buckets`: what its handling styles
  do; `Engine`: torque, the parts' `share` of the added, `power`; `Induction`: boost by revs).
- `fitting.rs`: a car with its parts on (`Bought`: the parts bought for it, by kind; `Kit`: its parts and the tunings they name, `read`, `of` a car with some bought; put on by `drive.rs`'s `fit_parts`, `refit`;
  `fit`: a `Handling` changed by them).
- `powertrain.rs`: a car's tuning curves (`Curve`, cubic splines), engine, gears, brakes, grip,
  drag, tyres and inertia box (`Powertrain`); the units (lb-ft, mph).
- `suspension.rs`: a car's springs, dampers, anti-roll bars and travel (`Suspension`), in newtons.
- `tyre.rs`: a tyre's grip curves (`LongCurve`, `LateralCurve`, `Influence`), combined grip and
  where a tyre settles under a torque (`Tyre::along`).
- `ealayer3.rs`: EA's layer 3 (SPS codec 6): EA granules rebuilt as MPEG frames and decoded
  (`decode`; more channels as streams taking turns, `decode_streams`), the PCM prefetch in place of the first granules.
- `audio.rs`: EA-XAS groups, SPS streams (`decode_sps`, any channels mixed down; `Song`, stereo decoded a piece at a time by `ealayer3.rs`'s `Pieces`), Octane engine assets and their grains,
  a car's engine sound (`EngineSound::read`: its `_engineexhaust` patch's recordings, the noise
  tiers it plays; `read_octane`),
  its tyre loops, blow sounds, wind and scrape (`CarEffects::read`); a crash's recordings by GUID (`crash_waves`).
- `engine_patch.rs`: a car's engine mix from its patch configuration over the shared graph
  (`EngineMix::read`: race curves `RaceCurve`, each layer's `LayerMix::gain` by rpm and load;
  the exhaust noise's tiers, `NoiseTiers::weights`, `set_timbre`; the exhaust customisation's
  tweakables, `EXHAUST_CUSTOM`, `exhaust_stock`; its filters, `ExhaustFilters::stages`).
- `siren.rs`: the cops' siren patch (`SirenPatch::read`: each mode's loop and wind-down, the
  decibels by relative speed, the attenuation `FloatCurve`, the loudness; `Siren` decoded).
- `burst_sound.rs`: a tyre bursting and reinflating heard (`BurstSound::read`: the deflate's
  variations and the reinflate, each's decibels and random pitch range, `Play`).
- `cop_radio.rs`: the cops' radio lines (`Radio::read`: an event's sentences from `cops_<l>`, their waves' `Bank`s: lines split from the chunk, selected by the res's keys and levels, a key through a table by its `Key::index`, `lines`, `say`; the keys' `values_at`, the player's `Place` and car, `VEHICLE_BITS`).
- `places.rs`: the districts and locations the radio names (`Places::read`: each voice-over tag and its outline, linked by `world_spatialdistricts`; `district_at`, `location_at`), the heading as a compass point (`direction`).
- `rain_sound.rs`: the rain's two patches (`RainSound::read`: the bed's light and medium recordings and crossfade by `Rain`; the hits' recordings by crossfader group, `weights`, their decibels by `RainIntensity` and speed, `hit_gains`; each graph's loudness).
- `music.rs`: Heat's songs by state (`Music::read`: the garage's for the menus, a drive's, a race's intros and songs, a pursuit's variants; by day and night), read whether or not the music tier is there; `recording`, a song as stored, an error where the tier is cut.
- `heli_sound.rs`: the helicopter's sound patch (`HeliPatch::read`: each layer's recording, trims,
  distance and facing rule, pulse and pitch; fades, settle, cutoff, attenuation; `HeliSound` decoded).
- `engine_shots.rs`: the engine patch's one-shots (`Shots`: each `Kind`'s chance, decibels and
  recording by rpm and overrun level; the click, the ignition).
- `race.rs`: a race's route (`Race::read`): its grid and checkpoint gates as listed, mended
  (`route`, `refine`; the order of the 3 races without a path), a gate driven through (`Gate::crossed`), its spawn grid's slots
  (`slots`: near the locator, else `GRID_FAR`, else `FALLBACK`; `grid_slots`), its laps, grid size and path from the gameplay info collection
  (`Info`, `parse_info`, `parse_paths`, `resample`),
  the countdown to GO (`countdown`), every race's name.
- `events.rs`: Palm City's race events (`read`, `Event`): where each is started, its name, kind, day or
  night, the open world's, the story's or a car pack's (`in_free_drive`), a drift trial's `target` score.
- `drift.rs`: Heat's drift scoring (`Scoring::read`: the scoring expression's curves and constants; `tick`: a tick's score, multiplier and its progression; `target`; what counts as a drift: `MIN_SPEED`, `MIN_ANGLE`, `HOLD`).
- `safehouses.rs`: Palm City's safehouses (`read`, `Safehouse`): where each is, its part of the city, the box it is entered from (`contains`).
- `text.rs`: Heat's UI text in one language by its ids (`Text::read`, `get`, `hash`).
- `route.rs`: a race's gates ordered by where its path crosses them, the path cut to one lap or
  taken on through the finish (`along_path`).
- `gigrid.rs`: Heat's baked sky light: each time's GI grid default probe (`Probe`, first-order SH; `probes` by a zone's variants, `irradiance`, `shader_terms`) and the sun's bounce off the ground (`bounce`, `BounceScale`).
- `giprobes.rs`: Heat's baked local light, the GI grid cells' packed probes (`parse`, `Cell`: its tree and pages, `light`, `probes`; `read` by zone variant) and the light at a point (`Probes::at`, on a regular `grid`, `pack`ed for the shader); walled-in probes' leftovers dropped by comparing the times (`drop_leftovers`).
- `water.rs`: Palm City's sea (`Sea`: its plane at y = 62 m, the 16,384 m square centred on the origin, the finest visibility map's bits, `is_water`; `read`), its tint, mask and ripples' textures (`TINT`, `MASK`, `RIPPLES`); the shore's waves' shader and textures (`SHORE_SHADER`, `SHORE_FRAMES`, `SHORE_FOAM`), their strips placed by `WORLD_WATER` (read as a prefab by `view.rs`'s `load` and `streaming.rs`).
- `weather.rs`: Heat's weather controller (`Rules::read`: the rain's rolls and waits, each state's rain and wetness, eases) run as its two state machines (`Weather`: `tick`, `held`; `Rain`), and the rain look's visibility (`Weather::look`, `LOOK_ONSET`).
- `daynight.rs`: Heat's day: its looks, held `TimeOfDay_ChangeRateMinutes` each, picked without repeats (`Day::read`, `pick`, `at`).
- `pacing.rs`: Heat's racing AI catch-up, the medium racer's `PacingTrait` (`Pacing::read`, `paced` by metres behind the human: shares of speed and grip; `Curve`).
- `camera_shake.rs`: the chase camera's burst-tyre shake prefab (`BurstShake::read`: noise, hold, damper).
- `rim.rs`: a burst tyre's rim on the asphalt, the material grid's tyre relation (`Rim::read`: grip, rolling, drag).
- `roads.rs`: the road network (`Roads::read`: `Edge`s with their `Lane`s and each lane's `Curve`, `Node`s
  with the `Link`s between lanes, `Intersection`s; `onward`, where a lane may be driven on to; `across`, the intersection an edge crosses).
- `roadblock.rs`: the level's roadblock spots (`spots`, `Spot`, `Kind` and its prefab), each
  spot's heat group from the providers' wiring (`groups`, `Group`), and each escalation
  level's chance per kind and the groups it raises, by day and night (`Chances`, `raises`).
- `parked.rs`: the level's parked car spots (`spots`, `Spot`, the car a tag names `car_of_tag`),
  each traffic car's colour palette (`palette`, `Paint`) and the picks by a spot's id (`car_of`, `paint_of`).
- `damage.rs`: a car's health (`health`, each cop car's profile `cop_health_profile`) and the damage a blow does by kind and closing speed (`Graph`, `Curve`, `Blow`).
- `heat.rs`: heat levels by heat score, the score a second of chase adds, the rep an escape
  banks and the heat converted, the fine by heat, a cop collision's and a takedown's heat and rep, the night's bonus by heat when banked (`Heat::read`, `level`, `chase`, `collision`, `takedown`, `fine`, `banked`);
  the cops each escalation level sends by day and night (`Escalation`: `level`, `cars`, `most`), and its waves (`Wave`, `wave`, `wave_cars`).
- `progression.rs`: rep levels, payouts by level and place, base fine, opening bank, the
  dealership's cars, prices and models, the starter cars (`Progression::read`, `Offer`, `starters`).
- `carshaders.rs`: the cars' shader defaults and bound textures filled into their materials.
- `rime.rs`: Heat's screens (`Library::widget`; `Library::tree`, with the widgets and logic prefabs in it): a `Widget`'s elements (`Element`, `Kind`), layout (`Axis`), colours,
  font and fill styles, named values, connections, interface; shared assets read once, unknown types counted.
- `rime_timeline.rs`: a widget's timelines and sequences: tracks, keys, curves (`Timeline`, `Sequence`); a curve's value (`Curve::at`) and a timeline's tracks put on the elements at a time (`Timeline::time`, `Widget::pose`); sequences are read, not played.
- `rime_logic.rs`: a widget's logic entities (`Entity`, `Logic`), its math programs (`Program`) and what they put on its elements, and on those of the widgets in it, from the values, context keys and channels given, at a moment (`Widget::run`) or frame after frame (`Widget::step`; `Given`, `Data`).
- `rime_state.rs`: what that logic keeps from a frame to the next (`Memory`): values, caches, compares, maths worked on an event, tweens and interpolators (`Ease`), delays, gates, hubs' picks, counts, timelines played, and the events between them (`Run::step`).
- `rime_fields.rs`: an ebx object's fields by name (`Fields`) and enums by member name (`members!`), for the two above.
- `font.rs`: Heat's UI fonts, a `RimeTtfAsset`'s TrueType file (`ttf`, `HUD`: DIN Pro Cond Black).

## nfsh's store (`crates/frostbite/src`)

- `store.rs`: packs (`pack_NN.nfsh`) and `index.nfsh`; write, check, read.
- `frames.rs`: entry encoding, zstd frames, per-ebx dictionary, size and checksum.
- `plan.rs`: what the store keeps; dedup, tier split of texture chunks, part tagging.
- `copy.rs`: copy store frames into an install by part and tier (`base.nfsh`, `en.nfsh`, ...), or an install's whole files into a smaller one; what that copy writes, before it does (`planned`).

## Renderer (`crates/render`)

- `src/lib.rs`: crate root, exports.
- `build.rs`: compiles `shaders/*.wgsl` to SPIR-V with naga at build time.
- `shaders/zone.wgsl`: zone meshes; texture, normal map, sun, baked sky light (`ambient_of`, local probes `local_of`), Heat's water (`water_shade`'s film and puddles, `pooled_shade` for the road's decals and manholes, hidden under `WaterColor` (scene.rs `DecalWet`), `wet_shade` for ordinary surfaces, `Light::wet` in `eye.w`'s fraction), the sun's shadows (`sun_shadow`; their map drawn by `vs_shadow`, `fs_shadow_cut`), verges blending into the ground (`verge_shows`, `ground_height_under`) and lamp lighting, into the light buffer; the pass after (`vs_post`, `fs_post`; the sky drawn before it): the sea where it is nearer than the scene, or past it where the scene drew nothing (`sea_at`: its mask's red and blue, `SEA_SHOWN`; `ripple`, `SKY_FAR`), fog (`fogged`, `fog_of`, its colour `fog_colour`), tonemap, grading, once a pixel; then the shore's waves over it, blended (`vs_shore`, `fs_shore`; `Shading::Shore`, zone.rs `Pass::Shore`, recorded by `ZoneRenderer::post`).
- `shaders/particles.wgsl`, `src/particles.rs`: particles over the graded frame, one instanced draw of camera-facing quads or streaks, depth-tested (`Particles`: `upload` outside rendering, `record`; `Particle`).
- `shaders/sky.wgsl`: panorama over gradient, sun disc.
- `src/gpu.rs`: instance, device, allocator.
- `src/resource.rs`: buffers, images, the light buffer's format (`LIGHT_FORMAT`), offscreen target (`Target`, `render_layered`) (RAII).
- `src/swapchain.rs`: window swapchain.
- `src/frame.rs`: `FrameLoop`, frames in flight, GPU timing, presenting; `Layers`, the scene's light and depth, and the two renderings (scene, then the pass after, sky and text).
- `src/camera.rs`: Frostbite world space to Vulkan clip, reversed infinite depth.
- `src/cull.rs`: placement boxes, view culling (`Frustum`, the sun's slices `Frustum::ortho`), LOD and screen-area selection.
- `src/scene.rs`: CPU-side zone packing; the ground's and far ground's draws (`add_ground`, `add_far_ground`); vertex, index and instance buffers, draws per section; a pieces mesh split by part, its instances placed nowhere (`build`, `HIDDEN`, `Scene::debris`);
  `place` adds one more model (the car), `place_again` draws one placed once more from the same vertices; `zones`, `part`, `lights_by_zone`, `only_used`: a scene split by zone (`Scene::zones`, set by `streaming.rs`'s `owners`); `look` and `car_look`, how a material is drawn (a cop's bulbs `CopLight`, their glow by vertex colour; its bar's glass not drawn, `car_light_bar_glass`; windows `Glass`; verges blending into the ground `TerrainBlend`, `TERRAIN_BLEND`; two-layer surfaces `TwoLayer`, `TWO_LAYER`, their layers' coordinates `two_layer_uvs`; freeway signs' words over their panels `Lettered`, `LETTERED`, zone.wgsl `lettered`; wet asphalt's dirt `Dirt`, `WETNESS`; the helicopter's rotor blurs `Blend`, its slow-motion blades not drawn, `rotor_slow_motion_blur`; tyres `Tyre`, by their metal map and normal map (`section_maps`); paint `Livery`, its type's row and its flakes, `CAR_PAINT_FLAKES`; zone.wgsl `car_paint`, `flakes`).
- `src/zone.rs`: draws a `Scene`, a `Part` a zone with its own buffers (`part`, `part_bytes`), what is in none (the cars) first in `parts` and drawn last; opaque, ground, cutout, decals, then windows (`fs_glass`); moves an instance (`move_instance`, or a part's, `move_in`); what breaks put away or tipped (`fell`) and its pieces drawn (`Shard`, `shards_held`, `place_shard`); the sun's shadow map before the scene (`shadows`, `record_shadows`, `shadow_pipeline`; `Light::shadows`, bound in the lamps' set with `TimesOfDay`); the pass after it (`post`);
  zones that come and go: made on a thread (`ZoneMaker::make`), taken in a piece a frame (`advance`, `upload_moves`), dropped (`drop_zone`, `Trash`).
- `src/pieces.rs`: a coming zone's upload cut into pieces of staging memory (`Pieces`, `Piece`, `PIECE`); `Fill`, what fills buffers and images, at the load or streamed.
- `src/lamps.rs`: the zone's lights for the shader (`Lamp`) and the grid over x and z
  listing each cell's lights (`grid`), then their IES profiles (`Profiles`); the moving lights after them (`with_moving`), moved by `ZoneRenderer::move_light`.
- `src/sky.rs`: sky upload and the one-triangle draw.
- `src/shadow.rs`: the sun's shadow slices (`cascades`: `CASCADES`, `ENDS`, `TILE`, `tile_corner`; casters culled to each slice's outline, `Cascade::holds`; the far slices drawn in turn, `schedule`) and what the shaders read of them (`Shadows`).
- `src/sea.rs`: a scene's sea (`Sea`: Heat's plane and map, its textures' partitions: tint, ripples, mask, the shore's frames and foam) as the post pass reads it (`words`), bound by `zone.rs`'s `Maker::sea`; its ripples' clock `ZoneRenderer::set_clock`, set by `view.rs`'s loops.
- `src/grade.rs`: the times' grading LUTs as one texture array for the shaders.
- `src/fog.rs`: the times' fogs and baked sky light as the shader reads them (`Fog::of`, `with_sky`, `with_probe`, the local light grid's place `with_local`), beside the lamps; their sky gradients as one texture array (`gradients`).
- `shaders/text.wgsl`, `src/text.rs`: text over the frame; a font rasterized into an atlas
  (fontdue), lines laid out into glyph quads (`Glyphs::layout`, `Label`), drawn with a shadow; solid lines and boxes before it (`Shape`, cut to a `clip`).
- `src/rime_layout.rs`: Heat's screens laid out, without the GPU: anchors, stacks, fitted sizes, transforms in 3D and the view of a screen seen in depth (`Place`, `View`), texture modes, fills, masks, meters, letterboxes (`layout`, a `Drawing` of `Quad`s and the `Mask`s they show through; `Assets`, the texture sizes and white textures it needs; a minimap's tiles, route and marks: `Minimap`, `Tile`, `Mark`).
- `shaders/rime.wgsl`, `src/rime.rs`: those quads drawn, a pipeline a blend mode, the masks in a storage buffer a frame in flight (`Rime`: `new`, `record`, `add` and `remove` a texture between frames; `is_white`); its pipelines by `text.rs`'s `overlay_pipeline`.
- `src/text_effect.rs`: a font effect's script (`ui/fonts/effects/*`) run on a glyph's coverage (`Effect`: `parse`, `draw`), without the GPU.
- `src/rime_text.rs`: the screens' texts, without the GPU: fonts, lines, alignments and fits, glyphs made on demand and where their texels go in the buffer (`Fonts`: `add`, `size`, `place`, `end_frame`).
- `tests/draw.rs`, `tests/sky.rs`: real-device draws (lavapipe or GPU) with pixel readback.

## Scripts and bench

- `.local-ci`: the checks every PR passes (fmt, syntax, results.tsv, overview numbers,
  clippy and tests on Linux, clippy and a build for Windows, `disk.sh prune`).
- `scripts/cargo-windows.sh`: cargo for Windows (`x86_64-pc-windows-gnu`) from Linux, into
  `target-windows/`; `scripts/zig-windows-cc.sh` is its C compiler and linker, through `zig cc`.
- `scripts/cargo-msvc.sh`: Windows-host cargo from WSL (the old setup; unused on the devbox).
- `scripts/disk.sh`: build-folder disk use against budgets; prunes old releases' media.
- `scripts/progress.py`: writes or `--check`s the generated blocks of `docs/OVERVIEW.md`.
- `scripts/progress_page.py`, `progress_page.html`: build the progress page.
- `scripts/publish-progress.sh`: build the page and publish it to Cloudflare (the Worker `nfsh`).
- `bench/baseline.sh`: release build, fly a camera path RUNS times, median frame-time row.
- `bench/game.sh`: the whole game timed: free drive, chase, race with cops (traffic, streaming), soak legs' load and frame-time rows, `MINUTES`, `ROUNDS`.
- `bench/window.sh`: the game played in a window by injected keys and gamepad, sandboxed off the desktop (menu, safehouse, drive, pause, race, pursuit, quit): the steps and their checks `bench/window.py`, the pad `bench/window_pad.c`; screenshots in `~/.nfsh/window/shots`.
- `bench/soak.sh`: the crash check's three legs (day with the clock and weather running, a night chase from heat 5 in a downpour, a race in the rain), `MINUTES`, `SEED`.
- `bench/history.sh`: history views with each release since 0.10.0.
- `bench/media.sh`: gallery and film media, headless, for a release (`TAG=` builds it in a worktree).
- `bench/paths/*.path`: camera paths (speedway = zone 495, garage-drive recorded from Heat, beach = zone 576).
- `bench/history-views.txt`, `gallery.txt`, `films.txt`: view and shot lists for the page.
- `bench/results.tsv`: measurements (who, release, metric, value, source), charted on the page.

## Docs

- `docs/OVERVIEW.md`: the tour; architecture, process, generated numbers.
- `docs/FORMATS.md`: our description of Heat's formats; the readers follow it.
- `docs/DECISIONS.md`: dated decisions with reasons.
- `docs/INVENTORY.md`: what the install holds (`nfsh inventory`).
- `docs/SIZES.md`: what the store's bytes are (`nfsh sizes`).
- `docs/BASELINE.md`: frame times and loads against the original.
- `docs/BRIEF.md`: the spec. `CHANGELOG.md`: release notes.
