//! Sounds computed once at startup: piano, guitar and bass strings, and both drum kits.
//! Everything is physical-style synthesis, so there are no sample files to ship or license.
use crate::instruments::DRUMS;
use std::f32::consts::TAU;
use std::sync::{Arc, OnceLock};

pub const RATE: f32 = 48000.0;
pub type Sound = Vec<[f32; 2]>;
/// One recorded-style key, soft and hard, stretched over its neighbours.
pub struct Zone { pub root: u8, pub soft: Sound, pub hard: Sound }
pub struct Bank { pub piano: Vec<Zone>, pub guitar: Vec<Zone>, pub bass: Vec<Zone>, pub kits: [Vec<(u8, Sound)>; 2] }

pub struct Rng(pub u32);
impl Rng {
    pub fn next(&mut self) -> f32 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 17; self.0 ^= self.0 << 5; self.0 as f32 / u32::MAX as f32 }
    pub fn noise(&mut self) -> f32 { self.next() * 2.0 - 1.0 }
}
pub fn hz(p: f32) -> f32 { 440.0 * 2f32.powf((p - 69.0) / 12.0) }

pub fn get() -> Arc<Bank> {
    static BANK: OnceLock<Arc<Bank>> = OnceLock::new();
    BANK.get_or_init(|| {
        std::thread::scope(|s| {
            let zones = |lo: u8, hi: u8, f: fn(u8, bool) -> Sound| (lo..=hi).step_by(3).map(|root| (root, s.spawn(move || f(root, false)), s.spawn(move || f(root, true)))).collect::<Vec<_>>();
            let kit = |f: fn(&str) -> Sound| DRUMS.iter().map(|&(name, p)| (p, s.spawn(move || f(name)))).collect::<Vec<_>>();
            let (p, g, b, e, r) = (zones(22, 106, piano), zones(40, 88, guitar), zones(25, 64, bass), kit(drum808), kit(drum_rock));
            let join = |z: Vec<(u8, std::thread::ScopedJoinHandle<Sound>, std::thread::ScopedJoinHandle<Sound>)>| z.into_iter().map(|(root, a, b)| Zone { root, soft: a.join().unwrap(), hard: b.join().unwrap() }).collect();
            let done = |k: Vec<(u8, std::thread::ScopedJoinHandle<Sound>)>| k.into_iter().map(|(p, h)| (p, h.join().unwrap())).collect();
            Arc::new(Bank { piano: join(p), guitar: join(g), bass: join(b), kits: [done(e), done(r)] })
        })
    }).clone()
}

fn normalise(mut s: Sound, peak: f32) -> Sound {
    let m = s.iter().flatten().fold(1e-9f32, |m, x| m.max(x.abs()));
    let n = s.len();
    for (i, f) in s.iter_mut().enumerate() { let g = peak / m * ((n - i) as f32 / 480.0).min(1.0); f[0] *= g; f[1] *= g; }
    s
}

