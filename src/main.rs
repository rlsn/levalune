//! The `levalune` command. The window itself is `levalune-app`, which this opens.
use levalune::{cli, link, mcp};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let end = match args.first().map(String::as_str) {
        Some("mcp") => return mcp::run(),
        None if link::running() => link::post("/api/show", &serde_json::json!({})).map(|_| String::new()),
        None => link::start(true).map(|_| String::new()),
        Some(_) => cli::run(&args),
    };
    match end {
        Ok(t) => { use std::io::Write; let _ = writeln!(std::io::stdout(), "{}", t.trim_end()); }
        Err(e) => { eprintln!("{e}"); std::process::exit(1) }
    }
}
