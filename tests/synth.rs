//! The synthesizer voice: bent sines, pulses, falling pitch, repeating movement, vowels, arpeggios, drums and the guitar amplifier.
use levalune::{engine::*, song::*};
use serde_json::{Value, json};
use std::time::Instant;

fn sing(bpm: f64, made: Value, notes: &str) -> Vec<f32> {
    let mut s = Song::new("t"); s.master.comp.on = false;
    for (n, a) in [("set_song", json!({ "bpm": bpm })), ("make_instrument", made), ("update_track", json!({ "track": "t1", "reverb": 0, "volume": -6 })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": notes }))] { s.run(n, &a, By::User).unwrap_or_else(|e| panic!("{n}: {e}")); }
    bounce(&s, 1.0).chunks(2).map(|f| (f[0] + f[1]) * 0.5).collect()
}
/// One synth, one note A3 for two seconds.
fn one(synth: Value) -> Vec<f32> { sing(120.0, json!({ "layers": [{ "synth": synth }] }), "0 4 A3") }
fn rms(x: &[f32]) -> f32 { (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt() }
/// How strongly one frequency is present.
fn tone(x: &[f32], f: f64) -> f64 {
    let (mut a, mut b) = (0.0, 0.0);
    for (i, v) in x.iter().enumerate() { let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / x.len() as f64).cos(); let p = std::f64::consts::TAU * f * i as f64 / 48000.0; a += *v as f64 * w * p.cos(); b += *v as f64 * w * p.sin(); }
    (a * a + b * b).sqrt() / x.len() as f64
}
const A3: f64 = 220.0;
/// Loudness in steps of a hundredth of a second.
fn steps(x: &[f32]) -> Vec<f32> { x.chunks(480).map(rms).collect() }

#[test] fn bending_the_sine_adds_overtones_that_can_wear_off() {
    let fm = |fall: f64| one(json!({ "saw": 0, "sine": 1, "sustain": 1, "cutoff": 18000, "fm": 0.3, "fm_ratio": 2, "fm_fall": fall }));
    let pure = one(json!({ "saw": 0, "sine": 1, "sustain": 1, "cutoff": 18000 }));
    let (stays, falls) = (fm(0.0), fm(0.2));
    let over = |x: &[f32]| tone(x, A3 * 3.0) / tone(x, A3);
    assert!(over(&pure[4800..24000]) < 0.01 && over(&stays[4800..24000]) > 0.1 && over(&stays[72000..91200]) > 0.1);
    assert!(over(&falls[72000..91200]) < over(&falls[0..9600]) * 0.05, "{} {}", over(&falls[0..9600]), over(&falls[72000..91200]));
}
#[test] fn the_highest_notes_do_not_fold_back() {
    // All overtones of this one are whole multiples of the note, so anything between them is false.
    for synth in [json!({ "saw": 0, "sine": 1, "sustain": 1, "cutoff": 18000, "fm": 1, "fm_ratio": 2, "fm_fall": 0 }), json!({ "saw": 0, "square": 1, "width": 0.125, "sustain": 1, "cutoff": 18000 })] {
        let x = sing(120.0, json!({ "layers": [{ "synth": synth }] }), "0 4 A6");
        let (note, false_) = (tone(&x[9600..57600], 1760.0), [0.37, 0.61, 1.43, 2.57, 3.39].map(|k| tone(&x[9600..57600], 1760.0 * k)).into_iter().fold(0.0, f64::max));
        assert!(note > 1e-3 && false_ < note * 0.01, "{synth}: {note} {false_}");
    }
}
#[test] fn a_pulse_loses_the_overtones_its_width_says_and_sits_at_zero() {
    let p = |w: f64| one(json!({ "saw": 0, "square": 1, "width": w, "sustain": 1, "cutoff": 18000 }));
    let (half, quarter) = (p(0.5), p(0.25));
    let k = |x: &[f32], n: f64| tone(&x[9600..57600], A3 * n) / tone(&x[9600..57600], A3);
    assert!(k(&half, 2.0) < 0.01 && k(&quarter, 2.0) > 0.3 && k(&quarter, 4.0) < 0.01, "{} {} {}", k(&half, 2.0), k(&quarter, 2.0), k(&quarter, 4.0));
    let mean = quarter[9600..57600].iter().sum::<f32>() / 48000.0;
    assert!(mean.abs() < 0.002, "{mean}");
}
#[test] fn the_pitch_falls_onto_the_note() {
    let x = one(json!({ "saw": 0, "sine": 1, "sustain": 1, "cutoff": 18000, "drop": 24, "drop_time": 0.1 }));
    // Crossings of zero count the cycles.
    let pitch = |x: &[f32]| x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64 * 48000.0 / x.len() as f64;
    assert!(pitch(&x[0..1200]) > A3 * 2.9 && (pitch(&x[48000..96000]) - A3).abs() < 2.0, "{} {}", pitch(&x[0..1200]), pitch(&x[48000..96000]));
}
#[test] fn movement_keeps_time_with_the_song() {
    for bpm in [90.0, 180.0] {
        for (what, from_open) in [(json!({ "cutoff": 150, "lfo_filter": 5, "lfo_beats": 1, "sustain": 1 }), true), (json!({ "lfo_volume": -0.95, "lfo_beats": 1, "sustain": 1 }), false)] {
            let x = steps(&sing(bpm, json!({ "layers": [{ "synth": what, "low_cut": 500 }] }), "0 4 A3"));
            let beat = 6000.0 / bpm;
            for b in 1..4 { let (on, half) = (x[(b as f64 * beat) as usize], x[((b as f64 + 0.5) * beat) as usize]); assert!(if from_open { on > half * 2.0 } else { half > on * 2.0 }, "{what} at {bpm}, beat {b}: {on} {half}"); }
        }
    }
}
#[test] fn vowels_ring_where_a_throat_does() {
    let v = |w: &str| one(json!({ "saws": 1, "vowel": w, "cutoff": 18000, "sustain": 1, "lfo_hz": 0.5 }));
    // Near 660 Hz against near 2200 Hz: an o is all low, an i has the high one.
    let dark = |x: &[f32]| tone(x, A3 * 3.0) / tone(x, A3 * 10.0);
    let (o, i, both) = (v("o"), v("i"), v("oi"));
    assert!(dark(&o[9600..57600]) > 6.0 * dark(&i[9600..57600]), "{} {}", dark(&o[9600..57600]), dark(&i[9600..57600]));
    // A word starts on its first letter and gets to the next.
    assert!(dark(&both[2400..14400]) > 4.0 * dark(&both[50400..62400]), "{} {}", dark(&both[2400..14400]), dark(&both[50400..62400]));
}
#[test] fn an_arp_runs_through_its_notes() {
    let x = one(json!({ "saw": 0, "sine": 1, "sustain": 1, "cutoff": 18000, "arp": [0, 7, 12], "arp_hz": 10 }));
    let at = |k: usize, semis: f64| tone(&x[k * 4800 + 480..(k + 1) * 4800 - 240], A3 * 2f64.powf(semis / 12.0));
    for (k, here, other) in [(0, 0.0, 12.0), (1, 7.0, 0.0), (2, 12.0, 0.0), (3, 0.0, 12.0)] { assert!(at(k, here) > 4.0 * at(k, other), "step {k}"); }
}
#[test] fn a_kit_can_have_drums_of_its_own() {
    let kick = json!({ "drums": ["kick"], "synth": { "saw": 0, "sine": 1, "drop": 30, "drop_time": 0.02, "decay": 0.5 }, "transpose": -24 });
    let kit = json!({ "layers": [{ "sound": "kitrock", "skip_drums": ["kick"] }, kick] });
    let play = |made: &Value, notes: &str| sing(120.0, made.clone(), notes);
    let (new, old) = (play(&kit, "0 0.1 kick"), play(&json!({ "from": "kitrock" }), "0 0.1 kick"));
    assert!(rms(&new[0..9600]) > 0.01 && new[..9600] != old[..9600]);
    // C2, and it rings on although its note was short.
    assert!(tone(&new[4800..14400], 65.4) > 20.0 * tone(&new[4800..14400], 200.0) && rms(&new[7200..9600]) > 0.005);
    // The rest of the kit is as it was.
    let only = json!({ "layers": [kick] });
    assert!(rms(&play(&only, "0 1 snare")) < 1e-6 && rms(&play(&kit, "0 1 snare")) > 0.001);
    // A closed hat cuts an open one that another layer plays.
    let hat = |d: &str, decay: f64| json!({ "drums": [d], "synth": { "saw": 0, "noise": 1, "decay": decay, "cutoff": 15000 } });
    let hats = json!({ "layers": [hat("hat", 0.03), hat("openhat", 2.0)] });
    let (open, cut) = (play(&hats, "0 1 openhat"), play(&hats, "0 1 openhat; 1 1 hat"));
    assert!(rms(&cut[33600..43200]) < 0.1 * rms(&open[33600..43200]), "{} {}", rms(&cut[33600..43200]), rms(&open[33600..43200]));
}
#[test] fn moving_basses_are_more_than_a_rumble() {
    for id in ["wobblebass", "growlbass"] {
        let mut s = Song::new("t"); s.master.comp.on = false;
        for (n, a) in [("add_track", json!({ "instrument": id })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": "0 4 E1" }))] { s.run(n, &a, By::User).unwrap(); }
        let b = measure(&bounce(&s, 0.0)).bands;
        assert!(b[1] > b[0] - 8.0 && b[1] < b[0] + 8.0, "{id}: {b:?}");
    }
}
#[test] fn built_in_drums_ring_out() {
    for kit in ["synthkit", "kit808", "kitrock"] { for d in ["kick", "snare", "clap", "hat", "openhat", "rim", "lowtom", "midtom", "hightom", "crash", "ride", "cowbell", "tambourine", "shaker"] {
        let mut s = Song::new("t"); s.master.comp.on = false;
        for (n, a) in [("add_track", json!({ "instrument": kit })), ("update_track", json!({ "track": "t1", "reverb": 0 })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": format!("0 1 {d}") }))] { s.run(n, &a, By::User).unwrap(); }
        let x: Vec<f32> = bounce(&s, 6.0).chunks(2).map(|f| (f[0] + f[1]) * 0.5).collect();
        assert!(rms(&x[..4800]) > 1e-3 && rms(&x[x.len() - 4800..]) < 1e-4, "{kit} {d}: {} {}", rms(&x[..4800]), rms(&x[x.len() - 4800..]));
    } }
}
#[test] fn the_amp_distorts_without_fizz_and_falls_silent() {
    let plain = json!({ "layers": [{ "synth": { "saw": 0, "sine": 1, "sustain": 1 } }] });
    let mut loud = plain.clone(); loud["amp"] = json!(0.6);
    let (a, b) = (sing(120.0, plain, "0 2 A3"), sing(120.0, loud, "0 2 A3"));
    let over = |x: &[f32], k: f64| tone(&x[9600..43200], A3 * k) / tone(&x[9600..43200], A3);
    assert!(over(&a, 3.0) < 0.01 && over(&b, 3.0) > 0.15 && over(&b, 51.0) < 0.003, "{} {} {}", over(&a, 3.0), over(&b, 3.0), over(&b, 51.0));
    assert!(rms(&b[b.len() - 9600..]) < 1e-5);
}
#[test] fn no_setting_breaks_it() {
    let mut seed = 12345u32;
    let mut r = move || { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed as f64 / u32::MAX as f64 };
    for n in 0..60 {
        let extreme = |x: f64, lo: f64, hi: f64| if x < 0.25 { lo } else if x > 0.75 { hi } else { lo + (hi - lo) * (x - 0.25) * 2.0 };
        let synth = json!({ "saws": 7, "saw": r(), "square": r(), "sine": 1, "noise": r(), "width": extreme(r(), 0.05, 0.5), "fm": r(), "fm_ratio": extreme(r(), 0.25, 16.0), "fm_fall": extreme(r(), 0.0, 10.0), "drop": extreme(r(), -48.0, 60.0), "drop_time": extreme(r(), 0.003, 10.0),
            "lfo_filter": extreme(r(), -6.0, 6.0), "lfo_volume": extreme(r(), -1.0, 1.0), "lfo_beats": extreme(r(), 0.0, 1.0), "lfo_hz": extreme(r(), 0.02, 30.0), "cutoff": extreme(r(), 40.0, 18000.0), "sweep": extreme(r(), -6.0, 6.0), "resonance": extreme(r(), 0.0, 1.0), "drive": r(), "arp": [-36, 36], "arp_hz": 100, "vowel": if r() > 0.5 { "aeiouaei" } else { "" } });
        let x = sing(300.0, json!({ "layers": [{ "synth": synth, "transpose": extreme(r(), -36.0, 36.0) }], "amp": extreme(r(), 0.0, 1.0) }), "0 2 C2,C5; 2 1 G8 127");
        assert!(x.iter().all(|v| v.is_finite() && v.abs() <= 1.0), "{n}: {synth}");
        assert!(rms(&x[x.len() - 480..]) < 0.01, "{n} goes on: {synth}");
    }
}
#[test] fn new_sounds_are_still_light_work() {
    let mut s = Song::new("t");
    for i in 0..12 {
        let synth = json!({ "saws": 7, "square": 0.5, "width": 0.3, "sine": 1, "noise": 0.1, "fm": 0.4, "fm_fall": 0, "vowel": "oa", "lfo_filter": 3, "lfo_beats": 1, "sustain": 1 });
        s.run("make_instrument", &json!({ "name": format!("L{i}"), "layers": [{ "synth": synth }, { "synth": synth, "transpose": 12 }], "amp": 0.5 }), By::User).unwrap();
        s.run("write_clip", &json!({ "track": format!("L{i}"), "start_bar": 1, "bars": 4, "notes": "0 4 C3,E3,G3,B3; 4 4 A2,E3,G3,C4; 8 4 F2,C4,E4,A4; 12 4 G2,D4,F4,B4" }), By::User).unwrap();
    }
    let (t, x) = (Instant::now(), bounce(&s, 0.0));
    let load = t.elapsed().as_secs_f64() / (x.len() as f64 / 96000.0);
    println!("12 tracks of 2 synths with everything on, 4 notes each: {:.0}% of one core", load * 100.0);
    assert!(load < if cfg!(debug_assertions) { 4.0 } else { 0.8 }, "load {load}");
}
