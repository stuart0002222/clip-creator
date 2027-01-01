// Clip Creator: The settings window: Immich, shortcut keys, markers, app.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- settings ----------
function applyImmichState() {
  $('#upload').disabled = false;
  if (!cfg.immichConfigured) { $('#upload').checked = false; $('#keepLocal').checked = true; EXP.uploadWas = null; }
  applyKeepLocal();
  $('#immichNote').textContent = cfg.immichConfigured
    ? (cfg.immichAlbum ? 'Into the album "' + cfg.immichAlbum + '"' : 'To your Immich timeline')
    : 'Set up the server in Settings first';
}
let KEYS_EDIT = null;
function showTab(name) {
  document.querySelectorAll('.stab').forEach(b => b.classList.toggle('on', b.dataset.tab === name));
  document.querySelectorAll('[data-pane]').forEach(p => p.classList.toggle('hidden', p.dataset.pane !== name));
  $('#testBtn').classList.toggle('hidden', name !== 'immich');
  if (name === 'app') { $('#scResult').classList.add('hidden'); loadStorage(); }
  $('#resetKeys').classList.toggle('hidden', name !== 'keys');
  stopCapture();
  if (name === 'assistant' && typeof assistantSettingsShow === 'function') assistantSettingsShow();
}
document.querySelectorAll('.stab').forEach(b => b.onclick = () => showTab(b.dataset.tab));
function openSettings(tab) {
  $('#setUrl').value = cfg.immichUrl || '';
  $('#setKey').value = '';
  $('#setAlbum').value = cfg.immichAlbum || '';
  $('#keyNote').textContent = cfg.immichHasKey ? 'A key is saved. Leave this empty to keep it.' : 'No key saved yet.';
  $('#testResult').classList.add('hidden');
  $('#mkBefore').value = cfg.markerBefore ?? 10;
  $('#mkAfter').value = cfg.markerAfter ?? 5;
  $('#sugBefore').value = cfg.suggestBefore ?? 8;
  $('#prepBg').checked = cfg.prepBg !== false;
  $('#asOn').checked = cfg.clipperOn !== false;
  KEYS_EDIT = JSON.parse(JSON.stringify(KEYS));
  $('#keyNote2').textContent = '';
  openNamesPane();
  openTranscriptsPane();
  renderKeyTable();
  openModal('#settingsModal');
  showTab(typeof tab === 'string' ? tab : 'immich');
}
function renderKeyTable() {
  $('#keyTable').innerHTML = shownActions().map(([id, label]) => {
    const chips = (KEYS_EDIT[id] || []).map((c, j) =>
      `<span class="kchip"><kbd>${esc(pretty(c))}</kbd><button class="kx" data-id="${id}" data-j="${j}" title="Remove">&#x2715;</button></span>`).join('');
    return `<div class="krow${capturingAction === id ? ' capturing' : ''}"><span>${esc(label)}</span>` +
      `<span class="kchips">${chips || '<span class="muted small">no key</span>'}</span>` +
      `<button class="icon kadd" data-id="${id}">${capturingAction === id ? 'Press a key…' : '+ Add'}</button></div>`;
  }).join('');
}
$('#keyTable').addEventListener('click', e => {
  const x = e.target.closest('.kx');
  if (x) { KEYS_EDIT[x.dataset.id].splice(+x.dataset.j, 1); stopCapture(); renderKeyTable(); return; }
  const a = e.target.closest('.kadd');
  if (a) { capturingAction = capturingAction === a.dataset.id ? null : a.dataset.id; $('#keyNote2').textContent = ''; renderKeyTable(); }
});
function stopCapture() { if (capturingAction) { capturingAction = null; renderKeyTable(); } }
window.addEventListener('keydown', e => {
  if (!capturingAction) return;
  e.preventDefault(); e.stopPropagation();
  if (e.key === 'Escape') { stopCapture(); return; }
  const combo = comboFromEvent(e); if (!combo) return;      // only a modifier so far: keep waiting
  const id = capturingAction;
  let moved = '';
  for (const [other] of ACTIONS) {
    if (other === id) continue;
    const i = (KEYS_EDIT[other] || []).indexOf(combo);
    if (i >= 0) { KEYS_EDIT[other].splice(i, 1); moved = ACTION_LABEL[other]; }
  }
  if (!KEYS_EDIT[id].includes(combo)) KEYS_EDIT[id].push(combo);
  $('#keyNote2').textContent = moved ? `${pretty(combo)} was removed from "${moved}".` : '';
  capturingAction = null;
  renderKeyTable();
}, true);
$('#resetKeys').onclick = () => { KEYS_EDIT = defaultKeys(); $('#keyNote2').textContent = 'Keys reset to defaults. Click Save to keep this.'; stopCapture(); renderKeyTable(); };
$('#openSettings').onclick = () => openSettings('immich');
async function makeShortcut(where) {
  const el = $('#scResult'); el.className = 'status'; el.textContent = 'Creating…';
  try { const r = await api('/api/shortcut', { where }); el.className = 'status ok'; el.textContent = 'Done. The shortcut is in ' + r.folder; }
  catch (e) { el.className = 'status err'; el.textContent = e.message; }
}
$('#scDesktop').onclick = () => makeShortcut('desktop');
$('#scStart').onclick = () => makeShortcut('start');
async function loadStorage() {
  const box = $('#storList'); if (!box) return;
  box.textContent = 'Checking…';
  let r; try { r = await api('/api/storage'); } catch (e) { box.textContent = e.message; return; }
  const rows = toArr(r.folders).map(f => `<div class="storrow"><span class="storname">${esc(f.label)}</span><span class="muted small">${f.files} file${f.files === 1 ? '' : 's'} · ${fmtBytes(f.bytes)}</span><button class="linkbtn" data-reveal="${esc(f.path)}">Open</button></div>`).join('');
  box.innerHTML = rows || '<div class="muted small">Nothing stored yet.</div>';
}
$('#storRefresh').onclick = () => loadStorage();
$('#storClearTemp').onclick = async () => {
  if (!(await confirmBox('Clear temporary files?', 'Downloaded copies from Immich and temporary working files are deleted. Your recordings, exports and transcripts are not touched. An unfinished download loses its partial file.', 'Clear temporary files'))) return;
  try {
    const r = await api('/api/storage/clear-temp', {});
    toast(`Cleared ${r.cleared} temporary item${r.cleared === 1 ? '' : 's'}.`, { kind: 'ok' });
    loadStorage();
  } catch (e) { flash(e.message, 'err'); }
};
$('#storList').addEventListener('click', e => {
  const b = e.target.closest('[data-reveal]'); if (b) api('/api/reveal', { path: b.dataset.reveal }).catch(() => {});
});
$('#diagCopy').onclick = async () => {
  const el = $('#diagResult'); el.className = 'status'; el.textContent = 'Reading…';
  try { const r = await api('/api/diag'); await navigator.clipboard.writeText(r.text); el.className = 'status ok'; el.textContent = 'Copied.'; }
  catch (e) { el.className = 'status err'; el.textContent = "Couldn't copy: " + e.message; }
};
$('#diagOpen').onclick = async () => {
  const el = $('#diagResult'); el.className = 'status'; el.textContent = 'Opening…';
  try { const r = await api('/api/storage'); await api('/api/reveal', { path: r.log }); el.className = 'status ok'; el.textContent = 'Opened.'; }
  catch (e) { el.className = 'status err'; el.textContent = e.message; }
};
$('#setCancel').onclick = () => { stopCapture(); trStop(); closeModal('#settingsModal'); };
$('#testBtn').onclick = async () => {
  const el = $('#testResult'); el.className = 'status'; el.textContent = 'Testing…';
  $('#testBtn').disabled = true;
  try {
    const r = await api('/api/immich-test', { url: $('#setUrl').value.trim(), key: $('#setKey').value.trim(), album: $('#setAlbum').value.trim() });
    el.className = 'status ' + (r.ok ? 'ok' : 'err'); el.textContent = r.msg;
  } catch (e) { el.className = 'status err'; el.textContent = e.message; }
  finally { $('#testBtn').disabled = false; }
};
$('#setSave').onclick = async () => {
  stopCapture();
  const num = (v, d) => { const n = parseFloat(v); return isFinite(n) && n >= 0 ? Math.min(300, n) : d; };
  trStop();
  try {
    if (!(await trOpenAgreed())) { showTab('transcripts'); return; }
    cfg.transcripts = await api('/api/tr/settings', transcriptsPaneValues()); AUTO_TR.error = ''; trApplyOn(); }
  catch (e) { showTab('transcripts'); const el = $('#trErr'); el.classList.remove('hidden'); el.textContent = e.message; el.scrollIntoView({ block: 'nearest' }); return; }
  try {
    const st = await api('/api/settings', { url: $('#setUrl').value.trim(), key: $('#setKey').value.trim(), album: $('#setAlbum').value.trim() });
    const before = num($('#mkBefore').value, 10), after = num($('#mkAfter').value, 5);
    const suggestBefore = clamp(num($('#sugBefore').value, 8), 5, 10);
    const names = namesPaneValues();
    const clipOn = $('#asOn').checked;
    await api('/api/save', { shortcuts: KEYS_EDIT, markerBefore: before, markerAfter: after, suggestBefore, clipperOn: clipOn, ...names });
    Object.assign(cfg, st); cfg.gameNames = toArr(st.gameNames);
    cfg.clipperOn = clipOn;
    cfg.dateOrder = names.dateOrder; cfg.nameTemplate = names.nameTemplate; cfg.timeZone = names.timeZone;
    namesChanged();
    cfg.markerBefore = before; cfg.markerAfter = after; cfg.suggestBefore = suggestBefore; cfg.shortcuts = KEYS_EDIT;
    KEYS = JSON.parse(JSON.stringify(KEYS_EDIT)); rebuildBindings(); renderMarkers();
    applyImmichState();
    // the server, key or album may have changed: the Immich view loads again
    IM.loaded = false; IM.scope = '';
    if (UI.screen === 'library' && typeof LIBSRC !== 'undefined' && LIBSRC === 'immich') setLibSource('immich');
    if (typeof clipperSetEnabled === 'function') clipperSetEnabled(clipOn);
    if (typeof assistantRefresh === 'function') assistantRefresh();
    closeModal('#settingsModal');
  } catch (e) { showTab('immich'); const el = $('#testResult'); el.className = 'status err'; el.textContent = e.message; }
};

