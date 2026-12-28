// Clip Creator: The transcript checker: the Transcript view beside the video in the editor.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// on: the Transcript view is showing. path: the clip its lines belong to. lines: both tracks, by time.
// sel, from: the selected lines, as numbers in lines (from = the other end of a Shift+click).
const CK = { on: false, path: null, out: '', tracks: [], lines: [], sel: -1, from: -1, now: -1, edit: -1, filter: 'all', role: '',
             solo: true, before: null, stopAt: null, playFrom: 0, own: false, undo: [], saving: Promise.resolve(), seq: 0, wanted: '' };
const CK_ROLES = { mic: 'Mic', discord: 'Discord' };
const CK_LOW = 0.5;   // Whisper less sure than this = doubtful
const CK_COLORS = ['#7FD1FF', '#FFB07F', '#8FE3A5', '#FF9CCB', '#E8D26F', '#B7A8FF', '#6FE0D2', '#F39B9B', '#C5D97A'];
const ckFriends = () => toArr(trSet().friends);
const ckTrack = role => CK.tracks.find(t => t.role === role);
const ckText = l => l.now ? l.now.text : l.text;
const ckDone = l => !l.now || l.now.checked;   // listened to, corrected or taken out
function ckColor(name) {
  const i = ckFriends().indexOf(name);
  return CK_COLORS[(i >= 0 ? i : [...name].reduce((a, c) => a + c.charCodeAt(0), 0)) % CK_COLORS.length];
}

// ---------- Parakeet's words ----------
// l.differs: the stretches where Parakeet heard something else, { from, to, heard }. from = to means
// it heard something extra before that word, which shows on the word before it.
const ckMarked = (d, i) => d.to > d.from ? i >= d.from && i < d.to : i === Math.max(0, d.from - 1);
const ckStretch = (l, i) => toArr(l.differs).find(d => ckMarked(d, i));
const ckSaid = (l, d) => l.now.words.slice(d.from, d.to).map(w => w.word).join(' ');
function ckSwapTip(l, d) {
  const was = ckSaid(l, d);
  if (!was) return `Parakeet also heard “${d.heard}”. Right-click to add it ${d.from ? 'after' : 'before'} this word`;
  if (!d.heard) return `Parakeet heard nothing here. Right-click to take out “${was}”`;
  return `Right-click to change “${was}” to Parakeet's “${d.heard}”`;
}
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
async function ckSwap(k, word) {
  const l = CK.lines[k], d = l && l.now && ckStretch(l, word); if (!d) return;
  const path = CK.path, was = ckSaid(l, d);
  // an earlier change may still be on its way, and could be in the same line
  await CK.saving;
  if (CK.path !== path) return;
  const now = CK.lines.find(x => x.role === l.role && x.line === l.line);
  const same = now && now.now && toArr(now.differs).filter(x => x.heard === d.heard && ckSaid(now, x) === was)
    .sort((a, b) => Math.abs(a.from - d.from) - Math.abs(b.from - d.from))[0];
  if (!same) return;
  const steps = CK.undo.length, c = ckCorrection(now);
  await ckSave([{ ...c, text: ckSwapped(now, same), partly: true, checked: false }]);
  if (CK.path !== path || CK.undo.length !== steps + 1) return;
  const step = CK.undo[steps];
  toast(!was ? `Added “${esc(d.heard)}”` : d.heard ? `Changed “${esc(was)}” to “${esc(d.heard)}”` : `Took out “${esc(was)}”`, { kind: 'ok', action: 'Undo', onAction: () => {
    if (CK.undo[CK.undo.length - 1] === step) ckUndo();
    else flash('Other changes were made since. Use Undo (Ctrl+Z) to step back.');
  } });
}
$('#ckList').addEventListener('contextmenu', e => {
  const w = e.target.closest('.ckw.differs'); if (!w) return;
  e.preventDefault(); hideTip();
  const k = +w.closest('.ckline').dataset.k;
  ckSelect(k); ckSwap(k, +w.dataset.w);
});
// pointing at one word shows how much of the line would change
$('#ckList').addEventListener('mouseover', e => {
  const w = e.target.closest('.ckw.differs'), el = w && w.closest('.ckline');
  document.querySelectorAll('#ckList .ckw.swap').forEach(x => x.classList.remove('swap'));
  if (!w) return;
  const l = CK.lines[+el.dataset.k], d = ckStretch(l, +w.dataset.w);
  if (d) el.querySelectorAll('.ckw').forEach(x => x.classList.toggle('swap', ckMarked(d, +x.dataset.w)));
});

