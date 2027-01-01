// Clip Creator: The library: list/grid, hover previews, selection.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- library ----------
function shortPath(p, max) {
  p = p || ''; max = max || 46;
  if (p.length <= max) return p;
  return p.slice(0, 3) + '\u2026' + p.slice(p.length - (max - 4));
}
function baseName(p) { return String(p).split(/[\\/]/).pop(); }
// What the library shows, in order: search, the "Show" filter, then the sort.
// Recordings just deleted (still undoable) are left out.
const SORTS = {
  new: (a, b) => (b.mtime || 0) - (a.mtime || 0),
  old: (a, b) => (a.mtime || 0) - (b.mtime || 0),
  big: (a, b) => b.size - a.size,
  small: (a, b) => a.size - b.size,
  long: (a, b) => (b.duration || 0) - (a.duration || 0),
  short: (a, b) => (a.duration || 0) - (b.duration || 0),
  name: (a, b) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' }),
};
// The "Show" filters. Unknown names (from earlier versions) show everything.
const SHOWS = {
  all: () => true,
  sections: f => f.sections > 0 && !f.queued,
  unprepared: f => !f.prepared && !f.thumbFailed,
  datecheck: f => f.dateCheck === true,
};
function visibleFiles() {
  const q = L.filter.trim().toLowerCase();
  let a = L.files.filter(f => !L.hidden.has(f.path));
  if (q) a = a.filter(f => f.name.toLowerCase().includes(q));
  a = a.filter(SHOWS[L.show] || SHOWS.all);
  if (L.sort !== 'new') a = a.slice().sort(SORTS[L.sort] || SORTS.new);
  return a;
}
function badgesHTML(f) {
  let h = '';
  if (f.queued) h += '<span class="b q">In queue</span>';
  if (f.clips) h += `<span class="b clip">Clipped${f.clips > 1 ? ' ×' + f.clips : ''}</span>`;
  if (f.whole) h += '<span class="b whole">Exported</span>';
  if (f.uploaded) h += '<span class="b up">In Immich</span>';
  return h;
}
// Recordings are grouped by day when the library is sorted by date, so each tile
// shows the time; otherwise it shows the date and time.
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
function grouped() { return L.view === 'grid' && (L.sort === 'new' || L.sort === 'old'); }
function hhmm(d) { return String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0'); }
function dayKey(f) { const d = new Date(f.mtime || 0); return d.getFullYear() + '-' + d.getMonth() + '-' + d.getDate(); }
function dayLabel(f) {
  const d = new Date(f.mtime || 0), now = new Date();
  const same = (a, b) => a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
  const y = new Date(now); y.setDate(now.getDate() - 1);
  if (same(d, now)) return 'Today';
  if (same(d, y)) return 'Yesterday';
  return `${DAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]}${d.getFullYear() !== now.getFullYear() ? ' ' + d.getFullYear() : ''}`;
}
function groupHTML(f, files) {
  const k = dayKey(f), same = files.filter(x => dayKey(x) === k);
  const size = same.reduce((a, x) => a + (+x.size || 0), 0);
  return `<h2 class="lgroup">${esc(dayLabel(f))}<span>${same.length} recording${same.length === 1 ? '' : 's'} · ${fmtSize(size)}</span></h2>`;
}
function itemHTML(f) {
  const sel = L.sel.has(f.path);
  const bg = f.thumb ? ` style="background-image:url('${authUrl('/thumb/' + f.id + '.jpg')}')"` : '';
  const inner = f.thumb ? '' : (f.thumbFailed ? '<div class="nothumb">No preview</div>' : '<div class="spin"></div>');
  const sub = [f.modified, fmtSize(f.size), f.height ? f.height + 'p' : '', f.codec ? f.codec.toUpperCase() : '', f.ext.slice(1).toUpperCase()].filter(Boolean).join(' · ');
  const d = new Date(f.mtime || 0);
  const when = f.mtime ? (grouped() ? hhmm(d) : `${d.getDate()} ${MONTHS[d.getMonth()]}, ${hhmm(d)}`) : '';
  const tsub = [fmtSize(f.size), f.height ? f.height + 'p' : '', f.codec ? f.codec.toUpperCase() : ''].filter(Boolean).join(' · ');
  return `<div class="item${sel ? ' sel' : ''}${L.cursor === f.path ? ' cur' : ''}" data-path="${esc(f.path)}">` +
    `<div class="vthumb"${bg}>${inner}<div class="badges">${badgesHTML(f)}</div>` +
    (f.duration ? `<span class="dur${f.prepared ? ' ready' : ''}"${f.prepared ? ' data-tip="Ready: opens instantly in the editor"' : ''}>${fmt(f.duration, 0)}</span>` : '') +
    `<label class="selbox" title="Select"><input type="checkbox"${sel ? ' checked' : ''}></label>` +
    `<div class="frames">${'<i></i>'.repeat(8)}</div>` +
    `<div class="tcap"><span class="when">${esc(when)}</span><span class="tsub">${esc(tsub)}</span></div></div>` +
    `<div class="meta"><div class="name" title="${esc(f.name)}">${esc(f.name)}</div><div class="sub">${esc(sub)}</div>` +
    `<div class="lbadges">${badgesHTML(f)}</div></div></div>`;
}
// animate: the items fade in one after another (only when the list itself changed)
function renderLibrary(animate) {
  const lib = $('#lib');
  lib.className = L.view + (animate ? ' entering' : '');
  if (typeof LIBSRC !== 'undefined' && LIBSRC !== 'local') lib.classList.add('hidden');
  document.documentElement.style.setProperty('--tw', L.tw + 'px');
  $('#viewGrid').classList.toggle('on', L.view === 'grid');
  $('#viewList').classList.toggle('on', L.view === 'list');
  const files = visibleFiles();
  const why = L.filter.trim() ? 'No recordings match your search.'
    : L.show === 'sections' ? 'No recordings have saved sections waiting to be exported.'
    : L.show === 'unprepared' ? 'Every recording is ready for the editor.'
    : L.show === 'datecheck' ? 'Every recording has a date from its file name or from inside the file.' : 'No recordings match.';
  const g = grouped();
  lib.innerHTML = files.length ? files.map((f, i) => (g && (i === 0 || dayKey(files[i - 1]) !== dayKey(f)) ? groupHTML(f, files) : '') + itemHTML(f)).join('')
    : L.files.length ? `<div class="empty">${why}</div>`
    : L.error ? `<div class="empty">${esc(L.error)}</div>`
    : !L.filter.trim() && L.show === 'all' ? `<div class="empty libempty"><div class="svemptyart">&#9635;</div><b>No recordings in this folder yet</b><span>${esc(L.folder || cfg.sourceFolder || '')}</span><div class="libemptybtns"><button class="primary pillbtn" data-libact="folder">Choose recordings folder</button><button class="pillbtn" data-libact="file">Open a file</button></div></div>`
    : '<div class="empty">No .mkv or .mp4 recordings in this folder.</div>';
  if (animate) {
    lib.querySelectorAll('.item').forEach((el, i) => { if (i < 36) el.style.setProperty('--i', i); });
    clearTimeout(renderLibrary.t);
    renderLibrary.t = setTimeout(() => lib.classList.remove('entering'), 900);
  }
  updateLibInfo();
}
function updateLibInfo() {
  const n = L.files.length - L.hidden.size, shown = visibleFiles().length, s = L.sel.size;
  $('#libcount').textContent = n ? `${shown < n ? shown + ' of ' : ''}${n} recording${n === 1 ? '' : 's'}` : '';
  updateShowCounts();
  updateSelBar();
  updateExportUI();
}
function findItem(path) {
  for (const el of document.querySelectorAll('#lib .item')) if (el.dataset.path === path) return el;
  return null;
}

let thumbTimer = null;
// previews still being made: refresh the library, but only while it is on screen
function waitThenRefresh() {
  if (UI.screen === 'library' && !document.hidden) loadFiles(true);
  else thumbTimer = setTimeout(waitThenRefresh, 2000);
}
// Notice new recordings dropped into the folder while the library is on screen.
function libSig(files, folder) { return (folder || '') + '\n' + files.map(f => [f.path, f.size, f.mtime].join('|')).join('\n'); }
let lastSig = null;
async function pollLibraryWatch() {
  if (UI.screen === 'library' && !document.hidden && L.loadedOnce && (typeof LIBSRC === 'undefined' || LIBSRC === 'local') && $('#settingsModal').classList.contains('hidden')) {
    try {
      const r = await api('/api/files?folder=' + encodeURIComponent(cfg.sourceFolder || ''));
      const sig = libSig(toArr(r.files), r.folder);
      if (lastSig !== null && sig !== lastSig) await loadFiles(true);
    } catch (e) { }
  }
  setTimeout(pollLibraryWatch, 5000);
}
setTimeout(pollLibraryWatch, 5000);
async function loadFiles(quiet) {
  let r;
  try { r = await api('/api/files?folder=' + encodeURIComponent(cfg.sourceFolder || '')); }
  catch (e) { L.files = []; L.error = e.message; renderLibrary(); return; }
  L.folder = r.folder; L.error = r.error || '';
  $('#srcpath').textContent = shortPath(r.folder, 60); $('#srcpath').title = r.folder;
  const files = toArr(r.files);
  lastSig = libSig(files, r.folder);
  const samePaths = quiet && files.length === L.files.length && files.every((f, i) => f.path === L.files[i].path);
  if (samePaths) {
    const before = visibleFiles().map(f => f.path).join('\n');
    // only update items whose thumbnail or details changed, so hover previews are not interrupted
    files.forEach((f, i) => {
      const o = L.files[i];
      if (o.thumb !== f.thumb || o.thumbFailed !== f.thumbFailed || o.duration !== f.duration ||
          o.clips !== f.clips || o.whole !== f.whole || o.uploaded !== f.uploaded || o.queued !== f.queued || o.prepared !== f.prepared) {
        const el = findItem(f.path); if (el) el.outerHTML = itemHTML(f);
      }
    });
    L.files = files;
    // a recording joined or left the chosen "Show" filter (it got prepared, its date was read...)
    if (visibleFiles().map(f => f.path).join('\n') !== before) renderLibrary();
  } else {
    const first = !L.files.length && !L.loadedOnce;
    const changed = files.length !== L.files.length || files.some((f, i) => f.path !== L.files[i].path);
    L.files = files; L.loadedOnce = true;
    const paths = new Set(files.map(f => f.path));
    for (const p of [...L.sel]) if (!paths.has(p)) L.sel.delete(p);
    renderLibrary(changed);
    if (first && cfg.libScroll) requestAnimationFrame(() => { $('#lib').scrollTop = cfg.libScroll; });
  }
  const pending = r.pending || 0, prepLeft = r.prepLeft || 0, datesLeft = r.datesLeft || 0;
  const tp = $('#thumbProgress');
  tp.textContent = pending ? `Making previews… ${pending} left`
    : prepLeft ? `Getting recordings ready for the editor… ${prepLeft} left` : '';
  tp.classList.toggle('working', !!(pending || prepLeft));
  tp.dataset.tip = !pending && prepLeft ? 'Keyframes, timeline thumbnails and the waveform are worked out in the background when nothing else is running, so recordings open instantly.' + (r.prepNow ? ' Now: ' + r.prepNow : '') : '';
  clearTimeout(thumbTimer);
  if (pending || datesLeft) thumbTimer = setTimeout(waitThenRefresh, 2000);
  else if (prepLeft) thumbTimer = setTimeout(waitThenRefresh, 6000);
  updateLibInfo();
}

// hover preview: move across the thumbnail to flick through 8 frames
$('#lib').addEventListener('mousemove', e => {
  const t = e.target.closest('.vthumb'); if (!t || !t.style.backgroundImage) return;
  const r = t.getBoundingClientRect();
  const k = Math.max(0, Math.min(7, Math.floor((e.clientX - r.left) / r.width * 8)));
  t.style.backgroundPosition = (k * 100 / 7) + '% 0';
  t.querySelectorAll('.frames i').forEach((el, i) => el.classList.toggle('on', i === k));
});
$('#lib').addEventListener('mouseout', e => {
  const t = e.target.closest('.vthumb'); if (!t || t.contains(e.relatedTarget)) return;
  t.style.backgroundPosition = '';
});

function toggleSel(path, on) {
  if (on === undefined) on = !L.sel.has(path);
  if (on) L.sel.add(path); else L.sel.delete(path);
  const el = findItem(path);
  if (el) { el.classList.toggle('sel', on); const cb = el.querySelector('input[type=checkbox]'); if (cb) cb.checked = on; }
}
function rangeSel(path) {
  const files = visibleFiles().map(f => f.path);
  const a = files.indexOf(L.lastClicked), b = files.indexOf(path);
  if (a < 0 || b < 0) { toggleSel(path); return; }
  const [lo, hi] = a < b ? [a, b] : [b, a];
  for (let i = lo; i <= hi; i++) toggleSel(files[i], true);
}
$('#lib').addEventListener('click', e => {
  const act = e.target.closest('[data-libact]');
  if (act) { if (act.dataset.libact === 'folder') $('#chgSrc').click(); else $('#openOther').click(); return; }
  const item = e.target.closest('.item'); if (!item) return;
  const path = item.dataset.path;
  setCursor(path, false);
  if (e.target.closest('.selbox')) {
    if (e.target.matches('input')) { if (e.shiftKey && L.lastClicked) rangeSel(path); else toggleSel(path, e.target.checked); L.lastClicked = path; updateLibInfo(); }
    return;
  }
  if (e.shiftKey && L.lastClicked) { rangeSel(path); L.lastClicked = path; updateLibInfo(); return; }
  if (e.ctrlKey || e.metaKey || e.target.closest('.meta')) { toggleSel(path); L.lastClicked = path; updateLibInfo(); return; }
  if (e.target.closest('.vthumb')) {
    const f = L.files.find(x => x.path === path);
    if (f && f.queued) { flash('This recording is waiting in the export queue. You can open it once its export has finished.'); return; }
    openFile(path);
  }
});
$('#search').addEventListener('input', e => { L.filter = e.target.value; renderLibrary(); });
$('#search').addEventListener('keydown', e => {
  if (e.key === 'Escape') { e.preventDefault(); if (e.target.value) { e.target.value = ''; L.filter = ''; renderLibrary(); } else e.target.blur(); }
  else if (e.key === 'ArrowDown' || e.key === 'Enter') { e.preventDefault(); e.target.blur(); moveCursor(0); }
});
function selectAll() { visibleFiles().forEach(f => L.sel.add(f.path)); applySel(); }
function clearSel() { L.sel.clear(); applySel(); }
$('#selAll').onclick = selectAll;
$('#selNone').onclick = clearSel;
// sort and filter (remembered between sessions)
// how many recordings each "Show" filter has (search not applied)
function updateShowCounts() {
  const files = L.files.filter(f => !L.hidden.has(f.path));
  document.querySelectorAll('#showSeg button').forEach(b => {
    const c = b.querySelector('.cnt'); if (!c) return;
    const n = files.filter(SHOWS[b.dataset.show] || SHOWS.all).length;
    c.textContent = b.dataset.show === 'all' || files.length ? ' ' + n : '';
  });
}
function showSortFilter() {
  if (!SHOWS[L.show]) L.show = 'all';
  $('#sortSel').value = L.sort;
  document.querySelectorAll('#showSeg button').forEach(b => b.classList.toggle('on', b.dataset.show === L.show));
}
$('#sortSel').addEventListener('change', e => {
  L.sort = e.target.value; e.target.blur(); renderLibrary(true);
  api('/api/save', { libSort: L.sort }).catch(() => {});
});
$('#showSeg').addEventListener('click', e => {
  const b = e.target.closest('button[data-show]'); if (!b || b.dataset.show === L.show) return;
  L.show = b.dataset.show; showSortFilter(); renderLibrary(true); b.blur();
  api('/api/save', { libFilter: L.show }).catch(() => {});
});
// scroll position (remembered between sessions)
let scrollSaveTimer = null;
$('#lib').addEventListener('scroll', () => {
  clearTimeout(scrollSaveTimer);
  scrollSaveTimer = setTimeout(() => { cfg.libScroll = $('#lib').scrollTop; api('/api/save', { libScroll: Math.round(cfg.libScroll) }).catch(() => {}); }, 800);
}, { passive: true });
let saveTimer = null;
function savePrefs() { clearTimeout(saveTimer); saveTimer = setTimeout(() => api('/api/save', { view: L.view, thumbSize: L.tw }).catch(() => {}), 400); }
$('#viewGrid').onclick = () => { L.view = 'grid'; renderLibrary(); savePrefs(); };
$('#viewList').onclick = () => { L.view = 'list'; renderLibrary(); savePrefs(); };
$('#tsize').addEventListener('input', e => { L.tw = +e.target.value; document.documentElement.style.setProperty('--tw', L.tw + 'px'); savePrefs(); });
$('#refresh').onclick = () => loadFiles();
$('#chgSrc').onclick = async () => { const r = await api('/api/pick-folder', { target: 'source' }); if (r.folder) { cfg.sourceFolder = r.folder; L.sel.clear(); loadFiles(); } };
$('#openOther').onclick = async () => { const r = await api('/api/pick-file', {}); if (r.path) openFile(r.path); };
