//! Heat's music: which songs each state plays, from its `MusicAsset`s (`docs/FORMATS.md`,
//! "Music"). An asset is asked for by event ("Race_Play"); each event has a phrase, a tree of
//! phrases and segments, whose leaves name a wave under `audio/music/`. Those waves are an
//! install tier: the lists read without them, and a song's wave may be missing.

use std::collections::HashMap;

use crate::ebx::{Object, Partition, Ref, Value};
use crate::level::{class_ref, elements, field, float, instance_object};
use crate::progression::{ebx, int};
use crate::store::{Entries, Store};
use crate::{Location, Result, bail};

const GARAGE: &str = "audio/music/roboto/roboto_licensedmusic_garage";
const DRIVE: &str = "audio/music/roboto/roboto_music_freedrive";
/// By day, then by night, as every pair here.
const RACE: [&str; 2] = [
    "audio/music/roboto/roboto_licensedmusic_raceday",
    "audio/music/roboto/roboto_licensedmusic_racenight",
];
const PURSUIT: [&str; 2] = [
    "audio/music/pursuit/roboto_music_pursuit_day",
    "audio/music/pursuit/roboto_music_pursuit_night",
];
const DRIVE_EVENTS: [&str; 2] = ["PlayDowntownMorning", "PlayDowntownNight"];
/// A pursuit's variants. One is rolled at random as its music starts, whatever the heat.
const VARIANTS: [&str; 3] = ["Low", "Medium", "High"];

/// How deep phrases nest: Heat's nest 2.
const MOST_DEPTH: usize = 8;

/// One recording of a song.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    /// Its wave asset.
    pub wave: String,
    /// Its text ids ([`crate::text::Text`]); none on what isn't announced.
    pub artist: Option<String>,
    pub title: Option<String>,
    pub gain_db: f32,
    /// Played over and over until something else is asked for.
    pub loops: bool,
}

/// A song: its recordings, played one after the other.
pub type Song = Vec<Segment>;

/// A race's music.
#[derive(Debug, Clone, PartialEq)]
pub struct RaceMusic {
    /// One is picked for the race's start: four parts for the panes before it, one for the
    /// countdown, and the song from GO on.
    pub intros: Vec<Intro>,
    /// Then these, shuffled.
    pub songs: Vec<Song>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Intro {
    pub song: Song,
    /// The same song among the race's, not to be the next one.
    pub same_as: Option<usize>,
}

/// A pursuit's music in one of its variants.
#[derive(Debug, Clone, PartialEq)]
pub struct PursuitMusic {
    /// While chased, looped.
    pub chased: Song,
    /// While the cops search.
    pub searched: Song,
}

/// What each state plays. The pairs are by day, then by night.
#[derive(Debug, Clone, PartialEq)]
pub struct Music {
    /// The garage's, shuffled: Heat's front end has silence of its own.
    pub menu: Vec<Song>,
    /// A free drive's, shuffled.
    pub drive: [Vec<Song>; 2],
    pub race: [RaceMusic; 2],
    /// One of the variants is picked per pursuit.
    pub pursuit: [Vec<PursuitMusic>; 2],
}

impl Music {
    /// The lists from `store`, whether or not it holds the recordings.
    pub fn read(store: &Store) -> Result<Self> {
        let race = |name| -> Result<RaceMusic> {
            let data = ebx(store, name)?;
            let asset = Asset::parse(store, &data)?;
            let songs = asset.songs("Race_Play")?;
            let intros = asset.songs("Race_PlayIntro")?.into_iter();
            let intros = intros.map(|song| Intro {
                same_as: same_song(&song, &songs),
                song,
            });
            Ok(RaceMusic {
                intros: intros.collect(),
                songs,
            })
        };
        let pursuit = |name| -> Result<Vec<PursuitMusic>> {
            let data = ebx(store, name)?;
            let asset = Asset::parse(store, &data)?;
            let one = |event: String| Ok(asset.songs(&event)?.concat());
            let variants = VARIANTS.iter().map(|v| {
                Ok(PursuitMusic {
                    chased: one(format!("Pursuit_{v}"))?,
                    searched: one(format!("Pursuit_Escaped_{v}"))?,
                })
            });
            variants.collect()
        };
        let garage = ebx(store, GARAGE)?;
        let drive = ebx(store, DRIVE)?;
        let drive = Asset::parse(store, &drive)?;
        Ok(Self {
            menu: Asset::parse(store, &garage)?.songs("Garage_Play")?,
            drive: [drive.songs(DRIVE_EVENTS[0])?, drive.songs(DRIVE_EVENTS[1])?],
            race: [race(RACE[0])?, race(RACE[1])?],
            pursuit: [pursuit(PURSUIT[0])?, pursuit(PURSUIT[1])?],
        })
    }
}

/// `segment`'s recording as stored, an SPS stream; an error where its install tier was cut.
/// `chunks` is [`Store::whole_chunks`], read once for them all.
pub fn recording(
    store: &Store,
    entries: &mut Entries,
    chunks: &HashMap<[u8; 16], Location>,
    segment: &Segment,
) -> Result<Vec<u8>> {
    let mut all = crate::audio::variations(store, entries, chunks, &segment.wave, 1)?;
    Ok(all.swap_remove(0))
}

/// Which of `songs` has the title `intro` announces. The intros' own links to them
/// (`EquivalentPlayableForSelection`) are wrong on three, which link to themselves.
fn same_song(intro: &[Segment], songs: &[Song]) -> Option<usize> {
    let title = intro.iter().find_map(|s| s.title.as_ref())?;
    songs
        .iter()
        .position(|s| s.iter().any(|s| s.title.as_ref() == Some(title)))
}

/// A `MusicAsset`'s partition.
struct Asset<'a> {
    store: &'a Store,
    p: Partition<'a>,
}

