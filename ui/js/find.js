// Clip Creator: The Ctrl+K search box: recordings, clips, downloads, Immich, people and transcript lines.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

const FIND = {
  open: false,
  opener: null,
  openSeq: 0,
  query: '',
  rows: [],
  selected: '',
  exports: { state: 'idle', items: [], error: '' },
  downloads: { state: 'idle', items: [], error: '' },
  said: { state: 'idle', hits: [], unread: 0, error: '' },
  saidSeq: 0,
  saidTimer: 0,
};

const findWhen = ms => {
  if (!ms) return '';
  const d = new Date(+ms);
  if (isNaN(d.getTime())) return '';
  return `${d.getDate()} ${MONTHS[d.getMonth()]} ${d.getFullYear()}, ${hhmm(d)}`;
};
const findFileDate = x => x ? (x.mtime ? findWhen(x.mtime) : x.modified ? String(x.modified) : '') : '';

function buildFindRows(q) {
  const groups = [];
  if (!q) return { groups, rows: [] };
  const terms = q.toLowerCase().split(/\s+/).filter(Boolean);
  const match = name => {
    const s = String(name || '').toLowerCase();
    return terms.every(t => s.includes(t));
  };

  // 1. Recordings
  const lib = toArr(L.files);
  const libPaths = new Set(lib.filter(Boolean).map(f => String(f.path || '').toLowerCase()));
  const recs = [];
  for (const f of lib) {
    if (!f || !f.path || (L.hidden && L.hidden.has(f.path))) continue;
    if (!match(f.name || baseName(f.path))) continue;
    const date = findFileDate(f);
    recs.push({ key: 'rec:' + f.path, kind: 'rec', path: f.path, file: f,
      nameHTML: esc(f.name || baseName(f.path)), detailHTML: date ? esc(date) : '' });
    if (recs.length >= 6) break;
  }
  if (recs.length) groups.push({ label: 'Recordings', rows: recs });

  // 2. Clips (not already a recording)
  const exportItems = FIND.exports.state === 'ready' ? toArr(FIND.exports.items) : [];
  const exportPaths = new Set(exportItems.filter(Boolean).map(x => String(x.path || '').toLowerCase()));
  const clips = [];
  for (const x of exportItems) {
    if (!x || !x.path) continue;
    if (libPaths.has(String(x.path).toLowerCase())) continue;
    if (!match(x.name || baseName(x.path))) continue;
    const date = findFileDate(x);
    clips.push({ key: 'clip:' + x.path, kind: 'clip', path: x.path, item: x,
      nameHTML: esc(x.name || baseName(x.path)), detailHTML: date ? esc(date) : '' });
    if (clips.length >= 6) break;
  }
  if (clips.length) groups.push({ label: 'Clips', rows: clips });

  // 3. Downloaded (not already listed above)
  const dlItems = FIND.downloads.state === 'ready' ? toArr(FIND.downloads.items) : [];
  const downloads = [];
  for (const x of dlItems) {
    if (!x || !x.path) continue;
    const lc = String(x.path).toLowerCase();
    if (libPaths.has(lc) || exportPaths.has(lc)) continue;
    if (!match(x.name || baseName(x.path))) continue;
    const date = findFileDate(x);
    downloads.push({ key: 'dl:' + x.path, kind: 'dl', path: x.path, item: x,
      nameHTML: esc(x.name || baseName(x.path)), detailHTML: date ? esc(date) : '' });
    if (downloads.length >= 6) break;
  }
  if (downloads.length) groups.push({ label: 'Downloaded', rows: downloads });

  // 4. Immich (only what is already loaded)
  if (cfg.immichConfigured) {
    const im = [];
    for (const x of toArr(IM.items)) {
      if (!x || !x.id) continue;
      if (!match(x.name || '')) continue;
      const date = x.date ? fmtDate(x.date) : '';
      im.push({ key: 'im:' + x.id, kind: 'immich', item: x,
        nameHTML: esc(x.name || 'Video'), detailHTML: date ? esc(date) : '' });
      if (im.length >= 6) break;
    }
    if (im.length) groups.push({ label: 'Immich', rows: im });
  }

  // 5. People
  if (trOn()) {
    const people = [];
    for (const p of toArr(voPeople())) {
      if (!p || !p.name) continue;
      if (!match(p.name)) continue;
      people.push({ key: 'person:' + (p.id != null ? p.id : p.name), kind: 'person', name: p.name,
        nameHTML: esc(p.name), detailHTML: '' });
      if (people.length >= 6) break;
    }
    if (people.length) groups.push({ label: 'People', rows: people });
  }

  // 6. Said in transcripts
  if (trOn() && q.length >= 2 && FIND.said.state === 'ready') {
    const pattern = ckPattern(q);
    const said = [];
    for (const x of toArr(FIND.said.hits)) {
      if (!x) continue;
      const who = x.role === 'mic' ? 'You' : x.speaker && x.speaker !== 'unsure' ? x.speaker : 'Unsure';
      const detail = [who, x.name || '', fmt(x.start, 0)].filter(s => s !== '').join(' · ');
      said.push({
        key: 'said:' + String(x.out || '').toLowerCase() + '|' + (x.role || '') + '|' + x.start + '|' + said.length,
        kind: 'said', out: x.out, start: x.start, role: x.role, query: q, hit: x,
        nameHTML: ckMark(x.text || '', pattern), detailHTML: esc(detail),
      });
      if (said.length >= 8) break;
    }
    if (said.length) groups.push({ label: 'Said in transcripts', rows: said });
  }

  return { groups, rows: groups.flatMap(g => g.rows) };
}

