// The page in real browsers, wide and narrow, with the mouse and the keyboard.
// BROWSERS chooses them, CHROMIUM gives the path of a browser already installed.
// PICTURES names a folder that receives a picture of every state looked at.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { after, before, describe, test } from 'node:test';
import * as playwright from 'playwright-core';
import { serve } from '../scripts/serve.mjs';
import { load } from '../web/engine.js';
import { texts } from '../web/texts.js';

const PORT = 5020;
const HOME = `http://127.0.0.1:${PORT}/relais/`;
const axe = await readFile(createRequire(import.meta.url).resolve('axe-core/axe.min.js'), 'utf8');
const names = (process.env.BROWSERS ?? 'chromium,firefox,webkit').split(',');

/** Address of a life in which a broken program loses an event. */
async function brokenLife(name) {
  const engine = await load(await readFile(new URL('../site/relais.wasm', import.meta.url)));
  const fault = engine.faults.indexOf(name);
  const life = engine.hunt(0, 20_000, fault) - 1;
  return `life=${life}&fault=${name}&do=${engine.shorten(life, fault).actions}`;
}

let server;
before(async () => {
  server = await serve(PORT);
});
after(() => server.close());

for (const name of names) {
  describe(name, () => {
    let browser;
    before(async () => {
      browser = await playwright[name].launch({ executablePath: name === 'chromium' ? process.env.CHROMIUM : undefined });
    });
    after(() => browser.close());

    /** Opens the page. Whatever it complains about fails the test. */
    async function open(use, { width = 1440, height = 1000, locale = 'en-GB', hash = '' } = {}) {
      const context = await browser.newContext({ viewport: { width, height }, locale, reducedMotion: 'reduce' });
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror', (error) => errors.push(error.message));
      page.on('console', (message) => message.type() === 'error' && errors.push(message.text()));
      await page.goto(HOME + hash);
      await page.waitForSelector('html[data-ready]');
      await use(page);
      assert.deepEqual(errors, []);
      await context.close();
    }

    /** What the disk keeps, as text, and what the program knows. */
    const platter = (page) => page.locator('#platter').innerText();
    const story = (page) => page.locator('#story').innerText();

    async function check(page, state) {
      const { scroll, wide } = await page.evaluate(() => ({ scroll: document.documentElement.scrollWidth, wide: innerWidth }));
      assert.ok(scroll <= wide, `${state}: the page is ${scroll} px wide in a window of ${wide}`);
      const picture = `${process.env.PICTURES}/${name}-${wide}-${state}.png`;
      if (process.env.PICTURES) await page.screenshot({ path: picture, fullPage: true });
      await page.evaluate(axe);
      const { violations } = await page.evaluate(() => window.axe.run());
      assert.deepEqual(violations.map(({ id, nodes }) => `${id}: ${nodes[0].html}`), [], state);
    }

    test('pulls the plug, looks at the disk, plugs it back in', async () => {
      for (const width of [1440, 390]) {
        await open(async (page) => {
          await check(page, 'alive');
          await page.click('#plug');
          assert.equal(await page.locator('#cache').innerText(), '');
          assert.match(await story(page), /The power goes/);
          await check(page, 'unplugged');

          await page.click('#fate-none');
          assert.match(await story(page), /A is lost/);
          assert.equal(await page.locator('#platter button[aria-pressed="true"]').count(), 0);
          await page.click('#fate-all');
          assert.match(await story(page), /A is on the disk/);
          const saved = await platter(page);
          // One click takes back what one sector had kept.
          await page.locator('#platter button').last().click();
          assert.notEqual(await platter(page), saved);
          await page.click('#fate-all');
          assert.equal(await platter(page), saved);

          await page.click('#plug');
          for (let step = 0; step < 20 && !/ready again/.test(await story(page)); step += 1) await page.click('#next');
          assert.match(await story(page), /A remains to be delivered/);
          await check(page, 'recovered');
        }, { width });
      }
    });

    test('breaks the program, finds the shortest life, then tries it on the sound program', async () => {
      await open(async (page) => {
        await page.getByLabel(texts.fr.faults.AckBeforeSync).check();
        await page.click('#search');
        await page.waitForSelector('#fault:not([hidden])', { timeout: 60_000 });
        assert.match(await page.locator('#fault').innerText(), /Il donne le reçu avant la fin de fsync/);
        const drain = async () => {
          await page.click('#play');
          for (let step = 0; step < 300 && (await page.isEnabled('#next')); step += 1) await page.click('#next');
        };
        await drain();
        assert.match(await story(page), /Promesse rompue/);
        await check(page, 'broken');
        const last = Number(await page.locator('#timeline').inputValue());
        await page.click('#back');
        assert.doesNotMatch(await story(page), /Promesse rompue/);
        assert.equal(Number(await page.locator('#timeline').inputValue()), last - 1);

        await page.click('#next');
        await page.click('#sound');
        await drain();
        assert.match(await story(page), /Tout est arrivé/);
        assert.equal(await page.isHidden('#sound'), true);
      }, { locale: 'fr-FR', width: 390 });
    });

    test('works with the keyboard alone', async () => {
      await open(async (page) => {
        // Safari leaves buttons out of the tab order unless its user asks otherwise.
        await page.focus('#plug');
        await page.keyboard.press('Enter');
        assert.equal(await page.locator('#plug').innerText(), texts.en.plugBack);
        await page.locator('#platter button').first().focus();
        const pressed = await page.evaluate(() => document.activeElement.getAttribute('aria-pressed'));
        await page.keyboard.press('Space');
        assert.notEqual(await page.evaluate(() => document.activeElement.getAttribute('aria-pressed')), pressed);
        await page.focus('#timeline');
        await page.keyboard.press('ArrowLeft');
        assert.equal(await page.locator('#plug').innerText(), texts.en.pull);
      });
    });

    test('gives a link that leads to the same moment, in the language of the visitor', async () => {
      let link;
      let there;
      await open(async (page) => {
        await page.fill('#life', '421');
        await page.press('#life', 'Enter');
        for (let step = 0; step < 9; step += 1) await page.click('#next');
        await page.click('#plug');
        await page.click('#copy');
        await page.waitForFunction(() => location.hash.length > 1);
        link = new URL(page.url()).hash;
        there = await platter(page);
      });
      await open(async (page) => {
        assert.equal(await platter(page), there);
        assert.equal(await page.locator('#life').inputValue(), '421');
        assert.equal(await page.locator('html').getAttribute('lang'), 'en');
        await page.click('[data-language="fr"]');
        assert.equal(await page.locator('html').getAttribute('lang'), 'fr');
        await page.reload();
        await page.waitForSelector('html[data-ready]');
        assert.equal(await page.locator('#plug').innerText(), texts.fr.plugBack);
      }, { hash: link });
    });

    test('follows a link given while it is open, even to a life that breaks a promise', async () => {
      const broken = await brokenLife('AckBeforeSync');
      await open(async (page) => {
        await page.evaluate((hash) => (location.hash = hash), broken);
        await page.waitForSelector('#fault:not([hidden])');
        assert.match(await story(page), /Broken promise/);
        await page.click('#sound');
        await page.click('#play');
        for (let step = 0; step < 300 && (await page.isEnabled('#next')); step += 1) await page.click('#next');
        assert.match(await story(page), /Everything has arrived/);
        assert.equal(await page.locator('#fault-name').innerText(), texts.en.kept);
        await page.click('#leave');
        assert.equal(await page.isHidden('#fault'), true);
      });
    });
  });
}
