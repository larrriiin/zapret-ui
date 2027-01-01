const { execFileSync } = require('node:child_process');
const { appendFileSync } = require('node:fs');

function nextVersion(tags, now) {
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone: 'Europe/Moscow', year: '2-digit', month: 'numeric',
  }).formatToParts(now);
  const part = type => parts.find(p => p.type === type).value;
  const prefix = part('year') + '.' + part('month') + '.';
  let last = 0;
  for (const tag of tags) {
    if (!tag.startsWith('v' + prefix)) continue;
    const suffix = tag.slice(prefix.length + 1);
    if (/^\d+$/.test(suffix)) last = Math.max(last, Number(suffix));
  }
  if (last >= 65535) throw new Error('Monthly installer version limit reached.');
  return prefix + (last + 1);
}

function prepareVersion(runId, now = new Date(), cwd = process.cwd()) {
  if (!/^\d+$/.test(runId)) throw new Error('Missing GitHub run ID.');
  const run = (cmd, ...args) => execFileSync(cmd, args, { cwd, encoding: 'utf8' }).trim();
  const git = (...args) => run('git', ...args);
  const trailer = 'Release-Run: ' + runId;
  // GitHub keeps the same run ID across attempts, even after a month boundary.
  const commit = git('log', '-1', '--format=%H', '--grep=^' + trailer + '$', 'HEAD');
  if (commit) {
    const version = JSON.parse(git('show', commit + ':package.json')).version;
    const tag = 'v' + version;
    if (!/^v\d{2}\.\d+\.\d+$/.test(tag) || git('rev-parse', 'refs/tags/' + tag + '^{commit}') !== commit) {
      throw new Error('Release tag does not match the original version commit.');
    }
    git('checkout', '--detach', commit);
    run(process.execPath, 'scripts/check-versions.mjs');
    return tag;
  }

  const version = nextVersion(git('tag', '--list').split(/\r?\n/), now);
  const tag = 'v' + version;
  run(process.execPath, 'scripts/set-version.mjs', version);
  run(process.execPath, 'scripts/check-versions.mjs');
  git('add', '--', 'package.json', 'package-lock.json', 'src-tauri/tauri.conf.json',
    'src-tauri/Cargo.toml', 'src-tauri/Cargo.lock');
  git('-c', 'user.name=github-actions[bot]', '-c',
    'user.email=41898282+github-actions[bot]@users.noreply.github.com',
    'commit', '-m', 'Release ' + tag, '-m', trailer);
  git('tag', tag);
  // A concurrent main update or tag collision must reject both refs.
  git('push', '--atomic', 'origin', 'HEAD:refs/heads/main', 'refs/tags/' + tag);
  return tag;
}

if (require.main === module) {
  const tag = prepareVersion(process.env.GITHUB_RUN_ID);
  appendFileSync(process.env.GITHUB_ENV, 'RELEASE_TAG=' + tag + '\n');
  console.log('Building ' + tag);
}

module.exports = { nextVersion, prepareVersion };