// ---------- doubtful words ----------
// What to look at in a word: [class, explanation] for each reason, the most serious first.
function ckDoubts(l, i) {
  if (ckDone(l)) return [];
  const w = l.now.words[i], d = ckStretch(l, i), out = [];
  if (w.possibly_invented) out.push(['made', 'Possibly made up: there\'s almost no sound here']);
  if (d) out.push(['differs', ckSwapTip(l, d)]);
  if (w.confidence < CK_LOW) out.push(['low', `Whisper was only ${Math.round(w.confidence * 100)}% sure`]);
  if (w.timing_suspect) out.push(['timing', 'The time may be wrong: nobody speaks here']);
  return out;
}
const ckDoubtful = l => !ckDone(l) && l.now.words.some((w, i) => ckDoubts(l, i).length);
const ckShown = () => CK.lines.map((l, k) => k).filter(k => (!CK.role || CK.lines[k].role === CK.role) && (CK.filter === 'all' || ckDoubtful(CK.lines[k]) || k === CK.edit));

// ---------- loading ----------
async function ckLoad() {
  const path = S.file ? S.file.path : null, seq = ++CK.seq;
  if (CK.path !== path) Object.assign(CK, { path, out: CK.wanted, tracks: [], lines: [], sel: -1, from: -1, now: -1, edit: -1, undo: [], before: null, stopAt: null });
  else if (CK.wanted) CK.out = CK.wanted;
  CK.wanted = '';
  if (path === null) return;
  let r;
  try { r = await api('/api/tr/check', { clip: path, out: CK.out }); }
  catch (e) { if (seq === CK.seq) $('#ckList').innerHTML = `<div class="ckempty">${esc(e.message)}</div>`; return; }
  if (seq !== CK.seq) return;
  CK.tracks = toArr(r.tracks);
  CK.out = CK.tracks.length ? r.out : '';   // no transcript yet: where it will be isn't known
  ckMerge(); renderChecker();
}
function ckMerge() {
  CK.lines = CK.tracks.flatMap(t => toArr(t.lines).map(l => ({ ...l, role: t.role })))
    .sort((a, b) => a.start - b.start || a.role.localeCompare(b.role) || a.line - b.line);
}
const ckJob = () => TR.jobs.find(j => trActive(j) && ((CK.out && j.out === CK.out) || (S.file && S.file.path && j.clip === S.file.path)));
// called when the transcript queue changes: a finished transcript shows up by itself
let ckWasBusy = false;
function ckJobs() {
  const busy = !!ckJob();
  // a short one can be done before it was ever seen as busy
  const made = !busy && !CK.tracks.length && S.file && S.file.path && TR.jobs.some(j => j.clip === S.file.path && j.file);
  if (CK.on && CK.edit < 0) { if ((ckWasBusy && !busy) || made) ckLoad(); else if (!CK.lines.length) renderChecker(); }
  ckWasBusy = busy;
}

