// The window. It draws whatever the app says the song is, and sends commands back; it holds no song of its own.
const $ = (id) => document.getElementById(id);
const el = (tag, props = {}, ...kids) => {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k === 'style') for (const [a, b] of Object.entries(v)) n.style.setProperty(a, b);
    else if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
    else if (k in n && k !== 'list') n[k] = v; else n.setAttribute(k, v);
  }
  n.append(...kids.filter((x) => x != null));
  return n;
};
const clamp = (x, a, b) => Math.min(b, Math.max(a, x));
const HEAD = 212, ROW = 16;

let S = null, song = null, settings = {}, live = { pos: 0, playing: false, recording: false, counting: false }, stampAt = 0;
let ppb = 24, track = null, clip = null, tab = null, dragging = false, stale = false, octave = 4, fresh = [], picked = new Set(), rppb = 60, snap = 0.25, lastDur = 1;
const inst = (id) => S.instruments.find((i) => i.id === id) || S.instruments[0];
const bar = () => song.timeSig[0] * 4 / song.timeSig[1];
const T = (id) => song.tracks.find((t) => t.id === id), C = (id) => song.clips.find((c) => c.id === id);
const NAMES = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B'], pname = (p) => NAMES[p % 12] + (Math.floor(p / 12) - 1);

// ---- Talking to the app
let toastTimer;
function toast(text) { $('toast').textContent = text; $('toast').classList.add('show'); clearTimeout(toastTimer); toastTimer = setTimeout(() => $('toast').classList.remove('show'), 4200); }
async function post(url, body) {
  const raw = body instanceof ArrayBuffer;
  const r = await fetch(url, { method: 'POST', headers: raw ? {} : { 'content-type': 'application/json' }, body: raw ? body : JSON.stringify(body || {}) }).catch(() => null);
  if (!r) { toast("Luna isn't answering. Close it and open it again."); return null; }
  const v = await r.json().catch(() => ({}));
  if (!r.ok) { toast(v.error || 'That did not work.'); return null; }
  return v;
}
let chain = Promise.resolve();
const cmd = (name, args = {}, group) => (chain = chain.then(() => post('/api/cmd', { name, args, group })));
// While a slider moves only the newest value matters, and the whole drag is one undo.
const waiting = new Map();
function slide(name, args, group) {
  const had = waiting.has(group); waiting.set(group, [name, args]);
  if (!had) chain = chain.then(async () => { const [n, a] = waiting.get(group); waiting.delete(group); await post('/api/cmd', { name: n, args: a, group }); });
}
let ws;
const wire = (m) => { if (ws?.readyState === 1) ws.send(JSON.stringify(m)); };
function connect() {
  ws = new WebSocket(`ws://${location.host}/ws`);
  ws.onmessage = (e) => receive(JSON.parse(e.data));
  ws.onclose = () => setTimeout(connect, 1000);
}
function receive(m) {
  if (m.t === 'song') {
    if (m.instruments) { S = m; settings = m.settings; live.pos = m.pos; showStatus(); told = ''; showKeys(); }
    const before = new Set(song?.clips.map((c) => c.id));
    song = m.song; S.undo = m.undo; S.redo = m.redo; S.armed = m.armed;
    if (m.opened) { track = clip = null; picked.clear(); }
    if (track && track !== 'master' && !T(track)) track = null;
    if (clip && !C(clip)) { clip = null; picked.clear(); }
    if (m.by === 'user' && m.id && C(m.id) && !before.has(m.id)) { clip = m.id; if (track !== C(m.id).track) { track = C(m.id).track; cmd('arm', { track }); } }
    if (!track && song.tracks.length) track = S.armed || song.tracks[0].id;
    if (m.by && !m.instruments) for (const c of song.clips) if (!before.has(c.id) || c.id === m.id && m.by === 'ai') land.add(c.id);
    render();
  } else if (m.t === 'pos') {
    const was = live; live = m; stampAt = performance.now();
    if (m.recording && !was.recording) fresh = [];
    for (const f of m.fresh) fresh.push(f);
    levels(m); if (was.playing !== m.playing || was.recording !== m.recording || was.counting !== m.counting) transport();
    if (m.recording) ghost();
  } else if (m.t === 'key') hit(m.p, m.on);
  else if (m.t === 'armed') { S.armed = m.armed; if (m.armed && track !== m.armed) { track = m.armed; render(); } showLive(); }
  else if (m.t === 'settings') { settings = m.settings; showKeys(); }
  else if (m.t === 'audio') { S.audio = m.audio; showStatus(); }
  else if (m.t === 'inputs') { S.inputs = m.inputs; showLive(); }
  else if (m.t === 'note') toast(m.text);
}
const land = new Set();

