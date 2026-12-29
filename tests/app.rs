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

#[test] fn the_recording_instrument_cannot_change_mid_take() {
    let (a, dir) = app("arm");
    let c = |n: &str, v: Value| a.command(n, &v, By::User, None).unwrap();
    c("add_track", json!({ "instrument": "pad" })); c("add_track", json!({ "instrument": "piano" }));
    assert_eq!(a.state()["armed"], "t1");
    c("record", json!({ "track": "t2" })); c("arm", json!({ "track": "t1" }));
    assert_eq!(a.state()["armed"], "t2");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A stand-in for the Claude API: answers with a tool call, then with words, and keeps what it was sent.
#[tokio::test(flavor = "multi_thread")] async fn the_composer_runs_tools_and_remembers_the_conversation() {
    use axum::{Json, Router, extract::State, http::header::CONTENT_TYPE, routing::post};
    use std::sync::Mutex;
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sse = |v: Vec<Value>| v.iter().map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap())).collect::<String>();
    let start = |n: usize| json!({ "type": "message_start", "message": { "id": format!("msg_{n}"), "type": "message", "role": "assistant", "model": "claude-opus-5-6", "content": [], "stop_reason": null, "stop_sequence": null, "usage": { "input_tokens": 1, "output_tokens": 1 } } });
    let end = |r: &str| [json!({ "type": "message_delta", "delta": { "stop_reason": r, "stop_sequence": null }, "usage": { "output_tokens": 9 } }), json!({ "type": "message_stop" })];
    let tool = |i: usize, name: &str, input: Value| vec![json!({ "type": "content_block_start", "index": i, "content_block": { "type": "tool_use", "id": format!("toolu_{i}"), "name": name, "input": {} } }), json!({ "type": "content_block_delta", "index": i, "delta": { "type": "input_json_delta", "partial_json": input.to_string() } }), json!({ "type": "content_block_stop", "index": i })];
    let mut first = vec![start(1)];
    first.extend(tool(0, "add_track", json!({ "instrument": "bass", "name": "Bass" })));
    first.extend(tool(1, "write_clip", json!({ "track": "Bass", "start_bar": 1, "bars": 1, "notes": "0 1 A1 95" })));
    first.extend(tool(2, "write_clip", json!({ "track": "Bass", "start_bar": 1 })));
    first.extend(end("tool_use"));
    let mut second = vec![start(2), json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }), json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "Added a bass." } }), json!({ "type": "content_block_stop", "index": 0 })];
    second.extend(end("end_turn"));
    let bodies = Arc::new([sse(first), sse(second)]);
    let s = seen.clone();
    let api = Router::new().route("/v1/messages", post(move |State(()): State<()>, Json(b): Json<Value>| { let (s, bodies) = (s.clone(), bodies.clone()); async move { let mut s = s.lock().unwrap(); s.push(b); ([(CONTENT_TYPE, "text/event-stream")], bodies[(s.len() - 1).min(1)].clone()) } })).with_state(());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    unsafe { std::env::set_var("ANTHROPIC_BASE_URL", format!("http://{}", l.local_addr().unwrap())); std::env::set_var("ANTHROPIC_API_KEY", "test-key"); }
    tokio::spawn(async move { axum::serve(l, api).await });
    let (a, dir) = app("ai");
    let mut rx = a.tx.subscribe();
    let ask = |t: &str| a.ai.ask(&a, t.into(), "The song is stopped.".into()).unwrap();
    ask("add a bass");
    let mut said = String::new();
    let mut wait = async |said: &mut String| loop {
        let m: Value = serde_json::from_str(&tokio::time::timeout(std::time::Duration::from_secs(20), rx.recv()).await.expect("the composer never finished").unwrap()).unwrap();
        if m["t"] == "ai" { match m["k"].as_str().unwrap() { "text" => said.push_str(m["text"].as_str().unwrap()), "done" => break, "error" => panic!("{m}"), _ => {} } }
    };
    wait(&mut said).await;
    assert_eq!(said, "Added a bass.");
    assert_eq!((a.song().tracks.len(), a.song().clips.len(), a.song().clips[0].by), (1, 1, By::Ai));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    ask("thanks"); wait(&mut said).await;
    let seen = seen.lock().unwrap();
    let results = seen[1]["messages"][2]["content"].as_array().unwrap();
    assert_eq!(results.iter().map(|r| r["is_error"] == true).collect::<Vec<_>>(), [false, false, true], "{results:?}");
    assert_eq!(seen[2]["messages"].as_array().unwrap().len(), 5);
    assert_eq!(seen[2]["messages"].as_array().unwrap()[..3], seen[1]["messages"].as_array().unwrap()[..3], "history must only grow");
    assert_eq!((seen[0]["model"].as_str(), seen[0]["output_config"]["effort"].as_str(), seen[0]["fallbacks"].as_str()), (Some("claude-opus-5-6"), Some("medium"), Some("default")));
    assert!(seen[0]["tools"].as_array().unwrap().len() > 10);
    std::fs::remove_dir_all(dir).unwrap();
}
