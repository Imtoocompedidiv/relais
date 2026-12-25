//! The machine, the network and the people around the engine.

use std::sync::Arc;

use engine::{
    Attempt, Client, Delivery, DiskOp, Engine, Halt, Input, Now, Outcome, Output, Phase, Reply, crc32c,
};

use crate::action::{Action, Kind, Label, Mood};
use crate::disk::Disk;
use crate::promises::{Promise, Promises, Violation};
use crate::setup::Setup;

/// The operator, among the clients of the service.
/// Added to the number of the dead letter that an operator asks for. Producers
/// have smaller ones.
const OPERATOR: Client = 1 << 32;

/// Date at which lives begin, in milliseconds since 1970.
const BIRTH: u64 = 1_800_000_000_000;

pub struct Message {
    pub label: Label,
    /// Run of the service that sent it or waits for it.
    run: u32,
    content: Content,
}

enum Content {
    Request,
    Receipt(Reply),
    Call(Delivery),
    Answer(Attempt, Outcome),
}

/// Something worth telling a reader. The engine never sees these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fact {
    Sent {
        event: u8,
        again: bool,
    },
    Closed {
        event: u8,
    },
    Lost(Label),
    /// `known` if the service already had this event.
    Submitted {
        event: u8,
        known: bool,
    },
    /// Bytes, or sectors for an fsync.
    Disk {
        order: &'static str,
        segment: u32,
        size: u32,
        failed: bool,
    },
    Replied {
        event: u8,
        again: bool,
    },
    Holds {
        event: u8,
    },
    Called {
        event: u8,
        nth: u8,
    },
    Taken {
        event: u8,
        again: bool,
    },
    TurnedDown {
        event: u8,
    },
    Unreachable {
        event: u8,
    },
    Overloaded {
        event: u8,
    },
    Heard {
        event: u8,
        outcome: Outcome,
    },
    /// The answer reached a service that no longer waited for it.
    TooLate {
        event: u8,
    },
    GaveUp {
        event: u8,
    },
    Buried {
        event: u8,
    },
    Ready,
    Halted,
}

/// Counters under one name, so that none is forgotten when they are added or shown.
macro_rules! tally {
    ($($name:ident),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct Tally {
            $(pub $name: u64),+
        }

        impl Tally {
            pub fn add(&mut self, other: &Self) {
                $(self.$name += other.$name;)+
            }

            pub fn named(&self) -> impl Iterator<Item = (&'static str, u64)> {
                [$((stringify!($name), self.$name)),+].into_iter()
            }
        }
    };
}

// How often lives reach the situations that matter. A simulator that never meets
// an unfinished record proves nothing about unfinished records.
tally!(
    steps,
    events,
    kills,
    cuts,
    failed_orders,
    recoveries,
    unfinished_ends,
    unopened_segments,
    rewritten_ends,
    rotations,
    removals,
    bodies_read_back,
    deliveries,
    repeated_deliveries,
    time_limits,
    late_answers,
    dead_letters,
    replays,
    decays,
    refusals_to_start,
);

pub struct World {
    pub setup: Arc<Setup>,
    pub engine: Engine,
    /// The service runs.
    pub on: bool,
    /// The power is off.
    pub dark: bool,
    pub disk: Disk,
    pub wire: Vec<Message>,
    pub moods: Vec<Mood>,
    pub promises: Promises,
    /// Events whose producer holds a receipt.
    pub received: Vec<bool>,
    /// Requests and calls made for each event.
    requests: Vec<u8>,
    calls: Vec<u8>,
    elapsed: u64,
    shift: i64,
    frozen: Option<u64>,
    pub run: u32,
    pub step: u32,
    /// A bit has decayed: the service may refuse to start.
    pub rotten: bool,
    disk_failed: bool,
    pub halt: Option<Halt>,
    pub violation: Option<Violation>,
    /// The service rightly refused to start, and the life ends there.
    pub over: bool,
    pub digest: u64,
    pub tally: Tally,
    /// What the last action caused, if someone reads it.
    pub facts: Option<Vec<Fact>>,
}

