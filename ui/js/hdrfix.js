// Clip Creator: "Fix washed-out HDR": the option in the export panel and its live preview.
// (The files in this folder are loaded in order and share one scope; see index.html.)

'use strict';

// ---------- fix washed-out HDR ----------
// For recordings of an HDR game that were stored as if they were SDR. The export is done by
// the app (hdrfix.rs); here the same sums run on the graphics card, on top of the video.
// It stays on from one recording to the next until it's switched off, so a batch from the
// same session doesn't need it ticked every time.
const FX = { on: false, mode: 'sdr', bright: 100, tagged: false, compare: false, replaceWas: null, gl: null };

// What this export will do: '' (nothing), 'sdr', 'hdr' or 'both'. Only clips can be fixed.
function fixMode() { return UI.screen === 'editor' && FX.on && !FX.tagged ? FX.mode : ''; }

const FX_NOTES = {
  sdr: 'Looks right everywhere. This re-encodes the clip, so exporting takes longer. The original is always kept.',
  hdr: 'Nothing is re-encoded: the clip is only marked as HDR. Needs an HDR screen, and some players may show it wrongly.',
  both: 'Saves the SDR clip and a lossless "(HDR)" copy. In Immich they are stacked as one video, with SDR on top.',
};
function applyFix() {
  const m = fixMode(), rep = $('#replace');
  $('#fixField').classList.toggle('hidden', UI.screen !== 'editor');
  $('#fixHdr').checked = FX.on && !FX.tagged;
  $('#fixHdr').disabled = FX.tagged;
  $('#fixOpts').classList.toggle('hidden', !m);
  document.querySelectorAll('#fixModes button').forEach(b => b.classList.toggle('on', b.dataset.fix === FX.mode));
  $('#fixBrightRow').classList.toggle('hidden', m === 'hdr');
  $('#fixBright').value = FX.bright;
  $('#fixBrightVal').textContent = FX.bright + '%';
  $('#fixNote').textContent = FX.tagged ? 'This recording is already marked as HDR, so it doesn\'t need this.'
    : m ? FX_NOTES[m] : 'For HDR games that recorded grey and flat.';
  // Fixing starts with "Replace the original" off. With SDR alone it can't be switched on,
  // because the SDR clip holds less than the original.
  if (m) {
    if (FX.replaceWas === null) { FX.replaceWas = rep.checked; rep.checked = false; }
    if (m === 'sdr') rep.checked = false;
    rep.disabled = m === 'sdr';
  } else if (FX.replaceWas !== null) {
    rep.checked = FX.replaceWas; rep.disabled = false; FX.replaceWas = null;
  }
  fxShow();
}
$('#fixHdr').addEventListener('change', e => { FX.on = e.target.checked; updateExportUI(); });
$('#fixModes').addEventListener('click', e => {
  const b = e.target.closest('[data-fix]'); if (!b) return;
  FX.mode = b.dataset.fix; updateExportUI();
});
$('#fixBright').addEventListener('input', e => { FX.bright = +e.target.value; $('#fixBrightVal').textContent = FX.bright + '%'; fxDraw(); });
$('#fixReset').onclick = () => { FX.bright = 100; applyFix(); };
// hold to see the recording as it is
$('#fixCompare').addEventListener('pointerdown', () => { FX.compare = true; fxShow(); });
['pointerup', 'pointercancel', 'blur'].forEach(n => window.addEventListener(n, () => { if (FX.compare) { FX.compare = false; fxShow(); } }));

