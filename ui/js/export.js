// Clip Creator: The export panel: game name, output folder, add to queue.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- export panel ----------
// "Save to a folder" off = Immich only: no output folder, the upload is always on, and the
// export is kept in a temporary file only until Immich has it.
const EXP = { uploadWas: null };
function keepLocal() { return $('#keepLocal').checked; }
function applyKeepLocal() {
  const local = keepLocal(), up = $('#upload');
  $('#outField').classList.toggle('hidden', !local);
  if (!local) {
    if (EXP.uploadWas === null) EXP.uploadWas = up.checked;
    up.checked = true; up.disabled = true;
  } else {
    up.disabled = false;
    if (EXP.uploadWas !== null) { up.checked = EXP.uploadWas && cfg.immichConfigured; EXP.uploadWas = null; }
  }
  $('#keepLocalNote').textContent = local ? '' : 'Off: straight to Immich. A temporary copy is kept until Immich confirms it, then deleted.';
}
function updateExportUI() {
  const game = $('#game').value.trim() || 'Game';
  applyKeepLocal(); applyFix(); showAutoTranscribe();
  $('#outpath').textContent = cfg.outputFolder ? shortPath(cfg.outputFolder, 34) : 'Not set'; $('#outpath').title = cfg.outputFolder || '';
  const ed = UI.screen === 'editor';
  $('#expTitle').textContent = ed ? 'Export clip' : 'Export whole recordings';
  const rw = $('#replaceWarn');
  rw.classList.toggle('hidden', !$('#replace').checked);
  rw.textContent = !keepLocal()
    ? 'The original goes to the Recycle Bin once Immich has confirmed the upload.'
    : ed
    ? 'The original recording goes to the Recycle Bin once the clip has been saved and checked.'
    : 'Originals are moved, not copied. Ones converted to .mp4 go to the Recycle Bin once the copy has been checked.';
  const btn = $('#export');
  const base = !jobBusy && !S.busy && $('#game').value.trim() && (keepLocal() ? cfg.outputFolder : cfg.immichConfigured);
  if (ed) {
    btn.textContent = 'Add clip to queue';
    btn.disabled = !(base && S.duration && S.segs.length);
  } else {
    const sel = L.files.filter(f => L.sel.has(f.path));
    btn.textContent = sel.length ? `Add ${sel.length} recording${sel.length === 1 ? '' : 's'} to queue` : 'Add to queue';
    btn.disabled = !(base && sel.length);
  }
  refreshNamePreview();
}

