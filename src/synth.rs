//! Voices: one sounding note each. They never allocate, so they are safe on the audio thread.
use crate::bank::{Bank, RATE, Rng, Sound, Zone, hz};
use crate::fonts::Preset;
use crate::instruments::Instrument;
use crate::recipe::{self, STEPS};
use crate::song::Bend;
use std::f32::consts::{PI, TAU};

/// The most frames a voice is asked for at once.
pub const CHUNK: usize = 32;
const SAWS: usize = 7;
/// The three places where a throat rings for each vowel: Hz, how narrow, how loud.
const VOWELS: [[[f32; 3]; 3]; 5] = [
    [[750.0, 5.0, 1.0], [1150.0, 7.0, 0.7], [2700.0, 9.0, 0.35]], // a
    [[480.0, 5.0, 1.0], [1800.0, 8.0, 0.6], [2500.0, 9.0, 0.4]], // e
    [[310.0, 5.0, 1.0], [2250.0, 9.0, 0.5], [3000.0, 9.0, 0.35]], // i
    [[450.0, 5.0, 1.0], [820.0, 7.0, 0.55], [2600.0, 9.0, 0.18]], // o
    [[330.0, 4.0, 1.0], [700.0, 7.0, 0.3], [2400.0, 9.0, 0.08]], // u
];

#[derive(Clone, Copy)]
pub struct Patch {
    /// `sine` sits at the note itself, `sub` an octave below.
    saws: usize, detune: f32, saw: f32, square: f32, sine: f32, sub: f32,
    a: f32, d: f32, s: f32, r: f32,
    cut: f32, sweep: f32, fall: f32, touch: f32, track: f32, q: f32,
    vibrato: f32, drift: f32, drive: f32, gain: f32,
    /// For blown instruments: how many octaves the tone opens as the note speaks, how many cents flat it starts, and the ring of the bell.
    rise: f32, scoop: f32, bell: f32,
    /// What only synths made from scratch have. `recipe::Synth` explains them.
    more: bool, width: f32, noise: f32, fm: f32, ratio: f32, fm_fall: f32, drop: f32, drop_time: f32,
    lfo: [f32; 2], hz: f32, beats: f32, vowel: [u8; STEPS], vowels: u8, arp: [i8; STEPS], steps: u8, arp_hz: f32,
    /// A drum of a kit: struck rather than held.
    pub hit: bool,
}
const BASE: Patch = Patch { saws: 1, detune: 0.0, saw: 1.0, square: 0.0, sine: 0.0, sub: 0.0, a: 0.004, d: 0.2, s: 0.8, r: 0.1, cut: 4000.0, sweep: 0.0, fall: 0.2, touch: 1.0, track: 0.4, q: 0.8, vibrato: 0.0, drift: 0.0, drive: 0.0, gain: 0.2, rise: 0.0, scoop: 0.0, bell: 0.0,
    more: false, width: 0.5, noise: 0.0, fm: 0.0, ratio: 2.0, fm_fall: 0.0, drop: 0.0, drop_time: 0.05, lfo: [0.0; 2], hz: 4.0, beats: 0.0, vowel: [0; STEPS], vowels: 0, arp: [0; STEPS], steps: 0, arp_hz: 30.0, hit: false };
