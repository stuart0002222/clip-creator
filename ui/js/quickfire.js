// Clip Creator: Quick label: the lines without a name, one by one, with a number key for each person.
// (The files in this folder are loaded in order and share one scope; see index.html.)
// It works on the transcript that's open (checker.js) and borrows the small player while it's there.

'use strict';

// list: the lines to go through (their keys), and i the one that's showing (list.length = the end).
// answered: the ones that got a name or "can't tell". named: key -> the name picked here.
// base: how many steps could be undone before. at: when the line came up. seen: the clips gone through.
const QF = { open: false, out: '', list: [], i: 0, answered: new Set(), named: new Map(), base: 0, at: 0, seen: new Set(), teach: [], left: 0, ended: false, seq: 0 };
const QF_BLINK = 250;   // a key this soon after a line came up was meant for the one before
const QF_SAMPLES = 3;   // the most lines of one clip to learn a voice from, so its other samples stay varied
const qfLine = () => CK.lines[ckAt(QF.list[QF.i])];
const qfVisible = sel => $(sel).matches('.modal:not(.hidden):not(.closing)');

// ---------- opening and closing ----------
function qfOpen() {
  if (CK.edit >= 0) ckEditDone(true);
  const list = CK.whole ? [] : CK.lines.filter(ckUnsure).map(ckKey);
  if (!list.length) { flash('Every line of the others here has a name already.', 'ok'); return; }
  if (!QF.open) QF.seen.clear();
  Object.assign(QF, { open: true, out: CK.out, list, answered: new Set(), named: new Map(), base: CK.undo.length, teach: [], ended: false, seq: QF.seq + 1 });
  QF.seen.add(CK.out.toLowerCase());
  CK.ask = null; CK.picked.clear();
  for (const t of [CK.toast, ...VO.offers.splice(0)]) if (t) t.close();   // about the lines named before this
  if (document.activeElement) document.activeElement.blur();
  if ($('#mpBox').parentElement !== $('#qfPlayer')) { mpStop(); $('#qfPlayer').append($('#mpBox')); }
  openModal('#quickModal');
  // from the selected line on, if it's one of them
  const at = CK.lines[CK.sel] ? list.indexOf(ckKey(CK.lines[CK.sel])) : -1;
  qfGo(Math.max(0, at));
}
// The same for a transcript that isn't open yet.
async function qfFrom(out) {
  const seq = ++QF.seq;
  openTranscript(out);
  for (let n = 0; n < 200 && !(svSame(CK.out, out) && CK.loaded); n++) await sleep(50);
  if (seq !== QF.seq) return;
  if (svSame(CK.out, out) && CK.loaded && CK.lines.some(ckUnsure)) { qfOpen(); return; }
  qfClose();
}
function qfClose() {
  QF.seq++;
  if (!QF.open) return;
  const l = !QF.ended && qfLine();
  QF.open = false; mpStop();
  $(CS.open ? '#csPlayer' : '#svPlayer').append($('#mpBox'));
  closeModal('#quickModal');
  CK.sel = l ? CK.lines.indexOf(l) : -1;
  if (l && !ckShown(l, CK.sel)) CK.sel = -1;
  renderChecker();
  const el = ckEl(CK.sel); if (el) el.scrollIntoView({ block: 'nearest' });
}

// ---------- going through them ----------
function qfGo(i) {
  QF.i = i; QF.ended = false; QF.at = performance.now();
  if (i >= QF.list.length) { qfEnd(); return; }
  CK.sel = ckAt(QF.list[i]);
  qfRender(); ckPlay(CK.sel);
}
// The next one that still needs an answer.
function qfNext() {
  let i = QF.i + 1;
  for (; i < QF.list.length; i++) { const l = CK.lines[ckAt(QF.list[i])]; if (l && ckUnsure(l) && !QF.answered.has(QF.list[i])) break; }
  qfGo(i);
}
function qfBack() {
  let i = QF.i - 1;
  while (i >= 0 && !(CK.lines[ckAt(QF.list[i])] || {}).now) i--;
  if (i >= 0) qfGo(i);
}
function qfSay(name) {
  const l = qfLine(), key = QF.list[QF.i];
  if (QF.ended || !l || !l.now || performance.now() - QF.at < QF_BLINK) return;
  QF.answered.add(key);
  if (name === 'unsure') QF.named.delete(key); else QF.named.set(key, name);
  ckSave([{ ...ckCorrection(l), speaker: name }]);
  qfNext();
}
async function qfNew() {
  if (QF.ended) return;
  const seq = QF.seq, i = QF.i;
  mpStop();
  const name = await ckNewName();
  if (!QF.open || seq !== QF.seq || i !== QF.i) return;
  if (name) qfSay(name); else qfRender();
}
async function qfUndo() {
  const seq = QF.seq;
  await CK.saving;
  if (!QF.open || seq !== QF.seq || CK.undo.length <= QF.base) return;
  const key = ckKey(CK.undo[CK.undo.length - 1][0]), i = QF.list.indexOf(key);
  await (ckUndo(), CK.saving);
  if (!QF.open || seq !== QF.seq || i < 0) return;
  QF.answered.delete(key); QF.named.delete(key);
  qfGo(i);
}

