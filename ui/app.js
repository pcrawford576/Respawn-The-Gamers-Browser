// Respawn browser chrome. Talks to Rust via Tauri IPC.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (s) => document.querySelector(s);
const tabsEl = $('#tabs');
const address = $('#address');
let state = null;

const ICON_PIN = '<svg viewBox="0 0 24 24"><path d="M16 3v2l-1 1v5l3 3v2h-5v5l-1 1-1-1v-5H6v-2l3-3V6L8 5V3z"/></svg>';
const ICON_CLOSE = '<svg viewBox="0 0 24 24"><path d="M18.3 5.7 12 12l6.3 6.3-1.4 1.4L12 13.4l-6.3 6.3-1.4-1.4L10.6 12 4.3 5.7l1.4-1.4 6.3 6.3 6.3-6.3z"/></svg>';

function hostOf(url) {
  try { return new URL(url).hostname.replace(/^www\./, ''); } catch { return ''; }
}

function render() {
  if (!state) return;
  document.body.classList.toggle('game', state.game_mode);
  $('#autoclick-pill').hidden = !state.autoclick;
  $('#attack-btn').classList.toggle('active', !!state.settings?.attack_alert);
  $('#shield').classList.toggle('on', state.adblock_active);
  $('#shield').title = state.adblock_active ? 'Ad & tracker blocking: on' : 'Ad & tracker blocking: off';

  renderTabs();

  // Address bar (don't clobber what the user is typing)
  const active = state.tabs.find((t) => t.id === state.active);
  if (document.activeElement !== address) address.value = active ? active.url : '';

  renderAccountsLabel();
  renderKeyHints();
  renderGrip();
  document.body.classList.toggle('fullscreen', !!state.fullscreen);

  // Sidebar
  document.querySelectorAll('.rail-btn').forEach((b) =>
    b.classList.toggle('active', b.dataset.panel === state.sidebar));
}

// The tabs the strip shows: the clan of the tab you're on (or every tab with "Show all tabs" in the clan picker).
function shownTabs() {
  if (!state) return [];
  if (state.settings?.tabs_all || !state.groups) return state.tabs;
  return state.tabs.filter((t) => t.group === state.group);
}

const newMessages = (n) => (n === 1 ? '1 new message' : `${n} new messages`);

function renderClanPicker() {
  const btn = $('#clan-tabs-btn');
  const groups = state.groups || [];
  const used = groups.filter((g) => g.tabs > 0);
  // Only worth showing once there's more than one group to pick from.
  btn.hidden = groups.length < 2 && !state.settings?.tabs_all;
  const all = !!state.settings?.tabs_all;
  const cur = groups.find((g) => g.id === state.group);
  // "[WoS] Walking on Sunshine Main" → "Walking on Sunshine Main" on the button (the tag is the same for every clan).
  $('#clan-tabs-label').textContent = all ? 'All tabs' : (cur?.name || 'Other tabs').replace(/^\[[^\]]*\]\s*/, '');
  const others = all ? 0 : state.tabs.length - shownTabs().length;
  const more = $('#clan-tabs-more');
  more.hidden = !others;
  more.textContent = `+${others}`;
  btn.classList.toggle('all', all);
  // Private messages in the game: flashes until you've been to each account's tab.
  const chats = groups.filter((g) => g.chats > 0);
  btn.classList.toggle('chat', chats.length > 0);
  btn.title = (all ? 'Showing every tab' : `Showing ${cur?.name || 'Other tabs'}`) +
    (others ? ` · ${others} more tab${others === 1 ? '' : 's'} in ${used.length - 1} other group${used.length === 2 ? '' : 's'}` : '') +
    chats.map((g) => `\n${newMessages(g.chats)} in ${g.name}`).join('') +
    '\nClick to pick a clan and see its accounts';
}

function renderTabs() {
  // Don't rebuild the strip under the mouse while a tab is being dragged.
  if (drag) { drag.pendingRender = true; return; }
  renderClanPicker();
  tabsEl.innerHTML = '';
  for (const t of shownTabs()) {
    const el = document.createElement('div');
    el.dataset.id = t.id;
    const isActive = t.id === state.active;
    el.className = 'tab' + (isActive ? ' active' : '') + (t.pinned ? ' pinned' : '') +
      (t.discarded ? ' sleeping' : '') + (t.chats ? ' chat' : '') + (t.loading && !t.discarded ? ' loading' : '');
    const status = t.discarded ? 'Unloaded — click to reload'
      : !isActive ? 'Hibernating — still loaded, using minimal resources' : '';
    // A tab's own name prefixes its title: "Basketkase – Total Battle".
    const tabName = t.name;
    el.title = (tabName ? tabName + '\n' : '') + (t.title || t.url) + (status ? '\n' + status : '') +
      (t.chats ? `\n${newMessages(t.chats)}` : '') +
      (t.pinned ? '\nKept loaded (never unloaded)' : '') + '\nRight-click to save the account';
    const baseTitle = t.title || hostOf(t.url) || 'New Tab';
    // With a name, keep just the site part ("Total Battle: Tactical War Game" → "Total Battle").
    const label = tabName
      ? `${tabName} – ${baseTitle.split(/:| \| | - | — /)[0].trim() || baseTitle}`
      : baseTitle;
    const letter = (hostOf(t.url) || label || '?')[0].toUpperCase();
    el.innerHTML = `
      <span class="mono-icon">${t.url ? escapeHtml(letter) : '+'}</span>
      <span class="title"></span>
      ${t.discarded ? '<span class="zz">zz</span>' : ''}
      ${t.url ? `<button class="pin" title="${t.pinned ? 'Kept loaded — click to allow unloading' : 'Keep this tab loaded (for games)'}">${ICON_PIN}</button>` : ''}
      <button class="close" title="Close tab">${ICON_CLOSE}</button>`;
    el.querySelector('.title').textContent = label;
    el.addEventListener('mousedown', (e) => {
      if (e.button === 1) { e.preventDefault(); invoke('close_tab', { id: t.id }); }
    });
    el.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      invoke('tab_menu', { id: t.id });
    });
    el.addEventListener('click', (e) => {
      if (suppressClick) { suppressClick = false; return; }
      if (e.target.closest('.close')) invoke('close_tab', { id: t.id });
      else if (e.target.closest('.pin')) invoke('toggle_pin', { id: t.id });
      else if (t.id !== state.active || t.discarded) invoke('activate_tab', { id: t.id });
    });
    tabsEl.appendChild(el);
  }
}