const PAD: Patch = Patch { saws: 5, detune: 13.0, sub: 0.35, a: 0.45, d: 1.0, s: 0.85, r: 0.9, cut: 1150.0, sweep: 0.5, fall: 1.6, drift: 0.35, gain: 0.20, ..BASE };
const STRINGS: Patch = Patch { saws: 5, detune: 9.0, a: 0.13, d: 0.5, s: 0.9, r: 0.32, cut: 2700.0, vibrato: 7.0, q: 0.7, gain: 0.22, ..BASE };
const LEAD: Patch = Patch { saws: 2, detune: 7.0, square: 0.35, a: 0.004, d: 0.3, s: 0.8, r: 0.12, cut: 3200.0, sweep: 1.2, fall: 0.25, q: 1.3, vibrato: 11.0, gain: 0.17, ..BASE };
const TRUMPET: Patch = Patch { saws: 2, detune: 2.5, a: 0.018, d: 0.22, s: 0.8, r: 0.09, cut: 2600.0, sweep: 0.6, fall: 0.14, touch: 2.2, track: 0.45, q: 0.75, vibrato: 18.0, gain: 0.125, rise: 2.2, scoop: 55.0, bell: 2.2, ..BASE };
const PLUCK: Patch = Patch { saws: 3, detune: 8.0, a: 0.002, d: 0.42, s: 0.0, r: 0.2, cut: 900.0, sweep: 2.6, fall: 0.13, q: 1.4, gain: 0.36, ..BASE };
const SYNBASS: Patch = Patch { saws: 2, detune: 5.0, saw: 0.8, square: 0.4, sine: 0.9, a: 0.003, d: 0.35, s: 0.65, r: 0.07, cut: 320.0, sweep: 2.8, fall: 0.16, q: 1.7, track: 0.3, drive: 1.0, gain: 0.30, ..BASE };
impl Patch {
    /// `hit` makes it a drum of a kit.
    pub fn of(s: &recipe::Synth, hit: bool) -> Patch {
        let (saw, square, sine, sub) = (s.saw as f32, s.square as f32, s.sine as f32, s.sub as f32);
        // However many parts it has, it comes out about as loud as the others. Notes that die away need more.
        let noise = s.noise as f32;
        let power = (saw * saw + 0.5 * (square * square + sine * sine + sub * sub) + noise * noise).sqrt().max(0.25);
        let (mut vowel, mut arp) = ([0; STEPS], [0; STEPS]);
        for (v, c) in vowel.iter_mut().zip(s.vowel.chars()) { *v = "aeiou".find(c).unwrap_or(0) as u8; }
        for (a, x) in arp.iter_mut().zip(&s.arp) { *a = *x as i8; }
        Patch {
            more: true, hit, width: s.width as f32, noise, fm: 9.0 * (s.fm as f32).powf(1.5), ratio: s.fm_ratio as f32, fm_fall: s.fm_fall as f32, drop: s.drop as f32, drop_time: s.drop_time as f32, lfo: [s.lfo_filter as f32, s.lfo_volume as f32], hz: s.lfo_hz as f32, beats: s.lfo_beats as f32,
            vowel, vowels: s.vowel.len().min(STEPS) as u8, arp, steps: s.arp.len().min(STEPS) as u8, arp_hz: s.arp_hz as f32,
            saws: if saw > 0.0 { s.saws as usize } else { 0 }, detune: s.spread as f32, saw, square, sine, sub, d: s.decay as f32, s: s.sustain as f32, cut: s.cutoff as f32, sweep: s.sweep as f32, fall: s.fall as f32,
            q: 0.7 * 2f32.powf(s.resonance as f32 * 4.0), vibrato: s.vibrato as f32, drift: s.drift as f32, drive: if s.drive > 0.0 { 0.4 + 4.0 * s.drive as f32 } else { 0.0 }, gain: 0.23 / power * (1.0 + 0.6 * (1.0 - s.sustain as f32)) * if s.fm > 0.0 { 0.6 } else { 1.0 }, ..BASE
        }
    }
}

/// What a layered instrument does to each note of one layer, on top of the sound itself.
#[derive(Clone, Copy)]
pub struct Shape { pub plain: bool, pub layer: u8, pub gain: [f32; 2], pub tune: f32, pub attack: Option<f32>, pub release: Option<f32>, pub low_cut: f32, pub high_cut: f32 }
pub const PLAIN: Shape = Shape { plain: true, layer: 0, gain: [1.0; 2], tune: 0.0, attack: None, release: None, low_cut: 20.0, high_cut: 20000.0 };

#[derive(Clone, Copy, PartialEq)]
enum Kind { Off, Sampled(u8), Drum(u8), Patch, Organ, Epiano, Sub, Recorded }

#[derive(Clone)]
pub struct Voice {
    kind: Kind,
    pitch: u8,
    /// The key that started it, which a layer may have moved.
    pub key: u8,
    /// Set while a finger holds the key; such notes ignore `left`.
    pub live: bool,
    /// Samples until the note is let go.
    left: i64,
    released: bool, choke: bool, pub age: u64,
    vel: f32, amp: f32, env: f32, rel: f32,
    zone: usize, pos: f64, step: f64,
    ph: [f32; SAWS + 2], low: f64, lfo: f32, z: [[f32; 2]; 2], horn: [[f32; 2]; 2], bend: Option<Bend>,
    preset: Option<&'static Preset>, let_go: f32,
    /// Voices of one group cut each other off, like open and closed hats.
    pub group: u16,
    patch: Patch, pub shape: Shape, cuts: [[[f32; 2]; 2]; 2],
    /// The repeating movement and the wave that bends the sine: how far round each is. Then the throat's filters, how loud the movement left it, and the next random number.
    turn: f32, second: f64, throat: [[[f32; 2]; 2]; 3], dip: f32, grain: u32,
}