impl World {
    pub fn new(setup: Arc<Setup>) -> Self {
        let count = setup.events.len();
        let mut world = Self {
            engine: Engine::new(setup.config.clone(), setup.seed),
            on: false,
            dark: false,
            disk: Disk::new(setup.sector),
            wire: Vec::new(),
            moods: vec![Mood::Well; setup.config.destinations.len()],
            promises: Promises::new(setup.clone()),
            received: vec![false; count],
            requests: vec![0; count],
            calls: vec![0; count],
            elapsed: 0,
            shift: 0,
            frozen: None,
            run: 0,
            step: 0,
            rotten: false,
            disk_failed: false,
            halt: None,
            violation: None,
            over: false,
            digest: 0,
            tally: Tally { events: count as u64, ..Tally::default() },
            facts: None,
            setup,
        };
        world.boot();
        while world.setup.settled && !world.ready() {
            world.disk_works();
        }
        world
    }

    /// The same action, on the message that resembles most the one it names if
    /// that one is not on the network. Taking an action out of a life shifts the
    /// labels of those that follow, which must keep their meaning.
    pub fn adapt(&self, action: Action) -> Action {
        let nearest = |label: Label| {
            let same = |message: &&Message| message.label.kind == label.kind;
            let distance = |message: &&Message| {
                let Label { event, nth, .. } = message.label;
                (event.abs_diff(label.event), nth.abs_diff(label.nth))
            };
            self.wire.iter().filter(same).min_by_key(distance).map_or(label, |message| message.label)
        };
        match action {
            Action::Arrive(label) => Action::Arrive(nearest(label)),
            Action::Lose(label) => Action::Lose(nearest(label)),
            Action::Repeat(label) => Action::Repeat(nearest(label)),
            action => action,
        }
    }

    pub fn ready(&self) -> bool {
        self.on && self.engine.phase() == Phase::Ready
    }

    pub fn now(&self) -> Now {
        let running = (BIRTH + self.elapsed).saturating_add_signed(self.shift);
        Now { elapsed: self.elapsed, date: self.frozen.unwrap_or(running) }
    }

    /// The event that a producer is trying to have accepted.
    pub fn current(&self, producer: u8) -> Option<u8> {
        let mine = |event: &usize| self.setup.events[*event].producer == producer && !self.received[*event];
        (0..self.setup.events.len()).find(mine).map(|event| event as u8)
    }

    /// Requests made so far for an event.
    pub fn requests(&self, event: u8) -> u8 {
        self.requests[event as usize]
    }

    /// True once nothing more can happen.
    pub fn finished(&self) -> bool {
        self.violation.is_some() || self.over
    }

    /// Does one thing. Returns false, and changes nothing, if it makes no sense
    /// at this point.
    pub fn apply(&mut self, action: Action) -> bool {
        if self.finished() {
            return false;
        }
        if let Some(facts) = &mut self.facts {
            facts.clear();
        }
        let done = self.act(action);
        self.step += done as u32;
        self.tally.steps += done as u64;
        done
    }

    fn act(&mut self, action: Action) -> bool {
        match action {
            Action::Submit(producer) => self.submit(producer),
            Action::Arrive(label) => self.take(label, false).is_some_and(|message| self.arrive(message)),
            Action::Repeat(label) => {
                matches!(label.kind, Kind::Request | Kind::Call)
                    && self.take(label, true).is_some_and(|message| self.arrive(message))
            }
            Action::Lose(label) => {
                self.tell(Fact::Lost(label));
                self.take(label, false).is_some()
            }
            Action::Disk => self.disk_works(),
            Action::DiskFails(kept) => self.disk_fails(kept),
            Action::Elapse => self.elapse(),
            Action::Sleep(duration) => {
                self.elapsed += duration as u64;
                true
            }
            Action::Shift(seconds) => {
                self.shift += seconds as i64 * 1000;
                true
            }
            Action::Freeze => {
                self.frozen = if self.frozen.is_some() { None } else { Some(self.now().date) };
                true
            }
            Action::Mood(destination, mood) => match self.moods.get_mut(destination as usize) {
                Some(known) if *known != mood => {
                    *known = mood;
                    true
                }
                _ => false,
            },
            Action::Replay => self.replay(),
            Action::Kill(done) => {
                let on = self.on;
                if on {
                    self.disk.abandon(done);
                    self.tally.kills += 1;
                    self.on = false;
                }
                on
            }
            Action::Cut(fate) => {
                let lit = !self.dark;
                if lit {
                    self.disk.cut(fate);
                    self.tally.cuts += 1;
                    (self.on, self.dark) = (false, true);
                }
                lit
            }
            Action::Rot(at, flip) => {
                let vouched = self.disk.vouched();
                let possible = self.dark && !self.rotten && vouched > 0;
                if possible {
                    self.disk.rot(at as usize % vouched, flip);
                    self.rotten = true;
                    self.tally.decays += 1;
                }
                possible
            }
            Action::Restart => {
                let off = !self.on;
                if off {
                    self.boot();
                }
                off
            }
        }
    }

