// Clip Creator: Clipper, the little robot companion.
// He watches the status the app already polls (queue, transcripts, recordings folder), shows
// a mood, and says short useful things. He is only a listener: if this file fails, all the
// real work carries on.

'use strict';

const CLIP = {
  inited: false, enabled: false, active: null, activeTimer: null, unread: false,
  pending: [], flushTimer: null,
  qPrev: new Map(), qSeen: false, trPrev: new Map(), trSeen: false,
  problems: new Map(), ourOutputs: new Set(),
  watch: { folder: '', known: new Map(), timer: null, busy: false },
  fxMood: '', fxTimer: null,
};

const CLIP_FACE = { idle: '#clipperFace', happy: '#clipperFace', working: '#clipperFaceWork', alert: '#clipperFaceWorry', thinking: '#clipperFaceWork' };

function clipNorm(p) { return String(p || '').replace(/\//g, '\\').toLowerCase(); }
function clipBase(p) { return String(p || '').split(/[\\/]/).pop(); }
function clipShort(s, n) { s = String(s || '').trim(); n = n || 34; return s.length > n ? s.slice(0, n - 1).trimEnd() + '…' : s; }
function clipPct(p) { return Math.max(0, Math.min(100, Math.round((+p || 0) * 100))); }
function clipAgo() { return 'now'; }

// ---------- what is running right now ----------
function clipLive() {
  const items = [];
  const q = (typeof QS !== 'undefined' && QS.jobs) || [];
  const tr = (typeof TR !== 'undefined' && TR.jobs) || [];
  const tw = tr.find(j => j.state === 'working');
  if (tw) {
    items.push({ priority: 0, kind: 'transcribe', mood: 'working', progress: Math.max(0, Math.min(1, +tw.progress || 0)),
      title: `Transcribing "${clipShort(tw.name || clipBase(tw.clip))}"`, rest: `${clipPct(tw.progress)}% done.` });
  }
  const ex = q.find(j => j.state === 'working');
  if (ex) {
    items.push({ priority: 1, kind: 'export', mood: 'working', progress: Math.max(0, Math.min(1, +ex.progress || 0)),
      title: `Exporting "${clipShort(ex.outName || ex.title)}"`, rest: `${clipPct(ex.progress)}% done.` });
  }
  const up = q.find(j => j.uploadState === 'uploading' && j.state === 'done');
  if (up) {
    items.push({ priority: 2, kind: 'upload', mood: 'working', progress: Math.max(0, Math.min(1, +up.upProgress || 0)),
      title: `Uploading "${clipShort(up.outName || up.title)}"`, rest: `${clipPct(up.upProgress)}% sent to Immich.` });
  }
  const nTrWait = tr.filter(j => j.state === 'waiting').length;
  if (nTrWait) {
    const v = (typeof TR !== 'undefined' && TR.view) || {};
    const first = tr.find(j => j.state === 'waiting') || {};
    let rest = nTrWait === 1 ? 'It will start when Whisper is free.' : 'They will start when Whisper is free.';
    if (v.whisper && !v.ready && !v.whisper.installing) rest = 'Whisper still needs setting up in Settings.';
    else if (v.game && !first.now) rest = `Waiting for ${clipShort(v.game, 28)} to close.`;
    items.push({ priority: 3, kind: 'transcribe-wait', mood: 'working',
      title: nTrWait === 1 ? '1 transcript is waiting' : `${nTrWait} transcripts are waiting`, rest });
  }
  const nExWait = q.filter(j => j.state === 'queued').length;
  if (nExWait) items.push({ priority: 4, kind: 'export-wait', mood: 'working',
    title: nExWait === 1 ? '1 export is waiting' : `${nExWait} exports are waiting`, rest: 'Waiting in the queue.' });
  const nUpWait = q.filter(j => j.state === 'done' && j.uploadState === 'queued').length;
  if (nUpWait) items.push({ priority: 5, kind: 'upload-wait', mood: 'working',
    title: nUpWait === 1 ? '1 upload is waiting' : `${nUpWait} uploads are waiting`, rest: 'Waiting for their turn to upload.' });
  items.sort((a, b) => a.priority - b.priority);
  if (!items.length) return null;
  return Object.assign({}, items[0], { extras: items.slice(1) });
}
function clipLiveShort(it) {
  if (!it) return '';
  return it.title + (typeof it.progress === 'number' ? ' · ' + clipPct(it.progress) + '%' : '');
}

// ---------- messages ----------
function clipIdle() {
  return { mood: 'idle', title: 'Ready when you are.', rest: 'Open a recording or drop one into your folder to start clipping.', dismissible: false };
}
function clipProblemView() {
  const probs = [...CLIP.problems.values()];
  if (!probs.length) return null;
  const kinds = new Set(probs.map(p => p.kind));
  const toTr = kinds.size === 1 && kinds.has('transcript');
  const one = probs.length === 1;
  const title = one ? probs[0].title : `${probs.length} things need attention.`;
  let rest;
  if (one) rest = probs[0].rest || '';
  else rest = probs.slice(0, 2).map(p => p.title).join(' ') + (probs.length > 2 ? ' And more.' : '');
  return {
    mood: 'alert', title, rest, dismissible: false,
    action: { label: toTr ? 'Open Transcripts' : 'Open Queue', fn: () => { if (toTr) { showScreen('transcripts'); svView('list'); } else showScreen('queue'); } },
  };
}
function clipViewForCorner(live) {
  return CLIP.active || live || clipProblemView() || clipIdle();
}
function clipMood(live, view) {
  // A real problem keeps him looking concerned until it is sorted, even during a happy moment.
  if (CLIP.problems.size) return 'alert';
  if (CLIP.active) return CLIP.active.mood || 'happy';
  return live ? 'working' : 'idle';
}

function clipSay(msg) {
  if (!CLIP.inited || !CLIP.enabled) return;
  const ms = msg.ms || (msg.mood === 'alert' ? 15000 : 9000);
  const open = typeof AI !== 'undefined' && AI.open;
  // Off the Library, a message waits in the popup until it has been seen, instead of timing out.
  const unseen = UI.screen !== 'library' && !open;
  CLIP.active = Object.assign({}, msg, { ms, unseen, until: unseen ? Infinity : Date.now() + ms, dismissible: msg.dismissible !== false });
  CLIP.unread = unseen;
  clearTimeout(CLIP.activeTimer);
  if (!unseen) CLIP.activeTimer = setTimeout(() => { CLIP.active = null; clipRender(); }, ms + 20);
  clipRender();
}
function clipperDismiss() {
  CLIP.active = null;
  CLIP.unread = false;
  clearTimeout(CLIP.activeTimer);
  clipRender();
}
// Opening the popup or coming back to the Library counts as seeing the latest message.
function clipperMarkSeen() {
  if (!CLIP.inited || !CLIP.enabled) return;
  const a = CLIP.active;
  if (a && a.unseen) {
    a.unseen = false;
    const ms = a.ms || (a.mood === 'alert' ? 15000 : 9000);
    a.until = Date.now() + ms;
    clearTimeout(CLIP.activeTimer);
    CLIP.activeTimer = setTimeout(() => { CLIP.active = null; clipRender(); }, ms + 20);
  }
  CLIP.unread = false;
  clipRender();
}

// ---------- drawing Clipper ----------
function clipSetMood(mood) {
  const m = mood === 'happy' || mood === 'working' || mood === 'alert' || mood === 'thinking' ? mood : 'idle';
  const art = $('#clipperArtSvg');
  if (art) art.setAttribute('data-mood', CLIP.fxMood || m);
  const wrap = $('#clipperArt');
  if (wrap) wrap.classList.toggle('thinking', m === 'thinking');
  const btn = $('#clipperBtn');
  if (btn) {
    btn.classList.toggle('is-idle', m === 'idle' || m === 'happy');
    btn.classList.toggle('is-happy', m === 'happy');
    btn.classList.toggle('is-working', m === 'working' || m === 'thinking');
    btn.classList.toggle('is-thinking', m === 'thinking');
    btn.classList.toggle('is-alert', m === 'alert');
  }
  const use = $('#clipperBtnFace');
  const href = CLIP_FACE[m] || CLIP_FACE.idle;
  if (use) use.setAttribute('href', href);
  if (use && use.getAttribute('href') !== href) use.setAttributeNS('http://www.w3.org/1999/xlink', 'xlink:href', href);
}
function clipApplyFields(ids, view) {
  const t = $(ids.title), r = $(ids.rest), w = $(ids.why), bar = $(ids.bar), fill = $(ids.barFill);
  const act = $(ids.act), dis = $(ids.dismiss);
  if (t) t.textContent = view.title || '';
  if (r) r.textContent = view.rest || '';
  if (w) { w.textContent = view.why || ''; w.classList.toggle('hidden', !view.why); }
  if (bar && fill) {
    const on = typeof view.progress === 'number';
    bar.classList.toggle('hidden', !on);
    if (on) fill.style.width = clipPct(view.progress) + '%';
  }
  if (act) {
    act.classList.toggle('hidden', !view.action);
    if (view.action) { act.textContent = view.action.label; act.onclick = () => { CLIP.active = null; clearTimeout(CLIP.activeTimer); clipRender(); view.action.fn(); }; }
    else act.onclick = null;
  }
  if (dis) { dis.classList.toggle('hidden', !view.dismissible); dis.onclick = clipperDismiss; }
  if (ids.actions) $(ids.actions).classList.toggle('hidden', !(view.action || view.dismissible));
}
function clipRender() {
  if (!CLIP.inited || !CLIP.enabled) return;
  const now = Date.now();
  if (CLIP.active && CLIP.active.until <= now) CLIP.active = null;
  const live = clipLive();
  let view = clipViewForCorner(live);
  const thinking = typeof AI !== 'undefined' && AI.pending;
  if (thinking) {
    view = { mood: 'thinking', title: 'Thinking about that\u2026', rest: 'Looking through your clips and transcripts.', dismissible: false };
  }
  const mood = thinking ? 'thinking' : clipMood(live, view);
  clipSetMood(mood);

  // The same words in two places: the Library bubble and the popup's "Clipper says" block.
  clipApplyFields({
    title: '#clipperTitle', rest: '#clipperRest', why: '#clipperWhy', bar: '#clipperBar', barFill: '#clipperBarFill',
    act: '#clipperAct', dismiss: '#clipperDismiss', actions: '#clipperActions',
  }, view);
  clipApplyFields({
    title: '#clipSayTitle', rest: '#clipSayRest', why: '#clipSayWhy', bar: '#clipSayBar', barFill: '#clipSayBarFill',
    act: '#clipSayAct', dismiss: '#clipSayDismiss', actions: '#clipSayActions',
  }, view);
  const here = $('#clipperHere'), cap = $('#clipperCap'), dot = $('#clipperCornerDot');
  const s = { idle: ['Clipper is here', 'Clipper · ready to help'], happy: ['Clipper is pleased', 'Clipper · happy to help'], working: ['Clipper is working', 'Clipper · working'], alert: ['Clipper needs a hand', 'Clipper · needs attention'], thinking: ['Clipper is thinking', 'Clipper · thinking'] }[mood] || ['Clipper is here', 'Clipper · ready to help'];
  if (here) here.textContent = s[0];
  if (cap) cap.textContent = s[1];
  if (dot) dot.className = 'c-dot ' + mood;

  // Quiet line in the Library corner: live work not already shown in the bubble.
  let quiet = '';
  if (live) {
    if (view === live) quiet = live.extras.map(clipLiveShort).join(' · ');
    else quiet = clipLiveShort(live) + (live.extras.length ? ' · ' + live.extras.map(clipLiveShort).join(' · ') : '');
  }
  const qEl = $('#clipperQuiet'), qTxt = $('#clipperQuietText');
  if (qEl && qTxt) { qTxt.textContent = quiet; qEl.classList.toggle('hidden', !quiet); qEl.title = quiet; }

  // Header face: title plus a gentle ring while a message waits to be seen.
  const btn = $('#clipperBtn');
  if (btn) {
    const label = 'Clipper: ' + (view.title || 'Ready');
    btn.title = label;
    btn.setAttribute('aria-label', label);
    btn.classList.toggle('has-news', !!CLIP.unread);
  }
  const when = $('#clipSayWhen');
  if (when) when.textContent = CLIP.active || live || thinking ? 'now' : '';
}

// ---------- turning app status into short messages ----------
function clipEvent(type, data) {
  if (!CLIP.inited || !CLIP.enabled) return;
  CLIP.pending.push({ type, data: data || {} });
  clearTimeout(CLIP.flushTimer);
  CLIP.flushTimer = setTimeout(clipFlush, 260);
}
function clipPlural(n, one, many) { return n === 1 ? one : many; }
function clipFailRest(err, where) {
  err = String(err || '').trim();
  return err ? clipShort(err, 110) : `Open the ${where} to see why.`;
}
function clipFlush() {
  const ev = CLIP.pending.splice(0);
  if (!ev.length) return;
  const gets = t => ev.filter(e => e.type === t).map(e => e.data);
  const fails = gets('fail');
  if (fails.length) {
    const trOnly = fails.every(f => f.kind === 'transcript');
    let title, rest;
    if (fails.length === 1) { title = fails[0].title; rest = fails[0].rest; }
    else { title = `${fails.length} things need attention.`; rest = fails.slice(0, 2).map(f => f.title).join(' '); }
    clipSay({ mood: 'alert', title, rest, ms: 15000, dismissible: false, action: {
      label: trOnly ? 'Open Transcripts' : 'Open Queue',
      fn: () => { if (trOnly) { showScreen('transcripts'); svView('list'); } else showScreen('queue'); },
    } });
    return;
  }

  const news = gets('new'), clips = gets('export-clip'), wholes = gets('export-whole'), ups = gets('upload'), trs = gets('transcript');
  const parts = [];
  const add = (short, long, rest, action) => parts.push({ short, long, rest, action });

  if (news.length) {
    const paths = news.flatMap(n => n.paths || []);
    const n = paths.length;
    add(`Found ${n} new ${clipPlural(n, 'recording', 'recordings')}.`, null,
      `${clipPlural(n, 'It is', 'They are')} ready to clip.`, { label: 'View', fn: clipShowNew });
  }
  const ne = clips.length + wholes.length;
  if (ne) {
    const c = clips.length, w = wholes.length;
    const name = c === 1 && !w ? `"${clipShort(clips[0].name)}"` : '';
    const short = c && !w ? `Saved ${c} ${clipPlural(c, 'clip', 'clips')}` : (!c && w ? `Exported ${w} ${clipPlural(w, 'recording', 'recordings')}` : `Saved ${ne} exports`);
    add(short, c === 1 && !w ? `Saved ${name}.` : `${short}.`, c === 1 && !w ? 'It is ready in your exports.' : 'They are ready in your exports.', { label: 'Open Queue', fn: () => showScreen('queue') });
  }
  if (ups.length) {
    const n = ups.length, one = n === 1 ? ups[0] : null;
    if (one && one.duplicate) {
      add(`"${clipShort(one.name)}" is in Immich`, `"${clipShort(one.name)}" is already in Immich.`, 'No upload was needed.', { label: 'Open Queue', fn: () => showScreen('queue') });
    } else if (one && one.uploaded) {
      add(`Uploaded "${clipShort(one.name)}" to Immich`, null, 'It is in your Immich library now.', { label: 'Open Queue', fn: () => showScreen('queue') });
    } else {
      add(`Uploaded ${n} ${clipPlural(n, 'clip', 'clips')} to Immich`, null, 'They are in your Immich library now.', { label: 'Open Queue', fn: () => showScreen('queue') });
    }
  }
  if (trs.length) {
    const n = trs.length;
    if (n === 1) add('A transcript is ready', `Transcript ready for "${clipShort(trs[0].name)}".`, 'You can read and check it now.', { label: 'Open Transcripts', fn: clipOpenTranscripts });
    else add(`${n} transcripts are ready`, null, 'They are ready to read and check.', { label: 'Open Transcripts', fn: clipOpenTranscripts });
  }
  if (!parts.length) { clipRender(); return; }

  if (parts.length === 1) {
    const p = parts[0];
    const title = p.long || (p.short.endsWith('.') ? p.short : p.short + '.');
    clipSay({ mood: 'happy', title, rest: p.rest || '', action: p.action });
    return;
  }
  // Several things finished at once: one line, not a stack of bubbles.
  const title = parts.map(p => p.short).join(' · ') + '.';
  clipSay({ mood: 'happy', title, rest: parts[0].rest, action: parts[0].action });
}
function clipOpenTranscripts() {
  if (trOn()) { showScreen('transcripts'); svView('list'); }
}
function clipShowNew() {
  if (typeof setLibSource === 'function' && typeof LIBSRC !== 'undefined' && LIBSRC !== 'local') setLibSource('local');
  if (UI.screen !== 'library') showScreen('library');
  const q = $('#search'); if (q) q.value = '';
  L.filter = ''; L.show = 'all'; L.sort = 'new';
  if (typeof showSortFilter === 'function') showSortFilter();
  if (typeof renderLibrary === 'function') renderLibrary(true);
  const lib = $('#lib'); if (lib) lib.scrollTop = 0;
  if (typeof loadFiles === 'function') loadFiles(true);
}

// ---------- watching the queue and transcripts (same polls the app already runs) ----------
function clipperQueue(jobs) {
  if (!CLIP.inited || !CLIP.enabled) return;
  jobs = Array.isArray(jobs) ? jobs : [];
  const prev = CLIP.qPrev, next = new Map();
  for (const j of jobs) {
    const key = String(j.id);
    const cur = { state: j.state || '', up: j.uploadState || 'none', output: j.output || '', name: j.outName || j.title || 'clip' };
    next.set(key, cur);
    if (j.output) CLIP.ourOutputs.add(clipNorm(j.output));
    const was = prev.get(key);
    if (!CLIP.qSeen || !was) continue;
    const where = 'queue';
    if (was.state !== cur.state) {
      if (cur.state === 'done' && was.state) {
        CLIP.problems.delete('q:' + key + ':export');
        clipEvent(j.kind === 'whole' ? 'export-whole' : 'export-clip', { name: cur.name });
      } else if (cur.state === 'failed') {
        const title = `"${clipShort(cur.name)}" couldn't be exported.`;
        const rest = clipFailRest(j.error, where);
        CLIP.problems.set('q:' + key + ':export', { kind: 'queue', title, rest });
        clipEvent('fail', { kind: 'queue', title, rest });
      } else if (cur.state === 'queued' || cur.state === 'working') {
        CLIP.problems.delete('q:' + key + ':export');
      }
    }
    if (was.up !== cur.up) {
      if (cur.up === 'done' && cur.state === 'done') {
        CLIP.problems.delete('q:' + key + ':upload');
        clipEvent('upload', { name: cur.name, duplicate: j.uploaded === 'duplicate', uploaded: j.uploaded === 'uploaded' || !!j.uploaded });
      } else if (cur.up === 'failed') {
        const title = `"${clipShort(cur.name)}" didn't upload to Immich.`;
        const rest = clipFailRest(j.uploadError, where);
        CLIP.problems.set('q:' + key + ':upload', { kind: 'queue', title, rest });
        clipEvent('fail', { kind: 'queue', title, rest });
      } else if (cur.up === 'queued' || cur.up === 'uploading' || cur.up === 'none' || cur.up === 'canceled') {
        CLIP.problems.delete('q:' + key + ':upload');
      }
    }
  }
  for (const k of [...CLIP.problems.keys()]) {
    if (!k.startsWith('q:')) continue;
    const id = k.slice(2).split(':')[0];
    if (!next.has(id)) CLIP.problems.delete(k);
  }
  CLIP.qPrev = next; CLIP.qSeen = true;
  clipRender();
}

function clipperTranscripts(jobs) {
  if (!CLIP.inited || !CLIP.enabled) return;
  jobs = Array.isArray(jobs) ? jobs : [];
  const prev = CLIP.trPrev, next = new Map();
  for (const j of jobs) {
    const key = String(j.id);
    const name = j.name || clipBase(j.clip) || 'clip';
    const cur = { state: j.state || '', name };
    next.set(key, cur);
    const was = prev.get(key);
    if (!CLIP.trSeen || !was) continue;
    if (was.state !== cur.state) {
      if (cur.state === 'done' && was.state) {
        CLIP.problems.delete('tr:' + key);
        clipEvent('transcript', { name });
      } else if (cur.state === 'failed') {
        const title = `"${clipShort(name)}" couldn't be transcribed.`;
        const rest = clipFailRest(j.error, 'Transcripts');
        CLIP.problems.set('tr:' + key, { kind: 'transcript', title, rest });
        clipEvent('fail', { kind: 'transcript', title, rest });
      } else if (cur.state === 'waiting' || cur.state === 'working') {
        CLIP.problems.delete('tr:' + key);
      }
    }
  }
  for (const k of [...CLIP.problems.keys()]) {
    if (!k.startsWith('tr:')) continue;
    if (!next.has(k.slice(3))) CLIP.problems.delete(k);
  }
  CLIP.trPrev = next; CLIP.trSeen = true;
  clipRender();
}

// ---------- new recordings (light folder check, also while you are in the Editor) ----------
function clipWatchReset(folder, files) {
  const w = CLIP.watch;
  w.folder = String(folder || '');
  w.known = new Map();
  for (const f of toArr(files)) {
    const key = clipNorm(f.path);
    if (!key || CLIP.ourOutputs.has(key)) continue;
    w.known.set(key, { path: f.path, size: +f.size || 0, mtime: +f.mtime || 0, pending: false, since: 0 });
  }
}
function clipWatchCheck(folder, files) {
  const w = CLIP.watch;
  folder = String(folder || '');
  if (!w.folder || clipNorm(w.folder) !== clipNorm(folder)) { clipWatchReset(folder, files); return; }
  const now = Date.now(), next = new Map(), fresh = [];
  for (const f of toArr(files)) {
    const key = clipNorm(f.path);
    if (!key || CLIP.ourOutputs.has(key)) continue;
    const size = +f.size || 0, mtime = +f.mtime || 0;
    const old = w.known.get(key);
    if (!old) {
      // First sighting: wait until two checks in a row agree, so OBS can finish writing.
      next.set(key, { path: f.path, size, mtime, pending: true, since: now });
    } else if (old.pending) {
      if (old.size === size && old.mtime === mtime) {
        if (now - old.since >= 5000) fresh.push(f.path);
        next.set(key, { path: old.path, size, mtime, pending: true, since: old.since });
      } else {
        next.set(key, { path: f.path, size, mtime, pending: true, since: now });
      }
    } else {
      next.set(key, { path: f.path, size, mtime, pending: false, since: 0 });
    }
  }
  for (const p of fresh) { const e = next.get(clipNorm(p)); if (e) e.pending = false; }
  w.known = next;
  if (fresh.length) clipEvent('new', { paths: fresh });
}
async function clipWatchTick() {
  clearTimeout(CLIP.watch.timer);
  CLIP.watch.timer = null;
  if (!CLIP.enabled) return;
  if (!document.hidden) {
    const folder = (typeof cfg !== 'undefined' && cfg.sourceFolder) || '';
    if (!folder) { CLIP.watch.folder = ''; CLIP.watch.known = new Map(); }
    else {
      try {
        const r = await api('/api/library/watch?folder=' + encodeURIComponent(folder));
        if (CLIP.enabled && ((typeof cfg !== 'undefined' && cfg.sourceFolder) || '') === folder) clipWatchCheck(folder, r.files);
      } catch (e) { /* a folder that is being moved or is offline just waits for the next check */ }
    }
  }
  if (CLIP.enabled) CLIP.watch.timer = setTimeout(clipWatchTick, 8000);
}

// ---------- eyes, thoughts and little reactions ----------
const CLIP_GAZE = { x: 0, y: 0, raf: 0 };
function clipLookAt(e) {
  CLIP_GAZE.x = e.clientX; CLIP_GAZE.y = e.clientY;
  if (!CLIP_GAZE.raf) CLIP_GAZE.raf = requestAnimationFrame(clipApplyGaze);
}
function clipApplyGaze() {
  CLIP_GAZE.raf = 0;
  const art = $('#clipperArtSvg'); if (!art) return;
  const r = art.getBoundingClientRect();
  if (!r.width || !r.height) return;
  const cx = r.left + r.width * 0.5, cy = r.top + r.height * 0.39; // the eye line in the supplied SVG
  const dx = Math.max(-1, Math.min(1, (CLIP_GAZE.x - cx) / Math.max(260, window.innerWidth * 0.45)));
  const dy = Math.max(-1, Math.min(1, (CLIP_GAZE.y - cy) / Math.max(180, window.innerHeight * 0.4)));
  art.style.setProperty('--look-x', (dx * 1.8).toFixed(2));
  art.style.setProperty('--look-y', (dy * 1.4).toFixed(2));
}
function clipLookAway() {
  CLIP_GAZE.x = 0; CLIP_GAZE.y = 0;
  const art = $('#clipperArtSvg');
  if (art) { art.style.setProperty('--look-x', '0'); art.style.setProperty('--look-y', '0'); }
}
// Three tiny reactions depending on where he is clicked: hat (clap), body (happy hop), thruster (boost).
function clipArtClick(e) {
  if (!CLIP.inited || !CLIP.enabled) return;
  const wrap = $('#clipperArt'), art = $('#clipperArtSvg');
  if (!wrap || !art) return;
  const r = art.getBoundingClientRect();
  const y = r.height ? (e.clientY - r.top) / r.height : 0.5;
  const fx = y < 0.46 ? 'fx-clap' : y > 0.74 ? 'fx-boost' : 'fx-hop';
  wrap.classList.remove('fx-clap', 'fx-hop', 'fx-boost');
  void wrap.offsetWidth;
  wrap.classList.add(fx);
  CLIP.fxMood = 'happy';
  clearTimeout(CLIP.fxTimer);
  CLIP.fxTimer = setTimeout(() => {
    wrap.classList.remove('fx-clap', 'fx-hop', 'fx-boost');
    CLIP.fxMood = '';
    clipRender();
  }, 900);
  clipRender();
}

// ---------- start-up, screen changes and the master switch ----------
function clipperScreen(name) {
  if (!CLIP.inited || !CLIP.enabled) return;
  if (name === 'library') {
    CLIP.unread = false;
    if (CLIP.active && CLIP.active.unseen) clipperMarkSeen(); else clipRender();
  } else {
    clipRender();
  }
  if (typeof clipPlacePanel === 'function') clipPlacePanel();
}
function clipperInit() {
  if (!CLIP.inited) {
    CLIP.inited = true;
    const btn = $('#clipperBtn');
    if (btn) btn.onclick = () => { if (typeof clipPanelToggle === 'function') clipPanelToggle(); };
    window.addEventListener('pointermove', clipLookAt, { passive: true });
    window.addEventListener('blur', clipLookAway);
    document.addEventListener('mouseleave', clipLookAway);
    const art = $('#clipperArt');
    if (art) art.addEventListener('click', clipArtClick);
  }
  clipperSetEnabled(!(typeof cfg !== 'undefined') || cfg.clipperOn !== false);
}
// Off hides Clipper everywhere, stops the folder checks and drops pending messages. Installed
// assistant files are kept; only Remove deletes those. Back off to on starts from a clean baseline.
function clipperSetEnabled(on) {
  on = !!on;
  if (!CLIP.inited) return;
  const was = CLIP.enabled;
  CLIP.enabled = on;
  document.body.classList.toggle('clipper-off', !on);
  clearTimeout(CLIP.watch.timer); CLIP.watch.timer = null;
  clearTimeout(CLIP.activeTimer); CLIP.activeTimer = null;
  clearTimeout(CLIP.flushTimer); CLIP.flushTimer = null;
  clearTimeout(CLIP.fxTimer); CLIP.fxTimer = null;
  CLIP.fxMood = '';
  const fxArt = $('#clipperArt');
  if (fxArt) fxArt.classList.remove('fx-clap', 'fx-hop', 'fx-boost', 'thinking');
  CLIP.pending = [];
  CLIP.active = null;
  CLIP.unread = false;
  CLIP.qPrev = new Map(); CLIP.trPrev = new Map();
  CLIP.qSeen = false; CLIP.trSeen = false;
  CLIP.problems.clear();
  CLIP.watch.folder = ''; CLIP.watch.known = new Map();
  if (!on) {
    if (typeof AI !== 'undefined' && AI.open && typeof closeClipPanel === 'function') closeClipPanel();
    return;
  }
  if (!was) CLIP.watch.timer = setTimeout(clipWatchTick, 1200);
  clipRender();
  if (typeof assistantRefresh === 'function') assistantRefresh();
}
