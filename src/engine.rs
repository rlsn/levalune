//! The live engine: sequencer, mixer and recorder. It runs on the audio thread, so it never
//! allocates, locks or waits. Everything reaches it through lock-free queues.
use crate::MAX_TRACKS;
use crate::audio::{Render, Stats};
use crate::bank::{self, Bank};
use crate::change::{Curve, Knob, Tempo, value};
use crate::fx::*;
use crate::fonts;
use crate::instruments::{self, Instrument};
use crate::song::{Bend, Comp, Eq, Note, Song, Track};
use crate::recipe::{self, KIT_LAYERS, Recipe};
use crate::synth::{CHUNK, PLAIN, Patch, Shape, Voice, nearest_drum};
use crossbeam_queue::ArrayQueue;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// Enough for two hands on an instrument of several layers.
const VOICES: usize = 64;

/// The song boiled down to what playback needs.
pub struct Plan { pub tempo: Tempo, pub bar: f64, pub beat: f64, pub looping: Option<(f64, f64)>, pub end: f64, pub strips: Vec<Strip>, pub buses: Vec<Bus>, pub master: (f32, Eq, Comp, Vec<Curve>, f64) }
/// A group, which its tracks play into.
pub struct Bus { pub slot: usize, volume: f64, pan: f64, eq: Eq, comp: Comp, curves: Vec<Curve> }
pub struct Strip { pub slot: usize, bus: Option<usize>, sound: Sound, character: Character, on: bool, volume: f64, pan: f64, gain: [f32; 2], eq: Eq, comp: Comp, reverb: f32, delay: f32, curves: Vec<Curve>, notes: Vec<Note> }
/// What a track plays with: usually one sound, or a few played as one.
#[derive(Clone, Copy)]
pub struct Sound { parts: [Option<Part>; KIT_LAYERS], mono: bool }
impl Sound {
    fn of(t: &Track) -> (Sound, Character) {
        let Some(r) = t.recipe.as_deref().or_else(|| recipe::built_in(&t.instrument)) else { let mut parts = [None; KIT_LAYERS]; parts[0] = Some(Part::of(&t.instrument)); return (Sound { parts, mono: false }, Character::default()) };
        (Sound::layered(r), Character::of(r))
    }
    fn layered(r: &Recipe) -> Sound {
        let mut parts = [None; KIT_LAYERS];
        for (i, (slot, l)) in parts.iter_mut().zip(&r.layers).enumerate() {
            let mut p = Part::of(if l.synth.is_some() { "lead" } else { &l.sound });
            p.patch = l.synth.as_ref().map(|s| Patch::of(s, r.drums));
            p.keys = l.keys();
            // A drum's number says which drum it is, so a kit is tuned rather than moved.
            p.up = if r.drums && p.patch.is_none() { 0 } else { l.transpose.round() as i32 };
            let g = gains(true, l.volume, l.pan);
            p.shape = Shape { plain: false, layer: i as u8, gain: g, tune: (l.transpose - p.up as f64) as f32, attack: l.attack.map(|x| x as f32), release: l.release.map(|x| x as f32), low_cut: l.low_cut as f32, high_cut: l.high_cut as f32 };
            *slot = Some(p);
        }
        Sound { parts, mono: r.mono }
    }
}
/// One layer: a built-in instrument, a recorded one with its samples, or a synth made from scratch.
#[derive(Clone, Copy)]
struct Part { inst: &'static Instrument, preset: Option<&'static fonts::Preset>, patch: Option<Patch>, up: i32, shape: Shape,
    /// The drums it plays, one bit each. Pitched sounds play every key.
    keys: u128 }
