// Clip Creator: The small player beside a transcript, with "Voices only".
// (The files in this folder are loaded in order and share one scope; see index.html.)
// It moves between the Transcripts screen and the check step together with the lines (checker.js),
// and has nothing to do with the editor's player.

'use strict';

// voices: the sound without the game: '' (not asked for) | making | ready | none
const MP = { out: '', length: 0, video: false, immich: '', voices: '', solo: true, stopAt: null, playFrom: 0, own: false, seq: 0 };
const mpv = $('#mpVideo'), mpa = $('#mpAudio');
const mpSolo = () => MP.solo && MP.voices === 'ready';

// clip: false = there's nothing to play. whole: a long recording, where only the video's own sound is used.
// immich: when there is no local file, the Immich asset to stream instead.
function mpLoad(out, clip, whole, length, immich) {
  mpStop();
  immich = immich || '';
  Object.assign(MP, { out, length: length || 0, video: clip, immich, voices: whole || immich ? 'none' : '', seq: MP.seq + 1 });
  mpa.removeAttribute('src'); mpa.load();
  if (clip) mpv.src = immich ? mediaSrc(`/immich/video/${encodeURIComponent(immich)}?t=${Date.now()}`) : mediaSrc(`/media/said?out=${encodeURIComponent(out)}&t=${Date.now()}`);
  else { mpv.removeAttribute('src'); mpv.load(); }
  mpNote(immich ? 'Streaming from Immich.' : clip || !out ? '' : 'The video isn\'t here any more, so it can\'t be played. The words can still be corrected.');
  $('#mpSoloRow').classList.toggle('hidden', !!whole || !clip || !!immich);
  mpApply(); mpShow();
  if (clip && !whole && !immich && MP.solo) mpVoices();
}
function mpNote(text) { $('#mpNote').textContent = text; $('#mpNote').classList.toggle('hidden', !text); }
async function mpVoices() {
  if (MP.voices) return;
  const seq = MP.seq;
  MP.voices = 'making'; mpShow();
  let note = '';
  try { await api('/api/said/voices', { out: MP.out }, 120000); }
  catch (e) { note = e.message; }
  if (seq !== MP.seq) return;
  MP.voices = note ? 'none' : 'ready';
  $('#mpSoloNote').textContent = note || 'Mutes the game while you check';
  if (!note) mpa.src = mediaSrc(`/media/said-voices?out=${encodeURIComponent(MP.out)}&t=${Date.now()}`);
  mpApply(); mpSync(true); mpShow();
}
function mpApply() {
  mpv.volume = mpa.volume = AU.vol || 1;
  mpv.muted = mpSolo(); mpa.muted = !mpSolo();
}
function mpSync(force) {
  if (!mpSolo()) { mpa.pause(); return; }
  if (force || Math.abs(mpa.currentTime - mpv.currentTime) > 0.12) { try { mpa.currentTime = mpv.currentTime; } catch (e) {} }
  if (!mpv.paused && mpa.paused) mpa.play().catch(() => {});
  if (mpv.paused && !mpa.paused) mpa.pause();
}
function mpStop() { MP.stopAt = null; mpv.pause(); mpa.pause(); }
const mpLength = () => isFinite(mpv.duration) && mpv.duration > 0 ? mpv.duration : MP.length;
function mpSeek(t) { MP.stopAt = null; if (MP.video) mpv.currentTime = clamp(t, 0, mpLength() || t); mpShow(); }
// Plays from here on, or only up to `to`.
function mpPlay(from, to) {
  if (!MP.video) return;
  if (!video.paused) video.pause();
  voStop();
  MP.playFrom = Math.max(0, from); MP.stopAt = to === undefined ? null : to; MP.own = true;
  mpv.currentTime = MP.playFrom;
  mpv.play().catch(() => { MP.own = false; });
}
function mpToggle() {
  if (!MP.video) return;
  if (!mpv.paused) { mpStop(); return; }
  if (!video.paused) video.pause();
  voStop();
  mpv.play().catch(() => {});
}
function mpShow() {
  const t = mpv.currentTime || 0, n = mpLength();
  $('#mpTime').textContent = `${fmt(t, 0)} / ${fmt(n, 0)}`;
  $('#mpSeek').max = Math.max(1, n); if (!MP.seeking) $('#mpSeek').value = t;
  $('#mpSeek').disabled = $('#mpPlay').disabled = !MP.video;
  $('#mpPlay').innerHTML = ico(mpv.paused ? 'play' : 'pause', 18);
  $('#mpSolo').checked = MP.solo && MP.voices !== 'none'; $('#mpSolo').disabled = MP.voices === 'none';
  if (MP.voices === 'making') $('#mpSoloNote').textContent = 'Getting the voices ready…';
}
mpv.addEventListener('play', () => { if (!MP.own) MP.stopAt = null; MP.own = false; mpSync(true); mpShow(); requestAnimationFrame(mpFrame); });
mpv.addEventListener('pause', () => { mpSync(true); mpShow(); });
mpv.addEventListener('seeked', () => { mpSync(true); mpShow(); ckFollow(); });
mpv.addEventListener('timeupdate', () => { mpSync(false); mpShow(); });
mpv.addEventListener('loadedmetadata', mpShow);
mpv.addEventListener('error', () => {
  if (!mpv.getAttribute('src')) return;
  const remote = !!MP.immich;
  MP.video = false; mpShow();
  mpNote(remote ? 'This video couldn\'t be streamed from Immich. Check the server and API key, or open it in Immich.' : 'This video can\'t be played here. Open it in the editor instead.');
});
function mpFrame() {
  const t = mpv.currentTime;
  if (MP.stopAt !== null && !mpv.seeking) {
    if (t >= MP.stopAt && t < MP.stopAt + 0.5) { MP.stopAt = null; mpv.pause(); }
    else if (t < MP.playFrom - 0.5 || t >= MP.stopAt) MP.stopAt = null;   // moved somewhere else
  }
  ckFollow();
  if (!mpv.paused) requestAnimationFrame(mpFrame);
}
$('#mpPlay').onclick = () => { $('#mpPlay').blur(); mpToggle(); };
mpv.addEventListener('click', mpToggle);
$('#mpSeek').addEventListener('input', e => { MP.seeking = true; mpSeek(+e.target.value); });
$('#mpSeek').addEventListener('change', e => { MP.seeking = false; e.target.blur(); });
$('#mpSolo').addEventListener('change', e => { MP.solo = e.target.checked; e.target.blur(); if (MP.solo) mpVoices(); mpApply(); mpSync(true); });
