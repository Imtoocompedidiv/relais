// Looks for a guilty life away from the page, so that it stays alive meanwhile.
import { load } from './engine.js';

const LIMIT = 200_000;
const SLICE = 250;

onmessage = async ({ data: { fault, from } }) => {
  const source = new URL('relais.wasm', import.meta.url);
  let engine = await load(fetch(source));
  const start = performance.now();
  let lives = 0;
  while (lives < LIMIT) {
    let caught = 0;
    try {
      caught = engine.hunt(from + lives, SLICE, fault);
    } catch {
      // A broken program may crash the whole module. Start from a fresh one,
      // after the lives of this slice.
      engine = await load(fetch(source));
    }
    lives += caught || SLICE;
    postMessage({ lives, rate: Math.round((lives / (performance.now() - start)) * 1000), caught: caught > 0 });
    if (caught) {
      const seed = from + lives - 1;
      const actions = engine.shorten(seed, fault);
      postMessage({ seed, actions, lives, steps: engine.steps(seed, fault) });
      return;
    }
  }
  postMessage({ exhausted: true });
};
