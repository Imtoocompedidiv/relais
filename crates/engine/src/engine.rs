use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use crate::config::{Config, Sabotage};
use crate::delivery::{Busy, Lane};
use crate::io::{Client, DiskOp, Halt, Input, Now, Output, Reading, Reply};
use crate::journal::{Journal, OPENING};
use crate::random::Random;
use crate::recovery::{Recovery, Report};

pub struct Engine {
    pub(crate) config: Config,
    pub(crate) random: Random,
    pub(crate) now: Now,
    pub(crate) out: Vec<Output>,
    pub(crate) running: Running,
    /// What each disk order still running was for, oldest first.
    pub(crate) awaited: VecDeque<Awaited>,
    pub(crate) journal: Journal,
    /// Drawn when the log is created, so that two logs never share an identifier.
    pub(crate) store: u64,
    /// Next number to give to an event or to a turn.
    pub(crate) next: u64,
    pub(crate) events: BTreeMap<u64, Event>,
    pub(crate) keys: BTreeMap<[u8; 16], u64>,
    pub(crate) lanes: Vec<Lane>,
    /// Bytes of bodies in memory.
    pub(crate) held: usize,
    /// Bytes the log would take if it held nothing useless.
    pub(crate) live: u64,
    pub(crate) cleaning: bool,
    /// Serial number of the last call to a destination.
    pub(crate) calls: u64,
}

pub(crate) enum Running {
    Recovering(Recovery),
    Ready,
    Halted,
}

pub(crate) enum Awaited {
    Recovery,
    /// Part of a group of records. The group lands with its last order.
    Flight {
        lands: bool,
    },
    Body {
        lane: usize,
        number: u64,
    },
    Cleaning {
        segment: u32,
    },
    Removal {
        last: bool,
    },
}

pub(crate) struct Event {
    pub lane: usize,
    pub turn: u64,
    pub date: u64,
    pub refusals: u16,
    pub step: Step,
    pub place: Place,
    pub key: [u8; 16],
    pub digest: [u8; 16],
    pub body: Option<Arc<[u8]>>,
    /// Requests answered once the event is durable.
    pub clients: Vec<Client>,
}

/// Where the record of an event is.
#[derive(Clone, Copy, Default)]
pub(crate) struct Place {
    pub segment: u32,
    pub offset: u32,
    pub size: u32,
}

/// Steps in "-ing" wait for the disk: the log has received the change, and
/// nobody has been told yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Writing,
    Queued,
    Delivered,
    Dying,
    Dead,
    Reviving,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Queued,
    Delivered,
    Dead,
}

#[derive(Clone, Debug)]
pub struct Status<'a> {
    pub stage: Stage,
    pub destination: &'a str,
    pub refusals: u16,
    /// When the event was accepted or last replayed, in milliseconds since 1970.
    pub date: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Circuit {
    Closed,
    /// The destination does not answer. No call before the end of the delay.
    Open,
    /// A single call finds out whether it answers again.
    Probing,
}

#[derive(Clone, Debug)]
pub struct LaneView<'a> {
    pub destination: &'a str,
    pub circuit: Circuit,
    pub queued: usize,
    /// Milliseconds before the next call, when one is planned.
    pub next_call: Option<u64>,
    /// Number of the event in the call under way.
    pub calling: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Recovering,
    Ready,
    Halted,
}

#[derive(Clone, Copy, Debug)]
pub struct Totals {
    /// Bytes of the log, and bytes of it that are still useful.
    pub log: u64,
    pub live: u64,
    /// Position up to which the engine believes the log durable, and its end.
    pub durable: u64,
    pub end: u64,
    pub events: usize,
}

impl Engine {
    /// `seed` decides the jitter, and the identity of the log if it is new.
    pub fn new(config: Config, seed: u64) -> Self {
        assert!(
            config.segment_bytes >= 3 * OPENING,
            "segments of {} bytes are too small",
            config.segment_bytes
        );
        let lanes = config.destinations.iter().map(|known| Lane::new(&known.name, true)).collect();
        Self {
            config,
            random: Random::new(seed),
            now: Now::default(),
            out: Vec::new(),
            running: Running::Recovering(Recovery::default()),
            awaited: VecDeque::new(),
            journal: Journal::default(),
            store: 0,
            next: 1,
            events: BTreeMap::new(),
            keys: BTreeMap::new(),
            lanes,
            held: 0,
            live: 0,
            cleaning: false,
            calls: 0,
        }
    }

