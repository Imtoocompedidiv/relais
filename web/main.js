import { drawSide, fileName, listRecords } from './bytes.js';
import { BEYOND, NO_FAULT, load } from './engine.js';
import { narrate } from './narration.js';
import { ALL_KEPT, NOTHING_KEPT, Stage } from './stage.js';
import { languages, texts } from './texts.js';

const $ = (id) => document.getElementById(id);
const node = (tag, name, ...children) => {
  const made = document.createElement(tag);
  if (name) made.className = name;
  made.append(...children);
  return made;
};

/** Milliseconds a step stays on screen: long enough to be read. */
const PACE = 2400;
/** A first life whose beginning is easy to follow, stopped where a power cut would hurt. */
const FIRST = { seed: 7, fault: NO_FAULT, script: [] };
const FIRST_STEP = 3;

let lang = languages.find((known) => known === localStorage.getItem('language')) ?? (navigator.language.startsWith('fr') ? 'fr' : 'en');
let stage;
let figures;
let playing = null;
let worker = null;
/** How the life on stage was found, if a search found it. */
let hunted = null;

const t = () => texts[lang];
const count = (value) => new Intl.NumberFormat(lang).format(value);

// What the page shows of a state

function drawPeople({ events, lanes }) {
  const tile = (letter) => node('b', 'tile', letter);
  const producers = [...new Set(events.map(({ producer }) => producer))].sort();
  $('senders').replaceChildren(
    ...producers.map((producer) => {
      const list = node('ul');
      for (const event of events.filter((known) => known.producer === producer)) {
        const state = event.held ? t().held : event.sent ? t().waiting : t().toSend;
        list.append(node('li', event.held ? 'held' : event.sent ? 'sent' : 'idle', tile(event.letter), node('span', '', state)));
      }
      return node('div', 'person', node('h3', '', t().sender(producer)), list);
    }),
  );
  $('destinations').replaceChildren(
    ...lanes.map(({ mood }, rank) => {
      const taken = events.filter((event) => event.destination === rank && event.taken);
      const list = node('ul');
      for (const { letter, taken: times } of taken) list.append(node('li', 'held', tile(letter), node('span', '', times > 1 ? t().times(times) : '')));
      const person = node('div', `person ${mood}`, node('h3', '', t().places[rank]));
      if (t().moods[mood]) person.append(node('p', 'mood', t().moods[mood]));
      person.append(taken.length ? list : node('p', 'note', t().nothingYet));
      return person;
    }),
  );
}

function drawWires({ wire }) {
  const draw = (kinds) =>
    wire
      .filter(({ kind }) => kinds.includes(kind))
      .map(({ kind, event }) => node('p', `message ${kind}`, node('b', 'tile', event), node('span', '', t().wire[kind])));
  $('wire-in').replaceChildren(...draw(['request', 'receipt']));
  $('wire-out').replaceChildren(...draw(['call', 'answer']));
}

function drawProgram(state) {
  const { on, ready, events, queue, files } = state;
  const box = $('program');
  if (!on) box.replaceChildren(node('p', 'note', t().programOff));
  else if (!ready) box.replaceChildren(node('p', 'note', t().programReading));
  else {
    // An event that is written and not yet certain has no number for the
    // outside world, but the program knows it.
    const saving = new Set();
    for (const { cache } of files) for (const { kind, event } of cache.records) if (kind === 'event') saving.add(event);
    const known = events.filter(({ stage, letter }) => stage || saving.has(letter));
    const list = node('ul');
    for (const { letter, stage, destination } of known) {
      const text = stage ? `${t().stages[stage]}` : t().writing;
      const where = stage === 'queued' ? ` (${t().places[destination].toLowerCase()})` : '';
      list.append(node('li', stage ?? 'writing', node('b', 'tile', letter), node('span', '', text + where)));
    }
    box.replaceChildren(known.length ? list : node('p', 'note', t().programEmpty));
  }
  const orders = queue.map(({ order, size }) => t().order[order](size));
  $('orders').textContent = on ? `${t().orders}${lang === 'fr' ? ' :' : ':'} ${orders.join(', ') || t().noOrders}.` : '';
}

const perLine = () => ($('cache').clientWidth >= 330 ? 32 : 16);

