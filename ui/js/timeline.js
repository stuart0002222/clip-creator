// Clip Creator: Drawing the timeline and sections, playback, dragging on the timeline.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- drawing ----------
// Timeline layout (px from top): ruler 0-22, thumbnails 24-70, waveform 72-118, keyframe ticks 124-134.
const TL = { thumbTop: 24, thumbH: 46, waveTop: 72, waveH: 46, kfTop: 124, kfH: 10 };
const bgLayer = { canvas: document.createElement('canvas'), key: '' };
let bgVersion = 0;
function bgDirty() { bgVersion++; dirtyCanvas = true; }

function renderBackground(w, h, dpr) {
  const c = bgLayer.canvas, g = c.getContext('2d');
  c.width = Math.round(w * dpr); c.height = Math.round(h * dpr);
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, w, h);
  g.fillStyle = '#0D0D11';
  g.fillRect(0, TL.thumbTop, w, TL.thumbH); g.fillRect(0, TL.waveTop, w, TL.waveH);
  if (!S.duration) return;
  const pps = w / S.viewDur;
  // ruler
  const steps = [0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600];
  const step = steps.find(st => st * pps >= 85) || 3600;
  g.font = '11px "Cascadia Mono", Consolas, monospace'; g.fillStyle = '#A9A8B6'; g.strokeStyle = '#30303B'; g.lineWidth = 1;
  const i0 = Math.floor(S.viewStart / step), i1 = Math.ceil((S.viewStart + S.viewDur) / step);
  g.beginPath();
  for (let i = i0; i <= i1; i++) {
    const t = i * step, x = Math.round(tx(t)) + 0.5;
    g.moveTo(x, 15); g.lineTo(x, 23);
    g.fillText(fmt(t, step < 1 ? 1 : 0), x + 4, 12);
  }
  g.stroke();
  // thumbnails, anchored to time so they scroll smoothly
  const st = S.strip;
  if (st && st.n) {
    const tileW = Math.round(TL.thumbH * 16 / 9), tileDur = tileW / pps;
    for (let k = Math.max(0, Math.floor(S.viewStart / tileDur)); ; k++) {
      const t0 = k * tileDur; if (t0 >= S.duration) break;
      const x = tx(t0); if (x > w) break;
      const i = Math.min(st.n - 1, Math.floor((t0 + tileDur / 2) / S.duration * st.n));
      const img = st.imgs[Math.floor(i / st.per)];
      if (img && img.complete && img.naturalWidth) g.drawImage(img, (i % st.per) * 160, 0, 160, 90, x, TL.thumbTop, tileW, TL.thumbH);
    }
  }
  // waveform: one bar per pixel, loudest value in that pixel's time range
  const wv = S.wave;
  if (wv && wv.length) {
    const rate = 20, mid = TL.waveTop + TL.waveH / 2;
    for (let x = 0; x < w; x++) {
      const t0 = xt(x), t1 = xt(x + 1);
      if (t0 > S.duration) break;
      let a = Math.floor(t0 * rate); const b = Math.max(a + 1, Math.ceil(t1 * rate));
      if (a >= wv.length) break;
      if (a < 0) a = 0;
      let v = 0; for (let j = a; j < b && j < wv.length; j++) if (wv[j] > v) v = wv[j];
      const hh = Math.max(1, v / 255 * (TL.waveH - 4));
      g.fillStyle = v >= S.waveLoud ? '#E4DCFF' : (v >= S.waveMid ? '#9A8BE0' : '#55506E');
      g.fillRect(x, mid - hh / 2, 1, hh);
    }
  }
  if (S.waveNote) { g.fillStyle = '#A9A8B6'; g.fillText(S.waveNote, 10, TL.waveTop + TL.waveH / 2 + 4); }
  // keyframe ticks
  const a = S.kf;
  if (a.length > 1 && (S.duration / a.length) * pps >= 5) {
    g.strokeStyle = '#4A4858'; g.beginPath();
    let k = Math.max(0, a.findIndex(x => x >= S.viewStart));
    for (; k < a.length && a[k] <= S.viewStart + S.viewDur; k++) {
      const x = Math.round(tx(a[k])) + 0.5; g.moveTo(x, TL.kfTop); g.lineTo(x, TL.kfTop + TL.kfH);
    }
    g.stroke();
  }
}

