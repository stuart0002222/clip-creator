// Clip Creator: Transcripts: what's being transcribed, adding videos, and the settings.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

const TR = { jobs: [], view: null, timer: null, sig: '', add: null, listening: 0, countTimer: 0, countSeq: 0, over: false };
const TR_MODELS = { 'large-v3-turbo': ['large-v3-turbo (default)', '1.6 GB'], 'large-v3': ['large-v3 (bigger and slower)', '3.1 GB'] };
const trSet = () => cfg.transcripts || {};
const trOn = () => trSet().on !== false;
// While they're off nothing is asked about, except when Settings is open to switch them on.
const trNeeded = () => trOn() || !$('#settingsModal').classList.contains('hidden');

// ---------- on or off ----------
// Off: everything about transcripts goes away, in every screen. What was made stays on the disk.
function trApplyOn() {
  const on = trOn(), changed = document.body.classList.contains('notr') === on;
  document.body.classList.toggle('notr', !on);
  if (!on) {
    if (CS.open) csClose();
    mpStop(); voStop();
    if (UI.screen === 'transcripts') showScreen('library');
  }
  ewShow(); showAutoTranscribe();
  if (!changed) return;
  updateQueueChips();
  if (on) { TR.sig = VO.sig = ''; pollTranscriptsSoon(0); pollVoicesSoon(0); ewLoad(); }
}
const trActive = j => j.state === 'waiting' || j.state === 'working';

// ---------- what's being transcribed ----------
// What one that isn't finished is doing, or waiting for.
function trWaits(j) {
  const v = TR.view || {};
  if (j.state === 'working') return `${j.phase || 'Transcribing'}, ${Math.round(j.progress * 100)}%`;
  if (j.second && !j.voices) return 'Waiting for the second opinion';
  const game = v.game && !j.now ? `Waiting for ${v.game} to close` : '';
  if (j.voices) return game || 'Waiting to find out who\'s talking';
  if (v.whisper && !v.ready) return v.whisper.installing ? 'Waiting for Whisper to be installed' : 'Waiting for Whisper. It has to be set up in Settings';
  return game || 'Waiting to be transcribed';
}
// above the list: what everything is waiting for
function renderTrNote() {
  const v = TR.view; if (!v) return;
  const waiting = TR.jobs.some(j => j.state === 'waiting');
  let note = '';
  if (v.whisper.installing) note = '';   // the queue strip shows the install progress
  else if (!v.ready) note = (v.whisper.outdated ? 'Whisper needs an update for this version of Clip Creator.' : v.whisper.installed ? `The ${esc(v.model)} model isn't downloaded yet.` : "Whisper isn't installed yet.") + ' <button class="linkbtn" data-tr="setup">Set up in Settings</button>';
  else if (v.game && waiting) note = `Waiting for <b>${esc(v.game)}</b> to close. <button class="linkbtn" data-tr="notgame">That's not a game</button>`;
  $('#trNote').innerHTML = note;
  $('#trNote').classList.toggle('hidden', !note);
}
async function pollTranscripts() {
  if (!trNeeded()) return;
  let v; try { v = await api('/api/tr/view'); } catch (e) { return; }
  TR.view = v; TR.jobs = toArr(v.jobs);
  const sig = JSON.stringify(v);
  if (sig !== TR.sig) {
    TR.sig = sig;
    renderTrNote();
    if (!$('#settingsModal').classList.contains('hidden')) renderWhisperBox();
    $('#trCount').textContent = v.toCheck; $('#trCount').classList.toggle('hidden', !v.toCheck);
    updateQueueChips(); if (typeof updateWindowTitle === 'function') updateWindowTitle(); showAutoTranscribe(); ckJobs(); ewJobs(); svRender(); renderTrQueue();
    if (!$('#settingsModal').classList.contains('hidden')) renderDbImport();
  }
}
function pollTranscriptsSoon(ms) {
  clearTimeout(TR.timer);
  TR.timer = setTimeout(async () => {
    await pollTranscripts();
    const busy = TR.jobs.some(trActive) || (TR.view && TR.view.whisper.installing);
    pollTranscriptsSoon(busy || UI.screen === 'transcripts' ? 1000 : 5000);
  }, ms);
}
// what the button at the top says about transcripts
function trChip() {
  if (!trOn()) return '';
  const w = TR.jobs.find(j => j.state === 'working');
  if (w) return 'Transcribing ' + Math.round(w.progress * 100) + '%';
  const n = TR.jobs.filter(j => j.state === 'waiting').length;
  return n ? `${n} to transcribe` : '';
}
async function trAction(id, action, replaceEdits) {
  try { await api('/api/tr/action', { id, action, replaceEdits }); } catch (e) { flash(e.message); }
  pollTranscriptsSoon(0);
}
// Transcripts you've corrected are only replaced if you say so.
async function trRedo(j) {
  let c; try { c = await api('/api/tr/corrected', { id: j.id }); } catch (e) { flash(e.message); return; }
  const names = [c.mic && 'microphone', c.discord && 'voice chat'].filter(Boolean);
  const all = names.length && (!j.mic || c.mic) && (!j.discord || c.discord) && !trSet().second;
  if (all) {
    if (await confirmBox('Replace your corrections?', `You've corrected ${names.length > 1 ? 'both transcripts' : 'the transcript'} of this clip. Redoing it throws away your corrections and the names you gave.`, 'Throw away and redo')) trAction(j.id, 'redo', true);
    return;
  }
  const yes = confirmBox('Transcribe this clip again?', 'Its transcripts are replaced when the new ones are ready. The clip itself is not touched.' +
    (names.length ? `<label class="chk" style="margin-top:14px"><input type="checkbox" id="trRedoAll"><span>Also replace what you've corrected (${names.join(' and ')})<br><span class="muted small">Off: that transcript stays as it is. On: your corrections and the names you gave are lost.</span></span></label>` : ''), 'Redo');
  const box = $('#trRedoAll');
  if (await yes) trAction(j.id, 'redo', !!box && box.checked);
}
$('#trNote').addEventListener('click', async e => {
  const b = e.target.closest('[data-tr]'); if (!b) return;
  if (b.dataset.tr === 'setup') { openSettings('transcripts'); return; }
  try { cfg.transcripts = await api('/api/tr/not-a-game', { name: TR.view.game }); flash(`${esc(TR.view.game)} won't hold up transcripts any more. You can undo that in Settings.`); }
  catch (err) { flash(err.message); }
  pollTranscriptsSoon(0);
});

