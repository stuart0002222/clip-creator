// Clip Creator: Voices: the part of the Transcripts screen with that name, naming new voices, and their settings.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// heard: the samples that were started (nobody has to sit through to the end), so a voice isn't named without listening to it.
// offers: the toasts that asked whether a line may be a sample.
// open: whose samples are showing. playing: what's to be played, the first of it now.
const VO = { view: null, sig: '', timer: 0, heard: new Set(), open: '', playing: [], seq: 0, again: 0, only: '', box: '', offers: [] };
const VO_KINDS = ['talking', 'laughing', 'shouting'];
const voAll = () => VO.view ? toArr(VO.view.voices) : [];
const voPeople = () => voAll().filter(v => v.name).sort((a, b) => a.name.localeCompare(b.name));
const voNew = () => VO.view && VO.view.on ? voAll().filter(v => !v.name && !v.skipped) : [];
const voIn = out => out ? voNew().filter(v => toArr(v.seen).includes(out)) : [];
const voSecs = s => `${s.toFixed(1)} s`;

// ---------- keeping up to date ----------
async function pollVoices() {
  if (!trNeeded()) return;
  let v; try { v = await api('/api/voices/view'); } catch (e) { return; }
  VO.view = v;
  const sig = JSON.stringify(v), was = VO.again;
  VO.again = v.again;
  // names were worked out again: show them
  if (was && !v.again && CK.edit < 0) ckLoad();
  if (sig === VO.sig) return;
  VO.sig = sig;
  const n = voNew().length;
  $('#voCount').textContent = n || '';
  renderVoices(); renderCkVoices(); renderVoiceBox();
  svRender();
}
function pollVoicesSoon(ms) {
  clearTimeout(VO.timer);
  VO.timer = setTimeout(async () => {
    await pollVoices();
    const v = VO.view, busy = v && (v.again || v.getting.running || v.test.running);
    pollVoicesSoon(busy || (UI.screen === 'transcripts' && SV.view === 'voices') ? 1000 : 5000);
  }, ms);
}
// Asks the app to change something and shows the result. Undefined = it didn't work.
async function voDo(what, body) {
  let r;
  try { r = await api('/api/voices/' + what, body || {}, 120000); }
  catch (e) { flash(e.message, 'err'); return undefined; }
  clearTimeout(VO.timer);
  await pollVoices(); pollVoicesSoon(1000);
  return r;
}

// ---------- hearing samples ----------
const voAudio = new Audio();
// items: { key, src } or { key, line: { out, line } }, played one after another
function voPlay(items) {
  const same = VO.playing.length && items.length === 1 && VO.playing[0].key === items[0].key;
  voStop();
  if (same) return;
  trStop(); video.pause(); mpStop();
  VO.playing = items; voNext();
}
async function voNext() {
  const now = VO.playing[0], seq = ++VO.seq;
  if (now && !now.line && !VO.heard.has(now.key)) { VO.heard.add(now.key); renderVoices(); renderCkVoices(); }
  voMarks();
  if (!now) return;
  if (now.line) {
    try { await api('/api/voices/hear', now.line, 60000); }
    catch (e) { if (seq === VO.seq) { flash(e.message, 'err'); voStop(); } return; }
    if (seq !== VO.seq) return;
  }
  voAudio.src = mediaSrc(`/media/voice?${now.line ? '' : `id=${encodeURIComponent(now.key)}&`}t=${Date.now()}`);
  voAudio.volume = AU.vol || 1;
  voAudio.play().catch(() => { if (seq === VO.seq) { flash("The sample couldn't be played.", 'err'); voStop(); } });
}
function voStop() { VO.seq++; VO.playing = []; voAudio.pause(); voMarks(); }
voAudio.addEventListener('ended', () => {
  VO.playing.shift();
  voNext();
});
function voMarks() {
  const key = VO.playing.length ? VO.playing[0].key : '';
  document.querySelectorAll('[data-vplay]').forEach(b => b.classList.toggle('on', b.dataset.vplay === key));
}
const voSamples = v => toArr(v.samples).map(s => ({ key: s.id }));

