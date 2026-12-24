// The Recording window (src-tauri/src/recorder.rs does the work; this shows it).
const { invoke } = window.__TAURI__.core;
const $ = (s) => document.querySelector(s);
let on = false;
let busy = false;
let error = '';

const time = (s) => (s >= 3600 ? Math.floor(s / 3600) + ':' : '')
  + String(Math.floor(s / 60) % 60).padStart(s >= 3600 ? 2 : 1, '0') + ':' + String(s % 60).padStart(2, '0');

function show(s) {
  on = s.recording;
  document.body.classList.toggle('on', on);
  $('#state').textContent = s.stopping ? 'Finishing the recording…' : on ? `Recording ${s.tab}` : s.tab ? `Ready: ${s.tab}` : 'Ready';
  $('#state').title = s.tab || '';
  $('#time').textContent = on ? time(s.seconds) : '';
  const go = $('#go');
  go.textContent = on ? '■ Stop' : '● Record';
  go.classList.toggle('stop', on);
  go.disabled = busy || s.stopping || (!on && !s.tab);
  $('#reload').disabled = busy || s.stopping || !s.tab;
  $('#clicks').disabled = on || busy;
  if (on) $('#clicks').checked = s.clicks;
  $('#counts').hidden = !on;
  $('#counts').textContent = (s.clicks ? `${s.steps} steps, ${s.pictures} pictures, ` : '')
    + `${s.messages.toLocaleString()} network messages (${s.mb.toFixed(1)} MB)`;
  const bad = error || s.problem;
  const info = $('#info');
  info.classList.toggle('bad', !!bad);
  info.textContent = bad
    || (on && s.away ? 'You\'re on another tab. Only the tab you started on is recorded.'
      : on ? 'Reload game records the connection from the start. Closing this window ends the recording.'
        : s.name ? `Saved: ${s.name}`
          : s.tab ? 'Records what the game sends and receives in the tab you\'re on. What you type isn\'t recorded.'
            : 'Go to the game\'s tab to record it.');
}

async function refresh() {
  try { show(await invoke('rec_status')); } catch { /* signed out: the window is closing */ }
}

$('#go').addEventListener('click', async () => {
  if (busy) return;
  busy = true;
  error = '';
  $('#go').disabled = true;
  try {
    if (on) await invoke('rec_stop');
    else await invoke('rec_start', { clicks: $('#clicks').checked });
  } catch (e) { error = String(e); }
  busy = false;
  refresh();
});
$('#reload').addEventListener('click', () => invoke('rec_reload').catch((e) => { error = String(e); refresh(); }));
$('#folder').addEventListener('click', () => invoke('rec_open_folder').catch((e) => { error = String(e); refresh(); }));
$('#close').addEventListener('click', () => invoke('rec_close').catch(() => {}));

refresh();
setInterval(refresh, 500);
