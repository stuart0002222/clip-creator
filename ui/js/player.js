// Clip Creator: Auto-next, volume and audio tracks, full screen.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- auto-next: go straight on to the next recording ----------
// "Next" follows the library's order (and search), skipping recordings that are in the queue
// or already clipped / exported, so you only see the ones still to do.
const AN = { on: false };
function isDone(f) { return f.queued || f.clips > 0 || f.whole; }
// the recordings after the one that's open, in library order (taken before it changes)
function nextCandidates() {
  const list = visibleFiles().map(f => f.path);
  const i = S.file ? list.indexOf(S.file.path) : -1;
  return list.slice(i + 1);
}
function remainingCount() {
  const later = new Set(nextCandidates());
  return L.files.filter(f => later.has(f.path) && !isDone(f)).length;
}
function showAutoNext() {
  $('#autoNext').classList.toggle('on', AN.on);
  const n = AN.on && S.file ? remainingCount() : 0;
  $('#autoLeft').textContent = AN.on && S.file ? (n ? n + ' left' : 'last one') : '';
  $('#nextRec').title = 'Skip to the next recording' + (keysFor('nextRecording') ? ' (' + keysFor('nextRecording') + ')' : '');
  $('#prevRec').title = 'Previous recording' + (keysFor('prevRecording') ? ' (' + keysFor('prevRecording') + ')' : '');
}
$('#autoNext').onclick = () => {
  AN.on = !AN.on; showAutoNext(); $('#autoNext').blur();
  api('/api/save', { autoNext: AN.on }).catch(() => {});
  flash(AN.on ? 'Auto-next is on: after you add a clip, the next recording opens.' : 'Auto-next is off.');
};
$('#nextRec').onclick = () => { $('#nextRec').blur(); goNext('skip'); };
$('#prevRec').onclick = () => { $('#prevRec').blur(); goPrev(); };
// the recording before this one in the library (whether it's done or not)
async function goPrev() {
  if (jobBusy || S.busy) { flash('Please wait until the current task has finished.'); return; }
  const list = visibleFiles().map(f => f.path);
  const i = S.file ? list.indexOf(S.file.path) : -1;
  if (i <= 0) { flash(i === 0 ? 'This is the first recording in the library.' : 'This recording isn\'t in the library list.'); return; }
  const f = L.files.find(x => x.path === list[i - 1]);
  if (f && f.queued) { flash('The previous recording is waiting in the export queue.'); return; }
  await openFile(list[i - 1]);
  showAutoNext();
}
async function goNext(why, what, order) {
  if (jobBusy || (S.busy && why === 'skip')) { flash('Please wait until the current task has finished.'); return; }
  order = order || nextCandidates();
  await loadFiles(true);                         // fresh "clipped / in queue" state
  const byPath = new Map(L.files.map(f => [f.path, f]));
  const next = order.map(p => byPath.get(p)).find(f => f && !isDone(f) && !L.hidden.has(f.path));
  const done = why === 'clip' ? `Added <b>${esc(what)}</b> to the queue.` : '';
  if (!next) {
    if (why === 'skip') { flash('That was the last recording still to do.'); return; }
    closeEditor(); showScreen('library');
    toast((done ? done + ' ' : '') + 'That was the last recording still to do.', { kind: 'ok' });
    return;
  }
  if (why === 'skip' && S.segs.length) S.segs = [];   // sections stay saved with that recording
  if (done) toast(done + ' Opening the next one.', { kind: 'ok' });
  await openFile(next.path);
  showAutoNext();
}

// ---------- volume and audio track ----------
// Track 1 plays with the video. Any other track (Mic, Game, Discord...) is a separate audio
// copy made in the background, played in step with the video while the video is muted.
const aud = $('#trackAudio');
const AU = { vol: 1, muted: false, track: 0, tracks: [] };
let volTimer = null;
function saveVolume() { clearTimeout(volTimer); volTimer = setTimeout(() => api('/api/save', { volume: AU.vol, muted: AU.muted }).catch(() => {}), 500); }
function applyAudio() {
  const solo = AU.track > 0;
  video.volume = AU.vol; aud.volume = AU.vol;
  video.muted = AU.muted || solo;
  aud.muted = AU.muted || !solo;
}
function showVolume() {
  const v = AU.muted ? 0 : AU.vol;
  $('#vol').value = v;
  $('#muteBtn').innerHTML = ico(AU.muted || v === 0 ? 'mute' : v < 0.5 ? 'volLow' : 'volume', 17);
  $('#muteBtn').title = (AU.muted ? 'Unmute' : 'Mute') + (keysFor('toggleMute') ? ' (' + keysFor('toggleMute') + ')' : '');
  $('#vol').title = 'Volume ' + Math.round(v * 100) + '%';
}
function setVolume(v) {
  v = Math.max(0, Math.min(1, Math.round(v * 100) / 100));
  AU.vol = v; AU.muted = v === 0;
  applyAudio(); showVolume(); saveVolume();
}
function setMuted(m) {
  if (!m && AU.vol === 0) AU.vol = 0.5;
  AU.muted = m; applyAudio(); showVolume(); saveVolume();
}
$('#vol').addEventListener('input', e => setVolume(+e.target.value));
$('#muteBtn').onclick = () => setMuted(!AU.muted);
// scroll over the volume control to change it
$('#vol').parentElement.addEventListener('wheel', e => { e.preventDefault(); setVolume(AU.vol + (e.deltaY < 0 ? 0.05 : -0.05)); }, { passive: false });

