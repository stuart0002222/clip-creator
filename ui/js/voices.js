// Clip Creator: Voices: the part of the Transcripts screen with that name, naming new voices, and their settings.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// heard: the samples that were started (nobody has to sit through to the end), so a voice isn't named without listening to it.
// offers: the toasts that asked whether a line may be a sample.
// open: whose samples are showing. playing: what's to be played, the first of it now.
const VO = { view: null, sig: '', timer: 0, heard: new Set(), open: '', playing: [], seq: 0, again: 0, only: '', q: '', sel: '', box: '', offers: [] };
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
  const vc = $('#voCount'); if (vc) { vc.textContent = n || ''; vc.classList.toggle('hidden', !n); }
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
function voNewCardHTML(v) {
  const clips = toArr(v.clips), samples = toArr(v.samples), heard = voHeard(v), need = voNeeded(v), ready = heard >= need, dis = ready ? '' : ' disabled';
  const names = [...new Set([...voPeople().map(p => p.name), ...ckFriends()])], first = v.like && names.includes(v.like) ? [v.like] : [];
  const chip = n => `<button data-v="is" data-name="${esc(n)}"${dis}><span class="ckdot" style="background:${ckColor(n)}"></span>${n === v.like ? `Maybe ${esc(n)}` : esc(n)}</button>`;
  return `<div class="vocard vonew" data-voice="${esc(v.id)}">` +
    `<div class="vohead"><span class="voavatar big" style="--c:var(--accent)">?</span><div><h2>Who is this?</h2><div class="muted small">${clips.length > 1 ? `Heard in ${clips.length} clips` : esc(clips[0] || 'Their voice')}${v.like ? ` · sounds like ${esc(v.like)}` : ''}</div></div><span class="voprogress${ready ? ' ok' : ''}">Heard ${heard} of ${need}</span></div>` +
    `<div class="vosamplesbig">${samples.map((s, i) => `<button class="vosamplebtn${VO.heard.has(s.id) ? ' heard' : ''}" data-vplay="${esc(s.id)}" title="From ${esc(s.clip || '')}">&#9654; Sample ${i + 1} <span class="muted">${voSecs(s.secs)}</span>${VO.heard.has(s.id) ? ' &#10003;' : ''}</button>`).join('')}${samples.length > 1 ? '<button class="pillbtn" data-v="all">Play all</button>' : ''}</div>` +
    (ready ? '' : `<div class="muted small">Play ${need === 1 ? 'the sample' : heard ? 'one more sample' : 'two of the samples'} to switch on Save. They should all be the same person.</div>`) +
    (names.length ? `<div class="vchips">${[...first, ...names.filter(n => !first.includes(n))].map(chip).join('')}</div>` : '') +
    `<form class="vname"><input type="text" id="vn-${esc(v.id)}" class="vinput" maxlength="40" autocomplete="off" spellcheck="false" placeholder="${names.length ? 'Or type a new name' : 'Type a name'}" aria-label="Name"><button class="primary"${dis}>Save</button></form>` +
    `<div class="vonewfoot"><button class="linkbtn" data-v="skip">${v.skipped ? 'Unskip this voice' : 'Skip: don\'t ask again'}</button><span class="muted small">${v.skipped ? 'Skipped voices stay here until you name them or unskip them.' : 'You can still name it later, under Skipped.'}</span></div></div>`;
}
function voPersonHTML(v) {
  const samples = toArr(v.samples), n = samples.length, clips = new Set(samples.map(s => s.clip).filter(Boolean));
  const rows = samples.map((s, i) => `<div class="vosamplerow"><button class="vosamplebtn small" data-vplay="${esc(s.id)}" title="Play this sample">&#9654; ${voSecs(s.secs)}</button>` +
    `<select data-v="kind" data-s="${esc(s.id)}" title="What kind of sample is this?" aria-label="What kind of sample is this?">${VO_KINDS.map(k => `<option${k === s.kind ? ' selected' : ''}>${k}</option>`).join('')}</select>` +
    `<span class="voclip muted small" title="${esc(s.clip || '')}">${esc(s.clip || 'From a clip')}</span>` +
    `<button class="icon ghost" data-v="sample" data-s="${esc(s.id)}" title="Move or delete this sample" aria-label="Move or delete sample ${i + 1}">&#8943;</button></div>`).join('');
  return `<div class="vocard voperson" data-voice="${esc(v.id)}">` +
    `<div class="vohead"><span class="voavatar big" style="--c:${ckColor(v.name)}">${esc(((v.name || '?').trim().charAt(0) || '?').toUpperCase())}</span><div><h2>${esc(v.name)}</h2><div class="muted small">${n} sample${n === 1 ? '' : 's'}${clips.size ? ` from ${clips.size} clip${clips.size === 1 ? '' : 's'}` : ''} · compared with ${esc(v.model || '')}</div></div>` +
    `<div class="voheadactions"><button class="pillbtn" data-v="all"${n ? '' : ' disabled'}>&#9654; Play all</button><button class="pillbtn" data-v="find" title="Everything they said, in every clip and recording">Find their lines</button><button class="round" data-v="menu" title="More" aria-label="More">&#8943;</button></div></div>` +
    `<div class="vopanel">${n ? `<div class="vosamplerows">${rows}</div>` : `<div class="ckempty">No samples yet. Re-record samples from lines ${esc(v.name)} said in your clips.</div>`}<div class="muted small">A few different samples work best: normal talking, laughing, shouting. Samples are compared with ${esc(v.model || '')}.</div></div></div>`;
}
function voRowHTML(v) {
  const named = !!v.name, n = toArr(v.samples).length, clips = toArr(v.clips);
  const label = named ? v.name : (v.skipped ? 'Skipped voice' : 'New voice');
  const sub = named ? `${n} sample${n === 1 ? '' : 's'}${clips.length ? ` · ${clips.length} clip${clips.length === 1 ? '' : 's'}` : ''}` : (v.skipped ? 'Name it if you recognise the voice' : `${n} sample${n === 1 ? '' : 's'} · needs a name`);
  return `<button class="vorow${named ? '' : ' new'}${v.skipped ? ' skipped' : ''}${VO.sel === v.id ? ' on' : ''}" data-vsel="${esc(v.id)}"><span class="voavatar" style="--c:${named ? ckColor(v.name) : 'var(--accent)'}">${named ? esc(((v.name.trim().charAt(0)) || '?').toUpperCase()) : '?'}</span><span class="voname"><b>${esc(label)}</b><span>${esc(sub)}</span></span>${named ? `<span class="vobadge" title="Samples">${n}</span>` : (v.like ? `<span class="volike" title="Sounds like ${esc(v.like)}">~${esc(v.like)}</span>` : '')}</button>`;
}
function voLeftHTML(fresh, people, skipped) {
  const q = (VO.q || '').trim().toLowerCase();
  const match = s => !q || s.toLowerCase().includes(q);
  const f = fresh.filter(v => match('new voice ' + (v.like || '')));
  const p = people.filter(v => match(v.name || ''));
  const k = skipped.filter(v => match('skipped voice ' + (v.like || '')));
  let h = `<label class="searchbox vsearch"><svg class="i" width="16" height="16" viewBox="0 0 24 24" aria-hidden="true"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.6-3.6"/></svg><input type="search" id="voQ" placeholder="Search people" value="${esc(VO.q || '')}" autocomplete="off" spellcheck="false" aria-label="Search people"></label>`;
  if (f.length) h += `<div class="vosection"><div class="votitle2">Needs a name<span class="cnt">${f.length}</span></div><div class="vorows">${f.map(voRowHTML).join('')}</div></div>`;
  if (p.length) h += `<div class="vosection"><div class="votitle2">People<span class="cnt">${p.length}</span></div><div class="vorows">${p.map(voRowHTML).join('')}</div></div>`;
  if (k.length) h += `<details class="vskipped"${VO.skipOpen ? ' open' : ''}><summary>Skipped (${k.length})</summary><div class="vorows">${k.map(voRowHTML).join('')}</div></details>`;
  if (q && !f.length && !p.length && !k.length) h += `<div class="ckempty svempty"><div class="svemptyart">?</div><b>No matches</b><span>No voices or people match “${esc(VO.q.trim())}”.</span></div>`;
  return h;
}
function voStageHTML(sel) {
  const setup = voSetupHTML();
  let h = '';
  if (setup) h += `<div class="vopanel">${setup}</div>`;
  if (sel) h += sel.name ? voPersonHTML(sel) : voNewCardHTML(sel);
  else if (!setup) h += `<div class="ckempty svempty"><div class="svemptyart">&#9835;</div><b>No voices yet</b><span>They show up here after a clip with other people in it is transcribed. For a clip that already has a transcript, use Add videos: only the voices are done then.</span><button class="pillbtn" data-v="add-videos">Add videos</button></div>`;
  return h;
}
function voInspectHTML(sel) {
  const v = VO.view;
  let h = '';
  if (sel) {
    if (sel.name) {
      const n = toArr(sel.samples).length;
      h += `<div class="vopanel votips"><div class="svtiplabel">About ${esc(sel.name)}</div><ul><li>${n} sample${n === 1 ? '' : 's'} saved for recognising ${esc(sel.name)}.</li><li>New clips get the name automatically once they are transcribed.</li><li>Rename, merge or re-record from the &#8943; menu.</li></ul></div>`;
    } else {
      h += `<div class="vopanel votips"><div class="svtiplabel">Naming a voice</div><ul><li>Listen to at least ${voNeeded(sel)} sample${voNeeded(sel) === 1 ? '' : 's'} before saving.</li><li>All the samples should be the same person.</li><li>Pick a suggested name or type a new one.</li></ul></div>`;
    }
  }
  if (v.on && v.ready) {
    h += `<div class="vopanel"><div class="svtiplabel">Earlier clips</div>${v.again ? '<span class="muted small">Updating the names in your transcripts…</span>' : '<span class="muted small">Re-runs speaker matching on earlier clips using the samples you have now. Names you gave by hand and words you corrected stay as they are.</span><button class="pillbtn" data-v="again">Check earlier clips again</button>'}</div>`;
    h += `<div class="vopanel">${voTestHTML()}</div>`;
  }
  return h;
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
  const fresh = voNew(), people = voPeople(), skipped = voAll().filter(v => !v.name && v.skipped), all = voAll();
  if (!VO.sel || !all.some(v => v.id === VO.sel)) VO.sel = (fresh[0] || people[0] || skipped[0] || {}).id || '';
  const sel = all.find(v => v.id === VO.sel) || null;
  const h = `<div class="vomain"><aside class="voleft" data-vscroll="left">${voLeftHTML(fresh, people, skipped)}</aside><section class="vostage" data-vscroll="stage">${voStageHTML(sel)}</section><aside class="voinspect" data-vscroll="inspect">${voInspectHTML(sel)}</aside></div>`;
  voFill(box, h);
  if (typeof clipPlacePanel === 'function') clipPlacePanel();
}
// Replaces the HTML without losing a name that's being typed, the search text, or where the lists were scrolled.
function voFill(box, h) {
  if (box.dataset.html === h) { voMarks(); return; }
  const typed = [...box.querySelectorAll('.vinput, #voQ')].filter(i => i.value).map(i => [i.id, i.value]);
  const at = document.activeElement && box.contains(document.activeElement) ? document.activeElement : null;
  const sel = at && at.tagName === 'INPUT' && at.selectionStart !== null ? [at.selectionStart, at.selectionEnd] : null;
  const find = id => box.querySelector(`[id="${CSS.escape(id)}"]`);
  // an open list would close under the mouse
  if (at && at.tagName === 'SELECT' && CSS.supports('selector(:open)') && at.matches(':open')) return;
  const scrolls = {};
  box.querySelectorAll('[data-vscroll]').forEach(el => { scrolls[el.dataset.vscroll] = el.scrollTop; });
  const top = box.scrollTop;
  box.dataset.html = h; box.innerHTML = h; box.scrollTop = top;
  box.querySelectorAll('[data-vscroll]').forEach(el => { if (scrolls[el.dataset.vscroll] != null) el.scrollTop = scrolls[el.dataset.vscroll]; });
  for (const [id, value] of typed) { const i = find(id); if (i) i.value = value; }
  if (at && at.id) { const i = find(at.id); if (i) { i.focus(); if (sel && i.setSelectionRange) { try { i.setSelectionRange(...sel); } catch (err) {} } } }
  else if (at && at.dataset && at.dataset.vsel) { const row = box.querySelector(`[data-vsel="${CSS.escape(at.dataset.vsel)}"]`); if (row) row.focus(); }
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
  if (r) {
    const next = voNew().find(v => v.id !== id);
    if (next) { VO.sel = next.id; renderVoices(); }
    voStop(); await voTrSettings(); toast(`Saved as ${esc(r.name)}. Their lines get the name, in earlier clips as well.`, { kind: 'ok' });
  }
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
  skip: async v => {
    if (v.skipped) { await voDo('skip', { id: v.id, skipped: false }); return; }
    if (await voDo('skip', { id: v.id })) {
      if (VO.sel === v.id) { const next = voNew().find(x => x.id !== v.id); VO.sel = next ? next.id : ''; renderVoices(); }
      toast('Skipped. You won\'t be asked about this voice again.', { action: 'Undo', onAction: () => voDo('skip', { id: v.id, skipped: false }) });
    }
  },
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
  menu: (v, b) => {
    const r = b.getBoundingClientRect();
    openMenu(r.right - 220, r.bottom + 4, [
      { head: v.name },
      { icon: '&#9998;', label: 'Rename…', run: () => VO_ACTIONS.rename(v) },
      ...(voPeople().length > 1 ? [{ icon: '&#8644;', label: 'Merge with someone…', run: () => VO_ACTIONS.merge(v, b) }] : []),
      { icon: '&#8635;', label: 'Re-record samples…', run: () => VO_ACTIONS.record(v) },
      'sep',
      { icon: '&#128465;', label: 'Delete person…', danger: true, run: () => VO_ACTIONS.delete(v) },
    ]);
  },
};

async function voClick(e) {
  const p = e.target.closest('[data-vplay]');
  if (p) { voPlay([{ key: p.dataset.vplay }]); return; }
  const row = e.target.closest('[data-vsel]');
  if (row) { VO.sel = row.dataset.vsel; VO.open = ''; renderVoices(); return; }
  const b = e.target.closest('button[data-v]'); if (!b) return;
  const card = b.closest('[data-voice]'), v = card && voAll().find(x => x.id === card.dataset.voice), act = b.dataset.v;
  if (v) { VO_ACTIONS[act](v, b); return; }
  if (act === 'add-videos') { b.blur(); $('#svAdd').click(); return; }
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
$('#voList').addEventListener('input', e => { if (e.target.id === 'voQ') { VO.q = e.target.value; renderVoices(); } });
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
