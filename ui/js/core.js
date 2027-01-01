// Clip Creator: Shared helpers, keyframe maths and the timeline view.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';
const $ = s => document.querySelector(s);
const video = $('#video'), tl = $('#tl'), cv = $('#cv'), ctx = cv.getContext('2d'), segLayer = $('#segs');
const ov = $('#ov'), thumb = $('#thumb');

const S = { file: null, duration: 0, kf: [], segs: [], sel: -1, viewStart: 0, viewDur: 1,
            codec: '', date: '', dateLabel: '', dateCheck: false, dateManual: null, ext: '', busy: false, playSections: false, fallback: 0,
            markers: [], suggested: [], handled: [], kept: [], sugSel: null, strip: null, waves: [], wave: new Uint8Array(0), waveNote: '', waveLoud: 256, waveMid: 256, undo: [], redo: [], marksLoaded: false,
            msel: new Set() };   // msel: several sections selected at once (Ctrl / Shift click, Ctrl+A)
const UI = { screen: 'library' };
const L = { files: [], sel: new Set(), lastClicked: null, filter: '', view: 'grid', tw: 360, folder: '',
            sort: 'new', show: 'all', hidden: new Set(), cursor: null, loadedOnce: false };
let cfg = { gameNames: [] };
let dirtyCanvas = true, dirtySegs = true;
let jobBusy = false;

// ---------- icons ----------
// Line icons drawn with the text colour (stroke and fill come from the stylesheet).
const ICONS = {
  play: '<path d="M7 4.5v15l12.5-7.5Z" fill="currentColor"/>',
  pause: '<path d="M7 5h3.2v14H7zM13.8 5H17v14h-3.2z" fill="currentColor" stroke="none"/>',
  volume: '<path d="M11 5 6 9H3v6h3l5 4Z"/><path d="M15.5 8.5a5 5 0 0 1 0 7M18.5 5.5a9 9 0 0 1 0 13"/>',
  volLow: '<path d="M11 5 6 9H3v6h3l5 4Z"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/>',
  mute: '<path d="M11 5 6 9H3v6h3l5 4Z"/><path d="m16 9 6 6M22 9l-6 6"/>',
  x: '<path d="M18 6 6 18M6 6l12 12"/>',
};
function ico(name, size = 18) { return `<svg class="i" width="${size}" height="${size}" viewBox="0 0 24 24" aria-hidden="true">${ICONS[name]}</svg>`; }

// ---------- helpers ----------
// This run's secret (put into the page by the app): the API asks for it in a header, and
// media/thumbnail URLs get it as ?token= since <video> and <img> can't send headers.
const CC_TOKEN = (document.querySelector('meta[name="cc-token"]') || {}).content || '';
function authUrl(url) {
  if (!CC_TOKEN) return url;
  return url + (url.includes('?') ? '&' : '?') + 'token=' + encodeURIComponent(CC_TOKEN);
}
// Sends JSON as the page closes, where ordinary api() calls may be cut off. The token has to
// go in the URL because sendBeacon cannot set the X-CC-Token header.
function beacon(path, body) {
  if (body === undefined) return navigator.sendBeacon(authUrl(path));
  return navigator.sendBeacon(authUrl(path), new Blob([JSON.stringify(body)], { type: 'application/json' }));
}
function mediaSrc(path) { return authUrl(MEDIA + path); }
// Images with data-remove-on-error are removed if they fail to load (no inline onerror,
// so the page can run under a strict Content-Security-Policy).
document.addEventListener('error', e => {
  const t = e.target;
  if (t && t.tagName === 'IMG' && t.hasAttribute('data-remove-on-error')) t.remove();
}, true);

