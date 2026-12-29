use luna::{bank, engine::*, instruments::*, song::*};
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
        let jobs: Vec<_> = INSTRUMENTS.iter().filter(|i| !i.drums).map(|i| s.spawn(move || {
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
            let slack = if matches!(id, "pad" | "strings" | "lead" | "pluck" | "synbass") { 20 } else { 5 };
            if cents.abs() > slack { bad.push(format!("{id} {p} is {cents} cents off")); }
            if !(-28.0..=-12.0).contains(&level) { bad.push(format!("{id} {p} is at {level:.1} dB")); }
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
#[test] fn recording_keeps_the_players_timing() {
    // Play on every beat in real time against the engine's clock and see where the notes land.
    let s = song(&[("set_song", json!({ "bpm": 240 })), ("add_track", json!({ "instrument": "piano" }))]);
    let shared = Arc::new(Shared::default()); let mut e = Engine::new(shared.clone()); let mut slots = Slots::default();
    shared.send(Msg::Plan(Box::new(slots.plan(&s)))); shared.send(Msg::Live(slots.slot("t1"))); shared.send(Msg::Record(0.0, 4.0));
    let (block, t0) = (240usize, Instant::now());
    let mut buf = vec![0f32; block * 2]; let mut done = 0u64; let mut next = 0;
    while t0.elapsed() < Duration::from_millis(3200) {
        // The player strikes on beats 0..7, which begin one second (four beats) in.
        let due = Duration::from_millis(1000 + next * 250);
        if next < 8 && t0.elapsed() >= due { let at = t0 + due; shared.send(Msg::On { p: 60 + next as u8, v: 90, at }); shared.send(Msg::Off { p: 60 + next as u8, at: at + Duration::from_millis(1) }); next += 1; }
        if (done as f64 / SR) < t0.elapsed().as_secs_f64() { e.process(&mut buf); done += block as u64; }
        std::hint::spin_loop();
    }
    let on: Vec<Played> = std::iter::from_fn(|| shared.played.pop()).filter(|p| p.on).collect();
    assert_eq!(on.len(), 8);
    for (k, p) in on.iter().enumerate() { let ms = (p.beat - k as f64) * 250.0; assert!(ms.abs() < 6.0, "note {k} landed {ms:.1} ms off"); }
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
    if !cfg!(debug_assertions) { assert!(load < 40.0, "{load}%"); }
}
#[test] fn mute_and_stop_go_silent() {
    let mut s = one("pad", "0 4 C4,E4,G4 100"); s.run("update_track", &json!({ "track": "t1", "mute": true }), By::User).unwrap();
    assert!(rms(&bounce(&s, 0.0)) < 1e-6);
}
