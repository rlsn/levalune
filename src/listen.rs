//! Ears for agents: what each part sounds like in the mix, as numbers and plain warnings.
use crate::bank::RATE;
use crate::engine::{Measure, bounce_part, measure};
use crate::song::{Comp, Eq, Group, Song, Track};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const SIZE: usize = 4096;
/// Third-octave bands, 25 Hz to 20 kHz.
const BANDS: usize = 30;
fn centre(b: usize) -> f64 { 25.0 * 2f64.powf(b as f64 / 3.0) }

pub struct Heard { pub id: String, pub name: String, pub drums: bool, pub measure: Measure, frames: Vec<[f32; BANDS]> }

/// Runs jobs a few at a time, so the sound the user is hearing never runs short of processor.
pub fn each<T: Sync, R: Send>(jobs: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let (next, out) = (AtomicUsize::new(0), Mutex::new(jobs.iter().map(|_| None).collect::<Vec<Option<R>>>()));
    std::thread::scope(|s| for _ in 0..4.min(jobs.len()) { s.spawn(|| loop {
        let i = next.fetch_add(1, Relaxed);
        let Some(j) = jobs.get(i) else { break };
        let r = f(j);
        out.lock().unwrap()[i] = Some(r);
    }); });
    out.into_inner().unwrap().into_iter().flatten().collect()
}

/// Listens to each track by itself, as it goes into the mix, before the master changes it.
pub fn tracks(song: &Song, tracks: &[&Track], from: f64, to: f64) -> Vec<Heard> { parts(song, tracks, &[(from, to)]).pop().unwrap_or_default() }
/// The same for several stretches of the song, playing every track only once.
pub fn parts(song: &Song, tracks: &[&Track], spans: &[(f64, f64)]) -> Vec<Vec<Heard>> { alone(song, &tracks.iter().map(|t| (t.id.as_str(), t.name.as_str(), t.drums())).collect::<Vec<_>>(), spans) }
/// Each group by itself, after its own EQ, compression and fader.
pub fn groups(song: &Song, groups: &[&Group], from: f64, to: f64) -> Vec<Heard> { alone(song, &groups.iter().map(|g| (g.id.as_str(), g.name.as_str(), false)).collect::<Vec<_>>(), &[(from, to)]).pop().unwrap_or_default() }
fn alone(song: &Song, parts: &[(&str, &str, bool)], spans: &[(f64, f64)]) -> Vec<Vec<Heard>> {
    let (from, to) = spans.iter().fold((f64::MAX, 0f64), |a, s| (a.0.min(s.0), a.1.max(s.1)));
    if spans.is_empty() || to <= from { return vec![]; }
    let mut by_track: Vec<_> = each(parts, |&(id, name, drums)| {
        let mut s = song.only(id);
        // Well below the limiter, and put back afterwards.
        (s.master.volume, s.master.pan, s.master.eq, s.master.comp) = (-15.0, 0.0, Eq::default(), Comp::default()); s.master.curves.clear();
        let audio: Vec<f32> = bounce_part(&s, from, to, 0.5).into_iter().map(|x| x * 10f32.powf(15.0 / 20.0)).collect();
        cut(song, &audio, from, spans).into_iter().map(|a| Heard { id: id.into(), name: name.into(), drums, measure: measure(a), frames: spectrum(a) }).collect::<Vec<_>>().into_iter()
    });
    spans.iter().map(|_| by_track.iter_mut().filter_map(Iterator::next).collect()).collect()
}
/// The stretches of a rendering that began at `from`. The last one keeps the ringing at the end.
pub fn cut<'a>(song: &Song, audio: &'a [f32], from: f64, spans: &[(f64, f64)]) -> Vec<&'a [f32]> {
    let (tempo, end) = (song.tempo(), spans.iter().fold(0f64, |a, s| a.max(s.1)));
    let at = |b: f64| ((tempo.seconds(from, b) * RATE as f64) as usize * 2).min(audio.len());
    spans.iter().map(|s| &audio[at(s.0)..if s.1 >= end { audio.len() } else { at(s.1) }]).collect()
}