// ---------- file name preview ----------
// The app works out names (a date can come from inside the file), so the preview asks it.
const NP = { key: '', seq: 0, timer: 0 };
function fmtDate(iso) {
  const m = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})/.exec(iso || ''); if (!m) return iso || '';
  const mon = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'][+m[2] - 1];
  return `${+m[3]} ${mon} ${m[1]}, ${m[4]}:${m[5]}:${m[6]}`;
}
// A date from the file system (Modified / Created) may not be when it was recorded.
const CHECK_TIP = "This date comes from the file, not the recording. Copying or editing a file can change it, so check it's right.";
function checkBadge(n) { return n.check ? `<span class="checkb" title="${esc(CHECK_TIP)}">Check</span>` : ''; }
function dateLine(n) { return `${checkBadge(n)}<span class="muted small">${esc(fmtDate(n.date))} · ${esc(n.label)}</span>`; }
function refreshNamePreview() {
  const game = $('#game').value.trim();
  let req = null, more = 0, empty = '—';
  if (UI.screen === 'editor') {
    if (S.file && S.date) req = { kind: 'clip', files: [S.file.path], game, dates: S.dateManual ? { [S.file.path]: S.dateManual } : {} };
  } else {
    const sel = L.files.filter(f => L.sel.has(f.path));
    empty = 'Select recordings to export them whole';
    if (sel.length) { req = { kind: 'whole', files: [sel[0].path], game, remux: $('#remux').checked }; more = sel.length - 1; }
  }
  const key = req ? JSON.stringify(req) + more : '';
  if (key === NP.key) return;
  NP.key = key;
  clearTimeout(NP.timer);
  const seq = ++NP.seq;
  if (!req) { $('#namePrev').textContent = empty; $('#dateNote').classList.add('hidden'); return; }
  NP.timer = setTimeout(async () => {
    let n; try { n = toArr((await api('/api/names', req)).names)[0]; } catch (e) { return; }
    if (seq !== NP.seq || !n) return;
    $('#namePrev').textContent = n.name + (more > 0 ? `  + ${more} more` : '');
    const dn = $('#dateNote');
    dn.innerHTML = dateLine(n) + (UI.screen === 'editor'
      ? ` <button class="linkbtn" id="dateEdit">Change</button>` + (S.dateManual ? ` <button class="linkbtn" id="dateReset">Use the found date</button>` : '')
      : (more > 0 ? ' <span class="muted small">(first file; you can check each one before adding)</span>' : ''));
    dn.classList.remove('hidden');
  }, 120);
}
function namesChanged() { NP.key = ''; updateExportUI(); }
// "2024-12-19T15:30" (no seconds when they are 0) -> "2024-12-19T15:30:00"
function fullIso(v) { return /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(v) ? v + ':00' : v; }
$('#dateNote').addEventListener('click', async e => {
  if (e.target.id === 'dateReset') { S.dateManual = null; namesChanged(); return; }
  if (e.target.id !== 'dateEdit') return;
  const cur = S.dateManual || S.date;
  if (!(await confirmBox('Recording date', `<p class="muted" style="margin-top:0">Used for the file name and the new file's Created and Modified dates.</p>` +
      `<input type="datetime-local" step="1" id="dtEdit" value="${esc(cur)}">`, 'Use this date'))) return;
  const v = fullIso($('#dtEdit').value);
  if (/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}$/.test(v)) { S.dateManual = v; namesChanged(); }
});
$('#game').addEventListener('input', updateExportUI);
['#replace', '#upload', '#remux'].forEach(id => $(id).addEventListener('change', () => {
  updateExportUI();
  // with a fix on, "Replace the original" is only for this clip
  api('/api/save', { replace: fixMode() ? undefined : $('#replace').checked, upload: $('#upload').checked, remux: $('#remux').checked }).catch(() => {});
}));
$('#upload').addEventListener('click', e => { if (!cfg.immichConfigured) { e.preventDefault(); openSettings('immich'); } });
// Immich only needs Immich: without it, turning the folder off opens Settings instead
$('#keepLocal').addEventListener('click', e => { if (!e.target.checked && !cfg.immichConfigured) { e.preventDefault(); openSettings('immich'); } });
$('#keepLocal').addEventListener('change', () => {
  updateExportUI();
  api('/api/save', { keepLocal: keepLocal() }).catch(() => {});
});
$('#chgOut').onclick = async () => { const r = await api('/api/pick-folder', { target: 'output' }); if (r.folder) { cfg.outputFolder = r.folder; updateExportUI(); } };
// Game names: a proper dropdown (the browser's own suggestion list hides every name that
// doesn't match what's already typed, so it looked empty).
const G = { open: false, active: -1, filter: '' };
function gameMatches() {
  const q = G.filter.trim().toLowerCase();
  return cfg.gameNames.filter(n => !q || n.toLowerCase().includes(q));
}
function renderGameList() {
  const names = gameMatches();
  if (G.active >= names.length) G.active = names.length - 1;
  $('#gameList').innerHTML = names.length
    ? names.map((n, i) => `<div class="combo-item${i === G.active ? ' on' : ''}" data-name="${esc(n)}"><span>${esc(n)}</span>` +
        `<button class="combo-x" data-forget="${esc(n)}" title="Forget this name" tabindex="-1">&#x2715;</button></div>`).join('')
    : `<div class="combo-empty">${cfg.gameNames.length ? 'No saved name matches' : 'Names you export with are saved here'}</div>`;
}
function openGames(filter) { G.open = true; G.filter = filter; G.active = -1; renderGameList(); $('#gameList').classList.remove('hidden'); }
function closeGames() { G.open = false; $('#gameList').classList.add('hidden'); }
function pickGame(name) { $('#game').value = name; closeGames(); updateExportUI(); }
function fillGames() { if (G.open) renderGameList(); }
$('#gameBtn').addEventListener('mousedown', e => { e.preventDefault(); if (G.open) closeGames(); else { openGames(''); $('#game').focus(); } });
$('#game').addEventListener('input', () => { openGames($('#game').value); });
$('#game').addEventListener('blur', () => setTimeout(closeGames, 120));
$('#game').addEventListener('keydown', e => {
  const names = gameMatches();
  if (e.key === 'ArrowDown') { e.preventDefault(); if (!G.open) openGames(''); else { G.active = Math.min(names.length - 1, G.active + 1); renderGameList(); } }
  else if (e.key === 'ArrowUp') { e.preventDefault(); if (G.open) { G.active = Math.max(0, G.active - 1); renderGameList(); } }
  else if (e.key === 'Enter') { if (G.open && G.active >= 0 && names[G.active]) { e.preventDefault(); pickGame(names[G.active]); } else closeGames(); }
  else if (e.key === 'Escape') { if (G.open) { e.preventDefault(); closeGames(); } }
});
$('#gameList').addEventListener('mousedown', async e => {
  e.preventDefault();   // keep focus in the box
  const x = e.target.closest('[data-forget]');
  if (x) {
    const name = x.dataset.forget;
    cfg.gameNames = cfg.gameNames.filter(n => n !== name);
    renderGameList();
    try { const r = await api('/api/forget-game', { name }); if (r && r.gameNames) { cfg.gameNames = toArr(r.gameNames); renderGameList(); } } catch (err) { }
    return;
  }
  const it = e.target.closest('.combo-item'); if (it) pickGame(it.dataset.name);
});
function rememberGame(g) { cfg.gameNames = [g, ...cfg.gameNames.filter(x => x !== g)].slice(0, 20); fillGames(); }

