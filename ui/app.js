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
let ppb = 24, track = null, clip = null, tab = null, dragging = false, stale = false, octave = 4, fresh = [], picked = new Set(), clips = new Set(), sel = null, rppb = 60, snap = 0.25, lastDur = 1;
const inst = (id) => S.instruments.find((i) => i.id === id) || { id, label: 'Missing sound', drums: id.includes(':128:') };
// What a track plays: an instrument from the list, or a sound made for it.
const kind = (t) => t?.recipe ? { label: t.recipe.name, drums: t.recipe.drums, recipe: t.recipe } : inst(t?.instrument || '');
const bar = () => song.timeSig[0] * 4 / song.timeSig[1];
const T = (id) => song.tracks.find((t) => t.id === id), G = (id) => song.groups.find((g) => g.id === id), members = (g) => song.tracks.filter((t) => t.group === g.id), C = (id) => song.clips.find((c) => c.id === id);
const NAMES = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B'], pname = (p) => NAMES[p % 12] + (Math.floor(p / 12) - 1);

// ---- Talking to the app
let toastTimer;
function toast(text) { $('toast').textContent = text; $('toast').classList.add('show'); clearTimeout(toastTimer); toastTimer = setTimeout(() => $('toast').classList.remove('show'), 4200); }
async function post(url, body) {
  const raw = body instanceof ArrayBuffer || body instanceof Blob;
  const r = await fetch(url, { method: 'POST', headers: raw ? {} : { 'content-type': 'application/json' }, body: raw ? body : JSON.stringify(body || {}) }).catch(() => null);
  if (!r) { toast("Levalune isn't answering. Close it and open it again."); return null; }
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
    if (m.opened) { track = clip = sel = null; picked.clear(); clips.clear(); heads.clear(); folded.clear(); }
    for (const id of heads) if (!T(id)) heads.delete(id);
    if (track && track !== 'master' && !T(track) && !G(track)) track = null;
    if (clip && !C(clip)) { clip = null; picked.clear(); }
    clips = new Set([...clips].filter(C)); if (sel) { sel.tracks = sel.tracks.filter(T); if (!sel.tracks.length) sel = null; }
    if (m.by === 'user' && m.id && C(m.id) && !before.has(m.id)) { clip = m.id; clips = new Set([clip]); sel = null; if (track !== C(m.id).track) { track = C(m.id).track; cmd('arm', { track }); } }
    if (!track && song.tracks.length) track = S.armed || song.tracks[0].id;
    if (m.by && !m.instruments) for (const c of song.clips) if (!before.has(c.id) || c.id === m.id && m.by === 'ai') land.add(c.id);
    openFile = m.file; render(); nowOn();
  } else if (m.t === 'pos') {
    const was = live; live = m; stampAt = performance.now();
    if (m.recording && !was.recording) fresh = [];
    for (const f of m.fresh) fresh.push(f);
    levels(m); if (was.playing !== m.playing || was.recording !== m.recording || was.counting !== m.counting) transport();
    if (m.recording) ghost(); if (m.voice || was.voice) showVoice();
  } else if (m.t === 'key') hit(m.p, m.on);
  else if (m.t === 'armed') { S.armed = m.armed; if (m.armed && track !== m.armed) { track = m.armed; render(); } showLive(); }
  else if (m.t === 'settings') { settings = m.settings; showKeys(); }
  else if (m.t === 'audio') { const was = S.audio?.device; S.audio = m.audio; showStatus(); if (m.audio.bluetooth && was !== m.audio.device) toast(`Playing through ${plainName(m.audio)}. Wireless sound arrives a little late: fine for listening and humming, but use wired headphones to play a keyboard.`); if (settingsOpen()) settingsMenu($('setup')); }
  else if (m.t === 'devices') { if (settingsOpen()) settingsMenu($('setup')); }
  else if (m.t === 'sounds') { S.instruments = m.instruments; render(); }
  else if (m.t === 'inputs') { S.inputs = m.inputs; showLive(); }
  else if (m.t === 'note') toast(m.text);
}
// Tracks picked by their names, and groups folded away.
const land = new Set(), heads = new Set(), folded = new Set();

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
  const width = Math.ceil(beats() * ppb), g = $('grid'), stamp = Date.now();
  g.style.width = `${width + HEAD}px`;
  const marks = el('div', { className: 'marks', style: { width: `${width}px` }, onpointerdown: rulerDown });
  const cv = el('canvas'); const dpr = devicePixelRatio || 1, cw = Math.min(width, 16000);
  cv.width = cw * dpr; cv.height = 46 * dpr; cv.style.width = `${cw}px`; cv.style.height = '46px';
  const x = cv.getContext('2d'); x.scale(dpr, dpr); x.font = '12px "Segoe UI"'; x.fillStyle = '#5d617c'; x.strokeStyle = '#b9bdcf';
  const every = [1, 2, 4, 8, 16, 32].find((n) => n * bar() * ppb > 44) || 64;
  for (let i = 0; i * bar() * ppb < cw; i++) { const px = Math.round(i * bar() * ppb) + 0.5; if (i % every === 0) x.fillText(i + 1, px + 4, 34); x.beginPath(); x.moveTo(px, i % every ? 38 : 24); x.lineTo(px, 46); x.stroke(); }
  marks.append(cv, ...song.sections.map((s) => el('button', { className: 'section', textContent: s.name, title: `Loop ${s.name}${s.key ? ` (${s.key})` : ''}`, style: { left: `${s.start * ppb}px`, width: `${s.length * ppb - 2}px` }, onpointerdown: (e) => e.stopPropagation(), onclick: () => loopBars(s.start, s.start + s.length) })));
  marks.append(...(song.tempo || []).map((t) => el('span', { className: 'tempo', textContent: `${t.gradual ? '→ ' : ''}${Math.round(t.bpm)}`, title: t.gradual ? `Reaches ${t.bpm} BPM here` : `${t.bpm} BPM from here`, style: { left: `${t.at * ppb}px` } })));
  const L = song.loop;
  marks.append(el('div', { className: `brace${L.on ? ' on' : ''}`, title: 'Drag to move, or drag the ends', style: { left: `${L.start * ppb}px`, width: `${(L.end - L.start) * ppb}px` }, onpointerdown: braceDown }));
  const rows = song.tracks.flatMap((t, i) => {
    const lane = el('div', { className: 'lane', style: { width: `${width}px` }, ondblclick: (e) => { if (e.target === e.currentTarget) blank(t, e); }, onpointerdown: (e) => { if (e.target === e.currentTarget && !e.button) laneDown(e, t); } });
    gridlines(lane, ppb); lane.append(...song.clips.filter((c) => c.track === t.id).map((c) => drawClip(c)), ...(t.curves || []).map(drawLine));
    const g = t.group && G(t.group), row = el('div', { className: `track${track === t.id ? ' sel' : ''}${heads.has(t.id) ? ' held' : ''}${g ? ' in' : ''}${g?.mute ? ' off' : ''}`, 'data-id': t.id, hidden: !!g && folded.has(g.id), style: { '--c': t.color, '--g': g?.color || 'none' } }, header(t), lane);
    return g && song.tracks[i - 1]?.group !== g.id ? [busRow(g, width), row] : [row];
  });
  const addRow = el('div', { className: 'add' }, el('div', { className: 'head' }, el('button', { textContent: 'Add instrument', onclick: (e) => instruments(e.currentTarget, (id) => cmd('add_track', { instrument: id }).then((d) => d && choose(d.id))) })));
  g.replaceChildren(
    el('div', { className: 'ruler' }, el('div', { className: 'corner' }, el('button', { id: 'whole', textContent: 'Master', title: 'EQ and compression for the whole song', onclick: () => openTab('sound', 'master') }), el('span', {}, el('button', { textContent: '−', title: 'Zoom out', onclick: () => zoom(1 / 1.4) }), ' ', el('button', { textContent: '+', title: 'Zoom in', onclick: () => zoom(1.4) })), faders('Master volume', song.master, 'master', (a, k) => slide('set_master', a, `song-${k}-${stamp}`))), marks),
    ...rows, addRow, el('div', { id: 'head' }));
  drawRange(); playhead(); land.clear(); if (live.recording) ghost();
}
const side = (x) => Math.abs(x) < 0.01 ? 'Centre' : `${Math.round(Math.abs(x) * 100)}% ${x < 0 ? 'L' : 'R'}`;
// The level and the place between left and right, on the row of a track, a group or the whole song.
function faders(what, x, m, send) {
  const at = (v) => `${what === 'Volume' ? 'Pan' : `${what.replace(/ volume$/, '')} pan`}: ${Math.abs(v) < 0.01 ? 'in the middle' : `${Math.round(Math.abs(v) * 100)}% ${v < 0 ? 'left' : 'right'}. Double-click for the middle`}`, pan = (e, v) => { e.target.title = at(v); send({ pan: v }, 'p'); };
  return el('div', { className: 'vol' }, el('input', { type: 'range', min: -40, max: 6, step: 0.5, value: Math.max(-40, x.volume), title: `${what} ${x.volume} dB`, 'aria-label': what, onpointerdown: hold, oninput: (e) => { e.target.title = `${what} ${e.target.value} dB`; send({ volume: +e.target.value <= -40 ? -60 : +e.target.value }, 'v'); } }),
    el('input', { type: 'range', className: 'pan', min: -1, max: 1, step: 0.02, value: x.pan || 0, title: at(x.pan || 0), 'aria-label': what === 'Volume' ? 'Left / right' : `${what.replace(/ volume$/, '')} left / right`, onpointerdown: hold, oninput: (e) => { if (Math.abs(e.target.value) < 0.07) e.target.value = 0; pan(e, +e.target.value); }, ondblclick: (e) => { e.target.value = 0; pan(e, 0); } }),
    el('div', { className: 'meter' }, el('i', { 'data-m': m })));
}
// A group's own row, above its tracks. Folded, it shows where they play.
function busRow(g, width) {
  const all = members(g), shut = folded.has(g.id), group = `vol-${g.id}-${Date.now()}`, set = (a, k) => k ? slide('update_group', { group: g.id, ...a }, k) : cmd('update_group', { group: g.id, ...a });
  const lane = el('div', { className: 'lane', style: { width: `${width}px` }, onpointerdown: (e) => { if (e.button) return; choose(g.id); pickClip(null); sweep(e, e.currentTarget, song.tracks.indexOf(all[0]), (at) => { if (!live.playing) seekTo(Math.floor(at / bar() + 0.02) * bar()); }, all.map((t) => t.id)); } });
  gridlines(lane, ppb);
  if (shut) lane.append(...all.flatMap((t, i) => song.clips.filter((c) => c.track === t.id).map((c) => el('i', { style: { left: `${c.start * ppb}px`, width: `${Math.max(3, c.length * ppb - 1)}px`, top: `${5 + i * 58 / all.length}px`, height: `${Math.max(1, 58 / all.length - 2)}px`, background: t.color } }))));
  lane.append(...(g.curves || []).map(drawLine));
  return el('div', { className: `bus${track === g.id ? ' sel' : ''}${g.mute ? ' off' : ''}`, 'data-id': g.id, style: { '--c': g.color } },
    el('div', { className: 'head', onpointerdown: () => { heads.clear(); choose(g.id); } },
      el('button', { className: 'fold', textContent: shut ? '▸' : '▾', title: shut ? 'Show its tracks' : 'Fold its tracks away', 'aria-label': shut ? 'Show its tracks' : 'Fold its tracks away', 'aria-expanded': !shut, onclick: () => { shut ? folded.delete(g.id) : folded.add(g.id); render(); } }),
      el('input', { className: 'name', value: g.name, title: `Group of ${all.length} track${all.length === 1 ? '' : 's'}. Click to rename.`, 'aria-label': 'Group name', spellcheck: false, onchange: (e) => set({ name: e.target.value }), onkeydown: (e) => { if (e.key === 'Enter') e.target.blur(); } }),
      el('div', { className: 'small' },
        el('button', { className: `m${g.mute ? ' on' : ''}`, textContent: 'M', title: 'Mute the whole group', 'aria-pressed': g.mute, onclick: () => set({ mute: !g.mute }) }),
        el('button', { className: `s${g.solo ? ' on' : ''}`, textContent: 'S', title: 'Solo: hear only this group', 'aria-pressed': g.solo, onclick: () => set({ solo: !g.solo }) })),
      faders('Group volume', g, g.id, (a, k) => set(a, `${group}-${k}`))), lane);
}
// Ctrl adds a track to those picked, Shift takes every one up to it.
function pickHead(id, all) {
  if (!heads.size && T(track)) heads.add(track);
  if (all) { const [a, b] = [song.tracks.indexOf(T(track)), song.tracks.indexOf(T(id))].sort((x, y) => x - y); for (const t of song.tracks.slice(Math.max(a, 0), b + 1)) heads.add(t.id); } else heads.has(id) ? heads.delete(id) : heads.add(id);
  document.activeElement?.blur?.(); sel = null; clip = null; clips.clear(); marks(); drawer();
}
async function makeGroup() {
  const tracks = heads.size > 1 ? [...heads] : sel?.tracks.length > 1 ? sel.tracks : null; if (!tracks) return toast('Hold Ctrl and click the names of the tracks you want in the group.');
  const d = await cmd('group_tracks', { tracks: song.tracks.filter((t) => tracks.includes(t.id)).map((t) => t.id) }); if (!d) return;
  heads.clear(); sel = null; choose(d.id); tab = 'sound'; render(); toast('Grouped. Click its name to rename it.');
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
  return el('div', { className: 'head', onpointerdown: (e) => { const on = e.target.closest('button, input[type=range]'); if (!on && (e.ctrlKey || e.metaKey || e.shiftKey)) { e.preventDefault(); return pickHead(t.id, e.shiftKey); } if (!on && heads.size) { heads.clear(); marks(); } choose(t.id); } },
    el('input', { className: 'name', value: t.name, title: `${kind(t).label}. Click to rename.`, 'aria-label': 'Track name', spellcheck: false, onchange: (e) => cmd('update_track', { track: t.id, name: e.target.value }), onkeydown: (e) => { if (e.key === 'Enter') e.target.blur(); } }),
    el('div', { className: 'small' },
      t.locked ? el('button', { textContent: '🔒', title: 'Locked: agents leave this track alone. Click to unlock.', onclick: () => cmd('update_track', { track: t.id, locked: false }) }) : null,
      el('button', { className: `m${t.mute ? ' on' : ''}`, textContent: 'M', title: 'Mute', 'aria-pressed': t.mute, onclick: () => cmd('update_track', { track: t.id, mute: !t.mute }) }),
      el('button', { className: `s${t.solo ? ' on' : ''}`, textContent: 'S', title: 'Solo: hear only this', 'aria-pressed': t.solo, onclick: () => cmd('update_track', { track: t.id, solo: !t.solo }) })),
    faders('Volume', t, t.id, (a, k) => slide('update_track', { track: t.id, ...a }, `${group}-${k}`)));
}
// Redrawing would pull a slider out from under the pointer, so wait for it to be let go.
function hold() { dragging = true; addEventListener('pointerup', () => setTimeout(() => { dragging = false; if (stale) render(); }, 30), { once: true }); }
function drawClip(c) {
  const w = Math.max(6, c.length * ppb), t = T(c.track), H = 40;
  const node = el('div', { className: `clip${clips.has(c.id) ? ' pick' : ''}${land.has(c.id) ? ' new' : ''}`, 'data-clip': c.id, style: { left: `${c.start * ppb}px`, width: `${w}px`, '--c': t.color }, onpointerdown: (e) => clipDown(e, c), ondblclick: () => { pickClip(c.id); tab = before[0] === `notes ${c.id}` ? null : 'notes'; render(); } },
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
  phase(live.playing ? (L.on && p >= L.start && p < L.end ? (p - L.start) / (L.end - L.start) : p / end) : 0.32);
  if (libraryOpen()) { const a = document.querySelector('.card.playing .at'); if (a) a.style.left = `calc(12px + (100% - 24px) * ${clamp(p / end, 0, 1)})`; }
  const cur = $('cursor'), c = clip && C(clip);
  if (cur && c) { const x = p - c.start; cur.hidden = x < 0 || x >= c.length; cur.style.left = `${(x % c.loopLen) * rppb}px`; }
}
function follow() {
  requestAnimationFrame(follow);
  if (!song || !live.playing) return;
  playhead();
  const sc = $('scroll'), x = nowPos() * ppb, half = (sc.clientWidth - HEAD) / 2, ahead = x - sc.scrollLeft - half, t = performance.now();
  if (dragging || holding || t < roaming || ahead <= 0) gap = null;
  if (dragging || holding || t < roaming) return;
  // From the middle on, the timeline moves and the playhead stays, so what comes next is in view. A short way there is a glide.
  if (x < sc.scrollLeft) sc.scrollLeft = x < half ? 0 : x - 40;
  else if (ahead > 0) { gap = ahead > half ? 0 : gap === null ? ahead : gap * Math.exp((glided - t) / 120); sc.scrollLeft = Math.max(sc.scrollLeft, x - half - gap); }
  glided = t;
}
let gap = null, glided = 0;
// It waits while something is being dragged, and for a moment after the user scrolled to look elsewhere.
let holding = false, roaming = 0;
const roam = () => { roaming = performance.now() + 3000; };
$('scroll').addEventListener('pointerdown', (e) => { holding = true; addEventListener('pointerup', () => { holding = false; if (e.target === $('scroll')) roam(); }, { once: true }); }, true);
addEventListener('pointercancel', () => { holding = false; });
$('scroll').addEventListener('wheel', (e) => { if (!e.ctrlKey && (e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY))) roam(); }, { passive: true });
function transport() {
  $('icon').setAttribute('d', live.playing ? 'M-6-6H6V6H-6Z' : 'M-6-9L10 0L-6 9Z'); $('play').setAttribute('aria-label', live.playing ? 'Stop' : 'Play');
  $('start').disabled = live.recording; $('rec').classList.toggle('on', live.recording); document.body.classList.toggle('recording', live.recording);
  if (!live.recording) document.querySelectorAll('.ghost').forEach((g) => g.remove());
  playhead(); showLive(); nowOn();
}
const width = (x) => clamp((20 * Math.log10(x + 1e-5) + 48) / 48, 0, 1);
function levels(m) {
  for (const [id, l, sq] of [...m.levels, ['master', ...m.master]]) {
    const i = document.querySelector(`[data-m="${id}"]`); if (i) { const v = Math.max(width(l), (i.v || 0) * 0.86); i.v = v; i.style.transform = `scaleX(${v})`; }
    if (id === track) { const g = $('gr'); if (g) g.style.transform = `scaleX(${clamp(sq / 18, 0, 1)})`; }
  }
}

