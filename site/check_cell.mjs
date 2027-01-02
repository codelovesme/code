// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// The microscope, pressed at random: whatever is pressed, how fast, and how
// slowly the programs arrive, the buttons, the count, the file and the cell
// say the same in the end. `check_cell.mjs URL [SEED]` repeats a run.
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE ?? 'playwright');
const home = new URL('index.html', process.argv[2]).href;
const first = Number(process.argv[3] ?? Date.now() % 100000);
const browser = await chromium.launch({ headless: true, channel: 'chromium' });
const parts = ['eyespot', 'flagellum', 'chloroplast', 'nucleus'];
const missing = { flagellum: 'swim yet', eyespot: 'see light yet', chloroplast: 'eat light yet', nucleus: 'divide yet' };

async function run(seed) {
  let at = seed * 7919 + 1;
  const chance = upto => (at = at * 16807 % 2147483647) % upto;
  const page = await (await browser.newContext({ viewport: { width: 1440, height: 1000 } })).newPage();
  const wrong = [], done = [];
  page.on('pageerror', error => wrong.push(error.message));
  page.on('console', line => { if (['error', 'warning'].includes(line.type())) wrong.push(line.text()); });
  await page.route('**/live/pond-*.wasm', async route => { await new Promise(next => setTimeout(next, chance(400))); await route.continue(); });
  await page.goto(home);
  await page.locator('.parts button').first().waitFor();
  // What should be there, as somebody who counts their own presses knows it.
  let there = new Set(), lit = false;
  for (let round = 0; round < 4; round++) {
    for (let turn = 0; turn < 7; turn++) {
      const what = chance(10);
      if (what < 6) {
        // One that is there, or the first that is not.
        const open = parts.filter((part, at) => there.has(part) || parts.slice(0, at).every(one => there.has(one)));
        const part = open[chance(open.length)];
        done.push(part);
        await page.locator(`.parts [data-part=${part}]`).click();
        if (!there.delete(part)) there.add(part);
      } else if (what < 8) {
        done.push('water');
        const water = await page.locator('.pond').boundingBox();
        await page.mouse.click(water.x + 60 + chance(400), water.y + 150 + chance(260));
      } else if (what === 8 && await page.locator('#pond-again button').count()) {
        done.push('again');
        await page.locator('#pond-again button').click();
        there = new Set();
      } else if (what === 9 && turn === 0) {
        done.push('reload');
        await page.reload();
        await page.locator('.parts button').first().waitFor();
        there = new Set();
      }
      await page.waitForTimeout(chance(250));
    }
    await page.waitForFunction(() => !document.querySelector('.parts .coming'), null, { timeout: 15000 });
    await page.waitForTimeout(700);
    const story = `seed ${seed}: ${done.join(' ')}`;
    const kept = await page.evaluate(() => JSON.parse(Object.entries(localStorage).find(([key]) => key.endsWith('home.pond'))[1]).cells.length);
    if (!done.slice(Math.max(done.lastIndexOf('again'), done.lastIndexOf('reload')) + 1).includes('nucleus')) assert.equal(kept, 1, `one cell, ${story}`);
    const on = await page.locator('.parts .on').evaluateAll(all => all.map(one => one.dataset.part));
    assert.deepEqual(new Set(on), there, `the buttons, ${story}`);
    const closed = await page.locator('.parts button:disabled').evaluateAll(all => all.map(one => one.dataset.part));
    assert.deepEqual(closed, parts.filter(part => !there.has(part)).slice(1), `the closed ones, ${story}`);
    assert.equal(await page.locator('.parts-title span').innerText(), `${there.size} of 4 parts`, story);
    const shown = await page.locator('.pond-code [data-link]:visible').evaluateAll(all => all.map(one => one.dataset.link));
    assert.deepEqual(new Set(shown), there, `the file, ${story}`);
    assert.equal(await page.locator('.pond canvas').count(), 1, `one drop of water, ${story}`);
    const said = await page.locator('.pond p strong').innerText(), lacks = parts.find(part => !there.has(part));
    if (/^I cannot/.test(said)) assert.ok(lacks && said.includes(missing[lacks]), `it says "${said}", ${story}`);
    else if (!lacks) assert.match(said, /Hello|I can see|eating|one of us|Now we|only me/, `it says "${said}", ${story}`);
  }
  assert.deepEqual(wrong, [], `seed ${seed}`);
  await page.close();
}

try {
  const ended = await Promise.allSettled([0, 1, 2, 3, 4, 5].map(more => run(first + more)));
  const failed = ended.filter(one => one.reason);
  for (const one of failed) console.error(one.reason.message.slice(0, 700), '\n');
  assert.equal(failed.length, 0, `${failed.length} of ${ended.length} runs failed`);
  console.log(`The cell: 6 runs of presses at random from seed ${first}, and everything said the same after each`);
} finally { await browser.close(); }
