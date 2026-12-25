//! A world for the engine to live in. Its disk loses what was not synced, its
//! network loses, delays and repeats messages, its machine can stop between any
//! two orders, and everything that happens in it follows from one number.

mod action;
mod disk;
mod life;
mod promises;
mod setup;
mod shrink;
mod world;

pub use action::{Action, Kind, Label, Mood, read_actions, write_actions};
pub use disk::{Disk, Fate, File, Naming};
pub use life::{Life, calm, draw, live, live_and_shrink, live_in, replay};
pub use promises::{Facts, Promise, Promises, Violation};
pub use setup::{Planned, Setup, Weather, letter};
pub use shrink::shrink;
pub use world::{Fact, Message, Tally, World};
