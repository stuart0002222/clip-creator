// Clip Creator: Ask Clipper. The optional local assistant UI: one panel, one Settings pane.
// Answers, sources and clip names are untrusted text and go through esc() / textContent.

'use strict';

const AI = { status: null, err: '', open: false, pending: false, turns: [], seq: 0, turnSeq: 0, timer: null, boxHtml: '', el: null };
AI.el = document.getElementById('clipPanel');

function asInstalled() { return (typeof cfg === 'undefined' || cfg.clipperOn !== false) && !!(AI.status && AI.status.installed && !AI.status.installing); }
// In Settings the checkbox is the pending choice until Save; everywhere else cfg is the truth.
function asWantedOn() {
  const cb = $('#asOn'), m = $('#settingsModal');
  if (cb && m && !m.classList.contains('hidden')) return cb.checked;
  return typeof cfg === 'undefined' || cfg.clipperOn !== false;
}
function asPaneOpen() {
  const p = $('[data-pane="assistant"]'), m = $('#settingsModal');
  return !!(p && m && !p.classList.contains('hidden') && !m.classList.contains('hidden'));
}
function asWantsPoll() {
  if (!AI.open && !asPaneOpen()) return false;
  const s = AI.status;
  return !s || s.installing || (!s.installed && AI.open);
}
function asSchedule() {
  clearTimeout(AI.timer); AI.timer = null;
  if (!asWantsPoll()) return;
  const ms = AI.status && AI.status.installing ? 700 : 2500;
  AI.timer = setTimeout(assistantRefresh, ms);
}
async function assistantRefresh() {
  try { AI.status = await api('/api/assistant/status'); AI.err = ''; }
  catch (e) { AI.err = e.message || "Couldn't check the local assistant."; }
  asSettingsRender(); asPanelState(); asSchedule();
}
function assistantSettingsShow() {
  asSettingsRender(); asPanelState();
  assistantRefresh();
}

function asSettingsRender() {
  const box = $('#asBox'); if (!box) return;
  const s = AI.status, on = asWantedOn();
  const savedOn = typeof cfg === 'undefined' || cfg.clipperOn !== false;
  const where = $('#asWhere');
  if (where) where.textContent = s && s.folder ? 'Folder: ' + s.folder : '';
  let h;
  if (!s) {
    h = `<div class="qerr">${esc(AI.err || 'Checking the local assistant…')}</div>`;
  } else if (s.installing) {
    const p = s.progress >= 0 ? Math.round(s.progress * 100) : null;
    h = `<div>${esc(s.phase || 'Installing…')}${p === null ? '' : ' · ' + p + '%'}</div>${p === null ? '' : `<div class="bar"><div style="width:${p}%"></div></div>`}` +
      '<div class="muted small">You can close Settings and keep working.</div><button data-as="cancel">Stop</button>';
  } else if (on !== savedOn) {
    h = `<div>Click Save to ${on ? 'turn Clipper on' : 'turn Clipper off'}.</div>` +
      `<div class="muted small">${on ? 'The local assistant can be set up once Clipper is on.' : 'Installed files are kept and the local helper stops when you save.'}</div>`;
  } else if (!on) {
    if (s.installed) {
      h = '<div>The local assistant is installed but paused while Clipper is off.</div>' +
        '<div class="muted small">Turn Clipper on above and click Save to use it again. Removing it is still available.</div>' +
        '<button data-as="remove">Remove…</button>';
    } else {
      h = '<div>Clipper is switched off.</div>' +
        '<div class="muted small">Turn it on above and click Save to set up the local assistant. Nothing is installed or running while it is off.</div>';
    }
  } else if (s.installed) {
    h = `<div><span class="qok">The local assistant is ready.</span> <span class="muted small">${esc(s.model)}</span></div>` +
      '<div class="muted small">It starts when you ask Clipper a question and stops itself after 3 minutes without one. Nothing is sent anywhere.</div>' +
      '<button data-as="remove">Remove…</button>';
  } else {
    h = `<div>The local assistant isn't installed yet.</div>` +
      `<div class="muted small">Downloads the engine (about 28 MB) and ${esc(s.model || 'the model')} (about ${Math.round((+s.modelMb || 1300) / 100) / 10} GB). Needs about 3 GB free while installing. Works offline afterwards.</div>` +
      '<button class="primary" data-as="install">Install local assistant</button>';
    if (s.error) h += `<div class="qerr">${esc(s.error)}</div>`;
    else if (s.phase === 'Canceled') h += '<div class="muted small">Installation was stopped. Nothing was kept.</div>';
  }
  // Re-rendering only when the text changes keeps the button under the pointer steady while polling.
  if (h !== AI.boxHtml) { box.innerHTML = h; AI.boxHtml = h; }
}
$('#asOn').addEventListener('change', () => { asSettingsRender(); asSchedule(); });

