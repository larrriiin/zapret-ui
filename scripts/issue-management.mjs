import { readFile } from 'node:fs/promises';
import { pathToFileURL } from 'node:url';

const catalog = JSON.parse(await readFile(new URL('../.github/labels.json', import.meta.url), 'utf8'));
const components = new Map([["Интерфейс приложения","area: ui"],["Ядро Zapret / winws","area: core"],["Стратегии и тестирование","area: strategies"],["Производительность","area: performance"],["Telegram WS Proxy","area: telegram"],["YouTube WS Proxy","area: youtube"],["Cloudflare WARP","area: warp"],["WireSock","area: wiresock"],["Обновления","area: updater"],["Установщик","area: installer"],["Автозапуск, трей, службы","area: system"]]);
const types = new Map([['[Bug]:', 'bug'], ['[Connection]:', 'connection'], ['[Feature]:', 'enhancement'], ['[Question]:', 'question']]);
const statuses = new Set(catalog.filter(x => x.name.startsWith('status: ')).map(x => x.name));
const priorities = new Set(catalog.filter(x => x.name.startsWith('priority: ')).map(x => x.name));
const triage = 'status: triage';
const needsInfo = 'status: needs-info';
const DAY = 86400000;

export function componentLabel(body = '') {
  // GitHub Issue Forms render fields as H3 headings. Only accept the exact
  // allowlisted first line after the heading; never execute issue content.
  const value = /^### Компонент приложения[ \t]*\r?\n(?:[ \t]*\r?\n)*([^\r\n]+)/m.exec(body ?? '')?.[1]?.trim();
  return components.get(value);
}

export function classify(issue) {
  const names = new Set((issue.labels ?? []).map(x => typeof x === 'string' ? x : x.name));
  const result = [];
  if (![...types.values()].some(x => names.has(x))) {
    const type = [...types].find(([prefix]) => (issue.title ?? '').startsWith(prefix))?.[1];
    if (type) result.push(type);
  }
  if (![...names].some(x => x.startsWith('area: '))) {
    const area = componentLabel(issue.body);
    if (area) result.push(area);
  }
  if (![...names].some(x => statuses.has(x))) result.push(triage);
  return result;
}

export function reminderDue(labelEvent, comments, author, now = Date.now()) {
  if (!labelEvent?.created_at || !labelEvent.id) return false;
  const start = Date.parse(labelEvent.created_at);
  if (!Number.isFinite(start) || now - start < 14 * DAY) return false;
  return !comments.some(c =>
    (c.user?.login === author && Date.parse(c.created_at) > start) ||
    (c.user?.login === 'github-actions[bot]' && c.body?.includes(reminderMarker(labelEvent.id)))
  );
}
const reminderMarker = id => '<!-- zapret-ui:needs-info:' + id + ' -->';
const labelNames = issue => (issue.labels ?? []).map(x => typeof x === 'string' ? x : x.name);

function apiClient() {
  const repo = process.env.GITHUB_REPOSITORY;
  const token = process.env.GH_TOKEN;
  if (!repo || !token) throw new Error('GITHUB_REPOSITORY and GH_TOKEN are required');
  const root = '/repos/' + repo;
  async function request(path, method = 'GET', body, allow404 = false) {
    const res = await fetch((process.env.GITHUB_API_URL || 'https://api.github.com') + root + path, {
      method,
      headers: { Authorization: 'Bearer ' + token, Accept: 'application/vnd.github+json',
        'X-GitHub-Api-Version': '2022-11-28', 'Content-Type': 'application/json' },
      ...(body === undefined ? {} : {body: JSON.stringify(body)})
    });
    if (allow404 && res.status === 404) return null;
    if (!res.ok) throw new Error(method + ' ' + path + ' failed: ' + res.status + ' ' + await res.text());
    return res.status === 204 ? null : res.json();
  }
  async function all(path) {
    const result = [];
    for (let page = 1; ; page++) {
      const items = await request(path + (path.includes('?') ? '&' : '?') + 'per_page=100&page=' + page);
      result.push(...items);
      if (items.length < 100) return result;
    }
  }
  return {request, all};
}

async function sync(api) {
  const existing = new Map((await api.all('/labels')).map(x => [x.name, x]));
  for (const {name, color, description, preserve} of catalog) {
    const old = existing.get(name);
    if (!old) {
      try { await api.request('/labels', 'POST', {name,color,description}); }
      catch (err) {
        // The push-sync job and the first issue may race. Ignore only if
        // another run actually created the exact label in the meantime.
        const current = await api.request('/labels/' + encodeURIComponent(name), 'GET', undefined, true);
        if (!current) throw err;
      }
    } else if (!preserve && (old.color !== color || old.description !== description)) {
      await api.request('/labels/' + encodeURIComponent(name), 'PATCH', {color,description});
    }
  }
}