// ---- Timeline editing
function choose(id) { if (track === id) return; track = id; if (T(id)) cmd('arm', { track: id }); document.querySelectorAll('.track, .bus').forEach((r) => r.classList.toggle('sel', r.dataset.id === id)); if (clip && C(clip)?.track !== id) { clip = null; if (clips.size < 2) clips.clear(); } drawer(); clipTools(); showLive(); }
function pickClip(id) { heads.clear(); if (clip !== id) picked.clear(); clip = id; clips = new Set(id ? [id] : []); sel = null; if (id) choose(C(id).track); marks(); drawer(); }
// Shows what is picked, without drawing the timeline again.
function marks() { document.querySelectorAll('.track').forEach((n) => n.classList.toggle('held', heads.has(n.dataset.id))); document.querySelectorAll('.clip').forEach((n) => n.classList.toggle('pick', clips.has(n.dataset.clip))); drawRange(); clipTools(); tellSelection(); }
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
  const add = e.shiftKey || e.ctrlKey || e.metaKey, edge = e.target.tagName === 'U';
  if (!add && !clips.has(c.id)) pickClip(c.id);
  const toggle = () => { clips.has(c.id) ? clips.delete(c.id) : clips.add(c.id); sel = null; picked.clear(); clip = clips.has(c.id) ? c.id : [...clips][0] || null; if (clip) choose(C(clip).track); marks(); drawer(); };
  if (e.shiftKey && !edge) return sweep(e, e.currentTarget.parentElement, song.tracks.indexOf(T(c.track)), toggle);
  const node = e.currentTarget, set = edge || !clips.has(c.id) ? [c] : [...clips].map(C), nodes = set.map((x) => document.querySelector(`[data-clip="${x.id}"]`)), row = (id) => song.tracks.findIndex((t) => t.id === id);
  const first = Math.min(...set.map((x) => x.start)), drums = (t) => t && kind(t).drums; let len = c.length, by = 0, rows = 0, dup = false;
  drag(e, (v, dx) => {
    if (edge) { len = Math.max(0.25, snapTo(c.length + dx / ppb, step(v))); node.style.width = `${len * ppb}px`; return; }
    by = Math.max(-first, snapTo(c.start + dx / ppb, step(v)) - c.start); dup = v.ctrlKey || v.metaKey;
    const over = trackAt(v.clientY), want = over < 0 ? rows : over - row(c.track);
    if (set.every((x) => { const to = song.tracks[row(x.track) + want]; return to && drums(to) === drums(T(x.track)); })) rows = want;
    const lanes = document.querySelectorAll('.track .lane');
    set.forEach((x, i) => { const n = nodes[i], lane = lanes[row(x.track) + rows]; n.style.left = `${(x.start + by) * ppb}px`; if (n.parentElement !== lane) lane.append(n); });
  }, (v, moved) => {
    if (!moved) {
      if (add) toggle(); else if (clips.size > 1) pickClip(c.id);
      return;
    }
    stale = true;
    if (edge) return cmd('update_clip', { clip: c.id, length: len });
    sel = null; if (by || rows) cmd('move_clips', { clips: set.map((x) => x.id), by, rows, copy: dup });
  });
}
// The track under a height on the screen, or -1.
function trackAt(y) { return [...document.querySelectorAll('.track')].findIndex((n) => { const r = n.getBoundingClientRect(); return y >= r.top && y < r.bottom; }); }
// The same, but a group's row counts as the track below it, and anything past the ends as the first or last.
function trackNear(y) { const i = [...document.querySelectorAll('.track')].findIndex((n) => { const r = n.getBoundingClientRect(); return r.height && y < r.bottom; }); return i < 0 ? song.tracks.length - 1 : i; }
// Dragging over empty timeline marks a stretch of bars on one or more tracks. With Shift it can start on a block. A plain click moves the cursor there.
function laneDown(e, t) { choose(t.id); pickClip(null); sweep(e, e.currentTarget, song.tracks.indexOf(t), (at) => { if (!live.playing) seekTo(Math.floor(at / bar() + 0.02) * bar()); }); }
// A group's lane marks all of its tracks at once.
function sweep(e, lane, row, click, all) {
  const from = beatAt(e, lane);
  drag(e, (v) => {
    const to = beatAt(v, lane), end = trackNear(v.clientY);
    markRange(Math.floor(Math.min(from, to) / bar() + 1e-6) * bar(), Math.ceil(Math.max(from, to) / bar() - 1e-6) * bar(), all || song.tracks.slice(Math.min(row, end), Math.max(row, end) + 1).map((x) => x.id));
  }, (v, moved) => { if (moved) tellSelection(); else click(from); });
}
function markRange(from, to, tracks) {
  sel = { from, to: Math.max(to, from + bar()), tracks }; clip = null; picked.clear();
  clips = new Set(song.clips.filter((c) => tracks.includes(c.track) && c.start > sel.from - 0.01 && c.start + c.length < sel.to + 0.01).map((c) => c.id)); marks();
}
function drawRange() {
  document.querySelectorAll('.range').forEach((n) => n.remove()); if (!sel) return;
  // Tracks folded away show it on their group.
  const rows = [...sel.tracks.map((id) => `.track[data-id="${id}"]`), ...song.groups.filter((g) => folded.has(g.id) && members(g).some((t) => sel.tracks.includes(t.id))).map((g) => `.bus[data-id="${g.id}"]`)];
  for (const r of rows) document.querySelector(`${r} .lane`)?.append(el('div', { className: 'range', style: { left: `${sel.from * ppb}px`, width: `${(sel.to - sel.from) * ppb}px` } }));
}
const barsOf = () => ({ from_bar: sel.from / bar() + 1, bars: (sel.to - sel.from) / bar(), tracks: sel.tracks });
function removePicked() { if (sel) cmd('clear_bars', barsOf()); else if (clips.size > 1) cmd('delete_clips', { clips: [...clips] }); else if (clip) cmd('delete_clip', { clip }); }
async function duplicate() {
  if (sel) { const b = barsOf(), len = sel.to - sel.from, busy = song.clips.some((c) => sel.tracks.includes(c.track) && c.start < sel.to + len - 0.01 && c.start + c.length > sel.to + 0.01); if (busy) return toast('There is already music right after these bars. Copy them, click where you want them, and paste.'); if (await cmd('copy_section', { ...b, to_bar: b.from_bar + b.bars })) { markRange(sel.to, sel.to + len, sel.tracks); } return; }
  if (clips.size > 1) { const set = [...clips].map(C), a = Math.min(...set.map((c) => c.start)), z = Math.max(...set.map((c) => c.start + c.length)); return cmd('move_clips', { clips: [...clips], by: Math.ceil((z - a) / bar() - 0.01) * bar(), copy: true }); }
  if (clip) cmd('duplicate_clip', { clip });
}
function blank(t, e) {
  const at = Math.floor((e.clientX - e.currentTarget.getBoundingClientRect().left) / ppb / bar()) * bar();
  cmd('write_clip', { track: t.id, start: at, bars: 4, notes: [], name: kind(t).label }).then((d) => { if (d) { pickClip(d.id); tab = 'notes'; render(); } });
}
const beatAt = (e, node) => Math.max(0, (e.clientX - node.getBoundingClientRect().left) / ppb);
function rulerDown(e) {
  if (e.button) return;
  const node = e.currentTarget, from = beatAt(e, node); let L = null;
  drag(e, (v) => { const a = snapTo(from, bar()), b = snapTo(beatAt(v, node), bar()); L = [Math.min(a, b), Math.max(a, b, Math.min(a, b) + bar())]; const br = node.querySelector('.brace'); br.style.left = `${L[0] * ppb}px`; br.style.width = `${(L[1] - L[0]) * ppb}px`; br.classList.add('on'); },
    (v, moved) => { if (moved && L) loopBars(...L); else seekTo(snapTo(from, step(v))); });
}
// Marking bars to repeat brings the cursor to them. Anywhere before them, the song plays into the loop.
function loopBars(start, end) { cmd('set_loop', { on: true, start, end }); if (!live.playing && (live.pos < start || live.pos >= end)) seekTo(start); }
function seekTo(to) { cmd('seek', { to }); if (!live.playing) { live.pos = to; playhead(); } }

