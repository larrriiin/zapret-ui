import { t, getCurrentLang } from '../lib/i18n.js';

export function targetReport(target) {
  const probes = target.checks || [];
  const protocols = target.endpoint?.startsWith('https://')
    ? ['HTTP/1.1', 'TLS 1.2', 'TLS 1.3'] : probes.map(check => check.protocol);
  const checks = protocols.map(protocol => {
    const check = probes.find(probe => probe.protocol === protocol);
    return {
      name: protocol,
      value: !check ? t('test_report_not_checked')
        : check.status_code == null ? t('test_report_failed') : String(check.status_code),
      status: !check ? 'unknown' : check.status_code == null ? 'failed'
        : check.status_code >= 400 ? 'http_error' : 'success',
    };
  });
  if (target.tcp_checked) checks.push({
    name: 'TCP :443',
    value: target.latency_ms == null ? t('test_report_failed') : `${target.latency_ms} ${t('ms')}`,
    status: target.latency_ms == null ? 'failed' : 'success',
  });
  const passed = checks.filter(check => check.status === 'success' || check.status === 'http_error').length;
  const httpErrors = checks.some(check => check.status === 'http_error');
  const failed = checks.filter(check => check.status === 'failed').length;
  const status = !passed && !failed ? 'unknown'
    : passed === checks.length ? (httpErrors ? 'http_error' : 'success') : passed ? 'partial' : 'failed';
  return {
    suite: target.suite === 'dpi' ? t('test_report_dpi') : t('test_report_standard'),
    status,
    label: status === 'unknown' ? t('test_report_not_checked')
      : status === 'success' ? t('test_report_passed')
        : status === 'http_error' ? t('test_report_http_error')
        : status === 'partial' ? t('test_report_partial') : t('test_report_failed'),
    checks,
  };
}

export function testReportDate(payload) {
  if (!payload?.timestamp) return '';
  const type = { standard: 'test_report_standard', dpi: 'test_report_dpi', combined: 'test_report_combined' }[payload.test_type];
  return [new Date(payload.timestamp).toLocaleString(getCurrentLang()), ...(type ? [t(type)] : []), ...(payload.core_version ? [`Core ${payload.core_version}`] : [])].join(' · ');
}

export function strategyReport(result) {
  const total = result.http_ok + result.http_error;
  const tcpTotal = result.ping_ok + result.ping_fail;
  const summary = [
    `HTTP/TLS: ${result.http_ok}/${total}`,
    ...(tcpTotal ? [`TCP: ${result.ping_ok}/${tcpTotal}`] : []),
    ...(result.ping_ok > 0 && result.avg_ping_ms != null
      ? [t('test_report_avg_tcp', { ms: result.avg_ping_ms })] : []),
    ...(result.incomplete ? [t('test_report_incomplete')] : []),
  ];
  return summary.join(' · ');
}

export function buildTestReport(payload) {
  const lines = [
    `ZAPRET UI — ${t('test_last_report')}`,
    testReportDate(payload),
    t('test_report_explanation'),
  ];
  for (const result of payload.results) {
    lines.push('', `${result.config} — ${strategyReport(result)}`);
    if (!result.targets?.length) lines.push(t('test_report_no_details'));
    for (const target of result.targets || []) {
      const report = targetReport(target);
      lines.push(`  ${target.name} (${target.endpoint}) — ${report.suite}: ${report.label}`);
      for (const check of report.checks) lines.push(`    ${check.name}: ${check.value}`);
    }
  }
  return lines.join('\n');
}

export function buildTestCsv(payload) {
  const quote = value => {
    let text = String(value ?? '');
    if (/^[=+@\-\t\r]/.test(text)) text = "'" + text;
    return '"' + text.replaceAll('"', '""') + '"';
  };
  const rows = [['timestamp','core_version','strategy','site','endpoint','suite','status','protocol','value']];
  for (const result of payload.results || []) {
    if (!result.targets?.length) rows.push([payload.timestamp,payload.core_version,result.config,'','','',result.status,'','']);
    for (const target of result.targets || []) {
      const report = targetReport(target);
      for (const check of report.checks.length ? report.checks : [{name:'',value:''}]) rows.push([payload.timestamp,payload.core_version,result.config,target.name,target.endpoint,target.suite,report.status,check.name,check.value]);
    }
  }
  return '\uFEFF' + rows.map(row => row.map(quote).join(',')).join('\r\n');
}