function trackLabel(t) { return `${t.index + 1} · ${t.title || (t.index === 0 ? 'Track 1' : 'Track ' + (t.index + 1))}`; }
// tracks: [{index, title, state}] from the server (state: done | running | waiting | error)
function setTracks(tracks) {
  AU.tracks = toArr(tracks);
  const sel = $('#trackSel');
  sel.classList.toggle('hidden', AU.tracks.length < 2);
  sel.innerHTML = AU.tracks.map(t => `<option value="${t.index}"${t.index === AU.track ? ' selected' : ''}>${esc(trackLabel(t))}${t.index > 0 && t.state !== 'done' ? (t.state === 'error' ? ' (unavailable)' : ' (preparing…)') : ''}</option>`).join('');
  sel.title = 'Audio track to listen to' + (keysFor('nextTrack') ? ' (' + keysFor('nextTrack') + ')' : '');
}
function chooseTrack(i, quiet) {
  const t = AU.tracks.find(x => x.index === i);
  if (!t) return;
  if (i > 0 && t.state !== 'done') {
    flash(t.state === 'error' ? "That track couldn't be prepared." : `${t.title || 'That track'} is still being prepared. Try again in a moment.`);
    $('#trackSel').value = AU.track; return;
  }
  AU.track = i;
  if (i > 0) {
    aud.src = mediaSrc('/media/track?n=' + i + '&id=' + encodeURIComponent(S.file ? S.file.id : '') + '&t=' + Date.now());
    aud.playbackRate = video.playbackRate;
    syncAudio(true);
  } else { aud.pause(); aud.removeAttribute('src'); aud.load(); }
  applyAudio(); showTrackWave();
  $('#trackSel').value = i;
  if (!quiet) flash('Listening to ' + trackLabel(t));
}
function cycleTrack() {
  if (AU.tracks.length < 2) return;
  const ready = AU.tracks.filter(t => t.index === 0 || t.state === 'done');
  const k = ready.findIndex(t => t.index === AU.track);
  chooseTrack(ready[(k + 1) % ready.length].index);
}
$('#trackSel').addEventListener('change', e => { chooseTrack(+e.target.value); e.target.blur(); });
function syncAudio(force) {
  if (AU.track === 0 || !aud.src) return;
  if (force || Math.abs(aud.currentTime - video.currentTime) > 0.12) { try { aud.currentTime = video.currentTime; } catch (e) {} }
  if (!video.paused && aud.paused) aud.play().catch(() => {});
  if (video.paused && !aud.paused) aud.pause();
}
video.addEventListener('play', () => syncAudio(true));
video.addEventListener('pause', () => { aud.pause(); syncAudio(true); });
video.addEventListener('seeked', () => syncAudio(true));
video.addEventListener('ratechange', () => { aud.playbackRate = video.playbackRate; });
video.addEventListener('timeupdate', () => syncAudio(false));
function resetTracks() { AU.track = 0; aud.pause(); aud.removeAttribute('src'); aud.load(); setTracks([]); applyAudio(); }

// ---------- full screen ----------
const stage = $('.stage');
let fsIdleTimer = null;
function isFs() { return stage.classList.contains('fs'); }
async function setFullscreen(on) {
  if (on === isFs()) return;
  if (on) {
    if (!S.duration) return;
    stage.classList.add('fs');
    try { await stage.requestFullscreen(); } catch (e) { /* the app window going full screen still covers it */ }
    api('/api/window', { fullscreen: true }).catch(() => {});
    fsActivity(); fsUpdate();
  } else {
    stage.classList.remove('fs', 'idle'); clearTimeout(fsIdleTimer);
    if (document.fullscreenElement) { try { await document.exitFullscreen(); } catch (e) {} }
    api('/api/window', { fullscreen: false }).catch(() => {});
  }
  $('#fsBtn').title = (isFs() ? 'Exit full screen' : 'Full screen') + (keysFor('fullscreen') ? ' (' + keysFor('fullscreen') + ')' : '');
}
document.addEventListener('fullscreenchange', () => { if (!document.fullscreenElement && isFs()) setFullscreen(false); });
// Esc leaves full screen (before it would deselect a section)
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && isFs()) { e.preventDefault(); e.stopImmediatePropagation(); setFullscreen(false); }
}, true);
function fsActivity() {
  stage.classList.remove('idle'); clearTimeout(fsIdleTimer);
  if (isFs()) fsIdleTimer = setTimeout(() => { if (!video.paused) stage.classList.add('idle'); }, 2500);
}
let fsSeeking = false;
function fsUpdate() {
  if (!isFs() || !S.duration) return;
  $('#fsTime').textContent = fmt(video.currentTime) + ' / ' + fmt(S.duration);
  if (!fsSeeking) $('#fsSeek').value = Math.round(video.currentTime / S.duration * 1000);
  $('#fsPlay').innerHTML = ico(video.paused ? 'play' : 'pause', 20);
}
stage.addEventListener('mousemove', fsActivity);
video.addEventListener('timeupdate', fsUpdate);
video.addEventListener('play', () => { fsUpdate(); fsActivity(); });
video.addEventListener('pause', () => { fsUpdate(); fsActivity(); });
video.addEventListener('dblclick', () => setFullscreen(!isFs()));
$('#fsBtn').onclick = () => setFullscreen(!isFs());
$('#fsExit').onclick = () => setFullscreen(false);
$('#fsPlay').onclick = () => { if (video.paused) video.play().catch(() => {}); else video.pause(); };
$('#fsSeek').addEventListener('input', e => { fsSeeking = true; seek(+e.target.value / 1000 * S.duration); fsActivity(); });
$('#fsSeek').addEventListener('change', () => { fsSeeking = false; });