// ---------- the end of a clip ----------
async function qfEnd() {
  const seq = QF.seq;
  QF.ended = true; QF.teach = []; mpStop(); CK.sel = -1;
  await CK.saving;   // what couldn't be saved counts as left
  if (seq !== QF.seq || !QF.ended) return;
  QF.left = CK.lines.filter(ckUnsure).length;
  qfRender();
  if (!VO.view || !VO.view.on) return;
  const by = new Map();
  for (const [key, name] of QF.named) { const l = CK.lines[ckAt(key)]; if (l && ckCanName(l) && ckName(l) === name) by.set(name, [...(by.get(name) || []), l.line]); }
  const teach = [];
  for (const [name, lines] of by) {
    try { const good = toArr((await api('/api/voices/usable', { out: QF.out, lines })).lines); if (good.length) teach.push({ name, lines: good.slice(0, QF_SAMPLES), on: false }); } catch (e) { }
  }
  if (seq !== QF.seq || !QF.ended) return;
  QF.teach = teach; qfRender();
}
async function qfLearn() {
  const seq = QF.seq, out = QF.out, picked = QF.teach.filter(t => t.on), done = [];
  if (!picked.length) return;
  QF.teach = QF.teach.filter(t => !t.on); qfRender();
  for (const t of picked) if (await voDo('learn', { name: t.name, out, lines: t.lines })) done.push(t.name);
  if (done.length) toast(`Added to the samples of ${done.map(esc).join(', ')}. Work out the names in your other clips again?`, { kind: 'ok', action: 'Check again', ms: 12000, onAction: () => voDo('again') });
  if (QF.open && seq === QF.seq && QF.ended) {
    QF.teach.push(...picked.filter(t => !done.includes(t.name)).map(t => ({ ...t, on: false })));
    qfRender();
  }
}
// The next clip with unsure lines. Not from the step after an export: that's about one clip.
const qfNextClip = () => CS.open ? null : svUnsureClips().find(r => !QF.seen.has(r.out.toLowerCase()));
function qfAgain() {
  const list = CK.lines.filter(ckUnsure).map(ckKey); if (!list.length) return;
  QF.list = list; list.forEach(k => QF.answered.delete(k)); qfGo(0);
}

