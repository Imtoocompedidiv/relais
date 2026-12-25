// The log written by the program, read by another program.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { crc32c, half, keyName, readLog } from './log.mjs';
import { Service, destination, until } from './service.mjs';

test('the checksum is CRC-32C', () => {
  // The check value of the catalogues, and RFC 3720, appendix B.4.
  assert.equal(crc32c(Buffer.from('123456789')), 0xe3069283);
  assert.equal(crc32c(Buffer.alloc(32)), 0x8a9136aa);
});

test('a log cleaned many times still says what happened to each event', async () => {
  const shop = await destination(({ body }) => (body.startsWith('bad') ? 400 : 200));
  const settings = ['segment-size 4k', 'refusals 1', 'retention 1h'];
  const service = new Service({ shop: shop.url }, settings);
  try {
    assert.equal(await service.start(), undefined);
    const sent = new Map();
    for (let batch = 0; batch < 20; batch += 1) {
      await Promise.all(
        Array.from({ length: 20 }, async (_, rank) => {
          const key = `${batch}-${rank}`;
          const body = `${rank === 0 ? 'bad' : 'good'} ${key} ${'x'.repeat(rank * 20)}`;
          sent.set((await service.submit('shop', key, body)).json.id, { key, body });
        }),
      );
      if (batch % 5 === 4) {
        await service.kill();
        assert.equal(await service.start(), undefined);
      }
    }
    await until(async () => (await service.ask('GET', '/destinations')).json[0].queued === 0, 'an empty queue');
    await service.kill();

    const { segments, events, id } = readLog(service.data);
    assert.ok(Number.parseInt(segments[0].name, 10) > 1, 'no segment was ever cleaned');
    for (const { name, bytes, sound } of segments) assert.equal(sound, bytes.length, name);
    assert.equal(events.size, sent.size);
    for (const [number, event] of events) {
      const { key, body } = sent.get(id(number));
      assert.equal(event.key, keyName('shop', key));
      assert.equal(event.digest, half(body));
      assert.equal(event.state, body.startsWith('bad') ? 'dead' : 'delivered', key);
      if (event.state === 'dead') assert.equal(event.body, body);
    }
  } finally {
    await service.end();
    await shop.close();
  }
});