// ---------- a new voice ----------
const voNeeded = v => Math.min(2, toArr(v.samples).length);
const voHeard = v => toArr(v.samples).filter(s => VO.heard.has(s.id)).length;
function voSampleHTML(s, i) {
  return `<span class="vsample"><button class="${VO.heard.has(s.id) ? 'heard' : ''}" data-vplay="${s.id}" title="From ${esc(s.clip)}">&#9654; ${i + 1} <span class="muted">${voSecs(s.secs)}</span></button>` +
    `<button class="vmore" data-v="sample" data-s="${s.id}" title="Somebody else?" aria-label="Move or delete sample ${i + 1}">&#8943;</button></span>`;
}
function voNewHTML(v) {
  const clips = toArr(v.clips), ready = voHeard(v) >= voNeeded(v), dis = ready ? '' : ' disabled';
  const names = [...new Set([...voPeople().map(p => p.name), ...ckFriends()])], first = v.like && names.includes(v.like) ? [v.like] : [];
  const chip = n => `<button data-v="is" data-name="${esc(n)}"${dis}><span class="ckdot" style="background:${ckColor(n)}"></span>${n === v.like ? `Maybe ${esc(n)}` : esc(n)}</button>`;
  return `<div class="vcard new" data-voice="${v.id}"><div class="vhead"><b>Who is this?</b><span class="muted small">${clips.length > 1 ? `Heard in ${clips.length} clips` : esc(clips[0] || '')}</span>` +
    `<button class="icon ghost" data-v="skip" title="Don't ask about this voice again. You can still name it later, under Skipped">Skip</button></div>` +
    `<div class="vsamples">${toArr(v.samples).map(voSampleHTML).join('')}${toArr(v.samples).length > 1 ? '<button class="linkbtn" data-v="all">Play all</button>' : ''}</div>` +
    (ready ? '' : `<div class="muted small">Play ${voNeeded(v) === 1 ? 'the sample' : voHeard(v) ? 'one more sample' : 'two of the samples'} to switch on Save. They should all be the same person.</div>`) +
    `<div class="vchips">${[...first, ...names.filter(n => !first.includes(n))].map(chip).join('')}</div>` +
    `<form class="vname"><input type="text" id="vn-${v.id}" class="vinput" maxlength="40" autocomplete="off" spellcheck="false" placeholder="${names.length ? 'Or type a new name' : 'Type a name'}" aria-label="Name"><button class="primary"${dis}>Save</button></form></div>`;
}

