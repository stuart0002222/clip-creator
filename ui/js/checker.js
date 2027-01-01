// Clip Creator: The lines of a transcript: hearing them, correcting the words, and who said them.
// (The files in this folder are loaded in order and share one scope; see index.html.)
// There's one of these, and one small player. They're on the Transcripts screen, and move into the
// check step after an export (checkstep.js) while that's open.

'use strict';

// out: where the transcript is. whole: a whole recording, which is only read. lines: both tracks, by time.
// sel: the selected line, as a number in lines. picked: the ticked lines (their keys). ask: what's
// being asked under a line: { key, who: true } or { key, word }. show: '' = every line, 'who' = the
// ones nobody could put a name to, 'words' = the ones with highlighted words.
const CK = { out: '', whole: false, tracks: [], lines: [], sel: -1, now: -1, edit: -1, picked: new Set(), lastPick: '', ask: null, show: '',
             undo: [], saving: Promise.resolve(), seq: 0, loaded: false, find: '', offered: new Set() };
const CK_ROLES = { mic: 'Mic', discord: 'Voice chat' };
const CK_LOW = 0.5;   // Whisper less sure than this = doubtful
const CK_COLORS = ['#7FD1FF', '#FFB07F', '#8FE3A5', '#FF9CCB', '#E8D26F', '#B7A8FF', '#6FE0D2', '#F39B9B', '#C5D97A'];
const CK_SVG = {
  edit: '<path d="M4 20h4L19 9l-4-4L4 16ZM13 7l4 4"/>', del: ICONS.x, down: '<path d="m6 9 6 6 6-6"/>', tick: '<path d="m5 12 5 5L20 7"/>',
  revert: '<path d="M9 14 4 9l5-5"/><path d="M4 9h11a5 5 0 0 1 0 10h-4"/>',
};
const ckSvg = (n, size = 14) => `<svg class="i" width="${size}" height="${size}" viewBox="0 0 24 24" aria-hidden="true">${CK_SVG[n]}</svg>`;
const ckFriends = () => toArr(trSet().friends);
const ckTrack = role => CK.tracks.find(t => t.role === role);
const ckText = l => l.now ? l.now.text : l.text;
const ckDone = l => !l.now || l.now.checked;   // listened to, corrected or taken out
const ckKey = l => l.role + ':' + l.line;
const ckAt = key => CK.lines.findIndex(l => ckKey(l) === key);
const ckName = l => l.now && l.now.speaker && l.now.speaker !== 'unsure' ? l.now.speaker : '';
const ckCanName = l => !CK.whole && l.role === 'discord' && !!l.now;
// A voice chat line without a name. Once you've said you can't tell either, it isn't asked about again.
const ckSettled = l => !!l.correction && (l.correction.speaker === '' || l.correction.speaker === 'unsure');
const ckUnsure = l => ckCanName(l) && !ckName(l) && !ckSettled(l);
// Is this line in the list now? The one that's being worked on always is.
const ckShown = (l, k) => !CK.show || k === CK.edit || !!CK.ask && CK.ask.key === ckKey(l) || (CK.show === 'who' ? ckUnsure(l) : ckDoubtful(l));
function ckColor(name) {
  const i = ckFriends().indexOf(name);
  return CK_COLORS[(i >= 0 ? i : [...name].reduce((a, c) => a + c.charCodeAt(0), 0)) % CK_COLORS.length];
}

// ---------- doubtful words ----------
// l.differs: the stretches where Parakeet heard something else, { from, to, heard }. from = to means
// it heard something extra before that word, which shows on the word before it.
const ckMarked = (d, i) => d.to > d.from ? i >= d.from && i < d.to : i === Math.max(0, d.from - 1);
const ckStretch = (l, i) => toArr(l.differs).find(d => ckMarked(d, i));
const ckSaid = (l, d) => l.now.words.slice(d.from, d.to).map(w => w.word).join(' ');
const ckOdd = w => !w.fine && (w.possibly_invented || w.timing_suspect || w.confidence < CK_LOW);
// What there is to say about a word, or null: { from, to, why, heard }. heard: what to put there
// instead ('' = take it out), undefined = nothing to suggest.
function ckDoubt(l, i) {
  if (CK.whole || ckDone(l)) return null;
  const w = l.now.words[i], d = ckStretch(l, i), made = x => x && x.possibly_invented && !x.fine;
  if (d) return { ...d, why: made(w) && !d.heard ? 'There\'s almost no sound here, so nobody may have said this.' : !d.heard ? 'The second opinion heard nothing here.'
    : d.to > d.from ? `The second opinion heard “${d.heard}”.` : `The second opinion also heard “${d.heard}” ${d.from ? 'after' : 'before'} this word.` };
  if (!ckOdd(w)) return null;
  if (made(w)) {
    let from = i, to = i + 1;
    while (made(l.now.words[from - 1]) && !ckStretch(l, from - 1)) from--;
    while (made(l.now.words[to]) && !ckStretch(l, to)) to++;
    return { from, to, heard: '', why: 'There\'s almost no sound here, so nobody may have said this.' };
  }
  return { from: i, to: i + 1, why: w.confidence < CK_LOW ? 'This was hard to hear.' : 'Nobody speaks at this moment, so the word may be in the wrong place.' };
}
// The app counts the same way for the list (doubts in checker.rs).
function ckCount() {
  let n = 0;
  for (const l of CK.lines) if (!CK.whole && !ckDone(l)) n += toArr(l.differs).length + l.now.words.filter((w, i) => ckOdd(w) && !ckStretch(l, i)).length;
  return n;
}
const ckDoubtful = l => !CK.whole && !ckDone(l) && l.now.words.some((w, i) => ckDoubt(l, i));
const ckWordsText = n => `${n} ${n === 1 ? 'word' : 'words'}`;