/// Stiff strings struck by a felt hammer: stretched partials, two decay stages, slightly mistuned string pairs.
fn piano(root: u8, hard: bool) -> Sound {
    let (f0, k) = (hz(root as f32), root as f32);
    let secs = (7.0 - (k - 22.0) * 0.062).max(1.2);
    let n = (secs * RATE) as usize;
    let stiff = 0.00022 * 2f32.powf((k - 48.0).max(-14.0) / 11.0);
    let bright = if hard { 2600.0 } else { 1000.0 } + f0 * if hard { 2.2 } else { 1.2 };
    let mut rng = Rng(root as u32 * 7919 + 17);
    let mut out = vec![[0f32; 2]; n];
    for h in 1..=48 {
        let m = h as f32;
        let f = f0 * m * (1.0 + stiff * m * m).sqrt();
        if f > 15000.0 { break; }
        // The hammer hits an eighth of the way along, which thins out every eighth partial.
        let strike = (std::f32::consts::PI * m * 0.122).sin().abs().max(0.08);
        let amp = strike * (-(f / bright).powf(0.85)).exp() / m.powf(0.35) * (0.8 + 0.4 * rng.next());
        if amp < 2e-4 { continue; }
        let slow = (0.28 + f / 5200.0 + (k - 40.0).max(0.0) * 0.018).max(0.2);
        let fast = slow * 4.2 + 0.8;
        for string in 0..2 {
            let cents = (if string == 0 { -0.35 } else { 0.4 }) * (0.6 + 0.8 * rng.next());
            let w = TAU * f * 2f32.powf(cents / 1200.0) / RATE;
            // A rotating pair is a sine wave without calling sin() for every sample.
            let (mut x, mut y) = ((0.0f64), (1.0f64));
            let (c, s) = ((w as f64).cos(), (w as f64).sin());
            let pan = (((k - 64.0) / 90.0) + (rng.next() - 0.5) * 0.5 + if string == 0 { -0.18 } else { 0.18 }).clamp(-0.8, 0.8);
            let (gl, gr) = (amp * (0.5 * (1.0 - pan)).sqrt(), amp * (0.5 * (1.0 + pan)).sqrt());
            let (df, ds) = ((-fast / RATE).exp(), (-slow / RATE).exp());
            let (mut ef, mut es) = (0.62f32, 0.38f32);
            for o in out.iter_mut() {
                let v = x as f32 * (ef + es);
                o[0] += v * gl; o[1] += v * gr;
                (x, y) = (x * c + y * s, y * c - x * s);
                ef *= df; es *= ds;
            }
        }
    }
    // Hammer knock and soundboard thump.
    let level = out.iter().take(4800).fold(0f32, |m, f| m.max(f[0].abs())) * if hard { 0.16 } else { 0.07 };
    let (mut l1, mut l2) = (0f32, 0f32);
    for (i, o) in out.iter_mut().enumerate().take(4800) {
        let t = i as f32 / RATE;
        let x = rng.noise() * (-t * 160.0).exp();
        l1 += 0.18 * (x - l1); l2 += 0.18 * (l1 - l2);
        let v = level * (l2 * 3.0 + (TAU * 92.0 * t).sin() * (-t * 45.0).exp() * 0.5);
        o[0] += v; o[1] += v;
    }
    for (i, o) in out.iter_mut().enumerate().take(48) { let g = i as f32 / 48.0; o[0] *= g; o[1] *= g; }
    normalise(out, if hard { 0.9 } else { 0.72 })
}

/// A plucked string: a burst of noise circulating in a delay line exactly one period long.
fn string(root: u8, secs: f32, bright: f32, sustain: f32, pluck: f32, body: &[(f32, f32, f32)]) -> Sound {
    let f = hz(root as f32);
    let period = RATE / f;
    let damp = 0.5 * (1.0 - bright * 0.75);
    let whole = (period - damp - 0.2) as usize;
    let frac = period - damp - whole as f32;
    let ap = (1.0 - frac) / (1.0 + frac);
    let mut rng = Rng(root as u32 * 104729 + 5);
    let mut line = vec![0f32; whole];
    let mut lp = 0.0;
    for x in line.iter_mut() { lp += (0.12 + bright * 0.8) * (rng.noise() - lp); *x = lp; }
    let at = ((whole as f32 * pluck) as usize).max(1);
    let shaped: Vec<f32> = (0..whole).map(|i| line[i] - line[(i + whole - at) % whole]).collect();
    let mean = shaped.iter().sum::<f32>() / whole as f32;
    line = shaped.into_iter().map(|x| x - mean).collect();
    let loss = 0.001f32.powf(1.0 / (f * sustain));
    let (mut i, mut last, mut ax, mut ay) = (0, 0f32, 0f32, 0f32);
    let mut modes: Vec<[f32; 5]> = body.iter().map(|&(f, r, g)| { let r = (-r / RATE).exp(); [2.0 * r * (TAU * f / RATE).cos(), r * r, g, 0.0, 0.0] }).collect();
    let mut out = Vec::with_capacity((secs * RATE) as usize);
    let mut spread = vec![0f32; 331];
    for k in 0..(secs * RATE) as usize {
        let x = line[i];
        let y = loss * ((1.0 - damp) * x + damp * last);
        last = x;
        let z = ap * (y - ay) + ax; // all-pass for the fraction of a sample
        ax = y; ay = z;
        line[i] = z;
        i = (i + 1) % whole;
        let mut b = 0.0;
        for m in modes.iter_mut() { let v = x * m[2] + m[0] * m[3] - m[1] * m[4]; m[4] = m[3]; m[3] = v; b += v; }
        let dry = x + b;
        let j = k % spread.len();
        let late = std::mem::replace(&mut spread[j], b);
        out.push([dry + late * 0.35, dry - late * 0.35]);
    }
    out
}
fn guitar(root: u8, hard: bool) -> Sound {
    let k = (root as f32 - 40.0) / 48.0;
    normalise(string(root, 4.5 - 2.5 * k, if hard { 0.78 } else { 0.5 }, 3.6 - 2.2 * k, 0.19, &[(104.0, 40.0, 0.012), (208.0, 55.0, 0.012), (395.0, 90.0, 0.012)]), if hard { 0.9 } else { 0.7 })
}
fn bass(root: u8, hard: bool) -> Sound {
    let mut s = string(root, 4.0, if hard { 0.42 } else { 0.24 }, 5.0, 0.24, &[(70.0, 45.0, 0.006)]);
    // A little fundamental underneath keeps low notes solid on small speakers.
    let w = TAU * hz(root as f32) / RATE;
    let peak = s.iter().fold(1e-9f32, |m, f| m.max(f[0].abs()));
    for (i, f) in s.iter_mut().enumerate() {
        let t = i as f32 / RATE;
        let x = f[0] * 0.5 / peak + f[1] * 0.5 / peak + (w * i as f32).sin() * 0.45 * (-t * 1.1).exp() * (t * 300.0).min(1.0);
        let y = (x * 1.3).tanh(); *f = [y, y];
    }
    normalise(s, if hard { 0.9 } else { 0.74 })
}

