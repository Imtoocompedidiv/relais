// Writes the measured figures of data/ into both README files. With --check,
// fails if they differ, which is what the integration does.
import { readFileSync, writeFileSync } from 'node:fs';
import { longDate, proofs } from '../web/proofs.js';
import { texts } from '../web/texts.js';

const root = new URL('../', import.meta.url);
const read = (name) => JSON.parse(readFileSync(new URL(`data/${name}.json`, root), 'utf8'));
const data = Object.fromEntries(['bench', 'exhaustive', 'faults', 'kill', 'lives', 'mutants', 'plug', 'run'].map((name) => [name, read(name)]));
const { bench, faults, lives, mutants, run } = data;
const noticed = mutants.caught + mutants.timeout;
const check = process.argv.includes('--check');

const table = (heads, alignments, rows) =>
  [heads, alignments, ...rows].map((cells) => `| ${cells.join(' | ')} |`).join('\n');

const words = {
  en: {
    faults: ['Mistake', 'Lives needed, median', 'at worst', 'Steps of the shortest life'],
    source: (date) => `Figures of the [campaign of ${date}](${run.url}), on machines of GitHub Actions, at commit \`${run.commit}\`.`,
    rate: (rate) => `The simulator lives ${rate} lives per second on the four threads of one of these machines.`,
    mutants: (all, noticed, missed) => `Of the ${all} altered engines that compile, ${noticed} fail a test, or exceed a minute where the sound engine takes a few seconds. The campaign lists the other ${missed}.`,
  },
  fr: {
    faults: ['Erreur', 'Vies nécessaires, médiane', 'au pire', 'Étapes de la vie la plus courte'],
    source: (date) => `Chiffres de la [campagne du ${date}](${run.url}), sur des machines de GitHub Actions, au commit \`${run.commit}\`.`,
    rate: (rate) => `Le simulateur vit ${rate} vies par seconde sur les quatre fils d’exécution d’une de ces machines.`,
    mutants: (all, noticed, missed) => `Sur les ${all} moteurs altérés qui se compilent, ${noticed} échouent à un test, ou dépassent une minute là où le moteur sain prend quelques secondes. La campagne donne la liste des ${missed} autres.`,
  },
};

function blocks(lang) {
  const t = texts[lang];
  const w = words[lang];
  const count = (value) => new Intl.NumberFormat(lang).format(value);
  // Two significant digits: the machines of GitHub Actions are not all alike.
  const rate = count(Number((lives.lives / lives.seconds).toPrecision(2)));
  return {
    checks: [
      table(t.proofColumns, ['---', '---', '---'], proofs(t, data, count).map(([what, result, command]) => [what, result, `\`${command}\``])),
      '',
      `${w.source(longDate(lang, run.date))} ${w.rate(rate)}`,
    ].join('\n'),
    faults: table(
      w.faults,
      ['---', '--:', '--:', '--:'],
      faults.map(({ fault, median, worst, steps }) => [t.faults[fault], count(median), count(worst), count(steps)]),
    ),
    mutants: w.mutants(count(noticed + mutants.missed), count(noticed), count(mutants.missed)),
    speed: [
      table(
        t.speedColumns,
        ['--:', '--:', '--:', '--:'],
        bench.rows.map(({ connections, events_per_second, p50_ms, p99_ms }) => [connections, count(events_per_second), t.ms(p50_ms), t.ms(p99_ms)]),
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
