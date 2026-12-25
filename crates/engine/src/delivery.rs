//! Calls to destinations. Each destination has its own queue and receives one
//! event at a time: the next one leaves when the previous one is settled.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::config::Sabotage;
use crate::engine::{Awaited, Circuit, Engine, LaneView, Step};
use crate::io::{Attempt, Delivery, DiskOp, Halt, Outcome, Output};
use crate::journal::Then;
use crate::record::{self, Record};
use crate::sign;

pub(crate) struct Lane {
    pub name: String,
    /// False for a destination that the log knows and the configuration does not.
    pub configured: bool,
    /// Events to deliver, by turn.
    pub queue: BTreeMap<u64, u64>,
    pub busy: Busy,
    /// No call before this instant.
    pub not_before: u64,
    /// Calls without an answer since the last one that had one. The circuit is
    /// closed when there are none. As only one event is ever on its way, a
    /// single silence is enough to open it.
    pub silences: u32,
}

#[derive(Clone, Copy)]
pub(crate) enum Busy {
    No,
    /// Reading the body back from the log.
    Fetching,
    Calling {
        serial: u64,
        number: u64,
        deadline: u64,
    },
    /// Waiting for the death of an event to be durable.
    Burying,
}

impl Lane {
    pub fn new(name: &str, configured: bool) -> Self {
        let queue = BTreeMap::new();
        Self { name: name.into(), configured, queue, busy: Busy::No, not_before: 0, silences: 0 }
    }

    pub fn next_wake(&self) -> Option<u64> {
        match self.busy {
            Busy::Calling { deadline, .. } => Some(deadline),
            Busy::No if self.configured && !self.queue.is_empty() => Some(self.not_before),
            _ => None,
        }
    }

    pub fn view(&self, elapsed: u64) -> LaneView<'_> {
        let calling = match self.busy {
            Busy::Calling { number, .. } => Some(number),
            _ => None,
        };
        let circuit = match (self.silences, calling) {
            (0, _) => Circuit::Closed,
            (_, Some(_)) => Circuit::Probing,
            (_, None) => Circuit::Open,
        };
        let waits = matches!(self.busy, Busy::No) && !self.queue.is_empty();
        let next_call = waits.then(|| self.not_before.saturating_sub(elapsed));
        LaneView { destination: &self.name, circuit, queued: self.queue.len(), next_call, calling }
    }
}

impl Engine {
    /// Calls the destination if it is free and something waits for it.
    pub(crate) fn attend(&mut self, lane: usize) {
        let state = &self.lanes[lane];
        if !state.configured || !matches!(state.busy, Busy::No) || self.now.elapsed < state.not_before {
            return;
        }
        let Some((_, &number)) = state.queue.first_key_value() else { return };
        let event = &self.events[&number];
        match event.body.clone() {
            Some(body) => self.call(lane, number, body),
            None => {
                let place = event.place;
                self.lanes[lane].busy = Busy::Fetching;
                let read = DiskOp::Read { segment: place.segment, offset: place.offset, length: place.size };
                self.order(read, Awaited::Body { lane, number });
            }
        }
    }

    pub(crate) fn body_read(&mut self, lane: usize, number: u64, bytes: &[u8]) {
        match record::read(bytes, None, true) {
            Ok(record::Found { record: Record::Event { number: found, body, .. }, .. })
                if found == number =>
            {
                self.call(lane, number, body.into());
            }
            other => {
                let place = self.events[&number].place;
                let flaw = other.err().unwrap_or(record::Flaw::Position);
                self.halt(Halt::Damaged { segment: place.segment, offset: place.offset, flaw });
            }
        }
    }

    fn call(&mut self, lane: usize, number: u64, body: Arc<[u8]>) {
        self.calls += 1;
        let (id, seconds) = (self.id(number), self.now.date / 1000);
        // Destinations of the configuration come first among the lanes.
        let secret = &self.config.destinations[lane].secret;
        self.out.push(Output::Send(Delivery {
            attempt: Attempt { lane: lane as u32, serial: self.calls },
            destination: lane,
            number,
            signature: sign::signature(secret, &id, seconds, &body),
            id,
            seconds,
            body,
        }));
        let deadline = self.now.elapsed + self.config.timeout;
        self.lanes[lane].busy = Busy::Calling { serial: self.calls, number, deadline };
        if self.config.broken(Sabotage::EarlyMark) {
            self.delivered(lane, number);
        }
    }