function drawBytes() {
  const { now, before, action, fate } = stage;
  const shared = { perLine: perLine(), texts: t() };
  const arrived = new Set();
  if (action === 'd' && before) {
    for (const file of before.files) {
      const after = now.files.find(({ segment }) => segment === file.segment);
      for (const sector of file.dirty) if (after && !after.dirty.includes(sector)) arrived.add(`${file.segment}/${sector}`);
    }
  }
  const reading = !now.ready && now.on && now.facts.some(({ order }) => order === 'read');
  $('cache').replaceChildren(...(now.dark ? [] : drawSide(now, 'cache', shared)));
  $('platter').replaceChildren(...drawSide(now, 'platter', { ...shared, arrived, reading, choices: fate ? stage.choices.sectors : [], decide }));
  $('records').replaceChildren(listRecords(now, t()));
}

function drawFate() {
  const { sectors, others } = stage.choices;
  const all = sectors.length + others.length;
  $('fate').hidden = all === 0;
  $('fate-count').textContent = t().fate(sectors.length, count(2 ** all));
  $('fate-others').replaceChildren(
    ...others.map(({ segment, what, kept, toggled }) => {
      const input = Object.assign(node('input'), { type: 'checkbox', checked: kept });
      input.addEventListener('change', () => decide(toggled));
      return node('label', '', input, node('span', '', t().others[what](fileName(segment))));
    }),
  );
}

function drawFault() {
  const { fault, now } = stage;
  const name = stage.engine.faults[fault];
  $('fault').hidden = !name && !hunted;
  $('fault').classList.toggle('sound', !name);
  $('fault-name').textContent = name ? t().faultOn(t().faults[name]) : t().kept;
  $('fault-found').textContent = name && hunted ? t().found(hunted.lives, hunted.steps, hunted.script.length) : '';
  $('sound').hidden = !name || !now.violation;
}

function drawTransport() {
  const { now, action, done, end } = stage;
  const over = Boolean(now.violation) || now.over || action === '';
  $('next').disabled = over;
  $('back').disabled = done.length === 0;
  $('play').textContent = playing ? t().pause : t().play;
  $('play').disabled = over;
  $('timeline').max = end;
  $('timeline').value = done.length;
  $('timeline').setAttribute('aria-valuetext', t().step(done.length, end));
  $('position').textContent = t().step(done.length, end);
  $('life').value = stage.seed;
  $('plug-label').textContent = now.dark ? t().plugBack : now.on ? t().pull : t().restart;
  $('plug').disabled = Boolean(now.violation) || now.over;
}

function draw() {
  const { now, before, action } = stage;
  const root = $('stage');
  root.classList.toggle('dark', now.dark);
  root.classList.toggle('stopped', !now.on && !now.dark);
  root.classList.toggle('broken', Boolean(now.violation));
  const lines = narrate(lang, t(), before, now, action).map((line) => node('p', '', line));
  if (now.violation) lines.unshift(node('h2', '', t().broken));
  $('story').replaceChildren(...lines);
  drawPeople(now);
  drawWires(now);
  drawProgram(now);
  drawBytes();
  drawFate();
  drawFault();
  drawTransport();
  drawCable();
}

/** The cord hangs from the plug and enters the machine from above. */
function drawCable() {
  const box = $('cable').getBoundingClientRect();
  const bottom = document.querySelector('.machine').getBoundingClientRect().top - box.top;
  const [x, y] = stage.now.dark ? [104, 52] : [60, 36];
  const right = box.width - 12;
  $('cord').setAttribute('d', `M${x} ${y}C${x + 40} ${y + 6} ${right} ${y + 4} ${right} ${Math.min(y + 56, bottom)}V${bottom}`);
}

// What the visitor does

function pause() {
  clearTimeout(playing);
  playing = null;
}

function advance() {
  if (!stage.next()) pause();
  draw();
}

function play() {
  const tick = () => {
    advance();
    if (playing) playing = setTimeout(tick, PACE);
  };
  playing = setTimeout(tick, 0);
}

/** Changes the outcome of the power cut, and keeps the keyboard where it was. */
function decide(fate) {
  const controls = () => [...document.querySelectorAll('#platter button, #fate input, #fate button')];
  const rank = controls().indexOf(document.activeElement);
  stage.decide(fate);
  draw();
  controls()[rank]?.focus();
}

const lottery = () => {
  const [low, high, names] = crypto.getRandomValues(new Uint32Array(3));
  return { kept: (BigInt(high) << 32n) | BigInt(low), names: BigInt(names & 0xff) };
};

