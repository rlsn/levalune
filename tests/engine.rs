use levalune::{bank, engine::*, instruments::*, recipe, song::*};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SR: f64 = 48000.0;
fn song(steps: &[(&str, Value)]) -> Song { let mut s = Song::new("t"); for (n, a) in steps { s.run(n, a, By::User).unwrap_or_else(|e| panic!("{n}: {e}")); } s }
fn one(inst: &str, notes: &str) -> Song { song(&[("set_song", json!({ "bpm": 120 })), ("add_track", json!({ "instrument": inst, "reverb": 0, "volume": 0 })), ("set_master", json!({ "comp": { "on": false } })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": notes }))]) }
fn mono(x: &[f32]) -> Vec<f32> { x.chunks(2).map(|f| (f[0] + f[1]) * 0.5).collect() }
fn rms(x: &[f32]) -> f32 { (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt() }
/// How strongly one frequency is present.
fn tone(x: &[f32], f: f64) -> f64 {
    let (mut a, mut b) = (0.0, 0.0);
    for (i, v) in x.iter().enumerate() { let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / x.len() as f64).cos(); let p = std::f64::consts::TAU * f * i as f64 / SR; a += *v as f64 * w * p.cos(); b += *v as f64 * w * p.sin(); }
    (a * a + b * b).sqrt()
}

#[test] fn instruments_are_in_tune_and_evenly_loud() {
    let mut report = String::new(); let mut bad = vec![];
    std::thread::scope(|s| {
        let jobs: Vec<_> = // The riser starts quiet and far below its note on purpose.
            INSTRUMENTS.iter().filter(|i| !i.drums && i.id != "noisesweep").map(|i| s.spawn(move || {
            let mut rows = vec![];
            for p in [i.range.0 + 5, (i.range.0 + i.range.1) / 2, i.range.1 - 6] {
                let out = mono(&bounce(&one(i.id, &format!("0 4 {p} 95")), 0.0));
                let cut = &out[14400..62400];
                let f = bank::hz(p as f32) as f64;
                let best = (-60i32..=60).map(|c| c * 2).max_by(|a, b| tone(cut, f * 2f64.powf(*a as f64 / 1200.0)).total_cmp(&tone(cut, f * 2f64.powf(*b as f64 / 1200.0)))).unwrap();
                rows.push((i.id, p, best, 20.0 * rms(&out[..19200]).max(rms(cut)).log10(), out.iter().fold(0f32, |m, x| m.max(x.abs()))));
            }
            rows
        })).collect();
        for j in jobs { for (id, p, cents, level, peak) in j.join().unwrap() {
            report += &format!("{id:8} note {p:3}: {cents:+4} cents, {level:6.1} dB, peak {peak:.2}\n");
            // Stacked synths are detuned on purpose, so their strongest pitch wanders by a few more cents.
            let slack = if matches!(id, "pad" | "strings" | "lead" | "pluck" | "synbass" | "trumpet") { 20 } else if recipe::built_in(id).is_some() { 30 } else { 5 };
            if cents.abs() > slack { bad.push(format!("{id} {p} is {cents} cents off")); }
            if !(-23.0..=-7.0).contains(&level) { bad.push(format!("{id} {p} is at {level:.1} dB")); }
            if !(0.02..0.9).contains(&peak) { bad.push(format!("{id} {p} peaks at {peak}")); }
        } }
    });
    println!("{report}");
    assert!(bad.is_empty(), "{bad:#?}");
}
#[test] fn every_drum_sounds_and_ends() {
    let b = bank::get();
    for (k, kit) in b.kits.iter().enumerate() { for (p, s) in kit {
        let m: Vec<f32> = s.iter().map(|f| f[0]).collect();
        assert!(m.iter().all(|x| x.is_finite()) && rms(&m[..m.len().min(2400)]) > 0.01, "kit {k} drum {p} is silent");
        assert!(m.last().unwrap().abs() < 0.001, "kit {k} drum {p} stops with a click");
    } }
}
fn onsets(x: &[f32]) -> Vec<usize> {
    let (mut out, mut last) = (vec![], -9999i64);
    for (i, v) in x.iter().enumerate() { if v.abs() > 0.03 && i as i64 - last > 4000 { out.push(i); } if v.abs() > 0.03 { last = i as i64; } }
    out
}
#[test] fn notes_land_on_time() {
    let s = song(&[("set_song", json!({ "bpm": 137 })), ("add_track", json!({ "instrument": "kit808", "reverb": 0, "volume": 0 })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "repeat": 8, "drums": { "rim": "X..." } }))]);
    let at = onsets(&mono(&bounce(&s, 0.5)));
    assert_eq!(at.len(), 32);
    for (k, i) in at.iter().enumerate() { let want = k as f64 * 60.0 / 137.0 * SR; assert!((*i as f64 - want).abs() < 60.0, "hit {k} at {i}, wanted {want:.0}"); }
}
#[test] fn loops_wrap_without_gaps() {
    let s = song(&[("set_song", json!({ "bpm": 150 })), ("add_track", json!({ "instrument": "kit808", "reverb": 0, "volume": 0 })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 2, "drums": { "rim": "X..." } })), ("set_loop", json!({ "start_bar": 1, "bars": 1 }))]);
    let shared = Arc::new(Shared::default()); let mut e = Engine::new(shared.clone());
    shared.send(Msg::Plan(Box::new(Slots::default().plan(&s)))); shared.send(Msg::Play(0.0));
    let mut out = vec![0f32; 48000 * 2 * 8]; for b in out.chunks_mut(288) { e.process(b); }
    let at = onsets(&mono(&out));
    assert_eq!(at.len(), 20);
    for w in at.windows(2) { assert!(((w[1] - w[0]) as f64 - 19200.0).abs() < 60.0, "{w:?}"); }
    assert!(shared.position() < 4.0);
}
#[test] fn an_intro_plays_once_and_then_the_loop_repeats() {
    // A hit on beat one of bars 1, 2 and 3; bars 2 and 3 repeat. At 120 a bar is two seconds.
    let s = song(&[("set_song", json!({ "bpm": 120 })), ("add_track", json!({ "instrument": "kit808", "reverb": 0, "volume": 0 })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "drums": { "rim": "X...X..........." } })), ("write_clip", json!({ "track": "t1", "start_bar": 2, "bars": 2, "drums": { "rim": "X..............." } })), ("set_loop", json!({ "start_bar": 2, "bars": 2 }))]);
    let shared = Arc::new(Shared::default()); let mut e = Engine::new(shared.clone());
    shared.send(Msg::Plan(Box::new(Slots::default().plan(&s)))); shared.send(Msg::Play(0.0));
    let mut out = vec![0f32; 48000 * 2 * 11]; for b in out.chunks_mut(288) { e.process(b); }
    let at: Vec<f64> = onsets(&mono(&out)).iter().map(|x| *x as f64 / 48000.0).collect();
    let want = [0.0, 0.5, 2.0, 4.0, 6.0, 8.0, 10.0]; // the second hit of the intro is never heard again
    assert!(at.len() == want.len() && at.iter().zip(want).all(|(a, b)| (a - at[0] - b).abs() < 0.005), "{at:?}");
}
#[test] fn recording_keeps_the_players_timing() {
    // Play on every beat in real time against the engine's clock and see where the notes land.
    let s = song(&[("set_song", json!({ "bpm": 240 })), ("add_track", json!({ "instrument": "piano" }))]);
    let shared = Arc::new(Shared::default()); let mut e = Engine::new(shared.clone()); let mut slots = Slots::default();
    shared.send(Msg::Plan(Box::new(slots.plan(&s)))); shared.send(Msg::Live(slots.slot("t1"))); shared.send(Msg::Record(0.0, 4.0));
    let (block, t0, mut fair) = (96usize, Instant::now(), vec![]);
    let mut buf = vec![0f32; block * 2]; let mut done = 0u64; let mut next = 0;
    while t0.elapsed() < Duration::from_millis(3200) {
        // A sound card keeps going while a busy computer pauses this test, so catch up before anything is played.
        while (done as f64 / SR) < t0.elapsed().as_secs_f64() { e.process(&mut buf); done += block as u64; }
        // The player strikes on beats 0..7, which begin one second (four beats) in.
        let due = Duration::from_millis(1000 + next * 250);
        if next < 8 && t0.elapsed() >= due {
            let at = t0 + due; shared.send(Msg::On { p: 60 + next as u8, v: 90, at }); shared.send(Msg::Off { p: 60 + next as u8, at: at + Duration::from_millis(1) });
            e.process(&mut buf); done += block as u64; next += 1;
            // Paused in the middle of a note, the test's own clock is off, and that says nothing about the engine.
            fair.push((t0.elapsed().as_secs_f64() - done as f64 / SR).abs() < 0.003);
        }
        std::hint::spin_loop();
    }
    let on: Vec<Played> = std::iter::from_fn(|| shared.played.pop()).filter(|p| p.on).collect();
    assert_eq!(on.len(), 8);
    assert!(fair.iter().filter(|f| **f).count() >= 5, "too busy to measure: {fair:?}");
    for (k, p) in on.iter().enumerate().filter(|(k, _)| fair[*k]) { let ms = (p.beat - k as f64) * 250.0; assert!(ms.abs() < 6.0, "note {k} landed {ms:.1} ms off"); }
}
#[test] fn a_crawling_device_is_noticed() {
    use levalune::audio::crawling;
    assert!(crawling(1.0, 0.18, 0.01) && !crawling(1.0, 0.99, 0.3));
    assert!(!crawling(1.0, 0.6, 0.98), "the song is too heavy, and the device is fine");
}
#[test] fn a_big_song_is_light_work() {
    let mut steps = vec![("set_song", json!({ "bpm": 120 }))];
    for i in 0..24 { steps.push(("add_track", json!({ "instrument": INSTRUMENTS[i % 11].id, "comp": { "on": true }, "eq": { "low": 3, "mid": -2, "high": 2 }, "delay": 0.1 }))); }
    let mut s = song(&steps);
    for t in 1..=24 { s.run("write_clip", &json!({ "track": format!("t{t}"), "start_bar": 1, "bars": 1, "repeat": 4, "notes": "0 2 48,52,55,59 90; 2 2 45,52,57,60 90" }), By::User).unwrap(); }
    let t = Instant::now(); let out = bounce(&s, 0.0); let took = t.elapsed().as_secs_f64();
    let load = took / (out.len() as f64 / 2.0 / SR) * 100.0;
    println!("24 tracks, 96 notes at once: {load:.0}% of real time");
    assert!(out.iter().all(|x| x.is_finite() && x.abs() <= 0.9));
    // GitHub's shared machines are slow and busy, so there it only has to keep up.
    let most = if std::env::var_os("CI").is_some() { 100.0 } else { 40.0 };
    if !cfg!(debug_assertions) { assert!(load < most, "{load}%"); }
}
#[test] fn mute_and_stop_go_silent() {
    let mut s = one("pad", "0 4 C4,E4,G4 100"); s.run("update_track", &json!({ "track": "t1", "mute": true }), By::User).unwrap();
    assert!(rms(&bounce(&s, 0.0)) < 1e-6);
}

