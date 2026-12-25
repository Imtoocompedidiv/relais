//! The bytes of the log. `docs/format.md` describes them field by field.
//!
//! Every record says where it is and how far the log was known to be durable
//! when it was written. The first makes it recognisable without reading what
//! precedes it. The second lets recovery tell an interrupted write, which is
//! normal, from damage to data that had been synced, which is not.

use crate::crc::crc32c;

/// Bytes of a record before its payload: length, checksum, position, durable, kind.
pub const HEAD: usize = 25;

/// Bytes of the two fields that `length` does not count.
const PREFIX: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Record<'a> {
    /// First record of every segment.
    Segment {
        store: u64,
        segment: u32,
        /// Oldest segment still needed when this one was opened.
        first: u32,
        /// Next number to give, which old segments no longer prove once removed.
        next: u64,
    },
    /// The service has started. Its own `durable` field vouches for the past.
    Start,
    /// An accepted event, or its copy when an old segment is cleaned.
    Event {
        number: u64,
        /// Rank in the queue of its destination.
        turn: u64,
        date: u64,
        refusals: u16,
        dead: bool,
        destination: &'a str,
        key: &'a [u8],
        body: &'a [u8],
    },
    Refused {
        number: u64,
        refusals: u16,
    },
    Delivered {
        number: u64,
    },
    Dead {
        number: u64,
    },
    /// A dead letter goes back to the end of the queue and starts afresh.
    Replayed {
        number: u64,
        turn: u64,
        date: u64,
    },
    /// What is kept of a delivered event when its segment is cleaned: enough to
    /// recognise its idempotency key.
    Settled {
        number: u64,
        date: u64,
        destination: &'a str,
        key: [u8; 16],
        digest: [u8; 16],
    },
    /// Segments before `first` are no longer needed.
    Trim {
        first: u32,
    },
}

/// Why the bytes at some offset are not a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flaw {
    /// Too few bytes, or a length no record can have.
    Length,
    Checksum,
    /// A sound record that belongs elsewhere.
    Position,
    /// Sound bytes that this version cannot read.
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub struct Found<'a> {
    pub position: u64,
    pub durable: u64,
    pub size: usize,
    pub record: Record<'a>,
}

/// Bytes taken by an event, knowing its variable parts.
pub fn event_size(destination: usize, key: usize, body: usize) -> usize {
    HEAD + 29 + destination + key + body
}

/// Bytes taken by what is kept of a delivered event.
pub fn settled_size(destination: usize) -> usize {
    HEAD + 49 + destination
}

impl Record<'_> {
    /// Kind and payload, the part of a record that does not depend on its place.
    pub fn content(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let short = |out: &mut Vec<u8>, bytes: &[u8]| {
            out.push(u8::try_from(bytes.len()).expect("names and keys fit in 255 bytes"));
            out.extend_from_slice(bytes);
        };
        match *self {
            Record::Segment { store, segment, first, next } => {
                out.push(1);
                out.extend(store.to_le_bytes());
                out.extend(segment.to_le_bytes());
                out.extend(first.to_le_bytes());
                out.extend(next.to_le_bytes());
            }
            Record::Start => out.push(2),
            Record::Event { number, turn, date, refusals, dead, destination, key, body } => {
                out.reserve(event_size(destination.len(), key.len(), body.len()));
                out.push(3);
                out.extend(number.to_le_bytes());
                out.extend(turn.to_le_bytes());
                out.extend(date.to_le_bytes());
                out.extend(refusals.to_le_bytes());
                out.push(dead as u8);
                short(&mut out, destination.as_bytes());
                short(&mut out, key);
                out.extend_from_slice(body);
            }
            Record::Refused { number, refusals } => {
                out.push(4);
                out.extend(number.to_le_bytes());
                out.extend(refusals.to_le_bytes());
            }
            Record::Delivered { number } => {
                out.push(5);
                out.extend(number.to_le_bytes());
            }
            Record::Dead { number } => {
                out.push(6);
                out.extend(number.to_le_bytes());
            }
            Record::Replayed { number, turn, date } => {
                out.push(7);
                out.extend(number.to_le_bytes());
                out.extend(turn.to_le_bytes());
                out.extend(date.to_le_bytes());
            }
            Record::Settled { number, date, destination, key, digest } => {
                out.push(8);
                out.extend(number.to_le_bytes());
                out.extend(date.to_le_bytes());
                out.extend(key);
                out.extend(digest);
                short(&mut out, destination.as_bytes());
            }
            Record::Trim { first } => {
                out.push(9);
                out.extend(first.to_le_bytes());
            }
        }
        out
    }
}

/// Appends the record that carries `content` at `position`.
pub fn write(out: &mut Vec<u8>, content: &[u8], position: u64, durable: u64) {
    let length = (HEAD - 1 - PREFIX + content.len()) as u32;
    let length = length.to_le_bytes();
    let (position, durable) = (position.to_le_bytes(), durable.to_le_bytes());
    let checksum = crc32c(&[&length, &position, &durable, content]);
    out.extend(length);
    out.extend(checksum.to_le_bytes());
    out.extend(position);
    out.extend(durable);
    out.extend_from_slice(content);
}