// The line's text with that stretch swapped. The rest of it stays exactly as it's written.
function ckSwapped(l, d) {
  const text = l.now.text, at = [];
  let k = 0;
  for (const w of l.now.words) { const a = Math.max(k, text.indexOf(w.word, k)); k = a + w.word.length; at.push([a, k]); }
  const a = d.from < at.length ? at[d.from][0] : text.length, b = d.to > d.from ? at[d.to - 1][1] : a;
  // a word added at the end of the line goes before its full stop
  const stop = d.to === d.from && d.from === at.length && /[.?!…]+$/.exec(text.trim());
  if (stop) return `${text.trim().slice(0, stop.index)} ${/[.?!…]$/.test(d.heard) ? d.heard : d.heard + stop[0]}`;
  return `${text.slice(0, a)}${d.to > d.from ? d.heard : ` ${d.heard} `}${text.slice(b)}`.split(/\s+/).filter(Boolean).join(' ');
}
// Uses what was suggested for a word (or takes it out). An earlier change may still be on its way,
// and could be in the same line, so the word is looked up again.
async function ckFix(key, word, keep) {
  const l = CK.lines[ckAt(key)], d = l && l.now && ckDoubt(l, word); if (!d) return;
  const out = CK.out, was = ckSaid(l, d), t = l.now.words[word].start;
  CK.ask = null;
  await CK.saving;
  const now = CK.out === out && CK.lines[ckAt(key)];
  const i = now && now.now ? now.now.words.findIndex(w => Math.abs(w.start - t) < 0.001) : -1, same = i >= 0 && ckDoubt(now, i);
  if (!same || ckSaid(now, same) !== was) { renderChecker(); return; }
  const c = ckCorrection(now);
  if (keep) {
    const words = same.to > same.from ? now.now.words.slice(same.from, same.to) : [now.now.words[i]];
    ckSave([{ ...c, fine: [...toArr(c.fine), ...words.map(w => w.start)] }]);
    return;
  }
  const text = ckSwapped(now, same);
  ckSave([text ? { ...c, text, partly: true, checked: false } : { ...c, text: undefined, removed: true, checked: false }]);
}

// ---------- loading ----------
// Shows a transcript in the place that's showing now. o.at, o.role: a line to go to.
async function ckOpen(out, o = {}) {
  if (CK.edit >= 0) ckEditDone(true);
  const seq = ++CK.seq, same = out === CK.out && CK.loaded;
  if (!same) {
    Object.assign(CK, { out, whole: false, loaded: false, tracks: [], lines: [], sel: -1, now: -1, edit: -1, ask: null, undo: [], lastPick: '', show: '', video: '', immich: '' });
    CK.picked.clear(); if (CK.toast) CK.toast.close();   // its Undo was for the other one
    mpLoad('', false); mpNote('');
    $('#ckList').innerHTML = ''; $('#ckList').scrollTop = 0; renderChecker();
    if (!out) return;
    let v; try { v = await api('/api/said/open', { out }); } catch (e) { if (seq === CK.seq) $('#ckList').innerHTML = `<div class="ckempty">${esc(e.message)}</div>`; return; }
    if (seq !== CK.seq) return;
    CK.whole = v.whole; CK.video = v.video || ''; CK.immich = v.immich || '';
    mpLoad(out, !!(v.video || v.immich), v.whole, v.length, v.immich);
    if (v.whole) {
      // only to read, so without the separate words
      CK.lines = toArr(v.lines).map((l, line) => ({ ...l, line, now: { text: l.text, start: l.start, end: l.end, speaker: l.speaker, words: [] } }));
      CK.loaded = true; renderChecker();
    } else { await ckLoad(); if (seq !== CK.seq) return; }
    if (typeof svHead === 'function') svHead();
  }
  if (o.at !== undefined) ckGo(o.at, o.role);
}
async function ckLoad() {
  const out = CK.out;
  if (!out || CK.whole) return;
  let r;
  try { r = await api('/api/tr/check', { clip: '', out }); }
  catch (e) { if (out === CK.out) $('#ckList').innerHTML = `<div class="ckempty">${esc(e.message)}</div>`; return; }
  if (out !== CK.out) return;
  CK.tracks = toArr(r.tracks); CK.loaded = CK.tracks.length > 0;
  ckMerge(); renderChecker();
}
function ckMerge() {
  const at = l => l && ckKey(l), sel = at(CK.lines[CK.sel]), edit = at(CK.lines[CK.edit]);
  CK.lines = CK.tracks.flatMap(t => toArr(t.lines).map(l => ({ ...l, role: t.role })))
    .sort((a, b) => a.start - b.start || a.role.localeCompare(b.role) || a.line - b.line);
  CK.sel = sel ? ckAt(sel) : -1; CK.edit = edit ? ckAt(edit) : -1; CK.now = -1;
}
// to the line that starts then
function ckGo(at, role) {
  let k = -1;
  CK.lines.forEach((l, i) => { if ((!role || l.role === role) && (k < 0 || Math.abs((l.now || l).start - at) < Math.abs((CK.lines[k].now || CK.lines[k]).start - at))) k = i; });
  if (k < 0) return;
  CK.sel = k; if (!ckShown(CK.lines[k], k)) CK.show = '';
  renderChecker();
  const el = ckEl(k); if (el) el.scrollIntoView({ block: 'center' });
  mpSeek(at);
}
const ckJob = () => CK.out ? TR.jobs.find(j => j.out === CK.out && trActive(j)) : null;
// called when the transcript queue changes: a finished transcript shows up by itself
let ckWasBusy = '';
function ckJobs() {
  const j = ckJob(), busy = j ? j.out + (j.second ? 2 : j.voices ? 3 : 1) : '';
  if (CK.out && !CK.whole && CK.edit < 0 && (busy !== ckWasBusy || !CK.lines.length)) ckLoad();
  ckWasBusy = busy;
}

