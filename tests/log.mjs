// Reads a log with nothing but docs/format.md, to check that the page is true.
import { createHash } from 'node:crypto';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

const table = Uint32Array.from({ length: 256 }, (_, byte) => {
  let word = byte;
  for (let bit = 0; bit < 8; bit += 1) word = word & 1 ? (word >>> 1) ^ 0x82f63b78 : word >>> 1;
  return word;
});

export function crc32c(...parts) {
  let sum = ~0;
  for (const part of parts) for (const byte of part) sum = table[(sum ^ byte) & 255] ^ (sum >>> 8);
  return ~sum >>> 0;
}

export const half = (...parts) => {
  const hash = createHash('sha256');
  parts.forEach((part) => hash.update(part));
  return hash.digest('hex').slice(0, 32);
};

export const keyName = (destination, key) => half(Buffer.from([destination.length]), destination, key);

class Fields {
  constructor(bytes) {
    this.bytes = bytes;
    this.offset = 0;
  }
  take(length) {
    if (this.offset + length > this.bytes.length) throw new Error('a payload is too short');
    this.offset += length;
    return this.bytes.subarray(this.offset - length, this.offset);
  }
  u8 = () => this.take(1)[0];
  u16 = () => this.take(2).readUInt16LE();
  u32 = () => this.take(4).readUInt32LE();
  u64 = () => this.take(8).readBigUInt64LE();
  count = () => Number(this.u64());
  short = () => this.take(this.u8()).toString();
  hex = () => this.take(16).toString('hex');
  rest = () => this.take(this.bytes.length - this.offset).toString();
}

const kinds = {
  1: ['Segment', (f) => ({ store: f.u64(), segment: f.u32(), first: f.u32(), next: f.count() })],
  2: ['Start', () => ({})],
  3: ['Event', (f) => ({
    number: f.count(), turn: f.count(), date: f.count(), refusals: f.u16(), dead: f.u8() === 1,
    destination: f.short(), key: f.short(), body: f.rest(),
  })],
  4: ['Refused', (f) => ({ number: f.count(), refusals: f.u16() })],
  5: ['Delivered', (f) => ({ number: f.count() })],
  6: ['Dead', (f) => ({ number: f.count() })],
  7: ['Replayed', (f) => ({ number: f.count(), turn: f.count(), date: f.count() })],
  8: ['Settled', (f) => ({ number: f.count(), date: f.count(), key: f.hex(), digest: f.hex(), destination: f.short() })],
  9: ['Trim', (f) => ({ first: f.u32() })],
};

/** Records of a segment, up to the first bytes that are not one. */
function* records(bytes) {
  let offset = 0;
  while (offset + 25 <= bytes.length) {
    const length = bytes.readUInt32LE(offset);
    const checked = bytes.subarray(offset + 8, offset + 8 + length);
    if (length < 17 || checked.length < length) return;
    if (crc32c(bytes.subarray(offset, offset + 4), checked) !== bytes.readUInt32LE(offset + 4)) return;
    const [kind, read] = kinds[bytes[offset + 24]];
    const fields = new Fields(checked.subarray(17));
    const record = { kind, ...read(fields) };
    if (fields.offset !== fields.bytes.length) throw new Error(`a ${kind} record is too long`);
    yield { position: Number(bytes.readBigUInt64LE(offset + 8)), durable: Number(bytes.readBigUInt64LE(offset + 16)), offset, size: 8 + length, ...record };
    offset += 8 + length;
  }
}

/** What a directory holds: segments, records, and events after all changes. */
export function readLog(directory) {
  const names = readdirSync(directory).filter((name) => /^\d{10}\.log$/.test(name)).sort();
  const events = new Map();
  const segments = [];
  let end = null;
  let store = null;
  for (const name of names) {
    const bytes = readFileSync(join(directory, name));
    const found = [...records(bytes)];
    const [opening] = found;
    if (opening?.kind !== 'Segment' || opening.segment !== Number(name.slice(0, 10))) throw new Error(`${name} does not open well`);
    if (end !== null && opening.position !== end) throw new Error(`${name} does not follow the previous segment`);
    store ??= opening.store;
    for (const record of found) {
      if (record.position !== opening.position + record.offset) throw new Error('a record is not where it says');
      if (record.durable > record.position) throw new Error('a record is durable before it is written');
      const event = events.get(record.number);
      if (record.kind === 'Event') {
        events.set(record.number, { ...record, key: keyName(record.destination, record.key), digest: half(record.body), state: record.dead ? 'dead' : 'queued' });
      } else if (record.kind === 'Settled') events.set(record.number, { ...record, state: 'delivered' });
      else if (event && record.kind === 'Delivered') event.state = 'delivered';
      else if (event && record.kind === 'Dead') event.state = 'dead';
      else if (event && record.kind === 'Refused') event.refusals = record.refusals;
      else if (event && record.kind === 'Replayed') Object.assign(event, { state: 'queued', turn: record.turn, date: record.date, refusals: 0 });
    }
    const sound = found.reduce((sum, { size }) => sum + size, 0);
    end = opening.position + bytes.length;
    segments.push({ name, bytes, records: found, sound });
  }
  const id = (number) => `evt_${store.toString(16).padStart(16, '0')}_${number}`;
  return { segments, events, id };
}
