// Clip Creator: The Queue's "In Immich" tab: videos already in Immich, played from there.
// (The files in this folder are loaded in order and share one scope; see index.html.)
// Thumbnails and video come through the app (/immich/...), so the API key never reaches here.

'use strict';

// ---------- Queue / In Immich tabs ----------
const IM = { tab: 'jobs', scope: '', items: [], next: null, loading: false, loaded: false, seq: 0, error: '' };
function showQueueTab(tab) {
  IM.tab = tab;
  document.querySelectorAll('#qtabs button').forEach(b => b.classList.toggle('on', b.dataset.qtab === tab));
  const im = tab === 'immich', tr = tab === 'transcripts', vo = tab === 'voices';
  $('#qlist').classList.toggle('hidden', im || tr || vo);
  $('#trView').classList.toggle('hidden', !tr);
  $('#voView').classList.toggle('hidden', !vo);
  $('#imView').classList.toggle('hidden', !im);
  document.querySelectorAll('.qjobsonly').forEach(x => x.classList.toggle('hidden', im || tr || vo));
  document.querySelectorAll('.qtronly').forEach(x => x.classList.toggle('hidden', !tr));
  document.querySelectorAll('.qimonly').forEach(x => x.classList.toggle('hidden', !im));
  if (tr) { $('#qnote').classList.add('hidden'); renderTranscripts(); pollTranscriptsSoon(0); }
  else if (vo) { $('#qnote').classList.add('hidden'); renderVoices(); pollVoicesSoon(0); }
  else if (im) {
    $('#qnote').classList.add('hidden');
    $('#imScope').classList.toggle('hidden', !cfg.immichAlbum);
    if (!IM.scope) IM.scope = cfg.immichAlbum ? 'album' : 'all';
    showScope();
    if (!IM.loaded) loadImmich(true);
  } else renderQueue();
}
$('#qtabs').addEventListener('click', e => { const b = e.target.closest('[data-qtab]'); if (b) showQueueTab(b.dataset.qtab); });
function showScope() { document.querySelectorAll('#imScope button').forEach(b => b.classList.toggle('on', b.dataset.scope === IM.scope)); }
$('#imScope').addEventListener('click', e => {
  const b = e.target.closest('[data-scope]'); if (!b || b.dataset.scope === IM.scope) return;
  IM.scope = b.dataset.scope; showScope(); loadImmich(true);
});
$('#imRefresh').onclick = () => loadImmich(true);
$('#imMore').onclick = () => loadImmich(false);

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
  appendImmich(add, reset);
  renderImmichFoot();
}
function imCardHTML(x) {
  const len = x.duration > 0 ? `<span class="imlen">${fmt(x.duration, 0)}</span>` : '';
  return `<div class="imcard" data-id="${esc(x.id)}" tabindex="0" title="Play">` +
    `<div class="imthumb"><img src="/immich/thumb/${esc(x.id)}" alt="" loading="lazy" onerror="this.remove()">${len}<span class="implay">&#9654;</span></div>` +
    `<div class="imname">${esc(x.name || 'Video')}</div><div class="muted small">${esc(fmtDate(x.date || ''))}</div></div>`;
}
function renderImmich() {
  const g = $('#imGrid');
  if (!cfg.immichConfigured) {
    g.innerHTML = '<div class="qempty">Immich isn\'t set up yet.<br><button class="primary" id="imSetup" style="margin-top:12px">Set up Immich</button></div>';
    $('#imSetup').onclick = () => openSettings('immich');
    renderImmichFoot(); return;
  }
  g.innerHTML = IM.items.map(imCardHTML).join('');
  renderImmichFoot();
}
function appendImmich(add, reset) {
  const g = $('#imGrid');
  if (reset) g.innerHTML = '';
  g.insertAdjacentHTML('beforeend', add.map(imCardHTML).join(''));
}
function renderImmichFoot() {
  const msg = $('#imMsg'), more = $('#imMore');
  more.classList.toggle('hidden', !IM.next || IM.loading || !!IM.error);
  let t = '';
  if (!cfg.immichConfigured) t = '';
  else if (IM.loading) t = 'Loading from Immich…';
  else if (IM.error) t = "Couldn't load from Immich: " + IM.error;
  else if (IM.albumMissing) t = `The album "${cfg.immichAlbum}" doesn't exist yet. It's made with your first upload.`;
  else if (!IM.items.length) t = IM.scope === 'album' ? 'No videos in the album yet.' : 'No videos in Immich yet.';
  else t = `${IM.items.length} video${IM.items.length === 1 ? '' : 's'}${IM.next ? '' : ', that\'s all of them'}`;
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
$('#imGrid').addEventListener('contextmenu', e => {
  const c = e.target.closest('.imcard'); if (!c) return;
  e.preventDefault();
  const x = IM.items.find(i => i.id === c.dataset.id); if (!x) return;
  openMenu(e.clientX, e.clientY, [{ head: x.name || 'Video' },
    { icon: '&#9654;', label: 'Play', run: () => playImmich(x) },
    { icon: '&#8599;', label: 'Open in Immich', run: () => openInImmich(x.id) }]);
});

// ---------- the player ----------
const IP = { id: '' };
function playImmich(x) {
  IP.id = x.id;
  $('#imTitle').textContent = x.name || 'Video';
  $('#imSub').textContent = x.date ? fmtDate(x.date) : '';
  const v = $('#imVideo');
  v.src = MEDIA + '/immich/video/' + encodeURIComponent(x.id);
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
$('#imPlayer').addEventListener('mousedown', e => { if (e.target === $('#imPlayer')) closeImmichPlayer(); });
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && !$('#imPlayer').classList.contains('hidden')) { e.preventDefault(); closeImmichPlayer(); }
});
