// Clip Creator: the Library's Immich view: videos already in Immich, played from there.
// Thumbnails and video come through the app (/immich/...), so the API key never reaches here.

'use strict';

const IM = { scope: '', items: [], next: null, loading: false, loaded: false, seq: 0, error: '', albumMissing: false, q: '', sort: 'new', trOnly: false };
const DLC = { items: [] };
let LIBSRC = 'local';

function showScope() { document.querySelectorAll('#imScope button').forEach(b => b.classList.toggle('on', b.dataset.scope === IM.scope)); }

function setLibSource(src) {
  LIBSRC = src === 'immich' || src === 'downloaded' ? src : 'local';
  const im = LIBSRC === 'immich', dl = LIBSRC === 'downloaded', local = LIBSRC === 'local';
  document.querySelectorAll('#libSource button').forEach(b => b.classList.toggle('on', b.dataset.source === LIBSRC));
  $('#libLocalBar').classList.toggle('hidden', !local);
  $('#libImmichBar').classList.toggle('hidden', !im);
  $('#libDlBar').classList.toggle('hidden', !dl);
  $('#lib').classList.toggle('hidden', !local);
  $('#imView').classList.toggle('hidden', !im);
  $('#dlView').classList.toggle('hidden', !dl);
  document.querySelector('#library .libinfo').classList.toggle('hidden', !local);
  $('#libSourceNote').textContent = im ? 'Videos in your Immich library, streamed straight from the server.'
    : dl ? 'Videos downloaded from Immich. They stay here until you delete them.' : '';
  if (im) {
    if (typeof clearSel === 'function') clearSel();
    $('#imScope').classList.toggle('hidden', !cfg.immichAlbum);
    if (!IM.scope) IM.scope = cfg.immichAlbum ? 'album' : 'all';
    showScope();
    if (!IM.loaded) loadImmich(true); else renderImmich();
  } else if (dl) {
    if (typeof clearSel === 'function') clearSel();
    loadDownloads();
  } else if (UI.screen === 'library' && typeof updateLibInfo === 'function') {
    updateLibInfo();
  }
}

// Called when the Library screen is shown again.
function onLibraryShown() { setLibSource(LIBSRC); }

$('#libSource').addEventListener('click', e => {
  const b = e.target.closest('[data-source]'); if (!b || b.dataset.source === LIBSRC) return;
  b.blur(); setLibSource(b.dataset.source);
});
$('#imScope').addEventListener('click', e => {
  const b = e.target.closest('[data-scope]'); if (!b || b.dataset.scope === IM.scope) return;
  IM.scope = b.dataset.scope; showScope(); loadImmich(true);
});
$('#imRefresh').onclick = () => loadImmich(true);
$('#imMore').onclick = () => loadImmich(false);
$('#imSearch').addEventListener('input', e => { IM.q = e.target.value; renderImmich(); });
$('#imTrOnly').addEventListener('click', e => {
  IM.trOnly = !IM.trOnly;
  e.currentTarget.classList.toggle('on', IM.trOnly);
  e.currentTarget.setAttribute('aria-pressed', String(IM.trOnly));
  renderImmich();
});
$('#imSort').addEventListener('change', e => { IM.sort = e.target.value; renderImmich(); e.target.blur(); });

