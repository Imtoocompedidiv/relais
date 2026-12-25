// The stage of the page, without a page: lives, power cuts and the sentences that
// tell them.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { drawSeed, random } from './random.mjs';
import { NO_FAULT, load } from '../web/engine.js';
import { narrate } from '../web/narration.js';
import { ALL_KEPT, NOTHING_KEPT, Stage } from '../web/stage.js';
import { languages, texts } from '../web/texts.js';

const engine = await load(await readFile(new URL('../site/relais.wasm', import.meta.url)));
const seed = drawSeed();

const open = (life, fault = NO_FAULT) => {
  const stage = new Stage(engine);
  stage.open({ seed: life, fault });
  return stage;
};
const kept = (chance) => ({ kept: chance.word(), names: chance.word() & 0xffn });

/** The keys of a tree of texts, and how many arguments its sentences take. */
const shape = (value) =>
  typeof value === 'object' ? Object.fromEntries(Object.entries(value).map(([key, inner]) => [key, shape(inner)])) : typeof value;

test('both languages have the same texts', () => {
  assert.deepEqual(shape(texts.fr), shape(texts.en));
  assert.deepEqual(Object.keys(texts.en.faults), engine.faults);
});

test(`every step has a sentence in both languages, and the sound program keeps its promises (seed ${seed})`, () => {
  const chance = random(seed);
  for (let life = 0; life < 150; life += 1) {
    const stage = open(Number(chance.word() >> 20n));
    for (let step = 0; step < 120; step += 1) {
      if (chance.under(12) === 0 && stage.now.on) stage.pull(kept(chance));
      else if (!stage.next()) break;
      for (const lang of languages) {
        const lines = narrate(lang, texts[lang], stage.before, stage.now, stage.action);
        assert.ok(lines.length > 0 && lines.every((line) => line.length > 10 && !/undefined|null|NaN|object/.test(line)), `${stage.action}: ${lines}`);
      }
      assert.equal(stage.now.violation, null, `life ${stage.seed}, ${stage.done.join('~')}`);
    }
  }
});

test(`going back in a life, then forward, leads to the same bytes (seed ${seed})`, () => {
  const chance = random(seed);
  for (let life = 0; life < 60; life += 1) {
    const stage = open(Number(chance.word() >> 20n));
    const states = [JSON.stringify(stage.now)];
    for (let step = 0; step < 40; step += 1) {
      const cut = chance.under(10) === 0 && stage.now.on;
      if (cut) stage.pull(kept(chance));
      else if (!stage.next() || stage.action === '') break;
      states.push(JSON.stringify(stage.now));
    }
    for (let jump = 0; jump < 10; jump += 1) {
      const step = chance.under(states.length);
      stage.goTo(step);
      assert.equal(JSON.stringify(stage.now), states[step]);
      assert.equal(stage.done.length, step);
    }
  }
});

test(`the visitor decides the fate of each sector alone (seed ${seed})`, () => {
  const chance = random(seed);
  let toggled = 0;
  for (let life = 0; life < 200; life += 1) {
    const stage = open(Number(chance.word() >> 20n));
    for (let step = chance.under(30); step > 0; step -= 1) stage.next();
    if (!stage.now.on) continue;
    const before = stage.now;
    // Without its name, a new file is not there to look at.
    stage.pull({ ...kept(chance), names: 0xffn });
    const size = stage.now.sector * 2;
    const at = (state, side, { segment, sector }) =>
      state.files.find((file) => file.segment === segment)[side].hex.slice(sector * size, (sector + 1) * size);
    for (let rank = 0; rank < stage.choices.sectors.length; rank += 1) {
      const { sectors } = stage.choices;
      const choice = sectors[rank];
      const others = sectors.filter((other) => other !== choice).map((other) => at(stage.now, 'platter', other));
      stage.decide(choice.toggled);
      toggled += 1;
      const now = stage.choices.sectors;
      assert.equal(now[rank].kept, !choice.kept);
      const sectorsLeft = now.filter((other) => other !== now[rank]);
      // The end of a file may move, and fill what it uncovers with zeros.
      sectorsLeft.forEach((other, k) => {
        const [is, was] = [at(stage.now, 'platter', other), others[k]];
        const shared = Math.min(is.length, was.length);
        assert.equal(is.slice(0, shared), was.slice(0, shared));
        assert.match(is.slice(shared) + was.slice(shared), /^0*$/);
      });
      if (now[rank].kept) assert.equal(at(stage.now, 'platter', choice), at(before, 'cache', choice));
    }
    stage.decide(NOTHING_KEPT);
    assert.ok(stage.choices.sectors.every(({ kept: saved }) => !saved));
    stage.decide(ALL_KEPT);
    assert.ok([...stage.choices.sectors, ...stage.choices.others].every(({ kept: saved }) => saved));
    for (const { segment, visible, cache } of before.files) {
      const file = stage.now.files.find((other) => other.segment === segment);
      assert.equal(file?.platter.hex, visible ? cache.hex : undefined, 'a disk that saved everything has lost nothing');
    }
  }
  assert.ok(toggled > 200, `${toggled} sectors toggled`);
});

test('a fault is found, its shortest life breaks a promise on stage, and the sound program survives it', () => {
  // The two others need longer lives than those of the page.
  const visible = engine.faults.filter((name) => !['EarlyRemoval', 'ForgottenCounter'].includes(name));
  for (const name of visible) {
    const fault = engine.faults.indexOf(name);
    const life = engine.hunt(0, 20_000, fault) - 1;
    assert.ok(life >= 0, `${name} was not caught`);
    const { steps, actions } = engine.shorten(life, fault);
    const script = actions.split('~');
    assert.ok(script.length <= steps);

    const stage = new Stage(engine);
    stage.open({ seed: life, fault, script: [...script] });
    while (stage.next());
    assert.ok(stage.now.violation, `${name} breaks nothing on stage`);
    assert.deepEqual(stage.done, script, 'neither a useless action nor a missing one');

    stage.open({ seed: life, fault: NO_FAULT, script: [...script] });
    for (let step = 0; step < 2000 && stage.next(); step += 1);
    assert.equal(stage.now.violation, null, `${name}: ${JSON.stringify(stage.now.violation)}`);
    assert.ok(stage.now.over || stage.action === '', `${name}: the life of the sound program has no end`);
  }
});
