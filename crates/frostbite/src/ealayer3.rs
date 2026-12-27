//! EA's layer 3 (SPS codec 6, "EALayer3 v2"): MPEG audio layer III granules in EA's own
//! framing, with a prefetch of plain PCM at the start. Each EA frame is one granule; the
//! granules are put back into standard MPEG frames, which `symphonia-bundle-mp3` decodes
//! (the layer III maths: Huffman tables, requantising, the hybrid filter bank). Described
//! in `docs/FORMATS.md`, "EA layer 3".

use symphonia_bundle_mp3::MpaDecoder;
use symphonia_core::codecs::audio::well_known::CODEC_ID_MP3;
use symphonia_core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia_core::packet::Packet;
use symphonia_core::units::{Duration, Timestamp};

use crate::{Result, bail};

/// Samples in one granule, per channel.
pub const GRANULE: usize = 576;

/// Reads bits most significant first.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn read(&mut self, n: u32) -> Result<u64> {
        let mut v = 0u64;
        for _ in 0..n {
            let Some(&byte) = self.data.get(self.at / 8) else {
                bail!("EA layer 3: a frame runs past its data");
            };
            v = (v << 1) | u64::from((byte >> (7 - self.at % 8)) & 1);
            self.at += 1;
        }
        Ok(v)
    }
}

/// Writes bits most significant first.
#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
    bits: usize,
}

impl Writer {
    fn put(&mut self, v: u64, n: u32) {
        for k in (0..n).rev() {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = ((v >> k) & 1) as u8;
            let last = self.bytes.len() - 1;
            self.bytes[last] |= bit << (7 - self.bits % 8);
            self.bits += 1;
        }
    }

    /// Copies `n` bits of `from` starting at bit `at`.
    fn copy(&mut self, from: &[u8], at: usize, n: usize) -> Result<()> {
        let mut r = Bits { data: from, at };
        for _ in 0..n {
            self.put(r.read(1)?, 1);
        }
        Ok(())
    }
}

/// The MPEG header fields an EA frame carries, which its granules share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Header {
    /// MPEG version index: 3 MPEG-1, 2 MPEG-2, 0 MPEG-2.5.
    version: u8,
    rate_index: u8,
    /// 3 mono, otherwise two channels.
    mode: u8,
    mode_extension: u8,
}

impl Header {
    fn mpeg1(self) -> bool {
        self.version == 3
    }

    fn channels(self) -> usize {
        if self.mode == 3 { 1 } else { 2 }
    }

    /// The bits of one channel's granule side information after `part2_3_length`.
    fn side_rest(self) -> u32 {
        if self.mpeg1() { 47 } else { 51 }
    }

    /// The bytes of a standard frame's side information.
    fn side_bytes(self) -> usize {
        match (self.mpeg1(), self.channels()) {
            (true, 1) => 17,
            (true, _) => 32,
            (false, 1) => 9,
            (false, _) => 17,
        }
    }

    fn rate(self) -> u32 {
        let base = [44_100, 48_000, 32_000][self.rate_index as usize];
        match self.version {
            3 => base,
            2 => base / 2,
            _ => base / 4,
        }
    }

    /// The bytes of a rebuilt frame: always the highest bitrate (index 14: 320 kbit/s
    /// for MPEG-1, 160 for MPEG-2 and 2.5), so the granules nearly always fit without
    /// the bit reservoir.
    fn frame_bytes(self) -> usize {
        let (per, kbps) = if self.mpeg1() { (144, 320) } else { (72, 160) };
        per * kbps * 1000 / self.rate() as usize
    }

    /// The most bytes `main_data_begin` can reach back.
    fn most_reservoir(self) -> usize {
        if self.mpeg1() { 511 } else { 255 }
    }
}

/// One EA frame: one granule's side information and main data, and any PCM samples
/// that stand in for its decoded output.
struct Granule {
    header: Header,
    /// 0 or 1: MPEG-1 frames hold two granules; MPEG-2 frames one (always 0).
    index: u8,
    scfsi: [u8; 2],
    /// Per channel: `part2_3_length` (the main data's bits) and the rest of the side
    /// information, as read.
    side: [(usize, u64); 2],
    /// The EA frame's bytes and the bit at which the channels' main data starts.
    main: (usize, usize),
    pcm: Vec<i16>,
}