$('#export').onclick = () => (UI.screen === 'editor' ? exportClip() : exportWhole());

function fmtBytes(b) { if (!(b > 0)) return '0 MB'; return b >= 1e9 ? (b / 1e9).toFixed(1) + ' GB' : Math.max(1, Math.round(b / 1e6)) + ' MB'; }

// Warn before queuing an export that probably won't fit on the drive.
async function spaceOK(outBytes, tempBytes) {
  let q; try { q = await api('/api/queue'); } catch (e) { return true; }
  // Immich only: the export waits in the app's own folder until it's uploaded
  if (!keepLocal()) q.outputFree = q.pendingFree;
  // exports already waiting need space too
  const pendingCount = toArr(q.jobs).filter(j => j.state === 'queued' || j.state === 'working').length;
  const lines = [];
  if (q.outputFree >= 0 && outBytes > 0 && q.outputFree < outBytes * 1.05)
    lines.push(`This export needs about <b>${fmtBytes(outBytes)}</b>, but the ${keepLocal() ? 'output drive' : 'drive it waits on until Immich has it'} only has <b>${fmtBytes(q.outputFree)}</b> free.`);
  if (q.tempFree >= 0 && tempBytes > 0 && q.tempFree < tempBytes * 1.05)
    lines.push(`It also needs about <b>${fmtBytes(tempBytes)}</b> of temporary space while cutting, and that drive only has <b>${fmtBytes(q.tempFree)}</b> free.`);
  if (!lines.length) return true;
  if (pendingCount) lines.push(`${pendingCount} other export${pendingCount === 1 ? ' is' : 's are'} already waiting and will need space too.`);
  return await confirmBox('Not much space left', lines.join('<br><br>') + '<br><br>If it runs out, the export fails and your original is left untouched.', 'Add anyway');
}

async function exportClip() {
  const game = $('#game').value.trim(), replace = $('#replace').checked, upload = $('#upload').checked, local = keepLocal();
  const len = S.segs.reduce((a, x) => a + x.end - x.start, 0);
  const size = +S.file.size || 0;
  const fix = fixMode();
  // an SDR version can come out larger than the recording
  const est = (S.duration ? size * Math.min(1, len / S.duration) : 0) * ({ sdr: 2.5, both: 2.5 }[fix] || 1);
  if (!(await spaceOK(est, S.ext === '.mkv' ? size : 0))) return;
  video.pause(); stopReverse();
  dropPendingMarks(); S.marksLoaded = false;   // the export clears the saved sections
  try {
    const r = await api('/api/queue/clip', { segments: S.segs.map(x => ({ start: x.start, end: x.end })), markers: S.markers, game, outputFolder: cfg.outputFolder, replace, upload, local, date: S.dateManual || undefined, fix, brightness: FX.bright });
    rememberGame(game); CS.mine.add(r.id);
    S.segs = []; pollQueueSoon(0);
    if (AN.on) { await goNext('clip', r.title); return; }
    setStatus(`Added <b>${esc(r.title)}</b> to the queue.<br><span class="muted">You can open the next recording now.</span>`, 'ok');
    closeEditor(); showScreen('library'); loadFiles();
  } catch (e) {
    S.marksLoaded = true; saveMarksSoon();
    setStatus("Couldn't add it to the queue: " + esc(e.message), 'err');
  }
}

