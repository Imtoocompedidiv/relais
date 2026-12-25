// The service and its simulator, compiled to WebAssembly. Text goes both ways
// through a buffer in its memory.

export const NO_FAULT = 0xffffffff;

/** Faults that the short lives of the page practically never reveal. */
export const BEYOND = ['EarlyRemoval', 'ForgottenCounter'];

export async function load(source) {
  const { instance } = await (source instanceof Response || source instanceof Promise
    ? WebAssembly.instantiateStreaming(source)
    : WebAssembly.instantiate(source));
  const { memory, ...calls } = instance.exports;

  const write = (text) => {
    const bytes = new TextEncoder().encode(text);
    new Uint8Array(memory.buffer, calls.room(bytes.length), bytes.length).set(bytes);
  };
  const read = (length) => new TextDecoder().decode(new Uint8Array(memory.buffer, calls.answer(), length));

  return {
    faults: JSON.parse(read(calls.faults())),
    /** Starts the life of a number, the service being ready to work. */
    begin: (seed, fault = NO_FAULT) => calls.begin(BigInt(seed), fault),
    /** Does the actions of a text such as `s0~q0.1~d`. Returns how many made sense. */
    act(actions) {
      write(actions);
      return calls.act();
    },
    suggest: () => read(calls.suggest()),
    look: () => JSON.parse(read(calls.look())),
    hunt: (from, count, fault) => calls.hunt(BigInt(from), count, fault),
    /** Lives a guilty life again, then looks for the shortest one that fails like it. */
    shorten(seed, fault) {
      const [steps, actions] = read(calls.shorten(BigInt(seed), fault)).split(' ');
      return { steps: Number(steps), actions };
    },
    digest: (from, count) => BigInt.asUintN(64, calls.digest(BigInt(from), count)),
  };
}
