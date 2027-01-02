// Clip Creator: The Transcripts screen: every transcript there is, searching them, and checking a clip's.
// (The files in this folder are loaded in order and share one scope; see index.html.)
// The lines themselves are in checker.js, the player beside them in miniplayer.js, Voices in voices.js.

'use strict';

// view: list | voices. filter: check | clips | recordings. kind: the same for search results ('' = everything).
// sel: the transcript that's showing (its place). items: every transcript, as the app lists them.
const SV = { view: 'list', filter: 'check', kind: '', who: '', q: '', sel: '', at: null, items: [], names: [], unread: 0, hits: null, found: {}, sig: '', loaded: false, timer: 0, wait: 0, seq: 0, server: null };
const SV_SVG = {
  play: '<path d="M7 4.5v15l12.5-7.5Z" fill="currentColor"/>', cut: '<path d="M10 4H6v16h4M14 4h4v16h-4"/>',
  tick: '<path d="m5 12 5 5L20 7"/>', more: '<path d="M5 12h.01M12 12h.01M19 12h.01" stroke-width="3"/>',
};
const svSvg = (n, size = 15) => `<svg class="i" width="${size}" height="${size}" viewBox="0 0 24 24" aria-hidden="true">${SV_SVG[n]}</svg>`;
const svSame = (a, b) => a.toLowerCase() === b.toLowerCase();
const svSearching = () => !!(SV.q.trim() || SV.who);
const svStem = name => name.replace(/\.(mp4|mkv|mov|webm)$/i, '');

// ---------- what there is ----------
// One row for each video: its transcript (item), and what's being done or went wrong with it (job).
// state: check | working | waiting | failed | canceled | checked | there
function svAllRows() {
  const rows = new Map(SV.items.map(item => [item.out.toLowerCase(), { out: item.out, name: item.name, whole: item.whole, item }]));
  for (const job of TR.jobs) {
    const key = job.out.toLowerCase(), r = rows.get(key);
    if (!r) { if (job.state !== 'done') rows.set(key, { out: job.out, name: job.name, whole: job.whole, job }); }
    else if (!r.job || trActive(job)) r.job = job;
  }
  for (const r of rows.values()) {
    const { item, job } = r;
    // the words can be checked while the second opinion and the voices are still to come
    const busy = job && trActive(job) && !(item && (job.second || job.voices));
    r.state = busy ? job.state : job && job.state === 'failed' ? 'failed' : item ? item.toCheck ? 'check' : item.checked ? 'checked' : 'there' : 'canceled';
    r.when = item ? item.when : job.created || 0;
    r.ready = !!item;
  }
  return [...rows.values()];
}
function svRows(all = svAllRows()) {
  const late = (a, b) => b.when - a.when;
  if (SV.filter === 'recordings') return all.filter(r => r.whole).sort(late);
  const clips = all.filter(r => !r.whole);
  if (SV.filter === 'clips') return clips.sort(late);
  // the ones that can be checked first, the latest on top
  return clips.filter(r => r.state === 'check').sort((a, b) => b.item.toCheck - a.item.toCheck)
    .concat(clips.filter(r => ['working', 'waiting', 'failed'].includes(r.state)).sort(late));
}
const svRow = () => svAllRows().find(r => svSame(r.out, SV.sel));

// lines without a name
const svUnsure = r => svSame(r.out, CK.out) && CK.loaded ? CK.lines.filter(ckUnsure).length : r.item ? r.item.unsure : 0;
// the clips that have some, the latest first
const svUnsureClips = () => svAllRows().filter(r => r.ready && !r.whole && svUnsure(r)).sort((a, b) => b.when - a.when);
function svStatus(r) {
  if (r.state === 'working' || r.state === 'waiting') return trWaits(r.job);
  if (r.state === 'failed') return 'Failed: ' + r.job.error;
  if (r.state === 'canceled') return 'Canceled';
  if (r.state === 'checked') return 'Checked';
  if (r.whole) return 'Searchable';
  const words = svSame(r.out, CK.out) && CK.loaded ? ckCount() : r.item.doubts, voices = voIn(r.out).length;
  const unsure = trSet().voices === false ? 0 : svUnsure(r);
  const left = [words ? ckWordsText(words) + ' to check' : '', unsure ? `${unsure} unsure ${unsure === 1 ? 'line' : 'lines'}` : '', voices ? `${voices} new ${voices === 1 ? 'voice' : 'voices'}` : ''].filter(Boolean).join(', ');
  return left || (r.state === 'check' ? 'Ready to mark as checked' : 'Nothing to look at');
}

