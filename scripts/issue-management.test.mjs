import { test } from 'node:test';
import assert from 'node:assert/strict';
import { classify, componentLabel, reminderDue } from './issue-management.mjs';

test('classifies form without overwriting existing labels', () => {
  const body = '### Компонент приложения\n\nTelegram WS Proxy\n\n### Описание проблемы\n\nExample';
  assert.equal(componentLabel(body), 'area: telegram');
  assert.deepEqual(classify({title:'[Bug]: example',body,labels:[]}), ['bug','area: telegram','status: triage']);
  assert.deepEqual(classify({title:'[Bug]: example',body,labels:[{name:'question'},{name:'area: ui'},{name:'status: planned'}]}), []);
});
test('unknown component or arbitrary text does not create labels', () => {
  assert.equal(componentLabel('### Компонент приложения\n\nДругое / не знаю'), undefined);
  assert.deepEqual(classify({title:'Manual issue',body:'Telegram WS Proxy'}), ['status: triage']);
});
test('one reminder per needs-info cycle, never before 14 days or after author replies', () => {
  const e = {id:123,created_at:'2026-01-01T00:00:00Z'};
  const now = Date.parse('2026-01-15T00:00:00Z');
  assert.equal(reminderDue(e,[],'author',now-1),false);
  assert.equal(reminderDue(e,[],'author',now),true);
  assert.equal(reminderDue(e,[{user:{login:'author'},created_at:'2026-01-02T00:00:00Z'}],'author',now),false);
  assert.equal(reminderDue(e,[{user:{login:'github-actions[bot]'},body:'<!-- zapret-ui:needs-info:123 -->'}],'author',now),false);
  assert.equal(reminderDue({...e,id:124},[{user:{login:'github-actions[bot]'},body:'<!-- zapret-ui:needs-info:123 -->'}],'author',now),true);
});