impl<'a> Asset<'a> {
    fn parse(store: &'a Store, data: &'a [u8]) -> Result<Self> {
        let p = Partition::parse(data)?;
        Ok(Self { store, p })
    }

    /// The songs of the phrase `event` asks for.
    fn songs(&self, event: &str) -> Result<Vec<Song>> {
        let p = &self.p;
        for i in &p.instances {
            let o = p.object(i);
            if p.type_name(i.type_index) != "MusicSelector" || self.event(o)? != event {
                continue;
            }
            let Ref::Internal(target) = class_ref(p, o, "SelectorTarget")? else {
                break;
            };
            let Ref::Internal(phrase) = class_ref(p, instance_object(p, target)?, "Target")? else {
                break;
            };
            let gain = float(p, instance_object(p, phrase)?, "Gain")?;
            let songs: Vec<Song> = (self.playables(phrase)?.into_iter())
                .map(|child| {
                    let mut song = Song::new();
                    self.leaves(child, gain, 0, &mut song)?;
                    Ok(song)
                })
                .collect::<Result<_>>()?;
            if songs.is_empty() || songs.iter().any(Vec::is_empty) {
                bail!("{}: {event} has a song with nothing to play", p.name);
            }
            return Ok(songs);
        }
        bail!("{}: nothing plays on {event}", p.name)
    }

    /// The name of the event a selector answers, empty for one without.
    fn event(&self, selector: Object) -> Result<String> {
        let Ref::Import(i) = class_ref(&self.p, selector, "Event")? else {
            return Ok(String::new());
        };
        let Some(import) = self.p.imports.get(i) else {
            bail!("{}: import {i} is out of range", self.p.name);
        };
        let Some(name) = self.store.partition_name(&import.partition) else {
            bail!("{}: an event's interface is not in the store", self.p.name);
        };
        let data = ebx(self.store, name)?;
        let p = Partition::parse(&data)?;
        let event = p.instances.iter().find(|i| i.guid == Some(import.instance));
        match event.map(|i| field(&p, p.object(i), "Name")).transpose()? {
            Some(Some(Value::String(Some(s)))) => Ok(s.to_string()),
            other => bail!("{name}: an event's name is {other:?}"),
        }
    }

    fn playables(&self, phrase: usize) -> Result<Vec<usize>> {
        let listed = elements(&self.p, instance_object(&self.p, phrase)?, "Playables")?;
        let index = |v| match v {
            Value::Class(Ref::Internal(i)) => Ok(i),
            other => bail!("{}: a playable is {other:?}", self.p.name),
        };
        listed.into_iter().map(index).collect()
    }

