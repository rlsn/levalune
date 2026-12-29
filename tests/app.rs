use luna::app::{App, takes};
use luna::engine::Played;
use luna::song::By;
use luna::{mcp, tools};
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
#[test] fn an_ai_request_is_one_undo_and_songs_survive_a_restart() {
    let (a, dir) = app("undo");
    let t = |n: &str, v: Value| tools::run(&a, n, &v, "ai-1").unwrap();
    t("set_song", json!({ "bpm": 84, "key": "D minor", "title": "Tide" }));
    t("add_track", json!({ "instrument": "pad", "name": "Pad" }));
    t("write_clip", json!({ "track": "Pad", "start_bar": 1, "bars": 4, "notes": "0 4 D3,F3,A3 70" }));
    assert!(tools::run(&a, "add_recording", &json!({}), "ai-1").is_err());
    assert!(tools::run(&a, "transport", &json!({ "action": "record", "track": "Pad" }), "ai-1").unwrap_err().contains("window"));
    a.command("undo", &json!({}), By::User, None).unwrap();
    assert!(a.song().tracks.is_empty() && a.song().bpm == 100.0);
    a.command("redo", &json!({}), By::User, None).unwrap();
    assert_eq!(a.song().clips.len(), 1);
    a.save();
    let b = App::new(dir.clone());
    assert_eq!((b.song().title.as_str(), b.song().clips.len()), ("Tide", 1));
    let one = b.export("midi", None).unwrap(); let two = b.export("midi", None).unwrap();
    assert!(one != two && one.exists() && two.exists());
    assert!(b.command("open_song", &json!({ "id": "../settings" }), By::User, None).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test] fn claude_code_link_speaks_the_protocol() {
    let init = mcp::answer(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }), "g").unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(mcp::answer(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }), "g").is_none());
    let list = mcp::answer(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }), "g").unwrap();
    assert!(list["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "write_clip" && t["inputSchema"]["required"][0] == "track"));
}
