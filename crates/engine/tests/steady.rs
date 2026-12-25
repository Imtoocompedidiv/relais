//! What the simulator does not look at: the space that the engine takes, how long
//! it waits, files that vanish, destinations that come and go.

use std::collections::{BTreeMap, VecDeque};

use engine::{
    Circuit, Config, Delivery, Destination, DiskOp, Engine, Halt, Input, Now, Outcome, Output, Reading, Reply,
};

const SEGMENT: u32 = 4096;

/// Two destinations, and an engine in a hurry to forget.
fn config() -> Config {
    let destinations = ["shop", "bank"].map(|name| Destination { name: name.into(), secret: vec![7; 32] });
    Config {
        destinations: destinations.into(),
        segment_bytes: SEGMENT,
        memory_bytes: 1000,
        retention: 0,
        ..Config::default()
    }
}

/// A disk that never fails, and a network where nothing happens by itself.
struct Machine {
    engine: Engine,
    now: Now,
    files: BTreeMap<u32, Vec<u8>>,
    calls: VecDeque<Delivery>,
    replies: Vec<Reply>,
    bodies_read_back: u32,
    /// Length of the log each time a file was removed.
    removals: Vec<usize>,
    halt: Option<Halt>,
}

impl Machine {
    fn new(seed: u64, config: Config) -> Self {
        let mut machine = Self {
            engine: Engine::new(config, seed),
            now: Now { elapsed: 0, date: 1_800_000_000_999 },
            files: BTreeMap::new(),
            calls: VecDeque::new(),
            replies: Vec::new(),
            bodies_read_back: 0,
            removals: Vec::new(),
            halt: None,
        };
        machine.start();
        machine
    }

    fn start(&mut self) {
        let outputs = self.engine.start(self.now).collect();
        self.carry_out(outputs);
    }

    /// The process dies, and another one takes its place.
    fn restart(&mut self, config: Config) {
        self.engine = Engine::new(config, 1);
        self.calls.clear();
        self.start();
    }

    fn feed(&mut self, input: Input) {
        let outputs = self.engine.handle(self.now, input).collect();
        self.carry_out(outputs);
    }

    fn carry_out(&mut self, mut outputs: VecDeque<Output>) {
        while let Some(output) = outputs.pop_front() {
            match output {
                Output::Disk(order) => {
                    let reading = self.work(order);
                    outputs.extend(self.engine.handle(self.now, Input::Disk(Ok(reading))));
                }
                Output::Send(call) => self.calls.push_back(call),
                Output::Reply { reply, .. } => self.replies.push(reply),
                Output::Ready => {}
                Output::Halt(halt) => self.halt = Some(halt),
            }
        }
    }

    fn work(&mut self, order: DiskOp) -> Reading {
        match order {
            DiskOp::List => {
                let lengths = self.files.iter().map(|(&segment, bytes)| (segment, bytes.len() as u32));
                return Reading::Segments(lengths.collect());
            }
            DiskOp::Read { segment, offset, length } => {
                // Every file starts with its own header, so this is a body.
                self.bodies_read_back += (offset > 0) as u32;
                let (from, to) = (offset as usize, (offset + length) as usize);
                return Reading::Bytes(self.files[&segment][from..to].to_vec());
            }
            DiskOp::Create { segment } => drop(self.files.insert(segment, Vec::new())),
            DiskOp::Write { segment, offset, bytes } => {
                let file = self.file(segment);
                file.truncate(offset as usize);
                assert_eq!(file.len(), offset as usize, "a hole in the log");
                file.extend(bytes);
            }
            DiskOp::Truncate { segment, length } => self.file(segment).truncate(length as usize),
            DiskOp::Sync { .. } | DiskOp::SyncNames => {}
            DiskOp::Remove { segment } => {
                self.removals.push(self.log());
                self.files.remove(&segment);
            }
        }
        Reading::Done
    }

    fn file(&mut self, segment: u32) -> &mut Vec<u8> {
        self.files.get_mut(&segment).expect("the engine uses files that exist")
    }

    fn log(&self) -> usize {
        self.files.values().map(Vec::len).sum()
    }

    fn submit(&mut self, destination: &str, rank: u64) {
        let body = format!("{rank:0200}").into_bytes().into();
        let key = rank.to_string().into_bytes();
        self.feed(Input::Submit { client: rank, destination: destination.into(), key, body });
    }

    fn answer(&mut self, outcome: Outcome) {
        let call = self.calls.pop_front().expect("a call is under way");
        assert_eq!(call.seconds, self.now.date / 1000);
        self.feed(Input::Answer { attempt: call.attempt, outcome });
    }

    fn sleep(&mut self, duration: u64) {
        self.now.elapsed += duration;
        self.now.date += duration;
        self.feed(Input::Wake);
    }
}

#[test]
fn space_and_memory_are_given_back() {
    let mut machine = Machine::new(1, config());
    let mut longest = 0;
    for rank in 0..5000 {
        machine.submit("shop", rank);
        if rank % 700 == 0 {
            machine.restart(config());
        }
        machine.answer(Outcome::Delivered);
        longest = longest.max(machine.log());
    }
    assert_eq!(machine.replies.len(), 5000);
    // The log starts to shrink when more than half of it is useless, with a
    // margin of two segments, and one segment is being filled meanwhile.
    assert!(longest < 5 * SEGMENT as usize, "{longest} bytes");
    assert!(machine.removals.iter().all(|&log| log > 2 * SEGMENT as usize), "a small log is left alone");
    assert!(machine.engine.event_count() < 100);
    assert_eq!(machine.bodies_read_back, 0, "four bodies fit in memory, and one is enough");
}