impl Part {
    fn of(id: &str) -> Part {
        let part = |inst, preset| Part { inst, preset, patch: None, up: 0, shape: PLAIN, keys: !0 };
        let (inst, preset) = (instruments::instrument_or_missing(id), fonts::preset(id));
        // Without its pack, a recorded instrument falls back to the nearest built-in one.
        if preset.is_none() && fonts::is_pack_id(id) { let near = if inst.drums { "kitrock" } else { instruments::for_program(inst.gm) }; return part(instruments::instrument(near).unwrap(), None); }
        part(inst, preset)
    }
}
fn gains(on: bool, volume: f64, pan: f64) -> [f32; 2] {
    let g = if on && volume > -59.9 { db(volume as f32) } else { 0.0 };
    let a = (pan as f32 + 1.0) * std::f32::consts::FRAC_PI_4;
    [g * a.cos() * std::f32::consts::SQRT_2, g * a.sin() * std::f32::consts::SQRT_2]
}
/// Where a group or the whole mix sits between left and right now, and where it gets to in this chunk.
fn glide(side: &mut Option<f32>, pan: f64, curves: &[Curve], beat: f64) -> (f32, f32) {
    let goal = value(curves, Knob::Pan, beat).unwrap_or(pan) as f32;
    let was = side.unwrap_or(goal);
    let now = if (goal - was).abs() < 1e-4 { goal } else { was + (goal - was) * 0.3 };
    *side = Some(now);
    (was, now)
}
/// The EQ with any moving cut filters where they are right now.
fn eq_at(eq: &Eq, curves: &[Curve], beat: f64) -> Eq {
    let (low, high) = (value(curves, Knob::LowCut, beat), value(curves, Knob::HighCut, beat));
    let mut e = if eq.on || (low.is_none() && high.is_none()) { eq.clone() } else { Eq::default() };
    e.low_cut = low.unwrap_or(e.low_cut); e.high_cut = high.unwrap_or(e.high_cut);
    e
}

/// Gives each track a channel strip, and each group a bus, and keeps it there for as long as the track or group exists.
#[derive(Default)]
pub struct Slots(HashMap<String, usize>, HashMap<String, usize>);
/// Where the meters of the groups start, after those of the tracks and the master.
pub const BUSES: usize = MAX_TRACKS + 1;
fn seat(taken: &mut HashMap<String, usize>, id: &str) -> Option<usize> { let s = taken.get(id).copied().or_else(|| (0..MAX_TRACKS).find(|s| !taken.values().any(|v| v == s)))?; taken.insert(id.into(), s); Some(s) }
impl Slots {
    pub fn plan(&mut self, song: &Song) -> Plan {
        self.0.retain(|id, _| song.tracks.iter().any(|t| t.id == *id));
        self.1.retain(|id, _| song.groups.iter().any(|g| g.id == *id));
        // A line that runs to the end of the song stays where it stopped, so a fade-out does not come back in the last echoes.
        let hold = |c: &Vec<Curve>| -> Vec<Curve> { c.iter().cloned().map(|mut c| { if let Some(l) = c.points.last().copied().filter(|l| l.0 >= song.end() - 0.01) { c.points.push((1e9, l.1)); } c }).collect() };
        let strips = song.tracks.iter().filter_map(|t| {
            let (slot, group) = (seat(&mut self.0, &t.id)?, song.group(t));
            let bus = group.and_then(|g| seat(&mut self.1, &g.id));
            let on = song.heard(t);
            let (sound, character) = Sound::of(t);
            Some(Strip {
                slot, bus, sound, character, on, volume: t.volume, pan: t.pan, gain: gains(on, t.volume, t.pan), curves: hold(&t.curves),
                eq: t.eq.clone(), comp: t.comp.clone(), reverb: t.reverb as f32, delay: t.delay as f32, notes: song.track_notes(&t.id),
            })
        }).collect();
        let buses = song.groups.iter().filter_map(|g| Some(Bus { slot: *self.1.get(&g.id)?, volume: g.bus.volume, pan: g.bus.pan, eq: g.bus.eq.clone(), comp: g.bus.comp.clone(), curves: hold(&g.bus.curves) })).collect();
        Plan {
            tempo: song.tempo(), bar: song.bar(), beat: 4.0 / song.time_sig.1 as f64, looping: song.looping.on.then_some((song.looping.start, song.looping.end)), end: song.end(), strips, buses,
            // Tracks start at -6 dB to leave room for more; bring the finished mix back up. The limiter catches the rest.
            master: (db(song.master.volume as f32 + 5.0), song.master.eq.clone(), song.master.comp.clone(), hold(&song.master.curves), song.master.pan),
        }
    }
    pub fn slot(&self, id: &str) -> Option<usize> { self.0.get(id).copied() }
    /// Where a group's level is kept.
    pub fn meter(&self, group: &str) -> Option<usize> { self.1.get(group).map(|s| BUSES + s) }
}