// ---------- the tickbox in the editor ----------
// The same setting as in Settings > Transcripts, saved straight away.
const AUTO_TR = { error: '' };
function showAutoTranscribe() {
  const on = !!trSet().auto, v = TR.view;
  $('#autoTr').checked = on; csShowMode();
  let note = AUTO_TR.error;
  if (!note && on && v && !v.ready && !v.whisper.installing)
    note = (v.whisper.outdated ? 'Whisper needs an update first.' : v.whisper.installed ? `The ${v.model} model isn't downloaded yet.` : "Whisper isn't installed yet.") + ' Clips wait until then.';
  $('#autoTrNote').innerHTML = note ? esc(note) + ' <button class="linkbtn">Set up in Settings</button>' : '';
}
$('#autoTr').addEventListener('change', async e => {
  AUTO_TR.error = '';
  try { cfg.transcripts = await api('/api/tr/settings', { auto: e.target.checked }); }
  catch (err) { AUTO_TR.error = err.message; }
  showAutoTranscribe();
});
$('#autoTrNote').addEventListener('click', e => { if (e.target.closest('button')) { e.preventDefault(); AUTO_TR.error = ''; openSettings('transcripts'); } });

// ---------- adding clips ----------
async function trPick(what) {
  let r;
  try { r = await api('/api/tr/pick', { what }); } catch (e) { flash(e.message); return; }
  if (r.canceled) return;
  if (!toArr(r.clips).length) { flash('No .mp4 or .mkv clips in that folder.'); return; }
  openTranscribe(toArr(r.clips));
}
// "Show", after adding: the list that has them in it
async function trShowAdded(c) {
  await pollTranscripts();
  const j = TR.jobs.find(x => x.clip === c.path);
  if (j) openTranscript(j.out); else { showScreen('transcripts'); svView('list'); }
}
function trackOptions(sel, tracks, chosen, none) {
  const list = tracks.length ? tracks : [1, 2, 3, 4, 5, 6].map(track => ({ track, title: '' }));
  if (chosen && !list.some(t => t.track === chosen)) list.push({ track: chosen, title: '' });
  $(sel).innerHTML = `<option value="0">${none}</option>` + list.map(t =>
    `<option value="${t.track}"${t.track === chosen ? ' selected' : ''}>Track ${t.track}${t.title ? ' · ' + esc(t.title) : ''}</option>`).join('');
}
async function openTranscribe(clips, immich) {
  let r;
  const find = trSet().find !== false;
  TR.immich = immich ? Object.assign({ path: clips[0] }, immich) : null;
  try { r = await api('/api/tr/scan', { clips, find }, 120000); } catch (e) { TR.immich = null; flash(e.message); return; }
  TR.add = toArr(r.clips); TR.tracks = toArr(r.tracks);
  $('#trAddFind').checked = find;
  trackOptions('#trAddMic', toArr(r.tracks), trSet().mic, "Don't transcribe");
  trackOptions('#trAddDiscord', toArr(r.tracks), trSet().discord, "Don't transcribe");
  $('#trRedo').checked = $('#trReplace').checked = false;
  $('#trAddErr').textContent = '';
  $('#trAddTitle').textContent = clips.length === 1 ? 'Transcribe this clip' : `Transcribe ${clips.length} clips`;
  showTrAdd();
  openModal('#trModal');
}
// what was found in one video, in words
function trFoundText(found, tracks) {
  const [mic, dis] = toArr(found), name = n => { const t = tracks.find(x => x.track === n); return `track ${n}${t && t.title ? ` (${t.title})` : ''}`; };
  if (!mic && !dis) return 'No sound was found.';
  if (!mic) return `Everybody is read from ${name(dis)}.`;
  return `Your microphone is ${name(mic)}` + (dis ? `, and everybody else is on ${name(dis)}.` : '. No track with other people was found.');
}
// Goes through the videos when that's switched on here: it wasn't done yet.
async function trFindNow() {
  if (!$('#trAddFind').checked || TR.add.every(c => c.found)) return;
  const add = TR.add;
  $('#trAddGo').disabled = true; $('#trAddFound').textContent = 'Looking…';
  let r; try { r = await api('/api/tr/scan', { clips: add.map(c => c.path), find: true }, 120000); }
  catch (e) { $('#trAddFind').checked = false; $('#trAddErr').textContent = e.message; return; }
  if (TR.add === add) TR.add = toArr(r.clips);
}
function showTrAdd() {
  const find = $('#trAddFind').checked, mic = +$('#trAddMic').value, dis = +$('#trAddDiscord').value, redo = $('#trRedo').checked;
  $('#trAddTracks').classList.toggle('hidden', find);
  // the tracks of each one: [microphone, voice chat]
  const want = c => find ? toArr(c.found) : [mic, dis], any = c => want(c).some(Boolean), some = TR.add.some(any);
  const alone = find ? TR.add.filter(c => { const [m, d] = want(c); return !m && d; }).length : 0, silent = find ? TR.add.filter(c => !any(c)).length : 0;
  $('#trAddFound').textContent = !find ? '' : TR.add.length === 1 ? trFoundText(TR.add[0].found, TR.tracks)
    : [alone < TR.add.length - silent ? `${TR.add.length - silent - alone} with a microphone track of its own` : '', alone ? `${alone} where everybody is read from one track` : '', silent ? `${silent} without sound` : ''].filter(Boolean).join(', ') + '.';
  const all = TR.add.filter(c => any(c) && (!want(c)[0] || c.mic) && (!want(c)[1] || c.discord));
  // the words are there, but not who said them: only that is done then
  const unnamed = all.filter(c => c.speakers === false).length, have = all.length - (redo ? 0 : unnamed);
  // corrected transcripts are left alone, unless they're to be replaced
  const fixed = c => ['mic', 'discord'].filter((r, i) => want(c)[i] && toArr(c.corrected).includes(r)).length;
  const withFixes = TR.add.filter(fixed).length, wanted = c => want(c).filter(Boolean).length, replace = $('#trReplace').checked;
  const kept = redo && !replace && !trSet().second ? TR.add.filter(c => any(c) && fixed(c) === wanted(c)).length : 0;
  const n = TR.add.length - silent - (redo ? kept : have);
  $('#trReplaceField').classList.toggle('hidden', !redo || !withFixes);
  $('#trReplaceNote').textContent = `You've corrected ${withFixes === 1 && TR.add.length === 1 ? 'this clip' : withFixes + ' of these clips'}. ${replace ? 'Those corrections and the names you gave will be lost.' : 'Corrected transcripts stay as they are.'}`;
  const names = unnamed && !redo && some ? ` ${unnamed} ${unnamed === 1 ? 'has its' : 'have their'} words already. Only who's talking is added.` : '';
  $('#trAddInfo').textContent = (have && some ? `${have} already ${have === 1 ? 'has' : 'have'} ${find ? 'a transcript' : mic && dis ? 'both transcripts' : 'that transcript'}${redo ? ' and will be done again' + (withFixes && !replace ? ', except what you\'ve corrected' : '') : ', so ' + (have === 1 ? "it's" : "they're") + ' skipped'}.` : '') + names;
  $('#trRedoField').classList.toggle('hidden', !TR.add.some(c => c.mic || c.discord));
  $('#trAddGo').disabled = !some || !n;
  $('#trAddGo').textContent = n > 1 ? `Add ${n} to the queue` : 'Add to the queue';
}
for (const s of ['#trAddFind', '#trAddMic', '#trAddDiscord', '#trRedo', '#trReplace']) $(s).addEventListener('change', async () => { $('#trAddErr').textContent = ''; await trFindNow(); showTrAdd(); });
const closeTrAdd = () => { TR.immich = null; closeModal('#trModal'); };
$('#trAddCancel').onclick = closeTrAdd;
$('#trModal').addEventListener('mousedown', e => { if (e.target === $('#trModal')) closeTrAdd(); });
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && !$('#trModal').classList.contains('hidden')) { e.preventDefault(); closeTrAdd(); }
});
$('#trAddGo').onclick = async () => {
  try {
    const r = await api('/api/tr/add', { clips: TR.add.map(c => c.path), find: $('#trAddFind').checked, mic: +$('#trAddMic').value, discord: +$('#trAddDiscord').value, redo: $('#trRedo').checked, replaceEdits: $('#trReplace').checked }, 120000);
    const first = TR.add[0];
    if (TR.immich) {
      try { await api('/api/tr/link-immich', { path: TR.immich.path, id: TR.immich.id, name: TR.immich.name }); } catch (e) { }
    }
    closeTrAdd();
    const bits = [`${r.added} added to the queue`];
    if (r.skipped) bits.push(`${r.skipped} skipped`);
    if (r.queued) bits.push(`${r.queued} already waiting`);
    toast(bits.join(', ') + '.', { kind: 'ok', action: 'Show', onAction: () => trShowAdded(first) });
    pollTranscriptsSoon(0);
  } catch (e) { $('#trAddErr').textContent = e.message; }
};

