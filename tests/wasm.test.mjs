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