pub enum Msg {
    Plan(Box<Plan>), Play(f64), Stop, Seek(f64),
    /// Starts at a beat after this many beats of clicks.
    Record(f64, f64),
    Metronome(bool), Live(Option<usize>),
    /// Plays none of the written notes, so a microphone hears only the singer and the click.
    Quiet(bool),
    On { p: u8, v: u8, at: Instant }, Off { p: u8, at: Instant }, Pedal { on: bool, at: Instant },
    Preview { slot: usize, p: u8, v: u8 },
}
/// A key going down or up. `beat` counts from the start of the recording and never wraps.
#[derive(Clone, Copy, Debug)]
pub struct Played { pub on: bool, pub p: u8, pub v: u8, pub beat: f64 }

pub struct Shared {
    pub inbox: ArrayQueue<Msg>, trash: ArrayQueue<Box<Plan>>, pub played: ArrayQueue<Played>,
    /// Which beat was being heard at which moment, noted all through a recording so a microphone can be lined up with the song.
    pub marks: ArrayQueue<(Instant, f64)>,
    pos: AtomicU64, pub playing: AtomicBool, pub recording: AtomicBool, pub counting: AtomicBool,
    levels: [AtomicU32; BUSES + MAX_TRACKS], pub squeeze: [AtomicU32; BUSES + MAX_TRACKS],
}
impl Default for Shared {
    fn default() -> Self {
        Shared {
            inbox: ArrayQueue::new(4096), trash: ArrayQueue::new(4096), played: ArrayQueue::new(65536), marks: ArrayQueue::new(1024), pos: AtomicU64::new(0), playing: AtomicBool::new(false),
            recording: AtomicBool::new(false), counting: AtomicBool::new(false), levels: std::array::from_fn(|_| AtomicU32::new(0)), squeeze: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }
}
impl Shared {
    pub fn send(&self, m: Msg) { while self.trash.pop().is_some() {} let _ = self.inbox.push(m); }
    pub fn position(&self) -> f64 { f64::from_bits(self.pos.load(Relaxed)) }
    /// Loudest sample since last asked.
    pub fn level(&self, slot: usize) -> f32 { f32::from_bits(self.levels[slot].swap(0, Relaxed)) }
    fn peak(&self, slot: usize, x: f32) { if x > f32::from_bits(self.levels[slot].load(Relaxed)) { self.levels[slot].store(x.to_bits(), Relaxed); } }
}

struct Channel { voices: [Voice; VOICES], character: CharacterFx, eq: EqFx, comp: CompFx, gain: [f32; 2], quiet: bool,
    /// Woken from silence, so its level is set at once instead of gliding: a glide would blunt the attack.
    woken: bool, cursor: usize }
impl Default for Channel { fn default() -> Self { Channel { voices: std::array::from_fn(|_| Voice::default()), character: CharacterFx::default(), eq: EqFx::default(), comp: CompFx::default(), gain: [0.0; 2], quiet: true, woken: false, cursor: 0 } } }

/// What a group needs to remember, and what its tracks played: the sound itself, and their shares for the reverb and the echoes.
#[derive(Default)]
struct BusFx { eq: [EqFx; 3], comp: CompFx, gain: Option<f32>, side: Option<f32>, bufs: [[[f32; 2]; CHUNK]; 3] }

#[derive(PartialEq, Clone, Copy)]
enum State { Stopped, Counting, Playing }

pub struct Engine {
    shared: Arc<Shared>, stats: Option<Arc<Stats>>, bank: Arc<Bank>, rate: f32,
    plan: Box<Plan>, channels: Box<[Channel]>, buses: Box<[BusFx]>, reverb: Reverb, delay: Delay, eq: EqFx, comp: CompFx, limiter: Limiter,
    state: State, recording: bool, pos: f64, taken: f64, metronome: bool, master: f32, side: Option<f32>, click: (f32, f32, f32),
    live: Option<usize>, held: [bool; 128], waiting: [bool; 128], pedal: bool, seed: u32, still: bool, marked: usize,
    /// For exports of one part: how the whole mix was turned down. `deaf` says that the note being started is not in that part.
    tape: Tape, deaf: bool,
}

/// A silent voice, or else the one that will be missed least.
fn free(voices: &[Voice]) -> usize { voices.iter().position(|v| !v.active()).unwrap_or_else(|| voices.iter().enumerate().max_by_key(|(_, v)| (v.released(), v.age)).map_or(0, |x| x.0)) }

impl Engine {
    pub fn new(shared: Arc<Shared>) -> Self {
        let rate = bank::RATE;
        Engine {
            shared, stats: None, bank: bank::get(), rate, plan: Box::new(Slots::default().plan(&Song::default())), channels: (0..MAX_TRACKS).map(|_| Channel::default()).collect(), buses: (0..MAX_TRACKS).map(|_| BusFx::default()).collect(),
            reverb: Reverb::new(rate), delay: Delay::new(rate), eq: EqFx::default(), comp: CompFx::default(), limiter: Limiter::default(),
            state: State::Stopped, recording: false, pos: 0.0, taken: 0.0, metronome: false, master: 0.0, side: None, click: (0.0, 0.0, 0.0), live: None, held: [false; 128], waiting: [false; 128], pedal: false, seed: 77, still: false, marked: 0, tape: Tape::Off, deaf: false,
        }
    }

