//! What the service does before anything else: read the log again.
//!
//! The end of the log may be anything. A power cut can leave the last writes
//! whole, absent, or in pieces, and all of that is normal: nobody was told that
//! these records were safe. The rest must be intact. To tell the two apart,
//! recovery looks beyond the first bytes it cannot read. A sound record there
//! whose `durable` field lies past them proves that they had been synced, so
//! they are damaged, and the service refuses to start rather than forget an
//! event it had promised to keep.

use std::collections::BTreeMap;

use crate::config::Sabotage;
use crate::delivery::Lane;
use crate::engine::{Awaited, Engine, Event, Place, Running, Step};
use crate::intake::{body_digest, key_name};
use crate::io::{DiskOp, Halt, Output, Reading};
use crate::journal::Then;
use crate::record::{self, Flaw, Found, Record};

#[derive(Default)]
pub(crate) struct Recovery {
    stage: Stage,
    /// Segments present and their lengths. Creations and removals are synced one
    /// by one, so no crash can leave a hole between them.
    names: BTreeMap<u32, u32>,
    /// Where the next segment must start, once that is known.
    position: Option<u64>,
    /// The furthest point that some record says is durable.
    durable: u64,
    /// Oldest segment still needed, according to the latest record that says so.
    first: u32,
}

#[derive(Default, Clone, Copy)]
enum Stage {
    #[default]
    Listing,
    Replaying(u32),
    /// Waiting for so many orders that repair the end of the log.
    Mending(usize),
}

/// What recovery found, for the operator.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub segments: u32,
    pub records: u64,
    pub cut: Option<Cut>,
    /// The last segment was being created and has been opened again.
    pub unopened: bool,
    /// Bytes written and synced again because nothing proved them durable.
    pub rewritten: u32,
}

/// The unfinished end of the log.
#[derive(Clone, Debug)]
pub struct Cut {
    pub segment: u32,
    pub offset: u32,
    pub bytes: u32,
    pub flaw: Flaw,
}

pub struct End {
    /// Where the first bytes that are not a record start.
    pub offset: usize,
    pub flaw: Option<Flaw>,
}

/// Visits the records of a segment that starts at `start`, up to the first flaw.
pub fn walk<'a>(
    bytes: &'a [u8],
    start: Option<u64>,
    verify: bool,
    mut visit: impl FnMut(usize, Found<'a>),
) -> End {
    let mut offset = 0;
    let mut start = start;
    while offset < bytes.len() {
        match record::read(&bytes[offset..], start.map(|start| start + offset as u64), verify) {
            Ok(found) => {
                start.get_or_insert(found.position.wrapping_sub(offset as u64));
                visit(offset, found);
                offset += found.size;
            }
            Err(flaw) => return End { offset, flaw: Some(flaw) },
        }
    }
    End { offset, flaw: None }
}

/// Looks after `flaw`, in a segment that starts at `start`, for a record that
/// proves the bytes at `flaw` had been synced.
pub fn witness(bytes: &[u8], flaw: usize, start: u64) -> Option<usize> {
    (flaw + 1..bytes.len()).find(|&offset| {
        let found = record::read(&bytes[offset..], Some(start + offset as u64), true);
        found.is_ok_and(|found| found.durable > start + flaw as u64)
    })
}

impl Engine {
    pub(crate) fn recover(&mut self, reading: Reading) {
        let Running::Recovering(recovery) = &mut self.running else { return };
        match (recovery.stage, reading) {
            (Stage::Listing, Reading::Segments(names)) => {
                recovery.names = names.into_iter().collect();
                self.listed();
            }
            (Stage::Replaying(segment), Reading::Bytes(bytes)) => self.replayed(segment, &bytes),
            (Stage::Mending(1), _) => self.mended(),
            (Stage::Mending(left), _) => recovery.stage = Stage::Mending(left - 1),
            _ => self.halt(Halt::Disk("the disk answered another question".into())),
        }
    }

    fn recovery(&mut self) -> &mut Recovery {
        match &mut self.running {
            Running::Recovering(recovery) => recovery,
            _ => unreachable!("only called during recovery"),
        }
    }

    fn listed(&mut self) {
        let recovery = self.recovery();
        let names = &recovery.names;
        let (Some(&oldest), Some(&newest)) = (names.keys().next(), names.keys().next_back()) else {
            return self.create(DiskOp::Create { segment: 1 });
        };
        if let Some(segment) = (oldest..newest).find(|segment| !names.contains_key(segment)) {
            return self.halt(Halt::Missing { segment });
        }
        recovery.position = (oldest == 1).then_some(0);
        self.read_segment(oldest);
    }

