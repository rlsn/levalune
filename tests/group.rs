//! Track groups: who is in them, and what they do to the sound.
use levalune::{app::App, engine::*, song::*, tools};
use serde_json::{Value, json};
use std::sync::Arc;

fn run(s: &Song, steps: &[(&str, Value)]) -> Song { let mut s = s.clone(); for (n, a) in steps { s.run(n, a, By::User).unwrap_or_else(|e| panic!("{n}: {e}")); } s }
/// Organ, pad and bass, each holding a note of its own, with some reverb.
fn three() -> Song {
    let mut s = Song::new("t"); s.master.comp.on = false; s.master.volume = -12.0;
    let mut steps = vec![];
    for (i, (id, note)) in [("organ", "0 4 A3"), ("lead", "0 4 E4"), ("bass", "0 4 A1")].into_iter().enumerate() { steps.push(("add_track", json!({ "instrument": id, "reverb": 0.3, "delay": 0.2 }))); steps.push(("write_clip", json!({ "track": format!("t{}", i * 2 + 1), "start_bar": 1, "bars": 1, "notes": note }))); }
    run(&s, &steps)
}
fn off(a: &[f32], b: &[f32]) -> f32 { assert_eq!(a.len(), b.len()); a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max) }
fn play(s: &Song) -> Vec<f32> { bounce(s, 1.0) }
fn order(s: &Song) -> String { s.tracks.iter().map(|t| format!("{}{}", t.id, t.group.as_deref().map_or(String::new(), |g| format!("/{g}")))).collect::<Vec<_>>().join(" ") }

