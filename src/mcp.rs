//! `luna mcp`: lets Claude Code and other agents work on the song that is open in Luna.
//! It speaks the Model Context Protocol on stdin/stdout and passes each call to the running app.
use crate::{server::PORT, tools};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

fn call(name: &str, args: &Value, group: &str) -> Result<String, String> {
    let gone = |_| "Luna isn't running. Ask the user to open Luna, then try again.".to_string();
    let port = std::env::var("LUNA_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT);
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(gone)?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    let body = json!({ "name": name, "args": args, "group": group }).to_string();
    write!(s, "POST /api/tool HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).map_err(gone)?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(gone)?;
    let text = String::from_utf8_lossy(&raw);
    let v: Value = text.split_once("\r\n\r\n").and_then(|(_, b)| serde_json::from_str(b).ok()).ok_or("Luna gave an unreadable answer.")?;
    v["text"].as_str().map(str::to_string).ok_or_else(|| v["error"].as_str().unwrap_or("Something went wrong inside Luna.").to_string())
}

pub fn answer(m: &Value, group: &str) -> Option<Value> {
    let id = m.get("id")?.clone();
    let result = match m["method"].as_str().unwrap_or("") {
        "initialize" => json!({
            "protocolVersion": m["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"), "capabilities": { "tools": {} }, "serverInfo": { "name": "luna", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "Luna is a MIDI studio running on the user's computer. These tools change the song that is open in it, and the user sees and hears each change at once and can undo it. Start with get_song. Clips marked \"by the user\" are theirs: build around them. You cannot hear, so run check_song after writing pitched parts."
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools::all().into_iter().map(|t| json!({ "name": t.name, "description": t.about, "inputSchema": t.schema })).collect::<Vec<_>>() }),
        "tools/call" => {
            let empty = json!({});
            let (text, bad) = match call(m["params"]["name"].as_str().unwrap_or(""), m["params"].get("arguments").unwrap_or(&empty), group) { Ok(t) => (t, false), Err(e) => (e, true) };
            json!({ "content": [{ "type": "text", "text": text }], "isError": bad })
        }
        _ => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not found" } })),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

pub fn run() {
    let (mut calls, mut last) = (0u32, std::time::Instant::now());
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
        // Calls in quick succession belong to one request, so one undo takes them all back.
        if last.elapsed() > Duration::from_secs(45) { calls += 1; }
        let reply = answer(&m, &format!("claude-{}-{calls}", std::process::id()));
        last = std::time::Instant::now();
        if let Some(r) = reply { let mut o = std::io::stdout().lock(); if writeln!(o, "{r}").and_then(|_| o.flush()).is_err() { break; } }
    }
}