// ---------- the corrected picture ----------
const fxCanvas = $('#fxCanvas');
const FX_VERT = 'attribute vec2 p;varying vec2 uv;void main(){uv=vec2(p.x,1.0-p.y);gl_Position=vec4(p*2.0-1.0,0.0,1.0);}';
// Keep in step with to_sdr in hdrfix.rs.
const FX_FRAG = `precision highp float;
varying vec2 uv; uniform sampler2D tex; uniform float white;
vec3 nits(vec3 v){
  vec3 p=pow(clamp(v,0.0,1.0),vec3(1.0/78.84375));
  return 10000.0*pow(max(p-0.8359375,0.0)/(18.8515625-18.6875*p),vec3(1.0/0.1593017578125));
}
void main(){
  vec3 n=nits(texture2D(tex,uv).rgb)/white;
  vec3 x=vec3(dot(n,vec3(1.660491,-0.587641,-0.072850)),dot(n,vec3(-0.124550,1.132900,-0.008349)),dot(n,vec3(-0.018151,-0.100579,1.118730)));
  float y=max(dot(x,vec3(0.2126,0.7152,0.0722)),0.0), low=min(x.r,min(x.g,x.b));
  if(low<0.0) x=y+(x-y)*(y/max(y-low,1e-6));
  x=max(x,0.0);
  float m=max(x.r,max(x.g,x.b));
  if(m>0.6){ float a=0.4,b=1000.0/white-0.6,t=m-0.6; x*=(0.6+t/(1.0+(b-a)/(a*b)*t))/m; }
  x=clamp(x,0.0,1.0);
  gl_FragColor=vec4(mix(1.055*pow(max(x,1e-6),vec3(1.0/2.4))-0.055,12.92*x,step(x,vec3(0.0031308))),1.0);
}`;
function fxInit() {
  if (FX.gl !== null) return !!FX.gl;
  FX.gl = false;
  const gl = fxCanvas.getContext('webgl', { alpha: false, antialias: false });
  if (!gl) return false;
  const prog = gl.createProgram();
  for (const [type, src] of [[gl.VERTEX_SHADER, FX_VERT], [gl.FRAGMENT_SHADER, FX_FRAG]]) {
    const sh = gl.createShader(type); gl.shaderSource(sh, src); gl.compileShader(sh); gl.attachShader(prog, sh);
  }
  gl.bindAttribLocation(prog, 0, 'p');
  gl.linkProgram(prog);
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) return false;
  gl.useProgram(prog);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
  for (const k of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, k, gl.CLAMP_TO_EDGE);
  for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, gl.LINEAR);
  FX.white = gl.getUniformLocation(prog, 'white');
  FX.gl = gl;
  return true;
}
// the graphics driver can restart (sleep, driver update): start again with a new setup
fxCanvas.addEventListener('webglcontextlost', e => { e.preventDefault(); FX.gl = false; fxCanvas.classList.add('hidden'); });
fxCanvas.addEventListener('webglcontextrestored', () => { FX.gl = null; fxShow(); });

function fxWanted() { return !!fixMode() && !FX.compare; }
function fxShow() {
  if (!fxWanted()) { fxCanvas.classList.add('hidden'); return; }
  fxDraw(); fxLoop();
}
function fxDraw() {
  if (!fxWanted() || video.readyState < 2 || !video.videoWidth || !fxInit()) return;
  const gl = FX.gl, w = Math.min(video.videoWidth, 2560), h = Math.round(w * video.videoHeight / video.videoWidth);
  if (fxCanvas.width !== w || fxCanvas.height !== h) { fxCanvas.width = w; fxCanvas.height = h; }
  gl.viewport(0, 0, w, h);
  try { gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB, gl.RGB, gl.UNSIGNED_BYTE, video); }
  catch (e) { fxCanvas.classList.add('hidden'); return; }
  gl.uniform1f(FX.white, 160 * 100 / FX.bright);
  gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  fxCanvas.classList.remove('hidden');
}
// redraw for every frame the video shows, playing or seeking
let fxLooping = false;
function fxLoop() {
  if (fxLooping || !video.requestVideoFrameCallback) return;
  fxLooping = true;
  video.requestVideoFrameCallback(() => { fxLooping = false; if (fxWanted()) { fxDraw(); fxLoop(); } });
}
['loadeddata', 'seeked'].forEach(n => video.addEventListener(n, () => { if (fxWanted()) fxShow(); }));
video.addEventListener('emptied', () => fxCanvas.classList.add('hidden'));