/// Semitones away from the written pitch, given how long the note has sounded and how long it has left.
pub fn slide(b: &Bend, since: f32, left: f32) -> f32 {
    let ease = |x: f32| { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) };
    let whole = since + left;
    let (start, end) = ((whole * 0.4).clamp(0.001, 0.14), (whole * 0.5).clamp(0.001, 0.32));
    b.from * (1.0 - ease(since / start)) + b.to * ease(1.0 - left / end)
}

impl Default for Voice {
    fn default() -> Self { Voice { kind: Kind::Off, pitch: 0, key: 0, live: false, left: 0, released: false, choke: false, age: 0, vel: 0.0, amp: 0.0, env: 0.0, rel: 1.0, zone: 0, pos: 0.0, step: 0.0, ph: [0.0; SAWS + 2], low: 0.0, lfo: 0.0, z: [[0.0; 2]; 2], horn: [[0.0; 2]; 2], bend: None, preset: None, let_go: 0.0, group: 0, patch: BASE, shape: PLAIN, cuts: [[[0.0; 2]; 2]; 2], turn: 0.0, second: 0.0, throat: [[[0.0; 2]; 2]; 3], dip: 1.0, grain: 1 } }
}

fn blep(t: f32, dt: f32) -> f32 {
    if t < dt { let x = t / dt; x + x - x * x - 1.0 } else if t > 1.0 - dt { let x = (t - 1.0) / dt; x * x + x + x + 1.0 } else { 0.0 }
}
fn saw(ph: &mut f32, dt: f32) -> f32 { *ph += dt; if *ph >= 1.0 { *ph -= 1.0; } 2.0 * *ph - 1.0 - blep(*ph, dt) }
fn read(s: &Sound, pos: f64) -> [f32; 2] {
    let i = pos as usize; let f = (pos - i as f64) as f32;
    let (a, b) = (s[i], s[i + 1]);
    [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
}

impl Voice {
    pub fn active(&self) -> bool { self.kind != Kind::Off }
    pub fn released(&self) -> bool { self.released }
    fn struck(&self) -> bool { matches!(self.kind, Kind::Drum(_)) || (self.kind == Kind::Patch && self.patch.hit) }
    pub fn is_hat(&self) -> bool { self.struck() && self.key == 46 }

    /// Starts a built-in sound, or a synth made from scratch when there is a `patch`.
    pub fn start(&mut self, inst: &Instrument, patch: Option<Patch>, pitch: u8, vel: u8, bend: Option<Bend>, left: Option<i64>, rate: f32, bank: &Bank, seed: u32) {
        let mut r = Rng(seed | 1);
        *self = Voice { pitch, key: pitch, bend, live: left.is_none(), left: left.unwrap_or(i64::MAX), vel: vel as f32 / 127.0, ..Voice::default() };
        for p in &mut self.ph[..7] { *p = r.next(); }
        self.lfo = r.next();
        for p in &mut self.ph[7..] { *p = r.next(); }
        self.grain = r.0;
        let v = self.vel;
        let shaped = 0.12 + 0.88 * v.powf(1.6);
        let ratio = (RATE / rate) as f64;
        let mut sampled = |k: u8, zones: &[Zone]| {
            self.zone = zones.iter().enumerate().min_by_key(|(_, z)| z.root.abs_diff(pitch)).map_or(0, |z| z.0);
            self.step = 2f64.powf((pitch as f64 - zones[self.zone].root as f64) / 12.0) * ratio;
            self.kind = Kind::Sampled(k);
        };
        self.amp = shaped;
        if let Some(p) = patch {
            self.sing(p);
            // A drum rings out however short its note is.
            if p.hit { self.live = false; self.left = i64::MAX; self.patch.a = 0.001; }
            return;
        }
        match inst.id {
            "piano" => { sampled(0, &bank.piano); self.amp *= 0.80; self.rel = 0.10; }
            "guitar" => { sampled(1, &bank.guitar); self.amp *= 0.78; self.rel = 0.09; }
            "bass" => { sampled(2, &bank.bass); self.amp *= 0.52; self.rel = 0.06; }
            "epiano" => { self.kind = Kind::Epiano; self.amp *= 0.22; self.rel = 0.12; self.ph = [0.0; SAWS + 2]; }
            "organ" => { self.kind = Kind::Organ; self.amp = 0.085 * (0.6 + 0.4 * v); self.rel = 0.03; }
            "sub808" => { self.kind = Kind::Sub; self.amp *= 0.50; self.rel = 0.08; self.ph = [0.0; SAWS + 2]; }
            id @ ("kit808" | "kitrock") => {
                let k = (id == "kitrock") as u8;
                match bank.kits[k as usize].iter().position(|d| d.0 == nearest_drum(pitch)) { Some(z) => { self.zone = z; self.kind = Kind::Drum(k); } None => return }
                self.step = ratio; self.amp = 0.8 * v.powf(1.4); self.rel = 0.02; self.live = false; self.left = i64::MAX;
            }
            id => self.sing(match id { "pad" => PAD, "strings" => STRINGS, "lead" => LEAD, "pluck" => PLUCK, "trumpet" => TRUMPET, _ => SYNBASS }),
        }
    }
    fn sing(&mut self, p: Patch) { self.kind = Kind::Patch; self.patch = p; self.amp *= p.gain; self.rel = p.r; }
    /// Makes the note just started part of a layered instrument.
    pub fn fit(&mut self, key: u8, mut s: Shape) {
        self.key = key;
        // Synths open as slowly as asked by themselves; recordings get faded in on top.
        if self.kind == Kind::Patch && let Some(a) = s.attack.take() { self.patch.a = a.max(0.001); }
        // Recordings count their release down to silence, the others to where it stops being noticed.
        if let Some(r) = s.release && !self.struck() { self.rel = if self.kind == Kind::Recorded { r * 4.6 } else { r }; }
        self.shape = s;
    }
    /// Plays one recording of a sound pack.
    pub fn start_recorded(&mut self, preset: &'static Preset, zone: usize, pitch: u8, vel: u8, bend: Option<Bend>, left: Option<i64>) {
        let z = &preset.zones[zone];
        // Drums ring out however short the note is.
        let (live, left) = if preset.drums && z.looping.is_none() { (false, i64::MAX) } else { (left.is_none(), left.unwrap_or(i64::MAX)) };
        *self = Voice { kind: Kind::Recorded, pitch, key: pitch, live, left, bend, vel: vel as f32 / 127.0, amp: 1.0, rel: z.amp.release, zone, preset: Some(preset), pos: z.start as f64, group: z.group, ..Voice::default() };
        self.step = z.rate as f64;
    }
    pub fn release(&mut self) { if !self.struck() { self.released = true; self.live = false; } }
    /// Fast fade, for stopping and for a closed hat cutting an open one.
    pub fn choke(&mut self) { self.choke = true; self.released = true; self.live = false; }

    /// Adds the voice to `out`, at most `CHUNK` frames. `wow` is how far the whole instrument is off pitch right now, in semitones, and `bpm` the song's speed.
    pub fn render(&mut self, out: &mut [[f32; 2]], rate: f32, bank: &Bank, wow: f32, bpm: f32) {
        if self.shape.plain || self.kind == Kind::Off { return self.sound(out, rate, bank, wow, bpm); }
        let (mut buf, s, t) = ([[0f32; 2]; CHUNK], self.shape, self.age as f32 / rate);
        let buf = &mut buf[..out.len()];
        self.sound(buf, rate, bank, wow + s.tune, bpm);
        for (k, (f, on)) in [(s.low_cut, s.low_cut > 20.5), (s.high_cut, s.high_cut < 19990.0)].into_iter().enumerate() {
            if !on { continue; }
            let g = (PI * f.min(rate * 0.45) / rate).tan(); let a1 = 1.0 / (1.0 + g * (g + 1.4142));
            for f in buf.iter_mut() { for c in 0..2 {
                let z = &mut self.cuts[k][c];
                let v3 = f[c] - z[1]; let v1 = a1 * z[0] + g * a1 * v3; let v2 = z[1] + g * v1;
                z[0] = 2.0 * v1 - z[0]; z[1] = 2.0 * v2 - z[1];
                f[c] = if k == 0 { f[c] - 1.4142 * v1 - v2 } else { v2 };
            } }
        }
        let fade = s.attack.filter(|a| t < *a);
        for (i, (o, f)) in out.iter_mut().zip(buf).enumerate() {
            let g = fade.map_or(1.0, |a| ((t + i as f32 / rate) / a).min(1.0));
            o[0] += f[0] * s.gain[0] * g; o[1] += f[1] * s.gain[1] * g;
        }
    }
    fn sound(&mut self, out: &mut [[f32; 2]], rate: f32, bank: &Bank, off: f32, bpm: f32) {
        if self.kind == Kind::Off { return; }
        let n = out.len();
        if !self.live && !self.released { self.left -= n as i64; if self.left <= 0 { self.release(); } }
        if self.released && self.let_go == 0.0 { self.let_go = self.age as f32 / rate + 1e-9; }
        let g1 = if self.released && (self.kind != Kind::Recorded || self.choke) { (-(n as f32) / (rate * if self.choke { 0.006 } else { self.rel } * 0.4)).exp() } else { 1.0 };
        let start = self.amp;
        self.amp *= g1;
        let dv = (self.amp - start) / n as f32;
        let t = self.age as f32 / rate;
        self.age += n as u64;
        let mut bend = off;
        if let Some(b) = &self.bend {
            bend += slide(b, t, self.left.clamp(0, 1 << 40) as f32 / rate);
            // The synths have vibrato of their own to replace; the rest get it here.
            if let (Some(v), false) = (b.vib, matches!(self.kind, Kind::Patch | Kind::Recorded)) { bend += v / 100.0 * ((t - 0.15) * 4.0).clamp(0.0, 1.0) * (TAU * 5.5 * t).sin(); }
        }
        let pitch = self.pitch as f32 + bend;
        let step = if bend == 0.0 { self.step } else { self.step * 2f64.powf(bend as f64 / 12.0) };
        match self.kind {
            Kind::Off => {}
            Kind::Sampled(k) => {
                let z = &[&bank.piano, &bank.guitar, &bank.bass][k as usize][self.zone];
                let hard = ((self.vel - 0.3) / 0.6).clamp(0.0, 1.0);
                let end = z.soft.len().min(z.hard.len()) as f64 - 2.0;
                let mut g = start;
                for o in out.iter_mut() {
                    if self.pos >= end { self.kind = Kind::Off; return; }
                    let (a, b) = (read(&z.soft, self.pos), read(&z.hard, self.pos));
                    for c in 0..2 { o[c] += (a[c] + (b[c] - a[c]) * hard) * g; }
                    g += dv; self.pos += step;
                }
            }
            Kind::Drum(k) => {
                let s = &bank.kits[k as usize][self.zone].1;
                // Slides are for pitched notes; only the instrument's own tuning moves a drum.
                let step = if off == 0.0 { self.step } else { self.step * 2f64.powf(off as f64 / 12.0) };
                let mut g = start;
                for o in out.iter_mut() {
                    if self.pos >= s.len() as f64 - 2.0 { self.kind = Kind::Off; return; }
                    let x = read(s, self.pos);
                    // Softer hits are duller as well as quieter.
                    for c in 0..2 { self.z[c][0] += (0.25 + 0.75 * self.vel) * (x[c] - self.z[c][0]); o[c] += self.z[c][0] * g; }
                    g += dv; self.pos += step;
                }
            }
            Kind::Organ => {
                let dt = hz(pitch) * 0.5 / rate;
                let mut g = start;
                self.lfo = (self.lfo + 6.1 * n as f32 / rate).fract();
                let w = (TAU * self.lfo).sin() * 0.14;
                let perc = (-t * 9.0).exp() * 0.8;
                for (i, o) in out.iter_mut().enumerate() {
                    self.ph[0] = (self.ph[0] + dt).fract();
                    let s = |k: f32| (TAU * self.ph[0] * k).sin();
                    let hi = if dt * 16.0 < 0.45 { s(8.0) * 0.35 + s(12.0) * 0.12 + s(16.0) * 0.15 } else { 0.0 };
                    let x = s(1.0) * 0.8 + s(2.0) + s(3.0) * 0.75 + s(4.0) * 0.5 + s(6.0) * (0.2 + perc) + hi;
                    let x = (x * 0.55).tanh() * 1.8 * ((t + i as f32 / rate) * 350.0).min(1.0) * g;
                    o[0] += x * (1.0 + w); o[1] += x * (1.0 - w); g += dv;
                }
            }
            Kind::Epiano => {
                let f = hz(pitch) / rate;
                let mut g = start;
                self.lfo = (self.lfo + 4.6 * n as f32 / rate).fract();
                let w = (TAU * self.lfo).sin() * 0.22;
                let key = (self.pitch as f32 - 60.0) / 36.0;
                let body = (-t * (0.55 + key.max(-0.6) * 0.5).max(0.2)).exp();
                let index = (0.35 + 1.9 * self.vel * self.vel) * (0.35 + 0.65 * (-t * 3.5).exp()) * (1.0 - key * 0.45).max(0.2);
                let tine = (-t * 14.0).exp() * 0.22 * self.vel * if f * 14.0 < 0.45 { 1.0 } else { 0.0 };
                for (i, o) in out.iter_mut().enumerate() {
                    for (p, k) in self.ph.iter_mut().zip([1.0, 1.0014, 14.0]) { *p = (*p + f * k).fract(); }
                    let m = (TAU * self.ph[1]).sin() * index;
                    let x = ((TAU * self.ph[0] + m).sin() + (TAU * self.ph[2]).sin() * tine) * body * ((t + i as f32 / rate) * 700.0).min(1.0) * g;
                    o[0] += x * (1.0 + w); o[1] += x * (1.0 - w); g += dv;
                }
                if body < 1e-4 { self.kind = Kind::Off; }
            }
            Kind::Sub => {
                let f = hz(pitch);
                let mut g = start;
                for (i, o) in out.iter_mut().enumerate() {
                    let t = t + i as f32 / rate;
                    self.ph[0] = (self.ph[0] + f * (1.0 + 3.0 * (-t * 70.0).exp()) / rate).fract();
                    let e = (-t * 0.9).exp() * (t * 900.0).min(1.0);
                    let x = (TAU * self.ph[0]).sin() * e;
                    let x = ((x * 2.4).tanh() * 0.75 + (x * x * x) * 0.2) * g;
                    o[0] += x; o[1] += x; g += dv;
                }
            }
            Kind::Recorded => self.recorded(out, rate, t, bend),
            Kind::Patch => self.patch(out, rate, start, dv, t, bend, bpm),
        }
        if self.released && self.amp < 1e-5 { self.kind = Kind::Off; }
    }

    fn recorded(&mut self, out: &mut [[f32; 2]], rate: f32, t: f32, bend: f32) {
        let Some(p) = self.preset else { return };
        let (z, d) = (&p.zones[self.zone], p.data);
        let t1 = t + out.len() as f32 / rate;
        // Loudness follows the pack's envelope, then falls evenly in dB once the key is let go.
        let gone = |t: f32| if self.released { 10f32.powf(-5.0 * (t - self.let_go).max(0.0) / self.rel) } else { 1.0 };
        let held = |t: f32| z.amp.at(if self.released { t.min(self.let_go) } else { t }, true) * gone(t);
        let level = z.gain * self.vel.powf(1.7) * 0.56;
        let (g0, g1) = (self.env, held(t1) * level * self.amp);
        self.env = g1;
        let m = if z.to_pitch != 0.0 || z.to_filter != 0.0 { z.modulation.at(t, false) } else { 0.0 };
        let own = self.bend.and_then(|b| b.vib).map_or_else(|| (TAU * z.vib.1 * (t - z.vib.0).max(0.0)).sin() * z.vib.2, |v| v * ((t - 0.15) * 4.0).clamp(0.0, 1.0) * (TAU * 5.5 * t).sin());
        let semis = (self.pitch as f32 - z.root) * z.track + bend + own / 100.0 + m * z.to_pitch;
        let step = self.step / rate as f64 * 2f64.powf(semis as f64 / 12.0);
        let (pan_l, pan_r) = ((1.0 - z.pan).min(1.0), (1.0 + z.pan).min(1.0));
        let cut = z.cutoff * 2f32.powf(m * z.to_filter);
        let filter = (z.cutoff < 15000.0 || z.to_filter != 0.0) && cut < rate * 0.4;
        let g = (PI * cut.clamp(60.0, rate * 0.4) / rate).tan(); let a1 = 1.0 / (1.0 + g * (g + 1.0 / z.q));
        let looping = z.looping.filter(|l| !(l.2 && self.released));
        let n = out.len() as f32;
        for (i, o) in out.iter_mut().enumerate() {
            if let Some((a, b, _)) = looping { while self.pos >= b as f64 { self.pos -= (b - a) as f64; } } else if self.pos >= z.end as f64 - 3.0 { self.kind = Kind::Off; return; }
            let k = self.pos as usize; let f = (self.pos - k as f64) as f32;
            let at = |j: usize| { let mut j = j; if let Some((a, b, _)) = looping && j >= b { j = a + (j - b) % (b - a); } d[j.min(d.len() - 1)] as f32 / 32768.0 };
            // Four-point curve: these recordings are often at half the output rate, where straight lines sound dull.
            let (w, x, y, u) = (at(k.saturating_sub(1).max(z.start)), at(k), at(k + 1), at(k + 2));
            let (c1, c2, c3) = (0.5 * (y - w), w - 2.5 * x + 2.0 * y - 0.5 * u, 0.5 * (u - w) + 1.5 * (x - y));
            let mut s = ((c3 * f + c2) * f + c1) * f + x;
            if filter { let h = &mut self.z[0]; let v3 = s - h[1]; let v1 = a1 * h[0] + g * a1 * v3; let v2 = h[1] + g * v1; h[0] = 2.0 * v1 - h[0]; h[1] = 2.0 * v2 - h[1]; s = v2; }
            let s = s * (g0 + (g1 - g0) * (i + 1) as f32 / n);
            o[0] += s * pan_l; o[1] += s * pan_r;
            self.pos += step;
        }
        if t1 > z.amp.delay + z.amp.attack && g1 < 1e-5 { self.kind = Kind::Off; }
    }
    #[allow(clippy::too_many_arguments)]
    fn patch(&mut self, out: &mut [[f32; 2]], rate: f32, start: f32, dv: f32, t: f32, mut bend: f32, bpm: f32) {
        let (p, n) = (self.patch, out.len() as f32);
        // How far the repeating movement has opened the filter, how loud it leaves the sound, and where its word has got to.
        let (mut opened, mut dip, mut throat) = (0.0, 1.0, [[0f32; 4]; 3]);
        if p.more {
            if p.drop != 0.0 { bend += p.drop * (-t / p.drop_time).exp(); }
            if p.steps > 0 { bend += p.arp[(t * p.arp_hz) as usize % p.steps as usize] as f32; }
            let wave = (TAU * self.turn).cos() * 0.5;
            let open = |depth: f32| depth.abs() * if depth > 0.0 { 0.5 + wave } else { 0.5 - wave };
            opened = open(p.lfo[0]);
            dip = 1.0 - p.lfo[1].abs() + open(p.lfo[1]);
            if t == 0.0 { self.dip = dip; }
            if p.vowels > 0 {
                let (at, k) = (self.turn * p.vowels as f32, p.vowels as usize);
                // Each vowel is held for a moment, then glides into the next.
                let x = ((at.fract() - 0.4) / 0.6).clamp(0.0, 1.0); let x = x * x * (3.0 - 2.0 * x);
                let (a, b) = (&VOWELS[p.vowel[at as usize % k] as usize], &VOWELS[p.vowel[(at as usize + 1) % k] as usize]);
                for (o, (a, b)) in throat.iter_mut().zip(a.iter().zip(b)) {
                    let (f, q) = (a[0] * (b[0] / a[0]).powf(x), a[1] + (b[1] - a[1]) * x);
                    let g = (PI * f / rate).tan();
                    *o = [g, 1.0 / (1.0 + g * (g + 1.0 / q)), 1.0 / q, a[2] + (b[2] - a[2]) * x];
                }
            }
            self.turn = (self.turn + if p.beats > 0.0 { bpm / 60.0 / p.beats } else { p.hz } * n / rate).fract();
        }
        self.lfo = (self.lfo + 5.3 * n / rate).fract();
        let vib = self.bend.and_then(|b| b.vib).unwrap_or(p.vibrato) * ((t - 0.25) * 2.5).clamp(0.0, 1.0) * (TAU * self.lfo).sin();
        let f = hz(self.pitch as f32 + bend + (vib - p.scoop * (-t / 0.035).exp()) / 100.0).min(rate * 0.45);
        // Amplitude: straight attack, then settle to the sustain level.
        let e0 = self.env;
        let e1 = if t < p.a { ((t + n / rate) / p.a).min(1.0) } else { p.s + (e0 - p.s) * (-n / (rate * p.d * 0.4)).exp() };
        self.env = e1;
        let sweep = p.sweep * (-t / p.fall).exp() - p.rise * (-t / 0.03).exp() + p.touch * (self.vel - 0.7) + p.track * (self.pitch as f32 - 60.0) / 12.0 + p.drift * (TAU * (t * 0.13 + self.ph[6])).sin() + opened;
        let cut = (p.cut * 2f32.powf(sweep)).clamp(40.0, rate * 0.42);
        let g = (PI * cut / rate).tan(); let k = 1.0 / p.q; let a1 = 1.0 / (1.0 + g * (g + k));
        let bg = (PI * 1350.0 / rate).tan(); let ba = 1.0 / (1.0 + bg * (bg + 0.7));
        let mut dt = [0f32; SAWS]; let mut pan = [[0f32; 2]; SAWS];
        for i in 0..p.saws {
            let x = if p.saws > 1 { i as f32 / (p.saws - 1) as f32 * 2.0 - 1.0 } else { 0.0 };
            dt[i] = f * 2f32.powf(x * p.detune / 1200.0) / rate;
            pan[i] = [(0.5 - x * 0.35).sqrt() * 1.0, (0.5 + x * 0.35).sqrt()];
        }
        let norm = p.saw / (p.saws.max(1) as f32).sqrt();
        let hot = 0.9 / p.drive.max(0.1).powf(0.6);
        // A narrow pulse holds less energy, and must stay wider than one sample.
        let (wide, lift) = { let w = p.width.max((2.0 * f / rate).min(0.5)); (w, 0.5 / (w * (1.0 - w)).sqrt()) };
        // Bent no further than the output can hold, or it would fold back as false notes. Harder notes are brighter.
        let index = if p.fm > 0.0 { (p.fm * (0.35 + 0.85 * self.vel) * if p.fm_fall > 0.0 { (-t / p.fm_fall).exp() } else { 1.0 }).min(((0.45 * rate / f - 1.0) / p.ratio).max(0.0)) } else { 0.0 };
        let mut grain = Rng(self.grain);
        let (mut beat, turn) = (self.dip, (dip - self.dip) / n);
        self.dip = dip;
        let (mut amp, mut env, de) = (start, e0, (e1 - e0) / n);
        for o in out.iter_mut() {
            let mut x = [0f32; 2];
            for i in 0..p.saws { let s = saw(&mut self.ph[if i < 5 { i } else { i + 2 }], dt[i]) * norm; x[0] += s * pan[i][0]; x[1] += s * pan[i][1]; }
            if p.square > 0.0 {
                let b = f / rate;
                self.ph[5] = (self.ph[5] + b).fract();
                let q = self.ph[5]; let h = (q + (1.0 - wide)).fract();
                let s = (if q < wide { 1.0 } else { -1.0 } + blep(q, b) - blep(h, b) - (2.0 * wide - 1.0)) * p.square * 0.7 * lift; x[0] += s; x[1] += s;
            }
            if p.sine > 0.0 { self.pos = (self.pos + (f / rate) as f64).fract(); let mut a = TAU * self.pos as f32; if index > 0.0 { self.second = (self.second + (f * p.ratio / rate) as f64).fract(); a += index * (TAU * self.second as f32).sin(); } let s = a.sin() * p.sine; x[0] += s; x[1] += s; }
            if p.sub > 0.0 { self.low = (self.low + (f / rate) as f64 * 0.5).fract(); let s = (TAU * self.low as f32).sin() * p.sub; x[0] += s; x[1] += s; }
            if p.noise > 0.0 { let s = grain.noise() * p.noise; x[0] += s; x[1] += s; }
            if p.vowels > 0 {
                for c in 0..2 {
                    let mut y = x[c] * 0.1;
                    for (z, [g, a, k, loud]) in self.throat.iter_mut().map(|z| &mut z[c]).zip(throat) {
                        let v3 = x[c] - z[1]; let v1 = a * z[0] + g * a * v3; let v2 = z[1] + g * v1;
                        z[0] = 2.0 * v1 - z[0]; z[1] = 2.0 * v2 - z[1];
                        y += v1 * k * loud;
                    }
                    x[c] = y * 2.0;
                }
            }
            for c in 0..2 {
                let z = &mut self.z[c];
                let v3 = x[c] - z[1]; let v1 = a1 * z[0] + g * a1 * v3; let v2 = z[1] + g * v1;
                z[0] = 2.0 * v1 - z[0]; z[1] = 2.0 * v2 - z[1];
                let mut y = if p.drive > 0.0 { (v2 * 1.4 * p.drive).tanh() * hot } else { v2 };
                if p.bell > 0.0 {
                    let h = &mut self.horn[c];
                    let w3 = y - h[1]; let w1 = ba * h[0] + bg * ba * w3; let w2 = h[1] + bg * w1;
                    h[0] = 2.0 * w1 - h[0]; h[1] = 2.0 * w2 - h[1];
                    y += w1 * p.bell;
                }
                o[c] += y * env * amp * beat;
            }
            amp += dv; env += de; beat += turn;
        }
        self.grain = grain.0;
        if p.s == 0.0 && t > p.a && self.env < 1e-4 { self.kind = Kind::Off; }
    }
}

/// Folds the rest of the General MIDI drum map onto the sounds we have.
pub fn nearest_drum(p: u8) -> u8 {
    match p { 0..=36 => 36, 40 => 38, 41 | 43 => 41, 44 => 42, 45 | 47 => 45, 48 | 50 => 48, 52 | 55 | 57 => 49, 53 | 59 => 51, 58 | 61..=68 => 37, 69 | 71..=127 => 70, 60 => 37, x => x }
}