async function processIssue(api, event, kind) {
  const n = event.issue?.number;
  if (!n || event.issue.pull_request) return;
  const path = '/issues/' + n;
  const fresh = () => api.request(path);
  const add = async labels => { if (labels.length) await api.request(path + '/labels', 'POST', {labels}); };
  const remove = label => api.request(path + '/labels/' + encodeURIComponent(label), 'DELETE', undefined, true);
  let issue = await fresh();
  if (issue.pull_request) return;
  if (kind === 'issues' && event.action === 'closed') {
    if (issue.state === 'closed') for (const label of labelNames(issue)) if (statuses.has(label)) await remove(label);
    return;
  }
  if (issue.state !== 'open') return;
  if (kind === 'issues' && ['opened','reopened'].includes(event.action)) {
    await add(classify(issue));
  } else if (kind === 'issues' && event.action === 'labeled') {
    const label = event.label?.name;
    const group = statuses.has(label) ? statuses : priorities.has(label) ? priorities : null;
    if (!group || !labelNames(issue).includes(label)) return;
    const candidates = labelNames(issue).filter(x => group.has(x));
    if (candidates.length < 2) return;
    // Prefer the last still-present label from the timeline, not a stale event.
    const events = await api.all(path + '/events');
    issue = await fresh();
    const current = labelNames(issue).filter(x => group.has(x));
    if (issue.state !== 'open' || current.length < 2) return;
    const newest = events.slice().reverse().find(e => e.event === 'labeled' && current.includes(e.label?.name))?.label?.name;
    if (newest) for (const other of current) if (other !== newest) await remove(other);
  } else if (kind === 'issue_comment' && event.action === 'created') {
    if (event.comment?.user?.type === 'Bot' || event.comment?.user?.login !== issue.user?.login) return;
    if (labelNames(issue).includes(needsInfo)) {
      const events = await api.all(path + '/events');
      const last = events.slice().reverse().find(e => e.event === 'labeled' && e.label?.name === needsInfo);
      if (last && Date.parse(event.comment.created_at) < Date.parse(last.created_at)) return;
      issue = await fresh();
      if (issue.state !== 'open' || !labelNames(issue).includes(needsInfo)) return;
      await remove(needsInfo);
      if (!labelNames(await fresh()).some(x => statuses.has(x))) await add([triage]);
    }
  }
}

async function remind(api) {
  const issues = await api.all('/issues?state=open&labels=' + encodeURIComponent(needsInfo));
  for (const issue of issues) {
    if (issue.pull_request) continue;
    const path = '/issues/' + issue.number;
    const events = await api.all(path + '/events');
    const labelEvent = events.slice().reverse().find(e => e.event === 'labeled' && e.label?.name === needsInfo);
    if (!labelEvent || Date.now() - Date.parse(labelEvent.created_at) < 14 * DAY) continue;
    const comments = await api.all(path + '/comments');
    if (!reminderDue(labelEvent, comments, issue.user?.login)) continue;
    const fresh = await api.request(path);
    if (fresh.state !== 'open' || !labelNames(fresh).includes(needsInfo)) continue;
    await api.request(path + '/comments', 'POST', {
      body: reminderMarker(labelEvent.id) + '\nЗдравствуйте! Для рассмотрения обращения всё ещё нужна дополнительная информация. Если проблема актуальна, пожалуйста, ответьте на вопросы сопровождающего. Если уже удалось решить проблему, сообщите об этом. Обращение не будет закрыто автоматически.'
    });
  }
}

async function main() {
  const api = apiClient();
  if (process.argv[2] === 'sync') return sync(api);
  if (process.argv[2] !== 'triage') throw new Error('Usage: issue-management.mjs sync|triage');
  const kind = process.env.GITHUB_EVENT_NAME;
  if (kind === 'schedule' || kind === 'workflow_dispatch') return remind(api);
  const event = JSON.parse(await readFile(process.env.GITHUB_EVENT_PATH, 'utf8'));
  if (!event.issue?.number || event.issue.pull_request) return;
  // Bootstrap new labels if an issue arrives immediately after merging.
  if (kind === 'issues' && ['opened','reopened'].includes(event.action)) {
    const existing = new Set((await api.all('/labels')).map(x => x.name));
    if (catalog.some(x => !existing.has(x.name))) await sync(api);
  }
  await processIssue(api, event, kind);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch(err => { console.error(err.message); process.exitCode = 1; });
}
