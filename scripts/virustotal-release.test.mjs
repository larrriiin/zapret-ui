import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, writeFile, mkdir, rm, readFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { createHash } from 'node:crypto';
import { createClient, scanInstaller, securityNotes, scanRelease } from './virustotal-release.mjs';

const hash = value => createHash('sha256').update(value).digest('hex');
const json = (data, status = 200, headers = {}) => new Response(JSON.stringify(data), { status, headers });
const completed = sha256 => ({ data: { attributes: { status: 'completed' } }, meta: { file_info: { sha256 } } });
async function temporary(t) {
  const dir = await mkdtemp(path.join(tmpdir(), 'zapret-vt-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}

test('bilingual notes distinguish both installers and preserve handwritten notes on reruns', () => {
  const reports = ['EXE', 'MSI'].map(kind => ({ kind, sha256: hash(kind), url: `https://www.virustotal.com/gui/file/${hash(kind)}` }));
  const original = 'Release notes\n\n### Fixes\n- Keep this';
  const notes = securityNotes(original, reports, 'larrriiin/zapret-ui');
  assert.ok(notes.startsWith(original));
  for (const heading of ['### Безопасность', '### Security']) assert.ok(notes.includes(heading));
  for (const kind of ['EXE', 'MSI']) assert.ok(notes.includes(`(${kind}):** \`${hash(kind)}\``));
  assert.equal(securityNotes(notes, reports, 'larrriiin/zapret-ui'), notes);
  assert.throws(() => securityNotes('<!-- zapret-virustotal:start -->', reports, 'a/b'), /incomplete/);
});

test('public API calls are spaced and 429 retries back off without exposing the key', async () => {
  let clock = 0;
  const calls = [];
  const client = createClient('secret', { now: () => clock, wait: async ms => { clock += ms; },
    fetchImpl: async (_, options) => {
      calls.push(clock);
      assert.equal(options.headers['x-apikey'], 'secret');
      assert.equal(options.redirect, 'error');
      return calls.length === 2 ? json({}, 429, { 'retry-after': '80' }) : json({ ok: true });
    } });
  await client('https://www.virustotal.com/api/v3/files');
  await client('https://www.virustotal.com/api/v3/files');
  assert.deepEqual(calls, [0, 16000, 96000]);
  await assert.rejects(client('https://evil.test/upload'), /unexpected upload URL/);
  assert.throws(() => createClient(''), /VIRUSTOTAL_API_KEY/);
  const fail = createClient('secret', { wait: async () => {}, fetchImpl: async () => json({ key: 'secret' }, 401) });
  await assert.rejects(fail('https://www.virustotal.com/api/v3/files'), error => /401/.test(error.message) && !error.message.includes('secret'));
});

test('upload waits for completion and checks SHA-256; pending and mismatched results fail', async t => {
  const file = path.join(await temporary(t), 'setup.exe');
  await writeFile(file, 'installer');
  let calls = 0;
  const request = async (url, options) => {
    calls++;
    if (options?.method === 'POST') {
      assert.equal(await options.body.get('file').text(), 'installer');
      return { data: { type: 'analysis', id: 'analysis/id' } };
    }
    assert.ok(url.endsWith('/analyses/analysis%2Fid'));
    return calls === 2 ? { data: { attributes: { status: 'queued' } } } : completed(hash('installer'));
  };
  const report = await scanInstaller(file, request, { wait: async () => {} });
  assert.equal(report.sha256, hash('installer'));
  assert.equal(calls, 3);
  await assert.rejects(scanInstaller(file, async (_, options) => options ? { data: { type: 'analysis', id: 'id' } } : completed(hash('wrong')), { wait: async () => {} }), /does not match/);
  await assert.rejects(scanInstaller(file, async (_, options) => options ? { data: { type: 'analysis', id: 'id' } } : { data: { attributes: { status: 'queued' } } }, { wait: async () => {}, maxPolls: 2 }), /pending/);
});

test('large installers use the dedicated upload URL', async t => {
  const file = path.join(await temporary(t), 'large.msi');
  const bytes = Buffer.alloc(32 * 1024 * 1024 + 1, 1);
  await writeFile(file, bytes);
  const calls = [];
  await scanInstaller(file, async (url, options) => {
    calls.push(url);
    if (url.endsWith('upload_url')) return { data: 'https://www.virustotal.com/upload/one-use' };
    if (options?.method === 'POST') return { data: { type: 'analysis', id: 'large' } };
    return completed(hash(bytes));
  }, { wait: async () => {} });
  assert.ok(calls[0].endsWith('/files/upload_url'));
  assert.equal(calls[1], 'https://www.virustotal.com/upload/one-use');
});

test('uses the returned analysis self link and preserves Base64 padding in the fallback URL', async t => {
  const file = path.join(await temporary(t), 'setup.exe');
  await writeFile(file, 'installer');
  // A padded analysis ID from the VirusTotal API documentation, not a file hash.
  const id = 'NjY0MjRlOTFjMDIyYTkyNWM0NjU2NWQzYWNlMzFmZmI6MTQ3NTA0ODI3Nw==';
  const rawUrl = `https://www.virustotal.com/api/v3/analyses/${id}`;
  const encodedUrl = `https://www.virustotal.com/api/v3/analyses/${encodeURIComponent(id)}`;
  for (const self of [undefined, rawUrl, encodedUrl]) {
    const messages = [];
    const calls = [];
    const request = async (url, options) => {
      calls.push(url);
      if (options?.method === 'POST') return { data: { type: 'analysis', id,
        ...(self ? { links: { self } } : {}) } };
      assert.equal(url, self || rawUrl);
      return completed(hash('installer'));
    };
    await scanInstaller(file, request, { wait: async () => {}, onProgress: message => messages.push(message) });
    assert.equal(calls.length, 2);
    assert.ok(messages[0].includes(self || rawUrl));
    assert.ok(messages[0].includes(hash('installer')));
  }
});

test('rejects wrong response types, invalid IDs, and analysis links outside the exact returned resource', async t => {
  const file = path.join(await temporary(t), 'setup.exe');
  await writeFile(file, 'installer');
  const invalid = [
    { type: 'file', id: hash('installer') }, { id: 'id' },
    ...['', '../files', 'id?query=secret', 'id\n'].map(id => ({ type: 'analysis', id })),
    ...['https://evil.test/api/v3/analyses/id',
      'http://www.virustotal.com/api/v3/analyses/id',
      'https://www.virustotal.com/api/v3/files/id',
      'https://www.virustotal.com/api/v3/analyses/different',
      'https://www.virustotal.com/api/v3/analyses/id?key=secret',
      'https://secret@www.virustotal.com/api/v3/analyses/id',
      'https://www.virustotal.com/api/v3/analyses/%zz',
      '/api/v3/analyses/id'].map(self => ({ type: 'analysis', id: 'id', links: { self } })),
  ];
  for (const data of invalid) {
    let calls = 0;
    const messages = [];
    await assert.rejects(scanInstaller(file, async () => {
      calls++;
      return { data };
    }, { wait: async () => {}, onProgress: message => messages.push(message) }), /analysis/);
    assert.equal(calls, 1);
    assert.equal(messages.length, 0);
  }
});

test('new analysis can be temporarily unavailable without uploading the installer again', async t => {
  const file = path.join(await temporary(t), 'setup.exe');
  await writeFile(file, 'installer');
  const statuses = [json({ error: { code: 'NotFoundError' } }, 404),
    json({ error: { code: 'NotAvailableYet' } }, 400),
    json({ data: { attributes: { status: 'queued' } } }), json(completed(hash('installer')))];
  let uploads = 0;
  let polls = 0;
  const waits = [];
  const client = createClient('secret', { wait: async () => {}, fetchImpl: async (_, options) => {
    if (options.method === 'POST') {
      uploads++;
      return json({ data: { type: 'analysis', id: 'new-analysis' } });
    }
    return statuses[polls++];
  } });
  const report = await scanInstaller(file, client, { wait: async ms => waits.push(ms), maxPolls: 4 });
  assert.equal(report.sha256, hash('installer'));
  assert.equal(uploads, 1);
  assert.equal(polls, 4);
  assert.deepEqual(waits, [30000, 30000, 30000, 30000]);
});

test('persistent missing analyses fail within the polling budget with an accurate diagnostic', async t => {
  const file = path.join(await temporary(t), 'setup.exe');
  await writeFile(file, 'installer');
  let uploads = 0;
  let polls = 0;
  const client = createClient('secret', { wait: async () => {}, fetchImpl: async (_, options) => {
    if (options.method === 'POST') {
      uploads++;
      return json({ data: { type: 'analysis', id: 'missing' } });
    }
    polls++;
    return json({ error: { code: 'NotFoundError' } }, 404);
  } });
  await assert.rejects(scanInstaller(file, client, { wait: async () => {}, maxPolls: 3 }),
    /accepted.*analysis remained unavailable.*HTTP 404, NotFoundError/);
  assert.equal(uploads, 1);
  assert.equal(polls, 3);
});

test('upload errors and permanent analysis errors fail immediately without exposing API response details', async t => {
  const file = path.join(await temporary(t), 'setup.exe');
  await writeFile(file, 'installer');
  for (const [stage, status, code] of [['upload', 404, 'NotFoundError'],
    ['analysis', 401, 'WrongCredentialsError'], ['analysis', 403, 'ForbiddenError'],
    ['analysis', 400, 'InvalidArgumentError'], ['analysis', 400, 'secret-response']]) {
    let calls = 0;
    const client = createClient('secret', { wait: async () => {}, fetchImpl: async (_, options) => {
      calls++;
      if (stage === 'analysis' && options.method === 'POST') return json({ data: { type: 'analysis', id: 'id' } });
      return json({ error: { code, message: 'secret-response https://www.virustotal.com/upload/private-token' } }, status);
    } });
    await assert.rejects(scanInstaller(file, client, { wait: async () => {} }), error => {
      assert.equal(error.status, status);
      assert.match(error.message, new RegExp(`${stage === 'upload' ? 'installer upload' : 'analysis lookup'} failed`));
      assert.ok(!error.message.includes('secret'));
      assert.ok(!error.message.includes('private-token'));
      if (status === 404) assert.ok(!error.message.includes('API key'));
      return true;
    });
    assert.equal(calls, stage === 'upload' ? 1 : 2);
  }
});

test('release integration scans exact bundles, checks published digests, then edits notes once', async t => {
  const dir = await temporary(t);
  const assets = [];
  for (const [folder, name] of [['nsis', 'ZAPRET UI_1.2.3_x64-setup.exe'], ['msi', 'ZAPRET UI_1.2.3_x64_en-US.msi']]) {
    await mkdir(path.join(dir, folder));
    await writeFile(path.join(dir, folder, name), name);
    assets.push({ name: name.replaceAll(' ', '.'), digest: `sha256:${hash(name)}` });
  }
  let lastHash;
  let edits = [];
  const options = { apiKey: 'secret', version: '1.2.3', releaseId: 42, bundleDirectory: dir,
    context: { repo: { owner: 'larrriiin', repo: 'zapret-ui' } }, core: { info() {} },
    clientOptions: { wait: async () => {}, fetchImpl: async (_, options) => {
      if (options.method === 'POST') {
        lastHash = hash(await options.body.get('file').text());
        return json({ data: { type: 'analysis', id: 'id' } });
      }
      return json(completed(lastHash));
    } }, scanOptions: { wait: async () => {} },
    github: { rest: { repos: {
      getRelease: async () => ({ data: { body: 'Keep release notes', assets } }),
      updateRelease: async update => { edits.push(update); },
    } } },
  };
  await scanRelease(options);
  assert.equal(edits.length, 1);
  assert.equal(edits[0].release_id, 42);
  assert.ok(edits[0].body.startsWith('Keep release notes'));
  assert.equal(edits[0].draft, undefined);
  edits = [];
  assets[0].digest = `sha256:${hash('different release asset')}`;
  await assert.rejects(scanRelease(options), /does not match/);
  assert.equal(edits.length, 0);
  // A permanently missing analysis must never publish a successful scan section.
  options.scanOptions.maxPolls = 2;
  options.clientOptions.fetchImpl = async (_, options) => options.method === 'POST'
    ? json({ data: { type: 'analysis', id: 'missing' } }) : json({ error: { code: 'NotFoundError' } }, 404);
  await assert.rejects(scanRelease(options), /analysis remained unavailable/);
  assert.equal(edits.length, 0);
});

test('workflow requires secret, scans before publication, and never overwrites notes afterward', async () => {
  const workflow = await readFile(new URL('../.github/workflows/releaser.yml', import.meta.url), 'utf8');
  assert.match(workflow, /workflow_dispatch:/);
  assert.doesNotMatch(workflow, /^\s*push:|release_tag:|releaseBody:/m);
  assert.match(workflow, /Check VirusTotal configuration[\s\S]*release-version\.cjs[\s\S]*Resolve target release/);
  assert.match(workflow, /await scanRelease[\s\S]*RELEASE_ID: \$\{\{ steps\.release\.outputs\.release_id \}\}[\s\S]*await publishDraft/);
  assert.doesNotMatch(workflow, /gh release edit|--notes/);
});