// ---------- drag tabs to reorder ----------
let drag = null;          // { el, id, startX, offsetX, active }
let suppressClick = false;

tabsEl.addEventListener('pointerdown', (e) => {
  const el = e.target.closest('.tab');
  if (!el || e.button !== 0 || e.target.closest('.close, .pin')) return;
  drag = { el, id: Number(el.dataset.id), startX: e.clientX, active: false, pendingRender: false };
  el.setPointerCapture(e.pointerId);
});

tabsEl.addEventListener('pointermove', (e) => {
  if (!drag) return;
  const dx = e.clientX - drag.startX;
  if (!drag.active) {
    if (Math.abs(dx) < 6) return; // small wiggles still count as a click
    drag.active = true;
    drag.el.classList.add('dragging');
    tabsEl.classList.add('reordering');
  }
  // Move the tab's slot when the pointer crosses a neighbour's midpoint.
  const prev = drag.el.previousElementSibling;
  const next = drag.el.nextElementSibling;
  if (prev && e.clientX < prev.getBoundingClientRect().left + prev.offsetWidth / 2) {
    tabsEl.insertBefore(drag.el, prev);
  } else if (next && e.clientX > next.getBoundingClientRect().left + next.offsetWidth / 2) {
    tabsEl.insertBefore(next, drag.el);
  }
  // Keep the dragged tab under the pointer.
  const slot = drag.el.getBoundingClientRect().left - (parseFloat(drag.el.style.translate) || 0);
  const half = drag.el.offsetWidth / 2;
  const min = tabsEl.getBoundingClientRect().left - slot;
  const max = tabsEl.getBoundingClientRect().right - slot - drag.el.offsetWidth;
  const x = Math.max(min, Math.min(max, e.clientX - slot - half));
  drag.el.style.translate = `${x}px 0`;
});

function endDrag() {
  if (!drag) return;
  const d = drag;
  drag = null;
  d.el.classList.remove('dragging');
  d.el.style.translate = '';
  tabsEl.classList.remove('reordering');
  if (d.active) {
    suppressClick = true;
    setTimeout(() => (suppressClick = false), 0);
    // The strip may show only one clan's tabs: place the tab next to its new neighbour in the full list.
    const order = [...tabsEl.children].map((x) => Number(x.dataset.id));
    const k = order.indexOf(d.id);
    const from = state.tabs.findIndex((t) => t.id === d.id);
    const rest = state.tabs.filter((t) => t.id !== d.id).map((t) => t.id);
    const index = k > 0 ? rest.indexOf(order[k - 1]) + 1 : order.length > 1 ? rest.indexOf(order[1]) : from;
    if (index !== from) {
      // Update locally right away so the strip doesn't jump back, then tell Rust.
      const [t] = state.tabs.splice(from, 1);
      state.tabs.splice(index, 0, t);
      invoke('move_tab', { id: d.id, index });
    }
  }
  if (d.pendingRender || d.active) renderTabs();
}
tabsEl.addEventListener('pointerup', endDrag);
tabsEl.addEventListener('pointercancel', endDrag);

// ---------- switch tabs with the keyboard ----------
function cycleTab(step) {
  const tabs = shownTabs();   // within the clan the strip shows
  if (tabs.length < 2) return;
  const i = tabs.findIndex((t) => t.id === state.active);
  const next = tabs[(i + step + tabs.length) % tabs.length];
  invoke('activate_tab', { id: next.id });
}

function escapeHtml(s) {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

// ---------- events from Rust ----------
listen('state', (e) => { state = e.payload; render(); });

listen('stats', (e) => {
  const s = e.payload;
  const pct = s.cap_mb ? Math.min(100, (s.mem_mb / s.cap_mb) * 100) : 0;
  const bar = $('#mem-bar');
  bar.style.width = pct + '%';
  bar.classList.toggle('warn', pct > 70 && pct <= 90);
  bar.classList.toggle('hot', pct > 90);
  $('#mem-text').textContent = `${s.mem_mb} / ${s.cap_mb || '∞'} MB`;
  $('#tab-text').textContent = s.sleeping ? `${s.tabs} (${s.sleeping} asleep)` : `${s.tabs}`;
  $('#block-text').textContent = s.blocked_domains ? `${s.blocked_domains} domains` : 'off';
});

let toastTimer;
function toast(text, ms = 2800) {
  const t = $('#toast');
  t.textContent = text;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), ms);
}
listen('toast', (e) => toast(e.payload));

invoke('get_state').then((s) => { state = s; render(); });

// ---------- controls ----------
$('#newtab').addEventListener('click', () => invoke('new_tab', {}));
$('#clan-tabs-btn').addEventListener('click', () => invoke('clan_tabs_menu'));
$('#tabstrip').addEventListener('dblclick', (e) => {
  if (e.target === e.currentTarget || e.target.id === 'tabs') invoke('new_tab', {});
});

document.querySelectorAll('[data-nav]').forEach((b) =>
  b.addEventListener('click', () => invoke('nav_action', { action: b.dataset.nav })));

// ---------- address bar + inline autofill ----------
// As you type, the rest of the best-matching site from your history is filled
// in and selected: keep typing to refine, Backspace to drop it, Tab/→ to accept,
// Enter to go.
let completion = null; // { text, url } currently shown in the bar
let completeSeq = 0;

address.addEventListener('input', async (e) => {
  completion = null;
  const typed = address.value;
  // Only autofill when adding characters at the end, never on delete/paste-edit.
  if (!e.inputType || !e.inputType.startsWith('insert')) return;
  if (address.selectionStart !== typed.length || !typed.trim()) return;
  const seq = ++completeSeq;
  let c = null;
  try { c = await invoke('complete', { input: typed }); } catch { return; }
  // Drop stale answers if the user kept typing.
  if (seq !== completeSeq || address.value !== typed || !c) return;
  if (!c.text.toLowerCase().startsWith(typed.trimStart().toLowerCase())) return;
  const lead = typed.length - typed.trimStart().length;
  const full = typed + c.text.slice(typed.length - lead);
  address.value = full;
  address.setSelectionRange(typed.length, full.length);
  completion = { text: full, url: c.url };
});

