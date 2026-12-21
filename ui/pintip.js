// "Pin to taskbar" tip, shown once (Pat, Dec 21). Windows doesn't let a program pin itself to the taskbar, so Respawn
// shows where to do it, in the status bar at the bottom (nearest the taskbar). Waits until the tour and What's new
// are closed, and isn't shown at all if Respawn is already pinned.
(() => {
  const KEY = 'respawn.pinTipDone';
  const tip = document.getElementById('pin-tip');
  const hints = document.getElementById('hints');
  let done = false;
  try { done = localStorage.getItem(KEY) === '1'; } catch {}
  if (!tip || done) return;

  const finish = () => {
    tip.hidden = true;
    if (hints) hints.hidden = false;
    try { localStorage.setItem(KEY, '1'); } catch {}
  };
  document.getElementById('pin-tip-ok').addEventListener('click', finish);

  // Something else on screen first? The tour (not finished yet, or open) or What's new.
  const busy = () => {
    let tourDone = false;
    try { tourDone = localStorage.getItem('respawn.tourDone') === '1'; } catch {}
    const wn = document.getElementById('whatsnew');
    return !tourDone || document.getElementById('tour') || (wn && !wn.hidden);
  };

  invoke('is_pinned_to_taskbar').catch(() => false).then((pinned) => {
    if (pinned) { finish(); return; }
    const wait = setInterval(() => {
      if (busy()) return;
      clearInterval(wait);
      setTimeout(() => {
        tip.hidden = false;
        if (hints) hints.hidden = true;
      }, 1500);
    }, 1000);
  });
})();