function drawCanvas() {
  const w = tl.clientWidth, h = tl.clientHeight, dpr = window.devicePixelRatio || 1;
  if (!w || !h) return;   // editor hidden
  if (cv.width !== Math.round(w * dpr) || cv.height !== Math.round(h * dpr)) { cv.width = Math.round(w * dpr); cv.height = Math.round(h * dpr); }
  const key = [w, h, dpr, S.viewStart, S.viewDur, S.duration, bgVersion, S.kf.length].join('|');
  if (bgLayer.key !== key) { renderBackground(w, h, dpr); bgLayer.key = key; }
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(0, 0, cv.width, cv.height);
  ctx.drawImage(bgLayer.canvas, 0, 0);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  if (!S.duration) return;
  // suggested moments: faint and dashed until they're kept
  for (const s of openSuggestions()) {
    const x = Math.round(tx(suggestedAt(s))) + 0.5;
    if (x < -8 || x > w + 8) continue;
    ctx.globalAlpha = s === S.sugSel ? 1 : 0.5;
    ctx.strokeStyle = '#FFC56B'; ctx.lineWidth = 1; ctx.setLineDash([3, 4]);
    ctx.beginPath(); ctx.moveTo(x, 14); ctx.lineTo(x, h); ctx.stroke();
    ctx.setLineDash([]);
    ctx.beginPath(); ctx.moveTo(x, 13); ctx.lineTo(x + 8, 17); ctx.lineTo(x, 21); ctx.closePath(); ctx.stroke();
    ctx.globalAlpha = 1;
  }
  // markers
  for (const m of S.markers) {
    const x = Math.round(tx(m)) + 0.5;
    if (x < -6 || x > w + 6) continue;
    ctx.strokeStyle = '#FFC56B'; ctx.lineWidth = 1.5;
    ctx.beginPath(); ctx.moveTo(x, 14); ctx.lineTo(x, h); ctx.stroke();
    ctx.fillStyle = '#FFC56B'; ctx.beginPath(); ctx.moveTo(x, 13); ctx.lineTo(x + 8, 17); ctx.lineTo(x, 21); ctx.fill();
  }
  // playhead
  const px = Math.round(tx(video.currentTime || 0)) + 0.5;
  if (px >= -2 && px <= w + 2) {
    ctx.strokeStyle = '#ffffff'; ctx.lineWidth = 2;
    ctx.beginPath(); ctx.moveTo(px, 16); ctx.lineTo(px, h); ctx.stroke();
    ctx.fillStyle = '#ffffff'; ctx.beginPath(); ctx.moveTo(px - 6, 14); ctx.lineTo(px + 6, 14); ctx.lineTo(px, 21); ctx.fill();
  }
}

// ---------- which sections are selected ----------
// One section (S.sel), or several (S.msel) after Ctrl / Shift clicks or Ctrl+A.
function isSel(i) { return S.msel.size ? S.msel.has(i) : i === S.sel; }
function selIdx() { return S.msel.size ? [...S.msel].sort((a, b) => a - b) : (S.sel >= 0 ? [S.sel] : []); }
function clearSecSel() { S.sel = -1; S.msel.clear(); }
// Ctrl+click: add or remove one. Shift+click: everything from the last one clicked.
function clickSel(i, e) {
  if (e.ctrlKey || e.metaKey) {
    if (!S.msel.size && S.sel >= 0) S.msel.add(S.sel);
    if (S.msel.has(i)) { S.msel.delete(i); if (S.sel === i) S.sel = S.msel.size ? [...S.msel][0] : -1; }
    else { S.msel.add(i); S.sel = i; }
    if (S.msel.size === 1) { S.sel = [...S.msel][0]; S.msel.clear(); }
  } else if (e.shiftKey && S.sel >= 0) {
    const [a, b] = S.sel < i ? [S.sel, i] : [i, S.sel];
    S.msel.clear(); for (let k = a; k <= b; k++) S.msel.add(k);
  } else return false;
  renderList();
  return true;
}
function selectAllSections() {
  if (!S.segs.length) return;
  S.msel = new Set(S.segs.map((_, i) => i)); S.sel = 0;
  if (S.msel.size === 1) S.msel.clear();
  renderList();
}

