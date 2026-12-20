// Clip Creator: Library selection: drag a box, keyboard, the selection bar, files dropped in.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

const lib = $('#lib');

// Show L.sel on the items that are on screen, without redrawing them.
function applySel() {
  for (const el of lib.querySelectorAll('.item')) {
    const on = L.sel.has(el.dataset.path);
    if (el.classList.contains('sel') !== on) {
      el.classList.toggle('sel', on);
      const cb = el.querySelector('.selbox input'); if (cb) cb.checked = on;
    }
  }
  updateLibInfo();
}

// ---------- the highlighted recording (keyboard) ----------
function setCursor(path, scroll) {
  L.cursor = path;
  for (const el of lib.querySelectorAll('.item.cur')) if (el.dataset.path !== path) el.classList.remove('cur');
  const el = path && findItem(path);
  if (el) { el.classList.add('cur'); if (scroll) el.scrollIntoView({ block: 'nearest', behavior: 'smooth' }); }
}
function gridColumns() {
  if (L.view === 'list') return 1;
  const n = getComputedStyle(lib).gridTemplateColumns.split(' ').filter(Boolean).length;
  return Math.max(1, n);
}
// Up / Down in the grid: the item in the row above or below that lines up best.
// (Recordings grouped by day start a new row for each day, so counting columns isn't enough.)
function rowStep(dir) {
  if (L.view === 'list') return dir;
  const files = visibleFiles(), i = files.findIndex(f => f.path === L.cursor);
  const cur = i >= 0 && findItem(L.cursor); if (!cur) return dir;
  const c = cur.getBoundingClientRect(), cx = c.left + c.width / 2;
  let rowTop = null, best = null, bestD = Infinity;
  for (let k = i + dir; k >= 0 && k < files.length; k += dir) {
    const el = findItem(files[k].path); if (!el) continue;
    const r = el.getBoundingClientRect();
    if (Math.abs(r.top - c.top) < 4) continue;
    if (rowTop === null) rowTop = r.top; else if (Math.abs(r.top - rowTop) >= 4) break;
    const d = Math.abs(r.left + r.width / 2 - cx);
    if (d < bestD) { bestD = d; best = k; }
  }
  return best === null ? 0 : best - i;
}
// step: how far to move (0 = just make sure something is highlighted)
function moveCursor(step, extend) {
  const files = visibleFiles(); if (!files.length) return;
  let i = files.findIndex(f => f.path === L.cursor);
  if (i < 0) i = step < 0 ? files.length - 1 : 0;
  else i = clamp(i + step, 0, files.length - 1);
  const path = files[i].path;
  if (extend) {
    if (!L.lastClicked || !files.some(f => f.path === L.lastClicked)) L.lastClicked = L.cursor || path;
    const a = files.findIndex(f => f.path === L.lastClicked);
    const [lo, hi] = a < i ? [a, i] : [i, a];
    L.sel.clear();
    for (let k = lo; k <= hi; k++) L.sel.add(files[k].path);
    applySel();
  } else if (!extend) L.lastClicked = path;
  setCursor(path, true);
}

