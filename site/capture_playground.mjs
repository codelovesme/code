// Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
// The showcase's picture of the playground, from a site built with it.
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE ?? 'playwright');
if (process.argv.length !== 3) throw Error('Usage: capture_playground.mjs SITE_URL (writes app-playground.png)');
const browser = await chromium.launch({ headless: true, channel: 'chromium' });
try {
  const page = await browser.newPage({ viewport: { width: 800, height: 500 }, reducedMotion: 'reduce' });
  await page.goto(new URL('playground.html?example=returned_failure', process.argv[2]).href);
  await page.locator('#output').filter({ hasText: 'Choose a non-zero divisor.' }).waitFor();
  // The two panes and nothing around them, filling the picture.
  await page.addStyleTag({ content: '.pg-grid { position: fixed; inset: 0; z-index: 99; padding: 14px; background: #0c1117; grid-template-columns: 1.75fr 1fr !important; } .pg-workspace .editor-wrap { flex: 1; height: auto; } #playground, main { transform: none; }' });
  await page.screenshot({ path: new URL('app-playground.png', import.meta.url).pathname });
} finally { await browser.close(); }
