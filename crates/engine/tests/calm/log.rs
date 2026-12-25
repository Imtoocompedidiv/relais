//! What recovery makes of files that somebody has touched.

use engine::record::{Flaw, event_size};
use engine::{Config, Halt, Outcome};

use crate::machine::{Machine, SEGMENT, config};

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
fn files_that_have_changed_places_are_noticed() {
    let mut machine = Machine::new(1, config());
    // Enough for the first file to go, and with it the position of the next.
    for rank in 0..100 {
        machine.submit("shop", rank);
        machine.answer(Outcome::Delivered);
    }
    let oldest = *machine.files.keys().next().unwrap();
    assert!(oldest > 1);
    let next = machine.files[&(oldest + 1)].clone();
    *machine.file(oldest) = next;
    machine.restart(config());
    assert_eq!(machine.halt, Some(Halt::Damaged { segment: oldest, offset: 0, flaw: Flaw::Position }));
}

#[test]
fn an_interrupted_removal_is_finished() {
    let limit = 6 * SEGMENT as usize;
    let config = || Config { log_bytes: limit as u64, ..config() };
    let mut machine = Machine::new(1, config());
    let first = loop {
        let first =
            machine.files.first_key_value().map(|(&segment, bytes)| (segment, bytes.clone())).unwrap();
        machine.submit("shop", machine.replies.len() as u64);
        machine.answer(Outcome::Delivered);
        if !machine.files.contains_key(&first.0) {
            break first;
        }
    };
    // The power went before the file did.
    machine.files.insert(first.0, first.1);
    machine.restart(config());
    assert!(!machine.files.contains_key(&first.0));
    // Its bytes no longer count.
    (1000..1100).for_each(|rank| machine.submit("shop", rank));
    assert!((limit - 2 * event_size("shop".len(), 4, 200)..=limit).contains(&machine.log()));
}

#[test]
fn an_unfinished_write_is_measured() {
    let mut machine = Machine::new(1, config());
    machine.submit("shop", 0);
    let whole = machine.log();
    machine.file(1).extend([0xff; 30]);
    machine.restart(config());
    let report = machine.engine.report();
    // The header of the file, the start of the first process, and the event.
    assert_eq!((report.segments, report.records), (1, 3));
    let cut = report.cut.as_ref().expect("30 bytes that mean nothing");
    assert_eq!((cut.segment, cut.offset as usize, cut.bytes), (1, whole, 30));
    // The event came after the last record that vouches for others.
    assert_eq!(report.rewritten as usize, event_size("shop".len(), 1, 200));
}

#[test]
fn a_body_that_is_not_the_right_one_is_never_sent() {
    let mut machine = Machine::new(1, config());
    let start = machine.log();
    (0..8).for_each(|rank| machine.submit("shop", rank));
    // The memory holds the first five. The seventh becomes a copy of the sixth.
    let size = event_size("shop".len(), 1, 200);
    let sixth = start + 5 * size..start + 6 * size;
    machine.file(1).copy_within(sixth.clone(), sixth.end);
    (0..6).for_each(|_| machine.answer(Outcome::Delivered));
    assert!(machine.calls.is_empty());
    let offset = sixth.end as u32;
    assert_eq!(machine.halt, Some(Halt::Damaged { segment: 1, offset, flaw: Flaw::Position }));
}