/// Noise-like test signal through the cut filters: what is past the cut goes, what is inside stays.
#[test] fn cut_filters_remove_what_is_past_them() {
    use levalune::{fx::EqFx, song::Eq};
    let level = |eq: &Eq, f: f32| {
        let mut fx = EqFx::default();
        let mut b: Vec<[f32; 2]> = (0..48000).map(|n| [(n as f32 * f * std::f32::consts::TAU / 48000.0).sin(); 2]).collect();
        for c in b.chunks_mut(256) { fx.run(eq, 48000.0, c); }
        10.0 * (b[24000..].iter().map(|x| x[0] * x[0]).sum::<f32>() / 24000.0 * 2.0).log10()
    };
    let eq = Eq { high_cut: 1000.0, low_cut: 100.0, ..Eq::default() };
    for (f, want) in [(320.0, 0.0), (1000.0, -3.0), (2000.0, -12.3), (4000.0, -24.5), (100.0, -3.0), (50.0, -12.3)] { let got = level(&eq, f); assert!((got - want).abs() < 0.8, "{f} Hz: {got} dB, expected {want}"); }
    assert!(level(&Eq::default(), 10000.0).abs() < 0.01 && level(&Eq { on: false, ..eq }, 4000.0).abs() < 0.01);
}
/// BS.1770 defines a 997 Hz sine at 0 dBFS in one channel as -3.01 LUFS, so in both it is 0.
#[test] fn loudness_matches_the_standard() {
    let s: Vec<f32> = (0..48000 * 3).flat_map(|n| [(n as f64 * 997.0 * std::f64::consts::TAU / 48000.0).sin() as f32 * 0.1; 2]).collect();
    let m = levalune::engine::measure(&s);
    assert!((m.lufs + 20.0).abs() < 0.1 && (m.peak + 20.0).abs() < 0.1, "{} {}", m.lufs, m.peak);
    assert!(m.bands[1] > m.bands[0] + 10.0 && m.bands[1] > m.bands[2] + 10.0);
}

