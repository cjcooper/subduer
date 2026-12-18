// Settings dialog and Appearance. Query: theme=auto|light|dark (saved before the app starts), pick=auto|light|dark
// (clicked in the dialog), open=1 (opens Settings via the menu event), noauto=1 (pretend the webview can't report
// the system appearance). The title reports data-theme, the page background and the set_app_theme calls.
// Refresh: refresh=<select aria-label>:<value> (e.g. `Connection check, in front:30`, or `battery:4`) picks one
// in Settings › Refresh; saved=<json> is saved there before start. The title reports what's saved and the
// Refresh menus' values.
(function () {
  const params = new URLSearchParams(location.search);
  try {
    localStorage.clear();
    if (params.get('theme')) localStorage.setItem('appearance.theme', params.get('theme'));
    if (params.get('saved')) localStorage.setItem('refresh.intervals', params.get('saved'));
  } catch (e) {}
  if (params.get('noauto')) {
    const real = window.matchMedia.bind(window);
    window.matchMedia = (q) => (q.includes('prefers-color-scheme') ? { media: 'not all', matches: false, addEventListener() {}, removeEventListener() {} } : real(q));
  }
  const listeners = {};
  const themes = [];
  const kinds = [{ kind: { group: '', version: 'v1', kind: 'Pod', plural: 'pods', namespaced: true }, verbs: ['list', 'watch', 'get'], category: 'Workloads' }];
  window.__TAURI__ = {
    core: { invoke: async (cmd, args) => {
      if (cmd === 'set_app_theme') { themes.push(args.theme); return null; }
      if (cmd === 'list_contexts') return { contexts: [{ name: 'acme-uat', cluster: 'acme-uat', namespace: null, prod_like: false, unlocked: false }], current: 'acme-uat' };
      if (cmd === 'connect') return { context: 'acme-uat', kinds, namespaces: ['shop'] };
      if (cmd === 'watch_resources') return 1;
      if (cmd === 'power_state') return { on_battery: false, low_power: false };
      if (['set_unsaved', 'stop_watch', 'list_forwards', 'set_window_shown'].includes(cmd)) return cmd === 'list_forwards' ? [] : null;
      if (cmd === 'cluster_overview') throw 'stub: no overview';
      throw 'no stub for ' + cmd;
    } },
    event: { listen: async (n, cb) => { (listeners[n] = listeners[n] || []).push(cb); return () => {}; } },
  };
  const refresh = params.get('refresh');
  if (refresh) {
    const [label, value] = refresh.split(':');
    setTimeout(() => {
      const button = label === 'battery' ? document.querySelector('.refresh-battery .dropdown-button') : document.querySelector(`.dropdown-button[aria-label="${label}"]`);
      if (button) pickDropdown(button.closest('.dropdown'), value);
    }, 1100);
  }
  if (params.get('open') || params.get('pick') || refresh) setTimeout(() => (listeners['open-settings'] || []).forEach((cb) => cb({ payload: null })), 800);
  const pick = params.get('pick');
  // click=outside: on the backdrop; click=inside: on the dialog's heading.
  const click = params.get('click');
  if (click) setTimeout(() => document.querySelector(click === 'outside' ? '.modal-backdrop' : '.modal h2')?.click(), 1200);
  if (pick) setTimeout(() => [...document.querySelectorAll('.theme-card')].find((b) => b.textContent.trim().toLowerCase() === pick)?.click(), 1100);
  setTimeout(() => {
    const root = document.documentElement;
    const bg = getComputedStyle(document.body).backgroundColor;
    const buttons = [...document.querySelectorAll('.theme-card')].map((b) => b.textContent.trim() + (b.classList.contains('on') ? '*' : '')).join('|');
    const menus = [...document.querySelectorAll('.refresh-grid .dropdown, .refresh-battery .dropdown')].map((s) => s.dataset.value).join(',');
    document.title = `refresh=${localStorage.getItem('refresh.intervals')} menus=${menus} data-theme=${root.getAttribute('data-theme') || 'none'} bg=${bg} saved=${localStorage.getItem('appearance.theme')} native=${themes.join(',')} buttons=${buttons} dialog=${document.querySelector('.modal-backdrop') ? 'open' : 'closed'}`;
  }, 1600);
})();