    fn rewind(&mut self) { for s in &self.plan.strips { self.channels[s.slot].cursor = s.notes.partition_point(|n| n.s < self.pos - 1e-9); } }
    fn hush(&mut self) { for c in &mut self.channels { for v in &mut c.voices { if v.active() && !v.live { v.choke(); } } } }

    fn note(&mut self, slot: usize, sound: Sound, p: u8, v: u8, x: Option<Bend>, left: Option<i64>) {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let ch = &mut self.channels[slot];
        // A note nobody will hear still takes its random numbers, so the others get the same ones as in the mix.
        if !self.deaf { ch.woken |= ch.quiet; ch.quiet = false; }
        if sound.mono { for v in &mut ch.voices { if v.active() { v.choke(); } } }
        for part in sound.parts.iter().flatten() { self.part(slot, part, p, v, x, left); }
    }
    fn part(&mut self, slot: usize, part: &Part, key: u8, v: u8, x: Option<Bend>, left: Option<i64>) {
        if part.keys != !0 && part.keys >> nearest_drum(key) & 1 == 0 { return; }
        // Which drum it is comes from the key; how high a synth plays it does not.
        let struck = part.patch.is_some_and(|p| p.hit);
        let (shape, p) = (part.shape, if struck { 60 } else { key as i32 } + part.up);
        if !(0..=127).contains(&p) { return; }
        let (p, ch) = (p as u8, &mut self.channels[slot]);
        let same = |o: &Voice| o.active() && o.shape.layer == shape.layer;
        if let Some(preset) = part.preset {
            if self.deaf { return; }
            // One key may sound several recordings at once, such as a left and a right one.
            for (z, zone) in preset.zones.iter().enumerate().filter(|(_, z)| (z.keys.0..=z.keys.1).contains(&p) && (z.vels.0..=z.vels.1).contains(&v)) {
                if zone.group > 0 { for o in &mut ch.voices { if same(o) && o.group == zone.group && o.age > 0 { o.choke(); } } }
                let i = free(&ch.voices);
                ch.voices[i].start_recorded(preset, z, p, v, x, left);
                if !shape.plain { ch.voices[i].fit(key, shape); }
            }
            return;
        }
        let (inst, id) = (part.inst, if part.patch.is_some() { "" } else { part.inst.id });
        // A hat closes the one before it, whichever layer played that, but not what started together with it.
        if (struck || matches!(id, "kit808" | "kitrock")) && matches!(key, 42 | 44 | 46) { for v in &mut ch.voices { if v.is_hat() && (same(v) || v.age > 0) { v.choke(); } } }
        if id == "sub808" { for v in &mut ch.voices { if same(v) && !v.released() { v.choke(); } } }
        let i = free(&ch.voices);
        self.seed = self.seed.wrapping_add(shape.layer as u32 * 7919);
        if self.deaf { return; }
        ch.voices[i].start(inst, part.patch, p, v, x, left, self.rate, &self.bank, self.seed);
        if struck { ch.voices[i].key = key; }
        if !shape.plain { ch.voices[i].fit(key, shape); }
    }
    fn bpm(&self) -> f64 { self.plan.tempo.bpm(self.pos) }
    fn inst(&self, slot: usize) -> Option<Sound> { self.plan.strips.iter().find(|s| s.slot == slot).map(|s| s.sound) }

