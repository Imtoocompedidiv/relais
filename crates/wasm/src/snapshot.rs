//! The state of a world as JSON: what the program believes, what the cache
//! holds, what is on the platter, what everyone else has seen.

use std::collections::BTreeMap;

use engine::record::Record;
use engine::{Stage, walk, witness};
use simulator::{Fact, Kind, Mood, Naming, World, letter};

/// Comma-separated values between two brackets.
fn list(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(","))
}

fn quoted(text: impl std::fmt::Display) -> String {
    format!("\"{text}\"")
}

fn or_null(value: Option<impl std::fmt::Display>) -> String {
    value.map_or("null".into(), |value| value.to_string())
}

pub fn snapshot(world: &World) -> String {
    let letters = letters(world);
    let report = world.engine.report();
    let cut =
        report.cut.as_ref().map(|cut| format!("{{\"segment\":{},\"bytes\":{}}}", cut.segment, cut.bytes));
    let violation = world.violation.map(|violation| {
        let event = violation.event.map(|event| quoted(letter(event)));
        let (promise, reason) = (quoted(format!("{:?}", violation.promise)), quoted(violation.reason));
        format!("{{\"promise\":{promise},\"reason\":{reason},\"event\":{}}}", or_null(event))
    });
    let halt = world.halt.as_ref().map(|halt| {
        let text = format!("{halt:?}");
        quoted(text.split([' ', '(']).next().unwrap_or_default())
    });
    format!(
        "{{\"on\":{},\"dark\":{},\"ready\":{},\"over\":{},\"sector\":{},\"halt\":{},\"violation\":{},\
         \"report\":{{\"records\":{},\"cut\":{},\"unopened\":{}}},\
         \"events\":{},\"lanes\":{},\"wire\":{},\"queue\":{},\"files\":{},\"stakes\":{},\"facts\":{}}}",
        world.on,
        world.dark,
        world.ready(),
        world.over,
        world.setup.sector,
        or_null(halt),
        or_null(violation),
        report.records,
        or_null(cut),
        report.unopened,
        events(world),
        lanes(world),
        wire(world),
        queue(world),
        files(world, &letters),
        stakes(world),
        list(world.facts.iter().flatten().map(fact)),
    )
}

/// Letters of the events by the number that the log gives them. After a loss the
/// program may give the same number to two events: the bodies tell them apart.
fn letters(world: &World) -> BTreeMap<u64, char> {
    let mut letters = BTreeMap::new();
    for file in world.disk.files.values() {
        for bytes in [&file.platter, &file.cache] {
            walk(bytes, None, true, |_, found| {
                if let Record::Event { number, body, .. } = found.record
                    && let Some(event) = world.setup.events.iter().position(|planned| &*planned.body == body)
                {
                    letters.insert(number, letter(event as u8));
                }
            });
        }
    }
    letters
}

fn events(world: &World) -> String {
    list(world.setup.events.iter().enumerate().map(|(rank, planned)| {
        let facts = &world.promises.facts[rank];
        let number = facts.id.as_ref().and_then(|id| world.engine.number(id));
        let status = number.filter(|_| world.ready()).and_then(|number| world.engine.status(number));
        let stage = status.map(|status| {
            quoted(match status.stage {
                Stage::Queued => "queued",
                Stage::Delivered => "delivered",
                Stage::Dead => "dead",
            })
        });
        format!(
            "{{\"letter\":\"{}\",\"producer\":{},\"destination\":{},\"sent\":{},\"accepted\":{},\"held\":{},\
             \"taken\":{},\"stage\":{},\"number\":{}}}",
            letter(rank as u8),
            planned.producer,
            planned.destination,
            facts.sent.is_some(),
            facts.acknowledged.is_some(),
            world.received[rank],
            facts.times,
            or_null(stage),
            or_null(number),
        )
    }))
}

fn lanes(world: &World) -> String {
    list(world.moods.iter().map(|mood| {
        let mood = match mood {
            Mood::Well => "well",
            Mood::Refusing => "refusing",
            Mood::Overloaded => "overloaded",
            Mood::Unreachable => "unreachable",
        };
        format!("{{\"mood\":\"{mood}\"}}")
    }))
}

fn wire(world: &World) -> String {
    list(world.wire.iter().map(|message| {
        let kind = match message.label.kind {
            Kind::Request => "request",
            Kind::Receipt => "receipt",
            Kind::Call => "call",
            Kind::Answer => "answer",
        };
        format!("{{\"kind\":\"{kind}\",\"event\":\"{}\"}}", letter(message.label.event))
    }))
}

fn queue(world: &World) -> String {
    use engine::DiskOp::*;
    list(world.disk.queue.iter().map(|order| {
        let (name, size) = match order {
            List => ("list", 0),
            Read { length, .. } => ("read", *length as usize),
            Create { .. } => ("create", 0),
            Write { bytes, .. } => ("write", bytes.len()),
            Truncate { length, .. } => ("truncate", *length as usize),
            Sync { .. } => ("sync", 0),
            SyncNames => ("sync-names", 0),
            Remove { .. } => ("remove", 0),
        };
        format!("{{\"order\":\"{name}\",\"size\":{size}}}")
    }))
}

