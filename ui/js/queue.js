// Clip Creator: The queue screen: exports and uploads in the background.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- queue ----------
const QS = { jobs: [], timer: null, lastDone: -1, outputFree: -1, filter: 'all' };
const qIsActive = j => j.state === 'queued' || j.state === 'working' || j.uploadState === 'queued' || j.uploadState === 'uploading';
function qExportLine(j) {
  if (j.state === 'queued') return ['<span class="qmuted">Waiting</span>', null];
  if (j.state === 'working') return [esc(j.phase || 'Working') + ' · ' + Math.round(j.progress * 100) + '%', j.progress];
  if (j.state === 'done' && j.local === false) return [(j.uploadState === 'done' ? '<span class="qok">Done</span>'
    : j.temp ? '<span class="qok">Ready</span> <span class="qmuted">· kept in a temporary file until Immich has it</span>' : '<span class="qok">Ready</span>')
    + (j.note ? ` <span class="qwarn">· ${esc(j.note)}</span>` : ''), null];
  if (j.state === 'done') return ['<span class="qok">Saved</span>' + (j.note ? ` <span class="qwarn">· ${esc(j.note)}</span>` : ''), null];
  if (j.state === 'failed') return [`<span class="qerr">Failed: ${esc(j.error)}</span>`, null];
  if (j.state === 'canceled') return ['<span class="qmuted">Canceled</span>', null];
  return [esc(j.state), null];
}
function qUploadLine(j) {
  const u = j.uploadState;
  if (u === 'none') return j.upload ? null : ['<span class="qmuted">Not uploading</span>', null];
  if (u === 'queued') return [j.state === 'done' ? '<span class="qmuted">Waiting to upload</span>' : '<span class="qmuted">Uploads after export</span>', null];
  if (u === 'uploading') {
    let t = 'Uploading ' + (j.upPart ? j.upPart + ' · ' : '') + Math.round(j.upProgress * 100) + '%';
    if (j.upSpeed > 0) t += ' · ' + (j.upSpeed / 1e6).toFixed(1) + ' MB/s';
    if (j.upEta >= 0) t += ' · ' + fmt(j.upEta, 0) + ' left';
    return [t, j.upProgress];
  }
  if (u === 'done') return [`<span class="qok">${j.uploaded === 'duplicate' ? 'Already in Immich' : 'In Immich'}</span>`, null];
  if (u === 'failed') return [`<span class="qerr">Upload failed: ${esc(j.uploadError)}</span>`, null];
  if (u === 'canceled') return ['<span class="qmuted">Upload canceled</span>', null];
  return null;
}
function qItemHTML(j) {
  const lines = [];
  const ex = qExportLine(j), up = j.upload || j.uploadState !== 'none' ? qUploadLine(j) : null;
  const line = (lab, x) => `<div class="qline"><span class="lab">${lab}</span><div>${x[0]}${x[1] !== null ? `<div class="bar"><div style="width:${Math.round(x[1] * 100)}%"></div></div>` : ''}</div></div>`;
  lines.push(line('Export', ex));
  if (up) lines.push(line('Immich', up));
  const btn = (act, label, cls) => `<button class="${cls || ''}" data-act="${act}" data-id="${j.id}">${label}</button>`;
  const b = [];
  const active = j.state === 'queued' || j.state === 'working' || j.uploadState === 'queued' || j.uploadState === 'uploading';
  if (active) b.push(btn('cancel', 'Cancel'));
  if (j.state === 'failed' || j.state === 'canceled') b.push(btn('retry', 'Retry export', 'primary'));
  if (j.state === 'done' && (j.uploadState === 'failed' || j.uploadState === 'canceled')) b.push(btn('retryUpload', 'Retry upload', 'primary'));
  if (j.state === 'done' && j.uploadState === 'none' && cfg.immichConfigured) b.push(btn('retryUpload', 'Upload to Immich'));
  if (j.assetId && j.uploadState === 'done') { b.push(btn('play', 'Play')); b.push(btn('openImmich', 'Open in Immich')); }
  if (j.state === 'done' && j.output && (j.local !== false || j.temp)) b.push(btn('reveal', j.local === false ? 'Show file' : 'Show in folder'));
  if (j.state !== 'working' && j.uploadState !== 'uploading') b.push(btn('remove', 'Remove'));
  const sub = j.kind === 'clip'
    ? `Clip · ${j.sections} section${j.sections === 1 ? '' : 's'}${j.length ? ' · ' + fmt(j.length, 0) : ''} · from ${esc(j.sourceName)}`
    : `Whole recording · ${esc(j.sourceName)}`;
  const fixed = { sdr: ' · fixed to SDR', hdr: ' · marked as HDR', both: ' · SDR and HDR versions' }[j.fix] || '';
  const where = fixed + (j.local === false ? ' · Immich only' : '');
  const cls = j.state === 'failed' || j.uploadState === 'failed' ? 'failed' : (j.state === 'working' || j.uploadState === 'uploading' ? 'working' : '');
  return `<div class="qitem ${cls}" data-id="${j.id}">${qIcon(j)}` +
    `<div><div class="qtitle">${esc(j.outName || j.title)}</div><div class="qsub">${sub}${where}${j.replace ? ' · replaces original' : ''}</div>${lines.join('')}</div>` +
    `<div class="qbtns">${b.join('')}</div></div>`;
}
// Uploaded items show their picture from Immich; click it to play.
function qIcon(j) {
  if (j.assetId && j.uploadState === 'done')
    return `<div class="qicon qthumb" data-act="play" data-id="${j.id}" title="Play"><img src="${esc(authUrl('/immich/thumb/' + encodeURIComponent(j.assetId)))}" alt="" loading="lazy" data-remove-on-error><span>&#9654;</span></div>`;
  return `<div class="qicon">${j.kind === 'clip' ? '&#9986;' : '&#9635;'}</div>`;
}
// An Immich-only export that hasn't reached Immich exists only in its temporary file.
async function confirmDropTemp(j) {
  if (!j || !j.temp || j.uploadState === 'done') return true;
  return await confirmBox('Remove this clip?', "It's set to Immich only and hasn't been uploaded yet, so the temporary file is the only copy. Removing it deletes the clip. Your original recording is not touched.", 'Delete clip');
}
QS.seen = new Set();
function renderQueue() {
  const all = QS.jobs;
  const jobs = all.filter(j => QS.filter === 'all' || (QS.filter === 'active' ? qIsActive(j) : !qIsActive(j)));
  const first = !QS.seen.size;
  const empty = QS.filter === 'active' ? 'No exports or uploads are running or waiting.'
    : QS.filter === 'finished' ? 'No finished exports yet.'
    : 'Nothing in the queue.<br>Exports you start from the Library or the Editor show up here, and run in the background while you keep working.';
  $('#qlist').innerHTML = jobs.length ? jobs.map(j => {
    const h = qItemHTML(j);
    if (QS.seen.has(j.id)) return h;
    QS.seen.add(j.id);
    return first ? h : h.replace('class="qitem', 'class="qitem born');
  }).join('') : `<div class="qempty">${empty}</div>`;
  $('#qnote').classList.toggle('hidden', !all.some(qIsActive));
  $('#qspace').textContent = QS.outputFree >= 0 ? `${fmtBytes(QS.outputFree)} free on the output drive` : '';
}
$('#qFilter').addEventListener('click', e => {
  const b = e.target.closest('[data-qfilter]'); if (!b || b.dataset.qfilter === QS.filter) return;
  QS.filter = b.dataset.qfilter;
  document.querySelectorAll('#qFilter button').forEach(x => x.classList.toggle('on', x.dataset.qfilter === QS.filter));
  renderQueue(); b.blur();
});
function queueCounts() {
  const c = { exporting: 0, waiting: 0, uploading: 0, failed: 0, upWaiting: 0 };
  for (const j of QS.jobs) {
    if (j.state === 'working') c.exporting++;
    if (j.state === 'queued') c.waiting++;
    if (j.uploadState === 'uploading') c.uploading++;
    if (j.uploadState === 'queued') c.upWaiting++;
    if (j.state === 'failed' || j.uploadState === 'failed') c.failed++;
  }
  return c;
}
function updateQueueChips() {
  const c = queueCounts();
  const active = c.exporting + c.waiting + c.uploading + c.upWaiting;
  const qc = $('#qcount');
  qc.classList.toggle('hidden', !active && !c.failed);
  qc.textContent = active || c.failed;
  qc.style.background = (!active && c.failed) ? 'var(--err)' : '';
  const parts = [];
  const cur = QS.jobs.find(j => j.state === 'working');
  if (cur) parts.push('Exporting ' + Math.round(cur.progress * 100) + '%');
  const upj = QS.jobs.find(j => j.uploadState === 'uploading');
  if (upj) parts.push('Uploading ' + Math.round(upj.upProgress * 100) + '%' + (upj.upSpeed > 0 ? ' · ' + (upj.upSpeed / 1e6).toFixed(1) + ' MB/s' : ''));
  const waiting = c.waiting + c.upWaiting;
  if (waiting) parts.push(waiting + ' waiting');
  if (c.failed) parts.push(c.failed + ' failed');
  $('#qsummary').textContent = active ? parts.join(' · ') : (QS.jobs.length ? 'All done' : '');
  const chip = $('#queueChip');
  // what the screen that's open shows anyway is left out
  const queue = UI.screen === 'queue' ? [] : parts, transcripts = UI.screen === 'transcripts' ? '' : trChip();
  chip.dataset.to = queue.length ? 'queue' : 'transcripts';
  chip.textContent = [...queue, transcripts].filter(Boolean).join(' · ');
  chip.classList.toggle('hidden', !chip.textContent);
  if (typeof updateWindowTitle === 'function') updateWindowTitle();
}
async function pollQueue() {
  let q; try { q = await api('/api/queue'); } catch (e) { return; }
  QS.jobs = toArr(q.jobs); QS.outputFree = q.outputFree;
  if (typeof clipperQueue === 'function') clipperQueue(QS.jobs);
  if (UI.screen === 'queue') {
    // keep focus/hover stable: only redraw when something changed
    const sig = JSON.stringify(QS.jobs) + QS.outputFree;
    if (sig !== QS.sig) { QS.sig = sig; renderQueue(); }
  }
  updateQueueChips(); csQueue();
  queueFinishedCheck();
  // when exports finish, the library's badges change
  const done = QS.jobs.filter(j => j.state === 'done').length + QS.jobs.filter(j => j.uploadState === 'done').length;
  if (QS.lastDone >= 0 && done !== QS.lastDone && UI.screen === 'library') loadFiles(true);
  QS.lastDone = done;
}
// When everything in the queue has finished: a Windows notification if the window is
// minimised or in the background, otherwise a note in the app.
QS.wasActive = 0;
function queueFinishedCheck() {
  const c = queueCounts();
  const active = c.exporting + c.waiting + c.uploading + c.upWaiting;
  if (QS.wasActive && !active && QS.jobs.length) {
    const done = QS.jobs.filter(j => j.state === 'done').length;
    const canceled = QS.jobs.filter(j => j.state === 'canceled').length;
    const body = c.failed ? `${c.failed} failed. Open Clip Creator to see why.`
      : done ? `${done} export${done === 1 ? '' : 's'} done.${canceled ? ` ${canceled} canceled.` : ''}`
      : `${canceled} export${canceled === 1 ? '' : 's'} canceled.`;
    if (document.hidden || !document.hasFocus()) api('/api/notify', { title: c.failed ? 'Queue finished, with problems' : 'Queue finished', body }).catch(() => {});
    else if (UI.screen !== 'queue') toast(`Queue finished. ${esc(body)}`, { kind: c.failed ? 'err' : 'ok', action: 'Show', onAction: () => showScreen('queue') });
  }
  QS.wasActive = active;
}
function pollQueueSoon(ms) {
  clearTimeout(QS.timer);
  QS.timer = setTimeout(async () => {
    await pollQueue();
    const c = queueCounts();
    const busy = c.exporting + c.uploading + c.waiting + c.upWaiting;
    pollQueueSoon(busy || UI.screen === 'queue' ? 1000 : 5000);
  }, ms);
}
$('#qlist').addEventListener('click', async e => {
  const b = e.target.closest('[data-act]'); if (!b) return;
  const id = b.dataset.id, act = b.dataset.act;
  const j = QS.jobs.find(x => x.id === id);
  if (act === 'reveal') { if (j) api('/api/reveal', { path: j.output }).catch(() => {}); return; }
  if (act === 'play') { if (j && j.assetId) playImmich({ id: j.assetId, name: j.outName || j.title }); return; }
  if (act === 'openImmich') { if (j && j.assetId) openInImmich(j.assetId); return; }
  if (act === 'remove' && !(await confirmDropTemp(j))) return;
  if (act === 'cancel' && j && j.state === 'working' && !(await confirmBox('Cancel this export?', 'The part that was already done is thrown away. Your original recording is not touched.', 'Cancel export'))) return;
  if (act === 'retryUpload' && !cfg.immichConfigured) { openSettings('immich'); return; }
  b.disabled = true;
  try { await api('/api/queue/action', { id, action: act }); } catch (err) { flash(err.message); }
  QS.sig = ''; pollQueueSoon(0);
});
$('#qclear').onclick = async () => { await api('/api/queue/clear', {}).catch(() => {}); QS.sig = ''; pollQueueSoon(0); };
