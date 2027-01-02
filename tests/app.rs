use levalune::app::{App, takes};
use levalune::engine::Played;
use levalune::song::By;
use levalune::{cli, mcp, tools};
use serde_json::{Value, json};
use std::sync::Arc;

fn ev(on: bool, p: u8, beat: f64) -> Played { Played { on, p, v: 90, beat } }
fn app(name: &str) -> (Arc<App>, std::path::PathBuf) { let d = std::env::temp_dir().join(format!("levalune-test-{name}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); (App::new(d.clone()), d) }

#[test] fn looped_recording_becomes_takes() {
    // Early on beat one, a normal note, one just before the loop point meant for the next downbeat, and one held at the end.
    let e = [ev(true, 60, -0.08), ev(false, 60, 0.9), ev(true, 62, 2.03), ev(false, 62, 2.5), ev(true, 64, 3.95), ev(false, 64, 5.0), ev(true, 65, 14.0)];
    let (t, len) = takes(&e, Some(4.0), 4.0, 0.25, 15.0);
    assert_eq!((t.len(), len), (3, 4.0));
    assert_eq!(t[0].iter().map(|n| (n.p, n.s)).collect::<Vec<_>>(), [(60, 0.0), (62, 2.0)]);
    assert_eq!(t[1].iter().map(|n| (n.p, n.s)).collect::<Vec<_>>(), [(64, 0.0)]);
    assert_eq!((t[2][0].s, t[2][0].d), (2.0, 1.0));
}
#[test] fn every_project_can_be_drawn_and_told_apart() {
    let (a, dir) = app("shelf");
    let c = |n: &str, v: Value| a.command(n, &v, By::User, None).unwrap();
    c("set_song", json!({ "title": "Tide", "bpm": 120, "key": "D minor" }));
    c("add_track", json!({ "instrument": "pad" })); c("add_track", json!({ "instrument": "bass" }));
    c("write_clip", json!({ "track": "t1", "start_bar": 2, "bars": 3, "notes": "0 4 D3 70" }));
    a.save();
    std::fs::write(dir.join("abc.json"), br#"{"title":"Broken","tracks":[1]}"#).unwrap();
    let all = a.list(); let find = |t: &str| all.as_array().unwrap().iter().find(|p| p["title"] == t).unwrap();
    let p = find("Tide");
    assert_eq!((&p["id"], &p["tracks"], &p["key"], &p["secs"]), (&a.state()["file"], &json!(2), &json!("D minor"), &json!(8.0)));
    assert_eq!((&p["rows"][0][1], &p["rows"][1][1]), (&json!([[4.0, 12.0]]), &json!([])));
    assert!(find("Broken")["rows"].is_null()); // still listed, so that nobody thinks it is gone
    std::fs::remove_dir_all(dir).unwrap();
}
#[test] fn deleting_a_project_takes_all_of_it_and_nothing_else() {
    let (a, dir) = app("bin");
    let c = |n: &str, v: Value| a.command(n, &v, By::User, None);
    let make = |t: &str| { c("new_song", json!({})).unwrap(); c("set_song", json!({ "title": t })).unwrap(); c("add_track", json!({ "instrument": "pad" })).unwrap(); c("save_version", json!({})).unwrap(); a.save(); a.keep_history(); a.state()["file"].as_str().unwrap().to_string() };
    let (one, two) = (make("One"), make("Two"));
    let left = |id: &str| [format!("{id}.json"), format!("{id}.undo.jsonl"), format!("versions/{id}")].iter().filter(|f| dir.join(f).exists()).count();
    assert_eq!((left(&one), left(&two)), (3, 3));
    for id in ["", "settings", "../x", "nope"] { assert!(c("delete_song", json!({ "id": id })).is_err()); }
    assert!(a.command("delete_song", &json!({ "id": one }), By::Ai, None).is_err()); // agents cannot
    c("delete_song", json!({ "id": one })).unwrap();
    assert_eq!((left(&one), left(&two), a.song().title.as_str()), (0, 3, "Two"));
    // The open one, with a change that is not saved yet: it must not write itself back.
    c("set_song", json!({ "bpm": 99 })).unwrap();
    c("delete_song", json!({ "id": two })).unwrap();
    a.close();
    assert_eq!((left(&two), a.song().tracks.len(), a.list().as_array().unwrap().len()), (0, 0, 0));
    std::fs::remove_dir_all(dir).unwrap();
}
#[test] fn a_project_that_cannot_be_deleted_stays_open() {
    let (a, dir) = app("stuck");
    let _ = a.bin.set(|_| Err("No.".into()));
    let c = |n: &str, v: Value| a.command(n, &v, By::User, None);
    c("set_song", json!({ "title": "Tide" })).unwrap(); c("add_track", json!({ "instrument": "pad" })).unwrap();
    let id = a.state()["file"].clone();
    assert_eq!(c("delete_song", json!({ "id": id })).unwrap_err(), if a.list().as_array().unwrap().is_empty() { "That project could not be found." } else { "No." });
    a.save();
    assert_eq!(c("delete_song", json!({ "id": id })).unwrap_err(), "No.");
    assert_eq!((&a.state()["file"], a.song().title.as_str(), a.song().tracks.len(), a.state()["undo"].is_null()), (&id, "Tide", 1, false));
    std::fs::remove_dir_all(dir).unwrap();
}
#[test] fn play_starts_at_the_cursor_even_before_the_loop() {
    let (a, _) = app("intro");
    let c = |n: &str, v: Value| a.command(n, &v, By::User, None).unwrap();
    c("set_loop", json!({ "on": true, "start_bar": 3, "bars": 2 }));
    for (bar, from) in [(1, 1), (2, 2), (4, 4), (5, 3), (9, 3)] { // past the loop there is nothing to play into
        c("seek", json!({ "to": (bar - 1) * 4 })); c("play", json!({})); c("stop", json!({}));
        assert!(a.now().contains(&format!("cursor at bar {from}.")), "bar {bar}: {}", a.now());
    }
}
#[test] fn free_recording_rounds_to_whole_bars_and_can_stay_loose() {
    let e = [ev(true, 50, -1.0), ev(false, 50, -0.8), ev(true, 60, 0.13), ev(false, 60, 4.6)];
    let (t, len) = takes(&e, None, 4.0, 0.0, 9.0);
    assert_eq!((t.len(), t[0].len(), len), (1, 1, 8.0));
    assert!((t[0][0].s - 0.13).abs() < 1e-9);
    assert!(takes(&[], Some(4.0), 4.0, 0.25, 9.0).0.is_empty());
}
#[test] fn an_agent_request_is_one_undo_and_songs_survive_a_restart() {
    let (a, dir) = app("undo");
    let t = |n: &str, v: Value| tools::run(&a, "x", "codex-mcp-client", n, &v).unwrap();
    t("set_song", json!({ "bpm": 84, "key": "D minor", "title": "Tide" }));
    t("add_track", json!({ "instrument": "pad", "name": "Pad" }));
    t("write_clip", json!({ "track": "Pad", "start_bar": 1, "bars": 4, "notes": "0 4 D3,F3,A3 70" }));
    assert!(tools::run(&a, "x", "", "add_recording", &json!({})).is_err());
    assert!(tools::run(&a, "x", "", "transport", &json!({ "action": "record", "track": "Pad" })).unwrap_err().contains("window"));
    assert_eq!(a.state()["undo"], "Codex changes");
    a.command("undo", &json!({}), By::User, None).unwrap();
    assert!(a.song().tracks.is_empty() && a.song().bpm == 100.0);
    a.command("redo", &json!({}), By::User, None).unwrap();
    assert_eq!(a.song().clips.len(), 1);
    a.save();
    let b = App::new(dir.clone());
    assert_eq!((b.song().title.as_str(), b.song().clips.len()), ("Tide", 1));
    let midi = || b.export(&json!({ "what": "midi" })).unwrap().files.remove(0);
    let (one, two) = (midi(), midi());
    assert!(one != two && one.exists() && two.exists());
    assert!(b.command("open_song", &json!({ "id": "../settings" }), By::User, None).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test] fn the_agent_link_speaks_the_protocol() {
    let init = mcp::answer(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }), |_: &str, _: &Value| Ok("fine".into())).unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(mcp::answer(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }), |_: &str, _: &Value| Ok("fine".into())).is_none());
    let list = mcp::answer(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }), |_: &str, _: &Value| Ok("fine".into())).unwrap();
    assert!(list["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "write_clip" && t["inputSchema"]["required"][0] == "track"));
}

#[test] fn the_recording_instrument_cannot_change_mid_take() {
    let (a, dir) = app("arm");
    let c = |n: &str, v: Value| a.command(n, &v, By::User, None).unwrap();
    c("add_track", json!({ "instrument": "pad" })); c("add_track", json!({ "instrument": "piano" }));
    assert_eq!(a.state()["armed"], "t1");
    c("record", json!({ "track": "t2" })); c("arm", json!({ "track": "t1" }));
    assert_eq!(a.state()["armed"], "t2");
    std::fs::remove_dir_all(dir).unwrap();
}