    /// The beat the player was hearing when they moved, not the one being computed now.
    fn heard(&self, at: Instant) -> f64 {
        let late = self.stats.as_ref().map_or(0.0, |s| s.latency_frames.load(Relaxed) as f64 / self.rate as f64);
        self.taken - (at.elapsed().as_secs_f64().min(0.5) + late) * self.bpm() / 60.0
    }
    fn log(&self, on: bool, p: u8, v: u8, at: Instant) { if self.recording { let _ = self.shared.played.push(Played { on, p, v, beat: self.heard(at) }); } }
    fn lift(&mut self, p: u8, at: Instant) {
        if let Some(s) = self.live { for v in &mut self.channels[s].voices { if v.live && v.key == p { v.release(); } } }
        self.log(false, p, 0, at);
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Plan(p) => {
                let old = std::mem::replace(&mut self.plan, p);
                for s in &old.strips { if !self.plan.strips.iter().any(|n| n.slot == s.slot) { for v in &mut self.channels[s.slot].voices { v.choke(); } } }
                for b in &old.buses { if !self.plan.buses.iter().any(|n| n.slot == b.slot) { self.buses[b.slot] = BusFx::default(); } }
                let _ = self.shared.trash.push(old);
                self.rewind();
            }
            Msg::Play(b) => { self.hush(); self.pos = b.max(0.0); self.state = State::Playing; self.recording = false; self.rewind(); }
            Msg::Stop => { self.hush(); self.state = State::Stopped; self.recording = false; }
            Msg::Seek(b) => { if self.state == State::Playing { self.hush(); } self.pos = b.max(0.0); self.rewind(); }
            Msg::Record(b, count) => {
                self.hush(); self.pos = b.max(0.0); self.taken = -count; self.recording = true;
                self.state = if count > 0.0 { State::Counting } else { State::Playing }; self.rewind();
            }
            Msg::Metronome(on) => self.metronome = on,
            Msg::Quiet(on) => self.still = on,
            Msg::Live(s) => { if let Some(o) = self.live { for v in &mut self.channels[o].voices { if v.live { v.release(); } } } self.live = s; }
            Msg::On { p, v, at } => if let Some((s, i)) = self.live.and_then(|s| Some((s, self.inst(s)?))) {
                let p = p.min(127);
                if self.held[p as usize] || self.waiting[p as usize] { self.lift(p, at); }
                self.held[p as usize] = true; self.waiting[p as usize] = false;
                self.note(s, i, p, v.max(1), None, None); self.log(true, p, v.max(1), at);
            }
            Msg::Off { p, at } => { let i = p.min(127) as usize; if self.held[i] { self.held[i] = false; if self.pedal { self.waiting[i] = true; } else { self.lift(p, at); } } }
            Msg::Pedal { on, at } => { self.pedal = on; if !on { for i in 0..128 { if std::mem::take(&mut self.waiting[i]) { self.lift(i as u8, at); } } } }
            Msg::Preview { slot, p, v } => if let Some(i) = self.inst(slot) { let left = (self.rate * 0.35) as i64; self.note(slot, i, p, v, None, Some(left)); }
        }
    }

    /// Starts every note between two beats.
    fn trigger(&mut self, to: f64) {
        for k in 0..self.plan.strips.len() {
            let slot = self.plan.strips[k].slot;
            self.deaf = self.tape.replays() && !self.plan.strips[k].on;
            while let Some(n) = self.plan.strips[k].notes.get(self.channels[slot].cursor).copied().filter(|n| n.s < to - 1e-9) {
                self.channels[slot].cursor += 1;
                if self.still { continue; }
                let left = self.plan.tempo.seconds(n.s, n.s + n.d) * self.rate as f64;
                self.note(slot, self.plan.strips[k].sound, n.p, n.v, n.x, Some(left as i64));
            }
        }
        self.deaf = false;
    }
    fn tick(&mut self, from: f64, to: f64) {
        let b = self.plan.beat;
        let k = ((from - 1e-9) / b).ceil();
        if k * b < to - 1e-9 { let accent = (k * b).rem_euclid(self.plan.bar) < 1e-6; self.click = (0.0, if accent { 1760.0 } else { 1175.0 }, if accent { 0.35 } else { 0.22 }); }
    }