$('#asBox').addEventListener('click', async e => {
  const b = e.target.closest('[data-as]'); if (!b) return;
  const what = b.dataset.as;
  if (what === 'install') {
    b.disabled = true;
    try { await api('/api/assistant/install', {}); }
    catch (err) { flash(err.message, 'err'); }
    await assistantRefresh();
  } else if (what === 'cancel') {
    b.disabled = true;
    try { await api('/api/assistant/cancel-install', {}); } catch (err) { flash(err.message, 'err'); }
    await assistantRefresh();
  } else if (what === 'remove') {
    const yes = await confirmBox('Remove the local assistant?', 'Deletes the local engine and model from this PC, freeing about 1.4 GB. Your clips, transcripts and settings are not touched.', 'Remove');
    if (!yes) return;
    b.disabled = true;
    try { await api('/api/assistant/uninstall', {}); flash('Local assistant removed.', 'ok'); }
    catch (err) { flash(err.message, 'err'); }
    await assistantRefresh();
  }
});

// ---------- the panel ----------
function asPanelState() {
  const s = AI.status, inst = $('#clipInstall'), input = $('#clipAskInput'), send = $('#clipAskSend');
  if (!inst || !input || !send) return;
  const installing = !!(s && s.installing), installed = asInstalled();
  inst.classList.toggle('hidden', installed);
  if (!installed) {
    const t = $('#clipInstallTitle'), p = $('#clipInstallText');
    if (installing) {
      const pc = Math.max(0, Math.round((+s.progress || 0) * 100));
      t.textContent = 'Installing the local assistant… ' + pc + '%';
      p.textContent = (s.phase ? s.phase + '. ' : '') + 'You can keep working. The question box unlocks when it is ready.';
    } else {
      t.textContent = "The local assistant isn't installed yet";
      p.textContent = 'One small model, installed from Settings. It runs on this PC and works offline afterwards. About 1.3 GB to download.';
    }
  }
  const can = installed && !AI.pending;
  const docked = !!(AI.el && AI.el.classList.contains('clip-docked'));
  input.disabled = !can; send.disabled = !can;
  input.placeholder = AI.pending ? 'Thinking…' : installing ? (docked ? 'Installing…' : 'Installing the local assistant…') : !installed ? (docked ? 'Set up first' : 'Set up the local assistant first') : (docked ? 'Ask Clipper…' : 'Ask about your clips…');
  send.textContent = AI.pending ? 'Thinking…' : 'Ask';
  const sub = $('#clipPanelSub');
  if (sub) sub.textContent = AI.pending ? 'Looking through your clips…' : installed ? 'Local assistant · ' + (s.model || 'on this PC') : installing ? 'Installing…' : 'Not installed yet';
  const f = $('#clipPanelFace'), bf = $('#clipperBtnFace');
  if (f && bf) f.setAttribute('href', bf.getAttribute('href') || '#clipperFace');
  const foot = $('#clipFoot');
  if (foot) foot.textContent = installed ? 'Answers come from your local files and can be wrong. Click a source to check it.' : 'The avatar works without the assistant. Install it in Settings when you want to ask questions.';
}