// ---------- drawing the list ----------
const svFill = (sel, h) => { const el = $(sel); if (el.dataset.html !== h) { el.dataset.html = h; el.innerHTML = h; } };
function svRender() {
  if (UI.screen !== 'transcripts' || SV.view !== 'list') return;
  const sw = $('#svServerWarn'), srv = SV.server || {};
  if (sw) {
    const show = !!srv.enabled && srv.online === false;
    sw.classList.toggle('hidden', !show);
    sw.textContent = show ? 'The transcript server cannot be used. Cached clip transcripts can still be read, but changing, checking or deleting clip transcripts and naming speakers are blocked until it is back. Whole recordings can still be searched.' + (srv.error ? ' ' + srv.error : '') : '';
  }
  const all = svAllRows(), searching = svSearching(), seg = (act, id, label, on, n) => `<button data-${act}="${esc(id)}" class="${on ? 'on' : ''}" aria-pressed="${on}">${esc(label)}${n === undefined || n === '' ? '' : `<span class="cnt">${n}</span>`}</button>`;
  svFill('#svFilter', searching
    ? [['', 'Everything', SV.found.clips + SV.found.recordings], ['clips', 'Clips', SV.found.clips], ['recordings', 'Recordings', SV.found.recordings]].map(([id, l, n]) => seg('kind', id, l, SV.kind === id, SV.hits ? n : '')).join('')
    : [['check', 'To check', all.filter(r => !r.whole && r.state === 'check').length || ''], ['clips', 'All clips', all.filter(r => !r.whole).length], ['recordings', 'Recordings', all.filter(r => r.whole).length]].map(([id, l, n]) => seg('filter', id, l, SV.filter === id, n)).join(''));
  $('#svWho').classList.toggle('hidden', !searching);
  if (searching) svFill('#svWho', '<span class="muted small">Said by</span>' + ['', 'You', ...SV.names.filter(n => n !== 'You' && n !== 'unsure')].map(n => seg('who', n, n || 'Anyone', SV.who === n)).join(''));
  svFill('#svRows', searching ? svHitsHTML() : svRowsHTML(svRows(all)));
  svPane(all);
}
function svBadgeHTML(r) {
  const b = { check: ['To check', 'check'], checked: ['Checked', 'checked'], working: ['Working', 'working'], waiting: ['Waiting', 'waiting'], failed: ['Failed', 'failed'], canceled: ['Canceled', 'canceled'], there: ['', ''] }[r.state];
  if (b && b[0]) return `<span class="svchip ${b[1]}">${b[0]}</span>`;
  return r.whole ? '<span class="svchip whole">Recording</span>' : '';
}
function svThumbHTML(r) {
  const id = r.item && r.item.id, imm = r.item && r.item.immich, icon = r.whole ? '&#9635;' : '&#9986;';
  const src = id ? '/thumb/' + id + '.jpg' : (imm ? '/immich/thumb/' + encodeURIComponent(imm) : '');
  const img = src ? `<span class="svthumbimg" style="background-image:url('${esc(authUrl(src))}')"></span>` : '';
  const len = r.item && r.item.length ? `<span class="svlen">${fmt(r.item.length, 0)}</span>` : '';
  const cloud = imm ? '<span class="svcloud" title="Video is in Immich">&#9729;</span>' : '';
  return `<span class="svthumb"><span class="svthumbico">${icon}</span>${img}${svBadgeHTML(r)}${len}${cloud}</span>`;
}
function svEmptyHTML(art, title, text, act, btn) {
  return `<div class="ckempty svempty"><div class="svemptyart">${art}</div><b>${title}</b><span>${text}</span>${act ? `<button class="pillbtn" data-svempty="${act}">${btn}</button>` : ''}</div>`;
}
function svRowsHTML(rows) {
  if (!SV.loaded) return '<div class="ckempty">Reading your transcripts…</div>';
  const none = {
    check: ['&#10003;', 'Nothing left to check', 'New clips show up here after you export them.', 'clips', 'See all clips'],
    clips: ['&#9986;', 'No clips with a transcript yet', 'Switch on automatic transcripts beside the export button, or add videos to transcribe.', 'add', 'Add videos'],
    recordings: ['&#9635;', 'No whole recordings yet', 'Add whole recordings and you can search everything that was said in them.', 'add', 'Add videos'],
  }[SV.filter];
  const empty = svEmptyHTML(...none);
  const h = rows.map(r => `<button class="svrow ${r.state}${svSame(r.out, SV.sel) ? ' on' : ''}" data-out="${esc(r.out)}">${svThumbHTML(r)}<span class="svname"><b>${esc(svStem(r.name))}</b><span>${esc(svStatus(r))}</span></span></button>`).join('') || empty;
  return h + (SV.unread ? `<div class="muted small svmore">Still reading ${SV.unread} more…</div>` : '');
}
function svHitsHTML() {
  if (!SV.hits) return '<div class="ckempty">Searching…</div>';
  const pattern = ckPattern(SV.q);
  const h = SV.hits.map((x, i) => {
    const who = x.role === 'mic' ? 'You' : x.speaker && x.speaker !== 'unsure' ? x.speaker : 'Unsure';
    return `<button class="svhit${SV.at && svSame(x.out, SV.sel) && SV.at.at === x.start && SV.at.role === x.role ? ' on' : ''}" data-hit="${i}"><span class="svfrom"><b${x.role === 'mic' || who === 'Unsure' ? '' : ` style="color:${ckColor(who)}"`}>${esc(who)}</b><span>${x.whole ? 'Recording ' : ''}${esc(svStem(x.name))}</span><span class="svlen">${fmt(x.start, 0)}</span></span><span class="svsaid">${ckMark(x.text, pattern)}</span></button>`;
  }).join('') || svEmptyHTML('?', 'No matches', 'Nobody said that, as far as the transcripts know.', 'clear', 'Clear search');
  const n = { '': SV.found.clips + SV.found.recordings, clips: SV.found.clips, recordings: SV.found.recordings }[SV.kind];
  return h + (n > SV.hits.length ? `<div class="muted small svmore">These are the newest ${SV.hits.length} of ${n}. Add another word to find the rest.</div>` : '') + (SV.unread ? `<div class="muted small svmore">Still reading ${SV.unread} transcripts, so there may be more.</div>` : '');
}