/// Reads one EA frame at the start of `data`; returns it and its size in bytes.
fn granule(data: &[u8]) -> Result<(Granule, usize)> {
    let mut b = Bits { data, at: 0 };
    let extended = b.read(1)? == 1;
    let _stereo = b.read(1)?;
    let _reserved = b.read(2)?;
    let size = b.read(12)? as usize;
    let (mut offset_mode, mut pcm_samples, mut common_size) = (0, 0, None);
    if extended {
        offset_mode = b.read(2)?;
        let _offset_samples = b.read(10)?;
        pcm_samples = b.read(10)? as usize;
        common_size = Some(b.read(10)? as usize);
    }
    let pre = b.at / 8;
    let header = Header {
        version: b.read(2)? as u8,
        rate_index: b.read(2)? as u8,
        mode: b.read(2)? as u8,
        mode_extension: b.read(2)? as u8,
    };
    if header.version == 1 || header.rate_index == 3 {
        bail!(
            "EA layer 3: a frame header with version {} and rate {}",
            header.version,
            header.rate_index
        );
    }
    if offset_mode != 0 {
        bail!("EA layer 3: offset mode {offset_mode}, only 0 is read");
    }
    let index = b.read(1)? as u8;
    let channels = header.channels();
    let mut scfsi = [0; 2];
    if header.mpeg1() && index == 1 {
        for s in scfsi.iter_mut().take(channels) {
            *s = b.read(4)? as u8;
        }
    }
    let mut side = [(0, 0); 2];
    for s in side.iter_mut().take(channels) {
        *s = (b.read(12)? as usize, b.read(header.side_rest())?);
    }
    let main_at = b.at;
    let bits = main_at - 8 * pre + side.iter().map(|s| s.0).sum::<usize>();
    let common = bits.div_ceil(8);
    if common_size.is_some_and(|c| c != common) {
        bail!("EA layer 3: common size {common_size:?}, the granule holds {common} bytes");
    }
    let pcm_at = pre + common;
    let pcm_end = pcm_at + 2 * pcm_samples * channels;
    if size != pcm_end {
        bail!("EA layer 3: a frame of {size} bytes holds {pcm_end}");
    }
    let Some(pcm_bytes) = data.get(pcm_at..pcm_end) else {
        bail!("EA layer 3: a frame of {size} bytes runs past its data");
    };
    let pcm = pcm_bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&p| i16::from_be_bytes(p))
        .collect();
    Ok((
        Granule {
            header,
            index,
            scfsi,
            side,
            main: (0, main_at),
            pcm,
        },
        size,
    ))
}

/// Builds standard MPEG layer III frames from EA granules. Their main data is laid out
/// as one stream, each frame's as early as `main_data_begin` reaches back (the bit
/// reservoir, over as many frames as it spans), so a granule coded above the frames'
/// 320 kbit/s fits where the ones before were smaller (a crash's recording).
#[derive(Default)]
struct Frames {
    /// Each frame's header and side information, at its full size.
    frames: Vec<Vec<u8>>,
    /// The main data so far, as one stream.
    stream: Vec<u8>,
    /// Per frame, where its main data slot starts in the stream, and in the frame.
    slots: Vec<(usize, usize)>,
    /// How much of the stream the frames so far hold: where the next one's slot starts.
    held: usize,
}