// ---- Drawing
function render() {
  if (!song) return;
  if (dragging) { stale = true; return; }
  stale = false;
  const set = (id, v) => { if (document.activeElement !== $(id)) $(id).value = v; };
  set('title', song.title); set('bpm', song.bpm);
  const sig = song.timeSig.join('/'); if (![...$('sig').options].some((o) => o.value === sig)) $('sig').add(new Option(sig)); set('sig', sig);
  $('undo').disabled = !S.undo; $('redo').disabled = !S.redo;
  $('undo').title = S.undo ? `Undo ${S.undo} (Ctrl+Z)` : 'Nothing to undo'; $('loop').classList.toggle('on', song.loop.on);
  $('empty').hidden = song.tracks.length > 0;
  timeline(); clipTools(); drawer(); showLive(); transport(); tellSelection();
}
const beats = () => Math.max(song.clips.reduce((m, c) => Math.max(m, c.start + c.length), 0) + bar() * 8, song.loop.end + bar() * 4, ($('scroll').clientWidth - HEAD) / ppb);
function gridlines(node, unit) {
  const b = bar() * unit, q = unit * 4 / song.timeSig[1];
  node.style.backgroundImage = `linear-gradient(90deg, #b9bdcf 1px, transparent 1px)${q >= 9 ? ', linear-gradient(90deg, #d3d6e2 1px, transparent 1px)' : ''}`;
  node.style.backgroundSize = `${b}px 100%, ${q}px 100%`;
}
function timeline() {
  const width = Math.ceil(beats() * ppb), g = $('grid');
  g.style.width = `${width + HEAD}px`;
  const marks = el('div', { className: 'marks', style: { width: `${width}px` }, onpointerdown: rulerDown });
  const cv = el('canvas'); const dpr = devicePixelRatio || 1, cw = Math.min(width, 16000);
  cv.width = cw * dpr; cv.height = 46 * dpr; cv.style.width = `${cw}px`; cv.style.height = '46px';
  const x = cv.getContext('2d'); x.scale(dpr, dpr); x.font = '12px "Segoe UI"'; x.fillStyle = '#5d617c'; x.strokeStyle = '#b9bdcf';
  const every = [1, 2, 4, 8, 16, 32].find((n) => n * bar() * ppb > 44) || 64;
  for (let i = 0; i * bar() * ppb < cw; i++) { const px = Math.round(i * bar() * ppb) + 0.5; if (i % every === 0) x.fillText(i + 1, px + 4, 34); x.beginPath(); x.moveTo(px, i % every ? 38 : 24); x.lineTo(px, 46); x.stroke(); }
  marks.append(cv, ...song.sections.map((s) => el('button', { className: 'section', textContent: s.name, title: `Loop ${s.name}${s.key ? ` (${s.key})` : ''}`, style: { left: `${s.start * ppb}px`, width: `${s.length * ppb - 2}px` }, onpointerdown: (e) => e.stopPropagation(), onclick: () => cmd('set_loop', { on: true, start: s.start, end: s.start + s.length }) })));
  marks.append(...(song.tempo || []).map((t) => el('span', { className: 'tempo', textContent: `${t.gradual ? '→ ' : ''}${Math.round(t.bpm)}`, title: t.gradual ? `Reaches ${t.bpm} BPM here` : `${t.bpm} BPM from here`, style: { left: `${t.at * ppb}px` } })));
  const L = song.loop;
  marks.append(el('div', { className: `brace${L.on ? ' on' : ''}`, title: 'Drag to move, or drag the ends', style: { left: `${L.start * ppb}px`, width: `${(L.end - L.start) * ppb}px` }, onpointerdown: braceDown }));
  const rows = song.tracks.map((t) => {
    const lane = el('div', { className: 'lane', style: { width: `${width}px` }, ondblclick: (e) => { if (e.target === e.currentTarget) blank(t, e); }, onpointerdown: (e) => { if (e.target === e.currentTarget) { choose(t.id); pickClip(null); if (!e.button && !live.playing) seekTo(Math.floor(beatAt(e, e.currentTarget) / bar() + 0.02) * bar()); } } });
    gridlines(lane, ppb); lane.append(...song.clips.filter((c) => c.track === t.id).map((c) => drawClip(c)), ...(t.curves || []).map(drawLine));
    return el('div', { className: `track${track === t.id ? ' sel' : ''}`, 'data-id': t.id, style: { '--c': t.color } }, header(t), lane);
  });
  const addRow = el('div', { className: 'add' }, el('div', { className: 'head' }, el('button', { textContent: 'Add instrument', onclick: (e) => instruments(e.currentTarget, (id) => cmd('add_track', { instrument: id }).then((d) => d && choose(d.id))) })));
  g.replaceChildren(
    el('div', { className: 'ruler' }, el('div', { className: 'corner' }, el('button', { className: track === 'master' ? 'on' : '', textContent: 'Mix', title: 'EQ and compression for the whole song', onclick: () => { track = 'master'; tab = 'sound'; render(); } }), el('span', {}, el('button', { textContent: '−', title: 'Zoom out', onclick: () => zoom(1 / 1.4) }), ' ', el('button', { textContent: '+', title: 'Zoom in', onclick: () => zoom(1.4) }))), marks),
    ...rows, addRow, el('div', { id: 'head' }));
  playhead(); land.clear(); if (live.recording) ghost();
}
// Settings that change over time show as a line across the track.
const KNOBS = { volume: ['Volume', -36, 6], pan: ['Left / right', 1, -1], reverb: ['Reverb', 0, 1], delay: ['Echo', 0, 1], low_cut: ['Low cut', 20, 2000], high_cut: ['High cut', 200, 20000] };
function drawLine(c) {
  const [name, lo, hi] = KNOBS[c.set], f = c.set.endsWith('cut') ? Math.log2 : (x) => x, a = c.points[0][0], w = Math.max(2, (c.points.at(-1)[0] - a) * ppb), NS = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(NS, 'svg'), at = c.points.map(([b, v]) => `${(b - a) * ppb},${58 - clamp((f(v) - f(lo)) / (f(hi) - f(lo)), 0, 1) * 48}`).join(' ');
  svg.setAttribute('class', 'line'); svg.style.left = `${a * ppb}px`; svg.setAttribute('width', w); svg.setAttribute('height', 68); svg.setAttribute('aria-label', `${name} changes`);
  for (const k of ['halo', 'ink']) { const p = document.createElementNS(NS, 'polyline'); p.setAttribute('points', at); p.setAttribute('class', k); svg.append(p); }
  return svg;
}
function header(t) {
  const group = `vol-${t.id}-${Date.now()}`;
  return el('div', { className: 'head', onpointerdown: () => choose(t.id) },
    el('input', { className: 'name', value: t.name, title: `${inst(t.instrument).label}. Click to rename.`, 'aria-label': 'Track name', spellcheck: false, onchange: (e) => cmd('update_track', { track: t.id, name: e.target.value }), onkeydown: (e) => { if (e.key === 'Enter') e.target.blur(); } }),
    el('div', { className: 'small' },
      t.locked ? el('button', { textContent: '🔒', title: 'Locked: agents leave this track alone. Click to unlock.', onclick: () => cmd('update_track', { track: t.id, locked: false }) }) : null,
      el('button', { className: `m${t.mute ? ' on' : ''}`, textContent: 'M', title: 'Mute', 'aria-pressed': t.mute, onclick: () => cmd('update_track', { track: t.id, mute: !t.mute }) }),
      el('button', { className: `s${t.solo ? ' on' : ''}`, textContent: 'S', title: 'Solo: hear only this', 'aria-pressed': t.solo, onclick: () => cmd('update_track', { track: t.id, solo: !t.solo }) })),
    el('div', { className: 'vol' }, el('input', { type: 'range', min: -40, max: 6, step: 0.5, value: Math.max(-40, t.volume), title: `Volume ${t.volume} dB`, 'aria-label': 'Volume', onpointerdown: hold, oninput: (e) => { e.target.title = `Volume ${e.target.value} dB`; slide('update_track', { track: t.id, volume: +e.target.value <= -40 ? -60 : +e.target.value }, group); } }),
      el('div', { className: 'meter' }, el('i', { 'data-m': t.id }))));
}
// Redrawing would pull a slider out from under the pointer, so wait for it to be let go.
function hold() { dragging = true; addEventListener('pointerup', () => setTimeout(() => { dragging = false; if (stale) render(); }, 30), { once: true }); }
function drawClip(c) {
  const w = Math.max(6, c.length * ppb), t = T(c.track), H = 40;
  const node = el('div', { className: `clip${clip === c.id ? ' pick' : ''}${land.has(c.id) ? ' new' : ''}`, 'data-clip': c.id, style: { left: `${c.start * ppb}px`, width: `${w}px`, '--c': t.color }, onpointerdown: (e) => clipDown(e, c), ondblclick: () => { pickClip(c.id); tab = 'notes'; render(); } },
    el('b', { textContent: c.name + (c.takes?.length ? ` (take ${c.take + 1} of ${c.takes.length})` : '') }));
  const cv = el('canvas'), dpr = Math.min(2, devicePixelRatio || 1), cw = Math.min(w, 8000);
  cv.width = cw * dpr; cv.height = H * dpr; cv.style.width = `${cw}px`; cv.style.height = `${H}px`;
  const x = cv.getContext('2d'); x.scale(dpr, dpr);
  if (c.notes.length) {
    const ps = c.notes.map((n) => n.p), lo = Math.min(...ps), hi = Math.max(...ps), span = Math.max(hi - lo, 11), h = clamp(H / (span + 1), 2, 5);
    x.fillStyle = '#fff';
    for (let off = 0; off < c.length - 1e-6; off += c.loopLen) {
      if (off) { x.globalAlpha = 0.5; x.fillRect(Math.round(off * ppb), 0, 1, H); }
      for (const n of c.notes) { if (off + n.s >= c.length || n.s >= c.loopLen) continue; x.globalAlpha = 0.45 + n.v / 230; x.fillRect((off + n.s) * ppb, (H - h - 2) * (1 - (n.p - lo + (span - hi + lo) / 2) / span), Math.max(1.5, Math.min(n.d, c.length - off - n.s) * ppb - 1), h); }
    }
  }
  node.append(cv, el('u', { title: 'Drag to repeat or shorten' }));
  return node;
}
function ghost() {
  const row = document.querySelector(`.track[data-id="${S.armed}"] .lane`); if (!row) return;
  let g = row.querySelector('.ghost'); if (!g) { g = el('div', { className: 'ghost' }); row.append(g); }
  const L = song.loop, len = L.on ? L.end - L.start : null, last = fresh.at(-1)?.[3] ?? 0, pass = len ? Math.floor(Math.max(0, last) / len) : 0;
  const start = L.on ? L.start : recStart; g.style.left = `${start * ppb}px`; g.style.width = `${(len || Math.max(bar(), live.pos - start)) * ppb}px`;
  g.replaceChildren(...fresh.filter((f) => f[0] && f[3] >= -0.3 && (!len || Math.floor(Math.max(0, f[3]) / len) === pass)).map((f) => el('i', { style: { left: `${(Math.max(0, f[3]) - pass * (len || 0)) * ppb}px`, width: '8px', top: `${54 - (f[1] - 24) / 84 * 50}px` } })));
}
let recStart = 0;

