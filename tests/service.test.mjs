// The real program, spoken to by another implementation of HTTP and TLS, and
// its signatures checked by the official library.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { connect } from 'node:net';
import { join } from 'node:path';
import { text } from 'node:stream/consumers';
import { test } from 'node:test';
import { Webhook } from 'standardwebhooks';
import { Service, destination, relais, secret, token, until } from './service.mjs';

/** Runs `body` with a service and closes everything, whatever happens. */
async function using(destinations, settings, body) {
  const urls = Object.fromEntries(Object.entries(destinations).map(([name, { url }]) => [name, url]));
  const service = new Service(urls, settings);
  try {
    assert.equal(await service.start(), undefined, 'the service did not start');
    await body(service);
  } catch (error) {
    error.message += `\n${service.errors}`;
    throw error;
  } finally {
    await service.end();
    await Promise.all(Object.values(destinations).map((known) => known.close()));
  }
}

test('an event arrives as it was sent, with a signature the official library accepts', async () => {
  const shop = await destination();
  await using({ shop }, [], async (service) => {
    const body = JSON.stringify({ order: 1, name: 'Zoé ✓', note: 'x'.repeat(100_000) });
    const { status, json } = await service.submit('shop', 'order-1', body);
    assert.equal(status, 202);
    await until(() => shop.received.length, 'the delivery');
    const [call] = shop.received;
    assert.equal(call.body, body);
    assert.equal(call.url, '/hook');
    assert.equal(call.headers['webhook-id'], json.id);
    assert.deepEqual(new Webhook(secret).verify(call.body, call.headers), JSON.parse(body));
    assert.throws(() => new Webhook(secret).verify(`${call.body} `, call.headers));
    await until(async () => (await service.state(json.id)) === 'delivered', 'the outcome');
  });
});

test('one key makes one event', async () => {
  const shop = await destination();
  await using({ shop }, [], async (service) => {
    const copies = await Promise.all(Array.from({ length: 20 }, () => service.submit('shop', 'k', '{}')));
    assert.equal(new Set(copies.map(({ json }) => json.id)).size, 1);
    assert.equal(copies.filter(({ json }) => !json.duplicate).length, 1);
    assert.equal((await service.submit('shop', 'k', '{"other":1}')).status, 422);
    assert.notEqual((await service.submit('shop', 'l', '{}')).json.id, copies[0].json.id);
    await until(() => shop.received.length === 2, 'both events');
  });
});

test('requests that cannot be served are refused', async () => {
  const shop = await destination();
  await using({ shop }, ['body-size 10'], async (service) => {
    const statuses = {
      'no token': [service.ask('GET', '/dead', { headers: { authorization: '' } }), 401],
      'wrong token': [service.ask('GET', '/dead', { headers: { authorization: `Bearer ${token}x` } }), 401],
      'no key': [service.ask('POST', '/events/shop', { body: '{}' }), 400],
      'long key': [service.submit('shop', 'k'.repeat(256), '{}'), 400],
      'long body': [service.submit('shop', 'k', '12345678901'), 413],
      'other destination': [service.submit('nowhere', 'k', '{}'), 404],
      'other method': [service.ask('PUT', '/events/shop', { body: '{}' }), 405],
      'unknown event': [service.ask('GET', '/events/evt_0000000000000000_1'), 404],
      'unknown letter': [service.ask('POST', '/events/evt_0000000000000000_1/replay'), 409],
      health: [service.ask('GET', '/health', { headers: { authorization: '' } }), 200],
    };
    for (const [what, [answer, status]] of Object.entries(statuses)) {
      assert.equal((await answer).status, status, what);
    }
    assert.equal(shop.received.length, 0);
  });
});

test('a connection carries several requests, sent without waiting', async () => {
  const shop = await destination();
  await using({ shop }, [], async (service) => {
    const { hostname, port } = new URL(service.address);
    const socket = connect(port, hostname);
    const request = (key, last) =>
      `POST /events/shop HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer ${token}\r\nIdempotency-Key: ${key}\r\n` +
      `Content-Length: 2\r\n${last ? 'Connection: close\r\n' : ''}\r\n{}`;
    socket.write(request('a') + request('b') + request('c', true));
    const answer = await text(socket);
    assert.equal(answer.match(/HTTP\/1\.1 202 Accepted/g).length, 3);
    await until(() => shop.received.length === 3, 'three deliveries');
  });
});

