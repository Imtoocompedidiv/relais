//! Everything the engine can ask of the world and learn from it.

use std::sync::Arc;

use crate::record::Flaw;

/// The time, given with every input. The engine never reads a clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now {
    /// Milliseconds since some fixed instant. Never goes back; drives all delays.
    pub elapsed: u64,
    /// Milliseconds since 1970 according to the machine, which may be wrong.
    pub date: u64,
}

/// Names a request that awaits an answer. Chosen by the caller.
pub type Client = u64;

pub enum Input {
    /// The oldest disk order still running has ended. After an error the disk
    /// must drop the orders it had not started.
    Disk(Result<Reading, String>),
    Submit {
        client: Client,
        destination: String,
        key: Vec<u8>,
        body: Arc<[u8]>,
    },
    Replay {
        client: Client,
        number: u64,
    },
    Answer {
        attempt: Attempt,
        outcome: Outcome,
    },
    /// The instant given by [`crate::Engine::next_wake`] has come.
    Wake,
}

/// What a disk order brings back.
#[derive(Clone, Debug)]
pub enum Reading {
    Done,
    /// Segments and their lengths.
    Segments(Vec<(u32, u32)>),
    Bytes(Vec<u8>),
}

pub enum Output {
    Disk(DiskOp),
    Reply {
        client: Client,
        reply: Reply,
    },
    Send(Delivery),
    /// Recovery is over: requests may come in.
    Ready,
    /// The engine will do nothing more. The process must end, and may start again.
    Halt(Halt),
}

/// Orders are carried out one at a time, in the order given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiskOp {
    List,
    Read {
        segment: u32,
        offset: u32,
        length: u32,
    },
    Create {
        segment: u32,
    },
    Write {
        segment: u32,
        offset: u32,
        bytes: Vec<u8>,
    },
    Truncate {
        segment: u32,
        length: u32,
    },
    /// Makes the content of a segment durable.
    Sync {
        segment: u32,
    },
    /// Makes creations and removals durable.
    SyncNames,
    Remove {
        segment: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// The event is on disk. `again` when its key was already known.
    Accepted {
        number: u64,
        again: bool,
    },
    /// The key belongs to an event with another body.
    KeyReused,
    UnknownDestination,
    /// The log has reached its size limit.
    Full,
    /// The key is empty or too long, or the body too long.
    Invalid,
    Replayed,
    NotDead,
}

/// Names one call to a destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Attempt {
    pub lane: u32,
    pub serial: u64,
}

#[derive(Clone, Debug)]
pub struct Delivery {
    pub attempt: Attempt,
    /// Rank of the destination in the configuration.
    pub destination: usize,
    pub number: u64,
    pub id: String,
    pub seconds: u64,
    pub signature: String,
    pub body: Arc<[u8]>,
}

/// How a call ended, with the delay the destination asked for, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// 2xx.
    Delivered,
    /// The destination answered, and does not want this event now.
    Refused { retry_after: Option<u64> },
    /// No answer, or one that says the destination is out of service.
    Unavailable { retry_after: Option<u64> },
}

impl Outcome {
    pub fn from_status(status: u16, retry_after: Option<u64>) -> Self {
        match status {
            200..=299 => Self::Delivered,
            429 | 502..=504 => Self::Unavailable { retry_after },
            _ => Self::Refused { retry_after },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Halt {
    /// The disk reported an error. After a failed fsync nothing can be assumed
    /// of what it was to protect, so only a fresh recovery may go on.
    Disk(String),
    /// Data that had been made durable is no longer readable.
    Damaged { segment: u32, offset: u32, flaw: Flaw },
    /// A segment that is still needed is not there.
    Missing { segment: u32 },
}