    fn read_segment(&mut self, segment: u32) {
        let recovery = self.recovery();
        recovery.stage = Stage::Replaying(segment);
        let length = recovery.names[&segment];
        self.order(DiskOp::Read { segment, offset: 0, length }, Awaited::Recovery);
    }

    /// Starts a new log.
    fn create(&mut self, creation: DiskOp) {
        self.store = self.random.next();
        (self.journal.segment, self.journal.first) = (1, 1);
        self.open_segment(vec![creation]);
    }

    /// Writes the first record of the current segment, after `orders`.
    fn open_segment(&mut self, mut orders: Vec<DiskOp>) {
        let segment = self.journal.segment;
        let bytes = self.opening(self.journal.start);
        self.journal.offset = bytes.len() as u32;
        orders.push(DiskOp::Write { segment, offset: 0, bytes });
        orders.push(DiskOp::Sync { segment });
        self.mend(orders);
    }

    /// Carries out `orders`, and finishes a removal that was interrupted.
    fn mend(&mut self, mut orders: Vec<DiskOp>) {
        let first = self.journal.first;
        for segment in self.recovery().names.range(..first).map(|(&segment, _)| segment).collect::<Vec<_>>() {
            let length = self.journal.closed.remove(&segment).unwrap_or(0);
            self.journal.closed_bytes -= length as u64;
            orders.push(DiskOp::Remove { segment });
        }
        // Useful events have been copied. These were left to be forgotten.
        let left = self.events.iter().filter(|(_, event)| event.place.segment < first);
        for number in left.map(|(&number, _)| number).collect::<Vec<_>>() {
            self.forget(number);
        }
        orders.push(DiskOp::SyncNames);
        self.recovery().stage = Stage::Mending(orders.len());
        for order in orders {
            self.order(order, Awaited::Recovery);
        }
    }

    fn replayed(&mut self, segment: u32, bytes: &[u8]) {
        let expected = self.recovery().position;
        let newest = self.recovery().names.keys().next_back() == Some(&segment);
        let flaw = match record::read(bytes, expected, true) {
            Ok(Found { record: Record::Segment { segment: named, .. }, .. }) if named == segment => None,
            // The disk may show here what it had there before, for instance a
            // sound record of an older segment.
            Ok(_) => Some(Flaw::Position),
            Err(flaw) => Some(flaw),
        };
        if let Some(flaw) = flaw {
            let unfinished = |start| flaw != Flaw::Unknown && witness(bytes, 0, start).is_none();
            return match expected.filter(|&start| newest && unfinished(start)) {
                Some(start) => self.reopen(segment, start),
                None => self.halt(Halt::Damaged { segment, offset: 0, flaw }),
            };
        }

        let verify = !self.config.broken(Sabotage::UncheckedChecksum);
        let (mut start, mut durable, mut first, mut records) = (0, 0, 0, 0);
        let end = walk(bytes, expected, verify, |offset, found| {
            match found.record {
                Record::Segment { first: needed, .. } => (start, first) = (found.position, needed),
                Record::Trim { first: needed } => first = needed,
                _ => {}
            }
            durable = durable.max(found.durable);
            records += 1;
            let place = Place { segment, offset: offset as u32, size: found.size as u32 };
            self.apply(&found.record, place);
        });
        if let Some(flaw) = end.flaw {
            // Only the very end of the log may be unfinished.
            let unfinished = newest && flaw != Flaw::Unknown && witness(bytes, end.offset, start).is_none();
            let refused = self.config.broken(Sabotage::RefusedTail);
            if (!unfinished || refused) && !self.config.broken(Sabotage::TruncatedDamage) {
                return self.halt(Halt::Damaged { segment, offset: end.offset as u32, flaw });
            }
        }
        self.journal.report.segments += 1;
        self.journal.report.records += records;
        let recovery = self.recovery();
        recovery.durable = recovery.durable.max(durable);
        recovery.first = recovery.first.max(first);
        if !newest {
            recovery.position = Some(start + bytes.len() as u64);
            self.journal.closed.insert(segment, bytes.len() as u32);
            self.journal.closed_bytes += bytes.len() as u64;
            return self.read_segment(segment + 1);
        }
        (self.journal.segment, self.journal.start) = (segment, start);
        self.journal.offset = end.offset as u32;
        if self.nothing_missing() {
            self.mend_tail(bytes, end);
        }
    }

    /// Removals are written down before they are done.
    fn nothing_missing(&mut self) -> bool {
        let needed = self.recovery().first;
        let missing = self.recovery().names.keys().next().is_some_and(|&oldest| oldest > needed);
        self.journal.first = needed;
        if missing {
            self.halt(Halt::Missing { segment: needed });
        }
        !missing
    }

