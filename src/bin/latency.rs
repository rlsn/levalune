//! Measures the playing delay on this PC. Plays silence. Add part of a name to measure only that device.
//! `latency beep` plays through every output in turn instead, to find out which one you can hear.
//! `latency beep name` tries every delay on one output: 1 beep the Windows way, then 2 at 10 ms, 3 at 5 ms and 4 at 3 ms.
use levalune::audio::{self, Mode, Render};
use std::sync::atomic::Ordering::Relaxed;

struct Silence;
impl Render for Silence { fn start(&mut self, _: u32, _: &std::sync::Arc<audio::Stats>) {} fn render(&mut self, _: &mut [f32]) {} }

/// So many short beeps, half a second apart.
struct Beeps { count: usize, pitch: f32, rate: f32, at: usize }
impl Render for Beeps {
    fn start(&mut self, rate: u32, _: &std::sync::Arc<audio::Stats>) { self.rate = rate as f32; }
    fn render(&mut self, out: &mut [f32]) {
        for f in out.chunks_exact_mut(2) {
            let t = self.at as f32 / self.rate - 0.3; self.at += 1;
            let (k, t) = ((t / 0.5).floor(), t.rem_euclid(0.5));
            let x = if k >= 0.0 && k < self.count as f32 && t < 0.25 { (t * 100.0).min((0.25 - t) * 100.0).min(1.0) * 0.2 * (std::f32::consts::TAU * self.pitch * t).sin() } else { 0.0 };
            f.fill(x);
        }
    }
}

fn beep() {
    for (i, d) in audio::devices().into_iter().enumerate() {
        let count = i + 1;
        for (label, mode, pitch) in [("LOW beeps, the Windows way", Mode::Shared, 440.0), ("HIGH beeps, the Levalune way", Mode::Exclusive, 880.0)] {
            println!("{}: {count} {label}", d.name);
            match audio::open(Some(d.id.clone()), mode, 5.0, Beeps { count, pitch, rate: 48000.0, at: 0 }) {
                Ok(s) => { std::thread::sleep(std::time::Duration::from_millis(900 + 500 * count as u64)); if s.stats.lost.load(Relaxed) { println!("  stopped early"); } }
                Err(e) => println!("  not available: {e}"),
            }
        }
    }
}

fn beep_delays(name: &str) {
    let Some(d) = audio::devices().into_iter().find(|d| d.name.to_lowercase().contains(name)) else { return println!("No output has \"{name}\" in its name.") };
    println!("{}", d.name);
    for (count, label, mode, ms) in [(1, "the Windows way", Mode::Shared, 0.0), (2, "10 ms", Mode::Exclusive, 10.0), (3, "5 ms", Mode::Exclusive, 5.0), (4, "3 ms", Mode::Exclusive, 3.0)] {
        match audio::open(Some(d.id.clone()), mode, ms, Beeps { count, pitch: 440.0 + 110.0 * count as f32, rate: 48000.0, at: 0 }) {
            Ok(s) => {
                std::thread::sleep(std::time::Duration::from_millis(1100 + 500 * count as u64));
                println!("  {count} beeps, {label}: {} frames at a time{}", s.info.period, if s.stats.lost.load(Relaxed) { ", stopped early" } else { "" });
            }
            Err(e) => println!("  {count} beeps, {label}: not available: {e}"),
        }
    }
}

fn main() {
    if let (Some("beep"), Some(name)) = (std::env::args().nth(1).as_deref(), std::env::args().nth(2)) { return beep_delays(&name.to_lowercase()); }
    if std::env::args().nth(1).as_deref() == Some("beep") { return beep(); }
    let seconds = 3;
    let only = std::env::args().nth(1).unwrap_or_default().to_lowercase();
    for d in audio::devices().into_iter().filter(|d| d.name.to_lowercase().contains(&only)) {
        println!("\n{}{}", d.name, if d.default { "  (default)" } else { "" });
        for (label, mode, ms) in [("shared", Mode::Shared, 0.0), ("exclusive", Mode::Exclusive, 3.0), ("exclusive", Mode::Exclusive, 5.0), ("exclusive", Mode::Exclusive, 10.0)] {
            match audio::open(Some(d.id.clone()), mode, ms, Silence) {
                Err(e) => println!("  {label:9} not available: {e}"),
                Ok(s) => {
                    let ms = |f: f64| f * 1000.0 / s.info.sample_rate as f64;
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    let mut v: Vec<u32> = (0..seconds * 50).map(|_| { std::thread::sleep(std::time::Duration::from_millis(20)); s.stats.latency_frames.load(Relaxed) }).collect();
                    v.sort();
                    println!("  {label:9} {} Hz, period {:.1} ms, delay to device {:.1} ms (worst {:.1}), dropouts {} in {} callbacks", s.info.sample_rate,
                        ms(s.info.period as f64), ms(v[v.len() / 2] as f64), ms(*v.last().unwrap() as f64), s.stats.dropouts.load(Relaxed), s.stats.callbacks.load(Relaxed));
                }
            }
        }
    }
}