/// Bytes taken by a record that carries `content`.
pub fn size(content: &[u8]) -> usize {
    HEAD - 1 + content.len()
}

/// Reads the record at the start of `bytes`, which should be at `position` when
/// that is known. `verify` is false only in a sabotaged engine.
pub fn read(bytes: &[u8], position: Option<u64>, verify: bool) -> Result<Found<'_>, Flaw> {
    let mut fields = Fields(bytes);
    let length = fields.u32().ok_or(Flaw::Length)? as usize;
    let checksum = fields.u32().ok_or(Flaw::Length)?;
    if length < HEAD - PREFIX || fields.0.len() < length {
        return Err(Flaw::Length);
    }
    fields.0 = &fields.0[..length];
    let checked = fields.0;
    let (at, durable) = (fields.u64().ok_or(Flaw::Length)?, fields.u64().ok_or(Flaw::Length)?);
    // Compared first: it spares a checksum for nearly every offset tried when
    // recovery looks for a later record.
    if verify && position.is_some_and(|position| position != at) {
        return Err(Flaw::Position);
    }
    if verify && crc32c(&[&bytes[..4], checked]) != checksum {
        return Err(Flaw::Checksum);
    }
    let record = fields.record().ok_or(Flaw::Unknown)?;
    Ok(Found { position: at, durable, size: PREFIX + length, record })
}

struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        self.array().map(u8::from_le_bytes)
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    fn short(&mut self) -> Option<&'a [u8]> {
        let length = self.u8()? as usize;
        self.take(length)
    }

    fn text(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.short()?).ok()
    }

    fn record(mut self) -> Option<Record<'a>> {
        let record = match self.u8()? {
            1 => Record::Segment {
                store: self.u64()?,
                segment: self.u32()?,
                first: self.u32()?,
                next: self.u64()?,
            },
            2 => Record::Start,
            3 => Record::Event {
                number: self.u64()?,
                turn: self.u64()?,
                date: self.u64()?,
                refusals: self.u16()?,
                dead: self.u8()? != 0,
                destination: self.text()?,
                key: self.short()?,
                body: std::mem::take(&mut self.0),
            },
            4 => Record::Refused { number: self.u64()?, refusals: self.u16()? },
            5 => Record::Delivered { number: self.u64()? },
            6 => Record::Dead { number: self.u64()? },
            7 => Record::Replayed { number: self.u64()?, turn: self.u64()?, date: self.u64()? },
            8 => Record::Settled {
                number: self.u64()?,
                date: self.u64()?,
                key: self.array()?,
                digest: self.array()?,
                destination: self.text()?,
            },
            9 => Record::Trim { first: self.u32()? },
            _ => return None,
        };
        self.0.is_empty().then_some(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECORDS: [Record; 9] = [
        Record::Segment { store: u64::MAX - 1, segment: 7, first: 3, next: 99 },
        Record::Start,
        Record::Event {
            number: 5,
            turn: 6,
            date: 1_800_000_000_000,
            refusals: 2,
            dead: true,
            destination: "shop",
            key: b"\x00\xffkey",
            body: b"{}",
        },
        Record::Refused { number: 5, refusals: 300 },
        Record::Delivered { number: 1 << 40 },
        Record::Dead { number: 5 },
        Record::Replayed { number: 5, turn: 8, date: 9 },
        Record::Settled { number: 5, date: 9, destination: "shop", key: [1; 16], digest: [2; 16] },
        Record::Trim { first: 4 },
    ];

    fn written(record: &Record) -> Vec<u8> {
        let mut bytes = Vec::new();
        write(&mut bytes, &record.content(), 1000, 900);
        bytes
    }

    #[test]
    fn what_is_written_is_read() {
        for record in RECORDS {
            let mut bytes = written(&record);
            assert_eq!(bytes.len(), size(&record.content()));
            bytes.extend(b"what follows");
            let found = read(&bytes, Some(1000), true).unwrap();
            assert_eq!((found.position, found.durable, found.record), (1000, 900, record));
            assert_eq!(found.size + 12, bytes.len());
            assert_eq!(read(&bytes, Some(1001), true).unwrap_err(), Flaw::Position);
        }
    }

    #[test]
    fn announced_sizes_are_true() {
        let event = written(&RECORDS[2]);
        assert_eq!(event_size("shop".len(), 5, 2), event.len());
        assert_eq!(settled_size("shop".len()), written(&RECORDS[7]).len());
    }

    #[test]
    fn no_cut_and_no_flipped_bit_goes_unnoticed() {
        for record in RECORDS {
            let bytes = written(&record);
            for length in 0..bytes.len() {
                assert!(read(&bytes[..length], None, true).is_err(), "{record:?} cut at {length}");
            }
            for bit in 0..bytes.len() * 8 {
                let mut damaged = bytes.clone();
                damaged[bit / 8] ^= 1 << (bit % 8);
                assert!(read(&damaged, None, true).is_err(), "{record:?} with bit {bit} flipped");
            }
        }
    }
}