// Every request gives up after a while, so one stuck request can never freeze the app.
// (Folder and file pickers wait for you, so they have no time limit.)
const NO_TIMEOUT = new Set(['/api/pick-file', '/api/pick-folder', '/api/names', '/api/tr/pick', '/api/tr/zip', '/api/tr/caption', '/api/said/immich-download', '/api/immich/edit', '/api/tr/immich']);
async function api(path, body, timeoutMs) {
  const opt = body === undefined ? { cache: 'no-store', headers: { 'X-CC-Token': CC_TOKEN } }
    : { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CC-Token': CC_TOKEN }, body: JSON.stringify(body) };
  const ms = timeoutMs || (NO_TIMEOUT.has(path) ? 0 : 30000);
  let timer = null;
  if (ms) { const ac = new AbortController(); opt.signal = ac.signal; timer = setTimeout(() => ac.abort(), ms); }
  try {
    let r;
    try { r = await fetch(path, opt); }
    catch (e) { throw new Error(e.name === 'AbortError' ? 'Clip Creator took too long to answer. Try again.' : "Can't reach Clip Creator. Is it still running?"); }
    let j = null; try { j = await r.json(); } catch (e) {}
    if (!r.ok) throw new Error((j && j.error) || ('HTTP ' + r.status));
    return j;
  } finally { clearTimeout(timer); }
}
// Window title shows what background work is running (export/upload/transcribe).
let lastWindowTitle = '';
function updateWindowTitle() {
  let t = 'Clip Creator';
  const q = (typeof QS !== 'undefined' && QS.jobs) || [];
  const tr = (typeof TR !== 'undefined' && TR.jobs) || [];
  const ex = q.find(j => j.state === 'working');
  const up = q.find(j => j.uploadState === 'uploading');
  const tj = tr.find(j => j.state === 'working');
  if (ex) t = `Clip Creator — Exporting ${Math.round((ex.progress || 0) * 100)}%`;
  else if (up) t = `Clip Creator — Uploading ${Math.round((up.upProgress || 0) * 100)}%`;
  else if (tj) t = `Clip Creator — Transcribing ${Math.round((tj.progress || 0) * 100)}%`;
  if (t !== lastWindowTitle) {
    lastWindowTitle = t;
    api('/api/title', { title: t }).catch(() => {});
  }
}
let MEDIA = '';   // video comes from its own port (see the server)
function mediaUrl() { return mediaSrc('/media/preview?t=' + Date.now()); }
const sleep = ms => new Promise(r => setTimeout(r, ms));
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
function esc(s) { return String(s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c])); }
function fmt(t, d = 1) {
  if (!isFinite(t)) t = 0;
  const neg = t < 0; t = Math.abs(t);
  const h = Math.floor(t / 3600), m = Math.floor(t % 3600 / 60), s = t - h * 3600 - m * 60;
  let ss = s.toFixed(d); if (s < 10) ss = '0' + ss;
  if (ss.startsWith('60')) ss = d ? '59.' + '9'.repeat(d) : '59';
  return (neg ? '-' : '') + (h ? h + ':' + String(m).padStart(2, '0') : m) + ':' + ss;
}
function fmtSize(b) { return b > 1e9 ? (b / 1e9).toFixed(2) + ' GB' : (b / 1e6).toFixed(0) + ' MB'; }
function relX(e) { return e.clientX - tl.getBoundingClientRect().left; }
// Windows PowerShell can send a list as {"value":[...],"Count":n}; accept both shapes.
function toArr(x) { return Array.isArray(x) ? x : (x && Array.isArray(x.value) ? x.value : []); }

// ---------- keyframes ----------
function kfFloor(t) { const a = S.kf; let lo = 0, hi = a.length - 1, r = a.length ? a[0] : 0; while (lo <= hi) { const m = (lo + hi) >> 1; if (a[m] <= t + 1e-6) { r = a[m]; lo = m + 1; } else hi = m - 1; } return r; }
function kfCeil(t) { const a = S.kf; let lo = 0, hi = a.length - 1, r = null; while (lo <= hi) { const m = (lo + hi) >> 1; if (a[m] >= t - 1e-6) { r = a[m]; hi = m - 1; } else lo = m + 1; } return r; }
// Keyframe nearest to t, but only within [lo, hi]. null if there is none in that range.
function kfNearestIn(t, lo, hi) {
  if (hi < lo - 1e-6) return null;
  t = clamp(t, lo, hi);
  const c = [kfFloor(t), kfCeil(t)].filter(x => x !== null && x >= lo - 1e-6 && x <= hi + 1e-6);
  if (!c.length) return null;
  return c.reduce((p, x) => Math.abs(x - t) < Math.abs(p - t) ? x : p);
}
// Section ends sit on a keyframe (the cut stops just before it) or on the end of the file.
function endNearestIn(t, lo, hi) {
  if (hi <= lo + 1e-6) return null;
  t = clamp(t, lo, hi);
  const c = [kfFloor(t), kfCeil(t), kfCeil(lo + 1e-3), S.duration].filter(x => x !== null && x > lo + 1e-6 && x <= hi + 1e-6);
  if (!c.length) return null;
  return c.reduce((p, x) => Math.abs(x - t) < Math.abs(p - t) ? x : p);
}
function endCeil(t, hi) { const c = kfCeil(t); const e = c === null ? S.duration : c; return Math.min(e, hi); }
function bounds(i) {
  const lo = i > 0 ? S.segs[i - 1].end : 0;
  const hi = i < S.segs.length - 1 ? S.segs[i + 1].start : S.duration;
  return [lo, hi];
}

// ---------- view ----------
function tx(t) { return (t - S.viewStart) / S.viewDur * tl.clientWidth; }
function xt(x) { return S.viewStart + x / tl.clientWidth * S.viewDur; }
function setView(start, dur) {
  S.viewDur = clamp(dur, Math.min(2, S.duration || 1), S.duration || 1);
  S.viewStart = clamp(start, 0, Math.max(0, S.duration - S.viewDur));
  dirtyCanvas = dirtySegs = true;
}
function zoom(f, atX) {
  if (!S.duration) return;
  if (atX === undefined) atX = clamp(tx(video.currentTime), 0, tl.clientWidth);
  const t = xt(atX), nd = clamp(S.viewDur * f, Math.min(2, S.duration), S.duration);
  setView(t - atX / tl.clientWidth * nd, nd);
}