// ---- Playhead, moon and meters
const nowPos = () => live.playing && !live.counting ? live.pos + Math.min(0.1, (performance.now() - stampAt) / 1000) * (live.bpm || song.bpm) / 60 : live.pos;
function phase(k) {
  const r = 24, lit = clamp(k, 0.001, 0.999), rx = r * Math.abs(1 - 2 * lit);
  $('phase').setAttribute('d', `M0 ${-r}A${r} ${r} 0 0 1 0 ${r}A${rx} ${r} 0 0 ${lit < 0.5 ? 0 : 1} 0 ${-r}Z`);
}
function playhead() {
  if (!song) return;
  const p = nowPos(), h = $('head'); if (h) h.style.left = `${HEAD + p * ppb}px`;
  const b = Math.floor(p / bar() + 1e-6); $('where').textContent = live.counting ? 'Ready' : `${b + 1}.${Math.floor((p - b * bar()) * song.timeSig[1] / 4 + 1e-6) + 1}`;
  const L = song.loop, end = Math.max(bar(), song.clips.reduce((m, c) => Math.max(m, c.start + c.length), 0));
  phase(live.playing ? (L.on && p < L.end ? (p - L.start) / (L.end - L.start) : p / end) : 0.32);
  const cur = $('cursor'), c = clip && C(clip);
  if (cur && c) { const x = p - c.start; cur.hidden = x < 0 || x >= c.length; cur.style.left = `${(x % c.loopLen) * rppb}px`; }
}
function follow() {
  requestAnimationFrame(follow);
  if (!song || !live.playing) return;
  playhead();
  const sc = $('scroll'), x = nowPos() * ppb; if (!dragging && (x - sc.scrollLeft > sc.clientWidth - HEAD - 30 || x < sc.scrollLeft)) sc.scrollLeft = Math.max(0, x - 40);
}
function transport() {
  $('icon').setAttribute('d', live.playing ? 'M-6-6H6V6H-6Z' : 'M-6-9L10 0L-6 9Z'); $('play').setAttribute('aria-label', live.playing ? 'Stop' : 'Play');
  $('rec').classList.toggle('on', live.recording); document.body.classList.toggle('recording', live.recording);
  if (!live.recording) document.querySelectorAll('.ghost').forEach((g) => g.remove());
  playhead(); showLive();
}
const width = (x) => clamp((20 * Math.log10(x + 1e-5) + 48) / 48, 0, 1);
function levels(m) {
  for (const [id, l, sq] of m.levels) {
    const i = document.querySelector(`[data-m="${id}"]`); if (i) { const v = Math.max(width(l), (i.v || 0) * 0.86); i.v = v; i.style.transform = `scaleX(${v})`; }
    if (id === track) { const g = $('gr'); if (g) g.style.transform = `scaleX(${clamp(sq / 18, 0, 1)})`; }
  }
  if (track === 'master') { const g = $('gr'); if (g) g.style.transform = `scaleX(${clamp(m.master[1] / 18, 0, 1)})`; }
}

// ---- Timeline editing
function choose(id) { if (track === id) return; track = id; cmd('arm', { track: id }); document.querySelectorAll('.track').forEach((r) => r.classList.toggle('sel', r.dataset.id === id)); if (clip && C(clip)?.track !== id) clip = null; drawer(); clipTools(); showLive(); }
function pickClip(id) { if (clip !== id) picked.clear(); clip = id; document.querySelectorAll('.clip').forEach((n) => n.classList.toggle('pick', n.dataset.clip === id)); if (id) choose(C(id).track); clipTools(); drawer(); }
const step = (e) => e.altKey ? 0 : ppb * 1 >= 18 ? 1 : bar();
const snapTo = (x, s) => s ? Math.round(x / s) * s : x;
function drag(e, move, up) {
  e.preventDefault(); dragging = true; const x0 = e.clientX, y0 = e.clientY; let moved = false;
  const on = (v) => { if (!moved && Math.hypot(v.clientX - x0, v.clientY - y0) < 4) return; moved = true; move(v, v.clientX - x0, v.clientY - y0); };
  const off = (v) => { removeEventListener('pointermove', on); removeEventListener('pointerup', off); removeEventListener('pointercancel', off); dragging = false; up?.(v, moved); if (stale) render(); };
  addEventListener('pointermove', on); addEventListener('pointerup', off); addEventListener('pointercancel', off);
  document.activeElement?.blur?.();
}
function clipDown(e, c) {
  if (e.button) return;
  pickClip(c.id);
  const node = e.currentTarget, edge = e.target.tagName === 'U'; let start = c.start, len = c.length, to = c.track, copy = false;
  drag(e, (v, dx) => {
    if (edge) { len = Math.max(0.25, snapTo(c.length + dx / ppb, step(v))); node.style.width = `${len * ppb}px`; return; }
    start = Math.max(0, snapTo(c.start + dx / ppb, step(v))); node.style.left = `${start * ppb}px`; copy = v.ctrlKey || v.metaKey;
    const row = document.elementsFromPoint(v.clientX, v.clientY).find((n) => n.classList?.contains('lane'))?.parentElement;
    if (row && inst(T(row.dataset.id).instrument).drums === inst(T(c.track).instrument).drums) { to = row.dataset.id; if (node.parentElement !== row.lastChild) row.lastChild.append(node); }
  }, async (v, moved) => {
    if (!moved) return;
    stale = true;
    if (edge) return cmd('update_clip', { clip: c.id, length: len });
    if (!copy) return cmd('update_clip', { clip: c.id, start, track: to });
    const g = `copy-${Date.now()}`, d = await cmd('duplicate_clip', { clip: c.id, start }, g); if (d && to !== c.track) cmd('update_clip', { clip: d.id, track: to }, g);
  });
}
function blank(t, e) {
  const at = Math.floor((e.clientX - e.currentTarget.getBoundingClientRect().left) / ppb / bar()) * bar();
  cmd('write_clip', { track: t.id, start: at, bars: 4, notes: [], name: inst(t.instrument).label }).then((d) => { if (d) { pickClip(d.id); tab = 'notes'; render(); } });
}
const beatAt = (e, node) => Math.max(0, (e.clientX - node.getBoundingClientRect().left) / ppb);
function rulerDown(e) {
  if (e.button) return;
  const node = e.currentTarget, from = beatAt(e, node); let L = null;
  drag(e, (v) => { const a = snapTo(from, bar()), b = snapTo(beatAt(v, node), bar()); L = [Math.min(a, b), Math.max(a, b, Math.min(a, b) + bar())]; const br = node.querySelector('.brace'); br.style.left = `${L[0] * ppb}px`; br.style.width = `${(L[1] - L[0]) * ppb}px`; br.classList.add('on'); },
    (v, moved) => { if (moved && L) cmd('set_loop', { on: true, start: L[0], end: L[1] }); else seekTo(snapTo(from, step(v))); });
}
function seekTo(to) { cmd('seek', { to }); if (!live.playing) { live.pos = to; playhead(); } }

