//! Turns humming into notes. One voice at a time; the sound itself is thrown away afterwards.
use crate::theory::{Key, detect_key};
use std::time::Instant;

/// Everything is worked out at about this rate, which is plenty for a voice.
const RATE: u32 = 16000;
/// Time between looks at the pitch, in seconds.
const HOP: f64 = 0.01;
const LOW: f32 = 65.0;
const HIGH: f32 = 1000.0;
/// Looking higher than anyone hums keeps the metronome's click from passing for a note an octave below it.
const TOP: f32 = 2400.0;
/// Ten minutes; nobody hums longer, and a forgotten microphone should not fill the memory.
const MOST: usize = RATE as usize * 600;

/// A hummed note: pitch, start and end in seconds, and how loud from 1 to 127.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hummed { pub p: u8, pub start: f64, pub end: f64, pub v: u8 }

/// Collects microphone sound, thinned out to what pitch finding needs.
#[derive(Default)]
pub struct Ear { pub sound: Vec<f32>, pub rate: f64, pub began: Option<Instant>, filter: Vec<f32>, past: Vec<f32>, step: usize, phase: usize }
impl Ear {
    pub fn hear(&mut self, x: &[f32], rate: u32, at: Instant) {
        if self.began.is_none() {
            self.step = (rate as f64 / RATE as f64).round().max(1.0) as usize;
            self.rate = rate as f64 / self.step as f64;
            // A windowed low-pass, so nothing above the new range folds back into it.
            let n = 16 * self.step + 1;
            let (mid, cut) = ((n / 2) as f64, 0.42 / self.step as f64);
            let mut f: Vec<f64> = (0..n).map(|i| { let t = i as f64 - mid; let s = if t == 0.0 { 2.0 * cut } else { (std::f64::consts::TAU * cut * t).sin() / (std::f64::consts::PI * t) }; s * (0.5 + 0.5 * (std::f64::consts::PI * t / (mid + 1.0)).cos()) }).collect();
            let sum: f64 = f.iter().sum();
            f.iter_mut().for_each(|v| *v /= sum);
            self.filter = f.into_iter().map(|v| v as f32).collect();
            self.past = vec![0.0; n - 1];
            self.began = at.checked_sub(std::time::Duration::from_secs_f64(mid / rate as f64)).or(Some(at));
        }
        // Sound can go missing when the computer is busy. Keep the clock right by leaving silence in its place.
        let due = (at.saturating_duration_since(self.began.unwrap()).as_secs_f64() * self.rate) as usize;
        if due > self.sound.len() + (self.rate * 0.06) as usize { self.sound.resize(due.min(MOST), 0.0); }
        if self.sound.len() >= MOST { return; }
        self.past.extend_from_slice(x);
        let n = self.filter.len();
        while self.phase + n <= self.past.len() { self.sound.push(self.past[self.phase..self.phase + n].iter().zip(&self.filter).map(|(a, b)| a * b).sum()); self.phase += self.step; }
        let used = self.phase.min(self.past.len());
        self.past.drain(..used);
        self.phase -= used;
    }
    /// What is being hummed right now, for the display: pitch if there is one, and loudness from 0 to 1.
    pub fn now(&self) -> (Option<u8>, f32) {
        let n = size(self.rate);
        if self.rate == 0.0 || self.sound.len() < n { return (None, 0.0); }
        let x = &self.sound[self.sound.len() - n..];
        let level = rms(x);
        let l = pitch(x, self.rate);
        (if level > 0.003 && l.1 > 0.8 { Some(midi(l.0).round().clamp(0.0, 127.0) as u8) } else { None }, ((20.0 * (level + 1e-6).log10() + 60.0) / 50.0).clamp(0.0, 1.0))
    }
}

