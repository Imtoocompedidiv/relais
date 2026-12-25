//! Cleaning. The log only grows at its end, so space is recovered at its
//! beginning: what is still useful in the oldest segment is written again at the
//! end, then the segment is removed. The order matters. The copies and the
//! `Trim` record that follows them must be durable before the file goes.

use crate::config::Sabotage;
use crate::engine::{Awaited, Engine, Event, Place, Step};
use crate::io::{DiskOp, Halt};
use crate::journal::Then;
use crate::record::Record;
use crate::recovery::walk;

impl Engine {
    /// Cleans one segment when more than half of the log is useless. The two
    /// segments of margin keep a small log quiet.
    pub(crate) fn consider_cleaning(&mut self) {
        let log = self.journal.log_bytes();
        if self.cleaning || log <= 2 * self.live + 2 * self.config.segment_bytes as u64 {
            return;
        }
        let Some((&segment, &length)) = self.journal.closed.first_key_value() else { return };
        self.cleaning = true;
        self.order(DiskOp::Read { segment, offset: 0, length }, Awaited::Cleaning { segment });
    }

    pub(crate) fn clean(&mut self, segment: u32, bytes: &[u8]) {
        let mut useful = Vec::new();
        let end = walk(bytes, None, true, |offset, found| {
            let (Record::Event { number, .. } | Record::Settled { number, .. }) = found.record else {
                return;
            };
            let place = Place { segment, offset: offset as u32, size: found.size as u32 };
            match self.events.get(&number).filter(|event| event.place == place) {
                // An older version of an event that has been written again since.
                None => {}
                Some(event) => useful.push((number, copy(&found.record, event))),
            }
        });
        if let Some(flaw) = end.flaw {
            return self.halt(Halt::Damaged { segment, offset: end.offset as u32, flaw });
        }
        for (number, content) in useful {
            let event = &self.events[&number];
            let past = event.step == Step::Delivered
                && self.now.date.saturating_sub(event.date) >= self.config.retention;
            let dropped = self.config.broken(Sabotage::ForgottenDead) && event.step == Step::Dead;
            if past || dropped {
                self.forget(number);
            } else {
                self.append_event(number, content, Then::Nothing);
            }
        }
        self.append(&Record::Trim { first: segment + 1 }, Then::Remove(segment));
        if self.config.broken(Sabotage::EarlyRemoval) {
            self.remove_segment(segment);
        }
    }

    pub(crate) fn remove_segment(&mut self, segment: u32) {
        self.journal.first = segment + 1;
        // A sabotaged engine comes here twice.
        let Some(length) = self.journal.closed.remove(&segment) else { return };
        self.journal.closed_bytes -= length as u64;
        self.order(DiskOp::Remove { segment }, Awaited::Removal { last: false });
        self.order(DiskOp::SyncNames, Awaited::Removal { last: true });
    }
}

/// The record that replaces `old`, given what has happened since. Changes still
/// on their way to the disk count: their records will come before this one.
fn copy(old: &Record, event: &Event) -> Vec<u8> {
    match *old {
        Record::Event { number, destination, key, body, .. } if event.step != Step::Delivered => {
            Record::Event {
                number,
                turn: event.turn,
                date: event.date,
                refusals: event.refusals,
                dead: matches!(event.step, Step::Dying | Step::Dead),
                destination,
                key,
                body,
            }
            .content()
        }
        Record::Event { number, destination, .. } | Record::Settled { number, destination, .. } => {
            let Event { date, key, digest, .. } = *event;
            Record::Settled { number, date, destination, key, digest }.content()
        }
        _ => unreachable!("only these two hold an event"),
    }
}