// ---- Copy and paste. Paste lands at the cursor; if that has not moved since, right after the last one, so pasting again builds a row.
let board = null;
function copyPicked(cut) {
  const c = clip && C(clip); if (!c) return toast('Click a block first, then copy it.');
  if (tab === 'notes' && picked.size) {
    const notes = [...picked].map((i) => c.notes[i]), from = Math.floor(Math.min(...notes.map((n) => n.s)) + 0.02), end = Math.ceil(Math.max(...notes.map((n) => n.s + n.d)) - 0.02);
    board = { notes: notes.map((n) => ({ ...n, s: n.s - from })), clip, next: Math.max(end, from + 1), length: Math.max(end - from, 1), cursor: live.pos };
    if (cut) { const left = c.notes.filter((_, i) => !picked.has(i)); picked.clear(); saveNotes(c, left); }
    toast(`${cut ? 'Cut' : 'Copied'} ${notes.length} note${notes.length === 1 ? '' : 's'}`);
  } else {
    board = { block: structuredClone(c), drums: inst(T(c.track).instrument).drums, next: c.start + (cut ? 0 : c.length), cursor: live.pos };
    if (cut) cmd('delete_clip', { clip });
    toast(`${cut ? 'Cut' : 'Copied'} ${c.name}`);
  }
}
async function paste() {
  if (!board) return toast('Nothing copied yet.');
  const b = board, moved = !live.playing && Math.abs(live.pos - b.cursor) > 0.01;
  if (b.notes) {
    const c = clip && C(clip); if (tab !== 'notes' || !c) return toast('Open the block you want these notes in, then paste.');
    if (inst(T(c.track).instrument).drums !== inst(T(C(b.clip)?.track)?.instrument || T(c.track).instrument).drums) return toast('Drum notes and pitched notes do not mix.');
    let at = c.id === b.clip ? b.next : 0; if (moved && live.pos >= c.start && live.pos < c.start + c.length) at = (live.pos - c.start) % c.loopLen;
    const add = b.notes.map((n) => ({ ...n, s: n.s + at })).filter((n) => n.s < c.loopLen - 1e-6);
    if (!add.length) return toast('No room left in this block. Click earlier in the ruler, then paste.');
    if (add.length < b.notes.length) toast(`Only ${add.length} of ${b.notes.length} notes fit before the end of this block.`);
    Object.assign(b, { clip: c.id, next: at + b.length, cursor: live.pos }); picked = new Set(add.map((_, i) => c.notes.length + i));
    return saveNotes(c, [...c.notes, ...add]);
  }
  const s = b.block, fits = (t) => t && inst(t.instrument).drums === b.drums, t = fits(T(track)) ? T(track) : T(s.track);
  if (!fits(t)) return toast(`Select a ${b.drums ? 'drum' : 'pitched'} track to paste this on.`);
  const at = moved ? live.pos : b.next; Object.assign(b, { next: at + s.length, cursor: live.pos });
  await cmd('write_clip', { track: t.id, name: s.name, start: at, bars: s.loopLen / bar(), repeat: s.length / s.loopLen, notes: s.notes.filter((n) => n.s < s.loopLen - 1e-6) });
}
function braceDown(e) {
  e.stopPropagation();
  const n = e.currentTarget, r = n.getBoundingClientRect(), L = song.loop, side = e.clientX - r.left < 9 ? -1 : r.right - e.clientX < 9 ? 1 : 0; let a = L.start, b = L.end;
  drag(e, (v, dx) => { const d = dx / ppb; if (side <= 0) a = Math.max(0, snapTo(L.start + d, bar())); if (side >= 0) b = snapTo(L.end + d, bar()); if (side < 0) a = Math.min(a, b - bar()); if (side > 0) b = Math.max(b, a + bar()); if (!side) b = a + L.end - L.start; n.style.left = `${a * ppb}px`; n.style.width = `${(b - a) * ppb}px`; },
    (v, moved) => cmd('set_loop', moved ? { on: true, start: a, end: b } : { on: !L.on }));
}
function zoom(f, at) { const sc = $('scroll'), x = at ?? (sc.clientWidth - HEAD) / 2, b = (sc.scrollLeft + x) / ppb; ppb = clamp(ppb * f, 4, 160); render(); sc.scrollLeft = b * ppb - x; }
function clipTools() {
  const c = clip && C(clip), n = $('tools'); n.hidden = !c || !!tab; if (!c) return;
  const b = (text, title, f) => el('button', { textContent: text, title, onclick: f });
  const kids = [b('Edit notes', 'Open the note editor (double-click)', () => { tab = 'notes'; render(); }), b('Duplicate', 'Ctrl+D', () => cmd('duplicate_clip', { clip })), b('Split', 'Cut at the playhead (Ctrl+E)', split), b('Tidy timing', 'Snap every note to the nearest 16th', () => cmd('update_clip', { clip, quantize: 0.25 }))];
  if (c.takes?.length) kids.push(b('‹', 'Previous take', () => cmd('update_clip', { clip, take: (c.take + c.takes.length - 1) % c.takes.length })), el('span', { textContent: `Take ${c.take + 1} of ${c.takes.length}` }), b('›', 'Next take', () => cmd('update_clip', { clip, take: (c.take + 1) % c.takes.length })));
  if (!inst(T(c.track).instrument).drums) kids.push(b('Build around this', 'Copy a request for your agent about this clip', () => copy(`In Luna, write parts that accompany the clip "${c.name}" (${c.id}) on ${T(c.track).name}: `)));
  kids.push(b('Delete', 'Delete', () => cmd('delete_clip', { clip })));
  if (!tab) n.replaceChildren(...kids);
  return kids.slice(1);
}
function split() { const c = C(clip); if (!c) return; const at = Math.round(live.pos * 4) / 4; if (at > c.start && at < c.start + c.length) cmd('split_clip', { clip, at }); else toast('Move the playhead inside the clip first, then split.'); }

