// March helper (march.rs): the troop counts for your march, beside the game. You enter them in the game yourself:
// this page never reads the game or sends it anything.
//
// It runs on the clan site's troops-engine.js address (a page with nothing else on it, so the calculator itself isn't
// open twice) and uses that same engine, the unit list and your saved profiles. Profiles are only read, never saved.
(() => {
  if (window.top !== window || location.pathname !== '/troops-engine.js') return;

  const css = new CSSStyleSheet();
  css.replaceSync(`
    :root { color-scheme: dark; }
    * { box-sizing: border-box; }
    html, body { margin: 0; background: #0e1016; color: #e7e9f3; font: 13px "Segoe UI", system-ui, sans-serif; }
    body > pre { display: none; }
    [hidden] { display: none !important; }
    main { padding: 12px; max-width: 560px; }
    .top { position: sticky; top: 34px; background: #0e1016; padding-bottom: 6px; z-index: 1; }
    label, .muted { color: #a0a5bb; font-size: 12px; }
    select, input[type=text] { width: 100%; height: 32px; padding: 0 8px; border: 1px solid #343a4d; border-radius: 7px;
      background: #171a24; color: #e7e9f3; font: inherit; }
    .line { display: flex; gap: 8px; align-items: center; margin-top: 8px; }
    .line > .grow { flex: 1; min-width: 0; }
    .limits { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; margin-top: 8px; }
    .limits.two { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .row .times { font-size: 13px; font-weight: 600; color: #a0a5bb; }
    .row .times.more { color: #ffcf70; }
    .row.now .copy .times { color: #0b1712; }
    .tabs { margin-top: 0; }
    /* Training has more boxes: they scroll away, so the troops get the room. */
    .training .top { position: static; }
    .training .row { scroll-margin-top: 60px; }
    .sums { margin-top: 6px; line-height: 1.45; }
    .nm small { display: block; font-size: 11px; color: #a0a5bb; overflow: hidden; text-overflow: ellipsis; }
    .row.now .copy small { color: #0b1712; }
    .limits input { font-size: 15px; font-weight: 600; }
    .used { font-size: 11px; color: #a0a5bb; }
    .over { color: #ff8099; }
    button { height: 32px; padding: 0 10px; border: 1px solid #343a4d; border-radius: 7px; background: #171a24;
      color: #e7e9f3; font: inherit; cursor: pointer; }
    button:hover { border-color: #3df5a7; }
    button:focus-visible, select:focus-visible, input:focus-visible { outline: 2px solid #3df5a7; outline-offset: 1px; }
    button.on { border-color: #3df5a7; color: #3df5a7; }
    h2 { font-size: 12px; font-weight: 600; color: #a0a5bb; margin: 14px 0 4px; }
    .row { display: flex; gap: 4px; margin-bottom: 3px; scroll-margin: 220px 0 170px; }
    .row .copy { flex: 1; min-width: 0; height: 48px; padding: 0 10px 0 4px; display: flex; align-items: center; gap: 8px; text-align: left; }
    .row .nm { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .row .was { font-size: 11px; color: #a0a5bb; white-space: nowrap; }
    .row .ct { font-size: 16px; font-weight: 600; font-variant-numeric: tabular-nums; }
    .row .mark { width: 12px; flex: none; color: #3df5a7; }
    .row.next .copy { border-color: #3df5a7; background: #14261f; }
    .row.now .copy { background: #3df5a7; border-color: #3df5a7; }
    .row.now .copy, .row.now .copy span { color: #0b1712; text-decoration: none; }
    .row.done .nm, .row.done .ct { color: #7f859c; text-decoration: line-through; }
    .row .hide { height: 48px; }
    .row .small { width: 28px; height: 48px; padding: 0; }
    .row .pic { width: 40px; height: 40px; flex: none; border-radius: 5px; display: grid; place-items: center;
      background: #232838; font-size: 12px; font-weight: 600; }
    .row.done .pic { opacity: .45; }
    .row.now .pic { opacity: 1; }
    .row.now .copy div.pic { color: #e7e9f3; }
    .foot { position: sticky; bottom: 0; background: #0e1016; padding: 8px 0 4px; }
    #msg { min-height: 34px; padding-top: 6px; position: sticky; top: 0; background: #0e1016; z-index: 2; color: #e7e9f3; }
    .note { color: #ffcf70; margin: 6px 0; }
  `);
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, css];

  const STORE = 'respawnMarch.v1';
  const LIMITS = [['leadership', 'Leadership', 'lead'], ['authority', 'Authority', 'auth'], ['dominance', 'Dominance', 'dom']];
  const SECTIONS = [['Mercenaries', (u) => u.cat === 'M'], ['Monsters', (u) => u.cat === 'X'],
    ['Army', (u) => u.cat === 'G' || u.cat === 'S' || u.cat === 'E']];   // top to bottom, as in the march window
  const TIER_MULT = { epic: 1.9, pvp: 1.7 };
  const ROMAN = ['', 'I', 'II', 'III', 'IV', 'V', 'VI', 'VII', 'VIII', 'IX', 'X'];
  const fmt = (n) => Math.round(n).toLocaleString('en-US');
  // Not the unit's place in the list: that changes when the clan site adds units.
  const keyOf = (u) => `${u.cat}-${u.tier}-${u.name}`;
  const base = (u) => u.name.replace(/ [IVX]+$/, '');
  // With its level, as the game says it: "Whitemane IX" (the calculator calls that one Whitemane II).
  const label = (u) => `${base(u)} ${ROMAN[u.tier] || ''}`.trim();

  // What this panel remembers (on this PC): { order: [unit keys], acct: { slot: { profile, hidden, p: { id: {...} } } } }
  let mem = {};
  try { mem = JSON.parse(localStorage.getItem(STORE) || '{}') || {}; } catch (_) { /* nothing saved */ }
  mem.order = Array.isArray(mem.order) ? mem.order : [];
  mem.acct = mem.acct || {};
  mem.behind = mem.behind !== false;
  mem.digits = mem.digits !== false;
  const save = () => { try { localStorage.setItem(STORE, JSON.stringify(mem)); } catch (_) { /* not kept */ } };

  let slot = new URLSearchParams(location.search).get('rsacct') || '0';
  let now = null, asked = null;   // the troop you're entering, and what Respawn is copying just now
  // Total Battle pastes one behind: Ctrl+V in the game gives what was on the clipboard at the PREVIOUS paste (Pat's
  // recording rec002, Dec 23). So the clipboard runs one troop ahead of the label. `held` is the troop whose count is
  // on it, waiting for its turn; the first one needs one extra paste to get going. Off = plain copy and paste.
  let held = null;
  // What the game picked up with the last paste of a march: the first troop's count again. The next march on this
  // account starts without the extra paste if its first count is the same.
  let primed = null;   // { slot, text }
  // Ctrl+Z over the game (or here) goes back to how it was before the last step: { now, held, primed, ticks, clicked }.
  // That is one paste again when the game missed the paste. When it did take it, it already holds the next count, so
  // undoing the same troop a second time starts with the extra paste instead.
  let log = [], undone = false, tried = null, pasted = false;
  let key = 'F9';   // the "copy next" key, for the messages (Respawn says which)
  let profiles = [], only = false, arrange = false, showHidden = false, ui = null, plan = null, loading = false;
  const acct = () => {
    const a = (mem.acct[slot] = mem.acct[slot] || {});
    a.hidden = a.hidden || [];
    a.p = a.p || {};
    return a;
  };
  // The profile and the list's order are shared with the Troops panel: the calculator keeps, for each game account, the
  // profiles it used, most recent first, and shows those at the top of its list (troops.js, "Respawn").
  const RECENT = 'troopCalc.v1.rsRecent';
  const recentAll = () => { try { return JSON.parse(localStorage.getItem(RECENT) || '{}') || {}; } catch (_) { return {}; } };
  const listed = () => {
    const ids = recentAll()[slot] || [], used = ids.map((id) => profiles.find((p) => p.id === id)).filter(Boolean);
    return [...new Set([...used, ...profiles])];
  };
  const profile = () => ((recentAll()[slot] || []).some((id) => profiles.some((p) => p.id === id))
    ? listed()[0] : profiles.find((p) => p.id === acct().profile) || profiles[0]);
  function pickProfile(id) {
    const all = recentAll();
    all[slot] = [id, ...(all[slot] || []).filter((x) => x !== id)].slice(0, 200);
    try { localStorage.setItem(RECENT, JSON.stringify(all)); } catch (_) { /* not shared */ }
    acct().profile = id;
  }
  const kept = (p) => {
    const k = (acct().p[p.id] = acct().p[p.id] || {});
    k.done = k.done || {};
    k.trained = k.trained || {};   // ticks on the Training tab
    return k;
  };

  function el(tag, props, ...kids) {
    const e = Object.assign(document.createElement(tag), props || {});
    e.append(...kids);
    return e;
  }

  // "115,000", "115K" and "1.2M" all work.
  function number(text) {
    const m = String(text).replace(/[,\s]/g, '').match(/^(\d+(?:\.\d+)?)([kmb]?)$/i);
    return m ? Math.round(parseFloat(m[1]) * ({ k: 1e3, m: 1e6, b: 1e9 }[m[2].toLowerCase()] || 1)) : null;
  }

  // The calculator's own troop pictures, named as in the site's troops.js. Kept, so they don't blink on every redraw.
  const pics = new Map();
  function picture(u) {
    const key = keyOf(u);
    if (pics.has(key)) return pics.get(key);
    const slug = u.name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
    const byRank = (window.TROOP_PIC_BY_RANK || new Set()).has(slug) && ROMAN[u.tier];
    const img = el('img', { className: 'pic', alt: '', draggable: false });
    img.onerror = () => {   // no picture: the troop's initials
      const words = u.name.split(/\s+/).filter((w) => !/^[IVX]+$/.test(w));
      const text = el('div', { className: 'pic', textContent: words.map((w) => w[0]).join('').slice(0, 2).toUpperCase() });
      text.setAttribute('aria-hidden', 'true');
      pics.set(key, text);
      img.replaceWith(text);
    };
    img.src = `/troop-icons/${slug}${byRank ? `-${byRank.toLowerCase()}` : ''}.webp?v=${window.TROOP_ICON_VER || ''}`;
    pics.set(key, img);
    return img;
  }

  /** Known order first; anything new goes in just before the next one that's known. */
  function mergeOrder(auto, saved) {
    const res = saved.filter((k, i) => auto.includes(k) && saved.indexOf(k) === i);
    auto.forEach((k, i) => {
      if (res.includes(k)) return;
      const after = auto.slice(i + 1).find((x) => res.includes(x));
      if (after) res.splice(res.indexOf(after), 0, k); else res.push(k);
    });
    return res;
  }

  /** The same for each part of the march window by itself, so a saved army order can't move the monsters around. */
  function mergeSections(auto, saved, unitOf) {
    return SECTIONS.flatMap(([, test]) => {
      const here = (k) => test(unitOf(k));
      return mergeOrder(auto.filter(here), saved.filter((k) => unitOf(k) && here(k)));
    });
  }

  /** The calculator's plan for a profile with these limits (the same steps as render() in the site's troops.js). */
  function work(p, limits) {
    const TC = window.TroopCalc, d = JSON.parse(p.data);
    const mode = d.mode === 'pvp' ? 'pvp' : 'epic';
    const ids = ((d.selected || {})[mode] || []).filter((i) => TC.units[i]);
    const s = Object.assign({}, TC.DEFAULTS, d.settings, limits);
    s.bonuses = Object.assign({}, (d.settings || {}).bonuses);
    if (!Array.isArray(s.lossOrder) || s.lossOrder.length !== 4) s.lossOrder = [...TC.DEFAULTS.lossOrder];
    s.tierMultiplier = (d.tierMult || {})[mode] || (mode === 'epic' && (d.settings || {}).tierMultiplier) || TIER_MULT[mode];
    s.attacks = (d.attacks || {})[mode] || 1;
    const o = (d.order || {})[mode];
    if (o && o.on) {
      const auto = TC.autoGroupOrder(ids, s), keys = Array.isArray(o.keys) && o.keys.length ? o.keys : auto;
      const merged = mergeOrder(auto, keys);
      if (merged.length) s.customOrder = merged;
    }
    if (mode === 'epic' && s.autoReference && s.leadership > 0) s.referenceCount = TC.findReferenceCount(ids, s) || s.referenceCount;
    const r = mode === 'pvp' ? TC.fillToLimits(ids, s, d.owned || {}) : TC.plan(ids, s);
    // The game's order: the cards as you arranged them on the calculator, the rest strongest first.
    const cards = (((d.layout || {})[mode] || {}).cards || []).map((i) => TC.units[+i]).filter(Boolean).map(keyOf);
    const strongest = r.squads.map((q) => q.unit).sort((a, b) => b.str - a.str || a.id - b.id).map(keyOf);
    const byKey = new Map(TC.units.map((u) => [keyOf(u), u]));
    return { squads: r.squads.filter((q) => q.count > 0), notes: r.notes || [],
      base: mergeSections(strongest, cards, (key) => byKey.get(key)) };
  }

  function limitsOf(p) {
    const own = (JSON.parse(p.data).settings) || {}, k = kept(p).limits || {};
    return Object.fromEntries(LIMITS.map(([key]) => [key, Number.isFinite(k[key]) ? k[key] : own[key] || 0]));
  }

  // The label above the mouse while it's over the game (marchtip.rs); no troop = none.
  const tip = (r) => { location.href = 'https://respawn.invalid/march-tip' + (r ? `?n=${r.count}&t=${encodeURIComponent(r.name)}${mem.behind ? readyMark() : extra(r)}` : ''); };

  // Nothing on the way any more (another profile, other limits, ...).
  const restart = () => {
    // The last count was up but not pasted yet, so the game didn't pick up the first one again.
    if (mem.auto && now) primed = null;
    now = held = asked = null;
    log = [];
    tried = null;
    undone = pasted = false;
    tip();
  };

  // " (1 of 2)" while a troop takes several trainings, and what the label shows after the count.
  const turn = (r) => (r.turn ? ` (${r.turn} of ${r.parts})` : '');
  const readyMark = () => `&ready=${mem.auto ? 2 : 1}`;
  const extra = (r) => (r.times ? `&x=${encodeURIComponent(r.times + turn(r))}` : '');

  /**
   * What the Barracks' number box makes of pasted digits. It takes them one at a time and writes the number again after
   * each one, with its own "+" and commas, but leaves the cursor where it was: "4872" ends up as 8,724 and "12436" as
   * 24,631 (Pat's recording rec005, Dec 23). The march window's boxes don't do this.
   */
  function boxTakes(digits) {
    let text = [], at = 0;
    for (const d of digits) {
      text.splice(at, 0, d);
      at++;
      const all = text.filter((x) => x !== '+' && x !== ',');
      text = ['+'];
      all.forEach((x, i) => { if (i && (all.length - i) % 3 === 0) text.push(','); text.push(x); });
    }
    return text.filter((x) => x !== '+' && x !== ',');
  }
  /** The digits in the order that makes the box end up with this number. */
  function forBox(count) {
    const want = String(count).split(''), out = [];
    boxTakes(want.map((_, i) => i)).forEach((typed, place) => { out[typed] = want[place]; });
    return out.join('');
  }

  const say = (t) => { ui.msg.textContent = t; };

  async function copy(text) {
    try { await navigator.clipboard.writeText(text); return true; } catch (_) { /* the older way */ }
    const t = el('textarea', { value: text });
    document.body.append(t);
    t.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch (_) { /* no */ }
    t.remove();
    return ok;
  }

  /** The rows to show: { key, name, count, was, unit } per section, in order. */
  function rows(p) {
    const k = kept(p), last = k.last, hidden = acct().hidden;
    const units = new Map(window.TroopCalc.units.map((u) => [keyOf(u), u]));
    const counts = new Map(plan.squads.map((q) => [keyOf(q.unit), q.count]));
    // In the last march but not in this one: goes back to 0.
    for (const key of Object.keys(last || {})) if (last[key] > 0 && !counts.has(key) && units.has(key)) counts.set(key, 0);
    const strongest = [...counts.keys()].sort((a, b) => units.get(b).str - units.get(a).str);
    const unitOf = (key) => units.get(key);
    const order = mergeSections(mergeSections(strongest, plan.base, unitOf), mem.order, unitOf);
    return SECTIONS.map(([title, test]) => ({
      title,
      rows: order.filter((key) => test(units.get(key))).map((key) => ({ key, unit: units.get(key), name: label(units.get(key)),
        count: counts.get(key), was: last ? last[key] || 0 : null, hidden: hidden.includes(key) })),
    }));
  }

  // ---------- training ----------
  // What a troop costs follows from its leadership or dominance (totalbattlewiki.com, Dec 2026; base prices, before
  // research). Food is what it uses from then on.
  const foodOf = (u) => u.lead * 5 + u.dom * 20;
  const baseSilver = (u) => u.lead * (100 + 200 * u.tier) + u.dom * (400 + 800 * u.tier);
  // Research lowers the silver: the part of the base price this account pays, in percent. To begin with what Basketkase
  // pays (every price in rec003 and rec004 fits).
  const PAYS = [['G', 'Guardsmen', 20], ['S', 'Specialists', 22], ['X', 'Monsters', 15]];
  const pays = (cat) => {
    const own = (acct().pays || {})[cat], row = PAYS.find(([c]) => c === cat);
    return Number.isFinite(own) ? own : row ? row[2] : 100;
  };
  const silverOf = (u) => baseSilver(u) * pays(u.cat) / 100;
  const coinsOf = (u) => u.dom * 40;
  const short = (n) => {
    for (const [size, letter] of [[1e9, 'B'], [1e6, 'M'], [1e3, 'K']]) if (n >= size) return `${+(n / size).toFixed(n >= size * 100 ? 0 : 1)}${letter}`;
    return fmt(n);
  };

  // The Barracks window's order, from its strongest row up, as Pat goes through it (his recording rec003, Dec 23).
  const BARRACKS = {
    G: ['Smiter', 'Corax', 'Mounted knight', 'Purifier', 'Punisher', 'Battle griffin', 'Heavy arbalester', 'Heavy halberdier',
      'Rider', 'Spearman', 'Archer'],
    S: ['Whitemane', 'Royal lion', 'Duelist', 'Legitimist', 'Heavy knight', 'Vulture', 'Lion rider', 'Deadshot', 'Swordsman'],
  };
  // The monsters' tabs there, from the bottom up as he goes through them (rec004): the unit list's flag and the title.
  const TABS = [['Beast', 'Beasts'], ['Giant', 'Giants'], ['Elemental', 'Elementals'], ['Dragon', 'Dragons']];

  /**
   * What to train (Pat, Dec 23): the profile's guardsmen and specialists for one attack, times as many attacks as the
   * spare food allows (or fewer, if you say so); and the monsters each attack loses for good: 90% can be revived, so
   * 10%, rounded up. Those replace ones you already feed, so they only count against the food if you tick that box.
   */
  function training(p, marchRows) {
    const all = marchRows.flatMap((s) => s.rows).filter((r) => r.count > 0);
    const troops = all.filter((r) => r.unit.cat === 'G' || r.unit.cat === 'S');
    const lostOf = (r) => r.count - Math.floor(r.count * 0.9);
    const foodFor = (cats, count) => all.filter((r) => !r.hidden && cats.includes(r.unit.cat)).reduce((n, r) => n + count(r) * foodOf(r.unit), 0);
    const withMonsters = !!acct().monsterFood;
    const men = foodFor('GS', (r) => r.count), beasts = withMonsters ? foodFor('X', lostOf) : 0, one = men + beasts;
    // The game's food window shows both, per hour. What's left between them is what new troops can use.
    const { production, upkeep } = acct();
    const known = Number.isFinite(production) && Number.isFinite(upkeep), food = known ? production - upkeep : 0;
    const wish = kept(p).attacks || 0;
    // Whole attacks; if there isn't food for even one, one attack's monsters and the part of the troops that fits.
    const most = !men || !known ? null : food >= one ? Math.floor(food / one) : Math.max(0, food - beasts) / men;
    const times = wish || (most === null ? 1 : most);
    // One training holds so many riders (2 leadership each), and as many of another troop as take the same room. For
    // monsters it's half the riders' number in dominance (rec004: 48,000 riders, 24,000 dominance). More than that is
    // split into equal trainings: count is for each one, total for all of them.
    const riders = acct().riders || 0;
    const row = (r, all, note) => {
      const fits = r.unit.lead ? riders * 2 / r.unit.lead : r.unit.dom ? riders / 2 / r.unit.dom : 0;
      const parts = riders && fits ? Math.ceil(all / Math.max(1, Math.floor(fits))) : 1;
      const count = Math.floor(all / parts), total = count * parts;
      return Object.assign({}, r, { count, total, parts, times: riders && fits ? `x${parts}` : '', was: null,
        note: `${parts > 1 ? `${fmt(total)} in all` : note} · ~${short(total * silverOf(r.unit))} silver`
          + (r.unit.dom ? ` · ${short(total * coinsOf(r.unit))} coins` : '') });
    };
    // One list per level, highest first; a troop the window's order doesn't know goes last in its level.
    const place = (r) => (BARRACKS[r.unit.cat].indexOf(base(r.unit)) + 1) || 99;
    const levels = (cat, title) => {
      const rows = part(cat).sort((a, b) => b.unit.tier - a.unit.tier || place(a) - place(b));
      return [...new Set(rows.map((r) => r.unit.tier))].map((t) => ({ title: `${title} ${ROMAN[t] || t}`, rows: rows.filter((r) => r.unit.tier === t) }));
    };
    const part = (cat) => troops.filter((r) => r.unit.cat === cat).map((r) => [r, Math.floor(r.count * times + 1e-6)])
      .filter(([, all]) => all > 0).map(([r, all]) => row(r, all, `${fmt(r.count)} an attack`));
    const monsters = all.filter((r) => r.unit.cat === 'X').map((r) => {
      const lost = lostOf(r);
      return row(r, Math.ceil(lost * Math.max(1, times) - 1e-6), `${fmt(lost)} lost an attack`);
    });
    // A tab at a time, highest level first.
    const F = window.TroopCalc.F || {};
    const tabOf = (r) => TABS.find(([flag]) => r.unit.flags & F[flag]);
    const tabs = [...TABS, null].map((tab) => ({ title: tab ? tab[1] : 'Other monsters',
      rows: monsters.filter((r) => (tabOf(r) || null) === tab).sort((a, b) => b.unit.tier - a.unit.tier || b.unit.str - a.unit.str) }));
    const sections = [...levels('G', 'Guardsmen'), ...levels('S', 'Specialists'),
      ...tabs];
    const list = sections.flatMap((s) => s.rows).filter((r) => !r.hidden);
    const sum = (of, only) => list.filter(only || (() => true)).reduce((n, r) => n + r.total * of(r.unit), 0);
    return { sections, one, food, known, most, times, used: sum(foodOf, (r) => r.unit.lead > 0 || withMonsters),
      beasts: sum(foodOf, (r) => r.unit.dom > 0), withMonsters, silver: sum(silverOf),
      silverBy: PAYS.map(([cat, name]) => [name.toLowerCase(), sum(silverOf, (r) => r.unit.cat === cat)]), coins: sum(coinsOf) };
  }

  function drawTraining(t, p) {
    const n = (x) => `${+x.toFixed(2)}`;
    for (const id of ['production', 'upkeep']) if (document.activeElement !== ui[id]) ui[id].value = Number.isFinite(acct()[id]) ? fmt(acct()[id]) : '';
    if (document.activeElement !== ui.riders) ui.riders.value = acct().riders ? fmt(acct().riders) : '';
    if (document.activeElement !== ui.attacks) ui.attacks.value = kept(p).attacks ? n(kept(p).attacks) : '';
    ui.monsterFood.checked = t.withMonsters;
    ui.attacks.placeholder = t.most !== null ? `${n(Math.floor(t.most * 100) / 100)} (most)` : '1';
    const lines = [];
    if (!t.one) lines.push('No guardsmen or specialists in this profile.');
    else if (!t.known) lines.push(`One attack needs ${fmt(t.one)} food per hour. Enter your production and upkeep to see how many you can train.`);
    else if (t.food <= 0) lines.push(`No food available: your army uses ${fmt(-t.food)} per hour more than you produce.`);
    else lines.push(`Available: ${fmt(t.food)} food per hour.`, `Uses ${fmt(t.used)} of ${fmt(t.food)} food, ${t.used > t.food ? `${fmt(t.used - t.food)} too much` : `${fmt(t.food - t.used)} left`}. One attack needs ${fmt(t.one)}.`);
    if (t.beasts) lines.push(`Monsters: ${fmt(t.beasts)} food, ${t.withMonsters ? 'counted' : 'not counted'}.`);
    const by = t.silverBy.filter(([, n]) => n > 0);
    lines.push(`About ${short(t.silver)} silver${by.length > 1 ? `: ${by.map(([name, n]) => `${short(n)} ${name}`).join(', ')}` : ''}.`);
    if (t.coins) lines.push(`${short(t.coins)} dragon coins.`);
    for (const [cat] of PAYS) if (document.activeElement !== ui[`pays${cat}`]) ui[`pays${cat}`].value = `${n(pays(cat))}%`;
    ui.sums.replaceChildren(...lines.map((x) => el('div', { textContent: x })));
    ui.sums.classList.toggle('over', t.known && t.used > t.food);
  }

  function draw(focus, view) {
    const p = profile();
    ui.pick.replaceChildren(...listed().map((x) => el('option', { value: String(x.id), textContent: x.name })));
    ui.body.hidden = !p;
    if (!p) { say(''); return; }
    ui.pick.value = String(p.id);
    const k = kept(p), limits = limitsOf(p);
    try { plan = work(p, limits); } catch (_) { ui.body.hidden = true; say('That profile could not be read.'); return; }
    for (const [key] of LIMITS) if (document.activeElement !== ui[key]) ui[key].value = fmt(limits[key]);

    const train = mem.tab === 'train', march = rows(p), plans = train ? training(p, march) : null;
    const all = train ? plans.sections : march, ticks = train ? k.trained : k.done;
    const useOnly = !train && only && !!k.last && !arrange;
    const visible = (r) => (arrange || showHidden || !r.hidden) && (!useOnly || (!r.hidden && r.count !== r.was));
    const isDone = (r) => ticks[r.key] === r.count;
    const list = all.flatMap((s) => s.rows).filter(visible);
    // What there is to enter, in order. A troop that takes several trainings is there once for each.
    const mine = list.filter((r) => !r.hidden).flatMap((r) => ((r.parts || 1) === 1 ? [r]
      : Array.from({ length: r.parts }, (_, i) => Object.assign({}, r, { key: `${r.key}#${i + 1}`, row: r.key, turn: i + 1 }))));
    const rowOf = (x) => x && (x.row || x.key);
    const stepsOf = (r) => mine.filter((x) => rowOf(x) === r.key);
    // The next one to enter: the first without a tick below the troop you're on, then from the top again. The green
    // outline, the message and the "copy next" key all use this.
    const nextAfter = (key) => mine.slice(mine.findIndex((r) => r.key === key) + 1).find((r) => !isDone(r)) || mine.find((r) => !isDone(r));
    const waiting = mem.behind && mine.find((r) => r.key === held);
    const next = arrange ? null : waiting || nextAfter(now);

    // For Ctrl+Z: how it is before this step.
    const remember = (clicked) => {
      log.push({ now, held, primed, clicked, ticks: Object.assign({}, ticks) });
      if (log.length > 200) log.shift();
      undone = pasted = false;
    };
    ui.remember = remember;

    // A count is on the clipboard: tick it off and point to the next one.
    const copied = (r) => {
      ticks[r.key] = r.count;
      now = r.key;
      save();
      const after = nextAfter(r.key);
      say(`${fmt(r.count)} copied for ${r.name}${turn(r)}.` + (after ? ` Next: ${after.name}.` : ' That was the last one.'));
      draw(rowOf(after || r), rowOf(r));
    };
    // What goes on the clipboard for a count.
    const clip = (r) => (train && mem.digits ? forBox(r.count) : String(r.count));

    // Pasting one behind: this count is on the clipboard, and one paste makes the game pick it up.
    const getReady = (r) => {
      held = r.key;
      now = primed = null;
      delete ticks[r.key];
      save();
      say(`Get ready: paste once in the box for ${r.name} (the number will be wrong), then ${mem.auto ? 'select it all and paste again' : `press ${key}`}.`);
      draw(null, rowOf(r));
    };
    // Its turn: the next paste gives its count, and picks up the one after it.
    const enter = (r, after) => {
      ticks[r.key] = r.count;
      now = r.key;
      held = after ? after.key : null;
      primed = after ? null : { slot, text: clip(mine[0]) };
      save();
      say(`Paste ${fmt(r.count)} for ${r.name}${turn(r)}.` + (after ? ` Next: ${after.name}.` : ' That is the last one.'));
      draw(null, rowOf(r));
    };
    // Back one: the troop above the one on the label (or the last one, when all are done) starts over.
    // The troop before the one you're on, and what makes it the one to enter again.
    const before = () => {
      const at = mine.findIndex((r) => r.key === (now || held));
      const to = at >= 0 ? Math.max(0, at - 1) : mine.map(isDone).lastIndexOf(true);
      if (to < 0) return null;
      return { r: mine[to], go: () => {
        for (let i = to; i <= Math.max(at, to); i++) delete ticks[mine[i].key];
        if (mem.behind) getReady(mine[to]); else copied(mine[to]);
      } };
    };
    ui.goBack = async () => {
      if (asked || arrange) return;
      const back = before();
      if (!back) { say('Nothing to go back to yet.'); return; }
      const { r } = back;
      if (!(await copy(clip(r)))) { say(`Couldn't copy. Type ${r.count} for ${r.name}.`); return; }
      remember(true);
      back.go();
      tip(r);
    };
    // What Ctrl+Z does now: like ui.next, what to copy and what happens then. A text = nothing to copy.
    ui.undo = () => {
      if (arrange) return 'Turn off Arrange first.';
      const again = (r, then) => ({ n: clip(r), r, ready: mem.behind, ok: () => { then(); undone = true; pasted = false; tried = null; } });
      // Ctrl+Z again without pasting: one troop further back.
      if (undone && !pasted) {
        const back = before();
        return back ? again(back.r, back.go) : 'Nothing to undo.';
      }
      // With the copy key, you may have pasted without moving on yet: then it's the troop you're on.
      const stay = pasted && !!(now || held);
      const s = stay ? { now, held, primed, ticks: Object.assign({}, ticks) } : log[log.length - 1];
      if (!s) return 'Nothing to undo.';
      const r = mine.find((x) => x.key === (s.now || s.held));
      const set = () => {
        if (!stay) log.pop();
        ({ now, held, primed } = s);
        for (const x of Object.keys(ticks)) delete ticks[x];
        Object.assign(ticks, s.ticks);
        pasted = false;
        save();
      };
      if (!r) {
        set();
        undone = false;
        tip();
        draw();
        return 'Undone.';
      }
      if (mem.behind && tried === r.key) return again(r, () => { set(); getReady(r); });
      const ahead = mem.behind && s.now ? mine.find((x) => x.key === s.held) || mine[0] : r;
      return { n: clip(ahead), r, ready: mem.behind && !s.now, ok: () => {
        set();
        undone = true;
        tried = s.clicked ? null : r.key;
        say(s.now || !mem.behind ? `Back to ${r.name}${turn(r)}: paste ${fmt(r.count)} again.` + (mem.behind ? ' If the number comes out wrong, press Ctrl+Z once more.' : '')
          : `Back to getting ready: paste once in the box for ${r.name}.`);
        draw(null, rowOf(r));
      } };
    };
    ui.next = () => {
      if (arrange) return null;
      if (!mem.behind) return next ? { n: clip(next), r: next, ok: () => { remember(); copied(next); } } : {};
      if (!next) return {};
      const loaded = primed && primed.slot === slot && primed.text === clip(next);
      if (!waiting && !loaded) return { n: clip(next), r: next, ready: true, ok: () => { remember(); getReady(next); } };
      const open = (r) => r !== next && !isDone(r);
      const after = mine.slice(mine.indexOf(next) + 1).find(open) || mine.find(open);
      return { n: clip(after || mine[0]), r: next, ok: () => { remember(); enter(next, after); } };
    };

    for (const [key, , cost] of LIMITS) {
      const used = march.flatMap((s) => s.rows).filter((r) => !r.hidden).reduce((n, r) => n + r.count * r.unit[cost], 0);
      ui[key + 'Used'].textContent = `uses ${fmt(used)}`;
      ui[key + 'Used'].classList.toggle('over', limits[key] > 0 && used > limits[key]);
    }
    for (const [tab, b] of [['march', ui.tabMarch], ['train', ui.tabTrain]]) {
      b.classList.toggle('on', train === (tab === 'train'));
      b.setAttribute('aria-pressed', String(train === (tab === 'train')));
    }
    ui.training.hidden = !train;
    ui.body.classList.toggle('training', train);
    ui.only.hidden = ui.onlyText.hidden = ui.arrange.hidden = ui.entered.hidden = train;
    ui.gap.hidden = !train;
    ui.digitsLine.hidden = !train;
    if (train) drawTraining(plans, p);
    ui.notes.replaceChildren(...plan.notes.map((n) => el('p', { className: 'note', textContent: n })));

    ui.list.replaceChildren();
    for (const s of all) {
      const shown = s.rows.filter(visible);
      if (!shown.length) continue;
      ui.list.append(el('h2', { textContent: s.title }));
      for (const r of shown) {
        const steps = stepsOf(r), did = steps.filter(isDone).length;
        const done = !arrange && steps.length > 0 && did === steps.length;
        const main = el('button', { className: 'copy', title: r.name, disabled: arrange },
          picture(r.unit),
          el('span', { className: 'mark', textContent: done ? '✓' : did ? String(did) : '', hidden: arrange }),
          el('span', { className: 'nm', textContent: r.name + (r.hidden ? ' (hidden)' : '') },
            ...(r.note ? [el('small', { textContent: r.note })] : [])),
          el('span', { className: 'was', textContent: r.was !== null && r.was !== r.count ? `was ${fmt(r.was)}` : '' }),
          el('span', { className: 'ct', textContent: fmt(r.count) }),
          ...(r.times ? [el('span', { className: `times${r.parts > 1 ? ' more' : ''}`, textContent: r.times })] : []));
        main.setAttribute('aria-label', `Copy ${r.count} for ${r.name}${done ? ', done' : ''}`);
        main.onclick = async () => {
          if (!(await copy(clip(r)))) { say(`Couldn't copy. Type ${r.count} for ${r.name}.`); return; }
          const step = steps.find((x) => !isDone(x)) || steps[0] || r;
          remember(true);
          if (mem.behind) getReady(step); else copied(step);
          tip(step);
        };
        const row = el('div', { className: `row${done ? ' done' : ''}${r.key === rowOf(next) ? ' next' : ''}${!arrange && now && mine.some((x) => x.key === now && isDone(x) && rowOf(x) === r.key) ? ' now' : ''}` }, main);
        row.dataset.key = r.key;
        if (arrange) {
          const i = s.rows.indexOf(r);
          const move = (by, mark, what) => {
            const b = el('button', { className: 'small', textContent: mark, title: what, disabled: !s.rows[i + by] });
            b.setAttribute('aria-label', `${what}: ${r.name}`);
            b.onclick = () => {
              const keys = s.rows.map((x) => x.key);
              keys.splice(i, 1);
              keys.splice(i + by, 0, r.key);
              mem.order = [...keys, ...mem.order.filter((x) => !keys.includes(x))];
              save();
              draw();
              const again = [...ui.list.querySelectorAll('.row')].find((x) => x.dataset.key === r.key);
              const btns = again ? again.querySelectorAll('.small') : [];
              const b2 = btns[by < 0 ? 0 : 1];
              if (b2) (b2.disabled ? btns[by < 0 ? 1 : 0] : b2).focus();
            };
            return b;
          };
          const hide = el('button', { className: 'hide', textContent: r.hidden ? 'Show' : 'Hide',
            title: r.hidden ? 'Show this troop again' : "Leave this troop out: this game account doesn't have it" });
          hide.onclick = () => {
            const a = acct();
            a.hidden = r.hidden ? a.hidden.filter((x) => x !== r.key) : [...a.hidden, r.key];
            save();
            draw();
          };
          row.append(move(-1, '▲', 'Move up'), move(1, '▼', 'Move down'), hide);
        }
        ui.list.append(row);
      }
    }
    if (!list.length) ui.list.append(el('p', { className: 'muted',
      textContent: useOnly ? 'Nothing has changed since your last march.' : train ? 'Nothing to train.' : 'No troops are picked in this profile.' }));
    ui.progress.textContent = `${mine.filter(isDone).length} of ${mine.length} done`;
    ui.only.checked = only;
    ui.only.disabled = !k.last;
    ui.onlyText.textContent = k.last ? 'Only changes since last march' : 'Only changes (after your first march)';
    ui.arrange.classList.toggle('on', arrange);
    ui.arrange.setAttribute('aria-pressed', String(arrange));
    if (focus && document.hasFocus()) {
      const row = [...ui.list.querySelectorAll('.row')].find((x) => x.dataset.key === focus);
      if (row) { row.querySelector('.copy').focus({ preventScroll: true }); row.scrollIntoView({ block: 'nearest' }); }
    }
    // The one you're entering now stays in sight.
    const at = view && [...ui.list.querySelectorAll('.row')].find((x) => x.dataset.key === view);
    if (at) at.scrollIntoView({ block: 'nearest' });
  }

  async function load() {
    if (loading) return;
    loading = true;
    try {
      const r = await fetch('/api/troop-profiles', { credentials: 'same-origin', headers: { 'X-Requested-With': 'chests' } });
      if (r.status === 401) { profiles = []; draw(); say('Sign in to Clan Corner to see your profiles.'); return; }
      if (!r.ok) throw new Error();
      profiles = (await r.json()).profiles || [];
      const id = (profile() || {}).id;
      if (shown !== null && id !== shown) restart();
      shown = id;
      draw();
      if (!profiles.length) say('No saved profiles yet. Make one in Troops first.');
    } catch (_) {
      say("Couldn't reach Clan Corner. Showing what was loaded before; press Reload to try again.");
    } finally { loading = false; }
  }

  function build() {
    ui = {};
    ui.pick = el('select', { id: 'pick', onchange: () => {
      shown = +ui.pick.value;
      pickProfile(+ui.pick.value); restart(); save(); say(''); draw(); } });
    const reload = el('button', { textContent: 'Reload', title: 'Get your profiles again, after changing one in Troops', onclick: load });
    const limits = el('div', { className: 'limits' });
    for (const [key, name] of LIMITS) {
      ui[key] = el('input', { type: 'text', id: key, inputMode: 'numeric', autocomplete: 'off' });
      ui[key].addEventListener('focus', () => ui[key].select());
      ui[key].addEventListener('change', () => {
        const p = profile(), n = number(ui[key].value);
        if (!p) return;
        if (n === null) { say(`${name} needs a number, like 115,000 or 115K.`); ui[key].value = fmt(limitsOf(p)[key]); return; }
        kept(p).limits = Object.assign(limitsOf(p), { [key]: n });
        save();
        restart();
        say('');
        ui[key].value = fmt(n);
        draw();
      });
      ui[key + 'Used'] = el('div', { className: 'used' });
      limits.append(el('div', {}, el('label', { htmlFor: key, textContent: name }), ui[key], ui[key + 'Used']));
    }
    const tab = (name, text) => el('button', { className: 'grow', textContent: text, onclick: () => {
      if ((mem.tab === 'train') === (name === 'train')) return;
      mem.tab = name;
      arrange = false;
      restart();
      save();
      say('');
      draw();
    } });
    ui.tabMarch = tab('march', 'March');
    ui.tabTrain = tab('train', 'Training');
    const field = (id, name, title, set, like = 'like 1,500,000 or 1.5M') => {
      ui[id] = el('input', { type: 'text', id, inputMode: 'decimal', autocomplete: 'off', title });
      ui[id].addEventListener('focus', () => ui[id].select());
      ui[id].addEventListener('change', () => {
        if (!profile()) return;
        if (!set(ui[id].value.trim())) say(`${name} needs a number, ${like}.`); else { save(); restart(); say(''); }
        ui[id].blur();
        draw();
      });
      return el('div', {}, el('label', { htmlFor: id, textContent: name }), ui[id]);
    };
    // As the game writes it: "11,464,080 per hour", "-8,980,324 per hour".
    const hourly = (id, name, title) => field(id, name, title, (v) => {
      const n = v ? number(v.replace(/per hour$/i, '').trim().replace(/^[-−–]/, '')) : undefined;
      if (n !== null) acct()[id] = n;
      return n !== null;
    });
    ui.sums = el('div', { className: 'muted sums' });
    ui.monsterFood = el('input', { type: 'checkbox', id: 'monsterFood', onchange: () => {
      acct().monsterFood = ui.monsterFood.checked;
      save();
      restart();
      say('');
      draw();
    } });
    ui.training = el('div', {}, el('div', { className: 'limits two' },
      hourly('production', 'Production speed', 'Production speed in the game\'s food window, per hour'),
      hourly('upkeep', 'Army upkeep', 'Army upkeep expenses in the game\'s food window, per hour. With or without the minus.')),
      el('div', { className: 'limits two' },
      field('riders', 'Full Rider Training Amount', 'The most riders you can train in one go. The limit for every other guardsman and specialist follows from it.', (v) => {
        const n = v ? number(v) : 0;
        if (n !== null) acct().riders = n;
        return n !== null;
      }),
      field('attacks', 'Attacks', 'How many attacks to train for. Leave empty for the most your food allows.', (v) => {
        const n = v ? (/^\d+(\.\d+)?$/.test(v) ? parseFloat(v) : null) : 0;
        if (n !== null) kept(profile()).attacks = n;
        return n !== null;
      })), el('div', { className: 'line' }, ui.monsterFood, el('label', { htmlFor: 'monsterFood', textContent: 'Count the monsters\' food too',
      title: 'Tick this when the monsters you train are extra, or already gone from your army when you looked up your upkeep' })),
      el('div', { className: 'muted sums', textContent: 'Silver you pay, as a percentage of the full price:' }),
      el('div', { className: 'limits', style: 'margin-top: 2px' }, ...PAYS.map(([cat, name, usual]) => field(`pays${cat}`, name,
        `What your research leaves of the full silver price. Empty it to go back to ${usual}%.`, (v) => {
          const x = v.replace(/%$/, '').trim(), num = x ? (/^\d+(\.\d+)?$/.test(x) ? parseFloat(x) : null) : undefined;
          if (num === null) return false;
          acct().pays = Object.assign({}, acct().pays, { [cat]: num });
          return true;
        }, 'like 20%'))), ui.sums);
    ui.gap = el('span', { className: 'grow' });
    ui.only = el('input', { type: 'checkbox', id: 'only', onchange: () => { only = ui.only.checked; draw(); } });
    ui.onlyText = el('label', { htmlFor: 'only', className: 'grow' });
    ui.progress = el('span', { className: 'muted' });
    ui.arrange = el('button', { textContent: 'Arrange', title: 'Change the order, or hide troops this game account doesn\'t have',
      onclick: () => { arrange = !arrange; draw(); } });
    ui.digits = el('input', { type: 'checkbox', id: 'digits', checked: mem.digits, onchange: () => {
      mem.digits = ui.digits.checked;
      restart();
      save();
      say('');
      draw();
    } });
    ui.digitsLine = el('div', { className: 'line' }, ui.digits, el('label', { htmlFor: 'digits', textContent: 'Rearrange digits for the training box',
      title: 'The training box mixes up pasted digits, so they are copied in an order that comes out right there (and looks wrong in Notepad). Turn this off if the game stops doing that.' }));
    ui.back = el('button', { textContent: '◀ Back one', title: 'Go back to the troop before this one and copy its count again. Ctrl+Z over the game undoes the last step.', onclick: () => ui.goBack && ui.goBack() });
    ui.auto = el('input', { type: 'checkbox', id: 'auto', checked: !!mem.auto, onchange: () => {
      mem.auto = ui.auto.checked;
      restart();
      save();
      say('');
      draw();
    } });
    ui.behind = el('input', { type: 'checkbox', id: 'behind', checked: mem.behind, onchange: () => {
      mem.behind = ui.behind.checked;
      restart();
      save();
      say('');
      draw();
    } });
    ui.notes = el('div');
    ui.list = el('div');
    ui.msg = el('div', { id: 'msg', className: 'muted' });
    ui.msg.setAttribute('aria-live', 'polite');
    ui.entered = el('button', { className: 'grow', textContent: 'March entered',
      title: 'Remembers these counts as your last march and clears the ticks', onclick: () => {
        const p = profile(), k = kept(p);
        restart();
        k.last = Object.fromEntries(rows(p).flatMap((s) => s.rows).filter((r) => !r.hidden && r.count > 0).map((r) => [r.key, r.count]));
        k.done = {};
        save();
        say('Remembered as your last march.');
        draw();
      } });
    const again = el('button', { textContent: 'Clear ticks', onclick: () => { kept(profile())[mem.tab === 'train' ? 'trained' : 'done'] = {}; restart(); save(); say(''); draw(); } });
    ui.body = el('div', {},
      el('div', { className: 'top' }, el('div', { className: 'line tabs' }, ui.tabMarch, ui.tabTrain), limits, ui.training,
        el('div', { className: 'line' }, ui.only, ui.onlyText, ui.gap, ui.progress, ui.arrange)),
      ui.notes, ui.list, el('div', { className: 'foot' }, el('div', { className: 'line' }, ui.back, ui.entered, again),
        el('div', { className: 'line' }, ui.auto, el('label', { htmlFor: 'auto', textContent: 'Ctrl+V also copies the next one',
          title: 'After you paste over the game, the next count is copied by itself, so you only need the copy key to start.' })),
        el('div', { className: 'line' }, ui.behind, el('label', { htmlFor: 'behind', textContent: 'The game pastes one behind',
          title: 'Ctrl+V in Total Battle gives the number from the paste before. Turn this off if the game ever stops doing that.' })), ui.digitsLine));
    ui.body.hidden = true;
    document.title = 'Battle Center';
    document.body.replaceChildren(el('main', {}, el('label', { htmlFor: 'pick', textContent: 'Profile' }),
      el('div', { className: 'line' }, el('div', { className: 'grow' }, ui.pick), reload), ui.msg, ui.body));
  }

  // Respawn: the "copy next" key was pressed (march.rs). Respawn does the copying, because the game has the keyboard.
  window.__respawnMarchNext = (combo) => {
    if (combo) key = combo;
    if (asked || !ui || ui.body.hidden) return;
    const next = ui.next();
    if (!next) { say('Turn off Arrange first.'); return; }
    if (!next.r) { say(mem.tab === 'train' ? 'Every count is done. Press Clear ticks to start again.' : 'Every count is done. Press March entered or Clear ticks.'); return; }
    ask(next);
  };
  const ask = (what) => {
    asked = what;
    setTimeout(() => { if (asked === what) asked = null; }, 1500);
    location.href = `https://respawn.invalid/march-copy?n=${what.n}&t=${encodeURIComponent(what.r.name)}&c=${what.r.count}${what.ready ? readyMark() : extra(what.r)}`;
  };
  // Respawn: you pressed Ctrl+V over the game (marchtip.rs).
  window.__respawnMarchPasted = () => {
    if (asked || !ui || ui.body.hidden || arrange || !(now || held)) return;
    if (!mem.auto) { pasted = true; return; }
    const next = ui.next();
    if (next && !next.r) {
      ui.remember();
      now = held = null;
      location.href = 'https://respawn.invalid/march-tip?undo=1';   // no label, but Ctrl+Z still works for a while
      say('Every count is done.');
      draw();
      return;
    }
    window.__respawnMarchNext();
  };
  // Respawn: you pressed Ctrl+Z over the game (marchtip.rs).
  // One press of Ctrl+Z is one step back. The same press can reach here twice (the panel's own key listener, and
  // Respawn noticing it over the game a moment later), and the second used to wait for the first copy and then go back
  // another troop, to "get ready" (the extra paste). So a second signal within 400 ms is the same press.
  let lastUndo = 0;
  window.__respawnMarchUndo = (tries = 0, from = 'game') => {
    if (!ui || ui.body.hidden) return;
    if (tries === 0) {
      const t = Date.now();
      // Shown in the debug build's developer tools (Help → Debug), to see where a Ctrl+Z came from.
      console.debug(`[Battle Center] Ctrl+Z from the ${from}` + (t - lastUndo < 400 ? ' (same press, ignored)' : ''));
      if (t - lastUndo < 400) return;
      lastUndo = t;
    }
    if (asked) { if (tries < 10) setTimeout(() => window.__respawnMarchUndo(tries + 1, from), 60); return; }
    const back = ui.undo();
    if (typeof back === 'string') say(back); else ask(back);
  };
  addEventListener('keydown', (e) => {
    if (!e.ctrlKey || e.shiftKey || e.altKey || e.key.toLowerCase() !== 'z' || e.target.matches?.('input[type=text]')) return;
    e.preventDefault();
    if (!e.repeat) window.__respawnMarchUndo(0, 'panel');
  });
  window.__respawnMarchCopied = (ok) => {
    const a = asked;
    asked = null;
    if (!a) return;
    if (ok) a.ok(); else say(`Couldn't copy. Type ${a.r.count} for ${a.r.name}, or press ${key} again.`);
  };

  // Respawn: you switched to another saved game account's tab.
  window.__respawnTroopsAccount = (s) => {
    if (String(s) === slot) return;
    slot = String(s);
    restart();
    shown = (profile() || {}).id;
    if (ui && profiles.length) { say(''); draw(); }
  };

  // A profile was picked in the Troops panel (or this panel is shown again): use the same one here.
  let shown = null;
  function follow() {
    if (!ui || !profiles.length) return;
    const top = (recentAll()[slot] || [])[0];
    if (top && !profiles.some((p) => p.id === top)) { load(); return; }   // saved just now
    const id = (profile() || {}).id;
    if (id !== shown) { shown = id; restart(); say(''); }
    draw();
  }
  addEventListener('storage', (e) => { if (e.key === RECENT) follow(); });
  document.addEventListener('visibilitychange', () => { if (!document.hidden) follow(); });

  const script = (src) => new Promise((ok, no) => document.head.append(el('script', { src, onload: ok, onerror: no })));
  async function start() {
    build();
    say('Loading…');
    try {
      const day = Math.floor(Date.now() / 864e5);   // a changed unit list is picked up within a day
      await script(`/troop-units.js?rs=${day}`);
      await script(`/troops-engine.js?rs=${day}`);
    } catch (_) { say("Couldn't reach Clan Corner. Close and open this panel to try again."); return; }
    say('');
    await load();
  }
  if (document.readyState === 'loading') addEventListener('DOMContentLoaded', start); else start();
})();