// ---------- drawing ----------
function ckWords(l) {
  if (!l.now) return `<s>${esc(l.text)}</s>`;
  // the words with what's between them, as in the line's own text
  let at = 0, h = '';
  const text = l.now.text;
  l.now.words.forEach((w, i) => {
    const k = text.indexOf(w.word, at);
    if (k >= 0) { h += esc(text.slice(at, k)); at = k + w.word.length; } else h += ' ';
    const d = ckDoubts(l, i);
    h += `<span class="ckw${d.map(x => ' ' + x[0]).join('')}" data-w="${i}"${d.length ? ` title="${esc(d.map(x => x[1]).join('. '))}"` : ''}>${esc(w.word)}</span>`;
  });
  return h + esc(text.slice(at));
}
function ckWho(l) {
  if (l.role === 'mic') return '<span class="ckwho me">You</span>';
  if (!l.now) return '';
  // "unsure" is what the voices lane writes when it doesn't know
  const unsure = l.now.speaker === 'unsure', n = unsure ? '' : l.now.speaker, sure = l.now.speaker_confidence;
  const why = l.now.overlap ? 'People talk over each other here' : typeof sure === 'number' ? `Recognised, ${Math.round(sure * 100)}% sure` : '';
  return `<button class="ckwho${n ? '' : ' none'}" data-ck="who"${n ? ` style="--c:${ckColor(n)}"` : ''} title="${why ? why + '. ' : ''}Who said this? (1 to 9)">${n ? esc(n) : unsure ? 'Unsure' : 'Who?'}</button>${l.now.overlap ? '<span class="ckover" title="People talk over each other here">overlap</span>' : ''}`;
}
function ckLineHTML(k) {
  const l = CK.lines[k], c = l.correction, sel = ckSelected().includes(k);
  const btn = (act, icon, title) => `<button class="round" data-ck="${act}" title="${title}" aria-label="${title.replace(/ \(.*/, '')}">${icon}</button>`;
  const svg = d => `<svg class="i" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true">${d}</svg>`;
  const b = [];
  if (l.now) {
    b.push(btn('edit', svg('<path d="M4 20h4L19 9l-4-4L4 16ZM13 7l4 4"/>'), 'Correct the words (Enter)'));
    if (!c || !c.text || c.partly) b.push(`<span class="${c && c.checked ? 'ckyes' : ''}">${btn('ok', svg('<path d="m5 12 5 5L20 7"/>'), c && c.checked ? 'Marked as right. Click to take that back (C)' : 'It\'s right as it is (C)')}</span>`);
    b.push(btn('del', svg(ICONS.x), 'Take this line out (Delete)'));
  }
  if (c && (c.text || c.removed)) b.push(btn('revert', svg('<path d="M9 14 4 9l5-5"/><path d="M4 9h11a5 5 0 0 1 0 10h-4"/>'), 'Back to what Whisper wrote'));
  const body = k === CK.edit
    ? `<textarea id="ckEdit" rows="1" spellcheck="true" aria-label="The words of this line">${esc(ckText(l))}</textarea><div class="muted small">Enter saves, Tab goes on to the next line, Esc cancels, Ctrl+Space plays the line.</div>`
    : `<div class="cktext">${ckWords(l)}</div>${c && c.text ? `<div class="ckwas" title="What Whisper wrote">${esc(l.text)}</div>` : ''}`;
  return `<div class="ckline ${l.role}${sel ? ' sel' : ''}${k === CK.now ? ' now' : ''}${l.now ? '' : ' out'}" data-k="${k}"><div class="ckhead"><span class="cktime">${fmt(l.start)}</span>${ckWho(l)}<span class="ckbtns">${b.join('')}</span></div>${body}</div>`;
}
function ckEmptyHTML() {
  const j = ckJob();
  if (j) return j.state === 'working' ? `Transcribing · ${Math.round(j.progress * 100)}%` : 'This clip is waiting to be transcribed. Its transcript appears here when it\'s ready.';
  if (CK.tracks.length) return 'Nobody says anything in this clip, as far as Whisper could hear.';
  return 'This clip has no transcript yet.' + (S.file && S.file.path ? '<br><button class="primary" id="ckMake">Transcribe it…</button>' : '');
}
function renderChecker() {
  if (!CK.on) return;
  renderCkVoices();
  const n = CK.lines.filter(ckDoubtful).length, list = $('#ckList'), top = list.scrollTop, shown = ckShown();
  $('#ckTools').classList.toggle('hidden', !CK.lines.length);
  $('#ckDoubtCount').textContent = n || '';
  document.querySelectorAll('#ckFilter button').forEach(b => b.classList.toggle('on', b.dataset.f === CK.filter));
  $('#ckRole').classList.toggle('hidden', CK.tracks.length < 2);
  $('#ckRole').value = CK.role;
  const bad = CK.tracks.filter(t => t.error).map(t => `<div class="ckempty qerr">${CK_ROLES[t.role]}: ${esc(t.error)}</div>`).join('');
  list.innerHTML = bad + (shown.length ? shown.map(ckLineHTML).join('')
    : `<div class="ckempty">${CK.lines.length ? 'Nothing left to check here.' : bad ? '' : ckEmptyHTML()}</div>`);
  list.scrollTop = top;
  const any = f => CK.lines.some(l => l.now && l.now.words.some((w, i) => ckDoubts(l, i).some(d => d[0] === f)));
  document.querySelectorAll('#ckLegend [data-d]').forEach(x => x.classList.toggle('hidden', !any(x.dataset.d)));
  $('#ckUndo').disabled = !CK.undo.length;
  const t = $('#ckEdit');
  if (t) { ckGrow(t); t.focus(); }
}
const ckGrow = t => { t.style.height = 'auto'; t.style.height = t.scrollHeight + 2 + 'px'; };
const ckEl = k => $(`#ckList .ckline[data-k="${k}"]`);
function ckSelected() {
  if (CK.sel < 0) return [];
  const a = Math.min(CK.sel, CK.from), b = Math.max(CK.sel, CK.from);
  return ckShown().filter(k => k >= a && k <= b);
}
function ckSelect(k, extend) {
  CK.sel = k; if (!extend) CK.from = k;
  const s = new Set(ckSelected());
  document.querySelectorAll('#ckList .ckline').forEach(e => e.classList.toggle('sel', s.has(+e.dataset.k)));
  const el = ckEl(k); if (el) el.scrollIntoView({ block: 'nearest' });
}