    fn tell(&mut self, fact: Fact) {
        if let Some(facts) = &mut self.facts {
            facts.push(fact);
        }
    }

    fn boot(&mut self) {
        self.run += 1;
        (self.on, self.dark, self.halt) = (true, false, None);
        self.engine = Engine::new(self.setup.config.clone(), self.setup.seed ^ self.run as u64);
        let now = self.now();
        let outputs = self.engine.start(now).collect();
        self.carry_out(outputs);
        self.tally.recoveries += 1;
    }

    fn submit(&mut self, producer: u8) -> bool {
        let Some(event) = self.current(producer) else { return false };
        let nth = &mut self.requests[event as usize];
        if *nth == u8::MAX {
            let promise = Promise::Available;
            self.judge(Err(Violation { promise, event: Some(event), reason: "unanswered" }));
            return true;
        }
        *nth += 1;
        let (nth, again) = (*nth, *nth > 1);
        self.promises.sent(event, self.step);
        self.send(Label { kind: Kind::Request, event, nth }, Content::Request);
        self.tell(Fact::Sent { event, again });
        true
    }

    fn send(&mut self, label: Label, content: Content) {
        self.wire.push(Message { label, run: self.run, content });
    }

    fn take(&mut self, label: Label, copy: bool) -> Option<Message> {
        let rank = self.wire.iter().position(|message| message.label == label)?;
        if !copy {
            return Some(self.wire.remove(rank));
        }
        let Message { run, ref content, .. } = self.wire[rank];
        let content = match content {
            Content::Request => Content::Request,
            Content::Receipt(reply) => Content::Receipt(*reply),
            Content::Call(delivery) => Content::Call(delivery.clone()),
            Content::Answer(attempt, outcome) => Content::Answer(*attempt, *outcome),
        };
        Some(Message { label, run, content })
    }

    fn arrive(&mut self, message: Message) -> bool {
        let Label { event, nth, .. } = message.label;
        match message.content {
            Content::Request => {
                if self.ready() {
                    let (events, told) = (self.engine.event_count(), self.facts.as_ref().map_or(0, Vec::len));
                    let planned = &self.setup.events[event as usize];
                    let input = Input::Submit {
                        client: (event as u64) << 8 | nth as u64,
                        destination: self.setup.config.destinations[planned.destination as usize]
                            .name
                            .clone(),
                        key: planned.key.clone().into_bytes(),
                        body: planned.body.clone(),
                    };
                    self.feed(input);
                    let known = self.engine.event_count() == events;
                    if let Some(facts) = &mut self.facts {
                        facts.insert(told, Fact::Submitted { event, known });
                    }
                } else {
                    self.tell(Fact::Closed { event });
                }
            }
            Content::Receipt(_) => {
                self.received[event as usize] = true;
                self.tell(Fact::Holds { event });
            }
            Content::Call(delivery) => self.visit(message.label, delivery, message.run),
            Content::Answer(attempt, outcome) => {
                // The connection died with the run that had opened it.
                if self.ready() && message.run == self.run {
                    let waited = |engine: &Engine| engine.lanes().nth(attempt.lane as usize).unwrap().calling;
                    let before = waited(&self.engine);
                    self.tell(Fact::Heard { event, outcome });
                    self.feed(Input::Answer { attempt, outcome });
                    if self.on && (before.is_none() || before == waited(&self.engine)) {
                        self.tally.late_answers += 1;
                        self.tell(Fact::TooLate { event });
                    }
                } else {
                    self.tell(Fact::TooLate { event });
                }
            }
        }
        true
    }

