import assert from 'node:assert/strict';
import test from 'node:test';
import { coreUiRequirementError } from '../src/lib/core-update-errors.js';

import {
  checkForUpdates,
  checkUIUpdate,
  coreCurrentVersionLabel,
  shouldSurfaceUpdateCheckFailure,
} from '../src/features/updates.js';

test('an unavailable channel does not hide a known installed core version', () => {
  const translate = (key) => key;
  assert.equal(
    coreCurrentVersionLabel({ status: 'unknown', current: '1.10.2' }, translate),
    'v1.10.2',
  );
  assert.equal(
    coreCurrentVersionLabel({ status: 'unknown', current: null }, translate),
    'core_version_unknown',
  );
});

test('a failed endpoint is surfaced when Telegram is installed but has no update', () => {
  assert.equal(shouldSurfaceUpdateCheckFailure({
    hasUIUpdate: false,
    hasCoreUpdate: false,
    hasTelegramUpdate: false,
    uiFailed: false,
    coreFailed: true,
  }), true);
  assert.equal(shouldSurfaceUpdateCheckFailure({
    hasUIUpdate: false,
    hasCoreUpdate: false,
    hasTelegramUpdate: true,
    uiFailed: false,
    coreFailed: true,
  }), false);
});

test('a core compatibility requirement is shown even if the UI updater is unavailable', () => {
  assert.equal(shouldSurfaceUpdateCheckFailure({
    hasUIUpdate: false,
    hasCoreUpdate: false,
    hasTelegramUpdate: false,
    coreRequiresUiUpdate: true,
    uiFailed: true,
    coreFailed: false,
  }), false);
  assert.equal(coreCurrentVersionLabel({ status: 'requires_ui_update', current: '1.10.4' }), 'v1.10.4');
  assert.equal(coreCurrentVersionLabel({ status: 'requires_ui_update', current: null }, key => key), 'core_not_installed');
  assert.match(coreUiRequirementError(new Error('core_requires_ui_update:26.12.1')), /26\.12\.1/);
  assert.equal(coreUiRequirementError('networking failed'), null);
});

test('a tunnel update is shown even if a separate update endpoint fails', () => {
  assert.equal(shouldSurfaceUpdateCheckFailure({ hasTunnelUpdate: true, coreFailed: true }), false);
});

test('background update checks never resolve or use the built-in proxy', async () => {
  const updaterCalls = [];
  const invokeCalls = [];
  const warnings = [];
  const originalWarn = console.warn;
  globalThis.document = { getElementById: () => null };
  globalThis.window = {
    __TAURI__: {
      updater: {
        check: async (options) => {
          updaterCalls.push(options);
          throw new Error('offline');
        },
      },
      core: {
        invoke: async (command, args) => {
          invokeCalls.push({ command, args });
          if (command === 'get_ui_version_cmd') return '26.9.5';
          if (command === 'get_local_version_cmd') return '1.10.2';
          if (command === 'get_core_update_info') throw new Error('offline');
          if (command === 'get_telegram_status') return { installed: false };
          if (command === 'check_tunnel_updates') return { warp: null, wiresock: null };
          if (command === 'get_update_proxy') throw new Error('background check requested proxy');
          throw new Error(`Unexpected command: ${command}`);
        },
      },
    },
  };

  console.warn = (...args) => warnings.push(args);
  try {
    await checkForUpdates(false);
  } finally {
    console.warn = originalWarn;
  }

  assert.equal(warnings.length, 1);
  assert.deepEqual(updaterCalls, [undefined]);
  assert.deepEqual(invokeCalls, [
    { command: 'get_ui_version_cmd', args: undefined },
    { command: 'get_local_version_cmd', args: undefined },
    { command: 'get_core_update_info', args: { useProxy: false, customProxy: null } },
    { command: 'get_telegram_status', args: undefined },
    { command: 'check_tunnel_updates', args: { checkWarp: true, checkWiresock: true } },
  ]);
});

test('the built-in proxy is resolved only for an explicit proxy retry', async () => {
  const updaterCalls = [];
  const invokeCalls = [];
  globalThis.window = {
    __TAURI__: {
      updater: {
        check: async (options) => {
          updaterCalls.push(options);
          return null;
        },
      },
      core: {
        invoke: async (command) => {
          invokeCalls.push(command);
          assert.equal(command, 'get_update_proxy');
          return 'socks5://project-proxy.invalid:1080';
        },
      },
    },
  };

  await checkUIUpdate(true);

  assert.deepEqual(invokeCalls, ['get_update_proxy']);
  assert.deepEqual(updaterCalls, [{ proxy: 'socks5://project-proxy.invalid:1080' }]);
});

test('a user-supplied proxy does not resolve the built-in proxy', async () => {
  const updaterCalls = [];
  globalThis.window = {
    __TAURI__: {
      updater: {
        check: async (options) => {
          updaterCalls.push(options);
          return null;
        },
      },
      core: {
        invoke: async () => {
          throw new Error('custom proxy retry requested built-in proxy');
        },
      },
    },
  };

  await checkUIUpdate(true, 'http://user-proxy.invalid:8080');

  assert.deepEqual(updaterCalls, [{ proxy: 'http://user-proxy.invalid:8080' }]);
});