// ---------- loading and showing the videos ----------
async function loadImmich(reset) {
  if (IM.loading && !reset) return;
  const seq = ++IM.seq;
  if (reset) { IM.items = []; IM.next = null; IM.error = ''; IM.loaded = true; renderImmich(); }
  if (!cfg.immichConfigured) { renderImmich(); return; }
  IM.loading = true; renderImmichFoot();
  let r;
  try { r = await api('/api/immich/videos', { albumOnly: IM.scope === 'album', next: reset ? null : IM.next }, 45000); }
  catch (e) { if (seq === IM.seq) { IM.error = e.message; IM.loading = false; renderImmichFoot(); } return; }
  if (seq !== IM.seq) return;
  IM.loading = false;
  IM.albumMissing = !!r.albumMissing;
  const have = new Set(IM.items.map(x => x.id));
  const add = toArr(r.items).filter(x => x && x.id && !have.has(x.id));
  IM.items = IM.items.concat(add);
  IM.next = r.next || null;
  renderImmich();
}
function imCardHTML(x) {
  const len = x.duration > 0 ? `<span class="imlen">${fmt(x.duration, 0)}</span>` : '';
  const tr = x.transcript ? '<span class="b up" title="Has a transcript in Clip Creator">Transcript</span>' : '';
  return `<div class="imcard" data-id="${esc(x.id)}" tabindex="0" title="Play">` +
    `<div class="imthumb"><img src="${esc(authUrl('/immich/thumb/' + encodeURIComponent(x.id)))}" alt="" loading="lazy" data-remove-on-error>${len}${tr}<span class="implay">&#9654;</span></div>` +
    `<div class="imname">${esc(x.name || 'Video')}</div><div class="muted small">${esc(fmtDate(x.date || ''))}</div></div>`;
}
function imVisible() {
  const terms = (IM.q || '').trim().toLowerCase().split(/\s+/).filter(Boolean);
  let list = IM.items.filter(x => {
    if (IM.trOnly && !x.transcript) return false;
    if (terms.length) {
      const n = (x.name || '').toLowerCase();
      if (!terms.every(t => n.includes(t))) return false;
    }
    return true;
  });
  const by = {
    new: (a, b) => (b.date || '').localeCompare(a.date || ''),
    old: (a, b) => (a.date || '').localeCompare(b.date || ''),
    name: (a, b) => (a.name || '').localeCompare(b.name || '', undefined, { numeric: true, sensitivity: 'base' }),
    long: (a, b) => (b.duration || 0) - (a.duration || 0),
    short: (a, b) => (a.duration || 0) - (b.duration || 0),
  }[IM.sort];
  if (by) list = list.slice().sort(by);
  return list;
}
function renderImmich() {
  const g = $('#imGrid');
  if (!cfg.immichConfigured) {
    g.innerHTML = '<div class="qempty">Immich isn\'t set up yet.<br><button class="primary" id="imSetup" style="margin-top:12px">Set up Immich</button></div>';
    $('#imSetup').onclick = () => openSettings('immich');
    renderImmichFoot(); return;
  }
  const list = imVisible();
  const filtered = !!(IM.q.trim() || IM.trOnly);
  g.innerHTML = list.length ? list.map(imCardHTML).join('')
    : (IM.items.length && filtered ? '<div class="empty">No Immich videos match.</div>' : '');
  renderImmichFoot();
}
function renderImmichFoot() {
  const msg = $('#imMsg'), more = $('#imMore');
  if (!msg || !more) return;
  more.classList.toggle('hidden', !IM.next || IM.loading || !!IM.error);
  const list = imVisible();
  const filtered = !!(IM.q.trim() || IM.trOnly);
  let t = '';
  if (!cfg.immichConfigured) t = '';
  else if (IM.albumMissing) t = `The album "${cfg.immichAlbum}" doesn't exist yet. It's made with your first upload.`;
  else if (!IM.items.length) t = IM.loading ? 'Loading from Immich…' : IM.error ? "Couldn't load from Immich: " + IM.error : IM.scope === 'album' ? 'No videos in the album yet.' : 'No videos in Immich yet.';
  else if (!list.length) t = `No matches among the ${IM.items.length} loaded${IM.next ? ' so far' : ''}.`;
  else if (IM.loading) t = `Loading more from Immich… (${IM.items.length} loaded)`;
  else if (IM.error) t = "Couldn't load from Immich: " + IM.error;
  else t = filtered ? `${list.length} of ${IM.items.length} loaded video${IM.items.length === 1 ? '' : 's'}${IM.next ? ', more on the server' : ''}`
    : `${IM.items.length} video${IM.items.length === 1 ? '' : 's'}${IM.next ? '' : ', that\'s all of them'}`;
  msg.textContent = t;
  msg.classList.toggle('qerr', !!IM.error);
}
$('#imGrid').addEventListener('click', e => {
  const c = e.target.closest('.imcard'); if (!c) return;
  const x = IM.items.find(i => i.id === c.dataset.id); if (x) playImmich(x);
});
$('#imGrid').addEventListener('keydown', e => {
  if (e.key !== 'Enter' && e.key !== ' ') return;
  const c = e.target.closest('.imcard'); if (!c) return;
  e.preventDefault(); c.click();
});
// Runs `run` while showing a toast with the live download progress and a Cancel button.
// key = the asset id to follow (empty = whichever download is running).
async function withDownloadProgress(key, label, run) {
  const t = taskToast(`<b>${esc(label)}</b> — starting download…`, () => { api('/api/immich/cancel', { id: key || '' }).catch(() => {}); });
  let stop = false, timer = null;
  const tick = async () => {
    if (stop) return;
    try {
      const r = await api('/api/immich/progress');
      if (stop) return;
      const list = toArr(r.downloads);
      const p = list.find(d => d.id === key) || (!key ? list[0] : null);
      if (p) {
        const pct = p.total > 0 ? p.done / p.total : null;
        const amount = pct === null ? fmtBytes(p.done) : `${Math.round(pct * 100)}% <span class="muted small">(${fmtBytes(p.done)} of ${fmtBytes(p.total)})</span>`;
        t.set(`<b>${esc(label)}</b> — downloading… ${amount}`, pct);
      }
    } catch (e) { }
    timer = setTimeout(tick, 350);
  };
  timer = setTimeout(tick, 250);
  try { return await run(); }
  finally { stop = true; clearTimeout(timer); t.close(); }
}
function downloadError(e) {
  flash(e.message === 'Canceled' ? 'Download canceled.' : e.message, e.message === 'Canceled' ? 'info' : 'err');
}
async function immichDownloadToEdit(x) {
  try {
    const r = await withDownloadProgress(x.id, x.name || 'video', () => api('/api/immich/edit', { id: x.id, name: x.name || '' }));
    if (LIBSRC === 'downloaded') loadDownloads();
    toast(`Downloaded <b>${esc(x.name || 'video')}</b> — opening in the editor`, { kind: 'ok' });
    if (!$('#imPlayer').classList.contains('hidden')) closeImmichPlayer();
    await openFile(r.path);
  } catch (e) { downloadError(e); }
}
async function immichDownloadForLater(x) {
  try {
    await withDownloadProgress(x.id, x.name || 'video', () => api('/api/immich/edit', { id: x.id, name: x.name || '' }));
    if (LIBSRC === 'downloaded') loadDownloads();
    toast(`Downloaded <b>${esc(x.name || 'video')}</b> — kept in Library &gt; Downloaded.`, { kind: 'ok', action: 'Show', onAction: () => { showScreen('library'); setLibSource('downloaded'); } });
  } catch (e) { downloadError(e); }
}
async function immichTranscribe(x) {
  try {
    const chk = await api('/api/tr/immich-check', { id: x.id });
    if (chk.out) {
      await pollTranscripts(); await pollSaid();
      openTranscript(chk.out);
      toast('Opened its existing transcript.', { kind: 'ok' });
      return;
    }
    const r = await withDownloadProgress(x.id, x.name || 'video', () => api('/api/immich/edit', { id: x.id, name: x.name || '' }));
    openTranscribe([r.path], { id: x.id, name: x.name || '' });
  } catch (e) { downloadError(e); }
}
$('#imGrid').addEventListener('contextmenu', e => {
  const c = e.target.closest('.imcard'); if (!c) return;
  e.preventDefault();
  const x = IM.items.find(i => i.id === c.dataset.id); if (!x) return;
  const items = [{ head: x.name || 'Video' }];
  if (x.transcript) items.push({ icon: '&#9635;', label: 'Open transcript (with video)', run: () => openTranscript(x.transcript) });
  items.push(
    { icon: '&#9654;', label: 'Play', run: () => playImmich(x) },
    { icon: '&#9998;', label: 'Download to edit', run: () => immichDownloadToEdit(x) },
    { icon: '&#8681;', label: 'Download only (to Downloaded)', run: () => immichDownloadForLater(x) },
    { icon: '&#9635;', label: 'Transcribe with Whisper', run: () => immichTranscribe(x) },
    { icon: '&#8599;', label: 'Open in Immich', run: () => openInImmich(x.id) });
  if (x.transcript) items.push({ icon: '&#128465;', label: 'Delete transcript…', danger: true, run: () => deleteTranscriptFor('', x.transcript).then(() => loadImmich(true)) });
  openMenu(e.clientX, e.clientY, items);
});

