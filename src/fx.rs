//! EQ, compressor, reverb, delay and the limiter on the master.
use crate::bank::Rng;
use crate::recipe::Recipe;
use crate::song::{Comp, Eq};
use std::f32::consts::PI;
use std::sync::Arc;

pub fn db(x: f32) -> f32 { 10f32.powf(x / 20.0) }
type Frame = [f32; 2];

#[derive(Clone, Copy, Default)]
struct Biquad { b: [f32; 3], a: [f32; 2], z: [[f32; 2]; 2], flat: bool }
impl Biquad {
    fn set(&mut self, kind: u8, rate: f32, f: f32, gain: f32) {
        // Bells and shelves do nothing at 0 dB; cuts do nothing at the edge of hearing.
        self.flat = match kind { 3 => f <= 20.5, 4 => f >= 19990.0, _ => gain.abs() < 0.05 };
        let (w, a) = (2.0 * PI * f.min(rate * 0.45) / rate, 10f32.powf(gain / 40.0));
        let (c, s) = (w.cos(), w.sin());
        let (b, d) = if kind == 1 {
            let al = s / (2.0 * 0.9);
            ([1.0 + al * a, -2.0 * c, 1.0 - al * a], [1.0 + al / a, -2.0 * c, 1.0 - al / a])
        } else if kind >= 3 {
            let (al, k) = (s / 2f32.sqrt(), if kind == 3 { 1.0 } else { -1.0 }); // 12 dB per octave
            ([(1.0 + k * c) / 2.0, -k * (1.0 + k * c), (1.0 + k * c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al])
        } else {
            let (al, k) = (s / 2f32.sqrt() * 2.0 * a.sqrt(), if kind == 0 { 1.0 } else { -1.0 });
            let (p, m) = (a + 1.0, a - 1.0);
            ([a * (p - k * m * c + al), k * 2.0 * a * (m - k * p * c), a * (p - k * m * c - al)], [p + k * m * c + al, -k * 2.0 * (m + k * p * c), p + k * m * c - al])
        };
        self.b = b.map(|x| x / d[0]); self.a = [d[1] / d[0], d[2] / d[0]];
    }
    fn run(&mut self, buf: &mut [Frame]) {
        if self.flat { self.z = [[0.0; 2]; 2]; return; }
        for f in buf { for c in 0..2 {
            let x = f[c]; let y = self.b[0] * x + self.z[c][0];
            self.z[c][0] = self.b[1] * x - self.a[0] * y + self.z[c][1];
            self.z[c][1] = self.b[2] * x - self.a[1] * y;
            f[c] = y;
        } }
    }
}

#[derive(Default)]
pub struct EqFx { bands: [Biquad; 5], now: Option<Eq>, shown: [f32; 6] }
impl EqFx {
    pub fn run(&mut self, eq: &Eq, rate: f32, buf: &mut [Frame]) {
        let goal = if eq.on { [eq.low as f32, eq.mid as f32, eq.high as f32, eq.mid_freq as f32, eq.low_cut as f32, eq.high_cut as f32] } else { [0.0, 0.0, 0.0, eq.mid_freq as f32, 20.0, 20000.0] };
        // Glide to new settings so turning a knob never clicks.
        if self.now.is_none() || self.shown.iter().zip(goal).any(|(a, b)| (a - b).abs() > 1e-3) {
            if self.now.is_none() { self.shown = goal; self.now = Some(eq.clone()); }
            for (a, b) in self.shown.iter_mut().zip(goal) { *a += (b - *a) * 0.12; if (b - *a).abs() < 1e-2 { *a = b; } }
            self.bands[0].set(0, rate, 120.0, self.shown[0]); self.bands[1].set(1, rate, self.shown[3], self.shown[1]); self.bands[2].set(2, rate, 7000.0, self.shown[2]);
            self.bands[3].set(3, rate, self.shown[4], 0.0); self.bands[4].set(4, rate, self.shown[5], 0.0);
        }
        for b in &mut self.bands { b.run(buf); }
    }
}

#[derive(Default)]
pub struct CompFx { env: f32, gain: f32, pub reduction: f32 }
impl CompFx {
    /// Returns the gain it began with and how much that changed with each frame, to treat another sound the same way.
    pub fn run(&mut self, c: &Comp, rate: f32, buf: &mut [Frame]) -> (f32, f32) {
        let target = if c.on {
            let peak = buf.iter().fold(1e-6f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
            let over = 20.0 * peak.log10() - c.threshold as f32;
            let slope = 1.0 - 1.0 / c.ratio as f32;
            let knee = 6.0;
            if over <= -knee / 2.0 { 0.0 } else if over < knee / 2.0 { slope * (over + knee / 2.0).powi(2) / (2.0 * knee) } else { slope * over }
        } else { 0.0 };
        let secs = if target > self.env { c.attack } else { c.release } as f32;
        self.env += (target - self.env) * (1.0 - (-(buf.len() as f32) / (secs * rate)).exp());
        self.reduction = self.env;
        let goal = db(if c.on { c.makeup as f32 } else { 0.0 } - self.env);
        if self.gain == 0.0 { self.gain = goal; }
        let (was, step) = (self.gain, (goal - self.gain) / buf.len() as f32);
        for f in buf { self.gain += step; f[0] *= self.gain; f[1] *= self.gain; }
        (was, step)
    }
    /// Changes a sound the way another one was changed before.
    fn repeat(&mut self, (was, step): (f32, f32), buf: &mut [Frame]) -> (f32, f32) { self.gain = was; for f in buf { self.gain += step; f[0] *= self.gain; f[1] *= self.gain; } (was, step) }
}

/// What a layered instrument does to all of its notes together.
#[derive(Clone, Copy, PartialEq)]
pub struct Character { wobble: f32, amp: f32, drive: f32, crush: f32, noise: f32, chorus: f32, gain: f32, cuts: [f32; 2] }
impl Default for Character { fn default() -> Self { Character { wobble: 0.0, amp: 0.0, drive: 0.0, crush: 0.0, noise: 0.0, chorus: 0.0, gain: 1.0, cuts: [20.0, 20000.0] } } }
impl Character {
    pub fn of(r: &Recipe) -> Self { Character { wobble: r.wobble as f32, amp: r.amp as f32, drive: r.drive as f32, crush: r.crush as f32, noise: r.noise as f32, chorus: r.chorus as f32, gain: db(r.volume as f32), cuts: [r.low_cut as f32, r.high_cut as f32] } }
    fn list(&self) -> [f32; 8] { [self.drive, self.crush, self.noise, self.chorus, self.gain, self.cuts[0].ln(), self.cuts[1].ln(), self.amp] }
}
/// Makes that character. None of it holds the sound back: wobble bends the notes themselves, and chorus only adds to them.
pub struct CharacterFx { now: Option<[f32; 8]>, amp: [Biquad; 6], amp_rate: f32, turn: [f32; 4], held: f32, hold: Frame, cuts: [Biquad; 2], line: Vec<Frame>, at: usize, air: f32, rng: Rng, hiss: [Frame; 2], pop: f32 }
impl Default for CharacterFx { fn default() -> Self { CharacterFx { now: None, amp: [Biquad::default(); 6], amp_rate: 0.0, turn: [0.0; 4], held: 1.0, hold: [0.0; 2], cuts: [Biquad::default(); 2], line: vec![[0.0; 2]; 4096], at: 0, air: 0.0, rng: Rng(0x2545F491), hiss: [[0.0; 2]; 2], pop: 0.0 } } }
impl CharacterFx {
    /// How far off pitch a worn tape runs at this moment, in semitones.
    pub fn wow(&mut self, c: &Character, n: usize, rate: f32) -> f32 {
        if c.wobble <= 0.0 { return 0.0; }
        for (t, hz) in self.turn.iter_mut().zip([0.43, 1.13, 6.7]) { *t = (*t + hz * n as f32 / rate).fract(); }
        let s = |i: usize| (2.0 * PI * self.turn[i]).sin();
        c.wobble * (0.22 * s(0) + 0.12 * s(1) + 0.045 * s(2))
    }
    /// `sounding` says whether any note is, since hiss comes and goes with the playing.
    pub fn run(&mut self, c: &Character, sounding: bool, rate: f32, buf: &mut [Frame]) {
        if *c == Character::default() && self.now.is_none() { return; }
        let goal = c.list();
        let now = self.now.get_or_insert(goal);
        for (a, b) in now.iter_mut().zip(goal) { *a += (b - *a) * 0.12; if (b - *a).abs() < 1e-3 { *a = b; } }
        let [drive, crush, noise, chorus, gain, low, high, amp] = *now;
        if *c == Character::default() && *now == goal { self.now = None; self.air = 0.0; return; }
        if amp > 0.0 {
            if self.amp_rate != rate {
                self.amp_rate = rate;
                // Less bass and treble go in, so chords stay clear; the speaker takes the fizz off what comes out.
                for (b, (kind, f, gain)) in self.amp.iter_mut().zip([(3, 130.0, 0.0), (4, 3600.0, 0.0), (4, 4300.0, 0.0), (4, 5400.0, 0.0), (1, 1900.0, 5.0), (3, 85.0, 0.0)]) { b.set(kind, rate, f, gain); }
            }
            let mut dry = [[0f32; 2]; crate::synth::CHUNK];
            let dry = &mut dry[..buf.len()];
            dry.copy_from_slice(buf);
            let (before, after) = self.amp.split_at_mut(2);
            for b in before { b.run(buf); }
            let (g, lean, back) = (4.0 + 90.0 * amp * amp, 0.25f32, 0.11);
            for f in buf.iter_mut() { for x in f { *x = ((*x * g + lean).tanh() - lean.tanh()) * back; } }
            for b in after { b.run(buf); }
            // The first bit of the knob fades it in.
            let wet = (amp * 8.0).min(1.0);
            for (f, d) in buf.iter_mut().zip(dry) { for c in 0..2 { f[c] = d[c] + (f[c] - d[c]) * wet; } }
        } else if self.amp_rate > 0.0 { self.amp_rate = 0.0; self.amp = [Biquad::default(); 6]; }
        if drive > 0.0 {
            let g = 1.0 + 14.0 * drive * drive; let back = 1.0 / g.powf(0.7);
            for f in buf.iter_mut() { for x in f { *x = (*x * g).tanh() * back; } }
        }
        if crush > 0.0 {
            // Fewer samples a second and fewer steps of loudness, like an early sampler.
            let (step, levels) = (2f32.powf(-3.3 * crush) * (48000.0 / rate).min(1.0), 2f32.powf(12.0 - 6.5 * crush));
            for f in buf.iter_mut() {
                self.held += step;
                if self.held >= 1.0 { self.held -= 1.0; self.hold = f.map(|x| (x * levels).round() / levels); }
                *f = self.hold;
            }
        }
        self.cuts[0].set(3, rate, low.exp(), 0.0); self.cuts[1].set(4, rate, high.exp(), 0.0);
        for b in &mut self.cuts { b.run(buf); }
        if chorus > 0.0 {
            let (n, wet) = (self.line.len(), chorus * 0.75);
            self.turn[3] = (self.turn[3] + 0.55 * buf.len() as f32 / rate).fract();
            let far = [0.0, 0.25].map(|o| ((0.010 + 0.0032 * (2.0 * PI * (self.turn[3] + o)).sin()) * rate).min(n as f32 - 2.0));
            // The taps move evenly through the chunk, from where the last one left them.
            let was = [0.0, 0.25].map(|o| ((0.010 + 0.0032 * (2.0 * PI * (self.turn[3] + o - 0.55 * buf.len() as f32 / rate)).sin()) * rate).min(n as f32 - 2.0));
            let len = buf.len() as f32;
            for (i, f) in buf.iter_mut().enumerate() {
                self.line[self.at] = *f;
                let k = (i + 1) as f32 / len;
                for c in 0..2 {
                    let r = (self.at + n) as f32 - (was[c] + (far[c] - was[c]) * k);
                    let (j, t) = (r as usize, r.fract());
                    let (a, b) = (self.line[j % n][c], self.line[(j + 1) % n][c]);
                    f[c] = (f[c] + (a + (b - a) * t) * wet) / (1.0 + 0.45 * wet);
                }
                self.at = (self.at + 1) % n;
            }
        }
        if noise > 0.0 {
            let (to, secs) = if sounding { (1.0, 0.04) } else { (0.0, 0.3) };
            let (slow, hiss, often, dust) = (1.0 - (-1.0 / (secs * rate)).exp(), 0.07 * noise.powf(1.5), 9.0 * noise / rate, 0.16 * noise);
            for f in buf.iter_mut() {
                self.air += (to - self.air) * slow;
                // Specks of dust land on both sides at once; hiss is different in each ear.
                if self.rng.next() < often { self.pop += self.rng.noise() * dust * self.rng.next(); }
                for c in 0..2 {
                    let w = self.rng.noise();
                    self.hiss[0][c] += 0.45 * (w - self.hiss[0][c]); self.hiss[1][c] += 0.05 * (self.hiss[0][c] - self.hiss[1][c]);
                    f[c] += ((self.hiss[0][c] - self.hiss[1][c]) * hiss + self.pop) * self.air;
                }
                self.pop *= 0.82;
            }
        }
        if gain != 1.0 { for f in buf.iter_mut() { f[0] *= gain; f[1] *= gain; } }
    }
}

/// Moves a whole mix to one side, from one position to the next. What was on the other side comes along instead of getting lost,
/// and like a track, something in the middle grows by 3 dB on its way to the edge.
pub fn lean(buf: &mut [Frame], from: f32, to: f32) {
    if from == 0.0 && to == 0.0 { return; }
    let n = buf.len() as f32;
    for (i, f) in buf.iter_mut().enumerate() {
        let p = from + (to - from) * (i + 1) as f32 / n;
        let ((s, c), k, far) = ((p.abs() * PI / 2.0).sin_cos(), 1.0 / (1.0 + p.abs()).sqrt(), if p > 0.0 { 0 } else { 1 });
        let moved = f[far];
        f[1 - far] = (f[1 - far] + moved * s) * k;
        f[far] = moved * c * k;
    }
}

/// How the compressors of the groups and the master, and the limiter, moved while the whole song played. Played back over one part
/// of the song, they turn it down just as they did in the mix, so that all the parts together are the mix again.
#[derive(Default)]
pub enum Tape { #[default] Off, Record(Vec<f32>), Replay(Arc<Vec<f32>>, usize) }
impl Tape {
    pub fn replays(&self) -> bool { matches!(self, Tape::Replay(..)) }
    fn next(&mut self) -> f32 { match self { Tape::Replay(t, at) => { *at += 1; t.get(*at - 1).copied().unwrap_or(1.0) } _ => 1.0 } }
    pub fn compress(&mut self, fx: &mut CompFx, c: &Comp, rate: f32, buf: &mut [Frame]) -> (f32, f32) {
        if self.replays() { let how = (self.next(), self.next()); return fx.repeat(how, buf); }
        let how = fx.run(c, rate, buf);
        if let Tape::Record(t) = self { t.extend([how.0, how.1]); }
        how
    }
    pub fn limit(&mut self, fx: &mut Limiter, rate: f32, buf: &mut [Frame]) {
        match self {
            Tape::Off => fx.run(rate, buf, |_| {}),
            Tape::Record(t) => fx.run(rate, buf, |g| t.push(g)),
            Tape::Replay(..) => for f in buf { let g = self.next(); f[0] *= g; f[1] *= g; },
        }
    }
}

/// Eight delay lines feeding each other: a smooth medium hall.
pub struct Reverb { lines: [Vec<f32>; 8], at: [usize; 8], damp: [f32; 8], diff: [Vec<f32>; 4], dat: [usize; 4], pre: Vec<f32>, pat: usize, fb: [f32; 8], hp: [f32; 2] }
impl Reverb {
    pub fn new(rate: f32) -> Self {
        let ms = [31.7f32, 37.1, 41.9, 47.3, 53.9, 59.1, 67.3, 73.7];
        let len = |m: f32| ((m * rate / 1000.0) as usize).max(1);
        Reverb {
            lines: ms.map(|m| vec![0.0; len(m)]), at: [0; 8], damp: [0.0; 8], diff: [5.3f32, 7.9, 11.3, 3.1].map(|m| vec![0.0; len(m)]), dat: [0; 4],
            pre: vec![0.0; len(16.0)], pat: 0, fb: ms.map(|m| 0.001f32.powf(m / 1000.0 / 2.1)), hp: [0.0; 2],
        }
    }
    pub fn run(&mut self, send: &[Frame], out: &mut [Frame]) {
        for (s, o) in send.iter().zip(out) {
            let x = std::mem::replace(&mut self.pre[self.pat], (s[0] + s[1]) * 0.5);
            self.pat = (self.pat + 1) % self.pre.len();
            let mut x = x;
            for (d, i) in self.diff.iter_mut().zip(&mut self.dat) { let y = d[*i]; let v = x - 0.62 * y; d[*i] = v; x = y + 0.62 * v; *i = (*i + 1) % d.len(); }
            let mut y = [0f32; 8];
            for k in 0..8 { let v = self.lines[k][self.at[k]]; self.damp[k] += 0.42 * (v - self.damp[k]); y[k] = self.damp[k] * self.fb[k]; }
            let sum = y.iter().sum::<f32>() * 0.25;
            for k in 0..8 { self.lines[k][self.at[k]] = x * 0.35 + y[k] - sum; self.at[k] = (self.at[k] + 1) % self.lines[k].len(); }
            let wet = [y[0] - y[2] + y[4] - y[6], y[1] - y[3] + y[5] - y[7]];
            for c in 0..2 { self.hp[c] += 0.018 * (wet[c] - self.hp[c]); o[c] += (wet[c] - self.hp[c]) * 0.9; }
        }
    }
}

/// Dotted-eighth echoes that bounce left and right in time with the song.
pub struct Delay { buf: Vec<Frame>, at: usize, lp: Frame, time: f32 }
impl Delay {
    pub fn new(rate: f32) -> Self { Delay { buf: vec![[0.0; 2]; (rate * 1.6) as usize], at: 0, lp: [0.0; 2], time: 0.0 } }
    pub fn run(&mut self, send: &[Frame], out: &mut [Frame], time: f32) {
        let n = self.buf.len();
        let goal = time.clamp(64.0, n as f32 - 2.0);
        if self.time == 0.0 { self.time = goal; }
        for (s, o) in send.iter().zip(out) {
            self.time += (goal - self.time) * 0.0005;
            let r = (self.at + n) as f32 - self.time;
            let (i, f) = (r as usize, r.fract());
            let (a, b) = (self.buf[i % n], self.buf[(i + 1) % n]);
            let y = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
            for c in 0..2 { self.lp[c] += 0.35 * (y[c] - self.lp[c]); o[c] += y[c] * 0.8; }
            self.buf[self.at] = [(s[0] + s[1]) * 0.5 + self.lp[1] * 0.42, self.lp[0] * 0.42 * 1.0 + 0.0];
            self.buf[self.at][1] += self.lp[0] * 0.3;
            self.at = (self.at + 1) % n;
        }
    }
}

/// Catches peaks the instant they happen, so it adds no delay of its own.
pub struct Limiter { gain: f32, pub reduction: f32 }
impl Default for Limiter { fn default() -> Self { Limiter { gain: 1.0, reduction: 0.0 } } }
impl Limiter {
    /// `note` is told how far each frame was turned down.
    pub fn run(&mut self, rate: f32, buf: &mut [Frame], mut note: impl FnMut(f32)) {
        let (ceiling, back) = (0.89, 1.0 - (-1.0 / (0.09 * rate)).exp());
        let mut low = 1f32;
        for f in buf {
            let peak = f[0].abs().max(f[1].abs());
            let want = if peak > ceiling { ceiling / peak } else { 1.0 };
            self.gain = if want < self.gain { want } else { self.gain + (want - self.gain) * back };
            low = low.min(self.gain);
            f[0] *= self.gain; f[1] *= self.gain;
            note(self.gain);
        }
        self.reduction = -20.0 * low.log10();
    }
}