test('an event refused is sent again before those that follow it', async () => {
  const shop = await destination((_, rank) => (rank <= 3 ? 500 : 200));
  await using({ shop }, ['first-delay 10ms'], async (service) => {
    for (const key of ['a', 'b', 'c']) await service.submit('shop', key, `"${key}"`);
    await until(() => shop.received.length === 6, 'six calls');
    assert.deepEqual(shop.received.map(({ body }) => body), ['"a"', '"a"', '"a"', '"a"', '"b"', '"c"']);
  });
});

test('a dead letter does not hold the others, and can be replayed', async () => {
  let open = false;
  const shop = await destination(({ body }) => (body === '"a"' && !open ? 400 : 200));
  await using({ shop }, ['first-delay 10ms', 'refusals 2'], async (service) => {
    const { id } = (await service.submit('shop', 'a', '"a"')).json;
    await service.submit('shop', 'b', '"b"');
    await until(() => shop.received.length === 3, 'two refusals and the next event');
    assert.deepEqual(shop.received.map(({ body }) => body), ['"a"', '"a"', '"b"']);
    const [letter, ...others] = (await service.ask('GET', '/dead')).json;
    assert.deepEqual([letter.id, letter.refusals, others], [id, 2, []]);
    open = true;
    assert.equal((await service.ask('POST', `/events/${id}/replay`)).status, 202);
    await until(async () => (await service.state(id)) === 'delivered', 'the replayed event');
    assert.equal(shop.received.at(-1).headers['webhook-id'], id);
    assert.equal((await service.ask('POST', `/events/${id}/replay`)).status, 409);
  });
});

test('a destination that asks for time gets it', async () => {
  const shop = await destination(() => ({ status: 429, headers: { 'retry-after': '3600' } }));
  await using({ shop }, [], async (service) => {
    await service.submit('shop', 'a', '{}');
    const lane = await until(async () => {
      const [lane] = (await service.ask('GET', '/destinations')).json;
      return lane.circuit === 'open' && lane;
    }, 'the open circuit');
    assert.equal(lane.queued, 1);
    assert.ok(lane.next_call_in_ms > 3_000_000 && lane.next_call_in_ms <= 3_600_000 * 1.5, lane.next_call_in_ms);
    assert.equal(shop.received.length, 1);
  });
});

test('calls reuse their connection, and survive its end', async () => {
  const shop = await destination();
  await using({ shop }, [], async (service) => {
    for (const key of ['a', 'b', 'c']) await service.submit('shop', key, '{}');
    await until(() => shop.received.length === 3, 'three calls');
    assert.equal(new Set(shop.received.map(({ port }) => port)).size, 1);
    shop.cut();
    await service.submit('shop', 'd', '{}');
    await until(() => shop.received.length === 4, 'a fourth call');
    assert.notEqual(shop.received[3].port, shop.received[2].port);
  });
});

test('a killed service keeps what it accepted', async () => {
  let open = false;
  const shop = await destination(() => (open ? 200 : 503));
  await using({ shop }, ['first-delay 10ms', 'longest-delay 20ms'], async (service) => {
    const accepted = await Promise.all(
      Array.from({ length: 50 }, (_, k) => service.submit('shop', `k${k}`, `${k}`).then(({ json }) => json.id)),
    );
    await service.kill();
    assert.equal(await service.start(), undefined);
    assert.equal((await service.submit('shop', 'k7', '7')).json.id, accepted[7]);
    open = true;
    await until(async () => (await service.ask('GET', '/destinations')).json[0].queued === 0, 'an empty queue');
    const delivered = shop.received.slice(-50).map((call) => call.headers['webhook-id']);
    const numbers = delivered.map((id) => Number(id.split('_')[2]));
    assert.deepEqual(numbers, Array.from({ length: 50 }, (_, k) => k + 1));
    assert.deepEqual([...delivered].sort(), [...accepted].sort());
  });
});

