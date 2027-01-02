// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// The home page: a cell put together part by part, bacteria stopped with a gene
// changed (Made with Code), the questions of the Learn page, the race, the install line, a phone, and the page
// without scripts.
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE ?? 'playwright');
const home = new URL('index.html', process.argv[2]).href;
const browser = await chromium.launch({ headless: true, channel: 'chromium' });
const watched = async (page, path = 'index.html') => {
  const wrong = [];
  page.on('pageerror', error => wrong.push(error.message));
  // `drawn` reads the canvas again and again, and the browser says so.
  page.on('console', line => { if (['error', 'warning'].includes(line.type()) && !line.text().includes('willReadFrequently')) wrong.push(line.text()); });
  page.on('response', response => { if (response.status() >= 400) wrong.push(response.url()); });
  await page.goto(new URL(path, home).href);
  return wrong;
};
const desk = async () => {
  const context = await browser.newContext({ viewport: { width: 1440, height: 1000 } });
  await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: new URL(home).origin });
  return context.newPage();
};
const says = (page, text) => page.locator('.pond p', { hasText: text }).waitFor();

// It has a size, and something bright in it.
const drawn = (page, canvas) => page.waitForFunction(name => {
  const seen = document.querySelector(name);
  if (!seen || seen.width < 250) return false;
  const dots = seen.getContext('2d').getImageData(0, 0, seen.width, seen.height).data;
  return dots.some((value, at) => at % 4 === 1 && value > 180);
}, canvas);

// The old program goes a moment after the new one has come.
const alone = page => page.waitForFunction(() => document.querySelectorAll('.pond canvas').length === 1);

// Every part that is linked changes what the cell does, and the line stays.
async function cell() {
  const page = await desk(), wrong = await watched(page);
  await says(page, 'I cannot see yet');
  const links = () => page.locator('.pond-code.pond-file [data-link]:visible').allInnerTexts();
  assert.deepEqual(await links(), []);
  // Whichever one likes, in any order: a tail first, and off again.
  assert.equal(await page.locator('.parts button:enabled').count(), 4);
  await page.locator('.parts [data-part=flagellum]').click();
  await says(page, 'cannot see light yet');
  await alone(page);
  assert.deepEqual((await links()).map(line => line.trim()), ['link "flagellum"']);
  await page.locator('.parts .on[data-part=flagellum]').click();
  await says(page, 'I am a cell');
  await page.locator('.parts [data-part=eyespot]').click();
  await says(page, 'Touch the water');
  await alone(page);
  assert.deepEqual((await links()).map(line => line.trim()), ['link "eyespot"']);
  const water = await page.locator('.pond canvas').boundingBox();
  const touch = (x, y) => page.mouse.click(water.x + x, water.y + y);
  await touch(330, 180);
  await says(page, 'I cannot swim yet');
  for (const [part, next] of [['flagellum', 'cannot eat light yet'], ['chloroplast', 'cannot divide yet'], ['nucleus', 'Now we are 2']]) {
    await page.locator(`.parts [data-part=${part}]`).click();
    await says(page, next);
  }
  assert.equal((await links()).length, 4);
  await alone(page);
  // Taken away again, the first part is the one that is missed.
  await page.locator('.parts .on[data-part=eyespot]').click();
  await says(page, 'cannot see light yet');
  for (const file of ['eyespot', 'flagellum', 'chloroplast', 'nucleus']) {
    await page.locator(`.bench label.${file}`).click();
    assert.equal(await page.locator('.pond-code:visible').count(), 1);
    assert.ok(await page.locator(`.pond-code.${file}`).isVisible());
  }
  await page.getByRole('button', { name: 'Start over' }).click();
  await says(page, 'I cannot see yet');
  // Pressed faster than they can come, they all come.
  for (const part of ['eyespot', 'flagellum', 'chloroplast', 'nucleus']) await page.locator(`.parts [data-part=${part}]`).click();
  await page.waitForFunction(() => document.querySelectorAll('.parts .on').length === 4);
  // The next visit begins with no part and one cell, whatever this one had.
  await page.reload();
  await says(page, 'I cannot see yet');
  assert.equal(await page.locator('.parts .on').count(), 0);
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('home.pond')).cells.length), 1);
  for (const part of ['eyespot', 'flagellum', 'chloroplast', 'nucleus']) await page.locator(`.parts [data-part=${part}]`).click();
  await page.waitForFunction(() => document.querySelectorAll('.parts .on').length === 4);
  // Out of sight, it waits.
  await page.locator('.land-install').scrollIntoViewIfNeeded();
  await page.locator('.pond.unseen').waitFor();
  await page.waitForTimeout(600);
  await page.locator('.pond').scrollIntoViewIfNeeded();
  await drawn(page, '#water');
  await page.locator('#water').click({ position: { x: 300, y: 200 } });
  // A part taken away has it written down where everyone is.
  await page.evaluate(() => localStorage.removeItem('home.pond'));
  await page.locator('.parts .on[data-part=nucleus]').click();
  await says(page, 'I cannot divide yet');
  const swims = JSON.parse(await page.evaluate(() => localStorage.getItem('home.pond'))).cells;
  assert.ok(swims.length && swims.every(one => one.x > 30), 'it was moved while nobody saw it');
  assert.deepEqual(wrong, []);
}

