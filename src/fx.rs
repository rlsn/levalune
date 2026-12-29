//! EQ, compressor, reverb, delay and the limiter on the master.
use crate::song::{Comp, Eq};
use std::f32::consts::PI;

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
    pub fn run(&mut self, c: &Comp, rate: f32, buf: &mut [Frame]) {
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
        let step = (goal - self.gain) / buf.len() as f32;
        for f in buf { self.gain += step; f[0] *= self.gain; f[1] *= self.gain; }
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
    pub fn run(&mut self, rate: f32, buf: &mut [Frame]) {
        let (ceiling, back) = (0.89, 1.0 - (-1.0 / (0.09 * rate)).exp());
        let mut low = 1f32;
        for f in buf {
            let peak = f[0].abs().max(f[1].abs());
            let want = if peak > ceiling { ceiling / peak } else { 1.0 };
            self.gain = if want < self.gain { want } else { self.gain + (want - self.gain) * back };
            low = low.min(self.gain);
            f[0] *= self.gain; f[1] *= self.gain;
        }
        self.reduction = -20.0 * low.log10();
    }
}

