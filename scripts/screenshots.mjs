// Takes pictures of the page in several states: `node scripts/screenshots.mjs FOLDER`.
import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { chromium } from 'playwright-core';
import { serve } from './serve.mjs';

const folder = process.argv[2] ?? 'shots';
const only = process.argv[3];
mkdirSync(folder, { recursive: true });
const server = await serve(5010);
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM });

/** What to do before the picture, by name. */
const states = {
  start: async () => {},
  cut: (page) => page.click('#plug'),
  recovered: async (page) => {
    await page.click('#plug');
    await page.click('#plug');
    for (let step = 0; step < 3; step += 1) await page.click('#next');
  },
  later: async (page) => {
    for (let step = 0; step < 26; step += 1) if (await page.isEnabled('#next')) await page.click('#next');
  },
  broken: async (page) => {
    await page.click('#search');
    await page.waitForSelector('#fault:not([hidden])', { timeout: 60_000 });
    for (let step = 0; step < 90 && (await page.isEnabled('#next')); step += 1) await page.click('#next');
  },
};

for (const [name, width, height] of [['1440', 1440, 1000], ['390', 390, 844]]) {
  for (const [state, prepare] of Object.entries(states)) {
    if (only && !only.split(',').includes(state)) continue;
    const page = await browser.newPage({ viewport: { width, height }, locale: 'fr-FR', reducedMotion: 'reduce' });
    page.on('pageerror', (error) => console.error(state, error.message));
    page.on('console', (message) => message.type() === 'error' && console.error(state, message.text()));
    await page.goto('http://127.0.0.1:5010/relais/');
    await page.waitForSelector('html[data-ready]');
    await prepare(page);
    await page.waitForTimeout(400);
    await page.screenshot({ path: join(folder, `${state}-${name}.png`), fullPage: !process.env.FOLD });
    await page.close();
  }
}
await browser.close();
server.close();
