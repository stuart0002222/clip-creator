// Clip Creator: Toasts (short messages, some with Undo), quick tooltips, the shortcut list.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- toasts ----------
// toast(html, { kind: 'info'|'ok'|'warn'|'err', action: 'Undo', onAction, ms })
// The same message again restarts the one that's showing instead of stacking a copy.
const TOASTS = [];
function toast(html, o = {}) {
  const box = $('#toasts');
  const ms = o.ms || (o.action ? 7000 : 4000);
  const same = TOASTS.find(t => t.html === html && !t.closing);
  if (same) { same.restart(ms); return same; }
  const el = document.createElement('div');
  el.className = 'toast ' + (o.kind || 'info');
  el.innerHTML = `<div class="tmsg">${html}</div>` +
    (o.action ? `<button class="taction">${esc(o.action)}</button>` : '') +
    `<button class="tclose" title="Dismiss">&#x2715;</button><div class="tbar"></div>`;
  box.appendChild(el);
  const t = { el, html, closing: false, timer: null, left: ms, started: 0 };
  const bar = el.querySelector('.tbar');
  t.close = () => {
    if (t.closing) return;
    t.closing = true; clearTimeout(t.timer);
    el.classList.add('out');
    const i = TOASTS.indexOf(t); if (i >= 0) TOASTS.splice(i, 1);
    setTimeout(() => el.remove(), 180);
  };
  const run = () => {
    t.started = performance.now(); clearTimeout(t.timer);
    t.timer = setTimeout(t.close, t.left);
    bar.style.transition = 'none'; bar.style.transform = `scaleX(${t.left / t.total})`;
    void bar.offsetWidth;
    bar.style.transition = `transform ${t.left}ms linear`; bar.style.transform = 'scaleX(0)';
  };
  t.restart = n => { t.total = t.left = n; run(); el.classList.remove('bump'); void el.offsetWidth; el.classList.add('bump'); };
  t.total = ms;
  // hovering keeps it up
  el.addEventListener('mouseenter', () => {
    clearTimeout(t.timer); t.left = Math.max(800, t.left - (performance.now() - t.started));
    bar.style.transition = 'none'; bar.style.transform = `scaleX(${t.left / t.total})`;
  });
  el.addEventListener('mouseleave', () => { if (!t.closing) run(); });
  el.querySelector('.tclose').onclick = t.close;
  const a = el.querySelector('.taction');
  if (a) a.onclick = () => { t.close(); if (o.onAction) o.onAction(); };
  TOASTS.push(t);
  while (TOASTS.length > 4) TOASTS[0].close();
  run();
  return t;
}
// Short notes (used all over the app).
function flash(msg, kind) { toast(esc(msg), { kind: kind || 'info' }); }
// A toast that stays up while work runs, with its own progress bar and optional Cancel.
function taskToast(html, onCancel) {
  const box = $('#toasts');
  const el = document.createElement('div');
  el.className = 'toast info task';
  el.innerHTML = `<div class="tmsg"><div class="ttext">${html}</div><div class="tprog"><div></div></div></div>` +
    (onCancel ? '<button class="taction">Cancel</button>' : '');
  box.appendChild(el);
  const text = el.querySelector('.ttext'), fill = el.querySelector('.tprog>div');
  let closed = false;
  const t = {
    set(msg, frac) {
      if (closed) return;
      text.innerHTML = msg;
      fill.style.width = (frac === null || frac === undefined ? 35 : Math.max(0, Math.min(100, Math.round(frac * 100)))) + '%';
    },
    close() {
      if (closed) return;
      closed = true;
      el.classList.add('out');
      setTimeout(() => el.remove(), 180);
    }
  };
  if (onCancel) el.querySelector('.taction').onclick = onCancel;
  while (box.children.length > 5) box.firstElementChild.remove();
  return t;
}

// ---------- quick tooltips ----------
// The window's own tooltips take a second to appear and can't be styled, so buttons with a
// title get this one instead. Shortcut keys in brackets are shown as key caps.
const tip = document.createElement('div');
tip.className = 'tip';
document.body.appendChild(tip);
let tipEl = null, tipTimer = null;
const KEYCAP = /^((Ctrl|Shift|Alt|Meta) \+ )*(Num [+\u2212]|[A-Z][A-Za-z]{0,9}\d?|F\d{1,2}|[^a-z\s]{1,2})$/;
function tipHTML(text) {
  const m = /^(.*?)\s*\(([^()]+)\)$/.exec(text);
  const parts = m ? m[2].split(' / ') : [];
  if (!m || !parts.every(p => KEYCAP.test(p))) return esc(text);
  return `${esc(m[1])} <span class="tkeys">${parts.map(k => `<kbd>${esc(k)}</kbd>`).join(' ')}</span>`;
}
function hideTip() { clearTimeout(tipTimer); tipEl = null; tip.classList.remove('on'); }
document.addEventListener('mouseover', e => {
  const el = e.target.closest('[title], [data-tip]');
  if (el && el.hasAttribute('title')) { el.dataset.tip = el.title; el.removeAttribute('title'); }
  if (el === tipEl) return;
  hideTip();
  if (!el || !el.dataset.tip) return;
  tipEl = el;
  tipTimer = setTimeout(() => {
    if (tipEl !== el || !document.contains(el)) return;
    tip.innerHTML = tipHTML(el.dataset.tip);
    tip.classList.add('on');
    const r = el.getBoundingClientRect(), w = tip.offsetWidth, h = tip.offsetHeight;
    let top = r.bottom + 8; if (top + h > innerHeight - 6) top = r.top - h - 8;
    tip.style.left = clamp(r.left + r.width / 2 - w / 2, 6, innerWidth - w - 6) + 'px';
    tip.style.top = top + 'px';
  }, 380);
});
document.addEventListener('mousedown', hideTip, true);
// Esc with a tooltip showing only closes the tooltip
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && tip.classList.contains('on')) { e.preventDefault(); e.stopImmediatePropagation(); }
  hideTip();
}, true);
window.addEventListener('blur', hideTip);