// ---------- drawing ----------
// What's being searched for, as a pattern: the start of each word, and phrases in quotes (see said.rs).
function ckPattern(q) {
  const one = w => [...w.normalize('NFC').toLowerCase()].filter(c => /[\p{L}\p{N}]/u.test(c)).join('[\'’]?');
  const words = s => s.split(/[^\p{L}\p{N}'’]+/u).map(one).filter(Boolean);
  const all = q.split(/["“”]/).flatMap((p, i) => i % 2 ? [words(p).join('[^\\p{L}\\p{N}]+')] : words(p)).filter(Boolean);
  return all.length ? new RegExp(`(?<![\\p{L}\\p{N}])(?:${all.sort((a, b) => b.length - a.length).join('|')})`, 'giu') : null;
}
function ckMark(text, pattern) {
  if (!pattern) return esc(text);
  let h = '', at = 0;
  for (const m of text.matchAll(pattern)) { h += esc(text.slice(at, m.index)) + `<mark>${esc(m[0])}</mark>`; at = m.index + m[0].length; }
  return h + esc(text.slice(at));
}
function ckWords(l, pattern) {
  if (!l.now) return `<span class="ckgone">Taken out: ${esc(l.text)}</span>`;
  if (!l.now.words.length) return ckMark(l.now.text, pattern);
  // the words with what's between them, as in the line's own text
  let at = 0, h = '';
  const text = l.now.text, key = ckKey(l), hits = pattern ? [...text.matchAll(pattern)] : [];
  l.now.words.forEach((w, i) => {
    let k = text.indexOf(w.word, at);
    if (k >= 0) { h += esc(text.slice(at, k)); at = k + w.word.length; } else { h += ' '; k = at; }
    const d = ckDoubt(l, i), hit = hits.some(m => m.index < at && m.index + m[0].length > k), on = CK.ask && CK.ask.key === key && d && CK.ask.word >= d.from && CK.ask.word < Math.max(d.to, d.from + 1);
    h += `<span class="ckw${d ? ' doubt' : ''}${on ? ' on' : ''}${w.corrected ? ' fixed' : ''}${hit ? ' hit' : ''}" data-w="${i}"${d ? ` title="${esc(d.why)} Click for what to do"` : ''}>${esc(w.word)}</span>`;
  });
  return h + esc(text.slice(at));
}
function ckWho(l) {
  if (l.role === 'mic') return '<span class="ckwho me">You</span>';
  if (!l.now) return '';
  const n = ckName(l), sure = l.now.speaker_confidence, unsure = l.now.speaker === 'unsure';
  if (CK.whole) return n ? `<span class="ckwho" style="--c:${ckColor(n)}">${esc(n)}</span>` : '<span class="ckwho me">Unsure</span>';
  const why = l.now.overlap ? 'People talk over each other here' : typeof sure === 'number' ? `Recognised, ${Math.round(sure * 100)}% sure` : '';
  return `<button class="ckwho${n ? '' : ' none'}" data-ck="who"${n ? ` style="--c:${ckColor(n)}"` : ''} title="${why ? why + '. ' : ''}Who said this? (1 / 9)">${n ? esc(n) : unsure ? 'Unsure' : 'Who?'}${ckSvg('down', 12)}</button>${l.now.overlap ? '<span class="ckover" title="People talk over each other here">overlap</span>' : ''}`;
}
// the question under a line, with its answers
function ckAskHTML(l) {
  const a = CK.ask; if (!a || a.key !== ckKey(l) || !l.now) return '';
  const btn = (act, label, main, more) => `<button class="${main ? 'primary' : ''}" data-ans="${act}"${more || ''}>${label}</button>`;
  if (a.who) {
    const was = ckName(l), same = was ? CK.lines.filter(x => ckCanName(x) && ckName(x) === was).length : 0;
    const all = same > 1 ? `<div class="ckall"><span class="muted small">All ${same} lines by ${esc(was)} are</span>${ckFriends().filter(n => n !== was).map(n => btn('all', esc(n), false, ` data-name="${esc(n)}"`)).join('')}</div>` : '';
    return `<div class="ckask"><span class="muted small">Who said this?</span>${ckFriends().map(n => btn('name', `<span class="ckdot" style="background:${ckColor(n)}"></span>${esc(n)}`, n === was, ` data-name="${esc(n)}"`)).join('')}` +
      `${btn('new', '+ New name')}${btn('none', 'Can\'t tell', false, ' title="It stays unsure, and you aren\'t asked about it again"')}${ckFriends().length > (was ? 1 : 0) ? all : ''}</div>`;
  }
  const d = ckDoubt(l, a.word); if (!d) return '';
  const was = ckSaid(l, d), keep = was || ckText(l).split(/\s+/)[a.word];
  const b = [];
  if (d.heard) b.push(btn('fix', was ? `Change to “${esc(d.heard)}”` : `Add “${esc(d.heard)}”`, true));
  else if (d.heard === '') b.push(btn('fix', 'Take it out', true));
  b.push(btn('keep', was ? `Keep “${esc(keep)}”` : 'Leave it as it is', d.heard === undefined), btn('type', 'Type it'));
  return `<div class="ckask"><span class="muted small">${esc(d.why)}</span>${b.join('')}</div>`;
}
function ckLineHTML(l, k, pattern) {
  const c = l.correction, key = ckKey(l), picked = CK.picked.has(key);
  const btn = (act, title) => `<button class="round" data-ck="${act}" title="${title}" aria-label="${title.replace(/ \(.*/, '')}">${ckSvg(act)}</button>`;
  let b = '';
  if (!CK.whole) {
    if (l.now) b += btn('edit', 'Correct the words (Enter)') + btn('del', 'Take this line out (Delete)');
    if (c && (c.text || c.removed)) b += btn('revert', 'Back to what Whisper wrote');
  }
  const tick = CK.whole ? '' : ckCanName(l)
    ? `<button class="cktick${picked ? ' on' : ''}" role="checkbox" aria-checked="${picked}" data-ck="tick" title="Tick lines to name several at once" aria-label="Tick this line">${picked ? ckSvg('tick', 12) : ''}</button>` : '<span class="cktick no"></span>';
  const body = k === CK.edit
    ? `<textarea id="ckEdit" rows="1" spellcheck="true" aria-label="The words of this line">${esc(ckText(l))}</textarea><div class="muted small">Enter saves, Tab goes on to the next line, Esc cancels, Ctrl+Space plays the line.</div>`
    : `<div class="cktext">${ckWords(l, pattern)}</div>`;
  return `<div class="ckline ${l.role}${k === CK.sel ? ' sel' : ''}${picked ? ' picked' : ''}${k === CK.now ? ' now' : ''}${l.now ? '' : ' out'}" data-k="${k}"><div class="ckhead">${tick}` +
    `${ckWho(l)}<button class="cktime" data-ck="play" title="Play this line">${fmt((l.now || l).start, 0)}</button><span class="ckbtns">${b}</span></div>${body}${ckAskHTML(l)}</div>`;
}
function ckEmptyHTML() {
  const j = ckJob();
  if (j) return j.state === 'working' ? `Transcribing, ${Math.round(j.progress * 100)}%. The words show up here by themselves.` : esc(trWaits(j)) + '. The words show up here when it\'s done.';
  if (!CK.out) return '';
  return CK.loaded ? 'Nobody says anything here, as far as Whisper could hear.' : 'There\'s no transcript yet.';
}
// which lines a name goes to: the ticked ones, or else the selected one, or the one that's playing
function ckTargets() {
  if (CK.picked.size) return CK.lines.filter(l => CK.picked.has(ckKey(l)) && ckCanName(l));
  const k = CK.sel >= 0 ? CK.sel : CK.now, l = CK.lines[k];
  return l && ckCanName(l) && ckShown(l, k) ? [l] : [];
}
function renderNames() {
  const box = $('#ckNamesBar'), on = !CK.whole && CK.lines.some(ckCanName);
  box.classList.toggle('hidden', !on);
  if (!on) return;
  const n = CK.picked.size, t = ckTargets();
  const hint = n ? `<b>${n} ${n === 1 ? 'line' : 'lines'} ticked. Who said ${n === 1 ? 'it' : 'them'}?</b> <button class="linkbtn" data-nm="clear">Untick</button>`
    : t.length ? `Who said the line at ${fmt(t[0].now.start, 0)}?` : 'Wrong name? Click a line or tick a few, then press the right name.';
  const h = `<span class="small muted" aria-live="polite">${hint}</span>` + ckFriends().map((f, i) =>
    `<button data-nm="say" data-name="${esc(f)}"><span class="ckdot" style="background:${ckColor(f)}"></span>${esc(f)}${i < 9 ? `<kbd>${i + 1}</kbd>` : ''}</button>`).join('') +
    `<button class="ghost" data-nm="new">+ New name</button>${ckFriends().length ? '<button class="ghost" data-nm="list" title="Change the order or the names in this list">Edit</button>' : ''}`;
  if (box.dataset.html !== h) { box.dataset.html = h; box.innerHTML = h; }
}
// All lines, or only the ones there's still something to do about.
function renderShow() {
  const who = CK.lines.filter(ckUnsure).length, words = CK.lines.filter(ckDoubtful).length;
  const btn = (id, label, n, title) => `<button data-show="${id}" class="${CK.show === id ? 'on' : ''}" aria-pressed="${CK.show === id}" title="${title}">${label}<span class="cnt">${n}</span></button>`;
  const h = !who && !words && !CK.show ? '' : btn('', 'All lines', CK.lines.length, 'Every line') +
    (who || CK.show === 'who' ? btn('who', 'Unsure who', who, 'Only the lines without a name (U)') : '') +
    (words || CK.show === 'words' ? btn('words', 'Doubtful words', words, 'Only the lines with highlighted words') : '');
  svFill('#ckShow', h);
  $('#ckQuick').classList.toggle('hidden', !who);
}
function ckShow(show) {
  if (CK.edit >= 0) ckEditDone(true);
  CK.show = show; CK.ask = null; CK.picked.clear(); CK.lastPick = '';
  const l = CK.lines[CK.sel]; if (l && !ckShown(l, CK.sel)) CK.sel = -1;
  $('#ckList').scrollTop = 0; renderChecker();
}
$('#ckShow').addEventListener('click', e => { const b = e.target.closest('button'); if (b) { b.blur(); ckShow(b.dataset.show); } });
function renderChecker() {
  renderCkVoices(); renderNames();
  const list = $('#ckList'), top = list.scrollTop, pattern = CK.find ? ckPattern(CK.find) : null;
  const bad = CK.tracks.filter(t => t.error).map(t => `<div class="ckempty qerr">${CK_ROLES[t.role]}: ${esc(t.error)}</div>`).join('');
  list.classList.toggle('whole', CK.whole);
  list.innerHTML = bad + (CK.lines.length ? CK.lines.map((l, k) => ckShown(l, k) ? ckLineHTML(l, k, pattern) : '').join('') || '<div class="ckempty">None left in this one.<br><button data-show="">Show all lines</button></div>' : bad ? '' : `<div class="ckempty">${ckEmptyHTML()}</div>`);
  list.scrollTop = top;
  $('#ckUndo').disabled = !CK.undo.length;
  $('#ckTools').classList.toggle('hidden', CK.whole || !CK.lines.length);
  renderShow();
  const n = ckCount();
  $('#ckNext').classList.toggle('hidden', !n);
  ckCounted(n);
  const t = $('#ckEdit');
  if (t) { ckGrow(t); t.focus(); }
  const ask = list.querySelector('.ckask');
  if (ask) ask.closest('.ckline').scrollIntoView({ block: 'nearest' });
}
// tells the place it's in how much is left to look at
function ckCounted(n) { if (typeof svCounted === 'function') { svCounted(n); csCounted(n); } }
const ckGrow = t => { t.style.height = 'auto'; t.style.height = t.scrollHeight + 2 + 'px'; };
const ckEl = k => $(`#ckList .ckline[data-k="${k}"]`);
function ckSelect(k) {
  const was = ckEl(CK.sel); if (was) was.classList.remove('sel');
  CK.sel = k;
  const el = ckEl(k); if (el) { el.classList.add('sel'); el.scrollIntoView({ block: 'nearest' }); }
  renderNames();
}

// ---------- hearing a line ----------
function ckPlay(k, word) {
  const l = CK.lines[k]; if (!l) return;
  const part = l.now || l, from = word === undefined || !part.words || !part.words[word] ? part.start : part.words[word].start;
  mpPlay(from - 0.15, CK.whole ? undefined : part.end + 0.25);
}
// marks the line and the word that's being said
function ckFollow() {
  const t = mpv.currentTime;
  if (!CK.lines.length) return;
  // two people can talk at once: the line being played counts first, then the latest one
  const at = k => { const l = CK.lines[k] && CK.lines[k].now; return !!l && t >= l.start - 0.2 && t <= l.end + 0.25; };
  let k = MP.stopAt !== null && at(CK.sel) ? CK.sel : -1;
  if (k < 0) for (let i = CK.lines.length - 1; i >= 0; i--) if (at(i)) { k = i; break; }
  if (k !== CK.now) {
    const was = ckEl(CK.now); if (was) { was.classList.remove('now'); was.querySelectorAll('.say').forEach(w => w.classList.remove('say')); }
    CK.now = k;
    const el = ckEl(k);
    if (el) { el.classList.add('now'); if (!mpv.paused && CK.edit < 0 && !CK.ask) el.scrollIntoView({ block: 'nearest' }); }
    if (CK.sel < 0) renderNames();
  }
  const el = ckEl(k);
  if (el && CK.lines[k].now) {
    const w = CK.lines[k].now.words.findIndex(x => t >= x.start && t < x.end);
    el.querySelectorAll('.ckw').forEach(x => x.classList.toggle('say', +x.dataset.w === w));
  }
}

// ---------- saving ----------
// changes: whole corrections, each with its role and line. They replace what was there for that line.
const ckCorrection = l => ({ role: l.role, line: l.line, ...(l.correction || {}) });
function ckSave(changes, undoing) {
  if (!changes.length) return CK.saving;
  const out = CK.out;
  const find = c => CK.lines.find(l => l.role === c.role && l.line === c.line);
  CK.saving = CK.saving.then(async () => {
    if (CK.out !== out) return;
    const before = changes.map(c => ckCorrection(find(c)));
    try {
      for (const role of Object.keys(CK_ROLES)) {
        const mine = changes.filter(c => c.role === role);
        if (!mine.length) continue;
        const t = await api('/api/tr/correct', { out, role, version: ckTrack(role).version, changes: mine });
        if (CK.out !== out) return;
        CK.tracks[CK.tracks.findIndex(x => x.role === role)] = t;
      }
      if (undoing) CK.undo.pop(); else CK.undo.push(before);
      ckMerge();
    } catch (e) {
      flash(e.message, 'err');
      if (CK.out === out) await ckLoad();
    }
    // not while a button is held down, or its click would get lost
    while (ckHeld) await sleep(30);
    if (CK.out === out) renderChecker();
  });
  return CK.saving;
}
let ckHeld = false;
document.addEventListener('mousedown', () => { ckHeld = true; }, true);
for (const e of ['mouseup', 'blur', 'dragend']) window.addEventListener(e, () => setTimeout(() => { ckHeld = false; }, 0), true);

const ckRemove = l => ckSave([{ ...ckCorrection(l), removed: true }]);
const ckRevert = l => ckSave([{ ...ckCorrection(l), text: undefined, removed: false, checked: false, partly: false }]);
function ckUndo() { if (CK.undo.length) ckSave(CK.undo[CK.undo.length - 1], true); }
$('#ckUndo').onclick = () => { $('#ckUndo').blur(); ckUndo(); };
// Undo for one step, as long as nothing else was changed after it.
function ckUndoToast(html, step) {
  if (CK.toast) CK.toast.close();
  CK.toast = toast(html, { kind: 'ok', action: 'Undo', onAction: () => {
    if (CK.undo[CK.undo.length - 1] === step) ckUndo();
    else flash('Other changes were made since. Use Undo (Ctrl+Z) to step back.');
  } });
}

// ---------- editing the words ----------
function ckEdit(k) {
  if (CK.whole || !CK.lines[k] || !CK.lines[k].now) return;
  CK.edit = k; CK.ask = null; CK.sel = k; renderChecker();
  const t = $('#ckEdit'); t.setSelectionRange(t.value.length, t.value.length);
  ckEl(k).scrollIntoView({ block: 'nearest' });
}
function ckEditDone(keep) {
  const t = $('#ckEdit'), l = CK.lines[CK.edit];
  CK.edit = -1;
  if (!t || !l) return;
  const text = t.value.split(/\s+/).filter(Boolean).join(' ');
  if (!keep || text === ckText(l)) { setTimeout(async () => { while (ckHeld) await sleep(30); renderChecker(); }, 0); return; }
  ckSave([{ ...ckCorrection(l), text, removed: false, partly: false }]);
}
$('#ckList').addEventListener('input', e => { if (e.target.id === 'ckEdit') ckGrow(e.target); });
$('#ckList').addEventListener('focusout', e => { if (e.target.id === 'ckEdit' && CK.edit >= 0 && document.hasFocus()) ckEditDone(true); });

// ---------- who said it ----------
// list: the lines that get the name ('' = no name)
async function ckSay(name, list = ckTargets()) {
  if (!list.length) { flash('Click a line or tick a few first, then the name. The microphone is always you.'); return; }
  const out = CK.out, change = list.filter(l => name === 'unsure' ? ckName(l) || !ckSettled(l) : (l.now.speaker || '') !== name);
  const last = ckKey(list[list.length - 1]);
  CK.ask = null; CK.picked.clear(); CK.lastPick = '';
  if (!change.length) { renderChecker(); return; }
  const steps = CK.undo.length;
  await ckSave(change.map(l => ({ ...ckCorrection(l), speaker: name })));
  if (CK.out !== out || CK.undo.length <= steps) return;
  if (CK.show) ckNextShown(last);
  const n = change.length;
  ckUndoToast(name === 'unsure' ? `${n === 1 ? 'That line stays' : `${n} lines stay`} unsure, and won\'t be asked about again.` : name ? `${n === 1 ? 'That line is' : `${n} lines are`} <b>${esc(name)}</b> now.` : `${n === 1 ? 'That line has' : `${n} lines have`} no name now.`, CK.undo[CK.undo.length - 1]);
  // once for each name in a clip is enough
  if (name && name !== 'unsure' && !CK.offered.has(out + name)) { CK.offered.add(out + name); voOffer(name, out, change.map(l => l.line)); }
}
// The line just named has left the filtered list: on to the one after it.
function ckNextShown(key) {
  const at = ckAt(key), next = i => CK.lines.findIndex((l, k) => k > i && ckShown(l, k));
  if (at < 0 || ckShown(CK.lines[at], at)) return;
  const k = next(at) >= 0 ? next(at) : next(-1);
  CK.sel = k;
  if (k >= 0) { ckSelect(k); ckPlay(k); } else { mpStop(); renderNames(); }
}
async function ckSetFriends(friends) {
  const names = [...new Set(friends.map(n => n.trim().replace(/\s+/g, ' ')).filter(Boolean))];
  try { cfg.transcripts = await api('/api/tr/settings', { friends: names }); return true; }
  catch (e) { flash(e.message, 'err'); return false; }
}
// Asks for a new name and puts it in the list. '' = canceled.
async function ckNewName() {
  const yes = confirmBox('Add a name', '<input type="text" id="ckName" maxlength="40" autocomplete="off" spellcheck="false" placeholder="A friend\'s name" aria-label="Name">', 'Add');
  const box = $('#ckName');
  setTimeout(() => box.focus(), 20);
  box.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); $('#cfYes').click(); } });
  if (!(await yes)) return '';
  const name = box.value.trim().replace(/\s+/g, ' ');
  return name && await ckSetFriends([...ckFriends(), name]) ? name : '';
}
async function ckAddFriend(list) {
  const lines = (list || ckTargets()).map(ckKey), name = await ckNewName();
  if (!name) return;
  const now = CK.lines.filter(l => lines.includes(ckKey(l)) && ckCanName(l));
  if (now.length) ckSay(name, now); else renderChecker();
}
async function ckEditFriends() {
  const yes = confirmBox('Names to choose from', '<textarea id="ckNames" class="cknames" rows="8" spellcheck="false" aria-label="Names, one per line"></textarea>' +
    '<div class="muted small">One name per line. The first nine get the keys 1 to 9. Lines you\'ve already named keep the name they have.</div>', 'Save');
  const box = $('#ckNames');
  box.value = ckFriends().join('\n');
  setTimeout(() => box.focus(), 20);
  if (await yes && await ckSetFriends(box.value.split('\n'))) renderChecker();
}
$('#ckNamesBar').addEventListener('click', e => {
  const b = e.target.closest('[data-nm]'); if (!b) return;
  b.blur();
  ({ say: () => ckSay(b.dataset.name), new: () => ckAddFriend(), list: ckEditFriends, clear: () => { CK.picked.clear(); renderChecker(); } })[b.dataset.nm]();
});
function ckTick(k, range) {
  const key = ckKey(CK.lines[k]), on = !CK.picked.has(key), from = range && CK.lastPick ? ckAt(CK.lastPick) : k;
  for (let i = Math.min(from < 0 ? k : from, k); i <= Math.max(from, k); i++) {
    const l = CK.lines[i]; if (!ckCanName(l) || !ckShown(l, i)) continue;
    if (on) CK.picked.add(ckKey(l)); else CK.picked.delete(ckKey(l));
  }
  CK.lastPick = key; CK.ask = null;
  renderChecker();
}

