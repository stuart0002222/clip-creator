// Clip Creator: What was said in the recording that's open in the editor, beside the video.
// (The files in this folder are loaded in order and share one scope; see index.html.)
// Only to read and to find your way: correcting is done under Transcripts (checker.js).

'use strict';

// path: the video the lines belong to. out: where its transcript is ('' = it has none).
// at: the line that's playing. hold: until when the list stays where you scrolled it to.
const EW = { path: '', out: '', lines: [], state: '', error: '', at: -1, hold: 0, seq: 0, busy: '' };
const ewOn = () => trOn() && trSet().editor !== false;
const ewList = $('#ewList');

function ewShow() {
  const on = ewOn();
  $('#edWords').classList.toggle('hidden', !on);
  $('#ewBtn').classList.toggle('on', on); $('#ewBtn').setAttribute('aria-pressed', on);
  $('#ewBtn').title = 'Transcript beside the video' + (keysFor('toggleTranscript') ? ' (' + keysFor('toggleTranscript') + ')' : '');
  dirtyCanvas = dirtySegs = true;
}
async function ewToggle() {
  if (!trOn()) return;
  const on = !ewOn();
  try { cfg.transcripts = await api('/api/tr/settings', { editor: on }); } catch (e) { flash(e.message, 'err'); return; }
  if (on && CS.open && CS.mode === 'side') flash('The transcript shows when Check this clip is closed.');
  ewShow(); ewLoad();
}
$('#ewBtn').onclick = () => { $('#ewBtn').blur(); ewToggle(); };
$('#ewClose').onclick = () => { $('#ewClose').blur(); ewToggle(); };

// ---------- loading ----------
// Reads it again each time, because it could have been corrected since.
async function ewLoad() {
  const path = S.file ? S.file.path : '', seq = ++EW.seq;
  if (EW.path !== path) { Object.assign(EW, { path, out: '', lines: [], state: 'reading', error: '', at: -1, hold: 0 }); ewRender(); }
  if (!path || !ewOn()) return;
  let out = '', lines = [], error = '';
  try {
    out = (await api('/api/said/find', { clip: path })).out || '';
    if (out) lines = toArr((await api('/api/said/open', { out, lines: true })).lines);
  } catch (e) { error = e.message; }
  if (seq !== EW.seq) return;
  const same = EW.state === 'ready' && !error && EW.out === out && JSON.stringify(EW.lines) === JSON.stringify(lines);
  Object.assign(EW, { out, lines, error, state: 'ready' });
  if (!same) ewRender();
}
const ewJob = () => EW.path ? TR.jobs.find(j => trActive(j) && svSame(j.clip || '', EW.path)) : null;
// called when the transcript queue changes: a finished transcript shows up by itself
function ewJobs() {
  const mine = EW.path ? TR.jobs.filter(j => svSame(j.clip || '', EW.path)) : [];
  const busy = JSON.stringify(mine.map(j => [j.id, j.state, j.file, j.second, j.voices]));
  if (busy !== EW.busy) { EW.busy = busy; if (UI.screen === 'editor') ewLoad(); }
  if (!EW.lines.length) ewRender();
}

// ---------- drawing ----------
function ewEmptyHTML() {
  if (!EW.path || EW.state === 'reading') return '';
  if (EW.error) return esc(EW.error);
  const j = ewJob();
  if (j) return esc(trWaits(j)) + '.<br>The words show up here when it\'s done.';
  if (EW.out) return 'Nobody says anything here, as far as Whisper could hear.';
  return 'This recording has no transcript yet.<br><button id="ewMake">Transcribe it…</button>';
}
function ewRender() {
  const h = EW.lines.length ? EW.lines.map((l, i) => {
    const mic = l.role === 'mic', who = mic ? 'You' : l.speaker || 'Unsure';
    return `<button class="ewline" data-i="${i}"><span class="ewhead"><span class="ewtime">${fmt(l.start, 0)}</span><b${mic || !l.speaker ? '' : ` style="color:${ckColor(who)}"`}>${esc(who)}</b></span><span class="ewsaid">${esc(l.text)}</span></button>`;
  }).join('') : `<div class="ckempty">${ewEmptyHTML()}</div>`;
  $('#ewOpen').classList.toggle('hidden', !EW.out);
  if (ewList.dataset.html === h) return;
  ewList.dataset.html = h; ewList.innerHTML = h;
  EW.at = -1; ewFollow();
}

// ---------- following the video ----------
// The latest line that has started is kept in view, and marked while it's being said.
function ewFollow() {
  if (!EW.lines.length || UI.screen !== 'editor' || !ewOn()) return;
  const t = video.currentTime + 0.1;
  let a = 0, b = EW.lines.length;
  while (a < b) { const m = (a + b) >> 1; if (EW.lines[m].start <= t) a = m + 1; else b = m; }
  const i = a - 1, el = ewList.children[i];
  if (i !== EW.at) {
    const was = ewList.children[EW.at]; if (was) was.classList.remove('now');
    EW.at = i;
    if (performance.now() > EW.hold) ewList.scrollTop = el ? el.offsetTop - ewList.clientHeight / 3 : 0;
  }
  if (el) el.classList.toggle('now', t <= EW.lines[i].end + 0.35);
}
video.addEventListener('timeupdate', ewFollow);
video.addEventListener('seeked', ewFollow);
// scrolling by hand: the list doesn't jump back while you're reading
for (const n of ['wheel', 'pointerdown']) ewList.addEventListener(n, () => { EW.hold = performance.now() + 6000; }, { passive: true });

ewList.addEventListener('click', e => {
  if (e.target.id === 'ewMake') { openTranscribe([EW.path]); return; }
  const b = e.target.closest('.ewline'); if (!b) return;
  b.blur();   // Space and Enter are for the editor
  S.playSections = false; stopReverse();
  seek(EW.lines[+b.dataset.i].start);
});
$('#ewOpen').onclick = () => { $('#ewOpen').blur(); if (EW.out) openChecker(EW.path, EW.out); };
