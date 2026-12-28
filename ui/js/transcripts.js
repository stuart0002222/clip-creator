// Clip Creator: Transcripts: the Queue's Transcripts tab, adding clips, and their settings.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

const TR = { jobs: [], view: null, timer: null, sig: '', add: null, listening: 0, countTimer: 0, countSeq: 0, over: false };
const TR_MODELS = { 'large-v3-turbo': ['large-v3-turbo (default)', '1.6 GB'], 'large-v3': ['large-v3 (bigger and slower)', '3.1 GB'] };
const trSet = () => cfg.transcripts || {};
const trActive = j => j.state === 'waiting' || j.state === 'working';

// ---------- the Transcripts tab ----------
function trPartLine(j) {
  const one = (n, done, name) => n ? `${name}: track ${n}${done ? ' <span class="qok">&#10003;</span>' : ''}` : '';
  return [one(j.mic, j.micDone, 'Mic'), one(j.discord, j.discordDone, 'Discord')].filter(Boolean).join(' · ');
}
function trStateLine(j) {
  if (j.state === 'working') return `${esc(j.phase || 'Working')} · ${Math.round(j.progress * 100)}%<div class="bar"><div style="width:${Math.round(j.progress * 100)}%"></div></div>`;
  if (j.state === 'done') return '<span class="qok">Done</span>' + (j.note ? `<div class="qwarn">Check it: ${esc(j.note)}.</div>` : '');
  if (j.state === 'failed') return `<span class="qerr">Failed: ${esc(j.error)}</span>`;
  if (j.state === 'canceled') return '<span class="qmuted">Canceled</span>';
  if (j.voices) return `<span class="qmuted">The words are done. Waiting to find out who's talking${TR.view && TR.view.game && !j.now ? ', after the game' : ''}</span>`;
  if (j.second) return `<span class="qmuted">Whisper is done. Waiting for Parakeet's second opinion</span>`;
  return `<span class="qmuted">Waiting${j.now ? ', starts even if a game is running' : ''}</span>`;
}
function trItemHTML(j) {
  const btn = (act, label, cls) => `<button class="${cls || ''}" data-act="${act}" data-id="${j.id}">${label}</button>`;
  const b = [];
  if (j.state === 'waiting' && !j.now) b.push(btn('now', 'Transcribe now', 'primary'));
  if (trActive(j)) b.push(btn('cancel', 'Cancel'));
  if (j.state === 'failed' || j.state === 'canceled') b.push(btn('retry', 'Retry', 'primary'));
  const fresh = j.file ? voIn(j.out).length : 0;
  if (fresh) b.push(btn('voices', `${fresh} new voice${fresh > 1 ? 's' : ''}`, 'newvoice'));
  if (j.file) b.push(btn('check', 'View transcript', j.state === 'done' ? 'primary' : ''));
  if (j.noVoices) b.push(btn('voicesAgain', 'Find speakers again'));
  if (j.file) b.push(btn('reveal', 'Show in folder'));
  if (j.canRedo && !trActive(j)) b.push(btn('redo', 'Redo'));
  if (j.state !== 'working') b.push(btn('remove', 'Remove'));
  return `<div class="qitem ${j.state === 'failed' ? 'failed' : j.state === 'working' ? 'working' : ''}" data-id="${j.id}"><div class="qicon">&#8220;&#8221;</div>` +
    `<div><div class="qtitle">${esc(j.name)}</div><div class="qsub">${trPartLine(j)}${j.soundOnly ? ' · Immich only' : ''}</div>` +
    `<div class="trstate">${trStateLine(j)}</div></div><div class="qbtns">${b.join('')}</div></div>`;
}
function renderTranscripts() {
  const v = TR.view; if (!v) return;
  const waiting = TR.jobs.filter(j => j.state === 'waiting').length;
  let note = '';
  if (v.whisper.installing) note = `${esc(v.whisper.phase)}${v.whisper.progress >= 0 ? ' · ' + Math.round(v.whisper.progress * 100) + '%' : ''}`;
  else if (!v.ready) note = (v.whisper.outdated ? 'Whisper needs an update for this version of Clip Creator.' : v.whisper.installed ? `The ${esc(v.model)} model isn't downloaded yet.` : "Whisper isn't installed yet.") + ' <button class="linkbtn" data-tr="setup">Set up in Settings</button>';
  else if (v.game && waiting) note = `Waiting for <b>${esc(v.game)}</b> to close. <button class="linkbtn" data-tr="notgame">That's not a game</button>`;
  $('#trNote').innerHTML = note;
  $('#trNote').classList.toggle('hidden', !note);
  $('#trNow').classList.toggle('hidden', !TR.jobs.some(j => j.state === 'waiting' && !j.now));
  const bad = TR.jobs.filter(j => j.noVoices).length;
  $('#trVoicesAll').classList.toggle('hidden', bad < 2);
  $('#trVoicesAll').textContent = `Find speakers again (${bad})`;
  $('#trCancelAll').classList.toggle('hidden', !waiting);
  $('#trList').innerHTML = TR.jobs.length ? TR.jobs.map(trItemHTML).join('')
    : '<div class="qempty">No transcripts yet.<br>Add clips here, or switch on automatic transcripts in Settings.<br>They run in the background while you keep making and uploading clips.</div>';
}
async function pollTranscripts() {
  let v; try { v = await api('/api/tr/view'); } catch (e) { return; }
  TR.view = v; TR.jobs = toArr(v.jobs);
  const sig = JSON.stringify(v);
  if (sig !== TR.sig) {
    TR.sig = sig;
    if (UI.screen === 'queue' && IM.tab === 'transcripts') renderTranscripts();
    if (!$('#settingsModal').classList.contains('hidden')) renderWhisperBox();
    const n = TR.jobs.filter(trActive).length, failed = TR.jobs.some(j => j.state === 'failed');
    $('#trCount').textContent = n || (failed ? '!' : '');
    updateQueueChips(); showAutoTranscribe(); ckJobs();
  }
}
function pollTranscriptsSoon(ms) {
  clearTimeout(TR.timer);
  TR.timer = setTimeout(async () => {
    await pollTranscripts();
    const busy = TR.jobs.some(trActive) || (TR.view && TR.view.whisper.installing);
    pollTranscriptsSoon(busy || (UI.screen === 'queue' && IM.tab === 'transcripts') ? 1000 : 5000);
  }, ms);
}
// what the header's queue button says about transcripts
function trChip() {
  const w = TR.jobs.find(j => j.state === 'working');
  if (w) return 'Transcribing ' + Math.round(w.progress * 100) + '%';
  const n = TR.jobs.filter(j => j.state === 'waiting').length;
  return n ? `${n} to transcribe` : '';
}
async function trAction(id, action, replaceEdits) {
  try { await api('/api/tr/action', { id, action, replaceEdits }); } catch (e) { flash(e.message); }
  pollTranscriptsSoon(0);
}
$('#trList').addEventListener('click', async e => {
  const b = e.target.closest('[data-act]'); if (!b) return;
  const j = TR.jobs.find(x => x.id === b.dataset.id); if (!j) return;
  const act = b.dataset.act;
  if (act === 'reveal') { api('/api/reveal', { path: j.file }).catch(() => {}); return; }
  if (act === 'voices') { openVoicesTab(j.out); return; }
  if (act === 'voicesAgain') { b.disabled = true; trAction(j.id, 'voices'); return; }
  if (act === 'check') { openChecker(j.soundOnly ? '' : j.clip, j.out, j.name); return; }
  if (act === 'redo') { trRedo(j); return; }
  if (act === 'remove' && j.soundOnly && j.state !== 'done' && !(await confirmBox('Remove this item?', 'The clip is only in Immich, so its sound is deleted and it can\'t be transcribed here afterwards.', 'Remove'))) return;
  b.disabled = true;
  trAction(j.id, act);
});
// Transcripts you've corrected are only replaced if you say so.
async function trRedo(j) {
  let c; try { c = await api('/api/tr/corrected', { id: j.id }); } catch (e) { flash(e.message); return; }
  const names = [c.mic && 'microphone', c.discord && 'Discord'].filter(Boolean);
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
$('#trNow').onclick = () => trAction('', 'nowAll');
$('#trCancelAll').onclick = () => trAction('', 'cancelAll');
$('#trVoicesAll').onclick = () => trAction('', 'voicesAll');
$('#trClear').onclick = () => trAction('', 'clear');

// ---------- the tickbox in the editor ----------
// The same setting as in Settings > Transcripts, saved straight away.
const AUTO_TR = { error: '' };
function showAutoTranscribe() {
  const on = !!trSet().auto, v = TR.view;
  $('#autoTr').checked = on;
  let note = AUTO_TR.error;
  if (!note && on && v && !v.ready && !v.whisper.installing)
    note = (v.whisper.outdated ? 'Whisper needs an update first.' : v.whisper.installed ? `The ${v.model} model isn't downloaded yet.` : "Whisper isn't installed yet.") + ' Clips wait in the queue until then.';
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
$('#trAddFiles').onclick = () => trPick('files');
$('#trAddFolder').onclick = () => trPick('folder');
function trackOptions(sel, tracks, chosen, none) {
  const list = tracks.length ? tracks : [1, 2, 3, 4, 5, 6].map(track => ({ track, title: '' }));
  if (chosen && !list.some(t => t.track === chosen)) list.push({ track: chosen, title: '' });
  $(sel).innerHTML = `<option value="0">${none}</option>` + list.map(t =>
    `<option value="${t.track}"${t.track === chosen ? ' selected' : ''}>Track ${t.track}${t.title ? ' · ' + esc(t.title) : ''}</option>`).join('');
}
async function openTranscribe(clips) {
  let r;
  try { r = await api('/api/tr/scan', { clips }, 120000); } catch (e) { flash(e.message); return; }
  TR.add = toArr(r.clips);
  trackOptions('#trAddMic', toArr(r.tracks), trSet().mic, "Don't transcribe");
  trackOptions('#trAddDiscord', toArr(r.tracks), trSet().discord, "Don't transcribe");
  $('#trRedo').checked = $('#trReplace').checked = false;
  $('#trAddErr').textContent = '';
  $('#trAddTitle').textContent = clips.length === 1 ? 'Transcribe this clip' : `Transcribe ${clips.length} clips`;
  showTrAdd();
  openModal('#trModal');
}
function showTrAdd() {
  const mic = +$('#trAddMic').value, dis = +$('#trAddDiscord').value, redo = $('#trRedo').checked;
  const all = TR.add.filter(c => (!mic || c.mic) && (!dis || c.discord));
  // the words are there, but not who said them: only that is done then
  const unnamed = all.filter(c => c.speakers === false).length, have = all.length - (redo ? 0 : unnamed);
  // corrected transcripts are left alone, unless they're to be replaced
  const fixed = c => ['mic', 'discord'].filter(r => (r === 'mic' ? mic : dis) && toArr(c.corrected).includes(r)).length;
  const withFixes = TR.add.filter(fixed).length, wanted = !!mic + !!dis, replace = $('#trReplace').checked;
  const kept = redo && !replace && !trSet().second ? TR.add.filter(c => fixed(c) === wanted).length : 0;
  const n = redo ? TR.add.length - kept : TR.add.length - have;
  $('#trReplaceField').classList.toggle('hidden', !redo || !withFixes);
  $('#trReplaceNote').textContent = `You've corrected ${withFixes === 1 && TR.add.length === 1 ? 'this clip' : withFixes + ' of these clips'}. ${replace ? 'Those corrections and the names you gave will be lost.' : 'Corrected transcripts stay as they are.'}`;
  const names = unnamed && !redo && (mic || dis) ? ` ${unnamed} ${unnamed === 1 ? 'has its' : 'have their'} words already. Only who's talking is added.` : '';
  $('#trAddInfo').textContent = (have && (mic || dis) ? `${have} already ${have === 1 ? 'has' : 'have'} ${mic && dis ? 'both transcripts' : 'that transcript'}${redo ? ' and will be done again' + (withFixes && !replace ? ', except what you\'ve corrected' : '') : ', so ' + (have === 1 ? "it's" : "they're") + ' skipped'}.` : '') + names;
  $('#trRedoField').classList.toggle('hidden', !TR.add.some(c => c.mic || c.discord));
  $('#trAddGo').disabled = !(mic || dis) || !n;
  $('#trAddGo').textContent = n > 1 ? `Add ${n} to the queue` : 'Add to the queue';
}
for (const s of ['#trAddMic', '#trAddDiscord', '#trRedo', '#trReplace']) $(s).addEventListener('change', () => { $('#trAddErr').textContent = ''; showTrAdd(); });
const closeTrAdd = () => closeModal('#trModal');
$('#trAddCancel').onclick = closeTrAdd;
$('#trModal').addEventListener('mousedown', e => { if (e.target === $('#trModal')) closeTrAdd(); });
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && !$('#trModal').classList.contains('hidden')) { e.preventDefault(); closeTrAdd(); }
});
$('#trAddGo').onclick = async () => {
  try {
    const r = await api('/api/tr/add', { clips: TR.add.map(c => c.path), mic: +$('#trAddMic').value, discord: +$('#trAddDiscord').value, redo: $('#trRedo').checked, replaceEdits: $('#trReplace').checked }, 120000);
    closeTrAdd();
    const bits = [`${r.added} added to the queue`];
    if (r.skipped) bits.push(`${r.skipped} skipped`);
    if (r.queued) bits.push(`${r.queued} already waiting`);
    toast(bits.join(', ') + '.', { kind: 'ok', action: 'Show', onAction: () => { showScreen('queue'); showQueueTab('transcripts'); } });
    pollTranscriptsSoon(0);
  } catch (e) { $('#trAddErr').textContent = e.message; }
};