// ---------- the one that's showing ----------
function svPane(all = svAllRows()) {
  const rows = svSearching() ? all : svRows(all);
  let r = rows.find(x => svSame(x.out, SV.sel));
  if (!r && !svSearching()) { r = rows[0]; SV.sel = r ? r.out : ''; if (r) { svRender(); return; } }
  const ready = !!r && r.ready;
  $('#svHead').classList.toggle('hidden', !r); $('#svBody').classList.toggle('hidden', !ready); $('#svWait').classList.toggle('hidden', ready);
  for (const id of ['#svInspectEmpty', '#svTips']) { const el = $(id); if (el) el.classList.toggle('hidden', !!r); }
  if (!CS.open) {
    ckHost('#svLines', '#svPlayer');
    if (ready) { if (!svSame(CK.out, r.out)) ckOpen(r.out, SV.at || {}); } else if (CK.out) ckOpen('');
  }
  if (!ready) {
    const btn = (act, label) => `<button data-sv="${act}">${label}</button>`;
    svFill('#svWait', !r ? svSearching() ? '<span>Pick a line on the left to see what was said around it.</span>' : '<span>Transcripts of your clips and recordings show up here.</span>'
      : r.state === 'working' ? `<span>${esc(svStatus(r))}. It opens here when it's ready.</span>${btn('cancel', 'Cancel')}`
      : r.state === 'waiting' ? `<span>${esc(svStatus(r))}.${TR.view && TR.view.game && !r.job.now ? ' Your game isn\'t slowed down that way.' : ''}</span><div>${TR.view && !TR.view.ready ? TR.view.whisper.installing ? '' : btn('setup', 'Set up in Settings') : r.job.now ? '' : btn('now', 'Transcribe now')} ${btn('cancel', 'Cancel')}</div>`
      : `<span>${esc(svStatus(r))}</span><div>${btn('retry', 'Try again')} ${btn('remove', 'Remove from the list')}</div>`);
  }
  if (r) svHead(r);
}
function svSubtitle(r) {
  const j = r.job, busy = j && r.ready && trActive(j) ? ` ${trWaits(j)}.` : '';
  if (!r.ready) return '';
  if (r.state === 'working' || r.state === 'waiting') return `It's being transcribed again. ${trWaits(j)}.`;
  if (r.state === 'failed') return `The last try failed: ${j.error}`;
  if (r.whole) return 'Whole recording. For searching, so there\'s nothing to correct.' + busy;
  const n = svSame(CK.out, r.out) ? ckCount() : r.item.doubts;
  return (r.state === 'checked' ? 'Checked.' : n ? `${n} highlighted ${n === 1 ? 'word' : 'words'} to look at. Click one to fix it.` : 'No words left to look at.') + busy;
}
function svHead(r = svRow()) {
  if (!r || UI.screen !== 'transcripts') return;
  const j = r.job;
  const warn = [j && j.state === 'done' && j.note ? `<span class="qwarn">Check it: ${esc(j.note)}.</span>` : '', j && j.noVoices ? '<span class="qwarn">Who\'s talking couldn\'t be worked out.</span> <button class="linkbtn" data-sv="voicesAgain">Find speakers again</button>' : ''].filter(Boolean).join(' ');
  const main = !r.ready ? '' : r.whole ? `<button class="primary pillbtn" data-sv="cut" title="Opens the recording in the editor, at the place the player is at"${CK.video && svSame(CK.out, r.out) ? '' : ' disabled'}>${svSvg('cut')}Cut a clip from here</button>`
    : r.state === 'checked' || r.state === 'working' || r.state === 'waiting' ? '' : `<button class="primary pillbtn" data-sv="done" title="Mark as checked (Ctrl + Enter)">${svSvg('tick')}Mark as checked</button>`;
  svFill('#svHead', `<div class="svheadtop"><div class="svtitle"><h2>${esc(svStem(r.name))}</h2><div class="muted small">${esc(svSubtitle(r))}</div></div><button class="round" data-sv="more" title="More" aria-label="More">${svSvg('more', 18)}</button></div>${warn ? `<div class="svwarn small">${warn}</div>` : ''}${main ? `<div class="svactions">${main}</div>` : ''}`);
}
// a word was corrected: the counts beside it change
function svCounted() { if (UI.screen === 'transcripts' && !CS.open) svRender(); }

