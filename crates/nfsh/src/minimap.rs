//! The tiles of Heat's city map a drive's minimap shows ([`Tile`]), read and uploaded on a
//! thread of their own as the car comes near them, so a frame never waits on one: until it
//! is there, the part of a coarser one that is the same place stands in. The coarsest are
//! kept for the whole drive.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

use frostbite::store::Store;
use frostbite::texture::Textures;
use nfsh_render::rime::Rime;
use nfsh_render::rime_layout::Tile;
use nfsh_render::zone::{mips, sampled_format};
use nfsh_render::{Gpu, Image};

/// The most tiles held: the 16 coarsest and, at 4K, the 16 finest within reach.
const MOST: usize = 40;

/// A tile's texture, or why there is none.
type Read = (Tile, Result<Image, String>);

pub struct Tiles {
    gpu: Arc<Gpu>,
    store: Arc<Store>,
    /// Started by the first frame that wants a tile.
    thread: Option<Reader>,
    /// Those asked for and not here, those that can't be read among them.
    asked: HashSet<Tile>,
    /// How many the thread hasn't answered for.
    awaited: usize,
    /// Those the pass has, and the last frame that wanted each.
    here: HashMap<Tile, u64>,
    frame: u64,
}

struct Reader {
    ask: Sender<Tile>,
    read: Receiver<Read>,
    thread: JoinHandle<()>,
}

impl Tiles {
    pub fn new(gpu: &Arc<Gpu>, store: &Arc<Store>) -> Self {
        Self {
            gpu: gpu.clone(),
            store: store.clone(),
            thread: None,
            asked: HashSet::new(),
            awaited: 0,
            here: HashMap::new(),
            frame: 0,
        }
    }

    /// Those that can be drawn.
    pub fn ready(&self) -> HashSet<Tile> {
        self.here.keys().copied().collect()
    }

    /// Has `wanted` read, the first ones first, and gives `rime` one that came since the
    /// last frame, or, to `wait`, all of them as they come.
    pub fn want(&mut self, wanted: &[Tile], rime: &mut Rime, wait: bool) {
        self.frame += 1;
        let reader = (self.thread).get_or_insert_with(|| Reader::start(&self.gpu, &self.store));
        for tile in wanted {
            if let Some(last) = self.here.get_mut(tile) {
                *last = self.frame;
            } else if self.asked.insert(*tile) {
                // The thread gone, the tile never comes.
                self.awaited += usize::from(reader.ask.send(*tile).is_ok());
            }
        }
        for _ in 0..if wait { self.awaited } else { 1 } {
            let came = match wait {
                true => reader.read.recv().ok(),
                false => reader.read.try_recv().ok(),
            };
            let Some((tile, image)) = came else {
                break;
            };
            self.awaited -= 1;
            let added = image.and_then(|i| rime.add(tile.key(), i).map_err(|e| e.to_string()));
            match added {
                Ok(()) => {
                    self.asked.remove(&tile);
                    self.here.insert(tile, self.frame);
                }
                // Still asked for, so said once.
                Err(why) => eprintln!("the minimap's {} not drawn: {why}", name(tile)),
            }
        }
        for tile in spare(&self.here, self.frame) {
            self.here.remove(&tile);
            rime.remove(&tile.key());
        }
    }
}

impl Drop for Tiles {
    fn drop(&mut self) {
        // The thread ends at what it reads now, and with it its hold on the GPU.
        if let Some(Reader { ask, read, thread }) = self.thread.take() {
            drop((ask, read));
            let _ = thread.join();
        }
    }
}

impl Reader {
    fn start(gpu: &Arc<Gpu>, store: &Arc<Store>) -> Self {
        let (gpu, store) = (gpu.clone(), store.clone());
        let (ask, asked) = mpsc::channel::<Tile>();
        let (tell, read) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut textures = Textures::new(&store).map_err(|e| e.to_string());
            for tile in asked {
                let image = match &mut textures {
                    Ok(textures) => load(&gpu, textures, tile),
                    Err(why) => Err(why.clone()),
                };
                if tell.send((tile, image)).is_err() {
                    return;
                }
            }
        });
        Self { ask, read, thread }
    }
}

/// The texture of `tile`.
fn name(tile: Tile) -> String {
    let Tile { mip, across, down } = tile;
    format!("ui/textures/map/tiledtexture/win32/mainlevel-worldmap_new_mip{mip}_{across}_{down}")
}

fn load(gpu: &Arc<Gpu>, textures: &mut Textures, tile: Tile) -> Result<Image, String> {
    let texture = textures.by_name(&name(tile)).map_err(|e| e.to_string())?;
    let (texture, data) = textures.pixels(&texture).map_err(|e| e.to_string())?;
    let format = sampled_format(gpu, &texture)?;
    let mips = mips(&texture, data.len())?;
    Image::sampled(gpu, format, &mips, &data).map_err(|e| e.0)
}

/// Which of `here` to let go for [`MOST`] to be left: the longest unwanted first, never a
/// coarsest one or one wanted this `frame`.
fn spare(here: &HashMap<Tile, u64>, frame: u64) -> Vec<Tile> {
    let over = here.len().saturating_sub(MOST);
    if over == 0 {
        return Vec::new();
    }
    let mut old: Vec<_> = (here.iter())
        .filter(|&(tile, &last)| tile.mip < Tile::LAST && last < frame)
        .map(|(tile, last)| (*last, *tile))
        .collect();
    old.sort_by_key(|o| o.0);
    old.into_iter().take(over).map(|(_, tile)| tile).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_unwanted_tiles_go_first_and_the_coarsest_stay() {
        let tile = |mip, across| Tile {
            mip,
            across,
            down: 0,
        };
        // 16 coarsest last wanted at 0, and 27 fine ones wanted at 1 to 27.
        let mut here: HashMap<Tile, u64> = (0..16).map(|i| (tile(Tile::LAST, i), 0)).collect();
        here.extend((1..=27).map(|i| (tile(1, i), u64::from(i))));
        assert_eq!(spare(&here, 28), [tile(1, 1), tile(1, 2), tile(1, 3)]);
        // None wanted now goes.
        assert_eq!(spare(&here, 2), [tile(1, 1)]);
        here.retain(|t, _| t.mip == Tile::LAST);
        assert_eq!(spare(&here, 28), []);
    }
}
