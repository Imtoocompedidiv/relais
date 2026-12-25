// Takes the pictures of the README files. CHROMIUM gives the path of a browser
// already installed.
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright-core';
import { serve } from './serve.mjs';

const PORT = 5010;
/** The plug is out while order A was being written: two sectors out of five were saved. */
const MOMENT = 'life=7&do=s1~q0.1~d~x0.2a.1.0';

const server = await serve(PORT);
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM });
for (const [lang, locale] of [['en', 'en-GB'], ['fr', 'fr-FR']]) {
  const page = await browser.newPage({ viewport: { width: 1440, height: 1200 }, locale, reducedMotion: 'reduce', deviceScaleFactor: 1.5 });
  await page.goto(`http://127.0.0.1:${PORT}/relais/#${MOMENT}`);
  await page.waitForSelector('html[data-ready]');
  await page.evaluate(() => document.fonts.ready);
  const { y, height } = await page.locator('.scene').boundingBox();
  await page.screenshot({
    path: fileURLToPath(new URL(`../docs/cut-${lang}.png`, import.meta.url)),
    fullPage: true,
    clip: { x: 0, y: 0, width: 1440, height: y + height + 12 },
  });
  await page.close();
}
await browser.close();
server.close();
