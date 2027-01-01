// Clip Creator: Start-up.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- Esc goes back one step ----------
// Menus, tooltips, full screen, dialogs, the search box and the game list handle Esc
// themselves first, then clearing a selection (library or editor). This runs last and
// only if nothing else used the key: it leaves a text box, then goes back to the library.
document.addEventListener('keydown', e => {
  if (e.key !== 'Escape' || e.repeat || e.defaultPrevented || capturingAction) return;
  if (document.querySelector('.modal:not(.hidden)') || !$('#cmenu').classList.contains('hidden')) return;
  if (e.target.matches('input:not([type=checkbox]):not([type=radio]):not([type=range]), textarea, select')) {
    e.preventDefault(); e.target.blur(); return;
  }
  if (UI.screen === 'queue' || UI.screen === 'transcripts') {
    if (e.ctrlKey || e.altKey || e.shiftKey || e.metaKey) return;
    e.preventDefault(); $('#tabLib').click();
  } else if (UI.screen === 'editor') {
    // In the editor, Esc is the configurable "Deselect section" key. This covers the times
    // the editor keys don't run: a recording still loading, or focus on a checkbox or slider.
    const combo = comboFromEvent(e);
    if (combo && BIND.get(combo) === 'deselect') { e.preventDefault(); runAction('deselect'); }
  }
});

// ---------- start-up animation ----------
// The logo shows for at least SPLASH_MIN ms (so it never just flickers), and for at most
// SPLASH_MAX ms while the library loads; then it fades out as the app fades in.
const SPLASH_MIN = 750, SPLASH_MAX = 1800;
function hideSplash(ready) {
  const sp = $('#splash');
  if (!sp) return;
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const wait = ms => new Promise(r => setTimeout(r, ms));
  Promise.race([Promise.resolve(ready).catch(() => {}), wait(SPLASH_MAX)])
    .then(() => wait(reduce ? 0 : SPLASH_MIN - performance.now()))
    .then(() => {
      document.body.classList.remove('booting');
      sp.classList.add('out');
      setTimeout(() => sp.remove(), reduce ? 0 : 400);
    });
}

// ---------- start ----------
async function init() {
  cfg = await api('/api/state');
  MEDIA = cfg.mediaBase || '';
  $('#appVer').textContent = cfg.version ? 'v' + cfg.version : '';
  cfg.gameNames = toArr(cfg.gameNames);
  fillGames();
  $('#game').value = cfg.lastGame || '';
  $('#replace').checked = !!cfg.replace;
  $('#remux').checked = !!cfg.remux;
  $('#upload').checked = !!cfg.upload && cfg.immichConfigured;
  $('#keepLocal').checked = cfg.keepLocal !== false || !cfg.immichConfigured;
  applyImmichState();
  $('#toolsBanner').classList.toggle('hidden', !!cfg.toolsOk);
  loadKeys(cfg.shortcuts);
  trApplyOn();
  AU.vol = Math.max(0, Math.min(1, cfg.volume ?? 1)); AU.muted = !!cfg.muted; applyAudio(); showVolume();
  AN.on = !!cfg.autoNext; showAutoNext(); $('#sugLevel').value = cfg.suggest || 'normal';
  updateUndoButtons();
  L.view = cfg.view === 'list' ? 'list' : 'grid';
  L.tw = cfg.thumbSize || 360; $('#tsize').value = L.tw;
  L.sort = cfg.libSort || 'new'; L.show = cfg.libFilter || 'all'; showSortFilter();
  if (typeof clipperInit === 'function') clipperInit();
  showScreen('library');
  renderList();
  requestAnimationFrame(frame);
  const files = loadFiles();
  hideSplash(files);
  await files;
  pollQueueSoon(0);
  pollTranscriptsSoon(0);
  pollVoicesSoon(0);
  if (cfg.openPath) openFile(cfg.openPath);
  setInterval(() => api('/api/heartbeat', {}, 10000).catch(() => {}), 20000);
}
window.addEventListener('pagehide', () => { flushMarks(); beacon('/api/quit'); });
init().catch(e => { document.body.innerHTML = '<div class="empty">Couldn\'t start: ' + esc(e.message) + '</div>'; });