// ---------- Downloaded (videos kept from Immich in Library > Downloaded) ----------
function dlCardHTML(x) {
  const ext = (String(x.name || '').split('.').pop() || '').toUpperCase();
  return `<div class="imcard dlcard" data-path="${esc(x.path)}" tabindex="0" title="Open in editor">` +
    `<div class="imthumb"><span class="imlen">${esc(ext)}</span></div>` +
    `<div class="imname" title="${esc(x.name)}">${esc(x.name)}</div><div class="muted small">${esc(x.modified || '')} · ${fmtSize(x.size || 0)}</div></div>`;
}
async function loadDownloads() {
  const g = $('#dlGrid'), msg = $('#dlMsg'); if (!g) return;
  let r; try { r = await api('/api/downloads/list'); } catch (e) { DLC.items = []; msg.textContent = "Couldn't read the Downloaded folder: " + e.message; g.innerHTML = ''; return; }
  DLC.items = toArr(r.items);
  g.innerHTML = DLC.items.length ? DLC.items.map(dlCardHTML).join('')
    : '<div class="empty" style="grid-column:1/-1">Nothing downloaded yet.<br>Right-click a video in <b>Immich</b> and choose <b>Download to edit</b> or <b>Download only</b>.</div>';
  const total = DLC.items.reduce((a, x) => a + (+x.size || 0), 0);
  msg.textContent = DLC.items.length ? `${DLC.items.length} video${DLC.items.length === 1 ? '' : 's'} · ${fmtSize(total)}` : '';
}
async function deleteDownload(x) {
  if (!(await confirmBox('Remove this downloaded video?', `<b>${esc(x.name)}</b> goes to the Recycle Bin. The video in Immich is not touched.`, 'Remove download'))) return;
  try { await api('/api/downloads/delete', { path: x.path }); toast('Removed from Downloaded.', { kind: 'ok' }); loadDownloads(); }
  catch (e) { flash(e.message, 'err'); }
}
$('#dlRefresh').onclick = () => loadDownloads();
$('#dlClear').onclick = async () => {
  if (!DLC.items.length) { flash('There are no downloaded videos to clear.'); return; }
  if (!(await confirmBox('Clear all downloaded videos?', `${DLC.items.length} downloaded video${DLC.items.length === 1 ? '' : 's'} will go to the Recycle Bin. The originals in Immich are not touched.`, 'Clear downloads'))) return;
  try {
    const r = await api('/api/downloads/clear', {});
    const failed = toArr(r.failed);
    if (!failed.length) {
      toast(`Cleared ${r.cleared} downloaded folder${r.cleared === 1 ? '' : 's'}.`, { kind: 'ok' });
    } else {
      const shown = failed.slice(0, 3).map(esc).join(', ');
      const more = failed.length > 3 ? ` and ${failed.length - 3} more` : '';
      toast(`Cleared ${r.cleared} downloaded folder${r.cleared === 1 ? '' : 's'}. Couldn't remove: ${shown}${more}. They may be open in another program or too big for the Recycle Bin.`, { kind: 'err', ms: 10000 });
    }
    loadDownloads();
  } catch (e) { flash(e.message, 'err'); loadDownloads(); }
};
$('#dlGrid').addEventListener('click', e => {
  const c = e.target.closest('.dlcard'); if (!c) return;
  const x = DLC.items.find(i => i.path === c.dataset.path); if (x) openFile(x.path);
});
$('#dlGrid').addEventListener('keydown', e => {
  if (e.key !== 'Enter' && e.key !== ' ') return;
  const c = e.target.closest('.dlcard'); if (!c) return;
  e.preventDefault(); c.click();
});
$('#dlGrid').addEventListener('contextmenu', e => {
  const c = e.target.closest('.dlcard'); if (!c) return;
  e.preventDefault();
  const x = DLC.items.find(i => i.path === c.dataset.path); if (!x) return;
  const items = [{ head: x.name || 'Video' },
    { icon: '&#9998;', label: 'Open in editor', run: () => openFile(x.path) },
    { icon: '&#9654;', label: 'Play in default player', run: () => openExternal(x.path) },
    { icon: '&#9635;', label: 'Transcribe…', run: () => openTranscribe([x.path]) },
    { icon: '&#128193;', label: 'Show in folder', run: () => api('/api/reveal', { path: x.path }).catch(() => {}) },
    'sep',
    { icon: '&#128465;', label: 'Remove download', danger: true, run: () => deleteDownload(x) }];
  openMenu(e.clientX, e.clientY, items);
});