fn rms(x: &[f32]) -> f32 { (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt() }
fn midi(hz: f32) -> f32 { 69.0 + 12.0 * (hz / 440.0).log2() }
fn window(rate: f64) -> usize { (rate * 0.026) as usize }
fn longest(rate: f64) -> usize { (rate / LOW as f64) as usize + 2 }
/// Samples needed for one look at the pitch.
fn size(rate: f64) -> usize { window(rate) + longest(rate) }

/// Finds the pitch of a short stretch of sound in Hz, and how sure that is from 0 to 1.
/// It compares the sound with itself, shifted by every possible period (the YIN method).
fn pitch(x: &[f32], rate: f64) -> (f32, f32) {
    let (w, most, least) = (window(rate), longest(rate), (rate / TOP as f64) as usize);
    if x.len() < w + most { return (0.0, 0.0); }
    let (mut d, mut sum) = ([1f32; 600], 0f32);
    let most = most.min(599);
    for t in 1..=most {
        let mut e = 0.0;
        for i in 0..w { let q = x[i] - x[i + t]; e += q * q; }
        sum += e;
        d[t] = if sum > 0.0 { e * t as f32 / sum } else { 1.0 };
    }
    // The first good match is the period; later ones are whole multiples of it.
    let dip = |t: usize| d[t] <= d[t - 1] && d[t] <= d[t + 1];
    let best = (least.max(2)..most).filter(|t| dip(*t)).find(|t| d[*t] < 0.12).or_else(|| {
        let low = (least.max(2)..most).filter(|t| dip(*t)).min_by(|a, b| d[*a].total_cmp(&d[*b]))?;
        (least.max(2)..=low).filter(|t| dip(*t)).find(|t| d[*t] < d[low] + 0.04)
    });
    let Some(t) = best else { return (0.0, 0.0) };
    let (a, b, c) = (d[t - 1], d[t], d[t + 1]);
    let bend = a - 2.0 * b + c;
    let fine = t as f32 + if bend > 1e-9 { ((a - c) / (2.0 * bend)).clamp(-0.5, 0.5) } else { 0.0 };
    let hz = rate as f32 / fine;
    if hz > HIGH { (0.0, 0.0) } else { (hz, (1.0 - b).clamp(0.0, 1.0)) }
}

#[derive(Clone, Copy)]
struct Look { m: f32, sure: f32, db: f32 }

/// Reads the notes out of hummed sound. `key` helps with notes that fall between two pitches.
pub fn transcribe(sound: &[f32], rate: f64, key: Option<&Key>) -> Vec<Hummed> {
    let (need, hop) = (size(rate), rate * HOP);
    if rate < 8000.0 || sound.len() < need { return vec![]; }
    // Take out rumble and the constant offset some microphones have.
    let (mut slow, k) = (0f32, 1.0 - (-std::f32::consts::TAU * 50.0 / rate as f32).exp());
    let clean: Vec<f32> = sound.iter().map(|x| { slow += (x - slow) * k; x - slow }).collect();
    let count = ((clean.len() - need) as f64 / hop) as usize + 1;
    let jobs: Vec<usize> = (0..count.div_ceil(500)).collect();
    let mut looks: Vec<Look> = crate::listen::each(&jobs, |j| (j * 500..(j * 500 + 500).min(count)).map(|i| {
        let from = (i as f64 * hop) as usize;
        let (hz, sure) = pitch(&clean[from..from + need], rate);
        // Loudness from the middle of the same stretch, over a short time so gaps between notes show.
        let mid = from + need / 2; let half = (rate * 0.012) as usize;
        Look { m: if hz > 0.0 { midi(hz) } else { 0.0 }, sure, db: 20.0 * (rms(&clean[mid - half..mid + half]) + 1e-7).log10() }
    }).collect::<Vec<_>>()).into_iter().flatten().collect();

    // Louder than the room, and not far below the singer's own level.
    let mut levels: Vec<f32> = looks.iter().map(|l| l.db).collect();
    levels.sort_by(f32::total_cmp);
    let at = |q: f64| levels[((levels.len() - 1) as f64 * q) as usize];
    let gate = (at(0.98) - 32.0).max((at(0.08) + 9.0).min(at(0.98) - 14.0)).max(-62.0);
    let voice: Vec<bool> = looks.iter().map(|l| l.db >= gate && l.sure > 0.35).collect(); // a quick slide blurs the pitch, but it is still the voice
    for l in &mut looks { if l.db < gate || l.sure < 0.72 { l.sure = 0.0; } }
    // A look that disagrees with both neighbours is a slip of the pitch finder.
    let raw: Vec<Look> = looks.clone();
    for i in 1..looks.len().saturating_sub(1) { let mut v = [raw[i - 1], raw[i], raw[i + 1]]; if v.iter().all(|l| l.sure > 0.0) { v.sort_by(|a, b| a.m.total_cmp(&b.m)); looks[i].m = v[1].m; } }
    if looks.iter().filter(|l| l.sure > 0.0).count() < 6 { return vec![]; }

    // People hum in tune with themselves, not with a piano: find how far off they are on the whole.
    let steady: Vec<f32> = looks.windows(5).filter(|w| w.iter().all(|l| l.sure > 0.0) && (w[4].m - w[0].m).abs() < 0.25).map(|w| w[2].m).collect();
    let (s, c) = steady.iter().map(|m| (m * std::f32::consts::TAU).sin_cos()).fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
    let agree = (s * s + c * c).sqrt() / steady.len().max(1) as f32;
    let off = if agree > 0.15 { s.atan2(c) / std::f32::consts::TAU } else { 0.0 };
    for l in &mut looks { l.m -= off; }

    let first = follow(&looks, key);
    // With no key given, the tune itself usually makes it plain.
    let found = if key.is_none() && first.len() >= 6 { detect_key(first.iter().map(|n| (n.0, (n.2 - n.1) as f64 * HOP * 2.0))) } else { None };
    let notes = match &found { Some(k) => follow(&looks, Some(k)), None => first };

    // Sliding up into a note belongs to the note, so it starts where the voice does.
    let mut done = 0;
    let notes: Vec<_> = notes.into_iter().map(|(p, from, to)| { let mut a = from; while a > done && from - a < 16 && voice[a - 1] { a -= 1; } done = to; (p, a, to) }).collect();
    // The same goes for a slide slow enough to touch the pitch below on its way.
    let mut joined: Vec<(u8, usize, usize)> = vec![];
    // And a held note that wavers across the line between two pitches is one note: a real step is a whole semitone.
    let centre = |a: usize, b: usize| { let mut v: Vec<f32> = looks[a..b].iter().filter(|l| l.sure > 0.0).map(|l| l.m).collect(); v.sort_by(f32::total_cmp); v.get(v.len() / 2).copied().unwrap_or(0.0) };
    for n in notes {
        let alone = joined.len() < 2 || joined[joined.len() - 2].2 < joined[joined.len() - 1].1; // follows silence
        match joined.last_mut() {
            Some(l) if alone && l.2 == n.1 && l.0 + 1 == n.0 && l.2 - l.1 < 18 && (n.2 - n.1) * 2 > (l.2 - l.1) * 3 => *l = (n.0, l.1, n.2),
            Some(l) if l.2 == n.1 && l.2 - l.1 < 12 && l.0.abs_diff(n.0) <= 2 => *l = (n.0, l.1, n.2),
            Some(l) if l.2 == n.1 && l.0.abs_diff(n.0) == 1 && (centre(l.1, l.2) - centre(n.1, n.2)).abs() < 0.85 => *l = (if n.2 - n.1 > l.2 - l.1 { n.0 } else { l.0 }, l.1, n.2),
            _ => joined.push(n),
        }
    }
    // Settle each note by its middle pitch. One sung cleanly outside the key stays there; one that falls between two pitches goes to the one in key.
    // Between two pitches the tuning is anyone's guess, so find the tuning and the scale that explain the whole tune best together.
    let middles: Vec<f32> = joined.iter().map(|(_, a, b)| centre(a + (b - a) / 4, *b)).collect(); // the end of a note is steadier than its beginning
    let scale = |k: &Key| -> [bool; 12] { std::array::from_fn(|i| k.contains(60 + i as u8)) };
    let scales: Vec<[bool; 12]> = match key { Some(k) => vec![scale(k)], None if joined.len() >= 5 => (0..12).map(|root| scale(&Key { root, minor: false, name: String::new() })).collect(), None => vec![[true; 12]] };
    let near = |c: f32, s: &[bool; 12]| (c.floor() as i32 - 1..=c.floor() as i32 + 2).filter(|q| s[q.rem_euclid(12) as usize]).map(|q| (c - q as f32).abs()).fold(1.0, f32::min);
    let (mut best, mut shift, mut fits) = (f32::MAX, 0.0, [true; 12]);
    for s in &scales { for step in -12..=12 {
        let o = step as f32 * 0.05;
        let miss: f32 = middles.iter().zip(&joined).map(|(c, n)| { let d = near(c - o, s); (d * d).min(0.4) * ((n.2 - n.1) as f32).sqrt() }).sum::<f32>() * (1.0 + o.abs() * 0.4) + o.abs() * 0.02;
        if miss < best { (best, shift, fits) = (miss, o, *s); }
    } }
    let mut notes: Vec<(u8, usize, usize)> = vec![];
    for ((p, a, b), c) in joined.into_iter().zip(middles) {
        let far = |q: i32| (c - shift - q as f32).abs() + if fits[q.rem_euclid(12) as usize] { 0.0 } else { 0.36 };
        let p = (p as i32 - 1..=p as i32 + 1).filter(|q| (0..128).contains(q)).min_by(|x, y| far(*x).total_cmp(&far(*y))).unwrap_or(p as i32) as u8;
        match notes.last_mut() { Some(l) if l.2 == a && l.0 == p => l.2 = b, _ => notes.push((p, a, b)) }
    }
    let notes: Vec<(u8, usize, usize)> = notes.into_iter().flat_map(|n| split(&looks, n)).filter(|n| (n.2 - n.1) as f64 * HOP >= 0.07).collect();
    let loud = |n: &(u8, usize, usize)| looks[n.1..n.2].iter().map(|l| l.db).fold(-200f32, f32::max);
    let mut all: Vec<f32> = notes.iter().map(loud).collect();
    all.sort_by(f32::total_cmp);
    let middle = all.get(all.len() / 2).copied().unwrap_or(0.0);
    // Each look is centred half its length after it begins.
    let time = |i: usize| (i as f64 * hop + need as f64 / 2.0) / rate;
    notes.iter().map(|n| Hummed { p: n.0, start: time(n.1), end: time(n.2), v: (92.0 + (loud(n) - middle) * 2.2).clamp(48.0, 120.0) as u8 }).collect()
}

/// The most likely line of steady notes through a wavering pitch: changing note costs something, and so does being off pitch.
fn follow(looks: &[Look], key: Option<&Key>) -> Vec<(u8, usize, usize)> {
    let (mut lo, mut hi) = (127i32, 0i32);
    for l in looks.iter().filter(|l| l.sure > 0.0) { lo = lo.min(l.m.round() as i32 - 1); hi = hi.max(l.m.round() as i32 + 1); }
    let (lo, hi) = (lo.clamp(0, 127), hi.clamp(0, 127));
    if hi < lo { return vec![]; }
    let n = (hi - lo + 1) as usize; // state n is silence
    let mut cost = vec![0f32; n + 1];
    for (q, c) in cost.iter_mut().enumerate().take(n) { *c = 6.0 + q as f32 * 1e-4; }
    let mut back: Vec<u16> = Vec::with_capacity(looks.len() * (n + 1));
    let enter = |q: usize| 7.0 + if key.is_some_and(|k| !k.contains((lo + q as i32) as u8)) { 3.0 } else { 0.0 };
    for l in looks {
        let best = (0..n).min_by(|a, b| cost[*a].total_cmp(&cost[*b])).unwrap();
        let mut next = vec![0f32; n + 1];
        for q in 0..=n {
            let (mut c, mut from) = (cost[q], q);
            let jump = if q == n { cost[best] + 1.5 } else { cost[best] + enter(q) };
            if best != q && jump < c { (c, from) = (jump, best); }
            if q < n && cost[n] + enter(q) - 3.0 < c { (c, from) = (cost[n] + enter(q) - 3.0, n); }
            let here = match (l.sure > 0.0, q == n) {
                (true, true) => 1.6, (false, true) => 0.0, (false, false) => 1.1,
                (true, false) => { let d = (l.m - (lo + q as i32) as f32).abs(); (d * d * 2.2).min(3.2) }
            };
            next[q] = c + here;
            back.push(from as u16);
        }
        let least = next.iter().copied().fold(f32::MAX, f32::min);
        next.iter_mut().for_each(|c| *c -= least);
        cost = next;
    }
    let mut q = (0..=n).min_by(|a, b| cost[*a].total_cmp(&cost[*b])).unwrap();
    let mut path = vec![0usize; looks.len()];
    for i in (0..looks.len()).rev() { path[i] = q; q = back[i * (n + 1) + q] as usize; }
    let mut out: Vec<(u8, usize, usize)> = vec![];
    let mut i = 0;
    while i < path.len() {
        let j = (i..path.len()).find(|j| path[*j] != path[i]).unwrap_or(path.len());
        if path[i] < n { out.push(((lo + path[i] as i32) as u8, i, j)); }
        i = j;
    }
    out
}

/// The same pitch hummed twice shows as a short dip in loudness, or a consonant, in the middle of one long note.
fn split(looks: &[Look], (p, from, to): (u8, usize, usize)) -> Vec<(u8, usize, usize)> {
    let db: Vec<f32> = (from..to).map(|i| { let w = &looks[i.saturating_sub(1)..(i + 2).min(looks.len())]; w.iter().map(|l| l.db).sum::<f32>() / w.len() as f32 }).collect();
    let (mut out, mut start, mut i) = (vec![], 0, 8);
    while i + 7 < db.len() {
        let before = db[start.max(i.saturating_sub(18))..i].iter().copied().fold(-200f32, f32::max);
        let after = db[i + 1..(i + 16).min(db.len())].iter().copied().fold(-200f32, f32::max);
        let lowest = db[i.saturating_sub(5)..(i + 6).min(db.len())].iter().all(|d| *d >= db[i]);
        if lowest && i - start >= 8 && before - db[i] > 6.0 && after - db[i] > 6.0 {
            // The new note starts where the sound comes back.
            let again = (i..db.len()).find(|k| db[*k] > after - 6.0).unwrap_or(i);
            let gone = (start..=i).rev().find(|k| db[*k] > before - 6.0).unwrap_or(i);
            out.push((p, from + start, from + gone + 1));
            start = again; i = again + 8;
        } else { i += 1; }
    }
    out.push((p, from + start, to));
    out
}

/// Beat being heard at a moment, from marks the engine left while recording.
pub fn beat(marks: &[(Instant, f64)], at: Instant) -> Option<f64> {
    if marks.len() < 2 { return None; }
    let i = marks.partition_point(|m| m.0 <= at).clamp(1, marks.len() - 1);
    let (a, b) = (marks[i - 1], marks[i]);
    let secs = |x: Instant, y: Instant| if y >= x { (y - x).as_secs_f64() } else { -(x - y).as_secs_f64() };
    let span = secs(a.0, b.0);
    (span > 0.0).then(|| a.1 + (b.1 - a.1) * secs(a.0, at) / span)
}

/// How late a whole tune is, in beats. Microphones take a moment, and people start a little after the click they hear.
/// It looks for the one shift that puts most notes on the beat, then on half beats, then on quarters of a beat.
/// Bluetooth headphones play the click late, and the singer follows them. `wireless` is the delay in seconds they own up to,
/// which has been allowed for already; the whole of it is nearer 0.2.
pub fn lag(starts: &[f64], secs_per_beat: f64, wireless: Option<f64>) -> f64 {
    let (usual, most, trust) = match wireless { Some(known) => { let rest = (0.2 - known).max(0.0); (0.05 + rest, 0.22 + rest, 0.45) } None => (0.05, 0.15, 0.25) };
    if starts.is_empty() || !(secs_per_beat > 0.0) { return 0.0; }
    let miss = |late: f64| {
        let off = |x: f64, step: f64| { let r = x.rem_euclid(step); r.min(step - r) };
        let fit: f64 = starts.iter().map(|s| { let x = s - late; off(x, 1.0).min(off(x, 0.5) + 0.06).min(off(x, 0.25) + 0.14).min(0.2) }).sum::<f64>() / starts.len() as f64;
        // With little to go on, assume the usual delay.
        let secs = late * secs_per_beat;
        fit + (secs - usual).abs() * trust + (-secs).max(0.0) * 0.5
    };
    // Eager singers come in a little early, which is rarer. Without that choice they would be moved half a beat instead.
    (-16..=(most / 0.005) as i32).map(|i| i as f64 * 0.005 / secs_per_beat).min_by(|a, b| miss(*a).total_cmp(&miss(*b))).unwrap_or(0.0)
}