fn fft(re: &mut [f32; SIZE], im: &mut [f32; SIZE]) {
    let mut j = 0;
    for i in 1..SIZE { let mut bit = SIZE >> 1; while j & bit != 0 { j ^= bit; bit >>= 1; } j |= bit; if i < j { re.swap(i, j); im.swap(i, j); } }
    let mut len = 2;
    while len <= SIZE {
        let step = -std::f64::consts::TAU / len as f64;
        for k in 0..len / 2 {
            let (s, c) = ((step * k as f64).sin() as f32, (step * k as f64).cos() as f32);
            for i in (k..SIZE).step_by(len) {
                let j = i + len / 2;
                let (x, y) = (re[j] * c - im[j] * s, re[j] * s + im[j] * c);
                (re[j], im[j]) = (re[i] - x, im[i] - y);
                re[i] += x; im[i] += y;
            }
        }
        len <<= 1;
    }
}
fn spectrum(audio: &[f32]) -> Vec<[f32; BANDS]> {
    audio.chunks_exact(SIZE * 2).map(|c| {
        let (mut re, mut im) = ([0f32; SIZE], [0f32; SIZE]);
        for (i, f) in c.chunks_exact(2).enumerate() { re[i] = (f[0] + f[1]) * 0.5 * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / SIZE as f32).cos()); }
        fft(&mut re, &mut im);
        let mut out = [0f32; BANDS];
        for i in 1..SIZE / 2 {
            let b = ((i as f64 * RATE as f64 / SIZE as f64 / 25.0).log2() * 3.0).round();
            if (0.0..BANDS as f64).contains(&b) { out[b as usize] += (re[i] * re[i] + im[i] * im[i]) / (SIZE * SIZE) as f32; }
        }
        out
    }).collect()
}
fn hz(f: f64) -> String { if f >= 1000.0 { format!("{:.1} kHz", f / 1000.0) } else { format!("{:.0} Hz", f) } }

/// Parts that may hurt, and parts that get lost behind another.
pub fn warnings(heard: &[Heard], bar_at: impl Fn(f64) -> f64) -> Vec<String> {
    let mut out = vec![];
    let sum = |f: &[f32; BANDS]| f.iter().sum::<f32>();
    let loudest = |h: &Heard| h.frames.iter().map(sum).fold(0f32, f32::max);
    for h in heard.iter().filter(|h| !h.drums) {
        // The ear is most sensitive from about 2.5 to 6 kHz; a part whose weight sits there gets tiring.
        let (gate, mut bars) = (loudest(h) * 0.02, vec![]);
        for (i, f) in h.frames.iter().enumerate() {
            let part = |a: f64, b: f64| (0..BANDS).filter(|k| (a..b).contains(&centre(*k))).map(|k| f[k]).sum::<f32>();
            if sum(f) > gate && part(2400.0, 6500.0) > 0.7 * part(150.0, 2400.0) { bars.push(bar_at(i as f64 * SIZE as f64 / RATE as f64).floor()); }
        }
        let secs = bars.len() as f64 * SIZE as f64 / RATE as f64;
        if secs > 0.6 && h.measure.lufs > -32.0 {
            bars.dedup();
            let list = bars.iter().take(8).map(|b| b.to_string()).collect::<Vec<_>>().join(", ");
            out.push(format!("\"{}\" may sound sharp for {secs:.1} s: most of its sound is at 2.5-6 kHz (bars {list}{}). Lower its high shelf or high cut, or play it lower.", h.name, if bars.len() > 8 { "..." } else { "" }));
        }
    }
    for (i, h) in heard.iter().enumerate().filter(|(_, h)| !h.drums && h.measure.lufs > -60.0) {
        let gate = loudest(h) * 0.003;
        let (mut all, mut lost, mut by, mut band) = (0f64, 0f64, vec![0f64; heard.len()], [0f64; BANDS]);
        for (n, f) in h.frames.iter().enumerate().filter(|(_, f)| sum(f) > gate) {
            for k in 0..BANDS {
                all += f[k] as f64;
                let others: f32 = heard.iter().enumerate().filter(|(j, o)| *j != i && !o.drums).map(|(_, o)| o.frames.get(n).map_or(0.0, |x| x[k])).sum();
                if others > f[k] * 5.0 {
                    lost += f[k] as f64; band[k] += f[k] as f64;
                    for (j, o) in heard.iter().enumerate().filter(|(j, o)| *j != i && !o.drums) { by[j] += (f[k] * o.frames.get(n).map_or(0.0, |x| x[k]) / others) as f64; }
                }
            }
        }
        if all > 0.0 && lost / all > 0.6 {
            let top = |v: &[f64]| v.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |x| x.0);
            out.push(format!("\"{}\" is mostly covered ({:.0}%), above all by \"{}\" around {}. Fine for a background part; otherwise raise it, cut that range in the other, or move it to another octave.", h.name, lost / all * 100.0, heard[top(&by)].name, hz(centre(top(&band)))));
        }
    }
    out
}