// background preparation: saved straight away
$('#prepBg').addEventListener('change', e => {
  cfg.prepBg = e.target.checked;
  api('/api/save', { prepBg: cfg.prepBg }).then(() => loadFiles(true)).catch(() => {});
});

// ---------- names & dates ----------
const DATE_SOURCES = {
  name: ['File name', 'Dates like 2024-12-19 15-30-00 or VID_20241219_153000. The last one in the name is used.'],
  media: ['Date inside the file', 'The recording date phones, cameras and most recorders save in the video.'],
  modified: ['Modified date', 'When the file was last changed. Copying a file keeps it.'],
  created: ['Created date', 'When the file was made on this drive. Copying a file resets it to the day it was copied.'],
};
const DEFAULT_TEMPLATE = '{game} {date} - {time}';
let ORDER_EDIT = [];   // [{ src, on }]
let ZONES = null;
function openNamesPane() {
  const on = toArr(cfg.dateOrder).filter(s => DATE_SOURCES[s]);
  ORDER_EDIT = [...on.map(src => ({ src, on: true })),
    ...Object.keys(DATE_SOURCES).filter(s => !on.includes(s)).map(src => ({ src, on: false }))];
  renderOrder();
  $('#setTemplate').value = cfg.nameTemplate || DEFAULT_TEMPLATE;
  previewTemplate();
  fillZones();
}
function namesPaneValues() {
  return {
    dateOrder: ORDER_EDIT.filter(x => x.on).map(x => x.src),
    nameTemplate: $('#setTemplate').value.trim() || DEFAULT_TEMPLATE,
    timeZone: $('#setTz').value || cfg.timeZone || 'Europe/London',
  };
}
function renderOrder() {
  $('#dateOrder').innerHTML = ORDER_EDIT.map((x, i) => {
    const [label, help] = DATE_SOURCES[x.src];
    return `<div class="orow"><label class="chk"><input type="checkbox" data-i="${i}"${x.on ? ' checked' : ''}>` +
      `<span>${esc(label)}<br><span class="muted small">${esc(help)}</span></span></label>` +
      `<button class="icon" data-up="${i}" title="Move up"${i === 0 ? ' disabled' : ''}>&#9650;</button>` +
      `<button class="icon" data-down="${i}" title="Move down"${i === ORDER_EDIT.length - 1 ? ' disabled' : ''}>&#9660;</button></div>`;
  }).join('');
}
$('#dateOrder').addEventListener('change', e => {
  const i = e.target.dataset.i; if (i === undefined) return;
  ORDER_EDIT[+i].on = e.target.checked;
});
$('#dateOrder').addEventListener('click', e => {
  const b = e.target.closest('button'); if (!b) return;
  const i = +(b.dataset.up ?? b.dataset.down), j = b.dataset.up !== undefined ? i - 1 : i + 1;
  if (j < 0 || j >= ORDER_EDIT.length) return;
  [ORDER_EDIT[i], ORDER_EDIT[j]] = [ORDER_EDIT[j], ORDER_EDIT[i]];
  renderOrder();
});
let tplTimer = 0, tplSeq = 0;
function previewTemplate() {
  clearTimeout(tplTimer);
  const seq = ++tplSeq;
  tplTimer = setTimeout(async () => {
    try {
      const r = await api('/api/names', { sample: true, template: $('#setTemplate').value, game: $('#game').value.trim() || 'Game' });
      if (seq === tplSeq) $('#tplPrev').textContent = r.name;
    } catch (e) { }
  }, 120);
}
$('#setTemplate').addEventListener('input', previewTemplate);
$('#tplReset').onclick = () => { $('#setTemplate').value = DEFAULT_TEMPLATE; previewTemplate(); };
async function fillZones() {
  const cur = cfg.timeZone || 'Europe/London';
  if (!ZONES) {
    $('#setTz').innerHTML = `<option>${esc(cur)}</option>`;
    try { ZONES = toArr((await api('/api/timezones')).zones).slice().sort(); } catch (e) { return; }
  }
  $('#setTz').innerHTML = ZONES.map(z => `<option${z === cur ? ' selected' : ''}>${esc(z)}</option>`).join('');
}