function drawSegs() {
  const w = tl.clientWidth;
  segLayer.innerHTML = S.segs.map((s, i) => {
    const l = tx(s.start), r = tx(s.end);
    if (r < -20 || l > w + 20) return '';
    return `<div class="seg${isSel(i) ? ' sel' : ''}${i === S.flashSeg ? ' born' : ''}" data-i="${i}" data-role="body" style="left:${l}px;width:${Math.max(6, r - l)}px">` +
      `<div class="h l" data-i="${i}" data-role="left"></div><div class="h r" data-i="${i}" data-role="right"></div>` +
      `<span class="lbl">${i + 1} &middot; ${fmt(s.end - s.start)}</span></div>`;
  }).join('');
}

function drawOverview() {
  const W = ov.clientWidth;
  if (!S.duration) { thumb.style.display = 'none'; ov.querySelectorAll('.mseg,.mph,.mmk').forEach(e => e.remove()); return; }
  thumb.style.display = '';
  thumb.style.left = (S.viewStart / S.duration * W) + 'px';
  thumb.style.width = Math.max(8, S.viewDur / S.duration * W) + 'px';
  ov.querySelectorAll('.mseg,.mph,.mmk').forEach(e => e.remove());
  for (const s of S.segs) {
    const d = document.createElement('div'); d.className = 'mseg';
    d.style.left = (s.start / S.duration * W) + 'px'; d.style.width = Math.max(2, (s.end - s.start) / S.duration * W) + 'px';
    ov.appendChild(d);
  }
  for (const m of S.markers) {
    const d = document.createElement('div'); d.className = 'mmk';
    d.style.left = (m / S.duration * W - 1) + 'px'; ov.appendChild(d);
  }
  for (const s of openSuggestions()) {
    const d = document.createElement('div'); d.className = 'mmk sug';
    d.style.left = (suggestedAt(s) / S.duration * W - 1) + 'px'; ov.appendChild(d);
  }
  const p = document.createElement('div'); p.className = 'mph';
  p.style.left = ((video.currentTime || 0) / S.duration * W - 1) + 'px'; ov.appendChild(p);
}

let lastPh = -1;
function frame() {
  const t = video.currentTime || 0;
  if ((!video.paused || revTimer) && !drag && S.duration) {
    if (t > S.viewStart + S.viewDur * 0.97 || t < S.viewStart) { setView(t - S.viewDur * 0.1, S.viewDur); }
  }
  if (t !== lastPh) { lastPh = t; dirtyCanvas = true; $('#time').textContent = fmt(t) + ' / ' + fmt(S.duration); }
  if (dirtyCanvas) { dirtyCanvas = false; drawCanvas(); drawOverview(); }
  if (dirtySegs) { dirtySegs = false; drawSegs(); drawOverview(); }
  sectionPlayback();
  requestAnimationFrame(frame);
}