#[test]
fn bodies_that_do_not_fit_in_memory_come_back_from_the_log() {
    let mut machine = Machine::new(1, config());
    (0..12).for_each(|rank| machine.submit("shop", rank));
    for rank in 0..12 {
        assert_eq!(*machine.calls[0].body, *format!("{rank:0200}").as_bytes());
        machine.answer(Outcome::Delivered);
    }
    assert_eq!(machine.bodies_read_back, 7, "the first five stayed in memory");
}

#[test]
fn a_full_log_refuses_events_even_after_a_restart() {
    let limit = 3 * SEGMENT as usize;
    let config = || Config { log_bytes: limit as u64, ..config() };
    let mut machine = Machine::new(1, config());
    // Nothing is delivered, so nothing can be given back.
    (0..100).for_each(|rank| machine.submit("shop", rank));
    let accepted = machine.replies.iter().filter(|reply| matches!(reply, Reply::Accepted { .. })).count();
    assert!(machine.replies[accepted..].iter().all(|&reply| reply == Reply::Full));
    let event = engine::record::event_size("shop".len(), 2, 200);
    assert!((limit - event..=limit).contains(&machine.log()), "{} bytes", machine.log());

    machine.restart(config());
    machine.submit("shop", 100);
    assert_eq!(machine.replies.last(), Some(&Reply::Full));
    machine.submit("shop", 0);
    assert_eq!(machine.replies.last(), Some(&Reply::Accepted { number: 1, again: true }));
}

#[test]
fn a_file_that_has_vanished_is_missed() {
    let mut machine = Machine::new(1, config());
    (0..100).for_each(|rank| machine.submit("shop", rank));
    let files = machine.files.clone();
    let last = *files.keys().next_back().unwrap();
    assert!(last > 4);
    for segment in 1..last {
        machine.files.remove(&segment);
        machine.restart(config());
        assert_eq!(machine.halt.take(), Some(Halt::Missing { segment }));
        machine.files = files.clone();
    }
    machine.restart(config());
    assert_eq!(machine.halt, None);
}

#[test]
fn an_unfinished_write_is_measured() {
    let mut machine = Machine::new(1, config());
    machine.submit("shop", 0);
    let whole = machine.log();
    machine.file(1).extend([0xff; 30]);
    machine.restart(config());
    let report = machine.engine.report();
    let cut = report.cut.as_ref().expect("30 bytes that mean nothing");
    assert_eq!((cut.segment, cut.offset as usize, cut.bytes), (1, whole, 30));
    // The event came after the last record that vouches for others.
    assert_eq!(report.rewritten as usize, engine::record::event_size("shop".len(), 1, 200));
}

#[test]
fn a_destination_may_leave_the_configuration_and_come_back() {
    let mut machine = Machine::new(1, config());
    machine.submit("bank", 0);
    machine.submit("shop", 1);
    let mut alone = config();
    alone.destinations.remove(1);
    machine.restart(alone);
    assert_eq!(machine.engine.lanes().count(), 1);
    machine.submit("bank", 2);
    assert_eq!(machine.replies.last(), Some(&Reply::UnknownDestination));
    machine.answer(Outcome::Delivered);
    assert!(machine.calls.is_empty(), "nobody knows where the bank is");

    machine.restart(config());
    assert_eq!(machine.calls.len(), 1);
    assert_eq!((machine.calls[0].destination, machine.calls[0].number), (1, 1));
}

/// Waits before each new call to a destination that fails eight times.
fn waits(seed: u64, first: u64, longest: u64, outcome: Outcome) -> Vec<u64> {
    let config = Config { first_delay: first, longest_delay: longest, refusals: 99, ..config() };
    let mut machine = Machine::new(seed, config);
    machine.submit("shop", 0);
    let mut waits = Vec::new();
    for _ in 0..8 {
        machine.answer(outcome);
        assert!(machine.calls.is_empty());
        let lane = machine.engine.lanes().next().unwrap();
        let silent = matches!(outcome, Outcome::Unavailable { .. });
        assert_eq!(lane.circuit, if silent { Circuit::Open } else { Circuit::Closed });
        let wait = lane.next_call.expect("a call is planned");
        machine.sleep(wait - 1);
        assert!(machine.calls.is_empty(), "called too early");
        machine.sleep(1);
        assert_eq!(machine.calls.len(), 1, "called too late");
        let lane = machine.engine.lanes().next().unwrap();
        assert_eq!(lane.next_call, None, "the call has left");
        waits.push(wait);
    }
    waits
}

#[test]
fn delays_double_up_to_a_limit() {
    for outcome in [Outcome::Refused { retry_after: None }, Outcome::Unavailable { retry_after: None }] {
        for seed in 0..50 {
            let expected = [1000, 2000, 4000, 8000, 9000, 9000, 9000, 9000];
            for (wait, longest) in waits(seed, 1000, 9000, outcome).into_iter().zip(expected) {
                assert!((longest / 2..=longest).contains(&wait), "{wait} ms instead of {longest}");
            }
        }
    }
}

#[test]
fn the_second_half_of_a_delay_is_drawn_at_random() {
    let refused = Outcome::Refused { retry_after: None };
    let mut seen: Vec<_> = (0..50).flat_map(|seed| waits(seed, 4, 4, refused)).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, [2, 3, 4]);
}

#[test]
fn a_destination_may_ask_for_more_time() {
    let asks = |delay| Outcome::Unavailable { retry_after: Some(delay) };
    assert_eq!(waits(1, 10, 5000, asks(3000))[0], 3000);
    assert_eq!(waits(1, 10, 5000, asks(60_000))[0], 5000, "within reason");
    assert!(waits(1, 1000, 5000, asks(1))[0] >= 500);
}