// ---------- hearing a line ----------
async function ckPlay(k, word) {
  const l = CK.lines[k]; if (!l || !S.duration) return;
  const part = l.now || l, from = word === undefined ? part.start : part.words[word].start, seq = ++CK.playSeq;
  stopReverse(); video.pause(); setRate(1); S.playSections = false; CK.stopAt = null;
  if (CK.solo) {
    const n = (trSet()[l.role] || 0) - 1, t = AU.tracks.find(x => x.index === n);
    if (t && n !== AU.track && (n === 0 || t.state === 'done')) {
      if (CK.before === null) CK.before = AU.track;
      chooseTrack(n, true);
      // the sound has to be there before the first word
      if (n > 0) await Promise.race([new Promise(r => aud.addEventListener('canplay', r, { once: true })), sleep(1200)]);
      if (seq !== CK.playSeq || !S.duration) return;
    }
  }
  CK.playFrom = Math.max(0, from - 0.15);
  CK.stopAt = part.end + 0.25;
  seek(CK.playFrom);
  CK.own = true;
  video.play().catch(() => { CK.own = false; });
}
CK.playSeq = 0;
video.addEventListener('play', () => { if (!CK.own) CK.stopAt = null; CK.own = false; requestAnimationFrame(ckFollow); });
video.addEventListener('seeked', () => ckFollow(0));
function ckFollow(again) {
  const t = video.currentTime;
  if (CK.stopAt !== null && !video.seeking) {
    if (t >= CK.stopAt && t < CK.stopAt + 0.5) { CK.stopAt = null; video.pause(); }
    else if (t < CK.playFrom - 0.5 || t >= CK.stopAt) CK.stopAt = null;   // moved somewhere else
  }
  if (CK.on && CK.lines.length) {
    // two people can talk at once: the line being played counts first, then the latest one
    const at = k => { const l = CK.lines[k] && CK.lines[k].now; return !!l && t >= l.start - 0.2 && t <= l.end + 0.25; };
    let k = CK.stopAt !== null && at(CK.sel) ? CK.sel : -1;
    if (k < 0) for (let i = CK.lines.length - 1; i >= 0; i--) if (at(i)) { k = i; break; }
    if (k !== CK.now) {
      const was = ckEl(CK.now); if (was) { was.classList.remove('now'); was.querySelectorAll('.say').forEach(w => w.classList.remove('say')); }
      CK.now = k;
      const el = ckEl(k);
      if (el) { el.classList.add('now'); if (!video.paused && CK.edit < 0) el.scrollIntoView({ block: 'nearest' }); }
    }
    const el = ckEl(k);
    if (el && CK.lines[k].now) {
      const w = CK.lines[k].now.words.findIndex(x => t >= x.start && t < x.end);
      el.querySelectorAll('.ckw').forEach(x => x.classList.toggle('say', +x.dataset.w === w));
    }
  }
  if (again && !video.paused) requestAnimationFrame(ckFollow);
}
function ckRestoreTrack() {
  if (CK.before !== null && AU.tracks.some(t => t.index === CK.before) && CK.before !== AU.track) chooseTrack(CK.before, true);
  CK.before = null;
}