function svSelect(out, at) {
  if (CK.edit >= 0) ckEditDone(true);
  const same = svSame(CK.out, out);
  SV.sel = out; SV.at = at || null;
  if (same && at) ckGo(at.at, at.role); else if (same && !CK.loaded) CK.out = '';   // try again
  svRender();
}
// Shows this transcript, wherever it is in the list.
function openTranscript(out) {
  const r = svAllRows().find(x => svSame(x.out, out));
  SV.q = SV.who = CK.find = ''; $('#svQ').value = ''; SV.sel = out; SV.at = null; SV.hits = null;
  SV.filter = !r || r.whole ? r ? 'recordings' : 'clips' : r.state === 'check' || SV.filter === 'recordings' && r.state !== 'checked' ? r.state === 'check' ? 'check' : 'clips' : 'clips';
  svView('list'); showScreen('transcripts');
  const el = document.querySelector('#svRows .on'); if (el) el.scrollIntoView({ block: 'nearest' });
}
// From a video: finds its transcript, or offers to make one. out: where it is, if that's known.
async function openChecker(path, out) {
  if (!out) { try { out = (await api('/api/said/find', { clip: path })).out; } catch (e) { flash(e.message, 'err'); return; } }
  if (!out) { toast('That video has no transcript yet.', { action: 'Transcribe…', onAction: () => openTranscribe([path]) }); return; }
  await pollSaid();
  openTranscript(out);
}

// ---------- keeping up to date ----------
async function pollSaid() {
  let v; try { v = await api('/api/said/list'); } catch (e) { return; }
  const sig = JSON.stringify(v), had = SV.unread;
  SV.items = toArr(v.items); SV.names = toArr(v.names); SV.unread = v.unread; SV.loaded = true; SV.server = v.server || null;
  if (sig !== SV.sig) { SV.sig = sig; if (svSearching() && had) svSearch(0); svRender(); }
}
function pollSaidSoon(ms) {
  clearTimeout(SV.timer);
  SV.timer = setTimeout(async () => { if (UI.screen !== 'transcripts') return; await pollSaid(); pollSaidSoon(SV.unread ? 700 : 1500); }, ms);
}
function svSearch(ms) {
  clearTimeout(SV.wait);
  const seq = ++SV.seq;
  if (!svSearching()) { SV.hits = null; svRender(); return; }
  SV.wait = setTimeout(async () => {
    let r; try { r = await api('/api/said/search', { q: SV.q, kind: SV.kind, who: SV.who }); } catch (e) { flash(e.message, 'err'); return; }
    if (seq !== SV.seq) return;
    SV.hits = toArr(r.hits); SV.found = { clips: r.clips, recordings: r.recordings }; SV.unread = r.unread; if (r.server) SV.server = r.server;
    svRender();
  }, ms);
}
function svQuery() {
  const was = CK.find;
  SV.q = $('#svQ').value; CK.find = SV.q.trim();
  if (SV.view !== 'list') svView('list');
  if (was !== CK.find && CK.out && CK.edit < 0) renderChecker();
  svSearch(180); svRender();
}
$('#svQ').addEventListener('input', svQuery);
$('#svQ').addEventListener('keydown', e => {
  if (e.key === 'Escape' && $('#svQ').value) { e.preventDefault(); e.stopPropagation(); $('#svQ').value = ''; SV.who = ''; svQuery(); }
  else if (e.key === 'ArrowDown' || e.key === 'Enter') { const b = document.querySelector('#svRows button'); if (b) { e.preventDefault(); b.focus(); if (e.key === 'Enter') b.click(); } }
});
// "Find their lines", from Voices
function svFind(name) { $('#svQ').value = SV.q = CK.find = ''; SV.who = name; SV.kind = ''; SV.hits = null; svView('list'); svSearch(0); }

