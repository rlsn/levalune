//! `levalune <command>`: the same tools as MCP, for agents and scripts that would rather use a shell.
use crate::tools::{Tool, all};
use serde_json::{Map, Value, json};
use std::fmt::Write;

fn first(s: &str) -> &str { s.split_once(". ").map_or(s.lines().next().unwrap_or(s), |x| x.0).trim_end_matches('.') }

pub fn help() -> String {
    let mut o = String::from("Levalune, a MIDI studio that agents can play.\n\nUsage:\n  levalune                        Open Levalune\n  levalune <command> [key=value]  Change or read the song that is open (works with the window closed too)\n  levalune help <command>         What a command takes\n  levalune mcp                    Serve the same commands over MCP (stdin and stdout)\n\nCommands:\n");
    for t in all() { let _ = writeln!(o, "  {:<15} {}", t.name, first(&t.about)); }
    o.push_str("\nValues:\n  levalune add_track instrument=pad name=\"Warm pad\" eq.low=-3\n  levalune write_clip track=\"Warm pad\" start_bar=1 bars=2 notes=\"0 4 A2,E3,C4 72; 4 4 F2,C4,A3 70\"\n  levalune write_clip track=Drums start_bar=1 bars=1 drums.kick=\"X...x...\" drums.snare=\"....X...\"\n  levalune set_loop '{\"start_bar\": 1, \"bars\": 4}'     JSON works too; use - to read it from stdin\n  levalune batch - < song.json                         Many changes at once: {\"steps\": [{\"tool\": ..., \"args\": {...}}]}\n\nTracks can be named by id or name. Agents new to Levalune should start with: levalune guide\n");
    o
}
pub fn help_for(t: &Tool) -> String {
    let mut o = format!("levalune {}\n\n{}\n", t.name, t.about);
    fn list(o: &mut String, schema: &Value, prefix: &str) {
        let need: Vec<&str> = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        for (k, p) in schema["properties"].as_object().into_iter().flatten() {
            let kind = p["type"].as_str().unwrap_or("");
            if kind == "object" && p["properties"].is_object() { list(o, p, &format!("{prefix}{k}.")); continue; }
            let about = p["description"].as_str().unwrap_or("");
            let choice = p["enum"].as_array().map_or(String::new(), |e| format!("one of {}", e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")));
            let kind = match kind { "array" if p["items"]["type"] == "string" => "names, separated by commas", "array" => "JSON list", "boolean" => "true or false", k => k };
            let _ = writeln!(o, "  {prefix}{k}{} ({kind}) {about}{choice}", if need.contains(&k.as_str()) { "  required" } else { "" });
            // What each thing in such a list can have, one level further in.
            if p["items"]["properties"].is_object() && k != "steps" { list(o, &p["items"], &format!("  {prefix}{k}[].")); }
        }
    }
    if t.schema["properties"].as_object().is_some_and(|p| !p.is_empty()) { o.push('\n'); list(&mut o, &t.schema, ""); }
    o
}

/// Reads `key=value` words, dotted for nested settings, using the tool's own schema to know each type.
pub fn parse(t: &Tool, words: &[String]) -> Result<Value, String> {
    let mut out = Map::new();
    for w in words {
        if w.trim_start().starts_with('{') {
            match serde_json::from_str(w) { Ok(Value::Object(m)) => out.extend(m), _ => return Err(format!("This is not valid JSON: {w}")) }
            continue;
        }
        let (key, value) = w.trim_start_matches("--").split_once('=').ok_or_else(|| format!("Write \"{w}\" as key=value. See: levalune help {}", t.name))?;
        // Setting names may be written with dashes; names of the user's own tracks are left alone.
        let mut path: Vec<String> = key.split('.').enumerate().map(|(i, k)| if i > 0 && key.starts_with("levels.") { k.to_string() } else { k.replace('-', "_") }).collect();
        let (mut schema, mut at) = (&t.schema, &mut out);
        let last = path.pop().unwrap_or_default();
        let unknown = || format!("{} has no setting \"{key}\". See: levalune help {}", t.name, t.name);
        for k in &path {
            schema = inner(schema, k).ok_or_else(unknown)?;
            at = at.entry(k.clone()).or_insert_with(|| json!({})).as_object_mut().ok_or_else(unknown)?;
        }
        let found = inner(schema, &last).ok_or_else(unknown)?;
        let kind = found["type"].as_str().unwrap_or("string");
        let v = match kind {
            "string" => json!(value),
            "boolean" => match value { "true" | "on" | "yes" | "1" => json!(true), "false" | "off" | "no" | "0" => json!(false), _ => return Err(format!("{key} must be true or false.")) },
            "integer" => json!(value.parse::<i64>().map_err(|_| format!("{key} must be a whole number."))?),
            "number" => json!(value.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("{key} must be a number."))?),
            // A plain list of names can be written with commas.
            "array" if found["items"]["type"] == "string" && !value.trim_start().starts_with('[') => value.split(',').map(str::trim).filter(|x| !x.is_empty()).collect(),
            _ => serde_json::from_str(value).map_err(|_| format!("{key} must be JSON."))?,
        };
        at.insert(last, v);
    }
    Ok(Value::Object(out))
}

/// What a schema says about one key, whether it is listed or any name will do.
fn inner<'a>(schema: &'a Value, key: &str) -> Option<&'a Value> { schema["properties"].get(key).or_else(|| schema.get("additionalProperties").filter(|a| a.is_object())) }

/// Which agent is running this command, as far as its shell gives away.
fn who() -> String {
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    if let Ok(n) = std::env::var("LEVALUNE_AGENT") && !n.trim().is_empty() { return n; }
    if std::env::vars_os().any(|(k, _)| k.to_string_lossy().starts_with("CODEX_SANDBOX") || k == "CODEX_THREAD_ID") { return "codex".into(); }
    if set("CLAUDECODE") { return "claude-code".into(); }
    if set("GEMINI_CLI") { return "gemini".into(); }
    if set("CURSOR_AGENT") { return "cursor".into(); }
    "Command line".into()
}

pub fn run(args: &[String]) -> Result<String, String> {
    let name = args[0].replace('-', "_");
    let tools = all();
    let find = |n: &str| tools.iter().find(|t| t.name == n);
    if matches!(args[0].as_str(), "help" | "--help" | "-h") {
        return match args.get(1) { None => Ok(help()), Some(n) => find(&n.replace('-', "_")).map(help_for).ok_or(format!("There is no command \"{n}\". See: levalune help")) };
    }
    if matches!(args[0].as_str(), "--version" | "-V") { return Ok(format!("levalune {}\n", env!("CARGO_PKG_VERSION"))); }
    let tool = find(&name).ok_or(format!("There is no command \"{}\". See: levalune help", args[0]))?;
    let mut words = args[1..].to_vec();
    if words.iter().any(|w| w == "--help" || w == "-h") { return Ok(help_for(tool)); }
    for w in words.iter_mut().filter(|w| *w == "-") { *w = std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?.trim_start_matches('\u{feff}').trim().to_string(); }
    let args = parse(tool, &words)?;
    let who = who();
    crate::link::call(&format!("cli-{}", who.to_lowercase()), &who, tool.name, &args)
}