// ---------- settings ----------
function openTranscriptsPane() {
  const t = trSet();
  $('#trOn').checked = trOn(); TR.find = t.find !== false;
  $('#trLang').innerHTML = trLanguages(t.language || 'auto');
  showTrOn(); showTrFind();
  $('#trAuto').checked = !!t.auto; $('#trWhole').checked = !!t.whole; $('#trOpen').checked = !!t.onOpen;
  trackOptions('#trMic', [], t.mic, 'Not set');
  trackOptions('#trDiscord', [], t.discord, 'Not set');
  $('#trModel').innerHTML = Object.entries(TR_MODELS).map(([id, [name]]) => `<option value="${id}"${id === t.model ? ' selected' : ''}>${name}</option>`).join('');
  $('#trGpu').value = t.gpu || 'balanced';
  $('#trWords').value = t.words || ''; $('#trWordsOn').checked = t.wordsOn !== false;
  $('#trSrt').checked = !!t.srt; $('#trSecond').checked = !!t.second;
  $('#trZip').checked = t.zip !== false; $('#trCaption').checked = t.caption !== false; $('#trDropSource').checked = !!t.dropSource; $('#trTidy').checked = t.clearOld !== false;
  TR.folder = t.folder || ''; TR.openFolder = t.openFolder || '';
  $('#trGames').value = toArr(t.games).join('\n'); $('#trNotGames').value = toArr(t.notGames).join('\n');
  $('#trDbHost').value = t.dbHost || '';
  $('#trDbPort').value = t.dbPort || 5433;
  $('#trDbName').value = t.dbName || 'clipcreator';
  $('#trDbUser').value = t.dbUser || 'clipcreator';
  $('#trDbPass').value = '';
  $('#trDbPass').placeholder = t.dbHasPass ? 'Saved password. Leave empty to keep.' : 'Database password';
  $('#trDbPassNote').textContent = t.dbHasPass ? 'A password is saved for these server details. Leave empty to keep it. It is encrypted for your Windows user.' : 'Encrypted for your Windows user.';
  $('#trServer').checked = !!t.server;
  const dbr = $('#trDbResult'); dbr.classList.add('hidden'); dbr.textContent = '';
  renderDbImport();
  $('#trErr').classList.add('hidden');
  $('#trTracks').innerHTML = '';
  $('#trListenWrap').open = false;
  showTrFolder(); countWords(); renderWhisperBox(); openVoicesPane(); pollTranscriptsSoon(0);
}
function transcriptsPaneValues() {
  const lines = s => $(s).value.split('\n').map(x => x.trim()).filter(Boolean);
  return {
    on: $('#trOn').checked, find: TR.find, language: $('#trLang').value, auto: $('#trAuto').checked, whole: $('#trWhole').checked, onOpen: $('#trOpen').checked, openFolder: TR.openFolder, mic: +$('#trMic').value, discord: +$('#trDiscord').value,
    model: $('#trModel').value, gpu: $('#trGpu').value, words: $('#trWords').value, wordsOn: $('#trWordsOn').checked,
    srt: $('#trSrt').checked, caption: $('#trCaption').checked, dropSource: $('#trDropSource').checked, second: $('#trSecond').checked, folder: TR.folder, zip: $('#trZip').checked, clearOld: $('#trTidy').checked, games: lines('#trGames'), notGames: lines('#trNotGames'), ...voicesPaneValues(),
    dbHost: $('#trDbHost').value.trim(), dbPort: +$('#trDbPort').value, dbName: $('#trDbName').value.trim(), dbUser: $('#trDbUser').value.trim(), dbPass: $('#trDbPass').value,
    server: $('#trServer').checked,
  };
}
function renderDbImport() {
  const el = $('#trDbImportNote'); if (!el) return;
  const s = (TR.view && TR.view.server) || {}, im = s.import || {};
  let txt = '';
  if (!s.enabled) txt = 'Switch on the transcript server and save first.';
  else if (im.running) txt = `Sending existing clip transcripts: ${im.done} of ${im.total}...`;
  else if (im.started) {
    const sent = Math.max(0, im.done - im.failed - (im.skipped || 0));
    const parts = [`Sent ${sent} clip transcript${sent === 1 ? '' : 's'}.`];
    if (im.skipped) parts.push(`${im.skipped} already on the server, left as they were.`);
    if (im.failed) parts.push(`${im.failed} failed${im.error ? ': ' + im.error : ''}.`);
    txt = parts.join(' ') + (s.pending ? ` ${s.pending} still waiting to upload.` : '');
  }
  else if (s.pending) txt = `${s.pending} change${s.pending === 1 ? '' : 's'} waiting to upload.`;
  el.textContent = txt;
  const b = $('#trDbImport');
  if (b) b.disabled = !s.enabled || !!im.running;
}
function showTrOn() {
  const on = $('#trOn').checked;
  $('#trRest').classList.toggle('hidden', !on);
  $('#trOnNote').textContent = on ? 'Turns what\'s said in your clips and recordings into text, on this PC.'
    : 'Off: nothing is transcribed and nothing about transcripts shows in the app. The transcripts, voices and settings you have are kept, and come back when you switch this on again.';
}
$('#trOn').addEventListener('change', showTrOn);
function showTrFind() {
  document.querySelectorAll('#trFindSeg button').forEach(b => { const on = !!b.dataset.find === TR.find; b.classList.toggle('on', on); b.setAttribute('aria-pressed', on); });
  $('#trFindNote').classList.toggle('hidden', !TR.find); $('#trFixed').classList.toggle('hidden', TR.find);
}
$('#trFindSeg').addEventListener('click', e => { const b = e.target.closest('[data-find]'); if (b) { TR.find = !!b.dataset.find; showTrFind(); } });
// Whisper knows more of them. One that was chosen another way stays in the list.
const TR_LANGUAGES = 'ar bg ca cs da de el en es et fi fr he hi hr hu id it ja ko lt lv ms nl no pl pt ro ru sk sl sr sv ta th tl tr uk ur vi zh'.split(' ');
function trLanguages(chosen) {
  const names = new Intl.DisplayNames(['en'], { type: 'language' }), list = TR_LANGUAGES.includes(chosen) || chosen === 'auto' ? TR_LANGUAGES : [...TR_LANGUAGES, chosen];
  const option = (id, name) => `<option value="${id}"${id === chosen ? ' selected' : ''}>${esc(name)}</option>`;
  return option('auto', 'Find it out for each track') + list.map(id => [id, names.of(id)]).sort((a, b) => a[1].localeCompare(b[1])).map(x => option(...x)).join('');
}
function showTrFolder() {
  $('#trFolderPath').textContent = TR.folder || (TR.view ? TR.view.defaultFolder : 'Transcripts, next to Clip Creator');
  $('#trFolderReset').classList.toggle('hidden', !TR.folder);
  $('#trOpenRow').classList.toggle('hidden', !$('#trOpen').checked);
  $('#trOpenPath').textContent = TR.openFolder || cfg.sourceFolder || 'Your library folder';
  $('#trOpenReset').classList.toggle('hidden', !TR.openFolder);
  const n = TR.view ? TR.view.cleared : 0;
  $('#trCleared').textContent = n ? `${n === 1 ? 'The transcripts of 1 video' : `The transcripts of ${n} videos`} went to the Recycle Bin since Clip Creator opened.` : '';
}
$('#trOpen').addEventListener('change', showTrFolder);
$('#trOpenBtn').onclick = async () => { const r = await api('/api/tr/pick', { what: 'open' }).catch(() => ({})); if (r.folder) { TR.openFolder = r.folder; showTrFolder(); } };
$('#trOpenReset').onclick = () => { TR.openFolder = ''; showTrFolder(); };
// Switching that on can put a lot in the queue, so say how much first. False = don't save.
async function trOpenAgreed() {
  const was = trSet();
  if (!$('#trOn').checked || !$('#trOpen').checked || (trOn() && was.onOpen && (was.openFolder || '') === TR.openFolder)) return true;
  const { count, folder } = await api('/api/tr/open-count', { folder: TR.openFolder }, 120000);
  if (!count) return true; // nothing to warn about
  return confirmBox(`Transcribe ${count === 1 ? '1 video' : count + ' videos'}?`, `${count === 1 ? 'It goes' : 'They go'} into the queue now, the newest first:<br><b>${esc(folder)}</b><br><br>${count > 1 ? 'That can take a long time. ' : ''}It runs in the background, waits while a game is running, and your own clips go first. You can cancel it under Transcripts.`, count === 1 ? 'Transcribe it' : 'Transcribe them');
}
$('#trFolderBtn').onclick = async () => { const r = await api('/api/tr/pick', { what: 'out' }).catch(() => ({})); if (r.folder) { TR.folder = r.folder; showTrFolder(); } };
$('#trFolderReset').onclick = () => { TR.folder = ''; showTrFolder(); };

