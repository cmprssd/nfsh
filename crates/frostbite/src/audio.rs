//! Heat's car sounds: EA-XAS ADPCM, the SPS streams a wave asset's chunk holds, and the
//! Octane assets a car's engine is made from (one engine cycle per grain). Described in
//! `docs/FORMATS.md`, "Engine sound".

use std::collections::HashMap;

use crate::ebx::{Partition, Value};
use crate::engine_patch::EngineMix;
use crate::level::{elements, field};
use crate::reader::Reader;
use crate::store::{Store, guid_order};
use crate::{Location, Result, bail};

/// Bytes of one EA-XAS group: a 4-byte header and 15 bytes of nibbles.
pub const GROUP_BYTES: usize = 19;
/// Samples one group decodes to: the two in its header and the 30 its nibbles make.
pub const GROUP_SAMPLES: usize = 32;
/// Bytes of one channel's SPS frame: four groups, headers first, nibbles interleaved.
const FRAME_BYTES: usize = 4 * GROUP_BYTES;
/// Samples of one SPS frame.
const FRAME_SAMPLES: usize = 4 * GROUP_SAMPLES;

/// The four predictors, in 1/256ths: the weights of the previous sample and the one
/// before it.
const PREDICTORS: [[i32; 2]; 4] = [[0, 0], [240, 0], [460, -208], [392, -220]];

/// Decodes one EA-XAS group: a little-endian header word whose low 16 bits' top 12 are
/// the first sample and low 4 the predictor, and whose high 16 bits' top 12 are the
/// second sample and low 4 the shift; then 30 signed nibbles, high nibble first, each
/// scaled by the shift and added to the prediction.
pub fn decode_group(header: [u8; 4], nibbles: &[u8], out: &mut Vec<i16>) -> Result<()> {
    let h = u32::from_le_bytes(header);
    let Some(&[a, b]) = PREDICTORS.get((h & 0xF) as usize) else {
        bail!("EA-XAS group: predictor {} out of range", h & 0xF);
    };
    let shift = (h >> 16) & 0xF;
    let first = (h & 0xFFF0) as u16 as i16;
    let second = ((h >> 16) & 0xFFF0) as u16 as i16;
    out.extend([first, second]);
    let (mut older, mut old) = (i32::from(first), i32::from(second));
    for &byte in nibbles.iter().take(15) {
        for nibble in [byte >> 4, byte & 0xF] {
            // The nibble as a signed 4-bit value, at the top of the word, shifted down.
            let level = (i32::from(nibble as i8) << 28) >> (8 + shift);
            let s = ((level + old * a + older * b + 128) >> 8).clamp(-32768, 32767);
            (older, old) = (old, s);
            out.push(s as i16);
        }
    }
    Ok(())
}

/// A mono sound: its samples and their rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Wave {
    pub rate: u32,
    pub samples: Vec<i16>,
}

/// The SPS codecs read: EA-XAS v1, 16-bit big-endian PCM and EA's layer 3 (v2).
const XAS: u32 = 4;
const PCM16BE: u32 = 2;
const LAYER3: u32 = 6;
/// How far into a chunk a seekable wave's prefix (its seek table) may run before its
/// stream starts: the scrapes' run 752 bytes.
const MOST_PREFIX: usize = 4096;

/// An SPS stream's header block.
struct Header {
    codec: u32,
    channels: usize,
    rate: u32,
    /// Samples a channel.
    total: usize,
}

/// Reads an SPS stream's header, past a seekable wave's prefix; the reader is left at its
/// first data block.
fn header(data: &[u8]) -> Result<(Header, Reader<'_>)> {
    let data = if data.first() == Some(&0x01) {
        let head = (0..data.len().min(MOST_PREFIX))
            .step_by(4)
            .find(|&k| data.get(k..k + 4) == Some(&[0x48, 0, 0, 12]));
        match head {
            Some(k) => &data[k..],
            None => bail!("SPS stream: a prefix with no header block after it"),
        }
    } else {
        data
    };
    let mut r = Reader::new(data);
    let (kind, size) = block(&mut r)?;
    if kind != 0x48 || size < 12 {
        bail!("SPS stream: starts with block {kind:#04x} of {size} bytes, not a header");
    }
    let format = r.u32_be()?;
    let count = r.u32_be()?;
    let (codec, channels, rate) = (
        (format >> 24) & 0xF,
        ((format >> 18) & 0x3F) + 1,
        format & 0x3_FFFF,
    );
    if ![XAS, PCM16BE, LAYER3].contains(&codec) {
        bail!("SPS stream: codec {codec}; only EA-XAS v1 (4), EA layer 3 (6) and PCM (2) are read");
    }
    if rate == 0 {
        bail!("SPS stream: rate 0");
    }
    r.bytes(size - 12)?;
    let head = Header {
        codec,
        channels: channels as usize,
        rate,
        total: (count & 0x1FFF_FFFF) as usize,
    };
    Ok((head, r))
}