// ---------- saving ----------
// changes: whole corrections, each with its role and line. They replace what was there for that line.
const ckCorrection = l => ({ role: l.role, line: l.line, ...(l.correction || {}) });
function ckSave(changes, undoing) {
  if (!changes.length) return CK.saving;
  const path = CK.path, out = CK.out;
  const find = c => CK.lines.find(l => l.role === c.role && l.line === c.line);
  CK.saving = CK.saving.then(async () => {
    if (CK.path !== path || CK.out !== out) return;
    const before = changes.map(c => ckCorrection(find(c)));
    try {
      for (const role of Object.keys(CK_ROLES)) {
        const mine = changes.filter(c => c.role === role);
        if (!mine.length) continue;
        const t = await api('/api/tr/correct', { out, role, version: ckTrack(role).version, changes: mine });
        if (CK.path !== path) return;
        CK.tracks[CK.tracks.findIndex(x => x.role === role)] = t;
      }
      if (undoing) CK.undo.pop(); else CK.undo.push(before);
      ckMerge();
    } catch (e) {
      flash(e.message, 'err');
      if (CK.path === path) await ckLoad();
    }
    // not while a button is held down, or its click would get lost
    while (ckHeld) await sleep(30);
    renderChecker();
  });
  return CK.saving;
}
let ckHeld = false;
document.addEventListener('mousedown', () => { ckHeld = true; }, true);
for (const e of ['mouseup', 'blur', 'dragend']) window.addEventListener(e, () => setTimeout(() => { ckHeld = false; }, 0), true);

const ckEach = f => ckSave(ckSelected().map(k => CK.lines[k]).map(l => f(ckCorrection(l), l)).filter(Boolean));
function ckOk() {
  const all = ckSelected().map(k => CK.lines[k]).filter(l => l.now && !(l.correction && l.correction.text && !l.correction.partly));
  const yes = all.some(l => !(l.correction && l.correction.checked));
  return ckSave(all.map(l => ({ ...ckCorrection(l), checked: yes })));
}
const ckRemove = () => ckEach((c, l) => l.now && { ...c, removed: true });
const ckRevert = () => ckEach(c => ({ ...c, text: undefined, removed: false, checked: false }));
function ckUndo() { if (CK.undo.length) ckSave(CK.undo[CK.undo.length - 1], true); }
$('#ckUndo').onclick = () => { $('#ckUndo').blur(); ckUndo(); };

// ---------- editing the words ----------
function ckEdit(k) {
  if (!CK.lines[k] || !CK.lines[k].now) return;
  CK.edit = k; ckSelect(k); renderChecker();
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
function ckSay(name) {
  if (!ckSelected().some(k => CK.lines[k].role === 'discord')) { flash('Names are for the Discord lines. The microphone is you.'); return; }
  const out = CK.out, lines = ckSelected().map(k => CK.lines[k]).filter(l => l.role === 'discord' && l.now && l.now.speaker !== name).map(l => l.line);
  const steps = CK.undo.length;
  ckEach((c, l) => l.role === 'discord' && l.now && { ...c, speaker: name }).then(() => { if (name && CK.undo.length > steps) voOffer(name, out, lines); });
}
async function ckSetFriends(friends) {
  const names = [...new Set(friends.map(n => n.trim().replace(/\s+/g, ' ')).filter(Boolean))];
  try { cfg.transcripts = await api('/api/tr/settings', { friends: names }); return true; }
  catch (e) { flash(e.message, 'err'); return false; }
}
async function ckAddFriend() {
  const yes = confirmBox('Add a name', '<input type="text" id="ckName" maxlength="40" autocomplete="off" spellcheck="false" placeholder="A friend\'s name">', 'Add');
  const box = $('#ckName');
  setTimeout(() => box.focus(), 20);
  box.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); $('#cfYes').click(); } });
  if (!(await yes)) return;
  const name = box.value.trim().replace(/\s+/g, ' ');
  if (name && await ckSetFriends([...ckFriends(), name])) ckSay(name);
}
async function ckEditFriends() {
  const yes = confirmBox('Names to choose from', '<textarea id="ckNames" class="cknames" rows="8" spellcheck="false" aria-label="Names, one per line"></textarea>' +
    '<div class="muted small">One name per line. The first nine get the keys 1 to 9. Lines you\'ve already named keep the name they have.</div>', 'Save');
  const box = $('#ckNames');
  box.value = ckFriends().join('\n');
  setTimeout(() => box.focus(), 20);
  if (await yes && await ckSetFriends(box.value.split('\n'))) renderChecker();
}
function ckWhoMenu(el) {
  const r = el.getBoundingClientRect(), many = ckSelected().filter(k => CK.lines[k].role === 'discord').length;
  openMenu(r.left, r.bottom + 4, [
    { head: many > 1 ? `Who said these ${many} lines?` : 'Who said this?' },
    ...ckFriends().map((n, i) => ({ icon: `<span class="ckdot" style="background:${ckColor(n)}"></span>`, label: n, key: i < 9 ? String(i + 1) : '', run: () => ckSay(n) })),
    { icon: '+', label: 'Add a name…', run: ckAddFriend },
    'sep',
    { icon: '', label: 'No name', run: () => ckSay('') },
    ...(ckFriends().length ? [{ icon: '', label: 'Change the list…', run: ckEditFriends }] : []),
  ]);
}