// ---------- mouse and keys ----------
$('#ckList').addEventListener('click', e => {
  if (e.target.id === 'ckEdit') return;
  if (e.target.closest('[data-show]')) { ckShow(''); return; }
  const el = e.target.closest('.ckline'); if (!el) return;
  const k = +el.dataset.k, l = CK.lines[k], key = ckKey(l), b = e.target.closest('[data-ck]'), a = e.target.closest('[data-ans]');
  if (a) {
    const ask = CK.ask, name = a.dataset.name;
    ({
      name: () => ckSay(name, [l]), new: () => ckAddFriend([l]), none: () => ckSay('unsure', [l]),
      all: () => ckSay(name, CK.lines.filter(x => ckCanName(x) && ckName(x) === ckName(l))),
      fix: () => ckFix(key, ask.word), keep: () => ckFix(key, ask.word, true), type: () => ckEdit(k),
    })[a.dataset.ans]();
    return;
  }
  if (!b && getSelection().toString()) return;   // text was selected, to copy it
  if (e.shiftKey && ckCanName(l) && !e.target.closest('.ckbtns')) { ckTick(k, true); return; }
  if (b && b.dataset.ck === 'tick') { ckTick(k, false); return; }
  const w = e.target.closest('.ckw'), word = w && +w.dataset.w;
  if (w && ckDoubt(l, word)) {
    const same = CK.ask && CK.ask.key === key && CK.ask.word === word;
    CK.ask = same ? null : { key, word }; CK.sel = k; renderChecker();
    if (!same) ckPlay(k);
    return;
  }
  if (b && b.dataset.ck === 'who') { CK.ask = CK.ask && CK.ask.key === key && CK.ask.who ? null : { key, who: true }; CK.sel = k; renderChecker(); return; }
  if (CK.ask) { CK.ask = null; CK.sel = k; renderChecker(); } else ckSelect(k);
  if (!b || b.dataset.ck === 'play') { ckPlay(k, w ? word : undefined); return; }
  ({ edit: () => ckEdit(k), del: () => ckRemove(l), revert: () => ckRevert(l) })[b.dataset.ck]();
});
$('#ckList').addEventListener('mousedown', e => { if (e.shiftKey && e.target.id !== 'ckEdit') e.preventDefault(); });
$('#ckList').addEventListener('dblclick', e => { const el = e.target.closest('.ckline'); if (el && !CK.whole && !e.target.closest('button, textarea, .doubt')) { getSelection().removeAllRanges(); ckEdit(+el.dataset.k); } });
$('#ckNext').onclick = () => { $('#ckNext').blur(); ckNextDoubt(); };

