//! Heat's car sounds: EA-XAS ADPCM, the SPS streams a wave asset's chunk holds, and the
//! Octane assets a car's engine is made from (one engine cycle per grain). Described in
//! `docs/FORMATS.md`, "Engine sound".

use std::collections::HashMap;

use crate::ebx::{Partition, Value};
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

/// Decodes an SPS stream (a wave asset's chunk) in EA-XAS v1, one channel: a header
/// block (`0x48`) giving the codec, channels, rate and sample count, data blocks
/// (`0x44`) of frames, and an end block (`0x45`).
pub fn decode_sps(data: &[u8]) -> Result<Wave> {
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
    if codec != 4 || channels != 1 {
        bail!(
            "SPS stream: codec {codec} with {channels} channels; only EA-XAS v1 (4) mono is read"
        );
    }
    if rate == 0 {
        bail!("SPS stream: rate 0");
    }
    r.bytes(size - 12)?;
    let total = (count & 0x1FFF_FFFF) as usize;
    let mut samples = Vec::with_capacity(total.min(data.len() * 2));
    loop {
        let (kind, size) = block(&mut r)?;
        let body = r.bytes(size - 4)?;
        match kind {
            0x44 => {
                let mut b = Reader::new(body);
                let n = b.u32_be()? as usize;
                let frames = n.div_ceil(FRAME_SAMPLES);
                let bytes = b.bytes(frames * FRAME_BYTES)?;
                let start = samples.len();
                for frame in bytes.as_chunks::<FRAME_BYTES>().0 {
                    for g in 0..4 {
                        let header = [0, 1, 2, 3].map(|k| frame[4 * g + k]);
                        let nibbles: Vec<u8> = (0..15).map(|i| frame[16 + 4 * i + g]).collect();
                        decode_group(header, &nibbles, &mut samples)?;
                    }
                }
                samples.truncate(start + n);
            }
            0x45 => break,
            _ => bail!("SPS stream: unknown block {kind:#04x}"),
        }
    }
    if samples.len() != total {
        bail!(
            "SPS stream: {} samples, the header says {total}",
            samples.len()
        );
    }
    Ok(Wave { rate, samples })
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
    /// Reads an Octane chunk: `Octn21`, a flags u16, then (little-endian) the rpm range
    /// (two f32), the mark count, the grain count, the sample count, the rate, a word
    /// we don't use, the marks (where the sweep reaches each of that many even steps
    /// of its range), the grain boundaries, and the samples as EA-XAS groups.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        if r.bytes(6)? != b"Octn21" {
            bail!("Octane: not an Octn21 asset");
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

/// A car's engine sound: its Octane layers and its idle recordings.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineSound {
    /// Each layer's asset name and pedal.
    pub layers: Vec<(String, Pedal, Octane)>,
    pub idle: Vec<(String, Wave)>,
}

impl EngineSound {
    /// Reads the engine sound of `car` (a vehicle name, e.g. `car_nissan_gtr_2017`)
    /// from `store`: the Octane assets and idle renders its `_engineexhaust` patch
    /// imports.
    pub fn read(store: &Store, car: &str) -> Result<Self> {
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
        names.sort();
        names.dedup();
        let chunks = store.whole_chunks();
        let mut sound = Self {
            layers: Vec::new(),
            idle: Vec::new(),
        };
        for n in names {
            let leaf = n.rsplit('/').next().unwrap_or(&n).to_owned();
            if n.contains("/octanedata/") {
                let pedal = if leaf.contains("_decel_") {
                    Pedal::Decel
                } else {
                    Pedal::Accel
                };
                let bytes = chunk(store, &mut entries, &chunks, &n)?;
                let o = Octane::parse(&bytes).map_err(|e| crate::Error(format!("{n}: {e}")))?;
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

/// The first chunk of the sound asset `name`: its first instance's `Chunks[0].ChunkId`.
fn chunk(
    store: &Store,
    entries: &mut crate::store::Entries,
    chunks: &HashMap<[u8; 16], Location>,
    name: &str,
) -> Result<Vec<u8>> {
    let Some(asset) = store.ebx(name) else {
        bail!("no ebx named {name}");
    };
    let data = entries.read(asset.location)?;
    let p = Partition::parse(&data)?;
    let Some(i) = p.instances.first() else {
        bail!("{name}: no instances");
    };
    let id = match elements(&p, p.object(i), "Chunks")?.first() {
        Some(Value::Struct(o)) => match field(&p, *o, "ChunkId")? {
            Some(Value::Guid(g)) => g,
            other => bail!("{name}: ChunkId is {other:?}"),
        },
        _ => bail!("{name}: no chunks"),
    };
    let Some(&at) = chunks.get(&guid_order(id)) else {
        bail!("{name}: chunk not in the store");
    };
    entries.read(at)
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

    /// The GT-R's engine sound from the store `NFSH_STORE` points at: its ten Octane
    /// layers sweep its rpm one cycle per grain, and its idle renders decode.
    #[test]
    fn reads_the_gtrs_engine_sound_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let s = EngineSound::read(&store, crate::vehicle::DEFAULT_CAR).unwrap();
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
    }
}