// ---------- the player ----------
const IP = { id: '', name: '' };
function playImmich(x) {
  IP.name = x.name || '';
  IP.id = x.id;
  $('#imTitle').textContent = x.name || 'Video';
  $('#imSub').textContent = x.date ? fmtDate(x.date) : '';
  const v = $('#imVideo');
  v.src = mediaSrc('/immich/video/' + encodeURIComponent(x.id));
  v.onerror = () => { $('#imSub').textContent = "This video won't play here. If thumbnails are missing too, the API key needs the asset.view permission. Otherwise try Open in Immich."; };
  openModal('#imPlayer');
  v.play().catch(() => {});
}
function closeImmichPlayer() {
  const v = $('#imVideo');
  v.pause(); v.removeAttribute('src'); v.load();   // stops the stream from Immich
  closeModal('#imPlayer');
}
function openInImmich(id) { api('/api/immich/open', { id }).catch(e => flash(e.message)); }
$('#imClose').onclick = closeImmichPlayer;
$('#imOpen').onclick = () => { if (IP.id) openInImmich(IP.id); };
$('#imEdit').onclick = () => { if (IP.id) immichDownloadToEdit({ id: IP.id, name: IP.name }); };
$('#imPlayer').addEventListener('mousedown', e => { if (e.target === $('#imPlayer')) closeImmichPlayer(); });
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && !$('#imPlayer').classList.contains('hidden')) { e.preventDefault(); closeImmichPlayer(); }
});