    /// The newest segment was being created: does it again.
    fn reopen(&mut self, segment: u32, start: u64) {
        let creation = DiskOp::Truncate { segment, length: 0 };
        self.journal.report.unopened = true;
        if segment == 1 {
            return self.create(creation);
        }
        (self.journal.segment, self.journal.start) = (segment, start);
        if self.nothing_missing() {
            self.open_segment(vec![creation]);
        }
    }

    /// Cuts the unfinished end, then writes again what nothing proves durable.
    /// Syncing it would not be enough: after a failed fsync, some systems
    /// consider the pages clean and never write them.
    fn mend_tail(&mut self, bytes: &[u8], end: End) {
        let segment = self.journal.segment;
        let mut orders = Vec::new();
        if let Some(flaw) = end.flaw {
            let offset = end.offset as u32;
            let cut = Cut { segment, offset, bytes: bytes.len() as u32 - offset, flaw };
            self.journal.report.cut = Some(cut);
            if self.config.broken(Sabotage::UncutTail) {
                self.journal.offset = bytes.len() as u32;
            } else {
                orders.push(DiskOp::Truncate { segment, length: offset });
            }
        }
        let proven = self.recovery().durable.saturating_sub(self.journal.start) as usize;
        if !self.config.broken(Sabotage::TrustedCache) {
            if proven < end.offset {
                self.journal.report.rewritten = (end.offset - proven) as u32;
                let bytes = bytes[proven..end.offset].to_vec();
                orders.push(DiskOp::Write { segment, offset: proven as u32, bytes });
            }
            orders.push(DiskOp::Sync { segment });
        }
        self.mend(orders);
    }

    /// The log is whole again. A first record vouches for all that precedes it.
    fn mended(&mut self) {
        self.journal.durable = self.journal.position();
        self.append(&Record::Start, Then::Open);
    }

    pub(crate) fn open(&mut self) {
        self.running = Running::Ready;
        self.out.push(Output::Ready);
        for lane in 0..self.lanes.len() {
            self.attend(lane);
        }
    }

    fn apply(&mut self, record: &Record, place: Place) {
        match *record {
            Record::Segment { store, next, .. } => {
                self.store = store;
                if !self.config.broken(Sabotage::ForgottenCounter) {
                    self.next = self.next.max(next);
                }
            }
            Record::Start | Record::Trim { .. } => {}
            Record::Event { number, turn, date, refusals, dead, destination, key, body } => {
                self.next = self.next.max(number.max(turn).saturating_add(1));
                let event = Event {
                    lane: self.lane(destination),
                    turn,
                    date,
                    refusals,
                    step: if dead { Step::Dead } else { Step::Queued },
                    place,
                    key: key_name(destination, key),
                    digest: body_digest(body),
                    body: (!dead && self.room_for(body)).then(|| body.into()),
                    clients: Vec::new(),
                };
                self.restore(number, event);
            }
            Record::Settled { number, date, destination, key, digest } => {
                let event = Event {
                    lane: self.lane(destination),
                    turn: 0,
                    date,
                    refusals: 0,
                    step: Step::Delivered,
                    place,
                    key,
                    digest,
                    body: None,
                    clients: Vec::new(),
                };
                self.restore(number, event);
            }
            Record::Refused { number, refusals } => {
                if let Some(event) = self.events.get_mut(&number) {
                    event.refusals = refusals;
                }
            }
            Record::Delivered { number } => self.change(number, |event| event.step = Step::Delivered),
            Record::Dead { number } => self.change(number, |event| event.step = Step::Dead),
            Record::Replayed { number, turn, date } => {
                self.next = self.next.max(turn.saturating_add(1));
                self.change(number, |event| {
                    (event.step, event.turn, event.date, event.refusals) = (Step::Queued, turn, date, 0);
                });
            }
        }
    }

    /// Rank of a destination, which the configuration may have forgotten.
    fn lane(&mut self, name: &str) -> usize {
        self.lanes.iter().position(|lane| lane.name == name).unwrap_or_else(|| {
            self.lanes.push(Lane::new(name, false));
            self.lanes.len() - 1
        })
    }

    fn change(&mut self, number: u64, change: impl FnOnce(&mut Event)) {
        // The event may have been forgotten since, and its segment removed.
        if let Some(mut event) = self.forget(number) {
            change(&mut event);
            self.restore(number, event);
        }
    }

    fn restore(&mut self, number: u64, mut event: Event) {
        if event.step != Step::Queued {
            event.body = None;
        }
        let (lane, turn, queued, key) = (event.lane, event.turn, event.step == Step::Queued, event.key);
        self.remember(number, event);
        if queued {
            self.lanes[lane].queue.insert(turn, number);
        }
        if self.config.broken(Sabotage::ForgottenKeys) {
            self.keys.remove(&key);
        }
    }
}