    /// Adds the segments under the playable `index`, in order, `gain` decibels louder.
    fn leaves(&self, index: usize, gain: f32, depth: usize, out: &mut Song) -> Result<()> {
        let p = &self.p;
        let o = instance_object(p, index)?;
        let gain = gain + float(p, o, "Gain")?;
        match p.type_name(o.type_index).as_str() {
            "MusicPhraseData" if depth < MOST_DEPTH => {
                for child in self.playables(index)? {
                    self.leaves(child, gain, depth + 1, out)?;
                }
            }
            "MusicSegmentData" => {
                let wave = match class_ref(p, o, "Wave")? {
                    Ref::Import(i) => p.imports.get(i),
                    _ => None,
                };
                let wave = wave.and_then(|i| self.store.partition_name(&i.partition));
                let Some(wave) = wave else {
                    bail!("{}: segment {index} has no wave in the store", p.name);
                };
                let text = |name| match class_ref(p, o, "Metadata")? {
                    Ref::Internal(m) => match field(p, instance_object(p, m)?, name)? {
                        Some(Value::String(s)) => Ok(s.map(str::to_string)),
                        _ => Ok(None),
                    },
                    _ => Ok(None),
                };
                out.push(Segment {
                    wave: wave.to_string(),
                    artist: text("Artist")?,
                    title: text("Title")?,
                    gain_db: gain,
                    loops: int(p, index, "PlayCount")? == 0,
                });
            }
            other => bail!("{}: playable {index} is a {other}", p.name),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(title: Option<&str>) -> Segment {
        Segment {
            wave: "w".into(),
            artist: None,
            title: title.map(str::to_string),
            gain_db: 0.0,
            loops: false,
        }
    }

    #[test]
    fn an_intro_finds_its_song_by_title() {
        let songs = [vec![segment(Some("A"))], vec![segment(Some("B"))]];
        let intro = vec![segment(None), segment(Some("B"))];
        assert_eq!(same_song(&intro, &songs), Some(1));
        assert_eq!(same_song(&[segment(Some("C"))], &songs), None);
        // Songs without a title aren't one another's.
        assert_eq!(same_song(&[segment(None)], &[vec![segment(None)]]), None);
    }

    /// Every state's songs from the store `NFSH_STORE` points at, checked by hand against
    /// `nfsh ebx`, and a recording of each kind decoded.
    #[test]
    fn heats_music_reads_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let m = Music::read(&store).unwrap();
        assert_eq!(m.menu.len(), 12);
        assert_eq!([m.drive[0].len(), m.drive[1].len()], [10, 15]);
        assert_eq!([m.race[0].songs.len(), m.race[1].songs.len()], [10, 11]);
        assert_eq!([m.race[0].intros.len(), m.race[1].intros.len()], [10, 11]);
        let inna = &m.drive[0][2][0];
        assert_eq!(
            inna.wave.to_lowercase(),
            "audio/music/roboto/playlist/dc_inna_tumanera"
        );
        assert_eq!(inna.title.as_deref(), Some("ID_MUSIC_TRACK_TUMANERA"));
        assert!(!inna.loops);
        for race in &m.race {
            for intro in &race.intros {
                assert_eq!(intro.song.len(), 6);
                assert!(intro.song[0].title.is_none() && intro.song[5].title.is_some());
                assert!(intro.same_as.is_some(), "{:?}", intro.song[5].title);
            }
        }
        for variants in &m.pursuit {
            assert_eq!(variants.len(), 3);
            for v in variants {
                assert!(v.chased.len() == 1 && v.chased[0].loops && v.chased[0].gain_db == 0.0);
                assert!(v.searched.len() == 1 && v.searched[0].gain_db == -4.0);
            }
        }

        let chunks = store.whole_chunks();
        let mut entries = store.entries().unwrap();
        let kinds = [
            &m.race[1].intros[0].song[4],
            &m.pursuit[0][0].chased[0],
            &m.pursuit[1][2].searched[0],
        ];
        for s in kinds {
            let data = recording(&store, &mut entries, &chunks, s).unwrap();
            let song = crate::audio::Song::open(&data).unwrap();
            // The pieces one after another are the whole recording decoded at once.
            let mut pieces = Vec::new();
            while pieces.len() < song.total {
                let (from, piece) = song.piece(pieces.len()).unwrap();
                assert_eq!(from, pieces.len());
                pieces.extend(piece);
            }
            assert_eq!(pieces.len(), song.total);
            let whole = crate::audio::decode_sps(&data).unwrap();
            assert!(whole.samples.iter().any(|&x| x != 0), "{}", s.wave);
            if s.wave.to_lowercase().contains("pursuit") {
                // Folded from eight channels, both sides heard.
                let loud = |k: usize| pieces.iter().any(|p| p[k].abs() > 0.1);
                assert!(loud(0) && loud(1), "{}", s.wave);
                continue;
            }
            for (k, (p, &w)) in pieces.iter().zip(&whole.samples).enumerate() {
                let mean = (p[0] + p[1]) * 0.5 * 32_768.0;
                assert!(
                    (mean - f32::from(w)).abs() < 1.0,
                    "{} at {k}: {mean}, {w}",
                    s.wave
                );
            }
        }
        // An install without the music tier: the lists read, no recording does.
        let cut = HashMap::new();
        assert!(recording(&store, &mut entries, &cut, kinds[0]).is_err());
    }
}
