//! A UDF 1.02 disc image, written and read back by nfsh itself (`docs/DECISIONS.md`, "The
//! disc image, written by nfsh"): one folder, the root, with the files in the order given,
//! each file's data in one run of sectors, so a drive reads it in sequence.
//!
//! UDF (ECMA-167 with OSTA's UDF 1.02 profile) because a file can be over ISO 9660's
//! 4 GiB; 1.02 because every system that reads UDF reads it. The image is read-only:
//! no free-space bitmap, the partition holds exactly what was written.
//!
//! Where everything goes, in 2048-byte sectors:
//!
//! - 0-15 left empty, 16-18 the volume recognition sequence (BEA01, NSR02, TEA01);
//! - 32-37 the volume descriptors, 48-53 their reserve copy, 64-65 the integrity record;
//! - 256 and the last sector: the anchors pointing at the descriptors;
//! - from 257 the partition: the file set, the root's entry and its directory, every
//!   file's entry, then the files' data back to back.

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use frostbite::{Error, Result};

pub const SECTOR: u64 = 2048;
const S: usize = SECTOR as usize;
/// The first anchor; the partition starts after it.
const ANCHOR: u64 = 256;
const PARTITION: u64 = ANCHOR + 1;
const MAIN_VDS: u64 = 32;
const RESERVE_VDS: u64 = 48;
const VDS_SECTORS: u64 = 6;
const INTEGRITY: u64 = 64;
/// A short allocation descriptor's length has 30 bits: the longest whole-sector extent.
pub const MAX_EXTENT: u64 = (1 << 30) - SECTOR;
/// A file entry's sector after its 176 bytes holds this many 8-byte extents.
const MAX_EXTENTS: u64 = (SECTOR - 176) / 8;
/// The file set descriptor, its terminator and the root's entry; the directory follows.
const ROOT_ENTRY: u64 = 2;
const DIRECTORY: u64 = 3;
/// Unique ids 1-15 are reserved; the root is 0.
const FIRST_ID: u64 = 16;
const UDF_REVISION: u16 = 0x0102;
const NAME: &str = "NFSH";

/// Where each file goes, and how long the image is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub names: Vec<String>,
    pub sizes: Vec<u64>,
    /// Each file's first data sector, from the image's start.
    pub starts: Vec<u64>,
    /// The image's sectors.
    pub sectors: u64,
    directory_bytes: u64,
    max_extent: u64,
}

impl Layout {
    pub fn new(files: &[(String, u64)]) -> Result<Self> {
        Self::with_extent(files, MAX_EXTENT)
    }

    fn with_extent(files: &[(String, u64)], max_extent: u64) -> Result<Self> {
        let mut seen = std::collections::HashSet::new();
        for (name, size) in files {
            check_name(name)?;
            // Windows compares names without case.
            if !seen.insert(name.to_lowercase()) {
                return Err(Error(format!("{name}: two files with that name")));
            }
            if size.div_ceil(max_extent) > MAX_EXTENTS {
                return Err(Error(format!("{name}: too big for one UDF file entry")));
            }
        }
        let directory_bytes = fid_len(0)
            + files
                .iter()
                .map(|(n, _)| fid_len(encode(n).len()))
                .sum::<u64>();
        let first_entry = DIRECTORY + directory_bytes.div_ceil(SECTOR);
        let mut lbn = first_entry + files.len() as u64;
        let mut starts = Vec::with_capacity(files.len());
        for (_, size) in files {
            starts.push(PARTITION + lbn);
            lbn += size.div_ceil(SECTOR);
        }
        Ok(Layout {
            names: files.iter().map(|(n, _)| n.clone()).collect(),
            sizes: files.iter().map(|&(_, s)| s).collect(),
            starts,
            // The partition, then the closing anchor.
            sectors: PARTITION + lbn + 1,
            directory_bytes,
            max_extent,
        })
    }

    fn partition_sectors(&self) -> u64 {
        self.sectors - PARTITION - 1
    }

    fn first_entry(&self) -> u64 {
        DIRECTORY + self.directory_bytes.div_ceil(SECTOR)
    }

    /// The sectors that aren't the files' data.
    pub fn overhead(&self) -> u64 {
        self.sectors - self.sizes.iter().map(|s| s.div_ceil(SECTOR)).sum::<u64>()
    }

