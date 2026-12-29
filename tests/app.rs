use luna::app::{App, takes};
use luna::engine::Played;
use luna::song::By;
use luna::{cli, mcp, tools};
use serde_json::{Value, json};
use std::sync::Arc;

fn ev(on: bool, p: u8, beat: f64) -> Played { Played { on, p, v: 90, beat } }
fn app(name: &str) -> (Arc<App>, std::path::PathBuf) { let d = std::env::temp_dir().join(format!("luna-test-{name}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); (App::new(d.clone()), d) }

#[test] fn looped_recording_becomes_takes() {
    // Early on beat one, a normal note, one just before the loop point meant for the next downbeat, and one held at the end.
    let e = [ev(true, 60, -0.08), ev(false, 60, 0.9), ev(true, 62, 2.03), ev(false, 62, 2.5), ev(true, 64, 3.95), ev(false, 64, 5.0), ev(true, 65, 14.0)];
    let (t, len) = takes(&e, Some(4.0), 4.0, 0.25, 15.0);
    assert_eq!((t.len(), len), (3, 4.0));
    assert_eq!(t[0].iter().map(|n| (n.p, n.s)).collect::<Vec<_>>(), [(60, 0.0), (62, 2.0)]);
    assert_eq!(t[1].iter().map(|n| (n.p, n.s)).collect::<Vec<_>>(), [(64, 0.0)]);
    assert_eq!((t[2][0].s, t[2][0].d), (2.0, 1.0));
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
    let one = b.export("midi", None, None).unwrap(); let two = b.export("midi", None, None).unwrap();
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
    a.select(Some("t1"), Some("c2"));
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
