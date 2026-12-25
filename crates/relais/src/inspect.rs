//! Prints a log for people, without changing anything.

use std::path::Path;

use engine::record::Record;
use engine::{walk, witness};

use crate::disk::segment;

pub fn inspect(directory: &Path) -> Result<(), String> {
    let fail = |error: std::io::Error| format!("{}: {error}", directory.display());
    let mut segments = Vec::new();
    for entry in std::fs::read_dir(directory).map_err(fail)? {
        let entry = entry.map_err(fail)?;
        if let Some(segment) = entry.file_name().to_str().and_then(segment) {
            segments.push((segment, entry.path()));
        }
    }
    segments.sort();
    let newest = segments.last().map(|(segment, _)| *segment);
    for (segment, path) in segments {
        let bytes = std::fs::read(path).map_err(fail)?;
        println!("segment {segment}, {} bytes", bytes.len());
        let mut start = 0;
        let end = walk(&bytes, None, true, |offset, found| {
            start = found.position - offset as u64;
            println!("{:>10}  durable to {:<10} {}", found.position, found.durable, describe(&found.record));
        });
        if let Some(flaw) = end.flaw {
            let left = bytes.len() - end.offset;
            let verdict = match witness(&bytes, end.offset, start) {
                _ if Some(segment) != newest => "damage: a later segment exists".into(),
                None => "an unfinished write, which recovery will cut".into(),
                Some(at) => format!("damage: the record at {} says this had been synced", start + at as u64),
            };
            println!("{:>10}  {left} unreadable bytes ({flaw:?}), {verdict}", start + end.offset as u64);
        }
    }
    Ok(())
}

fn describe(record: &Record) -> String {
    match record {
        Record::Segment { store, first, next, .. } => {
            format!("segment of log {store:016x}, first needed {first}, next number {next}")
        }
        Record::Start => "start of the service".into(),
        Record::Event { number, refusals, dead, destination, key, body, .. } => {
            let key = String::from_utf8_lossy(key);
            let state = if *dead { ", dead" } else { "" };
            format!(
                "event {number} for {destination}, key {key:?}, {} bytes, refused {refusals} times{state}",
                body.len()
            )
        }
        Record::Refused { number, refusals } => format!("event {number} refused, {refusals} times so far"),
        Record::Delivered { number } => format!("event {number} delivered"),
        Record::Dead { number } => format!("event {number} dead"),
        Record::Replayed { number, .. } => format!("event {number} replayed"),
        Record::Settled { number, destination, .. } => {
            format!("event {number} for {destination}, delivered long ago")
        }
        Record::Trim { first } => format!("segments before {first} no longer needed"),
    }
}