$('#omnibox').addEventListener('submit', (e) => {
  e.preventDefault();
  const value = address.value.trim();
  if (!value) return;
  const input = completion && address.value === completion.text ? completion.url : value;
  completion = null;
  invoke('navigate', { input });
  address.blur();
});

address.addEventListener('focus', () => setTimeout(() => address.select(), 0));
address.addEventListener('blur', () => { completion = null; });
address.addEventListener('keydown', (e) => {
  const hasFill = address.selectionStart !== address.selectionEnd &&
    address.selectionEnd === address.value.length && completion;
  if ((e.key === 'Tab' || e.key === 'ArrowRight' || e.key === 'End') && hasFill) {
    e.preventDefault();
    address.setSelectionRange(address.value.length, address.value.length);
  } else if (e.key === 'Escape') {
    if (hasFill) {
      address.value = address.value.slice(0, address.selectionStart);
      completion = null;
    } else {
      address.blur();
      render();
    }
  }
});

document.querySelectorAll('.rail-btn').forEach((b) =>
  b.addEventListener('click', () => invoke('toggle_sidebar', { panel: b.dataset.panel })));

$('#gamemode').addEventListener('click', () => invoke('toggle_game_mode'));
// Only shown while the auto clicker runs; clicking it stops it.
$('#autoclick-pill').addEventListener('click', () => { if (state?.autoclick) invoke('run_action', { action: 'autoclick' }); });

// ---------- keyboard shortcuts (set in Settings → Keyboard shortcuts) ----------
const KEY_ACTIONS = [
  ['prev_tab', 'Previous tab'],
  ['next_tab', 'Next tab'],
  ['fullscreen', 'Full-screen game view'],
  ['game_mode', 'Game Mode', 'works in any program'],
  ['capture', 'Screen capture & markup'],
  ['new_tab', 'New tab'],
  ['close_tab', 'Close tab'],
  ['reload', 'Reload page'],
  ['address', 'Go to the address bar'],
  ['autoclick', 'Auto clicker on / off', 'works in any program'],
  ['march_next', 'Battle Center: copy the next count', 'while its panel is open'],
];
// The march helper's row only shows for the accounts that have it.
const keyShown = (action) => action !== 'march_next' || !!ccAcct?.march;
// These are registered system-wide (Rust), so the browser bar ignores them.
const GLOBAL_KEYS = ['game_mode', 'autoclick', 'march_next'];
const keybinds = () => state?.settings?.keybinds || {};

// Same key names as the in-page script (Rust side): "Ctrl+Shift+G", "Q", "F12"…
function keyName(e) {
  const c = e.code || '';
  if (/^Key[A-Z]$/.test(c)) return c.slice(3);
  if (/^Digit\d$/.test(c)) return c.slice(5);
  if (/^F\d{1,2}$/.test(c)) return c;
  const named = { Tab: 'Tab', Space: 'Space', Enter: 'Enter', Backquote: '`', Minus: '-', Equal: '=',
    BracketLeft: '[', BracketRight: ']', Semicolon: ';', Quote: "'", Comma: ',', Period: '.', Slash: '/',
    Backslash: '\\', PageUp: 'PageUp', PageDown: 'PageDown', Home: 'Home', End: 'End', Insert: 'Insert',
    Delete: 'Delete', ArrowLeft: 'Left', ArrowRight: 'Right', ArrowUp: 'Up', ArrowDown: 'Down' };
  if (named[c]) return named[c];
  if (/^Numpad\d$/.test(c)) return 'Num' + c.slice(6);
  return null;
}
const comboOf = (e) => {
  const k = keyName(e);
  return k ? (e.ctrlKey ? 'Ctrl+' : '') + (e.altKey ? 'Alt+' : '') + (e.shiftKey ? 'Shift+' : '') + k : null;
};

document.addEventListener('keydown', (e) => {
  if (!$('#settings').hidden || !$('#acct-modal').hidden || e.repeat) return;
  const typing = e.target.closest && e.target.closest('input, textarea, select');
  // ← / → also switch tabs while the browser bar has focus.
  if (!typing && !e.ctrlKey && !e.altKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
    e.preventDefault();
    cycleTab(e.key === 'ArrowLeft' ? -1 : 1);
    return;
  }
  if (e.ctrlKey && e.key === 'Tab') {
    e.preventDefault();
    cycleTab(e.shiftKey ? -1 : 1);
    return;
  }
  const combo = comboOf(e);
  if (!combo) return;
  const action = Object.keys(keybinds()).find((a) => keybinds()[a] === combo);
  if (!action || GLOBAL_KEYS.includes(action)) return; // handled system-wide
  const plain = !e.ctrlKey && !e.altKey && !/^F\d/.test(combo);
  if (plain && typing) return;
  e.preventDefault();
  if (action === 'address') address.focus();
  else if (action === 'capture') window.startCapture && window.startCapture();
  else invoke('run_action', { action });
});

listen('focus-address', () => { address.focus(); address.select(); });

$('#fullscreen-btn').addEventListener('click', () => invoke('run_action', { action: 'fullscreen' }));

function renderKeyHints() {
  const k = keybinds();
  const parts = [];
  if (k.prev_tab || k.next_tab) parts.push(`${[k.prev_tab, k.next_tab].filter(Boolean).join('/')} switch tabs`);
  if (k.fullscreen) parts.push(`${k.fullscreen} full screen`);
  if (k.game_mode) parts.push(`${k.game_mode} game mode`);
  if (k.capture) parts.push(`${k.capture} capture`);
  if (k.autoclick) parts.push(`${k.autoclick} auto click`);
  $('#hints').textContent = parts.join(' · ');
  document.querySelectorAll('[data-key-for]').forEach((el) => {
    el.textContent = k[el.dataset.keyFor] || '';
    el.hidden = !k[el.dataset.keyFor];
  });
}