    pub(crate) fn answered(&mut self, attempt: Attempt, outcome: Outcome) {
        let lane = attempt.lane as usize;
        let Some(Busy::Calling { serial, number, .. }) = self.lanes.get(lane).map(|lane| lane.busy) else {
            return;
        };
        // An answer that comes after the time limit speaks of a call that has
        // been given up, and maybe of another event.
        if serial != attempt.serial && !self.config.broken(Sabotage::LateAnswer) {
            return;
        }
        match outcome {
            Outcome::Delivered => self.delivered(lane, number),
            Outcome::Refused { retry_after } => self.refused(lane, number, retry_after),
            Outcome::Unavailable { retry_after } => self.unavailable(lane, retry_after),
        }
    }

    fn delivered(&mut self, lane: usize, number: u64) {
        let mut event = self.events.remove(&number).expect("events under delivery are known");
        self.live -= self.kept_bytes(&event);
        self.held -= event.body.take().map_or(0, |body| body.len());
        event.step = Step::Delivered;
        self.live += self.kept_bytes(&event);
        let turn = event.turn;
        self.events.insert(number, event);
        // Not worth an fsync: at worst the event is delivered again.
        self.append(&Record::Delivered { number }, Then::Nothing);
        let state = &mut self.lanes[lane];
        state.queue.remove(&turn);
        (state.busy, state.silences, state.not_before) = (Busy::No, 0, self.now.elapsed);
        self.attend(lane);
    }

    /// The destination answered that it does not want this event: the event
    /// pays for it.
    fn refused(&mut self, lane: usize, number: u64, retry_after: Option<u64>) {
        let event = self.events.get_mut(&number).expect("events under delivery are known");
        event.refusals += 1;
        let refusals = event.refusals;
        let old = self.now.date.saturating_sub(event.date) >= self.config.patience;
        self.lanes[lane].silences = 0;
        if refusals >= self.config.refusals || old {
            self.lanes[lane].not_before = self.now.elapsed;
            self.bury(lane, number);
        } else {
            self.append(&Record::Refused { number, refusals }, Then::Nothing);
            self.postpone(lane, refusals as u32, retry_after);
        }
    }

    /// The destination did not answer: its circuit opens, and no event pays.
    pub(crate) fn unavailable(&mut self, lane: usize, retry_after: Option<u64>) {
        let Busy::Calling { number, .. } = self.lanes[lane].busy else { return };
        self.lanes[lane].silences += 1;
        self.postpone(lane, self.lanes[lane].silences, retry_after);
        if self.now.date.saturating_sub(self.events[&number].date) >= self.config.patience {
            self.bury(lane, number);
        }
    }

    /// Doubles the delay at each failure and draws its second half at random, so
    /// that destinations that fell together are not called back together.
    fn postpone(&mut self, lane: usize, failures: u32, retry_after: Option<u64>) {
        let longest = self.config.longest_delay;
        let doubled = self.config.first_delay.saturating_mul(1 << (failures - 1).min(40)).min(longest);
        let drawn = doubled - self.random.under(doubled / 2 + 1);
        let asked = retry_after.unwrap_or(0).min(longest);
        let state = &mut self.lanes[lane];
        (state.busy, state.not_before) = (Busy::No, self.now.elapsed + drawn.max(asked));
    }

    /// Gives up on an event. The queue waits until this is durable: the next
    /// event must not overtake one that a crash would bring back.
    fn bury(&mut self, lane: usize, number: u64) {
        self.events.get_mut(&number).expect("events under delivery are known").step = Step::Dying;
        self.lanes[lane].busy = Busy::Burying;
        self.append(&Record::Dead { number }, Then::Bury(number));
        if self.config.broken(Sabotage::EarlyBurial) {
            self.buried(number);
        }
    }

    pub(crate) fn buried(&mut self, number: u64) {
        let event = self.events.get_mut(&number).expect("a dying event is not forgotten");
        if event.step != Step::Dying {
            return;
        }
        event.step = Step::Dead;
        self.held -= event.body.take().map_or(0, |body| body.len());
        let (lane, turn) = (event.lane, event.turn);
        let state = &mut self.lanes[lane];
        state.queue.remove(&turn);
        state.busy = Busy::No;
        self.attend(lane);
    }
}