// ---- Copy and paste. Paste lands at the cursor; if that has not moved since, right after the last one, so pasting again builds a row.
let board = null;
async function copyPicked(cut) {
  const c = clip && C(clip);
  if (tab === 'notes' && c && picked.size) {
    const notes = [...picked].map((i) => c.notes[i]), from = Math.floor(Math.min(...notes.map((n) => n.s)) + 0.02), end = Math.ceil(Math.max(...notes.map((n) => n.s + n.d)) - 0.02);
    board = { notes: notes.map((n) => ({ ...n, s: n.s - from })), clip, next: Math.max(end, from + 1), length: Math.max(end - from, 1), cursor: live.pos };
    if (cut) { const left = c.notes.filter((_, i) => !picked.has(i)); picked.clear(); saveNotes(c, left); }
    return toast(`${cut ? 'Cut' : 'Copied'} ${notes.length} note${notes.length === 1 ? '' : 's'}`);
  }
  if (sel) {
    const cutting = await post('/api/grab', { tracks: sel.tracks, from: sel.from, to: sel.to }); if (!cutting) return;
    if (!cutting.clips.length) return toast('Those bars are empty.');
    const b = barsOf(); board = { cutting, length: sel.to - sel.from, clear: sel.to - sel.from, next: cut ? sel.from : sel.to, cursor: live.pos };
    if (cut) cmd('clear_bars', b); return toast(`${cut ? 'Cut' : 'Copied'} ${b.bars === 1 ? `bar ${b.from_bar}` : `bars ${b.from_bar} to ${b.from_bar + b.bars - 1}`}`);
  }
  if (!clips.size) return toast('Click a block, or drag across some bars, then copy.');
  const set = [...clips].map((id) => structuredClone(C(id))), a = Math.min(...set.map((x) => x.start)), z = Math.max(...set.map((x) => x.start + x.length));
  board = { cutting: { clips: set.map((x) => ({ ...x, start: x.start - a })), curves: [] }, length: z - a, next: cut ? a : z, cursor: live.pos };
  if (cut) removePicked(); toast(`${cut ? 'Cut' : 'Copied'} ${set.length === 1 ? set[0].name : `${set.length} blocks`}`);
}
async function paste() {
  if (!board) return toast('Nothing copied yet.');
  const b = board, moved = !live.playing && Math.abs(live.pos - b.cursor) > 0.01;
  if (b.notes) {
    const c = clip && C(clip); if (tab !== 'notes' || !c) return toast('Open the block you want these notes in, then paste.');
    if (kind(T(c.track)).drums !== kind(T(C(b.clip)?.track) || T(c.track)).drums) return toast('Drum notes and pitched notes do not mix.');
    let at = c.id === b.clip ? b.next : 0; if (moved && live.pos >= c.start && live.pos < c.start + c.length) at = (live.pos - c.start) % c.loopLen;
    const add = b.notes.map((n) => ({ ...n, s: n.s + at })).filter((n) => n.s < c.loopLen - 1e-6);
    if (!add.length) return toast('No room left in this block. Click earlier in the ruler, then paste.');
    if (add.length < b.notes.length) toast(`Only ${add.length} of ${b.notes.length} notes fit before the end of this block.`);
    Object.assign(b, { clip: c.id, next: at + b.length, cursor: live.pos }); picked = new Set(add.map((_, i) => c.notes.length + i));
    return saveNotes(c, [...c.notes, ...add]);
  }
  // Music from one track goes to whichever track is selected now, if it is the same kind.
  const from = [...new Set(b.cutting.clips.map((c) => c.track))]; let { clips: cs, curves } = b.cutting;
  if (from.length === 1 && T(track) && track !== from[0]) {
    const drums = T(from[0]) ? kind(T(from[0])).drums : b.drums;
    if (kind(T(track)).drums === drums) { cs = cs.map((c) => ({ ...c, track })); curves = curves.map(([, c]) => [track, c]); }
  }
  if (cs.some((c) => !T(c.track))) return toast('The track this came from is gone. Select another track to paste it on.');
  const at = moved ? live.pos : b.next;
  if (await cmd('paste_clips', { cutting: { clips: cs, curves }, at, ...(b.clear ? { clear: b.clear } : {}) })) { Object.assign(b, { next: at + b.length, cursor: live.pos }); if (b.clear) markRange(at, at + b.length, [...new Set(cs.map((c) => c.track))]); }
}
function braceDown(e) {
  e.stopPropagation();
  const n = e.currentTarget, r = n.getBoundingClientRect(), L = song.loop, side = e.clientX - r.left < 9 ? -1 : r.right - e.clientX < 9 ? 1 : 0; let a = L.start, b = L.end;
  drag(e, (v, dx) => { const d = dx / ppb; if (side <= 0) a = Math.max(0, snapTo(L.start + d, bar())); if (side >= 0) b = snapTo(L.end + d, bar()); if (side < 0) a = Math.min(a, b - bar()); if (side > 0) b = Math.max(b, a + bar()); if (!side) b = a + L.end - L.start; n.style.left = `${a * ppb}px`; n.style.width = `${(b - a) * ppb}px`; },
    (v, moved) => cmd('set_loop', moved ? { on: true, start: a, end: b } : { on: !L.on }));
}
function zoom(f, at) { const sc = $('scroll'), x = at ?? (sc.clientWidth - HEAD) / 2, b = (sc.scrollLeft + x) / ppb; ppb = clamp(ppb * f, 4, 160); render(); sc.scrollLeft = b * ppb - x; }
function clipTools() {
  const c = clip && C(clip), n = $('tools'), many = clips.size > 1; n.hidden = heads.size < 2 && (!(c || sel || many) || !!tab);
  const b = (text, title, f) => el('button', { textContent: text, title, onclick: f });
  if (heads.size > 1) { n.replaceChildren(el('span', { textContent: `${heads.size} tracks` }), b('Group', 'Mix them together (Ctrl+G)', makeGroup)); return []; }
  if (sel || many) {
    const x = sel && barsOf(), last = sel && x.from_bar + x.bars - 1, names = sel?.tracks.map((t) => T(t).name), on = sel && (names.length === song.tracks.length && names.length > 1 ? 'every track' : names.length > 2 ? `${names.length} tracks` : names.join(' and '));
    const what = sel ? `${x.bars === 1 ? `Bar ${x.from_bar}` : `Bars ${x.from_bar} to ${last}`} on ${on}` : `${clips.size} blocks`;
    if (!tab) n.replaceChildren(el('span', { textContent: what }), ...(sel ? [b('Loop', 'Repeat these bars', () => loopBars(sel.from, sel.to))] : []), b('Duplicate', 'Ctrl+D', duplicate), ...(sel?.tracks.length > 1 ? [b('Group tracks', 'Mix these tracks together (Ctrl+G)', makeGroup)] : []), b('Copy', 'Ctrl+C', () => copyPicked(false)), b('Delete', 'Delete', removePicked),
      b('Ask your agent', 'Copy a request about just this', () => copy(sel ? `In Levalune, take the bars I selected (${x.from_bar} to ${last} on ${names.join(', ')}) and ` : `In Levalune, take the clips I selected (${[...clips].join(', ')}) and `)));
    if (!c) return [];
  }
  if (!c) return;
  const kids = [b('Edit notes', 'Open the note editor (double-click)', () => { tab = 'notes'; render(); }), b('Duplicate', 'Ctrl+D', () => cmd('duplicate_clip', { clip })), b('Split', 'Cut at the playhead (Ctrl+E)', split), b('Tidy timing', 'Snap every note to the nearest 16th', () => cmd('update_clip', { clip, quantize: 0.25 }))];
  if (c.takes?.length) kids.push(b('‹', 'Previous take', () => cmd('update_clip', { clip, take: (c.take + c.takes.length - 1) % c.takes.length })), el('span', { textContent: `Take ${c.take + 1} of ${c.takes.length}` }), b('›', 'Next take', () => cmd('update_clip', { clip, take: (c.take + 1) % c.takes.length })));
  if (!kind(T(c.track)).drums) kids.push(b('Build around this', 'Copy a request for your agent about this clip', () => copy(`In Levalune, write parts that accompany the clip "${c.name}" (${c.id}) on ${T(c.track).name}: `)));
  kids.push(b('Delete', 'Delete', () => cmd('delete_clip', { clip })));
  if (!tab && !sel && !many) n.replaceChildren(...kids);
  return kids.slice(1);
}
function split() { const c = C(clip); if (!c) return; const at = Math.round(live.pos * 4) / 4; if (at > c.start && at < c.start + c.length) cmd('split_clip', { clip, at }); else toast('Move the playhead inside the clip first, then split.'); }