// ---------- the Voices view ----------
function voPersonHTML(v) {
  const open = VO.open === v.id, samples = toArr(v.samples), n = samples.length;
  const btn = (act, label, title, cls) => `<button class="icon ${cls || ''}" data-v="${act}"${title ? ` title="${title}"` : ''}>${label}</button>`;
  const rows = !open ? '' : `<div class="vrows">${samples.map(s => `<div class="vrow"><button class="icon" data-vplay="${s.id}">&#9654; ${voSecs(s.secs)}</button>` +
    `<select data-v="kind" data-s="${s.id}" title="What kind of sample is this?">${VO_KINDS.map(k => `<option${k === s.kind ? ' selected' : ''}>${k}</option>`).join('')}</select>` +
    `<span class="muted small" title="${esc(s.model)}">${esc(s.clip)}</span><button class="icon ghost" data-v="sample" data-s="${s.id}">Move or delete</button></div>`).join('')}` +
    `<div class="muted small">Samples are compared with ${esc(v.model || '')}. A few different ones work best: normal talking, laughing, shouting.</div></div>`;
  return `<div class="vcard" data-voice="${v.id}"><div class="vhead"><span class="ckdot" style="background:${ckColor(v.name)}"></span><b>${esc(v.name)}</b><button class="linkbtn" data-v="open">${n} sample${n === 1 ? '' : 's'} ${open ? '&#9652;' : '&#9662;'}</button></div>` +
    `<div class="vbtns">${n ? btn('all', '&#9654; Play') : ''}${btn('find', 'Find their lines', 'Everything they said, in every clip and recording')}${btn('rename', 'Rename')}${voPeople().length > 1 ? btn('merge', 'Merge&hellip;', 'The same person as somebody else in this list') : ''}${btn('record', 'Re-record&hellip;', 'Pick new samples from your clips')}${btn('delete', 'Delete', '', 'danger')}</div>${rows}</div>`;
}
function voSetupHTML() {
  const v = VO.view;
  if (v.error) return `<div class="trbox qerr">${esc(v.error)}</div>`;
  if (!v.on) return '<div class="trbox"><div>Speaker recognition is switched off, so new transcripts don\'t say who\'s talking.</div><button class="primary" data-v="on">Switch it on</button></div>';
  if (v.ready && !v.getting.running) return '';
  return `<div class="trbox">${voDownloadHTML(v.model)}</div>`;
}
// what's missing, with a button to get it: here and in Settings
function voDownloadHTML(id) {
  const v = VO.view, m = toArr(v.models).find(x => x.id === id), g = v.getting;
  const err = g.error && g.error !== 'Stopped' ? `<div class="qerr">${esc(g.error)}</div>` : '';
  if (!v.program) return '<div class="qerr">clip-voices.exe is missing. It belongs next to Clip Creator, with the two .dll files it came with.</div>';
  if (g.running) return `<div>${esc(g.what)} · ${Math.round(g.progress * 100)}%</div><div class="bar"><div style="width:${Math.round(g.progress * 100)}%"></div></div><button data-v="stop-download">Stop</button>`;
  if (m && m.there) return `<div><span class="qok">Ready.</span> <span class="muted small">Voices are kept in ${esc(v.folder)}</span></div>${err}`;
  return `<div>Clip Creator can learn your friends' voices and write who said each line. It needs one download of ${m ? m.mb : '?'} MB. After that it works without the internet, and no voice ever leaves this PC.</div>` +
    `<button class="primary" data-v="download" data-model="${esc(id)}">Download (${m ? m.mb : '?'} MB)</button>${err}`;
}
function voTestHTML() {
  const t = VO.view.test;
  return `<details class="vtest"${VO.testOpen || t.running ? ' open' : ''}><summary>Test it on your own clips</summary>` +
    '<div class="muted small">First name the lines of a few clips by hand, in their transcripts. The test then tries each clip with voices learned only from the other clips, and counts right, wrong and unsure for each person. It stays on this PC and changes nothing. The result has names, clip names and numbers in it, but no sound and nothing that was said.</div>' +
    (t.running ? `<div>${esc(t.phase || 'Starting')}</div><button data-v="stop-test">Stop</button>`
      : `<div class="vbtns"><button class="icon" data-v="test">Test</button><button class="icon" data-v="test-all" title="Downloads the ones that are missing">Compare all three models</button></div>`) +
    (t.error ? `<div class="qerr">${esc(t.error)}</div>` : '') +
    (t.result ? `<pre class="vresult">${esc(t.result)}</pre><button class="icon" data-v="copy-test">Copy the result</button>` : '') + '</details>';
}
function renderVoices() {
  const box = $('#voList');
  if (!VO.view || UI.screen !== 'transcripts' || SV.view !== 'voices') return;
  const fresh = voNew(), people = voPeople(), skipped = voAll().filter(v => !v.name && v.skipped), v = VO.view;
  const head = (t, more) => `<div class="vtitle">${t}${more || ''}</div>`;
  let h = voSetupHTML();
  if (VO.only) fresh.sort((a, b) => toArr(b.seen).includes(VO.only) - toArr(a.seen).includes(VO.only));
  if (fresh.length) h += head('Who is this?') + `<div class="vgrid">${fresh.map(voNewHTML).join('')}</div>`;
  if (people.length) h += head('People', v.again ? '<span class="muted small">Updating the names in your transcripts…</span>'
    : '<button class="linkbtn" data-v="again" title="Works out the names in the clips so far again. Names you gave by hand and words you corrected stay as they are.">Check earlier clips again</button>') +
    `<div class="vgrid">${people.map(voPersonHTML).join('')}</div>`;
  if (!fresh.length && !people.length && v.on && v.ready) h += '<div class="qempty">No voices yet.<br>They show up here after a clip with other people in it is transcribed.<br>For a clip that already has a transcript, use Add videos at the top: only the voices are done then.</div>';
  if (skipped.length) h += `<details class="vskipped"${VO.skipOpen ? ' open' : ''}><summary>Skipped (${skipped.length})</summary><div class="vgrid">${skipped.map(voNewHTML).join('')}</div></details>`;
  if (v.ready) h += voTestHTML();
  voFill(box, h);
}
// Replaces the HTML without losing a name that's being typed.
function voFill(box, h) {
  if (box.dataset.html === h) { voMarks(); return; }
  const typed = [...box.querySelectorAll('.vinput')].filter(i => i.value).map(i => [i.id, i.value]);
  const at = document.activeElement && box.contains(document.activeElement) ? document.activeElement : null, sel = at && at.classList.contains('vinput') ? [at.selectionStart, at.selectionEnd] : null;
  const top = box.scrollTop, find = id => box.querySelector(`[id="${CSS.escape(id)}"]`);
  // an open list would close under the mouse
  if (at && at.tagName === 'SELECT' && CSS.supports('selector(:open)') && at.matches(':open')) return;
  box.dataset.html = h; box.innerHTML = h; box.scrollTop = top;
  for (const [id, value] of typed) { const i = find(id); if (i) i.value = value; }
  if (sel) { const i = find(at.id); if (i) { i.focus(); i.setSelectionRange(...sel); } }
  voMarks();
}

