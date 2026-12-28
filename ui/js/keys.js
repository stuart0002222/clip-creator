// Clip Creator: Buttons, configurable shortcut keys, undo/redo, markers, J/K/L and running an action.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- buttons & keys ----------
$('#play').onclick = togglePlay;
document.querySelectorAll('[data-step]').forEach(b => b.onclick = () => seek(video.currentTime + (+b.dataset.step)));
$('#kfPrev').onclick = () => seek(kfFloor(video.currentTime - 0.01));
$('#kfNext').onclick = () => { const c = kfCeil(video.currentTime + 0.01); if (c !== null) seek(c); };
$('#addSeg').onclick = () => mutate(addSection);
$('#setIn').onclick = () => mutate(setStart);
$('#setOut').onclick = () => mutate(setEnd);
$('#playSecs').onclick = playSections;
$('#markBtn').onclick = () => mutate(addMarker);
$('#undoBtn').onclick = undo;
$('#redoBtn').onclick = redo;
// A toast with Undo, for things that used to ask first. Undo only goes back if nothing
// else was changed since (otherwise Ctrl+Z still steps back through everything).
function undoToast(html) {
  const mark = S.undo.length + 1, file = S.file && S.file.path;
  toast(html, { action: 'Undo', onAction: () => {
    if (S.file && S.file.path === file && S.undo.length === mark) undo();
    else flash('Other changes were made since. Use Undo (Ctrl+Z) to step back.');
  } });
}
$('#clearSegs').onclick = () => {
  if (!S.segs.length) return;
  const n = S.segs.length;
  undoToast(`Removed ${n} section${n === 1 ? '' : 's'}`);
  mutate(() => { S.segs = []; clearSecSel(); renderList(); });
};
$('#seglist').addEventListener('click', e => {
  const b = e.target.closest('button[data-act="del"]');
  if (b) { const i = +b.dataset.i; mutate(() => { if (isSel(i) && S.msel.size > 1) deleteSel(); else { S.msel.clear(); deleteSel(i); } }); return; }
  const r = e.target.closest('.srow'); if (!r) return;
  const i = +r.dataset.i;
  if (!clickSel(i, e)) select(i, true);
});

// ---------- shortcut keys (configurable in Settings) ----------
const ACTIONS = [
  ['playPause', 'Play / pause', ['Space']],
  ['jklBack', 'Play backwards, press again to go faster (J)', ['J']],
  ['jklPause', 'Pause (K)', ['K']],
  ['jklFwd', 'Play, press again to go faster (L)', ['L']],
  ['back1', 'Back 1 second', ['ArrowLeft']],
  ['fwd1', 'Forward 1 second', ['ArrowRight']],
  ['back5', 'Back 5 seconds', ['Shift+ArrowLeft']],
  ['fwd5', 'Forward 5 seconds', ['Shift+ArrowRight']],
  ['prevKey', 'Previous keyframe', [',']],
  ['nextKey', 'Next keyframe', ['.']],
  ['addMarker', 'Add marker', ['M']],
  ['prevMarker', 'Previous marker', ['[']],
  ['nextMarker', 'Next marker', [']']],
  ['markerToSection', 'Turn nearest marker into a section', ['Shift+M']],
  ['nextSuggestion', 'Next suggested moment', ['S']],
  ['keepSuggestion', 'Keep the suggested moment as a marker', ['Enter']],
  ['dismissSuggestion', 'Dismiss the suggested moment', ['X']],
  ['addSection', 'Add section', ['A']],
  ['setStart', 'Set section start', ['I']],
  ['setEnd', 'Set section end', ['O']],
  ['deleteSection', 'Delete selected section', ['Delete', 'Backspace']],
  ['deselect', 'Deselect section, or back to the library if none is selected', ['Escape']],
  ['selectAll', 'Select all sections', ['Ctrl+A']],
  ['playSections', 'Play sections only', ['P']],
  ['undo', 'Undo', ['Ctrl+Z']],
  ['redo', 'Redo', ['Ctrl+Y', 'Ctrl+Shift+Z']],
  ['zoomIn', 'Zoom in', ['=', 'Shift+=', 'NumpadAdd']],
  ['zoomOut', 'Zoom out', ['-', 'NumpadSubtract']],
  ['zoomFit', 'Zoom to fit', ['0']],
  ['toggleMute', 'Mute / unmute', ['V']],
  ['fullscreen', 'Full screen on / off', ['F']],
  ['volUp', 'Volume up', ['ArrowUp']],
  ['volDown', 'Volume down', ['ArrowDown']],
  ['nextTrack', 'Next audio track (Mix, Mic, Game...)', ['T']],
  ['nextRecording', 'Skip to the next recording', ['N']],
  ['prevRecording', 'Go back to the previous recording', ['Shift+N']],
  ['toggleTranscript', 'Transcript beside the video on / off', ['W']],
];
// without the ones for something that's switched off
const shownActions = () => ACTIONS.filter(a => trOn() || a[0] !== 'toggleTranscript');
const ACTION_LABEL = Object.fromEntries(ACTIONS.map(a => [a[0], a[1]]));
const REPEATABLE = new Set(['back1', 'fwd1', 'back5', 'fwd5', 'prevKey', 'nextKey', 'zoomIn', 'zoomOut', 'undo', 'redo', 'prevMarker', 'nextMarker', 'volUp', 'volDown']);
const CODE_KEYS = { Comma: ',', Period: '.', Slash: '/', Semicolon: ';', Quote: "'", BracketLeft: '[', BracketRight: ']',
                    Backslash: '\\', Minus: '-', Equal: '=', Backquote: '`', IntlBackslash: '\\' };