    fn extents(&self, i: usize) -> Vec<(u64, u32)> {
        let lbn = self.starts[i] - PARTITION;
        let (mut at, mut left) = (0, self.sizes[i]);
        let mut out = Vec::new();
        while left > 0 {
            let len = left.min(self.max_extent);
            out.push((lbn + at / SECTOR, len as u32));
            at += len;
            left -= len;
        }
        out
    }
}

fn check_name(name: &str) -> Result<()> {
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.chars().any(|c| c == '/' || c == '\\' || c == '\0');
    if bad {
        return Err(Error(format!("{name:?}: not a file name for a disc")));
    }
    if encode(name).len() > 255 {
        return Err(Error(format!("{name}: name too long for UDF")));
    }
    Ok(())
}

/// OSTA compressed Unicode: 8 then Latin-1 bytes, or 16 then big-endian UTF-16.
fn encode(name: &str) -> Vec<u8> {
    if name.chars().all(|c| (c as u32) < 256) {
        std::iter::once(8)
            .chain(name.chars().map(|c| c as u8))
            .collect()
    } else {
        std::iter::once(16)
            .chain(name.encode_utf16().flat_map(u16::to_be_bytes))
            .collect()
    }
}

fn decode(bytes: &[u8]) -> Result<String> {
    match bytes.split_first() {
        Some((8, rest)) => Ok(rest.iter().map(|&b| b as char).collect()),
        Some((16, rest)) if rest.len() % 2 == 0 => {
            let units: Vec<u16> = rest
                .chunks(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16(&units).map_err(|_| Error("bad UTF-16 name".into()))
        }
        _ => Err(Error("bad UDF name".into())),
    }
}

/// A file identifier descriptor's bytes, padded to four.
fn fid_len(name_len: usize) -> u64 {
    (38 + name_len as u64).next_multiple_of(4)
}

/// ECMA-167's descriptor CRC: CRC-ITU-T, x^16 + x^12 + x^5 + 1, from zero.
fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn put16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}
fn put32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn put64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}
fn get16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn get32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
fn get64(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

/// Fills a descriptor's 16-byte tag: its id, where it is, the CRC of the `len` bytes
/// after the tag, and the tag's own checksum.
fn tag(b: &mut [u8], id: u16, location: u32, len: usize) {
    put16(b, 0, id);
    put16(b, 2, 2);
    put16(b, 6, 1);
    let crc = crc16(&b[16..16 + len]);
    put16(b, 8, crc);
    put16(b, 10, len as u16);
    put32(b, 12, location);
    b[4] = 0;
    b[4] = b[..16].iter().fold(0u8, |s, &x| s.wrapping_add(x));
}

/// Checks a descriptor's tag; its id when it is right.
fn check_tag(b: &[u8], location: u32) -> Result<u16> {
    let sum = b[..16]
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != 4)
        .fold(0u8, |s, (_, &x)| s.wrapping_add(x));
    let len = usize::from(get16(b, 10));
    if sum != b[4] || get32(b, 12) != location || 16 + len > b.len() {
        return Err(Error(format!("bad UDF tag at {location}")));
    }
    if crc16(&b[16..16 + len]) != get16(b, 8) {
        return Err(Error(format!("bad UDF descriptor CRC at {location}")));
    }
    Ok(get16(b, 0))
}

fn charspec(b: &mut [u8], at: usize) {
    b[at] = 0;
    let osta = b"OSTA Compressed Unicode";
    b[at + 1..at + 1 + osta.len()].copy_from_slice(osta);
}

/// A d-string of `len` bytes: the name, then how many bytes it took.
fn dstring(b: &mut [u8], at: usize, len: usize, text: &str) {
    let e = encode(text);
    b[at..at + e.len()].copy_from_slice(&e);
    b[at + len - 1] = e.len() as u8;
}

fn regid(b: &mut [u8], at: usize, id: &str, suffix: &[u8]) {
    b[at + 1..at + 1 + id.len()].copy_from_slice(id.as_bytes());
    b[at + 24..at + 24 + suffix.len()].copy_from_slice(suffix);
}

fn domain(b: &mut [u8], at: usize) {
    regid(b, at, "*OSTA UDF Compliant", &UDF_REVISION.to_le_bytes());
}

fn implementation(b: &mut [u8], at: usize) {
    regid(b, at, "*nfsh", &[]);
}

