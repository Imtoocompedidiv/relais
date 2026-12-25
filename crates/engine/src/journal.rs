//! Group commit. Records that arrive while a group is on its way to the disk
//! wait and leave together in the next one, so one fsync serves them all.

use std::collections::BTreeMap;

use crate::config::Sabotage;
use crate::engine::{Awaited, Engine, Place};
use crate::io::{Client, DiskOp};
use crate::record::{self, Record};
use crate::recovery::Report;

#[derive(Default)]
pub(crate) struct Journal {
    /// The segment that receives records, its position in the log and its length.
    pub segment: u32,
    pub start: u64,
    pub offset: u32,
    /// Everything before this position has been synced.
    pub durable: u64,
    pub entries: Vec<Entry>,
    pub flight: Option<Flight>,
    /// Since when some records have been written without being synced.
    pub exposed: Option<u64>,
    /// Lengths of the segments that came before, and their sum.
    pub closed: BTreeMap<u32, u32>,
    pub closed_bytes: u64,
    /// Oldest segment still needed, as far as the disk knows.
    pub first: u32,
    pub report: Report,
}

/// Size of the record that opens a segment.
pub(crate) const OPENING: u32 = record::HEAD as u32 + 24;

pub(crate) struct Entry {
    pub content: Vec<u8>,
    /// The event that this record holds from now on, if any.
    pub holds: Option<u64>,
    pub then: Then,
}

/// What a record allows once it is durable.
#[derive(Clone, Copy)]
pub(crate) enum Then {
    /// Nobody waits. Such a record is written at once and synced with others.
    Nothing,
    Open,
    Accept(u64),
    Bury(u64),
    Revive(u64, Client),
    Remove(u32),
}

pub(crate) struct Flight {
    then: Vec<Then>,
    synced: bool,
    end: u64,
}

impl Journal {
    pub fn position(&self) -> u64 {
        self.start + self.offset as u64
    }

    pub fn log_bytes(&self) -> u64 {
        self.closed_bytes + self.offset as u64
    }

    /// True while the last order of the group under way is an fsync.
    pub fn awaits_sync(&self) -> bool {
        self.flight.as_ref().is_some_and(|flight| flight.synced)
    }
}

impl Engine {
    pub(crate) fn append(&mut self, record: &Record, then: Then) {
        self.journal.entries.push(Entry { content: record.content(), holds: None, then });
    }

    pub(crate) fn append_event(&mut self, number: u64, content: Vec<u8>, then: Then) {
        self.journal.entries.push(Entry { content, holds: Some(number), then });
    }

    /// Sends the waiting records to the disk, unless a group is already there.
    pub(crate) fn flush(&mut self) {
        if self.journal.flight.is_some() {
            return;
        }
        if self.journal.entries.is_empty() {
            if self.next_lazy_sync().is_some_and(|due| due <= self.now.elapsed) {
                let segment = self.journal.segment;
                self.order(DiskOp::Sync { segment }, Awaited::Flight { lands: true });
                self.take_off(Vec::new(), true);
            }
            return;
        }

        let mut orders = Vec::new();
        let mut then = Vec::new();
        let mut durable = self.journal.durable;
        let mut from = self.journal.offset;
        let mut bytes = Vec::new();
        let mut rotated = false;
        for entry in std::mem::take(&mut self.journal.entries) {
            let size = record::size(&entry.content) as u32;
            if self.journal.offset >= self.config.segment_bytes {
                orders.extend(self.write(from, bytes));
                self.close_segment(&mut orders);
                // Orders end one by one and none starts after a failure. If the
                // next segment ever exists, this one was synced.
                durable = self.journal.start;
                bytes = self.opening(durable);
                (from, rotated) = (0, true);
                self.journal.offset = OPENING;
            }
            if let Some(event) = entry.holds.and_then(|number| self.events.get_mut(&number)) {
                event.place = Place { segment: self.journal.segment, offset: self.journal.offset, size };
            }
            record::write(&mut bytes, &entry.content, self.journal.position(), durable);
            self.journal.offset += size;
            if !matches!(entry.then, Then::Nothing) {
                then.push(entry.then);
            }
        }
        orders.extend(self.write(from, bytes));

        let mut landing = orders.len() - 1;
        let urgent = rotated || !then.is_empty();
        if urgent && !self.config.broken(Sabotage::MissingSync) {
            orders.push(DiskOp::Sync { segment: self.journal.segment });
            if !self.config.broken(Sabotage::AckBeforeSync) {
                landing = orders.len() - 1;
            }
        }
        for (rank, order) in orders.into_iter().enumerate() {
            self.order(order, Awaited::Flight { lands: rank == landing });
        }
        self.take_off(then, urgent);
    }

    fn write(&self, offset: u32, bytes: Vec<u8>) -> Option<DiskOp> {
        (!bytes.is_empty()).then_some(DiskOp::Write { segment: self.journal.segment, offset, bytes })
    }

    /// Closes the current segment and creates the next one.
    fn close_segment(&mut self, orders: &mut Vec<DiskOp>) {
        let journal = &mut self.journal;
        if !self.config.broken(Sabotage::MissingSyncAtRotation) {
            orders.push(DiskOp::Sync { segment: journal.segment });
        }
        journal.closed.insert(journal.segment, journal.offset);
        journal.closed_bytes += journal.offset as u64;
        journal.start += journal.offset as u64;
        journal.offset = 0;
        journal.segment += 1;
        orders.push(DiskOp::Create { segment: journal.segment });
        // At once, and before any other creation: a crash that kept the third
        // segment and not the second would look like a loss.
        if !self.config.broken(Sabotage::MissingNamesSync) {
            orders.push(DiskOp::SyncNames);
        }
    }

    /// First record of the current segment.
    pub(crate) fn opening(&self, durable: u64) -> Vec<u8> {
        let Journal { segment, start, first, .. } = self.journal;
        let mut bytes = Vec::new();
        let record = Record::Segment { store: self.store, segment, first, next: self.next };
        record::write(&mut bytes, &record.content(), start, durable);
        bytes
    }

    fn take_off(&mut self, then: Vec<Then>, synced: bool) {
        let end = self.journal.position();
        self.journal.flight = Some(Flight { then, synced, end });
    }

    /// The last order of a group has ended well.
    pub(crate) fn land(&mut self) {
        let Some(flight) = self.journal.flight.take() else { return };
        if flight.synced {
            self.journal.durable = flight.end;
            self.journal.exposed = None;
        } else {
            self.journal.exposed.get_or_insert(self.now.elapsed);
        }
        for then in flight.then {
            match then {
                Then::Nothing => {}
                Then::Open => self.open(),
                Then::Accept(number) => self.accepted(number),
                Then::Bury(number) => self.buried(number),
                Then::Revive(number, client) => self.revived(number, client),
                Then::Remove(segment) => self.remove_segment(segment),
            }
        }
    }

    pub(crate) fn next_lazy_sync(&self) -> Option<u64> {
        let since = self.journal.exposed.filter(|_| self.journal.flight.is_none())?;
        Some(since + self.config.lazy_sync)
    }
}