// What Code is: every word of the briefing shows its own panel, and only that.
async function briefing() {
  for (const width of [1440, 390]) {
    const page = await browser.newPage({ viewport: { width, height: 900 } });
    await page.goto(home);
    const words = page.locator('.brief label');
    assert.equal(await words.count(), 13);
    for (let at = 0; at < 13; at++) {
      const word = await words.nth(at).getAttribute('class');
      await words.nth(at).click();
      assert.deepEqual(await page.locator('.brief-panels > div').evaluateAll(all => all.filter(one => getComputedStyle(one).visibility === 'visible').map(one => one.className)), [word]);
    }
    assert.ok(await page.locator('.brief').evaluate(el => el.scrollWidth <= el.clientWidth), `the briefing fits ${width}`);
    await page.locator('.parts button').first().waitFor();
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), width, `the page is wider than ${width}`);
    await page.close();
  }
}

async function bacteria() {
  const page = await desk(), wrong = await watched(page, 'showcase.html');
  await page.locator('.play-box').scrollIntoViewIfNeeded();
  const source = page.locator('#genes-source'), note = page.locator('.genes-note');
  await note.waitFor();
  const own = await source.inputValue();
  await source.fill('Genes => retur');
  await page.locator('.genes-note.failed', { hasText: 'expected' }).waitFor();
  await source.fill(own.replace('0.45', '"all"'));
  await page.locator('.genes-note.failed').waitFor();
  await source.fill(own);
  await page.locator('.genes-note:not(.failed)').waitFor();
  const edits = page.locator('.genes-edits button');
  for (let at = 0; at < 3; at++) {
    await edits.nth(at).click();
    await page.waitForFunction(count => document.querySelectorAll('.genes-edits .on').length === count, at + 1);
  }
  assert.match(await source.inputValue(), /divides_every = 6, resists = 0 \}[^]*speed = 0 \}/);
  await page.locator('#dish-below button', { hasText: 'Start' }).click();
  const dish = await page.locator('#dish').boundingBox(), part = dish.width / 340;
  const done = page.locator('#dish-says', { hasText: 'Cured. Good work' });
  // Over the whole dish, again and again, until nothing is left in it.
  for (let round = 0; round < 6 && !await done.count(); round++)
    for (let y = 30; y < 340; y += 38) for (let x = 30; x < 340; x += 38)
      if ((x - 170) ** 2 + (y - 170) ** 2 < 155 ** 2) await page.mouse.click(dish.x + x * part, dish.y + y * part);
  await done.waitFor();
  await page.locator('.tally', { hasText: 'Cured 1' }).waitFor();
  assert.deepEqual(wrong, []);
  // And on a phone: nothing sideways, and writing does not zoom the page.
  const phone = await browser.newPage({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  await phone.goto(new URL('showcase.html', page.url()).href);
  await phone.locator('#bacteria').scrollIntoViewIfNeeded();
  await phone.locator('.genes-edits').waitFor();
  assert.ok(await phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'the bacteria fit a phone');
  assert.equal(await phone.locator('#genes-source').evaluate(el => getComputedStyle(el).fontSize), '16px');
  await phone.close();
}

// What is right is what the program prints when it is run.
async function questions() {
  const page = await desk(), wrong = await watched(page, 'learn.html');
  await page.locator('#quiz').scrollIntoViewIfNeeded();
  for (const [at, [pick, right, says]] of [[0, '["algae","yeast"]', 'Not in Code'], [2, 'No cells yet.\nStill alive.', 'Right'], [1, 'Back to swimming.\nTwo cells now.', 'That makes 2 of 3']].entries()) {
    await page.locator('.quiz-box h3', { hasText: `Question ${at + 1}` }).waitFor();
    await page.locator('.quiz-answers button').nth(pick).click();
    await page.locator('.quiz-why', { hasText: says }).waitFor();
    assert.equal(await page.locator('.quiz-answers .right').textContent(), right);
    await page.locator('.quiz-why button').click();
  }
  await page.locator('.quiz-box h3', { hasText: 'Question 1' }).waitFor();
  assert.deepEqual(wrong, []);
}

async function race() {
  // Whatever it says, nothing moves.
  for (const width of [1440, 1050, 820, 390, 360]) {
    const page = await browser.newPage({ viewport: { width, height: 900 } });
    await page.goto(home);
    await page.locator('.race-box').scrollIntoViewIfNeeded();
    await drawn(page, '#race');
    await page.evaluate(() => {
      window.places = new Set();
      const look = () => {
        // Where the page puts them: a button that is pointed at rises a little.
        window.places.add([...document.querySelectorAll('.race-box, #race-below button, #race-below p, .race-foot > a')].map(el =>
          [el.offsetLeft, el.offsetTop, el.offsetWidth, el.offsetHeight].join(' ')).join(' | '));
        requestAnimationFrame(look);
      };
      look();
    });
    await page.locator('#race-below button').click();
    await page.locator('#race-below button:disabled', { hasText: 'Racing' }).waitFor();
    await page.locator('#race-below', { hasText: 'Code won. Python is' }).waitFor();
    assert.equal(await page.locator('#race-below .raced').count(), 1);
    await page.locator('#race-below button:enabled', { hasText: 'Again' }).click();
    await page.locator('#race-below', { hasText: 'Off they go' }).waitFor();
    assert.equal(await page.evaluate(() => window.places.size), 1, `it moved at ${width}: ${await page.evaluate(() => [...window.places].join('\n'))}`);
    await page.close();
  }
  const page = await desk(), wrong = await watched(page);
  await page.locator('.race-box').scrollIntoViewIfNeeded();
  await drawn(page, '#race');
  await page.locator('#race-below button').click();
  await page.locator('#race-below', { hasText: 'Code won. Python is' }).waitFor();
  assert.match(await page.locator('.land-race').textContent(), /Code 6\.5 ms.*multiplied by 154/);
  await page.locator('#race-below button', { hasText: 'Again' }).click();
  await page.locator('#race-below', { hasText: 'Off they go' }).waitFor();
  assert.deepEqual(wrong, []);
}

// Each difference shows one thing elsewhere and in Code, and goes back.
async function differences() {
  const page = await desk(), wrong = await watched(page);
  await page.locator('.three-grid').scrollIntoViewIfNeeded();
  const cards = await page.locator('.three-grid article').all();
  assert.equal(cards.length, 6);
  const places = card => card.evaluate(el =>
    [...el.querySelectorAll('pre, .answer, label')].map(one => [one.offsetTop, one.offsetWidth, one.offsetHeight].join(' ')).join('|'));
  for (const card of cards) {
    const answers = card.locator('dd'), before = await places(card);
    assert.ok(!await answers.first().isVisible());
    await card.locator('label', { hasText: 'Run it' }).click();
    assert.ok(await answers.last().isVisible());
    assert.equal(await places(card), before, 'it moved');
    await card.locator('label', { hasText: 'Hide the answer' }).click();
    assert.ok(!await answers.first().isVisible());
  }
  assert.deepEqual(wrong, []);
}

async function install() {
  const page = await desk(), wrong = await watched(page);
  assert.equal(await page.locator('.three-grid article').count(), 6);
  assert.equal(await page.locator('.ideas a').count(), 8);
  for (const [system, says] of [['linux', /^curl .*install\.sh \| sh$/], ['macos', /^curl .*install\.sh \| sh$/], ['windows', /^irm .*iex$/]]) {
    await page.locator(`.systems-box label.${system}`).click();
    assert.equal(await page.locator('.system:visible').count(), 1);
    await page.locator(`.system.${system} button`).click();
    await page.locator(`.system.${system} button`, { hasText: 'Copied' }).waitFor();
    const copied = await page.evaluate(() => navigator.clipboard.readText());
    assert.match(copied, says);
    assert.equal(copied, await page.locator(`#install-${system}`).textContent());
  }
  assert.deepEqual(wrong, []);
}

// Nothing above changes its height while somebody scrolls past it: what they read would jump.
async function steady() {
  await Promise.all([[home, 414], [home, 1280], [new URL('showcase.html', home).href, 414], [new URL('learn.html', home).href, 414]].map(async ([there, width]) => {
    const page = await browser.newPage({ viewport: { width, height: 800 } });
    await page.goto(there);
    const high = () => page.evaluate(() => document.documentElement.scrollHeight);
    const first = await high();
    for (let at = 0; at < first; at += 400) {
      await page.evaluate(top => scrollTo({ top, behavior: 'instant' }), at);
      await page.waitForTimeout(150);
      assert.equal(await high(), first, `${there} at ${width} px is another height at ${at}`);
    }
    await page.close();
  }));
}

async function asked() {
  const page = await desk(), wrong = await watched(page);
  const box = page.locator('.asking'), high = (await box.boundingBox()).height;
  for (const [name, command] of [['right', 'check'], ['happened', 'trace'], ['broke', 'replay'], ['can', 'handlers']]) {
    await box.locator(`label:has([value=${name}])`).click();
    assert.equal(await box.locator('.asked > div:visible').count(), 1);
    assert.match(await box.locator(`.${name} .said figcaption`).textContent(), new RegExp(`code ${command} `));
    assert.equal((await box.boundingBox()).height, high, 'it moved');
  }
  await page.locator('.give button').click();
  await page.locator('.give button', { hasText: 'Copied' }).waitFor();
  assert.match(await page.evaluate(() => navigator.clipboard.readText()), /^Read https:\S+agents\.md first/);
  assert.deepEqual(wrong, []);
}

async function phone() {
  const context = await browser.newContext({ hasTouch: true, isMobile: true, viewport: { width: 360, height: 800 } });
  const page = await context.newPage(), wrong = await watched(page);
  await page.locator('.parts [data-part=eyespot]').tap();
  await says(page, 'Touch the water');
  await alone(page);
  await page.locator('.pond').scrollIntoViewIfNeeded();
  await page.locator('.pond canvas').waitFor();
  const water = await page.locator('.pond canvas').boundingBox();
  await page.touchscreen.tap(water.x + 60, water.y + 80);
  await says(page, 'cannot swim');
  const words = await page.locator('.pond p span').boundingBox();
  assert.ok(words.y + words.height <= (await page.locator('.pond canvas').boundingBox()).y, 'the words are over the water');
  await page.locator('.race-box').scrollIntoViewIfNeeded();
  await page.locator('#race-below button').waitFor();
  for (const control of await page.locator('.roads-pick label, .parts button, #race-below button').all()) assert.ok((await control.boundingBox()).height >= 44);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'the page is wider than the phone');
  // Nothing that is cut off at its side can be scrolled there by accident.
  assert.ok(await page.locator('.bench').evaluate(el => el.scrollWidth <= el.clientWidth));
  assert.deepEqual(wrong, []);
}

// The visitor's own system is the one shown.
async function systems() {
  for (const [agent, system] of [['X11; Linux x86_64', 'linux'], ['Macintosh; Intel Mac OS X 10_15_7', 'macos'], ['Windows NT 10.0; Win64; x64', 'windows']]) {
    const page = await (await browser.newContext({ userAgent: `Mozilla/5.0 (${agent})` })).newPage();
    await page.goto(home);
    await page.locator(`.system.${system}`).waitFor();
  }
}

async function plain() {
  const page = await (await browser.newContext({ javaScriptEnabled: false })).newPage();
  await page.goto(home);
  assert.match(await page.locator('.pond-code.pond-file').textContent(), /emit Light/);
  await page.locator('.bench label.nucleus').click();
  assert.ok(await page.locator('.pond-code.nucleus').isVisible());
  assert.ok(await page.locator('.system.linux').isVisible());
}

try {
  await Promise.all([briefing(), cell(), bacteria(), questions(), race(), differences(), asked(), steady(), install(), phone(), systems(), plain()]);
  console.log('Home: what Code is, a cell built part by part, bacteria and their genes, the questions, the race, what an AI asks, the line to install on each system, a phone and no scripts passed');
} finally { await browser.close(); }