impl Frames {
    /// Adds a frame of `granules` (two for MPEG-1, one otherwise), whose main data lies
    /// in `data` (each granule's EA frame).
    fn push(&mut self, granules: &[(&Granule, &[u8])]) -> Result<()> {
        let h = granules[0].0.header;
        let channels = h.channels();
        let mut main = Writer::default();
        for &(g, data) in granules {
            let mut at = g.main.1;
            for &(len, _) in g.side.iter().take(channels) {
                main.copy(data, at, len)?;
                at += len;
            }
        }
        let size = h.frame_bytes();
        let room = size - 4 - h.side_bytes();
        let need = main.bytes.len();
        // The stream never runs past what the frames hold, so `start <= held`.
        let start = self
            .stream
            .len()
            .max(self.held.saturating_sub(h.most_reservoir()));
        let begin = self.held - start;
        if start + need > self.held + room {
            bail!("EA layer 3: a frame's {need} bytes of main data don't fit");
        }
        let mut frame = Writer::default();
        frame.put(0x7FF, 11);
        frame.put(u64::from(h.version), 2);
        frame.put(1, 2); // layer III
        frame.put(1, 1); // no CRC
        frame.put(14, 4);
        frame.put(u64::from(h.rate_index), 2);
        frame.put(0, 2); // no padding, private bit
        frame.put(u64::from(h.mode), 2);
        frame.put(u64::from(h.mode_extension), 2);
        frame.put(0, 4); // copyright, original, emphasis
        if h.mpeg1() {
            frame.put(begin as u64, 9);
            frame.put(0, if channels == 1 { 5 } else { 3 });
            let scfsi = granules.get(1).map_or([0; 2], |g| g.0.scfsi);
            for s in scfsi.iter().take(channels) {
                frame.put(u64::from(*s), 4);
            }
        } else {
            frame.put(begin as u64, 8);
            frame.put(0, if channels == 1 { 1 } else { 2 });
        }
        for &(g, _) in granules {
            for &(len, rest) in g.side.iter().take(channels) {
                frame.put(len as u64, 12);
                frame.put(rest, h.side_rest());
            }
        }
        let mut bytes = frame.bytes;
        self.stream.resize(start, 0);
        self.stream.extend_from_slice(&main.bytes);
        self.slots.push((self.held, bytes.len()));
        self.held += room;
        bytes.resize(size, 0);
        self.frames.push(bytes);
        Ok(())
    }

    /// The frames, each with its slot of the main data stream.
    fn finish(mut self) -> Vec<Vec<u8>> {
        for (frame, &(at, from)) in self.frames.iter_mut().zip(&self.slots) {
            let held = self.stream.get(at..).unwrap_or_default();
            let n = (frame.len() - from).min(held.len());
            frame[from..from + n].copy_from_slice(&held[..n]);
        }
        self.frames
    }
}

/// An empty second granule, for an MPEG-1 stream that ends on a first one: no main
/// data, so silence.
fn silent(header: Header) -> Granule {
    Granule {
        header,
        index: 1,
        scfsi: [0; 2],
        side: [(0, 0); 2],
        main: (0, 0),
        pcm: Vec::new(),
    }
}

/// Decodes the EA frames in `data` (an SPS stream's data blocks after their sample
/// counts, joined): its samples, the channels interleaved, and the rate. A granule
/// carrying PCM samples (the stream's first two) gives them in place of its decoded
/// output.
pub fn decode(data: &[u8]) -> Result<(Vec<i16>, u32, usize)> {
    let all = granules(data)?;
    decode_granules(data, &all, 0)
}

/// Every EA frame in `data`, each with where it starts.
fn granules(data: &[u8]) -> Result<Vec<Granule>> {
    let mut granules = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (mut g, size) = granule(&data[at..])?;
        g.main.0 = at;
        at += size;
        granules.push(g);
    }
    Ok(granules)
}

/// One stream's samples, its channels interleaved, and its channel count.
pub type Stream = (Vec<i16>, usize);

/// Decodes a stream of `channels` channels held as several streams of one or two (a
/// four-channel siren: two stereo streams), whose EA frames take turns, one per stream:
/// each stream's samples, its channels interleaved, with its channels; and the rate.
/// One stream is [`decode`]'s.
pub fn decode_streams(data: &[u8], channels: usize) -> Result<(Vec<Stream>, u32)> {
    let mut rate = 0;
    let mut out = Vec::new();
    for gs in split(data, channels)? {
        let (samples, r, width) = decode_granules(data, &gs, 0)?;
        rate = r;
        out.push((samples, width));
    }
    Ok((out, rate))
}

/// The EA frames in `data` by stream, as [`decode_streams`] holds them: at least one
/// stream, none empty.
fn split(data: &[u8], channels: usize) -> Result<Vec<Vec<Granule>>> {
    let all = granules(data)?;
    // The streams: the first frames, until their channels make up the whole.
    let mut widths = Vec::new();
    for g in &all {
        if widths.iter().sum::<usize>() >= channels {
            break;
        }
        widths.push(g.header.channels());
    }
    if widths.is_empty() || widths.iter().sum::<usize>() != channels {
        bail!("EA layer 3: frames of {widths:?} channels for a stream of {channels}");
    }
    let n = widths.len();
    let mut split: Vec<Vec<Granule>> = (0..n).map(|_| Vec::new()).collect();
    for (k, g) in all.into_iter().enumerate() {
        if g.header.channels() != widths[k % n] {
            bail!(
                "EA layer 3: frame {k} of {} channels in a stream of {}",
                g.header.channels(),
                widths[k % n]
            );
        }
        split[k % n].push(g);
    }
    Ok(split)
}