// ---- Drums
struct Filt { lp: f32, bp: f32 }
impl Filt {
    fn new() -> Self { Filt { lp: 0.0, bp: 0.0 } }
    /// Returns (low, band, high).
    fn run(&mut self, x: f32, f: f32, q: f32) -> (f32, f32, f32) {
        let g = (std::f32::consts::PI * f / RATE).tan();
        let hp = (x - (1.0 / q + g) * self.bp - self.lp) / (1.0 + g / q + g * g);
        let bp = g * hp + self.bp; self.bp = g * hp + bp;
        let lp = g * bp + self.lp; self.lp = g * bp + lp;
        (lp, bp / q, hp)
    }
}
fn mono(secs: f32, mut f: impl FnMut(f32, usize) -> f32) -> Vec<f32> { (0..(secs * RATE) as usize).map(|i| f(i as f32 / RATE, i)).collect() }
fn both(v: Vec<f32>) -> Sound { v.into_iter().map(|x| [x, x]).collect() }
/// A tone whose pitch falls from `f1` to `f0`.
fn drop_tone(secs: f32, f0: f32, f1: f32, fall: f32, decay: f32) -> Vec<f32> {
    let mut ph = 0f32;
    mono(secs, |t, _| { ph += (f0 + (f1 - f0) * (-t * fall).exp()) / RATE; (TAU * ph).sin() * (-t * decay).exp() })
}
const METAL: [f32; 6] = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0];
fn metal(t: f32, tune: f32) -> f32 { METAL.iter().map(|f| if (t * f * tune).fract() < 0.5 { 1.0 } else { -1.0 }).sum::<f32>() / 6.0 }