// ---------- the transcribe queue, kept inside the Transcripts section ----------
function renderTrQueue() {
  const box = $('#trQueue');
  if (!box) return;
  const v = TR.view || {}, wh = v.whisper || {};
  const active = toArr(TR.jobs).filter(trActive);
  const installing = !!wh.installing;
  box.classList.toggle('hidden', !active.length && !installing);
  if (!active.length && !installing) return;
  const working = active.filter(j => j.state === 'working').length;
  $('#trqSum').textContent = [installing ? 'setting up Whisper' : '', working ? `${working} transcribing` : '', active.length - working ? `${active.length - working} waiting` : ''].filter(Boolean).join(' · ');
  const pct = p => Math.max(0, Math.min(100, Math.round((p || 0) * 100)));
  const install = installing ? `<div class="trqitem working"><div class="trqtop"><b>Installing Whisper</b><span>${esc(wh.phase || 'Getting ready')}${wh.progress >= 0 ? ` · ${pct(wh.progress)}%` : ''}</span></div><div class="bar"><div style="width:${pct(wh.progress)}%"></div></div></div>` : '';
  const items = active.map(j => {
    const isWork = j.state === 'working', n = pct(j.progress);
    const sub = isWork ? `${j.phase || 'Transcribing'} · ${n}%` : trWaits(j);
    const canNow = !isWork && !j.now && v.ready;
    return `<div class="trqitem${isWork ? ' working' : ''}"${j.out ? ` data-qout="${esc(j.out)}" tabindex="0" role="button"` : ''} data-qid="${esc(j.id)}" title="${esc(j.name || '')}">` +
      `<div class="trqtop"><b>${esc(svStem(j.name || 'Transcript'))}</b><span>${esc(sub)}</span></div>` +
      (isWork ? `<div class="bar"><div style="width:${n}%"></div></div>` : '') +
      `<div class="trqacts">${canNow ? `<button data-qact="now" data-qid="${esc(j.id)}" title="Start this one now">Transcribe now</button>` : ''}<button data-qact="cancel" data-qid="${esc(j.id)}" title="Cancel this one">Cancel</button></div></div>`;
  }).join('');
  svFill('#trqItems', install + items);
}
function trQueueOpen(item) {
  const out = item.dataset.qout; if (!out) return;
  if (SV.view !== 'list') svView('list');
  const row = svAllRows().find(r => svSame(r.out, out));
  const visible = !svSearching() && svRows().some(r => svSame(r.out, out));
  if (!visible) {
    SV.kind = ''; SV.q = ''; SV.who = ''; $('#svQ').value = '';
    SV.filter = row && row.whole ? 'recordings' : 'check';
    svRender();
  }
  svSelect(out);
}
$('#trQueue').addEventListener('click', e => {
  const b = e.target.closest('[data-qact]');
  if (b) {
    e.stopPropagation();
    const act = b.dataset.qact, id = b.dataset.qid;
    if (act === 'now') trAction(id, 'now');
    else if (act === 'cancel') trAction(id, 'cancel');
    b.blur();
    return;
  }
  const it = e.target.closest('.trqitem[data-qout]'); if (it) trQueueOpen(it);
});
$('#trQueue').addEventListener('keydown', e => {
  if (e.key !== 'Enter' && e.key !== ' ') return;
  const it = e.target.closest('.trqitem[data-qout]'); if (!it || e.target.closest('button')) return;
  e.preventDefault(); trQueueOpen(it);
});