function show(life, step) {
  pause();
  stage.open(life);
  if (step) for (let k = 0; k < step; k += 1) stage.next();
  draw();
}

function leaveSearch() {
  hunted = null;
  history.replaceState(null, '', location.pathname);
}

function wire() {
  $('plug').addEventListener('click', () => {
    pause();
    if (stage.now.on) stage.pull(lottery());
    else stage.interrupt('b');
    draw();
  });
  $('next').addEventListener('click', () => {
    pause();
    advance();
  });
  $('back').addEventListener('click', () => {
    pause();
    stage.goTo(stage.done.length - 1);
    draw();
  });
  $('play').addEventListener('click', () => {
    if (playing) {
      pause();
      draw();
    } else play();
  });
  $('timeline').addEventListener('input', ({ target }) => {
    pause();
    stage.goTo(Number(target.value));
    draw();
  });
  $('life').addEventListener('change', ({ target }) => {
    const seed = Number(target.value);
    if (!Number.isSafeInteger(seed) || seed < 0) return draw();
    leaveSearch();
    show({ seed, fault: NO_FAULT }, FIRST_STEP);
  });
  $('another').addEventListener('click', () => {
    leaveSearch();
    show({ seed: stage.seed + 1, fault: NO_FAULT }, FIRST_STEP);
  });
  $('fate-none').addEventListener('click', () => decide(NOTHING_KEPT));
  $('fate-all').addEventListener('click', () => decide(ALL_KEPT));
  $('fate-draw').addEventListener('click', () => decide(lottery()));
  $('copy').addEventListener('click', async () => {
    location.hash = address();
    const copied = await navigator.clipboard.writeText(location.href).then(() => true, () => false);
    $('copy').textContent = copied ? t().copied : t().inAddress;
    setTimeout(() => ($('copy').textContent = t().copy), 2000);
  });
  $('sound').addEventListener('click', () => {
    const { seed, script } = hunted;
    show({ seed, fault: NO_FAULT, script: [...script] });
    play();
  });
  $('leave').addEventListener('click', () => {
    leaveSearch();
    show({ ...FIRST, script: [] }, FIRST_STEP);
  });
  $('hunt').addEventListener('submit', (event) => {
    event.preventDefault();
    if (worker) stopHunt();
    else hunt(Number(new FormData(event.target).get('fault')));
  });
  document.querySelectorAll('[data-language]').forEach((button) => {
    button.addEventListener('click', () => {
      lang = button.dataset.language;
      localStorage.setItem('language', lang);
      drawTexts();
      draw();
    });
  });
  let width = perLine();
  new ResizeObserver(() => {
    if (perLine() !== width) {
      width = perLine();
      drawBytes();
    }
    drawCable();
  }).observe($('stage'));
}

// Searches

function stopHunt() {
  worker?.terminate();
  worker = null;
  $('search').textContent = t().hunt;
  $('progress').textContent = '';
}

function hunt(fault) {
  worker = new Worker(new URL('hunt.js', import.meta.url), { type: 'module' });
  $('search').textContent = t().stop;
  worker.onmessage = ({ data }) => {
    if (data.exhausted) {
      stopHunt();
      $('progress').textContent = t().notFound;
    } else if (data.actions === undefined) {
      $('progress').textContent = data.caught ? t().shortening : t().hunting(data.lives, data.rate);
    } else {
      stopHunt();
      const script = data.actions.split('~');
      hunted = { fault, seed: data.seed, lives: data.lives, steps: data.steps, script };
      show({ seed: data.seed, fault, script: [...script] });
      $('stage').scrollIntoView({ block: 'start' });
      $('next').focus({ preventScroll: true });
      play();
    }
  };
  worker.postMessage({ fault, from: Math.floor(Math.random() * 2 ** 40) });
}

// Links: the number of the life, its fault, and what happened in it

function address() {
  const parts = new URLSearchParams({ life: stage.seed });
  const name = stage.engine.faults[stage.fault];
  if (name) parts.set('fault', name);
  parts.set('do', [...stage.done, ...stage.script].join('~'));
  if (stage.script.length) parts.set('at', stage.done.length);
  return parts.toString();
}