// ---- Drawer: notes and sound
function drawer() {
  const c = clip && C(clip), t = track === 'master' ? null : T(track), open = tab === 'notes' ? !!c : tab === 'sound' && (t || track === 'master');
  $('drawer').hidden = !open; if (!open) return;
  for (const b of document.querySelectorAll('[data-tab]')) { b.classList.toggle('on', b.dataset.tab === tab); b.disabled = b.dataset.tab === 'notes' && !c; }
  $('what').textContent = tab === 'notes' ? `${c.name}, ${T(c.track).name}` : t ? t.name : 'Whole song';
  tab === 'notes' ? roll(c) : desk(t);
}
function rowsFor(t) { return inst(t.instrument).drums ? S.drums.map((d) => d.p).sort((a, b) => b - a) : Array.from({ length: 85 }, (_, i) => 108 - i); }
let rollFor = null;
function roll(c) {
  const t = T(c.track), rows = rowsFor(t), drums = inst(t.instrument).drums, old = $('roll'), keep = old && rollFor === c.id ? [old.scrollLeft, old.scrollTop] : null;
  for (const n of c.notes) if (!rows.includes(n.p)) { rows.push(n.p); rows.sort((a, b) => b - a); }
  const at = new Map(rows.map((p, i) => [p, i])), W = c.loopLen * rppb, H = rows.length * ROW;
  $('opts').replaceChildren(el('label', {}, 'Grid ', el('select', { onchange: (e) => { snap = +e.target.value; drawer(); } }, ...[[1, 'Beat'], [0.5, '8th'], [0.25, '16th'], [1 / 3, 'Triplet'], [0.125, '32nd']].map(([v, n]) => el('option', { value: v, textContent: n, selected: v === snap })))), ...clipTools().map((k) => { k.classList.add('plain'); return k; }));
  const cells = el('div', { id: 'cells', title: 'Double-click to add a note. Right-click a note to remove it.', style: { width: `${W}px`, height: `${H}px`, '--c': t.color } });
  const sg = snap * rppb;
  cells.style.backgroundImage = `linear-gradient(90deg, #a9aec4 1px, transparent 1px), linear-gradient(90deg, #cdd1df 1px, transparent 1px)${sg > 7 ? ', linear-gradient(90deg, #dfe2ec 1px, transparent 1px)' : ''}, linear-gradient(#dcdfea 1px, transparent 1px)`;
  cells.style.backgroundSize = `${bar() * rppb}px 100%, ${rppb}px 100%${sg > 7 ? `, ${sg}px 100%` : ''}, 100% ${ROW}px`;
  if (!drums) for (const [i, p] of rows.entries()) if (NAMES[p % 12].length > 1) cells.append(el('div', { style: { position: 'absolute', left: 0, right: 0, top: `${i * ROW}px`, height: `${ROW}px`, background: '#262a4d0e', 'pointer-events': 'none' } }));
  const vels = el('div', { id: 'vels', style: { '--c': t.color } }), inner = el('div', { style: { position: 'absolute', inset: 0 } }); vels.append(inner);
  const nodes = c.notes.map((n, i) => {
    const d = el('div', { className: `note${picked.has(i) ? ' pick' : ''}`, title: `${drums ? S.drums.find((d) => d.p === n.p)?.name || n.p : pname(n.p)}, velocity ${n.v}${n.x?.in ? `, slides in from ${n.x.in} semitones` : ''}${n.x?.out ? `, ends ${n.x.out} semitones away` : ''}${n.x?.vib ? ', vibrato' : ''}`, textContent: n.x ? `${n.x.in ? (n.x.in < 0 ? '↗' : '↘') : ''}${n.x.vib ? '~' : ''}${n.x.out ? (n.x.out < 0 ? '↘' : '↗') : ''}` : '', style: { left: `${n.s * rppb}px`, top: `${at.get(n.p) * ROW}px`, width: `${Math.max(5, n.d * rppb - 1)}px`, opacity: 0.55 + n.v / 282 }, onpointerdown: (e) => noteDown(e, c, i, nodes, rows, at), oncontextmenu: (e) => { e.preventDefault(); saveNotes(c, c.notes.filter((_, k) => k !== i && !(picked.has(i) && picked.has(k)))); } });
    inner.append(el('i', { className: picked.has(i) ? 'pick' : '', title: `Velocity ${n.v}`, style: { left: `${n.s * rppb}px`, height: `${n.v / 127 * 54}px` }, onpointerdown: (e) => velDown(e, c, i) }));
    return d;
  });
  cells.append(...nodes, el('div', { id: 'cursor', hidden: true }));
  cells.addEventListener('pointerdown', (e) => { if (e.target === cells && !e.button) marquee(e, c, cells, at); });
  cells.addEventListener('dblclick', (e) => { if (e.target !== cells) return; const r = cells.getBoundingClientRect(), p = rows[Math.floor((e.clientY - r.top) / ROW)], s = Math.floor((e.clientX - r.left) / rppb / snap + 0.01) * snap; if (p == null || s >= c.loopLen) return; wire({ t: 'preview', track: t.id, p, v: 90 }); picked = new Set([c.notes.length]); saveNotes(c, [...c.notes, { p, s, d: drums ? snap : Math.min(lastDur, c.loopLen - s), v: 90 }]); });
  const pitches = el('div', { id: 'pitches' }, ...rows.map((p) => el('div', { className: !drums && NAMES[p % 12].length > 1 ? 'b' : '', 'data-p': p, textContent: drums ? S.drums.find((d) => d.p === p)?.name || p : p % 12 === 0 ? pname(p) : '', onpointerdown: () => wire({ t: 'preview', track: t.id, p, v: 90 }) })));
  const scroll = el('div', { id: 'roll', onscroll: (e) => { inner.style.transform = `translateX(${-e.target.scrollLeft}px)`; }, onwheel: (e) => { if (!e.ctrlKey) return; e.preventDefault(); rppb = clamp(rppb * (e.deltaY < 0 ? 1.15 : 1 / 1.15), 12, 300); drawer(); } }, el('div', { id: 'board', style: { width: `${W + 90}px`, height: `${H}px` } }, pitches, cells));
  $('pane').replaceChildren(scroll, el('div', { id: 'vlabel', textContent: 'How hard each note is hit' }), vels);
  if (keep) [scroll.scrollLeft, scroll.scrollTop] = keep; else { const ps = c.notes.map((n) => at.get(n.p)); const mid = ps.length ? (Math.min(...ps) + Math.max(...ps)) / 2 : rows.indexOf(60); scroll.scrollTop = drums ? 0 : mid * ROW - scroll.clientHeight / 2; }
  rollFor = c.id; playhead();
}
const saveNotes = (c, notes, group) => cmd('update_clip', { clip: c.id, notes }, group);
function mark() { document.querySelectorAll('#cells .note').forEach((n, i) => n.classList.toggle('pick', picked.has(i))); document.querySelectorAll('#vels i').forEach((n, i) => n.classList.toggle('pick', picked.has(i))); }
function noteDown(e, c, i, nodes, rows, at) {
  if (e.button) return; e.stopPropagation();
  if (e.shiftKey || e.ctrlKey) picked.has(i) ? picked.delete(i) : picked.add(i); else if (!picked.has(i)) picked = new Set([i]);
  mark(); const n = c.notes[i], r = nodes[i].getBoundingClientRect(), size = r.right - e.clientX < 7, set = [...picked], drums = inst(T(c.track).instrument).drums; let out = null, said = n.p;
  wire({ t: 'preview', track: c.track, p: n.p, v: n.v });
  drag(e, (v, dx, dy) => {
    const g = v.altKey ? 0 : snap, db = dx / rppb, dr = Math.round(dy / ROW);
    out = c.notes.slice();
    if (size) { const d = Math.max(0.05, g ? Math.max(g, snapTo(n.s + n.d + db, g) - n.s) : n.d + db) - n.d; for (const k of set) { const m = c.notes[k]; out[k] = { ...m, d: Math.max(0.05, m.d + d) }; } lastDur = out[i].d; }
    else {
      let ds = snapTo(n.s + db, g) - n.s; ds = Math.max(ds, -Math.min(...set.map((k) => c.notes[k].s))); ds = Math.min(ds, c.loopLen - 0.05 - Math.max(...set.map((k) => c.notes[k].s)));
      for (const k of set) { const m = c.notes[k]; out[k] = { ...m, s: m.s + ds, p: rows[clamp(at.get(m.p) + dr, 0, rows.length - 1)] }; }
      if (out[i].p !== said) { said = out[i].p; wire({ t: 'preview', track: c.track, p: said, v: n.v }); }
    }
    for (const k of set) { const s = nodes[k].style, m = out[k]; s.left = `${m.s * rppb}px`; s.top = `${at.get(m.p) * ROW}px`; s.width = `${Math.max(5, m.d * rppb - 1)}px`; }
  }, (v, moved) => { if (moved && out) { stale = true; saveNotes(c, out); } else if (!e.shiftKey && !e.ctrlKey) { picked = new Set([i]); mark(); } });
}
function marquee(e, c, cells, at) {
  const r = cells.getBoundingClientRect(), x0 = e.clientX - r.left, y0 = e.clientY - r.top, band = el('div', { id: 'band' }); cells.append(band); if (!e.shiftKey) picked.clear(); mark();
  drag(e, (v) => { const q = cells.getBoundingClientRect(), x1 = v.clientX - q.left, y1 = v.clientY - q.top, [a, b, t, d] = [Math.min(x0, x1), Math.max(x0, x1), Math.min(y0, y1), Math.max(y0, y1)]; Object.assign(band.style, { left: `${a}px`, top: `${t}px`, width: `${b - a}px`, height: `${d - t}px` }); picked = new Set(c.notes.flatMap((n, i) => { const y = at.get(n.p) * ROW; return n.s * rppb < b && (n.s + n.d) * rppb > a && y < d && y + ROW > t ? [i] : []; })); mark(); }, () => band.remove());
}
function velDown(e, c, i) {
  if (!picked.has(i)) picked = new Set([i]); mark(); const set = [...picked], bars = document.querySelectorAll('#vels i'); let out = null;
  drag(e, (v, dx, dy) => { out = c.notes.slice(); for (const k of set) { const m = clamp(Math.round(c.notes[k].v - dy / 54 * 127), 1, 127); out[k] = { ...c.notes[k], v: m }; bars[k].style.height = `${m / 127 * 54}px`; } }, () => { if (out) { stale = true; saveNotes(c, out); } });
}
function desk(t) {
  const target = t || song.master, stamp = Date.now(), send = (a, k) => slide(t ? 'update_track' : 'set_master', t ? { track: t.id, ...a } : a, `${k}-${stamp}`);
  $('opts').replaceChildren();
  const knob = (label, min, max, stepBy, value, show, set, key) => { const o = el('output', { textContent: show(value) }); return el('label', { className: 'knob' }, label, el('input', { type: 'range', min, max, step: stepBy, value, onpointerdown: hold, oninput: (e) => { o.textContent = show(+e.target.value); set(+e.target.value); }, ondblclick: (e) => { e.target.value = key; e.target.dispatchEvent(new Event('input')); }, title: 'Double-click to reset' }), o); };
  const dB = (x) => `${x > 0 ? '+' : ''}${(+x).toFixed(1)} dB`, pct = (x) => `${Math.round(x * 100)}%`, ms = (x) => `${Math.round(x * 1000)} ms`;
  const hz = (x) => x >= 1000 ? `${(x / 1000).toFixed(1)} kHz` : `${Math.round(x)} Hz`;
  const eq = { ...target.eq }, comp = { ...target.comp }, curve = el('canvas', { width: 256, height: 84 });
  const draw = () => {
    const x = curve.getContext('2d'), W = 256, H = 84; x.clearRect(0, 0, W, H); x.strokeStyle = '#d5d8e4'; x.beginPath(); for (const f of [100, 1000, 10000]) { const p = Math.log(f / 20) / Math.log(1000) * W; x.moveTo(p, 0); x.lineTo(p, H); } x.moveTo(0, H / 2); x.lineTo(W, H / 2); x.stroke();
    x.strokeStyle = eq.on ? '#262a4d' : '#a9aec4'; x.lineWidth = 2; x.beginPath();
    for (let i = 0; i <= W; i += 2) { const f = 20 * 1000 ** (i / W), g = eq.low / (1 + (f / 170) ** 2.4) + eq.high / (1 + (5200 / f) ** 2.4) + eq.mid * Math.exp(-((Math.log2(f / eq.midFreq)) ** 2) / 1.1) - (eq.lowCut > 20 ? 10 * Math.log10(1 + (eq.lowCut / f) ** 4) : 0) - (eq.highCut < 20000 ? 10 * Math.log10(1 + (f / eq.highCut) ** 4) : 0); x.lineTo(i, Math.min(H + 4, H / 2 - g / 20 * H / 2)); } x.stroke(); x.lineWidth = 1;
  };
  const sEq = (k) => (v) => { eq[k] = v; draw(); send({ eq: { [k]: v } }, `eq-${k}`); }, sC = (k) => (v) => send({ comp: { [k]: v } }, `comp-${k}`);
  const sw = (on, f) => el('button', { className: on ? 'on' : '', textContent: on ? 'On' : 'Off', onclick: f });
  const parts = [];
  if (t) parts.push(el('section', {}, el('h2', { textContent: 'Track' }),
    el('div', { style: { display: 'flex', gap: '6px', 'margin-bottom': '8px' } }, el('button', { textContent: `${inst(t.instrument).label} ▾`, title: 'Change instrument', onclick: (e) => instruments(e.currentTarget, (id) => cmd('update_track', { track: t.id, instrument: id })) }), el('button', { className: t.locked ? 'on' : '', textContent: t.locked ? 'Locked' : 'Lock', title: 'Keep agents from changing this track', onclick: () => cmd('update_track', { track: t.id, locked: !t.locked }) }), el('button', { textContent: 'Delete track', onclick: () => cmd('delete_track', { track: t.id }) })),
    knob('Volume', -60, 6, 0.5, t.volume, dB, (v) => send({ volume: v }, 'v'), -6), knob('Left / right', -1, 1, 0.02, t.pan, (x) => Math.abs(x) < 0.01 ? 'Centre' : `${Math.round(Math.abs(x) * 100)}% ${x < 0 ? 'L' : 'R'}`, (v) => send({ pan: v }, 'p'), 0), knob('Reverb', 0, 1, 0.01, t.reverb, pct, (v) => send({ reverb: v }, 'r'), 0.12), knob('Echo', 0, 1, 0.01, t.delay, pct, (v) => send({ delay: v }, 'd'), 0)));
  else parts.push(el('section', {}, el('h2', { textContent: 'Output' }), knob('Volume', -60, 6, 0.5, target.volume, dB, (v) => send({ volume: v }, 'v'), 0)));
  parts.push(el('section', {}, el('h2', {}, 'EQ', sw(eq.on, () => cmd(t ? 'update_track' : 'set_master', { ...(t ? { track: t.id } : {}), eq: { on: !eq.on } }))), curve, knob('Low', -18, 18, 0.5, eq.low, dB, sEq('low'), 0), knob('Middle', -18, 18, 0.5, eq.mid, dB, sEq('mid'), 0), knob('Middle at', 100, 8000, 50, eq.midFreq, hz, sEq('midFreq'), 1000), knob('High', -18, 18, 0.5, eq.high, dB, sEq('high'), 0),
    // Cuts move in octaves, the way ears hear them.
    knob('Low cut', Math.log2(20), Math.log2(2000), 0.05, Math.log2(eq.lowCut), (x) => x < 4.35 ? 'Off' : hz(2 ** x), (x) => sEq('lowCut')(x < 4.35 ? 20 : Math.round(2 ** x)), Math.log2(20)), knob('High cut', Math.log2(200), Math.log2(20000), 0.05, Math.log2(eq.highCut), (x) => x > 14.25 ? 'Off' : hz(2 ** x), (x) => sEq('highCut')(x > 14.25 ? 20000 : Math.round(2 ** x)), Math.log2(20000))));
  parts.push(el('section', {}, el('h2', {}, 'Compression', sw(comp.on, () => cmd(t ? 'update_track' : 'set_master', { ...(t ? { track: t.id } : {}), comp: { on: !comp.on } }))), el('div', { className: 'gr', title: 'How much it is turning down right now' }, el('i', { id: 'gr' })), knob('Starts at', -60, 0, 0.5, comp.threshold, dB, sC('threshold'), -20), knob('Amount', 1, 20, 0.1, comp.ratio, (x) => `${(+x).toFixed(1)}:1`, sC('ratio'), 3), knob('Attack', 0.001, 0.2, 0.001, comp.attack, ms, sC('attack'), 0.01), knob('Release', 0.02, 1, 0.01, comp.release, ms, sC('release'), 0.15), knob('Make up', 0, 18, 0.5, comp.makeup, dB, sC('makeup'), 0)));
  const moving = [...new Set((target.curves || []).map((c) => c.set))], at = (b) => +(b / bar() + 1).toFixed(2);
  const row = (name, where, remove) => el('div', { className: 'change' }, el('b', { textContent: name }), el('span', { textContent: where }), el('button', { textContent: 'Remove', onclick: remove }));
  const rows = moving.map((k) => row(KNOBS[k][0], target.curves.filter((c) => c.set === k).map((c) => `bars ${at(c.points[0][0])} to ${at(c.points.at(-1)[0])}`).join(', '), () => cmd('automate', { track: t ? t.id : 'master', setting: k, points: '' })));
  if (!t && song.tempo?.length) rows.push(row('Tempo', song.tempo.map((c) => `${c.bpm} at bar ${at(c.at)}`).join(', '), () => cmd('set_tempo', { changes: [] })));
  if (rows.length) parts.push(el('section', {}, el('h2', { textContent: 'Changes during the song' }), ...rows));
  $('pane').replaceChildren(el('div', { className: 'desk' }, ...parts)); draw();
}

