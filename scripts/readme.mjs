// Writes the measured figures of data/ into both README files. With --check,
// fails if they differ, which is what the integration does.
import { readFileSync, writeFileSync } from 'node:fs';
import { texts } from '../web/texts.js';

const root = new URL('../', import.meta.url);
const read = (name) => JSON.parse(readFileSync(new URL(`data/${name}.json`, root), 'utf8'));
const [bench, exhaustive, faults, kill, lives, plug, run] = ['bench', 'exhaustive', 'faults', 'kill', 'lives', 'plug', 'run'].map(read);
const check = process.argv.includes('--check');

const table = (heads, alignments, rows) =>
  [heads, alignments, ...rows].map((cells) => `| ${cells.join(' | ')} |`).join('\n');

const words = {
  en: {
    faults: ['Mistake', 'Lives needed, median', 'at worst', 'Steps of the shortest life'],
    speed: ['Connections', 'Events per second', 'Median latency', '99th percentile'],
    ms: (value) => `${value.toFixed(2)} ms`,
    source: (date) => `Figures of the [campaign of ${date}](${run.url}), on machines of GitHub Actions, at commit \`${run.commit}\`.`,
    rate: (rate) => `The simulator lives ${rate} lives per second on the four threads of one of these machines.`,
  },
  fr: {
    faults: ['Erreur', 'Vies nécessaires, médiane', 'au pire', 'Étapes de la vie la plus courte'],
    speed: ['Connexions', 'Événements par seconde', 'Latence médiane', '99e centile'],
    ms: (value) => `${value.toFixed(2).replace('.', ',')} ms`,
    source: (date) => `Chiffres de la [campagne du ${date}](${run.url}), sur des machines de GitHub Actions, au commit \`${run.commit}\`.`,
    rate: (rate) => `Le simulateur vit ${rate} vies par seconde sur les quatre fils d’exécution d’une de ces machines.`,
  },
};

function blocks(lang) {
  const t = texts[lang];
  const w = words[lang];
  const count = (value) => new Intl.NumberFormat(lang).format(value);
  const date = new Intl.DateTimeFormat(lang === 'en' ? 'en-GB' : 'fr', { dateStyle: 'long', timeZone: 'UTC' }).format(new Date(run.date));
  const proofs = [
    [t.proofs.lives(lives, count), `lab lives --count ${lives.lives}`],
    [t.proofs.exhaustive(exhaustive, count), 'cargo test --release --package simulator every_power_cut'],
    [t.proofs.faults({ faults: faults.length, campaigns: faults[0].campaigns }, count), `lab faults --campaigns ${faults[0].campaigns}`],
    [t.proofs.kill(kill, count), `lab kill --kills ${kill.kills}`],
    [t.proofs.plug(plug, count), `lab plug --cuts ${plug.cuts}`],
  ];
  // Two significant digits: the machines of GitHub Actions are not all alike.
  const rate = count(Number((lives.lives / lives.seconds).toPrecision(2)));
  return {
    checks: [
      table(t.proofColumns, ['---', '---', '---'], proofs.map(([[what, result], command]) => [what, result, `\`${command}\``])),
      '',
      `${w.source(date)} ${w.rate(rate)}`,
    ].join('\n'),
    faults: table(
      w.faults,
      ['---', '--:', '--:', '--:'],
      faults.map(({ fault, median, worst, steps }) => [t.faults[fault], count(median), count(worst), count(steps)]),
    ),
    speed: [
      table(
        w.speed,
        ['--:', '--:', '--:', '--:'],
        bench.rows.map(({ connections, events_per_second, p50_ms, p99_ms }) => [connections, count(events_per_second), w.ms(p50_ms), w.ms(p99_ms)]),
      ),
      '',
      t.speedNote(bench, count),
    ].join('\n'),
  };
}

let stale = false;
for (const [file, lang] of [['README.md', 'en'], ['README.fr.md', 'fr']]) {
  const path = new URL(file, root);
  const before = readFileSync(path, 'utf8');
  let after = before;
  for (const [name, text] of Object.entries(blocks(lang))) {
    const place = new RegExp(`(<!-- ${name} -->\n)[^]*?(<!-- end of ${name} -->)`);
    if (!place.test(after)) throw new Error(`${file} has no place for ${name}`);
    after = after.replace(place, (_, opening, closing) => `${opening}${text}\n${closing}`);
  }
  if (after === before) continue;
  stale = true;
  if (check) console.error(`${file} does not match data/`);
  else writeFileSync(path, after);
}
if (check && stale) process.exit(1);