/// Granules decoded and thrown away before the ones asked for: a granule's samples come
/// from its own data, the one's before (the filter bank's overlap) and the end of that
/// one's (its history), so two would do; whole MPEG-1 frames, with one to spare.
const LEAD: usize = 4;

/// A long recording decoded a piece at a time, from anywhere in it, each piece the same
/// samples the whole gives.
pub struct Pieces {
    data: Vec<u8>,
    streams: Vec<Vec<Granule>>,
}

impl Pieces {
    /// The EA frames in `data`, of `channels` channels as [`decode_streams`] takes them.
    pub fn new(data: Vec<u8>, channels: usize) -> Result<Self> {
        let streams = split(&data, channels)?;
        Ok(Self { data, streams })
    }

    pub fn rate(&self) -> u32 {
        self.streams[0][0].header.rate()
    }

    /// Granules in each stream; the last may lack one in a file cut short.
    pub fn granules(&self) -> usize {
        self.streams.iter().map(Vec::len).min().unwrap_or(0)
    }

    /// Each stream's samples of `count` granules from the `first`, an even one, fewer at
    /// the end.
    pub fn decode(&self, first: usize, count: usize) -> Result<Vec<Stream>> {
        let end = first.saturating_add(count).min(self.granules());
        if !first.is_multiple_of(2) || first >= end {
            bail!("EA layer 3: no piece from granule {first} to {end}");
        }
        let lead = first.min(LEAD);
        (self.streams.iter())
            .map(|gs| {
                let (samples, _, width) =
                    decode_granules(&self.data, &gs[first - lead..end], lead)?;
                Ok((samples, width))
            })
            .collect()
    }
}