// ---------- drag a box to select ----------
// Press anywhere in the library and drag. A short click still opens or selects as before.
// Plain drag replaces the selection; with Ctrl or Shift held it adds to it.
let MQ = null, suppressClick = false;
const mqBox = document.createElement('div');
mqBox.className = 'marquee';
// The library redraws itself with innerHTML, which throws this box away, so put it back each time a drag starts.
lib.addEventListener('pointerdown', e => {
  if (e.button !== 0 || e.target.closest('.selbox')) return;
  const r = lib.getBoundingClientRect();
  if (e.clientX > r.left + lib.clientWidth) return;   // the scroll bar
  MQ = { x0: e.clientX - r.left, y0: e.clientY - r.top + lib.scrollTop, x: 0, y: 0, started: false, id: e.pointerId,
         add: e.ctrlKey || e.metaKey || e.shiftKey, base: null, rects: null, raf: 0 };
});
function mqUpdate() {
  if (!MQ || !MQ.started) return;
  const r = lib.getBoundingClientRect();
  const x = clamp(MQ.x, 0, lib.clientWidth), y = clamp(MQ.y + lib.scrollTop, 0, lib.scrollHeight);
  const L0 = Math.min(MQ.x0, x), T0 = Math.min(MQ.y0, y), W = Math.abs(x - MQ.x0), H = Math.abs(y - MQ.y0);
  mqBox.style.transform = `translate(${L0}px, ${T0}px)`;
  mqBox.style.width = W + 'px'; mqBox.style.height = H + 'px';
  L.sel = new Set(MQ.base);
  for (const it of MQ.rects) if (it.l < L0 + W && it.l + it.w > L0 && it.t < T0 + H && it.t + it.h > T0) L.sel.add(it.path);
  applySel();
  // scroll while the pointer is near the top or bottom edge
  const edge = 40;
  const dy = MQ.y < edge ? -(edge - MQ.y) : MQ.y > r.height - edge ? MQ.y - (r.height - edge) : 0;
  if (dy) { lib.scrollTop += dy * 0.5; MQ.raf = requestAnimationFrame(mqUpdate); }
}
window.addEventListener('pointermove', e => {
  if (!MQ || e.pointerId !== MQ.id) return;
  const r = lib.getBoundingClientRect();
  MQ.x = e.clientX - r.left; MQ.y = e.clientY - r.top;
  if (!MQ.started) {
    if (Math.hypot(MQ.x - MQ.x0, MQ.y + lib.scrollTop - MQ.y0) < 6) return;
    MQ.started = true;
    MQ.base = MQ.add ? new Set(L.sel) : new Set();
    // where every item is, measured once
    const sc = lib.scrollTop;
    MQ.rects = [...lib.querySelectorAll('.item')].map(el => {
      const b = el.getBoundingClientRect();
      return { path: el.dataset.path, l: b.left - r.left, t: b.top - r.top + sc, w: b.width, h: b.height };
    });
    if (mqBox.parentNode !== lib) lib.appendChild(mqBox);
    mqBox.style.width = mqBox.style.height = '0px';
    lib.classList.add('selecting'); mqBox.classList.add('on');
    hideTip();
  }
  cancelAnimationFrame(MQ.raf);
  mqUpdate();
});
function endMarquee() {
  if (!MQ) return;
  cancelAnimationFrame(MQ.raf);
  if (MQ.started) {
    suppressClick = true; setTimeout(() => { suppressClick = false; }, 0);
    lib.classList.remove('selecting'); mqBox.classList.remove('on'); mqBox.remove();
  }
  MQ = null;
}
window.addEventListener('pointerup', endMarquee);
window.addEventListener('pointercancel', endMarquee);
// the click that ends a drag doesn't open anything
lib.addEventListener('click', e => { if (suppressClick) { e.stopImmediatePropagation(); e.preventDefault(); suppressClick = false; } }, true);
// clicking empty space clears the selection
lib.addEventListener('click', e => { if (e.target === lib && L.sel.size && !e.ctrlKey && !e.shiftKey) clearSel(); });

// ---------- selection bar ----------
function updateSelBar() {
  const n = L.sel.size, bar = $('#selbar');
  const on = n > 0 && UI.screen === 'library';
  bar.classList.toggle('on', on);
  document.body.classList.toggle('hasSelbar', on);
  if (!on) return;
  $('#selCount').textContent = `${n} selected`;
  const size = L.files.filter(f => L.sel.has(f.path)).reduce((a, f) => a + (+f.size || 0), 0);
  $('#selSize').textContent = size ? fmtSize(size) : '';
}
$('#selExport').onclick = () => {
  if (!$('#game').value.trim()) { flash('Type the game name on the right first.'); $('#game').focus(); return; }
  if (!cfg.outputFolder) { flash('Choose an output folder on the right first.'); return; }
  exportWhole();
};
$('#selRethumb').onclick = () => remakeThumbs([...L.sel]);
$('#selDelete').onclick = () => deleteRecordings([...L.sel]);
$('#selClear').onclick = clearSel;