    /// Asks for the content of the disk. To be called once, before anything else.
    pub fn start(&mut self, now: Now) -> std::vec::Drain<'_, Output> {
        self.now = now;
        self.order(DiskOp::List, Awaited::Recovery);
        self.out.drain(..)
    }

    pub fn handle(&mut self, now: Now, input: Input) -> std::vec::Drain<'_, Output> {
        self.now = now;
        match (&self.running, input) {
            (Running::Halted, _) => {}
            (_, Input::Disk(Err(error))) => self.disk_failed(error),
            (_, Input::Disk(Ok(reading))) => self.disk_done(reading),
            (Running::Recovering(_), _) => {}
            (Running::Ready, Input::Submit { client, destination, key, body }) => {
                self.submit(client, &destination, &key, body)
            }
            (Running::Ready, Input::Replay { client, number }) => self.replay(client, number),
            (Running::Ready, Input::Answer { attempt, outcome }) => self.answered(attempt, outcome),
            (Running::Ready, Input::Wake) => self.wake(),
        }
        if !matches!(self.running, Running::Halted) {
            self.flush();
        }
        if matches!(self.running, Running::Ready) {
            self.consider_cleaning();
        }
        self.out.drain(..)
    }

    /// When [`Input::Wake`] is next needed, on the scale of [`Now::elapsed`].
    pub fn next_wake(&self) -> Option<u64> {
        if !matches!(self.running, Running::Ready) {
            return None;
        }
        self.lanes.iter().filter_map(Lane::next_wake).chain(self.next_lazy_sync()).min()
    }

    pub(crate) fn order(&mut self, op: DiskOp, awaited: Awaited) {
        self.awaited.push_back(awaited);
        self.out.push(Output::Disk(op));
    }

    pub(crate) fn reply(&mut self, client: Client, reply: Reply) {
        self.out.push(Output::Reply { client, reply });
    }

    pub(crate) fn halt(&mut self, halt: Halt) {
        self.running = Running::Halted;
        self.out.push(Output::Halt(halt));
    }

    fn disk_done(&mut self, reading: Reading) {
        let awaited = self.awaited.pop_front().expect("the disk only ends orders it was given");
        match (awaited, reading) {
            (Awaited::Recovery, reading) => self.recover(reading),
            (Awaited::Flight { lands }, _) => {
                if lands {
                    self.land();
                }
            }
            (Awaited::Body { lane, number }, Reading::Bytes(bytes)) => self.body_read(lane, number, &bytes),
            (Awaited::Cleaning { segment }, Reading::Bytes(bytes)) => self.clean(segment, &bytes),
            (Awaited::Removal { last }, _) => self.cleaning &= !last,
            (Awaited::Body { .. } | Awaited::Cleaning { .. }, _) => {
                self.halt(Halt::Disk("a read brought no bytes".into()))
            }
        }
    }

    fn disk_failed(&mut self, error: String) {
        let awaited = self.awaited.front();
        if self.config.broken(Sabotage::RetriedSync)
            && matches!(awaited, Some(Awaited::Flight { lands: true }))
            && self.journal.awaits_sync()
        {
            self.awaited.clear();
            let segment = self.journal.segment;
            self.order(DiskOp::Sync { segment }, Awaited::Flight { lands: true });
            return;
        }
        self.halt(Halt::Disk(error));
    }

    fn wake(&mut self) {
        for lane in 0..self.lanes.len() {
            if matches!(self.lanes[lane].busy, Busy::Calling { deadline, .. } if deadline <= self.now.elapsed)
            {
                self.unavailable(lane, None);
            }
            self.attend(lane);
        }
    }

    /// Adds an event, or replaces what was known of it.
    pub(crate) fn remember(&mut self, number: u64, event: Event) {
        self.forget(number);
        self.live += self.kept_bytes(&event);
        self.held += event.body.as_ref().map_or(0, |body| body.len());
        self.keys.insert(event.key, number);
        self.events.insert(number, event);
    }

    pub(crate) fn forget(&mut self, number: u64) -> Option<Event> {
        let event = self.events.remove(&number)?;
        self.live -= self.kept_bytes(&event);
        self.held -= event.body.as_ref().map_or(0, |body| body.len());
        self.keys.remove(&event.key);
        self.lanes[event.lane].queue.remove(&event.turn);
        Some(event)
    }

    /// Bytes that the event will take in the log for as long as it is known.
    pub(crate) fn kept_bytes(&self, event: &Event) -> u64 {
        match event.step {
            Step::Delivered => crate::record::settled_size(self.lanes[event.lane].name.len()) as u64,
            _ => event.place.size as u64,
        }
    }

    /// What is certain about an event: `None` while it is not durable.
    pub fn status(&self, number: u64) -> Option<Status<'_>> {
        let event = self.events.get(&number)?;
        let stage = match event.step {
            Step::Writing => return None,
            Step::Queued | Step::Dying => Stage::Queued,
            Step::Delivered => Stage::Delivered,
            Step::Dead | Step::Reviving => Stage::Dead,
        };
        let destination = &self.lanes[event.lane].name;
        Some(Status { stage, destination, refusals: event.refusals, date: event.date })
    }

    pub fn dead_letters(&self) -> impl Iterator<Item = u64> {
        self.events.iter().filter(|(_, event)| event.step == Step::Dead).map(|(&number, _)| number)
    }

    pub fn lanes(&self) -> impl Iterator<Item = LaneView<'_>> {
        self.lanes.iter().filter(|lane| lane.configured).map(|lane| lane.view(self.now.elapsed))
    }

    pub fn phase(&self) -> Phase {
        match self.running {
            Running::Recovering(_) => Phase::Recovering,
            Running::Ready => Phase::Ready,
            Running::Halted => Phase::Halted,
        }
    }

    pub fn totals(&self) -> Totals {
        Totals {
            log: self.journal.log_bytes(),
            live: self.live,
            durable: self.journal.durable,
            end: self.journal.position(),
            events: self.events.len(),
        }
    }

    /// What recovery found. Empty until it is over.
    pub fn report(&self) -> &Report {
        &self.journal.report
    }

    /// Identifier of an event for producers and destinations.
    pub fn id(&self, number: u64) -> String {
        format!("evt_{:016x}_{number}", self.store)
    }

    pub fn number(&self, id: &str) -> Option<u64> {
        let (store, number) = id.strip_prefix("evt_")?.split_once('_')?;
        (u64::from_str_radix(store, 16).ok()? == self.store).then(|| number.parse().ok())?
    }
}