// ---------- beside the transcript ----------
function renderCkVoices() {
  const box = $('#ckVoices'), list = CK.lines.length && !CK.whole ? voIn(CK.out) : [], n = list.length;
  box.classList.toggle('hidden', !n);
  voFill(box, !n ? '' : VO.asking === CK.out ? voNewHTML(list[0]) + `<div class="muted small vmorevoices">${n > 1 ? `${n - 1} more new ${n === 2 ? 'voice' : 'voices'} in this clip` : ''}<button class="linkbtn" data-v="later" title="They stay under Voices">Not now</button></div>`
    : `<div class="vcard new"><b>${n > 1 ? `${n} new people are talking` : 'Someone new is talking'}</b><span class="muted small">Name them once and every line of theirs gets the name.</span><button class="icon" data-v="who">Who is it?</button></div>`);
}

// ---------- what the buttons do ----------
async function voName(id, name) {
  const r = await voDo('name', { id, name });
  if (r) { voStop(); await voTrSettings(); toast(`Saved as ${esc(r.name)}. Their lines get the name, in earlier clips as well.`, { kind: 'ok' }); }
}
// names are in the transcript checker's list as well
async function voTrSettings() { try { cfg.transcripts = await api('/api/tr/settings', {}); } catch (e) { } if (CK.edit < 0) renderChecker(); svSearch(0); }
// Asks for a name. '' = canceled.
async function voAskName(title, was, ok) {
  const yes = confirmBox(title, '<input type="text" id="voName" maxlength="40" autocomplete="off" spellcheck="false" aria-label="Name">', ok), box = $('#voName');
  box.value = was || '';
  setTimeout(() => { box.focus(); box.select(); }, 20);
  box.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); $('#cfYes').click(); } });
  return await yes ? box.value.trim().replace(/\s+/g, ' ') : '';
}
const voMoved = () => toast('Sample moved. Check earlier clips again, now that the voices have changed?', { kind: 'ok', action: 'Check again', ms: 12000, onAction: () => voDo('again') });
function voSampleMenu(el, v, sample) {
  const r = el.getBoundingClientRect(), move = async (to, name) => { if (await voDo('move-sample', { sample, to, name: name || '' })) { voTrSettings(); if (voPeople().length) voMoved(); } };
  openMenu(r.left, r.bottom + 4, [
    { head: 'This sample is' },
    ...voPeople().filter(p => p.id !== v.id).map(p => ({ icon: `<span class="ckdot" style="background:${ckColor(p.name)}"></span>`, label: p.name, run: () => move(p.id) })),
    { icon: '+', label: 'Somebody new…', run: async () => { const n = await voAskName('Who is it?', '', 'Move'); if (n) move('new', n); } },
    ...(toArr(v.samples).length > 1 ? [{ icon: '?', label: 'Somebody else, ask me later', run: () => move('new') }] : []),
    'sep',
    { icon: '', label: 'Delete this sample', run: async () => { if (await voDo('move-sample', { sample, to: '' }) && v.name) toast('Sample deleted. Check earlier clips again without it?', { kind: 'ok', action: 'Check again', ms: 12000, onAction: () => voDo('again') }); } },
  ]);
}
// New samples for a person, picked from the lines they said.
async function voRecord(v) {
  let r; try { r = await api('/api/voices/lines', { id: v.id }, 60000); } catch (e) { flash(e.message, 'err'); return; }
  const lines = toArr(r.lines);
  if (!lines.length) { flash(`There are no lines of ${v.name} to use yet: they have to be a second long, without anybody else talking, and the video has to be there still.`); return; }
  const yes = confirmBox(`New samples of ${v.name}`, `<div class="muted small">Lines that carry ${esc(v.name)}'s name in your clips, the longest first. Tick the ones that are surely ${esc(v.name)}. Different kinds work best: normal talking, laughing, shouting.</div><div class="vpick" id="voPick">` +
    lines.map((l, i) => `<div class="vrow"><input type="checkbox" data-i="${i}" aria-label="Use this line"><button class="icon" data-vplay="line-${i}">&#9654; ${voSecs(l.secs)}</button><span><span class="vtext">${esc(l.text)}</span><br><span class="muted small">${esc(l.clip)}</span></span></div>`).join('') +
    '</div><label class="chk"><input type="checkbox" id="voInstead" checked><span>Use them instead of the samples there are now<br><span class="muted small">Off: they\'re added.</span></span></label>', 'Save');
  const box = $('#voPick'), instead = $('#voInstead'), ok = $('#cfYes');
  const picked = () => [...box.querySelectorAll('input:checked')].map(i => lines[+i.dataset.i]);
  ok.disabled = true;
  box.addEventListener('change', () => { ok.disabled = !picked().length; });
  box.addEventListener('click', e => { const b = e.target.closest('[data-vplay]'); if (b) { const l = lines[+b.dataset.vplay.slice(5)]; voPlay([{ key: b.dataset.vplay, line: { out: l.out, line: l.line } }]); } });
  const go = await yes;
  ok.disabled = false; voStop();
  if (!go) return;
  const d = await voDo('learn', { name: v.name, picks: picked().map(l => ({ out: l.out, line: l.line })), instead: instead.checked });
  if (d) toast(`${d.count} new sample${d.count === 1 ? '' : 's'} of ${esc(v.name)} saved.`, { kind: 'ok' });
}
const VO_ACTIONS = {
  all: v => { if (VO.playing.length > 1) voStop(); else voPlay(voSamples(v)); },
  skip: async v => { if (v.skipped) { await voDo('skip', { id: v.id, skipped: false }); return; } if (await voDo('skip', { id: v.id })) toast('Skipped. You won\'t be asked about this voice again.', { action: 'Undo', onAction: () => voDo('skip', { id: v.id, skipped: false }) }); },
  is: (v, b) => voName(v.id, b.dataset.name),
  sample: (v, b) => voSampleMenu(b, v, b.dataset.s),
  open: v => { VO.open = VO.open === v.id ? '' : v.id; renderVoices(); },
  find: v => { voStop(); svFind(v.name); },
  rename: async v => { const n = await voAskName(`Rename ${v.name}`, v.name, 'Rename'); if (n && n !== v.name && await voDo('rename', { id: v.id, name: n })) voTrSettings(); },
  merge: (v, b) => {
    const r = b.getBoundingClientRect();
    openMenu(r.left, r.bottom + 4, [{ head: `${v.name} is the same person as` }, ...voPeople().filter(p => p.id !== v.id).map(p => ({ icon: `<span class="ckdot" style="background:${ckColor(p.name)}"></span>`, label: p.name, run: async () => {
      if (!(await confirmBox(`Merge ${v.name} into ${p.name}?`, `${esc(p.name)} gets the samples of ${esc(v.name)}, and lines named ${esc(v.name)} become ${esc(p.name)} in all your transcripts. This can't be undone.`, 'Merge'))) return;
      if (await voDo('merge', { id: v.id, to: p.id })) voTrSettings();
    } }))]);
  },
  record: voRecord,
  delete: async v => { if (await confirmBox(`Delete ${v.name}?`, `${esc(v.name)}'s samples are deleted and later clips won't recognise them. Lines that already have the name keep it. This can't be undone.`, 'Delete') && await voDo('delete', { id: v.id })) voTrSettings(); },
};
async function voClick(e) {
  const p = e.target.closest('[data-vplay]');
  if (p) { voPlay([{ key: p.dataset.vplay }]); return; }
  const b = e.target.closest('button[data-v]'); if (!b) return;
  const card = b.closest('[data-voice]'), v = card && voAll().find(x => x.id === card.dataset.voice), act = b.dataset.v;
  if (v) { VO_ACTIONS[act](v, b); return; }
  if (act === 'on') { try { cfg.transcripts = await api('/api/tr/settings', { voices: true }); } catch (err) { flash(err.message, 'err'); } pollVoicesSoon(0); }
  else if (act === 'later') { VO.asking = ''; voStop(); renderCkVoices(); }
  else if (act === 'who') { VO.asking = CK.out; renderCkVoices(); }
  else if (act === 'download') voDo('download', { model: b.dataset.model });
  else if (act === 'copy-test') { try { await navigator.clipboard.writeText(VO.view.test.result); flash('Copied.', 'ok'); } catch (err) { flash('It couldn\'t be copied. The same text is in ' + VO.view.test.file); } }
  else if (act === 'test') voDo('test', { models: [VO.view.model] });
  else if (act === 'test-all') voDo('test', { models: toArr(VO.view.models).map(m => m.id) });
  else voDo(act);   // again, stop-download, stop-test
}
for (const s of ['#voList', '#ckVoices', '#trVoices']) $(s).addEventListener('click', voClick);
for (const s of ['#voList', '#ckVoices']) $(s).addEventListener('submit', e => {
  e.preventDefault();
  const card = e.target.closest('[data-voice]'), name = e.target.querySelector('input').value.trim();
  if (e.target.querySelector('button').disabled) return;   // Enter, before listening
  if (name) voName(card.dataset.voice, name);
});
$('#voList').addEventListener('change', e => { if (e.target.dataset.v === 'kind') voDo('sort-sample', { sample: e.target.dataset.s, kind: e.target.value }); });
$('#voList').addEventListener('toggle', e => { if (e.target.classList.contains('vtest')) VO.testOpen = e.target.open; else if (e.target.classList.contains('vskipped')) VO.skipOpen = e.target.open; }, true);