/// Decodes an SPS stream (a wave asset's chunk) in EA-XAS v1, 16-bit PCM or EA's layer 3,
/// mixed down to one channel (EA-XAS's frames come a channel at a time, PCM's samples
/// interleaved): a header block (`0x48`) giving the codec, channels, rate and sample count,
/// data blocks (`0x44`) of frames, and an end block (`0x45`). A seekable wave's chunk
/// starts with a prefix (a first byte `0x01`), skipped to the first header block.
pub fn decode_sps(data: &[u8]) -> Result<Wave> {
    let (head, mut r) = header(data)?;
    let Header {
        codec,
        channels,
        rate,
        total,
    } = head;
    let mut samples = Vec::with_capacity(total.min(data.len() * 2));
    let mut layer3 = Vec::new();
    loop {
        let (kind, size) = block(&mut r)?;
        let body = r.bytes(size - 4)?;
        match kind {
            0x44 if codec == PCM16BE => {
                let mut b = Reader::new(body);
                let n = b.u32_be()? as usize;
                let bytes = b.bytes(2 * n * channels)?;
                let (pairs, _) = bytes.as_chunks::<2>();
                // Each frame's channels averaged: never past full scale.
                samples.extend(pairs.chunks(channels).map(|frame| {
                    let sum: i32 = frame
                        .iter()
                        .map(|&p| i32::from(i16::from_be_bytes(p)))
                        .sum();
                    (sum / channels as i32) as i16
                }));
            }
            0x44 if codec == LAYER3 => layer3.extend_from_slice(body.get(4..).unwrap_or(&[])),
            0x44 => {
                let mut b = Reader::new(body);
                let n = b.u32_be()? as usize;
                let frames = n.div_ceil(FRAME_SAMPLES);
                let bytes = b.bytes(frames * FRAME_BYTES * channels)?;
                // Each frame's channels one after another, decoded apart.
                let (frames, _) = bytes.as_chunks::<FRAME_BYTES>();
                let mut decoded = vec![Vec::with_capacity(n + FRAME_SAMPLES); channels];
                for (k, frame) in frames.iter().enumerate() {
                    let out = &mut decoded[k % channels];
                    for g in 0..4 {
                        let header = [0, 1, 2, 3].map(|k| frame[4 * g + k]);
                        let nibbles: Vec<u8> = (0..15).map(|i| frame[16 + 4 * i + g]).collect();
                        decode_group(header, &nibbles, out)?;
                    }
                }
                if channels == 1 {
                    samples.extend_from_slice(&decoded[0][..n.min(decoded[0].len())]);
                } else {
                    let streams: Vec<(Vec<i16>, usize)> =
                        decoded.into_iter().map(|c| (c, 1)).collect();
                    samples.extend(mix_down(&streams, channels, n)?);
                }
            }
            0x45 => break,
            _ => bail!("SPS stream: unknown block {kind:#04x}"),
        }
    }
    if codec == LAYER3 && channels > 1 {
        let (streams, at) = crate::ealayer3::decode_streams(&layer3, channels)?;
        if at != rate {
            bail!("SPS stream: {rate} Hz, its layer 3 frames {at} Hz");
        }
        samples = mix_down(&streams, channels, total)?;
    } else if codec == LAYER3 {
        let (decoded, at, chans) = crate::ealayer3::decode(&layer3)?;
        if (at, chans) != (rate, 1) {
            bail!("SPS stream: {rate} Hz mono, its layer 3 frames {at} Hz with {chans} channels");
        }
        if decoded.len() < total {
            bail!(
                "SPS stream: {} samples, the header says {total}",
                decoded.len()
            );
        }
        samples = decoded;
        samples.truncate(total);
    }
    if samples.len() != total {
        bail!(
            "SPS stream: {} samples, the header says {total}",
            samples.len()
        );
    }
    Ok(Wave { rate, samples })
}

/// How much of a channel beside or behind goes to the front pair, and of the centre to
/// both: 3 dB down.
const FOLD: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// What each channel of a recording of eight gives to the left and right: front left,
/// centre, front right, side left, side right, back left, back right, and the bass
/// channel, left out as a stereo fold does (`docs/FORMATS.md`, "Music").
const SURROUND: [[f32; 2]; 8] = [
    [1.0, 0.0],
    [FOLD, FOLD],
    [0.0, 1.0],
    [FOLD, 0.0],
    [0.0, FOLD],
    [FOLD, 0.0],
    [0.0, FOLD],
    [0.0, 0.0],
];
const STEREO: [[f32; 2]; 2] = [[1.0, 0.0], [0.0, 1.0]];

/// A song: an SPS stream in EA's layer 3, of two channels or eight, kept as stored and
/// decoded in stereo a piece at a time (whole, Heat's longest is 80 MB).
pub struct Song {
    pieces: crate::ealayer3::Pieces,
    /// What each channel gives to the left and right.
    fold: &'static [[f32; 2]],
    pub rate: u32,
    /// Samples a channel.
    pub total: usize,
}

impl Song {
    pub fn open(data: &[u8]) -> Result<Self> {
        let (head, mut r) = header(data)?;
        let fold: &[[f32; 2]] = match head.channels {
            2 => &STEREO,
            8 => &SURROUND,
            n => bail!("a song of {n} channels; only 2 and 8 are read"),
        };
        if head.codec != LAYER3 {
            bail!(
                "a song in codec {}; only EA layer 3 (6) is read",
                head.codec
            );
        }
        let mut layer3 = Vec::with_capacity(data.len());
        loop {
            let (kind, size) = block(&mut r)?;
            let body = r.bytes(size - 4)?;
            match kind {
                0x44 => layer3.extend_from_slice(body.get(4..).unwrap_or(&[])),
                0x45 => break,
                _ => bail!("SPS stream: unknown block {kind:#04x}"),
            }
        }
        let pieces = crate::ealayer3::Pieces::new(layer3, head.channels)?;
        let held = pieces.granules() * crate::ealayer3::GRANULE;
        if pieces.rate() != head.rate || held < head.total || head.total == 0 {
            bail!(
                "a song of {} samples at {} Hz holds {held} at {}",
                head.total,
                head.rate,
                pieces.rate()
            );
        }
        Ok(Self {
            pieces,
            fold,
            rate: head.rate,
            total: head.total,
        })
    }

    /// At least one sample, left and right (1 is full scale, which a fold may pass), of
    /// the piece `at` is in, and which sample the first is, `at` or one before.
    pub fn piece(&self, at: usize) -> Result<(usize, Vec<[f32; 2]>)> {
        /// Granules a piece: about a quarter of a second.
        const PIECE: usize = 20;
        let samples = PIECE * crate::ealayer3::GRANULE;
        if at >= self.total {
            bail!("a song of {} samples has none at {at}", self.total);
        }
        let first = at / samples;
        let from = first * samples;
        let mut out = vec![[0.0; 2]; samples.min(self.total - from)];
        let mut fold = self.fold;
        for (stream, width) in self.pieces.decode(first * PIECE, PIECE)? {
            let (these, rest) = fold.split_at(width);
            for (o, frame) in out.iter_mut().zip(stream.chunks_exact(width)) {
                for (s, [l, r]) in frame.iter().zip(these) {
                    let s = f32::from(*s) / 32_768.0;
                    *o = [o[0] + s * l, o[1] + s * r];
                }
            }
            fold = rest;
        }
        Ok((from, out))
    }
}

