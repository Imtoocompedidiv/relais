//! What the service has promised, kept by someone who only sees what producers,
//! operators and destinations see. Nothing here knows of logs or segments.

use std::sync::Arc;

use engine::{Delivery, Engine, Reply, Stage, sign};

use crate::setup::Setup;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Promise {
    /// An acknowledged event is never lost: it is delivered, or it waits among
    /// the dead letters.
    Kept,
    /// A destination first receives its events in the order in which they were
    /// accepted, dead letters excepted.
    Ordered,
    /// A key makes one event, and an identifier names one event.
    Unique,
    /// Destinations receive what producers sent, signed.
    Faithful,
    /// What the service says of an event is true.
    Honest,
    /// The service starts again after any crash, and ends its work once calm
    /// returns.
    Available,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Violation {
    pub promise: Promise,
    pub event: Option<u8>,
    /// Names the way in which the promise was broken.
    pub reason: &'static str,
}

/// What the outside world knows of one event.
#[derive(Clone, Default)]
pub struct Facts {
    /// Steps at which its producer first sent it and first held a receipt.
    pub sent: Option<u32>,
    pub acknowledged: Option<u32>,
    pub id: Option<String>,
    /// Step at which its destination first took it, and how many times it did.
    pub taken: Option<u32>,
    pub times: u32,
    pub turned_down: u32,
    /// The service has said that it was dead.
    pub dead: bool,
    pub replayed: bool,
    /// What the service last said of it.
    pub stage: Option<Stage>,
    /// The run of the service during which it said that it was delivered.
    settled: Option<u32>,
    /// Its number, looked up once in each run of the service.
    number: Option<(u32, Option<u64>)>,
    /// Earliest date told to the service since the event was first sent.
    since: u64,
}

pub struct Promises {
    pub facts: Vec<Facts>,
    setup: Arc<Setup>,
    /// The latest date the service was told.
    date: u64,
}

type Verdict = Result<(), Violation>;

fn broken(promise: Promise, event: u8, reason: &'static str) -> Verdict {
    Err(Violation { promise, event: Some(event), reason })
}

impl Promises {
    pub fn new(setup: Arc<Setup>) -> Self {
        Self { facts: vec![Facts::default(); setup.events.len()], setup, date: 0 }
    }

    pub fn sent(&mut self, event: u8, step: u32) {
        let facts = &mut self.facts[event as usize];
        if facts.sent.is_none() {
            (facts.sent, facts.since) = (Some(step), u64::MAX);
        }
    }

    /// True when the service may have forgotten an event and its key.
    fn forgettable(&self, event: u8) -> bool {
        let facts = &self.facts[event as usize];
        facts.taken.is_some() && self.date.saturating_sub(facts.since) >= self.setup.config.retention
    }

    /// The service answers the producer of `event`.
    pub fn replied(&mut self, event: u8, reply: &Reply, id: impl Fn(u64) -> String, step: u32) -> Verdict {
        match reply {
            Reply::Accepted { number, .. } => {
                self.identify(event, &id(*number))?;
                self.facts[event as usize].acknowledged.get_or_insert(step);
                Ok(())
            }
            Reply::Full => Ok(()),
            _ => broken(Promise::Unique, event, "reused"),
        }
    }

    /// One event, one identifier, unless the service had the right to forget.
    fn identify(&mut self, event: u8, id: &str) -> Verdict {
        if self
            .facts
            .iter()
            .enumerate()
            .any(|(k, other)| k != event as usize && other.id.as_deref() == Some(id))
        {
            return broken(Promise::Unique, event, "shared-id");
        }
        let forgettable = self.forgettable(event);
        let facts = &mut self.facts[event as usize];
        if facts.id.as_deref() == Some(id) {
            return Ok(());
        }
        if facts.id.is_some() && !forgettable {
            return broken(Promise::Unique, event, "two-ids");
        }
        (facts.id, facts.number, facts.settled) = (Some(id.into()), None, None);
        Ok(())
    }

    /// The service calls a destination. Returns the event it speaks of.
    pub fn called(&mut self, call: &Delivery, run: u32) -> Result<u8, Violation> {
        let planned = &self.setup.events;
        let altered = Violation { promise: Promise::Faithful, event: None, reason: "altered" };
        let event = planned.iter().position(|planned| planned.body == call.body).ok_or(altered)?;
        let site = &self.setup.config.destinations[call.destination];
        let signature = sign::signature(&site.secret, &call.id, call.seconds, &planned[event].body);
        let event_name = event as u8;
        if planned[event].destination as usize != call.destination || signature != call.signature {
            broken(Promise::Faithful, event_name, "misaddressed")?;
        }
        self.identify(event_name, &call.id)?;
        if self.facts[event].settled == Some(run) {
            broken(Promise::Honest, event_name, "again")?;
        }
        Ok(event_name)
    }

    /// The destination takes the event.
    pub fn taken(&mut self, event: u8, step: u32) -> Verdict {
        let destination = self.setup.events[event as usize].destination;
        self.facts[event as usize].times += 1;
        let Some(sent) =
            self.facts[event as usize].sent.filter(|_| self.facts[event as usize].taken.is_none())
        else {
            return Ok(());
        };
        self.facts[event as usize].taken = Some(step);
        for (k, before) in self.facts.iter().enumerate() {
            let earlier = before.acknowledged.is_some_and(|acknowledged| acknowledged < sent);
            let same = self.setup.events[k].destination == destination;
            if same && earlier && before.taken.is_none() && !before.dead {
                return broken(Promise::Ordered, k as u8, "overtaken");
            }
        }
        Ok(())
    }

    pub fn turned_down(&mut self, event: u8) {
        self.facts[event as usize].turned_down += 1;
    }

    pub fn told(&mut self, date: u64) {
        self.date = self.date.max(date);
        self.facts.iter_mut().for_each(|facts| facts.since = facts.since.min(date));
    }

    /// Asks the service about every event it has named.
    pub fn review(&mut self, engine: &Engine, run: u32) -> Verdict {
        for event in 0..self.facts.len() as u8 {
            let forgettable = self.forgettable(event);
            let config = &self.setup.config;
            let facts = &mut self.facts[event as usize];
            let Some(id) = &facts.id else { continue };
            let number = match facts.number {
                Some((known, number)) if known == run => number,
                _ => engine.number(id),
            };
            facts.number = Some((run, number));
            let Some(status) = number.and_then(|number| engine.status(number)) else {
                if forgettable || facts.acknowledged.is_none() {
                    continue;
                }
                return broken(Promise::Kept, event, "forgotten");
            };
            match status.stage {
                Stage::Queued if facts.dead && !facts.replayed => {
                    return broken(Promise::Honest, event, "risen");
                }
                Stage::Queued => {}
                Stage::Delivered if facts.taken.is_none() => {
                    return broken(Promise::Honest, event, "not-delivered");
                }
                Stage::Delivered => facts.settled = Some(run),
                Stage::Dead if facts.stage != Some(Stage::Dead) => {
                    let refused = facts.turned_down >= config.refusals as u32;
                    let old = self.date.saturating_sub(status.date) >= config.patience;
                    if !refused && !old {
                        return broken(Promise::Honest, event, "not-dead");
                    }
                    facts.dead = true;
                }
                Stage::Dead => {}
            }
            facts.stage = Some(status.stage);
        }
        Ok(())
    }

    /// The operator asks for a replay. It may succeed without anyone knowing.
    pub fn replayed(&mut self, id: &str) {
        for facts in self.facts.iter_mut().filter(|facts| facts.id.as_deref() == Some(id)) {
            facts.replayed = true;
        }
    }

    pub fn named(&self, id: &str) -> Option<u8> {
        self.facts.iter().position(|facts| facts.id.as_deref() == Some(id)).map(|event| event as u8)
    }

    /// Events that the service has declared dead at least once.
    pub fn dead(&self) -> Vec<u8> {
        (0..self.facts.len() as u8).filter(|&event| self.facts[event as usize].dead).collect()
    }

    /// Calm has lasted long enough for everything to be over.
    pub fn close(&self) -> Verdict {
        for (k, facts) in self.facts.iter().enumerate() {
            if facts.acknowledged.is_none() && facts.sent.is_some() {
                return broken(Promise::Available, k as u8, "unanswered");
            }
            if facts.acknowledged.is_some() && facts.taken.is_none() && !facts.dead {
                return broken(Promise::Kept, k as u8, "undelivered");
            }
        }
        Ok(())
    }
}
