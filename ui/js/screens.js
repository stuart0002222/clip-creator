// Clip Creator: Saved sections, timeline thumbnails and waveform, overlay and status, switching screens.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- save sections & markers per recording ----------
let marksTimer = null, marksBody = null;
function saveMarksSoon() {
  if (!S.marksLoaded || !S.file || !S.file.id) return;
  marksBody = { id: S.file.id, segs: S.segs.map(x => ({ start: x.start, end: x.end })), markers: S.markers.slice(), handled: S.handled.slice(), kept: S.kept.slice() };
  clearTimeout(marksTimer);
  marksTimer = setTimeout(() => { const b = marksBody; marksBody = null; if (b) api('/api/marks', b).catch(() => {}); }, 600);
}
function flushMarks() {
  clearTimeout(marksTimer);
  if (marksBody) { navigator.sendBeacon('/api/marks', new Blob([JSON.stringify(marksBody)], { type: 'application/json' })); marksBody = null; }
}
function dropPendingMarks() { clearTimeout(marksTimer); marksBody = null; }

// ---------- timeline thumbnails & waveform ----------
// Colour thresholds relative to the track shown: bright = loudest 5%, lighter = loudest 20%.
// Near-silence (below WAVE_QUIET) isn't counted. Otherwise a mic that is mostly silent would
// have every word marked as loud.
const WAVE_QUIET = 60;
function waveLevels() {
  const wv = S.wave, hist = new Uint32Array(256);
  let heard = 0;
  for (let i = 0; i < wv.length; i++) if (wv[i] >= WAVE_QUIET) { hist[wv[i]]++; heard++; }
  const at = q => { let need = heard * q, acc = 0; for (let v = 255; v >= 0; v--) { acc += hist[v]; if (acc >= need) return v; } return 0; };
  S.waveLoud = Math.max(80, at(0.05) + 1);
  S.waveMid = Math.max(WAVE_QUIET, at(0.20) + 1);
  if (S.waveMid > S.waveLoud) S.waveMid = S.waveLoud;
}
// The timeline shows the waveform of the track you're listening to.
// S.waves: one per audio track, { state, data }, filled in by loadExtras.
function showTrackWave() {
  const w = S.waves[AU.track];
  S.wave = w ? w.data : new Uint8Array(0);
  S.waveNote = !w || S.wave.length ? '' : w.state === 'error' ? "This track's waveform couldn't be made"
    : ['waiting', 'running'].includes(w.state) ? "Making this track's waveform…" : '';
  waveLevels(); bgDirty();
}
const waveEnded = w => ['done', 'error', 'none'].includes(w.state);
async function loadExtras(id) {
  while (S.file && S.file.id === id) {
    let x; try { x = await api('/api/extras'); } catch (e) { break; }
    if (x.id !== id) { await sleep(500); continue; }
    if (!S.strip && x.strip.state === 'done' && x.strip.n) {
      const files = Math.ceil(x.strip.n / x.strip.per), imgs = [];
      for (let k = 0; k < files; k++) { const im = new Image(); im.onload = bgDirty; im.src = authUrl(`/strip/${id}/${k}.jpg`); imgs.push(im); }
      S.strip = { n: x.strip.n, per: x.strip.per, imgs };
    }
    const waves = toArr(x.waves);
    for (let n = 0; n < waves.length; n++) {
      const own = S.waves[n] || (S.waves[n] = { state: '', data: new Uint8Array(0) });
      const from = own.data.length;
      let changed = own.state !== waves[n].state;
      own.state = waves[n].state;
      if (waves[n].length > from) {
        let w; try { w = await api(`/api/wave?track=${n}&from=${from}`); } catch (e) { w = null; }
        if (!S.file || S.file.id !== id) return;
        if (w && w.id === id && w.data) {
          const bin = atob(w.data), merged = new Uint8Array(w.from + bin.length);
          merged.set(own.data.subarray(0, w.from));
          for (let i = 0; i < bin.length; i++) merged[w.from + i] = bin.charCodeAt(i);
          own.data = merged; changed = true;
        }
      }
      if (changed && n === AU.track) showTrackWave();
    }
    const tr = toArr(x.tracks);
    if (JSON.stringify(tr) !== JSON.stringify(AU.tracks)) setTracks(tr);
    const tracksDone = tr.every(t => t.index === 0 || ['done', 'error'].includes(t.state));
    const stripDone = ['done', 'error'].includes(x.strip.state);
    const wavesDone = waves.every((w, n) => waveEnded(w) && S.waves[n].data.length >= w.length);
    if (stripDone && wavesDone && tracksDone) break;
    await sleep(800);
  }
  if (S.file && S.file.id === id) loadSuggestions(id);
}

