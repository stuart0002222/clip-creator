// Clip Creator: Deleting recordings, right-click menus, window behaviour.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- delete recordings (Recycle Bin), with Undo ----------
// Deleted recordings disappear straight away, and go to the Recycle Bin a few seconds later
// unless you press Undo (or Ctrl+Z in the library) first.
const DEL = { pending: [] };
const DELETE_DELAY = 7000;
async function deleteRecordings(paths) {
  paths = paths.filter(Boolean);
  if (!paths.length) return;
  const queued = paths.filter(p => (L.files.find(f => f.path === p) || {}).queued);
  if (queued.length === paths.length) { flash('That recording is waiting in the export queue, so it can\'t be deleted yet.', 'warn'); return; }
  const list = paths.filter(p => !queued.includes(p));
  const openNow = S.file && list.includes(S.file.path);
  const order = openNow && AN.on ? nextCandidates().filter(p => !list.includes(p)) : null;
  if (openNow) { S.segs = []; closeEditor(); if (UI.screen === 'editor' && !order) showScreen('library'); }
  // fade them out, then hide them
  const els = list.map(findItem).filter(Boolean);
  els.forEach(el => el.classList.add('leaving'));
  for (const p of list) { L.hidden.add(p); L.sel.delete(p); if (L.cursor === p) L.cursor = null; }
  const batch = { paths: list, done: false, timer: null };
  batch.timer = setTimeout(() => commitDelete(batch), DELETE_DELAY);
  DEL.pending.push(batch);
  const what = list.length === 1 ? `<b>${esc(baseName(list[0]))}</b>` : `<b>${list.length} recordings</b>`;
  batch.toast = toast(`Deleted ${what}` + (queued.length ? ` <span class="muted">(${queued.length} in the queue skipped)</span>` : ''),
    { kind: 'info', action: 'Undo', onAction: () => undoDelete(batch), ms: DELETE_DELAY });
  setTimeout(() => { if (UI.screen === 'library') renderLibrary(); }, els.length ? 170 : 0);
  if (order) { await goNext('delete', baseName(list[0]), order); return; }
}
async function commitDelete(batch) {
  if (batch.done) return;
  batch.done = true; clearTimeout(batch.timer);
  DEL.pending = DEL.pending.filter(b => b !== batch);
  // never delete something that was opened again in the meantime
  const list = batch.paths.filter(p => !(S.file && S.file.path === p));
  let r = null;
  try { if (list.length) r = await api('/api/delete', { paths: list }, 120000); }
  catch (e) { batch.paths.forEach(p => L.hidden.delete(p)); flash("Couldn't delete: " + e.message, 'err'); loadFiles(true); return; }
  const failed = r ? toArr(r.failed) : [];
  if (failed.length) toast(`Couldn't delete ${failed.length}: ` + failed.map(f => esc(baseName(f.path)) + ' (' + esc(f.error) + ')').join(', '), { kind: 'err', ms: 9000 });
  await loadFiles(true);
  batch.paths.forEach(p => L.hidden.delete(p));
  if (UI.screen === 'library') renderLibrary();
}
// Undo the latest delete (or a given one) that hasn't gone to the Recycle Bin yet.
function undoDelete(batch) {
  batch = batch || DEL.pending[DEL.pending.length - 1];
  if (!batch) { flash('Nothing to undo.'); return; }
  if (batch.done) { flash('That has already gone to the Recycle Bin. You can restore it from there.'); return; }
  batch.done = true; clearTimeout(batch.timer);
  DEL.pending = DEL.pending.filter(b => b !== batch);
  if (batch.toast) batch.toast.close();
  batch.paths.forEach(p => L.hidden.delete(p));
  if (UI.screen === 'library') {
    renderLibrary();
    batch.paths.map(findItem).filter(Boolean).forEach(el => el.classList.add('back'));
  }
  toast(batch.paths.length === 1 ? `Brought back <b>${esc(baseName(batch.paths[0]))}</b>` : `Brought back ${batch.paths.length} recordings`, { kind: 'ok' });
}
// closing the app finishes any delete that's waiting
window.addEventListener('pagehide', () => {
  const paths = DEL.pending.filter(b => !b.done).flatMap(b => b.paths);
  if (paths.length) navigator.sendBeacon('/api/delete', new Blob([JSON.stringify({ paths })], { type: 'application/json' }));
});
$('#delRec').onclick = () => { if (S.file && !S.busy) deleteRecordings([S.file.path]); };

