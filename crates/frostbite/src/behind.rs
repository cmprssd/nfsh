//! Entries decoded on other threads while one user takes them, roughly in the order they
//! were read ([`crate::store::Store::decode_behind`]). The user doesn't sit idle while
//! the entry it asks for isn't ready: it decodes that entry itself when no thread has
//! started it, and the next one waiting when a thread has.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::Scope;
use std::time::{Duration, Instant};

use crate::frames::FrameDecoder;
use crate::store::Frames;
use crate::{Location, Result};

/// The user's end: [`Behind::take`] takes each entry once. Dropping it stops the threads.
pub struct Behind {
    shared: Arc<Shared>,
    decoder: FrameDecoder,
    /// How many entries [`Behind::take`] decoded itself.
    pub decoded_here: usize,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// Frames read and not started, in the order they come.
    waiting: VecDeque<(Location, Vec<u8>)>,
    /// Frames being decoded.
    started: HashSet<Location>,
    /// Entries decoded and not taken, and their bytes.
    done: HashMap<Location, Result<Vec<u8>>>,
    done_bytes: usize,
    /// How many locations have been read (each batch says, counting those that failed).
    read: usize,
    /// No more frames come.
    finished: bool,
    /// The user is gone.
    closed: bool,
    /// The position among the locations read of the entry the user waits for.
    wanted: usize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(state).unwrap_or_else(|e| e.into_inner())
    }

    /// Puts what was decoded of `location` among the entries done.
    fn finish(&self, location: Location, data: Result<Vec<u8>>) {
        let mut state = self.lock();
        state.started.remove(&location);
        state.done_bytes += data.as_ref().map_or(0, Vec::len);
        state.done.insert(location, data);
        self.changed.notify_all();
    }
}

impl Behind {
    /// Takes the batches `read` brings, each with how many locations have been read so
    /// far, and decodes them on `workers` threads of `scope`. The next batch is let in
    /// once the last is all started and the entries not taken hold under `hold` bytes,
    /// or when the user waits for an entry in it.
    pub fn spawn<'scope>(
        scope: &'scope Scope<'scope, '_>,
        read: Receiver<(usize, Frames)>,
        decoders: Vec<FrameDecoder>,
        decoder: FrameDecoder,
        hold: usize,
    ) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        });
        let feed = shared.clone();
        scope.spawn(move || {
            for (read_so_far, frames) in read {
                let mut state = feed.lock();
                while !state.closed
                    && !(state.waiting.is_empty()
                        && (state.done_bytes < hold || state.wanted >= state.read))
                {
                    state = feed.wait(state);
                }
                if state.closed {
                    return;
                }
                state.waiting.extend(frames);
                state.read = read_so_far;
                feed.changed.notify_all();
            }
            feed.lock().finished = true;
            feed.changed.notify_all();
        });
        for mut decoder in decoders {
            let shared = shared.clone();
            scope.spawn(move || {
                loop {
                    let mut state = shared.lock();
                    while state.waiting.is_empty() && !state.finished && !state.closed {
                        state = shared.wait(state);
                    }
                    if state.closed {
                        return;
                    }
                    let Some((location, frame)) = state.waiting.pop_front() else {
                        return;
                    };
                    state.started.insert(location);
                    drop(state);
                    shared.finish(location, decode(&mut decoder, location, &frame));
                }
            });
        }
        Self {
            shared,
            decoder,
            decoded_here: 0,
        }
    }

    /// The entry at `location`, the `at`th of the locations read, with how long was
    /// spent decoding here: from another thread, or decoded here when none has started
    /// it, decoding the next frame waiting while another thread decodes it. `None` when
    /// it won't come: it failed to read, or was taken already.
    pub fn take(&mut self, location: Location, at: usize) -> (Option<Result<Vec<u8>>>, Duration) {
        let mut decoding = Duration::ZERO;
        let mut state = self.shared.lock();
        if state.wanted != at {
            state.wanted = at;
            self.shared.changed.notify_all();
        }
        loop {
            if let Some(data) = state.done.remove(&location) {
                state.done_bytes -= data.as_ref().map_or(0, Vec::len);
                self.shared.changed.notify_all();
                return (Some(data), decoding);
            }
            let at_waiting = state.waiting.iter().position(|(l, _)| *l == location);
            if let Some((_, frame)) = at_waiting.and_then(|i| state.waiting.remove(i)) {
                drop(state);
                let start = Instant::now();
                let data = decode(&mut self.decoder, location, &frame);
                self.decoded_here += 1;
                return (Some(data), decoding + start.elapsed());
            }
            let coming = state.started.contains(&location)
                || (at >= state.read && !state.finished && !state.closed);
            if !coming {
                return (None, decoding);
            }
            if let Some((other, frame)) = state.waiting.pop_front() {
                state.started.insert(other);
                drop(state);
                let start = Instant::now();
                let data = decode(&mut self.decoder, other, &frame);
                decoding += start.elapsed();
                self.decoded_here += 1;
                self.shared.finish(other, data);
                state = self.shared.lock();
            } else {
                state = self.shared.wait(state);
            }
        }
    }
}