/// Streams of interleaved channels, each with its channel count (`channels` in all),
/// averaged to one channel of `total` samples, never past full scale; a channel silent
/// throughout (the siren's fourth) is left out, so it doesn't quieten the rest.
fn mix_down(streams: &[(Vec<i16>, usize)], channels: usize, total: usize) -> Result<Vec<i16>> {
    if streams.iter().map(|s| s.1).sum::<usize>() != channels
        || streams.iter().any(|(s, w)| *w == 0 || s.len() < w * total)
    {
        bail!("SPS stream: layer 3 streams too short for {total} samples of {channels} channels");
    }
    // Each channel as (stream, its channel), those with any sound.
    let heard: Vec<(usize, usize)> = (streams.iter().enumerate())
        .flat_map(|(k, (s, w))| {
            (0..*w)
                .filter(move |&c| s[..w * total].iter().skip(c).step_by(*w).any(|&v| v != 0))
                .map(move |c| (k, c))
        })
        .collect();
    if heard.is_empty() {
        return Ok(vec![0; total]);
    }
    Ok((0..total)
        .map(|i| {
            let sum: i32 = (heard.iter())
                .map(|&(k, c)| i32::from(streams[k].0[streams[k].1 * i + c]))
                .sum();
            (sum / heard.len() as i32) as i16
        })
        .collect())
}

/// An SPS block's kind and size (its 4-byte header included, at least 4).
fn block(r: &mut Reader) -> Result<(u8, usize)> {
    let word = r.u32_be()?;
    let (kind, size) = ((word >> 24) as u8, (word & 0xFF_FFFF) as usize);
    if size < 4 {
        bail!("SPS block {kind:#04x}: size {size}");
    }
    Ok((kind, size))
}

/// An Octane asset: a recording of the engine sweeping its rpm range, cut into grains
/// of one engine cycle each.
#[derive(Debug, Clone, PartialEq)]
pub struct Octane {
    /// The rpm the sweep covers.
    pub min_rpm: f32,
    pub max_rpm: f32,
    /// A noise layer (flag `0x8000`) rather than a tone.
    pub noise: bool,
    /// Where each grain starts, then where the last ends: the samples' count.
    pub grains: Vec<u32>,
    pub wave: Wave,
}

impl Octane {
    /// Reads an Octane chunk: `Octn21` (version 2.1; `Gnsu20`, 2.0, the shared noise
    /// ramps', the same after it), a flags u16, then (little-endian) the rpm range
    /// (two f32), the mark count, the grain count, the sample count, the rate, a word
    /// we don't use, the marks (where the sweep reaches each of that many even steps
    /// of its range), the grain boundaries, and the samples as EA-XAS groups.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        let magic = r.bytes(6)?;
        if magic != b"Octn21" && magic != b"Gnsu20" {
            bail!("Octane: not an Octn21 or Gnsu20 asset");
        }
        let flags = r.u16_le()?;
        let f32 = |r: &mut Reader| r.u32_le().map(f32::from_bits);
        let (min_rpm, max_rpm) = (f32(&mut r)?, f32(&mut r)?);
        let marks = r.u32_le()? as usize;
        let count = r.u32_le()? as usize;
        let total = r.u32_le()?;
        let rate = r.u32_le()?;
        r.u32_le()?;
        if !(min_rpm > 0.0 && max_rpm > min_rpm && max_rpm < 30_000.0) || rate == 0 || count == 0 {
            bail!("Octane: rpm {min_rpm}..{max_rpm}, {count} grains at {rate} Hz");
        }
        r.bytes(4 * marks)?;
        let grains: Vec<u32> = (0..=count).map(|_| r.u32_le()).collect::<Result<_>>()?;
        if grains[0] != 0 || grains[count] != total || grains.windows(2).any(|w| w[1] <= w[0]) {
            bail!("Octane: grain boundaries don't run from 0 up to {total}");
        }
        let groups = (total as usize).div_ceil(GROUP_SAMPLES);
        let audio = r.bytes(groups * GROUP_BYTES)?;
        if r.pos() != data.len() {
            bail!("Octane: {} bytes after the samples", data.len() - r.pos());
        }
        let mut samples = Vec::with_capacity(groups * GROUP_SAMPLES);
        for g in audio.as_chunks::<GROUP_BYTES>().0 {
            decode_group([g[0], g[1], g[2], g[3]], &g[4..], &mut samples)?;
        }
        samples.truncate(total as usize);
        Ok(Self {
            min_rpm,
            max_rpm,
            noise: flags & 0x8000 != 0,
            grains,
            wave: Wave { rate, samples },
        })
    }

    /// The engine speed grain `k` was recorded at: one cycle (two turns) in its length.
    pub fn grain_rpm(&self, k: usize) -> f32 {
        let len = self.grains[k + 1] - self.grains[k];
        120.0 * self.wave.rate as f32 / len as f32
    }
}

/// Whether an Octane layer was recorded with the throttle open or closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pedal {
    Accel,
    Decel,
}

/// A car's engine sound: its Octane layers, its idle recordings and how loud each
/// plays.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineSound {
    /// Each layer's asset name and pedal.
    pub layers: Vec<(String, Pedal, Octane)>,
    pub idle: Vec<(String, Wave)>,
    pub mix: EngineMix,
    /// The one-shots' recordings (`mix.shots`), each asset's variations by its name;
    /// one that can't be read is left out.
    pub shots: HashMap<String, Vec<Wave>>,
}