// ---------- right-click menus ----------
const CM = { items: [], idx: -1 };
function closeMenu() { $('#cmenu').classList.add('hidden'); CM.items = []; CM.idx = -1; }
// items: [{label, icon, key, danger, disabled, run}] or 'sep' or {head}
function openMenu(x, y, items) {
  CM.items = items.filter(i => i !== 'sep' && !i.head);
  const m = $('#cmenu');
  let k = 0;
  m.innerHTML = items.map(i => i === 'sep' ? '<div class="sep"></div>' : i.head ? `<div class="hd">${esc(i.head)}</div>` :
    `<div class="ci${i.danger ? ' danger' : ''}${i.disabled ? ' dis' : ''}" data-k="${k++}"><span class="ic">${i.icon || ''}</span><span>${esc(i.label)}</span>${i.key ? `<span class="kb">${esc(i.key)}</span>` : ''}</div>`).join('');
  m.classList.remove('hidden');
  const w = m.offsetWidth, h = m.offsetHeight;
  m.style.left = Math.max(4, Math.min(x, innerWidth - w - 4)) + 'px';
  m.style.top = Math.max(4, Math.min(y, innerHeight - h - 4)) + 'px';
  m.classList.remove('pop'); void m.offsetWidth; m.classList.add('pop');
}
$('#cmenu').addEventListener('click', e => {
  const el = e.target.closest('.ci'); if (!el) return;
  const it = CM.items[+el.dataset.k]; closeMenu();
  if (it && !it.disabled) it.run();
});
document.addEventListener('mousedown', e => { if (!e.target.closest('#cmenu')) closeMenu(); }, true);
window.addEventListener('blur', closeMenu);
window.addEventListener('resize', closeMenu);
document.addEventListener('scroll', closeMenu, true);
document.addEventListener('keydown', e => {
  if ($('#cmenu').classList.contains('hidden')) return;
  const els = [...document.querySelectorAll('#cmenu .ci:not(.dis)')];
  if (e.key === 'Escape') { closeMenu(); }
  else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    let i = els.findIndex(x => x.classList.contains('act'));
    i = e.key === 'ArrowDown' ? (i + 1) % els.length : (i <= 0 ? els.length - 1 : i - 1);
    els.forEach((x, j) => x.classList.toggle('act', j === i));
  } else if (e.key === 'Enter') { const a = els.find(x => x.classList.contains('act')); if (a) a.click(); }
  else return;
  e.preventDefault(); e.stopImmediatePropagation();
}, true);

async function copyText(t, what) {
  try { await navigator.clipboard.writeText(t); flash(what + ' copied.'); }
  catch (e) { flash("Couldn't copy: " + e.message); }
}
function openExternal(path) { api('/api/open-external', { path }).catch(e => flash(e.message)); }

