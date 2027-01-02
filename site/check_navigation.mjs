// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// Real-browser route/legacy-share regression checks. See site/README.md.
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE ?? 'playwright');
const base = new URL(process.argv[2] ?? 'http://127.0.0.1:8955/');
const browser = await chromium.launch({ headless: true, channel: 'chromium' });
const context = await browser.newContext({ reducedMotion: 'reduce' });
const page = await context.newPage();
const errors = [];
page.on('pageerror', error => errors.push(error.message));
const url = path => new URL(path, base).href;
let checks = 0;
async function waitFor(test, label) {
  for (let attempt = 0; attempt < 100; attempt++) {
    if (await test()) return;
    await page.waitForTimeout(100);
  }
  throw Error(label);
}
try {
  for (const file of ['index.html', 'learn.html', 'playground.html', 'docs.html', 'compare.html', 'showcase.html', 'modules.html', 'catalog.html', 'execution.html', 'memory.html', 'learn/quick-start.html', 'learn/first-program.html', 'learn/values.html', 'learn/messages.html', 'learn/small-program.html', 'learn/use-a-module.html', 'learn/errors.html', 'learn/tests.html', 'learn/service.html', 'learn/trace.html']) {
    await page.goto(url(file), { waitUntil: 'networkidle' });
    assert.equal(await page.locator('.site-nav a').count(), 6, file);
    for (const label of ['Why Code', 'Learn', 'Playground', 'Modules', 'Docs']) {
      assert.equal(await page.locator('.site-nav').getByRole('link', { name: label, exact: true }).count(), 1);
    }
    await page.keyboard.press('Tab');
    assert.equal(await page.locator('.skip-link').evaluate(el => el === document.activeElement), true, file);
    await page.keyboard.press('Enter');
    await page.waitForURL('**#main');
    for (const width of [360, 390, 768, 1440]) {
      await page.setViewportSize({ width, height: 900 });
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, `${file} at ${width}px overflows`);
      for (const link of await page.locator('.site-nav .nav-links a').all()) assert.equal(await link.isVisible(), true);
    }
    if (file === 'index.html') assert.equal(await page.locator('.ex-card').count(), 0);
    if (file === 'playground.html') {
      assert.equal(await page.locator('.pg-feature').count(), 4);
      assert.equal(await page.locator('.ex-card').count(), 0);
      assert.equal(await page.locator('#all-examples').getAttribute('open'), null);
    }
    assert.equal(await page.locator('.site-nav a[href*="github.com"]').count(), 0);
    assert.equal(await page.locator('.site-footer').getByRole('link', { name: 'Source on GitHub ↗', exact: true }).getAttribute('href'), 'https://github.com/codelovesme/code');
    const performance = page.locator('.site-nav').getByRole('link', { name: 'Modules', exact: true });
    assert.equal(await performance.getAttribute('href'), file.startsWith('learn/') ? '../catalog.html' : 'catalog.html');
    await performance.focus(); await page.keyboard.press('Enter');
    await page.waitForURL(url('catalog.html'), { waitUntil: 'networkidle' });
    assert.equal(await page.locator('.site-nav [aria-current="page"]').count(), 1);
    assert.equal(await page.locator('.site-nav [aria-current="page"]').innerText(), 'Modules');
    checks++;
  }

  // The list of a page's headings: beside a wide page, behind a button on a narrow one.
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(url('reference/why.html'), { waitUntil: 'networkidle' });
  const list = page.locator('#page-contents');
  assert.equal(await list.isVisible(), true);
  assert.equal(await page.locator('.contents-open').isVisible(), false);
  for (const name of ['A failure is a value', 'Questions', 'How fast is it?']) {
    await list.getByRole('link', { name, exact: true }).click();
    await waitFor(async () => (await list.locator('[aria-current]').innerText()) === name, `${name} is not marked`);
    const top = await page.getByRole('heading', { name, exact: true }).evaluate(el => el.getBoundingClientRect().top);
    assert.ok(top > 60 && top < 300, `${name} is at ${top}`);
  }
  await page.setViewportSize({ width: 390, height: 800 });
  await page.goto(url('reference/why.html'), { waitUntil: 'networkidle' });
  assert.equal(await list.isVisible(), false);
  await page.locator('.contents-open').click();
  assert.equal(await list.isVisible(), true);
  await page.keyboard.press('Escape');
  assert.equal(await list.isVisible(), false);
  await page.locator('.contents-open').click();
  await list.getByRole('link', { name: 'Values are yours', exact: true }).click();
  assert.equal(await list.isVisible(), false);
  assert.equal(await page.getByRole('heading', { name: 'Values are yours' }).isVisible(), true);
  checks++;

  for (const [hash, destination] of Object.entries({
    '#playground': 'playground.html#playground', '#examples': 'playground.html#examples',
    '#packages': 'docs.html#packages', '#features': 'docs.html#features',
    '#built-with-code': 'showcase.html#applications',
  })) {
    for (const entry of ['', 'index.html']) {
      await page.goto(url(entry + hash), { waitUntil: 'networkidle' });
      await page.waitForURL(url(destination));
      checks++;
    }
  }

  const shared = 'link "console" as out\nsend Print { value = "shared 🙂" } to out';
  await page.goto(url('index.html#src=' + encodeURIComponent(shared)), { waitUntil: 'networkidle' });
  await waitFor(async () => (await page.locator('#output').innerText()).includes('shared 🙂'), 'legacy shared program did not run');
  assert.equal(await page.locator('#source').inputValue(), shared);
  checks++;

  const saved = 'link "console" as out\nsend Print { value = "saved draft" } to out';
  await page.locator('#source').fill(saved);
  await page.locator('#run').click();
  await page.goto(url('index.html'), { waitUntil: 'networkidle' });
  await page.goto(url('index.html#playground'), { waitUntil: 'networkidle' });
  await waitFor(async () => (await page.locator('#output').innerText()).includes('saved draft'), 'draft did not survive the route split');
  assert.equal(await page.locator('#source').inputValue(), saved);
  checks++;

  await page.goto(url('learn.html'), { waitUntil: 'networkidle' });
  await page.getByRole('link', { name: 'Try this example' }).click();
  await page.waitForURL('**/playground.html?example=hello_home#playground');
  await waitFor(async () => (await page.locator('#output').innerText()).includes('hello, world'), 'Learn example did not run');
  await page.locator('#source').focus();
  await page.keyboard.press('Escape');
  assert.equal(await page.locator('#run').evaluate(el => el === document.activeElement), true);
  await page.locator('#live').focus();
  await page.keyboard.press('Space');
  assert.equal(await page.locator('#live').isChecked(), true);
  await page.locator('#source').fill('link "console" as out\nsend Print { value = "auto-run" } to out');
  await waitFor(async () => (await page.locator('#output').innerText()).includes('auto-run'), 'auto-run failed');
  await page.locator('#reset').click();
  assert.ok((await page.locator('#source').inputValue()).includes('name = "world"'));
  await page.goBack({ waitUntil: 'networkidle' });
  assert.equal(new URL(page.url()).pathname, new URL('learn.html', base).pathname);
  await page.locator('.site-nav').getByRole('link', { name: 'Docs', exact: true }).click();
  await page.locator('a[href="compare.html"]').first().click();
  assert.ok(page.url().endsWith('/compare.html'));
  await page.locator('.site-nav').getByRole('link', { name: 'Docs', exact: true }).click();
  assert.ok(page.url().endsWith('/docs.html'));
  checks++;

  await page.goto(url('playground.html#examples'), { waitUntil: 'networkidle' });
  const printing = page.getByRole('button', { name: 'Printing', exact: true });
  await printing.focus(); await page.keyboard.press('Enter');
  assert.equal(await page.locator('.chip.active').innerText(), 'Printing');
  await page.locator('.ex-card:visible').first().click();
  await waitFor(async () => !(await page.locator('#run').isDisabled()), 'engine not ready');
  assert.ok((await page.locator('#output').innerText()).length > 0);
  checks++;

  // A need leads to its module, and the search finds one by a handler.
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(url('catalog.html'), { waitUntil: 'networkidle' });
  assert.equal(await page.locator('#catalog-detail h2').innerText(), 'console');
  assert.equal(new URL(page.url()).hash, '');
  await page.locator('.need').getByRole('link', { name: 'json', exact: true }).click();
  await page.locator('#catalog-detail h2').filter({ hasText: /^json$/ }).waitFor();
  assert.equal(new URL(page.url()).hash, '#json');
  await waitFor(async () => page.locator('#catalog').evaluate(el => Math.abs(el.getBoundingClientRect().top) < 200), 'the catalog did not come into view');
  // A README's list of handlers is drawn one by one, and its table as a table.
  assert.equal(await page.locator('.catalog-contract li').first().locator('.contract-takes').innerText(), 'Parse { text, wide_as_text? }');
  assert.equal(await page.locator('.catalog-contract li').first().locator('.contract-answers').innerText(), '→ ParseResult { value }');
  await page.goto(url('catalog.html#math'), { waitUntil: 'networkidle' });
  assert.ok((await page.locator('.catalog-table th').allInnerTexts()).includes('Handler'));
  await page.locator('#catalog-query').fill('Sqrt');
  assert.ok((await page.locator('.catalog-name').allInnerTexts()).includes('math'));
  checks++;

  const blocked = await context.newPage();
  await blocked.route('**/*.wasm', route => route.abort());
  await blocked.goto(url('playground.html'), { waitUntil: 'networkidle' });
  await blocked.locator('#status.err').waitFor();
  assert.equal(await blocked.locator('#status').innerText(), 'failed to load engine');
  assert.equal(await blocked.locator('#run').isDisabled(), true);
  assert.ok((await blocked.locator('#output').innerText()).startsWith('error:'));
  await blocked.close();
  checks++;

  assert.deepEqual(errors, []);
  console.log(`${checks} browser journeys passed; 13 pages checked at 4 viewport widths`);
} finally {
  await browser.close();
}