function findWaiting(q) {
  if (!q) return false;
  if (FIND.exports.state === 'loading' || FIND.downloads.state === 'loading') return true;
  if (trOn() && q.length >= 2 && FIND.said.state === 'loading') return true;
  return false;
}

function findErrors() {
  const out = [];
  if (FIND.exports.state === 'error') out.push("Couldn't search clips: " + FIND.exports.error);
  if (FIND.downloads.state === 'error') out.push("Couldn't search downloaded videos: " + FIND.downloads.error);
  if (FIND.said.state === 'error') out.push("Couldn't search transcripts: " + FIND.said.error);
  return out;
}

function findRowHTML(row, idx, selected) {
  const on = row.key === selected;
  return `<div class="find-row${on ? ' on' : ''}" id="findOpt${idx}" role="option" data-key="${esc(row.key)}" aria-selected="${on ? 'true' : 'false'}">` +
    `<div class="find-name">${row.nameHTML}</div>` +
    (row.detailHTML ? `<div class="find-detail">${row.detailHTML}</div>` : '') + '</div>';
}

function renderFind() {
  if (!FIND.open) return;
  const q = FIND.query.trim();
  const { groups, rows } = buildFindRows(q);
  FIND.rows = rows;
  if (FIND.selected && !rows.some(r => r.key === FIND.selected)) FIND.selected = '';
  if (!FIND.selected && rows.length) FIND.selected = rows[0].key;

  let idx = 0;
  const html = groups.map(g => `<div class="find-group" role="group" aria-label="${esc(g.label)}">` +
    `<div class="find-gtitle" aria-hidden="true">${esc(g.label)}</div>` +
    g.rows.map(r => findRowHTML(r, idx++, FIND.selected)).join('') + '</div>').join('');
  const list = $('#findRows');
  list.innerHTML = html;
  const input = $('#findQ');
  const selEl = FIND.selected ? list.querySelector('.find-row.on') : null;
  if (selEl) input.setAttribute('aria-activedescendant', selEl.id); else input.removeAttribute('aria-activedescendant');

  const notes = [];
  if (!q) {
    notes.push('Search recordings, clips, downloaded videos, Immich, people and transcripts.');
  } else {
    const waiting = findWaiting(q);
    if (!rows.length) notes.push(waiting ? 'Searching...' : `No matches for \u201c${q}\u201d.`);
    else if (waiting) notes.push('Searching...');
    if (FIND.said.state === 'ready' && FIND.said.unread > 0)
      notes.push(`Still reading ${FIND.said.unread} transcripts, so there may be more.`);
    for (const err of findErrors()) notes.push(err);
  }
  $('#findNote').innerHTML = notes.map(n => `<div>${esc(n)}</div>`).join('');

  if (selEl) selEl.scrollIntoView({ block: 'nearest' });
  if (document.activeElement !== input) input.focus({ preventScroll: true });
}

