import test from 'node:test';
import assert from 'node:assert/strict';
import { snapshotReader } from '../src/lib/polling.js';

test('polling shares reads and a refresh after a write discards the old result', async () => {
  const values = [];
  let reads = 0;
  let finish;
  const refresh = snapshotReader(() => ++reads === 1
    ? new Promise(resolve => { finish = resolve; })
    : Promise.resolve({ mode: 'new' }), value => values.push(value.mode));
  const first = refresh({ periodic: true });
  assert.equal(first, refresh({ periodic: true }));
  const saved = refresh();
  assert.equal(reads, 1);
  finish({ mode: 'old' });
  await saved;
  assert.equal(reads, 2);
  assert.deepEqual(values, ['new']);
  await refresh({ periodic: true });
  assert.deepEqual(values, ['new']);
  await refresh();
  assert.deepEqual(values, ['new', 'new']);
});

test('a late status cannot overwrite a pending action', async () => {
  let busy = false;
  let updates = 0;
  const refresh = snapshotReader(async () => 'stopped', () => updates++, () => !busy);
  const poll = refresh({ periodic: true });
  busy = true;
  await poll;
  assert.equal(updates, 0);
  busy = false;
  await refresh();
  assert.equal(updates, 1);
});
