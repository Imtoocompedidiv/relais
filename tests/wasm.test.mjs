// The page runs the same engine as the native program: same lives, same bytes.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { load } from '../web/engine.js';

const wasm = readFileSync(new URL('../site/relais.wasm', import.meta.url));
const lab = fileURLToPath(
  new URL(`../target/release/lab${process.platform === 'win32' ? '.exe' : ''}`, import.meta.url),
);

test('five thousand lives are the same in both builds', async () => {
  const native = execFileSync(lab, ['digest', '--count', '5000'], { encoding: 'utf8' }).trim();
  const engine = await load(wasm);
  assert.equal(engine.digest(0, 5000).toString(16).padStart(16, '0'), native);
});

test('the shortest life of a fault still breaks a promise when played step by step', async () => {
  const engine = await load(wasm);
  for (const name of ['MissingSync', 'AckBeforeSync', 'TruncatedDamage', 'EarlySend']) {
    const fault = engine.faults.indexOf(name);
    const lives = engine.hunt(0, 5000, fault);
    assert.ok(lives > 0, `${name} was not caught`);
    const actions = engine.shorten(lives - 1, fault).split('~');
    engine.begin(lives - 1, fault);
    for (const action of actions) {
      assert.equal(engine.look().violation, null, `${name} failed too early`);
      assert.equal(engine.act(action), 1, `${name}: ${action} does nothing`);
    }
    assert.notEqual(engine.look().violation, null, name);
    // Without the fault, the same life is a life like any other.
    engine.begin(lives - 1);
    engine.act(actions.join('~'));
    assert.equal(engine.look().violation, null, name);
  }
});