function readAddress() {
  const parts = new URLSearchParams(location.hash.slice(1));
  const seed = Number(parts.get('life'));
  if (!parts.has('life') || !Number.isSafeInteger(seed) || seed < 0) return false;
  const rank = stage.engine.faults.indexOf(parts.get('fault'));
  const script = (parts.get('do') ?? '').split('~').filter(Boolean);
  stage.open({ seed, fault: rank < 0 ? NO_FAULT : rank, script });
  stage.goTo(Number(parts.get('at') ?? script.length));
  return true;
}

// Texts and figures

function drawTexts() {
  document.documentElement.lang = lang;
  document.title = t().title;
  document.querySelectorAll('[data-text]').forEach((place) => (place.textContent = t()[place.dataset.text]));
  document.querySelectorAll('[data-language]').forEach((button) => button.setAttribute('aria-pressed', button.dataset.language === lang));
  $('timeline').setAttribute('aria-label', t().timeline);
  $('search').textContent = worker ? t().stop : t().hunt;
  $('promises').replaceChildren(...t().promises.map((text) => node('li', '', text)));
  $('assumptions').replaceChildren(...t().assumptions.map((text) => node('li', '', text)));
  if (figures) drawFigures();
}

const heads = (names) => names.map((name) => Object.assign(node('th', '', name), { scope: 'col' }));

function drawFigures() {
  const { faults, lives, kill, plug, bench, exhaustive, run } = figures;
  const chosen = new FormData($('hunt')).get('fault');
  $('fault-columns').replaceChildren(...heads(t().faultColumns));
  $('faults').replaceChildren(
    ...faults.map(({ fault, median }) => {
      const rank = stage.engine.faults.indexOf(fault);
      const input = Object.assign(node('input'), { type: 'radio', name: 'fault', value: rank, disabled: BEYOND.includes(fault) });
      input.checked = chosen === null ? rank === 0 : Number(chosen) === rank;
      const label = node('label', input.disabled ? 'beyond' : '', input, node('span', '', t().faults[fault]));
      return node('tr', '', node('td', '', label), node('td', 'figure', count(median)));
    }),
  );
  $('faults-note').textContent = t().faultsNote(count(faults[0].campaigns));

  const proofs = [
    [t().proofs.lives(lives, count), `lab lives --count ${lives.lives}`],
    [t().proofs.exhaustive(exhaustive, count), 'cargo test --release --package simulator every_power_cut'],
    [t().proofs.faults({ faults: faults.length, campaigns: faults[0].campaigns }, count), `lab faults --campaigns ${faults[0].campaigns}`],
    [t().proofs.kill(kill, count), `lab kill --kills ${kill.kills}`],
    [t().proofs.plug(plug, count), `lab plug --cuts ${plug.cuts}`],
  ];
  $('proofs').replaceChildren(
    node('thead', '', node('tr', '', ...heads(t().proofColumns))),
    node('tbody', '', ...proofs.map(([[what, result], command]) => node('tr', '', node('td', '', what), node('td', '', result), node('td', '', node('code', '', command))))),
  );
  $('speed').replaceChildren(
    node('thead', '', node('tr', '', ...heads(t().speedColumns))),
    node(
      'tbody',
      '',
      ...bench.rows.map(({ connections, events_per_second, p50_ms, p99_ms }) =>
        node('tr', '', ...[count(connections), count(events_per_second), t().ms(p50_ms), t().ms(p99_ms)].map((text) => node('td', 'figure', text))),
      ),
    ),
  );
  const date = new Intl.DateTimeFormat(lang, { dateStyle: 'long', timeZone: 'UTC' }).format(new Date(run.date));
  $('run').textContent = t().proofRun(date);
  $('run').href = run.url;
  $('speed-note').textContent = t().speedNote(bench, count);
}

async function start() {
  drawTexts();
  const json = (name) => fetch(`data/${name}.json`).then((answer) => answer.json());
  const names = ['lives', 'exhaustive', 'faults', 'kill', 'plug', 'bench', 'run'];
  const [engine, ...data] = await Promise.all([load(fetch('relais.wasm')), ...names.map(json)]);
  stage = new Stage(engine);
  figures = Object.fromEntries(names.map((name, rank) => [name, data[rank]]));
  drawFigures();
  if (!readAddress()) {
    stage.open(FIRST);
    for (let step = 0; step < FIRST_STEP; step += 1) stage.next();
  }
  wire();
  draw();
  document.documentElement.dataset.ready = '';
}

start().catch((error) => {
  $('story').replaceChildren(node('p', '', t().failed));
  console.error(error);
});
