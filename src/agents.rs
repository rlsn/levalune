//! The outside agents working on the song: who they are, and what they have not seen yet.
use std::time::{Duration, Instant};

/// An agent whose link has been silent this long has gone away.
const GONE: Duration = Duration::from_secs(16);
/// Calls closer together than this belong to one request, so one undo takes them all back.
const SAME_REQUEST: Duration = Duration::from_secs(60);

pub struct Agent { pub key: String, name: String, seen: Instant, linked: bool, busy: u32, last: Option<Instant>, turn: u32, known: u64 }
#[derive(Default)]
pub struct Agents { list: Vec<Agent> }

/// Agents introduce themselves with a program name; people know them by another.
pub fn friendly(name: &str) -> String {
    let n = name.trim().to_lowercase();
    match () {
        _ if n.is_empty() => "An agent".into(),
        _ if n.starts_with("claude-code") || n == "claude code" => "Claude Code".into(),
        _ if n.contains("codex") => "Codex".into(),
        _ if n == "claude-ai" => "Claude".into(),
        _ if n.contains("gemini") => "Gemini CLI".into(),
        _ if n.starts_with("cursor") => "Cursor".into(),
        _ => name.trim().chars().filter(|c| !c.is_control()).take(40).collect(),
    }
}

impl Agents {
    /// `now` is how many changes the song has seen; a newcomer has nothing to catch up on.
    pub fn meet(&mut self, key: &str, name: &str, now: u64) -> &mut Agent {
        let i = self.list.iter().position(|a| a.key == key).unwrap_or_else(|| {
            self.list.retain(|a| a.linked || a.seen.elapsed() < Duration::from_secs(3600));
            self.list.push(Agent { key: key.into(), name: friendly(name), seen: Instant::now(), linked: false, busy: 0, last: None, turn: 0, known: now });
            self.list.len() - 1
        });
        self.list[i].seen = Instant::now();
        &mut self.list[i]
    }
    fn get(&mut self, key: &str) -> Option<&mut Agent> { self.list.iter_mut().find(|a| a.key == key) }

    /// The link's sign of life.
    pub fn alive(&mut self, key: &str, name: &str, here: bool, now: u64) { if here { self.meet(key, name, now).linked = true; } else { self.list.retain(|a| a.key != key); } }
    pub fn expire(&mut self) { self.list.retain(|a| !a.linked || a.busy > 0 || a.seen.elapsed() < GONE); }

    /// Starts a call. Returns the undo group it belongs to.
    pub fn begin(&mut self, key: &str, name: &str, now: u64) -> String {
        let a = self.meet(key, name, now);
        if a.last.is_none_or(|l| l.elapsed() > SAME_REQUEST) && a.busy == 0 { a.turn += 1; }
        a.busy += 1;
        format!("{key}#{}", a.turn)
    }
    /// Ends a call. A new request starts after the user has been heard from.
    pub fn end(&mut self, key: &str, heard: bool) {
        if let Some(a) = self.get(key) { a.busy = a.busy.saturating_sub(1); a.last = (!heard).then(Instant::now); a.seen = Instant::now(); }
    }
    /// Nobody has called for this long.
    pub fn quiet(&self, d: Duration) -> bool { self.list.iter().all(|a| a.busy == 0 && a.seen.elapsed() > d) }
    pub fn known(&mut self, key: &str) -> u64 { self.get(key).map_or(0, |a| a.known) }
    pub fn learn(&mut self, key: &str, now: u64) { if let Some(a) = self.get(key) { a.known = now; } }
    pub fn name(&self, group: &str) -> String { let key = group.split('#').next().unwrap_or(""); self.list.iter().find(|a| a.key == key).map_or("An agent".into(), |a| a.name.clone()) }
}