/// The time as ECMA-167 writes it, in UTC, from seconds since 1970.
fn timestamp(b: &mut [u8], at: usize, unix: i64) {
    let (days, secs) = (unix.div_euclid(86_400), unix.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    put16(b, at, 1 << 12); // local time, offset 0 minutes
    put16(b, at + 2, year as i16 as u16);
    b[at + 4] = month as u8;
    b[at + 5] = day as u8;
    b[at + 6] = (secs / 3600) as u8;
    b[at + 7] = (secs / 60 % 60) as u8;
    b[at + 8] = (secs % 60) as u8;
}

/// A long allocation descriptor: an extent in the partition, with a unique id.
fn long_ad(b: &mut [u8], at: usize, len: u32, lbn: u32, id: u32) {
    put32(b, at, len);
    put32(b, at + 4, lbn);
    put32(b, at + 12, id);
}

/// Everything before the files' data, and the closing anchor, as sectors.
fn metadata(l: &Layout, unix: i64) -> (Vec<u8>, Vec<u8>) {
    let head_sectors = PARTITION + l.first_entry() + l.names.len() as u64;
    let mut head = vec![0u8; head_sectors as usize * S];
    let sector = |n: u64| n as usize * S..(n as usize + 1) * S;

    // The volume recognition sequence.
    for (n, id) in [(16, b"BEA01"), (17, b"NSR02"), (18, b"TEA01")] {
        let r = sector(n);
        let b = &mut head[r];
        b[1..6].copy_from_slice(id);
        b[6] = 1;
    }

    let parts = l.partition_sectors() as u32;
    for start in [MAIN_VDS, RESERVE_VDS] {
        let at = |k: u64| start + k;
        // The primary volume descriptor.
        let n = at(0);
        let r = sector(n);
        let b = &mut head[r];
        put32(b, 16, 1);
        dstring(b, 24, 32, NAME);
        put16(b, 56, 1);
        put16(b, 58, 1);
        put16(b, 60, 2);
        put16(b, 62, 2);
        put32(b, 64, 1);
        put32(b, 68, 1);
        dstring(b, 72, 128, &format!("{unix:016x}{NAME}"));
        charspec(b, 200);
        charspec(b, 264);
        timestamp(b, 376, unix);
        implementation(b, 388);
        tag(b, 1, n as u32, 496);
        // The implementation use volume descriptor: the logical volume's info.
        let n = at(1);
        let r = sector(n);
        let b = &mut head[r];
        put32(b, 16, 2);
        let mut suffix = [0u8; 8];
        suffix[..2].copy_from_slice(&UDF_REVISION.to_le_bytes());
        regid(b, 20, "*UDF LV Info", &suffix);
        charspec(b, 52);
        dstring(b, 116, 128, NAME);
        implementation(b, 352);
        tag(b, 4, n as u32, 496);
        // The partition descriptor.
        let n = at(2);
        let r = sector(n);
        let b = &mut head[r];
        put32(b, 16, 3);
        put16(b, 20, 1);
        put16(b, 22, 0);
        regid(b, 24, "+NSR02", &[]);
        put32(b, 184, 1); // read-only
        put32(b, 188, PARTITION as u32);
        put32(b, 192, parts);
        implementation(b, 196);
        tag(b, 5, n as u32, 496);
        // The logical volume descriptor, with one type 1 partition map.
        let n = at(3);
        let r = sector(n);
        let b = &mut head[r];
        put32(b, 16, 4);
        charspec(b, 20);
        dstring(b, 84, 128, NAME);
        put32(b, 212, SECTOR as u32);
        domain(b, 216);
        long_ad(b, 248, SECTOR as u32, 0, 0);
        put32(b, 264, 6);
        put32(b, 268, 1);
        implementation(b, 272);
        put32(b, 432, 2 * SECTOR as u32);
        put32(b, 436, INTEGRITY as u32);
        b[440] = 1;
        b[441] = 6;
        put16(b, 442, 1);
        put16(b, 444, 0);
        tag(b, 6, n as u32, 430);
        // The unallocated space descriptor: none.
        let n = at(4);
        let r = sector(n);
        let b = &mut head[r];
        put32(b, 16, 5);
        tag(b, 7, n as u32, 8);
        let n = at(5);
        let r = sector(n);
        tag(&mut head[r], 8, n as u32, 496);
    }

    // The integrity record: closed, with the counts.
    let files = l.names.len() as u32;
    let r = sector(INTEGRITY);
    let b = &mut head[r];
    timestamp(b, 16, unix);
    put32(b, 28, 1);
    put64(b, 40, FIRST_ID + u64::from(files));
    put32(b, 72, 1);
    put32(b, 76, 46);
    put32(b, 80, 0);
    put32(b, 84, parts);
    implementation(b, 88);
    put32(b, 120, files);
    put32(b, 124, 1);
    put16(b, 128, UDF_REVISION);
    put16(b, 130, UDF_REVISION);
    put16(b, 132, UDF_REVISION);
    tag(b, 9, INTEGRITY as u32, 118);
    let r = sector(INTEGRITY + 1);
    tag(&mut head[r], 8, INTEGRITY as u32 + 1, 496);

    let anchor = |location: u64| {
        let mut b = vec![0u8; S];
        put32(&mut b, 16, (VDS_SECTORS * SECTOR) as u32);
        put32(&mut b, 20, MAIN_VDS as u32);
        put32(&mut b, 24, (VDS_SECTORS * SECTOR) as u32);
        put32(&mut b, 28, RESERVE_VDS as u32);
        tag(&mut b, 2, location as u32, 496);
        b
    };
    let r = sector(ANCHOR);
    head[r].copy_from_slice(&anchor(ANCHOR));

    // The partition: the file set descriptor and its terminator.
    let p = PARTITION as usize * S;
    let b = &mut head[p..p + S];
    timestamp(b, 16, unix);
    put16(b, 28, 3);
    put16(b, 30, 3);
    put32(b, 32, 1);
    put32(b, 36, 1);
    charspec(b, 48);
    dstring(b, 112, 128, NAME);
    charspec(b, 240);
    dstring(b, 304, 32, NAME);
    long_ad(b, 400, SECTOR as u32, ROOT_ENTRY as u32, 0);
    domain(b, 416);
    tag(b, 256, 0, 496);
    tag(&mut head[p + S..p + 2 * S], 8, 1, 496);

    // The root's entry, its directory, then each file's entry.
    let entry = |b: &mut [u8], lbn: u64, kind: u8, size: u64, extents: &[(u64, u32)], id| {
        put16(b, 16 + 4, 4); // strategy 4
        put16(b, 16 + 8, 1);
        b[16 + 11] = kind;
        put32(b, 36, u32::MAX);
        put32(b, 40, u32::MAX);
        put32(b, 44, 0x2529); // read and execute for owner, group and others
        put16(b, 48, 1);
        put64(b, 56, size);
        put64(b, 64, size.div_ceil(SECTOR));
        for at in [72, 84, 96] {
            timestamp(b, at, unix);
        }
        put32(b, 108, 1);
        implementation(b, 128);
        put64(b, 160, id);
        put32(b, 172, 8 * extents.len() as u32);
        for (k, &(lbn, len)) in extents.iter().enumerate() {
            put32(b, 176 + 8 * k, len);
            put32(b, 180 + 8 * k, lbn as u32);
        }
        tag(b, 261, lbn as u32, 160 + 8 * extents.len());
    };
    let root = p + ROOT_ENTRY as usize * S;
    let dir_extents = [(DIRECTORY, l.directory_bytes as u32)];
    entry(
        &mut head[root..root + S],
        ROOT_ENTRY,
        4,
        l.directory_bytes,
        &dir_extents,
        0,
    );
    let mut dir = Vec::with_capacity(l.directory_bytes as usize);
    let fid = |dir: &mut Vec<u8>, flags: u8, name: &[u8], lbn: u64, id: u64| {
        let start = dir.len();
        let len = fid_len(name.len()) as usize;
        dir.resize(start + len, 0);
        let b = &mut dir[start..];
        put16(b, 16, 1);
        b[18] = flags;
        b[19] = name.len() as u8;
        long_ad(b, 20, SECTOR as u32, lbn as u32, id as u32);
        b[38..38 + name.len()].copy_from_slice(name);
        let location = DIRECTORY + (start as u64) / SECTOR;
        tag(b, 257, location as u32, len - 16);
    };
    fid(&mut dir, 0x0a, &[], ROOT_ENTRY, 0);
    for (i, name) in l.names.iter().enumerate() {
        let lbn = l.first_entry() + i as u64;
        fid(&mut dir, 0, &encode(name), lbn, FIRST_ID + i as u64);
    }
    let d = p + DIRECTORY as usize * S;
    head[d..d + dir.len()].copy_from_slice(&dir);
    for i in 0..l.names.len() {
        let lbn = l.first_entry() + i as u64;
        let at = p + lbn as usize * S;
        entry(
            &mut head[at..at + S],
            lbn,
            5,
            l.sizes[i],
            &l.extents(i),
            FIRST_ID + i as u64,
        );
    }
    (head, anchor(l.sectors - 1))
}

/// Writes the image of `files` (each with where to read it) to `out`; `unix` is the time
/// every descriptor records.
pub fn write(out: &Path, l: &Layout, sources: &[&Path], unix: i64) -> Result<()> {
    let err = |p: &Path, e: std::io::Error| Error(format!("{}: {e}", p.display()));
    let (head, tail) = metadata(l, unix);
    let mut w = BufWriter::with_capacity(1 << 20, File::create(out).map_err(|e| err(out, e))?);
    w.write_all(&head).map_err(|e| err(out, e))?;
    for (i, &src) in sources.iter().enumerate() {
        let f = File::open(src).map_err(|e| err(src, e))?;
        let copied = std::io::copy(&mut f.take(l.sizes[i] + 1), &mut w).map_err(|e| err(src, e))?;
        if copied != l.sizes[i] {
            return Err(Error(format!(
                "{}: {copied} bytes, the plan has {}",
                src.display(),
                l.sizes[i]
            )));
        }
        let pad = (SECTOR - l.sizes[i] % SECTOR) % SECTOR;
        w.write_all(&vec![0; pad as usize])
            .map_err(|e| err(out, e))?;
    }
    w.write_all(&tail).map_err(|e| err(out, e))?;
    let f = w.into_inner().map_err(|e| err(out, e.into_error()))?;
    f.sync_all().map_err(|e| err(out, e))?;
    Ok(())
}

/// Byte offsets in the image and lengths.
type Extents = Vec<(u64, u64)>;

/// A file the image holds: its name, size and where its bytes are, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub size: u64,
    pub extents: Extents,
}

