// Clip Creator: Suggested moments: peaks in the sound of the microphone and voice chat tracks, to keep or dismiss.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// S.suggested: everything found, [{ start, end, who }], where start and end are of the loud part.
// S.handled: the starts already kept or dismissed. S.kept: [marker, end of the loud part] for the
// kept ones. Both are saved with the sections and markers. S.sugSel: the one being looked at.
const WHO = { mic: 'Mic', discord: 'Voice chat', all: '' };

async function loadSuggestions(id) {
  let r; try { r = await api('/api/suggestions'); } catch (e) { return; }
  if (!S.file || S.file.id !== id || r.id !== id || !r.ready) return;
  S.suggested = toArr(r.moments).filter(s => s.start < S.duration);
  $('#sugNote').classList.toggle('hidden', r.known || AU.tracks.length < 2);
  renderSuggestions();
}

// Where a suggestion goes: some seconds before it gets loud, because that's usually the laugh and
// the funny part comes first.
function suggestedAt(s) { return Math.max(0, +(s.start - clamp(+cfg.suggestBefore || 8, 5, 10)).toFixed(3)); }

// The ones still to answer. A spot that already has a marker needs no suggestion.
function openSuggestions() {
  return S.suggested.filter(s => !S.handled.some(t => Math.abs(t - s.start) < 1) &&
    !S.markers.some(m => m > Math.min(s.start - 3, suggestedAt(s) - 1) && m < s.end + 1));
}

function renderSuggestions() {
  const list = openSuggestions();
  if (!list.includes(S.sugSel)) S.sugSel = null;
  $('#dismissAll').classList.toggle('hidden', !list.length);
  $('#suglist').innerHTML = list.map(s =>
    `<div class="mrow sug${s === S.sugSel ? ' on' : ''}" data-i="${S.suggested.indexOf(s)}"><span class="mflag">&#9872;</span>` +
    `<span><span class="tm">${fmt(suggestedAt(s))}</span><span class="who">${s.who.map(w => WHO[w]).join(' + ')}</span></span>` +
    `<button class="icon ghost" data-act="keep" title="Keep it as a marker">Keep</button>` +
    `<button class="icon ghost" data-act="drop" title="Dismiss">&#x2715;</button></div>`).join('');
  dirtyCanvas = true;
}

function showSuggestion(s) {
  S.sugSel = s; renderSuggestions(); seek(suggestedAt(s));
  const row = $('#suglist .on'); if (row) row.scrollIntoView({ block: 'nearest' });
}

function nextSuggestion() {
  const list = openSuggestions();
  if (!list.length) { flash('No suggested moments left in this recording.'); return; }
  const from = S.sugSel ? S.sugSel.start : video.currentTime;
  showSuggestion(list.find(s => s.start > from) || list[0]);
}

function answerSuggestion(s, keep) {
  mutate(() => {
    S.handled = [...S.handled, s.start];
    if (keep) {
      const at = suggestedAt(s);
      S.kept = [...S.kept.filter(k => k[0] !== at), [at, s.end]];
      if (!S.markers.includes(at)) S.markers = [...S.markers, at].sort((a, b) => a - b);
    }
    renderMarkers();
  });
}

function answerSelected(keep) {
  if (S.sugSel) answerSuggestion(S.sugSel, keep);
  else if (openSuggestions().length) flash(`Go to a suggested moment first (${keysFor('nextSuggestion')}).`);
}

$('#suglist').addEventListener('click', e => {
  const r = e.target.closest('.mrow'); if (!r) return;
  const s = S.suggested[+r.dataset.i], b = e.target.closest('button[data-act]');
  if (b) answerSuggestion(s, b.dataset.act === 'keep'); else showSuggestion(s);
});
$('#sugLevel').addEventListener('change', async e => {
  const el = e.target, id = S.file && S.file.id; el.blur();
  cfg.suggest = el.value;
  try { await api('/api/save', { suggest: el.value }); } catch (err) { flash(err.message); return; }
  if (id) loadSuggestions(id);
});
$('#dismissAll').onclick = () => {
  const list = openSuggestions();
  if (!list.length) return;
  undoToast(`Dismissed ${list.length} suggestion${list.length === 1 ? '' : 's'}`);
  mutate(() => { S.handled = [...S.handled, ...list.map(s => s.start)]; renderMarkers(); });
};
