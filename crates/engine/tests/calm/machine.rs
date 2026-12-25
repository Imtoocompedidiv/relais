//! The engine on a disk and a network where nothing happens by itself.

use std::collections::{BTreeMap, VecDeque};

use engine::{
    Config, Delivery, Destination, DiskOp, Engine, Halt, Input, Now, Outcome, Output, Reading, Reply,
};

pub const SEGMENT: u32 = 4096;

/// Two destinations, and an engine in a hurry to forget.
pub fn config() -> Config {
    let destinations = ["shop", "bank"].map(|name| Destination { name: name.into(), secret: vec![7; 32] });
    Config {
        destinations: destinations.into(),
        segment_bytes: SEGMENT,
        memory_bytes: 1000,
        retention: 0,
        ..Config::default()
    }
}

pub struct Machine {
    pub engine: Engine,
    now: Now,
    pub files: BTreeMap<u32, Vec<u8>>,
    pub calls: VecDeque<Delivery>,
    pub replies: Vec<Reply>,
    pub bodies_read_back: u32,
    /// Length of the log each time a file was removed.
    pub removals: Vec<usize>,
    pub halt: Option<Halt>,
}

impl Machine {
    pub fn new(seed: u64, config: Config) -> Self {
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
    pub fn restart(&mut self, config: Config) {
        self.engine = Engine::new(config, 1);
        self.calls.clear();
        self.start();
    }

    pub fn feed(&mut self, input: Input) {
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

    pub fn file(&mut self, segment: u32) -> &mut Vec<u8> {
        self.files.get_mut(&segment).expect("the engine uses files that exist")
    }

    pub fn log(&self) -> usize {
        self.files.values().map(Vec::len).sum()
    }

    pub fn submit(&mut self, destination: &str, rank: u64) {
        let body = format!("{rank:0200}").into_bytes().into();
        let key = rank.to_string().into_bytes();
        self.feed(Input::Submit { client: rank, destination: destination.into(), key, body });
    }

    pub fn answer(&mut self, outcome: Outcome) {
        let call = self.calls.pop_front().expect("a call is under way");
        assert_eq!(call.seconds, self.now.date / 1000);
        self.feed(Input::Answer { attempt: call.attempt, outcome });
    }

    pub fn sleep(&mut self, duration: u64) {
        self.now.elapsed += duration;
        self.now.date += duration;
        self.feed(Input::Wake);
    }
}