function ckStep(dir) {
  if (!CK.lines.length) return;
  const at = CK.sel >= 0 ? CK.sel : dir > 0 ? CK.lines.findIndex(l => l.end > mpv.currentTime) - 1 : CK.lines.length;
  let k = clamp(at + dir, 0, CK.lines.length - 1);
  while (CK.lines[k] && !ckShown(CK.lines[k], k)) k += dir;
  if (!CK.lines[k]) return;
  if (k !== CK.sel) { if (CK.ask) { CK.ask = null; CK.sel = k; renderChecker(); } ckSelect(k); ckPlay(k); }
}
// the next highlighted word, with its question open
function ckNextDoubt() {
  const all = [];
  CK.lines.forEach((l, k) => { if (l.now) l.now.words.forEach((w, i) => { const d = ckDoubt(l, i); if (d && (d.to > d.from ? i === d.from : true)) all.push([k, i]); }); });
  if (!all.length) { flash('Nothing left to look at.', 'ok'); return; }
  const at = CK.ask && !CK.ask.who ? [ckAt(CK.ask.key), CK.ask.word] : [CK.sel, -1];
  const [k, i] = all.find(x => x[0] > at[0] || (x[0] === at[0] && x[1] > at[1])) || all[0];
  CK.ask = { key: ckKey(CK.lines[k]), word: i }; CK.sel = k; renderChecker();
  ckEl(k).scrollIntoView({ block: 'nearest' });
  ckPlay(k);
}
const CK_KEYS = [
  ['Click', 'Hear a line, or from a word in it on'], ['Space', 'Play or pause'], ['↑ ↓', 'Previous or next line'], ['D', 'Next highlighted word'], ['Enter', 'Correct the words, or use what\'s suggested'],
  ['1 to 9', 'Who said it: the ticked lines, or else the selected one'], ['U', 'Only the lines without a name, or all of them'], ['Q', 'Quick label: go through the lines without a name'], ['T', 'Tick or untick a line'], ['Shift+Click', 'Tick several lines'], ['Delete', 'Take the line out'], ['Ctrl+Enter', 'Mark as checked'], ['Ctrl+Z', 'Undo'],
];
// Do the keys go to the lines now? In the check step's window always, in its side panel after a click in it.
function ckHasKeys() {
  if (capturingAction || isFs() || !$('#cmenu').classList.contains('hidden')) return false;
  if ([...document.querySelectorAll('.modal:not(.hidden)')].some(m => m.id !== 'checkStep')) return false;
  if (CS.open) return CS.mode === 'window' || CS.keys;
  return UI.screen === 'transcripts' && SV.view === 'list' && !!CK.out;
}
document.addEventListener('keydown', e => {
  if (!ckHasKeys()) return;
  const mine = () => { e.preventDefault(); e.stopImmediatePropagation(); };
  const combo = comboFromEvent(e), k = CK.sel, l = CK.lines[k] && ckShown(CK.lines[k], k) ? CK.lines[k] : undefined;
  if (e.target.id === 'ckEdit') {
    if (e.isComposing) return;
    if (combo === 'Enter' || combo === 'NumpadEnter') { mine(); ckEditDone(true); }
    else if (combo === 'Escape') { mine(); ckEditDone(false); }
    else if (combo === 'Ctrl+Space') { mine(); ckPlay(CK.edit); }
    else if (combo === 'Tab') {
      mine();
      const next = CK.lines.findIndex((x, i) => i > CK.edit && x.now && ckShown(x, i)), key = next >= 0 ? ckKey(CK.lines[next]) : '';
      ckEditDone(true);
      CK.saving.then(() => { const n = key ? ckAt(key) : -1; if (n >= 0) { ckEdit(n); ckPlay(n); } });
    }
    return;
  }
  if (e.target.matches('input:not([type=checkbox]):not([type=range]), textarea, select') || !combo) return;
  const digit = /^(?:Numpad)?([1-9])$/.exec(combo), enter = combo === 'Enter' || combo === 'NumpadEnter', edit = !CK.whole;
  const onButton = e.target.matches('button, summary') && (enter || combo === 'Space');
  const inPanel = CS.open && !combo.startsWith('Ctrl');   // the editor behind it doesn't get these keys
  if (onButton) { if (inPanel) e.stopImmediatePropagation(); return; }
  if (combo === 'Space') { mine(); if (!e.repeat) mpToggle(); }
  else if (combo === 'ArrowDown') { mine(); ckStep(1); }
  else if (combo === 'ArrowUp') { mine(); ckStep(-1); }
  else if (combo === 'ArrowLeft') { mine(); mpSeek(mpv.currentTime - (CK.whole ? 5 : 1)); }
  else if (combo === 'ArrowRight') { mine(); mpSeek(mpv.currentTime + (CK.whole ? 5 : 1)); }
  else if (combo === 'Escape' && (CK.ask || CK.picked.size || k >= 0)) { mine(); if (CK.ask) CK.ask = null; else if (CK.picked.size) CK.picked.clear(); else CK.sel = -1; renderChecker(); }
  else if (combo === 'Escape' && CS.open) { mine(); csLater(); }
  else if (!edit) return;
  else if (combo === 'Ctrl+Enter') { mine(); if (!e.repeat) { if (CS.open) csDone(); else svDone(); } }
  else if (combo === 'D') { mine(); if (!e.repeat) ckNextDoubt(); }
  else if (combo === 'U') { mine(); if (!e.repeat && (CK.show === 'who' || CK.lines.some(ckUnsure))) ckShow(CK.show === 'who' ? '' : 'who'); }
  else if (combo === 'Q') { mine(); if (!e.repeat) qfOpen(); }
  else if (combo === 'Ctrl+Z') { mine(); if (!e.repeat) ckUndo(); }
  else if (enter && CK.ask && !CK.ask.who) { mine(); const b = document.querySelector('#ckList .ckask .primary'); if (b) b.click(); }
  else if (l && enter) { mine(); ckEdit(k); }
  else if (l && combo === 'T' && ckCanName(l)) { mine(); ckTick(k, false); }
  else if (l && combo === 'Delete') { mine(); if (!e.repeat) ckRemove(l); }
  else if (digit && CK.lines.length) { mine(); const n = ckFriends()[digit[1] - 1]; if (e.repeat) return; if (n) ckSay(n); else flash(`There's no name number ${digit[1]} yet. Click “+ New name” to add one.`); }
  else if (inPanel) e.stopImmediatePropagation();
}, true);

// Puts the lines and the small player into the place that's showing.
function ckHost(lines, player) {
  if ($('#ckMain').parentElement === $(lines)) return;
  mpStop();
  $(lines).append($('#ckMain')); $(player).append($('#mpBox'));
}