// The chat is never a floating popup. Each screen gives it a real slot in its own layout:
// Library in the rail under Clipper, Editor and Queue in the existing right column, and
// Transcripts and Voices in their inspector column. Moving the same element keeps one history.
function clipHostFor() {
  if (typeof UI === 'undefined') return null;
  if (UI.screen === 'library') return document.getElementById('clipDock');
  if (UI.screen === 'editor' || UI.screen === 'queue') return document.querySelector('.app > .right');
  if (UI.screen === 'transcripts') {
    const voices = typeof SV !== 'undefined' && SV.view === 'voices';
    return document.querySelector(voices ? '#voList .voinspect' : '#svMain .svinspect');
  }
  return null;
}
function clipPlacePanel() {
  const panel = AI.el;
  if (!panel) return;
  const app = document.querySelector('.app');
  const corner = document.getElementById('clipperCorner');
  const dock = document.getElementById('clipDock');
  const open = AI.open;
  const host = open ? clipHostFor() : null;
  document.querySelectorAll('.clip-host').forEach(h => { if (h !== host) h.classList.remove('clip-host'); });
  if (app) app.classList.toggle('chat-right-open', !!(host && host.classList.contains('right')));
  if (corner) corner.classList.toggle('chat-open', host === dock && !!dock);
  panel.classList.toggle('clip-docked', !!host);
  if (open && host) {
    host.classList.add('clip-host');
    if (panel.parentNode !== host) host.appendChild(panel);
  } else if (panel.parentNode !== document.body) {
    document.body.appendChild(panel);
  }
  if (typeof asPanelState === 'function') asPanelState();
}
function openClipPanel() {
  AI.open = true;
  if (AI.el) AI.el.classList.remove('hidden');
  clipPlacePanel();
  if (typeof clipperMarkSeen === 'function') clipperMarkSeen();
  asPanelState(); asSchedule(); assistantRefresh();
  if (asInstalled()) setTimeout(() => { const i = $('#clipAskInput'); if (i && !i.disabled) i.focus(); }, 30);
}
function closeClipPanel() {
  if (!AI.open) return;
  AI.open = false;
  if (AI.el) AI.el.classList.add('hidden');
  clipPlacePanel();
  asSchedule();
}
function clipPanelToggle() { if (AI.open) closeClipPanel(); else openClipPanel(); }

$('#clipPanelClose').onclick = closeClipPanel;
$('#clipSetup').onclick = () => { closeClipPanel(); openSettings('assistant'); };
$('#clipIntro').addEventListener('click', e => {
  const b = e.target.closest('[data-ask]'); if (!b) return;
  const input = $('#clipAskInput');
  if (!asInstalled()) { openSettings('assistant'); return; }
  input.value = b.dataset.ask; askClipper();
});
$('#clipAskInput').addEventListener('keydown', e => {
  if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); askClipper(); }
});
$('#clipAskInput').addEventListener('input', e => {
  e.target.style.height = 'auto';
  e.target.style.height = Math.min(e.target.scrollHeight, 104) + 'px';
});
$('#clipAskForm').addEventListener('submit', e => { e.preventDefault(); askClipper(); });