// Whisper: installing and removing
function renderWhisperBox() {
  const v = TR.view; if (!v) return;
  const w = v.whisper, model = $('#trModel').value || v.model, has = toArr(w.models).includes(model);
  const size = TR_MODELS[model][1];
  let h;
  if (w.installing) {
    const p = w.progress >= 0 ? Math.round(w.progress * 100) : null;
    h = `<div>${esc(w.phase)}${p === null ? '' : ' · ' + p + '%'}</div>${p === null ? '' : `<div class="bar"><div style="width:${p}%"></div></div>`}` +
      '<div class="muted small">You can close Settings and keep working.</div><button data-w="stop">Stop</button>';
  } else if (!w.installed) {
    h = '<div>Whisper isn\'t installed. It downloads about 3 GB and needs 8 GB free while installing. After that it works without the internet, and your audio never leaves this PC.</div>' +
      `<div class="muted small">Goes into ${esc(w.folder)}</div><button class="primary" data-w="install">Install Whisper</button>`;
  } else {
    h = `<div><span class="qok">Whisper is installed.</span> <span class="muted small">${esc(w.folder)}</span></div>` +
      (w.outdated ? `<div>It needs an update for this version of Clip Creator (about 1.3 GB${has ? '' : ', plus ' + size + ' for the model'}). The old version is removed.</div><button class="primary" data-w="install">Update Whisper</button> ` : has ? '' : `<div>The ${esc(model)} model isn't downloaded yet.</div><button class="primary" data-w="install">Download it (${size})</button> `) +
      '<button data-w="remove">Remove Whisper…</button>';
  }
  if (w.error) h += `<div class="qerr">${esc(w.error)}</div>`;
  if (w.warning) h += `<div class="qwarn">${esc(w.warning)}</div>`;
  if (h !== TR.box) { TR.box = h; $('#trWhisper').innerHTML = h; }
  $('#trSecondBox').innerHTML = w.installing ? ''
    : w.parakeet ? '<span class="qok">Parakeet is downloaded.</span> <button class="linkbtn" data-w="remove-parakeet">Remove it</button>'
    : !$('#trSecond').checked ? '' : !w.installed || w.outdated ? `${w.installed ? 'Update' : 'Install'} Whisper first, then download Parakeet here.`
    : 'Parakeet isn\'t downloaded yet. <button data-w="parakeet">Download it (0.65 GB)</button>';
  showTrFolder();
}
$('#trDbImport').onclick = async () => {
  const note = $('#trDbImportNote');
  try {
    const r = await api('/api/tr/db-import', {});
    note.textContent = `Sending ${r.total || 0} existing clip transcript${r.total === 1 ? '' : 's'}...`;
    pollTranscriptsSoon(0);
  } catch (e) {
    note.textContent = e.message;
  }
};
$('#trDbTest').onclick = async () => {
  const el = $('#trDbResult'), b = $('#trDbTest');
  el.classList.remove('hidden'); el.className = 'status'; el.textContent = 'Testing...';
  b.disabled = true;
  try {
    const r = await api('/api/tr/db-test', {
      host: $('#trDbHost').value.trim(), port: +$('#trDbPort').value,
      database: $('#trDbName').value.trim(), user: $('#trDbUser').value.trim(), password: $('#trDbPass').value,
    });
    el.className = 'status ' + (r.ok ? (r.immichOk === false ? 'warn' : 'ok') : 'err');
    el.textContent = r.msg || (r.ok ? 'Connected.' : 'Could not connect.');
  } catch (e) {
    el.className = 'status err'; el.textContent = e.message;
  } finally {
    b.disabled = false;
  }
};
$('#trModel').addEventListener('change', renderWhisperBox);
$('#trSecond').addEventListener('change', renderWhisperBox);
$('#trSecondBox').addEventListener('click', whisperButton);
$('#trWhisper').addEventListener('click', whisperButton);
async function whisperButton(e) {
  const b = e.target.closest('[data-w]'); if (!b) return;
  const w = b.dataset.w;
  if (w === 'remove' && !(await confirmBox('Remove Whisper?', 'Deletes Whisper, Parakeet and their models from this PC to free the space. Your transcripts and settings are kept.', 'Remove'))) return;
  b.disabled = true;
  const [call, model] = { install: ['install', $('#trModel').value], parakeet: ['install', 'parakeet-tdt-0.6b-v2'],
    stop: ['cancel-install'], remove: ['uninstall'], 'remove-parakeet': ['remove-parakeet'] }[w];
  try { await api('/api/tr/' + call, { model }, 120000); }
  catch (err) { flash(err.message); }
  TR.box = ''; TR.sig = ''; pollTranscriptsSoon(0);
}