fn files(world: &World, letters: &BTreeMap<u64, char>) -> String {
    list(world.disk.files.iter().map(|(segment, file)| {
        format!(
            "{{\"segment\":{segment},\"visible\":{},\"named\":{},\"dirty\":{},\"cache\":{},\"platter\":{}}}",
            file.visible,
            file.named,
            list(file.dirty.iter().map(usize::to_string)),
            content(&file.cache, letters),
            content(&file.platter, letters),
        )
    }))
}

/// Bytes, the records recognised among them, and the first thing that is not one.
fn content(bytes: &[u8], letters: &BTreeMap<u64, char>) -> String {
    let mut records = Vec::new();
    let mut start = 0;
    let end = walk(bytes, None, true, |offset, found| {
        start = found.position.wrapping_sub(offset as u64);
        records.push(record(offset, found.size, found.durable, &found.record, letters));
    });
    let flaw = end.flaw.map(|_| {
        let witness = witness(bytes, end.offset, start);
        format!("{{\"offset\":{},\"witness\":{}}}", end.offset, or_null(witness))
    });
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{{\"start\":{start},\"hex\":\"{hex}\",\"records\":{},\"flaw\":{}}}",
        list(records),
        or_null(flaw)
    )
}

fn record(
    offset: usize,
    size: usize,
    durable: u64,
    record: &Record,
    letters: &BTreeMap<u64, char>,
) -> String {
    let (kind, number) = match *record {
        Record::Segment { .. } => ("segment", None),
        Record::Start => ("start", None),
        Record::Event { number, .. } => ("event", Some(number)),
        Record::Refused { number, .. } => ("refused", Some(number)),
        Record::Delivered { number } => ("delivered", Some(number)),
        Record::Dead { number } => ("dead", Some(number)),
        Record::Replayed { number, .. } => ("replayed", Some(number)),
        Record::Settled { number, .. } => ("settled", Some(number)),
        Record::Trim { .. } => ("trim", None),
    };
    let event = number.and_then(|number| letters.get(&number)).map(quoted);
    format!(
        "{{\"offset\":{offset},\"size\":{size},\"durable\":{durable},\"kind\":\"{kind}\",\"event\":{}}}",
        or_null(event)
    )
}

/// What the last power cut had to decide, in the order of the bits of its fate:
/// sectors, then lengths of files, and apart from them names of files.
fn stakes(world: &World) -> String {
    let stakes = &world.disk.stakes;
    let sectors = stakes
        .sectors
        .iter()
        .map(|(segment, sector, end)| format!("{{\"segment\":{segment},\"sector\":{sector},\"end\":{end}}}"));
    let names = stakes.names.iter().map(|naming| match naming {
        Naming::Create(segment) => format!("{{\"segment\":{segment},\"created\":true}}"),
        Naming::Remove(segment) => format!("{{\"segment\":{segment},\"created\":false}}"),
    });
    format!("{{\"sectors\":{},\"lengths\":{:?},\"names\":{}}}", list(sectors), stakes.lengths, list(names))
}

fn fact(fact: &Fact) -> String {
    let of = |name: &str, event: u8| format!("{{\"fact\":\"{name}\",\"event\":\"{}\"}}", letter(event));
    let again = |name: &str, event: u8, again: bool| {
        format!("{{\"fact\":\"{name}\",\"event\":\"{}\",\"again\":{again}}}", letter(event))
    };
    match *fact {
        Fact::Sent { event, again: repeated } => again("sent", event, repeated),
        Fact::Closed { event } => of("closed", event),
        Fact::Lost(label) => of("lost", label.event),
        Fact::Submitted { event, known } => again("submitted", event, known),
        Fact::Disk { order, segment, size, failed } => format!(
            "{{\"fact\":\"disk\",\"order\":\"{order}\",\"segment\":{segment},\"size\":{size},\"failed\":{failed}}}"
        ),
        Fact::Replied { event, again: repeated } => again("replied", event, repeated),
        Fact::Holds { event } => of("holds", event),
        Fact::Called { event, nth } => again("called", event, nth > 1),
        Fact::Taken { event, again: repeated } => again("taken", event, repeated),
        Fact::TurnedDown { event } => of("turned-down", event),
        Fact::Unreachable { event } => of("unreachable", event),
        Fact::Overloaded { event } => of("overloaded", event),
        Fact::Heard { event, outcome } => {
            again("heard", event, matches!(outcome, engine::Outcome::Delivered))
        }
        Fact::TooLate { event } => of("too-late", event),
        Fact::GaveUp { event } => of("gave-up", event),
        Fact::Buried { event } => of("buried", event),
        Fact::Ready => "{\"fact\":\"ready\"}".into(),
        Fact::Halted => "{\"fact\":\"halted\"}".into(),
    }
}