    fn advance(&mut self, frames: usize) {
        let step = frames as f64 * self.bpm() / 60.0 / self.rate as f64;
        match self.state {
            State::Stopped => {}
            State::Counting => {
                self.tick(self.taken, (self.taken + step).min(0.0));
                self.taken += step;
                if self.taken >= 0.0 { self.state = State::Playing; if self.taken > 1e-9 { let extra = self.taken; self.taken = 0.0; self.play(extra); } }
            }
            State::Playing => self.play(step),
        }
    }
    fn play(&mut self, step: f64) {
        self.taken += step;
        let mut to = self.pos + step;
        if let Some((a, b)) = self.plan.looping.filter(|l| self.pos < l.1 && to >= l.1) {
            if self.metronome { self.tick(self.pos, b); }
            self.trigger(b);
            to = a + (to - b) % (b - a); self.pos = a; self.rewind();
        }
        if self.metronome { self.tick(self.pos, to); }
        self.trigger(to);
        self.pos = to;
        if !self.recording && self.plan.looping.is_none_or(|l| self.pos >= l.1) && self.pos > (self.plan.end / self.plan.bar).ceil() * self.plan.bar { self.state = State::Stopped; }
    }

    pub fn process(&mut self, out: &mut [f32]) {
        while let Some(m) = self.shared.inbox.pop() { self.handle(m); }
        // Ten marks a second are plenty: the beat moves evenly in between.
        self.marked += out.len() / 2;
        if self.recording && self.marked as f32 > self.rate * 0.1 { self.marked = 0; let now = Instant::now(); let _ = self.shared.marks.push((now, self.heard(now))); }
        for block in out.chunks_mut(CHUNK * 2) { self.chunk(block); }
        self.shared.pos.store(self.pos.to_bits(), Relaxed);
        self.shared.playing.store(self.state != State::Stopped, Relaxed);
        self.shared.counting.store(self.state == State::Counting, Relaxed);
        self.shared.recording.store(self.recording, Relaxed);
    }