// ---------- mouse and keys ----------
$('#ckList').addEventListener('click', e => {
  if (e.target.id === 'ckMake') { openTranscribe([S.file.path]); return; }
  if (e.target.id === 'ckEdit') return;
  const el = e.target.closest('.ckline'); if (!el) return;
  const k = +el.dataset.k, b = e.target.closest('[data-ck]');
  if (!b && getSelection().toString()) return;   // text was selected, to copy it
  // a button on one of several selected lines is for all of them
  if (e.shiftKey && CK.sel >= 0) { ckSelect(k, true); return; }
  if (!b || !ckSelected().includes(k)) ckSelect(k);
  if (!b) { const w = e.target.closest('.ckw'); ckPlay(k, w ? +w.dataset.w : undefined); return; }
  ({ who: () => ckWhoMenu(b), edit: () => ckEdit(k), ok: ckOk, del: ckRemove, revert: ckRevert })[b.dataset.ck]();
});
$('#ckList').addEventListener('mousedown', e => { if (e.shiftKey && e.target.id !== 'ckEdit') e.preventDefault(); });
$('#ckList').addEventListener('dblclick', e => { const el = e.target.closest('.ckline'); if (el && !e.target.closest('button, textarea')) { getSelection().removeAllRanges(); ckEdit(+el.dataset.k); } });
$('#ckFilter').addEventListener('click', e => { const b = e.target.closest('button'); if (b) { CK.filter = b.dataset.f; b.blur(); renderChecker(); } });
$('#ckRole').addEventListener('change', e => { CK.role = e.target.value; e.target.blur(); renderChecker(); });
$('#ckSolo').addEventListener('change', e => { CK.solo = e.target.checked; e.target.blur(); if (!CK.solo) ckRestoreTrack(); });
$('#ckNext').onclick = () => { $('#ckNext').blur(); ckNextDoubt(); };

function ckStep(dir) {
  const all = ckShown(); if (!all.length) return;
  const at = CK.sel >= 0 ? CK.sel : dir > 0 ? CK.lines.findIndex(l => l.end > video.currentTime) - 1 : CK.lines.length;
  const k = dir > 0 ? all.find(x => x > at) : all.filter(x => x < at).pop();
  if (k !== undefined) { ckSelect(k); ckPlay(k); }
}
function ckNextDoubt() {
  const all = ckShown().filter(k => ckDoubtful(CK.lines[k]));
  if (!all.length) { flash('Nothing left to check.', 'ok'); return; }
  const k = all.find(x => x > CK.sel) ?? all[0];
  ckSelect(k); ckPlay(k);
}
// The editor's keys that still work here. The rest change sections, markers and suggestions, which aren't showing.
const CK_PASS = new Set(['playPause', 'jklBack', 'jklPause', 'jklFwd', 'back1', 'fwd1', 'back5', 'fwd5', 'prevKey', 'nextKey', 'zoomIn', 'zoomOut', 'zoomFit',
  'toggleMute', 'fullscreen', 'nextTrack', 'nextRecording', 'prevRecording']);
