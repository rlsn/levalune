//! Measures the playing delay on this PC. Plays silence. Add part of a name to measure only that device.
use levalune::audio::{self, Mode, Render};
use std::sync::atomic::Ordering::Relaxed;

struct Silence;
impl Render for Silence { fn start(&mut self, _: u32, _: &std::sync::Arc<audio::Stats>) {} fn render(&mut self, _: &mut [f32]) {} }

fn main() {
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