// Physical key, so Shift doesn't change what the key is called (Shift+, stays "Shift+,").
function baseKey(e) {
  const c = e.code || ''; let m;
  if (/^(Shift|Control|Alt|Meta|OS)(Left|Right)?$/.test(c) || ['Shift', 'Control', 'Alt', 'Meta'].includes(e.key)) return null;
  if ((m = /^Key([A-Z])$/.exec(c))) return m[1];
  if ((m = /^Digit(\d)$/.exec(c))) return m[1];
  if (CODE_KEYS[c]) return CODE_KEYS[c];
  if (c) return c;
  return e.key && e.key.length === 1 ? e.key.toUpperCase() : (e.key || null);
}
function comboFromEvent(e) {
  const b = baseKey(e); if (!b) return null;
  return (e.ctrlKey ? 'Ctrl+' : '') + (e.altKey ? 'Alt+' : '') + (e.shiftKey ? 'Shift+' : '') + (e.metaKey ? 'Meta+' : '') + b;
}
const PRETTY = { ArrowLeft: '←', ArrowRight: '→', ArrowUp: '↑', ArrowDown: '↓', NumpadAdd: 'Num +', NumpadSubtract: 'Num −', Escape: 'Esc', Backspace: 'Backspace' };
function pretty(combo) {
  const parts = combo.split('+'); const out = [];
  for (let i = 0; i < parts.length; i++) {
    let p = parts[i];
    if (p === '' && i < parts.length - 1) { continue; }      // a literal "+" never occurs (we store Shift+=)
    out.push(PRETTY[p] || p);
  }
  return out.join(' + ');
}
function defaultKeys() { return Object.fromEntries(ACTIONS.map(a => [a[0], a[2].slice()])); }
let KEYS = defaultKeys();
let BIND = new Map();
function loadKeys(saved) {
  KEYS = defaultKeys();
  if (saved && typeof saved === 'object') {
    for (const [id] of ACTIONS) if (saved[id] !== undefined) KEYS[id] = toArr(saved[id]).map(String);
  }
  rebuildBindings();
}
function rebuildBindings() {
  BIND = new Map();
  for (const [id] of ACTIONS) for (const c of (KEYS[id] || [])) if (!BIND.has(c)) BIND.set(c, id);
  updateKeyTitles();
}
function keysFor(id) { return (KEYS[id] || []).map(pretty).join(' / '); }
function updateKeyTitles() {
  const t = (id, label) => { const k = keysFor(id); return label + (k ? ' (' + k + ')' : ''); };
  const set = (sel, id, label) => { const el = $(sel); if (el) el.title = t(id, label); };
  set('#play', 'playPause', 'Play / pause'); set('#addSeg', 'addSection', 'Add section at playhead');
  set('#setIn', 'setStart', 'Set start of selected section'); set('#setOut', 'setEnd', 'Set end of selected section at the next keyframe');
  set('#playSecs', 'playSections', 'Play only the sections'); set('#markBtn', 'addMarker', 'Add marker at playhead');
  set('#undoBtn', 'undo', 'Undo'); set('#redoBtn', 'redo', 'Redo');
  set('#kfPrev', 'prevKey', 'Previous keyframe'); set('#kfNext', 'nextKey', 'Next keyframe');
  const hint = [['addMarker', 'marker'], ['addSection', 'section'], ['jklBack', ''], ['jklPause', ''], ['jklFwd', 'speed'], ['undo', 'undo']]
    .map(([id, word]) => { const k = (KEYS[id] || [])[0]; return k ? pretty(k) + (word ? ' ' + word : '') : ''; }).filter(Boolean).join(' · ');
  const kh = $('#keyHints'); if (kh) kh.textContent = hint;
}

