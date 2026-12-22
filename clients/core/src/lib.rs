//! Shared core of the Heffy Windows and Linux clients.
//!
//! Everything here is OS-neutral and runs on any machine: the wire protocol,
//! the session, the command grammar and event planning, the safety and
//! privacy rules, and fake OS backends. The `heffy-windows` and
//! `heffy-linux` crates add the real capture, accessibility and input
//! backends behind the traits in [`backend`].

pub mod backend;
pub mod consent;
pub mod disclosure;
pub mod driver;
pub mod fakes;
pub mod lines;
pub mod media;
pub mod open;
mod open_words;
pub mod owner;
pub mod plan;
pub mod privacy;
pub use heffy_protocol as protocol;
pub mod runner;
pub mod safety;
pub mod session;
pub mod transport;

pub use driver::{DriverOptions, Inbound, SessionHandle, spawn_session, spawn_session_with};
pub use session::{Client, ClientConfig, OwnerAuth, SessionEvent};
