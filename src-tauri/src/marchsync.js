// Runs in the Troops panel (march.rs) for the accounts that have the Battle Center: when you pick a profile there, the
// calculator opens the same one. The other way round needs nothing here: the calculator already writes down which
// profiles each game account used, and the Battle Center reads that (march.js).
(() => {
  if (window.top !== window || !/\/troops\.html$/.test(location.pathname)) return;
  const RECENT = 'troopCalc.v1.rsRecent';   // { game account: [profile ids, most recent first] }
  const seen = {};   // the last profile known for each game account
  const slot = () => window.__respawnSlot || new URLSearchParams(location.search).get('rsacct') || '';
  const top = () => { try { return String((JSON.parse(localStorage.getItem(RECENT) || '{}')[slot()] || [])[0] || ''); } catch (_) { return ''; } };

  seen[slot()] = top();   // the calculator opens this one by itself

  function follow() {
    const sel = document.getElementById('profileSelect'), id = top();
    if (!sel || sel.disabled || !id) return;
    if (sel.value === id) { seen[slot()] = id; return; }
    // Only when it was picked somewhere else, so choosing "unsaved" here isn't undone.
    if (seen[slot()] === id || ![...sel.options].some((o) => o.value === id)) return;
    seen[slot()] = id;
    sel.value = id;
    sel.dispatchEvent(new Event('change', { bubbles: true }));
  }
  addEventListener('storage', (e) => { if (e.key === RECENT) follow(); });
  addEventListener('focus', follow);
  document.addEventListener('visibilitychange', () => { if (!document.hidden) follow(); });
  // A profile picked here is known already.
  document.addEventListener('change', (e) => { if (e.target.id === 'profileSelect') setTimeout(() => { seen[slot()] = top(); }, 1000); });
})();
