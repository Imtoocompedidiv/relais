// One life, as a list of actions. Going back is living it again from the start:
// the same actions always lead to the same state.

export class Stage {
  constructor(engine) {
    this.engine = engine;
  }

  /** Starts a life. `script` holds what must happen, before chance decides. */
  open({ seed, fault, script = [] }) {
    Object.assign(this, { seed, fault, done: [], script, before: null, action: null, cut: null });
    this.engine.begin(seed, fault);
    this.now = this.engine.look();
  }

  get end() {
    return this.done.length + this.script.length;
  }

  /** Does one action more. Returns false when nothing is left to happen. */
  next() {
    if (this.now.violation || this.now.over || this.action === '') return false;
    const action = this.script[0] ?? this.engine.suggest();
    if (action === '') {
      // Said once, then this life stays as it is.
      Object.assign(this, { before: this.now, action });
      return true;
    }
    this.act(action);
    this.script.shift();
    return true;
  }

  act(action) {
    const before = this.now;
    this.engine.act(action);
    this.done.push(action);
    Object.assign(this, { before, action, now: this.engine.look() });
    if (action[0] !== 'x') this.cut = null;
    else this.cut = { exposed: before.exposed, namings: before.namings, files: before.files, fate: readFate(action) };
  }

  goTo(step) {
    const all = [...this.done, ...this.script];
    const target = Math.max(0, Math.min(step, all.length));
    this.open({ seed: this.seed, fault: this.fault, script: all });
    if (target === 0) return;
    if (target > 1) {
      this.engine.act(all.slice(0, target - 1).join('~'));
      this.done = all.slice(0, target - 1);
      this.now = this.engine.look();
    }
    this.act(all[target - 1]);
    this.script = all.slice(target);
  }

  /** The visitor steps in: what was to follow no longer makes sense. */
  interrupt(action) {
    this.script = [];
    this.act(action);
  }

  /** Pulls the plug. `kept` has one bit for each exposed sector or length. */
  pull(kept, names) {
    this.interrupt(writeFate({ done: 0, kept, names, stale: 0 }));
  }

  /** Changes what the last power cut has left. */
  decide(kept, names) {
    const { done, stale } = this.cut.fate;
    const length = this.done.length - 1;
    this.goTo(length);
    this.interrupt(writeFate({ done, kept, names, stale }));
  }

  /** The sectors at stake in the last power cut, with their fate. */
  get choices() {
    if (!this.cut) return [];
    const { exposed, files, fate } = this.cut;
    return exposed.map(({ segment, sector }, bit) => {
      const { cache } = files.find((file) => file.segment === segment);
      const end = sector === null ? 0 : Math.min((sector + 1) * this.now.sector, cache.hex.length / 2);
      return { segment, sector, bit, end, kept: ((fate.kept >> BigInt(bit)) & 1n) === 1n };
    });
  }
}

const readFate = (action) => {
  const [done, kept, names, stale] = action.slice(1).split('.');
  return { done: Number.parseInt(done, 16), kept: BigInt(`0x${kept}`), names: Number.parseInt(names, 16), stale: Number(stale) };
};

const writeFate = ({ done, kept, names, stale }) => `x${done.toString(16)}.${kept.toString(16)}.${names.toString(16)}.${stale}`;
