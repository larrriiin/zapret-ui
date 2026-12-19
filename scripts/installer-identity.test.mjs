import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const config = JSON.parse(await readFile(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'));
const hooks = await readFile(new URL('../installer/branding.nsh', import.meta.url), 'utf8');

test('renaming the product preserves the legacy Windows installation identity', () => {
  assert.equal(config.productName, 'ZAPRET UI');
  assert.equal(config.identifier, 'com.alexx.zapret-ui');
  assert.equal(config.bundle.publisher, 'larrriiin');
  assert.equal(config.bundle.windows.wix.upgradeCode, '81d7cfed-6c74-57ea-84fb-1d129cb455c4');
  assert.match(hooks, /!macro NSIS_HOOK_PREINSTALL/);
  assert.match(hooks, /Uninstall\\ZAPRET/);
  assert.match(hooks, /StrCpy \$INSTDIR "\$R0"/);
  assert.match(hooks, /!macro NSIS_HOOK_POSTINSTALL/);
});

test('changing the publisher keeps the old installer location in the selected scope', () => {
  const preinstall = hooks.split('!macro NSIS_HOOK_PREINSTALL')[1].split('!macroend')[0];
  const postinstall = hooks.split('!macro NSIS_HOOK_POSTINSTALL')[1].split('!macroend')[0];
  const currentKey = 'ReadRegStr $R0 SHCTX "Software\\${MANUFACTURER}\\${PRODUCTNAME}" ""';
  const oldKey = 'ReadRegStr $R0 SHCTX "Software\\alexx\\${PRODUCTNAME}" ""';
  assert.ok(preinstall.includes(currentKey));
  assert.ok(preinstall.includes(oldKey));
  assert.ok(preinstall.indexOf(currentKey) < preinstall.indexOf(oldKey));
  assert.match(preinstall, /StrCpy \$INSTDIR "\$R0"\s+SetOutPath "\$INSTDIR"/);
  assert.ok(postinstall.includes('DeleteRegValue SHCTX "Software\\alexx\\${PRODUCTNAME}" ""'));
});