impl EngineSound {
    /// Reads the engine sound of `car` (a vehicle name, e.g. `car_nissan_gtr_2017`)
    /// from `store`: the Octane assets and idle renders its `_engineexhaust` patch
    /// imports, and the mix it configures, its exhaust noise tiers at the player's
    /// exhaust `timbre` (0 stock to 1, [`crate::engine_patch::NoiseTiers::set_timbre`]):
    /// only the tiers that play at it are read.
    pub fn read(store: &Store, car: &str, timbre: f32) -> Result<Self> {
        let car = car.to_lowercase();
        let short = car.strip_prefix("car_").unwrap_or(&car);
        let name = format!("audio/vehicles/cars/{short}/{short}_engineexhaust");
        let mut entries = store.entries()?;
        let Some(asset) = store.ebx(&name) else {
            bail!("no ebx named {name}");
        };
        let data = entries.read(asset.location)?;
        let p = Partition::parse(&data)?;
        let mut names: Vec<String> = p
            .imports
            .iter()
            .filter_map(|i| {
                let at = store.partitions(&i.partition).ok()?.next()?;
                Some(store.ebx_at(at)?.1.name.to_lowercase())
            })
            .collect();
        let chunks = store.whole_chunks();
        let mut sound = Self {
            layers: Vec::new(),
            idle: Vec::new(),
            mix: EngineMix::read(store, &p).map_err(|e| crate::Error(format!("{name}: {e}")))?,
            shots: HashMap::new(),
        };
        sound.mix.noise.set_timbre(timbre);
        // The exhaust noise's tiers may name ramps only an ancestor imports.
        let tiers = &sound.mix.noise;
        names.extend(tiers.accel.iter().chain(&tiers.decel).flatten().cloned());
        names.sort();
        names.dedup();
        for n in sound.mix.shots.recordings() {
            let Ok(streams) = variations(store, &mut entries, &chunks, n, MOST_SHOTS) else {
                continue;
            };
            let waves: Vec<Wave> = (streams.iter())
                .filter_map(|b| decode_sps(b).ok())
                .filter(|w| !w.samples.is_empty())
                .collect();
            if !waves.is_empty() {
                sound.shots.insert(n.to_owned(), waves);
            }
        }
        for n in names {
            let leaf = n.rsplit('/').next().unwrap_or(&n).to_owned();
            let tier = sound.mix.noise.weight_of(&leaf, sound.mix.noise.control);
            if n.contains("/octanedata/") || n.contains("/customized_noise_ramps/") {
                // A tier the patch doesn't play isn't read.
                if tier <= 0.0 {
                    continue;
                }
                let pedal = if leaf.contains("_decel_") {
                    Pedal::Decel
                } else {
                    Pedal::Accel
                };
                let o = octane(store, &mut entries, &chunks, &n)?;
                sound.layers.push((leaf, pedal, o));
            } else if n.contains("/renders/") && leaf.contains("_idle_") {
                let bytes = chunk(store, &mut entries, &chunks, &n)?;
                let w = decode_sps(&bytes).map_err(|e| crate::Error(format!("{n}: {e}")))?;
                sound.idle.push((leaf, w));
            }
        }
        if sound.layers.is_empty() {
            bail!("{name}: imports no Octane assets");
        }
        Ok(sound)
    }
}

/// The Octane asset `name` (an ebx name), decoded.
fn octane(
    store: &Store,
    entries: &mut crate::store::Entries,
    chunks: &HashMap<[u8; 16], Location>,
    name: &str,
) -> Result<Octane> {
    let bytes = chunk(store, entries, chunks, name)?;
    Octane::parse(&bytes).map_err(|e| crate::Error(format!("{name}: {e}")))
}

/// Reads the Octane asset `name` (an ebx name, e.g. one of `NoiseTiers`' ramps).
pub fn read_octane(store: &Store, name: &str) -> Result<Octane> {
    let mut entries = store.entries()?;
    octane(store, &mut entries, &store.whole_chunks(), name)
}

/// The most variations read of a one-shot (the GT-R's pops have 19): enough that a
/// run of pops doesn't repeat (decided by Claude).
pub const MOST_SHOTS: usize = 12;

/// The first chunk of the sound asset `name`: its first instance's `Chunks[0].ChunkId`.
fn chunk(
    store: &Store,
    entries: &mut crate::store::Entries,
    chunks: &HashMap<[u8; 16], Location>,
    name: &str,
) -> Result<Vec<u8>> {
    let mut all = variations(store, entries, chunks, name, 1)?;
    Ok(all.swap_remove(0))
}

/// Up to `most` chunks of the sound asset `name`, in its first instance's `Chunks`
/// order: a wave asset's variations, each its own SPS stream. At least one.
pub(crate) fn variations(
    store: &Store,
    entries: &mut crate::store::Entries,
    chunks: &HashMap<[u8; 16], Location>,
    name: &str,
    most: usize,
) -> Result<Vec<Vec<u8>>> {
    let Some(asset) = store.ebx(name) else {
        bail!("no ebx named {name}");
    };
    let data = entries.read(asset.location)?;
    let p = Partition::parse(&data)?;
    let Some(i) = p.instances.first() else {
        bail!("{name}: no instances");
    };
    let listed = elements(&p, p.object(i), "Chunks")?;
    if listed.is_empty() {
        bail!("{name}: no chunks");
    }
    let mut out = Vec::new();
    for c in listed.iter().take(most) {
        let id = match c {
            Value::Struct(o) => match field(&p, *o, "ChunkId")? {
                Some(Value::Guid(g)) => g,
                other => bail!("{name}: ChunkId is {other:?}"),
            },
            other => bail!("{name}: a chunk is {other:?}"),
        };
        let Some(&at) = chunks.get(&guid_order(id)) else {
            bail!("{name}: chunk not in the store");
        };
        out.push(entries.read(at)?);
    }
    Ok(out)
}