fn read_sector<R: Read + Seek>(r: &mut R, n: u64) -> Result<Vec<u8>> {
    let mut b = vec![0u8; S];
    r.seek(SeekFrom::Start(n * SECTOR))
        .and_then(|_| r.read_exact(&mut b))
        .map_err(|e| Error(format!("UDF sector {n}: {e}")))?;
    Ok(b)
}

/// Reads a file entry's size and extents (short allocation descriptors only).
fn read_entry<R: Read + Seek>(r: &mut R, part: u64, lbn: u64) -> Result<(u8, u64, Extents)> {
    let b = read_sector(r, part + lbn)?;
    if check_tag(&b, lbn as u32)? != 261 {
        return Err(Error(format!("no UDF file entry at {lbn}")));
    }
    if get16(&b, 16 + 18) & 7 != 0 {
        return Err(Error("UDF entry without short extents".into()));
    }
    let (ea, ad) = (get32(&b, 168) as usize, get32(&b, 172) as usize);
    if 176 + ea + ad > S {
        return Err(Error(format!("UDF file entry at {lbn} overflows")));
    }
    let extents = b[176 + ea..176 + ea + ad]
        .as_chunks::<8>()
        .0
        .iter()
        .map(|c| {
            let len = u64::from(get32(c, 0) & 0x3fff_ffff);
            ((part + u64::from(get32(c, 4))) * SECTOR, len)
        })
        .collect();
    Ok((b[16 + 11], get64(&b, 56), extents))
}

