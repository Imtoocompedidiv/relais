// One life, as a list of actions. Going back is living it again from the start:
// the same actions always lead to the same state.

export class Stage {
  constructor(engine) {
    this.engine = engine;
  }

  /** Starts a life. `script` holds what must happen, before chance decides. */
  open({ seed, fault, script = [] }) {
    Object.assign(this, { seed, fault, done: [], script, before: null, action: null, fate: null });
    this.engine.begin(seed, fault);
    this.now = this.engine.look();
  }

  get end() {
    return this.done.length + this.script.length;
  }

  /** Does one action more. Returns false when nothing is left to happen. */
  next() {
    if (this.now.violation || this.now.over || this.action === '') return false;
    while (this.script.length) if (this.act(this.script.shift())) return true;
    const action = this.engine.suggest();
    if (action) return this.act(action);
    // Said once, then this life stays as it is.
    Object.assign(this, { before: this.now, action, now: this.engine.look() });
    return true;
  }

  /** Returns false, and changes nothing, if the action makes no sense here. */
  act(action) {
    const before = this.now;
    let now;
    try {
      if (this.engine.act(action) === 0) return false;
      now = this.engine.look();
    } catch {
      // Only a program broken on purpose does this.
      now = { ...before, facts: [], violation: { promise: 'Available', reason: 'panics', event: null } };
    }
    this.done.push(action);
    Object.assign(this, { before, action, now });
    this.fate = action[0] === 'x' ? readFate(action) : null;
    return true;
  }

  goTo(step) {
    const all = [...this.done, ...this.script];
    const target = Math.max(0, Math.min(step, all.length));
    this.open({ seed: this.seed, fault: this.fault, script: all.slice(Math.max(0, target - 1)) });
    if (target > 1) {
      this.done = all.slice(0, target - 1);
      this.engine.act(this.done.join('~'));
      this.now = this.engine.look();
    }
    if (target > 0) this.next();
  }

  /** The visitor steps in: what was to follow no longer makes sense. */
  interrupt(action) {
    this.script = [];
    this.act(action);
  }

  /** Pulls the plug. The visitor may change the outcome afterwards. */
  pull(fate) {
    this.interrupt(writeFate({ done: 0, stale: 0, ...fate }));
  }

  /** Changes what the last power cut has left. */
  decide(fate) {
    const changed = { ...this.fate, ...fate };
    this.goTo(this.done.length - 1);
    this.interrupt(writeFate(changed));
  }

  /** What the last power cut had to decide, and what it has decided. */
  get choices() {
    if (!this.fate) return { sectors: [], others: [] };
    const { sectors, lengths, names } = this.now.stakes;
    const { fate } = this;
    const told = (mask, bit) => ((mask >> BigInt(bit)) & 1n) === 1n;
    const choice = (field, bit, stake) => ({
      ...stake,
      kept: told(fate[field], bit),
      toggled: { [field]: fate[field] ^ (1n << BigInt(bit)) },
    });
    return {
      sectors: sectors.map((stake, bit) => choice('kept', bit, stake)),
      others: [
        ...lengths.map((segment, rank) => choice('kept', sectors.length + rank, { segment, what: 'length' })),
        ...names.map(({ segment, created }, bit) => choice('names', bit, { segment, what: created ? 'name' : 'removal' })),
      ],
    };
  }
}

// In a text, `x` then: orders that the disk had finished, sectors and lengths
// kept, names kept, and whether holes show older data.

const readFate = (action) => {
  const [done, kept, names, stale] = action.slice(1).split('.');
  return { done: Number.parseInt(done, 16), kept: BigInt(`0x${kept}`), names: BigInt(`0x${names}`), stale: Number(stale) };
};

const writeFate = ({ done, kept, names, stale }) => `x${done.toString(16)}.${kept.toString(16)}.${names.toString(16)}.${stale}`;

export const NOTHING_KEPT = { kept: 0n, names: 0n };
export const ALL_KEPT = { kept: (1n << 64n) - 1n, names: 0xffn };