// ---------- undo / redo ----------
function snapshot() { return JSON.stringify({ s: S.segs, m: S.markers, h: S.handled, k: S.kept }); }
function updateUndoButtons() { $('#undoBtn').disabled = !S.undo.length; $('#redoBtn').disabled = !S.redo.length; }
function mutate(fn) {
  const before = snapshot();
  fn();
  if (snapshot() !== before) { S.undo.push(before); if (S.undo.length > 200) S.undo.shift(); S.redo = []; }
  updateUndoButtons();
}
function restore(snap) {
  const o = JSON.parse(snap);
  S.segs = o.s; S.markers = o.m; S.handled = o.h; S.kept = o.k; clearSecSel();
  renderList(); renderMarkers();
}
function undo() { if (!S.undo.length) return; S.redo.push(snapshot()); restore(S.undo.pop()); updateUndoButtons(); }
function redo() { if (!S.redo.length) return; S.undo.push(snapshot()); restore(S.redo.pop()); updateUndoButtons(); }

// ---------- markers ----------
function renderMarkers() {
  const el = $('#markerlist');
  el.innerHTML = S.markers.length ? S.markers.map((m, i) =>
    `<div class="mrow" data-i="${i}"><span class="mflag">&#9873;</span><span class="tm">${fmt(m)}</span>` +
    `<button class="icon ghost" data-act="m2s" data-i="${i}" title="Make a section around this marker">&rarr; section</button>` +
    `<button class="icon ghost" data-act="mdel" data-i="${i}" title="Delete marker">&#x2715;</button></div>`).join('')
    : (S.duration ? `<div class="empty" style="padding:12px">Press <kbd>${esc(pretty((KEYS.addMarker || ['M'])[0] || 'M'))}</kbd> while watching to mark a moment.</div>` : '');
  dirtyCanvas = dirtySegs = true;
  renderSuggestions();
  saveMarksSoon();
}
function addMarker() {
  if (!S.duration) return;
  const t = +video.currentTime.toFixed(3);
  if (S.markers.some(m => Math.abs(m - t) < 0.05)) return;
  S.markers.push(t); S.markers.sort((a, b) => a - b);
  renderMarkers();
}
function jumpMarker(dir) {
  const t = video.currentTime;
  const m = dir > 0 ? S.markers.find(x => x > t + 0.05) : [...S.markers].reverse().find(x => x < t - 0.05);
  if (m !== undefined) seek(m);
}
// add a section, joining it with any it overlaps
function addRange(st, en) {
  const all = [...S.segs, { start: st, end: en }].sort((a, b) => a.start - b.start);
  const out = [];
  for (const s of all) {
    const last = out[out.length - 1];
    if (last && s.start <= last.end + 1e-6) last.end = Math.max(last.end, s.end);
    else out.push({ start: s.start, end: s.end });
  }
  S.segs = out;
}
function markerRange(t) {
  const before = +cfg.markerBefore >= 0 ? +cfg.markerBefore : 10, after = +cfg.markerAfter >= 0 ? +cfg.markerAfter : 5;
  // a kept suggestion already sits before the loud part: from there until `after` past its end
  const kept = S.kept.find(k => Math.abs(k[0] - t) < 0.002);
  const st = kfFloor(kept ? t : Math.max(0, t - before));
  let en = endCeil(Math.min(S.duration, (kept ? kept[1] : t) + after), S.duration);
  if (en <= st + 1e-6) en = endCeil(st + 1e-3, S.duration);
  return [st, en];
}
function markerToSection(i) {
  const m = S.markers[i]; if (m === undefined) return;
  const [st, en] = markerRange(m); addRange(st, en);
  S.sel = S.segs.findIndex(s => s.start <= m + 1e-6 && s.end >= m - 1e-6); S.msel.clear();
  S.flashSeg = S.sel;
  renderList();
}
function nearestMarkerIndex() {
  if (!S.markers.length) return -1;
  const t = video.currentTime; let best = 0;
  S.markers.forEach((m, i) => { if (Math.abs(m - t) < Math.abs(S.markers[best] - t)) best = i; });
  return best;
}
$('#markerlist').addEventListener('click', e => {
  const b = e.target.closest('button[data-act]');
  if (b) {
    const i = +b.dataset.i;
    if (b.dataset.act === 'mdel') mutate(() => { S.markers.splice(i, 1); renderMarkers(); });
    else if (b.dataset.act === 'm2s') mutate(() => markerToSection(i));
    return;
  }
  const r = e.target.closest('.mrow'); if (r) seek(S.markers[+r.dataset.i]);
});
$('#markersToSecs').onclick = () => {
  if (!S.markers.length) return;
  mutate(() => { for (const m of S.markers) { const [st, en] = markerRange(m); addRange(st, en); } clearSecSel(); renderList(); });
};
$('#clearMarkers').onclick = () => {
  if (!S.markers.length) return;
  const n = S.markers.length;
  undoToast(`Removed ${n} marker${n === 1 ? '' : 's'}`);
  mutate(() => { S.markers = []; renderMarkers(); });
};