// Settings: shortcut editor
let kbDraft = {};
let kbListening = null;
function renderKeybinds() {
  const box = $('#keybinds');
  box.innerHTML = '';
  for (const [action, label, note] of KEY_ACTIONS) {
    if (!keyShown(action)) continue;
    const row = document.createElement('div');
    row.className = 'kb-row';
    const cur = kbDraft[action] || '';
    row.innerHTML = `<span>${label}${note ? `<span class="kb-note">(${note})</span>` : ''}</span>
      <button type="button" class="kb-key${cur ? '' : ' empty'}${kbListening === action ? ' listening' : ''}">${
        kbListening === action ? 'Press keys…' : cur || 'Not set'}</button>`;
    row.querySelector('button').onclick = () => { kbListening = action; $('#kb-msg').textContent = ''; renderKeybinds(); };
    box.appendChild(row);
  }
}
// Captures the next key press while a shortcut button is listening.
document.addEventListener('keydown', (e) => {
  if (!kbListening) return;
  if (['Control', 'Shift', 'Alt', 'Meta'].includes(e.key)) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  const action = kbListening;
  if (e.key === 'Escape') { kbListening = null; renderKeybinds(); return; }
  if (e.key === 'Backspace' && !e.ctrlKey && !e.altKey) { kbDraft[action] = ''; kbListening = null; renderKeybinds(); return; }
  const combo = comboOf(e);
  if (!combo) { $('#kb-msg').textContent = "That key can't be used — try another."; return; }
  if (GLOBAL_KEYS.includes(action) && !e.ctrlKey && !e.altKey && !/^F\d/.test(combo)) {
    const name = KEY_ACTIONS.find(([a]) => a === action)[1];
    $('#kb-msg').textContent = `"${name}" works in every program, so it needs Ctrl or Alt (or an F key).`;
    return;
  }
  const clash = Object.keys(kbDraft).find((a) => a !== action && kbDraft[a] === combo);
  if (clash) {
    kbDraft[clash] = '';
    const name = KEY_ACTIONS.find(([a]) => a === clash)[1];
    if (keyShown(clash)) $('#kb-msg').textContent = `${combo} was used for "${name}" — that one is now not set.`;
  }
  kbDraft[action] = combo;
  kbListening = null;
  renderKeybinds();
}, true);
$('#kb-reset').addEventListener('click', () => {
  kbDraft = { prev_tab: 'Q', next_tab: 'W', fullscreen: 'F12', game_mode: 'Ctrl+Shift+G', capture: 'Ctrl+Shift+X',
    new_tab: 'Ctrl+T', close_tab: 'Ctrl+W', reload: 'Ctrl+R', address: 'Ctrl+L', autoclick: 'F11', march_next: 'F9' };
  kbListening = null;
  $('#kb-msg').textContent = 'Defaults restored — click Save to keep them.';
  renderKeybinds();
});

// No browser right-click menu on the chrome itself (except in text fields).
document.addEventListener('contextmenu', (e) => {
  if (!e.target.closest('input, textarea')) e.preventDefault();
});

// ---------- Save account (tab right-click): name, clan and linked game account ----------
const acctModal = $('#acct-modal');
const acctPick = $('#acct-pick');
const acctName = $('#acct-name');
const acctClan = $('#acct-clan');
const acctGame = $('#acct-game');
let acctEditing = 0;
let acctOwnSlot = 0;
let acctLastGameName = '';

const savedAccounts = () => state?.settings?.saved_accounts || [];

// Clans to choose from: your Clan Corner clans, plus any clan a saved account is already in (e.g. while signed out).
function clanChoices() {
  const list = (ccAcct?.signedIn ? ccAcct.clans : []).map((c) => ({ id: c.id, name: c.name, accounts: c.accounts || [] }));
  for (const a of savedAccounts()) {
    if (a.clan_id && !list.some((c) => c.id === a.clan_id)) list.push({ id: a.clan_id, name: a.clan_name || `Clan ${a.clan_id}`, accounts: [] });
  }
  return list;
}

// Linked game accounts in a clan (yours, verified on Clan Corner), plus the one this account already has.
function gameChoices(clanId, current) {
  const c = clanChoices().find((x) => x.id === clanId);
  const list = (c?.accounts || []).map((g) => ({ id: g.id, name: g.name }));
  if (current?.game_account_id && current.clan_id === clanId && !list.some((g) => g.id === current.game_account_id)) {
    list.push({ id: current.game_account_id, name: current.game_account_name || 'Linked account' });
  }
  return list;
}

function fillClanSelect(sel, clanId) {
  sel.innerHTML = '';
  sel.add(new Option('No clan', '0'));
  for (const c of clanChoices()) sel.add(new Option(c.name, String(c.id)));
  sel.value = String(clanId || 0);
  if (sel.value !== String(clanId || 0)) sel.value = '0';
}

// slot: the saved account being edited (its own pairing isn't shown as "used").
function fillGameSelect(sel, clanId, current, slot, usedBy) {
  sel.innerHTML = '';
  sel.add(new Option(clanId ? 'Not linked' : 'Pick a clan first', '0'));
  for (const g of gameChoices(clanId, current)) {
    const other = usedBy(g.id, slot);
    sel.add(new Option(g.name + (other ? `  — now with ${other}` : ''), String(g.id)));
  }
  sel.disabled = !clanId || sel.options.length < 2;
  sel.value = String(current?.clan_id === clanId ? current?.game_account_id || 0 : 0);
  if (!sel.value) sel.value = '0';
}

const usedInSaved = (gameId, slot) => savedAccounts().find((a) => a.game_account_id === gameId && a.slot !== slot)?.name;

// Shows the clan and linked account of whichever saved account the form is about.
function acctShowLinks(a) {
  const clanId = a ? a.clan_id : (ccAcct?.signedIn ? ccAcct.clan : 0);
  fillClanSelect(acctClan, clanId);
  const slot = a ? a.slot : -1;
  fillGameSelect(acctGame, Number(acctClan.value), a, slot, usedInSaved);
  acctLastGameName = a?.game_account_name || '';
}

function acctFormSlot() { return acctPick.value === '' ? acctOwnSlot : Number(acctPick.value); }

function acctCcNote() {
  const note = $('#acct-cc-note');
  if (!ccAcct?.signedIn) {
    note.innerHTML = 'Sign in to Clan Corner (top of the left bar) to pick your clans and linked game accounts.';
  } else if (clanChoices().length && !clanChoices().some((c) => c.accounts.length)) {
    note.innerHTML = 'No linked game accounts yet: add them on Clan Corner in Account settings → My game accounts.';
  } else note.innerHTML = '';
  note.hidden = !note.innerHTML;
}

