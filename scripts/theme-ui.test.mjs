import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile, mkdir } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
import { chromium } from 'playwright-core';
import { contrast, customTokens, ink, parseThemeFile, serializeTheme, windowsColors } from '../src/features/theme-palette.js';

const sample = { name: 'Evening', colors: { primary:'#b5abff', secondary:'#ffca85', background:'#15171c', panel:'#282d38', text:'#f5f5f5' } };
test('theme export is versioned, complete and validated', () => {
  assert.deepEqual(parseThemeFile(serializeTheme(sample)), sample);
  assert.throws(() => parseThemeFile('{"format":"zapret-ui-theme","version":2}'));
  assert.throws(() => parseThemeFile(serializeTheme(sample).replace('#b5abff', 'url(evil)')));
  assert.equal(ink('#ffffff'), '#000000');
  assert.equal(ink('#000000'), '#ffffff');
  const tokens = customTokens(sample.colors);
  assert.equal(tokens.secondary, sample.colors.secondary);
  assert.ok(contrast(tokens.secondary, tokens['on-secondary']) >= 4.5);
  assert.equal(windowsColors({}), null);
});

test('theme UI: Windows colors, secondary accent, create/edit/import/export/persistence/delete', { timeout: 90000 }, async () => {
  const fixture = fileURLToPath(new URL('./fixtures/theme-ui.js', import.meta.url)).replaceAll('\\', '/');
  let nativePreferences = null;
  const server = await createServer({ server: { port: 0 }, plugins: [{ name: 'theme-ui', configureServer(server) {
    server.middlewares.use(async (req, res, next) => {
      if (req.url === '/theme-preferences-test') {
        if (req.method === 'POST') {
          let body = '';
          for await (const chunk of req) body += chunk;
          nativePreferences = JSON.parse(body);
        }
        res.setHeader('Content-Type', 'application/json'); res.end(JSON.stringify(nativePreferences));
        return;
      }
      if (!req.url?.startsWith('/theme-test.html')) return next();
      try {
        const html = (await readFile(new URL('../src/index.html', import.meta.url), 'utf8')).replace('src="/main.js"', `src="/@fs/${fixture}"`);
        res.setHeader('Content-Type','text/html'); res.end(await server.transformIndexHtml(req.url, html));
      } catch (e) { next(e); }
    });
  } }] });
  let browser;
  try {
    await server.listen();
    browser = await chromium.launch({ channel: process.env.PLAYWRIGHT_CHANNEL || 'msedge', headless:true });
    await mkdir('src-tauri/target/theme-qa', {recursive:true});
    const context = await browser.newContext({ viewport:{width:900,height:750}, reducedMotion:'reduce' });
    const page = await context.newPage();
    const errors = []; page.on('pageerror', e => errors.push(String(e)));
    const token = name => page.evaluate(name => getComputedStyle(document.documentElement).getPropertyValue('--color-'+name).trim(), name);
    await page.goto(`http://127.0.0.1:${server.config.server.port}/theme-test.html?lang=ru`);
    await page.locator('#theme-create').waitFor();
    assert.equal(nativePreferences.preference, 'graphite'); // migrate legacy cache
    await page.locator('#theme-secondary-color').fill('#ffca85');
    assert.equal(await token('secondary'), '#ffca85');
    await page.waitForFunction(async () => (await (await fetch('/theme-preferences-test')).json()).secondaryAccents.graphite === '#ffca85');
    await page.reload();
    await page.waitForFunction(() => getComputedStyle(document.documentElement).getPropertyValue('--color-secondary').trim() === '#ffca85');
    await page.locator('#theme-secondary-reset').click();
    assert.equal(await token('secondary'), '#88d4bc');
    await page.locator('input[name="theme-pref"][value="system"]').check();
    await page.waitForFunction(() => getComputedStyle(document.documentElement).getPropertyValue('--color-background').trim() === '#000000');
    assert.equal(await token('primary'), '#4394e5');
    assert.equal(await token('secondary'), '#77b9fd');
    assert.equal(await page.locator('#builtin-accent-settings').isVisible(), false);
    await page.evaluate(() => {
      window.systemPalette = { ...window.systemPalette, background:'#ffffff', foreground:'#000000' };
      window.dispatchEvent(new Event('focus'));
    });
    await page.waitForFunction(() => getComputedStyle(document.documentElement).getPropertyValue('--color-background').trim() === '#ffffff');
    await page.locator('input[name="theme-pref"][value="light"]').check();
    assert.equal(await token('secondary'), '#006b82');
    await page.locator('input[name="accent-pref"][value="blue"]').check();
    await page.locator('#theme-secondary-color').fill('#aabbcc');
    await page.locator('#theme-create').click();
    await page.locator('#theme-name').fill(sample.name);
    await page.locator('#theme-hex-primary').fill('bad');
    assert.equal(await page.locator('#theme-editor-save').isDisabled(), true);
    assert.equal(await page.locator('#theme-hex-primary').getAttribute('aria-invalid'), 'true');
    for (const [field, value] of Object.entries(sample.colors)) await page.locator('#theme-hex-'+field).fill(value);
    await page.waitForFunction(() => getComputedStyle(document.getElementById('theme-editor-preview')).backgroundColor === 'rgb(21, 23, 28)');
    await page.screenshot({path:'src-tauri/target/theme-qa/editor.png'});
    await page.locator('#theme-editor-save').click();
    await page.waitForFunction(() => document.documentElement.dataset.themePreference === 'custom');
    assert.equal(await token('primary'), sample.colors.primary);
    assert.equal(await token('secondary'), sample.colors.secondary);
    assert.equal(await token('background'), sample.colors.background);
    await page.waitForFunction(async () => (await (await fetch('/theme-preferences-test')).json()).preference.startsWith('custom:'));
    // New browser context = no WebView localStorage from the previous process.
    const fresh = await browser.newContext({ viewport:{width:900,height:750}, reducedMotion:'reduce' });
    try {
      const restarted = await fresh.newPage();
      await restarted.goto(`http://127.0.0.1:${server.config.server.port}/theme-test.html?lang=ru`);
      await restarted.locator('#theme-create').waitFor();
      assert.equal(await restarted.locator('html').getAttribute('data-theme-preference'), 'custom');
      assert.match(await restarted.locator('#theme-custom-list').textContent(), /Evening/);
      assert.equal(await restarted.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--color-secondary').trim()), sample.colors.secondary);
      await restarted.locator('input[name="theme-pref"][value="light"]').check();
      assert.equal(await restarted.locator('input[name="accent-pref"][value="blue"]').isChecked(), true);
      assert.equal(await restarted.locator('#theme-secondary-color').inputValue(), '#aabbcc');
      await restarted.waitForFunction(async () => (await (await fetch('/theme-preferences-test')).json()).preference === 'light');
      await restarted.evaluate(() => localStorage.clear());
      await restarted.reload();
      await restarted.locator('#theme-create').waitFor();
      assert.equal(await restarted.locator('html').getAttribute('data-theme-preference'), 'light');
      assert.equal(await restarted.locator('#theme-secondary-color').inputValue(), '#aabbcc');
      await restarted.locator('input[name="theme-pref"][value="system"]').check();
      await restarted.waitForFunction(async () => (await (await fetch('/theme-preferences-test')).json()).preference === 'system');
      await restarted.evaluate(() => localStorage.clear());
      await restarted.reload();
      await restarted.locator('#theme-create').waitFor();
      assert.equal(await restarted.locator('html').getAttribute('data-theme-preference'), 'system');
      await restarted.locator('input[name="theme-pref"][value^="custom:"]').check();
      await restarted.waitForFunction(async () => (await (await fetch('/theme-preferences-test')).json()).preference.startsWith('custom:'));
    } finally { await fresh.close(); }
    await page.screenshot({path:'src-tauri/target/theme-qa/custom.png'});
    const trayContext = await browser.newContext();
    const tray = await trayContext.newPage();
    await tray.setViewportSize({ width:272, height:264 });
    await tray.addInitScript(() => {
      window.__TAURI__ = {
        core: { invoke: async command => command === 'load_appearance_preferences' ? (await fetch('/theme-preferences-test')).json() : ({}) },
        event: { listen: async () => () => {} },
        window: { getCurrentWindow: () => ({}) },
      };
    });
    await tray.goto(`http://127.0.0.1:${server.config.server.port}/tray.html`);
    await tray.waitForFunction(() => getComputedStyle(document.documentElement).getPropertyValue('--color-secondary').trim() === '#ffca85');
    await trayContext.close();
    await page.reload();
    await page.waitForFunction(() => document.documentElement.dataset.themePreference === 'custom');
    assert.equal(await token('secondary'), sample.colors.secondary);
    const row = page.locator('#theme-custom-list .ui-list-row').first();
    await row.locator('button').nth(1).click();
    assert.deepEqual(parseThemeFile(await page.evaluate(() => window.exportedTheme)), sample);
    await row.locator('button').first().click();
    await page.locator('#theme-name').fill('Evening edited');
    await page.locator('#theme-editor-cancel').click();
    assert.match(await row.textContent(), /Evening/);
    await row.locator('button').first().click();
    await page.locator('#theme-name').fill('Evening edited');
    await page.locator('#theme-hex-secondary').fill('#abcdef');
    await page.locator('#theme-editor-save').click();
    assert.equal(await token('secondary'), '#abcdef');
    await page.evaluate(content => { window.importedTheme = content; }, serializeTheme(sample));
    await page.locator('#theme-import').click();
    await page.waitForFunction(() => document.querySelectorAll('#theme-custom-list .ui-list-row').length === 2);
    assert.equal(await token('secondary'), sample.colors.secondary);
    await page.evaluate(() => { window.importedTheme = '{"version":99}'; });
    await page.locator('#theme-import').click();
    await page.locator('#theme-custom-status.text-error-dim').waitFor();
    assert.equal(await page.locator('#theme-custom-list .ui-list-row').count(),2);
    await page.locator('#theme-custom-list .ui-list-row').last().locator('button').last().click();
    await page.locator('#theme-delete-confirm').click();
    assert.equal(await page.locator('#theme-custom-list .ui-list-row').count(),1);
    assert.equal(await page.locator('html').getAttribute('data-theme'), 'zapret');
    // The setup wizard moves the same appearance controls into its native dialog.
    await page.evaluate(() => {
      document.getElementById('setup-appearance').append(document.querySelector('.theme-settings'));
      document.getElementById('setup-dialog').showModal();
    });
    await page.locator('#theme-create').click();
    await page.locator('#theme-editor[open]').waitFor();
    await page.locator('#theme-name').fill('Setup preview');
    await page.locator('#theme-editor-save').click();
    assert.equal(await page.locator('#setup-dialog[open]').count(), 1);
    assert.equal(await page.locator('html').getAttribute('data-theme-preference'), 'custom');
    assert.deepEqual(errors, []);
    await context.close();
  } finally { await browser?.close(); await server.close(); }
});