/// Lists the files in an image's root, checking every descriptor on the way.
pub fn list<R: Read + Seek>(r: &mut R) -> Result<Vec<Listed>> {
    let len = r
        .seek(SeekFrom::End(0))
        .map_err(|e| Error(format!("UDF image: {e}")))?;
    if len % SECTOR != 0 || len / SECTOR <= PARTITION {
        return Err(Error("not a UDF image: wrong length".into()));
    }
    let last = len / SECTOR - 1;
    for n in [16, 17] {
        let b = read_sector(r, n)?;
        if &b[1..6] != [b"BEA01", b"NSR02"][n as usize - 16] {
            return Err(Error("not a UDF image: no recognition sequence".into()));
        }
    }
    let mut vds = None;
    for n in [ANCHOR, last] {
        let b = read_sector(r, n)?;
        if check_tag(&b, n as u32)? != 2 {
            return Err(Error(format!("no UDF anchor at {n}")));
        }
        vds = Some((get32(&b, 20), get32(&b, 16)));
    }
    let (vds_at, vds_len) = vds.unwrap();
    let (mut part, mut fsd) = (None, None);
    for n in u64::from(vds_at)..u64::from(vds_at) + u64::from(vds_len) / SECTOR {
        let b = read_sector(r, n)?;
        match check_tag(&b, n as u32)? {
            5 => part = Some((u64::from(get32(&b, 188)), u64::from(get32(&b, 192)))),
            6 => {
                if get32(&b, 212) != SECTOR as u32 {
                    return Err(Error("UDF blocks aren't 2048 bytes".into()));
                }
                fsd = Some(u64::from(get32(&b, 252)));
            }
            8 => break,
            _ => {}
        }
    }
    let ((part, part_len), fsd) = part
        .zip(fsd)
        .ok_or_else(|| Error("UDF image without partition or volume".into()))?;
    if part + part_len > last {
        return Err(Error("UDF partition past the image's end".into()));
    }
    let b = read_sector(r, part + fsd)?;
    if check_tag(&b, fsd as u32)? != 256 {
        return Err(Error("no UDF file set".into()));
    }
    let root = u64::from(get32(&b, 404));
    let (kind, dir_len, dir_extents) = read_entry(r, part, root)?;
    if kind != 4 {
        return Err(Error("UDF root isn't a directory".into()));
    }
    // nfsh writes the directory as one extent, right after the root's entry.
    let [(dir_at, len)] = dir_extents[..] else {
        return Err(Error("UDF directory not in one extent".into()));
    };
    if len != dir_len {
        return Err(Error("UDF directory's length doesn't match".into()));
    }
    let mut dir = vec![0u8; len as usize];
    r.seek(SeekFrom::Start(dir_at))
        .and_then(|_| r.read_exact(&mut dir))
        .map_err(|e| Error(format!("UDF directory: {e}")))?;
    let dir_lbn = dir_at / SECTOR - part;
    let mut out = Vec::new();
    let mut at = 0;
    while at + 38 <= dir.len() {
        let b = &dir[at..];
        let (name_len, iu) = (usize::from(b[19]), usize::from(get16(b, 36)));
        let size = (38 + iu + name_len).next_multiple_of(4);
        if at + size > dir.len() {
            return Err(Error("UDF directory entry overflows".into()));
        }
        // Each is tagged with the block it starts in.
        let location = (dir_lbn + at as u64 / SECTOR) as u32;
        if check_tag(&b[..size], location)? != 257 {
            return Err(Error("bad UDF directory entry".into()));
        }
        if b[18] & 0x08 == 0 {
            if b[18] & 0x02 != 0 {
                return Err(Error("UDF image with a folder: not nfsh's".into()));
            }
            let name = decode(&b[38 + iu..38 + iu + name_len])?;
            let (kind, size, extents) = read_entry(r, part, u64::from(get32(b, 24)))?;
            if kind != 5 || extents.iter().map(|e| e.1).sum::<u64>() != size {
                return Err(Error(format!("{name}: bad UDF file entry")));
            }
            if extents
                .iter()
                .any(|&(at, len)| at + len > (part + part_len) * SECTOR)
            {
                return Err(Error(format!("{name}: past the UDF partition")));
            }
            out.push(Listed {
                name,
                size,
                extents,
            });
        }
        at += size;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_is_ecma_167s() {
        // ECMA-167 7.2.6's example.
        assert_eq!(crc16(&[0x70, 0x6a, 0x77]), 0x3299);
    }

    #[test]
    fn timestamps_are_civil_dates() {
        let mut b = [0u8; 12];
        timestamp(&mut b, 0, 1_765_000_000); // 2025-12-06 05:46:40 UTC
        assert_eq!(get16(&b, 2), 2025);
        assert_eq!(&b[4..9], &[12, 6, 5, 46, 40]);
        timestamp(&mut b, 0, 951_782_400); // 2000-02-29
        assert_eq!((get16(&b, 2), b[4], b[5]), (2000, 2, 29));
    }

    #[test]
    fn names_are_checked() {
        let one = |n: &str| Layout::new(&[(n.to_owned(), 1)]);
        assert!(one("base.nfsh").is_ok());
        assert!(one("ünïcode ✓.txt").is_ok());
        for bad in ["", ".", "..", "a/b", "a\\b", &"x".repeat(255)] {
            assert!(one(bad).is_err(), "{bad:?}");
        }
        let two = [("A.txt".to_owned(), 1), ("a.TXT".to_owned(), 1)];
        assert!(Layout::new(&two).is_err());
        assert_eq!(decode(&encode("ünïcode ✓")).unwrap(), "ünïcode ✓");
    }

    #[test]
    fn the_layout_counts_every_sector() {
        let l = Layout::new(&[("a".into(), 1), ("b".into(), 2049), ("c".into(), 0)]).unwrap();
        // 257 before the partition; set, terminator, root entry, one directory sector,
        // three entries; data 1 + 2 + 0; the closing anchor.
        assert_eq!(l.sectors, 257 + 4 + 3 + 3 + 1);
        assert_eq!(l.overhead(), 257 + 4 + 3 + 1);
        assert_eq!(l.starts, [264, 265, 267]);
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("nfsh-udf-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_image_reads_back_with_every_byte_where_the_layout_put_it() {
        let dir = scratch("image");
        // Enough names to spill the directory over a sector, a file in several extents,
        // an empty one, one a sector exactly, and a name that needs UTF-16.
        let mut files = vec![
            ("README.txt".to_owned(), 5u64),
            ("big.nfsh".to_owned(), 3 * 4096 + 7),
            ("empty".to_owned(), 0),
            ("sector".to_owned(), SECTOR),
            ("ünïcode ✓".to_owned(), 300),
        ];
        for n in 0..60 {
            files.push((format!("part-{n:02}-with-a-long-enough-name.nfsh"), n * 97));
        }
        let mut paths = Vec::new();
        for (k, (name, size)) in files.iter().enumerate() {
            let path = dir.join(format!("{k}"));
            let bytes: Vec<u8> = (0..*size).map(|i| (i as usize * 31 + k) as u8).collect();
            std::fs::write(&path, bytes).unwrap();
            paths.push((name.clone(), path));
        }
        let l = Layout::with_extent(&files, 4096).unwrap();
        assert!(l.directory_bytes > SECTOR);
        let out = dir.join("out.iso");
        let sources: Vec<&Path> = paths.iter().map(|(_, p)| p.as_path()).collect();
        write(&out, &l, &sources, 1_765_000_000).unwrap();
        assert_eq!(std::fs::metadata(&out).unwrap().len(), l.sectors * SECTOR);

        let mut image = File::open(&out).unwrap();
        let listed = list(&mut image).unwrap();
        assert_eq!(listed.len(), files.len());
        let all = std::fs::read(&out).unwrap();
        for (k, (f, (name, path))) in listed.iter().zip(&paths).enumerate() {
            assert_eq!(&f.name, name);
            assert_eq!(f.size, files[k].1);
            if f.size > 0 {
                assert_eq!(f.extents[0].0, l.starts[k] * SECTOR, "{name}");
            }
            let got: Vec<u8> = f
                .extents
                .iter()
                .flat_map(|&(at, len)| all[at as usize..(at + len) as usize].to_vec())
                .collect();
            assert_eq!(got, std::fs::read(path).unwrap(), "{name}");
        }
        assert_eq!(listed[1].extents.len(), 4);

        // A flipped byte in a descriptor is caught.
        let mut bad = all.clone();
        bad[(PARTITION + ROOT_ENTRY) as usize * S + 60] ^= 1;
        std::fs::write(&out, bad).unwrap();
        assert!(list(&mut File::open(&out).unwrap()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_source_that_changed_size_fails() {
        let dir = scratch("changed");
        let path = dir.join("a");
        std::fs::write(&path, [1u8; 10]).unwrap();
        let l = Layout::new(&[("a".into(), 9)]).unwrap();
        assert!(write(&dir.join("o.iso"), &l, &[path.as_path()], 0).is_err());
        let l = Layout::new(&[("a".into(), 11)]).unwrap();
        assert!(write(&dir.join("o.iso"), &l, &[path.as_path()], 0).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