test('damage is reported, and an unfinished write is cut', async () => {
  const shop = await destination(() => 503);
  await using({ shop }, [], async (service) => {
    for (const key of ['a', 'b', 'c']) await service.submit('shop', key, `"the body of ${key}"`);
    await service.kill();
    const [name] = readdirSync(service.data).filter((name) => name.endsWith('.log'));
    const path = join(service.data, name);
    const sound = readFileSync(path);

    writeFileSync(path, Buffer.concat([sound, Buffer.from('the beginning of something')]));
    assert.match(relais('inspect', service.data), /26 unreadable bytes .* an unfinished write/);
    assert.equal(await service.start(), undefined);
    await service.kill();
    assert.match(service.errors, /cut an unfinished write of 26 bytes/);

    const damaged = Buffer.from(sound);
    damaged[damaged.indexOf('the body of a')] ^= 1;
    writeFileSync(path, damaged);
    assert.match(relais('inspect', service.data), /damage: the record at \d+ says this had been synced/);
    assert.equal(await service.start(), 2);
    assert.match(service.errors, /segment 1 is damaged/);
    writeFileSync(path, sound);
    assert.equal(await service.start(), undefined);
  });
});

test('two services do not share a directory', async () => {
  const shop = await destination();
  await using({ shop }, [], async (service) => {
    const other = new Service({ shop: shop.url });
    writeFileSync(other.file, readFileSync(service.file));
    assert.equal(await other.start(), 1);
    assert.match(other.errors, /another process uses this directory/);
    await other.end();
  });
});

test('https destinations are called only if their certificate is trusted', async () => {
  const settings = new Service({ x: 'http://127.0.0.1/' });
  const file = (name) => join(settings.directory, name);
  const openssl = (...words) => execFileSync('openssl', words, { cwd: settings.directory, stdio: 'pipe' });
  try {
    const key = ['-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes'];
    writeFileSync(file('openssl.cnf'), '[req]\ndistinguished_name=name\n[name]\n[ca]\nbasicConstraints=critical,CA:TRUE\n');
    const config = ['-config', 'openssl.cnf'];
    openssl('req', '-x509', ...config, '-extensions', 'ca', ...key, '-keyout', 'ca.key', '-out', 'ca.pem', '-subj', '/CN=test');
    openssl('req', '-new', ...config, ...key, '-keyout', 'key.pem', '-out', 'request.pem', '-subj', '/CN=127.0.0.1');
    writeFileSync(file('names'), 'subjectAltName=IP:127.0.0.1');
    openssl('x509', '-req', '-in', 'request.pem', '-CA', 'ca.pem', '-CAkey', 'ca.key', '-set_serial', '1', '-extfile', 'names', '-out', 'cert.pem');
    const tls = { key: readFileSync(file('key.pem')), cert: readFileSync(file('cert.pem')) };

    const shop = await destination(undefined, tls);
    await using({ shop }, [`trust ${file('ca.pem')}`], async (service) => {
      await service.submit('shop', 'a', '"a"');
      await service.submit('shop', 'b', '"b"');
      await until(() => shop.received.length === 2, 'the deliveries');
      assert.deepEqual(new Webhook(secret).verify(shop.received[0].body, shop.received[0].headers), 'a');
      assert.equal(shop.received[0].port, shop.received[1].port);
    });
    const stranger = await destination(undefined, tls);
    await using({ stranger }, [], async (service) => {
      await service.submit('stranger', 'a', '{}');
      await until(async () => (await service.ask('GET', '/destinations')).json[0].circuit === 'open', 'the refusal');
      assert.equal(stranger.received.length, 0);
    });
  } finally {
    await settings.end();
  }
});

test('the released program knows none of the mistakes of the workbench', async () => {
  const service = new Service({ shop: 'http://127.0.0.1/' }, ['fault MissingSync']);
  try {
    assert.equal(await service.start(), 1);
    assert.match(service.errors, /`fault` is unknown/);
  } finally {
    await service.end();
  }
});