/// The most variations read of a crash's recording ([`crash_waves`]).
pub const MOST_CRASHES: usize = 8;

/// The recordings of what breaks when a car hits it: the wave asset whose partition is
/// `guid` ([`crate::level::Crash`]), up to [`MOST_CRASHES`] of its variations, each mixed
/// down to one channel; `chunks` is [`Store::whole_chunks`], read once for them all.
pub fn crash_waves(
    store: &Store,
    entries: &mut crate::store::Entries,
    chunks: &HashMap<[u8; 16], Location>,
    guid: &[u8; 16],
) -> Result<Vec<Wave>> {
    let Some(name) = store.partition_name(guid) else {
        bail!("no wave asset {guid:02x?}");
    };
    (variations(store, entries, chunks, name, MOST_CRASHES)?.iter())
        .map(|b| decode_sps(b).map_err(|e| crate::Error(format!("{name}: {e}"))))
        .collect()
}

/// The wave assets of a car's tyre skids on dry asphalt: sliding sideways, spinning
/// up and locked.
pub const SKID_LATERAL: &str = "audio/cars/tires/1_hashtag/asphalt/wheel_asphalt_dry_lat1";
pub const SKID_PEEL: &str = "audio/cars/tires/1_hashtag/asphalt/wheel_asphalt_dry_peel";
pub const SKID_LOCK: &str = "audio/cars/tires/1_hashtag/asphalt/wheel_asphalt_dry_lock";
/// The wave asset of a blow's low thump, every collision's, under its metal impact.
pub const THUMP: &str = "audio/collisions/lfe/impact_lfe";
/// The wave assets of the metal impacts (EA layer 3): a car against a car, and against
/// a guardrail, slow and fast.
pub const CAR_IMPACT: &str = "audio/collisions/impacts_car/imp_car";
pub const WALL_SLOW: &str = "audio/collisions/props/propimpact_metal_solid_barrier_low_speed";
pub const WALL_FAST: &str = "audio/collisions/props/propimpact_metal_solid_barrier_high_speed";
/// The wave asset of the wind past a moving car (`AerodynamicsPatch`'s loop: four
/// channels of PCM, mixed down to one).
pub const WIND: &str = "audio/cars/carboltons/aerodynamics/veh_aero_intense";
/// The wave asset of a car's metal scraping along a guardrail (EA layer 3).
pub const WALL_SCRAPE: &str = "audio/collisions/scrapes/impact_scrape_vehiclemetaltometal";
/// The most car impacts read of `CAR_IMPACT`'s 79: enough that a run of blows doesn't
/// repeat, a fraction of the memory and load time (decided by Claude).
pub const MOST_CAR_IMPACTS: usize = 16;

/// A car's sounds beside its engine: its tyres' skid loops, its blows' variations, the
/// wind past it, its scrape along a wall and a tyre bursting and reinflating.
#[derive(Debug, Clone, PartialEq)]
pub struct CarEffects {
    pub lateral: Wave,
    pub peel: Wave,
    pub lock: Wave,
    pub thumps: Vec<Wave>,
    pub car_impacts: Vec<Wave>,
    pub wall_slow: Vec<Wave>,
    pub wall_fast: Vec<Wave>,
    pub wind: Wave,
    pub wall_scrape: Wave,
    pub burst: crate::burst_sound::BurstSound,
}