// ---- Drawer: notes and sound
// What opens the drawer also closes it again.
const shown = () => $('drawer').hidden ? '' : `${tab} ${tab === 'notes' ? clip : track}`;
function openTab(name, id = track) { const again = shown() === `${name} ${name === 'notes' ? clip : id}`; if (!again) track = id; tab = again ? null : name; render(); }
function drawer() {
  const c = clip && C(clip), t = T(track), g = G(track), open = tab === 'notes' ? !!c : tab === 'sound' && (t || g || track === 'master');
  $('drawer').hidden = !open; $('whole')?.classList.toggle('on', shown() === 'sound master'); if (!open) return;
  for (const b of document.querySelectorAll('[data-tab]')) { b.classList.toggle('on', b.dataset.tab === tab); b.disabled = b.dataset.tab === 'notes' && !c; }
  $('what').textContent = tab === 'notes' ? `${c.name}, ${T(c.track).name}` : t ? t.name : g ? `${g.name}, ${members(g).length} tracks together` : 'Master';
  tab === 'notes' ? roll(c) : desk(t, g);
}
function rowsFor(t) { return kind(t).drums ? S.drums.map((d) => d.p).sort((a, b) => b - a) : Array.from({ length: 85 }, (_, i) => 108 - i); }
let rollFor = null;
function roll(c) {
  const t = T(c.track), rows = rowsFor(t), drums = kind(t).drums, old = $('roll'), keep = old && rollFor === c.id ? [old.scrollLeft, old.scrollTop] : null;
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
  mark(); const n = c.notes[i], r = nodes[i].getBoundingClientRect(), size = r.right - e.clientX < 7, set = [...picked], drums = kind(T(c.track)).drums; let out = null, said = n.p;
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
function desk(t, g) {
  const target = t || g || song.master, stamp = Date.now(), [name, who] = t ? ['update_track', { track: t.id }] : g ? ['update_group', { group: g.id }] : ['set_master', {}], send = (a, k) => slide(name, { ...who, ...a }, `${k}-${stamp}`);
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
    el('div', { style: { display: 'flex', gap: '6px', 'margin-bottom': '8px' } }, el('button', { textContent: `${kind(t).label} ▾`, title: 'Change instrument', onclick: (e) => instruments(e.currentTarget, (id) => cmd('update_track', { track: t.id, instrument: id })) }), el('button', { className: t.locked ? 'on' : '', textContent: t.locked ? 'Locked' : 'Lock', title: 'Keep agents from changing this track', onclick: () => cmd('update_track', { track: t.id, locked: !t.locked }) }), el('button', { textContent: 'Delete track', onclick: () => cmd('delete_track', { track: t.id }) })),
    knob('Volume', -60, 6, 0.5, t.volume, dB, (v) => send({ volume: v }, 'v'), -6), knob('Left / right', -1, 1, 0.02, t.pan, side, (v) => send({ pan: v }, 'p'), 0), knob('Reverb', 0, 1, 0.01, t.reverb, pct, (v) => send({ reverb: v }, 'r'), 0.12), knob('Echo', 0, 1, 0.01, t.delay, pct, (v) => send({ delay: v }, 'd'), 0),
    el('label', { className: 'knob' }, 'Group', el('select', { title: 'Mix this track together with others', onchange: async (e) => { const v = e.target.value; if (v === 'new') { const d = await cmd('group_tracks', { tracks: [t.id] }); if (d) { choose(d.id); render(); } } else cmd('update_track', { track: t.id, group: v }); } }, new Option('None', ''), ...song.groups.map((x) => new Option(x.name, x.id, false, x.id === t.group)), new Option('New group', 'new')))));
  if (t) {
    // Moving any of these turns the instrument into one of the track's own.
    const own = kind(t).recipe || {}, made = own.layers || [], make = (k) => (v) => slide('make_instrument', { track: t.id, [k]: v }, `made-${k}-${stamp}`), named = (l) => l.drums?.length ? l.drums.map((d) => d[0].toUpperCase() + d.slice(1).replace(/(tom|hat)$/, ' $1').trim()).join(', ') : l.synth ? 'Synth' : inst(l.sound).label;
    const layers = made.map((l) => ({ ...l })), layer = (i) => (v) => { layers[i].volume = v; slide('make_instrument', { track: t.id, layers }, `made-layers-${stamp}`); };
    parts.push(el('section', {}, el('h2', {}, 'Sound', el('button', { textContent: 'Save', title: 'Keep this sound in My instruments, for every project', onclick: async () => { const d = await cmd('save_instrument', { track: t.id }); if (d) toast(`${d.text.split('. ')[0]}.`); } })),
      ...(layers.length > 1 ? layers.map((l, i) => knob(named(l), -60, 12, 0.5, l.volume, dB, layer(i), made[i].volume)) : []),
      ...[['wobble', 'Wobble'], ['drive', 'Drive'], ['amp', 'Guitar amp'], ['crush', 'Grit'], ['noise', 'Hiss'], ['chorus', 'Chorus']].map(([k, n]) => knob(n, 0, 1, 0.01, own[k] || 0, pct, make(k), 0))));
  }
  if (g) parts.push(el('section', {}, el('h2', { textContent: 'Group' }), el('div', { style: { display: 'flex', gap: '6px', 'margin-bottom': '8px' } }, el('button', { textContent: 'Ungroup', title: 'Its tracks stay; the volume, EQ and compression here go', onclick: () => cmd('ungroup', { group: g.id }) })), knob('Volume', -60, 6, 0.5, g.volume, dB, (v) => send({ volume: v }, 'v'), 0), knob('Left / right', -1, 1, 0.02, g.pan || 0, side, (v) => send({ pan: v }, 'p'), 0)));
  else if (!t) parts.push(el('section', {}, el('h2', { textContent: 'Output' }), knob('Volume', -60, 6, 0.5, target.volume, dB, (v) => send({ volume: v }, 'v'), 0), knob('Left / right', -1, 1, 0.02, target.pan || 0, side, (v) => send({ pan: v }, 'p'), 0)));
  parts.push(el('section', {}, el('h2', {}, 'EQ', sw(eq.on, () => cmd(name, { ...who, eq: { on: !eq.on } }))), curve, knob('Low', -18, 18, 0.5, eq.low, dB, sEq('low'), 0), knob('Middle', -18, 18, 0.5, eq.mid, dB, sEq('mid'), 0), knob('Middle at', 100, 8000, 50, eq.midFreq, hz, sEq('midFreq'), 1000), knob('High', -18, 18, 0.5, eq.high, dB, sEq('high'), 0),
    // Cuts move in octaves, the way ears hear them.
    knob('Low cut', Math.log2(20), Math.log2(2000), 0.05, Math.log2(eq.lowCut), (x) => x < 4.35 ? 'Off' : hz(2 ** x), (x) => sEq('lowCut')(x < 4.35 ? 20 : Math.round(2 ** x)), Math.log2(20)), knob('High cut', Math.log2(200), Math.log2(20000), 0.05, Math.log2(eq.highCut), (x) => x > 14.25 ? 'Off' : hz(2 ** x), (x) => sEq('highCut')(x > 14.25 ? 20000 : Math.round(2 ** x)), Math.log2(20000))));
  parts.push(el('section', {}, el('h2', {}, 'Compression', sw(comp.on, () => cmd(name, { ...who, comp: { on: !comp.on } }))), el('div', { className: 'gr', title: 'How much it is turning down right now' }, el('i', { id: 'gr' })), knob('Starts at', -60, 0, 0.5, comp.threshold, dB, sC('threshold'), -20), knob('Amount', 1, 20, 0.1, comp.ratio, (x) => `${(+x).toFixed(1)}:1`, sC('ratio'), 3), knob('Attack', 0.001, 0.2, 0.001, comp.attack, ms, sC('attack'), 0.01), knob('Release', 0.02, 1, 0.01, comp.release, ms, sC('release'), 0.15), knob('Make up', 0, 18, 0.5, comp.makeup, dB, sC('makeup'), 0)));
  const moving = [...new Set((target.curves || []).map((c) => c.set))], at = (b) => +(b / bar() + 1).toFixed(2);
  const row = (name, where, remove) => el('div', { className: 'change' }, el('b', { textContent: name }), el('span', { textContent: where }), el('button', { textContent: 'Remove', onclick: remove }));
  const rows = moving.map((k) => row(KNOBS[k][0], target.curves.filter((c) => c.set === k).map((c) => `bars ${at(c.points[0][0])} to ${at(c.points.at(-1)[0])}`).join(', '), () => cmd('automate', { track: target.id || 'master', setting: k, points: '' })));
  if (!t && !g && song.tempo?.length) rows.push(row('Tempo', song.tempo.map((c) => `${c.bpm} at bar ${at(c.at)}`).join(', '), () => cmd('set_tempo', { changes: [] })));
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
  if ($('sure').open) return; // the question has its own keys
  if (e.key === 'Escape' && libraryOpen() && !$('menu').matches(':popover-open')) return library(false);
  if (e.key === 'Escape') { e.target.blur?.(); if (song && !typing(e) && !$('menu').matches(':popover-open')) pickClip(null); return; }
  if (typing(e) || !song) return;
  if (libraryOpen() && e.key !== ' ' && e.key !== 'Home') return; // the timeline is out of sight, so leave it alone
  const k = e.key.toLowerCase(), mod = e.ctrlKey || e.metaKey;
  if (mod && 'cx'.includes(k) && String(getSelection())) return; // text is selected: let the system copy that
  if (mod) { const f = { c: () => copyPicked(false), x: () => copyPicked(true), v: paste, z: () => cmd(e.shiftKey ? 'redo' : 'undo'), y: () => cmd('redo'), d: duplicate, g: makeGroup, e: split, a: () => { const c = C(clip); if (tab === 'notes' && c) { picked = new Set(c.notes.keys()); mark(); } else if (song.clips.length) markRange(0, Math.ceil(song.clips.reduce((m, x) => Math.max(m, x.start + x.length), 0) / bar() - 0.01) * bar(), song.tracks.map((t) => t.id)); } }[k]; if (f) { e.preventDefault(); if (!e.repeat || 'zyv'.includes(k)) f(); } return; }
  if (e.repeat) { if (k === ' ' || KEYS.includes(k)) e.preventDefault(); return; }
  if (k === ' ') { e.preventDefault(); toggle(); } else if (k === 'home') { e.preventDefault(); toStart(); } else if (k === 'r') record(); else if (k === 'h' && !settings.keys) hum(); else if (k === 'q') cmd('set_loop', { on: !song.loop.on });
  else if (settings.keys && (k === 'z' || k === 'x')) { octave = clamp(octave + (k === 'x' ? 1 : -1), 1, 7); buildKeys(); showLive(); }
  else if (k === 'delete' || k === 'backspace') { const c = C(clip); if (c && tab === 'notes' && picked.size) { const left = c.notes.filter((_, i) => !picked.has(i)); picked.clear(); saveNotes(c, left); } else removePicked(); }
  else if (settings.keys && KEYS.includes(k)) { e.preventDefault(); const i = KEYS.indexOf(k), d = T(S.armed) && kind(T(S.armed)).drums; if (d) { if (DRUMKEYS[i]) press(e.code, DRUMKEYS[i]); } else press(e.code, 12 * (octave + 1) + i); }
});
addEventListener('keyup', (e) => lift(e.code));
addEventListener('blur', () => [...downNow.keys()].forEach(lift));
// While the song plays, it carries on from the first bar.
function toStart() { if (live.recording) return; roaming = 0; seekTo(0); if (!live.playing) $('scroll').scrollLeft = 0; }
function toggle() { live.playing ? cmd('stop') : cmd('play'); }
function record() { if (live.recording) return cmd('stop'); if (!S.armed) return toast('Add an instrument first, then record.'); recStart = Math.floor(live.pos / bar() + 1e-6) * bar(); fresh = []; cmd('record'); }
// Hums go on the selected track, or on a new piano if that one is for drums.
async function hum() {
  if (live.recording) return cmd('stop');
  let t = T(S.armed); if (!t || kind(t).drums) { const d = await cmd('add_track', { instrument: 'piano', name: 'Hummed tune' }); if (!d) return; await cmd('arm', { track: d.id }); track = d.id; }
  recStart = Math.floor(live.pos / bar() + 1e-6) * bar(); fresh = [];
  if (await cmd('hum', { track: track && track !== 'master' && T(track) && !kind(T(track)).drums ? track : S.armed })) toast(settings.hum_song ? 'Hum along. Press Hum again when you are done.' : 'Hum along with the click. The song stays quiet so the microphone hears only you.');
}
function showVoice() {
  const on = live.recording && !!live.voice; $('hum').classList.toggle('on', on); if (!on) return showLive();
  const [p, level] = live.voice; $('live').replaceChildren(live.counting ? 'Get ready to hum ' : p ? 'Hearing ' : 'Listening ', p && !live.counting ? el('b', { textContent: p }) : '', el('span', { className: 'ear' }, el('i', { style: { transform: `scaleX(${level})` } })));
}
function showLive() {
  if (live.recording && live.voice) return;
  const t = T(S.armed); if (!t) { $('live').textContent = 'Add an instrument to play it.'; return; }
  const how = [S.inputs?.[0], settings.keys && 'keys A to K, Z and X change octave'].filter(Boolean).join(', or ');
  if (!how && !live.recording) { $('live').replaceChildren('Connect a MIDI keyboard to play ', el('b', { textContent: t.name })); return; }
  $('live').replaceChildren(live.recording ? (live.counting ? 'Get ready to play ' : 'Recording ') : 'Playing ', el('b', { textContent: t.name }), how ? `: ${how}` : '');
}
// Playing on the computer keyboard is a fallback, so it stays out of sight, and its letters do nothing, until asked for.
function showKeys() { $('keys').hidden = !settings.keys; $('piano').classList.toggle('on', settings.keys); $('piano').setAttribute('aria-pressed', settings.keys); if (!settings.keys) [...downNow.keys()].forEach(lift); if (song) showLive(); }
// "Headphones (My AirPods)" is better known by what is inside the brackets.
const plainName = (a) => a.bluetooth ? a.device.match(/\((.*)\)/)?.[1] || a.device : a.device.replace(/ \(.*/, '');
const settingsOpen = () => $('menu').matches(':popover-open') && !!$('menu').querySelector('.settings');
function showStatus() { const a = S.audio || {}; $('status').textContent = a.error ? `No sound: ${a.error}` : a.device ? `Sound: ${plainName(a)}, ${a.ms.toFixed(0)} ms` : 'Starting sound…'; $('status').title = a.device ? a.bluetooth ? `Playing through ${a.device}. Being wireless, it plays at least ${a.ms.toFixed(0)} ms late. Click to change.` : `Playing through ${a.device}, ${a.ms.toFixed(1)} ms from key to speaker. Click to change.` : 'Sound output'; }

// ---- Menus
// Pressing outside a menu closes it before the click arrives, so what was open is noted first. Then the button that opened a menu also closes it.
let from = null, pressed = null, menuWas = false;
const nameOf = (b) => b.id || b.textContent, openFrom = () => $('menu').matches(':popover-open') ? from : null;
document.addEventListener('pointerdown', () => { pressed = openFrom(); menuWas = $('menu').matches(':popover-open'); }, true);
document.addEventListener('click', (e) => { const b = e.target.closest?.('button'), was = e.detail ? pressed : openFrom(); pressed = null; if (b && was === nameOf(b) && !$('menu').contains(b)) { e.stopPropagation(); shut(); } else if (menuWas && e.detail && e.target.closest?.('.card')) e.stopPropagation(); menuWas = false; }, true); // closing a menu is not a click on the card below it
const unmark = () => document.querySelectorAll('button.open').forEach((b) => { b.classList.remove('open'); b.setAttribute('aria-expanded', false); });
$('menu').addEventListener('toggle', (e) => { if (e.newState === 'closed') unmark(); });
function menu(anchor, ...kids) { from = nameOf(anchor); unmark(); anchor.classList.add('open'); anchor.setAttribute('aria-expanded', true); $('menu').style.minWidth = ''; popUp(anchor.getBoundingClientRect(), kids.flat()); }
// Above or below what it belongs to, never over it, however long the list gets.
function popUp(r, kids) {
  const m = $('menu'); m.replaceChildren(...kids.filter(Boolean)); m.style.maxHeight = ''; m.showPopover();
  const b = m.getBoundingClientRect(), under = innerHeight - r.bottom - 12, over = r.top - 12, down = b.height <= under || under >= over;
  Object.assign(m.style, { left: `${clamp(r.left, 8, innerWidth - b.width - 8)}px`, top: down ? `${r.bottom + 4}px` : 'auto', bottom: down ? 'auto' : `${innerHeight - r.top + 4}px`, maxHeight: `${Math.min(innerHeight * 0.7, down ? under : over)}px` });
}
const shut = () => $('menu').hidePopover();
const item = (text, sub, f) => el('button', { onclick: () => { shut(); f(); } }, text, sub ? el('small', { textContent: sub }) : null);
function instruments(anchor, f) {
  const list = el('div'), find = el('input', { type: 'search', placeholder: `Search ${S.instruments.length} instruments`, 'aria-label': 'Search instruments', oninput: () => fill(find.value) }), row = (i, sub) => item(i.label, sub, () => f(i.id)), packs = [...new Set(S.instruments.map((i) => i.pack).filter(Boolean))];
  // Closed groups keep a few hundred names out of the way until somebody looks for them.
  const group = (name, all) => el('details', { name: 'family' }, el('summary', { textContent: name }), ...all.map((i) => row(i)));
  const fill = (q) => {
    const words = q.toLowerCase().split(/\s+/).filter(Boolean);
    if (words.length) { const hits = S.instruments.filter((i) => { const t = `${i.label} ${i.family || ''} ${i.about || ''} ${i.pack || ''}`.toLowerCase(); return words.every((w) => t.includes(w)); }).slice(0, 60); return list.replaceChildren(...(hits.length ? hits.map((i) => row(i, i.pack ? `Recorded, ${i.family}` : i.about.split(';')[0])) : [el('p', { textContent: 'Nothing by that name.' })])); }
    const mine = S.instruments.filter((i) => i.mine);
    list.replaceChildren(...(mine.length ? [el('h3', { textContent: 'My instruments' }), ...mine.map((i) => el('div', { className: 'version' }, row(i), el('button', { className: 'x', textContent: 'Remove', title: 'Projects that use it keep their own copy', onclick: async () => { if (await cmd('forget_instrument', { name: i.label })) instruments(anchor, f); } }))), el('h3', { textContent: 'Built in' })] : []), ...S.instruments.filter((i) => !i.pack && !i.mine).map((i) => row(i, i.about.split(';')[0])), ...packs.flatMap((p) => { const all = S.instruments.filter((i) => i.pack === p && (i.drums || i.id.split(':')[1] === '0')), fam = [...new Set(all.map((i) => i.family))]; return [el('h3', { textContent: `Recorded: ${p}` }), ...fam.map((n) => group(n, all.filter((i) => i.family === n)))]; }), el('h3', { textContent: 'More sounds' }), item('Add a sound pack', 'Any SoundFont file, ending in .sf2', () => $('pack').click()));
  };
  fill(''); menu(anchor, find, list); find.focus();
}
const day = (secs) => new Date(secs * 1000).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });
async function versionList(anchor) {
  const all = await fetch('/api/versions').then((r) => r.json()).catch(() => []), again = () => versionList(anchor);
  const name = el('input', { placeholder: `Version ${all.length + 1}`, maxLength: 60, 'aria-label': 'Name for this version', onkeydown: (e) => { if (e.key === 'Enter') save(); } });
  const save = async () => { if (await cmd('save_version', { name: name.value })) { toast('Saved. Keep going, and switch back whenever you like.'); again(); } };
  const row = (v) => el('div', { className: `version${v.current ? ' now' : ''}` },
    el('button', { onclick: async () => { const d = await cmd('open_version', { id: v.id }); if (d) { if (d.text.includes('kept as')) toast(d.text); again(); } } }, v.name, el('small', { textContent: `${v.current ? 'Open now. ' : ''}${v.by ? `${v.by}, ` : ''}${day(v.when)}` })),
    el('button', { className: 'x', textContent: '×', title: `Delete ${v.name}`, 'aria-label': `Delete ${v.name}`, onclick: (e) => { const b = e.currentTarget; if (b.dataset.sure) return cmd('delete_version', { id: v.id }).then(again); b.dataset.sure = 1; b.textContent = 'Delete for good?'; } }));
  menu(anchor, el('h3', { textContent: 'Save the project as it is now' }), el('div', { className: 'naming' }, name, el('button', { className: 'go', textContent: 'Save', onclick: save })), all.length ? el('h3', { textContent: 'Versions of this project' }) : el('p', { textContent: 'Save one before you try something new. Then you can switch between the two, even while the song plays.' }), all.map(row));
}
// ---- Projects: a card for each. A click opens and plays it with the grid still up; Open goes to its timeline.
let shelf = [], openFile = null;
const libraryOpen = () => !$('library').hidden;
const clock = (x) => `${Math.floor(Math.round(x) / 60)}:${String(Math.round(x) % 60).padStart(2, '0')}`;
async function library(on = !libraryOpen()) {
  $('library').hidden = !on; $('songs').classList.toggle('on', on); $('songs').setAttribute('aria-expanded', on);
  if (!on) return;
  $('seek').value = ''; await restock(); $('cards').querySelector('.now')?.scrollIntoView({ block: 'nearest' });
}
async function restock() { shelf = await fetch('/api/songs').then((r) => r.json()).catch(() => []); cards(); }
function cards() {
  const q = $('seek').value.trim().toLowerCase(), hits = shelf.filter((p) => p.title.toLowerCase().includes(q));
  $('cards').replaceChildren(...(hits.length ? hits.map(card) : [el('p', { textContent: shelf.length ? 'No project by that name.' : 'Nothing saved yet. Levalune saves a project by itself as soon as there is something in it.' })]));
  nowOn();
}
function card(p) {
  const facts = [p.secs ? clock(p.secs) : 'Empty', p.bpm && `${Math.round(p.bpm)} BPM`, p.key].filter(Boolean).join(', ');
  return el('article', { className: 'card', 'data-id': p.id, onclick: (e) => { if (e.detail < 2) sample(p); }, ondblclick: () => enter(p), oncontextmenu: (e) => options(p, e) },
    el('button', { className: 'art' }, picture(p), el('i', { className: 'at' }), el('span', { className: 'disc' })),
    el('b', { textContent: p.title, title: `${p.tracks} track${p.tracks === 1 ? '' : 's'}` }), el('small', { textContent: facts }), el('small', { textContent: day(p.when) }),
    el('button', { className: 'enter', textContent: 'Open', title: 'Open it on the timeline', onclick: (e) => { e.stopPropagation(); enter(p); }, ondblclick: (e) => e.stopPropagation() }));
}
// The whole song in small: a row for each track, a bar where it plays.
function picture(p) {
  const NS = 'http://www.w3.org/2000/svg', svg = document.createElementNS(NS, 'svg'), rows = (p.rows || []).filter((r) => r[1].length), n = Math.max(rows.length, 6);
  svg.setAttribute('viewBox', `0 0 ${p.end || 1} ${n}`); svg.setAttribute('preserveAspectRatio', 'none'); svg.setAttribute('aria-hidden', true);
  rows.forEach(([color, all], y) => { for (const [x, w] of all) { const r = document.createElementNS(NS, 'rect'); for (const [k, v] of Object.entries({ x, y: y + (n - rows.length) / 2 + 0.1, width: w * 0.995, height: 0.8, fill: color })) r.setAttribute(k, v); svg.append(r); } });
  return svg;
}
const load = async (p) => openFile === p.id || !!await cmd('open_song', { id: p.id });
async function sample(p) {
  if (live.recording) return toast('Stop recording first.');
  if (openFile === p.id && live.playing) return cmd('stop');
  if (await load(p) && p.secs) cmd('play', { from: 0 });
}
async function enter(p) { if (live.recording) return toast('Stop recording first.'); if (await load(p)) library(false); }
// What a right click on a card offers.
function options(p, e) {
  from = null; unmark();
  const on = openFile === p.id && live.playing, del = item('Delete…', '', () => bin(p)); del.classList.add('bad');
  // The keyboard's menu key has no place of its own, so the card's is used.
  const r = e.currentTarget.getBoundingClientRect(), [x, y] = e.clientX || e.clientY ? [e.clientX, e.clientY] : [r.left + 20, r.top + 20];
  $('menu').style.minWidth = '150px'; popUp(new DOMRect(x, y - 4, 0, 4), [item(on ? 'Stop' : 'Play', '', () => sample(p)), item('Open', '', () => enter(p)), del]);
}
// Asks before something that matters. Resolves to whether the user said yes.
function sure(head, text, yes) {
  const d = $('sure'), [h, t, b] = ['h2', 'p', '.bad'].map((q) => d.querySelector(q));
  h.textContent = head; t.textContent = text; b.textContent = yes; d.returnValue = ''; d.showModal();
  return new Promise((done) => d.addEventListener('close', () => done(d.returnValue === 'yes'), { once: true }));
}
async function bin(p) {
  if (live.recording) return toast('Stop recording first.');
  if (!await sure(`Delete “${p.title}”?`, 'It moves to the Recycle Bin, with its saved versions and undo steps.', 'Delete')) return;
  if (await cmd('delete_song', { id: p.id })) { toast(`Deleted ${p.title}.`); await restock(); }
}
// Marks the open project, and whether it plays.
function nowOn() {
  if (!libraryOpen() || !song) return;
  for (const c of $('cards').children) {
    const now = c.dataset.id === openFile, on = now && live.playing, b = c.querySelector('b'); if (!b) continue;
    c.classList.toggle('now', now); c.classList.toggle('playing', on); if (now) b.textContent = song.title;
    const a = c.querySelector('.art'); a.setAttribute('aria-label', `${on ? 'Stop' : 'Play'} ${b.textContent}`); a.title = on ? 'Stop' : 'Play';
  }
}
async function exportAs(what, more = {}) { if (what === 'wav') toast(more.parts ? 'Making the WAV files…' : 'Making the WAV…'); const r = await post('/api/export', { what, ...more, reveal: true }); if (r) toast(r.files > 1 ? `Saved ${r.files} files` : `Saved ${r.name}`); }
// What was chosen last time stays chosen until the window closes.
const wavAs = { range: 'song', parts: '', format: '48000/24', mono: '', loudness: '' };
function exportMenu(anchor) {
  const { start, end } = song.loop, at = (b) => +(b / bar() + 1).toFixed(2), bars = at(end) - at(start) > 1 ? `bars ${at(start)} to ${+(at(end) - 1).toFixed(2)}` : `bar ${at(start)}`;
  const pick = (label, k, opts, title) => el('label', { title }, label, el('select', { onchange: (e) => { wavAs[k] = e.target.value; } }, ...opts.map(([v, n]) => new Option(n, v, false, v === wavAs[k]))));
  // From bar 1 there is no intro, and without groups nothing to take apart by.
  if (!start && wavAs.range === 'intro_and_loop') wavAs.range = 'loop';
  if (!song.groups.length && wavAs.parts === 'groups') wavAs.parts = '';
  const save = () => { const [rate, bits] = wavAs.format.split('/').map(Number); shut(); exportAs('wav', { range: wavAs.range, rate, bits, mono: !!wavAs.mono, ...(wavAs.parts && { parts: [wavAs.parts] }), ...(wavAs.loudness && { loudness: +wavAs.loudness }) }); };
  menu(anchor, item('MIDI, all tracks', 'Drag the file into Ableton to get one track per part', () => exportAs('midi')), T(track) ? item(`MIDI, only ${T(track).name}`, '', () => exportAs('midi', { track })) : null, item('WAV of the mix', 'What you hear now, 24-bit', () => exportAs('wav')),
    el('h3', { textContent: 'WAV with options' }),
    pick('Save', 'range', [['song', 'The whole song'], ['loop', `A loop, ${bars}`], ...(start ? [['intro_and_loop', 'The intro, then the loop']] : [])], 'A loop repeats without a gap. Mark its bars above the timeline.'),
    pick('Files', 'parts', [['', 'One, the mix'], ...(song.groups.length ? [['groups', 'One for each group']] : []), ['tracks', 'One for each track']], 'The files line up, and together they are the mix.'),
    pick('Format', 'format', [['48000/24', '48 kHz, 24-bit'], ['48000/16', '48 kHz, 16-bit'], ['44100/24', '44.1 kHz, 24-bit'], ['44100/16', '44.1 kHz, 16-bit (CD)'], ['32000/16', '32 kHz, 16-bit (small)'], ['96000/24', '96 kHz, 24-bit']], '48 kHz, 24-bit suits most programs. CD and some games want other ones.'),
    pick('Channels', 'mono', [['', 'Stereo'], ['1', 'Mono']]), pick('Loudness', 'loudness', [['', 'As it is'], ['-14', 'Music online (-14)'], ['-16', 'Phones, podcasts (-16)'], ['-23', 'TV (-23)'], ['-11', 'Loud (-11)']], 'Turns the whole mix up or down to this level, in LUFS, without clipping.'),
    el('div', { className: 'naming' }, el('button', { className: 'go', textContent: 'Save WAV', onclick: save })));
}
async function settingsMenu(anchor) {
  const [devs, mics] = await Promise.all(['devices', 'microphones'].map((k) => fetch(`/api/${k}`).then((r) => r.json()).catch(() => []))), a = S.audio || {}, set = (k) => (e) => cmd('settings', { [k]: e.target.type === 'checkbox' ? e.target.checked : e.target.value });
  const pick = (label, k, opts, val, num) => el('label', {}, label, el('select', { onchange: (e) => cmd('settings', { [k]: e.target.value === '' ? null : num ? +e.target.value : e.target.value }) }, ...opts.map(([v, n]) => el('option', { value: v, textContent: n, selected: v === val }))));
  menu(anchor, el('h3', { className: 'settings', textContent: 'Recording' }), el('label', {}, 'Click while recording', el('input', { type: 'checkbox', checked: settings.metronome, onchange: set('metronome') })), pick('Count in', 'count_in', [[0, 'None'], [1, '1 bar'], [2, '2 bars']], settings.count_in, true), pick('Snap notes to', 'grid', [[0, 'Off, keep my timing'], [0.5, '8ths'], [0.25, '16ths'], [1 / 3, 'Triplets']], settings.grid, true),
    el('h3', { textContent: 'Humming' }), mics.length ? pick('Microphone', 'mic', [['', `Automatic (${mics.find((d) => d.best)?.name || 'none'})`], ...mics.map((d) => [d.id, d.name + (d.bluetooth ? ', phone quality' : '')])], settings.mic || '') : el('p', { textContent: 'No microphone found.' }), el('label', {}, 'Play the song while I hum (use headphones)', el('input', { type: 'checkbox', checked: settings.hum_song, onchange: set('hum_song') })),
    el('h3', { textContent: 'Sound output' }), pick('Play through', 'device', [['', 'Windows default'], ...devs.map((d) => [d.id, d.name])], settings.device || ''), el('label', {}, 'Let other apps play sound too', el('input', { type: 'checkbox', checked: settings.share_audio, onchange: set('share_audio') })),
    el('p', { textContent: a.bluetooth ? `Bluetooth headphones play at least ${a.ms.toFixed(0)} ms late, which no setting can change. For playing live, use wired headphones or speakers.` : a.device ? `Now ${a.ms.toFixed(1)} ms from key to device. Sharing the output with other apps adds about 35 ms.` : a.error || '' }), el('h3', { textContent: 'Connect an agent' }), el('p', { textContent: 'Run its command once. After that it can work in Levalune, even with the window closed.' }), ...ways());
}