const CK_KEYS = [
  ['Click', 'Hear a line, or from a word in it on'], ['↑ ↓', 'Previous or next line'], ['D', 'Next doubtful line'], ['Enter', 'Correct the words'],
  ['Right-click', 'Use Parakeet\'s words, where the two differ'], ['C', 'It\'s right as it is'], ['Delete', 'Take the line out'], ['1 to 9', 'Who said it (Discord)'], ['Shift+Click', 'Select several lines'], ['Ctrl+Z', 'Undo'],
];
document.addEventListener('keydown', e => {
  if (!CK.on || UI.screen !== 'editor' || capturingAction || isFs()) return;
  if (document.querySelector('.modal:not(.hidden)') || !$('#cmenu').classList.contains('hidden')) return;
  const mine = () => { e.preventDefault(); e.stopImmediatePropagation(); };
  const combo = comboFromEvent(e), k = CK.sel;
  if (e.target.id === 'ckEdit') {
    if (e.isComposing) return;
    if (combo === 'Enter' || combo === 'NumpadEnter') { mine(); ckEditDone(true); }
    else if (combo === 'Escape') { mine(); ckEditDone(false); }
    else if (combo === 'Ctrl+Space') { mine(); ckPlay(CK.edit); }
    else if (combo === 'Tab') {
      mine();
      const next = ckShown().find(x => x > k && CK.lines[x].now), l = CK.lines[next];
      ckEditDone(true);
      CK.saving.then(() => { const n = l ? CK.lines.findIndex(x => x.role === l.role && x.line === l.line) : -1; if (n >= 0) { ckEdit(n); ckPlay(n); } });
    }
    return;
  }
  if (e.target.matches('input:not([type=checkbox]), textarea, select') || !combo) return;
  const digit = /^(?:Numpad)?([1-9])$/.exec(combo);
  if (combo === 'ArrowDown') { mine(); ckStep(1); }
  else if (combo === 'ArrowUp') { mine(); ckStep(-1); }
  else if (combo === 'D') { mine(); if (!e.repeat) ckNextDoubt(); }
  else if (combo === 'Ctrl+Z') { mine(); if (!e.repeat) ckUndo(); }
  else if (combo === 'Escape') { mine(); if (k >= 0) { CK.sel = CK.from = -1; renderChecker(); } else ckShow(false); }
  else if (k >= 0 && (combo === 'Enter' || combo === 'NumpadEnter')) { mine(); ckEdit(k); }
  else if (k >= 0 && combo === 'C') { mine(); if (!e.repeat) ckOk(); }
  else if (k >= 0 && combo === 'Delete') { mine(); if (!e.repeat) ckRemove(); }
  else if (k >= 0 && digit) { mine(); const n = ckFriends()[digit[1] - 1]; if (n) ckSay(n); else if (!e.repeat) flash(`There's no name number ${digit[1]} yet. Click “Who?” to add one.`); }
  else if (BIND.has(combo) && !CK_PASS.has(BIND.get(combo))) mine();
}, true);

// ---------- showing it ----------
function ckShow(on) {
  if (CK.edit >= 0) ckEditDone(true);
  CK.on = on;
  if (!on) { CK.stopAt = null; ckRestoreTrack(); }
  document.querySelector('.app').classList.toggle('ckmode', on && UI.screen === 'editor');
  document.querySelectorAll('#edView button').forEach(b => b.classList.toggle('on', (b.dataset.view === 'transcript') === on));
  if (on && UI.screen === 'editor') { renderChecker(); ckLoad(); }
}
// called by showScreen
function ckScreen(name) {
  $('#edView').classList.toggle('hidden', name !== 'editor');
  ckShow(CK.on && name !== 'library');   // a recording opened from the library starts with its sections
}
$('#edView').addEventListener('click', e => { const b = e.target.closest('button'); if (b) ckShow(b.dataset.view === 'transcript'); });

// Opens a clip with its transcript showing. out: where the transcript is, if that's known.
// Clips that only went to Immich have no file to play, but their words can still be corrected.
async function openChecker(path, out, name) {
  if (jobBusy || S.busy) { flash('Please wait until the current task has finished.'); return; }
  CK.wanted = out || '';
  if (path && S.file && S.file.path === path) { CK.on = true; showScreen('editor'); return; }
  CK.on = true;
  if (path) { await openFile(path); return; }
  if (S.file) closeEditor();
  resetPlayer(); CK.path = null; CK.on = true;
  S.file = { path: '', name };
  $('#curfile').textContent = name; $('#curinfo').textContent = ''; $('#tabEd').title = 'Editor (Ctrl + 2): ' + name;
  showScreen('editor');
  showOverlay('This clip is only in Immich, so it can\'t be played here.', null, 'You can still correct its transcript.');
}
