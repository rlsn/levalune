//! `levalune mcp`: lets Claude Code, Codex and other agents work on the song that is open in Levalune.
//! It speaks the Model Context Protocol on stdin/stdout and passes each call to the running app.
use crate::{agents::friendly, link, tools};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ABOUT: &str = "Levalune is a MIDI studio on the user's computer. These tools change the song that is open in it, and the user sees and hears each change at once and can undo it. If Levalune is closed, the first call opens it. Before writing music for the first time in a conversation, call guide. Start each request with get_song: it also says what the user has selected and recorded last. When it says bars are SELECTED, requests mean just those bars. Clips marked \"by the user\" are theirs: build around them. To change some notes and leave the rest, use edit_notes. You cannot hear, so run check_song after writing pitched parts and measure_mix when balancing.";

pub fn answer(m: &Value, call: impl Fn(&str, &Value) -> Result<String, String>) -> Option<Value> {
    let id = m.get("id")?.clone();
    let result = match m["method"].as_str()? {
        "initialize" => json!({ "protocolVersion": m["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"), "capabilities": { "tools": {} }, "serverInfo": { "name": "levalune", "title": "Levalune", "version": env!("CARGO_PKG_VERSION") }, "instructions": ABOUT }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools::all().into_iter().map(|t| json!({ "name": t.name, "description": t.about, "inputSchema": t.schema, "annotations": { "readOnlyHint": t.reads, "openWorldHint": false } })).collect::<Vec<_>>() }),
        "tools/call" => {
            let empty = json!({});
            let (text, bad) = match call(m["params"]["name"].as_str().unwrap_or(""), m["params"].get("arguments").unwrap_or(&empty)) { Ok(t) => (t, false), Err(e) => (e, true) };
            json!({ "content": [{ "type": "text", "text": text }], "isError": bad })
        }
        _ => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not found" } })),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

pub fn run() {
    let key = format!("mcp{}", std::process::id());
    let name = Arc::new(Mutex::new(String::new()));
    let (k, n) = (key.clone(), name.clone());
    // Lets Levalune show who is connected. It never opens Levalune by itself; only a tool call does that.
    std::thread::spawn(move || loop {
        let name = n.lock().unwrap().clone();
        if !name.is_empty() { let _ = link::post("/api/hello", &json!({ "key": k, "agent": name })); }
        std::thread::sleep(Duration::from_secs(if name.is_empty() { 1 } else { 5 }));
    });
    let reply = |r: Option<Value>| if let Some(r) = r { let mut o = std::io::stdout().lock(); let _ = writeln!(o, "{r}").and_then(|_| o.flush()); };
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
        if m["method"] == "initialize" { let c = &m["params"]["clientInfo"]; *name.lock().unwrap() = friendly(c["name"].as_str().unwrap_or("")); }
        let (key, name) = (key.clone(), name.lock().unwrap().clone());
        let go = move |m: &Value| answer(m, |tool, args| link::call(&key, &name, tool, args));
        // Everything runs in order, except waiting for the user, which must not hold up the rest.
        if m["params"]["name"] == "wait_for_user" { std::thread::spawn(move || reply(go(&m))); } else { reply(go(&m)); }
    }
    let _ = link::post("/api/hello", &json!({ "key": key, "gone": true }));
}