/// The user's own example, with no window: a MIDI file in, a bass line under it, three times round, a high cut, a WAV out.
#[test] fn a_whole_job_works_without_a_window() {
    let (a, dir) = app("job");
    let t = |n: &str, v: Value| tools::run(&a, "x", "claude-code", n, &v).unwrap();
    // Make the piano file the user would send.
    t("set_song", json!({ "bpm": 92 })); t("add_track", json!({ "instrument": "piano" }));
    t("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 2, "notes": "0 4 A3,C4,E4 80; 4 4 F3,A3,C4 78" }));
    let mid = dir.join("My piano.mid");
    t("export", json!({ "what": "midi", "to": mid.display().to_string() }));
    let read = t("import_midi", json!({ "path": mid.display().to_string(), "new_song": true }));
    assert!(read.contains("My piano") && read.contains("92 BPM") && read.contains("by the user"), "{read}");
    let piano = a.song().clips[0].id.clone();
    t("add_track", json!({ "instrument": "bass", "name": "Bass", "eq": { "high_cut": 700 } }));
    t("write_clip", json!({ "track": "Bass", "start_bar": 1, "bars": 2, "repeat": 3, "notes": "0 1.5 A1 95; 2 1.5 A1 88; 4 1.5 F1 95; 6 1.5 F1 88" }));
    t("update_clip", json!({ "clip": piano, "total_bars": 6 }));
    let mix = t("measure_mix", json!({}));
    assert!(mix.contains("Whole mix: -") && mix.contains("Bass"), "{mix}");
    let said = t("export", json!({ "what": "wav", "to": dir.join("out").display().to_string() }));
    let wav = std::fs::read(said.strip_prefix("Saved ").unwrap()).unwrap();
    let secs = (wav.len() - 44) as f64 / (48000.0 * 6.0);
    assert!((secs - (24.0 * 60.0 / 92.0 + 3.0)).abs() < 0.01, "{secs}");
    // The last time round is as loud as the first, so all three repeats are there.
    let part = |n: f64| { let i = 44 + ((n * 8.0 * 60.0 / 92.0) * 48000.0) as usize * 6; wav[i..i + 48000 * 6].chunks(3).map(|b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) as f64 / 2147483648.0).powi(2)).sum::<f64>().sqrt() };
    assert!(part(0.0) > 1.0 && (part(2.0) / part(0.0) - 1.0).abs() < 0.2, "{} {}", part(0.0), part(2.0));
    assert!(tools::run(&a, "x", "", "import_midi", &json!({ "path": dir.join("no.mid").display().to_string(), "new_song": true })).is_err());
    assert_eq!(a.song().title, "My piano", "a bad file must not close the song");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test] fn agents_notice_the_user_and_leave_their_work_alone() {
    let (a, dir) = app("aware");
    let c = |n: &str, v: Value| a.command(n, &v, By::User, None).unwrap();
    let t = |k: &str, n: &str, v: Value| tools::run(&a, k, if k == "x" { "claude-code" } else { "codex" }, n, &v);
    t("x", "add_track", json!({ "instrument": "piano", "name": "Keys" })).unwrap();
    c("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": "0 1 C4 90" }));
    a.select(&json!({ "track": "t1", "clip": "c2" }));
    // Told about it once, on whatever it does next.
    let next = t("x", "set_song", json!({ "bpm": 90 })).unwrap();
    assert!(next.contains("the user:"), "{next}");
    assert!(!t("x", "set_song", json!({ "bpm": 91 })).unwrap().contains("the user:"));
    let read = t("x", "get_song", json!({})).unwrap();
    assert!(read.contains("Selected clip: c2") && read.contains("window is closed"), "{read}");
    // Another agent is not the user, and only its own work can be undone.
    t("y", "set_song", json!({ "bpm": 70 })).unwrap();
    assert!(t("x", "check_song", json!({})).unwrap().contains("Codex:"));
    assert!(t("x", "undo", json!({})).is_err());
    t("y", "undo", json!({})).unwrap();
    assert_eq!((a.song().bpm, a.song().clips.len()), (91.0, 1));
    // Waiting ends when the user has done something, and says what.
    t("x", "get_song", json!({})).unwrap();
    assert!(t("x", "wait_for_user", json!({ "seconds": 1 })).unwrap().starts_with("Nothing yet"));
    let b = a.clone();
    let later = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(300)); b.command("set_song", &json!({ "key": "C major" }), By::User, None).unwrap(); });
    let got = t("x", "wait_for_user", json!({ "seconds": 10 })).unwrap();
    later.join().unwrap();
    assert!(got.contains("The user is done") && got.contains("C major"), "{got}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test] fn the_command_line_reads_words_by_type() {
    let tools = tools::all();
    let p = |n: &str, w: &[&str]| cli::parse(tools.iter().find(|t| t.name == n).unwrap(), &w.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(p("add_track", &["instrument=pad", "name=80", "eq.high-cut=900", "comp.on=yes"]).unwrap(), json!({ "instrument": "pad", "name": "80", "eq": { "high_cut": 900.0 }, "comp": { "on": true } }));
    assert_eq!(p("write_clip", &["track=Drums", "bars=1", "drums.kick=X...x...", "{\"start_bar\": 2}"]).unwrap(), json!({ "track": "Drums", "bars": 1.0, "start_bar": 2, "drums": { "kick": "X...x..." } }));
    assert_eq!(p("edit_notes", &["tracks=Lead 1, Pad", "in=-2", "delete=false"]).unwrap(), json!({ "tracks": ["Lead 1", "Pad"], "in": -2.0, "delete": false }));
    assert!(p("add_track", &["instrumnt=pad"]).unwrap_err().contains("help add_track"));
    assert!(p("add_track", &["volume=loud"]).is_err() && p("add_track", &["pad"]).is_err());
    assert!(cli::help().contains("write_clip") && cli::help_for(tools.iter().find(|t| t.name == "add_track").unwrap()).contains("eq.high_cut"));
}

#[test] fn balancing_sets_loudness_and_warnings_find_real_trouble() {
    let (a, dir) = app("mix");
    let t = |n: &str, v: Value| tools::run(&a, "x", "claude-code", n, &v).unwrap();
    let part = |i: &str, name: &str, notes: &str| t("batch", json!({ "steps": [{ "tool": "add_track", "args": { "instrument": i, "name": name } }, { "tool": "write_clip", "args": { "track": name, "start_bar": 1, "bars": 2, "notes": notes } }] }));
    part("lead", "Lead", "0 2 E5 100; 2 2 G5 100; 4 4 A5 100"); part("piano", "Piano", "0 2 A3,C4,E4 80; 2 2 A3,C4,E4 80; 4 2 F3,A3,C4 80; 6 2 F3,A3,C4 80"); part("strings", "Pad", "0 4 A3,C4,E4 60; 4 4 F3,A3,C4 60");
    t("balance", json!({ "reference": "Piano", "levels": { "Lead": 3, "pad": -20 } }));
    let mix = t("measure_mix", json!({}));
    let lufs = |n: &str| -> f64 { let l = mix.lines().find(|l| l.contains(&format!("\"{n}\":"))).unwrap(); l.split(": ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap() };
    assert!((lufs("Lead") - lufs("Piano") - 3.0).abs() < 0.3 && (lufs("Pad") - lufs("Piano") + 20.0).abs() < 0.3, "{mix}");
    assert!(mix.contains("\"Pad\" is mostly covered") && !mix.contains("\"Lead\" is mostly covered") && !mix.contains("sharp"), "{mix}");
    // Three requests in a row are one undo, and a batch counts as one change.
    t("add_track", json!({ "instrument": "lead", "name": "Shrill", "eq": { "low_cut": 2000, "high": 12 } })); t("write_clip", json!({ "track": "Shrill", "start_bar": 1, "bars": 2, "notes": "0 8 E6 120" }));
    let mix = t("measure_mix", json!({}));
    assert!(mix.contains("\"Shrill\" may sound sharp"), "{mix}");
    assert!(tools::run(&a, "x", "", "balance", &json!({ "reference": "Piano", "levels": { "Nobody": 1 } })).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test] fn the_command_line_takes_track_names_as_settings() {
    let tools = tools::all();
    let t = tools.iter().find(|t| t.name == "balance").unwrap();
    let p = cli::parse(t, &["reference=Piano".into(), "levels.Lead-2=3".into()]).unwrap();
    assert_eq!(p, json!({ "reference": "Piano", "levels": { "Lead-2": 3.0 } }));
}
#[test] fn versions_switch_back_and_forth_and_undo_survives_closing() {
    let (a, dir) = app("versions");
    let c = |n: &str, v: Value| a.command(n, &v, By::User, None);
    let t = |n: &str, v: Value| tools::run(&a, "x", "claude-code", n, &v);
    assert!(c("save_version", json!({})).is_err());
    c("add_track", json!({ "instrument": "piano" })).unwrap();
    c("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": "0 1 C4 90" })).unwrap();
    c("save_version", json!({ "name": "Plain" })).unwrap();
    t("edit_notes", json!({ "track": "t1", "transpose": 7 })).unwrap();
    assert!(t("versions", json!({ "action": "save", "name": "Higher" })).unwrap().contains("Higher"));
    c("set_loop", json!({ "on": true, "start_bar": 1, "bars": 1 })).unwrap(); // not part of a version
    let list = t("versions", json!({ "action": "list" })).unwrap();
    assert!(list.contains("\"Higher\" by Claude Code") && list.matches("open now").count() == 1, "{list}");
    let pitch = || a.song().clips[0].notes[0].p;
    assert!(!t("versions", json!({ "action": "open", "id": "plain" })).unwrap().contains("kept"));
    assert_eq!((pitch(), a.song().looping.on), (60, true));
    // An edit made after switching is not lost by switching again.
    c("update_clip", json!({ "clip": "c2", "transpose": 1 })).unwrap();
    assert!(t("versions", json!({ "action": "open", "id": "Higher" })).unwrap().contains("Plain, edited"));
    assert_eq!((pitch(), a.versions().as_array().unwrap().len()), (67, 3));
    c("undo", json!({})).unwrap();
    assert_eq!(pitch(), 61);
    assert!(a.command("delete_version", &json!({ "id": "Plain" }), By::Ai, None).is_err());
    let id = a.versions()[2]["id"].as_str().unwrap().to_string();
    c("delete_version", json!({ "id": id })).unwrap();
    assert!(c("delete_version", json!({ "id": "../../settings" })).is_err());
    a.close();
    // Closed and opened again: the song, its versions and its undo and redo steps are all there.
    let b = App::new(dir.clone());
    let d = |n: &str| b.command(n, &json!({}), By::User, None);
    let pitch = || b.song().clips[0].notes[0].p;
    assert_eq!((pitch(), b.versions().as_array().unwrap().len(), b.list().as_array().unwrap().len()), (61, 2, 1));
    d("redo").unwrap(); assert_eq!(pitch(), 67);
    d("undo").unwrap(); d("undo").unwrap(); assert_eq!(pitch(), 60);
    while d("undo").is_ok() {}
    assert!(b.song().tracks.is_empty());
    // Each song has its own history.
    b.command("new_song", &json!({}), By::User, None).unwrap();
    assert!(b.state()["undo"].is_null() && b.versions().as_array().unwrap().is_empty());
    // A damaged history file costs the history, not the song.
    for e in std::fs::read_dir(&dir).unwrap().flatten() { if e.path().extension().is_some_and(|x| x == "jsonl") { std::fs::write(e.path(), b"{\"redo\":fal").unwrap(); } }
    let id = b.list().as_array().unwrap().iter().find(|s| s["tracks"] == 0 && s["title"] == "Untitled").unwrap()["id"].clone();
    b.command("open_song", &json!({ "id": id }), By::User, None).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
#[test] fn agents_see_the_marked_stretch() {
    let (a, dir) = app("range");
    let t = |n: &str, v: Value| tools::run(&a, "x", "claude-code", n, &v).unwrap();
    for i in ["piano", "bass"] { t("add_track", json!({ "instrument": i })); t("write_clip", json!({ "track": if i == "piano" { "Piano" } else { "Bass guitar" }, "start_bar": 1, "bars": 8, "notes": "0 1 C3 90" })); }
    a.select(&json!({ "t": "select", "track": "t1", "range": [16, 32], "tracks": ["t1"], "clips": [] }));
    let r = t("get_song", json!({}));
    assert!(r.contains("SELECTED: bars 5-8 (from_bar 5, bars 4) on t1 \"Piano\""), "{r}");
    a.select(&json!({ "track": "t1", "range": [16, 32], "tracks": ["t1", "t3"] }));
    assert!(t("get_song", json!({})).contains("on every track"));
    a.select(&json!({ "track": "t1", "clip": "c2", "clips": ["c2", "c4"], "range": null }));
    assert!(t("get_song", json!({})).contains("Selected clips: c2 \"Piano\", c4 \"Bass guitar\""));
    std::fs::remove_dir_all(dir).unwrap();
}
/// A hummed tune, in real time against a running song, but with a made-up voice instead of a microphone.
#[test] fn humming_lands_on_the_beat() {
    use levalune::hum::Ear;
    use std::{sync::Mutex, time::{Duration, Instant}};
    let (a, dir) = app("hum");
    let c = |n: &str, v: Value| a.command(n, &v, By::User, None).unwrap();
    c("set_song", json!({ "bpm": 150 })); c("add_track", json!({ "instrument": "kit808" })); c("add_track", json!({ "instrument": "piano" }));
    assert!(a.hum(Some("t1"), Arc::default(), None).unwrap_err().contains("drum track"));
    assert!(a.command("hum", &json!({}), By::Ai, None).is_err());
    a.run(false);
    std::thread::sleep(Duration::from_millis(200));
    let ear = Arc::<Mutex<Ear>>::default();
    c("arm", json!({ "track": "t2" }));
    a.hum(None, ear.clone(), None).unwrap();
    // The singer starts on the first beat after a bar of clicks: 4 beats at 150 BPM are 1.6 s.
    // The singer goes by the click, as people do, and a busy computer may start it late.
    let asked = Instant::now();
    while !a.shared.counting.load(std::sync::atomic::Ordering::Relaxed) { assert!(asked.elapsed() < Duration::from_secs(5), "no count-in"); std::thread::sleep(Duration::from_millis(1)); }
    let (began, rate) = (Instant::now(), 48000u32);
    let tune = [(60.0, 0.0, 0.9), (62.0, 1.0, 1.9), (64.0, 2.0, 2.9), (64.0, 3.0, 3.8), (67.0, 4.0, 6.0)];
    let mut phase = 0f64;
    for k in 0..420u64 {
        let x: Vec<f32> = (0..480).map(|i| { let beat = ((k * 480 + i) as f64 / rate as f64 - 1.6) * 2.5; let Some(n) = tune.iter().find(|n| beat >= n.1 && beat < n.2) else { return 0.0 }; phase += 440.0 * 2f64.powf((n.0 - 69.0) / 12.0) / rate as f64; let p = phase * std::f64::consts::TAU; ((p.sin() + 0.5 * (2.0 * p).sin() + 0.25 * (3.0 * p).sin()) * 0.08) as f32 }).collect();
        let at = began + Duration::from_millis(k * 10);
        ear.lock().unwrap().hear(&x, rate, at);
        std::thread::sleep((at + Duration::from_millis(10)).saturating_duration_since(Instant::now()));
    }
    std::thread::sleep(Duration::from_millis(100));
    c("stop", json!({}));
    let s = a.song();
    let clip = s.clips.first().expect("a recording");
    assert_eq!((clip.name.as_str(), clip.track.as_str(), clip.notes.iter().map(|n| (n.p, n.s, n.d)).collect::<Vec<_>>()), ("Humming", "t2", vec![(60, 0.0, 1.0), (62, 1.0, 1.0), (64, 2.0, 1.0), (64, 3.0, 1.0), (67, 4.0, 2.0)]), "{:?}", clip.notes);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test] fn every_section_is_measured_in_one_go() {
    let (a, dir) = app("sections");
    let t = |n: &str, v: Value| tools::run(&a, "x", "claude-code", n, &v).unwrap();
    t("add_track", json!({ "instrument": "piano" })); t("add_track", json!({ "instrument": "strings" }));
    t("write_clip", json!({ "track": "Piano", "start_bar": 1, "bars": 1, "repeat": 8, "notes": "0 1 C4,E4 70; 2 1 C4,E4 70" }));
    t("write_clip", json!({ "track": "Strings", "start_bar": 5, "bars": 4, "notes": "0 16 C4,G4 110" }));
    t("set_sections", json!({ "sections": [{ "name": "Verse", "start_bar": 1, "bars": 4 }, { "name": "Chorus", "start_bar": 5, "bars": 4 }] }));
    let r = t("measure_mix", json!({ "by_section": true }));
    let l: Vec<&str> = r.lines().filter(|l| l.contains("whole mix")).collect();
    assert!(l.len() == 2 && l[0].starts_with("Verse, bars 1-4") && !l[0].contains("Strings") && l[1].contains("Strings -"), "{r}");
    let whole = |l: &str| -> f64 { l.split("whole mix ").nth(1).unwrap().split(',').next().unwrap().parse().unwrap() };
    assert!(whole(l[1]) > whole(l[0]) + 1.0, "{r}");
    // The same numbers as measuring that section by itself.
    let alone = t("measure_mix", json!({ "start_bar": 5, "bars": 4 }));
    let one: f64 = alone.lines().find(|l| l.starts_with("Whole mix")).unwrap().split(": ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
    assert!((one - whole(l[1])).abs() < 0.4, "{one} against {}", whole(l[1]));
    if levalune::fonts::instrument("windows:0:40").is_some() {
        assert!(t("sounds", json!({ "query": "violins" })).contains("windows:0:40 Violin") && t("sounds", json!({})).contains("Tenor Sax"));
        t("add_track", json!({ "instrument": "violin", "name": "Solo" }));
        assert_eq!(a.song().tracks[2].instrument, "windows:0:40");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
/// Stopping in silence must still reach the window, or it goes on showing a recording that is over.
#[test] fn the_window_hears_that_a_silent_recording_ended() {
    use std::{sync::atomic::Ordering::Relaxed, time::Duration};
    let (a, dir) = app("silent-stop");
    let c = |n: &str, v: Value| a.command(n, &v, By::User, None).unwrap();
    c("add_track", json!({ "instrument": "piano" })); c("settings", json!({ "metronome": false, "hum_song": true, "count_in": 0 }));
    a.run(false);
    a.clients.store(1, Relaxed);
    std::thread::sleep(Duration::from_millis(200));
    let mut rx = a.tx.subscribe();
    let mut last = || { let mut l = None; while let Ok(m) = rx.try_recv() { let v: Value = serde_json::from_str(&m).unwrap(); if v["t"] == "pos" { l = Some((v["recording"] == true, v["playing"] == true)); } } l };
    for hum in [true, false] {
        if hum { a.hum(None, Arc::default(), None).unwrap(); } else { c("record", json!({})); }
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(last(), Some((true, true)), "hum {hum}");
        c("stop", json!({}));
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(last(), Some((false, false)), "hum {hum}");
        assert_eq!(last(), None, "and then it goes quiet");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
