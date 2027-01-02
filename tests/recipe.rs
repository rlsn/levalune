//! Layered instruments: what they are made of, how they sound, and keeping them.
use levalune::{app::App, engine::*, instruments::*, recipe::{self, Recipe}, song::*, tools};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Instant;

fn song(steps: &[(&str, Value)]) -> Song { let mut s = Song::new("t"); s.master.comp.on = false; for (n, a) in steps { s.run(n, a, By::User).unwrap_or_else(|e| panic!("{n}: {e}")); } s }
fn play(made: Value, notes: &str) -> Vec<f32> { let s = song(&[("set_song", json!({ "bpm": 120 })), ("make_instrument", made), ("update_track", json!({ "track": "t1", "reverb": 0, "volume": 0 })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": notes }))]); mono(&bounce(&s, 2.0)) }
fn mono(x: &[f32]) -> Vec<f32> { x.chunks(2).map(|f| (f[0] + f[1]) * 0.5).collect() }
fn rms(x: &[f32]) -> f32 { (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt() }
fn first(x: &[f32]) -> usize { x.iter().position(|v| v.abs() > 0.02).expect("it makes a sound") }
/// How strongly one frequency is present.
fn tone(x: &[f32], f: f64) -> f64 {
    let (mut a, mut b) = (0.0, 0.0);
    for (i, v) in x.iter().enumerate() { let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / x.len() as f64).cos(); let p = std::f64::consts::TAU * f * i as f64 / 48000.0; a += *v as f64 * w * p.cos(); b += *v as f64 * w * p.sin(); }
    (a * a + b * b).sqrt() / x.len() as f64
}
const EPIANO_ON_PAD: &str = r#"{"name": "Dusty keys", "layers": [{"sound": "epiano", "high_cut": 3500.0}, {"sound": "pad", "volume": -9.0, "attack": 0.6}], "wobble": 0.35, "drive": 0.3, "crush": 0.2, "noise": 0.25}"#;
fn dusty() -> Value { serde_json::from_str(EPIANO_ON_PAD).unwrap() }

#[test] fn built_in_recipes_are_sound() {
    for id in ["lofikeys", "feltpiano", "tapestrings", "supersaw", "reese", "acid", "synthbrass", "dustkit", "bells", "glasskeys", "wobblebass", "growlbass", "choir", "robot", "chiplead", "chiparp", "distguitar", "noisesweep", "synthkit"] {
        let (r, i) = (recipe::built_in(id).unwrap_or_else(|| panic!("{id} has no recipe")), instrument(id).unwrap());
        assert_eq!(r.clone().clean().as_ref(), Ok(r), "{id} is out of bounds");
        assert_eq!((r.drums, r.name.as_str()), (i.drums, i.label));
        // Every one of them makes a sound and ends: drums by themselves, the others once let go.
        let x = play(json!({ "from": id }), if i.drums { "0 1 kick; 0.5 1 snare; 1 0.5 openhat; 1 1 crash" } else { "0 1 C3 100" });
        assert!(rms(&x[..48000]) > 1e-3, "{id} is silent");
    }
}
#[test] fn a_stack_is_made_changed_and_undone_as_one_track() {
    let mut s = song(&[("make_instrument", dusty())]);
    assert_eq!((s.tracks.len(), s.tracks[0].name.as_str(), s.tracks[0].drums()), (1, "Dusty keys", false));
    // What the agent reads back is what it would write.
    let text = s.describe(None).unwrap();
    let said: Value = serde_json::from_str(text.lines().find_map(|l| l.trim().strip_prefix("Its sound: ")).unwrap()).unwrap();
    assert_eq!(said, json!({ "name": "Dusty keys", "layers": dusty()["layers"], "wobble": 0.35, "drive": 0.3, "crush": 0.2, "noise": 0.25 }));
    let before = s.tracks[0].recipe.clone().unwrap();
    s.run("make_instrument", &json!({ "track": "Dusty keys", "wobble": 0.1 }), By::Ai).unwrap();
    let after = s.tracks[0].recipe.clone().unwrap();
    assert_eq!(Recipe { wobble: 0.35, ..*after.clone() }, *before);
    // It lives in the song file, and a plain sound can be picked again.
    let back: Song = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back.tracks[0].recipe, s.tracks[0].recipe);
    s.run("update_track", &json!({ "track": "t1", "instrument": "organ" }), By::Ai).unwrap();
    assert!(s.tracks[0].recipe.is_none() && s.tracks[0].name == "Organ");
    // From a built-in one, plain or layered, in a batch.
    s.run("batch", &json!({ "steps": [{ "tool": "make_instrument", "args": { "from": "lofikeys", "name": "Mine", "noise": 0 } }, { "tool": "write_clip", "args": { "track": "Mine", "start_bar": 1, "bars": 1, "notes": "0 1 C4" } }, { "tool": "make_instrument", "args": { "track": "Organ", "chorus": 0.5 } }] }), By::Ai).unwrap();
    assert_eq!((s.tracks[1].recipe.as_ref().unwrap().noise, s.tracks[1].recipe.as_ref().unwrap().wobble), (0.0, 0.35));
    assert_eq!((s.tracks[0].recipe.as_ref().unwrap().layers[0].sound.as_str(), s.tracks[0].name.as_str()), ("organ", "Organ"));
}
#[test] fn mistakes_are_explained() {
    let mut s = song(&[("add_track", json!({ "instrument": "piano" })), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": "0 1 C4" }))]);
    let whole = serde_json::to_string(&s).unwrap();
    let mut no = |a: Value, word: &str| { let e = s.run("make_instrument", &a, By::Ai).unwrap_err(); assert!(e.contains(word), "{e}"); assert_eq!(serde_json::to_string(&s).unwrap(), whole); };
    no(json!({}), "layers");
    no(json!({ "layers": [] }), "layers");
    no(json!({ "layers": [{ "sound": "theremin" }] }), "theremin");
    no(json!({ "layers": [{ "sound": "piano", "wobble": 1 }] }), "wobble");
    no(json!({ "layers": [{ "synth": { "wub": 1 } }] }), "wub");
    no(json!({ "layers": [{ "synth": { "fm": 1 } }] }), "sine");
    no(json!({ "layers": [{ "synth": { "vowel": "xy" } }] }), "vowel");
    no(json!({ "layers": [{ "synth": { "arp": [0, 1, 2, 3, 4, 5, 6, 7, 8] } }] }), "8 steps");
    no(json!({ "layers": [{ "sound": "kit808" }, { "synth": {} }] }), "which drums");
    no(json!({ "layers": [{ "sound": "piano", "drums": ["kick"] }, { "sound": "kit808" }] }), "two tracks");
    no(json!({ "layers": [{ "sound": "kit808", "drums": ["gong"] }] }), "gong");
    no(json!({ "layers": [{ "sound": "kit808", "drums": ["kick"], "skip_drums": ["snare"] }] }), "not both");
    no(json!({ "layers": [{ "sound": "piano", "synth": {} }] }), "not both");
    no(json!({ "layers": [{ "synth": { "saw": 0 } }] }), "no sound");
    no(json!({ "layers": [{ "sound": "lofikeys" }] }), "from");
    no(json!({ "layers": [{ "sound": "piano" }, { "sound": "kit808" }] }), "two tracks");
    no(json!({ "layers": (0..5).map(|_| json!({ "sound": "piano" })).collect::<Vec<_>>() }), "1 to 4");
    no(json!({ "track": "t1", "from": "kit808" }), "drums");
    s.run("update_track", &json!({ "track": "t1", "locked": true }), By::User).unwrap();
    assert!(s.run("make_instrument", &json!({ "track": "t1", "wobble": 1 }), By::Ai).unwrap_err().contains("locked"));
}
#[test] fn layers_sound_together_at_their_own_pitch_and_level() {
    let sine = json!({ "saw": 0, "sine": 1, "sustain": 1, "cutoff": 18000 });
    let x = play(json!({ "layers": [{ "synth": sine }, { "synth": sine, "transpose": 7, "volume": -12 }, { "synth": sine, "transpose": 24.5, "volume": -6, "attack": 0.5 }] }), "0 3 A3");
    let (late, early) = (&x[36000..60000], &x[0..6000]);
    let (a, b, c) = (tone(late, 220.0), tone(late, 220.0 * 2f64.powf(7.0 / 12.0)), tone(late, 220.0 * 2f64.powf(24.5 / 12.0)));
    assert!((20.0 * (b / a).log10() + 12.0).abs() < 1.5 && (20.0 * (c / a).log10() + 6.0).abs() < 2.5, "{a} {b} {c}");
    assert!(tone(early, 220.0 * 2f64.powf(24.5 / 12.0)) < c * 0.3, "the slow layer starts at once");
    // Dark, left and long.
    let dark = play(json!({ "layers": [{ "sound": "strings", "high_cut": 300 }] }), "0 1 A4"); let open = play(json!({ "layers": [{ "sound": "strings" }] }), "0 1 A4");
    assert!(tone(&dark[9600..19200], 1760.0) < tone(&open[9600..19200], 1760.0) * 0.1);
    let long = play(json!({ "layers": [{ "sound": "organ", "release": 1.5 }] }), "0 1 A4"); let short = play(json!({ "layers": [{ "sound": "organ" }] }), "0 1 A4");
    assert!(rms(&long[38400..43200]) > 0.01 && rms(&short[38400..43200]) < 0.001);
}
#[test] fn character_never_delays_a_note() {
    let all = json!({ "wobble": 1, "drive": 0.1, "amp": 0.05, "chorus": 1, "crush": 0.1, "high_cut": 15000, "low_cut": 30 });
    for id in ["kit808", "piano", "pluck"] {
        let notes = if id == "kit808" { "1 1 rim 120" } else { "1 1 C5 120" };
        let plain = play(json!({ "from": id }), notes);
        let mut a = all.clone(); a["from"] = json!(id);
        let (x, y) = (first(&plain) as i64, first(&play(a, notes)) as i64);
        assert!((x - y).abs() < 48, "{id} moved from {x} to {y}");
    }
}
#[test] fn wobble_wavers_and_hiss_ends_with_the_music() {
    let steady = json!({ "layers": [{ "synth": { "saw": 0, "sine": 1, "sustain": 1 } }] });
    let mut wavy = steady.clone(); wavy["wobble"] = json!(1);
    let (a, b) = (play(steady.clone(), "0 4 A4"), play(wavy, "0 4 A4"));
    let hold = |x: &[f32]| tone(&x[4800..91200], 440.0);
    assert!(hold(&b) < hold(&a) * 0.7, "no wobble: {} {}", hold(&a), hold(&b));
    let mut dusty = steady; dusty["noise"] = json!(0.6);
    let n = play(dusty, "0 1 A4");
    let hiss = |x: &[f32]| rms(&x.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>());
    assert!(hiss(&n[12000..20000]) > 1.05 * hiss(&a[12000..20000]), "no hiss");
    assert!(rms(&n[n.len() - 9600..]) < 1e-4, "hiss goes on: {}", rms(&n[n.len() - 9600..]));
}
#[test] fn letting_go_ends_every_layer_and_mono_plays_one_note() {
    let s = song(&[("make_instrument", json!({ "layers": [{ "sound": "organ" }, { "sound": "organ", "transpose": 12 }, { "synth": {}, "transpose": -12 }] })), ("make_instrument", json!({ "name": "One", "layers": [{ "synth": { "saw": 0, "sine": 1, "sustain": 1 } }], "mono": true })), ("update_track", json!({ "track": "t2", "reverb": 0 }))]);
    let shared = Arc::new(Shared::default()); let (mut e, mut slots) = (Engine::new(shared.clone()), Slots::default());
    shared.send(Msg::Plan(Box::new(slots.plan(&s)))); shared.send(Msg::Live(slots.slot("t1")));
    let mut run = |n: usize| { let mut b = vec![0f32; n * 2]; for c in b.chunks_mut(256) { e.process(c); } mono(&b) };
    shared.send(Msg::On { p: 60, v: 100, at: Instant::now() });
    assert!(rms(&run(9600)) > 0.02);
    shared.send(Msg::Off { p: 60, at: Instant::now() });
    run(48000 * 4);
    assert!(rms(&run(4800)) < 1e-4, "a layer hangs");
    shared.send(Msg::Live(slots.slot("t2")));
    for p in [57, 64] { shared.send(Msg::On { p, v: 100, at: Instant::now() }); run(9600); }
    let x = run(24000);
    assert!(tone(&x, 220.0) < tone(&x, 329.63) * 0.02, "two notes at once");
}
#[test] fn saved_instruments_come_back_and_never_overwrite() {
    let d = std::env::temp_dir().join(format!("levalune-test-recipes-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d);
    let app = App::new(d.clone());
    let t = |n: &str, a: Value| tools::run(&app, "k", "Tester", n, &a);
    t("make_instrument", dusty()).unwrap();
    assert!(t("save_instrument", json!({ "track": "Dusty keys" })).unwrap().contains("my:Dusty keys"));
    assert!(t("save_instrument", json!({ "track": "t1" })).unwrap().contains("\"Dusty keys\""), "the same sound twice is one");
    t("make_instrument", json!({ "track": "t1", "wobble": 0.9 })).unwrap();
    assert!(t("save_instrument", json!({ "track": "t1" })).unwrap().contains("Dusty keys 2"));
    assert!(t("sounds", json!({ "query": "dusty" })).unwrap().contains("my:Dusty keys; my:Dusty keys 2"));
    // By name or id, in another song, as a copy of its own.
    t("songs", json!({ "action": "new" })).unwrap();
    t("add_track", json!({ "instrument": "dusty keys" })).unwrap();
    assert_eq!(app.song().tracks[0].recipe.as_ref().unwrap().wobble, 0.35);
    assert!(app.command("forget_instrument", &json!({ "name": "Dusty keys" }), By::Ai, None).is_err());
    app.command("forget_instrument", &json!({ "name": "Dusty keys" }), By::User, None).unwrap();
    assert!(t("add_track", json!({ "instrument": "my:Dusty keys" })).is_err() && app.song().tracks[0].recipe.is_some());
    assert!(d.join("instruments").join("Dusty keys 2.json").exists() && !d.join("instruments").join("Dusty keys.json").exists());
    let _ = std::fs::remove_dir_all(&d);
}
#[test] fn heavy_layers_are_still_light_work() {
    let mut steps = vec![];
    for i in 0..12 {
        steps.push(("make_instrument", json!({ "name": format!("L{i}"), "layers": [{ "synth": { "saws": 7 } }, { "sound": "epiano" }, { "sound": "pad", "high_cut": 3000 }, { "sound": "piano", "transpose": 12 }], "wobble": 0.5, "drive": 0.5, "crush": 0.3, "noise": 0.5, "chorus": 0.5 })));
        steps.push(("write_clip", json!({ "track": format!("L{i}"), "start_bar": 1, "bars": 4, "notes": "0 4 C3,E3,G3,B3; 4 4 A2,E3,G3,C4; 8 4 F2,C4,E4,A4; 12 4 G2,D4,F4,B4" })));
    }
    let s = song(&steps);
    let (t, x) = (Instant::now(), bounce(&s, 0.0));
    let load = t.elapsed().as_secs_f64() / (x.len() as f64 / 96000.0);
    println!("12 tracks of 4 layers, 4 notes each: {:.0}% of one core", load * 100.0);
    assert!(load < if cfg!(debug_assertions) { 3.0 } else { 0.8 }, "load {load}");
}
