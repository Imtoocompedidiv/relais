//! What the simulator does not look at, because getting it wrong breaks no
//! promise: the space that the engine takes, and how long it waits.

use std::collections::{BTreeMap, VecDeque};

use engine::{
    Circuit, Config, Delivery, Destination, DiskOp, Engine, Input, Now, Outcome, Output, Reading, Reply,
};

/// A disk that never fails, and a network where nothing happens by itself.
struct Machine {
    engine: Engine,
    now: Now,
    files: BTreeMap<u32, Vec<u8>>,
    calls: VecDeque<Delivery>,
    replies: Vec<Reply>,
    bodies_read_back: u32,
}

impl Machine {
    fn new(seed: u64, change: impl FnOnce(&mut Config)) -> Self {
        let destinations = vec![Destination { name: "shop".into(), secret: vec![7; 32] }];
        let mut config = Config { destinations, ..Config::default() };
        change(&mut config);
        let mut machine = Self {
            engine: Engine::new(config, seed),
            now: Now { elapsed: 0, date: 1_800_000_000_999 },
            files: BTreeMap::new(),
            calls: VecDeque::new(),
            replies: Vec::new(),
            bodies_read_back: 0,
        };
        let outputs = machine.engine.start(machine.now).collect();
        machine.carry_out(outputs);
        machine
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
                Output::Halt(halt) => panic!("{halt:?}"),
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
                let file = self.files.get_mut(&segment).unwrap();
                assert_eq!(file.len(), offset as usize, "without crash, the log only grows at its end");
                file.extend(bytes);
            }
            DiskOp::Truncate { .. } => panic!("nothing to cut"),
            DiskOp::Sync { .. } | DiskOp::SyncNames => {}
            DiskOp::Remove { segment } => drop(self.files.remove(&segment)),
        }
        Reading::Done
    }

    fn submit(&mut self, rank: u64) {
        let body = format!("{rank:0200}").into_bytes().into();
        let key = rank.to_string().into_bytes();
        self.feed(Input::Submit { client: rank, destination: "shop".into(), key, body });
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

    fn log(&self) -> usize {
        self.files.values().map(Vec::len).sum()
    }
}

#[test]
fn space_and_memory_are_given_back() {
    const SEGMENT: u32 = 4096;
    let mut machine = Machine::new(1, |config| {
        (config.segment_bytes, config.memory_bytes, config.retention) = (SEGMENT, 1000, 0);
    });
    let mut longest = 0;
    for rank in 0..5000 {
        machine.submit(rank);
        machine.answer(Outcome::Delivered);
        longest = longest.max(machine.log());
    }
    assert_eq!(machine.replies.len(), 5000);
    // The log starts to shrink when more than half of it is useless, with a
    // margin of two segments, and one segment is being filled meanwhile.
    assert!(longest < 5 * SEGMENT as usize, "{longest} bytes");
    assert!(machine.engine.event_count() < 100);
    assert_eq!(machine.bodies_read_back, 0, "four bodies fit in memory, and one is enough");
}

#[test]
fn bodies_that_do_not_fit_in_memory_come_back_from_the_log() {
    let mut machine = Machine::new(1, |config| config.memory_bytes = 500);
    (0..10).for_each(|rank| machine.submit(rank));
    for rank in 0..10 {
        assert_eq!(*machine.calls[0].body, *format!("{rank:0200}").as_bytes());
        machine.answer(Outcome::Delivered);
    }
    assert_eq!(machine.bodies_read_back, 8);
}

/// Waits before each new call to a destination that fails eight times.
fn waits(seed: u64, first: u64, longest: u64, outcome: Outcome) -> Vec<u64> {
    let mut machine = Machine::new(seed, |config| {
        (config.first_delay, config.longest_delay, config.refusals) = (first, longest, 99);
    });
    machine.submit(0);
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