listen('rename-tab', (e) => {
  acctEditing = e.payload.id;
  acctOwnSlot = e.payload.slot ?? 0;
  // Login dropdown: keep this tab's own login, or switch it to a saved account.
  acctPick.innerHTML = '';
  const own = savedAccounts().find((a) => a.slot === acctOwnSlot);
  $('#acct-title').textContent = own ? 'Edit saved account' : 'Save account';
  acctPick.add(new Option(own ? `${own.name} (this tab's login)` : "This tab's current login", ''));
  for (const a of savedAccounts()) {
    if (a.slot === acctOwnSlot) continue;
    const openElsewhere = state.tabs.some((t) => t.account === a.slot);
    acctPick.add(new Option(a.name + (openElsewhere ? '  — open in another tab' : ''), String(a.slot)));
  }
  acctPick.value = '';
  acctName.value = e.payload.name || own?.name || '';
  acctShowLinks(own);
  acctCcNote();
  acctModal.hidden = false;
  invoke('set_overlay', { open: true });
  setTimeout(() => acctName.focus(), 0);
});

// Fresh clans and linked accounts arrived while the box is open (it asks for them when opening).
function acctRefreshLinks() {
  if (acctModal.hidden) return;
  const clan = Number(acctClan.value), game = Number(acctGame.value);
  fillClanSelect(acctClan, clan);
  const a = savedAccounts().find((x) => x.slot === acctFormSlot());
  const cur = { clan_id: clan, game_account_id: game, game_account_name: acctGame.selectedOptions[0]?.text || '' };
  fillGameSelect(acctGame, Number(acctClan.value), game ? cur : a, a ? a.slot : -1, usedInSaved);
  acctCcNote();
}

acctPick.addEventListener('change', () => {
  const a = savedAccounts().find((x) => String(x.slot) === acctPick.value);
  const own = savedAccounts().find((x) => x.slot === acctOwnSlot);
  acctName.value = a ? a.name : (own?.name || acctName.value);
  acctShowLinks(a || own);
});

acctClan.addEventListener('change', () => {
  const a = savedAccounts().find((x) => x.slot === acctFormSlot());
  fillGameSelect(acctGame, Number(acctClan.value), a, a ? a.slot : -1, usedInSaved);
  acctMatchName();
});

// Picking a linked account names the saved account after it (unless you typed your own name).
acctGame.addEventListener('change', () => {
  const g = gameChoices(Number(acctClan.value)).find((x) => String(x.id) === acctGame.value);
  const typed = acctName.value.trim();
  if (g && (!typed || typed === acctLastGameName)) acctName.value = g.name;
  acctLastGameName = g?.name || '';
});

// Typing a name: a saved account with that name is picked as the login, and a linked account with it is paired.
function acctMatchName() {
  const typed = acctName.value.trim().toLowerCase();
  if (!typed || acctGame.disabled || acctGame.value !== '0') return;
  const g = gameChoices(Number(acctClan.value)).find((x) => x.name.toLowerCase() === typed);
  if (g) { acctGame.value = String(g.id); acctLastGameName = g.name; }
}
acctName.addEventListener('input', () => {
  const typed = acctName.value.trim().toLowerCase();
  const a = savedAccounts().find((x) => x.slot !== acctOwnSlot && x.name.toLowerCase() === typed);
  acctPick.value = a ? String(a.slot) : '';
  acctMatchName();
});
function closeAcctModal() {
  acctModal.hidden = true;
  invoke('set_overlay', { open: false });
}
$('#acct-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const slot = acctPick.value === '' ? null : Number(acctPick.value);
  const clanId = Number(acctClan.value) || 0;
  const gameId = clanId ? Number(acctGame.value) || 0 : 0;
  const links = {
    clanId,
    clanName: clanId ? acctClan.selectedOptions[0]?.text || '' : '',
    gameAccountId: gameId,
    gameAccountName: gameId ? (gameChoices(clanId, savedAccounts().find((x) => x.slot === acctFormSlot())).find((g) => g.id === gameId)?.name || '') : '',
  };
  await invoke('save_account', { id: acctEditing, name: acctName.value, slot, links });
  closeAcctModal();
});
$('#acct-cancel').addEventListener('click', closeAcctModal);
acctModal.addEventListener('click', (e) => { if (e.target === acctModal) closeAcctModal(); });
acctModal.addEventListener('keydown', (e) => { if (e.key === 'Escape') closeAcctModal(); });

// ---------- Manage saved accounts: order, clan groups, linked accounts, names ----------
const mgrModal = $('#mgr-modal');
const mgrList = $('#mgr-list');
let mgr = null;   // { accounts: [...copies], groups: [clan ids, 0 last] }

function mgrClanName(id) {
  if (!id) return 'No clan';
  return clanChoices().find((c) => c.id === id)?.name || mgr.accounts.find((a) => a.clan_id === id)?.clan_name || `Clan ${id}`;
}

listen('manage-accounts', () => {
  const accounts = savedAccounts().map((a) => ({ ...a }));
  // Clan groups: your order first, then your other clans, then clans only saved accounts know; "No clan" last.
  const groups = [];
  const add = (id) => { if (id && !groups.includes(id)) groups.push(id); };
  (state.settings.clan_order || []).forEach(add);
  clanChoices().forEach((c) => add(c.id));
  accounts.forEach((a) => add(a.clan_id));
  groups.push(0);
  mgr = { accounts, groups };
  $('#mgr-note').textContent = ccAcct?.signedIn ? '' : 'Sign in to Clan Corner to group by your clans and pair linked accounts.';
  renderMgr();
  mgrModal.hidden = false;
  invoke('set_overlay', { open: true });
});

function mgrUsedBy(gameId, slot) { return mgr.accounts.find((a) => a.game_account_id === gameId && a.slot !== slot)?.name; }