// ---------- sections ----------
function renderList() {
  const el = $('#seglist');
  if (!S.segs.length) {
    el.innerHTML = S.duration
      ? '<div class="empty">No sections yet.<br>Press <kbd>A</kbd> or <b>+ Add section</b>, then drag it on the timeline.</div>'
      : '<div class="empty">Open a recording to mark sections.</div>';
  } else {
    for (const i of [...S.msel]) if (i >= S.segs.length) S.msel.delete(i);
    el.innerHTML = S.segs.map((s, i) =>
      `<div class="srow${isSel(i) ? ' on' : ''}${i === S.flashSeg ? ' born' : ''}" data-i="${i}"><span class="num">${i + 1}</span>` +
      `<span class="tm">${fmt(s.start)} &ndash; ${fmt(s.end)}</span><span class="len">${fmt(s.end - s.start)}</span>` +
      `<button class="icon ghost" data-act="del" data-i="${i}" title="Delete section">&#x2715;</button></div>`).join('');
  }
  $('#total').textContent = fmt(S.segs.reduce((a, s) => a + s.end - s.start, 0));
  const many = S.msel.size > 1;
  $('#totalLab').textContent = many ? `${S.msel.size} selected` : 'Clip length';
  if (many) $('#total').textContent = fmt(selIdx().reduce((a, i) => a + S.segs[i].end - S.segs[i].start, 0)) + ' of ' + $('#total').textContent;
  S.flashSeg = -1;
  updateExportUI();
  dirtySegs = true;
  saveMarksSoon();
}

function select(i, seekTo) {
  S.sel = i; S.msel.clear(); renderList();
  if (seekTo && i >= 0) seek(S.segs[i].start);
}

function addSection() {
  if (!S.duration) return;
  const t = video.currentTime;
  const inside = S.segs.findIndex(s => t >= s.start && t < s.end);
  if (inside >= 0) { select(inside); return; }
  let idx = S.segs.findIndex(s => s.start > t); if (idx < 0) idx = S.segs.length;
  const lo = idx > 0 ? S.segs[idx - 1].end : 0, hi = idx < S.segs.length ? S.segs[idx].start : S.duration;
  let st = kfFloor(t); if (st < lo - 1e-6) st = kfCeil(lo);
  if (st === null || st >= hi - 1e-6) { flash('No room for a section here - there is no keyframe before the next section.'); return; }
  let en = endCeil(Math.max(t, st) + 10, hi);
  if (en <= st + 1e-6) en = endCeil(st + 1e-3, hi);
  if (en <= st + 1e-6) { flash('No room for a section here.'); return; }
  S.segs.splice(idx, 0, { start: st, end: en });
  S.flashSeg = idx;
  select(idx);
}

// Set start / Set end work on the section under the playhead. Between sections, Set start
// moves the next section's start back to here and Set end moves the previous section's end
// up to here. After the last section, Set start begins a new one.
function setStart() {
  if (!S.duration) return;
  const t = video.currentTime;
  let i = S.segs.findIndex(s => t >= s.start - 1e-6 && t < s.end - 1e-6);
  if (i < 0) i = S.segs.findIndex(s => s.start > t);
  if (i < 0) { addSection(); return; }
  const seg = S.segs[i], [lo, hi] = bounds(i);
  let st = kfFloor(t); if (st === null || st < lo - 1e-6) st = kfCeil(lo);
  if (st === null || st >= hi - 1e-6) { flash("Can't start the section here: it would run into the next one."); return; }
  seg.start = st;
  if (seg.end <= st + 1e-6) seg.end = endCeil(Math.max(t, st) + 10, hi);
  S.sel = i; S.msel.clear(); renderList();
}

function setEnd() {
  if (!S.duration) return;
  const t = video.currentTime;
  let i = S.segs.findIndex(s => t > s.start + 1e-6 && t <= s.end + 1e-6);
  if (i < 0) { for (let k = S.segs.length - 1; k >= 0; k--) if (S.segs[k].start < t) { i = k; break; } }
  if (i < 0) { flash('Set a start first (or press A to add a section).'); return; }
  const seg = S.segs[i], [, hi] = bounds(i);
  let e = endCeil(t, hi);
  if (e <= seg.start + 1e-6) e = endCeil(seg.start + 1e-3, hi);
  if (e > seg.start + 1e-6) seg.end = e;
  S.sel = i; S.msel.clear(); renderList();
}