// ---------- the list of shortcut keys ----------
const LIB_KEYS = [
  ['Ctrl+A', 'Select all recordings'],
  ['Esc', 'Clear the selection'],
  ['Click + drag', 'Select recordings with a box (hold Ctrl to add)'],
  ['Shift+Click', 'Select a range'],
  ['Ctrl+Click', 'Select or deselect one'],
  ['← → ↑ ↓', 'Move around'],
  ['Shift+Arrows', 'Select while moving'],
  ['Space', 'Select or deselect the highlighted recording'],
  ['Enter', 'Open the highlighted recording'],
  ['Delete', 'Send to the Recycle Bin (you can undo)'],
  ['Ctrl+Z', 'Undo a delete'],
  ['Ctrl+F', 'Search'],
  ['F5', 'Refresh'],
];
const APP_KEYS = [
  ['Ctrl+1', 'Library'], ['Ctrl+2', 'Editor'], ['Ctrl+3', 'Transcripts'], ['Ctrl+4', 'Voices'], ['Ctrl+5', 'Queue'],
  ['Ctrl+,', 'Settings'], ['Ctrl+K', 'Search everything'], ['F1 / ?', 'This list'],
  ['Esc', 'Go back one step: close a menu or window, clear the selection, then back to the library'],
];
function keyCaps(s) { return s.split(' / ').map(k => `<kbd>${esc(k)}</kbd>`).join(' '); }
function openHelp() {
  const row = (k, label) => `<div class="hrow"><span>${esc(label)}</span><span class="hk">${k}</span></div>`;
  const ed = shownActions().map(([id, label]) => row((KEYS[id] || []).length ? keyCaps(keysFor(id)) : '<span class="muted small">none</span>', label)).join('');
  $('#helpBody').innerHTML =
    `<div class="hcol"><h4>Anywhere</h4>${APP_KEYS.filter(([k]) => trOn() || k !== 'Ctrl+3').map(([k, l]) => row(keyCaps(k), l)).join('')}` +
    `<h4>Library</h4>${LIB_KEYS.map(([k, l]) => row(keyCaps(k), l)).join('')}</div>` +
    `<div class="hcol"><h4>Editor</h4>${ed}${trOn() ? `<h4>Transcripts</h4>${CK_KEYS.map(([k, l]) => row(`<kbd>${esc(k)}</kbd>`, l)).join('')}` : ''}</div>`;
  openModal('#helpModal');
}
$('#helpBtn').onclick = openHelp;
$('#helpClose').onclick = () => closeModal('#helpModal');
$('#helpEdit').onclick = () => { closeModal('#helpModal'); openSettings('keys'); };

// ---------- dialogs open and close with a short animation ----------
function openModal(sel) { const m = $(sel); m.classList.remove('hidden', 'closing'); }
function closeModal(sel) {
  const m = $(sel); if (m.classList.contains('hidden')) return;
  m.classList.add('closing');
  setTimeout(() => { if (m.classList.contains('closing')) m.classList.add('hidden'); m.classList.remove('closing'); }, 140);
}
// click outside a dialog or press Esc to close the help list
$('#helpModal').addEventListener('mousedown', e => { if (e.target === $('#helpModal')) closeModal('#helpModal'); });

// ---------- keys that work everywhere ----------
document.addEventListener('keydown', e => {
  if (capturingAction) return;
  const k = e.key, ctrl = e.ctrlKey || e.metaKey;
  const inField = e.target.matches('input, textarea, select');
  const modal = document.querySelector('.modal:not(.hidden)');
  if (modal) {
    if (k === 'Escape' && modal.id === 'helpModal') { e.preventDefault(); closeModal('#helpModal'); }
    // Esc in Settings is the same as Cancel: nothing changed is kept
    if (k === 'Escape' && modal.id === 'settingsModal') { e.preventDefault(); $('#setCancel').click(); }
    return;
  }
  if (k === 'F1' || (k === '?' && !inField)) { e.preventDefault(); openHelp(); return; }
  if (ctrl && !e.shiftKey && !e.altKey) {
    if (k === '1') { e.preventDefault(); $('#tabLib').click(); return; }
    if (k === '2') { e.preventDefault(); if (S.file) showScreen('editor'); return; }
    if (k === '3') { e.preventDefault(); if (trOn()) $('#tabTr').click(); return; }
    if (k === '4') { e.preventDefault(); if (trOn()) $('#tabVo').click(); return; }
    if (k === '5') { e.preventDefault(); showScreen('queue'); return; }
    if (k === 'f' && UI.screen === 'transcripts') { e.preventDefault(); $('#svQ').focus(); $('#svQ').select(); return; }
    if (k === ',') { e.preventDefault(); openSettings(); return; }
  }
});