// ---------- drawing ----------
const qfLinesText = n => `${n} ${n === 1 ? 'line' : 'lines'}`;
function qfRender() {
  if (!QF.open) return;
  const n = QF.list.length;
  $('#qfClip').textContent = (svAllRows().find(r => svSame(r.out, QF.out)) || { name: CS.name }).name;
  $('#qfCount').textContent = QF.ended ? '' : `${QF.i + 1} of ${n}`;
  $('#qfBar').style.width = `${(QF.ended ? n : QF.i) / n * 100}%`;
  $('#qfMain').innerHTML = QF.ended ? qfEndHTML() : qfLineHTML();
}
function qfNear(l) {
  const who = l.role === 'mic' ? 'You' : QF.named.get(ckKey(l)) || ckName(l) || 'Unsure';   // it may still be being saved
  return `<div class="qfnear"><b${l.role === 'mic' || who === 'Unsure' ? '' : ` style="color:${ckColor(who)}"`}>${esc(who)}</b> ${esc(ckText(l))}</div>`;
}
function qfLineHTML() {
  const l = qfLine(); if (!l || !l.now) return '<div class="ckempty">This line isn\'t there any more.</div>';
  const k = CK.lines.indexOf(l), was = ckName(l), there = CK.lines.filter((x, i) => x.now && i !== k);
  const before = there.filter(x => CK.lines.indexOf(x) < k).slice(-2), after = there.filter(x => CK.lines.indexOf(x) > k).slice(0, 1);
  const name = (f, i) => `<button data-qf="say" data-name="${esc(f)}" class="${f === was ? 'on' : ''}">${i < 9 ? `<kbd>${i + 1}</kbd>` : ''}<span class="ckdot" style="background:${ckColor(f)}"></span>${esc(f)}</button>`;
  return `<div class="qflines">${before.map(qfNear).join('')}<div class="qfline"><div class="muted small">${fmt(l.now.start, 0)}${l.now.overlap ? ' · <span class="ckover">People talk over each other here</span>' : ''}${ckSettled(l) ? ' · You said you can\'t tell' : ''}</div>${esc(ckText(l))}</div>${after.map(qfNear).join('')}</div>` +
    `<div class="qfnames">${ckFriends().map(name).join('')}<button data-qf="new"><kbd>N</kbd>New name</button><button data-qf="none" title="It stays unsure, and you aren't asked about it again"><kbd>0</kbd>Can't tell</button></div>` +
    `<div class="qffoot"><button class="ghost" data-qf="back"${QF.i ? '' : ' disabled'}><kbd>←</kbd>Back</button><button class="ghost" data-qf="play"><kbd>Space</kbd>Play again</button><button class="ghost" data-qf="next" title="Leave it for later">Skip<kbd>→</kbd></button></div>`;
}
function qfEndHTML() {
  const done = QF.answered.size, next = qfNextClip(), some = QF.teach.some(t => t.on);
  const teach = !QF.teach.length ? '' : `<div class="qfteach"><b>Learn from these lines?</b><div class="muted small">Tick a name to add its clearest lines to that person's voice samples. Play them first: a wrong one makes it recognise people worse.</div>` +
    QF.teach.map((t, i) => `<div class="qfrow"><label><input type="checkbox" data-teach="${i}"${t.on ? ' checked' : ''}><span class="ckdot" style="background:${ckColor(t.name)}"></span>${esc(t.name)}</label>${t.lines.map((line, x) => `<button class="icon" data-qf="hear" data-line="${line}" title="Play this line">&#9654; ${x + 1}</button>`).join('')}</div>`).join('') +
    `<button data-qf="learn" class="${some ? 'primary' : ''}"${some ? '' : ' disabled'}>${some ? '<kbd>Enter</kbd>' : ''}Add to samples</button></div>`;
  return `<div class="qfend"><h2>${QF.left ? `${qfLinesText(QF.left)} left in this clip` : 'No unsure lines left in this clip'}</h2><div class="muted">You went through ${qfLinesText(done)}.</div>${teach}` +
    `<div class="qfbtns">${QF.left ? `<button data-qf="again"><kbd>R</kbd>Go through ${QF.left === 1 ? 'it' : 'them'} again</button>` : ''}` +
    (next ? `<button class="${some ? '' : 'primary'}" data-qf="clip" title="${esc(next.name)}">${some ? '' : '<kbd>Enter</kbd>'}Next clip, ${qfLinesText(svUnsure(next))}</button>` : '') +
    `<button class="${next || some ? '' : 'primary'}" data-qf="close">${next || some ? '' : '<kbd>Enter</kbd>'}Close</button></div></div>`;
}

// ---------- mouse and keys ----------
const QF_ACTIONS = {
  say: b => qfSay(b.dataset.name), new: qfNew, none: () => qfSay('unsure'), back: qfBack, next: qfNext, play: () => ckPlay(CK.sel),
  hear: b => ckPlay(ckAt('discord:' + b.dataset.line)), learn: qfLearn, again: qfAgain, close: qfClose, clip: () => { const r = qfNextClip(); if (r) qfFrom(r.out); },
};
$('#qfMain').addEventListener('click', e => { const b = e.target.closest('[data-qf]'); if (b) { b.blur(); QF_ACTIONS[b.dataset.qf](b); } });
$('#qfMain').addEventListener('change', e => { const t = QF.teach[e.target.dataset.teach]; if (t) { t.on = e.target.checked; qfRender(); } });
$('#qfClose').onclick = qfClose;
document.addEventListener('keydown', e => {
  if (!QF.open || !qfVisible('#quickModal') || qfVisible('#confirmModal')) return;
  const combo = comboFromEvent(e); if (!combo) return;
  const enter = combo === 'Enter' || combo === 'NumpadEnter', digit = /^(?:Numpad)?(\d)$/.exec(combo);
  if (combo === 'Tab' || combo === 'Shift+Tab' || e.target.matches('button, input[type=checkbox]') && (enter || combo === 'Space')) return;
  const act = combo === 'Escape' ? qfClose : combo === 'Ctrl+Z' ? qfUndo : combo === 'ArrowLeft' || combo === 'Backspace' ? qfBack
    : QF.ended ? enter ? () => { if (QF.teach.some(t => t.on)) qfLearn(); else if (qfNextClip()) QF_ACTIONS.clip(); else qfClose(); } : combo === 'R' ? qfAgain : null
    : combo === 'ArrowRight' ? qfNext : combo === 'Space' ? QF_ACTIONS.play : combo === 'N' ? qfNew
    : digit ? () => { const d = +digit[1], n = ckFriends()[d - 1]; if (!d) qfSay('unsure'); else if (n) qfSay(n); else flash(`There's no name number ${d} yet. Press N to add one.`); } : null;
  if (!act) return;
  e.preventDefault(); e.stopImmediatePropagation();
  if (!e.repeat) act();
}, true);
$('#ckQuick').onclick = () => { $('#ckQuick').blur(); qfOpen(); };
