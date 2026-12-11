//! Heat's text in one language: every string its UI shows by the hash of its id
//! (`ID_CIRCUIT_D7_01`), from a `FsUITextDatabase`'s two chunks (see `docs/FORMATS.md`,
//! "Text").

use crate::ebx::{Partition, Value};
use crate::level::{field, instance_object};
use crate::store::{Store, guid_order};
use crate::{Result, bail};

/// Where the languages' databases are (`en_us`, `de_de`...).
pub const PREFIX: &str = "localization/textdbs/";
/// The language nfsh shows: its font's atlas holds ASCII alone.
pub const ENGLISH: &str = "en_us";

/// The first number of the strings' chunk and of the characters'.
const STRINGS: u32 = 0x0003_9000;
const CHARACTERS: u32 = 0x0003_9001;
/// Where the strings' chunk's table starts, and from where the two offsets in its header
/// are counted.
const TABLE: usize = 0x94;
const HEADER: usize = 8;

/// One language's strings.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    /// Each string's id hash and where it starts in [`Text::strings`], by hash.
    table: Vec<(u32, u32)>,
    /// The strings one after the other, each ended by a 0.
    strings: Vec<u8>,
    /// The character each byte from 0x80 on stands for.
    high: Vec<u16>,
}

impl Text {
    /// The strings of `language` ([`ENGLISH`]) from `store`.
    pub fn read(store: &Store, language: &str) -> Result<Self> {
        let name = format!("{PREFIX}{language}");
        let Some(asset) = store.ebx(&name) else {
            bail!("no text {name}");
        };
        let mut entries = store.entries()?;
        let data = entries.read(asset.location)?;
        let p = Partition::parse(&data)?;
        let chunks = store.whole_chunks();
        let mut chunk = |of: &str| {
            let id = match field(&p, instance_object(&p, 0)?, of)? {
                Some(Value::Guid(id)) => guid_order(id),
                _ => bail!("{name}: no {of}"),
            };
            match chunks.get(&id) {
                Some(&at) => entries.read(at),
                None => bail!("{name}: its {of} isn't in the store"),
            }
        };
        Self::parse(&chunk("BinaryChunk")?, &chunk("HistogramChunk")?)
    }

    /// The strings in the chunk `strings`, their characters in the chunk `characters`.
    pub fn parse(strings: &[u8], characters: &[u8]) -> Result<Self> {
        let word = |of: &[u8], at: usize| {
            (of.get(at..at + 4)).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        if word(strings, 0) != Some(STRINGS) || word(characters, 0) != Some(CHARACTERS) {
            bail!("not a text database");
        }
        let (Some(count), Some(first)) = (word(strings, 8), word(strings, 16)) else {
            bail!("a text database cut short");
        };
        let first = first as usize + HEADER;
        let Some(table) = strings.get(TABLE..first) else {
            bail!("a text database whose strings start at {first}");
        };
        if table.len() != count as usize * 8 {
            bail!(
                "a text database of {count} strings with a table of {} bytes",
                table.len()
            );
        }
        let mut table: Vec<(u32, u32)> = (0..table.len())
            .step_by(8)
            .filter_map(|at| Some((word(table, at)?, word(table, at + 4)?)))
            .collect();
        table.sort_unstable();
        // Its characters from 12 on, two bytes each: none for the ASCII ones.
        let high = (characters.get(12 + 2 * 0x80..12 + 2 * 0x100))
            .unwrap_or_default()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| u16::from_le_bytes(b))
            .collect();
        Ok(Self {
            table,
            strings: strings[first..].to_vec(),
            high,
        })
    }

    /// The string of `id` (`ID_CIRCUIT_D7_01`); none without one. A character not worked
    /// out (the Asian languages' take more than a byte) reads as `?`.
    pub fn get(&self, id: &str) -> Option<String> {
        let hash = hash(id);
        let k = self.table.binary_search_by_key(&hash, |e| e.0).ok()?;
        let rest = self.strings.get(self.table[k].1 as usize..)?;
        let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        let high = |b: u8| {
            let c = self.high.get(usize::from(b) - 0x80).copied().unwrap_or(0);
            // Below 0x80 it isn't a character: it says how to read the next byte.
            (char::from_u32(u32::from(c)).filter(|&c| c as u32 >= 0x80)).unwrap_or('?')
        };
        Some(
            (rest[..end].iter())
                .map(|&b| if b < 0x80 { char::from(b) } else { high(b) })
                .collect(),
        )
    }