function asTurnHTML(t) {
  let h = `<div class="cp-turn" data-t="${t.id}"><div class="cp-q">${esc(t.q)}</div>`;
  if (t.loading) {
    return h + '<div class="cp-a cp-loading"><span class="cp-dots"><i></i><i></i><i></i></span> Looking through your clips…</div></div>';
  }
  if (t.error) {
    return h + `<div class="cp-a cp-err">${esc(t.error)}</div></div>`;
  }
  const map = new Map((t.sources || []).map(s => [s.n, s]));
  const body = esc(t.answer || '').replace(/\n/g, '<br>').replace(/\[(\d+)\]/g, (m, n) => {
    const num = +n;
    return map.has(num) ? `<button type="button" class="cp-cite" data-cite="${num}" title="Open this source">${num}</button>` : esc(m);
  });
  h += `<div class="cp-a">${body}</div>`;
  if (t.warning) h += `<div class="cp-warn">${esc(t.warning)}</div>`;
  if (t.sources && t.sources.length) {
    h += '<div class="cp-srcs"><span class="cp-srcs-h">Sources I used</span>' + t.sources.map(s => {
      const when = fmt(+s.start || 0, 0);
      const who = s.who || (s.role === 'mic' ? 'You' : 'Voice chat');
      return `<button type="button" class="cp-src" data-cite="${s.n}" title="Open the transcript at this line">` +
        `<span class="cp-src-top"><b>${esc(s.name || 'Untitled')}</b><span>${esc(when)}</span></span>` +
        `<span class="cp-src-sub">${s.whole ? 'Recording' : 'Clip'} · ${esc(who)} · ${esc(s.text || '')}</span></button>`;
    }).join('') + '</div>';
  }
  return h + '</div>';
}
function asRenderTurns(scroll) {
  const box = $('#clipTurns'); if (!box) return;
  box.innerHTML = AI.turns.map(asTurnHTML).join('');
  const intro = $('#clipIntro'); if (intro) intro.classList.toggle('hidden', AI.turns.length > 0);
  if (scroll) { const c = $('#clipChat'); if (c) c.scrollTop = c.scrollHeight; }
}

async function askClipper() {
  if (AI.pending) return;
  const input = $('#clipAskInput'), q = input.value.trim();
  if (!q) { input.focus(); return; }
  if (!asInstalled()) { closeClipPanel(); openSettings('assistant'); return; }
  AI.pending = true;
  input.value = ''; input.style.height = 'auto';
  const turn = { id: ++AI.turnSeq, q, loading: true };
  AI.turns.push(turn);
  asRenderTurns(true); asPanelState();
  if (typeof clipRender === 'function') clipRender();
  try {
    const r = await api('/api/assistant/ask', { q }, 200000);
    turn.loading = false;
    turn.answer = r.answer || '';
    turn.sources = toArr(r.sources);
    turn.warning = r.warning || '';
    turn.model = r.model || '';
  } catch (e) {
    turn.loading = false;
    turn.error = e.message || "The local assistant couldn't answer that.";
    if (/installed|reinstall/i.test(turn.error)) assistantRefresh();
  }
  AI.pending = false;
  asRenderTurns(true); asPanelState();
  if (typeof clipRender === 'function') clipRender();
  if (asInstalled()) input.focus();
}

async function clipOpenSource(src) {
  if (!src || !src.out) return;
  if (!trOn()) { flash('Transcripts are switched off in Settings.', 'info'); return; }
  closeClipPanel();
  try { if (typeof pollSaid === 'function') await pollSaid(); } catch (e) { /* the Transcripts screen will show its own error */ }
  openTranscript(src.out);
  if (src.start !== undefined && src.start !== null) svSelect(src.out, { at: +src.start, role: src.role || '' });
}

$('#clipTurns').addEventListener('click', e => {
  const b = e.target.closest('[data-cite]'); if (!b) return;
  const turnEl = b.closest('.cp-turn'), turn = turnEl && AI.turns.find(t => t.id === +turnEl.dataset.t);
  if (!turn) return;
  const src = (turn.sources || []).find(s => s.n === +b.dataset.cite);
  if (src) clipOpenSource(src);
});

// Esc closes the panel before anything else uses it.
document.addEventListener('keydown', e => {
  if (e.key === 'Escape' && AI.open) { e.preventDefault(); e.stopImmediatePropagation(); closeClipPanel(); }
}, true);