// ---------- settings ----------
function openTranscriptsPane() {
  const t = trSet();
  $('#trAuto').checked = !!t.auto; $('#trWhole').checked = !!t.whole; $('#trOpen').checked = !!t.onOpen;
  trackOptions('#trMic', [], t.mic, 'Not set');
  trackOptions('#trDiscord', [], t.discord, 'Not set');
  $('#trModel').innerHTML = Object.entries(TR_MODELS).map(([id, [name]]) => `<option value="${id}"${id === t.model ? ' selected' : ''}>${name}</option>`).join('');
  $('#trGpu').value = t.gpu || 'balanced';
  $('#trWords').value = t.words || ''; $('#trWordsOn').checked = t.wordsOn !== false;
  $('#trSrt').checked = !!t.srt; $('#trSecond').checked = !!t.second;
  $('#trZip').checked = t.zip !== false; $('#trTidy').checked = t.clearOld !== false;
  TR.folder = t.folder || ''; TR.openFolder = t.openFolder || '';
  $('#trGames').value = toArr(t.games).join('\n'); $('#trNotGames').value = toArr(t.notGames).join('\n');
  $('#trErr').classList.add('hidden');
  $('#trTracks').innerHTML = '';
  $('#trListenWrap').open = false;
  showTrFolder(); countWords(); renderWhisperBox(); openVoicesPane(); pollTranscriptsSoon(0);
}
function transcriptsPaneValues() {
  const lines = s => $(s).value.split('\n').map(x => x.trim()).filter(Boolean);
  return {
    auto: $('#trAuto').checked, whole: $('#trWhole').checked, onOpen: $('#trOpen').checked, openFolder: TR.openFolder, mic: +$('#trMic').value, discord: +$('#trDiscord').value,
    model: $('#trModel').value, gpu: $('#trGpu').value, words: $('#trWords').value, wordsOn: $('#trWordsOn').checked,
    srt: $('#trSrt').checked, second: $('#trSecond').checked, folder: TR.folder, zip: $('#trZip').checked, clearOld: $('#trTidy').checked, games: lines('#trGames'), notGames: lines('#trNotGames'), ...voicesPaneValues(),
  };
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
  if (!$('#trOpen').checked || (was.onOpen && (was.openFolder || '') === TR.openFolder)) return true;
  const { count, folder } = await api('/api/tr/open-count', { folder: TR.openFolder }, 120000);
  if (!count) return true; // nothing to warn about
  return confirmBox(`Transcribe ${count === 1 ? '1 video' : count + ' videos'}?`, `${count === 1 ? 'It goes' : 'They go'} into the queue now, the newest first:<br><b>${esc(folder)}</b><br><br>${count > 1 ? 'That can take a long time. ' : ''}It runs in the background, waits while a game is running, and your own clips go first. You can cancel it in the queue.`, count === 1 ? 'Transcribe it' : 'Transcribe them');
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
  el.innerHTML = `<div class="muted small">${esc(r.name)}</div>` + list.map(t =>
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
  const a = $('#trAudio'); a.src = `${MEDIA}/media/listen?track=${n}&t=${Date.now()}`; a.volume = AU.vol || 1; a.play().catch(() => {});
});
$('#trAudio').addEventListener('ended', trStop);