async function exportWhole() {
  const game = $('#game').value.trim(), replace = $('#replace').checked, upload = $('#upload').checked, remux = $('#remux').checked, local = keepLocal();
  const all = L.files.filter(f => L.sel.has(f.path));
  const sel = all.filter(f => !f.queued);
  if (!sel.length) { flash('Those recordings are already in the queue.'); return; }
  // names and dates, worked out by the app; any date can be changed before adding
  const dates = {};
  const ask = files => api('/api/names', { kind: 'whole', files, game, remux, dates }).then(r => toArr(r.names));
  setStatus('Working out names…');
  let names;
  try { names = await ask(sel.map(f => f.path)); }
  catch (e) { setStatus("Couldn't work out the names: " + esc(e.message), 'err'); return; }
  $('#status').classList.add('hidden');
  const rowHtml = (n, i) => `<div data-i="${i}"><div>${esc(baseName(n.path))} <span class="arrow">&rarr;</span> <b>${esc(n.name)}</b></div>` +
    `<div class="nmeta">${dateLine(n)} <button class="linkbtn" data-edit>Change date</button></div></div>`;
  const rows = names.map(rowHtml).join('');
  const nChecks = names.filter(n => n.check).length;
  const onRowClick = async e => {
    const row = e.target.closest('.namelist > div[data-i]'); if (!row) return;
    const i = +row.dataset.i, n = names[i];
    if (e.target.matches('[data-edit]')) {
      row.querySelector('.nmeta').innerHTML = `<input type="datetime-local" step="1" value="${esc(dates[n.path] || n.date)}"> <button class="linkbtn" data-ok>OK</button> <button class="linkbtn" data-cancel>Cancel</button>`;
      row.querySelector('input').focus();
    } else if (e.target.matches('[data-cancel]')) {
      row.outerHTML = rowHtml(n, i);
    } else if (e.target.matches('[data-ok]')) {
      const v = fullIso(row.querySelector('input').value);
      if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}$/.test(v)) return;
      dates[n.path] = v;
      try { const [m] = await ask([n.path]); if (m) { names[i] = m; row.outerHTML = rowHtml(m, i); } } catch (err) { }
    }
  };
  const onRowKey = e => { if (e.key === 'Enter' && e.target.matches('.namelist input')) { e.preventDefault(); e.stopPropagation(); e.target.parentElement.querySelector('[data-ok]').click(); } };
  $('#cfBody').addEventListener('click', onRowClick);
  $('#cfBody').addEventListener('keydown', onRowKey);
  const what = [];
  what.push(remux ? '.mkv files are converted to .mp4 (lossless).' : 'Files keep their format.');
  if (!local) {
    what.push('Nothing is saved in a folder: each file goes straight to Immich' + (remux ? ', and converted copies are deleted once Immich has them.' : '.'));
    what.push(replace ? 'Originals go to the Recycle Bin once Immich has confirmed each upload.' : 'Originals are kept.');
  } else {
    what.push(replace ? (remux ? 'Originals that are converted go to the Recycle Bin; others are moved.' : 'Originals are moved, not copied.') : 'Originals are kept.');
    if (upload) what.push('Each file is uploaded to Immich.');
  }
  if (all.length > sel.length) what.push(`${all.length - sel.length} already in the queue will be skipped.`);
  const warn = nChecks ? `<p class="small" style="color:var(--warn)">${nChecks === 1 ? '1 date comes' : nChecks + ' dates come'} from the file system, not the recording. Check ${nChecks === 1 ? 'it' : 'them'} before adding.</p>` : '';
  let go;
  try {
    go = await confirmBox(`Add ${sel.length} recording${sel.length === 1 ? '' : 's'} to the queue?`,
      `<div class="namelist">${rows}</div>${warn}<p class="muted small">${what.join(' ')}${local ? ' Output: ' + esc(cfg.outputFolder) : ''}</p>`, 'Add to queue');
  } finally { $('#cfBody').removeEventListener('click', onRowClick); $('#cfBody').removeEventListener('keydown', onRowKey); }
  if (!go) return;
  // a moved file needs no extra space; a copy or converted file does
  // (Immich only without converting uploads the original itself, so no space is needed)
  const need = sel.reduce((a, f) => a + ((replace || !local) && !(remux && f.ext === '.mkv') ? 0 : (+f.size || 0)), 0);
  if (!(await spaceOK(need, 0))) return;
  try {
    const r = await api('/api/queue/whole', { files: sel.map(f => f.path), game, outputFolder: cfg.outputFolder, replace, upload, remux, local, dates });
    rememberGame(game);
    setStatus(`Added ${r.added} recording${r.added === 1 ? '' : 's'} to the queue.`, 'ok');
    L.sel.clear(); loadFiles(); pollQueueSoon(0);
  } catch (e) {
    setStatus("Couldn't add to the queue: " + esc(e.message), 'err');
  }
}