    /// How many strings there are.
    pub fn len(&self) -> usize {
        self.table.len()
    }

    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }
}

/// The hash a string's id is listed by.
pub fn hash(id: &str) -> u32 {
    id.bytes().fold(u32::MAX, |h, b| {
        h.wrapping_mul(33).wrapping_add(u32::from(b))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A database of `strings` by id, its byte 0x81 an apostrophe and 0x80 a shift.
    fn built(strings: &[(&str, &[u8])]) -> (Vec<u8>, Vec<u8>) {
        let mut table: Vec<(u32, u32)> = Vec::new();
        let mut text = Vec::new();
        for (id, s) in strings {
            table.push((hash(id), text.len() as u32));
            text.extend_from_slice(s);
            text.push(0);
        }
        table.sort_unstable();
        let first = TABLE + 8 * table.len();
        let mut out = vec![0u8; TABLE];
        out[..4].copy_from_slice(&STRINGS.to_le_bytes());
        out[8..12].copy_from_slice(&(strings.len() as u32).to_le_bytes());
        out[16..20].copy_from_slice(&((first - HEADER) as u32).to_le_bytes());
        for (h, at) in table {
            out.extend(h.to_le_bytes());
            out.extend(at.to_le_bytes());
        }
        out.extend(text);
        let mut characters = vec![0u8; 12 + 512];
        characters[..4].copy_from_slice(&CHARACTERS.to_le_bytes());
        for (b, c) in [(0x80usize, 2u16), (0x81, 0x2019)] {
            characters[12 + 2 * b..][..2].copy_from_slice(&c.to_le_bytes());
        }
        (out, characters)
    }

    #[test]
    fn a_string_is_found_by_its_id() {
        let (s, c) = built(&[
            ("ID_CIRCUIT_D7_01", b"MCQUEEN"),
            ("ID_B", b"IT\x81S"),
            ("ID_C", b"\x80A"),
        ]);
        let t = Text::parse(&s, &c).unwrap();
        assert_eq!(t.len(), 3);
        assert_eq!(t.get("ID_CIRCUIT_D7_01").as_deref(), Some("MCQUEEN"));
        assert_eq!(t.get("ID_B").as_deref(), Some("IT\u{2019}S"));
        assert_eq!(t.get("ID_C").as_deref(), Some("?A"));
        assert_eq!(t.get("ID_NONE"), None);
    }

    #[test]
    fn a_damaged_database_is_refused_or_read_short() {
        let (s, c) = built(&[("ID_A", b"A"), ("ID_B", b"BEE")]);
        assert!(Text::parse(&s[..12], &c).is_err());
        assert!(Text::parse(&s[..TABLE + 4], &c).is_err());
        assert!(Text::parse(&c, &s).is_err());
        let mut many = s.clone();
        many[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Text::parse(&many, &c).is_err());
        // Cut inside the last string, or no characters: what is there.
        let t = Text::parse(&s[..s.len() - 2], &c[..12]).unwrap();
        assert_eq!(t.get("ID_B").as_deref(), Some("BE"));
        // A string said to start past the end.
        let mut past = s.clone();
        past[TABLE + 4..TABLE + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        let t = Text::parse(&past, &c).unwrap();
        assert!([t.get("ID_A"), t.get("ID_B")].contains(&None));
    }

    #[test]
    fn reads_heats_english() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let t = Text::read(&store, ENGLISH).unwrap();
        assert!(t.len() > 15_000, "{}", t.len());
        assert_eq!(t.get("ID_GAMEMODES_COUNTDOWN_GO").as_deref(), Some("GO!"));
    }
}
