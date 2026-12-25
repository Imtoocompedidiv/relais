# Format of the log

A log is a directory of files named `0000000001.log`, `0000000002.log` and so on.
Each file is a segment: records one after the other, without padding. New
records are only added at the end of the last segment. All integers are
little-endian. `tests/log.mjs` reads a log with nothing but this page.

## Records

| Offset | Size | Field | Meaning |
| --: | --: | --- | --- |
| 0 | 4 | length | bytes that follow the checksum |
| 4 | 4 | checksum | CRC-32C of the length field, then of the bytes that follow the checksum |
| 8 | 8 | position | bytes of the log that precede this record, in all segments since the first |
| 16 | 8 | durable | position up to which the log had been synced when this record was written |
| 24 | 1 | kind | see below |
| 25 | | payload | depends on the kind |

The position makes a record recognisable without reading what precedes it. A
sound record found at the wrong place, for instance an old block that a file
system shows again after a power cut, does not pass for a new one.

The `durable` field tells an unfinished write from damage. Suppose the bytes at
position 5000 are not a record. If a sound record further on says that the log
was durable up to 7000, then these bytes had been synced, and the disk has lost
data that was promised. Otherwise they come from a write that was under way when
the machine stopped, and nobody was ever told that it was safe.

## Kinds

Text and short byte strings are preceded by their length on one byte. Dates are
milliseconds since 1970.

| Kind | Name | Payload |
| --: | --- | --- |
| 1 | Segment | log identifier u64, segment u32, oldest segment still needed u32, next number to give u64 |
| 2 | Start | nothing |
| 3 | Event | number u64, turn u64, date u64, refusals u16, dead u8, destination (short), idempotency key (short), body (the rest) |
| 4 | Refused | number u64, refusals so far u16 |
| 5 | Delivered | number u64 |
| 6 | Dead | number u64 |
| 7 | Replayed | number u64, turn u64, date u64 |
| 8 | Settled | number u64, date u64, key name (16 bytes), body digest (16 bytes), destination (short) |
| 9 | Trim | oldest segment still needed u32 |

- A segment always starts with a Segment record. Identifiers given to producers
  and destinations are `evt_<log identifier, 16 hexadecimal digits>_<number>`.
- Events of one destination are delivered by increasing turn. The turn of an
  event is its number until it is replayed.
- An Event record may repeat an event written earlier: cleaning copies what is
  still useful to the end of the log before it removes the oldest segment. The
  last one counts.
- A Settled record replaces a delivered event once its segment is cleaned. The
  key name is the first half of the SHA-256 of the length of the destination
  name (one byte), the name and the key. The body digest is the first half of
  the SHA-256 of the body.

## Reading a log after a crash

1. List the segments. Their numbers must follow each other.
2. Read them in order. In every segment but the last, all bytes must be records,
   and each segment must start at the position where the previous one ends.
3. In the last segment, stop at the first bytes that are not a record. Look
   further for a sound record whose `durable` field is greater than the position
   of these bytes. If there is one, the log is damaged: stop there. Otherwise,
   truncate the segment at these bytes.
4. Write again, over themselves, the bytes that no `durable` field covers, then
   sync the file and the directory. Reading them proves nothing: after an fsync
   that failed, the system may show data that never reached the disk.
5. Append a Start record and sync it. Its `durable` field now covers everything
   that was kept.

If the last segment does not even start with its Segment record, and nothing in
it proves otherwise, it was being created: it is emptied and started again.

One kind of damage cannot be told from an unfinished write: damage to the very
last records, when nothing was synced after them.