    fn chunk(&mut self, out: &mut [f32]) {
        let n = out.len() / 2;
        self.advance(n);
        let (mut mix, mut rev, mut del) = ([[0f32; 2]; CHUNK], [[0f32; 2]; CHUNK], [[0f32; 2]; CHUNK]);
        for b in &self.plan.buses { self.buses[b.slot].bufs = Default::default(); }
        let bpm = self.plan.tempo.bpm(self.pos) as f32;
        for s in &self.plan.strips {
            let ch = &mut self.channels[s.slot];
            let at = |k| value(&s.curves, k, self.pos);
            let (mut goal, mut reverb, mut delay) = (s.gain, s.reverb, s.delay);
            if !s.curves.is_empty() {
                goal = gains(s.on, s.volume + at(Knob::Volume).unwrap_or(0.0), at(Knob::Pan).unwrap_or(s.pan));
                reverb = at(Knob::Reverb).map_or(reverb, |x| x as f32); delay = at(Knob::Delay).map_or(delay, |x| x as f32);
            }
            if ch.quiet { ch.gain = goal; continue; }
            if std::mem::take(&mut ch.woken) { ch.gain = goal; }
            // A few milliseconds of glide, so jumps do not click.
            let goal = [0, 1].map(|c| if (goal[c] - ch.gain[c]).abs() < 1e-5 { goal[c] } else { ch.gain[c] + (goal[c] - ch.gain[c]) * 0.3 });
            let mut buf = [[0f32; 2]; CHUNK];
            let buf = &mut buf[..n];
            let mut any = false;
            let wow = ch.character.wow(&s.character, n, self.rate);
            for v in &mut ch.voices { if v.active() { any = true; v.render(buf, self.rate, &self.bank, wow, bpm); } }
            ch.character.run(&s.character, any, self.rate, buf);
            if s.curves.is_empty() { ch.eq.run(&s.eq, self.rate, buf); } else { ch.eq.run(&eq_at(&s.eq, &s.curves, self.pos), self.rate, buf); }
            ch.comp.run(&s.comp, self.rate, buf);
            let (g0, mut peak) = (ch.gain, 0f32);
            let [dry, rev, del] = match s.bus { Some(b) => self.buses[b].bufs.each_mut(), None => [&mut mix, &mut rev, &mut del] };
            for (i, f) in buf.iter().enumerate() {
                let t = (i + 1) as f32 / n as f32;
                for c in 0..2 {
                    let x = f[c] * (g0[c] + (goal[c] - g0[c]) * t);
                    peak = peak.max(x.abs());
                    dry[i][c] += x;
                    rev[i][c] += x * reverb; del[i][c] += x * delay;
                }
            }
            ch.gain = goal;
            if !any && peak < 1e-6 { ch.quiet = true; }
            self.shared.peak(s.slot, peak);
            self.shared.squeeze[s.slot].store(ch.comp.reduction.to_bits(), Relaxed);
        }
        for b in &self.plan.buses {
            let fx = &mut self.buses[b.slot];
            // Reverb and echoes get the same treatment as the sound they come from, so the group changes as a whole.
            let eq = if b.curves.is_empty() { b.eq.clone() } else { eq_at(&b.eq, &b.curves, self.pos) };
            for (fx, buf) in fx.eq.iter_mut().zip(&mut fx.bufs) { fx.run(&eq, self.rate, &mut buf[..n]); }
            let (squeeze, step) = self.tape.compress(&mut fx.comp, &b.comp, self.rate, &mut fx.bufs[0][..n]);
            // The reverb and the echoes fill the room from the middle, wherever the sound comes from.
            let (from, at) = glide(&mut fx.side, b.pan, &b.curves, self.pos);
            lean(&mut fx.bufs[0][..n], from, at);
            let to = b.volume + value(&b.curves, Knob::Volume, self.pos).unwrap_or(0.0);
            let goal = if to > -59.9 { db(to as f32) } else { 0.0 };
            let was = fx.gain.unwrap_or(goal);
            let now = if (goal - was).abs() < 1e-5 { goal } else { was + (goal - was) * 0.3 };
            fx.gain = Some(now);
            let mut peak = 0f32;
            for i in 0..n {
                let g = was + (now - was) * (i + 1) as f32 / n as f32;
                let wet = g * (squeeze + step * (i + 1) as f32);
                for c in 0..2 {
                    let x = fx.bufs[0][i][c] * g;
                    peak = peak.max(x.abs());
                    mix[i][c] += x; rev[i][c] += fx.bufs[1][i][c] * wet; del[i][c] += fx.bufs[2][i][c] * wet;
                }
            }
            self.shared.peak(BUSES + b.slot, peak);
            self.shared.squeeze[BUSES + b.slot].store(fx.comp.reduction.to_bits(), Relaxed);
        }
        self.reverb.run(&rev[..n], &mut mix[..n]);
        self.delay.run(&del[..n], &mut mix[..n], (0.75 * 60.0 / self.plan.tempo.bpm(self.pos)) as f32 * self.rate);
        let mix = &mut mix[..n];
        let moving = &self.plan.master.3;
        if moving.is_empty() { self.eq.run(&self.plan.master.1, self.rate, mix); } else { self.eq.run(&eq_at(&self.plan.master.1, moving, self.pos), self.rate, mix); }
        self.tape.compress(&mut self.comp, &self.plan.master.2, self.rate, mix);
        let goal = self.plan.master.0 * db(value(moving, Knob::Volume, self.pos).unwrap_or(0.0) as f32);
        if self.master == 0.0 { self.master = goal; }
        let (from, to) = (self.master, if (goal - self.master).abs() < 1e-5 { goal } else { self.master + (goal - self.master) * 0.3 });
        for (i, f) in mix.iter_mut().enumerate() { let g = from + (to - from) * (i + 1) as f32 / n as f32; f[0] *= g; f[1] *= g; }
        self.master = to;
        let (from, at) = glide(&mut self.side, self.plan.master.4, moving, self.pos);
        lean(mix, from, at);
        if self.click.2 > 1e-4 { for f in mix.iter_mut() { self.click.0 = (self.click.0 + self.click.1 / self.rate).fract(); let x = (std::f32::consts::TAU * self.click.0).sin() * self.click.2; self.click.2 *= 0.9988; f[0] += x; f[1] += x; } }
        self.tape.limit(&mut self.limiter, self.rate, mix);
        let mut peak = 0f32;
        for (o, f) in out.chunks_exact_mut(2).zip(mix) { o.copy_from_slice(f); peak = peak.max(f[0].abs()).max(f[1].abs()); }
        self.shared.peak(MAX_TRACKS, peak);
        self.shared.squeeze[MAX_TRACKS].store((self.comp.reduction + self.limiter.reduction).to_bits(), Relaxed);
    }
}

