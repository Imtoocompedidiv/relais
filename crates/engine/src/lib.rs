//! The whole delivery service, minus its hands. The engine decides everything
//! and does nothing: it receives what happened ([`Input`]) with the time, and
//! returns what must be done ([`Output`]). A server lends it a real disk, a
//! network and a clock; the simulator lends it others that fail on demand. Both
//! run this code.

mod cleaning;
mod config;
mod crc;
mod delivery;
mod engine;
mod intake;
mod io;
mod journal;
mod random;
pub mod record;
mod recovery;
pub mod sign;

pub use config::{Config, Destination, Sabotage};
pub use crc::crc32c;
pub use engine::{Circuit, Engine, LaneView, Phase, Stage, Status, Totals};
pub use io::{Attempt, Client, Delivery, DiskOp, Halt, Input, Now, Outcome, Output, Reading, Reply};
pub use random::Random;
pub use recovery::{Cut, Report, walk, witness};