// library item
$('#lib').addEventListener('contextmenu', e => {
  const item = e.target.closest('.item'); if (!item) return;
  e.preventDefault();
  const path = item.dataset.path;
  // right-clicking something outside the selection works on just that recording
  if (!L.sel.has(path)) { L.sel.clear(); applySel(); }
  setCursor(path, false);
  const many = L.sel.size > 1 ? [...L.sel] : null;
  const f = L.files.find(x => x.path === path) || {};
  const targets = many || [path];
  const items = many ? [
    { head: `${many.length} recordings selected` },
    { icon: '&#9635;', label: 'Export selected whole…', run: () => $('#selExport').click() },
    { icon: '&#8220;', label: 'Transcribe…', run: () => openTranscribe(targets) },
    { icon: '&#8635;', label: 'Remake previews', run: () => remakeThumbs(targets) },
    'sep',
    { icon: '&#9745;', label: 'Select all', key: 'Ctrl+A', run: selectAll },
    { icon: '&#10005;', label: 'Clear selection', key: 'Esc', run: clearSel },
    'sep',
    { icon: '&#128465;', label: `Delete ${many.length} recordings`, key: 'Del', danger: true, run: () => deleteRecordings(targets) },
  ] : [
    { head: f.name || baseName(path) },
    { icon: '&#9998;', label: 'Open in editor', disabled: !!f.queued, run: () => openFile(path) },
    { icon: '&#9654;', label: 'Play in default player', run: () => openExternal(path) },
    { icon: '&#9635;', label: 'Export whole…', disabled: !!f.queued, run: () => { L.sel = new Set([path]); applySel(); $('#selExport').click(); } },
    { icon: '&#8220;', label: 'Transcribe…', run: () => openTranscribe([path]) },
    ...transcriptItems(path, '', '', !!f.queued),
    { icon: '&#128193;', label: 'Show in folder', run: () => api('/api/reveal', { path }).catch(() => {}) },
    'sep',
    { icon: L.sel.has(path) ? '&#9744;' : '&#9745;', label: L.sel.has(path) ? 'Deselect' : 'Select for export', run: () => { toggleSel(path); L.lastClicked = path; updateLibInfo(); } },
    { icon: '&#10697;', label: 'Copy file path', run: () => copyText(path, 'Path') },
    { icon: '&#10697;', label: 'Copy file name', run: () => copyText(baseName(path), 'Name') },
    { icon: '&#8635;', label: 'Remake preview', run: () => remakeThumbs(targets) },
    'sep',
    { icon: '&#128465;', label: 'Delete', key: 'Del', danger: true, disabled: !!f.queued, run: () => deleteRecordings(targets) },
  ];
  openMenu(e.clientX, e.clientY, items);
});
async function remakeThumbs(paths) {
  try { await api('/api/rethumb', { paths }); } catch (e) { flash(e.message); return; }
  loadFiles();
}
// What you can do with a clip's transcript. out: where it is, if that's known.
// Without a path the clip is only in Immich.
function transcriptItems(path, out, name, busy) {
  return [
    { icon: '&#8220;', label: 'View transcript', disabled: busy, run: () => openChecker(path, out, name) },
    { icon: '&#8681;', label: 'Download as zip…', run: () => saveTranscriptZip(path, out) },
  ];
}
async function saveTranscriptZip(clip, out) {
  try {
    const r = await api('/api/tr/zip', { clip, out });
    if (r.path) toast(`Saved <b>${esc(baseName(r.path))}</b>`, { kind: 'ok', action: 'Show in folder', onAction: () => api('/api/reveal', { path: r.path }).catch(() => {}) });
  } catch (e) { flash(e.message, 'warn'); }
}
// transcript in the queue
$('#trList').addEventListener('contextmenu', e => {
  const card = e.target.closest('.qitem'); if (!card) return;
  e.preventDefault();
  const j = TR.jobs.find(x => x.id === card.dataset.id); if (!j) return;
  // the buttons on the card do the same, so both always agree
  const press = act => () => { const b = document.querySelector(`#trList .qitem[data-id="${j.id}"] [data-act="${act}"]`); if (b) b.click(); };
  const has = act => !!card.querySelector(`[data-act="${act}"]`);
  const clip = j.soundOnly ? '' : j.clip;
  openMenu(e.clientX, e.clientY, [
    { head: j.name },
    ...(j.file ? [...transcriptItems(clip, j.out, j.name),
      { icon: '&#128193;', label: 'Open folder', run: () => api('/api/reveal', { path: j.file }).catch(() => {}) }] : []),
    ...(clip ? [{ icon: '&#9654;', label: 'Play the clip', run: () => openExternal(clip) }] : []),
    'sep',
    ...(has('now') ? [{ icon: '&#9654;', label: 'Transcribe now', run: press('now') }] : []),
    ...(has('retry') ? [{ icon: '&#8635;', label: 'Retry', run: press('retry') }] : []),
    ...(has('redo') ? [{ icon: '&#8635;', label: 'Redo…', run: press('redo') }] : []),
    ...(has('cancel') ? [{ icon: '&#10005;', label: 'Cancel', run: press('cancel') }] : []),
    ...(has('remove') ? [{ icon: '&#128465;', label: 'Remove from list', run: press('remove') }] : []),
  ]);
});
// queue item
$('#qlist').addEventListener('contextmenu', e => {
  const card = e.target.closest('.qitem'); if (!card) return;
  e.preventDefault();
  const j = QS.jobs.find(x => x.id === card.dataset.id); if (!j) return;
  const out = j.state === 'done' && j.output && (j.local !== false || j.temp);
  const act = a => async () => { try { await api('/api/queue/action', { id: j.id, action: a }); } catch (err) { flash(err.message); } QS.sig = ''; pollQueueSoon(0); };
  const items = [{ head: j.outName || j.title }];
  if (j.assetId && j.uploadState === 'done') items.push(
    { icon: '&#9654;', label: 'Play from Immich', run: () => playImmich({ id: j.assetId, name: j.outName || j.title }) },
    { icon: '&#8599;', label: 'Open in Immich', run: () => openInImmich(j.assetId) });
  if (out) items.push(
    { icon: '&#9654;', label: j.assetId ? 'Play the file' : 'Play', run: () => openExternal(j.output) },
    { icon: '&#128193;', label: 'Show in folder', run: () => api('/api/reveal', { path: j.output }).catch(() => {}) },
    ...(j.local !== false ? [{ icon: '&#8220;', label: 'Transcribe…', run: () => openTranscribe([j.output]) }, ...transcriptItems(j.output)] : []),
    { icon: '&#10697;', label: 'Copy file path', run: () => copyText(j.output, 'Path') });
  else items.push({ icon: '&#128193;', label: 'Show original in folder', run: () => api('/api/reveal', { path: j.source }).catch(() => {}) });
  items.push('sep');
  if (j.state === 'queued' || j.state === 'working' || j.uploadState === 'queued' || j.uploadState === 'uploading')
    items.push({ icon: '&#10005;', label: j.state === 'working' ? 'Cancel export' : j.uploadState === 'uploading' ? 'Cancel upload' : 'Cancel', run: async () => {
      if (j.state === 'working' && !(await confirmBox('Cancel this export?', 'The part that was already done is thrown away. Your original recording is not touched.', 'Cancel export'))) return;
      act('cancel')(); } });
  if (j.state === 'failed' || j.state === 'canceled') items.push({ icon: '&#8635;', label: 'Retry export', run: act('retry') });
  if (j.state === 'done' && ['failed', 'canceled', 'none'].includes(j.uploadState))
    items.push({ icon: '&#8679;', label: j.uploadState === 'none' ? 'Upload to Immich' : 'Retry upload', run: () => { if (!cfg.immichConfigured) openSettings('immich'); else act('retryUpload')(); } });
  if (j.state !== 'working' && j.uploadState !== 'uploading') items.push({ icon: '&#128465;', label: j.temp && j.uploadState !== 'done' ? 'Delete clip' : 'Remove from list', run: async () => { if (await confirmDropTemp(j)) act('remove')(); } });
  openMenu(e.clientX, e.clientY, items);
});

// ---------- app window: no browser menus or browser keys ----------
document.addEventListener('contextmenu', e => { if (!e.target.closest('input, textarea')) e.preventDefault(); });
document.addEventListener('keydown', e => {
  const k = e.key.toLowerCase();
  if (['f3', 'f5', 'f7'].includes(k) || ((e.ctrlKey || e.metaKey) && ['r', 'p', 'f', 'g', 'u', 'j', 's', 'o', 'h'].includes(k))) e.preventDefault();
});