// ---- Playing with the computer keyboard or mouse
const KEYS = 'awsedftgyhujkolp;';
function buildKeys() { const lo = 12 * (octave), n = []; for (let p = lo; p <= lo + 36; p++) n.push(el('div', { className: NAMES[p % 12].length > 1 ? 'k' : 'w', 'data-p': p, textContent: p % 12 === 0 ? pname(p) : '' })); $('keys').replaceChildren(...n); }
const downNow = new Map(), sound = new Set();
function hit(p, on) { on ? sound.add(p) : sound.delete(p); document.querySelectorAll(`[data-p="${p}"]`).forEach((n) => n.classList.toggle('hit', on)); }
function press(code, p, v = 96) { if (downNow.has(code)) return; if (!S.armed) return toast('Add an instrument first, then play.'); downNow.set(code, p); wire({ t: 'on', p, v }); }
function lift(code) { if (!downNow.has(code)) return; wire({ t: 'off', p: downNow.get(code) }); downNow.delete(code); }
const DRUMKEYS = [36, 37, 38, 39, 42, 46, 41, 45, 48, 49, 51, 54, 56, 70];
$('keys').addEventListener('pointerdown', (e) => { const go = (v) => { const n = document.elementFromPoint(v.clientX, v.clientY)?.closest?.('#keys [data-p]'); const p = n ? +n.dataset.p : null; if (p !== downNow.get('mouse')) { lift('mouse'); if (p != null) press('mouse', p); } }; go(e); const up = () => { lift('mouse'); removeEventListener('pointermove', go); removeEventListener('pointerup', up); }; addEventListener('pointermove', go); addEventListener('pointerup', up); });
const typing = (e) => e.target.matches?.('textarea, select, input:not([type=range])');
addEventListener('keydown', (e) => {
  if (e.key === 'Escape') { e.target.blur?.(); return; }
  if (typing(e) || !song) return;
  const k = e.key.toLowerCase(), mod = e.ctrlKey || e.metaKey;
  if (mod && 'cx'.includes(k) && String(getSelection())) return; // text is selected: let the system copy that
  if (mod) { const f = { c: () => copyPicked(false), x: () => copyPicked(true), v: paste, z: () => cmd(e.shiftKey ? 'redo' : 'undo'), y: () => cmd('redo'), d: () => clip && cmd('duplicate_clip', { clip }), e: split, a: () => { const c = C(clip); if (tab === 'notes' && c) { picked = new Set(c.notes.keys()); mark(); } } }[k]; if (f) { e.preventDefault(); if (!e.repeat || 'zyv'.includes(k)) f(); } return; }
  if (e.repeat) { if (k === ' ' || KEYS.includes(k)) e.preventDefault(); return; }
  if (k === ' ') { e.preventDefault(); toggle(); } else if (k === 'r') record(); else if (k === 'q') cmd('set_loop', { on: !song.loop.on });
  else if (settings.keys && (k === 'z' || k === 'x')) { octave = clamp(octave + (k === 'x' ? 1 : -1), 1, 7); buildKeys(); showLive(); }
  else if (k === 'delete' || k === 'backspace') { const c = C(clip); if (!c) return; if (tab === 'notes' && picked.size) { const left = c.notes.filter((_, i) => !picked.has(i)); picked.clear(); saveNotes(c, left); } else cmd('delete_clip', { clip }); }
  else if (settings.keys && KEYS.includes(k)) { e.preventDefault(); const i = KEYS.indexOf(k), d = T(S.armed) && inst(T(S.armed).instrument).drums; if (d) { if (DRUMKEYS[i]) press(e.code, DRUMKEYS[i]); } else press(e.code, 12 * (octave + 1) + i); }
});
addEventListener('keyup', (e) => lift(e.code));
addEventListener('blur', () => [...downNow.keys()].forEach(lift));
function toggle() { live.playing ? cmd('stop') : cmd('play'); }
function record() { if (live.recording) return cmd('stop'); if (!S.armed) return toast('Add an instrument first, then record.'); recStart = Math.floor(live.pos / bar() + 1e-6) * bar(); fresh = []; cmd('record'); }
function showLive() {
  const t = T(S.armed); if (!t) { $('live').textContent = 'Add an instrument to play it.'; return; }
  const how = [S.inputs?.[0], settings.keys && 'keys A to K, Z and X change octave'].filter(Boolean).join(', or ');
  if (!how && !live.recording) { $('live').replaceChildren('Connect a MIDI keyboard to play ', el('b', { textContent: t.name })); return; }
  $('live').replaceChildren(live.recording ? (live.counting ? 'Get ready to play ' : 'Recording ') : 'Playing ', el('b', { textContent: t.name }), how ? `: ${how}` : '');
}
// Playing on the computer keyboard is a fallback, so it stays out of sight, and its letters do nothing, until asked for.
function showKeys() { $('keys').hidden = !settings.keys; $('piano').classList.toggle('on', settings.keys); $('piano').setAttribute('aria-pressed', settings.keys); if (!settings.keys) [...downNow.keys()].forEach(lift); if (song) showLive(); }
function showStatus() { const a = S.audio || {}; $('status').textContent = a.error ? `No sound: ${a.error}` : a.device ? `Sound: ${a.device.replace(/ \(.*/, '')}, ${a.ms.toFixed(0)} ms` : 'Starting sound…'; $('status').title = a.device ? `Playing through ${a.device}, ${a.ms.toFixed(1)} ms from key to speaker. Click to change.` : 'Sound output'; }