function deleteSel(i = S.sel) {
  if (S.msel.size > 1 && i === S.sel) {   // several selected: delete them all
    const n = S.msel.size;
    for (const k of selIdx().reverse()) S.segs.splice(k, 1);
    clearSecSel(); renderList();
    undoToast(`Deleted ${n} sections`);
    return;
  }
  S.msel.clear();
  if (i < 0 || i >= S.segs.length) return;
  S.segs.splice(i, 1); S.sel = Math.min(i, S.segs.length - 1);
  if (!S.segs.length) S.sel = -1;
  renderList();
}

// ---------- playback ----------
let lastSeek = 0;
function seek(t) { if (!S.duration) return; video.currentTime = clamp(t, 0, S.duration); dirtyCanvas = true; }
function seekThrottled(t) { const n = performance.now(); if (n - lastSeek > 70) { lastSeek = n; seek(t); } }
function togglePlay() {
  if (!S.duration) return;
  S.playSections = false;
  const wasReverse = !!revTimer; stopReverse();
  if (video.paused && !wasReverse) { setRate(1); video.play(); } else { video.pause(); setRate(1); }
}
function playSections() {
  if (!S.segs.length) return;
  S.playSections = true; S.sectionStarting = true;
  video.currentTime = S.segs[0].start; video.play();
  setTimeout(() => { S.sectionStarting = false; }, 300);
}
function sectionPlayback() {
  if (!S.playSections || video.paused || S.sectionStarting) return;
  const t = video.currentTime;
  const cur = S.segs.findIndex(s => t >= s.start - 0.05 && t < s.end);
  if (cur === -1) {
    const nx = S.segs.find(s => s.start > t - 0.05);
    if (nx) { S.sectionStarting = true; video.currentTime = nx.start; setTimeout(() => { S.sectionStarting = false; }, 250); }
    else { S.playSections = false; video.pause(); }
  }
}
video.addEventListener('play', () => { $('#play').innerHTML = ico('pause', 20); });
video.addEventListener('pause', () => { $('#play').innerHTML = ico('play', 20); if (!S.sectionStarting) S.playSections = false; });