// ---- Agents talk to Levalune from outside. The window only tells them what is selected, and tells people how to connect one.
async function copy(text, done = 'Copied. Paste it to your agent.') {
  try { await navigator.clipboard.writeText(text); }
  catch { const t = el('textarea', { value: text }); document.body.append(t); t.select(); document.execCommand('copy'); t.remove(); }
  toast(done);
}
function ways() {
  const exe = /\s/.test(S.cli) ? `"${S.cli}"` : S.cli, run = 'Copied. Run it in a terminal, then restart the agent.';
  return [['Claude Code', `claude mcp add --scope user levalune -- ${exe} mcp`, run], ['Codex', `codex mcp add levalune -- ${exe} mcp`, run], ['Any other agent, tell it', `Work on my music in Levalune by running the command ${exe}. Start with its "guide" and "help" commands.`]]
    .map(([name, text, done]) => el('div', { className: 'way' }, el('b', { textContent: name }), el('button', { textContent: 'Copy', onclick: () => copy(text, done) }), el('code', { textContent: text })));
}
let told = '';
function tellSelection() { const m = { track: track === 'master' ? null : track, clip, clips: sel ? [] : [...clips], range: sel ? [sel.from, sel.to] : null, tracks: sel ? sel.tracks : [] }, now = JSON.stringify(m); if (now !== told && ws?.readyState === 1) { told = now; wire({ t: 'select', ...m }); } }

