use levalune::{bank, engine::*, fonts, song::*};
use serde_json::json;

const SR: f64 = 48000.0;
fn play(inst: &str, notes: &str) -> Vec<f32> {
    let mut s = Song::new("t");
    for (n, a) in [("set_song", json!({ "bpm": 120 })), ("add_track", json!({ "instrument": inst, "reverb": 0, "volume": 0 })), ("set_master", json!({ "comp": { "on": false } })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": notes }))] { s.run(n, &a, By::User).unwrap(); }
    bounce(&s, 0.5).chunks(2).map(|f| (f[0] + f[1]) * 0.5).collect()
}
fn rms(x: &[f32]) -> f32 { (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt() }
/// Pitch in cents from the expected one, by comparing the sound with itself one period later.
fn cents(x: &[f32], f: f64) -> f64 {
    let score = |c: f64| { let lag = SR / (f * 2f64.powf(c / 1200.0)); let (mut a, mut b, mut e) = (0.0, 0.0, 0.0); for i in 0..x.len() - lag as usize - 2 { let p = i as f64 + lag; let k = p as usize; let y = x[k] as f64 + (x[k + 1] - x[k]) as f64 * (p - k as f64); a += x[i] as f64 * y; b += x[i] as f64 * x[i] as f64; e += y * y; } a / (b * e).sqrt().max(1e-12) };
    (-60..=60).map(|c| c as f64 * 5.0).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap()
}

/// The set that comes with Windows: every melodic instrument sounds, and the ones with a clear pitch are in tune.
#[test] fn windows_instruments_play_in_tune() {
    let Some(pack) = fonts::packs().into_iter().find(|p| p.0 == fonts::WINDOWS) else { return };
    assert!(pack.2.len() > 200 && pack.2.iter().any(|i| i.id == "windows:0:40" && i.label == "Violin"));
    let list: Vec<usize> = (0..112).collect();
    let rows = levalune::listen::each(&list, |p| {
        let (lo, hi) = if (32..40).contains(p) || *p == 58 { ("E2", 40) } else { ("C4", 60) };
        let out = play(&format!("windows:0:{p}"), &format!("0 3 {lo} 100"));
        let cut = &out[14400..38400];
        (*p, cents(cut, bank::hz(hi as f32) as f64), 20.0 * rms(&out[..24000]).log10(), out.iter().fold(0f32, |a, b| a.max(b.abs())))
    });
    let mut off = 0;
    for (p, c, level, peak) in &rows {
        if c.abs() > 15.0 { off += 1; println!("{p:3} {:20} {c:+5.0} cents {level:6.1} dB peak {peak:.2}", fonts::GM[*p]); }
        assert!(*level > -50.0 && level.is_finite() && *peak < 1.0, "{p} {} is at {level} dB, peak {peak}", fonts::GM[*p]);
    }
    let mut l: Vec<f32> = rows.iter().map(|r| r.2).collect(); l.sort_by(f32::total_cmp);
    println!("levels: lowest {:.1}, middle {:.1}, highest {:.1}; {off} off pitch", l[0], l[56], l[111]);
    assert!(off < 16, "{off} instruments are off pitch");
    // Held notes hold, plucked ones fade, and everything stops after its note.
    let held = play("windows:0:48", "0 4 C4 100"); assert!(rms(&held[84000..95000]) > rms(&held[24000..36000]) * 0.5);
    let tail = play("windows:0:40", "0 1 C4 100"); assert!(rms(&tail[90000..]) < 1e-3);
    // The closed hat (42) cuts the open one (46).
    let (open, cut) = (play("windows:128:0", "0 1 A#2 110"), play("windows:128:0", "0 1 A#2 110; 0.5 1 F#2 20"));
    assert!(rms(&cut[20000..30000]) < rms(&open[20000..30000]) * 0.5, "{} {}", rms(&cut[20000..30000]), rms(&open[20000..30000]));
}

/// A tiny SoundFont made here: one looped sine at A4 for a melodic preset and a drum kit.
fn soundfont() -> Vec<u8> {
    let chunk = |id: &[u8], d: Vec<u8>| { let mut o = id.to_vec(); o.extend((d.len() as u32).to_le_bytes()); o.extend(&d); if d.len() % 2 == 1 { o.push(0); } o };
    let list = |kind: &[u8], parts: Vec<Vec<u8>>| { let mut d = kind.to_vec(); for p in parts { d.extend(p); } chunk(b"LIST", d) };
    let name = |n: &str| { let mut b = n.as_bytes().to_vec(); b.resize(20, 0); b };
    let w = |v: &[u16]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let pcm: Vec<u8> = (0..22050).flat_map(|i| (((i as f64 * 441.0 / 22050.0 * std::f64::consts::TAU).sin() * 20000.0) as i16).to_le_bytes()).collect();
    let head = |n: &str, program: u16, bank: u16, bag: u16| [name(n), w(&[program, bank, bag]), vec![0; 12]].concat();
    let mut sample = name("sine"); for v in [0u32, 22050, 1000, 21000, 22050] { sample.extend(v.to_le_bytes()); } sample.extend([69, 0]); sample.extend(w(&[0, 1]));
    let pdta = list(b"pdta", vec![
        chunk(b"phdr", [head("Test Flute", 73, 0, 0), head("Test Kit", 0, 128, 1), head("EOP", 0, 0, 2)].concat()),
        chunk(b"pbag", w(&[0, 0, 1, 0, 2, 0])), chunk(b"pmod", vec![0; 10]), chunk(b"pgen", w(&[41, 0, 41, 0, 0, 0])),
        chunk(b"inst", [name("sine"), w(&[0]), name("EOI"), w(&[1])].concat()), chunk(b"ibag", w(&[0, 0, 2, 0])), chunk(b"imod", vec![0; 10]), chunk(b"igen", w(&[54, 1, 53, 0, 0, 0])),
        chunk(b"shdr", [sample, name("EOS"), vec![0; 26]].concat()),
    ]);
    let body = [b"sfbk".to_vec(), list(b"INFO", vec![chunk(b"INAM", b"Test".to_vec())]), list(b"sdta", vec![chunk(b"smpl", pcm)]), pdta].concat();
    chunk(b"RIFF", body)
}
#[test] fn soundfonts_load_and_broken_ones_do_no_harm() {
    let dir = std::env::temp_dir().join(format!("levalune-test-sf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let good = soundfont();
    let file = dir.join("My Pack.sf2");
    std::fs::write(&file, &good).unwrap();
    assert_eq!((fonts::look(&file).unwrap(), fonts::add(&file).unwrap().as_str()), (2, "My-Pack"));
    let pack = fonts::packs().into_iter().find(|p| p.0 == "My-Pack").unwrap();
    assert_eq!(pack.2.iter().map(|i| (i.id, i.label, i.drums)).collect::<Vec<_>>(), [("My-Pack:0:73", "Test Flute", false), ("My-Pack:128:0", "Test Kit", true)]);
    for (n, f) in [("A4", 440.0), ("C5", 523.25), ("A3", 220.0)] {
        let out = play("My-Pack:0:73", &format!("0 3 {n} 100"));
        assert!(cents(&out[9600..38400], f).abs() < 8.0 && rms(&out[60000..70000]) > 0.02, "{n}: {} cents", cents(&out[9600..38400], f)); // still sounding, so the loop works
    }
    // Cut short anywhere, or with bytes turned to nonsense, it gives an error, silence or odd sounds, but never a crash.
    let mut seed = 5u32;
    let mut rnd = |n: usize| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 8) as usize % n };
    let tables = good.len() - 700;
    for k in 0..60 {
        let mut b = good.clone();
        if k % 3 == 0 { b.truncate(if k % 2 == 0 { rnd(good.len()) } else { tables + rnd(700) }); } else { for _ in 0..1 + rnd(12) { let i = if rnd(4) == 0 { rnd(100) } else { tables + rnd(700) }; b[i] = rnd(256) as u8; } }
        let f = dir.join(format!("bad{k}.sf2"));
        std::fs::write(&f, b).unwrap();
        if fonts::add(&f).is_ok() { for i in fonts::packs().into_iter().find(|p| p.0 == format!("bad{k}")).unwrap().2.into_iter().take(4) { let out = play(i.id, "0 1 A4 100; 1 1 C2 100; 2 1 C7 100"); assert!(out.iter().all(|x| x.is_finite() && x.abs() <= 1.0)); } }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
/// A song made with a pack this computer lacks still opens and plays, with the nearest built-in sound.
#[test] fn a_missing_pack_is_replaced() {
    let mut s = Song::new("t");
    s.run("add_track", &json!({ "instrument": "piano" }), By::User).unwrap();
    s.run("write_clip", &json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": "0 4 C4 100" }), By::User).unwrap();
    s.tracks[0].instrument = "gone:0:56".into();
    assert!(rms(&bounce(&s, 0.5)) > 0.01);
    assert!(s.run("add_track", &json!({ "instrument": "kazoo" }), By::Ai).unwrap_err().contains("sounds tool"));
}
/// Recorded and built-in instruments sit at about the same loudness, so swapping one for the other keeps the mix.
#[test] fn recorded_and_built_in_levels_match() {
    if fonts::instrument("windows:0:0").is_none() { return; }
    let loud = |id: &str| { let mut s = Song::new("t"); for (n, a) in [("add_track", json!({ "instrument": id, "reverb": 0 })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 2, "notes": "0 1 A3,C4,E4 90; 1 1 C4 90; 2 2 A3,E4 90; 4 1 C4,E4 90; 5 3 A3,C4 90" }))] { s.run(n, &a, By::User).unwrap(); } measure(&bounce(&s, 0.5)).lufs };
    let mut gaps = vec![];
    for (a, b) in [("piano", 0), ("epiano", 4), ("organ", 16), ("guitar", 25), ("strings", 48), ("trumpet", 56), ("pad", 89), ("lead", 81)] { let (x, y) = (loud(a), loud(&format!("windows:0:{b}"))); println!("{a:8} {x:6.1}  recorded {y:6.1}  {:+.1}", y - x); gaps.push(y - x); }
    gaps.sort_by(f64::total_cmp);
    let mid = (gaps[3] + gaps[4]) / 2.0;
    println!("middle difference {mid:+.1} LU");
    assert!(mid.abs() < 2.0);
}
