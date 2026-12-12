// Selecting several rows and acting on them together. Query: kind=deploy|sts|ds|cron|job|release|pod (default deploy),
// clicks=<steps> (comma-separated row indexes: `2` a plain click, `s2` shift-click, `c2` ⌘-click; one every 300 ms),
// op=restart|run|delete (the panel's button), typed=<text> (into the confirm field), go=1, fail=<name> (that object's
// change fails), stop=1 (Stop once the first change is running; changes take 400 ms each), gone=1 (deleted rows leave
// the table), locked=1, ctx=prod, back=<n> (clicks the panel's nth row), ro=1 (no patch/create/delete verbs).
// The title reports `sel=` (the highlighted rows), `panel=` (the detail pane's title) and `sent=` (each change sent).
(function () {
  const params = new URLSearchParams(location.search);
  const prod = params.get('ctx') === 'prod';
  const ctxName = prod ? 'acme-prd' : 'acme-uat';
  let unlocked = params.get('locked') !== '1';
  const ro = params.get('ro') === '1';
  const listeners = {};
  let watchId = 0;
  let current = null;
  const sent = [];
  const k = (group, kind, plural, verbs, category) => ({ kind: { group, version: group === 'helm.sh' ? 'v3' : 'v1', kind, plural, namespaced: true }, verbs: ro ? ['list', 'watch', 'get'] : verbs, category });
  const kinds = [
    k('apps', 'Deployment', 'deployments', ['list', 'watch', 'get', 'patch', 'delete'], 'Workloads'),
    k('apps', 'StatefulSet', 'statefulsets', ['list', 'watch', 'get', 'patch', 'delete'], 'Workloads'),
    k('apps', 'DaemonSet', 'daemonsets', ['list', 'watch', 'get', 'patch', 'delete'], 'Workloads'),
    k('batch', 'CronJob', 'cronjobs', ['list', 'watch', 'get', 'patch', 'delete'], 'Workloads'),
    k('batch', 'Job', 'jobs', ['list', 'watch', 'get', 'create', 'patch', 'delete'], 'Workloads'),
    k('', 'Pod', 'pods', ['list', 'watch', 'get', 'delete'], 'Workloads'),
    k('helm.sh', 'Release', 'releases', ['list', 'watch', 'get'], 'Helm'),
  ];
  const names = { Deployment: ['api', 'cart', 'search', 'web'], StatefulSet: ['db', 'kafka', 'redis'], DaemonSet: ['agent', 'fluentd', 'node-exporter'], CronJob: ['backup', 'nightly', 'report', 'sync'],
    Job: ['migrate-1', 'migrate-2', 'seed'], Pod: ['api-1', 'api-2', 'web-1'], Release: ['acme-api', 'acme-web', 'redis'] };
  const ago = (s) => new Date(Date.now() - s * 1000).toISOString();
  let gone = [];
  const table = (kind) => ({
    watch_id: watchId, error: null, stopped: false,
    columns: [{ header: 'Name', kind: 'Name' }, { header: 'Namespace', kind: 'Namespace' }, { header: 'Ready', kind: 'Text' }, { header: 'Age', kind: 'Age' }],
    rows: names[kind].filter((n) => !gone.includes(n)).map((n, i) => ({ id: 'shop/' + n, name: n, namespace: 'shop', cells: [n, 'shop', (i + 1) + '/' + (i + 1), ago(3600 * (i + 1))] })),
  });
  const push = () => (listeners['resource-table'] || []).forEach((cb) => cb({ payload: table(current) }));
  const slow = (v) => new Promise((r) => setTimeout(() => r(v), 400));
  const change = async (cmd, args) => {
    sent.push(cmd + ':' + args.name);
    await slow();
    if (params.get('fail') === args.name) throw 'Forbidden: ' + args.name + ' is protected';
    if (params.get('gone') && (cmd === 'delete_resource' || cmd === 'helm_uninstall')) { gone.push(args.name); push(); }
    return cmd === 'run_cron_job' ? args.name + '-manual-x1' : null;
  };
  window.__TAURI__ = {
    core: { invoke: async (cmd, args) => {
      if (cmd === 'watch_resources') { current = args.kind.kind; watchId++; setTimeout(push, 50); return watchId; }
      if (cmd === 'list_contexts') return { contexts: [{ name: ctxName, cluster: ctxName, namespace: null, prod_like: prod, unlocked }], current: ctxName };
      if (cmd === 'connect') return { context: ctxName, kinds, namespaces: ['shop'] };
      if (cmd === 'set_unlocked') { unlocked = true; return null; }
      if (['restart_workload', 'run_cron_job', 'delete_resource', 'helm_uninstall'].includes(cmd)) return change(cmd, args);
      if (['set_unsaved', 'cluster_overview', 'stop_watch', 'workload_history', 'pod_history'].includes(cmd)) return null;
      if (cmd === 'get_yaml') return 'kind: ' + current + '\n';
      if (cmd === 'workload_details' || cmd === 'object_details' || cmd === 'pod_details') throw 'no details in this stub';
      throw 'no stub for ' + cmd;
    } },
    event: { listen: async (n, cb) => { (listeners[n] = listeners[n] || []).push(cb); return () => {}; } },
  };
  const which = { deploy: ['Workloads', 'Deployment'], sts: ['Workloads', 'StatefulSet'], ds: ['Workloads', 'DaemonSet'], cron: ['Workloads', 'CronJob'], job: ['Workloads', 'Job'], pod: ['Workloads', 'Pod'], release: ['Helm', 'Release'] }[params.get('kind') || 'deploy'];
  setTimeout(() => [...document.querySelectorAll('.kind-section-title')].find((b) => b.textContent.trim() === which[0])?.click(), 600);
  setTimeout(() => [...document.querySelectorAll('button.kind')].find((b) => b.textContent.trim() === which[1])?.click(), 1000);
  const rows = () => [...document.querySelectorAll('table.resources:not(.bulk-rows) tbody tr')];
  const clickRow = (step) => {
    const shift = step.startsWith('s'), meta = step.startsWith('c');
    const i = Number(step.replace(/^[sc]/, ''));
    rows()[i]?.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, shiftKey: shift, metaKey: meta }));
  };
  const steps = (params.get('clicks') || '').split(',').filter(Boolean);
  steps.forEach((s, n) => setTimeout(() => clickRow(s), 1500 + n * 300));
  let t = 1500 + steps.length * 300 + 300;
  const btn = (sel, text) => [...document.querySelectorAll(sel)].find((b) => b.textContent.trim().startsWith(text));
  if (params.get('back')) setTimeout(() => document.querySelectorAll('.bulk-rows tbody tr')[Number(params.get('back'))]?.click(), t);
  const op = { restart: 'Restart', run: 'Run now', delete: 'Delete' }[params.get('op')];
  if (op) setTimeout(() => btn('.detail-actions button', op)?.click(), t);
  if (params.get('typed')) setTimeout(() => { const i = document.querySelector('.modal .confirm-input'); if (i) { i.value = params.get('typed'); i.dispatchEvent(new Event('input', { bubbles: true })); } }, t + 400);
  if (params.get('locked') && op) setTimeout(() => btn('.modal-actions button', 'Allow changes')?.click(), t + 300);
  if (params.get('go')) setTimeout(() => document.querySelector('.modal-actions .primary, .modal-actions .danger')?.click(), t + 700);
  if (params.get('stop')) setTimeout(() => btn('.modal-actions button', 'Stop')?.click(), t + 900);
  setInterval(() => {
    const sel = rows().filter((r) => r.classList.contains('selected')).map((r) => r.cells[0]?.textContent.trim()).join('+') || 'none';
    const panel = document.querySelector('aside.detail .detail-title')?.textContent.trim() || 'none';
    document.title = `sel=${sel} panel=${panel} sent=${sent.join(',') || 'none'}`;
  }, 100);
})();
