//! The audio-callback side: turns device blocks into whole frames in the ring.

use std::sync::{Arc, atomic::Ordering::*};

use rtrb::Producer;

use super::ledger::Ledger;
use crate::backend::{BlockVisitor, InputData, InputSample};

/// Which device channels reach the ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Routing {
    All,
    MixToMono,
    Only(usize),
}

impl Routing {
    /// Samples per frame as stored in the ring.
    pub fn width(self, device_channels: usize) -> usize {
        if let Routing::All = self {
            device_channels
        } else {
            1
        }
    }
}

pub(crate) struct Tap {
    ring: Producer<f32>,
    device_channels: usize,
    routing: Routing,
    ledger: Arc<Ledger>,
}

impl Tap {
    pub fn new(
        ring: Producer<f32>,
        device_channels: usize,
        routing: Routing,
        ledger: Arc<Ledger>,
    ) -> Self {
        Self {
            ring,
            device_channels,
            routing,
            ledger,
        }
    }

    /// Callback body: real-time safe (no allocation, locking or logging).
    pub fn on_block(&mut self, block: InputData<'_>) {
        block.accept(Intake(self));
    }

    fn absorb<T: InputSample>(&mut self, block: &[T]) {
        let ch = self.device_channels;
        let frames = block.len() / ch;
        let flags = &self.ledger.flags;
        if frames != 0 {
            flags.callbacks.fetch_add(1, Relaxed);
        }
        let parked = flags.pause_wanted.load(Acquire) && flags.pause_seen.load(Acquire);
        if parked {
            return;
        }

        let width = self.routing.width(ch);
        let room = self.ring.slots() / width;
        let take = room.min(frames);
        if take > 0 {
            let slot = self
                .ring
                .write_chunk_uninit(take * width)
                .expect("slots were just counted");
            let rows = block.chunks_exact(ch).take(take);
            let wrote = match self.routing {
                Routing::All => slot.fill_from_iter(block[..take * ch].iter().map(|s| s.to_f32())),
                Routing::MixToMono => slot.fill_from_iter(
                    rows.map(|row| row.iter().map(|s| s.to_f32()).sum::<f32>() / ch as f32),
                ),
                Routing::Only(i) => slot.fill_from_iter(rows.map(|row| row[i].to_f32())),
            };
            debug_assert_eq!(wrote, take * width);
            flags.kept_frames.fetch_add(take as u64, Release);
        }
        if frames > take {
            flags.lost_frames.fetch_add((frames - take) as u64, Relaxed);
        }
        if flags.pause_wanted.load(Acquire) {
            flags.pause_seen.store(true, Release);
        }
    }
}

struct Intake<'a>(&'a mut Tap);

impl BlockVisitor for Intake<'_> {
    fn visit<T: InputSample>(self, block: &[T]) {
        self.0.absorb(block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtrb::RingBuffer;
    use std::sync::mpsc;

    fn rig(routing: Routing, ch: usize, slots: usize) -> (Tap, rtrb::Consumer<f32>, Arc<Ledger>) {
        let (tx, _rx) = mpsc::channel();
        let ledger = Arc::new(Ledger::new(tx));
        let (p, c) = RingBuffer::new(slots);
        (Tap::new(p, ch, routing, Arc::clone(&ledger)), c, ledger)
    }

    fn drain(c: &mut rtrb::Consumer<f32>) -> Vec<f32> {
        let n = c.slots();
        (0..n).map(|_| c.pop().unwrap()).collect()
    }

    #[test]
    fn routing_modes_pick_the_right_samples() {
        for (routing, want) in [
            (Routing::MixToMono, vec![2.0, 0.0]),
            (Routing::Only(1), vec![3.0, 1.0]),
            (Routing::All, vec![1.0, 3.0, -1.0, 1.0]),
        ] {
            let (mut tap, mut c, _) = rig(routing, 2, 8);
            tap.on_block(InputData::F32(&[1.0, 3.0, -1.0, 1.0]));
            assert_eq!(drain(&mut c), want);
        }
    }

    #[test]
    fn overflow_drops_whole_frames_and_counts_them() {
        let (mut tap, mut c, ledger) = rig(Routing::All, 2, 5);
        tap.on_block(InputData::F32(&[1.0; 8]));
        assert_eq!(drain(&mut c).len(), 4);
        assert_eq!(ledger.flags.lost_frames.load(Relaxed), 2);
        assert_eq!(ledger.flags.callbacks.load(Relaxed), 1);
    }

    #[test]
    fn a_pause_takes_one_boundary_block_then_parks() {
        let (mut tap, mut c, ledger) = rig(Routing::All, 1, 16);
        tap.on_block(InputData::F32(&[]));
        assert_eq!(ledger.flags.callbacks.load(Relaxed), 0);
        ledger.flags.pause_wanted.store(true, Release);
        tap.on_block(InputData::F32(&[0.5]));
        assert!(ledger.flags.pause_seen.load(Acquire));
        tap.on_block(InputData::F32(&[0.75]));
        assert_eq!(drain(&mut c), vec![0.5]);
        assert_eq!(ledger.flags.callbacks.load(Relaxed), 2);
    }
}
