// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// The home page: a program changed and run, a game played, an order and who
// hears it, the install line, and the page without scripts.
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE ?? 'playwright');
const home = new URL('index.html', process.argv[2]).href;
const browser = await chromium.launch({ headless: true, channel: 'chromium' });
const orders = 'shop: two orders in\nkitchen: one soup\nkitchen: one tea\nwaiter: soup is ready\nwaiter: tea is ready';
const watched = async page => {
  const wrong = [];
  page.on('pageerror', error => wrong.push(error.message));
  page.on('response', response => { if (response.status() >= 400) wrong.push(response.url()); });
  await page.goto(home, { waitUntil: 'networkidle' });
  return wrong;
};
async function desk() {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: new URL(home).origin });
  const page = await context.newPage(), wrong = await watched(page);
  const source = page.locator('#try-source'), output = page.locator('#try-output');
  await page.locator('#try-source:not([readonly])').waitFor();
  assert.equal(await output.innerText(), orders);
  const program = await source.inputValue();
  await source.fill(program.replace('"tea"', '"cake"'));
  await output.filter({ hasText: 'waiter: cake is ready' }).waitFor();
  await source.fill('send Pri');
  await output.filter({ hasText: "expected 'to'" }).waitFor();
  await source.fill(program);
  await output.filter({ hasText: 'waiter: tea is ready' }).waitFor();

  // One order, heard by three files; the third sells out, and a fourth hears that.
  const says = async file => (await page.locator(`.shop-card #${file}`).innerText()).trim();
  await page.locator('#shop').scrollIntoViewIfNeeded();
  await page.locator('.shop-menu button:enabled').first().waitFor();
  const order = dish => page.getByRole('button', { name: `Order ${dish}` }).click();
  await order('soup');
  assert.deepEqual(await Promise.all(['kitchen', 'till', 'stock', 'supplier'].map(says)), ['Cooking: soup', '€6 so far', 'Portions left: 2', 'Deliveries made: 0']);
  await order('tea');
  await order('cake');
  assert.deepEqual(await Promise.all(['kitchen', 'till', 'stock', 'supplier'].map(says)), ['Cooking: cake', '€13 so far', 'Portions left: 3', 'Deliveries made: 1']);
  for (const file of ['kitchen', 'till', 'stock', 'supplier', 'shop']) {
    await page.locator(`.shop-files label.${file}`).click();
    assert.equal(await page.locator('.shop-code:visible').count(), 1);
    assert.ok(await page.locator(`.shop-code.${file}`).isVisible());
  }

  // Three in a column for the page, which takes the middle and then stops X.
  const squares = page.locator('.board button'), said = page.locator('.game p');
  await page.locator('#game').scrollIntoViewIfNeeded();
  await page.locator('.board button:enabled').first().waitFor();
  await squares.nth(0).click();
  assert.deepEqual(await squares.allInnerTexts(), ['X', '', '', '', 'O', '', '', '', '']);
  await squares.nth(1).click();
  assert.equal(await squares.nth(2).innerText(), 'O');
  await squares.nth(3).click();
  assert.equal(await said.innerText(), 'The page wins.');
  assert.equal(await page.locator('.board .won').count(), 3);
  await squares.nth(8).click();
  assert.equal(await squares.nth(8).innerText(), '');
  await page.getByRole('button', { name: 'New game' }).click();
  assert.equal(await said.innerText(), 'Your move.');

  assert.equal(await page.locator('.comparison-chart').count(), 2);
  for (const [system, says] of [['linux', /^curl .*install code$/], ['macos', /CDLVSM_CODE_VERSION=v/], ['windows', /^irm /]]) {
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
async function phone() {
  const context = await browser.newContext({ hasTouch: true, isMobile: true, viewport: { width: 360, height: 800 }, reducedMotion: 'reduce' });
  const page = await context.newPage(), wrong = await watched(page);
  await page.locator('#try-source:not([readonly])').waitFor();
  for (const control of await page.locator('.nav-install, .roads-pick label, .shop-menu button, .board button').all()) assert.ok((await control.boundingBox()).height >= 44);
  assert.equal(await page.locator('#try-source').evaluate(el => getComputedStyle(el).fontSize), '16px');
  await page.locator('.board button:enabled').first().waitFor({ timeout: 100 }).catch(() => {});
  assert.deepEqual(wrong, []);
}
// The visitor's own system is the one shown.
async function systems() {
  for (const [agent, system] of [['X11; Linux x86_64', 'linux'], ['Macintosh; Intel Mac OS X 10_15_7', 'macos'], ['Windows NT 10.0; Win64; x64', 'windows']]) {
    const page = await (await browser.newContext({ userAgent: `Mozilla/5.0 (${agent})` })).newPage();
    await page.goto(home);
    assert.ok(await page.locator(`.system.${system}`).isVisible());
  }
}
async function plain() {
  const page = await (await browser.newContext({ javaScriptEnabled: false })).newPage();
  await page.goto(home);
  assert.match(await page.locator('#try-source').inputValue(), /emit Ordered/);
  assert.equal(await page.locator('#try-output').textContent(), orders);
  assert.match(await page.locator('.play-code').textContent(), /Winning/);
  await page.locator('.shop-files label.stock').click();
  assert.ok(await page.locator('.shop-code.stock').isVisible());
  assert.ok(await page.locator('.system.linux').isVisible());
}
try {
  await Promise.all([desk(), phone(), systems(), plain()]);
  console.log('Home: a changed program and a wrong one, an order four files hear, a game played to its end, the line to install on each system, a phone and no scripts passed');
} finally { await browser.close(); }