function selectFind(key, scroll) {
  if (!FIND.rows.some(r => r.key === key)) return;
  FIND.selected = key;
  const list = $('#findRows');
  list.querySelectorAll('.find-row').forEach(el => {
    const on = el.dataset.key === key;
    el.classList.toggle('on', on);
    el.setAttribute('aria-selected', on ? 'true' : 'false');
    if (on && scroll) el.scrollIntoView({ block: 'nearest' });
  });
  const sel = list.querySelector('.find-row.on');
  const input = $('#findQ');
  if (sel) input.setAttribute('aria-activedescendant', sel.id); else input.removeAttribute('aria-activedescendant');
  input.focus({ preventScroll: true });
}

function moveFind(dir) {
  const rows = FIND.rows;
  if (!rows.length) return;
  let i = rows.findIndex(r => r.key === FIND.selected);
  if (i < 0) i = dir > 0 ? -1 : 0;
  i = (i + dir + rows.length) % rows.length;
  selectFind(rows[i].key, true);
}

function scheduleFindSaid() {
  clearTimeout(FIND.saidTimer);
  FIND.saidTimer = 0;
  const seq = ++FIND.saidSeq;
  const q = FIND.query.trim();
  if (!trOn() || q.length < 2) {
    FIND.said = { state: 'idle', hits: [], unread: 0, error: '' };
    return;
  }
  FIND.said = { state: 'loading', hits: [], unread: 0, error: '' };
  const openSeq = FIND.openSeq;
  FIND.saidTimer = setTimeout(() => {
    if (!FIND.open || seq !== FIND.saidSeq || openSeq !== FIND.openSeq) return;
    api('/api/said/search', { q, kind: '', who: '' }).then(r => {
      if (!FIND.open || seq !== FIND.saidSeq || openSeq !== FIND.openSeq) return;
      FIND.said = { state: 'ready', hits: toArr(r && r.hits), unread: +(r && r.unread) || 0, error: '' };
      renderFind();
    }).catch(e => {
      if (!FIND.open || seq !== FIND.saidSeq || openSeq !== FIND.openSeq) return;
      FIND.said = { state: 'error', hits: [], unread: 0, error: String(e && e.message || e) };
      renderFind();
    });
  }, 180);
}

function closeFind(restore) {
  if (!FIND.open) return;
  FIND.open = false;
  FIND.openSeq++;
  FIND.saidSeq++;
  clearTimeout(FIND.saidTimer);
  FIND.saidTimer = 0;
  const el = restore ? FIND.opener : null;
  FIND.opener = null;
  closeModal('#findModal');
  if (el && document.contains(el) && typeof el.focus === 'function') el.focus();
}

function openFind() {
  if (FIND.open) return;
  closeMenu();
  FIND.opener = document.activeElement;
  FIND.open = true;
  const seq = ++FIND.openSeq;
  clearTimeout(FIND.saidTimer);
  FIND.saidTimer = 0;
  FIND.saidSeq++;
  FIND.query = '';
  FIND.selected = '';
  FIND.rows = [];
  FIND.exports = { state: 'loading', items: [], error: '' };
  FIND.downloads = { state: 'loading', items: [], error: '' };
  FIND.said = { state: 'idle', hits: [], unread: 0, error: '' };
  const input = $('#findQ');
  input.value = '';
  input.removeAttribute('aria-activedescendant');
  $('#findRows').innerHTML = '';
  $('#findNote').innerHTML = '';
  openModal('#findModal');
  input.focus();
  renderFind();

  api('/api/exports').then(r => {
    if (!FIND.open || FIND.openSeq !== seq) return;
    FIND.exports = { state: 'ready', items: toArr(r && r.items), error: '' };
    renderFind();
  }).catch(e => {
    if (!FIND.open || FIND.openSeq !== seq) return;
    FIND.exports = { state: 'error', items: [], error: String(e && e.message || e) };
    renderFind();
  });
  api('/api/downloads/list').then(r => {
    if (!FIND.open || FIND.openSeq !== seq) return;
    FIND.downloads = { state: 'ready', items: toArr(r && r.items), error: '' };
    renderFind();
  }).catch(e => {
    if (!FIND.open || FIND.openSeq !== seq) return;
    FIND.downloads = { state: 'error', items: [], error: String(e && e.message || e) };
    renderFind();
  });
}

