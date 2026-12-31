// Attack Alert and chat notifications (attack.rs, chat.rs): a hidden page stops drawing, and the game does everything while it draws, so a game in a
// background tab would stop asking its server what's new. While the page is hidden this runs the game twice a second.
// When the page is showing it changes nothing. Off: not installed at all.
(() => {
  if (!/(^|\.)totalbattle\.(com|dev)$/.test(location.hostname) || window.__respawnAwake) return;
  let on = false, installed = false, worker = null, timer = 0, last = 0;
  const waiting = new Map();   // drawings the game asked for: our number -> { cb, id: the browser's number }

  function install() {
    installed = true;
    const ask = window.requestAnimationFrame.bind(window), cancel = window.cancelAnimationFrame.bind(window);
    window.requestAnimationFrame = (cb) => {
      const n = ++last, w = { cb, id: 0 };
      waiting.set(n, w);
      w.id = ask((t) => { if (waiting.delete(n)) cb(t); });
      return n;
    };
    window.cancelAnimationFrame = (n) => {
      const w = waiting.get(n);
      if (w) { waiting.delete(n); cancel(w.id); }
    };
  }

  function tick() {
    if (!on || !document.hidden) return;
    for (const [n, w] of [...waiting]) {
      // (when the page shows again the browser's own turn finds it gone, so nothing runs twice)
      if (!waiting.delete(n)) continue;
      try { w.cb(performance.now()); } catch (e) { setTimeout(() => { throw e; }); }
    }
  }

  // Timers of a hidden page are slowed down to one a minute; a worker's aren't.
  function clock() {
    const run = on && document.hidden;
    if (!run) {
      if (worker) { worker.terminate(); worker = null; }
      clearInterval(timer); timer = 0;
      return;
    }
    if (worker || timer) return;
    const plain = () => { worker = null; if (!timer) timer = setInterval(tick, 500); };
    try {
      const url = URL.createObjectURL(new Blob(['setInterval(() => postMessage(0), 500)'], { type: 'text/javascript' }));
      worker = new Worker(url);
      URL.revokeObjectURL(url);
      worker.onmessage = tick;
      worker.onerror = plain;
    } catch (_) { plain(); }
  }

  function set(v) {
    on = !!v;
    if (on && !installed) install();
    clock();
  }
  window.__respawnAwake = (v) => {
    set(v);
    for (let i = 0; i < frames.length; i++) frames[i].postMessage({ __respawnAwake: !!v }, '*');
  };
  addEventListener('message', (e) => {
    if (e.source === parent && parent !== window && e.data && '__respawnAwake' in Object(e.data)) window.__respawnAwake(e.data.__respawnAwake);
  });
  document.addEventListener('visibilitychange', clock);
  set(__ON__);
})();