// ---- Wiring
$('play').onclick = toggle; $('start').onclick = toStart; $('rec').onclick = record; $('hum').onclick = hum; $('versions').onclick = (e) => versionList(e.currentTarget); $('loop').onclick = () => cmd('set_loop', { on: !song.loop.on }); $('undo').onclick = () => cmd('undo'); $('redo').onclick = () => cmd('redo');
for (const [id, k, f] of [['title', 'title', String], ['bpm', 'bpm', Number], ['sig', 'time_signature', String]]) { $(id).addEventListener('change', (e) => cmd('set_song', { [k]: f(e.target.value) }).then(() => render())); $(id).addEventListener('keydown', (e) => { if (e.key === 'Enter') e.target.blur(); }); }
$('piano').onclick = () => { $('piano').blur(); cmd('settings', { keys: !settings.keys }); }; $('songs').onclick = () => library(); $('leave').onclick = () => library(false); $('seek').oninput = cards; $('fresh').onclick = async () => { if (live.recording) return toast('Stop recording first.'); if (await cmd('new_song')) library(false); }; $('setup').onclick = (e) => settingsMenu(e.currentTarget); $('status').onclick = (e) => settingsMenu(e.currentTarget);
$('export').onclick = (e) => exportMenu(e.currentTarget);
$('import').onclick = () => $('file').click();
const bring = async (f) => {
  if (f && /\.sf2$/i.test(f.name)) { toast(`Adding the sounds in ${f.name}…`); const r = await post(`/api/sounds?name=${encodeURIComponent(f.name)}`, f); if (r) toast(`${r.text.split('. ')[0]}. Find them under Add instrument.`); return; }
  if (f) { const r = await post('/api/import', await f.arrayBuffer()); if (r) toast(r.text); } };