function renderMgr() {
  mgrList.innerHTML = '';
  mgr.groups.forEach((gid, gi) => {
    const list = mgr.accounts.filter((a) => (a.clan_id || 0) === gid);
    if (gid === 0 && !list.length && mgr.groups.length > 1) return;
    const box = document.createElement('div');
    box.className = 'mgr-group';
    box.dataset.clan = gid;
    const head = document.createElement('div');
    head.className = 'mgr-head';
    head.innerHTML = `<span class="mgr-clan">${escapeHtml(mgrClanName(gid))}</span><span class="mgr-count">${list.length}</span>`;
    if (gid !== 0) {
      const moves = document.createElement('span');
      moves.className = 'mgr-moves';
      moves.innerHTML = `<button type="button" title="Move this clan up" ${gi === 0 ? 'disabled' : ''}>▲</button>` +
        `<button type="button" title="Move this clan down" ${mgr.groups[gi + 1] ? '' : 'disabled'}>▼</button>`;
      const [up, down] = moves.querySelectorAll('button');
      up.onclick = () => mgrMoveGroup(gi, -1);
      down.onclick = () => mgrMoveGroup(gi, 1);
      head.appendChild(moves);
    }
    box.appendChild(head);
    if (!list.length) {
      const empty = document.createElement('div');
      empty.className = 'mgr-empty';
      empty.textContent = 'Drag an account here';
      box.appendChild(empty);
    }
    list.forEach((a) => box.appendChild(mgrRow(a, list)));
    mgrList.appendChild(box);
  });
}

let mgrDrag = null;   // { a, row, ghost, dx, dy, target: { gid, ref, before } }

function mgrStartDrag(e, a, row) {
  if (e.button !== 0) return;
  e.preventDefault();
  const r = row.getBoundingClientRect();
  const ghost = row.cloneNode(true);
  ghost.classList.add('mgr-ghost');
  ghost.style.width = r.width + 'px';
  ghost.querySelector('.mgr-name').value = a.name;
  document.body.appendChild(ghost);
  row.classList.add('dragging');
  mgrDrag = { a, row, ghost, dx: e.clientX - r.left, dy: e.clientY - r.top, target: null };
  mgrMoveDrag(e);
  document.addEventListener('pointermove', mgrMoveDrag);
  document.addEventListener('pointerup', mgrEndDrag);
  document.addEventListener('pointercancel', mgrEndDrag);
}

function mgrClearMarks() {
  mgrList.querySelectorAll('.drop, .before, .after').forEach((x) => x.classList.remove('drop', 'before', 'after'));
}

function mgrMoveDrag(e) {
  const d = mgrDrag;
  if (!d) return;
  d.ghost.style.left = (e.clientX - d.dx) + 'px';
  d.ghost.style.top = (e.clientY - d.dy) + 'px';
  // Near the top or bottom of the list: scroll it.
  const lr = mgrList.getBoundingClientRect();
  if (e.clientY < lr.top + 30) mgrList.scrollTop -= 12;
  else if (e.clientY > lr.bottom - 30) mgrList.scrollTop += 12;
  mgrClearMarks();
  d.target = null;
  d.ghost.hidden = true;   // see what's under the mouse, not the ghost
  const under = document.elementFromPoint(e.clientX, e.clientY);
  d.ghost.hidden = false;
  const box = under?.closest('.mgr-group');
  if (!box || !mgrList.contains(box)) return;
  const gid = Number(box.dataset.clan);
  const row = under.closest('.mgr-row');
  if (row && row !== d.row && row.mgrAccount) {
    const r = row.getBoundingClientRect();
    const before = e.clientY < r.top + r.height / 2;
    row.classList.add(before ? 'before' : 'after');
    d.target = { gid, ref: row.mgrAccount, before };
  } else if (!row) {
    // On the group but not on an account: the end of that group.
    box.classList.add('drop');
    d.target = { gid, ref: null, before: false };
  }
}

function mgrEndDrag() {
  const d = mgrDrag;
  document.removeEventListener('pointermove', mgrMoveDrag);
  document.removeEventListener('pointerup', mgrEndDrag);
  document.removeEventListener('pointercancel', mgrEndDrag);
  if (!d) return;
  mgrDrag = null;
  d.ghost.remove();
  d.row.classList.remove('dragging');
  mgrClearMarks();
  if (d.target) mgrPlace(d.a, d.target.gid, d.target.ref, d.target.before);
}

function mgrRow(a, list) {
  const row = document.createElement('div');
  row.className = 'mgr-row';
  row.mgrAccount = a;
  const open = state.tabs.some((t) => t.account === a.slot);
  row.innerHTML = `<span class="mgr-grip" title="Drag to reorder or move to another clan">⠿</span>
    <input class="mgr-name" maxlength="40" spellcheck="false" title="Name">
    <select class="mgr-game" title="Linked game account"></select>
    <span class="mgr-open" title="Open in a tab">${open ? 'open' : ''}</span>
    <span class="mgr-moves"><button type="button" title="Up">▲</button><button type="button" title="Down">▼</button></span>
    <button type="button" class="mgr-forget" title="Forget this account (its login is deleted once no tab uses it)">✕</button>`;
  const name = row.querySelector('.mgr-name');
  name.value = a.name;
  name.oninput = () => { a.name = name.value; };
  const game = row.querySelector('.mgr-game');
  if (!a.clan_id) {
    // No clan yet: this box picks the clan instead, and moves the account to the end of that clan's group.
    game.title = 'Put this account in a clan';
    game.add(new Option('Pick a clan…', '0'));
    for (const gid of mgr.groups) if (gid) game.add(new Option(mgrClanName(gid), String(gid)));
    game.disabled = game.options.length < 2;
    game.value = '0';
    game.onchange = () => { const gid = Number(game.value) || 0; if (gid) mgrPlace(a, gid, null, false); };
  } else {
  fillGameSelect(game, a.clan_id || 0, a, a.slot, mgrUsedBy);
  game.onchange = () => {
    const id = Number(game.value) || 0;
    const g = gameChoices(a.clan_id, a).find((x) => x.id === id);
    // One saved account per linked account: take it off the other one.
    if (id) mgr.accounts.forEach((o) => { if (o !== a && o.game_account_id === id) { o.game_account_id = 0; o.game_account_name = ''; } });
    a.game_account_id = id;
    a.game_account_name = g?.name || '';
    renderMgr();
  };
  }
  const [up, down] = row.querySelectorAll('.mgr-moves button');
  const i = list.indexOf(a);
  up.disabled = i === 0;
  down.disabled = i === list.length - 1;
  up.onclick = () => mgrPlace(a, a.clan_id || 0, list[i - 1], true);
  down.onclick = () => mgrPlace(a, a.clan_id || 0, list[i + 1], false);
  row.querySelector('.mgr-forget').onclick = () => {
    mgr.accounts.splice(mgr.accounts.indexOf(a), 1);
    $('#mgr-note').textContent = `${a.name} will be forgotten when you save.`;
    renderMgr();
  };
  // Drag by the ⠿ handle (follows the mouse, like dragging tabs: Windows drag-and-drop belongs to Respawn's window).
  row.querySelector('.mgr-grip').addEventListener('pointerdown', (e) => mgrStartDrag(e, a, row));
  return row;
}

