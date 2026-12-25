// Numbers for random tests. A failure prints its seed: `SEED=… npm test` replays it.
import { randomInt } from 'node:crypto';

export const drawSeed = () => Number(process.env.SEED ?? randomInt(2 ** 32));

/** SplitMix64, as in the engine. */
export function random(seed) {
  let state = BigInt(seed);
  const word = () => {
    state = BigInt.asUintN(64, state + 0x9e3779b97f4a7c15n);
    let mixed = state;
    mixed = BigInt.asUintN(64, (mixed ^ (mixed >> 30n)) * 0xbf58476d1ce4e5b9n);
    mixed = BigInt.asUintN(64, (mixed ^ (mixed >> 27n)) * 0x94d049bb133111ebn);
    return mixed ^ (mixed >> 31n);
  };
  return { word, under: (bound) => Number(word() % BigInt(bound)) };
}