    /// A call reaches its destination, or finds the door closed.
    fn visit(&mut self, label: Label, delivery: Delivery, run: u32) {
        let event = label.event;
        let outcome = match self.moods[delivery.destination] {
            Mood::Unreachable => {
                self.tell(Fact::Unreachable { event });
                Outcome::Unavailable { retry_after: None }
            }
            Mood::Overloaded => {
                self.tell(Fact::Overloaded { event });
                Outcome::Unavailable { retry_after: Some(700) }
            }
            Mood::Well if !self.setup.events[event as usize].poison => {
                self.tally.deliveries += 1;
                let again = self.promises.facts[event as usize].taken.is_some();
                self.tally.repeated_deliveries += again as u64;
                self.tell(Fact::Taken { event, again });
                let verdict = self.promises.taken(event, &delivery.id, self.step);
                self.judge(verdict);
                Outcome::Delivered
            }
            Mood::Well | Mood::Refusing => {
                self.promises.turned_down(event, &delivery.id);
                self.tell(Fact::TurnedDown { event });
                Outcome::Refused { retry_after: None }
            }
        };
        let content = Content::Answer(delivery.attempt, outcome);
        self.wire.push(Message { label: Label { kind: Kind::Answer, ..label }, run, content });
    }

    fn disk_works(&mut self) -> bool {
        let Some((order, result)) = self.disk.work() else { return false };
        self.tell_order(&order, result.is_err());
        self.feed(Input::Disk(result));
        true
    }

    fn disk_fails(&mut self, kept: u64) -> bool {
        let Some(order) = self.disk.fail(kept) else { return false };
        self.disk_failed = true;
        self.tally.failed_orders += 1;
        self.tell_order(&order, true);
        self.feed(Input::Disk(Err("input/output error".into())));
        true
    }

    fn tell_order(&mut self, order: &DiskOp, failed: bool) {
        let (order, segment, size) = match order {
            DiskOp::List => ("list", 0, 0),
            DiskOp::Read { segment, length, .. } => ("read", *segment, *length),
            DiskOp::Create { segment } => ("create", *segment, 0),
            DiskOp::Write { segment, bytes, .. } => ("write", *segment, bytes.len() as u32),
            DiskOp::Truncate { segment, length } => ("truncate", *segment, *length),
            DiskOp::Sync { segment } => ("sync", *segment, 0),
            DiskOp::SyncNames => ("sync-names", 0, 0),
            DiskOp::Remove { segment } => ("remove", *segment, 0),
        };
        self.tell(Fact::Disk { order, segment, size, failed });
    }

    fn elapse(&mut self) -> bool {
        let Some(wake) = self.engine.next_wake().filter(|_| self.ready()) else { return false };
        self.elapsed = self.elapsed.max(wake);
        let calling = |engine: &Engine| engine.lanes().map(|lane| lane.calling).collect::<Vec<_>>();
        let before = calling(&self.engine);
        self.feed(Input::Wake);
        for (before, after) in before.into_iter().zip(calling(&self.engine)) {
            if let Some(number) = before.filter(|_| before != after) {
                self.tally.time_limits += 1;
                let id = self.engine.id(number);
                if let Some(event) = self.promises.named(&id) {
                    self.tell(Fact::GaveUp { event });
                }
            }
        }
        true
    }

    fn replay(&mut self) -> bool {
        let Some(number) = self.engine.dead_letters().next().filter(|_| self.ready()) else { return false };
        self.promises.replay_asked(&self.engine.id(number), self.now().date, self.run);
        self.tally.replays += 1;
        self.feed(Input::Replay { client: OPERATOR + number, number });
        true
    }

    fn feed(&mut self, input: Input) {
        let now = self.now();
        self.promises.told(now.date);
        let outputs = self.engine.handle(now, input).collect();
        self.carry_out(outputs);
        if self.ready() && self.violation.is_none() {
            let dead = self.promises.dead();
            let verdict = self.promises.review(&self.engine, self.run);
            self.judge(verdict);
            for event in self.promises.dead().into_iter().filter(|event| !dead.contains(event)) {
                self.tally.dead_letters += 1;
                self.tell(Fact::Buried { event });
            }
        }
    }