/// Decodes `granules`, EA frames in `data` of one stream, but for the samples of the first
/// `lead`: a piece from the middle of a recording. Empty frames go before a piece, so its
/// first granules have the bit reservoir the ones before it gave them.
fn decode_granules(
    data: &[u8],
    granules: &[Granule],
    lead: usize,
) -> Result<(Vec<i16>, u32, usize)> {
    let Some(first) = granules.first().map(|g| g.header) else {
        bail!("EA layer 3: no frames");
    };
    if granules.iter().any(|g| {
        let h = g.header;
        (h.version, h.rate_index, h.mode) != (first.version, first.rate_index, first.mode)
    }) {
        bail!("EA layer 3: the frames' headers differ");
    }
    let channels = first.channels();
    let per_frame = if first.mpeg1() { 2 } else { 1 };
    let mut frames = Frames::default();
    let tail = silent(first);
    let empty = if lead > 0 { 2 } else { 0 };
    let mut groups: Vec<Vec<&Granule>> = vec![vec![&tail; per_frame]; empty];
    for g in granules {
        if g.index == 0 {
            groups.push(vec![g]);
        } else {
            match groups.last_mut() {
                Some(l) if per_frame == 2 && l.len() == 1 => l.push(g),
                _ => bail!("EA layer 3: a second granule with no first"),
            }
        }
    }
    for group in &mut groups {
        if group.len() < per_frame {
            group.push(&tail);
        }
        let parts: Vec<(&Granule, &[u8])> = group.iter().map(|g| (*g, &data[g.main.0..])).collect();
        frames.push(&parts)?;
    }

    let mut params = AudioCodecParameters::new();
    params.for_codec(CODEC_ID_MP3);
    let mut opts = AudioDecoderOptions::default();
    opts.gapless = false;
    let mut decoder = MpaDecoder::try_new(&params, &opts)
        .map_err(|e| crate::Error(format!("EA layer 3: {e}")))?;
    let mut out = Vec::with_capacity(granules.len() * GRANULE * channels);
    let mut decoded: Vec<i16> = Vec::new();
    let mut unheard = empty * per_frame + lead;
    for (frame, group) in frames.finish().into_iter().zip(&groups) {
        let packet = Packet::new(
            0,
            Timestamp::from(0),
            Duration::from((per_frame * GRANULE) as u32),
            frame,
        );
        let buf = decoder
            .decode(&packet)
            .map_err(|e| crate::Error(format!("EA layer 3: {e}")))?;
        decoded.clear();
        buf.copy_to_vec_interleaved::<i16>(&mut decoded);
        if decoded.len() != group.len() * GRANULE * channels {
            bail!("EA layer 3: a frame decoded to {} samples", decoded.len());
        }
        for (g, samples) in group.iter().zip(decoded.chunks(GRANULE * channels)) {
            if unheard > 0 {
                unheard -= 1;
                continue;
            }
            let n = g.pcm.len().min(samples.len());
            out.extend_from_slice(&g.pcm[..n]);
            out.extend_from_slice(&samples[n..]);
        }
    }
    Ok((out, first.rate(), channels))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An EA frame of MPEG-1 mono at 48,000 Hz: granule `index`, no main data (so
    /// silence), and `pcm` samples standing in for it.
    fn frame(index: u64, pcm: &[i16]) -> Vec<u8> {
        let extended = !pcm.is_empty();
        let mut granule = Writer::default();
        granule.put(3, 2); // MPEG-1
        granule.put(1, 2); // 48,000 Hz
        granule.put(3, 2); // mono
        granule.put(0, 2);
        granule.put(index, 1);
        if index == 1 {
            granule.put(0, 4);
        }
        granule.put(0, 12); // no main data
        granule.put(0, 47);
        let common = granule.bytes.len();
        let pre = if extended { 6 } else { 2 };
        let size = pre + common + 2 * pcm.len();
        let mut w = Writer::default();
        w.put(u64::from(extended), 1);
        w.put(0, 3);
        w.put(size as u64, 12);
        if extended {
            w.put(0, 12); // offset mode and samples
            w.put(pcm.len() as u64, 10);
            w.put(common as u64, 10);
        }
        let mut out = w.bytes;
        out.extend(granule.bytes);
        out.extend(pcm.iter().flat_map(|s| s.to_be_bytes()));
        out
    }

    #[test]
    fn a_frame_is_rebuilt_as_a_standard_mpeg_header() {
        let data = frame(0, &[]);
        let (g, size) = granule(&data).unwrap();
        assert_eq!(size, data.len());
        let mut frames = Frames::default();
        let tail = silent(g.header);
        frames.push(&[(&g, &data[..]), (&tail, &[][..])]).unwrap();
        let frames = frames.finish();
        // Sync, MPEG-1 layer III with no CRC, 320 kbit/s at 48,000 Hz, mono.
        assert_eq!(frames[0][..4], [0xFF, 0xFB, 0xE4, 0xC0]);
        assert_eq!(frames[0].len(), 960);
    }

    #[test]
    fn the_prefetched_pcm_stands_in_for_the_first_granules() {
        let pcm: Vec<i16> = (0..GRANULE as i16).map(|k| k * 50 - 9000).collect();
        let mut data = frame(0, &pcm);
        data.extend(frame(1, &pcm));
        data.extend(frame(0, &[]));
        data.extend(frame(1, &[]));
        let (samples, rate, channels) = decode(&data).unwrap();
        assert_eq!((rate, channels, samples.len()), (48_000, 1, 4 * GRANULE));
        assert_eq!(samples[..GRANULE], pcm[..]);
        assert_eq!(samples[GRANULE..2 * GRANULE], pcm[..]);
        assert!(samples[2 * GRANULE..].iter().all(|&s| s == 0));
    }

    #[test]
    fn a_stream_ending_on_a_first_granule_is_padded_with_silence() {
        let (samples, _, _) = decode(&frame(0, &[])).unwrap();
        assert_eq!(samples, vec![0; 2 * GRANULE]);
    }

    #[test]
    fn a_frame_whose_size_is_wrong_or_cut_short_is_an_error() {
        let mut data = frame(0, &[7; 4]);
        data[1] += 1;
        assert!(decode(&data).is_err());
        let data = frame(0, &[7; 4]);
        for cut in 0..data.len() {
            assert!(decode(&data[..cut]).is_err());
        }
        assert!(decode(&frame(1, &[])).is_err());
    }
}