// Moves account `a` into clan group `gid`, before/after account `ref` (or to the end of the group).
function mgrPlace(a, gid, ref, before) {
  if (!a || ref === a) return;
  if ((a.clan_id || 0) !== gid) {
    // A linked account belongs to one clan: moving to another clan unpairs it.
    a.clan_id = gid;
    a.clan_name = gid ? mgrClanName(gid) : '';
    a.game_account_id = 0;
    a.game_account_name = '';
  }
  mgr.accounts.splice(mgr.accounts.indexOf(a), 1);
  let at;
  if (ref) {
    at = mgr.accounts.indexOf(ref) + (before ? 0 : 1);
  } else {
    const last = mgr.accounts.map((x, k) => ((x.clan_id || 0) === gid ? k : -1)).filter((k) => k >= 0).pop();
    at = last === undefined ? mgr.accounts.length : last + 1;
  }
  mgr.accounts.splice(at, 0, a);
  renderMgr();
}

function mgrMoveGroup(i, step) {
  const j = i + step;
  if (j < 0 || !mgr.groups[j]) return;   // "No clan" (0) always stays last
  [mgr.groups[i], mgr.groups[j]] = [mgr.groups[j], mgr.groups[i]];
  renderMgr();
}

function closeMgr() {
  mgrModal.hidden = true;
  mgr = null;
  invoke('set_overlay', { open: false });
}
$('#mgr-cancel').addEventListener('click', closeMgr);
mgrModal.addEventListener('click', (e) => { if (e.target === mgrModal) closeMgr(); });
mgrModal.addEventListener('keydown', (e) => { if (e.key === 'Escape') closeMgr(); });
$('#mgr-save').addEventListener('click', async () => {
  // The list in group order: that's the order Accounts ▾ shows.
  const ordered = mgr.groups.flatMap((gid) => mgr.accounts.filter((a) => (a.clan_id || 0) === gid));
  await invoke('save_accounts_layout', { accounts: ordered, clanOrder: mgr.groups.filter((g) => g !== 0) });
  closeMgr();
});

// ---------- Accounts ▾ ----------
$('#accounts-btn').addEventListener('click', () => invoke('accounts_menu'));

function renderAccountsLabel() {
  const t = state?.tabs.find((x) => x.id === state.active);
  const acc = savedAccounts().find((a) => t && a.slot === t.account);
  $('#accounts-label').textContent = t?.name || acc?.name || 'Accounts';
}

// ---------- Clan Corner account ----------
// Signed in with the same account as clancorner.com. The menu is native (drawn above web pages), built in Rust.
const CC_PERSON = $('#cc-avatar').innerHTML;
let ccLastCheck = 0;
let ccAcct = null;   // the Clan Corner account as last read (clans and linked game accounts, for the account boxes)

function renderCc(a) {
  if (!a) return;
  ccAcct = a;
  if (typeof acctRefreshLinks === 'function') acctRefreshLinks();
  if (mgr) renderMgr();
  const name = a.signedIn ? (a.gameName || a.username) : '';
  $('#rec-btn').hidden = !a.recorder;
  $('#march-btn').hidden = $('#attack-btn').hidden = !a.march;
  const btn = $('#cc-btn');
  const av = $('#cc-avatar');
  btn.classList.toggle('signed-in', !!a.signedIn);
  const clan = a.clans?.find((c) => c.id === a.clan);
  btn.classList.toggle('offline', !!a.offline);
  $('#cc-label').textContent = a.signedIn ? name : 'Sign in';
  btn.title = !a.signedIn ? 'Clan Corner: sign in with the same account as clancorner.com'
    : `Clan Corner: ${name}${a.username !== name ? ` (${a.username})` : ''}` + (clan ? `\nClan: ${clan.name}` : '')
      + (a.offline ? '\nCan\'t reach Clan Corner right now' : '') + '\nClick for your account, clan and sign out';
  if (a.signedIn && a.avatar) {
    av.innerHTML = '';
    const img = document.createElement('img');
    img.alt = '';
    img.src = a.avatar;
    img.onerror = () => { av.textContent = initials(name); };
    av.appendChild(img);
  } else if (a.signedIn) {
    av.textContent = initials(name);
  } else {
    av.innerHTML = CC_PERSON;
  }
}

function initials(name) {
  const parts = String(name || '?').replace(/@.*/, '').split(/[\s._-]+/).filter(Boolean);
  return ((parts[0]?.[0] || '?') + (parts.length > 1 ? parts[1][0] : '')).toUpperCase();
}

function checkCc() {
  ccLastCheck = Date.now();
  invoke('cc_account').then(renderCc).catch(() => {});
}