#[test] fn tempo_changes_move_the_notes() {
    let s = song(&[("set_song", json!({ "bpm": 120 })), ("add_track", json!({ "instrument": "kit808", "reverb": 0, "volume": 0 })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "repeat": 4, "drums": { "rim": "X..." } })),
        ("set_tempo", json!({ "changes": [{ "bar": 2, "bpm": 80 }, { "bar": 4, "bpm": 160, "gradual": true }] }))]);
    let out = mono(&bounce(&s, 0.5));
    let at = onsets(&out);
    assert_eq!(at.len(), 16);
    for (i, a) in at.iter().enumerate() { let want = s.tempo().seconds(0.0, i as f64); let got = (a - at[0]) as f64 / SR; assert!((got - want).abs() < 0.004, "beat {i}: {got:.4} s, expected {want:.4}"); }
}
#[test] fn volume_and_filter_lines_are_heard() {
    let base = |set: &str, points: &str| { let mut s = one("organ", "0 4 A4 90"); s.run("update_clip", &json!({ "clip": "c2", "total_bars": 4 }), By::User).unwrap(); s.run("automate", &json!({ "track": "t1", "setting": set, "points": points }), By::Ai).unwrap(); mono(&bounce(&s, 1.0)) };
    let at = |x: &[f32], bar: f64| rms(&x[((bar - 1.0) * 96000.0) as usize + 24000..][..24000]);
    let v = base("volume", "2 0; 4 -24");
    let db = |a: f32, b: f32| 20.0 * (a / b).log10();
    assert!((db(at(&v, 2.625), at(&v, 1.0)) + 12.0).abs() < 0.8, "{}", db(at(&v, 2.625), at(&v, 1.0)));
    assert!(db(at(&v, 4.25), at(&v, 1.0)).abs() < 0.5, "back at the fader after the line ends");
    // A fade to the very end must not come back while the last note rings.
    let f = base("volume", "4 0; 5 -60");
    assert!(rms(&f[4 * 96000..]) < 0.002, "{}", rms(&f[4 * 96000..]));
    let c = base("high_cut", "2 300; 4 20000");
    let bright = |bar: f64| tone(&c[((bar - 1.0) * 96000.0) as usize + 4800..][..9600], 1760.0);
    assert!(bright(2.0) < bright(1.0) * 0.1 && bright(3.8) > bright(1.0) * 0.7, "{} {} {}", bright(1.0), bright(2.0), bright(3.8));
}
#[test] fn notes_slide_and_shake() {
    let pitch = |x: &[f32], near: f64| (-100i32..=100).map(|c| c * 5).max_by(|a, b| tone(x, near * 2f64.powf(*a as f64 / 1200.0)).total_cmp(&tone(x, near * 2f64.powf(*b as f64 / 1200.0)))).unwrap();
    for id in ["trumpet", "bass", "organ"] {
        let (p, f) = if id == "bass" { ("A3", 220.0) } else { ("A4", 440.0) };
        let b = mono(&bounce(&one(id, &format!("0 2 {p} 100 in-12 out-12 vib0")), 0.0));
        // One second long: starts an octave down, sits on the note, ends an octave down.
        let part = |from: f64, len: f64| &b[(from * SR) as usize..((from + len) * SR) as usize];
        assert!(tone(part(0.0, 0.05), f / 2.0) > tone(part(0.0, 0.05), f), "{id} did not start low");
        assert!(pitch(part(0.3, 0.3), f).abs() <= 10, "{id} is {} cents off", pitch(part(0.3, 0.3), f));
        assert!(tone(part(0.955, 0.045), f / 2.0) > tone(part(0.955, 0.045), f) * 1.2, "{id} did not fall");
    }
    let plain = mono(&bounce(&one("organ", "0 4 A4 100"), 0.0)); let shaken = mono(&bounce(&one("organ", "0 4 A4 100 vib80"), 0.0));
    assert!(tone(&shaken[48000..86400], 440.0) < 0.6 * tone(&plain[48000..86400], 440.0));
}
/// The share of sound in each harmonic, printed for tuning; a trumpet's strongest ones sit near 1 to 1.5 kHz.
#[test] fn the_trumpet_is_brassy() {
    let mut spec = vec![];
    for (p, v) in [("A4", 60), ("A4", 110), ("A5", 100), ("E6", 100)] {
        let out = mono(&bounce(&one("trumpet", &format!("0 4 {p} {v} vib0")), 0.0));
        let f = bank::hz(levalune::theory::parse_pitch(p).unwrap() as f32) as f64;
        let h: Vec<f64> = (1..=12).filter(|k| *k as f64 * f < 16000.0).map(|k| (0..8).map(|i| tone(&out[24000 + i * 3000..][..3000], f * k as f64)).sum()).collect(); // short windows, because the two detuned waves drift apart
        let top = h.iter().fold(0.0f64, |a, b| a.max(*b));
        println!("{p} {v:3}: {}", h.iter().map(|x| format!("{:.0}", 20.0 * (x / top).log10())).collect::<Vec<_>>().join(" "));
        spec.push(h.iter().map(|x| 20.0 * (x / top).log10()).collect::<Vec<_>>());
    }
    assert!(spec[1][5] > spec[0][5] + 3.0, "harder notes must be brighter");
    assert!(spec[1][1] > -4.0 && spec[1][2] > -6.0 && spec[1][9] < -14.0, "{:?}", spec[1]);
}
