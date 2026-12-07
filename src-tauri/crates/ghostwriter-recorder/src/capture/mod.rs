//! Capture: moves audio from the real-time callback to an ordinary thread,
//! shapes it into fixed-size chunks and watches for failures.

mod bringup;
mod clock;
mod courier;
pub(crate) mod engine;
mod ledger;
mod mapping;
mod monitor;
mod shaper;
mod supervisor;
mod tap;

pub(crate) use mapping::open_error;

/// Live-microphone check; run with `cargo test -- --ignored`.
#[cfg(test)]
#[ignore = "needs a microphone"]
#[test]
fn live_microphone_yields_about_a_second() {
    use crate::{CollectingSink, Recorder, RecorderConfig};
    let rec = Recorder::<CollectingSink>::open(RecorderConfig::speech()).unwrap();
    eprintln!("device: {:?}", rec.info());
    rec.start(CollectingSink::new()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1000));
    let done = rec.stop().unwrap();
    rec.close().unwrap();
    assert!(done.is_complete(), "{:?}", done.end_reason);
    let pcm = done.sink.into_samples();
    // Bluetooth devices may begin late, so allow some slack.
    assert!(pcm.len() >= 12_000, "got {} samples", pcm.len());
}