// ---- Menus
function menu(anchor, ...kids) { const m = $('menu'); m.replaceChildren(...kids.flat()); m.showPopover(); const r = anchor.getBoundingClientRect(), b = m.getBoundingClientRect(); m.style.left = `${clamp(r.left, 8, innerWidth - b.width - 8)}px`; m.style.top = `${r.bottom + b.height + 8 > innerHeight ? Math.max(8, r.top - b.height - 4) : r.bottom + 4}px`; }
const shut = () => $('menu').hidePopover();
const item = (text, sub, f) => el('button', { onclick: () => { shut(); f(); } }, text, sub ? el('small', { textContent: sub }) : null);
function instruments(anchor, f) { menu(anchor, S.instruments.map((i) => item(i.label, i.about.split(';')[0], () => f(i.id)))); }
async function songList(anchor) {
  const all = await fetch('/api/songs').then((r) => r.json()).catch(() => []);
  menu(anchor, item('New song', '', () => cmd('new_song')), all.length ? el('h3', { textContent: 'Your songs' }) : null, all.map((s) => item(s.title, `${s.tracks} track${s.tracks === 1 ? '' : 's'}, ${new Date(s.when * 1000).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' })}`, () => cmd('open_song', { id: s.id }))));
}
async function exportAs(what, t) { if (what === 'wav') toast('Making the WAV…'); const r = await post('/api/export', { what, track: t, reveal: true }); if (r) toast(`Saved ${r.name}`); }
async function settingsMenu(anchor) {
  const devs = await fetch('/api/devices').then((r) => r.json()).catch(() => []), a = S.audio || {}, set = (k) => (e) => cmd('settings', { [k]: e.target.type === 'checkbox' ? e.target.checked : e.target.value });
  const pick = (label, k, opts, val, num) => el('label', {}, label, el('select', { onchange: (e) => cmd('settings', { [k]: e.target.value === '' ? null : num ? +e.target.value : e.target.value }) }, ...opts.map(([v, n]) => el('option', { value: v, textContent: n, selected: v === val }))));
  menu(anchor, el('h3', { textContent: 'Recording' }), el('label', {}, 'Click while recording', el('input', { type: 'checkbox', checked: settings.metronome, onchange: set('metronome') })), pick('Count in', 'count_in', [[0, 'None'], [1, '1 bar'], [2, '2 bars']], settings.count_in, true), pick('Snap notes to', 'grid', [[0, 'Off, keep my timing'], [0.5, '8ths'], [0.25, '16ths'], [1 / 3, 'Triplets']], settings.grid, true),
    el('h3', { textContent: 'Sound output' }), pick('Play through', 'device', [['', 'Windows default'], ...devs.map((d) => [d.id, d.name])], settings.device || ''), el('label', {}, 'Let other apps play sound too', el('input', { type: 'checkbox', checked: settings.share_audio, onchange: set('share_audio') })),
    el('p', { textContent: a.device ? `Now ${a.ms.toFixed(1)} ms from key to device. Sharing the output with other apps adds about 35 ms.` : a.error || '' }), el('h3', { textContent: 'Connect an agent' }), el('p', { textContent: 'Run its command once. After that it can work in Luna, even with the window closed.' }), ...ways());
}

