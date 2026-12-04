import { createHash } from 'node:crypto';
import { createWriteStream } from 'node:fs';
import { readFile, rename, rm } from 'node:fs/promises';
import { Readable, Transform } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import path from 'node:path';
import { compareVersions, normalizeVersion } from './flowseal-version.mjs';

const FIRST_ZAPRET2_UI = '26.12.1';

const args = process.argv.slice(2);
let version;
let requestedMinimum;
const urls = [];
for (let i = 0; i < args.length; i += 2) {
  if (args[i] === '--version') version = args[i + 1];
  else if (args[i] === '--url') urls.push(args[i + 1]);
  else if (args[i] === '--min-ui-version') requestedMinimum = args[i + 1] ?? '';
  else throw new Error(`Unknown argument: ${args[i]}`);
}
version = normalizeVersion(version);
if (!version || urls.length === 0) throw new Error('Usage: --version <version> --url <https-url> [--url <https-url>] [--min-ui-version <x.y.z>]');
const major = version.split('.')[0];
const channelFile = { '1': 'stable.json', '2': 'stable-zapret2.json' }[major];
if (!channelFile) throw new Error(`Unsupported Flowseal major version: ${major}`);
const target = path.resolve('core-channel', channelFile);
let minUiVersion;
if (major === '2') {
  const previous = await readFile(target, 'utf8').then(JSON.parse).catch(error => {
    if (error.code === 'ENOENT') return null;
    throw error;
  });
  minUiVersion = requestedMinimum ?? previous?.minUiVersion ?? FIRST_ZAPRET2_UI;
  if (typeof minUiVersion !== 'string' || normalizeVersion(minUiVersion) !== minUiVersion
    || minUiVersion.split('.').some(part => BigInt(part) > 18446744073709551615n)) {
    throw new Error('The minimum UI version must be a stable x.y.z version');
  }
  if (compareVersions(minUiVersion, FIRST_ZAPRET2_UI) < 0) {
    throw new Error(`Flowseal 2.x requires ZAPRET UI ${FIRST_ZAPRET2_UI} or newer`);
  }
} else if (requestedMinimum !== undefined) {
  throw new Error('The legacy Flowseal 1.x channel uses the original manifest format');
}
for (const value of urls) if (new URL(value).protocol !== 'https:') throw new Error(`Only HTTPS artifacts are allowed: ${value}`);

const artifacts = [];
for (const url of urls) {
  const response = await fetch(url, { redirect: 'follow' });
  if (!response.ok || !response.body) throw new Error(`Download failed (${response.status}): ${url}`);
  const hash = createHash('sha256');
  await pipeline(Readable.fromWeb(response.body), new Transform({ transform(chunk, _encoding, callback) { hash.update(chunk); callback(); } }));
  artifacts.push({ url, checksum: { algorithm: 'sha256', value: hash.digest('hex') } });
}
const manifest = { schemaVersion: 1, channel: 'stable', provider: 'flowseal', version,
  ...(minUiVersion ? { minUiVersion } : {}), artifacts };
const temporary = `${target}.tmp-${process.pid}`;
try {
  await pipeline(Readable.from(`${JSON.stringify(manifest, null, 2)}\n`), createWriteStream(temporary, { flags: 'wx' }));
  await rename(temporary, target);
  // Never leave a detached signature next to content it no longer signs.
  await rm(`${target}.sig`, { force: true });
} finally { await rm(temporary, { force: true }); }
console.log(`Promoted Flowseal ${version} with ${artifacts.length} verified artifact(s). Sign ${channelFile} before committing.`);
