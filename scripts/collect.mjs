// Takes the figures of a campaign: `node scripts/collect.mjs RUN`, where RUN is
// the number that GitHub Actions gives to the run. Needs the `gh` command.
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const run = process.argv[2];
const folder = mkdtempSync(join(tmpdir(), 'relais-'));
const data = new URL('../data/', import.meta.url);
const gh = (...options) => execFileSync('gh', options, { encoding: 'utf8' });
const read = (...path) => readFileSync(join(folder, ...path), 'utf8');
const write = (name, value) => writeFileSync(new URL(name, data), `${JSON.stringify(value, null, 2)}\n`);

const { headSha, createdAt, url } = JSON.parse(gh('run', 'view', run, '--json', 'headSha,createdAt,url'));
gh('run', 'download', run, '--dir', folder);

// The parts add up, except for what describes the machine of each.
const parts = [0, 1, 2, 3].map((part) => JSON.parse(read(`lives-${part}`, 'lives.json')));
const total = Object.fromEntries(Object.keys(parts[0]).map((key) => [key, parts.reduce((sum, part) => sum + part[key], 0)]));
write('lives.json', { ...total, seconds: Math.round(total.seconds), threads: parts[0].threads });

for (const name of ['faults', 'kill', 'plug', 'bench']) copyFileSync(join(folder, 'ordeal', `${name}.json`), new URL(`${name}.json`, data));

const mutants = Object.fromEntries(
  ['caught', 'missed', 'timeout', 'unviable'].map((outcome) => {
    const lines = [0, 1, 2, 3, 4, 5, 6, 7].flatMap((part) => read(`mutants-${part}`, `${outcome}.txt`).split('\n'));
    return [outcome, lines.filter(Boolean).length];
  }),
);
write('mutants.json', mutants);
write('run.json', { date: createdAt.slice(0, 10), commit: headSha.slice(0, 7), url });
rmSync(folder, { recursive: true });
