//! What the simulated disk keeps, order by order.

use engine::{DiskOp, Reading};
use simulator::{Disk, Fate};

const NOTHING: Fate = Fate { done: 0, kept: 0, names: 0, stale: false };
const EVERYTHING: Fate = Fate { done: 0, kept: u64::MAX, names: u8::MAX, stale: false };

fn disk(orders: &[DiskOp]) -> Disk {
    let mut disk = Disk::new(4);
    obey(&mut disk, orders);
    disk
}

fn obey(disk: &mut Disk, orders: &[DiskOp]) {
    disk.queue.extend(orders.iter().cloned());
    for _ in orders {
        disk.work().unwrap().1.unwrap();
    }
}

fn write(offset: u32, bytes: &str) -> DiskOp {
    DiskOp::Write { segment: 1, offset, bytes: bytes.into() }
}

fn content(disk: &mut Disk) -> Option<String> {
    disk.queue.push_back(DiskOp::List);
    let (_, Ok(Reading::Segments(segments))) = disk.work().unwrap() else { panic!("no list") };
    let &(segment, length) = segments.first()?;
    disk.queue.push_back(DiskOp::Read { segment, offset: 0, length });
    let (_, Ok(Reading::Bytes(bytes))) = disk.work().unwrap() else { panic!("no bytes") };
    Some(String::from_utf8(bytes).unwrap().replace('\0', "_"))
}

const CREATE: DiskOp = DiskOp::Create { segment: 1 };
const SYNC: DiskOp = DiskOp::Sync { segment: 1 };

#[test]
fn a_cut_only_leaves_what_was_synced() {
    let mut disk = disk(&[CREATE, DiskOp::SyncNames, write(0, "abcdef"), SYNC, write(6, "ghij")]);
    assert_eq!(content(&mut disk).unwrap(), "abcdefghij");
    disk.cut(NOTHING);
    assert_eq!(content(&mut disk).unwrap(), "abcdef");
}

#[test]
fn a_file_whose_name_was_not_synced_disappears() {
    let orders = [CREATE, write(0, "abcd"), SYNC];
    let mut unnamed = disk(&orders);
    unnamed.cut(NOTHING);
    assert_eq!(content(&mut unnamed), None);
    let mut lucky = disk(&orders);
    lucky.cut(EVERYTHING);
    assert_eq!(content(&mut lucky).unwrap(), "abcd");
}

#[test]
fn sectors_survive_one_by_one() {
    let orders = [CREATE, DiskOp::SyncNames, write(0, "abcdefghijkl")];
    let after = |kept| {
        let mut disk = disk(&orders);
        assert_eq!(disk.exposed(), 4, "three sectors and a length");
        disk.cut(Fate { kept, ..NOTHING });
        content(&mut disk).unwrap()
    };
    assert_eq!(after(0b0000), "");
    assert_eq!(after(0b0001), "abcd");
    assert_eq!(after(0b0100), "________ijkl");
    assert_eq!(after(0b0101), "abcd____ijkl");
    assert_eq!(after(0b1010), "____efgh____");
}

#[test]
fn a_killed_process_loses_nothing_that_was_written() {
    let mut disk = disk(&[CREATE, write(0, "abcd")]);
    disk.queue.push_back(write(4, "efgh"));
    disk.abandon(0);
    assert_eq!(content(&mut disk).unwrap(), "abcd");
}

#[test]
fn after_a_failed_sync_the_next_one_lies() {
    let mut disk = disk(&[CREATE, DiskOp::SyncNames, write(0, "abcd"), SYNC, write(0, "ABCD")]);
    disk.queue.push_back(SYNC);
    disk.fail(0);
    obey(&mut disk, &[SYNC]);
    assert_eq!(content(&mut disk).unwrap(), "ABCD");
    disk.cut(EVERYTHING);
    assert_eq!(content(&mut disk).unwrap(), "abcd");
}

#[test]
fn a_failed_write_does_part_of_its_work() {
    let mut disk = disk(&[CREATE, write(0, "abcd")]);
    disk.queue.extend([write(0, "WXYZ"), SYNC]);
    disk.fail(2);
    assert!(disk.queue.is_empty(), "nothing starts after a failure");
    assert_eq!(content(&mut disk).unwrap(), "WXcd");
}