// ---------- overlay & status ----------
function showOverlay(text, progress, sub) {
  $('#overlay').classList.remove('hidden', 'fading');
  $('#ovText').textContent = text;
  $('#ovSub').textContent = sub || '';
  $('#ovBarWrap').classList.toggle('hidden', progress === undefined || progress === null);
  if (progress !== undefined && progress !== null) $('#ovBar').style.width = Math.round(progress * 100) + '%';
}
function hideOverlay() {
  const o = $('#overlay'); if (o.classList.contains('hidden') || o.classList.contains('fading')) return;
  o.classList.add('fading');
  setTimeout(() => { if (o.classList.contains('fading')) { o.classList.add('hidden'); o.classList.remove('fading'); } }, 200);
}
function setStatus(html, kind, progress) {
  const el = $('#status');
  el.className = 'status' + (kind ? ' ' + kind : '');
  el.innerHTML = html + (progress !== undefined ? `<div class="bar"><div style="width:${Math.round(progress * 100)}%"></div></div>` : '');
}
function setChip(text, kind) {
  const c = $('#jobChip');
  if (!text) { c.classList.add('hidden'); return; }
  c.classList.remove('hidden'); c.className = 'chip' + (kind ? ' ' + kind : ''); c.textContent = text; c.title = text;
}

async function waitJob(onTick) {
  jobBusy = true; updateExportUI();
  try {
    while (true) {
      const s = await api('/api/status');
      if (!s.busy) { setChip(''); return s; }
      setChip(s.phase + (s.progress ? ' · ' + Math.round(s.progress * 100) + '%' : ''), 'busy');
      if (onTick) onTick(s);
      await sleep(350);
    }
  } finally { jobBusy = false; updateExportUI(); }
}

function confirmBox(title, html, okText) {
  return new Promise(res => {
    $('#cfTitle').textContent = title; $('#cfBody').innerHTML = html; $('#cfYes').textContent = okText || 'OK';
    openModal('#confirmModal');
    setTimeout(() => $('#cfYes').focus(), 0);
    const done = v => { closeModal('#confirmModal'); $('#cfYes').onclick = $('#cfNo').onclick = null; document.removeEventListener('keydown', onKey, true); res(v); };
    const onKey = e => { if (e.key === 'Escape') { e.preventDefault(); e.stopImmediatePropagation(); done(false); } };
    document.addEventListener('keydown', onKey, true);
    $('#cfYes').onclick = () => done(true); $('#cfNo').onclick = () => done(false);
  });
}

// ---------- screens ----------
function showScreen(name) {
  if (name === 'transcripts' && !trOn()) name = 'library';
  if (name !== 'editor' && document.querySelector('.stage.fs')) setFullscreen(false);
  const changed = UI.screen !== name;
  UI.screen = name;
  if (changed) { const el = $('#' + name); el.classList.remove('enter'); void el.offsetWidth; el.classList.add('enter'); }
  $('#library').classList.toggle('hidden', name !== 'library');
  $('#editor').classList.toggle('hidden', name !== 'editor');
  $('#queue').classList.toggle('hidden', name !== 'queue');
  $('#transcripts').classList.toggle('hidden', name !== 'transcripts');
  const app = document.querySelector('.app');
  app.classList.toggle('qmode', name === 'queue');
  app.classList.toggle('trmode', name === 'transcripts');
  app.classList.toggle('libmode', name === 'library');
  app.classList.toggle('edmode', name === 'editor');
  $('#tabQueue').classList.toggle('active', name === 'queue');
  $('#tabTr').classList.toggle('active', name === 'transcripts');
  $('#tabVo').classList.toggle('active', false);   // svView marks the active one when it's the transcript screen
  if (name === 'queue') { renderQueue(); pollQueueSoon(0); }
  if (name === 'library' && typeof onLibraryShown === 'function') onLibraryShown();
  if (typeof QS !== 'undefined') updateQueueChips();
  $('#secPanel').classList.toggle('hidden', name !== 'editor');
  $('#libHelp').classList.toggle('hidden', name !== 'library');
  $('#remuxField').classList.toggle('hidden', name !== 'library');
  $('#autoTrField').classList.toggle('hidden', name !== 'editor');
  $('#tabLib').classList.toggle('active', name === 'library');
  $('#tabEd').classList.toggle('active', name === 'editor');
  $('#tabEd').disabled = !S.file;
  if (name === 'editor') { dirtyCanvas = dirtySegs = true; }
  if (typeof updateSelBar === 'function') updateSelBar();
  updateExportUI();
  svScreen(name, changed);
}
$('#tabLib').onclick = () => { if (UI.screen === 'editor') leaveEditor(); else if (UI.screen !== 'library') { showScreen('library'); loadFiles(true); } };
$('#tabQueue').onclick = () => showScreen('queue');
$('#tabTr').onclick = () => { showScreen('transcripts'); svView('list'); };
$('#tabVo').onclick = () => { showScreen('transcripts'); svView('voices'); };
$('#queueChip').onclick = () => showScreen($('#queueChip').dataset.to);
$('#tabEd').onclick = () => { if (S.file) showScreen('editor'); };
$('#backLib').onclick = () => leaveEditor();

// Sections and markers are saved with each recording as you work, so leaving keeps them.
async function leaveEditor() {
  if (S.segs.length) toast(`Your ${S.segs.length} section${S.segs.length === 1 ? ' is' : 's are'} saved with this recording for next time.`, { kind: 'ok' });
  closeEditor();
  showScreen('library');
  loadFiles();
}
function closeEditor() {
  if (isFs()) setFullscreen(false);
  api('/api/close', {}).catch(() => {});
  resetPlayer();
  S.file = null; $('#tabEd').disabled = true; $('#tabEd').textContent = 'Editor';
}