// ---------- timeline interaction ----------
let drag = null;
tl.addEventListener('pointerdown', e => {
  if (!S.duration || e.button !== 0) return;
  const role = e.target.dataset.role, i = +e.target.dataset.i, t = xt(relX(e));
  tl.setPointerCapture(e.pointerId);
  S.playSections = false;
  if (role) {
    if (clickSel(i, e)) { tl.releasePointerCapture(e.pointerId); return; }
    const s = S.segs[i];
    if (role === 'body' && S.msel.size > 1 && S.msel.has(i)) {
      // drag every selected section together
      const idx = selIdx();
      drag = { role: 'group', i, idx, t0: t, s0: idx.map(k => S.segs[k].start), e0: idx.map(k => S.segs[k].end), moved: false, before: snapshot() };
    } else {
      drag = { role, i, t0: t, s0: s.start, e0: s.end, moved: false, before: snapshot() };
      S.sel = i; S.msel.clear(); renderList();
    }
    tl.style.cursor = role === 'body' ? 'grabbing' : 'ew-resize';
  } else {
    drag = { role: 'scrub' };
    if (S.sel !== -1 || S.msel.size) { clearSecSel(); renderList(); }
    seek(t);
  }
});
tl.addEventListener('pointermove', e => {
  if (!drag) return;
  const t = xt(relX(e));
  if (drag.role === 'scrub') { seekThrottled(clamp(t, 0, S.duration)); return; }
  drag.moved = true;
  if (drag.role === 'group') { moveGroup(t - drag.t0); return; }
  const seg = S.segs[drag.i], [lo, hi] = bounds(drag.i);
  if (drag.role === 'body') {
    const len = drag.e0 - drag.s0;
    const st = kfNearestIn(drag.s0 + (t - drag.t0), lo, hi - len);
    if (st !== null) {
      const en = endNearestIn(st + len, st, hi);
      if (en !== null) { seg.start = st; seg.end = en; seekThrottled(st); }
    }
  } else if (drag.role === 'left') {
    const st = kfNearestIn(t, lo, seg.end - 1e-3);
    if (st !== null) { seg.start = st; seekThrottled(st); }
  } else if (drag.role === 'right') {
    const en = endNearestIn(t, seg.start, hi);
    if (en !== null) { seg.end = en; seekThrottled(Math.max(seg.start, en - 0.05)); }
  }
  renderList();
});
// Move several sections by the same amount, each snapped to keyframes, without running
// into the sections that aren't selected.
function moveGroup(d) {
  const sel = new Set(drag.idx), n = S.segs.length;
  let dMin = -Infinity, dMax = Infinity;
  const gaps = drag.idx.map((k, j) => {
    let p = k - 1; while (p >= 0 && sel.has(p)) p--;
    let q = k + 1; while (q < n && sel.has(q)) q++;
    const lo = p >= 0 ? S.segs[p].end : 0, hi = q < n ? S.segs[q].start : S.duration;
    dMin = Math.max(dMin, lo - drag.s0[j]); dMax = Math.min(dMax, hi - drag.e0[j]);
    return [lo, hi];
  });
  d = clamp(d, dMin, dMax);
  const next = drag.idx.map((k, j) => {
    const len = drag.e0[j] - drag.s0[j], [lo, hi] = gaps[j];
    const st = kfNearestIn(drag.s0[j] + d, lo, hi - len);
    const en = st === null ? null : endNearestIn(st + len, st, hi);
    return st === null || en === null ? null : { start: st, end: en };
  });
  if (next.some(x => !x)) return;
  const all = S.segs.map((s, k) => sel.has(k) ? next[drag.idx.indexOf(k)] : s);
  for (let k = 1; k < all.length; k++) if (all[k].start < all[k - 1].end - 1e-6) return;   // would overlap
  drag.idx.forEach((k, j) => { S.segs[k].start = next[j].start; S.segs[k].end = next[j].end; });
  seekThrottled(S.segs[drag.i].start);
  renderList();
}
function endDrag() {
  if (drag && drag.role !== 'scrub' && drag.moved) {
    const seg = S.segs[drag.i]; if (seg) seek(drag.role === 'right' ? Math.max(seg.start, seg.end - 0.05) : seg.start);
    if (drag.role === 'group') renderList();
    if (drag.before && drag.before !== snapshot()) { S.undo.push(drag.before); if (S.undo.length > 200) S.undo.shift(); S.redo = []; updateUndoButtons(); }
  }
  drag = null; tl.style.cursor = '';
}
tl.addEventListener('pointerup', endDrag);
tl.addEventListener('pointercancel', endDrag);
tl.addEventListener('wheel', e => {
  if (!S.duration) return;
  e.preventDefault();
  if (e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY)) {
    const d = (e.deltaX || e.deltaY) / tl.clientWidth * S.viewDur;
    setView(S.viewStart + d, S.viewDur);
  } else {
    zoom(e.deltaY > 0 ? 1.2 : 1 / 1.2, relX(e));
  }
}, { passive: false });

// overview bar: drag thumb to pan, click to jump
let ovDrag = null;
ov.addEventListener('pointerdown', e => {
  if (!S.duration) return;
  ov.setPointerCapture(e.pointerId);
  const W = ov.clientWidth, x = e.clientX - ov.getBoundingClientRect().left;
  if (e.target === thumb) ovDrag = { x0: x, v0: S.viewStart };
  else { setView(x / W * S.duration - S.viewDur / 2, S.viewDur); ovDrag = { x0: x, v0: S.viewStart }; }
});
ov.addEventListener('pointermove', e => {
  if (!ovDrag) return;
  const x = e.clientX - ov.getBoundingClientRect().left;
  setView(ovDrag.v0 + (x - ovDrag.x0) / ov.clientWidth * S.duration, S.viewDur);
});
ov.addEventListener('pointerup', () => { ovDrag = null; });
new ResizeObserver(() => { dirtyCanvas = dirtySegs = true; }).observe(tl);