listen('cc-account', (e) => renderCc(e.payload));
$('#cc-btn').addEventListener('click', () => invoke('cc_menu'));
// The Recording window (the two site admins): the button opens it and closes it.
$('#rec-btn').addEventListener('click', () => invoke('toggle_recorder'));
listen('recorder', (e) => {
  const b = $('#rec-btn');
  b.classList.toggle('active', e.payload.open);
  b.classList.toggle('recording', e.payload.recording);
  b.title = e.payload.recording ? 'Recording is on. Click to end it and close the Recording window'
    : e.payload.open ? 'Close the Recording window'
      : 'Open the Recording window: record the game\'s network and your clicks';
});
// Attack Alert (the two site admins): the button turns it on and off; it goes red while an attack is on its way.
let attackTimer;
$('#attack-btn').addEventListener('click', () => invoke('toggle_attack_alert').catch(() => {}));
$('#attack-btn').addEventListener('mouseenter', async (e) => {
  const lines = await invoke('attack_status').catch(() => []);
  $('#attack-btn').title = state?.settings?.attack_alert
    ? ['Attack Alert is on. Click to turn it off', ...(lines.length ? lines : ['No game tabs open'])].join('\n')
    : 'Attack Alert is off. Click to turn it on: when somebody attacks you, Respawn goes to that account and opens the tree';
});
listen('attack', (e) => {
  const { text, secs } = e.payload, b = $('#attack-btn');
  toast(text, secs ? 9000 : 6000);
  if (!secs) return;
  b.classList.add('recording');   // red, pulsing
  clearTimeout(attackTimer);
  attackTimer = setTimeout(() => b.classList.remove('recording'), Math.min(secs, 3600) * 1000);
});
checkCc();
// Catch a sign-out made on the website (or a new picture) when Respawn comes back to the front, at most every 5 minutes.
window.addEventListener('focus', () => { if (Date.now() - ccLastCheck > 5 * 60 * 1000) checkCc(); });

// ---------- sidebar panel width: drag the strip between the panel and the page ----------
// Must match main.rs: RAIL, GRIP, PANEL_MIN, PAGE_MIN and fit_panel().
const RAIL_W = 52, GRIP_W = 6, PANEL_MIN = 280, PAGE_MIN = 360;
const fitPanel = (w) => Math.max(Math.min(PANEL_MIN, w), Math.min(w, window.innerWidth - RAIL_W - GRIP_W - PAGE_MIN));
const grip = $('#panel-grip');
const dragView = $('#panel-drag');
let panelDrag = null;

function renderGrip() {
  const show = !!(state && state.sidebar && !state.fullscreen && !panelDrag);
  grip.hidden = !show;
  if (show) grip.style.left = (RAIL_W + fitPanel(state.panel_width)) + 'px';
}
window.addEventListener('resize', renderGrip);

function dragTo(x) {
  panelDrag.width = Math.round(Math.max(PANEL_MIN, fitPanel(x - RAIL_W)));
  $('.pd-panel').style.width = panelDrag.width + 'px';
  $('#pd-size').textContent = panelDrag.width + ' px';
}

grip.addEventListener('pointerdown', (e) => {
  if (!state?.sidebar) return;
  e.preventDefault();
  panelDrag = { panel: state.sidebar, width: fitPanel(state.panel_width) };
  // The pages are hidden while dragging (they'd swallow the mouse), and come back at the new size.
  invoke('set_overlay', { open: true });
  grip.hidden = true;
  dragView.hidden = false;
  dragTo(e.clientX);
  dragView.setPointerCapture?.(e.pointerId);
});
dragView.addEventListener('pointermove', (e) => { if (panelDrag) dragTo(e.clientX); });
const endPanelDrag = async () => {
  if (!panelDrag) return;
  const { panel, width } = panelDrag;
  panelDrag = null;
  dragView.hidden = true;
  await invoke('set_panel_width', { panel, width });
  await invoke('set_overlay', { open: false });
  renderGrip();
};
dragView.addEventListener('pointerup', endPanelDrag);
dragView.addEventListener('pointercancel', endPanelDrag);
dragView.addEventListener('lostpointercapture', endPanelDrag);

// ---------- settings ----------
const modal = $('#settings');

function openSettings() {
  const s = state.settings;
  $('#s-engine').value = s.search_engine;
  $('#s-mem').value = s.mem_cap_mb;
  $('#s-gmem').value = s.game_mem_cap_mb;
  $('#s-idle').value = s.discard_idle_min;
  $('#s-renderers').value = s.renderer_limit;
  $('#s-adblock').checked = s.adblock;
  $('#s-extra').value = (s.extra_blocked || []).join('\n');
  $('#s-history').checked = s.save_history !== false;
  $('#s-restore').checked = s.restore_session !== false;
  $('#s-autounload').checked = !!s.auto_unload;
  $('#s-acms').value = s.autoclick_ms || 100;
  kbDraft = { ...(s.keybinds || {}) };
  kbListening = null;
  $('#kb-msg').textContent = '';
  renderKeybinds();
  $('#s-isolate').checked = s.isolate_tabs !== false;
  $('#s-chat').checked = s.chat_alerts !== false;
  $('#s-dsplit').checked = s.discord_split !== false;
  $('#s-deepl').value = s.deepl_key || '';
  $('#s-trto').value = s.translate_to || 'EN-US';
  $('#s-trauto').checked = s.auto_translate !== false;
  modal.hidden = false;
  invoke('set_overlay', { open: true });
}

function closeSettings() {
  modal.hidden = true;
  invoke('set_overlay', { open: false });
}

$('#settings-btn').addEventListener('click', openSettings);
$('#settings-close').addEventListener('click', closeSettings);
modal.addEventListener('click', (e) => { if (e.target === modal) closeSettings(); });
document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !modal.hidden) closeSettings(); });

$('#clear-history').addEventListener('click', () => invoke('clear_history'));

$('#settings-save').addEventListener('click', async () => {
  const num = (sel) => Math.max(0, parseInt($(sel).value, 10) || 0);
  const settings = {
    ...state.settings, // keep values that aren't on this form
    search_engine: $('#s-engine').value,
    mem_cap_mb: num('#s-mem'),
    game_mem_cap_mb: num('#s-gmem'),
    discard_idle_min: num('#s-idle'),
    renderer_limit: Math.min(32, num('#s-renderers')),
    adblock: $('#s-adblock').checked,
    extra_blocked: $('#s-extra').value.split('\n').map((l) => l.trim()).filter(Boolean),
    save_history: $('#s-history').checked,
    restore_session: $('#s-restore').checked,
    auto_unload: $('#s-autounload').checked,
    keybinds: { ...kbDraft },
    autoclick_ms: Math.max(10, num('#s-acms') || 100),
    isolate_tabs: $('#s-isolate').checked,
    chat_alerts: $('#s-chat').checked,
    discord_split: $('#s-dsplit').checked,
    deepl_key: $('#s-deepl').value.trim(),
    translate_to: $('#s-trto').value,
    auto_translate: $('#s-trauto').checked,
  };
  await invoke('save_settings', { settings });
  closeSettings();
});