impl Drop for Behind {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.changed.notify_all();
    }
}

/// `frame` decoded, or why it couldn't be, a panic included.
fn decode(decoder: &mut FrameDecoder, location: Location, frame: &[u8]) -> Result<Vec<u8>> {
    catch_unwind(AssertUnwindSafe(|| decoder.decode(frame)))
        .unwrap_or_else(|_| Err(crate::Error("the decoder panicked".into())))
        .map_err(|e| crate::Error(format!("{location:?}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::sync_channel;

    fn at(offset: u32) -> Location {
        let cas = crate::CasRef {
            patch: false,
            package: 0,
            cas: 1,
        };
        Location {
            cas,
            offset,
            size: 1,
        }
    }

    /// A stored frame of `bytes`.
    fn frame(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = crate::frames::FrameEncoder::new(None).unwrap();
        encoder.encode(bytes, false).unwrap()
    }

    #[test]
    fn with_no_threads_the_user_decodes_each_entry() {
        std::thread::scope(|scope| {
            let (tx, rx) = sync_channel(0);
            let batches = vec![
                (2, vec![(at(0), frame(b"zero")), (at(1), frame(b"one"))]),
                (3, vec![(at(2), frame(b"two"))]),
            ];
            scope.spawn(move || batches.into_iter().for_each(|b| tx.send(b).unwrap()));
            let decoder = FrameDecoder::new(&[]).unwrap();
            let mut behind = Behind::spawn(scope, rx, Vec::new(), decoder, 1 << 20);
            for (n, want) in [&b"zero"[..], b"one", b"two"].into_iter().enumerate() {
                let (got, _) = behind.take(at(n as u32), n);
                assert_eq!(got.unwrap().unwrap(), want);
            }
            assert_eq!(behind.decoded_here, 3);
            // Past the end: nothing more comes.
            assert!(behind.take(at(3), 3).0.is_none());
        });
    }

    #[test]
    fn an_entry_never_taken_does_not_hold_up_the_next_batch() {
        std::thread::scope(|scope| {
            let (tx, rx) = sync_channel(0);
            let batches = vec![
                (1, vec![(at(0), frame(&[1; 4096]))]),
                (2, vec![(at(1), frame(b"after"))]),
            ];
            scope.spawn(move || batches.into_iter().for_each(|b| tx.send(b).unwrap()));
            let decoders = vec![FrameDecoder::new(&[]).unwrap()];
            let decoder = FrameDecoder::new(&[]).unwrap();
            // Holding nothing: the first entry, decoded and not taken, is over the hold.
            let mut behind = Behind::spawn(scope, rx, decoders, decoder, 0);
            assert_eq!(behind.take(at(1), 1).0.unwrap().unwrap(), b"after");
        });
    }

    #[test]
    fn dropping_the_user_stops_the_threads() {
        std::thread::scope(|scope| {
            let (tx, rx) = sync_channel(0);
            scope.spawn(move || {
                // Stops once the batch is no longer wanted.
                while tx.send((1, vec![(at(0), frame(b"x"))])).is_ok() {}
            });
            let decoders = Vec::new();
            let decoder = FrameDecoder::new(&[]).unwrap();
            drop(Behind::spawn(scope, rx, decoders, decoder, 0));
        });
    }
}