// ---------- buttons ----------
function svView(view) {
  SV.view = view;
  if (view === 'voices') mpStop(); else voStop();
  const voices = view === 'voices';
  $('#transcripts').classList.toggle('voview', voices);
  $('#trTitle').textContent = voices ? 'Voices' : 'Transcripts';
  $('#trSub').textContent = voices ? 'Name new speakers and look after the people in your transcripts' : 'Read, check and search what was said';
  if (UI.screen === 'transcripts') {
    $('#tabTr').classList.toggle('active', view === 'list');
    $('#tabVo').classList.toggle('active', view === 'voices');
  }
  $('#svMain').classList.toggle('hidden', view !== 'list'); $('#voList').classList.toggle('hidden', view !== 'voices');
  if (view === 'voices') { VO.only = ''; renderVoices(); pollVoicesSoon(0); } else svRender();
}
$('#svFilter').addEventListener('click', e => {
  const b = e.target.closest('button'); if (!b) return;
  if (b.dataset.kind !== undefined) { SV.kind = b.dataset.kind; svSearch(0); }
  else { SV.filter = b.dataset.filter; const rows = svRows(); if (rows.length && !rows.some(r => svSame(r.out, SV.sel))) { svSelect(rows[0].out); return; } }
  svRender();
});
$('#svWho').addEventListener('click', e => { const b = e.target.closest('button'); if (b) { SV.who = b.dataset.who; svSearch(0); svRender(); } });
$('#svRows').addEventListener('click', e => {
  const ea = e.target.closest('[data-svempty]');
  if (ea) {
    const a = ea.dataset.svempty;
    if (a === 'clips') { SV.filter = 'clips'; svRender(); }
    else if (a === 'add') { ea.blur(); $('#svAdd').click(); }
    else if (a === 'clear') { $('#svQ').value = ''; SV.q = ''; SV.who = ''; SV.kind = ''; CK.find = ''; svQuery(); }
    return;
  }
  const b = e.target.closest('button'); if (!b) return;
  if (b.dataset.out) { svSelect(b.dataset.out); return; }
  const h = SV.hits[+b.dataset.hit]; if (h) svSelect(h.out, { at: h.start, role: h.role });
});
$('#svRows').addEventListener('contextmenu', e => {
  const b = e.target.closest('[data-out]'); if (!b) return;
  e.preventDefault();
  svSelect(b.dataset.out); svMenu(e.clientX, e.clientY);
});
// The list moves on to the next clip after one is checked.
async function svDone() {
  if (CK.edit >= 0) ckEditDone(true);
  await CK.saving;
  const r = svRow(); if (!r || !r.ready || r.whole || r.state === 'checked') return;
  const before = svRows().filter(x => x.state === 'check'), i = before.findIndex(x => svSame(x.out, r.out));
  if (!(await svMark([r.out], true))) return;
  const next = before[i + 1] || before.find(x => !svSame(x.out, r.out));
  if (SV.filter === 'check' && next) svSelect(next.out);
  if (SV.toast) SV.toast.close();
  SV.toast = toast(SV.filter === 'check' && next ? 'Checked. Here\'s the next one.' : SV.filter === 'check' ? 'Checked. That was the last one.' : 'Marked as checked.', { kind: 'ok', action: 'Undo', onAction: async () => { if (await svMark([r.out], false)) svSelect(r.out); } });
}
async function svMark(outs, checked) {
  try { await api('/api/said/mark', { outs, checked }); } catch (e) { flash(e.message, 'err'); return false; }
  await pollSaid(); pollTranscriptsSoon(0);
  return true;
}
async function svCut() {
  const path = CK.video, t = mpv.currentTime; if (!path) return;
  mpStop();
  await openFile(path);
  if (!S.file || S.file.path !== path || !S.duration) return;
  const go = () => { seek(t); const d = Math.min(120, S.duration); setView(t - d / 2, d); };
  if (video.readyState >= 1) go(); else video.addEventListener('loadedmetadata', () => { if (S.file && S.file.path === path) go(); }, { once: true });
}
const SV_ACTIONS = {
  done: svDone, cut: svCut, setup: () => openSettings('transcripts'),
  more: (r, b) => { const q = b.getBoundingClientRect(); svMenu(q.right - 230, q.bottom + 4); },
  cancel: r => trAction(r.job.id, 'cancel'), now: r => trAction(r.job.id, 'now'), retry: r => trAction(r.job.id, 'retry'), voicesAgain: r => trAction(r.job.id, 'voices'),
  remove: async r => {
    if (r.job.soundOnly && !(await confirmBox('Remove this item?', 'The clip is only in Immich, so its sound is deleted and it can\'t be transcribed here afterwards.', 'Remove'))) return;
    trAction(r.job.id, 'remove');
  },
};
for (const s of ['#svHead', '#svWait']) $(s).addEventListener('click', e => { const b = e.target.closest('[data-sv]'), r = b && svRow(); if (r) { b.blur(); SV_ACTIONS[b.dataset.sv](r, b); } });
async function saveCaptionSrt(r) {
  try {
    const res = await api('/api/tr/caption', { out: r.out });
    if (!res || res.canceled) return;
    const name = String(res.path || '').split(/[\\/]/).pop();
    toast(`Captions saved: <b>${esc(name)}</b>`, { kind: 'ok', action: 'Show', onAction: () => api('/api/reveal', { path: res.path }).catch(() => {}) });
  } catch (e) { flash(e.message, 'err'); }
}
async function immichDownload(r) {
  const key = (r.item && r.item.immich) || (svSame(CK.out, r.out) && CK.immich) || '';
  try {
    const res = await withDownloadProgress(key, r.name || 'video', () => api('/api/said/immich-download', { out: r.out }));
    if (!res || res.canceled) return;
    const name = String(res.path || '').split(/[\\/]/).pop();
    toast(`Saved <b>${esc(name)}</b>, opening it in the editor`, { kind: 'ok' });
    mpStop();
    await openFile(res.path);
  } catch (e) { downloadError(e); }
}
async function unlinkTranscriptFromImmich(r) {
  try {
    await api('/api/said/immich-unlink', { out: r.out });
    await pollSaid();
    if (svSame(CK.out, r.out)) { CK.out = ''; await ckOpen(r.out); }
    toast('Unlinked from Immich.', { kind: 'ok' });
  } catch (e) { flash(e.message, 'err'); }
}
async function linkTranscriptToImmich(r) {
  let res; try { res = await api('/api/said/immich-find', { out: r.out }); } catch (e) { flash(e.message, 'err'); return; }
  const list = toArr(res.candidates);
  if (!list.length) { flash(`No video named "${res.name || '?'}" was found in Immich.`); return; }
  openMenu(Math.max(8, Math.round(innerWidth / 2 - 190)), 120, [{ head: `Video for ${r.name}` }, ...list.map(c => {
    const dt = c.date ? fmtDate(c.date) : '';
    return { icon: '&#9654;', label: `${c.name}${dt ? ' · ' + dt : ''}${c.duration ? ' · ' + fmt(c.duration, 0) : ''}`, run: async () => {
      try {
        await api('/api/said/immich-link', { out: r.out, asset: c.id, name: c.name });
        toast('Linked to Immich.', { kind: 'ok' });
        await pollSaid();
        if (svSame(CK.out, r.out)) { CK.out = ''; await ckOpen(r.out); }
      } catch (e) { flash(e.message, 'err'); }
    } };
  })]);
}
function svMenu(x, y) {
  const r = svRow(); if (!r) return;
  const { job: j, item } = r, path = svSame(CK.out, r.out) && CK.video, remote = svSame(CK.out, r.out) && CK.immich;
  const linked = (item && item.immich) || remote || '';
  const active = j && trActive(j), items = [{ head: r.name }];
  if (path) items.push({ icon: '&#9998;', label: 'Open in the editor', run: () => { mpStop(); openFile(path); } });
  if (remote) items.push({ icon: '&#8681;', label: 'Download from Immich to edit…', run: () => immichDownload(r) });
  if (remote) items.push({ icon: '&#8599;', label: 'Open in Immich', run: () => openInImmich(linked) });
  if (item && !linked && !path) items.push({ icon: '&#9729;', label: 'Link to Immich…', run: () => linkTranscriptToImmich(r) });
  if (item && linked && !path) {
    items.push({ icon: '&#9729;', label: 'Change Immich link…', run: () => linkTranscriptToImmich(r) });
    items.push({ icon: '&#10005;', label: 'Unlink from Immich', run: () => unlinkTranscriptFromImmich(r) });
  }
  if (item && !active && (j && j.canRedo || path)) items.push({ icon: '&#8635;', label: 'Transcribe again…', run: () => j && j.canRedo ? trRedo(j) : openTranscribe([path]) });
  if (item) items.push({ icon: '&#8681;', label: 'Download as zip…', run: () => saveTranscriptZip('', r.out) });
  if (item && !active) items.push({ icon: '&#8681;', label: 'Save caption SRT (DaVinci Resolve)…', run: () => saveCaptionSrt(r) });
  if (path) items.push({ icon: '&#128193;', label: 'Show the video in its folder', run: () => api('/api/reveal', { path }).catch(() => {}) });
  if (j && j.file) items.push({ icon: '&#128193;', label: 'Show the transcript in its folder', run: () => api('/api/reveal', { path: j.file }).catch(() => {}) });
  if (item && !r.whole) items.push(item.toCheck ? { icon: '&#10003;', label: 'Mark as checked', run: svDone } : { icon: '&#9675;', label: 'Put it under To check', run: () => svMark([r.out], false) });
  if (active) items.push('sep', ...(j.state === 'waiting' && !j.now ? [{ icon: '&#9654;', label: 'Transcribe now', run: () => SV_ACTIONS.now(r) }] : []), { icon: '&#10005;', label: 'Cancel transcribing', run: () => SV_ACTIONS.cancel(r) });
  else if (!item) items.push('sep', { icon: '&#8635;', label: 'Try again', run: () => SV_ACTIONS.retry(r) }, { icon: '&#128465;', label: 'Remove from the list', run: () => SV_ACTIONS.remove(r) });
  if (item && !active) items.push('sep', { icon: '&#128465;', label: 'Delete transcript…', danger: true, run: async () => {
    const lost = item.corrected ? ' Your corrections and the names you gave go with it.' : '';
    if (!(await confirmBox('Delete this transcript?', `The transcript of <b>${esc(r.name)}</b> goes to the Recycle Bin.${lost} The video itself is not touched.`, 'Delete transcript'))) return;
    let deleted;
    try { deleted = await api('/api/said/delete', { out: r.out }); } catch (e) { flash(e.message, 'err'); return; }
    if (svSame(CK.out, r.out)) ckOpen('');
    if (svSame(SV.sel, r.out)) SV.sel = '';
    if (svSearching()) svSearch(0);
    await pollTranscripts(); await pollSaid();
    if (deleted && deleted.undo) toast('Transcript deleted.', { kind: 'ok', action: 'Undo', onAction: async () => {
      try { await api('/api/said/restore', { out: r.out }); } catch (e) { flash(e.message, 'err'); return; }
      await pollTranscripts(); await pollSaid();
    } });
  } });
  openMenu(x, y, items);
}
$('#svAdd').onclick = e => {
  const q = e.currentTarget.getBoundingClientRect();
  openMenu(q.left, q.bottom + 4, [{ icon: '&#9635;', label: 'Choose videos…', run: () => trPick('files') }, { icon: '&#128193;', label: 'A whole folder…', run: () => trPick('folder') }]);
};
$('#svAll').onclick = e => {
  const q = e.currentTarget.getBoundingClientRect(), waiting = TR.jobs.filter(j => j.state === 'waiting'), bad = TR.jobs.filter(j => j.noVoices).length;
  const unsure = svUnsureClips(), lines = unsure.reduce((n, r) => n + svUnsure(r), 0);
  const check = svAllRows().filter(r => !r.whole && r.state === 'check').map(r => r.out);
  openMenu(q.right - 260, q.bottom + 4, [
    { icon: '&#9654;', label: 'Transcribe everything now', disabled: !waiting.some(j => !j.now), run: () => trAction('', 'nowAll') },
    { icon: '&#10005;', label: 'Cancel everything waiting', disabled: !waiting.length, run: () => trAction('', 'cancelAll') },
    { icon: '&#8635;', label: `Find speakers again${bad ? ` (${bad})` : ''}`, disabled: !bad, run: () => trAction('', 'voicesAll') },
    'sep',
    { icon: '?', label: `Quick label unsure lines${lines ? ` (${lines} in ${unsure.length} ${unsure.length === 1 ? 'clip' : 'clips'})` : ''}`, disabled: !lines, run: () => qfFrom(unsure[0].out) },
    { icon: '&#10003;', label: `Mark all as checked${check.length ? ` (${check.length})` : ''}`, disabled: !check.length, run: async () => { if (await svMark(check, true)) toast(`Marked ${check.length} as checked.`, { kind: 'ok', action: 'Undo', onAction: () => svMark(check, false) }); } },
  ]);
};
$('#svSettings').onclick = () => {
  openSettings('transcripts');
  if (SV.view === 'voices') setTimeout(() => { const el = $('#voOn'); if (el) el.scrollIntoView({ block: 'center' }); }, 80);
};

// ---------- coming and going ----------
function svScreen(name, changed) {
  if (name === 'editor') ewLoad();
  if (name === 'transcripts') {
    if (CS.open) { SV.sel = CS.out; csClose(); }
    if (!video.paused) video.pause();
    svView(SV.view); renderTrQueue(); pollSaidSoon(0); pollTranscriptsSoon(0);
  } else if (changed && !CS.open) { if (CK.edit >= 0) ckEditDone(true); mpStop(); voStop(); }
}
