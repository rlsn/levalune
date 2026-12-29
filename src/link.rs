//! How a separate `levalune` process reaches the Levalune that is open, starting it when it is not.
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub fn port() -> u16 { std::env::var("LEVALUNE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(crate::server::PORT) }
// This computer answers in under a millisecond; Windows takes two seconds to admit that nobody is there.
fn connect() -> std::io::Result<TcpStream> { TcpStream::connect_timeout(&([127, 0, 0, 1], port()).into(), Duration::from_millis(300)) }
pub fn running() -> bool { connect().is_ok() }

fn send(mut s: TcpStream, path: &str, body: &Value) -> Result<Value, String> {
    let lost = |_| "Levalune closed or stopped answering before it finished. Read the song again before repeating the change.".to_string();
    let _ = s.set_read_timeout(Some(Duration::from_secs(120)));
    let body = body.to_string();
    write!(s, "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", port(), body.len()).map_err(lost)?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(lost)?;
    let text = String::from_utf8_lossy(&raw);
    let v: Value = text.split_once("\r\n\r\n").and_then(|(_, b)| serde_json::from_str(b).ok()).ok_or("Another program is using Levalune's connection, or Levalune gave an unreadable answer.")?;
    match v["error"].as_str() { Some(e) => Err(e.into()), None => Ok(v) }
}
/// Speaks to Levalune only if it is already open.
pub fn post(path: &str, body: &Value) -> Result<Value, String> { send(connect().map_err(|_| "Levalune isn't running.".to_string())?, path, body) }

/// Opens Levalune, with its window or quietly in the background, and waits until it is ready.
pub fn start(window: bool) -> Result<(), String> {
    let exe: PathBuf = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name(if cfg!(windows) { "levalune-app.exe" } else { "levalune-app" });
    if !exe.exists() { return Err(format!("Levalune isn't running and {} is missing. Build it with: cargo build --release", exe.display())); }
    spawn(&exe, if window { &[] } else { &["--background"] }).map_err(|e| format!("Levalune could not be started: {e}"))?;
    let until = Instant::now() + Duration::from_secs(15);
    while Instant::now() < until {
        if post("/api/hello", &json!({})).is_ok_and(|v| !window || v["window"] == true) { return Ok(()); }
        std::thread::sleep(Duration::from_millis(100));
    }
    if running() { Ok(()) } else { Err("Levalune was started but did not open. Ask the user to open it.".into()) }
}
#[cfg(windows)]
fn spawn(exe: &std::path::Path, args: &[&str]) -> std::io::Result<()> {
    use std::os::windows::{io::AsRawHandle, process::CommandExt};
    use windows::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation};
    // Otherwise the window would hold on to our output, and whoever is reading it would wait until Levalune closes.
    for h in [std::io::stdin().as_raw_handle(), std::io::stdout().as_raw_handle(), std::io::stderr().as_raw_handle()] {
        // Safe: only changes a flag on handles this process owns.
        let _ = unsafe { SetHandleInformation(HANDLE(h), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) };
    }
    let go = |flags: u32| std::process::Command::new(exe).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).creation_flags(flags).spawn().map(|_| ());
    // Outlive the agent that started it: detached, and out of its job where that is allowed.
    go(0x0100_0000 | 0x0000_0008 | 0x0000_0200).or_else(|_| go(0x0000_0008 | 0x0000_0200))
}
#[cfg(not(windows))]
fn spawn(exe: &std::path::Path, args: &[&str]) -> std::io::Result<()> { std::process::Command::new(exe).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|_| ()) }

/// Runs one tool for an agent. `key` tells apart two agents with the same name.
pub fn call(key: &str, name: &str, tool: &str, args: &Value) -> Result<String, String> {
    if tool == "guide" { return Ok(crate::tools::GUIDE.into()); }
    // Levalune runs in another folder, so paths have to be complete before they leave this one.
    let mut args = args.clone();
    for k in ["path", "to"] { if let Some(p) = args[k].as_str().filter(|p| !p.is_empty()).and_then(|p| std::path::absolute(p).ok()) { args[k] = json!(p.display().to_string()); } }
    let s = match connect() { Ok(s) => s, Err(_) => { start(false)?; connect().map_err(|_| "Levalune isn't running. Ask the user to open it.")? } };
    let v = send(s, "/api/tool", &json!({ "key": key, "agent": name, "name": tool, "args": args }))?;
    v["text"].as_str().map(str::to_string).ok_or_else(|| "Something went wrong inside Levalune.".into())
}
