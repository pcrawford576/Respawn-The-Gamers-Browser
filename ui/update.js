// Help (?) menu actions, and the "Check for updates" window.
// The menu itself is native (drawn above web pages); Rust sends its picks here as "help" events.
(() => {
  const $ = (s) => document.querySelector(s);
  const modal = $('#update');
  const esc = (s) => s.replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' }[c]));
  const mb = (n) => (n / 1048576).toFixed(1) + ' MB';
  let busy = false; // downloading: can't close
  let page = '';

  $('#help-btn').addEventListener('click', () => invoke('help_menu'));

  listen('help', (e) => {
    if (e.payload === 'tour') window.startTour?.();
    else if (e.payload === 'whatsnew') $('#whatsnew-from-settings')?.click();
    else if (e.payload === 'update') check();
    else if (e.payload === 'about') window.showAbout?.();
  });
  window.checkForUpdates = () => check();

  // Release notes: the "- item" lines from changelog.md, anything else as plain text.
  function notes(md) {
    const lines = md.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
    const items = lines.filter((l) => /^[-*] /.test(l)).map((l) => `<li>${esc(l.slice(2))}</li>`);
    const other = lines.filter((l) => !/^[-*] /.test(l) && !/^_.*_$/.test(l)).map((l) => `<p>${esc(l.replace(/^#+\s*/, ''))}</p>`);
    return other.join('') + (items.length ? `<ul>${items.join('')}</ul>` : '');
  }

  function open() {
    modal.hidden = false;
    invoke('set_overlay', { open: true });
  }
  function close() {
    if (busy) return;
    modal.hidden = true;
    invoke('set_overlay', { open: false });
  }
  function status(html) { $('#up-status').innerHTML = html; }

  async function check() {
    $('#up-title').textContent = 'Check for updates';
    status('Looking for a new version…');
    $('#up-notes').hidden = true;
    $('#up-progress').hidden = true;
    $('#up-reason').hidden = true;
    $('#up-page').hidden = true;
    $('#up-go').hidden = true;
    $('#up-go').disabled = false;
    $('#up-later').textContent = 'Close';
    open();
    let info;
    try {
      info = await invoke('check_update');
    } catch (err) {
      status(esc(String(err)));
      return;
    }
    page = info.page;
    $('#up-page').hidden = !page;
    if (!info.newer) {
      status(`You're up to date. Respawn <b>${esc(info.current)}</b> is the latest version.`);
      return;
    }
    $('#up-title').textContent = `Respawn ${info.latest} is out`;
    status(`A new version is ready: <b>${esc(info.latest)}</b> (you have ${esc(info.current)}).`);
    if (info.notes) {
      $('#up-notes').innerHTML = notes(info.notes);
      $('#up-notes').hidden = false;
    }
    if (info.can_install) {
      $('#up-go').hidden = false;
      $('#up-go').textContent = `Update and restart${info.size ? ` (${mb(info.size)})` : ''}`;
      $('#up-later').textContent = 'Not now';
    } else if (info.reason) {
      $('#up-reason').textContent = info.reason;
      $('#up-reason').hidden = false;
    }
  }

  async function install() {
    busy = true;
    $('#up-go').disabled = true;
    $('#up-later').hidden = true;
    $('#up-close').hidden = true;
    $('#up-progress').hidden = false;
    $('#up-bar').style.width = '0';
    status('Downloading the update…');
    try {
      await invoke('install_update');
      status('Restarting Respawn to finish the update. Your tabs come back after.');
      $('#up-bar').style.width = '100%';
    } catch (err) {
      busy = false;
      status(esc(String(err)));
      $('#up-progress').hidden = true;
      $('#up-go').disabled = false;
      $('#up-go').textContent = 'Try again';
      $('#up-later').hidden = false;
      $('#up-close').hidden = false;
    }
  }

  listen('update-progress', (e) => {
    const [done, total] = e.payload;
    if (total > 0) {
      $('#up-bar').style.width = `${Math.min(100, (done / total) * 100)}%`;
      status(`Downloading the update… ${mb(done)} of ${mb(total)}`);
    }
  });

  $('#up-go').onclick = install;
  $('#up-later').onclick = close;
  $('#up-close').onclick = close;
  $('#up-page').onclick = (e) => { e.preventDefault(); if (page) { close(); invoke('new_tab', { url: page }); } };
  modal.addEventListener('click', (e) => { if (e.target === modal) close(); });
  document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !modal.hidden) close(); });
})();