#[test] fn groups_hold_their_tracks_together() {
    let s = three();
    let g = run(&s, &[("group_tracks", json!({ "tracks": ["Organ", "t5", "t1"], "name": "Keys" }))]);
    assert_eq!((order(&g).as_str(), g.groups[0].name.as_str()), ("t1/g7 t5/g7 t3", "Keys"));
    // In, out, and gone with the last one.
    let all = run(&g, &[("update_track", json!({ "track": "t3", "group": "keys" })), ("add_track", json!({ "instrument": "pad", "group": "g7" })), ("add_track", json!({ "instrument": "kit808" }))]);
    assert_eq!(order(&all), "t1/g7 t5/g7 t3/g7 t8/g7 t9");
    let out = run(&all, &[("update_track", json!({ "track": "t5", "group": "" }))]);
    assert_eq!(order(&out), "t1/g7 t3/g7 t8/g7 t5 t9");
    let gone = run(&out, &[("delete_track", json!({ "track": "t1" })), ("delete_track", json!({ "track": "t3" })), ("update_track", json!({ "track": "t8", "group": "" }))]);
    assert!(gone.groups.is_empty() && order(&gone) == "t8 t5 t9");
    assert_eq!(order(&run(&all, &[("ungroup", json!({ "group": "Keys" }))])), "t1 t5 t3 t8 t9");
    // One batch can make a group and fill it; a name is made up when none is given.
    let b = run(&s, &[("batch", json!({ "steps": [{ "tool": "add_track", "args": { "instrument": "kit808" } }, { "tool": "add_track", "args": { "instrument": "kitrock" } }, { "tool": "group_tracks", "args": { "tracks": ["808 drums", "Rock drums"] } }, { "tool": "update_group", "args": { "group": "All drums", "volume": -3, "comp": { "ratio": 2 } } }, { "tool": "automate", "args": { "track": "All drums", "setting": "volume", "points": "1 -12; 2 0" } }] }))]);
    let d = &b.groups[0];
    assert_eq!((d.bus.volume, d.bus.comp.on, d.bus.curves.len()), (-3.0, true, 1));
    let text = b.describe(None).unwrap();
    assert!(text.contains(&format!("Group {} \"All drums\" of t7, t8: -3 dB", d.id)) && text.contains(&format!("in group {}", d.id)), "{text}");
    // It all survives a save, and songs from before groups still open.
    let back: Song = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
    assert_eq!(serde_json::to_string(&back).unwrap(), serde_json::to_string(&b).unwrap());
    let mut old = serde_json::to_value(&s).unwrap(); old.as_object_mut().unwrap().remove("groups");
    assert!(serde_json::from_value::<Song>(old).unwrap().groups.is_empty());
}
#[test] fn locked_tracks_keep_agents_from_their_group() {
    let mut s = run(&three(), &[("group_tracks", json!({ "tracks": ["t1", "t3"] })), ("update_track", json!({ "track": "t3", "locked": true }))]);
    for (n, a) in [("update_group", json!({ "group": "g7", "volume": -9 })), ("ungroup", json!({ "group": "g7" })), ("group_tracks", json!({ "tracks": ["t3", "t5"] })), ("automate", json!({ "track": "g7", "setting": "volume", "points": "1 0; 2 -6" }))] { assert!(s.run(n, &a, By::Ai).unwrap_err().contains("locked"), "{n}"); }
    assert!(s.run("group_tracks", &json!({ "tracks": [] }), By::Ai).is_err() && s.run("update_group", &json!({ "group": "Brass" }), By::Ai).unwrap_err().contains("Group 1"));
    assert!(s.run("automate", &json!({ "track": "g7", "setting": "reverb", "points": "1 0; 2 1" }), By::User).unwrap_err().contains("groups"));
}
#[test] fn an_untouched_group_changes_nothing_and_its_fader_moves_everything() {
    let s = three(); let plain = play(&s);
    let g = run(&s, &[("group_tracks", json!({ "tracks": ["t1", "t3"] }))]);
    assert!(off(&play(&g), &plain) < 1e-5, "{}", off(&play(&g), &plain));
    // Six down on the group is six down on each track, reverb and echoes included.
    let (a, b) = (run(&g, &[("update_group", json!({ "group": "g7", "volume": -6 }))]), run(&s, &[("update_track", json!({ "track": "t1", "volume": -12 })), ("update_track", json!({ "track": "t3", "volume": -12 }))]));
    assert!(off(&play(&a), &play(&b)) < 1e-4, "{}", off(&play(&a), &play(&b)));
    let (a, b) = (run(&g, &[("automate", json!({ "track": "g7", "setting": "volume", "points": "1 -6; 9 -6" }))]), a);
    assert!(off(&play(&a), &play(&b)) < 1e-4);
}
#[test] fn mute_and_solo_work_on_the_whole_group() {
    let g = run(&three(), &[("group_tracks", json!({ "tracks": ["t1", "t3"] }))]);
    let same = |a: &[(&str, Value)], muted: &[&str]| {
        let plain = run(&g, &muted.iter().map(|t| ("update_track", json!({ "track": t, "mute": true }))).collect::<Vec<_>>());
        let d = off(&play(&run(&g, a)), &play(&plain)); assert!(d < 1e-5, "{a:?} {d}");
    };
    let group = |k: &str| ("update_group", json!({ "group": "g7", k: true }));
    let track = |t: &str, k: &str| ("update_track", json!({ "track": t, k: true }));
    same(&[group("mute")], &["t1", "t3"]);
    same(&[group("solo")], &["t5"]);
    same(&[track("t3", "solo")], &["t1", "t5"]);
    same(&[group("solo"), track("t5", "solo")], &[]);
    same(&[group("solo"), track("t1", "mute")], &["t1", "t5"]);
    same(&[group("mute"), track("t1", "solo")], &["t1", "t3", "t5"]);
    // One part alone is heard even if its group is muted, and a group alone keeps its own mutes.
    let m = run(&g, &[group("mute")]);
    assert!(play(&m.only("t1")).iter().any(|x| x.abs() > 0.01));
    assert!(off(&play(&run(&g, &[track("t1", "mute")]).only("g7")), &play(&g.only("t3"))) < 1e-5);
}
#[test] fn eq_and_compression_act_on_the_sum() {
    let g = run(&three(), &[("group_tracks", json!({ "tracks": ["t1", "t5"] }))]);
    let band = |s: &Song, i: usize| measure(&play(s)).bands[i];
    let cut = run(&g, &[("update_group", json!({ "group": "g7", "eq": { "low_cut": 1000 } }))]);
    assert!(band(&cut, 0) < band(&g, 0) - 15.0, "the group's low cut is not heard");
    // The organ gets quieter when the loud bass beside it sets off the compressor they share.
    let squash = run(&g, &[("update_group", json!({ "group": "g7", "comp": { "threshold": -40, "ratio": 10 } }))]);
    let organ = play(&run(&g, &[("update_track", json!({ "track": "t5", "volume": 6 }))]).only("t1"));
    // How much of the organ is left in the group's sound, with and without the bass.
    let left = |mute: bool| { let x = play(&run(&squash, &[("update_track", json!({ "track": "t5", "volume": 6, "mute": mute }))]).only("g7")); x.iter().zip(&organ).map(|(a, b)| (a * b) as f64).sum::<f64>() / organ.iter().map(|b| (b * b) as f64).sum::<f64>() };
    assert!(left(false) < left(true) * 0.7 && left(true) < 0.5, "{} {}", left(false), left(true));
    // Its meters move.
    let (shared, mut slots) = (Arc::new(Shared::default()), Slots::default()); let mut e = Engine::new(shared.clone());
    shared.send(Msg::Plan(Box::new(slots.plan(&squash)))); shared.send(Msg::Play(0.0));
    let mut b = vec![0f32; 48000]; for c in b.chunks_mut(256) { e.process(c); }
    let m = slots.meter("g7").unwrap();
    assert!(shared.level(m) > 0.001 && f32::from_bits(shared.squeeze[m].load(std::sync::atomic::Ordering::Relaxed)) > 3.0);
    // Taking the group apart while it plays brings the tracks straight back.
    shared.send(Msg::Plan(Box::new(slots.plan(&run(&squash, &[("ungroup", json!({ "group": "g7" }))])))));
    for c in b.chunks_mut(256) { e.process(c); }
    assert!(slots.meter("g7").is_none() && b.iter().any(|x| x.abs() > 0.05) && b.iter().all(|x| x.is_finite()));
}
#[test] fn agents_measure_balance_and_export_groups() {
    let d = std::env::temp_dir().join(format!("levalune-test-groups-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d);
    let app = App::new(d.clone());
    let t = |n: &str, a: Value| tools::run(&app, "k", "Tester", n, &a);
    for (i, n) in [("organ", "0 4 A3"), ("pad", "0 4 E4"), ("lead", "0 4 A4")] { t("add_track", json!({ "instrument": i, "name": i })).unwrap(); t("write_clip", json!({ "track": i, "start_bar": 1, "bars": 1, "notes": n })).unwrap(); }
    t("group_tracks", json!({ "tracks": ["organ", "pad"], "name": "Backing" })).unwrap();
    t("balance", json!({ "reference": "lead", "levels": { "Backing": -9 } })).unwrap();
    let said = t("measure_mix", json!({})).unwrap();
    let lufs = |name: &str| said.lines().find(|l| l.contains(&format!("\"{name}\""))).unwrap().split(": ").nth(1).unwrap().split(' ').next().unwrap().parse::<f64>().unwrap();
    assert!((lufs("Backing") - lufs("lead") + 9.0).abs() < 0.3, "{said}");
    assert!(app.song().tracks.iter().all(|t| t.volume == -6.0), "only the group's fader moves");
    assert!(t("balance", json!({ "reference": "Backing", "levels": { "pad": 1 } })).unwrap_err().contains("inside"));
    t("update_group", json!({ "group": "Backing", "mute": true })).unwrap();
    assert!(!t("measure_mix", json!({})).unwrap().contains("Backing"));
    assert!(t("export", json!({ "what": "wav", "track": "Backing" })).unwrap().contains("Backing.wav"));
    let midi = t("export", json!({ "what": "midi", "track": "Backing" })).unwrap();
    assert_eq!(levalune::midi::parse(&std::fs::read(midi.strip_prefix("Saved ").unwrap().trim()).unwrap()).unwrap().tracks.len(), 2);
    let _ = std::fs::remove_dir_all(&d);
}
#[test] fn groups_and_the_song_can_lean_to_one_side() {
    // One part far left, one in the middle, no room around them.
    let base = |more: &[(&str, Value)]| {
        let mut s = Song::new("t"); s.master.comp.on = false;
        let plain = json!({ "layers": [{ "synth": { "saw": 0, "sine": 1, "sustain": 1 } }] });
        for (name, pan, notes) in [("Left", -1.0, "0 8 A3"), ("Middle", 0.0, "0 8 A4")] {
            let mut m = plain.clone(); m["name"] = json!(name);
            for (n, a) in [("make_instrument", m), ("update_track", json!({ "track": name, "pan": pan, "reverb": 0, "volume": -12 })), ("write_clip", json!({ "track": name, "start_bar": 1, "bars": 2, "notes": notes }))] { s.run(n, &a, By::User).unwrap(); }
        }
        s.run("group_tracks", &json!({ "tracks": ["Left", "Middle"], "name": "Both" }), By::User).unwrap();
        for (n, a) in more { s.run(n, a, By::Ai).unwrap_or_else(|e| panic!("{n}: {e}")); }
        s
    };
    let sides = |s: &Song, from: usize, to: usize| { let x = bounce(s, 0.0); [0, 1].map(|c| (x[from * 2..to * 2].chunks(2).map(|f| (f[c] * f[c]) as f64).sum::<f64>() / (to - from) as f64).sqrt()) };
    let still = base(&[]); let [l, r] = sides(&still, 9600, 48000);
    assert!(l > r * 1.5 && r > 1e-3, "{l} {r}");
    for how in [("update_group", json!({ "group": "Both", "pan": 1 })), ("set_master", json!({ "pan": 1 }))] {
        let [a, b] = sides(&base(&[how.clone()]), 9600, 48000);
        // All of it is on the right now, the part from the far left too, and it is about as loud as it was.
        assert!(a < b * 1e-3, "{how:?}: {a} {b}");
        let (was, now) = ((l * l + r * r).sqrt(), (a * a + b * b).sqrt());
        assert!((now / was).ln().abs() < 0.25, "{how:?}: {was} became {now}");
    }
    // Back in the middle it is the same sound to the last bit.
    let back = base(&[("set_master", json!({ "pan": 0.5 })), ("set_master", json!({ "pan": 0 })), ("update_group", json!({ "group": "Both", "pan": 0 }))]);
    assert!(bounce(&back, 0.0) == bounce(&still, 0.0));
    // It can move while the song plays, and only within reach.
    let moving = base(&[("automate", json!({ "track": "Both", "setting": "pan", "points": "1 1; 3 -1" }))]);
    let n = bounce(&moving, 0.0).len() / 2; let ([a, b], [c, d]) = (sides(&moving, 4800, n / 8), sides(&moving, n * 7 / 8, n - 4800));
    assert!(b > a * 3.0 && c > d * 3.0, "{a} {b} {c} {d}");
    let mut s = base(&[("update_group", json!({ "group": "Both", "pan": -7 })), ("set_master", json!({ "pan": 0.3 }))]);
    assert!(s.groups[0].bus.pan == -1.0 && s.describe(None).unwrap().contains("Master: pan 0.3, 0 dB"));
    assert!(s.describe(None).unwrap().contains("0 dB, pan -1, EQ"));
    assert!(s.run("automate", &json!({ "track": "master", "setting": "reverb", "points": "1 0; 2 1" }), By::Ai).unwrap_err().contains("pan"));
    // Songs from before this sit in the middle.
    let mut old = serde_json::to_value(&still).unwrap(); old["master"].as_object_mut().unwrap().remove("pan"); old["groups"][0].as_object_mut().unwrap().remove("pan");
    let old: Song = serde_json::from_value(old).unwrap();
    assert!(old.master.pan == 0.0 && old.groups[0].bus.pan == 0.0);
}
