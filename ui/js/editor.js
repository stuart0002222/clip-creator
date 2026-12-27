// Clip Creator: The editor: opening a recording and playing it.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- editor: open & playback ----------
function resetPlayer() {
  flushMarks();
  stopReverse();
  video.pause(); video.removeAttribute('src'); video.load(); video.playbackRate = 1;
  resetTracks();
  S.marksLoaded = false;
  S.duration = 0; S.kf = []; S.segs = []; clearSecSel(); S.playSections = false;
  S.markers = []; S.suggested = []; S.handled = []; S.kept = []; S.sugSel = null; $('#sugNote').classList.add('hidden'); S.strip = null; S.waves = []; showTrackWave(); S.undo = []; S.redo = [];
  bgDirty(); dirtySegs = true; renderList(); renderMarkers(); updateUndoButtons(); updateSpeed();
  showOverlay('Open a recording from the Library.', null);
}

async function openFile(path) {
  if (jobBusy || S.busy) { flash('Please wait until the current task has finished.'); return; }
  if (L.hidden.has(path)) {   // deleted a moment ago: opening it again cancels that
    for (const b of [...DEL.pending]) if (b.paths.includes(path)) {
      b.paths = b.paths.filter(p => p !== path);
      if (!b.paths.length) { b.done = true; clearTimeout(b.timer); DEL.pending = DEL.pending.filter(x => x !== b); if (b.toast) b.toast.close(); }
    }
    L.hidden.delete(path);
  }
  resetPlayer();
  S.file = { path, name: baseName(path) }; S.fallback = 0; S.date = ''; S.dateManual = null; FX.tagged = false;
  $('#status').classList.add('hidden');
  $('#curfile').textContent = S.file.name; $('#curinfo').textContent = '';
  $('#tabEd').title = 'Editor (Ctrl + 2): ' + S.file.name;
  showScreen('editor');
  S.busy = true; updateExportUI();
  showOverlay('Opening ' + S.file.name, 0, 'Reading keyframes. Your file is not changed.');
  try {
    await api('/api/open', { path });
    const st = await waitJob(s => showOverlay(s.phase, s.progress, 'The first time a recording is opened this reads the whole file. Next time it is instant.'));
    if (st.error) throw new Error(st.error);
    if (!S.file || S.file.path !== path) return;
    const r = st.result;
    S.file = r; S.duration = r.duration; S.kf = toArr(r.keyframes); if (!S.kf.length) S.kf = [0];
    FX.tagged = !!r.taggedHdr;
    showAutoNext();
    S.codec = r.codec; S.date = r.date || ''; S.dateLabel = r.dateLabel || ''; S.dateCheck = !!r.dateCheck; S.ext = r.ext;
    $('#curinfo').textContent = `${fmt(r.duration, 0)} · ${r.codec.toUpperCase()} · ${r.audioTracks} audio track${r.audioTracks === 1 ? '' : 's'} · ${S.kf.length} keyframes`;
    setView(0, S.duration);
    // bring back sections and markers saved last time this recording was open
    const mk = r.marks;
    if (mk) {
      for (const x of toArr(mk.segs)) {
        const a = +x.start, b = +x.end;
        if (!(b > a) || a < 0 || a >= S.duration) continue;
        const st = kfFloor(a); let en = endCeil(Math.min(b, S.duration) - 1e-3, S.duration);
        if (en > st) addRange(st, en);
      }
      S.markers = toArr(mk.markers).map(Number).filter(t => t >= 0 && t <= S.duration).sort((p, q) => p - q);
      S.handled = toArr(mk.handled).map(Number).filter(isFinite);
      S.kept = toArr(mk.kept).filter(k => Array.isArray(k) && k.length === 2);
    }
    S.marksLoaded = true;
    renderList(); renderMarkers();
    if (S.segs.length || S.markers.length) flash(`Restored ${S.segs.length} section${S.segs.length === 1 ? '' : 's'} and ${S.markers.length} marker${S.markers.length === 1 ? '' : 's'} from last time.`);
    hideOverlay();
    loadPreview();
    loadExtras(r.id);
  } catch (e) {
    showOverlay("Couldn't open this recording", null, e.message);
  } finally {
    S.busy = false; renderList(); updateExportUI();
  }
}

function hevcPlayable() { return !!video.canPlayType('video/mp4; codecs="hvc1.1.6.L120.90"'); }
function loadPreview() {
  if (S.codec === 'hevc' && !hevcPlayable()) { usePreviewCopy("This browser can't play HEVC video."); return; }
  video.src = mediaUrl();
}
video.addEventListener('error', () => {
  if (!video.getAttribute('src') || !S.duration) return;
  if (S.fallback === 0 && S.ext === '.mkv') waitForWorkCopy();
  else if (S.fallback < 2) usePreviewCopy("The video couldn't be played here.");
});
async function waitForWorkCopy() {
  S.fallback = 1;
  const path = S.file.path;
  video.removeAttribute('src'); video.load();
  while (S.file && S.file.path === path) {
    let r; try { r = await api('/api/preview-work', {}); } catch (e) { break; }
    if (r.ready) { hideOverlay(); video.src = mediaUrl(); return; }
    if (r.state === 'error' || r.state === 'none') break;
    showOverlay("This .mkv can't be played directly here, so it's being converted to .mp4 (lossless).", r.progress || 0, 'This copy is also what the clip is cut from.');
    await sleep(800);
  }
  if (S.file && S.file.path === path) usePreviewCopy('');
}
async function usePreviewCopy(reason) {
  if (!S.duration || S.fallback >= 2) return;
  S.fallback = 2;
  if (jobBusy) { showOverlay((reason ? reason + ' ' : '') + 'Waiting for the current task before making a preview copy.', null); while (jobBusy) await sleep(500); }
  const path = S.file && S.file.path;
  video.pause(); video.removeAttribute('src'); video.load();
  const sub = 'This copy is only for watching here. The exported clip is still cut from your original, untouched.';
  showOverlay((reason ? reason + ' ' : '') + 'Making a smaller preview copy…', 0, sub);
  try {
    await api('/api/proxy', {});
    const st = await waitJob(s => showOverlay(s.phase, s.progress, sub));
    if (st.error) throw new Error(st.error);
    if (!S.file || S.file.path !== path) return;
    hideOverlay();
    video.src = mediaUrl();
  } catch (e) { showOverlay("Couldn't make a preview copy", null, e.message); }
}
$('#proxyLink').onclick = e => { e.preventDefault(); if (S.duration && !jobBusy) { S.fallback = 0; usePreviewCopy(''); } };

// working-copy status chip in the editor (one request at a time)
let prepPolling = false;
setInterval(async () => {
  if (prepPolling || UI.screen !== 'editor' || !S.file || jobBusy) return;
  prepPolling = true;
  let s; try { s = await api('/api/status', undefined, 8000); } catch (e) { return; } finally { prepPolling = false; }
  const p = s.prep, chip = $('#prepChip');
  if (p.state === 'running') {
    chip.className = 'chip busy';
    chip.textContent = 'Preparing lossless copy ' + Math.round(p.progress * 100) + '%';
    chip.title = 'You can mark sections and add the clip to the queue now. The export waits for this to finish.';
  }
  else if (p.state === 'done') { chip.className = 'chip ok'; chip.textContent = 'Ready to export'; chip.title = ''; }
  else if (p.state === 'error') { chip.className = 'chip err'; chip.textContent = 'Lossless copy failed'; chip.title = p.error; }
  else { chip.className = 'chip'; chip.textContent = ''; }
}, 1000);