fn drum808(name: &str) -> Sound {
    let mut r = Rng(name.bytes().fold(9973u32, |a: u32, b| a.wrapping_mul(31).wrapping_add(b as u32)) | 1);
    let (mut f, mut g) = (Filt::new(), Filt::new());
    let v = match name {
        "kick" => drop_tone(1.1, 47.0, 185.0, 42.0, 4.2).into_iter().enumerate().map(|(i, x)| { let t = i as f32 / RATE; (x * 1.6).tanh() + r.noise() * (-t * 900.0).exp() * 0.25 }).collect(),
        "snare" => mono(0.35, |t, _| { let (_, _, h) = f.run(r.noise(), 1400.0, 0.7); ((TAU * 178.0 * t).sin() * (-t * 26.0).exp() + (TAU * 331.0 * t).sin() * 0.6 * (-t * 34.0).exp()) * 0.8 + h * 0.62 * (-t * 17.0).exp() }),
        "clap" => mono(0.4, |t, _| { let (_, b, _) = f.run(r.noise(), 1150.0, 1.8); let e = if t < 0.03 { (-(t % 0.01) * 260.0).exp() } else { (-(t - 0.03) * 19.0).exp() }; b * e }),
        "hat" | "openhat" => { let d = if name == "hat" { 62.0 } else { 9.0 }; mono(if name == "hat" { 0.12 } else { 0.5 }, |t, _| { let (_, _, h) = f.run(metal(t, 1.6) + r.noise() * 0.15, 7800.0, 1.0); let (_, _, h) = g.run(h, 7000.0, 0.7); h * (-t * d).exp() }) }
        "rim" => mono(0.08, |t, _| ((TAU * 1690.0 * t).sin() + (TAU * 480.0 * t).sin() * 0.8) * (-t * 95.0).exp()),
        "cowbell" => mono(0.5, |t, _| { let q = |f: f32| if (t * f).fract() < 0.5 { 1.0 } else { -1.0 }; let (_, b, _) = f.run(q(540.0) + q(800.0), 2640.0, 1.4); b * ((-t * 60.0).exp() * 0.6 + (-t * 9.0).exp() * 0.4) }),
        "lowtom" => drop_tone(0.7, 82.0, 125.0, 22.0, 6.0), "midtom" => drop_tone(0.6, 118.0, 180.0, 22.0, 7.0), "hightom" => drop_tone(0.5, 164.0, 250.0, 22.0, 8.0),
        "crash" => mono(1.8, |t, _| { let (_, _, h) = f.run(metal(t, 1.35) + r.noise() * 0.5, 4200.0, 0.8); h * (-t * 2.6).exp() }),
        "ride" => mono(1.2, |t, _| { let (_, b, h) = f.run(metal(t, 1.9), 5600.0, 1.6); (b * 0.7 + h * 0.3) * ((-t * 30.0).exp() * 0.6 + (-t * 3.8).exp() * 0.4) }),
        "tambourine" => mono(0.3, |t, _| { let (_, _, h) = f.run(metal(t, 3.1) + r.noise() * 0.7, 8200.0, 1.1); h * (-t * 17.0).exp() }),
        _ => mono(0.14, |t, _| { let (_, _, h) = f.run(r.noise(), 6200.0, 0.9); h * (t * 45.0).min(1.0) * (-(t - 0.022).max(0.0) * 48.0).exp() }),
    };
    normalise(both(v), level(name))
}
fn level(name: &str) -> f32 { match name { "kick" => 0.95, "snare" | "clap" => 0.75, "lowtom" | "midtom" | "hightom" => 0.75, "hat" | "openhat" => 0.34, "crash" => 0.5, "ride" => 0.36, "shaker" | "tambourine" => 0.3, "cowbell" => 0.4, _ => 0.5 } }

