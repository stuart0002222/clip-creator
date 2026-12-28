// Clip Creator: "Check this clip": the step after an export, while the clip uploads.
// (The files in this folder are loaded in order and share one scope; see index.html.)
// A window or a panel at the side, whichever is chosen, with the lines and the small player in it.

'use strict';

// mine: the clips exported since the app opened. line: the ones to show, each after the other.
// keys: the panel at the side was clicked last, so the keys go to it and not to the editor.
const CS = { open: false, mode: 'window', keys: false, out: '', id: '', name: '', mine: new Set(), line: [] };
const CS_MODES = [['off', 'Off'], ['window', 'Window'], ['side', 'Side panel']];
const csMode = () => trSet().check || 'window';

// ---------- the choice: here, beside the export button and in Settings ----------
function csShowMode() {
  const on = !!trSet().auto, mode = csMode();
  document.querySelectorAll('.csmode').forEach(x => { x.innerHTML = CS_MODES.map(([id, l]) => `<button data-csmode="${id}" class="${id === mode ? 'on' : ''}" aria-pressed="${id === mode}"${on ? '' : ' disabled'}>${l}</button>`).join(''); });
  const note = !on ? 'Needs automatic transcripts' : mode === 'off' ? 'Clips wait in Transcripts instead' : 'Opens while the clip uploads';
  // there's not much room beside the export button
  document.querySelectorAll('.csnote').forEach(x => { x.textContent = on && x.closest('#autoTrField') ? '' : note; });
}
document.addEventListener('click', async e => {
  const b = e.target.closest('[data-csmode]'); if (!b) return;
  e.preventDefault();
  try { cfg.transcripts = await api('/api/tr/settings', { check: b.dataset.csmode }); } catch (err) { flash(err.message, 'err'); return; }
  csShowMode();
  if (CS.open && csMode() !== 'off' && csMode() !== CS.mode) csPlace();   // off: from the next clip on
});

// ---------- opening ----------
// Called when the queue has changed: is one of the clips saved now?
function csQueue() {
  if (!trOn()) { CS.mine.clear(); CS.line = []; return; }
  for (const id of CS.mine) {
    const j = QS.jobs.find(x => x.id === id);
    if (!j) CS.mine.delete(id);
    else if (j.state === 'done' && j.transcript) {
      CS.mine.delete(id);
      if (csMode() !== 'off') CS.line.push({ id, out: j.transcript, name: j.outName || j.title });
    }
  }
  if (CS.open) csShow(); else csNext();
}
// Not while something else is going on: a dialog, typing, or a button that's held down.
const csBusy = () => !!document.querySelector('.modal:not(.hidden)') || !$('#cmenu').classList.contains('hidden') || ckHeld || capturingAction || isFs() ||
  !!document.activeElement && document.activeElement.matches('input:not([type=checkbox]):not([type=range]), textarea, select');
let csTimer = 0;
async function csNext() {
  clearTimeout(csTimer);
  if (CS.open || !CS.line.length) return;
  if (csBusy()) { csTimer = setTimeout(csNext, 700); return; }
  if (UI.screen === 'transcripts') { CS.line = []; return; }   // it's in the list there
  const next = CS.line[0];
  await pollTranscripts();
  if (CS.open || CS.line[0] !== next) return;
  // nothing to see yet, and not for a while: then it waits in Transcripts
  const j = TR.jobs.find(x => x.out === next.out), v = TR.view;
  const waits = j && trActive(j) && !j.file && !j.second && !j.voices && (!v.ready || (v.game && !j.now));
  CS.line.shift();
  if (waits) { toast(`<b>${esc(next.name)}</b> waits under Transcripts until it can be transcribed.`); csNext(); return; }
  if (csBusy()) { CS.line.unshift(next); csTimer = setTimeout(csNext, 700); return; }
  csOpen(next);
}
function csOpen(next) {
  Object.assign(CS, { open: true, out: next.out, id: next.id, name: next.name, keys: false });
  if (!video.paused) video.pause();
  CK.find = '';
  csPlace(); csShow();
  CK.out = '';   // it was made just now, so whatever was read before is old
  ckOpen(CS.out);
}
function csPlace() {
  const el = $('#checkStep');
  CS.mode = csMode() === 'side' ? 'side' : 'window'; CS.keys = CS.mode === 'side' && CS.keys;
  el.className = CS.mode === 'side' ? 'csside' : 'modal';
  document.body.classList.toggle('withside', CS.mode === 'side');
  ckHost('#csLines', '#csPlayer');
  csShowMode(); dirtyCanvas = dirtySegs = true;
  if (CS.mode === 'window' && document.activeElement) document.activeElement.blur();
}
function csClose() {
  if (!CS.open) return;
  if (CK.edit >= 0) ckEditDone(true);
  mpStop(); voStop();
  CS.open = CS.keys = false; CS.line = UI.screen === 'transcripts' ? [] : CS.line;
  $('#checkStep').className = 'hidden'; document.body.classList.remove('withside');
  ckHost('#svLines', '#svPlayer');
  dirtyCanvas = dirtySegs = true;
}
function csShow() {
  if (!CS.open) return;
  $('#csName').textContent = CS.name;
  const j = QS.jobs.find(x => x.id === CS.id), line = j && (j.upload || j.uploadState !== 'none') ? qUploadLine(j) : null;
  svFill('#csUpload', line ? `<div>${line[0]}</div>${line[1] === null ? '' : `<div class="bar"><div style="width:${Math.round(line[1] * 100)}%"></div></div>`}` : '');
  $('#csMore').textContent = CS.line.length ? `${CS.line.length} more after this` : '';
}
function csCounted(n) {
  if (!CS.open) return;
  $('#csLeft').textContent = n ? `${ckWordsText(n)} to look at` : '';
  $('#csDone').disabled = !CK.tracks.length;
}

// ---------- closing ----------
function csLater() { csClose(); if (CS.line.length) csNext(); else flash('It\'s waiting for you under Transcripts.'); }
async function csDone() {
  if ($('#csDone').disabled) return;
  const out = CS.out;
  if (CK.edit >= 0) ckEditDone(true);
  await CK.saving;
  if (!CS.open || CS.out !== out || !(await svMark([out], true))) return;
  csClose();
  toast('Transcript checked.', { kind: 'ok', action: 'Undo', onAction: () => svMark([out], false) });
  csNext();
}
$('#csLater').onclick = csLater;
$('#csDone').onclick = csDone;
document.addEventListener('mousedown', e => {
  if (!CS.open || CS.mode !== 'side' || e.target.closest('.modal, .toasts, .cmenu')) return;
  CS.keys = !!e.target.closest('#checkStep');
  $('#checkStep').classList.toggle('keys', CS.keys);
}, true);