impl CarEffects {
    /// Reads them from `store`: Heat's shared tyre, collision and burst sounds.
    pub fn read(store: &Store) -> Result<Self> {
        let mut entries = store.entries()?;
        let chunks = store.whole_chunks();
        let mut waves = |name: &str, most: usize| -> Result<Vec<Wave>> {
            (variations(store, &mut entries, &chunks, name, most)?.iter())
                .map(|b| decode_sps(b).map_err(|e| crate::Error(format!("{name}: {e}"))))
                .collect()
        };
        let mut one = |name: &str| waves(name, 1).map(|mut w| w.swap_remove(0));
        let (lateral, peel, lock) = (one(SKID_LATERAL)?, one(SKID_PEEL)?, one(SKID_LOCK)?);
        let (wind, wall_scrape) = (one(WIND)?, one(WALL_SCRAPE)?);
        Ok(Self {
            lateral,
            peel,
            lock,
            thumps: waves(THUMP, usize::MAX)?,
            car_impacts: waves(CAR_IMPACT, MOST_CAR_IMPACTS)?,
            wall_slow: waves(WALL_SLOW, usize::MAX)?,
            wall_fast: waves(WALL_FAST, usize::MAX)?,
            wind,
            wall_scrape,
            burst: crate::burst_sound::BurstSound::read(store)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header word for a group: first and second samples (top 12 bits kept),
    /// predictor and shift.
    fn header(first: i16, second: i16, predictor: u32, shift: u32) -> [u8; 4] {
        let low = (first as u16 as u32 & 0xFFF0) | predictor;
        let high = (second as u16 as u32 & 0xFFF0) | shift;
        (low | high << 16).to_le_bytes()
    }

    #[test]
    fn a_group_starts_with_its_header_samples_and_adds_scaled_nibbles() {
        // Predictor 0 (no prediction), shift 4: a nibble n is (n << 28 >> 12) >> 8 = n * 256.
        let mut nibbles = [0u8; 15];
        nibbles[0] = 0x1F; // +1, then -1
        nibbles[1] = 0x70; // +7, then 0
        let mut out = Vec::new();
        decode_group(header(320, -160, 0, 4), &nibbles, &mut out).unwrap();
        assert_eq!(out.len(), GROUP_SAMPLES);
        assert_eq!(&out[..6], &[320, -160, 256, -256, 1792, 0]);
    }

    #[test]
    fn a_group_predicts_from_the_two_samples_before() {
        // Predictor 1 (240/256 of the last), zero nibbles: a decay.
        let mut out = Vec::new();
        decode_group(header(0, 4096, 1, 0), &[0; 15], &mut out).unwrap();
        assert_eq!(&out[..5], &[0, 4096, 3840, 3600, 3375]);
        // Predictor 2 weighs the one before too: 460/256 * 4096 - 208/256 * 0.
        out.clear();
        decode_group(header(0, 4096, 2, 0), &[0; 15], &mut out).unwrap();
        assert_eq!(out[2], ((4096 * 460 + 128) >> 8) as i16);
    }

    #[test]
    fn a_bad_predictor_is_an_error() {
        assert!(decode_group(header(0, 0, 4, 0), &[0; 15], &mut Vec::new()).is_err());
    }

    /// An SPS stream of `n` silent samples at 48 kHz in one data block.
    fn sps(n: u32) -> Vec<u8> {
        let mut d = vec![0x48, 0, 0, 12];
        d.extend((4u32 << 24 | 48_000).to_be_bytes());
        d.extend((1u32 << 30 | n).to_be_bytes());
        let frames = n.div_ceil(128) as usize;
        d.extend((0x44_000000u32 | (8 + 76 * frames) as u32).to_be_bytes());
        d.extend(n.to_be_bytes());
        d.extend(std::iter::repeat_n(0, 76 * frames));
        d.extend([0x45, 0, 0, 4]);
        d
    }

    #[test]
    fn an_sps_stream_decodes_to_its_header_count() {
        let w = decode_sps(&sps(200)).unwrap();
        assert_eq!((w.rate, w.samples.len()), (48_000, 200));
        let mut short = sps(200);
        short.truncate(40);
        assert!(decode_sps(&short).is_err());
        let mut stereo = sps(200);
        stereo[4..8].copy_from_slice(&(4u32 << 24 | 1 << 18 | 48_000).to_be_bytes());
        assert!(decode_sps(&stereo).is_err());
    }

    #[test]
    fn streams_mix_down_to_one_channel_without_their_silent_ones() {
        // A stereo stream (100, 300; -100, 100) and a mono one, silent.
        let streams = [(vec![100, 300, -100, 100], 2), (vec![0, 0], 1)];
        assert_eq!(mix_down(&streams, 3, 2).unwrap(), [200, 0]);
        // All silent: silence.
        assert_eq!(mix_down(&[(vec![0, 0], 1)], 1, 2).unwrap(), [0, 0]);
        // Too short, or the channels don't add up.
        assert!(mix_down(&streams, 3, 3).is_err());
        assert!(mix_down(&streams, 4, 2).is_err());
    }

    #[test]
    fn a_seekable_waves_prefix_is_skipped_to_its_stream() {
        let mut d = vec![0x01, 0x10, 0, 0, 0, 0, 0, 0x14];
        d.extend(sps(200));
        assert_eq!(decode_sps(&d).unwrap().samples.len(), 200);
        assert!(decode_sps(&[0x01, 0x10, 0, 0, 0x48, 0, 0, 0]).is_err());
    }

    #[test]
    fn a_pcm_stream_is_big_endian_samples() {
        let mut d = vec![0x48, 0, 0, 12];
        d.extend((2u32 << 24 | 48_000).to_be_bytes());
        d.extend((1u32 << 30 | 3).to_be_bytes());
        d.extend((0x44_000000u32 | 14).to_be_bytes());
        d.extend(3u32.to_be_bytes());
        d.extend([0x01, 0x00, 0xFF, 0xFF, 0x80, 0x00]);
        d.extend([0x45, 0, 0, 4]);
        let w = decode_sps(&d).unwrap();
        assert_eq!(w.samples, vec![256, -1, -32768]);
        d[19] = 4; // the block says 4 samples, holds 3
        assert!(decode_sps(&d).is_err());
    }

    #[test]
    fn a_pcm_stream_of_two_channels_is_mixed_down() {
        let mut d = vec![0x48, 0, 0, 12];
        d.extend((2u32 << 24 | 1 << 18 | 48_000).to_be_bytes());
        d.extend((1u32 << 30 | 2).to_be_bytes());
        d.extend((0x44_000000u32 | 16).to_be_bytes());
        d.extend(2u32.to_be_bytes());
        // Left, right; left, right: full scale both sides, then opposites.
        d.extend([0x7F, 0xFF, 0x7F, 0xFF, 0x10, 0x00, 0xF0, 0x00]);
        d.extend([0x45, 0, 0, 4]);
        let w = decode_sps(&d).unwrap();
        assert_eq!(w.samples, vec![32767, 0]);
    }

    /// An Octane asset of three grains (lengths 40, 30, 26) at 24 kHz, silent.
    fn octane() -> Vec<u8> {
        let mut d = b"Octn21".to_vec();
        d.extend(0x8000u16.to_le_bytes());
        d.extend(1000f32.to_le_bytes());
        d.extend(5000f32.to_le_bytes());
        for v in [2u32, 3, 96, 24_000, 0, 50, 90, 0, 40, 70, 96] {
            d.extend(v.to_le_bytes());
        }
        d.extend(std::iter::repeat_n(0, 3 * GROUP_BYTES));
        d
    }

    #[test]
    fn an_octane_asset_has_grains_one_cycle_long() {
        let o = Octane::parse(&octane()).unwrap();
        assert_eq!((o.min_rpm, o.max_rpm, o.noise), (1000.0, 5000.0, true));
        assert_eq!(o.grains, vec![0, 40, 70, 96]);
        assert_eq!(o.wave.samples.len(), 96);
        // 40 samples at 24 kHz is one cycle, two turns, at 72,000 rpm.
        assert_eq!(o.grain_rpm(0), 72_000.0);
        let mut long = octane();
        long.push(0);
        assert!(Octane::parse(&long).is_err());
        let mut unsorted = octane();
        unsorted[48..52].copy_from_slice(&80u32.to_le_bytes());
        assert!(Octane::parse(&unsorted).is_err());
        assert!(Octane::parse(&octane()[..60]).is_err());
    }

    /// The GT-R's exhaust noise tiers from the store `NFSH_STORE` points at: stock,
    /// the control is 0 and its own recordings play alone, the shared ramps the patch
    /// names left unread; each ramp decodes as an Octane noise sweep.
    #[test]
    fn reads_the_gtrs_exhaust_noise_tiers_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let s = EngineSound::read(&store, crate::vehicle::DEFAULT_CAR, 0.0).unwrap();
        let t = &s.mix.noise;
        assert_eq!(t.control, 0.0);
        assert_eq!(t.weights(t.control), [1.0, 0.0, 0.0]);
        let leaf =
            |n: &Option<String>| n.as_deref().unwrap().rsplit('/').next().unwrap().to_owned();
        assert_eq!(leaf(&t.accel[0]), "nissan_gtr_2017_accel_exh_noise");
        assert_eq!(leaf(&t.decel[0]), "nissan_gtr_2017_decel_exh_noise");
        let ramps: Vec<String> = [&t.accel[1], &t.accel[2], &t.decel[1], &t.decel[2]]
            .into_iter()
            .map(|n| n.clone().unwrap())
            .collect();
        assert_eq!(
            ramps
                .iter()
                .map(|n| n.rsplit('/').next().unwrap())
                .collect::<Vec<_>>(),
            [
                "6b_sport_accel_exh_rx_noise_porsche_911carrerarsr_1974",
                "6b_race_accel_exh_noise_porsche_991gt3rs_2015",
                "6b_sport_decel_exh_noise_porsche_911carrerarsr_1974",
                "8v_race_decel_exh_noise_tvr_cerbera",
            ]
        );
        // The crossfader's groups: own up to a half, sport to 1, race from 1.
        let fades: Vec<[f32; 2]> = t.fades.iter().map(|f| [f.begin, f.end]).collect();
        assert_eq!(fades, [[0.0, 0.5], [0.5, 1.0], [1.0, 2.0]]);
        assert_eq!(t.weights(0.25), [0.5, 0.5, 0.0]);
        assert_eq!(t.weights(1.0), [0.0, 0.0, 1.0]);
        // Stock, the own noise layers are read and the ramps aren't.
        let names: Vec<&str> = s.layers.iter().map(|l| l.0.as_str()).collect();
        assert!(
            names.contains(&"nissan_gtr_2017_accel_exh_noise"),
            "{names:?}"
        );
        assert!(
            !names
                .iter()
                .any(|n| n.contains("porsche") || n.contains("tvr"))
        );
        // The timbre turned up, the sport ramps play beside the own; the race's don't.
        let c = EngineSound::read(&store, crate::vehicle::DEFAULT_CAR, 1.0).unwrap();
        assert!((c.mix.noise.control - 0.2).abs() < 1e-6);
        let names: Vec<&str> = c.layers.iter().map(|l| l.0.as_str()).collect();
        assert!(names.iter().any(|n| n.contains("_sport_")), "{names:?}");
        assert!(!names.iter().any(|n| n.contains("_race_")), "{names:?}");
        for n in &ramps {
            let o = read_octane(&store, n).unwrap();
            // Version 2.0, its flags 0: noise by the graph's player, not its flag.
            assert!(o.grains.len() > 300 && o.wave.rate == 48_000, "{n}");
            assert!(o.min_rpm > 1000.0 && o.max_rpm > 6000.0, "{n}");
        }
    }

    /// The GT-R's engine sound from the store `NFSH_STORE` points at: its ten Octane
    /// layers sweep its rpm one cycle per grain, and its idle renders decode.
    #[test]
    fn reads_the_gtrs_engine_sound_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let s = EngineSound::read(&store, crate::vehicle::DEFAULT_CAR, 0.0).unwrap();
        let accel = s.layers.iter().filter(|l| l.1 == Pedal::Accel).count();
        assert_eq!((accel, s.layers.len() - accel), (6, 4));
        let (_, _, exh) = (s.layers.iter())
            .find(|l| l.0 == "nissan_gtr_2017_accel_exh_tone")
            .unwrap();
        assert_eq!((exh.wave.rate, exh.wave.samples.len()), (24_000, 307_208));
        assert_eq!((exh.grains.len(), exh.noise), (396, false));
        // The sweep starts one cycle in 2,085 samples (1,381 rpm) and ends near its top.
        assert_eq!(exh.grains[1], 2085);
        assert!((exh.grain_rpm(0) - exh.min_rpm).abs() < 5.0);
        assert!((exh.grain_rpm(394) - exh.max_rpm).abs() < 60.0);
        let idle: Vec<_> = s
            .idle
            .iter()
            .map(|(n, w)| (n.as_str(), w.rate, w.samples.len()))
            .collect();
        assert!(
            idle.contains(&("nissan_gtr_2017_idle_exh", 48_000, 390_237)),
            "{idle:?}"
        );
        // Its patch: 1,100 to 6,400 rpm, the idle fading out over the first fifth.
        let m = &s.mix;
        assert_eq!((m.idle_rpm, m.max_rpm, m.idle_pitch), (1100.0, 6400.0, 0.1));
        assert_eq!((m.fade_in.input[1], m.idle_fade.input[1]), (0.1, 0.2));
        assert!((m.idle_fade.at(0.0) - 1.0).abs() < 1e-3 && m.idle_fade.at(0.2) < 1e-3);
        // The accelerating engine: its trim (-1 dB), -12 dB at idle rising to 0 at
        // the top, silent with no load.
        let eng = m.layer("nissan_gtr_2017_accel_eng_tone").unwrap();
        let db = |g: f32| 20.0 * g.log10();
        assert!((db(eng.gain(1.0, 1.0, 1.0)) + 1.0).abs() < 0.01);
        assert!((db(eng.gain(0.0, 1.0, 1.0)) + 13.0).abs() < 0.01);
        assert_eq!(eng.gain(1.0, 0.0, 0.0), 0.0);
        // The decelerating exhaust: full off the throttle, from -5 dB at idle (the
        // exhaust's floor) to 0 at the top; gone under full load.
        let exh = m.layer("nissan_gtr_2017_decel_exh_tone").unwrap();
        assert!(db(exh.gain(1.0, -1.0, 0.0)).abs() < 0.01);
        assert!((db(exh.gain(0.0, -1.0, 0.0)) + 5.0).abs() < 0.01);
        assert!(exh.gain(1.0, 1.0, 1.0) < 1e-3);
        // Its one-shots: stock, no pops; fully customised, the limiter pops nearly
        // always (0.8 × 1.75, clamped) and backfires at the top a fifth of the time
        // (1 × 0.13 × 1.75); a click at -20 dB, the ignition at -4.
        let sh = &m.shots;
        use crate::engine_shots::Kind;
        assert_eq!(sh.chance(Kind::LimiterPop, 1.0, 0.0), 0.0);
        assert_eq!(sh.chance(Kind::LimiterPop, 1.0, 1.0), 1.0);
        let backfire = sh.chance(Kind::Backfire, 1.0, 1.0);
        assert!((backfire - 0.2275).abs() < 0.01, "{backfire}");
        assert_eq!(sh.chance(Kind::Backfire, 0.2, 1.0), 0.0);
        assert_eq!(
            (sh.click_db, sh.ignition_db, sh.burble_db),
            (-20.0, -4.0, -18.0)
        );
        // Band 0 (no upgrades): the patch's first pops and backfires, at -5 dB.
        assert_eq!(sh.band(1.0), 0);
        assert!((sh.db(Kind::Backfire, 1.0, 0.0) + 5.0).abs() < 1e-3);
        let pops = sh.recording(Kind::LimiterPop, 0.0).unwrap();
        assert_eq!(
            pops,
            "audio/cars/carboltons/overrun/subaru_wrx/subaru_wrx_overrun_pop"
        );
        assert!(
            sh.recording(Kind::Backfire, 0.0)
                .unwrap()
                .ends_with("subaru_wrx_overrun_backfire")
        );
        // Each decodes: the pops in variations, the click and the ignition.
        assert!(s.shots[pops].len() > 1, "{}", s.shots[pops].len());
        for n in sh.recordings() {
            let w = &s.shots.get(n).unwrap_or_else(|| panic!("{n} not read"))[0];
            assert!(w.samples.len() > 100 && w.rate >= 22_050, "{n}");
        }
        assert!(
            sh.click
                .as_deref()
                .unwrap()
                .ends_with("veh_revlimiter_throttleclick_1")
        );
        assert!(
            sh.ignition
                .as_deref()
                .unwrap()
                .ends_with("nissan_gtr_2017_ignition")
        );
    }

    /// A lamp's and a tree's crash recordings decode from the store `NFSH_STORE` points
    /// at, found by their partitions' GUIDs as the level gives them.
    #[test]
    fn reads_a_lamps_and_a_trees_crash_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let mut entries = store.entries().unwrap();
        let chunks = store.whole_chunks();
        for name in [
            "audio/collisions/props/propnewwave/propnewwave_metal_pole_solid_nwa",
            "audio/collisions/props/destructibles_vegetation_treetrunk_small",
        ] {
            let data = entries.read(store.ebx(name).unwrap().location).unwrap();
            let guid = Partition::parse(&data).unwrap().header.guid;
            let waves = crash_waves(&store, &mut entries, &chunks, &guid).unwrap();
            let lens: Vec<_> = waves.iter().map(|w| (w.rate, w.samples.len())).collect();
            eprintln!("{name}: {lens:?}");
            assert!(!waves.is_empty() && waves.len() <= MOST_CRASHES, "{name}");
            assert!(
                waves
                    .iter()
                    .all(|w| w.rate >= 22_050 && w.samples.len() > 1000),
                "{name}"
            );
        }
        assert!(crash_waves(&store, &mut entries, &chunks, &[0; 16]).is_err());
    }