async function runFindRow(row) {
  if (row.kind === 'rec') {
    const f = toArr(L.files).find(x => x.path === row.path) || row.file;
    if (f && f.queued) {
      flash('This recording is waiting in the export queue. You can open it once its export has finished.');
      return;
    }
    openFile(row.path);
  } else if (row.kind === 'clip') {
    openExternal(row.path);
  } else if (row.kind === 'dl') {
    openFile(row.path);
  } else if (row.kind === 'immich') {
    playImmich(row.item);
  } else if (row.kind === 'person') {
    if (CS.open) csLater();
    svFind(row.name);
    showScreen('transcripts');
  } else if (row.kind === 'said') {
    if (CS.open) csLater();
    await pollSaid();
    const q = row.query;
    $('#svQ').value = q;
    SV.q = q;
    CK.find = q;
    SV.who = '';
    SV.kind = '';
    SV.hits = null;
    svView('list');
    const sameLoading = svSame(CK.out, row.out) && !CK.loaded;
    svSelect(row.out, { at: row.start, role: row.role });
    showScreen('transcripts');
    // svSelect only seeks when the transcript is already loaded; if it was still loading, load it again with the line.
    if (sameLoading && svSame(CK.out, row.out) && !CK.loaded) ckOpen(row.out, { at: row.start, role: row.role });
    svSearch(0);
  }
}

function chooseFind(row) {
  if (!row || !FIND.open) return;
  closeFind(false);
  runFindRow(row).catch(e => flash(String(e && e.message || e), 'err'));
}

document.addEventListener('keydown', e => {
  if (capturingAction || e.repeat || e.defaultPrevented) return;
  if (comboFromEvent(e) !== 'Ctrl+K') return;
  e.preventDefault();
  if (FIND.open) { closeFind(true); return; }
  if (document.querySelector('.modal:not(.hidden):not(#findModal)')) return;
  openFind();
});

$('#findQ').addEventListener('input', e => {
  if (!FIND.open) return;
  FIND.query = e.target.value;
  scheduleFindSaid();
  renderFind();
});

$('#findModal').addEventListener('keydown', e => {
  if (!FIND.open) return;
  if (e.key === 'Escape') {
    e.preventDefault();
    e.stopPropagation();
    closeFind(true);
    return;
  }
  if (e.key === 'Tab') {
    e.preventDefault();
    e.stopPropagation();
    const focusables = [...$('#findModal').querySelectorAll('button, input, select, textarea, a[href], [tabindex]:not([tabindex="-1"])')]
      .filter(el => !el.disabled && el.tabIndex >= 0 && el.getClientRects().length);
    if (!focusables.length) { $('#findQ').focus(); return; }
    const i = focusables.indexOf(document.activeElement);
    const next = e.shiftKey ? (i <= 0 ? focusables.length - 1 : i - 1) : (i < 0 || i >= focusables.length - 1 ? 0 : i + 1);
    focusables[next].focus();
    return;
  }
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault();
    e.stopPropagation();
    moveFind(e.key === 'ArrowDown' ? 1 : -1);
    return;
  }
  if (e.key === 'Enter') {
    if (e.isComposing) return;
    const row = FIND.rows.find(r => r.key === FIND.selected);
    if (row) {
      e.preventDefault();
      e.stopPropagation();
      chooseFind(row);
    }
  }
});

$('#findModal').addEventListener('mousedown', e => {
  if (e.target === $('#findModal')) { closeFind(true); return; }
  if (!e.target.closest('#findQ') && e.target !== $('#findRows')) e.preventDefault();
});

$('#findModal').addEventListener('focusout', () => {
  if (!FIND.open) return;
  setTimeout(() => {
    if (FIND.open && !$('#findModal').contains(document.activeElement)) $('#findQ').focus({ preventScroll: true });
  }, 0);
});

document.addEventListener('focusin', e => {
  if (!FIND.open) return;
  if (e.target.closest && e.target.closest('#findModal')) {
    if (e.target.id !== 'findQ') $('#findQ').focus({ preventScroll: true });
    return;
  }
  $('#findQ').focus({ preventScroll: true });
});

$('#findRows').addEventListener('click', e => {
  const el = e.target.closest('.find-row');
  if (!el) return;
  const row = FIND.rows.find(r => r.key === el.dataset.key);
  if (row) chooseFind(row);
});