impl Render for Engine {
    fn start(&mut self, rate: u32, stats: &Arc<Stats>) {
        // Tiny numbers in fading reverb tails are slow to compute; treat them as zero.
        #[cfg(target_arch = "x86_64")]
        #[allow(deprecated)]
        unsafe { use std::arch::x86_64::*; _mm_setcsr(_mm_getcsr() | 0x8040); }
        self.stats = Some(stats.clone());
        if rate as f32 != self.rate { self.rate = rate as f32; self.reverb = Reverb::new(self.rate); self.delay = Delay::new(self.rate); }
    }
    fn render(&mut self, out: &mut [f32]) { self.process(out); }
}

/// Plays the whole song faster than real time into memory, at 48 kHz.
pub fn bounce(song: &Song, tail: f32) -> Vec<f32> { bounce_part(song, 0.0, song.end(), tail) }
/// Renders from one beat to another, then lets the sound ring for `tail` seconds.
pub fn bounce_part(song: &Song, from: f64, to: f64, tail: f32) -> Vec<f32> {
    let mut song = song.clone();
    song.looping.on = false;
    render(&song, from, song.tempo().seconds(from, to.max(from)) + tail as f64, Tape::Off).0
}
/// Renders this many seconds from a beat on, going round the song's loop when it is on. Also gives back what was recorded.
pub fn render(song: &Song, from: f64, secs: f64, tape: Tape) -> (Vec<f32>, Vec<f32>) {
    let shared = Arc::new(Shared::default());
    let mut e = Engine::new(shared.clone());
    e.tape = tape;
    shared.send(Msg::Plan(Box::new(Slots::default().plan(song))));
    shared.send(Msg::Play(from));
    let mut out = vec![0f32; (secs * bank::RATE as f64) as usize * 2];
    for b in out.chunks_mut(512) { e.process(b); }
    (out, if let Tape::Record(t) = e.tape { t } else { vec![] })
}
/// What a listener would notice, as numbers: loudness in LUFS (BS.1770), peak in dBFS, and the level
/// of the lows (under 200 Hz), mids and highs (over 4 kHz) in dB.
pub struct Measure { pub lufs: f64, pub peak: f64, pub bands: [f64; 3] }
pub fn measure(samples: &[f32]) -> Measure {
    let rate = bank::RATE as f64;
    let hop = (rate * 0.1) as usize;
    let (mut hops, mut peak) = (vec![0f64; samples.len() / 2 / hop + 1], 0f64);
    for ch in 0..2 {
        let mut z = [[0f64; 2]; 2];
        for (n, f) in samples.chunks_exact(2).enumerate() {
            let x = f[ch] as f64;
            peak = peak.max(x.abs());
            let mut y = x;
            for (z, (b, a)) in z.iter_mut().zip([([1.53512485958697, -2.69169618940638, 1.19839281085285], [-1.69065929318241, 0.73248077421585]), ([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621])]) {
                let o = b[0] * y + z[0]; z[0] = b[1] * y - a[0] * o + z[1]; z[1] = b[2] * y - a[1] * o; y = o;
            }
            hops[n / hop] += y * y;
        }
    }
    let bands = [(20.0, 200.0), (200.0, 4000.0), (4000.0, 20000.0)].map(|(low_cut, high_cut)| {
        let (mut fx, eq) = (EqFx::default(), crate::song::Eq { low_cut, high_cut, ..Default::default() });
        let mut buf: Vec<[f32; 2]> = samples.chunks_exact(2).map(|f| [f[0], f[1]]).collect();
        fx.run(&eq, bank::RATE, &mut buf);
        buf.iter().map(|f| (f[0] * f[0] + f[1] * f[1]) as f64).sum::<f64>()
    });
    let db = |power: f64| 10.0 * power.max(1e-12).log10();
    let blocks: Vec<f64> = hops.windows(4).map(|w| w.iter().sum::<f64>() / (hop * 4) as f64).filter(|p| db(*p) - 0.691 > -70.0).collect();
    let mean = |v: &[f64]| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
    let gate = mean(&blocks) / 10.0;
    let loud: Vec<f64> = blocks.into_iter().filter(|p| *p > gate).collect();
    Measure { lufs: db(mean(&loud)) - 0.691, peak: 2.0 * db(peak), bands: bands.map(|b| db(b / (samples.len() / 2).max(1) as f64)) }
}