// ---- Agents talk to Luna from outside. The window only tells them what is selected, and tells people how to connect one.
async function copy(text, done = 'Copied. Paste it to your agent.') {
  try { await navigator.clipboard.writeText(text); }
  catch { const t = el('textarea', { value: text }); document.body.append(t); t.select(); document.execCommand('copy'); t.remove(); }
  toast(done);
}
function ways() {
  const exe = /\s/.test(S.cli) ? `"${S.cli}"` : S.cli, run = 'Copied. Run it in a terminal, then restart the agent.';
  return [['Claude Code', `claude mcp add --scope user luna -- ${exe} mcp`, run], ['Codex', `codex mcp add luna -- ${exe} mcp`, run], ['Any other agent, tell it', `Work on my music in Luna by running the command ${exe}. Start with its "guide" and "help" commands.`]]
    .map(([name, text, done]) => el('div', { className: 'way' }, el('b', { textContent: name }), el('button', { textContent: 'Copy', onclick: () => copy(text, done) }), el('code', { textContent: text })));
}
let told = '';
function tellSelection() { const now = JSON.stringify([track === 'master' ? null : track, clip]); if (now !== told && ws?.readyState === 1) { told = now; wire({ t: 'select', track: track === 'master' ? null : track, clip }); } }

// ---- Wiring
$('play').onclick = toggle; $('rec').onclick = record; $('loop').onclick = () => cmd('set_loop', { on: !song.loop.on }); $('undo').onclick = () => cmd('undo'); $('redo').onclick = () => cmd('redo');
for (const [id, k, f] of [['title', 'title', String], ['bpm', 'bpm', Number], ['sig', 'time_signature', String]]) { $(id).addEventListener('change', (e) => cmd('set_song', { [k]: f(e.target.value) }).then(() => render())); $(id).addEventListener('keydown', (e) => { if (e.key === 'Enter') e.target.blur(); }); }
$('piano').onclick = () => { $('piano').blur(); cmd('settings', { keys: !settings.keys }); }; $('songs').onclick = (e) => songList(e.currentTarget); $('setup').onclick = (e) => settingsMenu(e.currentTarget); $('status').onclick = (e) => settingsMenu(e.currentTarget);
$('export').onclick = (e) => menu(e.currentTarget, item('MIDI, all tracks', 'Drag the file into Ableton to get one track per part', () => exportAs('midi')), T(track) ? item(`MIDI, only ${T(track).name}`, '', () => exportAs('midi', track)) : null, item('WAV of the mix', 'What you hear now, 24-bit', () => exportAs('wav')));
$('import').onclick = () => $('file').click();
const bring = async (f) => { if (f) { const r = await post('/api/import', await f.arrayBuffer()); if (r) toast(r.text); } };
$('file').onchange = (e) => { bring(e.target.files[0]); e.target.value = ''; };
addEventListener('dragover', (e) => e.preventDefault()); addEventListener('drop', (e) => { e.preventDefault(); bring(e.dataTransfer.files[0]); });
document.querySelectorAll('[data-tab]').forEach((b) => { b.onclick = () => { tab = b.dataset.tab; render(); }; }); $('shut').onclick = () => { tab = null; render(); };
$('scroll').addEventListener('wheel', (e) => { if (e.ctrlKey) { e.preventDefault(); zoom(e.deltaY < 0 ? 1.15 : 1 / 1.15, e.clientX - $('scroll').getBoundingClientRect().left - HEAD); } }, { passive: false });
$('grid').addEventListener('dblclick', (e) => { const h = e.target.closest('.track .head'); if (h && !e.target.closest('input, button')) { tab = 'sound'; render(); } });
addEventListener('resize', render);
$('starters').append(...[['piano', 'Piano'], ['guitar', 'Guitar'], ['pad', 'Pad'], ['bass', 'Bass guitar'], ['kit808', '808 drums'], ['kitrock', 'Rock drums']].map(([id, n]) => el('button', { textContent: n, onclick: () => cmd('add_track', { instrument: id }) })), el('button', { textContent: 'Import MIDI', onclick: () => $('file').click() }));
buildKeys(); connect(); follow();