// ---------- learning from a corrected name ----------
// called after lines got a name by hand: they're only used as samples if the user says so
async function voOffer(name, out, lines) {
  if (!VO.view || !VO.view.on || !lines.length) return;
  let r; try { r = await api('/api/voices/usable', { out, lines }); } catch (e) { return; }
  if (!toArr(r.lines).length) return;   // too short, or not listened to by the voice program
  VO.offers.push(toast(`Also use ${lines.length > 1 ? 'these lines' : 'this line'} to recognise ${esc(name)} from now on?`, { action: 'Use as sample', ms: 12000, onAction: async () => {
    const d = await voDo('learn', { name, out, lines });
    if (d) toast(`Added to ${esc(name)}'s samples. Check your other clips again?`, { kind: 'ok', action: 'Check again', ms: 12000, onAction: () => voDo('again') });
  } }));
}

// ---------- settings ----------
function openVoicesPane() {
  const t = trSet();
  VO.pickModel = t.voiceModel;
  $('#voOn').checked = t.voices !== false; $('#voMe').value = t.me || ''; $('#voSure').value = Math.round((t.sure || 0.9) * 100);
  showSure(); VO.box = ''; renderVoiceBox(true); pollVoicesSoon(0);
}
const voicesPaneValues = () => ({ voices: $('#voOn').checked, me: $('#voMe').value, sure: +$('#voSure').value / 100, voiceModel: $('#voModel').value || trSet().voiceModel });
function showSure() { $('#voSureVal').textContent = $('#voSure').value + '%'; }
$('#voSure').addEventListener('input', showSure);
$('#voOn').addEventListener('change', () => renderVoiceBox());
$('#voModel').addEventListener('change', e => { VO.pickModel = e.target.value; renderVoiceBox(); });
// opening: the window is about to open
function renderVoiceBox(opening) {
  if (!VO.view || !opening && $('#settingsModal').classList.contains('hidden')) return;
  const on = $('#voOn').checked, id = VO.pickModel || VO.view.model;
  $('#voMore').classList.toggle('hidden', !on);
  const options = toArr(VO.view.models).map(m => `<option value="${m.id}"${m.id === id ? ' selected' : ''}>${esc(m.label)}, ${m.mb} MB</option>`).join('');
  if ($('#voModel').innerHTML !== options) { $('#voModel').innerHTML = options; $('#voModel').value = id; }
  const h = voDownloadHTML(id);
  if (h !== VO.box) { VO.box = h; $('#trVoices').innerHTML = h; }
}
