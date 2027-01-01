import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { nextVersion, prepareVersion } from './release-version.cjs';
import resolveRelease from './resolve-release.cjs';

const january = new Date('2026-12-31T21:00:00Z');
test('Moscow month rollover, gaps, numeric ordering and unrelated tags', () => {
  const tags = ['v26.12.4', 'v27.10.8', 'v2027.1.9', 'v27.1.7-rc.1'];
  assert.equal(nextVersion(tags, new Date(january - 1)), '26.12.5');
  assert.equal(nextVersion(tags, january), '27.1.1');
  assert.equal(nextVersion([...tags, 'v27.1.10', 'v27.1.9'], january), '27.1.11');
});

test('push version and tag together, resume exact commit after main advances', t => {
  const dir = mkdtempSync(join(tmpdir(), 'release-test-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const cwd = join(dir, 'work');
  const remote = join(dir, 'remote.git');
  mkdirSync(cwd);
  const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8' }).trim();
  git('init', '-q', '--bare', remote);
  git('init', '-q', '-b', 'main');
  // Use Git's native transport without spawning a POSIX shell on Windows.
  git('config', 'protocol.ext.allow', 'always');
  git('remote', 'add', 'origin', 'ext::git receive-pack ../remote.git');
  mkdirSync(join(cwd, 'scripts'));
  mkdirSync(join(cwd, 'src-tauri'));
  for (const file of ['package.json', 'package-lock.json', 'src-tauri/Cargo.toml',
    'src-tauri/Cargo.lock', 'src-tauri/tauri.conf.json', 'scripts/set-version.mjs', 'scripts/check-versions.mjs']) {
    copyFileSync(new URL('../' + file, import.meta.url), join(cwd, file));
  }
  git('add', '.');
  // Seed the fixture independently of the current application version.
  execFileSync(process.execPath, ['scripts/set-version.mjs', '27.1.2'], { cwd });
  git('add', '-u');
  git('-c', 'user.name=test', '-c', 'user.email=test@example.com', 'commit', '-qm', 'initial');
  git('tag', 'v27.1.2');
  assert.equal(prepareVersion('123', january, cwd), 'v27.1.3');
  const sha = git('rev-parse', 'HEAD');
  assert.equal(git('log', '-1', '--format=%an'), 'github-actions[bot]');
  assert.equal(git('--git-dir=' + remote, 'rev-parse', 'refs/heads/main'), sha);
  assert.equal(git('--git-dir=' + remote, 'rev-parse', 'refs/tags/v27.1.3'), sha);
  assert.equal(prepareVersion('1234', january, cwd), 'v27.1.4');
  rmSync(join(cwd, 'version.txt'));
  assert.equal(prepareVersion('123', new Date('2027-02-02'), cwd), 'v27.1.3');
  assert.equal(git('rev-parse', 'HEAD'), sha);
});

function fixture(releases = []) {
  const repos = {
    getLatestRelease: async () => ({ data: { tag_name: 'v26.12.4' } }),
    generateReleaseNotes: async params => {
      assert.equal(params.previous_tag_name, 'v26.12.4');
      return { data: { body: 'Changes' } };
    },
  };
  const github = { rest: { repos }, paginate: { async *iterator() {
    yield { data: [] };
    yield { data: releases };
  } } };
  const context = { repo: { owner: 'owner', repo: 'app' }, serverUrl: 'https://github.com' };
  return { github, context, tag: 'v27.1.1', version: '27.1.1' };
}

test('new release is a prerelease draft with notes from the last stable version', async () => {
  const options = fixture();
  options.github.rest.repos.createRelease = async params => {
    assert.equal(params.draft, true);
    assert.equal(params.prerelease, true);
    assert.equal(params.make_latest, 'false');
    assert.equal(params.tag_name, options.tag);
    assert.ok(params.body.includes('Changes'));
    assert.ok(params.body.includes('/compare/v26.12.4...v27.1.1'));
    return { data: { id: 42 } };
  };
  assert.equal(await resolveRelease(options), 42);
});

test('reuse only the bot draft without editing notes or rebuilding a published release', async () => {
  const release = { id: 7, tag_name: 'v27.1.1', draft: true, prerelease: true, author: { login: 'github-actions[bot]' } };
  const options = fixture([release]);
  assert.equal(await resolveRelease(options), 7);
  release.draft = false;
  await assert.rejects(resolveRelease(options), /Refusing/);
  await assert.rejects(resolveRelease({ ...options, version: '27.1.2' }), /must match/);
});

test('publish the scanned draft by ID without tag lookup or replacing release notes', async () => {
  const options = { ...fixture(), releaseId: 42 };
  const target = { ...options.context.repo, release_id: 42 };
  const draft = { tag_name: options.tag, draft: true, prerelease: true, author: { login: 'github-actions[bot]' } };
  const edits = [];
  options.github.rest.repos.getRelease = async params => {
    assert.deepEqual(params, target);
    return { data: draft };
  };
  options.github.rest.repos.updateRelease = async params => edits.push(params);
  await resolveRelease.publishDraft(options);
  assert.deepEqual(edits, [{ ...target, draft: false, prerelease: true, make_latest: 'false' }]);
  await assert.rejects(resolveRelease.publishDraft({ ...options, tag: 'v27.1.2' }), /Refusing/);
  draft.draft = false;
  await assert.rejects(resolveRelease.publishDraft(options), /Refusing/);
  assert.equal(edits.length, 1);
});