// the word list's length, measured by the model itself
function countWords() {
  clearTimeout(TR.countTimer);
  const seq = ++TR.countSeq, el = $('#trWordCount');
  if (!$('#trWords').value.trim()) { el.textContent = ''; TR.over = false; return; }
  TR.countTimer = setTimeout(async () => {
    let r; try { r = await api('/api/tr/count', { words: $('#trWords').value }); } catch (e) { return; }
    if (seq !== TR.countSeq) return;
    TR.over = r.count !== null && r.count > r.limit;
    el.className = 'small ' + (TR.over ? 'qerr' : r.count > 60 ? 'qwarn' : 'muted');
    el.textContent = r.count === null ? "The length is checked once Whisper is installed."
      : TR.over ? `Too long: ${r.count} of ${r.limit}. Take some words out, or it can't be saved.`
      : `Uses ${r.count} of the ${r.limit} word pieces Whisper has room for${r.count > 60 ? '. A long list makes Whisper more likely to insert words nobody said' : ''}.`;
  }, 400);
}
$('#trWords').addEventListener('input', countWords);

// listening to the tracks, to tell which is which
async function trLoadTracks(clip) {
  const el = $('#trTracks'); el.textContent = 'Reading…';
  let r; try { r = await api('/api/tr/tracks', { clip }); } catch (e) { el.textContent = e.message; return; }
  const list = toArr(r.tracks);
  if (!list.length) { el.innerHTML = '<div class="muted small">No clip to check yet. Choose one.</div>'; return; }
  el.innerHTML = `<div class="muted small">${esc(r.name)}</div><div class="muted small">By their names: ${esc(trFoundText(r.found, list))}</div>` + list.map(t =>
    `<div class="trtrack"><b>Track ${t.track}</b><span class="muted">${esc(t.title)}</span><button class="icon" data-listen="${t.track}">&#9654; Listen</button><span class="small muted" data-peak="${t.track}"></span></div>`).join('');
}
$('#trListenWrap').addEventListener('toggle', () => { if ($('#trListenWrap').open) { if (!$('#trTracks').innerHTML) trLoadTracks(''); } else trStop(); });
$('#trOther').onclick = async () => { trStop(); const r = await api('/api/tr/pick', { what: 'files' }).catch(() => ({})); const c = toArr(r.clips)[0]; if (c) trLoadTracks(c); };
function trStop() {
  const a = $('#trAudio'); a.pause(); a.removeAttribute('src'); TR.listening = 0;
  document.querySelectorAll('[data-listen]').forEach(b => { b.innerHTML = '&#9654; Listen'; });
}
$('#trTracks').addEventListener('click', async e => {
  const b = e.target.closest('[data-listen]'); if (!b) return;
  const n = +b.dataset.listen, was = TR.listening === n;
  trStop();
  if (was) return;
  TR.listening = n; b.textContent = 'Reading…';
  let r; try { r = await api('/api/tr/listen', { track: n }, 120000); } catch (err) { flash(err.message); trStop(); return; }
  $(`[data-peak="${n}"]`).textContent = r.peak < -50 ? 'Silent in this part' : '';
  if (TR.listening !== n) return;
  b.innerHTML = '&#9632; Stop';
  const a = $('#trAudio'); a.src = mediaSrc(`/media/listen?track=${n}&t=${Date.now()}`); a.volume = AU.vol || 1; a.play().catch(() => {});
});
$('#trAudio').addEventListener('ended', trStop);