// ---------- J / K / L ----------
let revTimer = null, revSpeed = 0;
function setRate(r) { video.playbackRate = r; updateSpeed(); }
function updateSpeed() {
  const el = $('#speed');
  if (revTimer) el.textContent = '◀ ' + revSpeed + '×';
  else el.textContent = (!video.paused && video.playbackRate !== 1) ? video.playbackRate + '×' : '';
}
function stopReverse() { if (revTimer) { clearInterval(revTimer); revTimer = null; revSpeed = 0; updateSpeed(); } }
function jklForward() {
  if (!S.duration) return;
  S.playSections = false;
  if (revTimer) { stopReverse(); setRate(1); video.play(); return; }
  if (video.paused) { setRate(1); video.play(); }
  else setRate(Math.min(8, (video.playbackRate || 1) * 2));
}
function jklPause() { stopReverse(); video.pause(); setRate(1); }
// Browsers can't play video backwards, so reverse steps back a little at a time.
function jklBack() {
  if (!S.duration) return;
  S.playSections = false;
  if (!video.paused) { video.pause(); setRate(1); }
  revSpeed = revTimer ? Math.min(8, revSpeed * 2) : 1;
  if (!revTimer) revTimer = setInterval(() => {
    const t = video.currentTime - 0.2 * revSpeed;
    if (t <= 0) { video.currentTime = 0; stopReverse(); return; }
    video.currentTime = t;
  }, 200);
  updateSpeed();
}
video.addEventListener('ratechange', updateSpeed);
video.addEventListener('play', () => { stopReverse(); updateSpeed(); });

// ---------- run an action ----------
function runAction(id) {
  switch (id) {
    case 'playPause': togglePlay(); break;
    case 'jklBack': jklBack(); break;
    case 'jklPause': jklPause(); break;
    case 'jklFwd': jklForward(); break;
    case 'back1': seek(video.currentTime - 1); break;
    case 'fwd1': seek(video.currentTime + 1); break;
    case 'back5': seek(video.currentTime - 5); break;
    case 'fwd5': seek(video.currentTime + 5); break;
    case 'prevKey': seek(kfFloor(video.currentTime - 0.01)); break;
    case 'nextKey': { const c = kfCeil(video.currentTime + 0.01); if (c !== null) seek(c); break; }
    case 'addMarker': mutate(addMarker); break;
    case 'prevMarker': jumpMarker(-1); break;
    case 'nextMarker': jumpMarker(1); break;
    case 'markerToSection': { const i = nearestMarkerIndex(); if (i >= 0) mutate(() => markerToSection(i)); break; }
    case 'nextSuggestion': nextSuggestion(); break;
    case 'keepSuggestion': answerSelected(true); break;
    case 'dismissSuggestion': answerSelected(false); break;
    case 'addSection': mutate(addSection); break;
    case 'setStart': mutate(setStart); break;
    case 'setEnd': mutate(setEnd); break;
    case 'deleteSection': mutate(() => deleteSel()); break;
    case 'deselect':
      if (S.sel >= 0 || S.msel.size) { clearSecSel(); renderList(); }
      else leaveEditor();
      break;
    case 'selectAll': selectAllSections(); break;
    case 'playSections': playSections(); break;
    case 'undo': undo(); break;
    case 'redo': redo(); break;
    case 'zoomIn': zoom(1 / 1.5); break;
    case 'zoomOut': zoom(1.5); break;
    case 'zoomFit': setView(0, S.duration); break;
    case 'toggleTranscript': ewToggle(); break;
    case 'toggleMute': setMuted(!AU.muted); break;
    case 'fullscreen': setFullscreen(!isFs()); break;
    case 'volUp': setVolume(AU.vol + 0.05); break;
    case 'nextTrack': cycleTrack(); break;
    case 'nextRecording': goNext('skip'); break;
    case 'prevRecording': goPrev(); break;
    case 'volDown': setVolume(AU.vol - 0.05); break;
  }
}
let capturingAction = null;   // set while Settings is waiting for a new key
// after clicking an editor button, give focus back so Space doesn't press that button again
document.addEventListener('click', e => { const b = e.target.closest('#editor button, #secPanel button'); if (b) b.blur(); });
document.addEventListener('keydown', e => {
  if (capturingAction) return;
  if (document.querySelector('.modal:not(.hidden)')) return;
  if (UI.screen !== 'editor' || !S.duration) return;
  if (e.target.matches('input, textarea, select')) return;
  const combo = comboFromEvent(e); if (!combo) return;
  const id = BIND.get(combo); if (!id) return;
  e.preventDefault();
  if (e.repeat && !REPEATABLE.has(id)) return;
  runAction(id);
});
