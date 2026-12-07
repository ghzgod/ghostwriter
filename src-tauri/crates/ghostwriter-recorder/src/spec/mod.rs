//! Behaviour pins for the recorder, driven only through the crate's seams:
//! the fake backend, `Engine::open`, `Timeouts` and the public API.

mod faults;
mod harness;
mod pins;
mod session;
