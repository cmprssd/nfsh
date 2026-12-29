# nfsh

A new engine for **Need for Speed: Heat**, written in Rust. The same game, looking the
same, but much smaller on disk, much faster and more reliable. It is written from
scratch: Heat's engine and code were never released.

It ships no game data. It reads the assets from your own copy of the game.

Status: it plays, but it doesn't look like Heat yet. The menus, HUD, map and garage are
plain text and lines where Heat has its own screens, and the light is still off;
[docs/FINISH.md](docs/FINISH.md), "Looks like Heat", is the list being worked on. Palm City
can be driven, with traffic, races, drift trials, police, progression, day and night, weather and
sound; the story isn't in it. On an Intel HD 630 a free drive runs at 59 ms a frame, against
114 ms for Heat at Low ([docs/BASELINE.md](docs/BASELINE.md), which says how the two
differ). The Windows build is cross-compiled, and this release's hasn't been run. The goal is in
[docs/BRIEF.md](docs/BRIEF.md).

## Use

To build for Windows from Linux (needs zig and LLVM), run
`scripts/cargo-windows.sh build --release`; it makes
`target-windows/x86_64-pc-windows-gnu/release/nfsh.exe`.

```
cargo run --release -- inventory "<path to Need for Speed Heat>"
```

prints, as Markdown, what the install holds: files by kind, how much of each archive is
still used after the patch, every superbundle's bundles and entries, and resource types
with their sizes. The owner's install is recorded in
[docs/INVENTORY.md](docs/INVENTORY.md); the formats are in
[docs/FORMATS.md](docs/FORMATS.md).

```
cargo run --release -- verify "<path to Need for Speed Heat>"
```

decompresses every entry and checks it against the sizes the tables list (Windows only
for now: it uses the game's own Oodle library from the install folder).

```
cargo run --release -- import "<path to Need for Speed Heat>" <store folder>
cargo run --release -- verify <store folder>
```

recompresses the data the install still uses into nfsh's own store (zstd; Windows only,
since it decompresses the game's blocks first), checks it entry by entry, and prints its
size. Verifying a store works anywhere: it needs no game files.

```
cargo run --release -- ebx <store folder> levels/mainlevel/staticworld
```

prints one ebx partition (an asset description) from the store as text: its imports,
then each object with its fields, structs and arrays spelled out. It also works anywhere.

```
cargo run --release -- ui <store folder> ui/hud/hud_eventcountdown_screen
```

prints one of Heat's screens as a tree: its elements, their layout, colours, textures and
fonts, its animations and its connections.

```
cargo run --release -- reindex <store folder>
cargo run --release -- level <store folder>
cargo run --release -- level <store folder> 495
```

`reindex` lists every partition's GUID in a store made before 0.6.0 (new imports do it
already). `level` then prints Palm City's level graph: the bundles it loads and its 232
streaming zones, or, given a zone, every mesh that zone places and where. Given `X,Z`, it lists the zones
that hold that point; the first call reads every zone and keeps their extents in the
store, so later calls take about a second.

## License

GPLv3 (see [LICENSE](LICENSE)). Need for Speed is a trademark of Electronic Arts; this
project is not affiliated with or endorsed by Electronic Arts or Ghost Games.
