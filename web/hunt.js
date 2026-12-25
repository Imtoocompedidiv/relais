// Looks for a guilty life away from the page, so that it stays alive meanwhile.
import { load } from './engine.js';

const LIMIT = 200_000;
const SLICE = 250;

onmessage = async ({ data: { fault, from } }) => {
  const engine = await load(fetch(new URL('relais.wasm', import.meta.url)));
  const start = performance.now();
  let lives = 0;
  while (lives < LIMIT) {
    let caught = 0;
    try {
      caught = engine.hunt(from + lives, SLICE, fault);
    } catch {
      // A program broken on purpose may even crash. The next lives will tell more.
    }
    lives += caught || SLICE;
    postMessage({ lives, rate: Math.round((lives / (performance.now() - start)) * 1000), caught: caught > 0 });
    if (caught) {
      const seed = from + lives - 1;
      postMessage({ seed, lives, ...engine.shorten(seed, fault) });
      return;
    }
  }
  postMessage({ exhausted: true });
};
