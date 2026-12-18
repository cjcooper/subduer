// Helpers for the app's filterable dropdowns (dropdown.rs), for every stub
// (run_e2e.py loads it before the stub).
// window.pickDropdown(el, value): opens the dropdown `el` (a `.dropdown`, or
// a selector for one) and clicks the row for `value` (or with that text), as
// a user would.
// window.dropdownValue(el): the value it shows.
//
// With dd=<selector> in the query, it also works that dropdown from the
// keyboard at ddat=<ms> (default 2800): focuses its button, presses each of
// ddkeys=<key,key,…> (Space for " ") a moment apart, typing any letter the
// app lets through into whatever has focus, then 300 ms later writes
// "dropdown-report shown=<rows> active=<row> value=<value> expanded=<bool>
// focus=<class> panel=<detail panel shown>" into the page text.
(() => {
  const find = (el) => (typeof el === 'string' ? document.querySelector(el) : el);
  window.pickDropdown = (el, value) => {
    const root = find(el);
    const button = root?.querySelector('.dropdown-button');
    if (!button || button.disabled) return false;
    if (button.getAttribute('aria-expanded') !== 'true') button.click();
    // The list is drawn by the next turn of the app's reactive system.
    setTimeout(() => {
      const choices = [...root.querySelectorAll('.dropdown-option')];
      const row = choices.find((o) => o.dataset.value === String(value)) || choices.find((o) => o.textContent === String(value));
      row?.click();
    }, 0);
    return true;
  };
  window.dropdownValue = (el) => find(el)?.dataset.value;

  const params = new URLSearchParams(location.search);
  const selector = params.get('dd');
  if (!selector) return;
  const keys = (params.get('ddkeys') || '').split(',').filter(Boolean).map((k) => (k === 'Space' ? ' ' : k));
  setTimeout(() => {
    const root = document.querySelector(selector);
    root?.querySelector('.dropdown-button')?.focus();
    keys.forEach((key, n) => setTimeout(() => {
      const target = document.activeElement || document.body;
      const typed = target.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
      if (typed && key.length === 1 && target.tagName === 'INPUT') {
        target.value += key;
        target.dispatchEvent(new Event('input', { bubbles: true }));
      }
    }, 60 * (n + 1)));
    setTimeout(() => {
      const r = document.querySelector(selector);
      const rows = [...(r?.querySelectorAll('.dropdown-option, .dropdown-empty') || [])].map((o) => o.textContent);
      const out = document.createElement('div');
      out.id = 'dropdown-report';
      out.textContent = `dropdown-report shown=${rows.join('|')} active=${r?.querySelector('.dropdown-option.active')?.textContent || 'none'}` +
        ` value=${r?.dataset.value} expanded=${r?.querySelector('.dropdown-button')?.getAttribute('aria-expanded')}` +
        ` focus=${document.activeElement?.className || 'none'} panel=${document.querySelector('aside.detail') ? 'yes' : 'no'} end`;
      document.body.append(out);
    }, 60 * (keys.length + 1) + 300);
  }, Number(params.get('ddat') || 2800));
})();
