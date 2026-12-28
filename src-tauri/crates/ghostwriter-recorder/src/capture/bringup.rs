//! Device-thread start-up: resolve the device, plan the formats, build the
//! ring and callbacks, and start the stream.

use std::{
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Instant,
};

use rtrb::RingBuffer;

use super::courier::Feed;
use super::engine::Timeouts;
use super::ledger::{DeviceMsg, Ledger};
use super::mapping::{access_denied, denied_silently, open_error};
use super::shaper::Shaper;
use super::tap::{Routing, Tap};
use crate::backend::{
    Backend, BackendError, BackendErrorKind, DeviceFormat, InputData, InputStream,
};
use crate::{Channels, Error, ErrorKind, Format, RecorderConfig, RecorderInfo};

const RING_SECONDS: usize = 2;
const MIN_RATE: u32 = 1_000;
const MAX_RATE: u32 = 768_000;
const MAX_CHUNK_SECONDS: usize = 10;

pub(super) struct Opened {
    pub info: RecorderInfo,
    pub feed: Feed,
}

/// Config checks that need no device.
pub(super) fn precheck(config: &RecorderConfig) -> Result<(), Error> {
    if let Some(rate) = config.sample_rate {
        if rate < MIN_RATE || rate > MAX_RATE {
            return Err(
                Error::new(ErrorKind::UnsupportedFormat).with_detail(format!(
                    "sample_rate {rate} Hz is outside {MIN_RATE}..={MAX_RATE} Hz"
                )),
            );
        }
    }
    match config.frames_per_chunk {
        Some(0) => Err(Error::new(ErrorKind::UnsupportedFormat)
            .with_detail("frames_per_chunk must be at least 1")),
        _ => Ok(()),
    }
}

struct Layout {
    routing: Routing,
    width: usize,
    in_hz: u32,
    out_hz: u32,
    chunk: usize,
}

/// About 10 ms of audio, at least one frame.
fn default_chunk(rate: u32) -> usize {
    ((rate as usize + 50) / 100).max(1)
}

fn plan(config: &RecorderConfig, fmt: DeviceFormat, ledger: &Ledger) -> Result<Layout, Error> {
    let ch = fmt.channels as usize;
    if ch == 0 || fmt.sample_rate == 0 {
        return Err(ledger.describe(ErrorKind::Backend).with_detail(format!(
            "the device reports {ch} channels at {} Hz",
            fmt.sample_rate
        )));
    }
    let routing = match config.channels {
        Channels::All => Routing::All,
        Channels::MixToMono => Routing::MixToMono,
        Channels::Only(n) if (n as usize) < ch => Routing::Only(n as usize),
        Channels::Only(n) => {
            return Err(ledger
                .describe(ErrorKind::InvalidChannel)
                .with_detail(format!(
                    "channel {n} requested; the device has {ch} (numbered from 0)"
                )));
        }
    };
    let out_hz = config.sample_rate.unwrap_or(fmt.sample_rate);
    let chunk = config
        .frames_per_chunk
        .unwrap_or_else(|| default_chunk(out_hz));
    if chunk > out_hz as usize * MAX_CHUNK_SECONDS {
        return Err(ledger
            .describe(ErrorKind::UnsupportedFormat)
            .with_detail(format!(
                "frames_per_chunk {chunk} is more than {MAX_CHUNK_SECONDS} s at {out_hz} Hz"
            )));
    }
    Ok(Layout {
        width: routing.width(ch),
        routing,
        in_hz: fmt.sample_rate,
        out_hz,
        chunk,
    })
}

/// Touches every page of the ring so the callback never faults.
fn warm(capacity: usize) -> (rtrb::Producer<f32>, rtrb::Consumer<f32>) {
    let (mut p, mut c) = RingBuffer::new(capacity);
    p.write_chunk(capacity)
        .expect("a new ring has all its room")
        .commit_all();
    c.read_chunk(capacity)
        .expect("the filled ring is readable")
        .commit_all();
    (p, c)
}

pub(super) fn open_stream(
    backend: &dyn Backend,
    config: &RecorderConfig,
    ledger: &Arc<Ledger>,
    t: &Timeouts,
) -> Result<(Box<dyn InputStream>, Opened), Error> {
    let device = backend
        .open_device(config.device.as_deref())
        .map_err(|e| open_error(e, None))?;
    let info = device.info().clone();
    ledger.note_device(info.clone());
    if denied_silently(backend) {
        return Err(access_denied(ledger));
    }
    let fmt = device.format();
    let lay = plan(config, fmt, ledger)?;
    let shaper = Shaper::new(
        lay.in_hz as usize,
        lay.out_hz as usize,
        lay.chunk,
        lay.width,
    )
    .map_err(|e| {
        ledger
            .describe(ErrorKind::UnsupportedFormat)
            .with_detail(format!(
                "cannot resample {} Hz to {} Hz: {e}",
                lay.in_hz, lay.out_hz
            ))
    })?;

    let (producer, ring) = warm(lay.in_hz as usize * RING_SECONDS * lay.width);
    let mut tap = Tap::new(
        producer,
        fmt.channels as usize,
        lay.routing,
        Arc::clone(ledger),
    );
    let on_data = move |block: InputData<'_>| tap.on_block(block);

    let watcher = Arc::clone(ledger);
    let on_error = move |err: BackendError| {
        if !err.kind.stream_survives() {
            watcher.tell_device(DeviceMsg::Platform(err));
        // One reported while the stream starts, before any audio, lost none of it.
        } else if err.kind == BackendErrorKind::Xrun && watcher.flags.callbacks.load(Relaxed) > 0 {
            watcher.xruns.fetch_add(1, Relaxed);
        }
    };

    let t0 = Instant::now();
    let stream = device
        .start(Box::new(on_data), Box::new(on_error))
        .map_err(|e| open_error(e, Some(&info)))?;
    ledger.note_stream_up();
    log::debug!("stream built and started in {:?}", t0.elapsed());

    let opened = Opened {
        info: RecorderInfo {
            device: info,
            device_format: Format {
                sample_rate: fmt.sample_rate,
                channels: fmt.channels,
            },
            format: Format {
                sample_rate: lay.out_hz,
                channels: lay.width as u16,
            },
            frames_per_chunk: lay.chunk,
        },
        feed: Feed {
            ring,
            shaper,
            in_hz: lay.in_hz,
            width: lay.width,
            out_hz: lay.out_hz,
            pause_wait: t.pause_ack,
        },
    };
    Ok((stream, opened))
}