    fn carry_out(&mut self, outputs: Vec<Output>) {
        for output in outputs {
            self.mix(&output);
            match output {
                Output::Disk(order) => {
                    match order {
                        DiskOp::Create { segment } if segment > 1 => self.tally.rotations += 1,
                        DiskOp::Remove { .. } => self.tally.removals += 1,
                        DiskOp::Read { offset, .. } if offset > 0 => self.tally.bodies_read_back += 1,
                        _ => {}
                    }
                    self.disk.queue.push_back(order);
                }
                Output::Reply { client, reply } if client >= OPERATOR => {
                    let verdict = self.promises.replay_answered(&self.engine.id(client - OPERATOR), &reply);
                    self.judge(verdict);
                }
                Output::Reply { client, reply } => {
                    let (event, nth) = ((client >> 8) as u8, client as u8);
                    let verdict =
                        self.promises.replied(event, &reply, |number| self.engine.id(number), self.step);
                    self.judge(verdict);
                    self.tell(Fact::Replied {
                        event,
                        again: matches!(reply, Reply::Accepted { again: true, .. }),
                    });
                    self.send(Label { kind: Kind::Receipt, event, nth }, Content::Receipt(reply));
                }
                Output::Send(delivery) => match self.promises.called(&delivery, self.run) {
                    Ok(event) => {
                        let nth = &mut self.calls[event as usize];
                        *nth = nth.saturating_add(1);
                        let nth = *nth;
                        self.tell(Fact::Called { event, nth });
                        self.send(Label { kind: Kind::Call, event, nth }, Content::Call(delivery));
                    }
                    Err(violation) => self.judge(Err(violation)),
                },
                Output::Ready => {
                    let report = self.engine.report();
                    self.tally.unfinished_ends += report.cut.is_some() as u64;
                    self.tally.rewritten_ends += (report.rewritten > 0) as u64;
                    self.tally.unopened_segments += report.unopened as u64;
                    self.tell(Fact::Ready);
                }
                Output::Halt(halt) => self.halted(halt),
            }
        }
    }

    fn halted(&mut self, halt: Halt) {
        self.on = false;
        self.disk.abandon(0);
        self.tell(Fact::Halted);
        match &halt {
            Halt::Disk(_) if self.disk_failed => {}
            Halt::Damaged { .. } | Halt::Missing { .. } if self.rotten => {
                self.over = true;
                self.tally.refusals_to_start += 1;
            }
            _ => {
                let reason = if matches!(halt, Halt::Disk(_)) { "halts" } else { "refuses-to-start" };
                self.judge(Err(Violation { promise: Promise::Available, event: None, reason }));
            }
        }
        self.halt = Some(halt);
    }

    pub fn judge(&mut self, verdict: Result<(), Violation>) {
        if let Err(violation) = verdict {
            self.violation.get_or_insert(violation);
        }
    }

    /// Folds everything the engine does into one number. Two runs of the same
    /// life must agree on it, on any machine.
    fn mix(&mut self, output: &Output) {
        let word = match output {
            Output::Disk(DiskOp::Write { segment, offset, bytes }) => {
                (*segment as u64) << 48 ^ (*offset as u64) << 32 ^ crc32c(&[bytes]) as u64
            }
            Output::Disk(DiskOp::Read { segment, offset, .. }) => {
                1 << 63 | (*segment as u64) << 32 | *offset as u64
            }
            Output::Disk(DiskOp::Truncate { segment, length }) => {
                2 << 61 | (*segment as u64) << 32 | *length as u64
            }
            Output::Disk(order) => crc32c(&[format!("{order:?}").as_bytes()]) as u64,
            Output::Reply { client, reply } => client ^ crc32c(&[format!("{reply:?}").as_bytes()]) as u64,
            Output::Send(call) => crc32c(&[call.signature.as_bytes(), call.id.as_bytes()]) as u64,
            Output::Ready => 3,
            Output::Halt(halt) => crc32c(&[format!("{halt:?}").as_bytes()]) as u64,
        };
        self.digest = (self.digest.rotate_left(5) ^ word).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ self.elapsed;
    }
}