/// Many ringing modes, like a struck cymbal.
fn cymbal(secs: f32, lo: f32, hi: f32, count: usize, decay: f32, r: &mut Rng) -> Vec<f32> {
    let mut out = vec![0f32; (secs * RATE) as usize];
    for _ in 0..count {
        let f = lo * (hi / lo).powf(r.next());
        let d = decay * (0.5 + r.next()) * (0.6 + f / 9000.0);
        let (mut x, mut y, a) = (r.noise() as f64, r.noise() as f64, 1.0 / (count as f32).sqrt() * (0.4 + r.next()));
        let w = (TAU * f / RATE) as f64; let (c, s) = (w.cos(), w.sin());
        let (mut e, de) = (a, (-d / RATE).exp());
        for o in out.iter_mut() { *o += x as f32 * e; (x, y) = (x * c + y * s, y * c - x * s); e *= de; }
    }
    out
}
fn drum_rock(name: &str) -> Sound {
    let mut r = Rng(name.bytes().fold(6151u32, |a: u32, b| a.wrapping_mul(33).wrapping_add(b as u32)) | 1);
    let (mut f, mut g) = (Filt::new(), Filt::new());
    let (dry, room) = match name {
        "kick" => { let body = drop_tone(0.6, 54.0, 150.0, 60.0, 11.0); (body.into_iter().enumerate().map(|(i, x)| { let t = i as f32 / RATE; let (l, _, _) = f.run(r.noise(), 3800.0, 0.8); (x * 1.5).tanh() + (TAU * 98.0 * t).sin() * 0.3 * (-t * 24.0).exp() + l * 0.75 * (-t * 230.0).exp() }).collect::<Vec<_>>(), 0.10) }
        "snare" => (mono(0.5, |t, _| {
            let modes = [(186.0, 21.0, 0.9), (281.0, 27.0, 0.5), (412.0, 36.0, 0.35), (655.0, 48.0, 0.22)].iter().map(|&(h, d, a): &(f32, f32, f32)| (TAU * h * (1.0 + 0.05 * (-t * 80.0).exp()) * t).sin() * a * (-t * d).exp()).sum::<f32>();
            let n = r.noise(); let (_, b, _) = f.run(n, 4300.0, 0.6); let (_, _, h) = g.run(n, 2500.0, 0.7);
            modes * 0.75 + (b * 0.7 + h * 0.35) * ((-t * 15.0).exp() * 0.75 + (-t * 90.0).exp() * 0.8)
        }), 0.26),
        "rim" => (mono(0.12, |t, _| { let (_, b, _) = f.run(r.noise() * (-t * 260.0).exp(), 1900.0, 3.0); b * 2.0 + (TAU * 820.0 * t).sin() * 0.5 * (-t * 75.0).exp() }), 0.2),
        "clap" => (mono(0.35, |t, _| { let (_, b, _) = f.run(r.noise(), 1500.0, 1.1); let e = if t < 0.024 { (-(t % 0.008) * 300.0).exp() } else { (-(t - 0.024) * 26.0).exp() }; b * e }), 0.3),
        "hat" => (cymbal(0.25, 3200.0, 15000.0, 90, 48.0, &mut r).into_iter().enumerate().map(|(i, x)| { let t = i as f32 / RATE; let (_, _, h) = f.run(r.noise(), 8000.0, 0.8); x + h * 0.5 * (-t * 75.0).exp() }).collect(), 0.06),
        "openhat" => (cymbal(1.0, 2800.0, 15000.0, 120, 5.5, &mut r).into_iter().enumerate().map(|(i, x)| { let t = i as f32 / RATE; let (_, _, h) = f.run(r.noise(), 7000.0, 0.8); x + h * 0.4 * (-t * 7.0).exp() }).collect(), 0.06),
        "crash" => (cymbal(2.8, 700.0, 14000.0, 240, 2.0, &mut r).into_iter().enumerate().map(|(i, x)| { let t = i as f32 / RATE; let (_, _, h) = f.run(r.noise(), 3500.0, 0.7); (x + h * 0.55 * (-t * 4.0).exp()) * (t * 500.0).min(1.0) }).collect(), 0.1),
        "ride" => (cymbal(2.2, 1200.0, 11000.0, 110, 2.6, &mut r).into_iter().enumerate().map(|(i, x)| { let t = i as f32 / RATE; x * 0.55 + ((TAU * 3170.0 * t).sin() + (TAU * 4630.0 * t).sin() * 0.7) * 0.45 * (-t * 14.0).exp() }).collect(), 0.06),
        "cowbell" => (mono(0.4, |t, _| [(562.0, 1.0), (845.0, 0.8), (1490.0, 0.4), (2360.0, 0.25)].iter().map(|&(h, a): &(f32, f32)| (TAU * h * t).sin() * a * (-t * (10.0 + h * 0.008)).exp()).sum()), 0.1),
        "tambourine" => (cymbal(0.35, 5200.0, 15000.0, 80, 16.0, &mut r), 0.1),
        "shaker" => (mono(0.16, |t, _| { let (_, b, _) = f.run(r.noise(), 7400.0, 0.9); b * (t * 40.0).min(1.0) * (-(t - 0.025).max(0.0) * 42.0).exp() }), 0.08),
        tom => { let h = match tom { "lowtom" => 78.0, "midtom" => 112.0, _ => 158.0 }; (drop_tone(0.9, h, h * 1.45, 26.0, 6.5).into_iter().enumerate().map(|(i, x)| { let t = i as f32 / RATE; let (l, _, _) = f.run(r.noise(), 2600.0, 0.8); x + (TAU * h * 1.59 * t).sin() * 0.3 * (-t * 14.0).exp() + l * 0.4 * (-t * 130.0).exp() }).collect(), 0.18) }
    };
    // A small wooden room: scattered echoes, different in each ear.
    let mut out = both(dry.clone());
    out.resize(dry.len() + (0.28 * RATE) as usize, [0.0; 2]);
    for side in 0..2 { for _ in 0..70 {
        let at = 0.004 + 0.27 * r.next().powi(2);
        let (at, a) = ((at * RATE) as usize, r.noise() * room * (-at * 13.0).exp());
        for (i, x) in dry.iter().enumerate() { out[i + at][side] += x * a; }
    } }
    normalise(out, level(name))
}
