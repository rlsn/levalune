use levalune::{audio, hum::*, theory::parse_key};
use std::time::{Duration, Instant};

const SR: f64 = 48000.0;
/// A voice of sorts: a buzzing source through two vowel resonances, breath, room noise, drifting pitch and vibrato.
/// Notes are (pitch, start, end); each one scoops up into place, and stops for a moment before the next.
#[derive(Clone, Copy)]
struct Singer { seed: u32, off: f64, vib: f64, scoop: f64, noise: f64, wander: f64, click: f64, low: bool }
const PLAIN: Singer = Singer { seed: 1, off: 0.0, vib: 0.0, scoop: 0.0, noise: 0.0005, wander: 0.0, click: 0.0, low: false };
fn sing(notes: &[(u8, f64, f64)], how: &Singer) -> Vec<f32> {
    let end = notes.last().unwrap().2 + 0.5;
    let (mut seed, mut phase, mut slow) = (how.seed, 0f64, 0f64);
    let mut rnd = || { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); seed as f64 / u32::MAX as f64 * 2.0 - 1.0 };
    (0..(end * SR) as usize).map(|i| {
        let t = i as f64 / SR;
        slow += (rnd() - slow) * 0.00012;
        let mut y = rnd() * how.noise;
        if let Some(n) = notes.iter().find(|n| t >= n.1 && t < n.2) {
            let u = t - n.1;
            let m = n.0 as f64 - if how.low { 12.0 } else { 0.0 } + how.off - how.scoop * (-u / 0.045).exp() + how.vib * (std::f64::consts::TAU * 5.5 * t).sin() * (u / 0.3).min(1.0) + slow * how.wander * 60.0;
            let f = 440.0 * 2f64.powf((m - 69.0) / 12.0);
            phase += f / SR;
            let amp = (u / 0.03).min(1.0) * ((n.2 - t) / 0.04).min(1.0) * 0.1;
            for h in 1..16 { let g = f * h as f64; if g > 6000.0 { break; } let vowel = 1.0 / (1.0 + ((g - 500.0) / 250.0).powi(2)) + 0.5 / (1.0 + ((g - 1500.0) / 300.0).powi(2)) + 0.05; y += amp * vowel * (std::f64::consts::TAU * phase * h as f64).sin() / (h as f64).sqrt(); }
            y += amp * 0.03 * rnd();
        }
        if how.click > 0.0 { let u = t % 0.5; y += how.click * (std::f64::consts::TAU * 1175.0 * u).sin() * (-u / 0.017).exp(); }
        y as f32
    }).collect()
}
fn hear(x: &[f32], key: Option<&str>) -> Vec<Hummed> {
    let (mut e, t) = (Ear::default(), Instant::now());
    for (i, c) in x.chunks(480).enumerate() { e.hear(c, 48000, t + Duration::from_millis(i as u64 * 10)); }
    transcribe(&e.sound, e.rate, key.and_then(parse_key).as_ref())
}
/// Twinkle, twinkle, with its repeated notes, at 120 BPM.
fn tune() -> Vec<(u8, f64, f64)> { [60, 60, 67, 67, 69, 69, 67, 65, 65, 64, 64, 62, 62, 60].iter().enumerate().map(|(i, p)| { let s = 0.4 + (i + i / 7) as f64 * 0.5; (*p, s, s + if i % 7 == 6 { 0.93 } else { 0.43 }) }).collect() }
fn check(name: &str, want: &[(u8, f64, f64)], got: &[Hummed]) {
    let show = got.iter().map(|n| format!("{}@{:.2}-{:.2}", n.p, n.start, n.end)).collect::<Vec<_>>().join(" ");
    assert_eq!(got.iter().map(|n| n.p).collect::<Vec<_>>(), want.iter().map(|n| n.0).collect::<Vec<_>>(), "{name}: {show}");
    let late: Vec<f64> = got.iter().zip(want).map(|(g, w)| (g.start - w.1) * 1000.0).collect();
    println!("{name:12} starts off by {:+.0} to {:+.0} ms", late.iter().copied().fold(f64::MAX, f64::min), late.iter().copied().fold(f64::MIN, f64::max));
    assert!(late.iter().all(|l| l.abs() < 60.0) && got.iter().zip(want).all(|(g, w)| (g.end - w.2).abs() < 0.09), "{name}: {show}");
}
#[test] fn hears_a_tune_however_it_is_sung() {
    let t = tune();
    for (name, s) in [("plain", PLAIN), ("flat", Singer { off: -0.4, ..PLAIN }), ("vibrato", Singer { vib: 0.45, ..PLAIN }), ("scooping", Singer { scoop: 2.0, off: 0.2, ..PLAIN }), ("noisy room", Singer { noise: 0.012, ..PLAIN }),
        ("shaky", Singer { wander: 1.0, vib: 0.25, scoop: 1.0, off: 0.3, noise: 0.003, ..PLAIN }), ("low voice", Singer { low: true, vib: 0.2, ..PLAIN }), ("with click", Singer { click: 0.03, vib: 0.2, ..PLAIN })] {
        let mut want = t.clone(); if s.low { for n in &mut want { n.0 -= 12; } }
        check(name, &want, &hear(&sing(&t, &s), None));
    }
}
/// How often shaky singers are read right, over many of them.
#[test] fn most_shaky_singers_are_understood() {
    let t = tune();
    let singers: Vec<Singer> = (0..60).map(|i| Singer { seed: 1000 + i * 77, off: (i % 10) as f64 * 0.1 - 0.45, vib: (i % 4) as f64 * 0.12, scoop: (i % 3) as f64, noise: 0.002, wander: 1.0, click: if i % 2 == 0 { 0.02 } else { 0.0 }, low: i % 5 < 2 }).collect();
    let bad = levalune::listen::each(&singers, |s| {
        let got = hear(&sing(&t, s), None);
        // A whole tune hummed high or low is still the same tune, so compare the steps.
        let steps = |v: Vec<u8>| v.windows(2).map(|w| w[1] as i32 - w[0] as i32).collect::<Vec<_>>();
        let wrong = steps(got.iter().map(|n| n.p).collect()) != steps(t.iter().map(|n| n.0).collect());
        wrong
    });
    let n = bad.iter().filter(|b| **b).count();
    println!("{n} of 60 shaky singers misread somewhere in the tune");
    assert!(n <= 9);
}
#[test] fn legato_runs_and_silence() {
    // Joined notes with no gap between them, down to 150 ms each.
    let n: Vec<(u8, f64, f64)> = [57, 59, 60, 62, 64, 62, 60, 59, 57].iter().enumerate().map(|(i, p)| (*p, 0.3 + i as f64 * 0.18, 0.3 + (i + 1) as f64 * 0.18)).collect();
    let got = hear(&sing(&n, &PLAIN), Some("A minor"));
    assert_eq!(got.iter().map(|x| x.p).collect::<Vec<_>>(), n.iter().map(|x| x.0).collect::<Vec<_>>());
    // A quiet room, talking-level noise, or nothing at all is not a tune.
    assert!(hear(&sing(&[(60, 3.0, 3.01)], &Singer { noise: 0.01, ..PLAIN }), None).is_empty());
    assert!(hear(&vec![0.0; 96000], None).is_empty() && hear(&[], None).is_empty() && transcribe(&[0.0; 10], 0.0, None).is_empty());
    let clicks: Vec<f32> = sing(&[(60, 0.0, 0.0001), (60, 5.0, 5.0001)], &Singer { click: 0.05, ..PLAIN });
    assert!(hear(&clicks, None).is_empty(), "{:?}", hear(&clicks, None));
}
#[test] fn lost_sound_keeps_the_time_and_marks_give_beats() {
    let x = sing(&[(64, 1.0, 1.6)], &PLAIN);
    let (mut e, t) = (Ear::default(), Instant::now());
    // 200 ms go missing before the note.
    for (i, c) in x.chunks(480).enumerate().filter(|(i, _)| !(40..60).contains(i)) { e.hear(c, 48000, t + Duration::from_millis(i as u64 * 10)); }
    let n = transcribe(&e.sound, e.rate, None);
    assert!(n.len() == 1 && (n[0].start - 1.0).abs() < 0.05, "{n:?}");
    let ms = |m| t + Duration::from_millis(m);
    let marks = [(ms(100), -1.0), (ms(200), -0.8), (ms(300), -0.6)];
    for (m, b) in [(150, -0.9), (500, -0.2), (0, -1.2)] { assert!((beat(&marks, ms(m)).unwrap() - b).abs() < 1e-6); }
    assert!(beat(&marks[..1], t).is_none());
}
/// The real capture path, listening to an output device playing far below hearing. Run by hand; no microphone is opened.
#[test] #[ignore] fn captures_real_sound() {
    struct Quiet(f32, f32);
    impl audio::Render for Quiet { fn start(&mut self, r: u32, _: &std::sync::Arc<audio::Stats>) { self.1 = r as f32; } fn render(&mut self, o: &mut [f32]) { for f in o.chunks_mut(2) { self.0 = (self.0 + 440.0 / self.1).fract(); f.fill((self.0 * std::f32::consts::TAU).sin() * 0.0004); } } }
    println!("microphones: {:?}", audio::microphones().iter().map(|m| m.name.clone()).collect::<Vec<_>>());
    let d = audio::devices().into_iter().find(|d| !d.default).expect("a second output");
    let _out = audio::open(Some(d.id.clone()), audio::Mode::Shared, 0.0, Quiet(0.0, 48000.0)).unwrap();
    let ear = std::sync::Arc::new(std::sync::Mutex::new(Ear::default()));
    let (e, began) = (ear.clone(), Instant::now());
    let mic = audio::listen(Some(d.id), true, move |x, r, t| { let mut l = e.lock().unwrap(); if l.sound.is_empty() { println!("first packet {:?} after opening, {r} Hz", t.saturating_duration_since(began)); } l.hear(&x.iter().map(|v| v * 300.0).collect::<Vec<_>>(), r, t); }).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    drop(mic);
    let e = ear.lock().unwrap();
    let (secs, real) = (e.sound.len() as f64 / e.rate, began.elapsed().as_secs_f64());
    let n = transcribe(&e.sound, e.rate, None);
    println!("{secs:.2} s of sound in {real:.2} s, heard {n:?}");
    assert!(n.len() == 1 && n[0].p == 69 && secs > real - 0.4);
}
/// Late singers are put back on the beat; the ones on time, and off-beat tunes, stay where they belong.
#[test] fn late_humming_moves_back_onto_the_beat() {
    let tunes: [(&str, &[f64]); 4] = [("plain", &[0.0, 1.0, 2.0, 3.0, 4.0, 6.0, 7.0, 8.0]), ("eighths", &[0.0, 1.0, 1.5, 2.0, 3.0, 3.5, 4.0, 5.0, 6.0, 6.5, 7.0]), ("off-beat", &[0.5, 1.5, 2.0, 2.5, 3.5, 4.5, 5.0, 5.5, 7.5]), ("dotted", &[0.0, 0.75, 1.0, 2.0, 2.75, 3.0, 4.0, 5.0, 5.75, 6.0])];
    let mut seed = 9u32;
    let mut rnd = || { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); seed as f64 / u32::MAX as f64 * 2.0 - 1.0 };
    let snap = |x: f64| (x / 0.25).round() * 0.25;
    for ms in [-45.0, -20.0, 0.0, 30.0, 60.0, 90.0, 120.0, 180.0, 240.0, 320.0] { // first two early, last three Bluetooth
       for bpm in [80.0, 110.0, 158.0] {
        let (mut before, mut after, mut all) = (0, 0, 0);
        for _ in 0..40 { for (_, t) in &tunes {
            let beat = 60.0 / bpm;
            let sung: Vec<f64> = t.iter().map(|b| b + (ms / 1000.0 + rnd() * 0.02) / beat).collect();
            let late = lag(&sung, beat, if ms > 125.0 { Some(0.0) } else { None });
            for (s, b) in sung.iter().zip(t.iter()) { all += 1; before += (snap(*s) == *b) as i32; after += (snap(s - late) == *b) as i32; }
        } }
        // The same with headphones that already admitted to 155 ms: what is left is small.
        if (0.0..125.0).contains(&ms) { let t = tunes[1].1; let sung: Vec<f64> = t.iter().map(|b| b + ms / 1000.0 / (60.0 / bpm)).collect(); let late = lag(&sung, 60.0 / bpm, Some(0.155)); assert!(sung.iter().zip(t).all(|(s, b)| snap(s - late) == *b), "{ms} ms left at {bpm} BPM"); }
        println!("{ms:3} ms late at {bpm} BPM: right place {:3.0}% before, {:3.0}% after", before as f64 / all as f64 * 100.0, after as f64 / all as f64 * 100.0);
        // Wireless delay can pass half a beat, and at speed so can an early start; then a tune that is mostly off the beat reads both ways.
        assert!((after >= before || ms < 0.0) && after as f64 / all as f64 > if (0.0..125.0).contains(&ms) { 0.93 } else { 0.7 }, "{ms} ms late at {bpm} BPM");
    } }
    assert_eq!((lag(&[], 0.5, None), lag(&[1.0], 0.0, Some(0.1))), (0.0, 0.0));
}
/// Headphones with a microphone are not the first choice for humming: opening it spoils how they sound.
#[test] fn a_wired_microphone_comes_before_a_wireless_one() {
    let d = |id: &str, default, bluetooth| audio::Device { id: id.into(), name: id.into(), default, bluetooth };
    let pick = |v: &[audio::Device]| audio::best_microphone(v).map(|d| d.id.clone());
    assert_eq!(pick(&[d("laptop", false, false), d("pods", true, true)]).as_deref(), Some("laptop"));
    assert_eq!(pick(&[d("laptop", false, false), d("usb", true, false), d("pods", false, true)]).as_deref(), Some("usb"));
    assert_eq!((pick(&[d("pods", true, true)]).as_deref(), pick(&[])), (Some("pods"), None));
}
