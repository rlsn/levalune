//! Writes the song as WAV files: whole, as a loop that repeats without a gap, or taken apart; in any common format and at a chosen loudness.
use crate::bank::{RATE, Rng};
use crate::engine::{measure, render};
use crate::fx::{Tape, db};
use crate::listen::each;
use crate::song::{Res, Song};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Range { #[default] Song, Loop, IntroAndLoop }

/// How a WAV is to be written. The normal way is the whole mix in one 48 kHz, 24-bit stereo file, as loud as it is.
#[derive(Clone, PartialEq, Debug)]
pub struct Wav { pub range: Range, pub parts: Vec<String>, pub rate: u32, pub bits: u16, pub mono: bool, pub loudness: Option<f64> }
impl Default for Wav { fn default() -> Self { Wav { range: Range::Song, parts: vec![], rate: RATE as u32, bits: 24, mono: false, loudness: None } } }

pub const RATES: [u32; 8] = [16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000];
/// The song rings out for this many seconds after its last bar.
const TAIL: f64 = 3.0;
/// Echoes and long releases are gone by then.
const SETTLE: f64 = 8.0;
/// Where a loop joins, this much of its end fades over into what comes before its start.
const JOIN: f64 = 0.025;
/// Players read a little past the end of a loop to smooth it, so an intro's file has a few more frames there.
const SPARE: usize = 64;
/// No louder than -1 dB, which leaves room for what MP3 and streaming do to peaks.
const CEILING: f32 = 0.89;

impl Wav {
    pub fn read(v: &Value) -> Res<Wav> {
        let normal = Wav::default();
        let w = Wav {
            range: match v["range"].as_str().unwrap_or("song") { "song" => Range::Song, "loop" => Range::Loop, "intro_and_loop" => Range::IntroAndLoop, r => return Err(format!("range is song, loop or intro_and_loop, not \"{r}\".")) },
            parts: match &v["parts"] { Value::String(s) => s.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(), p => p.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect() },
            rate: v["rate"].as_f64().map_or(normal.rate, |r| r as u32), bits: v["bits"].as_f64().map_or(normal.bits, |b| b as u16), mono: v["mono"] == true, loudness: v["loudness"].as_f64(),
        };
        if !RATES.contains(&w.rate) { return Err(format!("rate is one of {}.", RATES.map(|r| r.to_string()).join(", "))); }
        if ![16, 24].contains(&w.bits) { return Err("bits is 16 or 24.".into()); }
        if w.loudness.is_some_and(|l| !(-40.0..=-6.0).contains(&l)) { return Err("loudness is between -40 and -6 LUFS. Most music online sits around -14.".into()); }
        Ok(w)
    }
    /// Which tracks and groups get a file of their own: id and name of each. Empty means one file with everything.
    pub fn split(&self, song: &Song) -> Res<Vec<(String, String)>> {
        let word = |w: &str| self.parts.len() == 1 && self.parts[0].eq_ignore_ascii_case(w);
        let all = if word("groups") || word("tracks") {
            let mut out: Vec<(String, String)> = vec![];
            for t in song.tracks.iter().filter(|t| song.heard(t)) {
                let p = match song.group(t).filter(|_| word("groups")) { Some(g) => (g.id.clone(), g.name.clone()), None => (t.id.clone(), t.name.clone()) };
                if !out.contains(&p) { out.push(p); }
            }
            if out.is_empty() { return Err("Every track is muted, so there is nothing to export.".into()); }
            out
        } else {
            self.parts.iter().map(|p| {
                let found = find(song, p).ok_or_else(|| format!("There is no track or group \"{p}\"."))?;
                if !song.tracks.iter().any(|t| song.heard(t) && (t.id == found.0 || t.group.as_deref() == Some(&found.0))) { return Err(format!("\"{}\" is muted, so it is not part of the mix.", found.1)); }
                Ok(found)
            }).collect::<Res<_>>()?
        };
        Ok(all)
    }
}
/// A track or a group, by id or name.
pub fn find(song: &Song, t: &str) -> Option<(String, String)> {
    let mut all = song.tracks.iter().map(|x| (&x.id, &x.name)).chain(song.groups.iter().map(|x| (&x.id, &x.name)));
    all.clone().find(|x| x.0 == t).or_else(|| all.find(|x| x.1.eq_ignore_ascii_case(t))).map(|x| (x.0.clone(), x.1.clone()))
}

/// What came out: seconds, where the loop is, and loudness in LUFS and peak in dB of everything together.
#[derive(Clone, Copy, Debug)]
pub struct Made { pub secs: f64, pub looping: Option<(f64, f64)>, pub lufs: f64, pub peak: f64 }

/// Renders the song, whole or in `parts`, and hands each finished file to `save` with its place in the list.
pub fn run(song: &Song, w: &Wav, parts: &[(String, String)], save: impl Fn(usize, Vec<u8>) -> Res<()> + Sync) -> Res<Made> {
    let (mut song, tempo) = (song.clone(), song.tempo());
    let (a, b) = (song.looping.start, song.looping.end);
    song.looping.on = w.range != Range::Song;
    // Seconds from the start of the rendering: where the file begins, where it goes round, and where it ends.
    let (from, begin, start, end) = if w.range == Range::Song { (0.0, 0.0, 0.0, tempo.seconds(0.0, song.end()) + TAIL) } else {
        if b - a < 0.25 { return Err("Mark the bars to loop first.".into()); }
        if !song.clips.iter().any(|c| c.start < b && c.start + c.length > a) { return Err("There is nothing in the marked bars.".into()); }
        let round = tempo.seconds(a, b);
        // Notes held across either end ring into the loop the first time round but not later, or the other way about.
        let over = [a, b].iter().flat_map(|x| song.tracks.iter().flat_map(|t| song.track_notes(&t.id)).filter(move |n| n.s < *x && n.s + n.d > *x).map(|n| tempo.seconds(*x, n.s + n.d)).collect::<Vec<_>>()).fold(0.0, f64::max);
        let calm = SETTLE + over;
        if w.range == Range::Loop || a < 1e-6 {
            // It has gone round often enough that its start already holds the echoes of its end.
            let at = (calm / round).ceil() * round;
            (a, at, at, at + round)
        } else {
            // The loop begins some bars into the first time round, when nothing of the intro rings any more.
            let (mut later, bar) = (0.0, song.bar());
            let after = |beats: f64| (beats / (b - a)).floor() * round + tempo.seconds(a, a + beats.rem_euclid(b - a));
            while after(later) < calm { later += bar; }
            let at = tempo.seconds(0.0, a) + after(later);
            (0.0, 0.0, at, at + round)
        }
    };
    let loops = w.range != Range::Song;
    let secs = if loops { end + 0.1 } else { end };
    let (mut mix, tape) = render(&song, from, secs, if parts.is_empty() { Tape::Off } else { Tape::Record(vec![]) });
    let heard = |x: f64| ((x * RATE as f64) as usize * 2).min(mix.len());
    let (i, j) = (heard(begin), heard(end));
    // Turned up or down as one, so the parts keep their balance.
    let mut level = match w.loudness { Some(goal) => Some(master(&mix, i..j, goal, w.mono)?), None => None };
    if let Some(l) = &level { raise(&mut mix, l); }
    let all = loudness(&mix[i..j], w.mono);
    let file = |x: Vec<f32>, seed: u32| {
        let mut x = convert(&x, w.rate);
        let at = |s: f64| ((s * w.rate as f64).round() as usize).min(x.len() / 2);
        let (first, turn) = (at(begin), at(start));
        if !loops { return bytes(&x[first * 2..], w, None, seed); }
        let last = turn + ((end - start) * w.rate as f64).round() as usize;
        let fade = ((JOIN * w.rate as f64) as usize).min((last - turn) / 4).min(turn);
        for k in 0..fade { let t = (k + 1) as f32 / (fade + 1) as f32; for c in 0..2 { let (i, j) = ((last - fade + k) * 2 + c, (turn - fade + k) * 2 + c); x[i] += (x[j] - x[i]) * t; } }
        // Alone, a loop is exactly as long as its bars, so it also goes round in players that know nothing of loop points.
        let stop = if turn == first { last } else { for k in 0..SPARE * 2 { x[last * 2 + k] = x[turn * 2 + k]; } last + SPARE };
        bytes(&x[first * 2..stop * 2], w, Some((turn - first, last - first)), seed)
    };
    if parts.is_empty() { save(0, file(mix, 1))?; } else {
        let frames = mix.len() / 2;
        drop(mix);
        let (tape, jobs) = (Arc::new(tape), parts.iter().enumerate().collect::<Vec<_>>());
        for again in [false, true] {
            let peaks = Mutex::new(vec![0f32; frames]);
            each(&jobs, |(n, p)| {
                let (mut x, _) = render(&song.share(&p.0), from, secs, Tape::Replay(tape.clone(), 0));
                if let Some(l) = &level { raise(&mut x, l); }
                for (m, f) in peaks.lock().unwrap().iter_mut().zip(x.chunks_exact(2)) { *m = m.max(f[0].abs()).max(f[1].abs()); }
                save(*n, file(x, *n as u32 + 1))
            }).into_iter().collect::<Res<Vec<()>>>()?;
            // Parts can partly cancel each other, so now and then one of them is louder than the mix. Then all of them give way for that moment, and stay in balance.
            let peaks = peaks.into_inner().unwrap();
            if again || peaks.iter().all(|p| *p < 0.98) { break; }
            let less = limit(peaks.into_iter(), 1.0, 0.97);
            level = Some(match level { Some(l) => l.iter().zip(&less).map(|(a, b)| a * b).collect(), None => less });
        }
    }
    Ok(Made { secs: end - begin, looping: loops.then_some((start - begin, end - begin)), lufs: all.0, peak: all.1 })
}

/// Loudness in LUFS and peak in dB. A mono file is measured as one speaker, as the standard says.
fn loudness(x: &[f32], mono: bool) -> (f64, f64) {
    if !mono { let m = measure(x); return (m.lufs, m.peak); }
    let m = measure(&x.chunks_exact(2).flat_map(|f| [(f[0] + f[1]) * 0.5; 2]).collect::<Vec<_>>());
    (m.lufs - 3.01, m.peak)
}
fn raise(x: &mut [f32], level: &[f32]) { for (f, g) in x.chunks_exact_mut(2).zip(level) { f[0] *= g; f[1] *= g; } }
/// How much to turn each frame up or down to reach a loudness without going over the ceiling.
fn master(mix: &[f32], part: std::ops::Range<usize>, goal: f64, mono: bool) -> Res<Vec<f32>> {
    let now = loudness(&mix[part.clone()], mono).0;
    if now < -60.0 { return Err("There is nothing to hear there, so its loudness cannot be set.".into()); }
    let mut up = goal - now;
    for n in 0.. {
        let level = limit(mix.chunks_exact(2).map(|f| f[0].abs().max(f[1].abs())), db(up as f32), CEILING);
        if n == 4 { return Ok(level); }
        let mut x = mix[part.clone()].to_vec();
        raise(&mut x, &level[part.start / 2..]);
        // The limiter takes some of it back, so ask for a little more.
        let short = goal - loudness(&x, mono).0;
        if short.abs() < 0.05 { return Ok(level); }
        up = (up + short).min(goal - now + 12.0);
    }
    unreachable!()
}
/// The gain of each frame, given how high each one peaks: `up`, and less around those that would go over the ceiling. It sees them coming, so it never bends them.
fn limit(peaks: impl Iterator<Item = f32>, up: f32, ceiling: f32) -> Vec<f32> {
    let (ahead, back) = ((RATE * 0.004) as usize, 1.0 - (-1.0 / (0.12 * RATE)).exp());
    let want: Vec<f32> = peaks.map(|p| (ceiling / (p * up).max(1e-9)).min(1.0)).collect();
    // The lowest gain wanted anywhere in the next moment, rising again slowly.
    let (mut low, mut held, mut g) = (VecDeque::<usize>::new(), Vec::with_capacity(want.len()), 1f32);
    let mut next = 0;
    for i in 0..want.len() {
        while next < want.len() && next <= i + ahead { while low.back().is_some_and(|b| want[*b] >= want[next]) { low.pop_back(); } low.push_back(next); next += 1; }
        while low.front().is_some_and(|f| *f < i) { low.pop_front(); }
        g = want[low[0]].min(g + (1.0 - g) * back);
        held.push(g);
    }
    // Averaging over the same moment rounds the corners and still gets there in time.
    let (mut sum, n) = (held.first().copied().unwrap_or(1.0) as f64 * (ahead + 1) as f64, (ahead + 1) as f64);
    (0..held.len()).map(|i| { sum += held[i] as f64 - held[i.saturating_sub(ahead + 1)] as f64; (sum / n) as f32 * up }).collect()
}

/// To another sample rate, with everything the new one cannot hold taken out first.
pub fn convert(x: &[f32], rate: u32) -> Vec<f32> {
    let from = RATE as u32;
    if rate == from { return x.to_vec(); }
    let gcd = { let (mut a, mut b) = (rate, from); while b > 0 { (a, b) = (b, a % b); } a };
    let (p, q) = ((rate / gcd) as usize, (from / gcd) as usize);
    // A windowed sinc for each of the few positions a new frame can have between two old ones.
    let cut = (rate as f64 / from as f64).min(1.0) * 0.94;
    let half = (40.0 / cut) as isize;
    let table: Vec<Vec<f32>> = (0..p).map(|i| {
        let off = i as f64 / p as f64;
        let mut t: Vec<f64> = (1 - half..=half).map(|k| {
            let d = k as f64 - off;
            let s = if d.abs() < 1e-9 { 1.0 } else { let y = std::f64::consts::PI * d * cut; y.sin() / y };
            let u = std::f64::consts::PI * d / half as f64;
            s * (0.42 + 0.5 * u.cos() + 0.08 * (2.0 * u).cos())
        }).collect();
        let sum: f64 = t.iter().sum();
        for v in &mut t { *v /= sum; }
        t.into_iter().map(|v| v as f32).collect()
    }).collect();
    let n = x.len() / 2;
    let mut out = Vec::with_capacity(n * p / q * 2 + 2);
    for k in 0..n * p / q {
        let (at, t) = ((k * q / p) as isize + 1 - half, &table[k * q % p]);
        let (mut l, mut r) = (0f32, 0f32);
        let lead = (-at).max(0) as usize;
        for (f, w) in x[(at + lead as isize) as usize * 2..].chunks_exact(2).zip(&t[lead.min(t.len())..]) { l += f[0] * w; r += f[1] * w; }
        out.extend([l, r]);
    }
    out
}

/// The file itself. A loop is written where samplers and game engines look for it, from its first frame up to the one after its last.
fn bytes(x: &[f32], w: &Wav, looping: Option<(usize, usize)>, seed: u32) -> Vec<u8> {
    let (channels, wide) = (if w.mono { 1u16 } else { 2 }, w.bits / 8);
    let data = x.len() / 2 * (channels * wide) as usize;
    let extra = if looping.is_some() { 68 } else { 0 };
    let mut o: Vec<u8> = Vec::with_capacity(data + 45 + extra);
    let int = |o: &mut Vec<u8>, n: u32| o.extend(n.to_le_bytes());
    o.extend(b"RIFF"); int(&mut o, (36 + data + data % 2 + extra) as u32); o.extend(b"WAVEfmt "); int(&mut o, 16); o.extend(1u16.to_le_bytes()); o.extend(channels.to_le_bytes());
    int(&mut o, w.rate); int(&mut o, w.rate * (channels * wide) as u32); o.extend((channels * wide).to_le_bytes()); o.extend(w.bits.to_le_bytes()); o.extend(b"data"); int(&mut o, data as u32);
    let mut rng = Rng(seed.wrapping_mul(2654435761) | 1);
    let mut put = |v: f32| {
        if w.bits == 24 { return o.extend(&((v.clamp(-1.0, 1.0) * 8388607.0) as i32).to_le_bytes()[..3]); }
        // A trace of noise keeps quiet fades smooth in 16 bits.
        let v = v * 32767.0 + if v == 0.0 { 0.0 } else { rng.next() - rng.next() };
        o.extend((v.round().clamp(-32768.0, 32767.0) as i16).to_le_bytes());
    };
    for f in x.chunks_exact(2) { if w.mono { put((f[0] + f[1]) * 0.5); } else { put(f[0]); put(f[1]); } }
    if data % 2 == 1 { o.push(0); }
    if let Some((a, b)) = looping {
        o.extend(b"smpl");
        for n in [60, 0, 0, 1_000_000_000 / w.rate, 60, 0, 0, 0, 1, 0, 0, 0, a as u32, b as u32 - 1, 0, 0] { int(&mut o, n); }
    }
    o
}