// ---------- library keys ----------
document.addEventListener('keydown', e => {
  if (UI.screen !== 'library' || capturingAction) return;
  if (document.querySelector('.modal:not(.hidden)') || !$('#cmenu').classList.contains('hidden')) return;
  const ctrl = e.ctrlKey || e.metaKey, k = e.key;
  if (ctrl && k.toLowerCase() === 'f') { e.preventDefault(); $('#search').focus(); $('#search').select(); return; }
  if (k === 'F5') { e.preventDefault(); loadFiles(); return; }
  if (e.target.matches('input, textarea, select')) return;
  if (ctrl && k.toLowerCase() === 'a') { e.preventDefault(); selectAll(); return; }
  if (ctrl && k.toLowerCase() === 'z') { e.preventDefault(); undoDelete(); return; }
  if (ctrl) return;
  const cols = gridColumns();
  switch (k) {
    case 'Escape': if (L.sel.size) { e.preventDefault(); clearSel(); } return;
    case 'ArrowRight': moveCursor(1, e.shiftKey); break;
    case 'ArrowLeft': moveCursor(-1, e.shiftKey); break;
    case 'ArrowDown': moveCursor(L.cursor ? rowStep(1) : 0, e.shiftKey); break;
    case 'ArrowUp': moveCursor(L.cursor ? rowStep(-1) : 0, e.shiftKey); break;
    case 'Home': moveCursor(-1e9, e.shiftKey); break;
    case 'End': moveCursor(1e9, e.shiftKey); break;
    case 'PageDown': moveCursor(cols * 3, e.shiftKey); break;
    case 'PageUp': moveCursor(-cols * 3, e.shiftKey); break;
    case ' ':
      if (!L.cursor) { moveCursor(0); break; }
      toggleSel(L.cursor); L.lastClicked = L.cursor; updateLibInfo(); break;
    case 'Enter': {
      if (!L.cursor) { moveCursor(0); break; }
      const f = L.files.find(x => x.path === L.cursor);
      if (f && f.queued) flash('This recording is waiting in the export queue. You can open it once its export has finished.');
      else if (f) openFile(f.path);
      break;
    }
    case 'Delete': {
      const targets = L.sel.size ? [...L.sel] : (L.cursor ? [L.cursor] : []);
      if (targets.length) deleteRecordings(targets);
      break;
    }
    case '/': $('#search').focus(); break;
    default: return;
  }
  e.preventDefault();
});

// ---------- files and folders dragged onto the window ----------
// (The app tells the page about it: see main.rs.)
function dropHint(on) {
  $('#dropHint').classList.toggle('on', !!on);
}
async function onDropPaths(items) {
  dropHint(false);
  items = toArr(items);
  const isVideo = p => /\.(mkv|mp4)$/i.test(p);
  const dir = items.find(x => x.dir);
  const vids = items.filter(x => !x.dir && isVideo(x.path)).map(x => x.path);
  const parent = p => p.replace(/[\\/][^\\/]*$/, '');
  const showFolder = async folder => {
    if (L.folder && folder.toLowerCase() === L.folder.toLowerCase()) return;
    cfg.sourceFolder = folder; L.sel.clear(); L.cursor = null;
    await api('/api/save', { sourceFolder: folder }).catch(() => {});
    if (UI.screen !== 'library') { if (UI.screen === 'editor') closeEditor(); showScreen('library'); }
    $('#lib').scrollTop = 0;
    await loadFiles();
  };
  if (!vids.length && dir) { await showFolder(dir.path); flash('Showing ' + baseName(dir.path)); return; }
  if (!vids.length) { flash('Drop .mkv or .mp4 recordings, or a folder of them.'); return; }
  if (vids.length === 1) { openFile(vids[0]); return; }
  // several recordings: show their folder with them selected
  await showFolder(parent(vids[0]));
  const here = new Set(L.files.map(f => f.path.toLowerCase()));
  const found = vids.filter(p => here.has(p.toLowerCase()));
  L.sel = new Set(L.files.filter(f => found.some(p => p.toLowerCase() === f.path.toLowerCase())).map(f => f.path));
  applySel();
  flash(`Selected ${L.sel.size} dropped recording${L.sel.size === 1 ? '' : 's'}.`);
}
window.dropHint = dropHint;
window.onDropPaths = onDropPaths;
