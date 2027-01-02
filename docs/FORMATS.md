# Heat's data formats

Our own description of the files in a Need for Speed: Heat install, worked out by
reading them; the readers in `crates/frostbite` follow it. Numbers are big-endian unless
noted. Nothing here is copied from EA code or tools.

## Install layout

```
Data/                       the game as shipped
  layout.toc                superbundle list and install packages (signed DbObject)
  Win32/<superbundle>.toc   table of contents: bundles and chunks
  Win32/<superbundle>.sb    the bundles themselves (entry lists, not asset data)
  Win32/configurations/superbundleinstallpackage{,2}/cas_NN.cas   stored asset bytes
Patch/                      every later update, same layout
```

`Patch/` superbundles list only what changed. A patched bundle replaces the `Data/`
bundle with the same name, and a patched chunk replaces the chunk with the same id;
everything else still comes from `Data/`. Patched entries may point back into `Data/`
archives.

## Signed files

`layout.toc`, every `.toc` and `initfs_Win32` start with the magic `00 D1 CE 01` and a
0x22C-byte header holding a signature. The body after it is plain (not encrypted).

## DbObject

A tagged binary tree used by `layout.toc` and `chunkmanifest`. Each value is a type byte
(low 5 bits the type; bit 7 set when the value has no name), a NUL-terminated name, then
the payload:

| type | payload |
|------|---------|
| 0x00 | end of the enclosing list or object |
| 0x01, 0x02 | list, object: LEB128 byte size, then values |
| 0x06 | bool (1 byte) |
| 0x07 | string: LEB128 length including the NUL |
| 0x08, 0x09 | int32, int64 (little-endian) |
| 0x0B, 0x0C | float32, float64 (little-endian) |
| 0x0F, 0x10 | GUID (16 bytes), SHA-1 (20 bytes) |
| 0x13 | blob: LEB128 length |

`layout.toc` has `superBundles` (objects with a `name`) and
`installManifest.installChunks` (objects with a `name` such as
`configurations/superbundleinstallpackage`). An install chunk's position in that list is
the package number in a cas reference.

## Cas references and locations

A cas reference is one word: byte 2 is 1 for `Patch/`, byte 1 the install package, byte
0 the archive number (`cas_NN.cas`). A location is a reference, an offset and a stored
size. The stored bytes are compressed blocks, each with an 8-byte header (decompressed
size u32, codec u16 `0x1170` (Oodle in Heat's files), stored size u16), with no gap
between entries.

## Stored blocks

An entry's stored bytes are a chain of blocks that ends exactly at the location's size.
Each block is an 8-byte header and a payload:

| field | |
|-------|--|
| decompressed size | u32, 1 to 0x10000 (the top byte, flags in other games, is always 0) |
| codec | u16 |
| stored size | u16, the payload's length |

| codec | payload |
|-------|---------|
| 0x1170 | Oodle, decompressed with the install's `oo2core_6_win64.dll` |
| 0x0070, 0x0071 | stored as is: as long as the decompressed size; for a full 0x10000-byte block the stored size field wraps to 0 |

No other codec appears in the first 256 MiB of the archives sampled, and `nfsh verify`
finds none in any current entry. An ebx or res entry decompresses to exactly its listed
size. A chunk entry in a bundle stores only the chunk's blocks that cover its logical
range: from the 0x10000 boundary at or before the logical offset to the offset plus
the logical size, so it decompresses to `offset % 0x10000 + size` bytes. For a texture,
that is the last small mips of the chain; the whole chain is a superbundle's chunk
(see "Textures"). All 1,317,687 distinct entries of the owner's install (31.5 GiB stored, 65.4 GiB
decompressed) pass these checks.

## Table of contents (`.toc` body)

Twelve words, offsets from the start of the body:

| word | meaning |
|------|---------|
| 0 | bundle hash table (lookup by name; not needed for a listing) |
| 1, 2 | bundle records, bundle count |
| 3 | chunk hash table |
| 4, 5 | chunk records, chunk count |
| 6, 7 | unknown (equal to word 9 in every file) |
| 8 | name table |
| 9, 10 | chunk locations, their length in words |
| 11 | 0 in `Data/`; small numbers in `Patch/` (meaning unknown) |

A bundle record is 16 bytes: name offset (into the name table), size, offset (u64) of
the bundle in the `.sb`. A chunk record is 20 bytes: the chunk id, then a word whose top
byte is a flag (always 1) and whose low 24 bits index the location words, where the
chunk's location is three words: cas reference, offset, size.

## Bundles (`.sb`)

A bundle starts with eight words: offset of the binary bundle (0x20), offset of the
location records relative to it, offset of the location flags, entry count, three
copies of the binary bundle's end, zero.

The binary bundle is a size word, then (offsets from after the size word):

| field | |
|-------|--|
| magic | `9D798ED6` |
| total, ebx, res, chunk counts | total = ebx + res + chunks |
| string table offset, metadata offset, metadata size | |
| SHA-1 × total | entry order: ebx, res, chunks; each of the entry's stored (still compressed) bytes in its archive, but for a chunk with a logical offset, of the whole chunk's (the copy its `.toc` lists) |
| ebx × ebx count | name offset, decompressed size |
| res × res count | name offset, decompressed size |
| res type × res count | hash of the type name (below) |
| res metadata × res count | 16 bytes each (meaning not worked out yet) |
| res id × res count | u64 each |
| chunk × chunk count | id (16 bytes), logical offset, logical size |
| metadata | a DbObject (`chunkMeta`) |
| strings | NUL-terminated names |

The location records follow, one per entry in entry order, with one flag byte per entry
at the flags offset. Flag 1: a cas reference, an offset and a size; flag 0: an offset
and a size in the same archive as the entry before.

Resource type hashes are `h = h * 33 ^ byte`, from 5381, over the lowercased type name:
`Texture` is `0x6BDE20BA`. Names are confirmed only when the hash matches and the
assets carrying it fit the name.

## Ebx partitions

An ebx entry, decompressed, is one *partition*: typed objects (*instances*) with the
type descriptions they need, so it reads without any outside type database.
**Little-endian**, unlike the tables. Worked out on a few thousand partitions of
`levels/mainlevel`; everything below is checked on every ebx in the install (see the
end of this section). `frostbite::ebx` reads it, and `nfsh ebx STORE NAME` prints one.

Header (0x40 bytes):

| offset | field |
|-------:|-------|
| 0x00 | magic `0x0FB4D1CE` |
| 0x04 | meta size: every section before the strings; also where the strings start |
| 0x08 | the rest: meta size + this = the entry's size |
| 0x0C | import count |
| 0x10 | instance repeater count (u16) |
| 0x12 | exported repeater count (u16): every instance of the first this many repeaters has a GUID |
| 0x14 | how many distinct types the instances have (u16) |
| 0x16, 0x18 | type count, field count (u16) |
| 0x1A | names size (u16) |
| 0x1C | strings size |
| 0x20 | array repeater count |
| 0x24 | instance data size |
| 0x28 | the partition's GUID (16 bytes) |
| 0x38 | boxed value count |
| 0x3C | where the boxed values start, from the start of the instance data (the end, if there are none) |

Then, back to back from 0x40:

| section | each |
|---------|------|
| imports | 32 bytes: partition GUID, instance GUID (what this partition points at elsewhere) |
| names | NUL-terminated type and field names, the header's size in bytes |
| fields | 16 bytes: name hash, flags (u16), type index (u16), offset, second offset |
| types | 16 bytes: name hash, first field index, field count (u8), alignment (u8), flags (u16), size (u16), second size (u16) |
| instance repeaters | 4 bytes: type index (u16), how many instances in a row (u16) |
| *pad to 16* | |
| array repeaters | 12 bytes: offset, count, type index; the first is an empty array |
| *pad to 16* | |
| boxed value refs | 8 bytes each: where the value is from the boxed values' start (u32), its type index (u16), its kind (u16, the field kind codes below) |
| *pad to 16* | ends exactly at the meta size |
| strings | NUL-terminated; the first is the partition's own name (`levels/MainLevel/MainLevel`) |
| *pad to 16* | |
| instance data | the header's size; then the arrays and boxed values to the end |

Names are referenced by hash: `h = h * 33 ^ byte` from 5381 over the name as written
(the res type hash without lowercasing): `$`, a type's link to its base type, is
`0x0002B581`. A type's fields are a run of the field table, its base type first.

A field's kind is bits 5-9 of its flags:

| kind | | kind | |
|-----:|---|-----:|---|
| 0x00 | base type (`$`) | 0x0F, 0x10 | int32, uint32 |
| 0x02 | struct (value type), stored in place | 0x11, 0x12 | int64, uint64 |
| 0x03 | class reference (4 bytes) | 0x13 | float32 |
| 0x04 | array (4 bytes: an array record index) | 0x14 | float64 |
| 0x07 | string (4 bytes: an offset into the strings; 0xFFFFFFFF for none) | 0x15 | GUID (16 bytes) |
| 0x08 | enum (4 bytes) | 0x16 | 20 bytes, not worked out (1,570 fields, all `ExpressionFunctionTypeInfoAsset.DebugData`) |
| 0x09 | 8 bytes, not worked out (1,718 fields, all `VertexShaderFragmentAsset.SourceFile`) | 0x17 | resource reference (8 bytes: names a res by id) |
| 0x0A | bool (1 byte) | 0x19 | type reference (8 bytes) |
| 0x0B, 0x0C | int8, uint8 (0x0B not seen) | 0x1A | boxed value (16 bytes) |
| 0x0D, 0x0E | int16, uint16 (0x0D not seen) | | |

The integers come in signed/unsigned pairs: the widths are measured (the smallest gap
to the next field and the alignment of every offset, over every type in the install),
and the 64-bit pair names its sign (`Int64Value` is 0x11, `UInt64Value` 0x12).

Types use the same flags: 0x0063 for a class, 0x0045 for a struct, 0x0089 for an
array, 0xC10B for an enum, whose fields (flags 0x01E0) are its members.

**Instance data** holds the instances in repeater order, back to back with no
alignment between repeaters. Every instance of an exported repeater is preceded by
its 16-byte GUID. Each instance's stored bytes start at the next multiple of its
type's alignment (after the GUID, if any; the GUID moves with them). A type aligned
to fewer than 8 bytes does not store its first 8 bytes: its field offsets count from
8 bytes before its stored bytes, and it takes size − 8 bytes in the file. A type
aligned to 8 or 16 stores them all.

**Arrays** follow the instances at the next multiple of 16 that leaves 4 bytes after
the last instance (end + 4, aligned to 16): the header's instance data size ends
there. An array record's offset counts from there to its first element; the element
count is stored in the 4 bytes before. Record 0, the empty array, is shared by every
empty array field whatever its type, so a field's array type comes from the field,
not the record. Elements are the member field's kind, or the struct's size each.

A **class reference** is 0 for none, an import index with the top bit set
(0x80000000 | index), or an instance index plus one.

A boxed value field (kind 0x1A, 16 bytes) starts with the index of its boxed value ref
(0xFFFFFFFF: none); the value itself is stored at the ref's offset from where the boxed
values start (the header's 0x3C, from the instance data's start), as a field of its kind
would be. Worked out 2026-12-07 on interface defaults (an `InterfaceDescriptorData`'s
`DataField.BoxedValue`): floats (kind 0x13), int32 (0x0F), bools (0x0A), strings and structs (0x02) seen.

Checked on the whole install, 2026-10-31: every ebx in nfsh's store (725,119
locations, 2.57 GiB decompressed) has the magic, sizes that add up to the entry, field
ranges inside the field table, and sections that end exactly at the meta size; 14,338
have boxed values. The reader's store test then reads every value of every instance
(2,659,748 instances, 175,929,646 values, following structs and arrays) and finds the
rules above hold everywhere: each instance fits, each array count matches, each
internal reference lands on an instance of the field's class, each non-empty array
has the field's type, fields of known width fit their type without overlapping, and
0x14 and 0x3C mean what the header table says.

## Palm City

Palm City is `Win32/levels/mainlevel/mainlevel`. Its root partition,
`levels/mainlevel/mainlevel` (21.4 MB, in the bundle of the same name), holds one
`LevelData` and the road network (11,907 `RoadEdgeSegment`, 6,418 `RoadEdge`, 4,233
`RoadNode2`, 1,007 `RoadIntersection`), and references its sub-levels by name:
StaticWorld, GameSpatialData, GameLogic, RobotoGameLogic, Prototypes, GameCollectibles
and CinematicsProduction.

How the drawable world hangs together, read by `frostbite::level` and printed by
`nfsh level STORE [ZONE]`; checked on the whole city (see the end of this section).

**Sub-levels are bundles, linked by name.** A `SubWorldReferenceObjectData` or a
`ZoneStreamerSubWorldRod` has a `BundleName` string (`levels/mainlevel/worldart_zs_495`),
which is the bundle `Win32/<name>` (any case), and the bundle's root partition has the
same name. Following every such link in every ebx of each bundle, from
`levels/mainlevel/mainlevel`, reaches 2,034 bundles, six links deep:

- `mainlevel` links to 7 sub-levels; `levels/mainlevel/staticworld` (a `SubWorldData`)
  to WorldArt, TimeOfDay_Databases, InteriorLightmaps, DrivableSurfaces, WorldVista,
  WorldRoadDecals, BakingLights and WorldAudio, and to 3 layers by reference.
- The `worldart` bundle's root partition is empty; its rods are in another of its
  partitions, `overridenassets/<guid>_subworlddata` (a `ZoneStreamerEntityData` and 19
  `ZoneStreamerSubWorldRod`). Zones then link to further zones, regions
  (`worldart_zs_mainlevel_region_{common,city,jungle,rural}`) and their own lighting
  variants, so the 232 zones `worldart_zs_<n>` are reached at depths 3 to 6.
- `ZoneStreamerNotificationEntityData` has a `BundleName` too, but it names no bundle
  (`617`, `mainlevel_region_common`): it is not a link.

**Everything else is a class reference**, often an import into another partition,
found by its partition GUID (nfsh's store lists them, see below). A partition is often
copied into several bundles: 725,215 ebx entries hold 221,738 distinct partitions, and
of the 41,414 with copies, all but 7 keep one name and all but 236 the same bytes. The
level reader takes the copy in the level's own superbundle when there is one.

**What a zone places.** A zone's root partition holds a `SubWorldData` whose `Objects`
list is followed, recursively:

| object | what it places |
|--------|----------------|
| `StaticModelGroupEntityData` | its `MemberDatas`: each a `MeshAsset` reference and `InstanceTransforms` (exactly `InstanceCount` of them), under the group's `Transform` |
| `StaticModelEntityData` | its `Mesh` at its `Transform` |
| `ObjectReferenceObjectData`, `SpatialPrefabReferenceObjectData`, `LayerReferenceObjectData` | its `Blueprint` at `BlueprintTransform` |
| `ObjectBlueprint` | its `Object` (usually a `StaticModelEntityData` in the same partition) |
| `SubWorldData`, `LayerData`, `SpatialPrefabBlueprint`, `PrefabBlueprint` | each of its `Objects` |

A zone's `LayerReferenceObjectData` places its `_layer` partition's `LayerData`, which
holds the placed objects (`ObjectReferenceObjectData`, prefabs, lights, effects).

**What a car goes through** (read 2026-12-11). A placed object's blueprint says how it takes a
hit; a group member's `MemberType` names that blueprint's entity. Its `PartComponentData` lists
`HealthStates`: one for what stands for good, two or more for what breaks (a lamp: `Health` 100,
then 99.8, whose `Objects` are the crash's effect, its sound and the broken pieces, a
`DebrisClusterData` blueprint named `…_dc`). Its `RigidBodyData` has a `CollisionLayer`:
`RigidBodyCollisionLayer_StaticLayer` stops a car, `…_FastDebrisLayer` (hedges) only debris. An
`ObjectBlueprint` with no `RigidBodyData` at all collides with nothing (read 2026-12-28 over
all 232 zones: grass rows, cables, awnings, vents, shop windows, wall lights, decals and all that Heat
names `…_nc_…`, the speedway's fence panels; no road or building shell; none has the
`….physics` partition every solid mesh has), so a car goes through it: 23,030 placements. Of
Palm City's 275,550 placements 188,236 break or are on the debris layer: lamps, trees, benches,
bins and signs (`…_brk_…`, all but two meshes), fences (`fnc_…`), bushes, roof units and cables;
no barrier (`barr_…`) is. 173,948 of them break; the other 14,288 are only on the debris layer.
The shapes themselves (`….physics`) aren't read.

**What breaking sounds like** (read 2026-12-12). A broken health state's `Objects` hold what
replaces the part: an `ObjectReferenceObjectData` to the broken pieces' blueprint (`…_dc`), and
for some (trees) a `SoundEffectEntityData` whose `Sound` is a `SoundPatchConfigurationAsset`
and an `EffectReferenceObjectData` (`fx/nfs18/car/collision/fx_car_col_wood_l`). A lamp has
only the pieces. The pieces' blueprint holds a `DebrisClusterData` (its `Mesh`, `…_dc_mesh`,
of `CompositePartCount` parts with their `PartBoundingBoxes`; `PartHierarchy` with each
part's `LinearVelocity`, 6 m/s along z for a lamp's heads; `PushVelocityMul`,
`ActivationPushForceMul`; `RuntimeClusterLifetime`, 6 s) and a
`RaceCollisionSoundEffectSpawnComponentData` whose `CollisionSoundMap` (one per part in
`PartMaps`, and one for all) is a `RaceCollisionSoundMap`: `CollisionSound` (a patch
configuration), `CollisionSoundEffect`, `ContactSoundEffect` and a `Parent` map to inherit
from (the generated `csm_…_dc` maps name none themselves; their parent, as
`collisionsoundmapprop_metal_polesolid`, does). A patch configuration's first
`ReferencedData`'s `SoundData` is the wave asset it plays. nfsh takes the broken state's
sound, else the pieces' map's: of the city's 173,948 breaking placements 118,590 are heard
so, by 78 recordings (`propnewwave_…`, `destructibles_…`), all of which decode. The standing
part's bodies are `RigidBodyMotionType_Fixed` with `Mass` 0 (a lamp's on the debris layer);
the pieces' are dynamic, 1.7 kg each for a lamp. Nothing found says what speed a car
loses.

**What breaking leaves** (read 2026-12-13). The broken health state (`Health` 0) of a
breaking part holds, for a street lamp, only the `ObjectReferenceObjectData` to its pieces
(`…_dc`), placed with an identity `BlueprintTransform`: the whole object becomes its pieces,
nothing stands. The pieces blueprint's `DebrisClusterData` names its `Mesh` (a
`CompositeMeshAsset`, `…_dc_mesh` or `…_dc_01_mesh`), whose parts are already in place, so
each part drawn where the object stood looks as the object did. `CompositePartCount` and
`PartBoundingBoxes` (an `AxisAlignedBox` per part, in the mesh's space) give the parts; a
lamp has two, its head (0: x 0.05 to 3.2, y 6.8 to 7.5) and its post (1: y 0.07 to 7.2).
`PartHierarchy` is a tree in pre-order (`DebrisClusterPartInfoData`: `NumberOfChildren`,
`PartIndex`): the root (2 children) holds nothing, and each leaf its part's
`LinearVelocity` and `AngularVelocity` (a lamp's two: 0.71, -0.69, -0.13 m/s, no spin) and a
`SplitSpeedThreshold` (0.5). Also `PushVelocityMul` (1, 1, 1), `PushVelocityRndMul` (0),
`InitRotationRndMul` (1, 0, 1), `ActivationPushForceMul` (1), `MaxActivePartsCount` (5),
`RuntimeClusterLifetime` (6 s) and `DeactivatePartsOnSleep`. The pieces' rigid bodies are on
the fast debris layer, a lamp's head 2.5 kg and post 10 kg. Of the city's 173,948 breaking
placements, 169,827 break into pieces read so, by 766 pieces blueprints; the rest name pieces
with no `DebrisClusterData` that reads, or none.

**What breaking throws** (read 2026-12-13; `frostbite::emitter`). A broken health state's
`EffectReferenceObjectData` names an `EffectBlueprint` (`fx/nfs18/car/collision/fx_car_col_wood_m`
for a birch) placed by its `BlueprintTransform` in the object's space (1.5 m up the trunk,
unturned). The blueprint's `Object` is an `EffectEntityData` (`CullDistance` 150,
`MaxActiveInstanceCount` 8, as `QualityScalable…` structs of Low to Ultra) whose `Components`
are `EmitterEntityData`s: each a `Transform`, `StartDelay`, `SpawnProbability` and an
`Emitter`, a `ScalableEmitterDocument` partition whose `TemplateDataLow` to `…Ultra` name one
`EmitterTemplateData` (all four the same in the crash effects). The template holds the
emitter's `Lifetime` (how long it throws: 0.15 to 0.2 s for a crash), `MaxCount`,
`EmittableType` (`_Quad`, or `_Mesh` with a `Mesh`), `CameraSpace`, `Emissive`, `DebugName`
and its `RootProcessor`: a chain of processors linked by `NextProcessor`, each with an
`EvaluatorInput` (`EfOne`, `EfNormTime` the share of its life, `EfNormSpeed`) and a `Pre`
evaluator that scales its value. Spawn processors: `SpawnRateData` (`SpawnRate` a second,
`DistributeOverTime`), `SpawnSizeData` (`Size`), `SpawnSpeedData` (`Speed`),
`SpawnDirectionData` (its `Pre` a `RandomXYZEvaluatorData`, `MinX` to `MaxZ`;
`InheritSpeedAmount`), `SpawnPositionData` (a `SphereEvaluatorData` `Radius` and `Scale`, or
a `BoxEvaluatorData` `Dimensions`), `SpawnColorRandomData` (`Color0`, `Color1`, linear, up
to 2.5), `SpawnRotation…`, `SpawnAnimation…`. Update processors: `UpdateAgeData`
(`Lifetime` of each particle, `RandomLifetimeScale`), `GravityData` (`Gravity`, m/s² down;
-1.2 lifts dust), `AirResistanceData` (`DragFactor`), `UpdateColorData` (`Color`),
`UpdateTransparencyData` and `UpdateSizeData` (their curve), `UpdateCollisionData`
(`CollisionType` `_Bounce`, `Restitution` 0.4, `RestSpeedThreshold` 0.7),
`UpdateTextureCoordsData` (`BaseTexture`, an atlas such as `tx_dbr_woodsplinters_8x4_d`),
`UpdateClipScaleData`, `WorldWindData`, `UpdateVertexAnimData`. Evaluators:
`RandomEvaluatorData` (`Min`, `Max`), `PolynomialData` (`Coefficients` x·t³ + y·t² + z·t + w,
`ScaleValueX`, `ScaleValue`, `MinClamp`, `MaxClamp`). The birch's effect throws two dust
puffs (1 to 1.9 m, 3 s, rising, at most 0.17 opaque), ten wood chips and ten splinter meshes
(10.9 m/s back along the effect's -z, falling at 18 m/s², 2 s); its sparks are a mesh animated
by its vertices and its lens debris is `CameraSpace`. Around zone 495, 9,795 of 92,445
breaking placements start one of 11 effects that read; palm trees' also name
`NeutrinoEmitterEntityData` components (`fx/nfs20/prototype/emitters/neg_dst_mesh_…`, their
branches and leaves), not read. The textures the emitters name aren't in the store: the import
keeps no res for them.

**Objects only the zone's connections name** (read 2026-12-05). The `LayerData`'s
`Objects` list leaves some of the layer's objects out: in zone 494, 44 listed of 110
`ObjectReferenceObjectData`, the street lamps among those left out. The zone's
`SubWorldData` names them instead in its `PropertyConnections` (152 in zone 494, each
an import into the `_layer` partition): its interface routes each lamp's `Color` (105),
`Intensity` (30), `AttenuationRadius` (5) and one field not named yet (hash
-1962433601, 12) to them, the interface's values left null (set as the level runs).
The walk places every blueprint reference a connection's `Target` or `Source` names in
a layer the zone places, once, where that layer is placed, unless the layer lists it.

A `LinearTransform` is four `Vec3`: `right`, `up`, `forward` (the axes) and `trans`
(the origin), in the parent's space; a point (x, y, z) goes to
x·right + y·up + z·forward + trans. Placements in zones are in world coordinates
(zone 495, the speedway, sits around x 3,700-4,400, y 80-95, z 2,800-3,350); the zone
and group transforms seen so far are the identity. Composing a prefab's child into
its parent was checked by hand on zone 495 (a tube light inside a tripod prefab).

Checked on the whole city, 2026-10-31: all 232 zones walk with every reference
resolved, placing 259,999 meshes; counted once per zone, 21,015 `RigidMeshAsset` and
6,738 `CompositeMeshAsset`. With what only the connections name (2026-12-05): 275,550
meshes, 21,463 and 7,439. Lights are read ("Lights" below). Not followed yet (counted by `nfsh level`):
probe and emitter volumes, effects locators, sound locators, `ClothObjectBlueprint`
(87) and the zones' lighting (`DynamicEnlightenEntityData`).

- Every zone has four lighting variants, `worldart_zs_<n>_midday`, `_overcast`,
  `_sunset` and `_tealnight`: each a small bundle with the zone's precomputed global
  illumination (`StaticEnlightenEntityData`, a GI grid, and `worldart_radiosity/`
  textures).
- Meshes are `RigidMeshAsset` ebx whose geometry is a res (`MeshSetResource` names it
  by id) and chunks; textures are `TextureAsset` ebx with a `Texture` res (the header)
  and a chunk (the pixels). A zone's bundle holds most of the meshes, blueprints and
  textures it uses; the rest are in shared bundles (the regions).
- The ground is in two other places: the roads in the drivable-surface zones and the
  terrain in the root bundle (the next two sections).

**The zones' neighbours** (read 2026-11-16, by `Level::streamer`). Each streamer's
`ZoneStreamerEntityData` sits in an `overridenassets/<guid>_subworlddata` partition of its
parent bundle; the art zones' is in `levels/mainlevel/worldart`, the drivable surfaces',
the collectibles' and the vistas' streamers beside theirs. Its `Info`
(`ZoneStreamerInfo`) holds:

| field | what it is |
|-------|------------|
| `SubLevelPath` | the zones' bundle prefix, `levels/mainlevel/worldart_ZS_` |
| `BundleNames` | each zone's suffix (`"212"`, …, `"630"`), then the streamer's regions (`"Mainlevel_Region_Rural"`, …): 236 for the art zones |
| `BundleParents` | an index into `BundleNames` for each, its region |
| `ZoneInfos` | one per zone (232), in `BundleNames`' order: `Neighbours`, the indices (`Int16`) of the zones bordering it |
| `GridResource` | a res holding each zone's outline (next) |

The art zones form a staggered (hexagonal) grid: 148 of the 232 have six neighbours, the
rest, at the city's edges, three to seven. Zone 494's are 466, 493, 495, 521, 522 and 523,
one on each side, as their placements' extents show. 14 of the lists name a zone whose own
list doesn't name it back; the viewer takes a border either way.

**The zones' outlines** (read 2026-12-05, `zonegrid.rs`). The art zones' `GridResource`
is the res `levels/mainlevel/zonestreamer/worldart_zonestreamerasset` (46,120 bytes), all
little-endian:

| bytes | what |
|-------|------|
| 4 | the zone count (232: the zones with a neighbour list, not the regions) |
| 4 | the edge count, four per group (1,888) |
| 12 per zone | `f32` and `f32`, two distances (0 and 1,500 m for all but one zone, 400 and 1,100), and a `u32`, its groups of edges |
| 80 per group | four edges side by side: four x, four z, four dx, four dz, four 1/length; a lane past the zone's last edge has x = `f32::MAX` (3.4e38) |
| 24 per zone | not read |

A zone's groups follow the one before's. Its edges, each from (x, z) to (x + dx, z + dz),
close a polygon about 800 m across (zone 212's has six corners), stored in no particular
order or direction. The zones are in `BundleNames`' order: neighbours' outlines touch (all
but a few of the 1,252 listed borders: two 80 m near misses in the city, and the 614 to
630 zones', far-off pieces whose lists name zones kilometres away), and most of zone 494's
placements stand inside its own. `Streamer::along` takes the zones a route comes near
by them, as the game would stream them along it.

## Drivable surfaces

The roads, kerbs, bridges, car parks and their decals are not in the art zones: they
are 66 bundles `levels/mainlevel/drivablesurfaces_zs_<n>` (reached through
`levels/mainlevel/drivablesurfaces`, a `SubWorldData` whose two objects are imports),
each with `_midday`, `_overcast`, `_sunset` and `_tealnight` lighting variants like the
art zones'. A drivable zone's root partition is a `SubWorldData` placing
`RigidMeshAsset` roads (`worldassets_roboto/roads/…/rd_…_mesh`), manholes, bridges and
collision walls, walked exactly as an art zone is: all 66 walk with every reference
resolved, 11,836 placements (2026-11-01).

They lie on a coarser grid than the art zones: numbers 24 to 167 in rows of 14, each
about 1.4 km across (zone 123 places its roads between x 3,301 and 4,507, z 2,634 and
3,982), against the art zones' numbers to 630. Which art zones a drivable zone covers
is not stated anywhere found yet; the viewer takes, from all of them, the placements
whose origin lies within 150 m of the art zone's own (zone 495: 341).

**Road materials.** A material names its shader by reference (`Shader`, a partition
such as `shaders/world/roads/rd_drv_blendwithterrain`) and, beside its textures, sets
`VectorParameters` (each a `Vec4` `Value` and a `ParameterName`: a scalar in `x`, a
colour in `xyz`). The roads near zone 495 use six road shaders (counted 2026-11-01):

| shader | sections | what it draws |
|--------|---------:|---------------|
| `rd_drv_blendwithterrain`, `rd_drv_basesurface_wetness` | 84, 40 | the asphalt: `Tarmac_FG_Diffuse` and `Tarmac_BG_Diffuse` (clean and damaged layers, tinted by `Tarmac_Tint_FG`/`_BG`, tiled by `Tarmac_Tiling_FG`/`_BG`), `detailMask` with `detailColor1`-`5`, normals, shoulder and dirt layers |
| `rd_dcl_transparentdcl_lerp` (`shaders/world/roads/` and `wstroads/`) | 39, 53 | cracks, tar and road lines over the asphalt |
| `rd_dcl_transparentdcl_lerpnsmultiply` | 28 | tyre marks, rumble strips |
| `rd_dcl_transparentdcl_lerpbasecolor` | 5 | arrows and lettering |
| `rd_dcl_base_parallax` | 14 | manholes, with an ordinary colour texture |

The road textures are **unorm, with their channels packed**, not sRGB colour: the
asphalt's `drv_set5_clean_d` (4096², BC7) has a grey in red (mean 86 of 255), another
grey in green, a sparse mask in blue and alpha unused. **The grey is linear as it
stands** (worked out on 2026-11-06): both layer diffuses of all 88 asphalt materials in zone 495 are
`BC1_UNORM` or `BC7_UNORM`, while most ordinary diffuses are `…_SRGB`, and the shaders' programs
multiply the sample by its tint with no decoding, then write it to the G-buffer. So
the red's mean is 0.34, times the tint 0.57 is 0.19, before the detail colours.
**A decal's programs** (worked out on 2026-11-18 from all 183 programs of the three
`rd_dcl_transparentdcl_…` shaders in the level's shader database, "Terrain layers"
below; a store test in `frostbite::shaderdb` checks them). 29 write a colour (target
1): 12 of `…_lerp`, 9 of `…_lerpnsmultiply`, 8 of `…_lerpbasecolor`; the others
write only the normal and smoothness targets, or nothing. In all 29 the colour
texture is t3 and:

- **The colour** is its red times `lineColor` (default 1, so the red as it stands).
  Where wet it is darkened: raised to the power (A + 2.4)/2 and mixed toward that by
  min(0.8 r + A, 1), r a rain amount (a function of `WaterCycle`'s phase, 0 at its
  default 0) and A how deep a puddle is (a smoothstep of twice the water level, also
  from `WaterCycle`, over a height made of the shared noise, the vertex normal's slope
  and the normal map's blue scaled by t7's green). `…_lerp` then mixes it toward
  `WaterColor` (default 0.143, 0.134, 0.118) by the same smoothstep of ten times the
  depth, so a puddle 0.1 deep is water.
  Dry, at the defaults, it is the red times `lineColor`. `…_lerpnsmultiply` writes
  1 + coverage × (colour − 1), for a multiplying blend: it darkens what is under it.
- **The coverage** is the texture's **blue and alpha weighed by `alphaSelector`'s x
  and y** (default (1, 0, 0, 0): the blue), times `Opacity`, when the material turns
  on `diffuseRGBAOpacity` (a `BoolParameters` entry; off by default, the coverage is
  then the alpha), times (1 − the vertex's first input)^`vertexColorSharpener` when it
  turns on `VertexColorOpacity`. It is then scaled by a dirt term from t7's red
  (`Dirt_Height_…`) and, with `Splat_Mask_OnOff`, a splat mask in world space. Never
  the red or green: in `drv_cracks_decal_01_d` the red is a grey almost everywhere and
  the blue and alpha are masks (zero on 64% and 60% of texels); in
  `drv_l_roadlines_01_d` the red is near white (214) and the alpha the stripes (45%
  on). The skid marks' material sets `diffuseRGBAOpacity` and `VertexColorOpacity`
  true. nfsh draws the coverage so (without the vertex and dirt terms); on the
  speedway (zone 495) 77 of 130 decals turn `diffuseRGBAOpacity` on, 67 of them
  weighing the blue alone.
- **t7**, which no block binds, holds a dirt amount (red) and a puddle height scale
  (green). Programs 433 and 442, the last two read, are one program but for it: 433
  samples it at a fixed point, (0, 0), 442 at the mesh's first coordinates, with the
  decal's own textures at its second. Where the block binds another texture at t6
  (the noise then at t7), it is t8.
- The road G-buffer is packed unlike the terrain's: target 0 holds the normal (x and
  y, turned through one of the engine's matrices, picked per pixel) and the
  smoothness, from `Smoothness` (default 1) times the texture's green where the normal
  map's blue is over `SmoothTreshold`, plus the wetness, kept within 0.1 to 0.9;
  target 2's blue is `reflectance` (default 0.5) times the normal map's alpha, pulled
  toward 0.3 where wet. Everything is premultiplied by the coverage.

**Water on the roads** (read 2026-12-23 from the smallest G-buffer program of each shader
named here). 84 shaders of the level name `WaterCycle` (default 0) and use only its x, p:
0 dry, 1 in rain, 1.2 after ("Weather"). None names the `Smoothness_` the looks set beside
it, so that value draws nothing. The road, pavement, verge and ground programs share this:

- **The film** r = sat(min(2.375 p, 3.4 − 2.4 p)): 1 in rain, 0.52 after it. **The water's
  level** L = min(2.2 − 1.2 p, 1 + 1.695 (p − 1)), kept within 0 to `top`: `top` in rain and
  after it. (p is taken modulo 2.)
- **What it stands on** H = 0.01 + 0.98 sat(h + 5 (1 − n_y) + 0.4 s), n the mesh's normal,
  s = smoothstep(0, 0.6, g) of the green of `ut_naturalnoises_d` at the world's x and z ×
  0.03, h the surface's own height (below). The depth d = max(L − H, 0); a = smoothstep(0,
  0.5, d) and b = smoothstep(0, 0.1, d).
- **The colour** c is mixed toward c^((2.4 + a) / 2) by min(a + 0.8 r, 1). **The
  smoothness** gains 0.37 r + a, kept within 0.1 to 0.9. **The reflectance** goes to 0.3 by
  a, and **the normal** to the mesh's by b.

| shader | h | top |
|--------|---|----:|
| `rd_drv_basesurface_wetness` | 0.8 α (layers' height, the dirt's mixed in, − 0.57 (1 − mask blue)), α the mask's alpha through t < ½ ? 2t² : 1 − 2(1 − t)² twice | 0.62 |
| `rd_drv_blendwithterrain` | (layers' height − 0.492 (1 − mask blue)) × mix(1, mask alpha, road), mixed from the ground's by how much of the road shows | 0.4 to 0.62 by the same |
| `plot_drv_sidewalk_dirt_tint` | its normal map's blue | 0.62 |
| `verge_rgbs_n_2xrgbs_n_terrainblend` | 0.5 | 0.62 |
| `rd_drv_basesurface_lod1`, `drivablesurfaces_vistashader` | the bake's alpha squared | 0.62 |
| the ground (`defaultterrainsurfaceshader`) | its pages' second target's first value squared, 1 where level | 0.67 |

The asphalt's own smoothness is its layers' greens, mixed as the layers, times their normal
maps' alphas and `Smoothness_NEW` (2), less the `detailSmoothMult…` and `RoadTire_Tint_Smooth`
terms. Ordinary surfaces (`generic`, `bldn_simple`) keep their colour: only their
smoothness gains 0.3 (1 − |p − 1|) sat(n_y + 0.25).

**The road's decals** (read 2026-12-27) share the water: `rd_dcl_transparentdcl_lerp`,
`…_lerpbasecolor` and `…_lerpnsmultiply`, `rd_dcl_base_parallax` and `…_noopacity`, with h
their normal map's blue and top 0.62. `…_lerp` multiplies h by t7's green, which no block
binds; nfsh takes 1, as the two sibling shaders have no such factor and t7's red has to be
near 1 for the decal to show at all. `…_lerp` and `rd_dcl_base_parallax` then mix the
darkened colour toward `WaterColor` by b; the others have none. A decal's own smoothness is
its texture's green times `Smoothness`, 0 where the normal map's blue is not over
`SmoothTreshold`; a manhole's is its `SMD`'s red times `Smoothness_Variation` under the same
test (nfsh takes 0.3, as for pavements). `…_lerpbasecolor` writes no smoothness of its own;
nfsh gives it the other decals'.

Some permutations add rain rings
(`water_rainrings`, `IsRaining`), not read.

**Asphalt** (`rd_drv_blendwithterrain`, `rd_drv_basesurface_wetness`; worked out on
2026-11-01 from the material parameters, the textures and the shaders' programs).
A material names a clean (`…_FG_…`) and a damaged (`…_BG_…`) layer, each a diffuse
and a normal map at its own tiling, a `detailMask` for the road and, in some, a
`Noise`; a material that names no noise gets the shader's own,
`roadsurfaces/detailtexture/drv_road_detail_d`, which its parameter block binds (most
of the asphalt near zone 495 leaves it out). The textures:

| texture | channels |
|---------|----------|
| layer diffuse (`drv_set…_d`, BC1 or BC7) | red: the grey; blue: where `detailColor1` (damaged layer) or `detailColor2` (clean) shows |
| layer normal (`drv_set…_n`, BC7) | red, green: the normal; blue: a height (mean 0.55); alpha not worked out |
| `detailMask`, one per road set (`…/mask/rd_…_mask`, 1024², BC7) | an atlas of the roads' strips in the second texture coordinates (0x22): red, light with dark patches, where the clean layer shows; green, white on the road and grey off it; blue, white with dark lines along the wheel paths; alpha a noise |
| `Noise` (`drv_road_detail_d`, 4096², BC7) | red, green, blue: where `detailColor3`, `4` and `5` show, in the first texture coordinates as they are |
| `Shoulder_NH` (`roadside/drv_shoulder_n`, 2048 × 4096, BC7) | red, green: a normal; blue: where the road shows, an atlas of edge profiles across x, white with three black bands (0.375-0.5, 0.69-0.75, 0.94-1.0) with ragged edges; alpha white |

The vertices carry two colours: the first (0x1E) scales the layers' blue (green for
`detailColor1`, blue for `2`; its red is 0 on the road pieces checked), the second
(0x1F) the noise's three channels. The colour is, in order:

1. Each layer's grey times its tint (`Tarmac_Tint_FG`, `…_BG`), the coordinates
   times its tiling (`Tarmac_Tiling_FG`, `…_BG`).
2. The two blended: the damaged layer's height times the mask's red, less
   `Tarmac_Blend_Offset`, times `Tarmac_Blend_Contrast` × 10 (at least 1), plus
   `VertexColor_Blend_Offset`, clamped to 0 to 1 and smoothed (3t² − 2t³), is how much
   of the clean layer shows.
3. The five detail colours laid over it in turn, each as much as its amount above
   says: an overlay, darkening under a half (2ab) and lightening over it
   (1 − 2(1 − a)(1 − b)), so a colour of 0.5 leaves it as it is.
4. The wheel paths: the same blend of the mask's blue with `RoadTire_Blend_Offset` and
   `…_Contrast`, taken from 1, scales the colour by 1 + w(2 `RoadTire_Tint_Color` − 1).
5. `rd_drv_blendwithterrain` only (`rd_drv_basesurface_wetness` has no such step):
   blended into the terrain's colour where the road gives way to it. The shoulder is
   `Shoulder_NH`'s blue at the third texture coordinates (0x23) times
   `Shoulder_Tiling`, and 0 where the coordinates' x is outside 0 to 1; a permutation
   for vertices without them samples it at (0, 0). The dirt is the same blend as in
   step 2 of the mask's green times 1 − `Dirt_Height_Paint_Boost` times the layers'
   height (the two normal maps' blue, mixed as much as step 2's clean layer shows),
   with `Dirt_Height_Offset` and `…_Contrast`, taken from 1. With the first vertex
   colour's red r, the road shows max(shoulder, r) × (1 − dirt × (1 − r)), and the
   terrain the rest. The road pieces checked near zone 495 have r = 0 and the third
   coordinates' x between 0.03 and 0.97, so the shoulder's atlas sets the edge.
   The terrain's colour is sampled from its virtual texture at the pixel's world
   position (squared, as if it were stored with a gamma of 2); nfsh takes its own
   ground's colour there instead.
   `rd_drv_basesurface_wetness` lays a **dirt layer** over the road instead, before
   step 4 (worked out on 2026-12-19 from its 15 G-buffer programs): `Dirt_BG_Diffuse`
   (a colour texture, all three channels, a terrain gravel such as
   `t_terrain_desert_gravel_tire_01_d`) times `Dirt_Tint_BG`, and `Dirt_BG_Normal`
   (red and green a normal, blue a height), both at the first coordinates times
   `Dirt_Tiling_BG`. The dirt is the same blend with `Dirt_Height_Offset` and
   `…_Contrast`, taken from 1, of the mask's green g times 1 − `…_Paint_Boost` times
   the layers' height less the dirt's height times (1 − g), and times 1 − the first
   vertex colour's red. The colour is mixed toward the dirt's by it, and the normal
   map's red and green toward the dirt's too (`Dirt_BG_SMD` mixes the smoothness and
   reflectance the same way; nfsh draws neither). On a road the mask's green is
   white, so the dirt shows only in its cracks, where the layers' height is low. The
   shader's defaults: the tint and tiling 1, the offset, contrast and boost as
   `rd_drv_blendwithterrain`'s.
6. Clamped to 0.04 to 0.5, the terrain's share too (`rd_drv_basesurface_wetness`
   clamps to 0.04 to 0.4).

Besides these, the shader darkens it when wet ("Water on the roads" below) and for
occlusion, and adds the normal maps. The **occlusion** (read 2026-12-23) comes after the
detail colours, before the dirt and the wheel paths: with x and y the layers' normal
map's red and green as stored (after the shoulder is joined to them), o = 16 x y (1 − x)
(1 − y), 1 where the map is flat; the same blend (offset `OccShadow_Range_A`, contrast
1, the bias) of o, or 1 − `OccShadow_Opacity_A` where that is more, multiplies the
colour. Of 459 road materials naming them 431 set the opacity 0, like the default; 28 set
0.172 with a range of 0, which darkens only where o is under 0.08: 0.05% of the texels
of their layers' maps (`drv_set5_clean_n`, `…_medium_damage_n`), by 15% at most. Not drawn.
The two layers' red and green are mixed as much as step 2's clean layer shows. In
`rd_drv_blendwithterrain` the shoulder's red and green (`Shoulder_NH` at the third
coordinates times `Shoulder_Tiling`, with no test of x, unlike its blue; at (0, 0)
without them) are then joined to them while still stored as 0 to 1: with l the
layers' and s the shoulder's, the vector (l + s, 3 (1 − s·l)) made unit length, and
its x and y unpacked (× 2 − 1) as a normal map's red and green. Flat maps give
−0.03 on both, and a layer's slope comes out about 0.6 as steep as on its own. The
third component is made 1 − xy rather than √(1 − x² − y²), then the whole turned by
the vertex's frame and made unit length, mixed from the vertex normal by
`Overall_NormalIntensity_VE` (1). nfsh draws the normal maps that way (red and green
as in "Normal maps" below, the third component as on every map); the wet look as below.

A parameter block's constants (between its third and fourth offsets) are records of
60 bytes: the constant's name (32 bytes, zero-padded), its name hash, a slot word,
its component count (u32) and its default (four f32). The slot word is 0x10000 plus
one more than the constant's register in the program's second constant buffer: the
asphalt's `Tarmac_Tiling_BG` is 0x10001, register 0. A
material that leaves a constant out gets the block's default: for the asphalt,
`Tarmac_Blend_Offset` 0.171, `…_Contrast` 0.880, `RoadTire_Blend_Offset` 0.502,
`…_Contrast` 0.880, `VertexColor_Blend_Offset` 0.214, `Dirt_Height_Offset` 0.216,
`…_Contrast` 0.815, `…_Paint_Boost` 0, the detail colours and `RoadTire_Tint_Color`
0.5, the tints and tilings (`Shoulder_Tiling` among them) 1.

## Terrain

Palm City's terrain is `levels/mainlevel/mainlevel_terrain_2048/mainlevel_terrain_2048`
(root bundle): a `TerrainData` ebx naming three res by id and listing its 39
`TerrainLayers` (each with mesh scattering, the grass and bushes). Worked out so far,
2026-11-01:

| res (type hash) | size | what |
|-----------------|-----:|------|
| `TerrainStreamingTreeResource`, `…streamingtree_win32` (`0x22FE8AC8`) | 5,957,625 | the quadtree and the chunk of every tile (below) |
| `VisualResource`, `mainlevel_terrain_2048` (`0x1CA38E06`) | 19,833 | the scattering: each layer's meshes (`sct_grass_…_mesh`) and their settings ("Scattering", below) |
| `TerrainLayerCombinationsResource`, `…layercombinations_win32` (`0xA23E75DB`) | 1,680,272 | each combination of layers and its shaders' names ("Terrain layers", below) |

**The streaming tree** is packed little-endian with no alignment; `frostbite::terrain`
reads it. Worked out on 2026-11-01 and checked on every heightfield (below).

The header is 0x7F bytes; of it only two counts are read: the tiles (u32 at 0x15,
8,253) and the nodes (u32 at 0x6B, 10,077). Then a depth-first **quadtree of nodes**
covers x and z from −8,192 to 8,192 m, down to 128 m leaves (6,968 of them). A node is
its bounding box (six f32: minimum x, y, z, then maximum; y is the height range) and an
f32, then a byte: 1 marks an empty node (the open sea; 50 of them) and ends it there,
29 bytes in all. Otherwise four more bytes follow (the first is 1 for the root and the
four 8,192 m nodes, which then carry 340 bytes: min/max height pairs, u16, for
1 + 4 + 16 + 64 cells; the second is 1 for every other node), and a last byte, 1 when
four children follow, in the order (0, 0), (1, 0), (1, 1), (0, 1) (x first). The tree
ends at `0x54083`.

Then **blocks**, each a kind (u8) and a length (u32) before its bytes, until a kind
of 0xFF with no length. Palm City has four, kinds 1 to 4 (1,335,460, 128,136,
3,836,271 and 1,063 bytes). Each is a header, then a quadtree over the world's square
(−8,192 to 8,192) in the tiles' child order, depth first. Every header starts with a
side (u32): 136 for kind 1 (a page's), 68 for kind 2 (a colour's), 256 for kind 3 and
137 for kind 4 (a heightfield's). Kinds 1 and 2 then give two more u32 that look like
an atlas of those squares, 30 across (4,096 × 6,144 and 2,048 × 2,048), not checked.
Kinds 2 to 4 were worked out on 2026-11-17; `frostbite::terrain` reads them and a
store test checks them:

- **Kinds 2 and 4 are outlines**, quadtrees with no data of their own. Kind 2: a
  0x34-byte header (68, 2, 2,048, 2,048, 2, the square as four f32 at 0x14, 54, 4,
  the node count, 32,021, at 0x2C, then 0), then 4-byte nodes: three flags (the first
  is 1 for the root and the four 8,192 m nodes, the second for every other node, the
  third always 0) and a byte that is 1 when four children follow. Every square is split
  down to 256 m; over the city it goes to 64 m (18,656 leaves) and in one 256 m square
  in the north-east to 32 m (128 leaves). Kind 4: a 0x28-byte header (137, 0, the
  square at 0x08, the node count, 341, at 0x18, then 0, 4 and 4), then 3-byte nodes
  (0, 1, and the children byte): every square down to 1,024 m. What either is for is
  not worked out.
- **Kind 3 is a surface map**: 4-bit values at 2 m over the land (`terrain::Surfaces`).
  A 0x24-byte header: 256, 0, the square at 0x08, the node count (797) at 0x18, how
  many nodes have a map (521) at 0x1C, and the depth (5). A node is a byte that is 1
  when it has a map, a second flag (not worked out), the map if it has one, and a byte
  that is 1 when four children follow. A map is a length n (u32), n bytes of rows,
  then each of its 256 rows' byte lengths (u16 each, summing to n). A row is
  run-length coded: two equal bytes and a count c stand for c + 1 of that byte, any
  other byte for itself, and it decodes to 128 bytes, 256 values, the low 4 bits
  first. Rows run along z and columns along x: value (r, c) of a map at (x0, z0) of
  size S covers from (x0 + c·S/256, z0 + r·S/256), with no border. Maps are on leaves
  only: 414 of 512 m (a value every 2 m) and 107 of 1,024 m (every 4 m); 163 hold a
  single value. After the tree, a table: a count (16) and that many u32, then a u32
  (128). **The values are the ground's physics materials**, and the table names them
  (worked out on 2026-11-17; `Surfaces::table`, a store test checks it): each entry
  is a material packed as the level's material grid packs one (`MaterialDecl`'s
  `Packed`), 0x80 in the low byte, the material in the next (`terrain::material`), an
  index into the `MaterialGridData` ebx's (`levels/mainlevel/mainlevel/materialgrid_win32`)
  `MaterialIndexMap` (140), which gives its row of `MaterialProperties` (123): race
  physics (`SurfaceType`, from `VstFast` to `VstFairlySlow`), tyre, debris and rim
  sounds. The trailing 128 is the grid's `DefaultMaterial` (material 0). The next four
  bits are 0, and the **top 12 bits are a modifier** (`terrain::property`, worked out
  on 2026-11-17, a store test checks it): another index into `MaterialIndexMap`, for
  a row with no sounds of its own. A `MaterialDecl` is a pair, as the fields holding
  one name it (`MaterialPair`, `GripWheelMaterialPair`): a material and what modifies
  it. The grid has 8 rows holding race physics alone (indices 8 to 11, 80 to 82 and
  97), and the ground's modifiers are always four of them: 81 (`VstFairlySlow`), 82
  (`VstSlow`, the swamp, sugarcane and sparse forest floor), 97 (`VstFairlyFast`, the
  asphalts and the quarry) and 10 (`VstMedium`, with `DemoteFromToiToNormal`, the
  plain grass and dirt). Their `SurfaceType` often differs from the material's own
  (the swamp is `VstFairlyFast`, its modifier `VstSlow`); which one the game drives
  on is not known. Across the store's 19,400 `MaterialDecl` values (in 9,020 ebx:
  rigid bodies mostly, vehicles, characters, wheels), the low byte is 0x80 with flags
  0x08 and 0x02 on some props, the four bits are always 0, and 327 carry a modifier,
  none a row with sounds: race physics, strength (`MaterialPropertyStrengthData`, the
  vehicles' damage) or, on the wheels, a tyre's row with no properties (its
  relations are in `InteractionGrid`). Palm City's 16, by the debris sound each
  names:

  | value | material | modifier | sounds | | value | material | modifier | sounds |
  |---:|---:|---:|---|---|---:|---:|---:|---|
  | 0 | 0x87 | 81 | dirt, beach | | 8 | 0x86 | 82 | sugarcane field |
  | 1 | 0x7D | 81 | grass, high | | 9 | 0x0E | 97 | asphalt |
  | 2 | 0x88 | 82 | dirt, swamp | | 10 | 0x7C | 81 | forest floor, bushes and ferns |
  | 3 | 0x55 | 81 | dirt, mud | | 11 | 0x7B | 82 | forest floor, sparse |
  | 4 | 0x80 | 97 | dirt, quarry | | 12 | 0x54 | 81 | dirt, sand |
  | 5 | 0x45 | 81 | dirt with stones | | 13 | 0x02 | 10 | grass |
  | 6 | 0x56 | 81 | forest floor, sparse | | 14 | 0x7A | 81 | forest floor, burnt |
  | 7 | 0x57 | 97 | damaged asphalt | | 15 | 0x04 | 10 | dirt |

  They fit the layers under them: at the texels of 600 128 m tiles, the heaviest
  layer is the burnt forest floor (6) under 99% of value 14, the forest floor (7)
  under 93% of 11 and 54% of 10, the mangrove sand (15) under 85% of 2 (the swamp),
  the grass (4) under 56% of 13, a road (8) the most often under 7. What was checked
  before the table was read:
  - every one of the 133,376 rows decodes to exactly 128 bytes; all 16 values occur,
    1 the most (19,289,697 of 34,144,256);
  - neighbouring values agree as often across a map's edge as inside it (95% between
    two columns), so maps tile with no border;
  - on 80 512 m squares, knowing the value cuts the uncertainty of the layer with the
    most weight in the tile's pages from 1.42 to 0.72 bits; read rotated or mirrored,
    every other way stays above 1.30. Some values follow one layer (14 lies on
    layer 6 everywhere, 8 on layer 13 82% of the time, 7 on layer 2 86%), others
    span several, as kinds of surface would.

**Kind 1 is the layer tree**, where each layer lies (worked out on 2026-11-01;
`frostbite::terrain` reads it and a store test checks it): a 0x38-byte header (0x88,
1, 0, 4,096, 6,144, 2, the world's square as four f32 at 0x18, then the node count,
21,429, and the record count, 37,033, at 0x28 and 0x2C), then a depth-first quadtree
of nodes over that square, in the tiles' child order, down to 32 m. A node is a zero
byte, its record count (u16), how many of them have a page (u16) and a zero u16 (7
bytes); with no records it is empty and ends there (2,740 of them). Otherwise its
records follow, then a zero byte and a byte that is 1 when four children follow.

A **record** is 31 bytes: the layer (u16; the layer's index, its bit in the
shaders' names and its place in the scattering, not its place in the `TerrainData`'s
`TerrainLayers`, which lists 39: "Scattering", below), the node's square (four f32: minimum x, z, then maximum), a byte
that is 1 when no node below lists the layer, a byte that is 1 when the layer has
**no page** at this square, and an 85-bit pyramid (11 bytes) of the cells of the
square the layer touches. A node's records are in ascending layer order. The root's
one record is layer 0, which no shader lists.

**The cell pyramid** (worked out on 2026-11-17; `LayerRecord::touches` reads it, a
store test checks it): bits, least significant first, for the square, then its 2 × 2,
4 × 4 and 8 × 8 cells, each level row by row (rows along z, as the pages): cell (r, c)
of the level with n a side is bit (n² − 1)/3 + r·n + c (offsets 0, 1, 5 and 21). Row
by row is the only order that fits: against the pages' nonzero texels on 400 tiles,
95% of the 8 × 8 bits agree, against 77% laid out as a Z-order curve and 73% column
by column.

- Every record has the square's bit, and the levels nest: no cell is touched whose
  parent cell isn't; 205 touched cells have no touched cell below them.
- A square listing a layer is touched by its parent's record of it, always (163
  records have a parent that doesn't list their layer).
- 2,773 of the 3,749 records with no page have all 85 bits.
- Against the pages (all 20,454 of them): a touched cell, grown by the pages' 4-texel
  border, has weight in the layer's page, all but 6 of about 930,000. The other way
  round, about 1% of the cells with weight inside are not touched (12,613 of the
  8 × 8 cells, 1,970 of the 4 × 4, 278 of the 2 × 2). Those are shared: on 400 tiles,
  none is in the tile's last (top) page, 77% are in its first, and the layer holds at
  most half the cell's weight in three quarters of them. So the bits likely mark where
  the layer shows, with some cells it shares with layers above it left out; the rule
  for which is not found (painting each layer over the last, with 255 as covered,
  fits no better).

**A tile's pages are its square's records that have one**: on all 6,972 tiles with a
node at their square, the page count (from the chunk's size, below) is exactly that
node's count of records with a page; the other 1,276 tiles have no node of their own
and no pages. The speedway tile at (3,712, 2,944) has pages for layers 2, 8, 9, 24
and 25. **The pages are in the records' (ascending) order**: each page's nonzero texels
match the cell pyramid (above) of its record best in that order on 4,516 of the 4,533
tiles of two to six pages; the other 17 are won by up to 10 of 85 bits. Before that
was known (2026-11-01): predicting each
colour texel (below) as the pages' weighted mean of their layers' diffuse colours,
on 150 128 m tiles whose layers all have plain colour maps, ascending order gives an
RMS error of 24.8 (in 0 to 255 units), the best order for each tile 21.8, the reverse
32.5; on the 108 two-layer tiles ascending is the better order 80 times. The model is
crude (painting each layer over the last instead fits far worse, 61), so this is
evidence, not proof.

Then, to the end, **the tiles**: a second quadtree over the same square, depth-first
from the root, in the same child order. It is not the node tree: it stops at 256 m in
some places and goes down to 64 m in others (108 tiles). A tile is a chunk's size (u32)
and id (16 bytes, an in-memory GUID: `store::guid_order` gives the id a bundle's chunk
list uses), a count (0 or 1) of further chunks with their size and id (20 bytes each),
a byte (always 0), and a byte that is 1 when the tile's four children follow. The root
and the four 8,192 m tiles have no chunk (size and id zero). The chunks are superbundle
chunks of `mainlevel`. A tile's first chunk is one of two kinds, told by its size
(k runs 0 to 16; 18,496 = 136 × 136, and the pages look like one-byte masks of that
size, likely a layer's weight each, not read yet):

- `42,231 + 18,496·k` bytes (7,618 tiles): a **heightfield**, 137 × 137 u16 first
  (37,538 bytes), then 2,381 bytes ("After the heights", below), then the pages and
  the colour below.
  Height is the u16 ÷ 32 m
  (the sea floor's 5 is the root's minimum, 0.156 m; the maximum 30,292 is 946.6 m);
  0 is a **hole** (the ground is left out: 64 tiles cut holes their parents don't
  have). Rows run along z and columns along x, with a 4-sample border: sample (r, c)
  of a tile at (x0, z0) of size S lies at (x0 + (c − 4)·S/128, z0 + (r − 4)·S/128), so
  a 128 m tile has a sample every metre. The border is the neighbours' own samples:
  across each of the 14,852 edges between two tiles of a size with heights, the nine
  columns (or rows) both hold, each one's last four interior, the edge and its four
  border, are alike (holes aside; checked on 2026-11-02), so a slope taken into the
  border agrees on both sides of the edge.
- `2,312 + 18,496·k` bytes (630 tiles): no heights, only the pages and the colour.
  A tile like this is drawn from its nearest ancestor's heights.

Both kinds end in the tile's **colour**: its last 2,312 bytes are BC1 blocks of a
68 × 68 image (sRGB-encoded), rows along z and columns along x like the heights, with
a 2-texel border: texel (r, c) of a tile at (x0, z0) of size S covers from
(x0 + (c − 2)·S/64, z0 + (r − 2)·S/64), so a 128 m tile has a texel every 2 m. It is
the ground's colour already blended from its layers: grass, earth, sand, the old road
beds and the sea floor's tint. Laid side by side, the leaves around the speedway meet
with no seams. A store test reads every tile's colour (2026-11-01).

The further chunk, when there is one, is the tile's **finer chunk** (below).

**The pages** (18,496 = 136 × 136 bytes each) are one layer's weight each, 0 to 255,
just before the colour, in rows along z and columns along x with a 4-texel border:
read like the colour, texel (r, c) of a tile at (x0, z0) of size S covers from
(x0 + (c − 4)·S/128, z0 + (r − 4)·S/128) (texel middles are assumed, as for the
colour; the heights' sample points would put them half a texel over, not
checked). On the speedway tile their means are 211, 88, 92, 9 and 118, so they
don't sum to 255 per texel; nfsh takes a layer's weight as its share of the sum
(2026-11-01, `terrain::Pages`). Which layer each is for: the layer tree, above.

**After the heights** (worked out on 2026-11-17; `terrain::height_bounds` and
`terrain::coarse_heights` read the first two parts, a store test checks them):

- 85 **height bounds**, a least and a greatest height (u16 each, 340 bytes): the
  tile's, then its 4, 16 and 64 blocks', each level row by row (rows along z), a block
  of 128/n cells a side (n blocks to a side) taking its samples from the first to the
  last inclusive, its edges shared with its neighbours, holes left out. They bound
  every height at the tile or below it, its finer tiles' and its finer chunk's too: 5,489 of the 7,618 heightfields' bounds are
  exactly their own samples', all hold them, and on 297 of 300 tiles drawn at random
  they are exactly the bounds of every height at or below the tile (the other three,
  128 m leaves near holes, are up to 22 units wider). The root and the four 8,192 m
  nodes of the node tree carry a pyramid of the same shape.
- **Coarse heights** (worked out on 2026-11-17; `terrain::coarse_heights` reads them,
  a store test checks them): 408 u16, five grids of 2 × 2, 3 × 3, 5 × 5, 9 × 9 and
  17 × 17 points, coarsest first, each row by row (rows along z), in the heights' units.
  A grid of n a side has a point every 128/(n − 1) samples from the border's inner edge
  (samples 4 to 132), the last one every 8 (the grid offset is the likeliest one, not
  proven: a search over offsets and spans fits about as well at 3 to 135). Each level
  is closer to the heights at its points than the last (on 300 tiles of 128 and 256 m,
  a median RMS of 686, 289, 109, 43 and 21 units). They are not the samples, and
  neither least-squares fits nor box or triangle filters of them: they **lean below**
  the ground.
  - a coarser level's value is at or below the next level's at the points they share:
    all but 11 of the 906,542 such points over every heightfield;
  - 87 values on 52 tiles are above the tile's greatest height, and 325,688 are below
    its least;
  - the finest level's distance from the heights grows with the tile's size (on tiles
    without holes, a median of 11 units on 128 m tiles, 36 at 256 m, 123 at 512 m, 337
    at 1,024 m, 1,215 at 4,096 m), with 88% to 100% of its points at or below them;
  - each level's bilinear surface lies under the next one's, to within 2 units, on 93
    to 94% of heightfields (the 9 × 9 one touches the 17 × 17 one: a median least gap
    of 0); on the rest, mostly tiles of 256 m and more, it rises above it, by up to
    about 290 units.

  Likely a conservative, simplified ground (for culling or a far level of detail), not
  confirmed.
- 35 × 35 bytes, rows of 35 along z (a point every 4 samples from the first, so
  point (r, c) is sample (4r, 4c)): 31 common values, ((k + 1)/2)² rounded for k from
  0 to 7 and up to 5% above it after (0, 1, 2, 4, 6, 9, 12, 16, 21, 26, 31, 37, …,
  235, 251, for k up to 30), a few others (59, 3, 128, 13, …: 0.3% of points) and
  0xFF. Not worked out; what was checked
  (2026-11-17, on 200 to 800 tiles drawn at random):
  - they follow the ground's **curvature**: against the largest |Laplacian| of the
    heights within 3 samples of the point, a rank correlation of 0.84 on 128 m
    tiles (0.69 at 1 sample, 0.78 at 2); laid out transposed it drops to 0.50, and
    shifting the points by 1 to 3 samples gains at most 0.001. Against a 4-sample cell's
    worst error from its corners' bilinear surface, 0.78; against the coarse
    heights' distance from the ground, at most 0.53;
  - but they are **not the heights' alone**: of points whose 9 × 9 samples are all
    one plane (on 300 128 m tiles), 73% hold 0, 11% 0xFF and the rest 1 to 16. 0xFF covers every
    hole, the cliff at the world's edge, and whole flat tiles (a strip of 17 at
    x 6,016 m, z −2,048 to 128 m, all at 52 units, and tiles of open sea): 3,170 of
    the 7,554 heightfields without holes have some;
  - neither the surface map nor the layers explain them: the tile's heaviest layer
    at the point cuts their uncertainty only from 3.27 to 3.11 bits;
  - at the points a tile shares with its parent, the parent's value is the same
    63% of the time, greater 32%, smaller 5%.

  Likely a per-patch level-of-detail or tessellation measure (roughness, with 0xFF
  meaning "always full detail" or "never"), not confirmed.

**The finer chunk** (worked out on 2026-11-17; `terrain::Finer` reads it and a store
test checks it on every tile) holds the tile's four quadrants at twice its detail:
6,133 tiles have one, from 64 to 512 m. In order:

- four **heightfields**, when it has them (601 tiles, 256 and 512 m): each one as a
  heightfield chunk starts, 137 × 137 u16 then the 2,381 bytes above (39,919 bytes),
  for a tile at the quadrant's square. Their even samples are the tile's at that
  quadrant: of the 2,404 quadrants, 2,365 agree on every sample, 37 within 2 units,
  and 2 differ only at holes.
- each quadrant's **pages** (18,496 bytes each), for the paged layers at the
  quadrant's square in the layer tree, ascending: on all 6,133 tiles the count is
  that sum, and on 12,510 pages compared each is the tile's own page for the layer,
  at that quadrant, at twice the detail (texels every half as far, the same 4-texel
  border; against the tile's page upsampled, a median RMS of 7 in 0 to 255 units,
  at most 30).
- four **colours**, when it has them (5,942 tiles): 68 × 68 BC1 each (2,312
  bytes), laid out as a tile's colour, for the quadrant's square; on 400 tiles drawn
  at random each matches the tile's colour at that quadrant (a median RMS of 3;
  a handful of quadrants differ far more, up to 107, not looked into).

The quadrants are stored in the reverse of the tiles' child order: (0, 1), (1, 1),
(1, 0), (0, 0). The chunk's size alone says which parts it has (`finer_layout`):
the four combinations of heightfields (4 × 39,919) and colours (4 × 2,312) leave
different remainders of 18,496 (0, 9,248, 11,708 and 2,460), and the rest is pages.
nfsh does not draw them yet.

**How it was checked**: a child's even samples are its parent's, at the child's
quadrant. Of the 7,602 parent and child pairs that both have heights, 7,477 agree on
every sample, 61 differ by at most 2 units (1/16 m) on a few dozen samples, and 64
differ only where one of them has a hole. The heights of every leaf also span exactly
its node's y range in the node tree. A store test checks the first rule on every pair.

**Where detail changes** (worked out on 2026-11-18; `Heightfield::edge` and
`terrain::edge_gap` read it, a store test checks it): a tile next to a larger one
shares its edge with only part of the larger tile's edge, at twice (or four times)
its detail. The tiles are made so the **finer edge lies on the coarser edge's straight
lines** when each leaf is taken at its finest, its finer chunk's quadrants when it
has heights there: taken that way, Palm City's leaf heightfields are 7,469 squares
of 64 to 4,096 m, and across their edges
- the 14,554 between squares of one size agree sample for sample (within 2 units);
- of the 278 between squares of two sizes (128 against 256 m, 256 against 512 m, a few
  128 against 512 m), every finer sample is within 2 units of the line between the
  coarser edge's samples either side (the shared ones of the samples) on 252, within
  5 units (0.16 m) on 24, and further on 2 (14.5 and 42 units, each at a single
  sample);
- 33 edges have a hole on one side and were left out.

So a crack where detail changes is at most a few units wide, and moving the finer
side's in-between vertices onto the coarser edge's lines closes it without changing
the shape. Taken at their own heights alone (the finer chunks left out), the 317
edges between sizes still agree at every shared sample (within 2 units), but on 125 the in-between
samples leave the line, by up to 94 units (2.9 m): on 95 of those the coarser tile
has a finer chunk whose heights match the edge sample for sample, and the 30 others
are off by 1 to 5 units, one by 42. What Heat itself does at those edges (moves the
vertices, draws a skirt, or only draws the finest detail there) is not known; the
data only shows that drawing every leaf at its finest needs nothing more.

**The ground height grid** (worked out on 2026-11-17; `terrain::GroundHeights` reads
it, a store test checks it) lies outside the streaming tree, in the level's ebx
`levels/mainlevel/default`: a `GroundHeightEntityData` whose `Data`
(`GroundHeightData`) holds `Data`, 4,096 u16, a `HeightSpan` (x 0, y 840.7628) and a
`WorldSize` (16,384). It is 64 × 64 squares of 256 m over the world's square, rows
along z and columns along x (square (r, c) covers from (−8,192 + 256c,
−8,192 + 256r)), each the **least height of the ground** in the square, as
x + v/65,535 · (y − x) m. Against the height bounds (above) of the smallest heightfield
of 256 to 2,048 m with a block at the square:

- all 407 squares whose least is the sea floor (0.156 m) read under 0.1 m (0 on most);
- 3,292 of the 3,305 others are within 0.1 m of their least (in grid steps, mostly
  within 1 on 256 m tiles and within 6 on 512 m ones), and `HeightSpan`'s y is the
  greatest of them (840.75 m, at (−4,352, −7,168)). Of the 13 left, a block of four
  squares at x 5,376 to 5,888 m, z 1,792 to 2,304 m reads 35.5 m where the ground
  is at least 44 to 61 m, and one at (0, −1,792) reads 14 m above it; none has a
  hole. Perhaps the grid was made from an earlier ground; not looked into;
- 384 squares are under no such block (4,096 m tiles and tiles without heights,
  mostly open sea); read the other way round (transposed or mirrored), the grid
  correlates with the bounds at 0.68 at best, against 1.000.

What reads it in Heat is not known (a cheap "how low can the ground be here" for
anything placed or flying above it is the likeliest).

### Scattering

The `VisualResource` (worked out on 2026-11-17; `frostbite::scatter` reads it and a
store test checks it against the ebx) lists the meshes each terrain layer scatters
over the ground: grass, bushes, flowers, rocks, twigs, lily pads. Packed, little-endian.

- A 0xC2-byte header, not worked out (it starts 1.0, 1.14, 1.24, 1.24, 0.7, then 128,
  2,560,000 and 716,800 as u32; later 64, 128, 60, 120 and eight u32 of 16 among
  others), then the layer count (u32, 31).
- Each **layer**: a count (u32) of scatter types, the types, then two bytes (0, 0;
  0, 1 after the last). Palm City's 31 layers hold 69 types; 11 hold none.
- A **scatter type**: the mesh asset's name (NUL-ended, e.g.
  `worldassets_roboto/vegetation/grass_robotograss/sct_grass_robotograss_01_mesh`),
  that asset's `MeshSetResource` id (u64), a u32 (nonzero on 22 types) and a zero
  u32, a byte that is 1 when three f32 follow (1, 1, 1 on 32 types, 1, 1, 0 on 12,
  not worked out), a zero byte, the identifier (u32, the type's place in the res
  from 0), then 173 bytes. Of those, at these offsets, f32 each: the density at the
  four quality levels Low to Ultra (0), five f32 (16; the first always 1), a byte
  (36), `MinScale` x and y (37), `MaxScale` x and y (45), two f32 (53),
  `ScaleRandomness` (61), `WindScale` (65), `Stiffness` (69), `Damping` (73), `Mass`
  (77), `WindWiggle` (81), `DissolveRangeRatio` (85), a byte (1 or 255, 89), 24 zero
  bytes (90; six f32, likely the six `Lod…DissolveDistanceFactor`s, all 0 in the ebx),
  then four of each for four levels: bytes (114), u32 (118, 1 or 2), bytes (134) and
  increasing f32 (138; 15, 20, 25, 30 most often, likely distances), then two u32 of 1
  (154), three bytes (162), an f32 (165, always 0.9) and four bytes (169).

**It is the ebx compiled.** The `TerrainData` ebx's `TerrainLayers` point at 39
`SingleTerrainLayerData`, each listing `MeshScatteringTypes`: 69
`TerrainMeshScatteringType` instances with field names. On all 69, the type with an
identifier carries exactly the ebx instance's values for each field named above. Each
non-empty layer's identifiers are one `TerrainLayers` entry's, in order, but at
another index: layers 1 to 16 are entries 2 to 17, 17 to 24 are 20 to 27, and 27 is
31. **The layers are indexed as the layer tree and the shaders index them**, not as
`TerrainLayers`: there are 31, as many as the layer tree uses (0 to 30), and they fit
each layer's textures (from the shaders): the road surfaces (layers 8 and 9) scatter
nothing, the forest floor (7) ferns and clover, the burnt forest floor (6) twigs, the
gravels (5, 13) rocks; read as `TerrainLayers` indices, layer 8 (a road) would grow
ferns. Every mesh is a `RigidMeshAsset` in the store whose `MeshSetResource` is the
type's id. nfsh does not draw them yet; where the scattering puts each mesh (the
density over a layer's weight, and the seed) is not worked out. Looked for on
2026-11-17: no ebx in the store uses a scattering settings type (the only ebx types
named like it are the layers' `TerrainMeshScatteringType` and particle ones), so the
header's values have no ebx source to match, and the tile chunks hold nothing besides
what is above. 557 of the terrain's decals (below) name a scatter mask shader, likely
where they keep the scattering off; placement itself is likely made at run time from the
layers' weights.

### Terrain decals

The terrain's decals (worked out on 2026-11-18; `frostbite::decals` reads them and a
store test checks them) are meshes laid on the ground: tyre tracks (1,771 of the 2,678),
dirt roads, rivers, ploughed and crop fields, sea weed, golf bunker edges, parking lots
and their lines, and on the roads cracks, gutters, manholes, skid marks and patches.
The `TerrainEntityData` in `levels/mainlevel/default` names them by id as its
`DecalsResource`: the res
`levels/mainlevel/mainlevel_terrain_2048/mainlevel_terrain_2048_levels/mainlevel/mainlevel/decals`
(type `0x15E1F32E`, 9,059,141 bytes, in `Win32/levels/mainlevel/mainlevel`). Packed,
little-endian.

- A header: an f32 (120), a u32 (0), a u32 (1) and a byte (0), not worked out, then the
  decal count (u32, 2,678).
- Each **decal**: five shader names (NUL-ended, empty for none), each a `ShaderGraph`
  ebx: the colour (`…_2D`, on all), nothing, the scatter mask (`…_ScatterMask`, 557),
  the displacement (`…_Displacement` or `…_Disp`, 1,650), nothing. Then its first
  index and its triangle count (u32 each), its vertices' bounds (six f32: least x, y,
  z, then greatest), a square of the same six floats, an f32, where its vertices start
  and their length in bytes (u32 each), and three bytes: 1 when its vertices carry a
  normal and a tangent (on all but the 84 parking lot decals), then 1 and 1.
  - The bounds' y range is **the ground's under the vertices**: on every 20th decal
    with normals, the heights of the ground at its vertices span it within 5 cm (on 300
    drawn at random, a median of 2 mm). On the 84 without normals it is empty, 1e20 to
    −1e20.
  - The square holds the bounds, with their y range, on a grid: 128 m on 2,637 decals,
    256 or 512 m on the rest; on 2,635 it is the smallest aligned square of 128 m or
    more holding them.
  - The f32 is 1/(n + 1): n is 100 on 2,223 decals, 10 to 500 on the others, the same
    for most decals of a kind (road cracks 125, manholes 130, the river 140, the gutters
    120); likely a draw order or priority, not worked out.
- The **geometry**: the vertices' length and the indices' length (u32 each, in bytes),
  the vertices (6,713,768 bytes), the indices (u32, 460,041 of them: 153,347 triangles,
  counting from each decal's first vertex), then 8 zero bytes. Each decal's vertices and
  indices follow the last one's.
- A **vertex** is 40 bytes with a normal and a tangent: x and z (f32; it has no y, the
  ground's height there is its height), the normal (four halves, the fourth 0), the
  tangent (likewise), u and v (f32), and four halves. Without them, 24 bytes: x, z, u,
  v and the four halves. The normal is the ground's: on 300 decals drawn at random, a
  median of 1° from the normal of the heights under the vertex (90% within 3.1°). The
  tangent is perpendicular to it (99% within 0.1°) and points along decreasing u. u
  runs across a track (0 to 1 or 2), v along it. The four halves are equal on 2,601
  decals (0 to 1, lower at a track's ends): likely its opacity.

**Each decal shader's textures** (worked out on 2026-11-18; `Decals::textures` reads
them and a store test checks them) are in the level's shader database ("Terrain
layers", below), found as the layers' are: by the hash of the shader's lowercase name
to its permutations, and from their parameter block the textures' name hashes, each an
ebx texture the store names. All 49 shaders the decals name are there, each with one
permutation; they bind 65 textures, in slots from 1 on with no gap. A colour shader
binds a diffuse or colour map and most a normal map, and many a shared noise
(`ut_naturalnoises_d`): `TS_Road_Cracks_01_2D` binds `drv_cracks_decal_01_d`, `_n` and
the noise; `TS_Decal_TireTracks_01_2D` (1,510 decals) binds `t_tiretracks_01_nha`,
the desert gravel's normal and diffuse, and `t_tiretracks_01_a`, likely the track's
mask; the parking lots bind `parkinglots` alone. A scatter mask shader binds one of
its colour shader's maps (the tracks' `_a` or `_nha`, the crop mask), but the
lawnmower tracks' binds none. A displacement shader binds its colour shader's maps
less the noise: the tracks' `_nha` (likely normal, height and alpha), the manholes'
`_d`, `_n` and `_smd`.

**How the programs use them** (worked out on 2026-11-18 from the 49 programs, one per
shader; `Decals::coverage` reads each program's coverage with `dxbc::output_sources`,
and a store test checks it). They are pixel shaders with no branches, and they write
**the targets the terrain's layer shaders write, packed the same way** (read on
`46M_46V__2d` and on the decals): target 0 holds the normal's x and the colour's red
and green, target 1 the normal's z, a value and the normal's y, target 2 the colour's
blue (twice) and a value, every target's alpha the coverage, and everything multiplied
by it (premultiplied). The normal is in the world's frame (x, up, z), stored as
½n + ½; the colour is stored as its square root. Programs writing a fourth target
(the layer shaders, the tyre tracks and the dirt roads) give it zeros and the
coverage. Target 2's value is **the smoothness** (worked out on 2026-11-18): the
layer shaders write each layer's SMD map's red there, weighted by the layer; the
decals with an SMD map write its red (manholes, crop fields, wet sand, erosion, the
river); the road cracks pull theirs toward 0.8 by their block's `wetSmoothness`
constant (with `wetSmoothnessBoost` added first), the only constants any of their
values is made from; and a mesh shader blending into the ground (one naming
`AOReducer_new` and the `virtualTexture…` constants) mixes its own smoothness toward
the value it reads back from the ground's pages. Target 1's value is stored as its
square root, like the colour; no constant names it. In the programs that fetch the
heightfield it comes from the ground's slope and a height map (a normal map's blue):
the tyre tracks write √(1 − min(50 (1 − n_y), 1) · h), h the larger of their two
normal maps' blues, n the ground's normal; the road cracks √(½ × their normal map's
alpha). Likely an occlusion term, not confirmed; the layer shaders make it the same way
("Shader programs", below). So the decals are drawn into the
ground's own layer targets, its virtual texture pages (which the meshes read back
through the `virtualTexture…` constants), not over the finished frame.

- **The coverage** (the alpha) is one channel of one of the shader's own textures
  (two on the sea weed and on the roads' asphalt, with the roadside mask's red), times
  the vertex's four halves' last (`v1.w`, so the halves are the opacity) on 36 of the
  49: on every colour shader but the parking lots and their lines and the white lines,
  and on the road decals' displacement shaders. The three tyre-track shaders share one
  mask, `t_tiretracks_01_a`, holding three tracks: `_01` reads its green, `_03` its red
  and `_04` its blue. Elsewhere it is the `_d` map's blue (road cracks, gutters,
  concrete tiles) or alpha (manholes, plough, erosion), a mask's red (crop fields, wet
  sand, white lines) or a normal map's alpha (river, golf bunker). The parking lots
  pick red, green or blue of `parkinglots` by the vertex (`v1.z`, through an indexed
  register, which `output_sources` does not follow) and paint a constant light grey;
  the lawnmower tracks' scatter mask writes a constant 0.6 and the crop fields' writes
  one minus the crop mask with a coverage of 0.
- **Textures no block binds** (worked out on 2026-11-18; `Coverage::supplied` tells
  them, a store test checks them): 20 programs read one or two slots just past their
  bound ones, which the engine supplies. Each is told by **the constant its
  coordinates are mapped by**, which the parameter block names ("Terrain layers",
  below): the one fetched (`ld`) at 16 texels around the point is **the terrain's
  heightfield** (`worldToHeightfieldUvTransform`; 9 programs: the tyre tracks, the
  lawnmower tracks, plough, sea weed, golf bunker, field edge, dirt road 02), the one
  sampled once **its global colour** (`worldToGlobalColorUvTransform`; 17 programs:
  the road decals, crop fields, erosion, both dirt roads, the golf bunker, the
  lawnmower and tyre tracks). The tyre tracks' program, with its block's constants in
  order as `cb1[0]` on: the vertex's second input (in clip space, by the constant's name) goes
  through `clipToWorldSpaceXzTransform` (`cb1[1]`) to the world's x and z, then
  through `worldToHeightfieldUvTransform` (`cb1[2]`) to heightfield texels; four
  bilinear fetches (four texels each, by hand) one `heightfieldPixelSizeAndAspect`
  (`cb1[0].xy`) either side along each axis give the height differences, scaled by
  its `zw`, and the normal is (dx, 2, dz) made unit length, as the layer shaders build
  theirs. The colour is sampled through `worldToGlobalColorUvTransform` (`cb1[4]`)
  and squared, as `GlobalColorSurfaceShader` draws it (sample, square, write);
  likely the tiles' colour ("Terrain"), not checked against it. The tyre tracks mix
  40% of their tinted gravel colour into 0.8 times it; the road cracks square that sample's
  colour and mix 29.5% of it into their grey. The layer shaders are supplied the
  same two and their masks (`46M_46V__2d`: t1 the heightfield, t2 the masks through
  `worldToMask0`…`2UvTransform`, t7 the global colour, squared, 40% of it mixed
  into its first layer's colour).
- **The road cracks**, as an example: the `_d` map's red is a grey (times 0.527), its
  blue the coverage, its green a value; the `_n` map's red and green are the normal,
  turned by the vertex's frame, and its blue a depth that, overlaid with the noise
  (`ut_naturalnoises_d` at a 500th of the position) and sharpened (×20 − 7), says
  where the crack shows its normal and darkens the grey. Skid marks 01 paint a
  constant colour through their mask's red.

nfsh does not draw the decals yet.

### Terrain layers

Worked out on 2026-11-01; `frostbite::layers` and `frostbite::shaderdb` read what
it takes to find each layer's diffuse maps, and a store test checks them.

**The layer combinations res** is an array of 2,468 entries of 0x58 bytes from 0x20
(the count, u32 at 8). An entry is seven arrays, each a count (u32) and an offset
(u64, from the res's start), then a u32. Arrays 1 to 6 point at 0x28-byte records
naming a shader (an offset (u64) to its name), each with two arrays of u16 layer
indices (a count (u32) and an offset (u64) each), then 8 bytes not worked out.
Array 4 lists the entry's `__2d` shader (282 different ones), array 1 its
`MaskScale2d` ones, 3 `GlobalColorSurfaceShader` and 6 a few `__3d` ones. A `__2d`
shader's first array is its layers: `…mainlevel_terrain_2048__46M_46V__2d__0`
lists layers 1, 2 and 6, the bits of its hex `46` (the name also sets bit 0 in 4
shaders; the array leaves layer 0 out, and nfsh goes by the array). The names (2,368 shaders, all also ebx `ShaderGraph`s with no fields)
come in two passes: `…__<M>M_<S>S__MaskScale2d__0` (2,080) and `…__<M>M_<V>V__2d__0`
(282), M being the set of layers as bits. The speedway tile's layers {2, 8, 9, 24,
25} are `3000304M`, and `…__3000304M_1000004S__MaskScale2d__0` exists.

**A layer's textures are in the level's shader database**, the res
`levels/mainlevel/mainlevel/shaderdb` (type `0x36F3F2C0`, 16,710,480 bytes), which
names every texture by the ebx name hash (`ebx::name_hash`) of its lowercase name
and every shader by the hash of its lowercase name:

- From 0x1C, 3,091 **parameter blocks** (the count, u32 at 0x18), back to back to
  0x3662EC, each a u64 size then six u64 offsets from the block's start. Between the second and third offsets
  are its textures, 16 bytes each: the texture's name hash, a slot (u32), 8 zero
  bytes. Between the third and fourth, its constants, 60 bytes each: the name (32
  bytes), its hash, a slot word, a count, and a default `Vec4`. A constant's register
  in its program's constant buffer 1 is its place in the list (2026-11-18): on the
  decals' and layers' blocks the slot words run from 0x10001, but blocks whose words
  start at 0x10026 have programs reading `cb1[0]` on all the same. The terrain's
  blocks name the transforms the engine sets (`clipToWorldSpaceXzTransform`,
  `worldToHeightfieldUvTransform`, `worldToMask<n>UvTransform`,
  `worldToGlobalColorUvTransform`, `heightfieldPixelSizeAndAspect`, `isOpaque`).
- At 0x367854, a count (4,154) and as many 48-byte records, then at 0x398338 the
  **programs**: a count (4,787) and as many 48-byte records from 0x39833C. A
  record is 16 bytes not worked out, then a GUID (the in-memory order, its first
  three fields little-endian) naming a bytecode res, `shaders/bytecode/<guid>`
  (type `0x0E2B02F7`; every one of the 4,787 is in the store), then 16 bytes
  (a small number, 1, 0, 1 in the first). The 4,154 records before them are the
  **vertex programs**, the same shape, their res too (2026-12-20); the two tables
  lie back to back.
- At 0x3D0810, 57,340 **permutations** of 176 bytes (the count, u32 at 0x3D0808);
  the u32 at 17 × 4 bytes in is the permutation's parameter block, the u32 at 28 its
  program, an index into the programs (the largest is 4,786), and the u32 at 20 its
  vertex program, an index into theirs (each pair's signatures match: the vertex
  program's outputs are the pixel program's inputs). The 5.5 KB between the
  blocks and the first table (from a count of 65, then what look like packed u16s)
  and the 828 bytes after the programs are not worked out, so nfsh takes the
  offsets as constants and checks the counts and every block and program index.
- At 0xD70550, the same 57,340 again, 32 bytes each, starting with the shader's name
  hash; a table at 0xF37BB0 lists each shader once (sorted by hash) with its first
  and last permutation.

A `__2d` shader's textures are its layers' diffuse, normal and SMD maps in slot
order, a group per layer in ascending layer order, with a texture shared by two
layers bound once (all 282 have one permutation, so one block): `46M_46V__2d` binds
`t_mega_grass_01` (layer 1), `t_field_base_03` (layer 2) and
`t_burnforestground_01`/`_02` (layer 6), and `t_vrg_wheelerdam_rock_02_n`, a detail
normal most of them bind. **A layer's own textures are those every `__2d` shader
with that layer binds, less those another layer accounts for**: a texture is dropped
when, in every shader with the layer, another of its layers binds it in all of that
layer's shaders (layer 6 is in 16 shaders, each with layer 1 or 4, so mega grass is
theirs, not 6's; the slot groups agree). 23 layers have their own textures: layer 1
is `t_mega_grass_01_d`, 2 `t_field_base_03_d`, 4 shares 1's, 8 `drv_set3_clean_d` and
`drv_set4_damage_d`, 9 `drv_set4_damage_d` and `drv_set1_full_damage_d`, 25
`t_gravel_test_01_d`; some layers have two diffuse maps (3: sand footprints and sand
waves; 13: forest slope and gravel). The road sets' `drv_…_d` maps are not plain
colour (`drv_set3_clean_d` averages a purple, 105, 57, 139): their red goes into the
colour and their green is the smoothness (`drv_set3_clean_d`'s red both), and no shader
reads their blue ("Shader programs", below). Layers 16, 17, 21 to 24, 27 and 31 to 38 have no
`__2d` shader (likely masks with nothing to draw); 30 has one but owns only the
shared detail normal.

**Each layer's normal maps** (worked out on 2026-11-02) are among its own textures:
every diffuse map with a scale has one named as it is with `_n` for `_d` (32 pairs
across the layers), sampled at the same scale in every shader with the layer. They
are BC1 unorm, 2048², the size and mips of their diffuse maps (BC1 sRGB), but for
the road sets' and the sand waves' (BC7). As on the meshes' maps ("Normal maps",
under Textures), red and green are the normal (their means within 0.06 of a half),
red along u and green along v *decreasing*: on all 17 BC1 maps the slopes' curl is
1.05 to 1.96 times smaller that way. Besides them most layers own a far detail
normal at a twentieth or less of their scale (`t_vrg_wheelerdam_rock_02_n`,
`t_terrain_mid_distance_details_n`, BC1 4096²), and SMD maps (BC1 or BC7, 512² to
2048²; 17 of them, in 29 layer and map pairs), whose red is the smoothness and green
scales the global colour. How the far detail is laid over a layer's maps, and what each
channel goes into, is under "Shader programs" below.

**Tiling is not a constant**: no `__2d` block has a `Tiling` (other shaders do); a
layer's tiling, tint and how the layers blend are compiled into the shaders'
bytecode. nfsh reads the tiling from it (below, "Shader programs").

### Shader programs

Worked out on 2026-11-01; `frostbite::dxbc` reads a program as far as finding the
scales a terrain shader samples a texture at, and `frostbite::layers` each layer
diffuse's primary scale, which a store test checks. `dxbc::output_sources` follows an
output back through the temporaries to the textures' channels (by the resource's
swizzle) and the inputs it is made from (2026-11-18, for the decals' coverage), and
`dxbc::read_constants` and `output_constants` the constants (`cb<n>[i]`) a read's
coordinates or an output are made from.

**A bytecode res** is a 32-byte header (u32s 1 and 1, the container's size, its
offset, 0x20, then zeros) and a Direct3D shader container (`DXBC`): its chunk count
at 28 and their offsets after it, each chunk a tag and a size. The `__2d` shaders'
programs (one each, 282 different ones) are pixel shaders of shader
model 5 with no reflection chunk: `ISGN` (`SV_Position`, `TEXCOORD0` in v1),
`OSGN`, `SHEX`. Their code starts by mapping v1 to the world position with a `mad`
by a constant, reading v1 swapped (`v1.yx`): `r0.xy` holds z and x, so the
coordinates read `r0.yx`, which is (x, z), with no swap between the two (worked out
on 2026-11-02). A texture's `t` register is its slot in the parameter block.

**Which axis is x** follows from the same programs. Each builds the ground's normal
from the heightfield, sampled at the world position mapped by a constant, as the
height differences along `r0.yx`'s first and second components on either side of up,
in that order: (first, up, second), Frostbite's (x, up, z). It turns its layers'
blended normal by that frame, so on level ground a normal map's red goes to x and its
green to -z. So a layer's u runs along world x and its v along world z, the
heightfield's columns along x as nfsh reads them ("Terrain"), and a normal map's
green is along -z, as its curl says (below).

**A layer's coordinates** are the world position times a literal (a `mul`, or a
`mad` adding a literal), or the position turned and scaled: one axis a `mad` adding
the other's product, the other a `dp2` with a literal pair, the scale being the
pair's length. A right angle is written with literal zeros: `mad u, x, 0, −0.08z`
and `mad v, z, 0, 0.08x` (or an `add` of `0.08x` and `0·z`). `frostbite::dxbc`
follows each coordinate through `mul`, `mad`, `add` and `dp2` by literals (negated
sources included) to its coefficients on the input's two components: direct when
the matrix is diagonal with equal entries, turned when it is a rotation (equal,
orthogonal rows, positive determinant; a mirror is neither), the scale being a
row's length. A shader samples most layers several ways: one direct scale for
detail, often a far scale (a tenth of it, for the detail normal), a turned copy to
hide repeats. In `46M_46V__2d`, mega grass is `r0.yx × 0.2`; field_base_03 is
`r0.yx × 0.1` and the same turned (0.0924, 0.0383), length 0.1.

**A texture two layers share has a scale per layer**: mega grass is 0.2 for layer 1
and 0.25 (and turned 0.325) for layer 4, so nfsh goes by the scales a layer's diffuse
is sampled at in *every* shader with the layer: across the 282 shaders each layer
has one such set. **Its primary scale** is the finest direct one in that set, or the
finest turned one when there is none (the owner's choice, docs/DECISIONS.md): 0.2
per metre for mega grass (layer 1), 0.1 for field_base_03 (2), 0.1 and 0.15 for the
roads' `drv_set4_damage_d` in layers 8 and 9, 0.08 turned for layer 3's sand waves.
One has none: layer 28 binds `t_terrain_desert_fine_gravel_02_d` but only shaders
also with layer 5 or 29 sample it.

**Layer 3's sand** (worked out on 2026-11-18 from all 86 programs with it) is two
maps: the footprints direct at 0.2, and the waves (`t_terrain_sand_wave_01_d`, `_n`,
`_smd`) at 0.08 turned by a right angle: their u is −0.08 z and their v 0.08 x
(where every other map's are x and z). The waves take over where
the far detail (`t_terrain_mid_distance_details_n` at 0.001) is high: the two maps'
colours, normals and SMD values are mixed by sat(6.667 b − 3) of its blue (footprints
under 0.45, waves from 0.6). The waves' normal is turned back with them: its red and
green, as a normal from −1 to 1, become (−g, r) (a `mad` by 0.000001 standing in for
the zero cosine). The far detail is then overlaid at 0.1 on the mixed colour and
normal, as the table below says.

**The far detail is overlaid** (worked out on 2026-11-02): a program samples a far
detail map once at each of its layers' far scales and lays it over the layer's maps
with the usual overlay, `2bx` where the base `b` is under a half and
`1 − 2(1 − b)(1 − x)` from it (a `lt b, 0.5` choosing between the two halves with a
`movc`), then mixes it in by a literal (`b + k (overlay − b)`, a `mad`), or takes it
whole. On the normal map, its red and green go over the normal map's red and green;
on the diffuse, one of its channels goes over all three of the colour's: green, but
blue for mega grass in layer 1 (in layers 2 and 6 blue is a mask hiding the turned
copy's repeats). The channel is the resource's swizzle (a sample written to `.zw` from
`t6.zwyx` reads green and red). The same overlay lays the far detail over the global
colour where an SMD map's green has scaled it (below), never over the smoothness. `frostbite::dxbc` finds every such
overlay (the base's textures, the blend's texture, scale and channel, the strength),
and `frostbite::layers` keeps, for each of a layer's textures, the far detail every
shader with the layer overlays on it: across the 282 shaders there is one, at one
scale, for 22 diffuse and normal pairs and a few normal maps alone. On zone 495's
layers it is gentle; among all layers:

| layer | far map, scale | colour (channel, strength) | normal |
|------:|----------------|----------------------------|-------:|
| 1 | rock, 0.02 | blue, 0.9 | 0.5 |
| 2 | rock, 0.004 | green, 0.2 | 0.15 |
| 3 | mid, 0.001 | green, 0.1 | 0.1 |
| 4 | rock, 0.002 | green, 0.05 | 0.15 |
| 6 | rock, 0.006 | green, 1 | 0.35 |
| 7, 13 | rock, 0.01 | green, 0.4 and 0.2 | 0.3 |
| 18 | mid, 0.005 | green, 0.8 | 1 |
| 25 | rock, 0.01 | green, 0.15 | 0.15 |

(rock is `t_vrg_wheelerdam_rock_02_n`, mid `t_terrain_mid_distance_details_n`; the
store test in `layers` pins some of them.) Layer 11 has none; 5, 10, 26, 28 and 29
overlay theirs on the normal map only; the road sets' normal maps take another road
set's at 0.02 (not drawn: nfsh draws no road-set layer).

**What the road sets draw** (layers 8 and 9, worked out on 2026-11-18 from all 149
programs with either): not their diffuse maps' colour, but a grey tinted the same
warm grey in both. Each mixes two sets by a mask sampled at 0.02: layer 8
`drv_set3_clean` and `drv_set4_damage` (at 0.1) by sat(4 b − 2.2) of
`drv_set3_clean_n`'s blue, layer 9 `drv_set4_damage` and `drv_set1_full_damage` (at
0.15) by sat(3.333 r − 1.333) of `drv_set1_full_damage_n`'s red. From the mixed sets:

- **Colour**: the diffuse's red, clamped to 0.7 (layer 8) or 0.6 (layer 9), laid
  with the usual overlay on the global colour's luminance (its texel squared, then
  0.3, 0.59, 0.11), times (0.936, 0.886, 0.819), added to the colour (with the
  layer's weight). Neither green nor blue goes into the colour, so the purple of
  `drv_set3_clean_d` never shows.
- **Smoothness**: layer 8 mixes 0.67 × `drv_set3_clean_d`'s red with
  `drv_set4_damage_d`'s green, layer 9 the two sets' greens; it is stored at 0.75
  and 0.7 of that (the other layers store theirs whole).
- **Normal**: the mixed normal maps, the mask's own map overlaid at 0.02 (0.03 and
  0.1 strong); target 1's value is a smooth step of their blue mixed with the mask
  map's, as on the other layers.

**What each channel goes into** (worked out on 2026-11-18 from all 282 `__2d` programs;
`layers::Texture::channels` reads it with `dxbc::output_sources`, which follows both
arms of a program's `if`s, and a store test checks it). A program's layers are each
drawn in an `if` on the layer's weight (zeros when it is under 0.01), adding the
weighted normal, colour, smoothness and target 1's value; the targets are packed as the
decals' are ("Terrain decals", above). Across the programs:

- **An SMD map**: red is the **smoothness** (target 2's y), raw on `46M_46V`'s layers 1
  and 2, halved on its layer 6; green **scales the global colour** before it is mixed into
  the layer's colour: on layer 1 (mega grass, read `t6.zwyx`) the global colour (t7,
  squared) times green, overlaid with the far detail's blue (rock at 0.02, whole),
  mixed 40% into the overlaid grass; on layers 2 and 6 the global colour times
  ½ + ½ × green, mixed 30% and 40%. **Blue and alpha are read by no program** (on all
  29 layer and map pairs). Where a layer samples two copies (turned and direct, or two
  maps), their SMD reds and greens are mixed by the far detail's blue, as the colours
  are, and the far detail is never overlaid on the smoothness.
- **Target 1's value**: 1 where the ground is steep, and on level ground (a smooth step
  of 20 or 100 × (1 − n_y), n the heightfield's normal) a height: the layer's normal
  map's blue (layers 2 and 6: 1 − f (1 − b), f the level-ground step), a sharpened mix
  of the far detail's blue and the normal map's (layer 1: a smooth step of
  5 (sat(2 × far − 0.6)(0.6 + 0.4 b) − 0.35)), or on layers 12, 14, 15, 19 and 20 half
  the SMD map's green, laid over the far detail's blue at 0.3 (`4001002M_4001002V`'s
  layer 12: ½g (0.7 + 0.6 × far)). It is stored as its square root, like the colour.
  Likely the ground's occlusion (low ground and cavities darker); not confirmed.
- **A normal map**: red and green the normal; blue a height, which mostly weights the
  layers against each other (it reaches every target, `Use::Weight`) and on mega grass
  and the field bases gives target 1's value.
- **A diffuse map**: red, green and blue the colour; a road set's red the colour and
  green the smoothness. The golf green's overlay's red and green go into the normal,
  its blue into the smoothness.

nfsh draws the colour and the normal; it does not draw the smoothness or target 1's
value yet.

## Meshes

A `RigidMeshAsset` or `CompositeMeshAsset` ebx names its geometry by res id in
`MeshSetResource`. The res, type `MeshSet` (`0x49B156D4`), describes the mesh: its
LODs, each LOD's sections (one material each) and their vertex layout. A LOD's
vertices and indices are in one chunk. `frostbite::mesh` reads both, and
`nfsh mesh STORE NAME [OBJ]` prints a mesh and writes its first LOD as an .obj.
Worked out on zone 495 (the speedway), then checked on every mesh set in the store
(see the end of this section). **Little-endian.**

The res is a block of records with pointers between them, then a relocation table.
Its 16 bytes of res metadata (in the bundle) give the layout: the block's size (u32),
4 zero bytes, the table's size (u32), then the header size and the section size (u16
each: 0xA0 or 0xB0, and 0xE0). The table lists, as u32 each, the offset of every
pointer in the block. A pointer is a u64 offset from the start of the res.

Header (0xA0 bytes; 0xB0 when the mesh has parts):

| offset | field |
|-------:|-------|
| 0x00, 0x10 | bounds: min and max, each 3 floats and 4 bytes of padding |
| 0x20 | LOD pointers, 7 slots (at most 6 used) |
| 0x58, 0x60 | name, name without its folders |
| 0x68 | the name's hash |
| 0x6C | kind: 0 rigid, 1 skinned (characters), 2 composite |
| 0x88, 0x8C | flags (not worked out) |
| 0x90, 0x92 | LOD count, section count over all LODs (u16) |

A LOD (0xA0 bytes):

| offset | field |
|-------:|-------|
| 0x00 | the LOD's kind (as the header's) |
| 0x08, 0x0C | section count (u32), pointer to its first section (sections are back to back) |
| 0x14 | five lists of section numbers (u32 count, u64 pointer to one byte each), apparently by how the sections are drawn; not needed to read the geometry |
| 0x50 | flags (not worked out) |
| 0x54 | index format: 0x21 for 16-bit indices, 0x2E for 32-bit (13 LODs, all large) |
| 0x58 | index buffer size in bytes: the indices, rounded up to 4 |
| 0x5C | vertex buffer size: where the last section's vertices end, rounded up to 16 |
| 0x60 | the chunk id, as a GUID in memory |
| 0x70 | 0xFFFFFFFF when the geometry is in the chunk; otherwise the chunk id is zero and this is an offset into geometry stored inline (only character meshes, not read yet) |
| 0x74 | name (`Mesh:<name>_lod0`), then two more pointers to parts of it |

A section (0xE0 bytes):

| offset | field |
|-------:|-------|
| 0x08 | name (the material's, often empty) |
| 0x10 | material: an index into the asset's `Materials` |
| 0x18, 0x1C | triangle count, first index (in indices, from the start of the index buffer) |
| 0x20, 0x24 | vertex offset (bytes from the start of the chunk), vertex count |
| 0x28 | vertex stride (u8, the streams' strides added up), primitive type (u8, always 3: triangle lists), then two bytes not worked out |
| 0x2C, 0x30 | on a composite mesh, the parts its vertices are on: a count (u32) and a pointer to that many u16 part indices (below) |
| 0x40 | vertex elements: 16 slots of 4 bytes (usage, format, offset in its stream, stream); an empty slot is `00 00 FF 00` |
| 0x80 | each stream's bytes per vertex, 16 × u16 |
| 0xC0, 0xD0 | the section's bounds, as the header's |

**The chunk** holds the LOD's vertex buffer, then its index buffer at the vertex
buffer size; the chunk is their sizes added up, rounded up to 16. A section's
vertices are **one stream after another, not interleaved**: stream *k* starts at the
vertex offset plus the vertex count times the strides of the streams before it.
Indices count from the section's first vertex. The chunk id appears in three byte
orders: as a GUID in memory in the res, with its first three fields byte-swapped
(big-endian) in a bundle's chunk list, and with all 16 bytes reversed in a `.toc`'s.
A LOD's chunk is either in the bundle (most small LODs) or in a superbundle's own
chunks (`Win32/chunks0` and others).

Vertex elements seen (usage/format, bytes):

| usage | formats | what it is |
|------:|---------|------------|
| 0x01 | 0x03 (3 floats, 12), 0x08 (4 halves, 8; the fourth not used) | position, in the mesh's space |
| 0x21 | 0x06 (2 halves, 4), 0x02 (2 floats, 8) | texture coordinates, the first set: the colour texture's, and on roads the tiling layers' |
| 0x22-0x26 | the same | further texture coordinate sets: on roads, 0x22 maps the road's mask (`detailMask`, 0 to 1 across the mask) and 0x23 the shoulder (`Shoulder_NH`) |
| 0x1E | 0x0D (4 bytes) | a vertex colour, RGBA, a byte each: road lines are white (219 to 255) or yellow (255, 146, 19); on cracks and tyre marks only red varies, 0 to 255 (taken as their fade) |
| 0x34 | 0x0D (4 bytes), 0x19 (8, on cars) | the tangent frame: the normal and tangent, packed (below) |
| 0x06 | 0x08 (4 halves, 8) | a normal without a tangent, on sections without 0x34: x, y, z, then always 1 (below) |
| 0x02 | 0x17 (4 bytes) | on a composite mesh, the part the vertex is on: the first byte is the part's index in the mesh, one its section lists; the rest 0 |
| 0x03-0x05, 0x07, 0x08, 0x1F, 0x2A, 0x33, 0xBC, 0xD0 | 0x0C, 0x0D (4 bytes), 0x13 (4), 0x17, 0x19 (8), 0x03, 0x08 | not worked out: a second set of lightmap coordinates is likely among them; 0x1F is a second four-byte colour on roads; 0x2A (3 floats, the third 0) runs 0 to 1 across a road piece |

**The tangent frame** (0x34; worked out on 2026-11-01 from the meshes' faces and the
vertex programs that read it) is four bytes. The fourth is flags: bit 0, the sign of
the normal's largest component; bits 1 and 2, its axis (0: x, 1: y, 2: z, 3: x, the
other two components then in the order y, z rather than z, y); bit 3, the
bitangent's sign; bits 4 and 5, the high bits of the other two components; bits 6
and 7, the tangent angle's quarter turn. The other two components are 9 bits each,
the first byte (or the second) over 255 plus its high bit, times 1/√2, less 1/√2, so
from −1/√2 to 1/√2 (axis x: the first is z, the second y; y: x then z; z: x then y);
the largest is what makes the normal unit length. The tangent is a vector across the
normal, (−n.y, n.x, 0) when bit 1 is set and (n.z, 0, −n.x) otherwise, normalized and
turned about the normal by the angle (the third byte over 255, plus the quarter turns,
times π/2), and then taken the other way: it runs along the first texture coordinates'
u. The bitangent is the normal × the tangent, the other way when bit 3 is clear; it
runs along v decreasing. Checked on the whole city (2026-11-01): 32,314 sections have
it; every frame comes out orthonormal, and 93% of the vertices (28.5 of 30.5 million)
take a normal within 30° of their triangles' average, the rest mostly where a vertex
joins faces at an angle and the art chose its normal. The axis code 3 has not been
seen.

**A car's tangent frame** (0x34 in format 0x19, worked out on 2026-12-08 from the
GT-R's 37 meshes, 312,141 vertices) is eight bytes, the same frame with 16 bits a
part: the two smaller components' and the angle's low parts as little-endian u16s
over 65,536 (bytes 0, 2 and 4), then the flags byte, twice (6 and 7, always equal).
Where the four-byte frame takes a byte over 255, this takes the u16 over 65,536; the
flags' bits are the same. Checked on the GT-R: the axis and sign bits pick the
largest component of the vertex's triangles' normal on 95% of vertices; the tangent
lies within 10° of the first texture coordinates' u on 91% (27,288 of 29,984
sampled); the normal is within 30° of its largest triangle's on 82%, the rest on
chamfers and rounded edges, where the art's normals follow the broad faces. Until
this was read the cars were lit by their triangles' normals.

**The normal alone** (0x06, worked out on 2026-11-16) is on 1,646 sections of the
city, none with a tangent frame. Every one of its 1,217,187 vertices is unit length to
the halves' rounding with a fourth half of exactly 1, and 97.1% (1,182,150 of 1,217,071
with triangles) are within 30° of their triangles' average, 193 the other way. By the
material's shader: 1,291 are cables (`s_defaultcableshader`), flat vertical ribbons
two vertices tall whose normal is their face's (923,028 of 923,030); 251 are
vegetation's shadow casters (`shaders/shadowmeshalpha`, unnamed, the same in every
LOD); the other 104 are trunks, cloth, `generic` and a few leaves, where foliage bends
it outward (61 to 100% within 30° by species).

`shaders/shadowmeshalpha` is the only shader in the city whose name has "shadow" in
it (2026-11-16); nfsh leaves its sections out, as it draws no shadows.

**Cat's eyes** (2026-12-05): the roads' `ln_c_…` meshes hold a `CatEye` section of
`wstroads/cateyes_retroreflective_tintd_opacity` (its own `SMD` and `Normal`
textures, `wstroads/cateye_02_…`), the only cat's-eye shader in the store: over each
stud two crossed vertical cards, 0.65 m wide and 0.21 m tall, standing 2 to 3 cm off
the asphalt along the lane lines (518 triangles in one bay view park piece at LOD 0,
148 at LOD 1). Read from its five programs (2026-12-20; 4401 and 4404 lit forward,
4402 the G-buffer, 4403 the glint, added with alpha 0): with d the eye's distance, a
the vertex alpha, k = 80 − 30a and s = smoothstep(0, k, d), the cards cover by
saturate(saturate(1.25s − 0.25) + a) times the `Normal`'s alpha, their colour the
`SMD`'s blue times the vertex colour (smoothness from the `SMD`'s red). The glint adds
that coverage × s × (1 − smoothstep(k, 150, d)) × the `Normal`'s alpha ×
`RetroRefIntensity_VE`.w × `retroReflectiveSwitch` (default 15,000) × the `SMD`'s blue
× the vertex colour, in cd/m² before the exposure (cb2[40]). `RetroRefIntensity_VE`
defaults to (1, 1, 0, 0) and no material sets it: the visual environment's
`ShaderParamsComponentData` does, (15, 50, 0.3, 0.01) in
`lighting_mainlevel_twilight_02_neutral_ve` (the night) and nothing in the day ones,
so the glint is the night's alone and needs no headlights. nfsh draws both
(`Shading::CatEye`), never solid: as grey crosses with no look read (until 0.102.0)
the surface took them for walls.

Sections with positions only and no name (usually the last one or two of a LOD) look
like shadow geometry: the same one often repeats in every LOD. Their materials don't
say so: the 16,723 in the city use ordinary surfaces' shaders (buildings, `generic`,
vista; counted 2026-11-16), so they are still drawn.

**Composite meshes** (`CompositeMeshAsset`, the breakable `brk` props such as trees and
poles) have the same geometry, with their parts already in place; the part data
(header 0xB0, the section's part count and list, a LOD pointer at 0x98) is not read
yet. Drawn whole, a composite looks as it does before anything breaks it.

**Meshes authored away from their origin** (surveyed 2026-11-16 over the 232 zones'
meshes: bounds centre over 500 m from the origin): seven. Six are big by nature: five
`cableset_*_mesh` composites (a whole cable run, 670 to 1,100 m across, placed once with
an identity-axes transform) and `plot_drv_fks_infra_swamp_01_mesh` (4.5 by 6.3 km, one
placement), and `tnnl_brc_infra_road_01_section_01_mesh` (197 m long, centre 1.2 km off, one
placement at the origin); those are already in world space on purpose. The seventh is
the only small one: zone 495's `bldn_cmp_speedway_stand_01_steps_02_mesh` (4 x 3.9 x 6.1 m,
centre (3917.8, 95.9, 3254.3)), placed 21 times by a `StaticModelGroupEntityData` at
(3811..4024, 96.12, 3165..3293), next to `steps_01` and `steps_03`, whose meshes are
centred on their origin (steps_01: +-2.5 x +-2.5 x +-3.9). Its ebx has no pivot, offset
or transform field, and the mesh set's bounds equal its sections', so nothing in the data
says what to subtract; drawn as placed, the 21 steps land about 4 km away (and 96 m too
high). The y centre (95.9) is close to the placements' y (96.12), so the mesh looks
exported with its object left at a world position; the likely fix is to recentre it
(its own bounds centre), unverified. One asset in 5,475, so nfsh leaves it as the data
says; revisit if a camera on the stand shows the gap.

Checked on the whole city, 2026-10-31: the store test reads every mesh the 232 zones
place (5,475 meshes; 14,112 LODs; 53,194 sections; 48,797,619 triangles), every
LOD's chunk and every section. Each chunk is exactly its two buffers rounded up to
16; each section's strides add up to its stride byte; every index is inside its
section; and every position is inside its section's bounds: exactly for floats,
within the rounding of a half (at most |x| / 2048; the bounds are those of the
positions before they were stored as halves, 103 sections touch them), except one
section of `prop_brk_abandoned_15_front_01_mesh`, in all three of its LODs, whose 15
vertices lie up to 2 cm outside (the stored bounds look slightly off). A survey of
all 31,034 mesh sets in the store (not only the placed ones) found the index format,
inline geometry and chunk byte orders described above, and no other index format.

### LOD groups

A mesh asset (`RigidMeshAsset`, `CompositeMeshAsset`) says when its LODs take over:

| Field | Meaning |
| --- | --- |
| `LodGroup` | a reference to a `MeshLodGroup` instance in another partition (`lodgroups/world/…`) |
| `LodScale` | multiplies the group's distances (1 to 3 in zone 495) |
| `CullScale` | 1 for almost all; 0.5 and 3 seen. Taken as scaling the mesh's size in the cut below (not confirmed) |

A `MeshLodGroup` has `Lod1Distance` to `Lod6Distance` (metres; from each, the LOD of
that number is drawn instead of the one before, a mesh with fewer LODs keeping its
last), `CullScreenArea` (0.001 to 0.02: below it a mesh is not drawn at all),
`ShadowDistance` and a `RuntimeShortName`. Examples: `architecture_m` 50, 100, 800,
850, 1010, 1025 and 0.001; `props_m` 15, 40, 80, 200, 250, 1025 and 0.005;
`drivablesurfaces_road` 75, 100, 150, 200, 250, 1025 and 0.001.

What the distance is measured to, and what the screen area is a share of, are not in
the data. nfsh measures to the nearest point of the placement's box, and reads
`CullScreenArea` as a percentage of the screen covered by the sphere around the box:
read as a fraction, the speedway's barrels would vanish 14 m away. See
`docs/DECISIONS.md`, "LODs".

Checked on the whole city, 2026-11-03: every one of the 5,475 meshes the zones place
names a lod group that reads, and every group's distances only grow.

A road's far LODs have materials of their own: LOD 1 `rd_drv_basesurface_lod1` with a
`vista_texture`, LOD 2 `drivablesurfaces_vistashader` with `_DS`, both the same
`vst_…_ds` texture (BC7, sRGB): the colour of the whole road, baked, over the LOD's
texture coordinates 0 to 1. LOD 1's program writes the bake's colour as it stands where
dry (`WaterCycle` darkens it), and on the speedway it matches the near asphalt drawn on
the same pixels within 2% (2026-11-18).

## Textures

A `TextureAsset` ebx names its texture by res id in `Resource`. The res, type
`Texture` (`0x6BDE20BA`), is a fixed header naming the chunk that holds the pixels.
`frostbite::texture` reads both, and `nfsh texture STORE NAME [DDS]` prints a texture
and writes it as a .dds. Worked out on zone 495's textures, then checked on every
texture in the store and on every texture the placed meshes use (see the end of this
section). **Little-endian.**

A mesh asset's materials name their textures: each of its `Materials` (a
`MeshMaterial` instance in the same partition; a section's material indexes the list)
has a `Shader` struct whose `TextureParameters` array holds `Value` (a reference to
the texture asset's partition, or null) and `ParameterName` (`Diffuse`, `Normal`,
`SMD`, …).

**Shader presets** (worked out on 2026-11-19): a material's `Shader` can name, in
place of a shader, a partition whose one instance is a `SurfaceShaderPreset`. Its
`ShaderPreset` struct has the same fields as a material's `Shader` (`Shader`, the
real shader's partition; `TextureParameters`, `VectorParameters`, `BoolParameters`,
…), and the material's own parameters go over it: the speedway's wood walls
(`barr_cr_woodwalla_*`) name `ssp_woodwalla_wood_01`, whose `Diffuse` is the wood
and whose `Normal` and `SMD` are null, and set those two themselves, naming no
`Diffuse`; `ssp_woodwalla_plaster_01` sets all three and the walls nothing. Over
Palm City's 232 zones, 43 of the placed meshes' 14,806 materials name one of 11
presets (on 30 meshes, 1,044 placements: barriers, fences and wall decals). nfsh takes the preset's shader, then each parameter as the material
sets it, else as the preset does, a texture parameter set to null leaving the
preset's (`Material::over`, crates/frostbite/src/texture.rs).

**Normal maps** (`Normal`; worked out on 2026-11-01 from the 653 materials near zone
495 that name one) are BC7 (465), BC1 (134), BC3 (50) or BC5 (4), all unorm. In every
format red and green are the normal across the surface, 0.5 being none (their means
are 0.49 to 0.53); the third component is not stored but made up to unit length: blue
is 1 on some maps, a steady 0.44 to 0.73 on others and the height on asphalt's, and
it doesn't follow √(1 − x² − y²). Red runs along the tangent (u increasing), green
along the bitangent, v *decreasing*, the way the mesh's frame (0x34) runs. Settled by
the curl of the slopes each map implies, which is none for a map baked from a height:
on six maps (the asphalt's, concrete, wood, metal, a speedway wall, a cat's eye) it is
1.2 to 1.9 times smaller with green taken towards v decreasing than towards v
increasing. The shaders' defaults are flat: `shaders/generictextures/ut_default_n`
(8², BC3: 0.5, 0.5, 1) and `systems/terrain/meshscattering/normalmapdefault_n`
(4², BC5).

**Far vegetation** (`shaders/world/vegetation/veg_ss_vista_lodfade_ao_vertex`; worked
out on 2026-11-19): a tree's or bush's last LOD (`vista_Mat`, a few crossed cards: 6
triangles on `tree_urban_large_a_04`) names `_CA` and `_NT` and nothing else; near zone
495, 23 materials over 557 placements. Its G-buffer programs (block 504, 74
instructions; slot 1 `_NT`, slot 2 `_CA`, slot 3 a noise) read both at the first
coordinates:

- `_CA` (512², BC7 sRGB): the colour, times `Color` (white by default), and the
  alpha that cuts it out: a pixel goes where alpha × (0.76 + 0.24 × noise) is under
  0.585, the noise (`cloudnoise_v2` at 8 times the coordinates) a dither. The alpha
  is two-valued in practice: on the urban tree no texel lies between 0.5 and 0.665.
- `_NT` (512², BC7 unorm): red, green **and blue** the normal, each × 2 − 1, turned
  by the vertex's frame (red along the tangent, green along the bitangent, blue along
  the normal), made unit length and mixed towards straight up by
  `TerrainNormalSoften` (0 by default; none of the 23 sets it or `Color`). Blue is
  stored, not made up: the three are unit length to 0.98 to 0.99, and blue goes below
  a half on as much as 46% of a card (urban tree: 31 to 46% under −0.2 by quarter),
  the crown's normals pointing either side of its card. Seen from behind, the normal is
  mirrored across the card (its part along the vertex normal reversed), not turned
  around. Alpha goes to the G-buffer as 1 − a/4 (not worked out).

nfsh draws them so ([`Shading::Vista`](../crates/render/src/scene.rs)), the dither
taken at its middle (alpha under 0.585 / 0.88 = 0.665).

**Vista structures** (`shaders/world/vista/vista_structures_alpha`; worked out on
2026-12-19 from its five G-buffer programs, 24 the plainest, a store test in
`frostbite::shaderdb` checking them): a structure's last LOD (`Vista`, a few cards:
the speedway gate's LOD 2, 24 triangles, past 100 m; the speedway bridge's LOD 3, 103
triangles, past 800 m) names `_CA` and `_NS`; near zone 495 those 2 materials over 2
placements. The block binds no texture and names no constant: the material's two
come after any the engine supplies, `_CA` then `_NS`.

- `_CA`: the colour's red, green and blue as they stand (a `mov` to the colour
  target: no tint, no vertex colour); a pixel is dropped where its alpha − 0.5 is
  under 0.
- `_NS`: red and green the normal, each × 2 − 1, z made up as 1 − xy, the three made
  unit length and turned by the frame (as the trunks'); its alpha goes to the
  smoothness target.
- The other programs read engine textures (the baked light) into the colour target's
  alpha; not drawn.

nfsh draws them so ([`Shading::Structure`](../crates/render/src/scene.rs)), through
the cut-out pass; before, naming no colour texture nfsh knew, they were plain grey.

**Two-layer surfaces** (`shaders/world/generic/generic_2basecolor_2uv_tint`; worked
out on 2026-12-19 from its five G-buffer programs, 1811 the plainest, a store test in
`frostbite::shaderdb` checking them): near zone 495 one material, the speedway jump's
metal frame (`prop_drv_speedwayJump_metalBlock_Mat`, 4 sections over its LODs), naming
`foregroundBasecolor` (a decal sheet, `dcl_unique_d4_03_decal_01_d`: rust drips and
graffiti in its alpha), `backgroundBasecolor`, `backgroundSMD` and `backgroundNormal`
(the jump's own atlas, `prop_drv_urbanjump_01_*`). The block binds no texture; its
constants, all left at their defaults by that material: `backgroundTintColor01`,
`foregroundTintColor`, `backgroundTintColor02` (white), `foregroundTransparency` (1),
`Tiling` (1), `Smoothness`, `AO_Reflect_Map_Off`, `MetalMask_Intensity`,
`MetalMask_OnOff`, `Normal_Booster` (0), `SmoothnessAll`.

- The background's three textures are read together at the mesh's first coordinates
  (`TEXCOORD0`) times `Tiling`, the foreground at its second (`TEXCOORD1`); see the
  last item.
- Colour: the background's colour times `backgroundTintColor02` where its alpha is 0
  and `backgroundTintColor01` where it is 1 (mixed by it); the foreground's times
  `foregroundTintColor` over that, by the foreground's alpha times
  `foregroundTransparency`. No vertex colour.
- Normal: `backgroundNormal`'s red and green, each × 2 − 1, z made up as 1 − xy, made
  unit length and turned by the frame (as the trunks'); `Normal_Booster` mixes in a
  steeper copy (0 by default: none).
- `backgroundSMD`: its red the smoothness (× `Smoothness`, × `SmoothnessAll`), its
  alpha the metal mask (× `MetalMask_Intensity`, where `MetalMask_OnOff`); not drawn.
- **Which coordinates** (read 2026-12-20 from the permutations' vertex programs,
  "The shader database" above, 111 pairs with the G-buffer programs, a store test in
  `frostbite::shaderdb` checking them): each pixel program's read is traced back
  through its input signature (`ISGN`) to the vertex program's output of the same
  semantic (`OSGN`) and on to its input. The background's coordinates (the pixel
  program's `v4.zw` in 1811, `v5.zw` in the others) are the vertex's first
  two-component input copied as it is, the foreground's (`v4.xy`, `v5.xy`) its
  second; 22 pairs, for composite meshes, end in an `if` whose last arm writes zeros.
  A vertex program's inputs are all `TEXCOORD`n, one per mesh element in the mesh's
  order (their component masks match the elements' formats: the position's 4, each
  coordinate set's 2, `0x2A`'s float3 3, the frame's 4), so the first two-component
  input is the mesh's `TEXCOORD0` and the second its `TEXCOORD1`. A third set
  (`TEXCOORD2`) is not read. On the jump the first is the background metal's tiling
  (−24 to 7.4 by −5 to 2.1) and the second the decal sheet's strip (−1.7 to 4 by
  −0.4 to 1.7), except on `prop_drv_speedwayjump_medium_01`'s LOD 0, whose second set
  is (0, 1) at every vertex (the strip is in its third): the decal sheet is read at
  one corner there, as the program reads it.

nfsh draws them so ([`Shading::TwoLayer`](../crates/render/src/scene.rs)), the
mesh's first coordinates the background's and its second the foreground's
(`two_layer_uvs`), and without a second set the foreground alone at the first;
before 0.216.0 it drew the foreground at the first and the background at whichever
of the second and third was spread wider.

**Parallax** (`shaders/world/roads/rd_dcl_base_parallax` and `…_noopacity`; worked out
on 2026-11-20 from programs 1204 and 2969, a store test in `frostbite::shaderdb`
checking all 18 that do it): manholes and the grass of planters and plots, near zone 495 18
materials over 61 placements. Each names `ParallaxNH` beside `Normal`, **the same
texture** in all 18 (`drv_plot_manholes_01_n`, `t_terrain_grass_01_tile_n`, …): red
and green the normal, blue a height. Before the colour, normal and `SMD` are read,
the coordinates are moved:

- In the frame (x the tangent, y the direction of v increasing, as the programs
  take it from the normal and tangent), the eye's direction e, and its slope f =
  e · normal. The farthest the coordinates move is e.xy / f × `Parallax_Height` × 0.1.
- Steps: trunc(mix(`Parallax_Max`, `Parallax_Min`, f)), fewer face on; s = 1 / steps.
- From a level of 1 and an offset of 0, each step reads `ParallaxNH`'s blue at the
  offset coordinates (with the coordinates' own derivatives, as the loop needs) and
  takes the height there as 1 − (blue − `Parallax_NeutralHeight`). Where the level is
  under it, the offset is mixed between this step's and the last by
  (height − level) / (s + height − last height), and the stepping stops; else the
  level falls by s and the offset grows by s × the farthest.

So a blue over the neutral one (0.5 by default) stands out of the surface, towards
the eye, and a negative `Parallax_Height` (2 of the 18) sinks it. Defaults, in both
shaders: `Parallax_Height` 0.2, `Parallax_Min` 16, `Parallax_Max` 32,
`Parallax_NeutralHeight` 0.5; the materials set 0.15, 0.3 or −0.2 and 8 to 32 steps.
`…_noopacity` multiplies the coordinates by `Tiling` (1 by default, set by none)
first. Not worked out: `Parallax` (0.009, on 4), which no program's block names.

nfsh draws them so ([`Shading::Parallax`](../crates/render/src/scene.rs), `parallaxed`
in zone.wgsl), reading the height from the normal map it binds already, at most 64
steps, and not where the eye is behind the surface.

At the moved coordinates (worked out on 2026-12-20 from program 1204, a store test
checking the 18 G-buffer programs of both shaders that write the colour), both
multiply the colour by `Tint` (white by default; the manholes set greys from 0.39 to
0.81). `rd_dcl_base_parallax` then covers: a = (colour alpha, `SMD` blue) ·
`alphaSelector`.xy, times `Opacity` (defaults (1, 0) and 1: the colour's alpha), and
writes every target (normal, colour, `SMD`) times a with a in its alpha, so each
blends over what is under it by a. `…_noopacity` writes them whole. Near zone 495,
14 of the 18 materials blend, 9 of them by the `SMD`'s blue (`alphaSelector` (0, 1):
the raceway roads' `drv_plot_manholes_01` and the two `…_variation_2` manholes); the
planters' and plots' grass is `…_noopacity`.
nfsh draws the blended ones after everything opaque, as decals (`parallax_decal` in
zone.wgsl, the `SMD` bound where its blue is read), under the road's water ("Water on the
roads").

**Tree trunks** (`shaders/world/vegetation/veg_ss_trunk_ao_vertex`; worked out on
2026-12-19 from its five G-buffer programs, 4761 the plainest, a store test in
`frostbite::shaderdb` checking them): the trunks of the palms, urban trees and
stumps, near zone 495 14 materials over 86 placements. A material names `Diffuse` and
`Normal`, and may name a tiling layer, `Diffuse_Tiling` and `Normal_Tiling` (the
palms' `…_trunk_tiling_c`/`_ns`, the urban tree's `…_trunk_01_tiling_…`), and turn
it on with `UseTextureBlending`. The programs' slots are the material's textures in
that order, then the break surface's two (`tree_breaksurface_c`, `_ns`, which the block
binds), after any the engine supplies. Every normal map is red and green × 2 − 1, z
made up as 1 − xy, the three made unit length, then turned by the frame.

- **Without the tiling layer**: the colour is `Diffuse` (at `uvMultiplier` times the
  first coordinates, 1 by default; none of the 14 sets it) overlaid by `ColorTint`
  (twice their product under a half, else 1 − 2 (1 − c)(1 − tint); 0.5 by default,
  which leaves it), and the normal `Normal` alone.
- **With it**: the tiling layer is read at `uvTilingMultiplier` times the coordinates
  (1). Each layer's normal is (its map − 0.5) × `normalMultiplier` (1) plus a fine
  relief, (`Normal_Tiling` at `detailUvMultiplier` (3) times the coordinates − 0.5) ×
  `detailMultiplier` (0.5); the two layers' colours, and their normals in the world,
  are mixed by the vertex's blend, then the colour overlaid by `ColorTint`.
- **The weights** are the program's v1: v1.z the blend, v1.y the break weight. The
  vertex program hands them on (read 2026-12-20 from the permutations' vertex
  programs, "The shader database" above, 108 pairs with the G-buffer programs). It
  either copies an input colour as it is (v1.yz its green and blue: the second
  colour on a mesh with two, the only one on a mesh with one), or, on a mesh moved by
  the trees' wind (its `ProceduralAnimation` a `ProceduralAnimationTypeCustomWind`
  whose `CustomVertexFragment` is `Shaders/Vertex_Animations/TreeWind/CVS_TreeWind`),
  unpacks the second colour's blue byte b: v1.x = (b >> 4) / 15, v1.y = (b >> 2 & 3)
  / 3, v1.z = (b & 3) / 3 (its red and green a 5:6:5 direction the wind bends along).
  On a composite mesh (its part index an input) the same happens in an `if` whose
  other arm writes zeros, hiding a part that's gone. The fragments themselves
  (`VertexShaderFragmentAsset`) hold no source. On the coconut palms b's high nibble
  is a smooth gradient up the trunk and its two-bit fields are 0 or 3 (all or nothing),
  which is why reading the whole blue as the blend looked right on four trunks.
- **The break surface** (`brk_UseBreakageBlending`, at `brk_breakUvMutiplier` (1)
  times the coordinates, overlaid by `brk_BreakSurfaceColor` (0.503) the same way as
  the colour) is mixed over colour and normal by ⌊u⌋ × v1.y, unclamped, after the
  tiling layer and `ColorTint`. Its textures, `tree_breaksurface_c` and `_ns` (z made
  up as 1 − xy), the block binds itself. Two materials turn it on near the speedway,
  the beach palms' and the Mexican fan palms'; on the fan palm's trunk 241 of 1,867
  vertices carry the break bits, at u 1 to 4, the rest none.
- The rest goes to the G-buffer's other targets: smoothness from the maps' blue, a
  wetness term from `WaterCycle` (not drawn).

nfsh draws them so ([`Shading::Trunk`](../crates/render/src/scene.rs), `trunk` in
zone.wgsl), the tiling layer only where the material names both its textures and
turns it on, the break surface where the material turns it on and the store has its
textures, both only where the mesh has the colours their weights come from.
`Trunk::weights` unpacks the packed ones per vertex, as the vertex program does:
interpolated between vertices, the packed byte's low bits are noise.

**Lettered signs** (`shaders/world/signs/sgn_emissive_2uv_retroreflective`; worked out
on 2026-12-27 from its programs, the G-buffer ones 3640, 3642 and 3648 the same): the
freeway signs' green panels (`SGN_FreewaySign_FrontGreen_01_Mat`). Their words, arrows
and shields are not in the panel's `Diffuse` but in an atlas, `EmissiveColor`
(`sgn_fw_directions_01_i34_d`, `…_i18_d`), read at the mesh's second coordinates; the
panel's textures are read at the first, times `UV0Tiling`.

- Panel: the `Diffuse`, times `colorTint`, all of it or, where `useMask` (0 by default;
  on for the freeway entrances) is on, as much as the `SMD`'s blue. Smoothness is the `SMD`'s red; the normal is the `Normal`'s.
- Lettering: with a the atlas's alpha, its colour covers the panel by saturate(3a). The
  alpha is about 0.4 over the letters, so they are opaque, and 1 on their studs, which
  are saturate(3a − 2).
- Glow, added in cd/m² before the exposure (cb2[40]), times the colour above: the studs
  × `EmissiveIntensity` (150 by default, 50 on the I-34 and I-18 `_ahead` signs) + the
  cover × `retroRefIntensity_2` (1,000) × `retroReflectiveSwitch` (1) × smoothstep(10,
  30, d) × (1 − smoothstep(30, 600, d)) × saturate(1 − (d² − `startFade`²) /
  (`endFade`² − `startFade`²)), d the eye's distance in metres, the fades 30 and 370.
  It follows no headlight and no time of day: no visual environment under
  `levels/mainlevel/lighting` sets these. The materials' `retroReflectiveFadeIn` and
  `retroReflectiveNearLimit` are constants the programs don't have.

nfsh draws them so ([`Shading::Lettered`](../crates/render/src/scene.rs), zone.wgsl
`lettered`), the glow held to four times the colour as a bulb's is; the smoothness is not
used, as on the other world surfaces. The sign near zone 358 (`…_i18_north_ahead`) that
looks black at midday is this panel in its own shade: at 07:00 it is green.

**Tint-only surfaces** (`shaders/world/generic/generic_tintonly`; worked out on
2026-12-19 from its five G-buffer programs, 2834 the plainest, a store test in
`frostbite::shaderdb` checking them): the colour target's red, green and blue are the
material's `BaseColor` as it stands (a `mov` from the constant: no texture, no vertex
input), its alpha 1 or a texture's red; `Smoothness` (0.5) and `MetalMask` (0) are the
other targets'. `BaseColor`'s default is a half grey. Near zone 495 and the zones
around it they are the barrier poles' paint (`prop_brk_barrierpolemetal_06`, yellow,
33 placements), the gas station's ceiling lights (31) and the tube lights' bezels
(`lgt_brk_tubelight_02`, `_03`: dark greys, 0.22 and 0.32; 61). nfsh draws them in
that colour ([`Shading::Tint`](../crates/render/src/scene.rs)), solid as the other
world surfaces; before, having no texture, they were the plain half grey.

The header (0x84 bytes; every texture res is exactly that, and its 16 bytes of res
metadata are 0x0C, then the flags below in byte 4, then zeros):

| offset | field |
|-------:|-------|
| 0x00, 0x04 | not worked out (zero for small textures) |
| 0x08 | kind: 0 flat, 1 cube, 2 volume, 3 array |
| 0x0C | format (table below) |
| 0x10 | usually 0; a hash on a few character textures (not worked out) |
| 0x14 | flags (u16: 0x1, 0x9 for UI textures, 0x20, 0x21; not worked out) |
| 0x16, 0x18 | width, height (u16) |
| 0x1A, 0x1C | depth and layer count (u16, equal in every texture): 1, 6 for a cube, the slices of an array or volume |
| 0x1E | mip count (u8, 1 to 15) |
| 0x1F | the first mips that only the whole chunk holds (u8; see below) |
| 0x20 | the chunk id, as a GUID in memory (byte orders as for meshes) |
| 0x30 | each mip's size in bytes for one layer, largest first: 15 × u32, zero past the mip count |
| 0x6C | their sum: one layer's chain |
| 0x70 | not worked out (close values for close group names, so not their hash) |
| 0x74 | the texture group, 16 bytes, zero-padded (`Props`, `Props_NSMD`, `Architecture`, …) |

Each mip is half the size of the one before (at least 1×1); a block-compressed mip
is its 4×4 blocks, at least one. **The chunk** holds every mip, largest first, and
each mip holds all its layers back to back (layer 1 of an array follows layer 0 of
the same mip; read layer-first, an array's layers come out scrambled). So an array's
or a cube's chunk is the layer count times the chain. A volume's mip sizes already
count its depth slices, which halve with each mip as the width and height do, so its
chunk is the chain itself (a 32×32×32 BC3 volume is one mip of 32,768 bytes). The whole chunk is in a superbundle's chunks or,
for a texture loaded all at once, a bundle's chunk entry from offset 0. A bundle
whose texture streams lists the chunk from the first mip after the streamed ones
(byte 0x1F), to the end: concrete 1024×1024 BC1 with four streamed mips is listed
from 0xAA000 (the first four mips' sizes) for 0xAB8 bytes.

Formats, from each mip's size (bytes per block), from decoding a texture of each (an
image that makes sense one way and noise the other), and from the names of the
textures that use them (`_d` diffuse in the sRGB ones):

| code | format | block |
|-----:|--------|------:|
| 0x36, 0x37 | BC1, unorm and sRGB | 8 |
| 0x38, 0x39 | BC1 with 1-bit alpha, unorm and sRGB | 8 |
| 0x3C, 0x3D | BC3, unorm and sRGB | 16 |
| 0x3E | BC4 unorm | 8 |
| 0x3F | BC5 unorm | 16 |
| 0x40 | BC6H unsigned float | 16 |
| 0x42, 0x43 | BC7, unorm and sRGB | 16 |

Seen but not worked out: 0x3A (one test texture, 16-byte blocks: BC2 by the
pattern), and the uncompressed 0x06, 0x12, 0x14, 0x1B, 0x29, 0x33 (look-up tables,
gradients, noise: about 70 textures, none on a placed mesh).

Checked on the whole city, 2026-10-31: the store test reads every texture the
materials of the 232 zones' meshes name (14,806 materials, 37,345 texture
parameters, 8,015 textures, 4.7 GiB of pixels), every header and every whole chunk,
which is always exactly its mips; and for the 7,010 whose chunk a bundle also lists
from a later offset, that the offset is where the streamed mips end, the entry runs
to the chunk's end, and its bytes are the whole chunk's. All 8,015 are flat and in a
format above. Every one of the 32,394 texture res in the store parses by these rules
(32,333 flat, 37 cubes, 8 arrays, 16 volumes), every mip of a format above having
the size its blocks give.

## Lighting

A time of day's look is a **visual environment**: a partition with a
`VisualEnvironmentBlueprint` and one instance per component (`OutdoorLightComponentData`,
`SkyComponentData`, `TonemapComponentData`, `FogComponentData`, `ColorCorrectionComponentData`,
`EnlightenComponentData`, …). Each component lists the fields it sets in
`PropertyOverrides`; the rest keep their defaults. `frostbite::lighting` reads the sun,
the sky's colours and the exposure, and the sky drawn behind everything ("Sky" below).

Palm City's are in `levels/mainlevel/lighting/visualenvironments/`, in bundles named
by time of day:

| bundle | visual environments |
|--------|--------|
| `tod_day3` | `lighting_mainlevel_day_02v03_neutral_ve` (midday), the midday tunnels |
| `tod_day6` | `…_day_05_morning_neutral_ve`, the sunset tunnels |
| `tod_day9` | `…_day_04_overcast_neutral_ve`, the overcast tunnels |
| `tod_night3` | `lighting_mainlevel_twilight_02_neutral_ve`, the tealnight tunnels and radiosity |

The fields read, at midday and at night (`twilight_02`):

| component, field | midday | night | meaning |
|------------------|-------:|------:|---------|
| OutdoorLight `SunIntensity` | 170,000 | 6 | the sun's (moon's) illuminance, lux |
| OutdoorLight `SunColor` | (0.99, 0.78, 0.60) | (1, 1, 1) | linear RGB |
| OutdoorLight `SunRotationX`, `SunRotationY` | 153.1, 34.7 | 229.6, 90 | degrees: bearing and elevation, by the values (the bearing's axis is not checked) |
| OutdoorLight `SkyColor`, `GroundColor` | (0.318, 0.341, 0.4), 0.05 grey | the same | not overridden: the defaults |
| Sky `LuminanceScale` | 983 | 30 | the sky textures' values to luminance, cd/m² ("Sky" below) |
| Sky `SkyType` | `Procedural` | `Procedural` | with the same Rayleigh and Mie coefficients at both times; what is drawn is a photographed panorama ("Sky" below) |
| Tonemap `MinEV`, `MaxEV` | 14.25, 15 | 0.75, 2.25 | the automatic exposure's range, EV at ISO 100 |
| Tonemap `ExposureCompensation` | 1.1 | -1.1 | stops |
| Tonemap `TonemapMethod` | `FilmicNeutral` | `FilmicNeutral` | |

The low sun (`day_05_morning`), read 2026-12-04: `SunIntensity` 800, `SunRotationX`,
`SunRotationY` 118.5, 20, `MinEV`, `MaxEV` 6.5, 7.25, `ExposureCompensation` 0.9; its
sky's `LuminanceScale` 88.3, `PanoramicRotation` 0.836, `SunSize` 0.003, `SunScale`
40,000. Overcast (`day_04_overcast`): 1,500 lux, 225°, 18.3° up, EV 4 to 7, sky 60. No
visual environment names an hour: the clock's hours are nfsh's (`lighting::KEYS`).

Each zone's `worldart_zs_<n>_midday` (and `_tealnight`, `_sunset`, `_overcast`)
bundle holds the zone's precomputed indirect light for that time ("GI grid" below). The
time-of-day databases name theirs: `tod_day4` imports the `_midday` radiosity,
`tod_day8` `_sunset`, `tod_day9` `_overcast`, `tod_night3` `_tealnight`.

### GI grid

Read 2026-12-07; `frostbite::gigrid` reads the default probes. A zone's `_<time>`
variant (`worldart_zs_494_midday`) is a `SubWorldData` placing:

- a `StaticEnlightenEntityData` whose `EnlightenData` is
  `worldart_radiosity/zone_static_494_midday`, a `StaticEnlightenData`: a
  `DatabaseResource` res and three flat textures, the zone's lightmap atlas (216×332
  in zone 494): `…_staticirradiancetexture` (BC6H, unsigned), `…_staticdirectiontexture`
  (BC7) and `…_staticskyvisibilitydata` (BC1). Its `DynamicEnlightenData` is
  `worldart_radiosity/zone_494`. Which mesh lies where in the atlas (the res, a second
  set of texture coordinates) is not worked out, so these aren't drawn.
- a `GiGridAssetSelectorData` naming its time's grid by GUID (`SelectionEvents[0]`
  `AssetGuid`; event `Midday_GiGrid`), and a `GiGridStreamingGroupEntityData` whose
  `GiGridStreamingGroupAsset` lists the grid cells the zone covers (`CellIndex`,
  `CellCoverage`) and a `PackedStreamingGroupResource` res with their probes.

The level (`levels/mainlevel/mainlevel`) holds the grids: a `GiGridLevelEntityData`
whose `Grids` are nine `GiGridState`s, each a `GridGuid`, `WorldOffsetCellSize` (the
grid's corner x, y, z and its cell size: −256, 46, −256 and 512 m for the times of
day) and its `Cells` (`Coord` X, Y, Z). Grids 0 to 3 are midday, overcast, sunset and
tealnight (`aa53c895…`, `b21296bf…`, `808f7cba…`, `76df7a2d…`, the GUIDs the zones'
selectors name); 4 to 8 have 1 to 42 cells (interiors, not followed). Its
`CustomData`, a `GiGridProbesLevelCustomData`, gives each grid by the same index a
`DefaultProbe`: nine `Vec`s, of which the first four are set, the rest 0.

**A probe** is the light a surface at a point gets, by its normal, x, y, z the red, green
and blue: the constant term, then the x, y and z terms (Frostbite's axes, y up), in
cd/m², without the sun's direct light. The terms are the irradiance over π as it stands
(E = π (c + x n.x + y n.y + z n.z)), with no basis factor or cosine lobe left to apply.
The w components (0.876, 0.008, 0.216, 0.008) are the same in all four times and not
read. What settles the reading: midday's x and z terms lean towards the sun's bearing
(green 151°, the sun 153°), sunset's warm x term towards its sun's (+x), and the sizes
are the sky panoramas' (2026-12-27; each decoded, times `LuminanceScale`, summed over the
dome, black below the horizon). An L1 fit of irradiance over π has a constant of
∫L / 4π (0.0796 ∫L) and linear terms of ∫L n / 2π (0.159 ∫L n). Green over the
panorama's: constant 0.0799 midday, 0.0815 low sun, 0.0839 overcast; x, y, z 0.158,
0.144, 0.153 midday, 0.160, 0.152, 0.155 low sun, y and z 0.145, 0.159 overcast (its x is
near 0). The night's is off (0.062; its mask and gradient weren't laid in). Read until
0.225.0 as orthonormal coefficients of the light, they came out 3.5 (constant) and 3.1
(linear) times too dark. So the default probe is the sky alone: no light from the ground.

| time | green c0 | facing up (lux) | colour |
|------|---------:|----------------:|--------|
| midday | 9,433 | 50,300 (the panorama 45,500) | blue-white |
| sunset | 42.1 | 232 (208) | warm, from +x |
| overcast | 30.5 | 181 (187) | grey |
| tealnight | 0.245 | 0.94 (1.39) | teal (0.11, 0.24, 0.25) |

The time's visual environment's `EnlightenComponentData` sets
`GiGridProbesIrradianceScale` 1 at all four and `BounceScale` 0.65 at midday, 0.55 at
the low sun, 0.4 overcast and 1 at night.

**The packed probes** (`PackedStreamingGroupResource`, 509,392 bytes in zone 494's
midday; read 2026-12-07 by `frostbite::giprobes`): a u32 cell count and the u32 offset
of the cell table (0x10), each row 16 bytes: the cell's index, its chunk count and the
offset of its chunk table, whose rows are a chunk's size and offset (16 bytes). A chunk
is a 0x40-byte `RTXE` header, then at 0x48 a `PIPC` block (the cell's tree) or a `PBPC`
block (pages of probes). Offsets in a block count from its magic plus 8 (`base`).

- **`PIPC`**: at base+0x1c the nodes' count and offset, at base+0x28 the probes', at
  base+0x34 the levels' (4 rows of 8 bytes: each level's first probe and count), at
  base+0x40 the cell's corner and edge as floats (3,840, 46, 1,792 and 512 for cell
  44). A node is 16 bytes: its first child's node, its first probe's index, a 27-bit
  child mask and a 27-bit probe mask, bit x + 3y + 9z (y up). Children and probes are
  stored in mask-bit order. A node splits into 3×3×3 children a third its edge, and
  its probes sit on its children's near corners, so each level's probes over all its
  nodes lie on one lattice a third as fine as the last: 170.7, 56.9, 19 and 6.3 m in
  four levels (cell 44: 227 nodes, 2,737 probes: 22, 225, 2,042, 448 a level). This
  placing, rather than at the children's centres, is the one where a parent's probe
  and its child's at the same place agree (median 6 to 9% apart in cells 51 and 182,
  against 20 to 23%). A probe is 4 bytes: its page less one in the low u16, its slot
  x + 8y + 64z in the high.
- **`PBPC`**: at base+0x14 the page numbers' count and offset (a u32 each, 1 to 4 in
  the first chunk, 5 on in a second), at base+0x24 the offset of a row: the page size
  (0x2000), a 4, all the pages' bytes and their offset. A cell shared by zones spreads
  its pages over their groups: zone 494 holds cell 44's pages 1 to 4 of 24, and none
  of cell 74's.
- **A page** is 512 probes of 16 bytes, 8×8×8. A probe's first u32 is its constant
  term as an R11G11B10 unsigned float (red in the low bits), in cd/m², the default
  probe's units: cell 44's root probe 171 m up at the cell's corner is 6,848, 9,472,
  11,520 (the default 5,681, 9,433, 12,020), the one below it on the ground 1,296,
  1,984, 2,560. A probe inside a wall has a first u32 below 512 (0, or a slot of the
  page, perhaps the probe standing in for it) and small numbers after it. The other 12
  bytes of a lit probe are the x, y and z terms (worked out 2026-12-27, drawn since 0.226.0), a
  u32 each: a signed byte, then **blue, green, red** as unsigned bytes, each the term over
  twice the constant one (term = 2 × constant × (byte / 127.5 - 1), as no light can pass
  twice). The signed bytes of the three together are a unit vector over 127, mostly
  straight up ((5, 127, 5)): a direction, its use not known. What settles it: a midday
  probe over open ground, constant (7,744, 11,264, 12,544), is the default probe plus a
  warm (2,060, 1,830, 520), and a ground sending that up takes as much off the y term,
  which gives bytes 138, 155, 174 for its red, green, blue: the data has 137, 155, 177
  (x predicted 146, 146, 145: 147, 148, 149; z 98, 95, 94: 93, 91, 87). So the cells
  hold the ground's bounce, with its direction, and nfsh's own (`gigrid::bounce`) counts
  it twice where they reach; that probe's is a ground of albedo about 0.10, 0.09, 0.03.
- **Leftovers**: many probes inside walls aren't dark but hold what the bake's reused
  buffer last held, another place's or time's light: in zone 358's overcast, 528 of cell
  261's 2,560 lit probes read 400 to 17,000 cd/m², midday's sizes. The tree is the same at
  every time, and so are the signed bytes' direction and which probes are walled in. So a
  probe that is dark at any time, faces another way at another, or has the same 16 bytes at
  two is a leftover, and is dropped at all four (`drop_leftovers`): none of the 528 is left.

The light at a point is the finest level whose eight probes around it are lit for
more than a third of their trilinear weight, those weighted (nfsh's rule: Heat's own
sampler is in its shaders, not read). In zone 494 the midday light is 0.63 to 1.34
times the default probe's (5th to 95th percentile, median 1.02); tealnight's 0.85 to
10.9 (median 3.7: the bake holds the city's lamps, the default only the moon's sky).

### Colour grading

Read by `frostbite::lighting::Grading` (2026-12-05). Each time of day's neutral visual
environment sets its `ColorCorrectionComponentData` neutral (no `HdrColorGradingLut`,
saturation, contrast and brightness 1), at `Priority` 10; its post effects
(`…_posteffects_ve`, `Priority` 20, so its components win) set the grading:

| time | post effects | LUT (`GradingLutAsset`) | saturation | contrast |
|------|--------------|-----|-----------:|---------:|
| midday | `lighting_mainlevel_day_02v03_posteffects_var_01_ve` | `lighting/lut/day_02/day_02_var_01/lut_roboto_day_02_var_01_v17_b_stylised_3_noredmanip` | 0.95 | 1 |
| night | `lighting_mainlevel_twilight_02_posteffects_ve` | `lighting/lut/twilight_02/lut_roboto_twilight_02_v04` | 0.85 | 1.05 |
| low sun | `lighting_mainlevel_day_05_morning_posteffects_ve` | `lighting/lut/day_05_morning/lut_roboto_day_05_var_02_v01` | 0.9 | 1 |

Brightness is 1 and `Hue` 0 at all three; `ColorGradingMaxHdrValue` is 1. A
`GradingLutAsset`'s `Resource` is a texture res like a `TextureAsset`'s: a volume,
33×33 with 33 layers, one mip, format **0x1B**: 4 bytes a texel, 10:10:10:2 unsigned
normalized, red in the low 10 bits, then green, then blue, alpha 3 (143,748 bytes).
Red runs along a row, blue across the layers, and green *up* the rows: row 0 is green
1. Read that way each LUT is near the identity (a mean difference of 0.036 to 0.047),
with black black and pure red red: the night's lifts the shadows towards teal (0.125
grey becomes 0.046, 0.058, 0.067) and steepens the mid-tones; midday's dims white to
0.87, 0.91, 0.80. Taken (not settled by the data) as indexed by the tonemapped colour
sRGB-encoded, after brightness, contrast about 0.5 and saturation about the Rec. 709
luma (DECISIONS 2026-12-05, "colour grading").

The post effects' other components (bloom's weights and colours in their
`TonemapComponentData`, vignette, film grain, lens flares) are not read; their fog is
"Fog" below.

### Fog

Read by `frostbite::lighting::Fog` (2026-12-06). Each time's neutral visual environment
sets its `FogComponentData` (`PropertyOverrides` lists 16 to 27 fields); its post
effects' fog lists only `Enable` (midday's, on) or nothing, so the neutral one's
values stand. A field is taken from the highest-priority environment that lists it,
else from the neutral one, whose unlisted fields are the defaults.

| field | midday | night | low sun |
|-------|-------:|------:|--------:|
| `Start`, `End` (m) | 100, 8,000 | 50, 3,200 | 150, 13,000 |
| `Curve` | (2.233, -2.123, 0.809, -0.042) | (-0.460, 1.483, -0.035, 0.010) | (0.278, -0.812, 1.520, 0.012) |
| `HeightFogEnable` | true | true | true |
| `HeightFogStart`, `HeightFogEnd` (m) | 100, 3,500 | 0, 700 (default start) | 200, 3,500 |
| `HeightFogCurve` | (2.481, -2.729, 1.280, -0.004) | (0, 0, 0, 1), the default | (5.111, -7.210, 3.503, -0.274) |
| `HeightFogAltitude`, `HeightFogDepth` (m) | 0, 110 | 150, 200 | 0, 110 |
| `HeightFogVisibilityRange` (m) | 2,000 | 5,500 | 2,000 |
| `HeightFogFollowCamera` | 1 | 1 | 1 |
| `FogColorEnable` | false | false | false |
| `FogGradientEnable` | true | true | true |

`FogDistanceMultiplier` is 1 throughout. A curve's (x, y, z, w) is read as
x t³ + y t² + z t + w of the ramp t from `Start` to `End`: each rises from about 0 at
t = 0 to about 1 at t = 1 (midday's to 0.88), and the default (0, 0, 0, 1) is 1
throughout, which only this reading makes a no-op curve. The night sets `FogColor`
(0.49, 0.67, 1.26), `FogColorStart` 200, `FogColorEnd` 2,000 and a `FogColorCurve`,
but overrides `FogColorEnable` to false. How nfsh reckons the fog from these
(DECISIONS 2026-12-06, "fog"): the depth fog is the curve of the ramp; the height
fog's layer is full below `HeightFogAltitude` (plus the eye's height times
`HeightFogFollowCamera`) and thins linearly to nothing `HeightFogDepth` above it, a
line through it fading as e^(-3.912 d ρ / `HeightFogVisibilityRange`), times its
curve. With `FogGradientEnable` the fog's colour is the time's `SkyGradientTexture`
("Sky") along the view ray, times `LuminanceScale` (DECISIONS 2026-12-06, "fog
gradient"). Not read: the participating media (`ParticipatingMediaEnable` is false), the
forward light scattering, the transparency fade.

### Lights

Read by `frostbite::lights` (2026-12-05) into each zone's `lights`. A lamp is an
`ObjectBlueprint` (`worldassets_hashtag/common/lights/…`) whose `StaticModelEntityData`
has these `Components`:

- a `PartComponentData` whose `HealthStates` list the part intact (the first, `Health`
  100) and broken; the intact one's `Objects` hold the light (`PbrSpotLightEntityData`
  or `PbrSphereLightEntityData`, in the same partition) and a lens flare;
- a `LightControllerEntityData` (`Intensity`, `AttenuationRadius`, `OuterAngle`,
  `Color`, `RadiosityColorScale`, `CastShadowsEnable`), whose link sets the light.

The blueprint's `PropertyConnections` route its interface's `DataField`s to the
controller; a field's `Id` is the hash of its name (`name_hash`), its `Value` a string
("13000", "(1,1,1)", "True"). Where the controller is routed a field the interface's
value holds, else its own. The light's own values are what the controller then
overrides:

| lamp | light's own | interface (controller) |
|------|-------------|------------------------|
| `lgt_brk_streetlights_single_03_10m` | spot, 1,500 lm, 10 m, inner 160°, outer 179°, IES `ies_hps_70w_115_07s_r2_dg` as a mask | 13,000 lm, 40 m, outer 179°, white, radiosity ×10 |
| `lgt_nc_walllight_02` | spot | 4,000 lm, 20 m, outer 179°, radiosity ×3 |

A light's `Transform` is in the model's space (the part's `Transform` between, the
identity in those read). Every lamp's light has `forward` straight up (+y), so the
beam is taken to point along -forward, down; the one spot placed alone in zone 494
(the casino's back entrance) then lights its wall from below. The angles are whole
cone angles in degrees. `LightUnit` is `LuminousPower` (lumens): a spot's intensity is
taken as lumens over π candela and a sphere's over 4π, as Frostbite converts them,
so the cone's width doesn't change how bright it is. `Dimmer` multiplies it.

Zone 494 places 126 lights (2026-12-05): its eleven 10 m street lamps, 24 tube lights
at 15,000 lm, floodlights of 8,000 to 66,000 lm reaching 30 to 60 m, wall lights and 8
spheres of 50 lm. Not read: shadows, volumetrics, the radiosity scale, the lens flares,
`IESMultiplier` (1, 4 or 10), and the zone's interface values routed to the lamps at
run time.

**IES profiles** (read 2026-12-20; `frostbite::lights::Ies`, `profiles`): a light's
`IESProfile` imports an `IesProfileAsset` (`iesprofile/<height>/ies_<lamp>`, 25 in the
store), whose `SourceResource` res (type `0deafe10`, 32,804 bytes) is a 32-byte header
(u32 columns, 128; f32 the source profile's lumens; f32 its peak candela; u32 the
header's size, 32; zeros), then 128 × 128 half floats row by row, then 4 bytes more.
Each value is the intensity as a share of the peak (at most 0.96 to 1). Rows run 0 to
180° from the beam's axis: row 0 holds one value (the beam's own direction), and a
street lamp's fall to nothing by about 90°. Columns run round the axis, 0 to 360°,
wrapping. Read as: rows are linear in angle, not in its cosine (the table times its
peak, integrated over the sphere, gives 5,012 lm for the 70 W profile's stated 4,186
and 25,760 for the 250 W's 14,584; linear in cosine, 5,968 and 31,828); the columns'
0° faces away from the light's `right`, 180° along it, as Frostbite's light space
(atan2 over up and right), which puts a road lamp's dim side behind it (the 15 m
dual lamp's `right` points back at its pole, where its profile is lowest, 0.07 to 0.15,
against 0.16 to 0.3 to the front and 0.7 to 0.8 along the road both ways). Every light
naming a profile has `UseIESProfileAsMask` true; those with it false name none. The
lamps' Φ/π is close to their profiles' peaks (the 15 m dual lamp's 66,000 lm: 21,008
cd against `ies_hps_250w_ovf25sxx2d`'s 21,538; the 10 m lamp's 13,000: 4,138 against
`ies_hps_70w_115_07s_r2_dg`'s 4,994), so the mask scales the spot's Φ/π as its peak.

A vehicle's searchlight (2026-12-08; `frostbite::lights::searchlight`): the police
helicopter's blueprint (`vehicles/player/ai_helicopter/ai_helicopter`) has a
`SearchLightComponentData` (identity `Transform`, no components, `LightStayOnTime` 0)
connected to a `LightComponentData` whose `Light` is a `PbrSpotLightEntityData`:
white, 550,000 lm (`LuminousPower`), inner angle 0 and outer 40°, reaching 100 m,
`Dimmer` 1, identity `Transform`, shadows and volumetrics off. Nothing in the data
says where it aims; another entity's property connection drives the light's
`Enabled`-like field (2662400) at run time, not read.

### Sky

The `SkyComponentData` names three textures (references to other partitions), each a
flat `TextureAsset`:

| field | midday | night | what it is |
|-------|--------|-------|------------|
| `PanoramicTexture` | `levels/mainlevel/lighting/day_02/t_sky_floridastpeter_0928_1633_ev1588_lux133000_sunnyafternoon_abs_panoramic_v7` | `…/twilight_02/cs_zararides_skypanoramic_01_ver6_green` | 4096×1024 BC6H (unsigned), 13 mips: the upper half of the sky, equirectangular, the zenith along the top row and the horizon along the bottom |
| `SkyGradientTexture` | `…_panoramic_v7_2_gradient` | `…_ver6_green_gradient` | 128×64 BC6H: the whole sky from the zenith (top) to the nadir (bottom); the night's is mirrored about the horizon |
| `PanoramicAlphaTexture` | `levels/vtar/vtar_yuta/lighting/lookdev_panormaicmask` | `levels/test_levels/testrange_lighting_lookdev_01/lighting/panoramicalphatexture` | 128×32 BC1 sRGB and 32×8 BC1: nearly all white |

**The textures' values times `LuminanceScale` are luminance in cd/m².** Midday's
panorama, a photograph by its name (St. Petersburg, Florida, 16:33, EV 15.88, 133,000
lux, "abs"), has a median value of 9.27: 9,100 cd/m² at 983. Its band nearest the zenith
gives about 4,300 cd/m², a clear blue sky's, and its whole half-sphere about 42,000 lux on
level ground (decoded with a BC6H decoder; the ratio to the photograph's 133,000 lux is
the sky's share beside the sun). At night 0.0103 × 30 = 0.31 cd/m².

The other fields read:

| field | midday | night | read as |
|-------|-------:|------:|---------|
| `PanoramicRotation` | 0.44 | 0.719 | turns: the bearing of the panorama's left edge (u = 0), bearings as the sun's; u runs to the right, against the bearing (u = rotation - bearing). The sun's glow (the brightest 200 to 100,000 texels) is at u 0.010 to 0.030 at midday and 0.500 to 0.506 at the low sun, where the suns' bearings put it at 0.015 and 0.507; run with the bearing, they would be at 0.985 and 0.493 |
| `PanoramicUVMinX`, `…MinY`, `…MaxX`, `…MaxY` | 0, -0.02, 1, 1 | the same | the part of the panorama laid over the dome, left to right and zenith to horizon |
| `DrawSunDisc`, `SunSize`, `SunScale` | true, 0.001, 10⁷ | true, 0.002, 50 | the disc's angular radius (radians) and luminance (cd/m², times the sun's colour) |
| `Enable` | true | true | |

Not read: the clouds' layers (no textures at either time), `HdriTexture`,
`StaticEnvmapTexture` and `CustomEnvmapTexture` (null), the atmosphere's coefficients,
radii and scale heights (Rayleigh 5.8, 13.5, 33.1 per 10⁶ m, Mie 4 per 10⁶ m with
g = 0.785, Earth 6,390 km, atmosphere 6,480 km), `HdriRotation` (32 and 277) and
`SkyEnvmap8BitTexScale` (0.25).

## Cars

A car (`car_nissan_gtr_2017`) is three groups of ebx:

- **Its item**, `items/<car>/<car>` (`RaceVehicleItemData`). Its `SubItems` are the
  parts it is sold with, one partition each: bumpers, fenders, skirts, hood, boot,
  mirrors, spoiler, diffuser, exhausts, head and tail lights (`..._seta`), the rims
  front and rear (`RimsItemData`), the tyres (`TiresItemData`,
  `items/shared_tires/shared_tire_regular_default_f`/`_r`), brake discs and calipers,
  and items with no mesh (engine, drivetrain, sliders, licence plate).
  `MeshBlueprintPermutations[0].Meshes` lists a part's meshes: `MeshGuid` (the GUID of
  a mesh blueprint's instance, not of a partition), `Tag` (the corner a wheel's mesh
  goes on: `vehicles/frontleft`, `frontright`, `rearleft`, `rearright`) and `Rotate`
  (the mesh made for the other side, turned half round). A rim has its `Diameter`
  (0.54 m on the GT-R) and `Width`; a tyre has `TireMeshInfos`, one per size, each
  with its meshes, `InnerDiameter` (0.497, 0.436, 0.366), `OuterDiameter` (0.626) and
  `Width` (0.254). `Location` is `ItemPosition_Front` or `_Rear`.
- **Its blueprint**, `vehicles/player/<car>/<car>` (`RaceVehicleBlueprint`, 255
  instances on the GT-R). Each customisation slot (`MeshCustomizationComponentData`,
  `RimCustomizationComponentData`, `TireCustomizationComponentData`,
  `BrakeDiscCustomizationComponentData`, `CaliperCustomizationComponentData`) has its
  `Transform`, its `Tag`, and `CustomizableMeshInfos`: imports of the meshes that can
  go there. Each such `CustomizableMeshInfo` partition (`..._cmi`) has the
  `BlueprintGuid` an item's `MeshGuid` names, and `OwningBundleReference.Name`, the
  bundle of that blueprint: the blueprint is the ebx of that name less `_Bundle`
  (`.../Car_Nissan_GTR_2017_WheelFL_SetA`, or a shared one such as
  `Vehicles/SharedCustomizedParts/Tires/Shared_Tire_Race01_FL`), a
  `CustomizableMeshBlueprint` whose `MeshProxyEntityData.Mesh` imports the mesh.
  The four wheels are `RaceWheelComponentData`, their `Transform` the wheel's centre
  (GT-R: x ±0.78 to ±0.80, y 0.19, z ±1.39; `Config` names the front or rear wheel
  tuning). The root's `LinkConnections` join each wheel's rim, tyre, disc and caliper
  slots (`Source`) to their wheel (`Target`). The car faces +z, and its right wheels
  are at −x: the rear-right slots link to the wheel at x −0.80, and the front-left
  rim's badge faces +x.
- **Its tuning**, `vehicles/tuning/<car>/<car>_<system>config` (see `vehicle.rs` and
  `powertrain.rs`), one `RaceVehicle<System>ConfigData` each: `chassis`, `aerodynamics`,
  `steering`, `engine`, `transmission`, `brakes`, `tire`, and the tyres' grip in
  `analyticaltireconfigfront` and `…rear`. What ties them together is the car's
  `vehicles/player/<car>/<car>_racevehicleconfig` (`RaceVehicleConfigData`): its fields
  `Chassis`, `Aerodynamics`, `Steering`, `Engine`, `Transmission`, `Brakes`, `Tire`,
  `Suspension`, `XCar`, `Drift` import each system's partition, and the shared ones
  from `vehicles/tuning/default_car/` (`ABS`, `ESC`, `TCS`, `Tumble`, `SteeringWheel`,
  `ForcedInduction` where the car has none of its own); the tyre config's
  `AnalyticalTireDataFront` and `…Rear` import the grip. nfsh follows these links, as
  not every car keeps the names above (the police cars below).
  - **Curves** are `Vec3[]`s: element 0 the lower corner (x, y, z = 1), element 1 the
    upper (x, y, z = the number of points, 8 in every one seen), then the points, x and y
    from 0 to 1 within the corners and z the cubic spline's second derivative there in
    those units (the GT-R's torque points satisfy the spline's continuity equations).
    Repeated x makes a step.
  - **Units are mixed**: torque in lb-ft (`Torque`, `EngineFrictionTorque`, the brakes'
    `…BrakeTorqueVsSpeed` per wheel), speed in mph (`TopSpeed`, 230 for nearly every
    car and 255 for the Regera, a ceiling; the speed axes of the brake, aero and weight
    curves, 0 to 250), rpm, kilograms and metres. Settled from the data: the 2000
    Civic Type R's peak torque is 118 and the McLaren F1's 479.5, their makers' lb-ft.
  - **`Gears`** (`GearData[]`): reverse, neutral, then the forward gears, `TopGear` of
    them used (some list a spare after it); each a `GearRatio`, `GearEfficiency`,
    `GearUpRPM` and `GearDownRPM`. `FinalGear` the final drive; `TorqueSplit` the front
    wheels' share (0 rear-wheel drive, 1 front, the GT-R 0.4).
  - **Grip** (`RaceVehicleAnalyticalTireConfigData`, see `tyre.rs`), as multiples of
    the load. Along the tyre, `LongGripCurve`s (`PeakGrip` at `SpinRatioForPeakGrip`,
    then `FinalGrip` at `SpinRatioForFinalGrip`) for no slip angle and large ones,
    driving and braking (`…forZeroSlipAngle`, `…forLargeSlipAngles`, `Braking…`): the
    GT-R's rear 1.7 at 0.05, falling to 1.55 at 0.7. Across it, `LateralGripCurve`s
    (`PeakGrip` at `SlipAngleForPeakGrip` degrees, `InitialGripRate`,
    `SlipForPeakGrip`) for no spin ratio and large ones: the GT-R's rear 2.25 at 10°
    (rate 0.85), its front 2.15 at 20° (rate 0.225). Between them,
    `SpinRatioInfluenceOnLateralGrips` (`MinimumSpinRatio`, `LargeSpinRatio`,
    `LongInfluencePower`, `MaximumLongInfluence`) says how far the spin ratio takes
    the lateral grip to its large-spin curve, and `SlipAngleInfluenceOnLongGrips`
    (`MinimumSlipAngle`, `LargeSlipAngle`, `LateralInfluencePower`,
    `MaximumLateralInfluence`) how far the slip angle takes the longitudinal one; a
    traction and a braking set of each. `TorqueRatioToSlipRatioConstant` (0.47) and
    `LateralRelaxationLength` (1.8 m) are there too; `GripFactor`, `AvailableGrip`,
    `WheelLoadTireResponse` (0) and the camber fields aren't used yet. How the
    numbers draw each curve is our reading (DECISIONS "2026-12-04: The driven car's
    tyres and body").
  - **The body**: `InertiaBoxVehiclePhysics` (the GT-R's 1.906 × 1.358 × 4.675 m) is
    the box whose turning the body's is, and gives the drag's frontal area.
    `InertiaBoxCollision` (2.5 × 1 × 5 m) is the box whose turning it is when it hits
    something: larger than the body, so a blow turns it less. Neither is the car's
    shape; nfsh takes that from the drawn body and its parts.
    `GravityScale` (chassis config) is 1 in 159 tunings and 0.61 in the G63's: nfsh
    scales the weight's pull down a slope by it.
  - **Driver aids** are in `vehicles/tuning/default_car/`: `defaultescconfig` (its
    `ESCOverSteerFrontBrake` all zero, so off), `defaultabsconfig` (a torque-ratio
    anti-lock, `ABSTorqueRatioLowerBound` 0.98 and `…UpperBound` 1.02; the slip-ratio
    system disabled), `defaulttcsconfig` (`TractionControlScalar` 0, off). A car's
    `xcarconfig` (dive, squat, roll and wheel spring scalars) moves the drawn body.
  - **The suspension** (`RaceVehicleSuspensionConfigData`, see `suspension.rs`), a
    front and a rear value of each: `SpringSpecs…` (the GT-R's 360 and 340, read as
    lb/in; 333 to 414 on the cars seen, whatever their mass) with
    `SpringProgression…` (0.07, read as the rate's gain per inch compressed);
    dampers as curves by mph, `ShockSpecs…` compressing and `ShockExtSpecs…`
    extending (28.6 and 51.5 on the GT-R's front, flat, read as lb·s/in), with
    `ShockValving…` (175, read as the knee in mm/s), `ShockDigression…` (0.8, the
    power the force grows by past it) and `ShockBlowOut` (1.1, not used);
    `SwaySpecs…` the anti-roll bars by mph (35 and 40, read as lb/in);
    `TravelSpecs…` (30 on every car seen, read as cm); `RideHeightSpecs…` (9.12 and
    8.82 on the GT-R, 15.6 on the F-150 Raptor; not used: the drawn car's ride comes
    from its mesh and wheels); `CamberFront`, `…Rear`, `Caster`, `ToeFront`,
    `…Rear` as curves by mph (all 0 on the GT-R; not used). The chassis's
    `TumbleLocalCOG` (0, 0.236, 0.365 m) puts the centre of mass that far above the
    origin; its `RollCenter` curve and the wheelie fields aren't used yet.

The body mesh (`vehicles/player/<car>/<car>_mesh`) reaches 0.04 m below the car's
origin, and the wheel centres are 0.19 m above it: with the tyre's radius (0.34 m on
the GT-R, its inside sized to the rim), the origin stands 0.15 m above the ground.

### Nitrous

Worked out 2026-12-26 from the ebx alone: the executable's code sections are encrypted on
disk, so nothing here is read from its code. What is a reading, not a written fact, says so.

- **The tanks**: `vehicles/tuning/performanceupgrades/nos/nos_<1-6>_<kind>_config`
  (`balanced`, `power`, `duration`, `oneshot`, `adjustable`), each a
  `RaceVehicleNOSConfigData`; `nos_time_cop_cheat_config` is the cops' endless one.
  `defaulttuning/nosupgradesdatalist` lists all 32, the last (31) `nonosconfig`, whose
  `Capacity` is 0.
- **What is sold**: `items/performanceitems/nositems/nos_<1-6>_<kind>` (`NosTuningItemData`:
  `BuyPrice`, `SellPrice`, `UnlocksAtRepLevel`, `NOSUpgradeIndex` into that list,
  `NOSBuildupConfig`). `nos_0_none` has index 31. The first, `nos_1_balanced`, costs 5,000
  and sells for 2,000, from rep level 1.
- **Most stock cars have one**: the car's engine item (`items/performanceitems/engines/`,
  see "Performance parts") names a nitrous item among its sub-items: `nos_1_balanced` in 131
  of the 144, a level 3 or 4 tank in 5, `nos_cop_cheat` in 5 and `nos_0_none` in 3, the
  BMW M3 E30's starter engine among them.
- **`Capacity`** (3.5 for most), **`NumberOfTanks`** (1 to 5), **`MaxUpgradedCapacity`**,
  `CapacityInterpolationSpeed` 0.5, `GripIncrease` 0 throughout.
- **`RechargeRate`**: capacity a second by speed (0 to 250, read as mph like the other
  tuning), flat in every tank sold: 0.14 for level 1, so 25 s for a 3.5 tank.
- **`FlowRate`**: capacity a second, read as by seconds since it was fired:
  `nos_1_balanced` goes from 1.31 to 2.0 over 0 to 2, and burning 3.5 along that curve
  takes 2.02 s, the curve's own length (power 1.40 s, duration 2.60 s).
- **`ForceVsSpeed`**: the push, flat in every tank sold: 20,000 for level 1 up to 40,000 or
  47,500 for level 6; read as newtons. `ForceVsSpeedModifier` is null.
- **`TorqueBoost`**: 0.2 for `nos_1_balanced`; read as a share added to the engine's torque.
- **`OneShotNOS`**: true for most; read as a shot that burns its tank out once fired.
- **`RaceVehicleNOSBuildupConfigData`**: what driving adds to the tank.
  `time_nosbuildupconfig` (named by `nos_1_balanced`): `DriftBoost` 0.25,
  `NearMissBoost` and `DraftBoost` 0.45, `WrongLaneBoost` 0.15, `AirborneBoost` and
  `SlamCopBoost` 1, `PerfectShiftBoost` 2.4. Whether each is a rate or an amount isn't
  written.
- **Fired by** `ConceptSprint` (`ID_INPUT_ACTION_NITRO` in
  `race/configurations/input/vehicleinputgraph_inputactionmapsdata`): the pad's lower face
  button (A, cross) and the left Ctrl key.
- **On the HUD**: `ui/hud/instruments/hud_instruments_nos` (a bar) and
  `hud_instruments_nostank_widget` (a tank each).

### Performance parts

Worked out 2026-12-26 from the ebx alone. What is a reading, not a written fact, says so.

- **A stock car's parts** are its item's (`items/<car>/<car>`) sub-items, three of which hold
  the rest as their own `SubItems`, under `items/performanceitems/`:
  `engines/<car>_enginestructure` (a nitrous, cooling, crankshaft, ECU and exhaust manifold
  item and a forced induction), `frames/<car>_frame` (suspension, brakes, tyres) and
  `drivetrains/<car>_drivetrain` (gearbox, clutch, differential). Their `SortedScope` holds
  item IDs, read as the parts that fit (the M3 E46's drivetrain lists the clutches' and
  differentials'). The car item's own lists, with its body parts, the engines that
  can be swapped in (5 to 11 for most cars).
- **Every item** has `Id` (an `ItemDataId`), `BuyPrice`, `SellPrice`, `UnlocksAtRepLevel`,
  `Grade`, `Purchasable`, `Sellable` (both false for the stock parts), `ItemBrand`,
  `LoadImpact`, `PerformanceModifier` (a reference, null in many) and
  `PerformanceModifierIndex` (into `genericlists/racevehicleperformancemodifiers_upgradelist`).
  Rep locks of 100, 1000 and 66666 are above any level a career reaches; read as parts not
  sold by level.
- **What is sold** (price; rep level):

  | Kind | Type | Items | Sold by level |
  |---|---|---|---|
  | Cooling, crankshaft, ECU, manifold | `CoolingItemData`, `CrankshaftItemData`, `EcuItemData`, `ExhaustManifoldItemData` | `engineparts/`, `generateditems/` `<kind>1` to `20` | 1 (10,000; 1), 3 (13,500; 4 to 9 by kind), 4 (16,000; 11), 5 (18,500; 19), 6 (21,000; 23), 7 (23,500; 31), 8 (26,000; 43) |
  | Forced induction | `ForcedInductionItemData` | `fi_items/upgrades/induction_<1-6>_<kind>` | 20,000; 7, 30,500; 15, 41,000; 27, 51,500; 39 |
  | Brakes | `BrakesItemData` | `brakes/brakes_<1-6>` | 2,500; 3, 5,000; 11, 7,500; 19, 10,000; 39 |
  | Tyres | `TirePerformanceItemData` | `tires/tires_<1-6>[_<style><1-2>]`, `dragtires_<1-6>_rwd` | 2,500; 2, 5,000; 11, 7,500; 19, 10,000; 35 (plain and drag; the styled ones' not compared) |
  | Suspension, differential | `SuspensionPerformanceItemData`, `DifferentialItemData` | `suspension/`, `differential/` `<style><1-2>` | 2,500; 4 (differential 3), 5,000; 10 (9), 7,500; 19 |
  | Clutch | `ClutchItemData` | `clutchitems/clutchitem_<005-035>` | 3,000; 6 (0.35 s) up to 15,000; 39 (0.05 s) |
  | Gearbox | `TransmissionItemData` | `transmissionitems/transmission<1-8>gear` | 2,500 to 7,500; 10 |
  | Engine | `EngineStructureItemData` | `engines/` (144) | its own price and level |

- **A modifier** (`RaceVehiclePerformanceModifierData`) is a list `PerformanceModifications`
  of `AttributeToModify` (`ATM_…`), `ModificationType` (`Addition`, `Scalar`, `Override`)
  and `Value`:
  - brakes 1 to 6: `FrontBrakeTorqueVsSpeed` and `RearBrakeTorqueVsSpeed` × 1.025, 1.05,
    1.1, 1.15, 1.2, 1.25; `ExtraBrakeStrength` + 1 to 6;
  - tyres 1 to 6: `LongitudinalFrictionScaleFront`/`Rear` × 1.05 to 1.3 by 0.05,
    `LateralFrictionScaleFront`/`Rear` × 1.03 to 1.18 by 0.03;
  - clutch: `GearChangeTime` overridden, 0.05 to 0.5 s; gearbox: `TopGear` overridden.
- **Styles**: suspension, differentials and styled tyres carry no change of their own in the
  first two kinds, only `GripUpgradePercent`, `DriftUpgradePercent`, `OnroadUpgradePercent`,
  `OffroadUpgradePercent` or `DragUpgradePercent` (0.2 to 1). Read as shares, added over the
  parts, of `performanceupgrades/handlingbuckets/<style>/`'s modifiers, by drive
  (`generic_rwd_gripbucket`) or ride height (`onroadbucket_20mm`), some cars with their own.
  A car's are the ones its `RaceVehicleConfig` names: `GripUpgrades`, `DriftUpgrades`,
  `OnroadUpgrades`, `OffroadUpgrades` and `DragUpgrades`, one each.
- **An engine** (`EngineStructureItemData`): `EngineUpgradeIndex` into
  `genericlists/engine_upgradelist`, each a `vehicles/tuning/enginedata/<car>_enginedata`
  (`RaceVehicleEngineData`): `EngineConfig`, the torque curve it runs on, and
  `EngineUpgrades`, whose modifier adds to `EngineTorque` (lb-ft; 183 for the M3 E46) and
  scales `RevLimiterTime`, `MinTireTractionToShiftUp` and `…FirstGear`. A swap is another
  engine item, so another config.
- **How the engine's parts count** is a reading: `MinLevelOfSubItems` to
  `MaxLevelOfSubItems` (10 for 136 engines, 20 for 8) are the levels between which that torque
  is added, none at the least, since 92 engines' stock parts are all of that least level. At
  the top all of it is: the config's torque plus the whole addition, with a level 5 dual
  turbo's boost (0.21 growing to 0.375), peaks up to `MaxRpm` within 1% of `MaxPotentialHP`
  for some 95 of 135 engines and within 2% of the median for 120. Between, nfsh takes the mean
  over the cooling, crankshaft, ECU and manifold of how far each `Grade` is along those levels:
  that the four count alike isn't written, nor is what `PerformanceUpgradePercent` (the ECUs'
  and manifolds' only, 0.014 to 0.14) is for.
- **Forced induction**: `ForcedInductionUpgradeIndex` into
  `genericlists/forcedinduction_upgradelist`, a `RaceVehicleForcedInductionConfigData`:
  `LowBoost` and `HighBoost` (shares of torque: a turbo's 0.0 and 0.1 at level 1, 0.125 and
  0.6 at 6), `BoostStartRpm` (a share of the rev range), `LagTime`, `SpinDownTime`,
  `PeakPSI`, `InductionType`. Read as the boost growing from low to high over the revs.
- **A stock car is its tuning with its own parts on**: the engine configs' torque leaves the
  boost out. With the stock parts' boost the GT-R has 562 hp (its maker says 565; 481
  without), the McLaren P1 911 (903; 698 without) and the M3 E46, with none, 342 (333).
- **`TopGear`** past the gears the tuning lists: read as all it lists (the GT-R's 7 with an
  8-speed). `GearEfficiency4` to `9` are read as `Gears`' elements, reverse the first, so
  third gear to eighth. A swapped engine's gears change at the same share of its rev limit.
- **Changes nfsh's cars have nothing for** are left alone: the drift aids (`DriftScale…`,
  `DriftYawTorque`, `SideForce…` and the like), `SteerRate` and its kin, `Downforce…`,
  `Wheelie…`, `ExtraBrakeStrength`, and `XCar…` (the drawn body's ride height, dive and
  squat, which is all the on-road style changes).
- **Brand sets** (`commonbonussetinfoassetdata`): 3 or 6 parts of an `ItemBrand` add 0.15 or
  0.4 to two of nitrous, speed, brakes, acceleration and aero.

### Police cars

Worked out 2026-12-04. Heat's cops drive player cars in a police build, three of them
(`vehicles/vehicletags/cop_crownvic_*`, `cop_dodgecharger_*`, `cop_corvette_*`, each a
day, a night and a cargo tag), with their liveries in
`vehicles/customization/liveries/staticliveries/police/` and `…/cops/`
(`police_livery_01_ford_crownvictoriapoliceinterceptor_2008_d`, `_m`; the Charger SRT8
2013 and the Corvette Grand Sport 2017 too). No `vehicles/cops/` folder exists.

- **The Ford Crown Victoria Police Interceptor 2008**
  (`car_ford_crownvictoriapoliceinterceptor_2008`) is laid out as a player car:
  `vehicles/player/<car>/` (body mesh, blueprint, customisation slots, including
  `searchlightl`/`r`) and `vehicles/tuning/<car>/`. Its blueprint
  `vehicles/player/<car>/<car>` is the cop's (it imports
  `tuning/defaulttuning/cophealthprofile`, `policedefaultdamagegraphconfig` and
  `performanceupgrades/nos/nos_time_cop_cheat_config`); `<car>_player` is the build a
  player drives (`racerhealthprofile`, `nonosconfig`), each with its own
  `…_racevehicleconfig`. Some of its tuning partitions drop the `config` suffix
  (`<car>_steering`, `_engine`, `_transmission`, `_brakes`, `_drift`). Its item isn't
  `items/<car>/<car>` but `items/<car>/car_ford_crownvictoria_2008_cop` (and `…_player`),
  with the usual part sub-items. Read: 1700 kg, 2.96 m wheelbase, 37.5° lock, 487 lb-ft
  peak, 5 gears, final drive 3.55.
- **The Corvette's police tuning** sits in the road car's folder under another name,
  `vehicles/tuning/car_chevrolet_corvettegs_2017/car_chevrolet_corvettegscop_2017_<system>config`;
  not read yet.
- **The pursuit's data** is under `gameplay/cops/`: prefabs for the AI's manoeuvres
  (`aichaseprefab`, `aichargeprefab`, `aisearchprefab`, `aiescapeprefab`), the heat
  escalation tables (`dayheatescalationtable`, `nightheatescalationtable`,
  `cargoheatescalationtable`), values such as `playerminspeedforchasestart`,
  `chase_surrendertimelimit`, `copsearchduration`, `mintimebetweencopsearchparties`;
  `gameplay/cops/gamemodes/` the pursuit's modes (`escapegamemode`, `searchgamemode`,
  `surrendergamemode`, `interceptgamemode`, `busthandlinggamemode`) and roadblocks by
  heat level (`roadblocks/roadblockgrouptag_heat1` to `heat10`); `gameplay/ai/`
  the cops' driving traits (`copracingtrait_cargo`, `mediumcopracingtrait_cargo`,
  `hardcopracingtrait_cargo`). Not read yet but for the values below.
- **The pursuit's values** are each a `TweakableVarAsset` partition of its own, a
  `DefaultValue` string read as a float (`VarType` `TweakableVarType_Float`):
  `gameplay/cops/playerminspeedforchasestart` 5, `chase_surrendertimelimit` 12,
  `copsearchduration` 30, `pursuitoutofrangetimelimit` 5,
  `pursuitoutoflineofsighttimelimit` 3. Busting
  (`gameplay/cops/gamemodes/bustinglogic`, a `LogicPrefabBlueprint` around one
  `BustingLogicEntityData` whose fields are all 0 in the data and wired to the
  tweakables by property connections; `gameplay/tweakables/chase_bustingvariables`
  lists them) takes `gameplay/tweakables/chase_startbustdistance` 7 and
  `chase_startbustspeed` 9, `chase_endbustdistance` 10 and `chase_endbustspeed` 13,
  `chase_bustingtime` 5.2, `chasefarbustdistance` 50, `bustingmovementtrackerradius` 12,
  `chase_bustingtimelimitincrash` 2, and `gameplay/gamemodes/acceleratingtimetoescapebusting`
  1; the entity's own `BustTransitionDelay` is 0.5. Units are taken as metres, m/s and
  seconds. No distance for "out of range" was found: the range's countdown
  (`gamemodes/pursuitoutofrangecountdownplb`) and `pursuittargetlostlogic` are
  schematics whose comparisons are in the executable.

- **The light bar's timing** is the cop blueprint's `CopLightComponentData`
  (the Crown Vic's, `vehicles/player/<car>/<car>`): `CycleInterval` 0.15,
  `RedCycleEmissivenessColor` (3, 3, 0, 0) and `BlueCycleEmissivenessColor` (0, 0, 3, 3),
  read as the shader's `EXT_CopLights` in each half of the cycle, `LightsDisabled`
  (0, 0, 0, 0), `RedCycleColor` and `BlueCycleColor` white, `IntensityMultiplier` 0.2,
  and six lights and twelve lens flares at `LightLocation_LeftFront` and `_RightFront`.

### Police liveries

Worked out 2026-12-06 from the data. Each cop car has two static liveries: a colour map
`vehicles/customization/liveries/staticliveries/<folder>/police_livery_0N_<car>_d`
(4096², BC3 sRGB: the livery's colour, its alpha how much of it covers the paint) and a
material map `…_m` (BC1: red 0 on the body's panels, green where the livery covers),
with the template item `items/templateitems/<folder>/police_livery_0N_<car>` and its
`staticliveryitems/…_staticliveryitem` (no textures named; the link is by name). The
folders and names: `police/…_ford_crownvictoriapoliceinterceptor_2008`,
`cops/…_dodge_chargersrt8_2013`, `police/…_chevrolet_corvettegspolice_2017`. Livery 01 is
teal, 02 black and white.

- **The template** (`TemplateItemData`) lists the wheels, tyres, licence plate background
  and the livery item as `SubItems`, and sets the car's properties as text in
  `PropertyModifications[].Modifications[]` (`PropertyName`, `PropertyValue`):
  `DefaultPaint` `(r, g, b)` (Crown Vic 0.6235 grey for 01, 0.6275 for 02; Charger 0.6275
  and 0.161; Corvette (0.039, 0.255, 0.357) and 0.0157), `Material`, `WindowTint` 0.9,
  `DefaultLicensePlateText` "PCPD"; then per wheel (`ItemLocation_Front`, `_Rear`)
  `RimSelection`, `PrimaryPaint`, `SecondaryPaint` and their materials.
- **On the body**: the paint (`CS_PBR_CarPaint_Max`) names `Ext_T_Livery_Diffuse` and
  `Ext_T_Livery_Material`, both `vehicles/commontextures/constants/default_black`
  (transparent black) unless the game sets a livery. The colour map is laid out on the
  third texture coordinates (`TEXCOORD2`, element 0x23; v from -0.98 to 0.71 on the
  Crown Vic, read with wrapping): the roof, the greenhouse and the door panels land on
  their islands. The windows name the same two maps; not drawn.
- **A cop's body**: its item (`items/<folder>/<car>_cop`) names only wheels and tyres;
  the blueprint's body slots (`MeshCustomizationComponentData`) list their meshes'
  `CustomizableMeshInfo`s, and where a slot lists several the cop's is first (the Crown
  Vic: `roof_setf` before `_setd`, `_sete`; `bumperf_setb` before `_seta`, `_setc`,
  `_setg`; `doorrl_setf` before `_seta`).
- **Handedness**: a car mesh's +x is its left (the Crown Vic's steering wheel is at
  +0.4 m), as everything in Heat's right-handed space has it (at bearing 0, looking along
  +z, +x is on the left), so the livery's lettering reads right.

### Car materials

Worked out on 2026-12-04 from the GT-R's 37 meshes, its item and the programs. A car's
materials name few parameters: the paint (`CS_PBR_CarPaint_Max`) and the windows only
`Ext_T_Livery_*` (`default_black`) and a damage mask, the chassis and the trim
(`CS_PBR_Opaque_Max`) none or that mask alone. The rest is their shader's, in the
cars' own shader database, `vehicles/globalvehiclesharedbundle/shaderdb` (not Palm
City's): the same layout ("Terrain layers"), 707 blocks, then 782 programs (count at
0xB4590) and 10228 permutations (count at 0xBD840). A shader's permutations have
several blocks (a depth-only one names nothing); the fullest names its constants with
their defaults and the textures it binds itself, by name hash. `Ext_` constants are set
by the game.

- **Paint**: `Ext_Carpaint_Diffuse` (default 0.5 grey), which the game sets from the
  car item's `DefaultPaint` (GT-R: 0.443, 0.086, 0.01); the program takes it as it is
  (linear, no gamma step), and only where the vertex's selector is 0.99 or more. The
  selector is the vertex colour's red (`COLOUR0`, 0x1E): on the GT-R's paint 1.0, or
  1/255 on 1,264 of its 3,890 vertices (the sills, window surround, front intake).
  Under 0.99 the program reads the trim swatches (`trimswatches_da`, 16 by 16 pixels,
  one a cell, format 0x14) at cell ⌊selector × `SwatchNum`⌋ (256: cell 1, `1e1e1e`, the
  black trim), the cells a √`SwatchNum` square laid out row by row, at the cell's
  centre; its row (cell ÷ 16) is then the paint type. Elsewhere the type is
  ⌊`IndexMulitplier` (16) × `Ext_Carpaint_Material`.x⌋, which the game sets from the
  car item's `Material` (`Ext_` default (0.7, 0.4, 0.3)): on 152 car items x is 0 (72),
  0.125 to 0.14 (14, row 2) or 0.19 (61, the GT-R, row 3), y always 0 and z 0 to 1.
  Worked out on 2026-12-08 from the deferred program (548 instructions, five outputs):
  the row picks the metal mask (o2.y): none on rows 0 and 17; on rows 4 and 15 the
  paint normal array's alpha; else 1. It also picks the smoothness (o0.z): 0.93 on row 1,
  0.65 on 4, 6 and 15, 0.45 on 17, 0.55 + 0.45 × that alpha on 7 and 14 (row 7 also
  takes the colour towards 0.013 as the alpha falls), else 0.6. From row 3 up the
  normal comes from `paintnormalarray` (format 0x12, 1024², 10 layers: red and green
  the normal, blue a reflectance factor, alpha the flakes' metal; 1 on all but layers
  0, 2, 7 and 8; layer 0's alpha averages 0.75) at layer row − 3 (at most 9), read at
  the pixel program's `TEXCOORD7`.zw × `TileMultiply` (0.02) × the layer's own tiling,
  from the program's immediate constant buffer: 45, (20, 2), 220, 220, 230, 110, 10,
  6, 20 and 50 for layers 0 to 9; under row 3 it is flat (red and green 0.5, blue
  and alpha 1). Its red and green are unpacked as the road's are (× 2 − 1, the third
  component 1 − xy) and turned by the frame. The cars' vertex program isn't in the
  database; `TEXCOORD7`.xy is the livery's coordinates (element 0x23), and zw is
  taken as the second texture coordinates (element 0x22): on the GT-R's paint a box
  map of about 0.064 m a unit (−10 to 11 across the car), so layer 0 repeats every
  7 cm and a texel is 0.07 mm, a flake's size; 0x24 (0.06 to 0.15, about 200 m a
  unit) fits an atlas instead. Layer 0's red and green run 65 to 190 (means 0.49 and
  0.52), its blue is 255 throughout. y × 16 picks how the
  colour moves with the view (a hue shift by n·v; y 0 leaves it as it is) and z × 16
  picks the wet coat. A clean, dry car's base colour (o1) is 0.6 × the paint (by
  way of HSV, as the trim); the reflectance (o2.z) is 0.5 × green² × clamp(n.y + 1,
  0.05, 1) × the array's blue (the vertex colour's green, the mesh normal's height);
  o2.x is 1 × that factor (the coat's smoothness, 1 dry); o2.w is 0.765 (195, the
  paint's lighting). A fifth output (o4, packed) holds a second normal (the geometric
  one, without the flakes) and 0.98 × the paint × clamp(green² × clamp(n.y + 1, 0.01,
  1) × blue, 0.2, 1), 8 bits a channel, square-rooted.
- **Format 0x14**: 8-bit red, green, blue and alpha, 4 bytes a pixel, uncompressed;
  taken as sRGB (the trim swatches, UI logos and HUD art, a car's drop shadow: colour
  maps), while 0x12, the same layout, holds data (SMAA's tables, LUTs, the paint's
  normal array), read as unorm; an array of it draws as its first layer.
- **Trim** (`CS_PBR_Opaque_Max`, `M_Opaque_ChromeSmooth_Max` and the like): the
  shader's `swatches_d` (16 by 16 cells, 64 px each: greys, chrome, colours), read at
  `(v4.w, v5.w)`, the second texture coordinates (`TEXCOORD1`; the program's detail
  and rain read `(v2.w, v3.w)` times their tiling, `TEXCOORD0`). Its `swatches_m`
  (BC1, unorm, 16 by 16 cells of 16 px), read at the same coordinates, holds each
  swatch's metalness in red (255 on row 1's chromes and silvers, 0 on row 0's
  plastics) and smoothness in green (0xD9 on the glossy black). Worked out on
  2026-12-08 from the shader's deferred program (358 instructions, four outputs:
  red goes out as the metal mask, green, raised towards 1 by the rain, with the
  normal) and its forward one (853, where 1 − green is the roughness, squared). Both
  take 0.6 × the swatch's colour as the base colour (by way of HSV: hue and
  saturation kept, value × 0.6), darkened by the wear map and scratches, which are 0
  on a clean car; dirt, dust and rain blend over it by `Ext_DirtColor_Amt` and
  `Ext_DustColor_Amt`, which the game sets.
- **Chassis**: the shader's `shared_car_chassis_d` (`UsePaintColor` 0).
- **Windows** (`cs_pbr_glass_max`, worked out on 2026-12-08 from its fullest pixel
  program, 2,258 instructions): two outputs, blended as `o0 + behind × o1` (o0's and
  o1's alpha are 1). o1, what is let through, is one grey: (1 − opacity) ×
  `TEXCOORD0.y` × `Ext_WindowTint.x`. `TEXCOORD0` carries the vertex colour, as the
  paint's selector does, and the GT-R's windows' green is 1 but on a band at their
  edge (32 of the windscreen's 1,827 vertices), where it is 0. The opacity is
  the most of the dust, dirt, livery and damage layers' cover (all 0 on clean glass)
  raised by Schlick's term with no base reflectance: cover + (1 − cover) ×
  (1 − n·v)⁵. o0 is the light the glass gives back (its layers lit, times the opacity,
  plus its reflections), then fogged. `Ext_WindowTint` defaults to 1 (clear); the game
  sets it from the car item's `WindowTint` (0.9 on 144 items; 0 on traffic cars, bikes
  and test items), or the vehicle's `RaceVehicleCustomizationComponentData`
  `DefaultWindowTint` (0.6 on 167 cars).
- **Light glass** (`Roboto/CS_LGlass`, `CS_PBR_LightGlass_*`): the program chooses
  `C_ClearGlass`, `C_RedGlass`, `C_OrangeGlass` or `C_MiscGlass` by a per-vertex
  index; the material's name says which (`M_LGlass_InnerRed_Max`,
  `M_LightGlass_Orange_SetB_Low`), and a red one sets its own `C_RedGlass`. The
  vertex colour's alpha comes in fifths (0.2 to 0.8) and differs left and right: the
  light's function, not its glass.
- **Cop lights** (`vehicles/shaders/cs_pbr_coplight_max`; the Crown Vic's light bar
  `roof_setf`, push bar and rear doors, the Charger's roof and bumper): the material
  names nothing; the shader's constants are `Color1`, `Color2` (blue, 0.012, 0.032,
  0.687), `Color3`, `Color4` (red, 0.791, 0.014, 0.013), `EmissiveStrenght` 20000,
  `EXT_CopLights` (default 0, 1, 0, 0) and `EXT_Supercop` 0, set by the game, and it binds
  `shared_car_copprops_lights_d`, `_e` (BC4), `_m` and `_n`. Its program (read for
  behaviour) multiplies the vertex colour by `EXT_CopLights` channel by channel and
  sums `Color3` × r, `Color4` × g, `Color1` × b and `Color2` × a (each moved towards
  (0, 0.013, 1) by `EXT_Supercop`), glowing at `EmissiveStrenght` times the `_e` map.
  The vertex colours say which bulb is which: on the Crown Vic's bar (1, 1, 0, 0) on
  the mesh's +x half, the car's left, red, and (0, 0, 1, 1) on its right, blue. The bar's
  glass (`M_LightGlass_Red_Max`, `_Low`) sets `HeadLightColor` blue (0.007, 0.003,
  0.787) and its vertex alpha is 0.4 on the red side, 0.2 on the blue; the light glass
  shader's `GlassOpacitySmooth` is 0.1. The meshes' unnamed sections (positions alone)
  share the bulbs' material.
- **One colour**: calipers `Ext_Caliper_Diffuse` (the material's, 0.314, 0.089,
  0.006), grilles `DiffuseColor` or `Diffuse`, rims `Ext_Rim_Main_Diffuse` (0.527),
  windows `Ext_WindowTint` (1, so clear) over what is behind them.
- **Tyres** (`cs_pbr_tire_max`, worked out on 2026-12-08 from its deferred program,
  163 instructions, four outputs): no colour map. It binds `A_normal` (t1,
  `shared_tire_01_regular_n`), `Ext_T_Tyrebomb_Material` (t2, `default_black`),
  `A_Smoothness` (t3, `shared_tire_01_m`), `A_normalBlur` (t4) and `dustmask_detail`
  (t5), which a tyre mesh's `MeshShaderOverrideAssetData`
  (`vehicles/sharedcustomizedparts/tires/meshshader/…`) replaces with its own
  (`shared_tire_race02_m`, ...). All are read at the second texture coordinates
  (`TEXCOORD1`); the coordinate's whole part picks `Ext_TireBlur`'s x or y (both 0),
  how much the blurred normal and the blur's smoothness (0.78) take over at speed.
  The base colour is the literal (0.0103, 0.0103, 0.0110), moved towards
  `Ext_Tyrebomb_Diffuse` (0.68 grey) by the tyrebomb map's red (lettering; 0 by
  default), then dirt and dust as on the trim (0 on a clean car), then 0.6 × it (by
  way of HSV, as the trim). The metal mask goes out 0; the smoothness is the `_m`
  map's green; the reflectance (0.5 is 4%) is half its red, times the vertex
  colour's green and 1 − ((`TEXCOORD0`.y + 1) / 2)⁸. `shared_tire_01_m` (BC1, unorm,
  1024²) is red 0.96 nearly all over, green 0.55 on the sidewall and 0.37 on the
  tread.
- **Own textures**: `T_Diffuse` (badges, engine, interior, light buckets, brake discs,
  rim badges), `Ext_T_LicensePlate_Diffuse`.

## Cinematic dialogue

A real-time cinematic's lines are a `LocalizedWaveAsset` under
`audio/cinematics/audioassets/` (70 of them, two per scene: `_dx_m` and `_dx_f` for the
male and female driver), with every language in one asset. Its `Chunks` array has 8
`SoundDataChunk` records (a chunk id and its size), one per language, **sorted by chunk
id**: the array's order says nothing about the language, and the English one is at every
position from 0 to 7 across the 70. Its `Policy` is
`CortexShared/Audio/System/AudioSystem_NFS20`, whose `Languages` list the 8 (English,
French, Italian, German, Spanish, Japanese, Russian, Polish, in that order) and the
settings mapping each from English.

Which chunk is which language is in the tables: `Win32/loc/<language>` lists its own
language's chunk of each asset, as well as `Win32/chunks0` listing all 8. The owner's
install has only `Win32/loc/en`, which lists exactly one chunk of each of the 70.

Each chunk is EA's SPS stream: a header block `0x48`, 12 bytes (codec EALayer3, 6
channels, 48,000 Hz, the sample count), then the audio. All 8 chunks of an asset have the
same sample count. Decoding four assets' 32 chunks and naming the language spoken
(speech recognition, outside the repo) found 8 different languages in each asset, the
English one always the chunk `loc/en` lists.

## Engine sound

A car's engine sound is a sound patch, `audio/vehicles/cars/<car>/<car>_engineexhaust`
(`<car>` the vehicle's name without `car_`: `nissan_gtr_2017`), whose imports name its
recordings: Octane assets under `octanedata/` and wave assets under `renders/` (idle,
ignition, shutdown), with the shared graph (`audio/vehicles/shared/nfs20_engineexhaust`)
and parameters known by name hash (the mix, below). Each recording is one chunk, named by its
asset's `Chunks[0].ChunkId` in the GUID byte order the tables use for chunk ids.

The GT-R's layers are tone and noise from the engine (`eng`), the exhaust (`exh`) and the
intake (`int`), recorded accelerating (`accel`: all six) and off the throttle (`decel`:
`eng` and `exh`, no `int`). An `OctaneAsset` gives `MinRpm`, `MaxRpm`, `SampleRate`,
`LengthS`, `IsNoise`, version 2.1.

### The mix

Worked out 2026-12-06 from the graph's own data (Heat isn't run); `frostbite::engine_patch`
reads it. The shared graph is a `SoundPatchAsset` whose nodes pass values through numbered
slots: each `AudioGraphNodePort` has a `ValueIndex` (0 when not connected, its
`UnconnectedValue` then used), the node writing a slot (`Out`, `Result`, `Z`, `Value`) feeds
every port reading it. `AudioGraphParameter`s (`NameHash`, `DefaultValue`, `ValueIndex`)
bring the game's inputs and the tuning in, reached through `ReceiveEntry.Source`. The hash
is the ebx name hash; the names found: `IN_RPM_Normalised`, `IN_EngineLoad`, `IN_Throttle`,
`IN_Clutch`, `GAIN_ENG_Trim`, `GAIN_EXH_Trim`, `GAIN_INT_Trim`, `GAIN_ENG_Noise_Trim`,
`GAIN_EXH_Noise_Trim`, `GAIN_INT_Noise_Trim`, the asset slots `Accel_ENG_Tone` ...
`Decel_EXH_Tone`, `Idle_ENG`, `Idle_EXH`, `Ignition`, `Shutdown_ENG`/`_EXH`.

A car's `_engineexhaust` is a `SoundPatchConfigurationAsset` (`Sound` the graph): its
`ParameterConfigs` (`AudioGraphValueParameterConfigData`: `NameHash`, `Value`; the asset
ones name recordings) and `NodeConfigs` (`RaceCurveNodeConfigData`: `Node`, the graph's
node, and its `CurvePoints`) list its own entries first, then those of its ancestors it
keeps, imported (the GT-R: `nfs20_engineexhaust_car_v6`, then `nfs20_engineexhaust_base`);
the first entry for a hash or node wins. A curve config replaces the points only.

A `RaceCurveNodeData` maps `In` from `InMin..InMax` onto 0..1 (held at the ends), through
its `CurvePoints` (`X`, `Y` on 0..1, `TanInX/Y`, `TanOutX/Y`), onto `OutMin..OutMax`.
nfsh reads each segment as a cubic Bézier whose handles reach a third of the tangent
times the segment's width (flat tangents, `(0.5, 0)`, ease in and out); a reading, not
confirmed.

The rpm: `IN_RPM_Normalised` is 0 at the patch's idle and 1 at its top (two unnamed
parameters, the GT-R's 1,100 and 6,400 rpm; the Octane players' rpm is rebuilt from it).
The load: `IN_EngineLoad` (-1 to 1) plus half the car's speed over 60 m/s (held at 1)
to the fourth power, clamped, then slewed (`ParameterFilterLinearNode`: up 15, down 50 a second in the
base). The speed is a `PhysicsNodeData`'s `Velocity`, the port the wind patch turns
into mph with a ×2.23694 node, so m/s; this graph has no such node. Each Octane player's `Gain` is a product of, for its layer:

| layer | decibels | by normalised rpm (dB) | by load |
|-------|----------|------------------------|---------|
| accel eng tone | ENG trim | engine curve (-12..0) | accel engine curve |
| accel eng noise | ENG + ENG noise trims | engine curve | accel engine curve |
| accel exh tone | EXH trim | exhaust ramp | accel exhaust curve |
| accel exh noise | EXH + EXH noise trims, a tier curve | noise curve (-20..0), ramp | accel exhaust noise curve |
| accel int tone/noise | INT (+ INT noise) trims | | intake curve of min(throttle, load), 10 Hz low-pass |
| decel eng tone/noise | ENG (+ noise) trims | decel engine curve (-60..6), engine curve | decel engine curve (0..1.5) |
| decel exh tone | EXH trim | decel exhaust curve (-60..6), ramp | decel exhaust curve |
| decel exh noise | EXH + noise trims, a tier curve | decel exhaust, noise curve (-20..0), ramp | decel exhaust curve |

and, for all, a fade in by normalised rpm over 0 to an unnamed parameter (0.1). The
exhaust ramp rises linearly from a floor at idle (a curve of the tier parameter, hash
3429804177, -10..0 dB; the GT-R's -5) to 0 dB at the top. The idle renders' gain is the
ENG or EXH trim and the engine curve or exhaust ramp, faded out by normalised rpm over 0 to
another parameter (the GT-R's 0.2); their pitch rises from 1 at idle by a parameter (the
GT-R's 0.1) at twice the idle rpm. Not read: the mixer sends and master gains common to
every layer, the trigger envelopes, an exhaust side-chain, the intake's random jitter;
the noise tiers and the one-shots are below.

### The noise tiers

Worked out 2026-12-08 the same way; `frostbite::engine_patch::NoiseTiers` reads it. The
exhaust noise isn't one recording but three, by asset parameter (hashes, own, sport,
race): accelerating 2909712889, 2909577299, 3602183084; decelerating 3326570426,
3326434896, 4265641807. The GT-R configures its own `accel/decel_exh_noise` and, from
`audio/vehicles/cars/customized_noise_ramps/`, the sport `6b_sport_accel_exh_rx_noise_…`
and `6b_sport_decel_exh_noise_…` (a Porsche 911 Carrera RSR's) and the race
`6b_race_accel_exh_noise_…` (a 991 GT3 RS's) and `8v_race_decel_exh_noise_tvr_cerbera`.

A `MultiCrossfaderNodeData` (`de7e…`) weighs them by a control, the tier parameter (hash
3429804177) plus a fifth of `IN_ExhaustCustomTimbre` (the player's exhaust timbre, 0 to
1), both 0 unless set; neither is set by the GT-R or its ancestors, so a stock car's
control is 0. Its three groups
(`FadeBegin`, `FadeEnd`, `FadeAmplitude` 1, linear): 0 to 0.5, 0.5 to 1, 1 to 2. A
`SortIndexByValue` ranks the three weights; the first two ranks, each latched by a
`SimilarOrder` so a voice keeps its tier while the order holds, index two pairs of
`AssetSwitcher`s (accelerating and decelerating), feeding four Octane players
(`PlayMode_Noise`); a `ValueSelector` by the same index picks that tier's weight, which
multiplies the player's gain (the noise layer's in the table above). So two tiers play
at once, the two loudest, each at its weight. nfsh reads a group as full at its begin,
crossfading linearly with the next to its end and with the one before from that one's
begin; the first holds below its begin and the last above it (a reading). The ramps are
Octane 2.0 (`Gnsu20`, flags 0) in the same layout as 2.1.

### The exhaust customisation

Worked out 2026-12-09 the same way; `frostbite::engine_patch::exhaust_stock` reads the
defaults. Heat's exhaust sound customisation is four `TweakableVarAsset`s,
`audio/system/tweakables/exhaustcustom_overrun`, `_timbre`, `_tone`, `_resonance`
(`VarType` float, `DefaultValue` "0"), beside a `MixerAsset`
`audio/mixers/mixer_menu_exhaustcustomization`. The shared graph takes them as
`AudioGraphParameter`s by name: `IN_ExhaustCustomOverrun` (791384943),
`IN_ExhaustCustomTimbre` (3658619981), `IN_ExhaustCustomTone` (34905144) and
`IN_ExhaustCustomResonance` (3620735556), each read as 0..1:

| input | first nodes | drives |
|-------|-------------|--------|
| overrun | scale-clamps | the one-shots' chances, level and gain (below) |
| timbre | divided by 5; scale-clamps 0..1 onto 1..1.5, -1..1 | the noise tiers' control (above), two high shelves' amplitude, a gain |
| tone | squared, onto the car's range; a range mapper | two cascading EQs' band frequencies and amplitudes, a low shelf, a gain |
| resonance | to the 0.3, scale-clamps | a low-pass's cutoff (500..2,000 Hz), a delay's time, a feedback send, a low shelf's amplitude |

Worked out 2026-12-09 (`ExhaustFilters`; nfsh's `exhaust_fx.rs` renders it). The graph's
audio runs on voices, each a chain of plugins (`SoundGraphVoiceInfo`, the plugins'
four-letter ids) ending in sends to other voices (`SoundGraphPluginConnection`, by the
send's `ConnectionIndex` less one); a node's `Plugin` names its voice and place. The
exhaust's tone recordings and idle renders play into one voice (gain, timbre shelf,
four cascading EQs, an EQ with gain, a gain), its four noise players into another
(the timbre's high shelf, a gain); both send to the resonance's voice (a gain, the
feedback's return), which sends on to the exhaust's output and to the comb's voice
(delay, Butterworth low-pass, low shelf, feedback send back to the return). The engine
and intake play into other voices.

- **Tone** (0..1): the fundamental runs from the car's `976690240` to its `976690014`
  by the tone squared (the graph's 0 and 0; the GT-R's 115 and 500 Hz). A range mapper
  gives the level, `2501088924` (1), once the tone reaches 0.05, else 0. Six peaks
  (cascading EQ mode 1, Q 6) at the fundamental times 1, 3, 5, 7, 9 and 11 boost by the
  level times their own plus 3 dB (`1284446602`, `…601`, `…600`, `…607`, `…606`,
  `…605`: the graph's 6, 15, 15, 15, 9, 9; the GT-R's 6, 13, 12, 15, 12, 12). The same
  EQs' mode 4 at twice the fundamental and mode 5 at 11 times (Q 1) take the six
  boosts' sum, times the level, as a cut; a gain after adds it back.
- **Resonance** (0..1), to the 0.3 (r): the comb's delay is 1 / (100..400 Hz by r), its
  low-pass 500..2,000 Hz, its low shelf at twice the tone's fundamental 1..0.5, its
  feedback 0..0.707 by r times `137992889` dB (0). The resonance's voice's gain is
  -0.3 × dB(1 + the feedback's 0..0.707) once the resonance is above 0.
- **Timbre** (0..1), besides the noise tiers' control: the noise's high shelf at 1 kHz,
  1..1.5; the noise's gain, the timbre times `3693687398` dB (the GT-R's 8) times a
  mixer's value (read as 1); the resonance's voice down a fifth of that, held 0..20 dB.
  Its shelf on the tone's voice is 1 for any timbre from 0.

nfsh plays all of it but the tone's two shelves and the gain after them (DECISIONS
"The exhaust's tone and resonance"); the voices' other EQs and gains, which the
customisation doesn't reach, aren't rendered.

### The one-shots

Worked out 2026-12-06 the same way; `frostbite::engine_shots` reads it. More names
found by hash: the events `Start_Ignition`, `Start_Engine`, `Stop` and
`IN_RevLimiterThrottleCut` (one per cut of the limiter), the inputs
`IN_RevLimiterActive`, `IN_ExhaustCustomOverrun` (the player's exhaust customisation,
0 stock), `IN_UpgradeLevelOverrun` and `IN_IsCop`, the trims `TRIM_Burble`,
`TRIM_Backfire_RevLimiter`, `TRIM_BackfireUpshift`, `BackfireUpshiftProbability`, the
assets `BackfireUpshift`, and the graph's own output events `OUT_Pop`, `OUT_Backfire`,
`OUT_Backfire_Upshift` (for the exhaust's flames, not read).

A sampler plays `Ignition` on `Start_Ignition` at `GAIN_Ignition` dB, the limiter's
click (asset hash 3843076979) on each cut at an unnamed trim (hash 71462701; the
base's -20), and `Shutdown_ENG` on `Stop` (the ENG trim and engine curve);
`Shutdown_EXH` has its own. `Start_Engine` starts the idle (an envelope, 75 ms in).

Two more samplers, taken in turn (a trigger restarts the one it lands on), play the
pops and backfires: one asset switcher of six cases, its index set by whichever event
passed last. Each event is a probability gate: its chance is a product of curves,
times a scale-clamp of `IN_ExhaustCustomOverrun` (the base's -1..1 onto 0.25..2; the
GT-R configures 0..1 onto 0..1.75, so a stock GT-R never pops). The overrun level is
`IN_UpgradeLevelOverrun` plus the customisation times a parameter (hash 2149282104, 0);
it picks each wave switcher's recording (three bands, at 0.35 and 0.65) and a trim per
band (hashes 3057890367, 2412056086, 3441838312; the GT-R's -5, -5, -2). Every one also
gains 0..3 dB with the customisation (and a ducking left out).

| case | event | chance | recording | decibels |
|------|-------|--------|-----------|----------|
| 0 limiter pop | each cut, while `IN_RevLimiterActive` | curve by level | pop switcher `c809…` | `TRIM_Backfire_RevLimiter` |
| 1 backfire | overrun, each update | curve by rpm (from 0.3) × by level | backfire switcher `8356…` | 0 |
| 2 bite | overrun starting above half the rpm | a parameter (hash 3354087226, 0) | asset hash 554859752 (silence) | |
| 3 falling pop | overrun, each update | rpm falling × curve by rpm × by level | pop switcher `6ec4…` | curve by rpm (-20..0) |
| 4 upshift | the clutch re-engaging (its change ≤ -0.5) at throttle ≥ 0.5 and rpm ≥ 0.8 | `BackfireUpshiftProbability` (0) | `BackfireUpshift` (silence) | `TRIM_BackfireUpshift` |
| 5 burble | overrun, each update | curve by rpm (from 0.1) × by level | pop switcher `6ec4…` | `TRIM_Burble` |

Overrun is an event spammer, firing each update while the engine runs, the load is
under -0.1 and the limiter's flag, through a filter (up 10, down 1 a second) and a
two-way selector, reads off. Rpm falling: the change of the normalised rpm each update,
low-passed at 2 Hz, between -1 and -0.001. A bite (case 2) passing disables the
backfires until overrun starts again. The GT-R's pops and backfires are other cars'
(`audio/cars/carboltons/overrun/...`: the Subaru WRX's in band 0), wave assets of up
to 19 variations played at random, never the same twice running.

### EA-XAS

The codec of both: 4.75 bits a sample, in groups of 19 bytes for 32 samples. A group is a
little-endian header word, then 15 bytes of nibbles. The word's low 16 bits, their low
nibble cleared, are the first sample, and that nibble picks the predictor; its high 16
bits, likewise, are the second sample, and their low nibble is the shift. Each of the 30
nibbles (high nibble first) is a signed 4-bit value placed at the top of a 32-bit word and
shifted right by 8 plus the shift; the sample is that plus the prediction, plus 128,
shifted right by 8 and clamped to 16 bits. The predictions, in 256ths of the previous
sample and the one before: (0, 0), (240, 0), (460, -208), (392, -220).

### Octane assets

A recording of the engine sweeping from `MinRpm` to `MaxRpm` (up for `accel`, down for
`decel`), cut into grains of exactly one engine cycle (two turns): a grain of `n` samples
at rate `r` is at `120 r / n` rpm (the GT-R's first exhaust grain, 2085 samples at
24,000 Hz, is 1381 rpm; the sound repeats at that length). Little-endian:

| field | |
|-------|--|
| magic | `Octn21` (`Gnsu20` in the 2.0 noise ramps, flags 0) |
| flags | u16: `0x8000` on noise layers |
| rpm | f32 min, f32 max (`MinRpm`, `MaxRpm`) |
| marks | u32 count (50) |
| grains | u32 count (the GT-R's exhaust tone: 395 accel, 369 decel) |
| samples | u32 count |
| rate | u32 (24,000 for tones, 48,000 for noise) |
| unknown | u32: 0 in `accel` assets, a position near the end in `decel` ones |
| marks | u32 each: where the sweep reaches `min + (k + 1) (max - min) / count` |
| boundaries | u32 each, grains + 1: from 0 up to the sample count |
| samples | EA-XAS groups, one channel, to the end |

### SPS streams

A wave asset's chunk (`NewWaveAsset`, the idle renders; also the cinematic dialogue's) is
a run of blocks, each a kind byte and a 24-bit big-endian size that counts its own 4-byte
header. A header block (`0x48`) holds two big-endian words: bits 24 to 27 of the first
are the codec (4: EA-XAS in frames; the cinematic dialogue uses EALayer3), 18 to 23 the channels less one,
0 to 17 the rate; bits 0 to 28 of the second are the sample count (bit 29 a loop, whose
start follows). Data blocks (`0x44`) hold a big-endian sample count and that many
samples' frames of 128 samples: one channel's frame is 76 bytes, the four groups' header
words first, then 15 rows of four bytes, byte `g` of each row group `g`'s. An end block
(`0x45`) closes the stream. The GT-R's idle exhaust is 390,237 samples at 48,000 Hz,
mono, in 41 data blocks.

Codec 2 is 16-bit big-endian PCM: a data block's count, then that many samples' frames,
each frame's channels interleaved (the wind loop `veh_aero_intense` has four: 502,740
frames at 48,000 Hz, 9,728 to a block; nfsh averages them to one). A wave
asset with several `Chunks` holds variations, each its own stream (the blow thump
`audio/collisions/lfe/impact_lfe` has nine, PCM at 48,000 Hz). A seekable wave's chunk
(the tyre loops) starts with a prefix whose first byte is `0x01`, its format word again
and a seek point, 44 or 48 bytes; the stream follows at the first header block. With
more seek points it runs longer: 300 bytes for `scrapes_car_on_car_wb`, 752 for
`impact_scrape_vehiclemetaltometal`.

### Tyres and blows

A car's tyre loops are shared, per surface, under `audio/cars/tires/1_hashtag/<surface>/`:
on dry asphalt `wheel_asphalt_dry_lat1` to `lat3` (sliding sideways), `_peel` (spinning
up), `_lock` (locked), `_grip` and `_roll_slow`/`_fast`, all EA-XAS mono at 48,000 Hz
behind the seek prefix. The collision sounds under `audio/collisions/` (the metal blows
`impacts_car/imp_car`, 79 variations; the guardrail's
`props/propimpact_metal_solid_barrier_low_speed` and `_high_speed`; the scrapes) are
nearly all codec 6, EA's layer 3 (below); `lfe/impact_lfe` is the one in PCM. All 92
wall and car impacts are MPEG-1 mono at 48,000 Hz, from half a second to two and a
half. The scrapes are `scrapes/impact_scrape_vehiclemetalto{metal,concrete,wood,vehiclemetal}`
(one each; to metal 21,360 samples) and `scrapes_car_on_car_wb` (six).

The wind past a car is `audio/cars/carboltons/aerodynamics/AerodynamicsPatch`, a sound
graph looping `veh_aero_intense` (and `veh_aero_jumping` in the air). Its
`PhysicsNodeData` velocity, the larger of it and a received value, is turned into mph
(×2.23694); a `ScaleClamp` maps 10 to 150 mph to 0 to 1, squared by a `Power` node, for
the loop's amplitude (with a dB value sent from elsewhere and an LFO whose amplitude and
rate, 0 to 20 Hz, rise from 0 to 120 mph); another maps 10 to 200 mph to a pitch of 0.9
to 1.1, shaken by the same LFO. Its grain size falls from 0.5 s to 0.1 s by 100 mph.

### EA layer 3

Worked out 2026-12-04 on the collision sounds; `frostbite::ealayer3` reads it. A codec 6
stream's data blocks hold, after their sample count, EA frames back to back (none
crosses a block), each **one MPEG layer III granule** (576 samples a channel); a block's
count is its granules' samples. Read most significant bit first, a frame is:

- a 16-bit word: a flag for an extended frame, a stereo flag, 2 reserved bits, and the
  frame's size in bytes (12 bits, this word included);
- if extended, 32 more bits: an offset mode (2), offset samples (10), a count of PCM
  samples (10) and the size of the granule part below in bytes (10);
- the granule part: the MPEG header's version (2: 3 MPEG-1, 2 MPEG-2, 0 MPEG-2.5),
  rate index (2), channel mode (2, 3 mono) and mode extension (2); the granule's index
  (1 bit, 0 or 1; MPEG-1 frames pair them); for a second MPEG-1 granule each channel's
  `scfsi` (4 bits); then per channel the standard granule side information,
  `part2_3_length` (12 bits) and the rest (47 bits MPEG-1, 51 MPEG-2); then each
  channel's main data, `part2_3_length` bits each, back to back, padded to a byte;
- the PCM samples, big-endian 16-bit, channels interleaved.

So a granule is self-contained: no bit reservoir. Put back into a standard frame (the
header, `main_data_begin`, the side information of both granules, their main data) it
decodes as plain MPEG audio; nfsh rebuilds every frame at the top bitrate and lays the
main data out as one stream, each frame's as early as `main_data_begin` reaches (up to 511
bytes back, over as many frames as that spans). Some granules are coded above 320 kbit/s
(a tree trunk's crash: 960 bytes of main data in a 924-byte slot at 48 kHz); they fit
because the ones before were smaller (2026-12-12).

Every one of Heat's impacts starts with two extended frames of 576 PCM samples each,
offset mode 0: **the PCM stands in for those granules' decoded output** (the decoder's
first frame, its warm-up), and the third granule's decoded output follows on with no
seam (checked: the jump at sample 1,152 is no larger than at the samples around it).
The decoded samples run to a whole granule; the stream header's count cuts them.
Offset modes other than 0 aren't met and are refused.

More channels than two (the sirens' four, 2026-12-06) are **streams of one or two
channels whose frames take turns**: the first frames' channels add up to the header's
(the sirens: two stereo frames), and from then on frame `k` belongs to stream `k mod n`.
Each stream decodes on its own as above. nfsh averages the channels to one, leaving out
any silent throughout (the sirens' fourth is: a plain average would lose half the
level).

### Music

Worked out 2026-12-27 from the ebx (Heat isn't run); `frostbite::music` reads it. The
recordings are the `NewWaveAsset`s under `audio/music/` (one chunk each, EA layer 3 at
48,000 Hz), the `music` install tier. What plays them is in ebx, which stays when the tier is cut.

**A `MusicAsset`** answers events. Each `MusicSelector` has an `Event` (named in an interface
partition, `audio/music/roboto/interfaces/`) and a `MusicSelectorTarget`: the playable to go
to, and a transition's fade. A playable is a `MusicPhraseData` (child `Playables`, a
`SelectionType`) or a `MusicSegmentData` (a `Wave`, and `MusicMetadata`: the artist's and
title's text ids). Both have `Gain` in decibels, which add down the tree (taken from the
names and values, not observed), `PlayCount` (0 is for ever) and `NextPlayable`.
`HandleSkipEvents` marks the phrases whose song the player can skip.

**Which asset plays:** `music_control`'s `MusicModeratorEntityData` gives each mode a
priority: pursuit 7, mission 6, credits 5, race 4, garage 3, dealership 2, free drive 1. The
highest active one is taken to win.

| State | Asset (`audio/music/`) | Event | Songs |
|---|---|---|---|
| Garage | `roboto/roboto_licensedmusic_garage` | `Garage_Play` | 12, shuffled, for ever |
| Free drive | `roboto/roboto_music_freedrive` | `PlayDowntownMorning`, `PlayDowntownNight` | 10 by day, 15 by night, shuffled, for ever |
| Race | `roboto/roboto_licensedmusic_raceday`, `…night` | `Race_PlayIntro`, then `Race_Play` | one intro of 10 by day, 11 by night; then as many songs, shuffled, for ever |
| Pursuit | `pursuit/roboto_music_pursuit_day`, `…night` | `Pursuit_<level>`, `Pursuit_Escaped_<level>` | one loop chased, one recording searched, -4 dB |

- **The menus:** the front end's own playlist (`roboto_music_loadingscreen`,
  `FrontEndPlaylist`) is seven one-second silences; before it, loading plays
  `roboto_bootflow_leadin_underground`, then its loop, at -6 dB. nfsh's menus take the
  garage's songs.
- **Shuffle** (`SelectionGroupShuffle`): every weight is 0 and no `SelectionParameter` is
  set, so nothing prefers one song. How soon one may repeat is in the executable, unread.
- **A race's intro** is one song cut in six: four panes, the countdown, and the race's part
  from GO. `NextPlayable` is the race's playlist, and `EquivalentPlayableForSelection` the
  whole song there, so that it doesn't play again next. Three of those links point at the
  intro itself; the title finds the song on all 21.
- **A pursuit's level isn't its heat:** `music_pursuitprefab` rolls it with a
  `RandomIntEntityData` of 3 (`HeatLow`, `HeatMedium`, `HeatHigh`) when its music starts, and
  keeps it while the cops search. The `Pursuit_Escaped_*` events are sent as the search
  begins (`music_searchactive`); the music stops 7 s after the search ends. Wrecks, rhinos,
  reinforcements and a bust have one-shot overlays, not read.
- **A pursuit's recordings are 7.1**, eight channels in four stereo streams; every other
  song is stereo. Their order is taken from how loud each is (RMS over
  `nfs20_pursuit_day_active_low`: 3681, 772, 3262, 488, 482, 2194, 2157, 408): front left,
  centre, front right, side left, side right, back left, back right, bass. The escape's have
  the front pair only. `audio::Song` folds them to stereo, the centre, sides and backs 3 dB
  down and the bass left out.
- **An intro's lengths:** the panes 1.2 to 4.2 s each, the countdown 4.2 to 6.9 s, where
  Heat counts down 4.5 s: a longer one is cut off at GO.
- **Back to a free drive**, its songs wait 15 s (`music_freedriveprefab`'s delay).
- **As nfsh plays them** (`crates/nfsh/src/music.rs`; decided, not read): no song again until
  its whole list has played; an intro starts at its countdown, the panes before it left out;
  a song cut off fades over 0.25 s under the next; a change of day and night waits for the
  next song; and the 15 s wait isn't kept on the first drive after starting.

### The siren

Worked out 2026-12-06 from the patch's own data (Heat isn't run); `frostbite::siren`
reads it. A cop's siren is the `SoundEntityData` of the prefab
`audio/cars/carboltons/siren/sirenaudio_player`, whose sound is the configuration
`siren_z3_config` over the graph `sirenpatch_nfs18_legacy`; the prefab's inputs pass
the events `Start`, `Stop` and a third (hash 4217097839) to it, and a
`VehicleAudioDistancingEntityData` its distance filters. Read through the graph's
`ValueIndex` slots as for the engine:

- **Modes.** Four wave switchers by mode, the configuration naming each one's waves
  under `models/`: the loop (node `42137d11…`: wail, yelp, wail, hyperlo2), a second
  loop (`4cce35a2…`: hyperyelp2, hyperyelp, airhorn2, yelp), and their wind-downs
  (`f5b2bd5f…`, `f6f5c153…`, under `models/sirendeaths/`). All switch on one index:
  `Start` draws a number from 0 to 100 and the index is it modulo a parameter (hash
  865170739, 4), so a cop picks one of the four at random; an event (hash 4108530289)
  steps it on by a random 0.33 to 2. Each is a wave asset, four channels of EA layer 3
  at 48,000 Hz (the wail 4.68 s, the yelp 0.61 s).
- **Playing.** `Start` triggers a looping sampler on the first switcher's wave; `Stop`
  releases it (`InstantRelease`). The third event triggers a one-shot sampler on the
  wind-down. The second loop and its own sampler fade in by an ADSR from an event not
  traced, and out as the first fades back.
- **Level.** Both loops' amplitude is a decibel sum: a scale-clamp of the listener's
  `AdaptedRelativeSpeed` low-passed at 1 Hz, 3 to 20 m/s onto -3 to 0 dB, plus a
  ducking by a mixer send (left out). The graph's `Loudness` is 82, the engine graph's
  88.
- **Distance.** The output (`ConeOutputNodeData` "Siren Dry", `MinDistance` 1) takes
  its `AttenuationCurve` from `audio/system/attenuationcurves`: a `FloatCurve` of
  points (`X` metres, `Y` decibels) with tangent offsets, 0 dB at 0 easing to -9.78 dB
  at 95 m, held to its `MaxX` 300. Its minimum distance is overridden by an event
  switcher (3 by default, 50 after the wind-down's event), not read. The distancing
  entity low-passes by distance: `DistanceLowPassCutoffNear` 24,000 Hz from
  `DistanceLowPassMinDistance` 7 m, down to between `...FarMin` 800 and `...FarMax`
  1,200 Hz at `DspMaxDistance` 180 m; the configuration's `DopplerFactor` is 1.

nfsh reads a `FloatCurve` segment as a cubic Bézier from one point through the
handles at its out tangent and the next point's in tangent, x kept rising.

### The helicopter

Worked out 2026-12-08 from the patch's own data (Heat isn't run); `frostbite::heli_sound`
reads it. The police helicopter's sound is the configuration
`audio/gameplay/helicopter/nfs20_helicopter_config` over the graph `nfs20_helicopter_patch`
(`Loudness` 82; the configuration's 78 is not marked configured), read through the
graph's `ValueIndex` slots as for the engine. Its start event (hash 230748069) triggers
eight looping samplers, each on an asset parameter the configuration names under
`newwav/`; its stop event (2089401213) releases them. With `d` the distance scaled from
a parameter's 30 m (hash 1243328099) to another's 1,000 m (1026337149) onto 0..1, `f`
the `OrientationNodeData`'s `TowardsListenerAngle` over 180° (0 facing the listener; a
min-max holds it at 0 or more), `n` the distance 10..80 m onto 0..0.3, front `A = lerp(1, n, f)`
and back `B = lerp(n, 1, f)`, each sampler's amplitude is:

| recording | trims (dB, configured) | by distance | facing | pulse | pitch |
|-----------|------------------------|-------------|--------|-------|-------|
| tweet_st | 0 + -100 | (1-d)^6 | A onto 0.7..1 | LFO 2.5 Hz 0..1 | 1 |
| tail_rotor | 0 | | B | | 1 |
| turbine_high | -6 + -10 | curve of d over 0..0.2 | A onto 1..0.5 | | speed 0..50 m/s onto 0.8..1 |
| engine_close_st | -6 | (1-d)^0.3 | A | | 1 |
| low_chops | 0 + 0 | | A onto 0.7..1 | LFO 3.5 Hz 0..1 | 0.8 |
| howl_tonal | -8 + 0 | curve of d over 0..0.3 | B | | speed 0..50 m/s onto 0.8..1.1 |
| med_chops | 0 + 0 | curve of d over 0..1 | A onto 0.7..1 | LFO 3 Hz 0..1 | 1 |
| wash_st | a parameter's dB (0) as the curve's top | curve of d over 0..0.3 (configured: 0.19 rising to 1) | | LFO 10 Hz 0.5..1.2 | LFO 1 Hz 0.9..1.5 |

and, for all, an ADSR on the start and stop events (attack 1.5 s, sustain 1, release
1.5 s) and a settle: a 10 s single-shot timer started with the sound ticks a 30 s one
whose progress takes 0 to -8 dB. The speed is the `PhysicsNodeData`'s `Velocity`. The
wash is also scaled by a game input (hash 3587014963, default 0) onto 1..0, which the
low-pass reads too: a first-order Butterworth whose cutoff is the square root of the
larger of `d` and that input, onto 24,000..100 Hz. Both outputs ("Helicopter Wash", a
`DirectOutputNodeData`, and an `ObjectOutputNodeData`, `MinDistance` 1) take the
`attenuationcurves` curve `0fd673d0…`: 0 dB at 0 easing to -14.8 dB at 591 m, held to
its `MaxX` 600. The `LfoNodeData` names no waveform; nfsh plays a sine. Not read: two
race curves on no sampler's path (`db640fad…`, configured, and `e2eee007…`), the four
route sends' amplitudes (parameters defaulting to 1) and the mixer send.

The recordings are EA-XAS v1 at 48,000 Hz, the `_st` ones in two channels: each data
block's 76-byte frames come one channel at a time (left frame 0, right frame 0, left
frame 1, ...), each channel decoded on its own; nfsh mixes them to one.

**Its parts** (worked out 2026-12-08 from the mesh and its blueprint): its mesh is
composite (kind 2), each vertex on one of seven parts (element 0x02): 0 the body, 1 and
3 the main rotor's hub (identical; the blurred disc is on 1, the slow-motion blades on
3), 2 its blades, 4 a small piece at the origin, 5 the tail rotor's blur and 6 its
blades, the last two modelled at the origin in the plane of y and z. The blueprint's
`PartComponentData`s place them: each has a `Transform` and a `HealthStates` entry
whose `HealthStateData.PartIndex` is the mesh part (its `ServerIndex` less one; its
`ClientIndex` differs); parts 5 and 6 are moved to the tail's end, (0, 1.685, -9.285)
and (0, 1.671, -9.285), the rest stay where modelled. A looping one-second
`TimelineEntityData` (`EndRule_Loop`, `AutoPlay`) holds a `KeyedTransformLayerData`
turning about y (`TransformComponents_RotationY`, local additive) by a `CurveData` from
0 at 0 s to 560 at 1 s, with flat tangents: taken as the main rotor's 560° a second.

## Races

Worked out 2026-12-04 on `d7_sprintrace_16` and `d7_circuitrace_01`, then read on every
race; `frostbite::race` reads it. Each authored event has a handful of partitions under
`gameplay/gamemodes/`, named after it (`d7_sprintrace_16`: chapter, mode, number):
`<race>_esp` (the event: a `SpatialPrefabBlueprint` whose `EventDetailsEntityData` imports
its categories, `categories/sprintrace` or `circuitrace`, `nightevent`, and its
`gamemodeids/` id; a `GameplayInfoEntityData` names the rest by its `InfoEntityId`, a
64-bit id, its `ValidationAsset` listing the keys expected: see "Gameplay info" below),
`<race>_assets` (the grid's props: tripods,
crowd cars, flares, ground art), `<race>_sequence` (the intro) and **`<race>_spatials`,
the route**. 157 races have one.

The route partition's first instance is a `SpatialPrefabBlueprint` whose `Objects` hold:

| object | what it is |
|--------|------------|
| `LocatorEntityData` (one) | the grid: `Transform` is the leading car's place, `forward` the way it faces |
| `CheckpointReferenceObjectData` | a gate: `BlueprintTransform` places `gameplay/checkpoints/checkpointspatial_onenter_lateralflags` (or a variant) |
| `SpatialPrefabReferenceObjectData` | spawn grids (`spawnlocators/locatorgrid_*`) and corner ribbons |
| `ScriptedSplineEntityData` | one cubic Bézier each (`MatrixFormCubicBezier`, distance table `T0`-`T7`), the ribbons' curves |

**A gate's axes:** `right` is the way the road is driven through it (it points along the
route's step to the gate for 96% of them), `forward` across the road, `up` up. The
checkpoint blueprint places Heat's flags (`prf_prop_sanctioned_racenav_checkpointflag_02`,
a base and a flag mesh) and a `checkpoint_parallelcylinder_01` at 22 m either side
along `forward`, and its trigger, `checkpointutility_scaleableobb`, a box 5 m along the
road, 30 m tall and 50 m across (`HalfExtents` 2.5, 15, 25; a wider 200 m one beside it),
scaled per gate by the interface (not read). The blueprint's interface feeds every gate the
same few values through `PropertyConnections`; its field ids are name hashes, its values
boxed (a boxed value record: offset from the boxed values' start, type index, kind).

**The order is the list's, nearly.** No field numbers the gates: the `Objects` list holds
them in driving order as one run (the longest), the last the finish (for a circuit the
start line, a few metres behind the grid: one lap ends there). Gates listed apart from the
run (after the splines; d7_circuitrace_01 has one, d7_sprintrace_16 two) were added later,
it seems, and belong where they lengthen the route least. Within the run a few are out
of turn (d7_circuitrace_01 lists its first two swapped: the true first stands 147 m
straight ahead of the grid, facing the way it faces). The reader mends them by moving
single gates, the finish kept last, while that lowers the route's cost: each step's
length, plus as much again less how far the step goes along the gate's `right`. On the
157 races, 2,486 of 2,841 gates face their step in the list's order, 2,741 after. One
gate of `d4_sprintrace_20` is placed at NaN; it is left out.

**The event's path gives the order** (2026-12-11, `frostbite::route`). In the mended list only
51 of the 154 races with a path (see "Gameplay info") had their gates in the order the path
crosses them, and the list's last is often not the finish. Read off the path:

- A circuit's path runs a lap and on, over its own road again (within 15 m of it), to the line
  or the first gate after it; a lap is from where it starts to where it comes back. The line is
  the gate nearest the grid, 5 to 136 m from it, ahead or behind (`d3_offroad_circuitrace_10`'s,
  288 m, is the exception).
- A sprint's finish stands at the path's end or a few metres past it (`dx_sprintrace_02`'s 74,
  `dx_sprintrace_05`'s 99).
- Seven gates are passed 26 to 38 m from their middle, outside the 25 m box.
- Some gates are nowhere near the path: 18 of `c3_blockbusterevent` (2 km off, before its
  grid), one each of `d4_drifttrial_17` and `_18`. `d7_sprintrace_22`'s path starts 1.6 km
  before its grid, six gates with it.
- `d3_autologsprint_03` has 2 laps but a path that ends 3.4 km from its start.
- Where a road is driven twice, gates stand in pairs a few metres apart, one for each pass
  (`d1_sprintrace_32`).

**The grid's slots.** Of the spawn grids the route places (`SpatialPrefabReferenceObjectData`
whose blueprint is a `gameplay/gamemodes/spawnlocators/locatorgrid_*` partition: `1x1`,
`2x2`, `2x2_compact`, `2x2_compact_playerlastspot`, `2x2_spaced`, `2x3_compact`, `2x4`), the
race's is the one placed on its grid locator (`d7_circuitrace_01` also places a `1x1`
190 m away). Its blueprint's `LocatorEntityData` are the cars' places in its own space,
`+z` the way the grid faces: `2x2_compact` has four staggered 2.25 m either side of the
middle at `z` 7.5, 2.5, -2.5 and -7.5, and a fifth at its origin (between the cars; nfsh
leaves it out); `2x4` four rows 8 m apart, 2 m either side; `1x1` one at the origin. The
interface's field ids for the slots come in pairs a row each (hashes of names not found).
A `StartAreaDirectionEntityData` stands on each car's slot. `2x2_compact_playerlastspot`
holds the same places and connections as `2x2_compact`: which slot is the player's isn't in
the data, only the name says it; nfsh puts the player in front, or last on that grid. On
the 157 races: 136 place a grid of 4 or 6 slots, 13 a `1x1`, 11 none on their locator.


## Gameplay info

Worked out 2026-12-05 on `d7_circuitrace_01`; `frostbite::race` reads the lap counts.
An event's values (its name's string id, type, checkpoints, splines, grid, start and
teleport locations, rewards, lap count...) aren't in its own partitions: they are in one
`GameplayInfoCollectionAsset`, `levels/test_levels/hashtaggameplayintegration_level/robotgameplayinfocollection`
(the only partition holding the events' ids, despite its test-level path): 1,033
`GameplayInfoEntry` instances, each a `SourceInfoEntityId` (the event's `InfoEntityId`)
and `InfoData`, a list of values. A value is a `GameplayInfo<Kind>Data` (`Int`, `Float`,
`String`, `Bool`, `Enum`, `Location`, `Checkpoints`, `Splines`, `Grid`, `Tag`,
`TagCollection`, `EventDetails`, `Item`) whose `Key` imports the key's partition under
`gameplay/gameplayinfo/` (or `gameplay/collectibles/`, `gameplay/progression/`) and
whose `Value` holds it.

The lap count is the `GameplayInfoIntData` keyed by `gameplay/gameplayinfo/lapcount` (a
`GameplayInfoIntKeyAsset`): 3 for `d7_circuitrace_01`. On the 157 races with a route,
the circuits have 2 laps (19), 3 (52), 4 (3) or 1 (`d2_offroad_circuitrace_11`); drift
trials and autolog sprints have 2 or 3 too; sprint races have none. nfsh takes none as
1.

The starting grid is the `GameplayInfoGridData` keyed by `gameplay/gameplayinfo/startinggrid`,
its `GridSize` how many cars race, the player's among them: 8 for 311 events, 12 for 25,
1 for 63 (and a few 2, 4, 5, 6). Where it is more than the spawn grid has slots (8 on a
2x2), nfsh fills the slots alone.

The event's path is the `GameplayInfoSplinesData` keyed by `gameplay/gameplayinfo/eventsplines`:
its `Beziers`, `DistanceMappedCubicBezier` end to end, each a `MatrixFormCubicBezier`
(`Matrix`, a `Mat4`) and a distance table (`T0`-`T7`). The point at `t` is the sum of the
matrix's rows times 1, t, t², t³ (`m11`-`m13` the start); the fourth column sums to the
length along it. Each starts where the last ends. `d7_circuitrace_01`'s, 105 of them,
2.4 km, runs from 12 m behind the grid round the lap past the line and on to the first
gate. 154 of the 157 races have one; nfsh's rivals drive it.

An event's start, worked out 2026-12-11 (`frostbite::events` reads it; 154 of the 157 races
with a route have an entry, the others are `dx_sprintrace_01_a2`, `_b2` and `_c2`):

- **Where**: the `GameplayInfoLocationData` keyed by `gameplay/gameplayinfo/eventstartlocation`,
  a `LinearTransform` (`teleportlocation` beside it). On the race's grid for 130 events; 5 m to
  6.7 km from it for 24 (`d4_sprintrace_25` the farthest). No two stand within 40 m of each other.
- **Day or night**: the `GameplayInfoEventDetailsData` keyed by `eventtags` lists the same
  categories as the event's partition: `dayevent` on 94, `nightevent` on 60, never both.
- **Whose**: `genericevent` on 103, the open world's own; `genericevent+drivingstory`,
  `genericevent+storyevent` and `storyevent` on 24, the story's missions; `carpack_00`, `_02`
  and `_03` on 27, the car packs'.
- **What**: `eventtypename`, a text id: `ID_GAMEMODES_EVENTTYPE_CIRCUITRACE` (56),
  `SPRINTRACE` (48), `DRIFTTRIAL` (18), `TIMETRIAL` (15, the autolog ones),
  `OFFROAD_CIRCUITRACE` (13), `OFFROAD_SPRINTRACE` (4).
- **Its name**: `eventname`, a text id (`ID_CIRCUIT_D7_01`, "MCQUEEN"; see "Text"). 7 have none
  in the English text.
- Of the open world's own, 78 are races against rivals: 40 by day, 38 by night. None of the
  154 has a rep level, a heat level or a lock of its own.

## Drift trials

Worked out 2026-12-26 from the logic prefabs' ebx; `frostbite::drift` reads the scoring and
`frostbite::events` the targets. Prefabs are graphs: entities
joined by `PropertyConnections`, `LinkConnections` and `EventConnections` whose field ids are
hashes (`h = h*33 ^ c` from 5381) of names. Names in *italics* below are ones whose hash
matched a guess, or a reading of what an entity does.

**The target** is the `GameplayInfoIntData` keyed by `gameplay/gameplayinfo/targetscoreint`. The
collection has 36 `DRIFTTRIAL` entries with one, from 40,000 to 250,000: twice as many as the 18
events with a route, most names twice (`sortindex` 1 and 2, the second's target usually higher).
`gameplay/gamemodes/driftscoretargetscorescaling` scales it by the event's difficulty:
(target + `gameplay/scoretargetoffsetevent`, 0) times `scoretargetoffseteasy` 0.5, `…medium` 1 or
`…hard` 2, made an int (how it rounds isn't read).

**What counts as a drift** (`gameplay/scoring/driftscorestateevaluation`, fed by
`gameplay/datacollectors/vehicledatacollectorplb`), looked at every 0.1 s, all of:

- speed above 5 (m/s: the scoring function's input is named `Velocity(m/s)`);
- *side slip angle* above 0.16 rad (9.2°) either way;
- an int of the car's query above 0 (name not found; likely its wheels on the ground);
- not *airborne*.

It ends once one of them has failed for 0.5 s (the `DelayEntityData`'s value; an outer
interface can set another, and none was seen to).

**When a drift scores** (`driftscorerouteenforcinglogicprefab`, 0.1 s apart): only while the car is
nearer the finish than it has been so far, given 0.5 s of grace (`filterquickfalse`), and not in a
donut (`RaceVehicleDonutQueryEntityData`: 5 to 35 m/s, scale from 0.5). Going back is shown
as the wrong way.

**The score** (`shared_driftscorelogic`): every 0.1 s it calls the expression
`gameplay/scoring/driftscoring` with the speed, the angle, the time the drift has lasted, the
nearest car's distance and the *multiplier's progression*, 0 to 1, and gets back the base score,
the multiplied score, the multiplier and the new progression. Its curves
(`FloatCurve`, points of X, Y and tangents) are in its ebx; its compiled graph (`Resource`, res
`817b950d2849a2c5`) names each by its register, in the ebx's `ConstantReferencePatches`, and the
program's inputs and outputs by their names' hashes, all of which match its parameters:

| instance | register | X | points (X: Y) | by |
|---|---|---|---|---|
| 1 | 0 | 0 to 40 | 0: 0, 5: 0, 30: 1 (spline) | `Velocity(m/s)` |
| 3 | 8 | -2.5 to 2.5 | ±2.5: 0, ±1.57: 0.5, ±0.785: 1 (0.996 on the left), 0: 0 | `DriftAngle(rad)`: best at 45° |
| 2 | 16 | 0 to 11 | 1.5 up to 6, then 1 | `ProximityDistance`: another car within 6 m |
| 4 | 24 | 0 to 5 | 0: 1, 1: 1, 2: 1.5 | `DriftDuration`, seconds |
| 6 | 32 | 0 to 1 | 0: 1, 1: 0.193 | progression: how fast it grows |
| 7 | 40 | 0 to 1 | 0.003: 0.059, 0.745: 0.156, 1: 0.193 | progression: how fast it is lost |
| 5 | 48 | 0 to 1 | 0: 1, 0.25: 2, 0.5: 3, 0.75: 4 (steps: straight, 0.001 wide) | new progression to `Multiplier` |

A point's `CurveType` is taken as that of the segment after it (`Linear` or `Spline`, the tangents
used only by the latter). Each tick, in the program's order:

- `BaseScore` = speed curve x angle curve, or 0 when not `AllowDrifting`;
- `BaseScore+Bonus` = `BaseScore` x proximity curve x duration curve;
- `MultiplierProgressionNew` = last + growth curve(last) x `BaseScore` x 0.075 - loss curve(last) x
  0.05, kept from 0 to 1. So the multiplier falls outside a drift, and in a poor one;
- `Multiplier` = its curve at the new progression;
- `MultipliedScore` = `Multiplier` x `BaseScore+Bonus` x `TougePositionMultiplier` x 200.

The three numbers are in the resource, before the program: the u32 at 28 is where the program
starts, the one at 32 the constants' size before it, and they are at 0x3c (growth), 0x40 (loss)
and 0x48 (scale) into those. The program calls functions by hash; which one multiplies, adds,
subtracts or clamps is read from what fits its operands, not from the functions themselves.
`ProximityDistance` is by 22 rays from the car (`ProximityTrackerEntityData`); nfsh measures
between the cars' middles, a little less generous. `TougePositionMultiplier` comes from outside a trial's scoring and is taken as 1.

**Banking** (`driftscoreaccumulation`): each tick's multiplied score goes to the drift's own sum;
at the first tick after the drift ends, or at the event's end, that sum is added to the banked
score and starts again from 0. So nothing scored is lost.

**A collision** (`driftscorecollisionslogicprefab`: the world, unless it breaks, or a car, past a
45° angle filter, at most once a second) sets the progression, so the multiplier, back to its
start. The banked score and the drift's own stay.

**The result**: drivers are ranked by score, highest first (`drifttrialscorelogic`), and the
event is a success with a score *above* the target (`drifttrialeventresultanalysislogic`), not at
it. `gameplay/tweakables/cash_drifttrialmultiplier` and `rep_drifttrialmultiplier` are both 1.0:
a trial pays what a race does. `gameplay/simulation/simulationdrifttrialresultbuilderlogic`
makes results for the others; not read. `gameplay/chainedscoringplb` and its thresholds are the
activities' (drift zones, speed traps), not the trials'.

## Safehouses

Worked out 2026-12-11; `frostbite::safehouses` reads them. Palm City has 13, each an entry of the
gameplay info collection the races are in (`robotgameplayinfocollection`):

- **Which**: a `GameplayInfoTagCollectionData` keyed by `gameplay/gameplayinfo/safehousetags`,
  its `UniqueTag` the safehouse's own (`gameplay/gameplayinfo/d7_z1_safehouse_1`), its `Tags`
  `safehouse_tag` and that of the part of the city it is in
  (`gameplay/collectibles/d7_z1_edenshores`), which its `Name` gives with its capitals.
- **Where**: the `GameplayInfoLocationData` keyed by `gameplay/gameplayinfo/poilocation`, a
  `LinearTransform` on the ground before a garage door, +z out of it.
- **Entered from**: `gameplay/garage/garageentrylocationprefab`, read as what stands at each (its
  map marker and progress fit; no placement naming it was found): its one `OBBData`'s
  `HalfExtents` are 20, 5 and 20 m. Its logic also wants no photo mode, map, menu, cinematic or
  mission that forbids it, and the key `ui/presentationcontextkeys/canentergarage`; what sets
  that key wasn't found.
- **Locked**: a `CollectibleEntityData` and two listeners (discovered, collected), and the tweakable
  `gameplay/tweakables/unlockallsafehouses` (`"False"`): Heat opens them as the story goes
  (`chapter1_mission4_givesafehouses`). Not used yet.

## Text

Worked out 2026-12-11; `frostbite::text` reads it. What Heat's UI shows is in one database a
language, `localization/textdbs/<language>` (`en_us` and 12 more), a `FsUITextDatabase` whose
`BinaryChunk` holds the strings and `HistogramChunk` the characters:

| offset | strings' chunk |
|--------|----------------|
| 0x00 | 0x00039000 |
| 0x04 | the chunk's size, less 8 |
| 0x08 | how many strings (15,111 in English) |
| 0x0C | 0x8C, the table's start, less 8 |
| 0x10 | the strings' start, less 8 |
| 0x14 | `Global`, padded with zeros |
| 0x94 | the table: each string's hash and its start from the strings', 4 bytes each, by hash |

A string's hash is of its id (`ID_GAMEMODES_COUNTDOWN_GO`): from 0xFFFFFFFF, times 33 plus each
byte. The strings end in a 0. A byte under 0x80 is ASCII; one from there on is looked up in the
characters' chunk: 0x00039001, its size less 8, 0x100, then two bytes a character. An entry under
0x80 there (0x80's is 2) isn't a character and is read as a shift to other characters; no English
string uses it, and how it works in the other languages isn't worked out.

## Countdown

Worked out 2026-12-05; `frostbite::race::countdown` reads it. Every race's countdown,
from its start to GO, is one `TweakableVarAsset`,
**`gameplay/gamemodes/tweakable_eventcountdownlength`**: `DefaultValue` `"4.5"`
(`TweakableVarType_Float`), in seconds. The count is drawn by
**`ui/hud/hud_eventcountdown_screen`**, a `RimeWidgetBlueprint`: its main timeline
(`TimelineEntityData`, `EndTime` 4, real-time clock) holds `BoolTrackData` tracks
showing each step's texture pair (`intro_countdown_03` and `three-204`, then `_02`/`two`,
`_01`/`one`) from 0.0167 to 1, 1.0167 to 2 and 2.0167 to 3 s, and the `GO_text` field
(`StringId` `ID_GAMEMODES_COUNTDOWN_GO`) from 3.0167 to 4; event tracks fire the step
sounds (`ui_hud_raceintro_countdown_*`) at 0.2, 1.2 and 2.2 s and an event at 3 s. What
starts the screen (the race's `CountdownStarted`) wasn't followed: nfsh takes GO at the
countdown's end, so the steps are its last three seconds.
## Progression

Worked out 2026-12-04; `frostbite::progression` reads it. Rep levels, payouts and fines
are small single-instance assets, read by name:

- **`gameplay/rewards/mainreptable`**, an `IntScoreToIntLevelAsset`: `LevelThresholds`
  (Int32, 50) is the rep each level starts at, level 1 first at 0, level 2 at 300, level
  50 at 3,150,650; `LoopLastLevel` false.
- **`gameplay/rewards/levelbasedbankrewardtable`** and **`levelbasedreprewardtable`**,
  the same type with 51 values: index 0 is 0, index *n* what an event pays at level *n*
  ($11,000 and 1,000 rep at level 1, $44,000 and 33,750 at 50). Read as thresholds by
  their type, used as a table by their name.
- **`gameplay/rewards/2ndplacerewardscale`** to `6thplacerewardscale` and
  `7thplaceandonwardsrewardscale`: `TweakableVarAsset`s whose `DefaultValue` is a string
  (`"0.9"` down to `"0.4"`), `VarType` `TweakableVarType_Float`; gathered by
  `eventrewardsscalevalues` (a `TweakableConfigAsset`) with the multiplayer party ones.
- **`gameplay/cops/basefine`**: a `TweakableVarAsset`, `"10000"` (`TweakableVarType_Int`);
  `finecalculationplb`, a logic prefab not followed, works the fine from it.
- **`items/currencies/bankcurrency`**: `InitialBalance` 0, `MaxBalance` 4,294,967,295,
  alias `BANK`.
- **`items/itemcatalogs/dealershippurchasablevehiclescatalog`**: an
  `ItemCatalogItemData` whose `Items` imports 115 car items. Each is
  `items/<folder>/<car>`, a `RaceVehicleItemData` with `BuyPrice`, `SellPrice` and
  `UnlocksAtRepLevel` (the 1965 Mustang $23,500, $15,500, level 12; the 2017 GT-R
  $122,000, level 20); a variant may share its folder's model
  (`car_ferrari_458italia_2014/car_ferrari_458spider_2011`). The model it drives as is
  the `vehicles/player/<folder>/<model>_reference` the item imports: its own name, or
  another's (`car_porsche_991turbos_2018_icon` drives as `car_porsche_991turbos_2018`);
  that model's `<model>_mesh`, blueprint and `_racevehicleconfig` sit in
  `vehicles/player/<folder>/` (`car_porsche_9912gts_2018_mesh` in
  `car_porsche_carreras_2014`, which has no mesh of its own name). Some transmissions
  give a gear `GearEfficiency` above 1 (1.03, 1.01 for the 2019 370Z's first two). The item also carries the
  showroom's figures (`TopSpeedMPH`, `ZeroToSixty`, `MaxHP`, `PerformanceTier`).
- **The three starter cars** are `TemplateItemData`s named
  `items/templateitems/<folder>/template_startercar_*`, the folder `starter_cars` (the
  1988 M3 E30 Evo 2, the 1965 Mustang) or `startercar` (the 1996 180SX Type X). A
  template doesn't import its car item: its `SubItems` import the car's parts
  (`items/car_ford_mustang_1965/hoods/…`), shared ones (`items/shared_tires/…`) and
  starter-only engine and drivetrain items
  (`items/performanceitems/engines/car_ford_mustang_1965_starter_enginestructure`); the
  car is the `items/<car>/` folder most parts sit in, and its item `items/<car>/<car>`
  gives the model and prices (the 180SX $43,500, sells for $28,500, level 14). The
  template's own `BuyPrice` 200 and `SellPrice` 100 aren't used. Its
  `PropertyModifications` carry the paint, plate text (`77 B18`) and showroom figures.

## Heat

Worked out 2026-12-05; `frostbite::heat` reads it. A pursuit's heat is a score whose
level is read off a table; its amounts are tweakables, and the logic prefabs that use
them hold the formulas as `MathEntityData` instructions (read by hand, not run):

- **`gameplay/scoring/heatlevelthresholdtable`**, an `IntScoreToIntLevelAsset`:
  `LevelThresholds` 0, 3,000, 7,600, 23,700, 86,300, 148,800; heat 1 at 0. Heat's shot
  lists stop at heat 5 (`shotlist_get_heatlevel_5`), so the sixth value is read as the
  end of heat 5's bar. `copescalationlevelthresholdtable` adds the half-steps between
  them (5,300, 15,650, 55,000, 117,550) for the cops' escalation.
- **The chase's heat**: `gameplay/tweakables/copchasescoringlogic` scores the reason
  `gameplay/heat/copchase` as `copchasedefaultheatscore` (`"20"`) times *x*^1.75 times
  `scoring_copchasemultiplier_heat` (`"1.0"`), through
  `gameplay/rewards/scoring_heatbaserewardmultiplication_server` (a product of its
  inputs, rounded). *x* comes from the prefab's interface and is read as the heat level.
- **A cop collision's heat and rep**: `gameplay/scoring/secondtosecond/addheatoncopcollision`
  (a `LogicPrefabBlueprint`, reason `gameplay/heat/copcollision`) scores
  `copcollisiondefaultheatscore` (`"120"`) times the heat level^2.1 (a `MathEntityData`:
  `HeatLevel ^ 2.1 * scoring_copcollisionheatmultiplier`, `"1"`) through
  `scoring_heatbaserewardmultiplication_server`, and `copcollisiondefaultrepscore`
  (`"20"`) times `scoring_copcollisionrepmultiplier` (`"1"`) through
  `scoring_repbaserewardmultiplication_server`. A client-side `MathEntityData` lets it
  through only when the player's `LinearVelocity` (a `RaceVehiclePhysicsQueryEntityData`)
  is longer than `gameplay/cops/playerminspeedforchasestart` (`"5"`, m/s). A server one
  tests `Level == 0 && Threshold - CurrentHeatScore > 120` (the heat-1 threshold from an
  `IntLevelToIntScoreEntityData`), read as the hit before any pursuit, which nfsh doesn't
  have. No timer or cooldown is in the prefab; field names are recovered from their
  hashes.
- **The escape's rep**: `gameplay/tweakables/escapedcopsscoringlogic` scores
  `escapedcopsdefaultrepscore` (`"100"`) times `rep_escapedchaserepscore` (`"1"`) times
  a stopwatch's seconds over `gameplay/statemachines/escapedscoretimeinterval`
  (`"30"`), rounded down.
- **Banking**: `gameplay/scoring/secondtosecond/sec2sec_scorebanking` converts the heat
  to rep under the reason `gameplay/rewards/convertedheatreward`, zero when busted or
  wrecked: a `MathEntityData` scores `round(unbanked × bonus)` (a busted-or-wrecked flag,
  or no unbanked score, makes it 0), times the interface's global multiplier (`"1"`); a
  second one shows the potential total `round(unbanked × (bonus + 1))`. It banks into
  score tags (`unbankedscoreatlastbank`, `heatlevelatlastbank`, `totalbankedscoretag`,
  ...). `gameplay/scoring/heatconversionplb` runs it on `entergaragesummaryeventrelay`
  (the garage, a safehouse), `gameplay/daynight/blocktransitionfromnight_fromnightgamemode`
  (the night's end) and `gameplay/cops/participantbusted`. The bonus by heat level is in
  `gameplay/scoring/secondtosecond/robotoheatbuildinglogic` (run by
  `gameplay/scoring/nightheatgenerationplb`, the night's heat building): a
  `FloatHubEntityData` of six inputs, each fed by an interface field whose boxed default
  is 0 (input 0, no heat), 0.5, 1, 2, 3 and 4 (heat 1 to 5); its own `MathEntityData`
  shows it as `bonus + 1` under `ui/presentationcontextkeys/heatmultiplier` (×1.5 to
  ×5). `gameplay/scoring/unbankedreptable` levels the unbanked rep in steps of 10,000
  (not read); `gameplay/rewards/heatconversionmodifiers` scales it by 1.5 with
  `gameplay/tweakables/buff_heatconversion` on and 0.5 with `debuff_heatconversion` on
  (both `"false"`), so by 1.
- **The cops by escalation**: `gameplay/cops/nightheatescalationtable` and
  `dayheatescalationtable` (and `cargoheatescalationtable`, unread), each a
  `HeatEscalationTableAsset` whose `Entries` are ten `HeatEscalationTableEntry`
  structs, entry 0 with no cops (no pursuit's) and entry *n* for escalation level *n*.
  Each entry's `ChaseCopsStructure` lists `CopEntry` structs, a `Tag` (an import of a
  `vehicles/vehicletags/` partition: `cop_crownvic_*`, `cop_dodgecharger_*`,
  `cop_corvette_*`, `killswitchvehicletag_*`, `helicoptervehicletag`) and a `Count`.
  By night: 2 Crown Vics; 1 + 1; 2 + a Charger; 2 Chargers + a Crown Vic; 3 Chargers +
  a killswitch; 2 Chargers, a Corvette, a killswitch; a Charger, 2 Corvettes, a
  killswitch; 2 killswitches + 3 Corvettes; the helicopter, 4 Corvettes, 2 killswitches.
  The day table sends the same cars. Each entry also holds `NumberOfWaveCops` (an
  integer) and `TimeBetweenWaves` (seconds): by night 2 every 40 s at level 1, 2 every
  30, 3 every 25, then 3, 3, 4, 5, 3 and 7 every 30; by day 1 every 50, 2 every 40, then
  3, 3, 3, 4, 5, 3 and 7 every 30; both 0 in entry 0. No ebx names a wave's cars. Also the roadblock kinds' spawn chances, `PursuitRange` (125 m by
  night, 150 by day), the ram, block, pit, side-slam and grind chances and more.
  No ebx ties a tag to its car: nfsh maps them by name, `cop_dodgecharger_*` to
  `car_dodge_chargersrt8_2013` (item `..._cop`), `cop_corvette_*` to
  `car_chevrolet_corvettegscop_2017` (in `car_chevrolet_corvettegs_2017`'s folders),
  both laid out as player cars; `killswitchvehicletag_*` names a trait, not a car. `helicoptervehicletag` is the helicopter,
  `vehicles/player/ai_helicopter/ai_helicopter`, laid out as a player car (its item
  `items/helicopter/ai_helicopter_cop`, its tuning the default car's through its
  `RaceVehicleConfig`): a `RaceVehicleBlueprint` whose `HelicopterComponentData`
  (`VehiclePhysicsType` `VehicleType_Helicopter`) holds no flight values, nor does
  `gameplay/ai/helitrait` (`IgnoreNoFlyZones` alone). Its one mesh holds the body
  (`M_Paint_*`, `M_Parts_*`, the still blades among the parts) and rotor blurs:
  `RotorBlurred_*` (a 16 m square at the rotor's height), `TailRotorBlurred_*` (at the
  origin) and `RotorSlowmotionBlur_*`. Its materials use the helicopter's own shaders,
  each naming its maps itself: the body `hs_pbr_paint_max` with its livery as its
  `Diffuse` (`helicopter_coplivery_d`, BC1: white, with dark blue POLICE bands and
  its number), `Smoothness` 0.87 and `MetalMask` 0.015 (the item's `DefaultPaint`,
  0, 0, 0, is not read by it); the parts `hs_pbr_texture_max` (`helicopter_misc_d`,
  `_m`); the three blurs `hs_pbr_rotor_max`, a `Diffuse` alone (`helicopter_rotors_d`,
  `_trail_rotors_d`, `_rotors_slow_d`, BC3), its alpha what is seen of the blur
  (about a quarter on average on the main disc, whole at the hub). Their shader
  database entries add only `Smoothness` and `MetalMask` defaults (0.17, 0).
- **The fine**: `gameplay/cops/finecalculationplb` multiplies a participant's integer
  property by `gameplay/cops/basefine` (`"10000"`) and compares it with the bank; the
  property is read as the heat level.
- **A takedown's heat and rep**: `gameplay/scoring/takedownscoringlogic` (reason
  `gameplay/heat/takedown`) scores `takedowndefaultheatscore` (`"600"`) times the heat
  level^2.2 (a `MathEntityData`: `x ^ 2.2 * scoring_takedown_heatmultiplier`, `"1"`;
  the constant's bits are `0x400CCCCD`) through `scoring_heatbaserewardmultiplication_server`,
  and `takedowndefaultrepscore` (`"100"`) times `scoring_takedown_repmultiplier`
  (`"0.25"`), 25, through `scoring_repbaserewardmultiplication_server`. What sends the
  event (a cop wrecked by the player) isn't in the prefab.

## Roadblocks

Worked out 2026-12-07; `frostbite::roadblock` reads it. Heat raises its roadblocks on
spots the level places, not where the player happens to be.

- **The spots**: `levels/mainlevel/roadblocks_spatial_content` and its districts'
  `roadblocks_d2_`, `_d3_` and `_d4_spatial_content` layers place
  `SpatialPrefabReferenceObjectData` instances whose `Blueprint` imports a roadblock
  prefab, each at its `BlueprintTransform` (world space): 111 in the city's layer (99
  spike strips, 12 smashable), spike strips alone in the others, over 300 in all. Each
  layer also holds an `OBBData` box near most spots (half extents about 6.6 × 1 × 4.1
  m); not read.
- **The prefabs** (`worldassets_hashtag/conversion/roadblocks/`), each a
  `SpatialPrefabBlueprint` of `ObjectReferenceObjectData` props and
  `SpatialPrefabReferenceObjectData` sub-prefabs, across the prefab's x with its z along
  the road: `spikestriproadblock` (barriers `barr_barriers_256_cops`, small and big
  cones, sawhorses, `prop_metalspikes_01`, `prf_prop_blinkers_02`),
  `smashableroadblock` (cones, sawhorses, barriers, `prop_bollards`, the armoured truck
  `car_generic_armouredtruck_2009_static`, blinkers) and `staticroadblock` (four
  `staticcop_chevrolet_express_2003_roadblock` vans, two square across the road 15 m
  behind and two angled across it, among barriers, cones, sawhorses and an LED sign);
  no layer places a static one. `prop_brk_*` names a breakable prop.
- **Which heat raises which spot**: `levels/mainlevel/roadblocks_schematic` (and the
  districts') places a `LogicPrefabReferenceObjectData` of `gameplay/cops/
  roadblockprefab` (a `RoadblockEntityData`, `RoadBlockType` `Roadblock_Spikestrip` by
  default, set through its interface) per spot, and `TaggedRoadblockProviderEntityData`
  instances whose `GroupTags` name `gameplay/cops/gamemodes/roadblocks/
  roadblockgrouptag_heat<n>` (a `RoadblockGroupTag`, a `Name` and `TagHash` alone).
  The wiring is `levels/mainlevel/roadblocks`' (the `SubWorldData` placing every
  roadblock layer) `LinkConnections`, ends by import instance GUID: each spot's logic
  prefab links to its spatial prefab (the spot) and to its `OBBData`, the spot links to
  the `OBBData` too, and one provider links to each logic prefab; read 2026-12-08
  (`roadblock::groups`). Every spot has exactly one provider, each feeding provider one
  tag: 154 spots `heat5`, 81 `heat7`, 27 `heat8`, 117 `heat9` (each layer's
  schematic has providers for `heat5` and `heat9`, the city's, d2's and d3's one for
  `heat7`, d4's one for `heat8`). An untagged provider in
  the city's schematic links to the 13 tagged ones and is linked from the sub world's
  interface; it feeds no spot itself.
- **The chances**: each escalation entry (see "Heat") lists `GroupTags`, the heat group
  tags up to its level (entry *n*: `heat1` to `heat<n>`, entry 9 all ten, by day as by
  night; a spot rises at a level whose entry lists its provider's tag), and
  `StaticRoadblockSpawnProbability`, `SmashableRoadblockSpawnProbability`,
  `SpikestripRoadblockSpawnProbability`. By night: 1 for entry 0 (no pursuit), 0.1 for
  entries 1 to 4, 0.2 for 5 to 9, the same for the three kinds. By day: 0 throughout.

## Parked cars

Worked out 2026-12-09; `frostbite::parked` reads it. Heat parks traffic cars on spots
the level places.

- **The spots**: `levels/mainlevel/d1_parkedcars`, `d2_`, `d3_`, `d4_` and
  `d7_parkedcars` (no layer for districts 5 and 6) are `LayerData` partitions of
  `ParkedCarLocatorEntityData` instances, 461 in all (99, 127, 82, 70 and 83): each a
  `Transform` (world space, up +y, forward the car's nose), a `VehicleTag` (null on 439;
  on 20 an import of a traffic car's tag, `traffic_bmw_128i_vehicletag`,
  `traffic_bmw_e46328i_vehicletag`, `traffic_flatbedtruck`; on 2 `traffic_garbagetruck`),
  `ColorIndex` (-1 on every one), and `DirtLevel`, `DustLevel` and `WearLevel` (0 to
  0.5). 33 are not exported (no instance GUID). `levels/mainlevel/parkedcars` places
  the five layers and `parkedcars_schematic`'s 57 `ParkedCarCollectionEntityData`
  (`EnableOnStart`), linked to the locators by its link connections; not read.
- **The tags** (`vehicles/vehicletags/*`) are a `VehicleTag` with a `Name` and
  `TagHash` alone: which car a tag stands for isn't in the tag. Which car a spot with no
  tag parks isn't in these partitions either.
- **The traffic cars**: ten have an item, `items/trafficcars/trafficcar_<car>` (a
  `RaceVehicleItemData` whose `RaceVehicle` is the car's `_reference`), and live under
  `vehicles/traffic/<car>/`: `<car>` (the `RaceVehicleBlueprint`), `<car>_mesh`,
  `<car>_racevehicleconfig` (linking the tuning, `vehicles/tuning/traffic/<car>/` and
  the shared `generictraffictuning`) and `<car>_colorpalette`. Their wheels are in the
  body mesh (the item names no parts): parts 1 to 4 (front left, front right, rear left,
  rear right), each modelled about its own centre. The blueprint's `PartComponentData`s
  leave them at the origin; they go at its `RaceWheelComponentData`s, whose `ClientIndex`
  rises in that same order on all ten cars. Their item's `DefaultPaint` is black but for the
  ambulance's white.
- **The palette** (`<car>_colorpalette`): a `LogicPrefabBlueprint` holding a
  `TrafficColorPaletteEntityData` whose `PaletteEntries` are `TrafficColorPaletteEntry`s:
  `Color` (linear RGB, as `Ext_Carpaint_Diffuse`), `Material` (a Vec4, `0.8, 0.4, 0.98,
  0.5` on the BMW 128i's; not the item's `Material` row, not read), `WrapType`,
  `Probability` (a weight: 0 to 25 on the 128i's 52 entries, 8 of them 0) and
  `IsBright`.

## The road network

Worked out 2026-12-09; `frostbite::roads` reads it. Heat ships its lanes in the level's
own partition, `levels/mainlevel/mainlevel` (the `roadnetwork*` layers are empty): 6,418
`RoadEdge`s, 4,233 `RoadNode2`s, 1,007 `RoadIntersection`s and 11,907
`RoadEdgeSegment`s (11,331 of them listed by an edge).

- **An edge** (`RoadEdge`) runs from its `Start` node to its `End` node through its
  `Segments` in order. `StartPoints` and `EndPoints` are offsets across the road at either
  end (`x`, metres, positive to the right driving from start to end; `y` unused); a
  `RoadLane` lies between the point its `StartPoint` (`EndPoint`) indexes and the next.
  `LaneType` is road (14,969), shoulder (9,974) or median (3,847); `Direction` forward
  (driven start to end) or backward. `AccessibleDirections` (both ways, only forward, only
  backward, none), `RoadLayer` (roads 6,146, offroad 207, illegal 52, plots 13), `Speed`
  (slow, medium, fast) and `TrafficDensityScale` (0 to 1; 0 on 430) are the edge's.
- **A segment** has a `Spline` along the middle, the same reversed (`ReverseSpline`, not
  read) and one `LaneSplines` entry per lane, all from start to end whichever way the lane
  is driven. Each is a cubic: rows 1 to 4 of `Matrix` are its constant, `t`, `t²` and `t³`
  terms (x, y, z), `m44` its length and `m34` one over it; `T0` to `T7` are `t` at each
  eighth of the length. `StartUpVec` and `EndUpVec` aren't read.
- **A node** has a `Transform` (its `trans` where the middles meet), the `Intersection` it
  is part of (or null) and, for each of its `Edges`, a `LaneConnections` entry: links from
  `SourceLaneIndex` of that edge to `TargetLaneIndex` of `TargetEdge`. Links are listed
  both ways. `IsContinuous` is true where both lanes are driven the same way through the
  node: of the links out of lanes driven to a node, true on exactly those whose target
  leaves it. Those ends meet within 0.1 m.
- **An intersection** has its `Transform`, its `Nodes`, `UseAllWayStopRule` (false on all)
  and `YieldToTheLeft` (true on 15). The roads across it are edges like any other:
  every two of its nodes have one between them (2 nodes and 1 edge on 39, 3 and 3 on 668, 4
  and 6 on 296, 5 and 10 on 4), so each way across is one edge (`Roads::across`).
- **Which way is forward**: the links don't say, as they read the same reversed. Heat's
  race paths do: on edges open one way they follow the lanes' direction at 1,320 of the
  1,501 points sampled. Forward lanes then keep right in a right-handed space.

## The race AI's ground

Worked out 2026-12-09, not read by nfsh yet. `levels/mainlevel/mainlevel_racepathfindingasset`
names two chunks (GUIDs in the order the ebx stores them).

- **`RaceNavigationStreamingData`** (27,838,644 bytes, little-endian) is the drivable
  ground as convex polygons, in arrays each after its `u32` count: 263,866 polygons (a
  `u32` each: the corner count in the high byte, the first corner below it); a surface
  byte each (padded to 4); their centres (4 floats); per corner, 970,150 in all, the
  polygon across the side to the next corner (`0xFFFFFFFF` none), then the corners
  (4 floats); 90,451 bounding tree nodes of 32 bytes. By where they lie on the map the
  surfaces are 4 paved road, 2 dirt road, 3 lots and driveways, 1 open ground, 0 slivers
  at edges.
- **`PathfindingGrid`**'s chunk (53,443,864 bytes) is 4 × 4 cells of 4,096 m from
  (-8192, -8192), big-endian, a navigation mesh library's own format; not decoded.

### The rain's sound

Worked out 2026-12-12 from the patches' own data (Heat isn't run); `frostbite::rain_sound`
reads it. Two patches play the rain. Their parameters are unnamed hashes; names found by
hashing candidates the Frostbite way (`h = h * 33 ^ byte` from 5381): the bed's control is the
output mixer's `Rain` (2089381521), the hits' `RainIntensity` (3668887294), both ducked by the
player mixer's `Tunnel` (3201502733) onto 1..0; the bed also reads `WindStrength`
(3768589012) and `PlayerVelocity` (3660052065).

- **The bed**: `audio/ambience/weather/bed_world_rain_config` over `quadweatherpatch`
  (`Loudness` 70; the configuration's 66 isn't marked configured). Two looping samplers play
  its asset parameters 284963423 (`weather_bed_rain_light`) and 853296316
  (`weather_bed_rain_medium`), four channels each, crossfaded by `Rain` scaled 0..0.5 onto
  0..1 (scale-clamp `f5850074…`). Both samplers' amplitude is half of `Rain`, clamped to 0..1
  and moved at 1 a second (a linear filter), times the decibels of a scale-clamp of the
  speed in mph whose speeds are parameters (3517878273, 1325480892) left at 0 and its top the
  configured -12 dB (1118979695): a range of nothing, read as its low end, 0 dB. A grain
  player plays `bed_wind_strength` by `WindStrength` (6..20 onto 0..1, gusting by LFOs) at the
  configured -2 dB (1455831730); its pitch 1.3 to 0.7 by the same strength.
- **The hits on the car**: `rainhitcarbody_config` over `rainhitcarbodypatch` (`Loudness`
  75; the configuration's 60 isn't marked configured). A multi-crossfader (`c9e85f08…`)
  on `RainIntensity` has three cosine groups, light 0..0.5, medium 0.5..1 and heavy 2..3,
  each scaled by its configured decibels (3149509773, 903397422, 3978191471: all 0); the
  two loudest, ranked and latched as the engine's noise tiers are, each pick a recording
  from a wave switcher (`168b3820…`): `rainhitcar_light`, `rainhitcar_med` and, for the
  heavy group, `rainhitcar_med` again (`rainhitcar_heavy` is configured but on no node).
  The grain players (0.5 s grains, 0.3 s crossfade) take that weight times
  `RainIntensity` scaled 0..1 onto -12..0 dB (`87eb32b3…`) times the car's speed in mph
  (the `PhysicsNodeData`'s `Velocity` times 2.2369363) scaled from the configured 20..100
  mph onto 0..-18 dB (1706216002, 1706215772, 1338635190, 718072712), times `1 - Tunnel`.
  Output at the car (`MinDistance` 3, position 0, 1.5, 0.7).

## Burst tyres

Worked out 2026-12-07; `frostbite::rim` reads it. A spike strip bursts a tyre and the
wheel rolls on its rim until the tyre reinflates.

- **The rim's material**: every car's wheels take `vehicles/tuning/defaulttuning/
  defaultwheelconfigfront` and `…rear` (`RaceWheelConfigData`, imported by the car's
  `RaceWheelComponentData`s), whose `RimMaterialPair` packs 0x703488: material 52 with
  modifier 7 (flag 0x08). Its tyres' `GripWheelMaterialPair`s, one per upgrade level,
  carry modifiers 101 to 113 (116 offroad).
- **Its grip**: the material grid (see "Terrain") relates the wheels' modifier rows to
  the ground's modifier rows in `InteractionGrid`, each item's
  `PhysicsPropertyProperties` holding a `RaceTirePropertyRelationPhysicsData`:
  `SurfaceGripLong`, `SurfaceGripLat`, `RollingResistance`, `MinDrag` at
  `SlipAngleForMinDrag` to `MaxDrag` at `SlipAngleForMaxDrag`, `VelocityDrag`,
  speed-limiting drag, rumble and camera noise, `IsOffroad`. Against the asphalt's
  modifier (97): the rim grips 0.2 along and 0.3 across, rolls at 0.01, drags 9 to 12
  from 0 to 15 degrees (`VelocityDrag` 1.5); a road tyre (modifier 101) grips 1.05 and
  1.05, rolls at 0.008 and drags 0 to 4 from 7 to 25 degrees. The drags' unit isn't
  given. (The rim against the asphalt's material, 14, gives 0.85 and 0.65; the tyres
  have no relation with materials, only with modifiers, so the modifier's is taken.)
- **Reinflating**: Heat's tyres reinflate (sounds `audio/cars/tires/1_hashtag/flat/
  wheel_burstandreinflate`, `spikestrip_tirereinflate`); the reinflatable-tyres items
  (`items/specialitems/passiveitems/tirereinflate/tirereinflate_1`, `_2`,
  `TireReinflateTimeItemData`) cut the time by `TireReinflateTimeScalarReduction` 0.4
  and 0.8. The base time wasn't found in any ebx (a search of every one for
  "inflat").
- **The sound** (worked out 2026-12-08; `frostbite::burst_sound` reads it): the
  `SoundPatchAsset` `audio/cars/tires/1_hashtag/flat/wheel_burstandreinflate`, as
  `wheel_burstandreinflate_config_racer` configures it (`…_config_cop` too, for the
  cops). Two samplers, each fed its wave by an asset parameter, each started by its own
  event once (not looping): the start event plays the deflate, `audio/cars/spikestrip/
  spikestrip_deflate` (5 stereo variations, `NewWaveSelectionBehaviorTypeRandom` with
  `HistoryEntryCount` 1: none twice running); a second event the reinflate,
  `…/flat/spikestrip_tirereinflate` (one). Each sampler's amplitude is a dB-to-linear
  transform of a public parameter, its pitch a uniform random number generator, drawn
  on the sampler's trigger, between two more. By name hash: the deflate's asset
  4041534980, decibels 3895792057 (configured 0), pitch 202583716 to 202583482 (1 to
  1.2); the reinflate's asset 406520885, decibels 30857425 (−3), pitch 120981452 to
  120981714 (1 to 1.2). A cone output carries an attenuation curve (the player's own
  car is heard at none).
- **The wheel on its rim**: each car's tyres are fitted to its rims (`RimsItemData`'s
  diameter, see "Cars"); a burst tyre's wheel is taken to sink by most of the sidewall
  between them, the data giving no flat tyre's shape.
- **Elsewhere**: each car's `FxComponentData` names a `TireBurstEffect`
  (`fx/nfs16/car/collisions/fx_spikestrip_hit`) and
  `SpeedScalarForFrontWheelTireBurstEffects` (0.8); the chase camera shakes (see
  "The chase camera's shake"); the spike strip prop
  (`prop_metalspikes_01`) is a static mesh, about 0.97 m wide and 0.28 m high.

## The chase camera's shake

Worked out 2026-12-09; `frostbite::camera_shake` reads it. The race chase camera
(`race/cameras/racechasecameraprefabplb`) places the logic prefab
`race/cameras/subbehaviours/chasecamera_bursttiresshake`, wiring its four
`RaceWheelComponentProxyData`s' `OnBurstTire` events to the prefab's one input event
(also `OnBurstTire`) and its camera mode to the prefab's input link `Noise`. Field and
event ids are name hashes (see "Ebx"); these were matched: `Output` −1399230854, `Input`
214522259, `Scale` 231223453, `Value` 225375086, `Condition` 1800624758, `DeltaTime`
−87597624, `Noise` 215807163, `Out` 193453899, `In` 5862146, `Restart` 1303794898,
`SetTrue` −1541066415, `SetFalse` 668205626, `OnBurstTire` 81655212.

- **The wiring**: the input event goes into an `EventGateEntityData` (open by default,
  closed by nothing); its `Out` sets a `BoolEntityData` true, restarts a
  `DelayEntityData` (`Delay` 0.1 s, `RemoveDuplicateEvents`) whose `Out` sets it false,
  and sends one more event, 1407708511 (unnamed), to the damper. The bool's `Value` is
  a `ConditionalFloatEntityData`'s `Condition` (1 if true, 0 if false); its `Output` is
  a `CinebotDamperEntityData`'s `Input` (`DampTime` 0.05 s,
  `DeadZoneTimeThreshold` 0.1333, `MaxVelocity` 0), fed the interface's `DeltaTime`; the
  damper's `Output` is the `Scale` of a `NoiseControllerEntityData` on
  `CINEBOT_NOISE_PARAM_TARGET`: `Magnitude` 0.2, 0.2, 0.2, `Frequency` 30, `Octaves` 1,
  `Roughness` 0.01, `Delay` 0, `Duration` 0, `CurveDampingTime` 0.
- **What it does**, as nfsh reads it: a burst holds the shake on for 0.1 s after the
  last burst, its scale eased to 1 and back by the damper's 0.05 s; the noise moves the
  camera's target by up to 0.2 m on each axis at 30 Hz. Neither the noise's shape nor
  its units are in the data: nfsh takes a smooth gradient noise and metres.

## The cops' radio

Worked out 2026-12-08 from the data (Heat isn't run); `frostbite::cop_radio` reads it.
The police voice-over is a BoxOffice sentence system under `audio/vo/cops/`:

- **Events**: `ctxtfiles/cops_sentences` (a `SentenceDatabase`) has 118 `SentenceEvent`s,
  each named (`ROADBLOCK_SPIKE_STRIPS_HIT`) with its `SentencePlayerParameter`s
  (`ParamName`, `NameHash` the ebx name hash). `ctxtfiles/cops_sentenceinputevents`
  describes each parameter (`BoxOfficeParameterDescription`): `day_or_night` takes 1
  `NIGHT` or 2 `DAY` (0 `invalid`); `patrol_car_ID`, `city` and the rest are plain ints,
  default 0.
- **Sentences**: each language's `ctxtfiles/<l>/cops_<l>` (`en/cops_en`) holds a
  `SentenceGroupEventData` per event (its `SentenceEvent` the database's), whose
  `Sentences` are `Sentence`s (`Probability`, `Priority`: 100 and 1 for every roadblock
  one) whose `Phrases` play in order, each a `Phrase` naming its wave asset (`NewWave`),
  the parameters it is selected by, and a `PlaybackMessage` (`PursuitRadioOn` at 75%,
  `PursuitRadioOff` at 95%). The roadblock events: `ROADBLOCK_{STATIC,PROPS,SPIKE_STRIPS}_
  SETUP` (dispatch's line, `bcontrol_roadblock_*_setup_city` or `…_highway_patrol`, by
  `city`; half the sentences add a unit's `bgeneric_confirmation` after a second's
  silence), `…_HIT` (props: `…_HIT_SLOWED` and `…_HIT_STILL_GOING`; half add dispatch's
  `bcontrol_generic_confirmation`), `…_AVOIDED`, `ROADBLOCK_STATIC_SETUP_ADDITIONAL` and
  `ROADBLOCK_SPIKE_STRIPS_HIT_LOUDHAILER` (`btarget_on_rims` through the loudhailer).
  Every sentence starts with `silence_500ms`, a wave asset of its own.
- **A wave asset's lines**: a `LocalizedWaveAsset` (`content/broadblock_spike_strips_hit`;
  English at `content/`, the others under `content/<l>/`) with one chunk, mono EA layer
  3 at 48 kHz: its lines' SPS streams back to back (header, data and end blocks each),
  13 to 89 of them, a line each of 1 to 5 s. `ControlParameterCount` and
  `SelectionParameterCount` 2.
- **Its res** of the same name, a little-endian sound bank (`SBle`, its size, then
  datasets tagged `TESD`, offsets from the file's start): a dataset's row count is at
  +0x38, its field count (u16) +0x3C, level count (u16) +0x3E, field records' offset
  (u16, from the dataset) +0x40, level records' +0x42, key records' (u32) +0x44. A
  24-byte field record: name hash, type (top byte the width: 1, 2 or 4), a constant, 0,
  where its column is stored (0: not stored). One dataset is the stream table (a row per
  line in chunk order; field 0xE8E591DD its byte offset in the chunk); another the
  selection, rows sorted by key, whose field 0x6AC4E4EA is each row's stream (not stored
  with type 0x00010102: row k is stream k).
- **The selection's levels** (32 bytes each: the bounds' offset, 4 words, a word, its
  first key and key count packed as count << 24 | first) are tried in order: the full key,
  then one key fewer, down to a catch-all. A key record (24 bytes): name hash, how many
  values, the first value, the last. A level's groups are its keys' combinations, the
  last key varying fastest; its bounds (a byte each under 256 rows) give each group's
  first row and end with the row count; no bounds, every group has the word at +0x18
  rows. A unit's lines: an unnamed key 0xE6CEA7B7 (one value, 0), `patrol_car_ID` (4
  values from 1) and `day_or_night` (2 from 1): `broadblock_spike_strips_hit`'s bounds
  0, 10, 19, 32, 42, 53, 62, 65, 77, car 1's 10 night lines then its 9 day ones. A
  dispatch line's keys: that one, `city` (1 the city, 2 the highway patrol: each
  setup wave asset holds one) and `day_or_night`.
- **Keys through a table** (worked out 2026-12-09): a key record whose count has its top
  byte set (`0x0400000F`) takes the low 24 bits' number of values through a table: the
  record's fourth word is its last value, its fifth the table's offset (from the file's
  start), and the top byte the entries' width (1, 2 or 4 bytes). Each entry is a value
  less the first value (the record's third word), rising from 0 to the last: a value's
  group is its place in the table. `direction_of_travel` (width 1): `_st` banks take
  east and west (entries 0 and 2 from 2), `_th` banks north and south, the words' own
  endings. `district_ID` (18, or 16 and 17 in some banks) and `location_ID` (15), width
  4, take voice-over tags' `HashId`s (Where the radio says the player is); `road_ID`
  takes 15 or 16 of the `RoadVoiceOverTag`s, which carry no `HashId` (a `CategoryHash`
  only, nothing found placing them), `vehicle_ID` 98 cars (The car the radio names). A patrol car key may go
  through one too (`bescaped_escape_point_direction_th_high`, 3 of the 4). Such a
  level's groups may outnumber its rows (4 cars × 15 locations over 37 rows), the empty
  ones repeating a bound. The unnamed key's one value is 0 in English's banks, 2 in some
  other languages'. The record's sixth word (differing by level) isn't followed.
- **One partition for every language**: a line's `LocalizedWaveAsset`s in each language
  share their partition GUID, so the GUID a phrase imports names any language's copy
  (`content/de/bbusted` from `en/cops_en`); the language's own is found by path.
- **The pursuit's events** (worked out 2026-12-08): `PURSUIT_START_GENERIC` (19
  sentences: the unit's throw, dispatch's response and the unit's call, then dispatch's
  day line, or the night's shorter sentence with `bcontrol_pursuit_start_generic_night`;
  the others add the direction and location, street or district, or the car's make),
  `PURSUIT_START_AFTER_SEARCH` (`bfound_generic`, dispatch's reply or a heading),
  `SEARCH_STARTED` (`bsearch_started_generic`, or where the player was lost),
  `BUSTED_GENERIC` (the loudhailer: `bloudhailer_open`, `bbusted`, `bloudhailer_close`,
  the clicks at 44.1 kHz), `ESCAPED_GENERIC` (dispatch calling it off, a unit's reply;
  day and night lines), `PATROL_CAR_ARRIVED`, `PATROL_CAR_DISABLED` (a dispatch
  confirmation half the time), `HELICOPTER_DISPATCHED` (keyed by `lead_unit_ID`, 4
  values), `HELICOPTER_ARRIVES` and `HELICOPTER_DEPARTS` (one voice).
- **The pursuit's later moments** (worked out 2026-12-09): `BUSTING` (`bbusting`),
  `BUSTING_FAILED` (`bbusting_failed_p1`, then dispatch's
  `bcontrol_busting_failed_generic` by `day_or_night`), `ESCALATION` (`bescalation`
  through the loudhailer), the collisions `COLLISION_COP_HEAD_ON`, `_COP_SIDE`,
  `_PLAYER_TO_COP_AGGRESSION` (each with dispatch's `bcollision_control_confirmation`
  30 times in 130) and `_COP_TO_PLAYER_AGGRESSION`, `COLLISION_HEALTH_LOW_COP` (keyed
  by the car alone): a unit's lines, by `patrol_car_ID` and `day_or_night`. `LOST_PC`
  has three sentences, `blost_generic`, `blost_fall_behind_out` and `blost_take_out`;
  the last two's banks add `lost_reason` (a plain int parameter, no enum names), one
  value each: 1 for falling behind, 2 for taken out. Given 0, only the generic one is
  found at its first level. `RAM_ATTEMPT_*`, `PIT_ATTEMPT_STARTED`,
  `SIDE_SLAM_ATTEMPT_FINISHED` and the others are lines for cop tactics nfsh's cops
  don't use; `BUSTING_FAILED_LOCATION_UPDATE_P2` names the place (Where the radio says
  the player is).

## Where the radio says the player is

Worked out 2026-12-09 from the data (Heat isn't run); `frostbite::places` reads it.

- **The sentences**: `PURSUIT_START_GENERIC`'s day sentences after the generic two add
  dispatch's `bcontrol_pursuit_start_location_request`, then the unit's heading
  (`bpursuit_start_direction_{st,th}[_high]`) and its location or district
  (`bpursuit_start_{location,district}_…`, the same half), and half of those add the
  car's make (The car the radio names); by night the generic one, or the make alone. `BUSTING_FAILED_LOCATION_UPDATE_P1` is the unit's `bbusting_failed_p1`; `…_P2`
  dispatch's `bcontrol_busting_failed_unit`, the unit's `bnow_heading_direction_…` and
  location or district, then dispatch repeating them (`bcontrol_location_update_
  direction_…`, `bcontrol_pursuit_start_{location,district}_…`) or confirming.
  `PURSUIT_START_AFTER_SEARCH`, `SEARCH_STARTED` (`bescaped_escape_point_direction_…`,
  `bsearch_started_district`) and `LOCATION_UPDATE_REQUEST` name them likewise; the
  street sentences take `road_ID`, the car's `vehicle_ID`.
- **The tags**: `gameplay/world/voiceovertags/` holds 18 `district_*_vo`, 15
  `location_*_vo` (`VoiceOverTag`, `HashId` the value the keys take: Rockview Light
  0x00182F39 to Hawking Spaceport 0x7F17F966, a location bank's first and last) and 16
  `road_*_vo` (`RoadVoiceOverTag`, no `HashId`).
- **The places**: `levels/mainlevel/spatialdistricts_schematic` and
  `…/spatiallocations_schematic` hold a `RaceVoiceOverLocationEntityData` each
  (`VoiceOverTag`, `LocationType` `RaceVoiceOverLocationType_District` or `_Location`,
  `PerimeterSize` 50), no transform; `…/spatialdistricts` and `…/spatiallocations` a
  `RaceVolumeVectorShapeData` each (`Points`, a closed outline in world x, z at a
  constant y; `OffsetY`, `Height`, `ConvexPolygons` its pieces; a district's
  `DistrictTag` the collectibles' `UniqueTag`, `d1_z2_downtownpalmcity`). The sub-world
  `levels/mainlevel/world_spatialdistricts` joins them: its `LinkConnections` run from
  each voice-over entity to its shape, and from two
  `WorldPositionToDistrictEntityData`s to every district's. The map's labels (`MapBasicPoiEntityData`, `ID_DOWNTOWN_PALM_CITY`) sit
  inside their districts. nfsh takes a point inside an outline, else within its
  perimeter of the nearest, as in it.
- **The compass** (corrected 2026-12-09): north is -z, east +x, south +z, west -x, by
  the freeway signs. `worldassets_hashtag/common/freeway/directions/sgn_brk_fw_i18_north_ahead`
  and its like (I-18 and I-34, each way, `_ahead`, `_left`, `_right`) show their front on
  their own +x (the posts stand at -x), so traffic meets them driving along their -x. Over
  the 106 `_ahead` signs the zones place, that is on average a bearing (from +z towards +x)
  of 170° for north, 88° for east, 328° for south and 276° for west. The 168 `_left` and
  `_right` signs agree within 26° once turned a quarter, in a right-handed space only.
  It was first read as east at +z and north at -x, from the districts' names and a world
  taken as left-handed.

## The car the radio names

Worked out 2026-12-09 from the data (Heat isn't run); `frostbite::vehicle::voice_label`
reads it.

- **The sentences**: by day, eight of `PURSUIT_START_GENERIC`'s place sentences go on
  after the heading and place with dispatch's `bcontrol_vehicle_request` and the
  unit's `vpursuit_start_vehicle`, then dispatch's generic line; by night one sentence
  is `bpursuit_start_generic`, the request, the make and
  `bcontrol_pursuit_start_generic_night`. `vpursuit_start_vehicle` is keyed by the
  unnamed key, `patrol_car_ID`, `vehicle_ID` (98 values through a table) and
  `day_or_night`.
- **The car's label**: a car's vehicle partition (`vehicles/player/<car>/<car>`) has
  its `RaceVehicleEntityData`'s `VoiceOverInfo` an `EntityVoiceOverInfo` whose
  `Labels` import one `VoiceOverLabel` of `audio/vo/vo_system_hp2` (102 of them:
  `NameHash`, `Name`: `BMW_M3`, `Nissan_GT_R`, `Nissan_GT_R_Nismo`); bikes and the
  helicopter have none. `NameHash` is the Frostbite name hash of `Name` (`ebx::name_hash`).
- **The table**: `vehicle_ID`'s entries are the labels' `NameHash`es with the top bit
  clear (`& 0x7FFFFFFF`). 96 of the 102 labels are in it; `BMW_X6`, `Jaguar_F_Type_R`,
  `MercedesBenz_AMG_GT`, `Nissan_GT_R`, `Nissan_370z_Nismo` and `UNUSED` aren't, and
  its two other entries are the hashes of `BMW_X6M` and `Jaguar_F_Type`, names no label
  has.

## Day and night

Worked out 2026-12-07; `frostbite::daynight` reads the day. Heat runs no 24-hour clock:

- **Night is a mode**, entered from the garage (`gameplay/daynight/*`: `daycontext`,
  `nightcontext`, `gotodaystate`, the `daynightstatemachine`), not reached by time.
- **The day's look**: `gameplay/daynight/presentation/daynighttimeselector`, a logic
  prefab. A `MathEntityData` turns the tweakable `gameplay/daynight/
  timeofday_changerateminutes` (`TweakableVarAsset`, `DefaultValue` "120", an int) into
  seconds (× 60) for two looping `DelayEntityData`s; each firing triggers a
  `RandomMultiEventEntityData` (weights 33, 33, 34; `UniformDistribution`,
  `DisableOutputOnTrigger` and `ResetOutputsWhenAllHasTriggered` true: no output fires
  twice until all have). Its event connections wire `Out0`, `Out1`, `Out2` (event ids
  are the name hash, `ebx::name_hash`) to `Select6`, `Select10`, `Select11` of a
  12-input `SelectIntEntityData`, whose `SelectedIndex` goes out through the
  `DayNightTimeOfDayControl` feature. A 6-input selector beside it is always set to
  `Select5` (not followed).
- **The index names a database**: `levels/mainlevel/timeofday_databases_schematic`'s
  `SelectEventEntityData` `Events`: Day1, Day2, Day3, Night1, Night2, Night3, Day4 to
  Day9. Each is a sublevel `levels/mainlevel/tod_<name>` importing a radiosity bake and
  its visual environments. Day1 to Day4 are midday (`day_02v03_neutral_ve`; dry, rain,
  post-rain, all three), Day5 to Day8 the low sun (`day_05_morning_neutral_ve`, the
  sunset bakes; the same four), Day9 overcast (`day_04_overcast_neutral_ve`, rain and
  post-rain), Night1 to Night3 tealnight (rain, post-rain, all). So the day picks Day4,
  Day8 and Day9: midday, low sun and overcast, each with its weather variants.
- **Not found**: how long a change of database takes to blend.

## Weather

Worked out 2026-12-12; `frostbite::weather` reads it. The open world's weather is a logic
prefab, `gameplay/daynight/presentation/alldriveweathercontroller`, driving two state
machines (`StateMachineDeclaration`s, their states, events and transitions by name):

- **Rain** (`weather/rainstatemachine`): NoRain, Drizzle, Rain, DownPour. Inputs
  IncreaseRain (a step up; none past DownPour), MaxIncreaseRain (to DownPour),
  DecreaseRain (a step down), RemoveRain (to NoRain); each state's `OnEnterEvent` is its name.
- **Wetness** (`weather/wetnessstatemachine`): Dry, LightWet, MediumWet, Soaked. Inputs
  DrizzleAdd, RainAdd, DownPourAdd and SunnyTick: from Dry they go to LightWet, MediumWet,
  Soaked and stay; from LightWet to MediumWet, Soaked, Soaked and Dry; from MediumWet stay,
  Soaked, Soaked, LightWet; from Soaked stay, except SunnyTick to MediumWet.
- **The rolls**: a looping `DelayEntityData` (auto-start) fires every
  `SelectFloatEntityData` "QuickUpdate"/"SlowUpdate" seconds, chosen by the rain's state:
  while NoRain a `RandomFloatEntityData` between the tweakables
  `gameplay/daynight/weather_changeratesecondsmin` and `max` (60, 300), else
  `weather_rainchangerate` (30). Each firing triggers a `RandomMultiEventEntityData`
  (weights 50, 50): `Out0` sends RemoveRain, `Out1` a second one (weights 25, 50), whose
  `Out0` sends IncreaseRain and `Out1` MaxIncreaseRain. DecreaseRain is never sent. A
  console command `SwitchWeather` fires the rolls too; another 4-way roll (25 each) picks
  the wind (NoWind 1.5, LowWind 4.5, HighWind 10.5, StormWind 15).
- **The water**: the rain's state goes through a `SelectIntEntityData` (index 0 to 3) whose
  change resets a delay and fires another at once; that one sends the wetness its rain's
  event (NoRain SunnyTick, Drizzle DrizzleAdd, Rain RainAdd, DownPour DownPourAdd) and sets
  the first delay, which sends it again after its rain's wait (a selector: Dry 180,
  Drizzle 10, Rain 20, Downpour 10, DryNight 480 s, the last unused). A change of rain, at
  once and once again later; nothing more until the next change.
- **The amounts**: the interface's float fields feed selectors by input name (the
  `PropertyConnection`'s `TargetFieldId` is the input name's hash): the rain Dry 0,
  Drizzle 0.3, Rain 0.7, Downpour 1; the wetness Dry 0, LightWet 0.3, MediumWet 0.7,
  Soaked 1; the fog by the rain NoFog 0, LightFog 0.3, ThickFog 0.7. Each goes out
  through a `SyncedFloatEntityData` and a `FloatInterpolatorEntityData` (rain 5 s, the
  others 10 s, `PropertyInterpolationMode_EaseIn`) to the interface.
- **The look**: each time of day has `_wetness_dry`, `_wetness_rain`, `_wetness_postrain`
  (and `_dynamic`) visual environments, priority 30, of `ShaderParamsComponentData`
  (`IsRaining`; `Smoothness_` 0 dry, 0.45 in rain, 0.9 after; `WaterCycle` 0, 1, 1.3), a
  `TonemapComponentData` EV of 13.75 in rain, and `EmitterParamGlobalComponentData`s
  (the rain's particle parameters, their names in `globals/effects/globaleffectparameterlist`).
- **How the look is laid** (worked out 2026-12-13, `lighting::RAIN_LOOKS`, `weather::Weather::look`):
  the controller's eased amounts leave through the feature `robotofeatures/daynightweather`
  (property channels `Rain`, `Wetness`, `Fog`, `Wind`, `WindStrength`) into
  `levels/mainlevel/timeofday_databases`. There `Rain` meets a `CompareFloatEntityData`
  (B 0.1) whose `AGreaterThanB`/`ALessThanB` set and clear a `BoolEntityData`, passed to every
  `tod_<name>` sublevel. In each (read in `tod_day9` and `tod_day09_schematic`) a
  `CompareBoolEntityData` on it opens one of two `EventGateEntityData`s: raining plays an
  onset timeline (`PlaybackRate` 0.03; its `Rain` track 0 to 1.0167, 1 by 2.2833), whose
  end plays a looping hold (1 throughout); dry plays the drying (0.06; 1 at 6.3667, 0 by
  8.05). A `FloatHubEntityData` takes the three tracks to the rain look's
  `VisualEnvironmentReferenceObjectData` `Visibility`; the drying also brings the post-rain
  look in (0 at 7, 1 by 8.98), and other tracks build the `WaterCycle` vector both get: its
  x 1.2 to 1 over the onset, 1 while it rains, 1 to 1.2 over the drying (7 to 8.983), then
  1.2 to its end at 14 (read 2026-12-23). So
  the look takes about 34 s to start, 42 s to come in, and 28 s to go. `Wetness` and `Fog`
  go only to the debug sublevel's on-screen values.
- **What the look changes**: a rain look is blended in `Lerp` over the database's neutral and
  post effects, and only the fields its components list count. By day (midday, low sun,
  overcast) that is the shader values above, `GaussianSharpness` and the wind, and `EV`
  13.75, which does nothing: every look runs automatic exposure (`AutomaticExposure`,
  `ClampEV`, `MinEV` to `MaxEV`) and the midday post effects already set the same `EV`. No
  day's sky, sun, light or fog changes in rain. The night's (`twilight_02_wetness_rain_ve`)
  also sets its fog: `Start` 25 m, `End` 400 m (from 50 and 3,200), its `Curve`, and the
  height fog's `HeightFogVisibilityRange` 2,500 m (from 5,500), the height fog left on.
- **Effects**: the rain emitters (`fx/nfs20/weather/emitters/eg_screen_rain_*`), the wet
  kick-up (`fx/nfs20/car/wheel/emitters/eg_car_kickup_asphalt_wet_*`), the cars' sparks
  (`fx/nfs18/car/collision/emitters/em_car_col_swsparks_spray_01_*`) and the tyre smoke
  vanity items (`items/vanityitems/tiresmokeitems/*`) are emitter graphs, not read.

## Racing AI

Worked out 2026-12-07; `frostbite::pacing` reads the pacing. Heat's AI racers' tuning is
in `gameplay/ai/`:

- **Which**: a race's AI racers spawn from `gameplay/ai/robotoeventaisetup_racer`
  (`AiSpawnEntityData`, `DifficultyLevel` 1, `ChooseMatchingPerformanceTier` false,
  cars from `vehicles/vehicletags/racervehicletag`). Three pacing traits exist,
  `roboto_pacingtraiteasyracer`, `…mediumracer`, `…hardracer`; level 1 is read as medium
  (nothing names the level-to-trait link). `robotoperformancetier_racer` maps the
  `perf110` to `perf400` vehicle tags to performance tiers 1.1 to 4.0.
- **`PacingTrait`** (the catch-up): curves by pace, each a `Vec3` array of two header
  entries ((0, 0, 1), then (1, max, key count)) and the keys (pace, scale, slope).
  Medium: `CurveTakingSkillPacingScaleCurve` 0.8 at pace 0 to 0.95 at 1,
  `TopSpeedPacingScaleCurve` 0.8 to 1.0, `ThrottlePacingScaleCurve`,
  `NOSStrengthPacingScaleCurve`, `NOSRebuildPacingCurve` and
  `RailingSpeedPacingScaleCurve` flat at 1. Easy: bends 0.4 to 0.8, top speed 0.7 to 0.9.
  Hard: all flat at 1, NOS strength and rebuild header max 3. The slopes as written
  (medium bends ±0.9, easy ±2.42) overshoot the keys in a Hermite reading, so the
  shape between keys isn't settled. The speed scales by where the AI and its target are
  against the human (`Ai{Ahead,Behind}OfHumanAndTarget{Ahead,Behind}OfHumanBaseSpeedScaleFactor`:
  1.02 with the target ahead of the human, 0.98 behind), `…ScaleFactor` 0.1 each,
  `HumanOffsetToPaceAgainst` 15, `HumanDetectionRange` 200, the `…MinPacing…Factor`s 0
  (0.75 in the plain `gameplay/ai/pacingtrait`, whose curves are empty).
- **`RacingTrait`** (`gameplay/ai/racingtrait`): `AbsoluteMaxSpeed` 1000,
  `RaceLineSkill` 0.5, `UseDriftTurning` true; cops have `copracingtrait` and its
  medium and hard variants.
- **Not found**: the grip or braking an AI racer plans bends on, a racing line; a
  search of `gameplay/*` for "rubber" finds nothing.

## Damage

Worked out 2026-12-05; `frostbite::damage` reads it. A car is worn by blows read off a
damage graph and wrecked when its health profile's health is used up.

- **Health**: a `RaceVehicleHealthProfileConfigData` (`vehicles/tuning/defaulttuning/
  *healthprofile`) lists `Segments`, each with a `Size`; the health is their sum.
  `cophealthprofile` (the Crown Vic, read by name) 35, `copdodgechargerhealthprofile`
  40, `copcorvettegshealthprofile` 40, `coprecklesshealthprofile` three of 15.
  `MinimumGameplayDamageToCount` is 1. Its `CrashingRulesData`
  (`copcrashingrules`) has its world-damage rule `Disabled`, with no damage rules.
- **The damage graph**: a `RaceVehicleDamageGraphConfigData`
  (`policedefaultdamagegraphconfig` for cops, `defaultdamagegraphconfig`) holds a curve
  for each kind of blow: `RearEndVictim`, `RearEndInstigator`, `FrontSmash`,
  `TBoneVictim`, `TBoneInstigator`, `General`, `SideSlam` and `WorldDamage`, each a
  `Vec3` array. Its first value is `(0, 0, 1)`; the second holds the speed scale (110
  for a victim's curves, 240 for an instigator's and the head-on, 180 for the general
  and world), the damage scale (51; 1 for the general curve, 50 for the world) and the
  number of points (8); then the points, a speed and a damage as fractions of the
  scales and a third value read as a smoothing term. The speed scale is read as km/h of
  closing speed. The police side slam: nothing below about 15 km/h, about 15 up to 55
  km/h, all 51 above, so a hard hit wrecks a cop at once. Also `WorldDamageStrength`
  (50), `VelocityForFullDamage` (1) and `MinTimeBetweenHitsWithSameEntity` (0.7 s for the
  police, 1.4 by default).

## UI fonts

Worked out 2026-12-04; `frostbite::font` reads it. Heat's UI text is set in DIN Pro
Condensed, in three faces (black, black italic, medium), under `ui/fonts/`:

- **`ui/fonts/<face>/<face>-ttf`** (`DINPro-Cond-Black-TTF`), a `RimeTtfAsset`:
  `FontFamilyName` (`DINPro-CondBlack`), `Italic` and `Bold` false, and `FontResource`,
  a res (type hash `063994c5`, its meta all zero, named as the ebx) that is the TrueType
  file itself, unchanged: version 1.0 (`00 01 00 00`), 14 tables (106,088 bytes for the
  black face). Its digits are tabular.
- **`ui/fonts/<face>/cond-black-m`** and the other sizes (`xs` to `xxxl`, `chat`), each a
  `RimeFontStyle`: a colour, and a `FontLookup` per language naming the TTF asset to
  use; `LanguageOverrides` change the point size for some (Arabic, 32 points for `m`).
- **Other languages' faces** merge DIN with another font into one file
  (`ui/fonts/traditionalchinese/dinpro-condblack+ar_heiti2_bold_b5`, 4.2 MB;
  `ui/fonts/arabic/lotus-bold+dinpro-condblack`).
- **The styles** (19): `PointSize` 18 to 396, `LetterSpacing` 0 but in 2 (1), `LineHeight` 0
  but in 1 (20), no `Capitalization` or `Decoration` in any. `ui/fonts/fontconfiguration` has
  `FontDpiScale` 1. `eurostile-bold-extended` (the speedometer's) is a fourth face.
- **`ui/fonts/effects/*`** (and `ui/fonts/lightglownospacing`), each a `RimeFontEffect` whose
  `EffectScript` is EAText's effect language, a command a line, run once for each glyph. EA
  published EAText with EAWebKit under a BSD licence (`EATextEffects.h` and `.cpp`), and Heat's
  executable holds the same command names. Its header gives them as: `SetGlyphColor` ARGB;
  `SetGlyphOffset` x, y; `SetGlyphHSpace` pixels added left, right; `SetGlyphSmooth` 0 or 1;
  `SetGlyphBrush` shape (0 round, 1 square), size, hardness, opacity; `DrawGlyph` and
  `DrawGlyphSmearOutline` (with the brush); `ApplyBoxBlur` radius, gain, passes; `ApplyCurve`
  type (j darkens the dark, f lightens), strength; `Merge` puts the layer on the result,
  `Clear` empties it. All arguments
  but the brush's last two, the blur's first two and the curve's strength (unused) are read as
  whole numbers, so Heat's offsets of 1.5 are 1 and its brush of 3.7 is 3; a colour with no
  opacity is opaque; and the curves (0, 3 and `j`) are all the `j` one. `render/src/text_effect.rs`
  is the arithmetic. EAText sizes a font by its em at the display's DPI, takes the ascent and
  descent from the face, sets a line's baseline its (rounded down) ascent below its top, and
  lines the ascent and descent (each rounded away from the baseline) apart.
- **Where the texts sit**: of the 1,421, vertically 1,295 `Center`, 70 `Top`, 34 `Bottom`, 19
  `GlyphTop`, 6 `Baseline`; 5 parse markup. Fits: `Overflow` 954, `GrowField` 147,
  `ProportionalSquash` 97, `WordWrapOverflow` 65, `WordWrapGrowField` 60, `Squash` 35,
  `AutoScroll` 33, `Clip` 24, `WordWrapClip` 8, `Truncate` 1.
- **What the texts ask for**: of 1,421 labels and text fields, 253 are left, centre, `Overflow`
  with no effect; 378 have an `ID_...` string, 872 are empty until logic sets them. Fits met:
  all of `RimeTextFit`. The commonest effects are `dropshadow` and `psychromatic_aberration`.
- `systems/debugrenderer/font` and `systems/postprocess/minifont` are the engine's own
  debug fonts, not the HUD's.

## Rime widgets

Worked out 2026-12-28 on the partitions in `ui/`'s folders but the textures (the counts
below are theirs). Heat's screens are `RimeWidgetBlueprint` partitions, 973 of them with the
14 directly in `ui/`, each holding one widget. `rime.rs` and `rime_timeline.rs` read them all
(6,893 elements); `nfsh ui STORE NAME` prints one, and with `SECONDS PNG` draws it. The blueprint is always instance 0:

- **`Object`**: the widget's own entity, a `RimeWidgetEntityData` (497) or one of about 60
  types ending in `WidgetData` (`MenuWidgetData`, 119): `Width`, `Height` (in a 1920 × 1080
  screen's units), `Layers` and `Components`, its logic entities (about 400 types).
- **A layer** (`RimeLayerEntityData`): `Visible` and `Elements`. From there the elements are a
  strict tree: each of the 6,837 is listed by exactly one layer or parent (`Elements`, or
  `Masks` in a masking container).
- **`PropertyConnections`, `LinkConnections`, `EventConnections`**: `Source` and `Target`
  instances (never an import; two links have a null end) with a field, link or event id each.
- **`Interface`** (`InterfaceDescriptorData`, may be null): what the widget offers its user:
  `Fields` (`Id` and a default, `BoxedValue`, else the text `Value`), events and links.
  Boxed defaults are also structs: `Vec3` (89), `Vec2`, `LinearTransform`,
  `RimeAxisLayoutData`.

**An id is the ebx name hash** (33, xor) of the field's or event's name, as an int32:
901540267 `Visible`, -2024647575 `Transform`, 205677681 `Alpha`, 212387320 `Color`, 2089309304
`Text`, 602890055 `LocalizedText`, 230748069 `Start`, 5862146 `In`, 193453899 `Out`.

**Every element** has:

- `HorizontalLayout`, `VerticalLayout` (`RimeAxisLayoutData`): `AnchorStart` and `AnchorEnd`
  (0 to 1 of the parent), `OffsetStart`, `OffsetEnd`, `SizingPivot`, `SizingWeight`; `Width`,
  `Height`, `FitWidthToContent`, `FitHeightToContent`. `RtlAlternativeLayout` is null or a
  `RimeOptionalLayoutData` with the two axes for a right-to-left language.
- `Transform` round `TransformPivot`, `BlendMode`, `Alpha`, `Visible`, `InstanceName`. A
  `RimeWidgetReferenceElementData` has `BlueprintTransform` instead, and no blend mode.
- `ColorValue` (`ColorListValue`): `RawColor`, or the entry `SelectedColorId` of
  `AccessibleAsset`, an `AccessibleColorListAsset` (`ui/core/colors/*`, `DefaultColorValue`
  and one for each kind of colour blindness). About 45 have
  `Asset` instead, a list of the same kind (`genericmenucolors`, `hudcolors`). 43 select an
  id the list they name doesn't have (two of the seven ids are in `robotouicolors`, five in
  no list): nfsh gives them their `RawColor`, which Heat running hasn't confirmed.
  `Color` is 1 but on letterboxes, where it is the bars' colour.

**Layout** (worked out 2026-12-29 from all 6,893 elements' values; Heat running hasn't
confirmed it). Along each axis, of a parent `P` long:

- The offsets are margins, inward from both ends: the span is `AnchorStart * P + OffsetStart`
  to `AnchorEnd * P - OffsetEnd`. Where the anchors are equal the two offsets are always
  opposite, which moves the element by `OffsetStart`. Stretched elements whose stored size is
  up to date fit it exactly (parent 334, offsets 48 and 0, size 286; 139, 2 and 75, 62; 300,
  -50 and -50, 400).
- `SizingWeight` is 1 where the anchors are equal: the element is its `Width` or `Height`
  long, `SizingPivot` of it before the same share of the span. It is 0 where they differ:
  the element fills the span, and its stored size is stale (often the default 256).
- `Transform` is then applied about `TransformPivot`, a share of the element's own size.
- `UvRect` is two corners (x, y, then z, w), not a corner and a size: an element's proportions
  match its texture's by the corners alone, and 1 to 0 flips it. Past 1 the texture repeats
  where its address mode is `Wrap`. Only `ResizeMode` `Custom` uses it: 202 of the 203
  `Custom` textures set one; the 13 `Fit` ones that aren't 0 to 1 all hold the same leftover
  (0, 0.3, 0.95, 0.6), and one of 968 `Stretch` ones differs.
- **Fit to content**: a container is the least length that holds every child where its anchor
  puts it. For a child `s` long at anchor `a`, pivot `p` and offset `o`: `a * P >= p * s - o`
  and `(1 - a) * P >= o + (1 - p) * s`, a side with nothing to multiply left out. It gives
  the stored sizes that are up to date: 884 (three of 292 at -296, 0 and 296 round the
  middle), 50 (24 long at 25, and 50 round the middle), 48 (32 at 16), 100 (100 long, and
  another 36 past the end). A texture fitted to its content is its own size.
- **A stack** places its children one after another from the **last** listed, by their lengths
  and `ItemSpacing`: numbered items are listed downwards (`Button4` to `Button1`, whose old
  offsets are 210 to 0; `Star 3` to `Star 1`), headings after what they head. `Equally` gives
  each the same length: the three star bars, 25 long in the file, then make one bar as wide as
  their stack. `Wrap` begins a new line, `WrapSpacing` on, where the next doesn't fit. The
  children's offsets along it are leftovers (a popup's four items, each 256 long, have 0, 70, 140 and
  210). Across it each keeps its own layout. Nearly all have no size or space distribution.
- A fill's layer is tinted by the element's colour and opacity: `ui/common/texturedsolidfill`,
  the commonest, is one white layer, and its elements hold the colour.
- **A menu's list or grid** needs no such rule: each `LayoutItemElementData` has its own
  offset (0, 90, 180, ...), so it lays out as a container.
- Elements draw in the order listed, the last on top: the speedometer's shadow labels (`Z`)
  come before the labels they are under.
- Colours are linear (white text's unselected grey is 0.6239604, 0.81 in sRGB).
- **A mask** (54): each of `Masks` is drawn, and its opacity, not its colour, is the mask:
  `gradient_512` is white with alpha 0 at the top to 1 at the bottom, the circles white with
  a round alpha. Nothing covered is 0. `Stencil` (50) shows its `Elements` where that
  reaches `MaskThreshold`; `Gradient` (8, all but one inverted) by how far it is from
  `GradientStart` to `GradientEnd`; `InvertMask` takes it from 1. It masks with one element,
  two in the profile pictures (one of which is hidden), and none in two, which show whole
  (inverted, nothing covered). Masks nest 3 deep at most, over every widget with those in it,
  and no nest has two whose texture isn't all white. Nearly all mask with `texturedsolidfill`, whose texture is a
  white 4 × 4, or `ui_mask_texture`, a white 16 × 16: rectangles.
- **A circular meter** (26) shows its texture, stretched over the element, in the sector of
  `MeterValue` (0 to 1) times `MaxRotationRadians` from `StartAngleRadians` round
  `RelativeCenterOfCircle` (a share of the element), y down: the speedometer's 135° and 270°
  run clockwise from its lower left to its lower right, and the police units' bar, centred 3
  widths to its right, fills upwards from 170° by 20.5°. The angles are the
  element's unit square's, not its pixels': only so does that bar, 64 × 240, fill whole. `GrowCounterClockwise` runs the other
  way (the speedometer's top of the rev bar, from 45°); `GrowBothDirections` (the level-up
  rings, -90° and 180°) that far to both sides, a whole ring at 1. All values are 0 in the
  files. Those `AllowRuntimeAngleUpdates` lets change (3) hold degrees.
- **A letterbox** (36) covers the whole frame, whatever its own size: six dialogs' dims are
  0 × 0 at the middle. `PortionToDraw` (one is driven by a property, id -39425521) is 1 on all in the files, so `TopAndBottom` and `AllSides` look alike.
- Blend modes in use: `Normal`, `Add` (444), `Multiply` (16), `Solid` (6), `HardLight` (2), and
  `Darken`, `Lighten`, `Screen` and `Subtract` once or twice each; `Overlay` and `Difference`
  never.

**A screen** (`RimeScreenData`: `ui/stretchedfullscreennosafezone`,
`ui/static/staticscreenwithsafezone`) lays its widgets out at `ScreenLayoutWidth` ×
`ScreenLayoutHeight` (1920 × 1080), `ScaleUpAndKeepAspectRatio`, and with the safe zone or not
(`LayoutWithSafeZone`).

| type | count | what it adds |
|------|------:|--------------|
| `RimeWidgetReferenceElementData` | 1,419 | `Blueprint`, another widget; `UseWidgetWidth`, `UseWidgetHeight`, `CreateWidgetOnEvent` |
| `RimeTextureElementData` | 1,335 | `Texture`, `UvRect`, `ResizeMode`, alignments, address modes, flips |
| `RimeLabelElementData` | 918 | `Text`, `FontStyle`, `FontEffect`, `TextFit`, alignments |
| `RimeFillElementData` | 865 | `FillStyle`: null, or a `RimeFillStyle` of solid, outline and texture layers |
| `RimeContainerElementData` | 775 | `Elements`, `FlowDirection` |
| `LayoutItemElementData` | 524 | `ZIndex` |
| `RimeTextFieldElementData` | 500 | a label's fields and `StringId` |
| `RimeStackContainerElementData` | 269 | `Elements`, `Orientation`, `ItemSpacing`, overflow and distributions |
| `StackPanelElementData`, `GridPanelElementData` | 70, 12 | a menu's list or grid: `Elements`, keys, wrapping, scrolling |
| `RimeMaskingContainerElementData` | 54 | `Elements`, `Masks`, `MaskThreshold`, `MaskingMode`, gradient, `InvertMask` |
| `RimeLetterBoxElementData` | 35 | `PortionToDraw`, `DrawArea` |
| `RimeCircularMeterElementData` | 26 | `Texture`, `StartAngleRadians`, `MaxRotationRadians`, `MeterValue`, `MeterType` |

Twelve more types are in one to ten places each (map drawers, tiled textures, credits, movies).

**Timelines** are of two kinds:

- A `TimelineEntityData` (`StartTime`, `EndTime` in seconds, `EndRule`, `PlaybackRate`,
  `AutoPlayOption`, `DeltaTimeClock`) names a `TimelineData` whose `Children` are tracks. An
  `EntityTrackData` groups the tracks of one element: the link connection from it (source id
  1697507582) targets that element, and each child drives the field `TargetPinNameHash`. A
  track outside a group drives the timeline's own output, `SourcePinId`, which property and
  event connections carry on. Tracks hold keys (`BoolTrackData`, `EventTrackData`,
  `ColorTrackData`, `IntTrackData`), a `CurveData` (`FloatTrackData`), three of them
  (`Vec3TrackData`) or layers of them (`LayeredTransformTrackData`).
- A `SequenceEntityData` (48) has its times in milliseconds; its property tracks each drive the
  output `Id`: `Times`, `Values` and `InterpolationType` (linear, Catmull-Rom), or
  `TransformPartPropertyTrackData`, one part of a transform (`TransformPart`: a translation or
  a rotation about an axis). The six of a transform share a res (type `d070eed1`, 13 of them):
  24-byte keys, a track's being `KeyCount` from `KeyStartIndex`. A key is six floats: its time
  in seconds, its value (degrees for a rotation: 0 at 0 s to 360 at 3 s spins the cogwheel
  once), the tangent in and the tangent out, each a unit vector (time, value).

**A `CurveData`** by its `CurveType`: `Zero` and `One` are those values whether or not they
list a key; `Constant` has one key; `Basic_Linear` and `Basic_Step` have `Time` (seconds) and
`Value`; `Complex` has `InTanX`, `InTanY`, `OutTanX`, `OutTanY` as well, unit vectors, both the
largest float where the value steps (the usual mark of a stepped tangent; not checked against
Heat running). `IsWeighted` on 23 of 3,176. All hold their end values outside their keys.

**A transform's layers** (`LayeredTransformTrackData`'s `LayerTracks`): a
`KeyedTransformLayerData` (translation, rotation, scale: a float track each) with
`Blendtype` world override, then a `ScaleTransformLayerData`, local additive; both have a
`Weight` track and the `Components` they set. The additive scale adds
to 1: its unused axis is `Zero`, and the countdown's GO, 108 points at 1.88 more, is then 311
units high beside digits 320 high (203 were it a factor).

**The countdown's numbers move** by `TranslationX` alone, which replaces the element's own
`Transform`: 3's picture goes from -580 at 0.017 s to -50 at 0.17, -10 at 0.83 and 588 at 1 s,
flat at each key. A `Complex` curve's slope at a key is its tangent's value over its time.

**Named values**: a `ConfigEntityData`'s `AssetToOutput` is a list, or a `ConfigEntityAssetData`
of several (`DataLists`); its outputs are the hashes of the entries' names
(`ScreenBackgroundAlpha`, 0.97, in the `FloatListAsset` `ui/core/alphas/widgetalphas`).

## Rime logic

Worked out 2027-01-02 on the 257 partitions of `ui/hud/`; `rime_logic.rs` runs it. A widget's
logic entities (`Components`) have their inputs in fields of their own, so a property
connection's target id is that field's name hash, and the field's value is the input until
something is connected. Of several connections to one field nfsh takes the last that gives a
value; Heat's order isn't known.

- **`MathEntityData`** (376) is a program: `Instructions` (`Code`, `Param1`, `Param2`, `Result`)
  over registers, **a set for each type**: a comparison's bool 0 leaves int 0 as it was.
  `Input*` reads the input whose id is `Param1`, `Const*` is `Param1` (a float by its bits),
  `Field*` takes part `Param2` of register `Param1` (a transform's 3 is its translation), `Func`
  calls the function whose name hashes to `Param1` with the registers in
  `FunctionCalls[Param2]`, and `Return` gives register `Result` of the type `Param1`: 1 bool, 2
  int, 4 float, 8, 16 and 32 vectors of 2, 3 and 4, 64 a transform. Its output is `Out`.
- **Its functions**, by the names their hashes are of: `ifb`, `ifi`, `iff`, `ifv2` to `ifv4`, `ift`
  (a condition, then, else), `vec2` to `vec4`, `translation`, `scale` (one float or three),
  `floati` (from an int), `intf`, `intb`, `maxf`, `clampf`, `clampi`, `lerpf`, `floor`, `ceil`, `round`,
  `sqrtf`, `rotationx` to `rotationz` (radians). `MulT` is the first transform, then the second,
  as `eventstart` scales and then moves; `MulV2I` a `Vec2` by an int. One that
  `EvaluateOnEvent` works on `In`, keeps what it gave, and sends -1245643072 (name not found).
- **Pins**: `Conditional*` picks `ValueIfTrue` or `ValueIfFalse` by `Condition` on `Output`; `Not` is
  `In` to `Out`; `And` and `Or` take `In1` on, `InputCount` of them; the hubs give the
  input `InputSelect` names, from `In0`, on `Out`, and so do the `Select*` (String, Float, Int, Vec3, Vec4,
  Transform), on `SelectedIndex` its number too. An event picks one as well: a hub's `SelectIn0` on, a
  `Select*`'s `Select0` on, which sends `OnSelected`. **A text in a `Select*`'s `Inputs` is that input's name**,
  for its field and its event (`Show`, `Hide`). nfsh keeps what an event picked until `InputSelect` changes;
  `ActiveLanguageComparisonEntityData` gives `ActiveLanguageMatches`.
- **Texts**: `LocalizedStringEntityData` (`Sid`, `Arg0` on, out on `String`),
  `SimpleLocalizationEntityData` and `StringBuilderLocalizationEntityData` (`StringId`, `In0` on, out
  on `LocalizedText`) put their inputs in the string's `{0:s}`, `{1:s}`. A
  `TimeLocalizationEntityData` in `HHMMSS` uses the strings `ID_TIME_FORMAT_REGION_HHMMSSFF`,
  `_MMSSFF` and `_SSFF` (`mm:ss.ff` in English), which the executable names; `TimePadding` keeps the
  minutes at 0. nfsh cuts the time to the hundredth, which Heat running hasn't confirmed.
  `UnitLocalizationEntityData` is under "Unit texts".
- **`hud_positiontimewidget`** takes `TimePassed`, `PlayerPosition`, `CurrentLap`, `TotalLaps`,
  `CircuitRaceActive` and `TotalPlayerCount` (unused). No widget of `ui/hud/` refers to it: a
  race's HUD there is `hud_sprintrace`, with `hud_event_position` and `hud_event_time`.
- **Constants are connections too**: an interface field named by nothing but a default
  (`hud_sprintrace`'s ids -141474864 to -141474857) is connected to inputs a live source also
  feeds (`LapCount` from the key `totallaps`, and 1; `Count` from the participants, and 0),
  and is listed after it. So a default is what an input has until something live gives it a
  value, not the last connection's word.
- **Context keys**: a `*PresentationDataProviderEntityData` (Bool, Int, Float) gives on `Value`
  what the game holds for its `Key`, a partition of `ui/presentationcontextkeys/`; a Bool one
  has a `DefaultValue`. Its links name whose value it is (the player's, the event's). A
  `TweakableVarEntityData` gives on `Value` its `Asset`'s `DefaultValue`, a text (`"true"`).
- **Widgets in widgets**: a connection to or from a widget reference is to or from the field
  of that id of the widget's own interface, both ways: `hud_event_position` gives back its
  text's `TextSize` (a `Vec2`), which moves what stands beside it.
- **What keeps state** (`rime_state.rs`; events are connections between event ids, the name hash
  again). `TimeDeltaType` and a timeline's connected `PlaybackRate` aren't read.
  - `Bool`, `Int`, `Float`, `StringEntityData`: `DefaultValue` (`DefaultString`) on `Value` (`String`)
    until `SetTrue`, `SetFalse`, `Toggle`, `Increment`, `Decrement` (by `IncDecValue`) or a new `In`.
    `ColorEntityData` is a constant on `Vec3Out`.
  - `Compare*EntityData`: `A` to `B` (`A=B`, `A!=B`, `A<B`, ...), or `Bool` (`OnTrue`, `OnFalse`), as it
    starts (`TriggerOnStart`), when its outcome changes (`TriggerOnPropertyChange`; `AlwaysSend`:
    when an input does) and on `In`. `In` is always answered: 79 of the 84 that only `In` triggers
    don't `AlwaysSend`, and would answer once.
  - `FloatTween`, `Vec3Tween`: `Start`, `Reset`; `Started`, `Finished`; `CurrentValue` from `StartValue`
    to `TargetValue` in `Duration`. Without `ResetOnStart` nfsh takes a new start to go on from where
    the value stands. `ForceComplete` (2) isn't read.
  - `FloatTwoWayTween`: also `Stop`, `GoToStart`, `GoToEnd`, `SetDirectionForward`,
    `SetDirectionBackward`, `ToggleDirection`; `ReachedStart`, `ReachedEnd`, `ChangedDirection`.
    `GoToStart` turns it forward: `commonobjectivewidget` pulses twice by `GoToStart` and `Start`, and
    the first pulse ends backward.
  - `DelayEntityData`: `In`, `Restart`, `Reset`, `Out`; all of Heat's HUD `RemoveDuplicateEvents`, taken
    as one waiting at a time, the first. `EventGateEntityData`: `In`, `Open`, `Close`, `Out`, `OnOpen`;
    it closes as it lets one by unless it `Closes` `ByEventOnly` without `AutoClose`.
    `EventSplitterEntityData`: `Impulse` to `OnImpulse`.
  - Timelines: `Play`, `Stop`, `Pause`, `GoToStart`, `GoToEnd`; `OnStarted`, `OnStopped`, `OnFinished`, and
    their event tracks' own. One that hasn't played drives nothing; `InitConnectedProperties` is
    taken as one that stands at its start.
  - Caches (Bool, Int, Float, String): `InValue` at the last `Load`, and at first with
    `LoadOnCreate`, on `OutValue`; `OnValueChanged` when it isn't the one before.
  - `*Changed` (Bool, Int, Uint, Float, Vec3): `Value` on `NewValue`, and `ValueChanged` when it isn't what it was,
    at first its own field: `healthwidget` shuts a gate on that one for 0.1 s. `AlwaysSend` isn't read.
  - Interpolators (Float, Vec3, Transform): `Out` goes from `DefaultValue` at first to `In`, in `Duration` from where it
    stands each time `In` changes, then `OnInterpolationDone`. None of the HUD's `UseVelocity`.
  - `EventAndGateEntityData`: `Out` once `In1` to `EventCount` have each come, once until `Reset`, which most wire to
    their own `Out`. `LoopingIntEntityData`: `Increment`, `Decrement`, `Reset` (to `DefaultValue`), from `MinValue` to
    `MaxValue` and round, both taken as in it; `JumpValue` isn't read.
  - Not run yet: widgets made on an event (2 in the HUD), `RandomFloat`, `EventSwitch` (`In`, `NextOut`, `Out0` on),
    `EventOrderGate`, `RacePropertyChanged` (`PropertyChanged`), `StateNode`, `FloatCurve`, `TextureSwitch`, `ObjectHub`.
- **Channels and queries.** `SchematicChannelEntityData` (`Channel`) and
  `ParticipantDataQueryEntityData` (`MetaData`) give values the game holds, an output each by the
  `Id` of their asset's `Properties`, itself a name hash. `OutputProperties` are indices in that
  list. A query that `UpdateContinously` sends 836224534 (name not found), which the speedo
  passes to the nitrous' `Evaluate`, where its maths is worked out. What a screen writes to a
  channel (`InputProperties`, `UILinkedSchematicChannelEntityData`) isn't read.
  - `ui/uivehiclepropertieschannel` (21): `VehicleTransform`, `VehicleSpeed`, `RPM`, `Nos`, `Gear`,
    `Boost`, `PowerEnabled`, `TopGear` and 13 whose names aren't known.
  - `gameplay/datacollectors/dataquerymetadata/vehiclequery` (31): `Speed`, `Transform`, `Gear`, `Rpm`,
    `RpmMax`, `Nos`, `Health`, `IsEngineOn`, `IsDrifting`, `IsAirborne`, `IsCrashed`, `LinearVelocity`,
    `Acceleration`, `WheelieAngle` and others; the nitrous' are 2082409702 (a bool),
    1482975134 and 1646670602 (ints) and 1085520235 (a float).
  - `ui/uivisibilitychannel`: 14 bools, no name known.
  - `UIProfileOptionEntityBoolData` gives on `Value` its `ProfileOption`'s;
    `race/configurations/profileoptions/game/useimperialunits` is true by default.
- **`hud_instruments_speedo`**: the digits are `Speed` (m/s) by 2.23694 or 3.6, cut to a whole
  number. The dial's meter is (`Rpm` + half the channel's 461879012) / -373703100, the
  interface's highest rpm (10,000 by default), and its hand turns by 4.7 times that less 2.35
  radians. The warning zone's is 1 - query's -1460795241 / the highest. `Gear` picks the text of
  its interface's: 0 `R`, 1 `N`, 2 `1`, up to 10 `9`. Interface -1519423182 is the critical damage
  that blinks it.
- **Its nitrous**: of several tanks the meter shows what the one in use has left; a single
  tank that isn't full or burning shows empty, and a tank just filled glows for 2 s. The
  query's 1646670602 is how many tanks there are, 1482975134 which is in use, 1085520235 is 1 as
  one is filled, 2082409702 true while it burns.
- **Where they stand**: `hud_instruments` (512 x 512) holds the
  speedometer and `ui/hud/healthwidget`, whose -1519423182 tells it the damage is critical.
  `hud_instruments_screen` has it in a `RimeScreenRenderTargetEntityData`, whose screen
  (`instrumentsscreen`) is 512 x 512 with a `FieldOfView` of 45, and shows that target in its
  `RimeShaderTexturesElementData`: 512 x 512 at the frame's bottom, its middle 704 right of the
  frame's, by `ShaderProgram_Glitch` with its four parameters 0. Both widgets are turned about x
  by the logic prefab `ui/hud/hud_transforms`: minus 0 to 0.66 radians as the vehicle query's
  `Speed` goes from 0 to 89 m/s.
- **How they are seen**: +z is away from the viewer (the digits' dark shadows, which lie under them, are
  moved by +5), so as the speed grows their top leans back. The view is taken as the screen's: 45 degrees over
  its 512, from 618 before its middle, so a point at depth z is drawn 1 / (1 + z / 618) as large. Elements have
  depths of their own (-10 to 10: the nitrous' bar before the dial, its glows behind), which the tilt parts.
  `hud_transforms` is a `LogicPrefabBlueprint` with an interface, connections and entities as a widget's
  (`Objects` for `Components`), its output -759955138. The timeline that plays as `IsEngineOn`
  turns true has curves that scale the same `BlueprintTransform` from 0.85 to 1, but its
  `TransformComponents` (0x3F) leave scales out, as those of every such layer: the instruments keep their size.
- **Feeding the nitrous**: the tank in use counts from 0. Of several tanks, the one in use shows
  `Nos` while it burns and 1085520235 while it doesn't, so that is taken as how far it has filled
  (0 to 1); those before it show full, those after it empty. A single tank shows `Nos`.
- `ConditionalTextureAsset` gives one of two textures on `Output` (the dial's digits, in mph or
  km/h); `Vec4Builder` its `X`, `Y`, `Z` and `W` on `Out` (a tank's `UvRect`).
- **Unit texts** are made by the executable from strings: `ID_UNITS_METRIC_DISTANCE_METERS` (`m`) and
  `_KILOMETERS` (`km`), `ID_UNITS_IMPERIAL_DISTANCE_YARDS` (`yd`) and `_MILES` (`MILES`),
  `ID_UNITS_METRIC_SPEED_KILOMETERS_PER_HOUR` (`km/h`), `ID_UNITS_IMPERIAL_SPEED_MILES_PER_HOUR`
  (`mph`), `ID_UNITS_PERCENTAGE` (`%`), `ID_ORDINAL_FIRST_SUFFIX`, `_SECOND_`, `_THIRD_`,
  `_GREATER_THAN_THREE_` and `ID_ORDINAL_PREFIX` (`\^`). `ID_CURRENCY_AMOUNT` isn't in the English strings.
  They also give `LocalizedValue` and `LocalizedUnit`. The executable's code is packed, so how it joins them
  isn't known. nfsh's choice: a space before a distance's or speed's unit, none before `%`; values are in metres
  (`distancelocalizerprefab` compares them to 1000 and 1609.34) and, taken so, metres per second; `Precision`
  decimals; 11 to 13 end as 4 does; `OrdinalRaw` leaves `ID_ORDINAL_PREFIX` out. Money isn't written.
- `ScaleClampEntityData` maps `InMin` to `InMax` onto `OutMin` to `OutMax`, no further. `PropertyCastEntityData` gives its
  one connected input as a float (936870923), a whole number (245372264) or a text (142996302; names not
  found); its `Precision` is taken as a text's decimals, as many as needed if negative.
- **Not read**: the logic prefabs a widget places (`LogicPrefabReferenceObjectData`, 98 in `ui/hud/`).
- **The minimap's nesting** (read 2027-01-02, not drawn yet). `ui/hud/hud_minimap_screen` shows
  `hud_minimap_widget` (512 x 512) through a render target of its own (`ui/minimappoiscreen`, 512 x 512, field of
  view 45), as the instruments are: 512 x 512 at the frame's bottom, its middle 704 left of the frame's, by
  `ShaderProgram_Glitch` with its parameters 0. The widget holds `hud_minimap_pois` (384 x 384) in its middle, turned by a logic
  prefab's output -759955138, and `hud_districtspecifier`. The pois' widget draws, back to front, `minimap-shades`
  (320, alpha 0.5), `hud_minimap` (256, 25 deep) from a target of `ui/minimapscreen`, `minimap-border` twice (320, added, once
  at 0.1) and the icons (`MapPoiDrawerElementData`, 256, `UseRadius`). The map's alpha is the tweakable `ui/hud/minimapalpha`, 0.8.
  `minimap-mask` is `Texture2` of `ShaderProgram_UIAlphaMaskedTexture`; its alpha is 255 all over and its disc
  is in its colour. The border has the N at its top, and is turned with the icons' drawer's output 48673745.
- **`ui/hud/hud_minimap`** (256 x 256): a `RimeTiledTextureElementData` of `ui/textures/map/mainlevel-worldmap` by
  `ShaderProgram_MiniMapRoad` (`ShaderParameter` `gParams`: (0.6, 0.4, 1, 0) in the element, but a switch on the interface's `IsDay` always gives it
  (1, 0, 0, 0) by night or (2, 0.1, 0, 0) by day: the builders' own Z of 1 is overridden by a field that is 0), and over it the route, by `ui/textures/map/mapline`. A `FloatCurve` of the larger of the vehicle query's
  `Speed` and interface -246790319 (the context key `pursuitrange`) goes from 255 at 0 to 500 at 80, splines. The pois'
  widget takes it as `Radius` in its maths, so it is taken as the metres shown from the middle. It goes to the
  `MiniMapEntityData` (`MetersAheadOfCenter` 100) and out on -1577072202. Routes
  (`minimaprouteandwaypoints`) are 8 or 4 thick, white.
- **`UITiledTextureAsset`**: `MipLevelInfos`, 32, 16, 8 and 4 tiles a side from tile 0, 1024, 1280 and 1344; `Tiles` are
  textures `ui/textures/map/tiledtexture/win32/mainlevel-worldmap_new_mip<m>_<across>_<down>`, 512 x 512, one mip, BC1
  or BC7, sRGB, as each says. `levels/mainlevel/uimap` has boxes of 16,384 m centred on the origin, so the finest level is taken as a metre a texel. Across is
  +x and down +z, north up: under Heat's roads the green averages 145 that way, 39 at most in the seven others. Red is a grey picture of the city, green mostly its roads, lines and water, blue the ground.
- **`hud_sprintrace`** is a circuit's HUD too. Its interface takes `CircuitRaceActive` (the lap
  text shows, and turns to `ID_GAMEMODES_CIRCUITRACE_FINALLAP` when `CurrentLap` is `LapCount`)
  and -324586114 (name not found; true hides the place and the participants). Its keys:
  `position`, `elapsedtimefloat`, `currentlap`, `totallaps`, `totalprogressionpercent`, and those
  of each participant. How many race is `participanttrackerlistwidget`'s
  `TotalParticipantsCount`, from its `ParticipantTrackerListElementData`. Nothing under `ui/`,
  `gameplay/` or `gamemodes/` names the widget as text, so who shows it isn't known.
- **What nfsh gives it**: -324586114 is true in a race against nobody; `totalprogressionpercent` is
  the way driven along straight lines from gate to gate, 0 to 100 (Heat's own measure isn't
  known). The
  participants' list (`ParticipantTrackerListElementData`) isn't drawn.

## A verge's blend into the ground

Worked out on 2026-12-16 from the 34 programs of
`shaders/world/verges/verge_basergb_n_smd_terrainblend_vertex` (the coastal rocks'
`ground` skirts; read in full in the smallest deferred one, 340 instructions). Its
material sets `Diffuse`, `Normal` (BC1, with a blue) and `SMD`. The program samples the
terrain's own colour and normal under the pixel (its virtual texture, the colour
squared, at the world x and z) and the heightfield there, and blends:

- **How far up the ground shows:** `h` = smoothstep(0, 1, (y − (ground − 0.3)) / reach),
  y the pixel's height and ground the heightfield's height under it (scaled by
  `heightmapWorldSizeY`). The reach is the normal map's blue times a value from the
  vertex shader raised to smoothstep(0.7, 1, the mesh normal's up component); that value
  is not in the pixel programs (an input times 100).
- **Where:** the colour is mix(ground, diffuse, h), then mixed back to the diffuse by one
  less the vertex colour's red: red 1 blends, red 0 is the mesh's own. The normal mixes
  the same way between the ground's and the mesh's normal-mapped one.
- **The skirts' vertex colours:** in `plot_drv_pby_coastalrock_long_mesh`'s skirt, red is
  255 on 369 of 1,919 vertices and 0 on 986, the rest between, green, blue 0; its rocks
  are all 0. Element 0x2a (FLOAT3) on both is a lightmap's coordinates (two in 0 to 1,
  then a small integer), not the reach.

Five other shaders' names say `terrainblend` (`generic_basergb_n_smd_terrainblend`,
`sct_rocks_terrainblend_02`, three under `shaders/legacy/verges/`); their programs are
not read.

## The sea

Palm City's sea is the one `WaterSurfaceEntityData` of the layer
`levels/mainlevel/world_water` (read by `crates/frostbite/src/water.rs`):

- `Transform`: x and z axes scaled to 16,384 and its origin at (0, 62, 0): a level plane at
  y = 62 m over a 16,384 m square. `QueryBoxHalfExtent` (8,192, 0.5, 8,192) matches it.
- `VisibilityMap`: 10 `WaterVisibilityMap`s from coarsest to finest, each `Bitmap` (u32 words),
  `Size` (cells to a side: 2, 4, 8, ... 1024) and `Stride` (words a row: 1 up to 32 words for
  1024). Bit `c % 32` of word `row × Stride + c / 32` is column `c`; set where the sea is drawn.
  The square is centred on the transform's origin, rows along +z from its least z and columns
  along +x: held against the level's ground heights (`GroundHeightData`, under "Terrain"), no
  256 m square whose least height is above the sea is marked water (0 of 2,610), while the
  square starting at the origin, or with its rows or columns turned, marks hundreds.
- `MaskTexture` (`ocean_masks_global`, 1024², format 0x14: 8-bit RGBA, sRGB, one mip),
  `ShoreDepth` 2, `WaveAmplitudeScale` 1, `MaskVisibilityChannel` R,
  `MaskAmplitudeScaleChannel` blue. Over the same square in the same layout as the
  visibility map:
  - red 0 or 255: 255 on 292,794 texels, every one the visibility map marks water; the
    map's other 8,156 water texels, a fringe along the coasts, are 0. Inland bays are in
    neither.
  - blue 83 to 255: 255 over land and the open sea, lower near the coasts (220 to 250)
    and in harbours (122 by the garage, 84 in the bays).
  - green 0 or 255: a block of open sea off the east coast's beaches and a strip along
    the south coast. Alpha 255 throughout.
- Its shader `shaders/world/water/water_ocean`'s programs (15 in the level's database):
  the sea goes into the G-buffer, opaque (its normal, the tint as its colour, a fixed
  material), with no foam and no read of the scene's depth; `ShoreDepth` reaches none of
  them. A pixel is dropped where the vertex shader's first value (the mask's red, as the
  entity names it) is under 0.4, or where its second is 0.3 or more and a third under
  0.77; its normal, the ocean simulation's slopes and the ripples' two samples blended,
  is taken from straight up by a fourth (the waves' amplitude). That vertex shader is not
  in the database. The ripples (`ut_oceanwater_n`) are sampled at 0.1 and 0.07346 tiles
  a metre, drifting 0.1 tile a second apart along the diagonal, the second mirrored; the
  normal flattens to straight up from 1,500 m to 5,000 m away.
- Its shader `shaders/world/water/water_ocean` is a `ShaderGraph` with no fields of its own; the
  programs bind `ocean_masks_tint` (`shaders/procedural/robotoocean/`, 1024², BC1 sRGB), the
  water's colour over the same square in the same layout (dark teal offshore, lighter over the
  shallows, black on land), and `shaders/generictextures/ut_oceanwater_n` (512², BC7), a tiling
  normal map.
- `levels/mainlevel/ocean_simulation` (`WaterOceanSimulationEntityData`) sets the waves: wind
  5 m/s at 135°, choppiness 2, a 32 grid on PC.

## The shore's waves

Worked out on 2026-12-16 from `levels/mainlevel/world_water` and the five programs of
`shaders/procedural/robotoocean/ws_crashingwaves` (read in full in the smallest, 285
instructions).

- **Where:** the sea's layer places 110 `ObjectReferenceObjectData` (of its 112 imports, the
  other two the sea's shader and mask), each an `ObjectBlueprint` holding one
  `StaticModelEntityData` of a `slm_<beach>_<n>_mesh`, unturned and unscaled, at y 62.2 to
  63.5: all on the east coast (`edenshore`, `bayviewpark`, `transitionisland`,
  `southbeach`, `mendozakeys`, `fronterahills`, `bridgeisland`), none within 1.7 km of the
  garage. Each blueprint also sets the program's texture `beach_ta` through a
  `ShaderParameterEntityData`.
- **The meshes:** strips about 200 m long along a beach, within a metre of level, four LODs
  (5,120 triangles down to 80), one section, `WS_CrashingWaves`, whose material sets nothing.
  Elements: position (half4), colour (unorm4), texture coordinates (half2), tangent frame.
  The strip is a chain of segments, each its own 0 to 1 in u (along the shore) and v
  (across, 0 at the beach, 1 out at sea, about 20 m), and its own vertex colour: three
  bytes per segment (163, 210, 142 then 210, 142, 224 …), each segment's red its
  neighbour's green.
- **Its vertex shader** (`VS_CrashingWaves`, a `CustomVertexShader` with
  `CustomAnimationParameters` 0.5, 1, 1, 1) is not in the shader database: the frame, the
  second frame and their blend, and an intensity, which reach the pixel programs, are not
  read.
- **`beach_ta`:** a `TextureArrayAsset`, 64 layers of 128 × 256, BC7: red and green a
  normal, blue the water's cover, alpha the foam's reach; the chunk holds each mip of every
  layer in turn. `water_oceanfoam` (2048², BC7): its green is the foam's pattern.
- **The pixel program:** samples the frame at (u, v) and the second frame at (1 − u, v),
  blended; the foam pattern at (u, v); `ocean_masks_tint` at the world's x and z (/ 16,384
  + 0.5); the scene's depth. Foam = smoothstep((pattern − (1 − reach)) / reach). Cover =
  max(blue × 6 − 3, (v + 0.05)²⁵, foam). The strip fades out from v 0.9 to 0.95
  (smoothstep), the foam less where the scene lies up to a metre behind: alpha = fade ×
  (cover − gap × foam) + gap × foam. The colour runs across v in thirds from wet sand
  (0.397, 0.329, 0.257, linear) to sand again, to the tint × 1.2 mixed 0.543 with the
  sand, to the tint × 1.2, then to white by the foam; then lit, with the sun's shadow.
  Saturation flags were not read: the values are taken as kept in 0 to 1.

## nfsh's store (our own format)

What `nfsh import` writes: a folder with an index and a few packs.

```
index.nfsh        the superbundles, their bundles and chunks (below)
pack_NN.nfsh      stored entries, back to back, NN from 00
```

A pack holds each distinct content the patched tables point at once, in archive order,
as [zstd](https://www.rfc-editor.org/rfc/rfc8878) frames of the entry's decompressed
bytes (what Heat's block chain decompresses to, see "Stored blocks"): level 19, with
the decompressed size and the content checksum in each frame. ebx frames are compressed
with the index's dictionary and name its id in their header; the others use none. A
location covers one or more whole frames, and an entry is their contents one after
another. A pack is closed when the next entry would take it past 1 GiB. The `Data/`
bytes the patch replaced are not copied.

What is not stored as the install lists it:

- **Identical content is stored once.** Every entry holding it has the same location.
- **A bundle's copy of a chunk's end** (logical offset above 0), when it is exactly that
  part of the whole chunk, has the whole chunk's location. Its bytes are then the
  `bundle_chunk_size` bytes from the 64 KiB boundary at or before the logical offset; a
  location that decompresses to more than that size is read this way.
- **A chunk no ebx or res names and no bundle lists** is left out, and so is its record.
- **A texture's chunk** of exactly its mips is split into a frame per tier: the top mip,
  second, third, and the rest. A texture always keeps its smallest mip, in the last frame,
  so one of few mips has no frames for the tiers before it.
- **A BC1, BC2, BC3 or BC5 texture's frames hold its blocks with their fields gathered**
  (from nfsh 0.30.0): every block's first field, then every block's second, and so on; bytes
  after the last whole block stay at the end. BC1 (8 bytes): colours 0-3, indices 4-7. BC2
  and BC3 (16): alpha end points 0-1, alpha indices 8-11, colours 2-7, colour indices 12-15.
  BC5 (16): end points 0-1, 8-9, then indices 2-7, 10-15. Each such frame follows a zstd
  skippable frame of 9 bytes: magic `5B 2A 4D 18`, length 1 (u32 little-endian), and the
  layout (u8: 1 BC1, 2 BC2/BC3, 3 BC5). The frame's size in the table counts both, so a
  tier cut from an install takes its marker with it.

Every frame has a part and a tier (below). A chunk or an ebx is in a language's part
only if a localized wave of that language needs it and nothing else does; anything shared
goes in the base, so the base and any one language find every chunk they name. A
cinematic's wave (above) is in the base, and each of its chunks in its language's part:
the language whose `Win32/loc/<language>` lists it, or `others`, the languages the
install has no table for. The wave's res, of the same name, names the same chunks and
counts as the wave. A wave or its res in the base naming a language's chunk is the one
reference out of the base the check allows.

The index is big-endian like Heat's tables. A string or byte run is a u32 length and
the bytes; a list is a u32 count and the items; a location is the pack (u8), the
offset in it and the size (u32 each), and must lie inside the pack.

| field | |
|-------|--|
| magic, version | `NFSHSTOR`, u32 5 (version 4 is the same without gathered frames; versions 3, without the last two lists, and 2, without the partitions either, are still read; version 1 kept Heat's Oodle blocks) |
| packs | list of u64 sizes (checked against the files on open) |
| dictionary | byte run: the ebx frames' zstd dictionary, empty for none |
| superbundles | list: name, bundles, chunks |
| bundle | name, layer (u8: 0 `Data/`, 1 `Patch/`), metadata DbObject as stored, ebx list, res list, chunk list |
| ebx | name, SHA-1, decompressed size (u32), location |
| res | as ebx, then type hash (u32), metadata (16 bytes), id (u64) |
| bundle chunk | id (16 bytes), SHA-1, logical offset, logical size (u32), location |
| superbundle chunk | id, layer, location |
| partitions | after the superbundles: list of each ebx's partition GUID (16 bytes, from its header), in the order the superbundles list their ebx; empty for none, else one per ebx |
| parts | list of names: `base`, then the languages `en`, `de`, `es`, `fr`, `it`, `jp`, `pl`, `ru`, then `others` (from nfsh 0.29.0) |
| frames | list of every frame in pack order: size (u32), part (u8, an index into parts), tier (u8) |

A frame's place follows from those before it, so the frames must fill each pack exactly;
this is checked when the index is read. The tiers: 0 whole, 1 a texture's top mip, 2 second,
3 third, 4 its other mips, and 16 and up a mesh's LOD, from LOD 0.

Nothing may follow the frames. The import lists the GUIDs at the end, by
reading every ebx back from the packs; `nfsh reindex` does the same for a version 2
store, in about 90 seconds. The index is written after the packs, under
a temporary name renamed at the end, so a store without `index.nfsh` is incomplete.

## nfsh's installs (our own format)

What `nfsh install` writes from a store: the store's frames a player keeps, one file per
part and tier, and the store's index unchanged.

```
index.nfsh        the store's index, byte for byte; its locations still name the packs
install.nfsh      where each of the index's frames is (below)
base.nfsh         a part's frames that are never cut: the base, en, de, …
base.mip0.nfsh    a part's frames of one tier that can be cut: mip0 to mip2, video, voices,
                  music, lod0, lod1, …
```

An install with a list of languages keeps `others` when one of them has no
`Win32/loc/<language>` in the store; `others` can't be asked for by name.

Each file holds its frames in the store's order, back to back, so a frame's offset follows
from those before it in the same file. Files are not split; offsets are 64-bit.

The tiers are the store's, but for meshes: a mesh chunk is in the tier of the highest LOD
any mesh uses it as, unless it is some mesh's last LOD, which is never cut and goes in the
part's own file with everything else that can't be. (The store tags a mesh chunk with its
best LOD; the install reads every mesh set again to know which chunks are a last LOD.) A
texture's other mips (tier 4) also go in the part's own file. An entry can only lose its
first frames: a texture keeps its smallest mips, and a mesh chunk is one frame.

Three tiers are the install's own, decided from the ebx that name a chunk: cutscene video
(tier 5, `video`: `MovieTexture2Asset` under `cinematics/`), voices (tier 6, `voices`:
`LocalizedWaveAsset` under `audio/vo/` and `audio/cinematics/`) and music (tier 7,
`music`: `NewWaveAsset` under `audio/music/`). A chunk is in one of them when every ebx
naming it (its id found anywhere in the ebx's bytes) is of that tier, and a frame only
when no other entry, chunk, ebx or res, is stored in it. A cut media chunk is left out
whole.

`install.nfsh` is big-endian, as the index is:

| field | |
|-------|--|
| magic, version | `NFSHINST`, u32 2 (1 before 0.130.0: no load order) |
| files | list (fewer than 255): name (letters, digits, `.`, `-` and `_` only, not starting with `.`), part (u8), tier (u8, 0 for the part's own file), size (u64) |
| frames | byte run, one byte per frame of the index in its order: the file holding it, or 255 for a frame left out |
| load order | list (u32 count, then u32 each, version 2 only): frames of the index, each once and none left out, that go first in their files, in this order |

Within each file, the frames of the load order come first, in its order, and the file's
other frames follow in the index's order; each frame's offset is the sum of the sizes
before it. `nfsh install --order TRACE` writes the load order from a read trace of a load
(each frame wholly inside one of its reads, in the order first read), so that load reads
each file in one pass. On open every file must be there at its size, and its frames must
add up to it, or the install doesn't open. The placement is written last, under a temporary name renamed at
the end, so a copy cut short leaves a folder that doesn't open.

Reading an entry, the frames of its location in the store are looked up in the
placement and read from their files. When its first frames are left out, a texture's
chunk is the end of its mips, and the texture is read as the smaller one those mips make;
a mesh chunk left out is a LOD the mesh doesn't have, and the next LOD it has is drawn at
its distances.