$('pack').onchange = (e) => { bring(e.target.files[0]); e.target.value = ''; };
$('file').onchange = (e) => { bring(e.target.files[0]); e.target.value = ''; };
addEventListener('contextmenu', (e) => e.preventDefault()); addEventListener('dragover', (e) => e.preventDefault()); addEventListener('drop', (e) => { e.preventDefault(); bring(e.dataTransfer.files[0]); });
document.querySelectorAll('[data-tab]').forEach((b) => { b.onclick = () => openTab(b.dataset.tab); }); $('shut').onclick = () => { tab = null; render(); };
$('scroll').addEventListener('wheel', (e) => { if (e.ctrlKey) { e.preventDefault(); zoom(e.deltaY < 0 ? 1.15 : 1 / 1.15, e.clientX - $('scroll').getBoundingClientRect().left - HEAD); } }, { passive: false });
$('grid').addEventListener('pointerdown', (e) => { const lane = [...document.querySelectorAll('.lane')].at(-1); if (e.button || !lane || !['grid', 'add'].some((n) => e.target.id === n || e.target.className === n)) return; pickClip(null); sweep(e, lane, song.tracks.length - 1, () => {}); });
// The first click of a double-click already selects, so remember what the drawer showed before it.
let before = []; $('grid').addEventListener('pointerdown', () => { before = [before[1], shown()]; }, true);
$('grid').addEventListener('dblclick', (e) => { const r = e.target.closest('.head')?.closest('.track, .bus'); if (r && !e.target.closest('input, button')) { tab = before[0] === `sound ${r.dataset.id}` ? null : 'sound'; render(); } });
addEventListener('resize', render);
$('starters').append(...[['piano', 'Piano'], ['guitar', 'Guitar'], ['pad', 'Pad'], ['bass', 'Bass guitar'], ['kit808', '808 drums'], ['kitrock', 'Rock drums']].map(([id, n]) => el('button', { textContent: n, onclick: () => cmd('add_track', { instrument: id }) })), el('button', { textContent: 'More instruments', onclick: (e) => instruments(e.currentTarget, (id) => cmd('add_track', { instrument: id })) }), el('button', { textContent: 'Hum a tune', onclick: hum }), el('button', { textContent: 'Import MIDI', onclick: () => $('file').click() }));
buildKeys(); connect(); follow();