    /// Heat's skid loops, blows, wind and scrape decode from the store `NFSH_STORE` points at.
    #[test]
    fn reads_the_skids_and_blows_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let e = CarEffects::read(&store).unwrap();
        for w in [&e.lateral, &e.peel, &e.lock] {
            // A loop of a second or more.
            assert!(
                w.samples.len() as u32 > w.rate,
                "{} at {}",
                w.samples.len(),
                w.rate
            );
        }
        assert_eq!(e.thumps.len(), 9);
        assert_eq!(
            (e.thumps[0].rate, e.thumps[0].samples.len()),
            (48_000, 33_145)
        );
        // The metal impacts, EA layer 3: as many as listed, each a half to two and a half seconds of
        // sound at 48,000 Hz, reaching near full scale.
        let counts = [&e.car_impacts, &e.wall_slow, &e.wall_fast].map(|v| v.len());
        assert_eq!(counts, [MOST_CAR_IMPACTS, 4, 9]);
        for w in e.car_impacts.iter().chain(&e.wall_slow).chain(&e.wall_fast) {
            assert_eq!(w.rate, 48_000);
            assert!(
                (16_000..200_000).contains(&w.samples.len()),
                "{}",
                w.samples.len()
            );
            let peak = w.samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!(peak > 8_000, "{peak}");
        }
        // The wind, four channels mixed down: ten and a half seconds at 48,000 Hz. The
        // scrape, EA layer 3 behind a 752-byte seek table: under half a second.
        assert_eq!((e.wind.rate, e.wind.samples.len()), (48_000, 502_740));
        assert_eq!(
            (e.wall_scrape.rate, e.wall_scrape.samples.len()),
            (48_000, 21_360)
        );
        for w in [&e.wind, &e.wall_scrape] {
            let peak = w.samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!(peak > 2_000, "{peak}");
        }
    }
}
