//! One running Luna: the open song with its undo history, the engine, and everyone watching.
use crate::agents::Agents;
use crate::audio::{self, Stream};
use crate::engine::{Engine, Msg, Played, Shared, Slots, bounce, wav};
use crate::song::{By, Done, Note, Res, Song};
use crate::{MAX_TRACKS, midi};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

struct Step { song: Song, label: String, group: Option<String> }

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub metronome: bool, pub count_in: u32,
    /// Recorded notes snap to this many beats; 0 keeps them exactly as played.
    pub grid: f64,
    /// Lets other apps make sound at the same time, at the cost of a longer delay.
    pub share_audio: bool, pub device: Option<String>, pub last: Option<String>,
}
impl Default for Settings { fn default() -> Self { Settings { metronome: true, count_in: 1, grid: 0.25, share_audio: false, device: None, last: None } } }

struct Recording { track: String, start: f64, cycle: Option<f64>, events: Vec<Played> }

struct Inner { song: Song, file: String, undo: Vec<Step>, redo: Vec<Step>, slots: Slots, armed: Option<String>, settings: Settings, rec: Option<Recording>, cue: f64, dirty: bool, was_playing: bool,
    /// What the window has selected: a track, and maybe a clip.
    selected: (Option<String>, Option<String>), take: Option<String>, news: News }

/// Who changed what lately, so an agent can be told what happened behind its back. The user is "".
#[derive(Default)]
struct News { count: u64, items: VecDeque<(u64, String, String)>, at: Option<Instant> }
impl News {
    fn add(&mut self, who: &str, text: String) {
        self.count += 1;
        if who.is_empty() { self.at = Some(Instant::now()); }
        if let Some(l) = self.items.back_mut() && l.1 == who && l.2 == text { l.0 = self.count; return; }
        self.items.push_back((self.count, who.into(), text));
        if self.items.len() > 30 { self.items.pop_front(); }
    }
    fn since(&self, n: u64, me: &str) -> Vec<&(u64, String, String)> { self.items.iter().filter(|i| i.0 > n && i.1 != me).collect() }
}

pub struct App {
    pub shared: Arc<Shared>, pub tx: broadcast::Sender<String>, pub clients: AtomicUsize, pub agents: Mutex<Agents>,
    /// Opens the window, when this Luna is able to have one.
    pub window: OnceLock<Box<dyn Fn() + Send + Sync>>, sound: AtomicBool, shown: AtomicBool,
    inner: Mutex<Inner>, stream: Mutex<Option<Stream>>, audio_error: Mutex<String>, pub inputs: Mutex<Vec<String>>, dir: PathBuf,
}

fn stamp() -> String { format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())) }
fn valid(id: &str) -> bool { !id.is_empty() && id.len() < 40 && id.chars().all(|c| c.is_ascii_alphanumeric()) }

/// Turns raw key presses into notes. Beats count from the start of recording; when looping, each
/// time round becomes its own take.
pub fn takes(events: &[Played], cycle: Option<f64>, bar: f64, grid: f64, end: f64) -> (Vec<Vec<Note>>, f64) {
    let mut open: Vec<(u8, u8, f64)> = vec![];
    let mut notes: Vec<Note> = vec![];
    let mut close = |o: (u8, u8, f64), at: f64| {
        // A little early on the first beat still belongs to it; earlier than that was warming up.
        if o.2 < -0.35 || at <= 0.0 { return; }
        let from = o.2.max(0.0);
        let s = if grid > 0.0 { (from / grid).round() * grid } else { from };
        notes.push(Note { p: o.0, v: o.1, s, d: (at - from).max(0.05) });
    };
    for e in events {
        if let Some(i) = open.iter().position(|o| o.0 == e.p) { let o = open.remove(i); close(o, e.beat); }
        if e.on { open.push((e.p, e.v, e.beat)); }
    }
    for o in open { close(o, end.max(o.2 + 0.1)); }
    notes.sort_by(|a, b| a.s.total_cmp(&b.s));
    match cycle {
        Some(len) => {
            let mut out: Vec<Vec<Note>> = vec![];
            for n in notes {
                let pass = (n.s / len + 1e-9).floor();
                let s = (n.s - pass * len).max(0.0);
                while out.len() <= pass as usize { out.push(vec![]); }
                out[pass as usize].push(Note { s, d: n.d.min(len - s), ..n });
            }
            out.retain(|t| !t.is_empty());
            (out, len)
        }
        None => {
            let last = notes.iter().map(|n| n.s + n.d).fold(0.0, f64::max);
            (if notes.is_empty() { vec![] } else { vec![notes] }, (((last - 0.1) / bar).ceil() * bar).max(bar))
        }
    }
}

impl App {
    pub fn new(dir: PathBuf) -> Arc<App> {
        let _ = std::fs::create_dir_all(&dir);
        let settings: Settings = std::fs::read(dir.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let app = Arc::new(App {
            shared: Arc::default(), tx: broadcast::channel(4096).0, clients: AtomicUsize::new(0), agents: Default::default(), window: OnceLock::new(), sound: AtomicBool::new(false), shown: AtomicBool::new(false), stream: Mutex::new(None), audio_error: Mutex::default(), inputs: Mutex::default(),
            inner: Mutex::new(Inner { song: Song::default(), file: stamp(), undo: vec![], redo: vec![], slots: Slots::default(), armed: None, settings: settings.clone(), rec: None, cue: 0.0, dirty: false, was_playing: false, selected: (None, None), take: None, news: News::default() }), dir,
        });
        if let Some(id) = &settings.last { let _ = app.open(id, ""); }
        app
    }

    /// Opens the sound device and starts the housekeeping thread.
    pub fn run(self: &Arc<Self>, sound: bool) {
        self.sound.store(sound, Relaxed);
        let app = self.clone();
        std::thread::spawn(move || {
            if sound { app.open_audio(); } else { *app.stream.lock().unwrap() = Some(audio::open_silent(Engine::new(app.shared.clone()))); let mut i = app.inner(); app.plan(&mut i); }
            let (mut saved, mut checked) = (Instant::now(), Instant::now());
            loop {
                std::thread::sleep(Duration::from_millis(33));
                app.pump();
                if app.agents.lock().unwrap().expire() { app.tell_agents(); }
                if saved.elapsed() > Duration::from_secs(1) { saved = Instant::now(); app.save(); }
                if app.sound.load(Relaxed) && checked.elapsed() > Duration::from_secs(2) {
                    checked = Instant::now();
                    if app.stream.lock().unwrap().as_ref().is_none_or(|s| s.stats.lost.load(Relaxed)) { app.open_audio(); }
                }
            }
        });
    }
    /// A Luna working in the background has no sound until its window opens.
    pub fn wake(self: &Arc<Self>) { if !self.sound.swap(true, Relaxed) { self.open_audio(); } }
    pub fn opened(&self) { self.shown.store(true, Relaxed); }
    pub fn closed(&self) -> bool { !self.shown.load(Relaxed) }
    fn inner(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn tell_agents(&self) { let v = self.agents.lock().unwrap().view(); self.tell(json!({ "t": "agents", "agents": v })); }
    pub fn tell(&self, v: Value) { let _ = self.tx.send(v.to_string()); }

    pub fn open_audio(self: &Arc<Self>) {
        let (device, share) = { let i = self.inner(); (i.settings.device.clone(), i.settings.share_audio) };
        *self.stream.lock().unwrap() = None; // an exclusive device must be let go before it can be reopened
        let shared = self.shared.clone();
        let opened = audio::open_best(device, share, || Engine::new(shared.clone()));
        let was = std::mem::take(&mut *self.audio_error.lock().unwrap());
        match opened {
            Ok(s) => { *self.stream.lock().unwrap() = Some(s); { let mut i = self.inner(); self.plan(&mut i); self.shared.send(Msg::Metronome(false)); } self.tell(json!({ "t": "audio", "audio": self.audio() })); }
            Err(e) => { *self.audio_error.lock().unwrap() = e.clone(); if was != e { self.tell(json!({ "t": "audio", "audio": self.audio() })); } }
        }
    }
    pub fn audio(&self) -> Value {
        let s = self.stream.lock().unwrap();
        let Some(s) = s.as_ref() else { return json!({ "error": *self.audio_error.lock().unwrap() }) };
        json!({ "device": s.info.device, "exclusive": s.info.mode == audio::Mode::Exclusive, "ms": s.stats.latency_frames.load(Relaxed) as f64 * 1000.0 / s.info.sample_rate as f64, "dropouts": s.stats.dropouts.load(Relaxed), "load": s.stats.peak_load.load(Relaxed) as f64 / 10.0 })
    }

    fn plan(&self, i: &mut Inner) {
        let p = i.slots.plan(&i.song);
        self.shared.send(Msg::Plan(Box::new(p)));
        if i.armed.as_ref().is_none_or(|a| i.slots.slot(a).is_none()) { i.armed = i.song.tracks.first().map(|t| t.id.clone()); }
        self.shared.send(Msg::Live(i.armed.as_ref().and_then(|a| i.slots.slot(a))));
    }
    fn song_message(&self, i: &Inner, by: Option<By>, id: Option<&str>) -> Value {
        json!({ "t": "song", "song": i.song, "undo": i.undo.last().map(|s| &s.label), "redo": i.redo.last().map(|s| &s.label), "armed": i.armed, "by": by, "id": id })
    }
    fn changed(&self, i: &mut Inner, by: Option<By>, id: Option<&str>) { i.dirty = true; self.plan(i); self.tell(self.song_message(i, by, id)); }

    pub fn state(&self) -> Value {
        let i = self.inner();
        let mut v = self.song_message(&i, None, None);
        v["settings"] = json!(i.settings); v["file"] = json!(i.file); v["audio"] = self.audio(); v["inputs"] = json!(*self.inputs.lock().unwrap());
        v["pos"] = json!(self.shared.position()); v["agents"] = self.agents.lock().unwrap().view();
        v["cli"] = json!(std::env::current_exe().map(|p| p.with_file_name(if cfg!(windows) { "luna.exe" } else { "luna" }).display().to_string()).unwrap_or_default());
        v["instruments"] = crate::instruments::INSTRUMENTS.iter().map(|x| json!({ "id": x.id, "label": x.label, "drums": x.drums, "about": x.about })).collect();
        v["drums"] = crate::instruments::DRUMS.iter().map(|d| json!({ "name": d.0, "p": d.1 })).collect();
        v
    }
    pub fn song(&self) -> Song { self.inner().song.clone() }
    pub fn settings(&self) -> Settings { self.inner().settings.clone() }

    /// Changes the song. Commands that share a group become one undo step.
    fn edit(&self, name: &str, a: &Value, by: By, group: Option<&str>) -> Res<Done> {
        let mut i = self.inner();
        let before = i.song.clone();
        let done = i.song.run(name, a, by)?;
        self.push(&mut i, before, name, by, group);
        i.news.add(who(group.filter(|_| by == By::Ai)), done.text.clone());
        self.changed(&mut i, Some(by), done.id.as_deref().or(a["clip"].as_str()).or(a["track"].as_str()));
        Ok(done)
    }
    fn push(&self, i: &mut Inner, before: Song, name: &str, by: By, group: Option<&str>) {
        i.redo.clear();
        if group.is_some() && i.undo.last().is_some_and(|s| s.group.as_deref() == group) { return; }
        let label = if by == By::Ai { format!("{} changes", self.agents.lock().unwrap().name(group.unwrap_or(""))) } else { name.replace('_', " ") };
        i.undo.push(Step { song: before, label, group: group.map(str::to_string) });
        if i.undo.len() > 200 { i.undo.remove(0); }
    }

    /// Everything the window can ask for.
    pub fn command(self: &Arc<Self>, name: &str, a: &Value, by: By, group: Option<&str>) -> Res<Done> {
        let ok = |s: &str| Ok(Done::from(s.to_string()));
        match name {
            "undo" | "redo" => {
                let mut i = self.inner();
                let step = if name == "undo" { i.undo.pop() } else { i.redo.pop() }.ok_or(format!("Nothing to {name}."))?;
                let label = step.label.clone();
                let back = Step { song: std::mem::replace(&mut i.song, step.song), label: step.label, group: None };
                if name == "undo" { i.redo.push(back) } else { i.undo.push(back) }
                i.news.add("", format!("{} {}.", if name == "undo" { "Undid" } else { "Redid" }, label));
                self.changed(&mut i, None, None);
                ok("Done.")
            }
            "play" => {
                let mut i = self.inner();
                if i.rec.is_some() { return ok("Recording."); }
                let mut from = a["from"].as_f64().unwrap_or(i.cue);
                let l = i.song.looping;
                if l.on && !(l.start..l.end).contains(&from) { from = l.start; }
                if !l.on && from >= i.song.end() { from = 0.0; }
                i.cue = from;
                self.shared.send(Msg::Metronome(false));
                self.shared.send(Msg::Play(from));
                ok("Playing.")
            }
            "stop" => { self.stop(); ok("Stopped.") }
            "seek" => { let mut i = self.inner(); i.cue = a["to"].as_f64().unwrap_or(0.0).max(0.0); if i.rec.is_none() { self.shared.send(Msg::Seek(i.cue)); } ok("Moved.") }
            "record" => self.record(a["track"].as_str(), a["count_in"].as_u64()),
            "arm" => {
                let mut i = self.inner();
                if i.rec.is_some() { return ok("Recording."); } // the instrument stays put until the take is done
                let id = a["track"].as_str().filter(|t| i.song.tracks.iter().any(|x| x.id == *t)).map(str::to_string);
                if i.armed != id { i.armed = id; self.shared.send(Msg::Live(i.armed.as_ref().and_then(|t| i.slots.slot(t)))); self.tell(json!({ "t": "armed", "armed": i.armed })); }
                ok("Ready.")
            }
            "settings" => {
                let reopen = {
                    let mut i = self.inner();
                    let mut v = json!(i.settings);
                    let (Some(o), Some(n)) = (v.as_object_mut(), a.as_object()) else { return Err("Those settings are not valid.".into()) };
                    for (k, x) in n { if o.contains_key(k) && k != "last" { o.insert(k.clone(), x.clone()); } }
                    let new: Settings = serde_json::from_value(v).map_err(|_| "Those settings are not valid.")?;
                    let reopen = new.share_audio != i.settings.share_audio || new.device != i.settings.device;
                    i.settings = Settings { count_in: new.count_in.min(4), grid: new.grid.clamp(0.0, 4.0), ..new };
                    self.keep_settings(&i);
                    self.tell(json!({ "t": "settings", "settings": i.settings }));
                    reopen
                };
                if reopen && self.stream.lock().unwrap().as_ref().is_none_or(|s| s.info.device != "Silent") { self.open_audio(); }
                ok("Saved.")
            }
            "new_song" => { self.stop(); self.save(); self.load(Song::default(), stamp(), who(group)); ok("Started a new song.") }
            "open_song" => { self.stop(); self.save(); self.open(a["id"].as_str().unwrap_or(""), who(group))?; ok("Opened.") }
            "songs" => Err("Use the song list.".into()),
            _ => self.edit(name, a, by, group),
        }
    }

    fn record(&self, track: Option<&str>, count_in: Option<u64>) -> Res<Done> {
        let mut i = self.inner();
        if i.rec.is_some() { return Ok("Already recording.".to_string().into()); }
        if let Some(t) = track {
            let id = i.song.tracks.iter().find(|x| x.id == t || x.name.eq_ignore_ascii_case(t)).map(|x| x.id.clone()).ok_or("That track doesn't exist.")?;
            i.armed = Some(id);
        }
        let track = i.armed.clone().ok_or("Pick a track to record on first.")?;
        let (bar, l) = (i.song.bar(), i.song.looping);
        let start = if l.on { l.start } else { (i.cue / bar + 1e-6).floor() * bar };
        i.rec = Some(Recording { track: track.clone(), start, cycle: l.on.then_some(l.end - l.start), events: vec![] });
        i.cue = start;
        while self.shared.played.pop().is_some() {}
        self.shared.send(Msg::Live(i.slots.slot(&track)));
        self.shared.send(Msg::Metronome(i.settings.metronome));
        self.shared.send(Msg::Record(start, count_in.map_or(i.settings.count_in, |c| c.min(4) as u32) as f64 * bar));
        self.shared.recording.store(true, Relaxed);
        self.tell(json!({ "t": "armed", "armed": i.armed }));
        Ok("Recording.".to_string().into())
    }

    pub fn stop(&self) {
        // Everything already played counts, including keys still in the queue.
        let end = { let i = self.inner(); i.rec.as_ref().map(|r| (self.shared.position() - r.start, i.song.bpm)) };
        self.shared.send(Msg::Metronome(false));
        self.shared.send(Msg::Stop);
        if end.is_some() { for _ in 0..40 { if !self.shared.recording.load(Relaxed) { break; } std::thread::sleep(Duration::from_millis(3)); } }
        let mut i = self.inner();
        self.shared.send(Msg::Seek(i.cue));
        i.was_playing = false;
        let Some(mut r) = i.rec.take() else { return };
        while let Some(p) = self.shared.played.pop() { r.events.push(p); }
        let end = r.events.last().map_or(0.0, |e| e.beat + 0.5);
        let (t, length) = takes(&r.events, r.cycle, i.song.bar(), i.settings.grid, end);
        if t.is_empty() { self.tell(json!({ "t": "note", "text": "Nothing was played, so nothing was recorded." })); return; }
        let before = i.song.clone();
        if let Ok(d) = i.song.run("add_recording", &json!({ "track": r.track, "start": r.start, "length": length, "takes": t }), By::User) {
            self.push(&mut i, before, "recording", By::User, None);
            i.take = d.id.clone();
            let track = i.song.tracks.iter().find(|t| t.id == r.track).map_or(String::new(), |t| t.name.clone());
            i.news.add("", format!("Recorded clip {} on \"{track}\".", d.id.as_deref().unwrap_or("")));
            self.changed(&mut i, Some(By::User), d.id.as_deref());
        }
    }

    fn pump(&self) {
        let mut i = self.inner();
        let mut fresh = vec![];
        while let Some(p) = self.shared.played.pop() { if let Some(r) = &mut i.rec { r.events.push(p); fresh.push(json!([p.on, p.p, p.v, p.beat])); } }
        let playing = self.shared.playing.load(Relaxed);
        if i.was_playing && !playing && i.rec.is_none() { self.shared.send(Msg::Seek(i.cue)); } // reached the end by itself
        let was = std::mem::replace(&mut i.was_playing, playing);
        if self.clients.load(Relaxed) == 0 { return; }
        let levels: Vec<Value> = i.song.tracks.iter().filter_map(|t| { let s = i.slots.slot(&t.id)?; Some(json!([t.id, r3(self.shared.level(s)), r3(f32::from_bits(self.shared.squeeze[s].load(Relaxed)))])) }).collect();
        let master = [r3(self.shared.level(MAX_TRACKS)), r3(f32::from_bits(self.shared.squeeze[MAX_TRACKS].load(Relaxed)))];
        if !playing && !was && master[0] == 0.0 && fresh.is_empty() && levels.iter().all(|l| l[1] == 0.0) { return; }
        self.tell(json!({ "t": "pos", "pos": self.shared.position(), "playing": playing, "recording": i.rec.is_some(), "counting": self.shared.counting.load(Relaxed), "levels": levels, "master": master, "fresh": fresh }));
    }

    // ---- Working with agents
    pub fn select(&self, track: Option<&str>, clip: Option<&str>) { self.inner().selected = (track.map(Into::into), clip.map(Into::into)); }
    pub fn news_count(&self) -> u64 { self.inner().news.count }
    pub fn recording(&self) -> bool { self.inner().rec.is_some() }

    /// What a person would mean by "this", "here" and "what I just played".
    pub fn now(&self) -> String {
        let i = self.inner();
        let at = |b: f64| (b / i.song.bar() + 1e-6).floor() + 1.0;
        let mut o = match (i.rec.is_some(), self.shared.playing.load(Relaxed)) { (true, _) => "The user is recording".to_string(), (_, true) => format!("Playing, at bar {}", at(self.shared.position())), _ => format!("Stopped, cursor at bar {}", at(i.cue)) };
        if self.clients.load(Relaxed) == 0 { o += ". Luna's window is closed, so the user is not watching"; }
        if let Some(t) = i.selected.0.as_ref().and_then(|s| i.song.tracks.iter().find(|t| t.id == *s)) { o += &format!(". Selected track: {} \"{}\"", t.id, t.name); }
        if let Some(c) = i.selected.1.as_ref().and_then(|s| i.song.clips.iter().find(|c| c.id == *s)) { o += &format!(". Selected clip: {} \"{}\"", c.id, c.name); }
        if let Some(c) = i.take.as_ref().filter(|t| i.song.clips.iter().any(|c| c.id == **t)) { o += &format!(". Last recording: {c}"); }
        o + "."
    }
    /// Changes made by others since `n`, ready to pass on to the agent `me`.
    pub fn others(&self, n: u64, me: &str) -> Option<String> {
        let i = self.inner();
        let names = self.agents.lock().unwrap();
        let v: Vec<String> = i.news.since(n, me).iter().rev().take(6).rev().map(|(_, w, t)| format!("{}: {t}", if w.is_empty() { "the user".into() } else { names.name(w) })).collect();
        (!v.is_empty()).then(|| v.join(" "))
    }
    /// Blocks until the user finishes a recording or an edit that came after change `n`.
    pub fn wait(&self, n: u64, limit: Duration) -> Option<String> {
        let until = Instant::now() + limit;
        loop {
            {
                let i = self.inner();
                let v: Vec<&(u64, String, String)> = i.news.items.iter().filter(|x| x.0 > n && x.1.is_empty()).collect();
                let take = v.iter().any(|x| x.2.starts_with("Recorded"));
                // Let them finish what they are doing: edits come in bursts.
                if i.rec.is_none() && !v.is_empty() && (take || i.news.at.is_none_or(|t| t.elapsed() > Duration::from_secs(3))) {
                    let mut o = v.iter().map(|x| x.2.as_str()).collect::<Vec<_>>().join(" ");
                    if take && let Some(t) = i.take.as_ref().and_then(|t| i.song.describe(Some(t)).ok()) { o += &format!("\n{t}"); } else { o += " Use get_song to see the result."; }
                    return Some(o);
                }
            }
            if Instant::now() > until { return None; }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    /// Takes back the agent's own last request, and only that.
    pub fn undo_own(&self, me: &str) -> Res<String> {
        let mut i = self.inner();
        if i.undo.is_empty() { return Err("There is nothing to undo.".into()); }
        if i.undo.last().is_none_or(|s| s.group.as_deref().is_none_or(|g| who(Some(g)) != me)) { return Err("The last change is not yours, so it was left alone.".into()); }
        let step = i.undo.pop().unwrap();
        let back = Step { song: std::mem::replace(&mut i.song, step.song), label: step.label, group: None };
        i.redo.push(back);
        i.news.add(me, "Took back its last change.".into());
        self.changed(&mut i, Some(By::Ai), None);
        Ok("Your last set of changes was taken back.".into())
    }

    // ---- Playing live
    pub fn key(&self, on: bool, p: u8, v: u8, at: Instant) {
        self.shared.send(if on && v > 0 { Msg::On { p, v, at } } else { Msg::Off { p, at } });
        if self.clients.load(Relaxed) > 0 { self.tell(json!({ "t": "key", "on": on && v > 0, "p": p })); }
    }
    pub fn preview(&self, track: &str, p: u8, v: u8) { if let Some(slot) = self.inner().slots.slot(track) { self.shared.send(Msg::Preview { slot, p: p.min(127), v: v.clamp(1, 127) }); } }

    // ---- Files
    fn keep_settings(&self, i: &Inner) { let _ = write(&self.dir.join("settings.json"), &serde_json::to_vec_pretty(&i.settings).unwrap_or_default()); }
    pub fn save(&self) {
        let mut i = self.inner();
        if !i.dirty { return; }
        match write(&self.dir.join(format!("{}.json", i.file)), &serde_json::to_vec(&i.song).unwrap_or_default()) {
            Ok(()) => { i.dirty = false; if i.settings.last.as_ref() != Some(&i.file) { i.settings.last = Some(i.file.clone()); self.keep_settings(&i); } }
            Err(e) => self.tell(json!({ "t": "note", "text": format!("The song could not be saved: {e}") })),
        }
    }
    fn load(&self, song: Song, file: String, who: &str) {
        let mut i = self.inner();
        i.selected = (None, None); i.take = None;
        i.news.add(who, format!("Opened the song \"{}\".", song.title));
        i.armed = song.tracks.first().map(|t| t.id.clone());
        (i.song, i.file, i.cue) = (song, file, 0.0); i.undo.clear(); i.redo.clear(); i.dirty = false;
        i.settings.last = Some(i.file.clone());
        self.keep_settings(&i);
        self.shared.send(Msg::Seek(0.0));
        self.plan(&mut i);
        let mut m = self.song_message(&i, None, None); m["opened"] = json!(true);
        self.tell(m);
    }
    fn open(&self, id: &str, who: &str) -> Res<()> {
        if !valid(id) { return Err("That song could not be found.".into()); }
        let b = std::fs::read(self.dir.join(format!("{id}.json"))).map_err(|_| "That song could not be found.")?;
        let song = serde_json::from_slice(&b).map_err(|_| "That song file is damaged.")?;
        self.load(song, id.into(), who);
        Ok(())
    }
    pub fn list(&self) -> Value {
        let mut all: Vec<(u64, Value)> = std::fs::read_dir(&self.dir).into_iter().flatten().flatten().filter_map(|e| {
            let id = e.file_name().to_str()?.strip_suffix(".json")?.to_string();
            if id == "settings" || !valid(&id) { return None; }
            let when = e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
            let v: Value = serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?;
            Some((when, json!({ "id": id, "title": v["title"], "when": when, "tracks": v["tracks"].as_array().map_or(0, Vec::len) })))
        }).collect();
        all.sort_by_key(|a| std::cmp::Reverse(a.0));
        all.into_iter().map(|a| a.1).collect()
    }
    pub fn import(&self, bytes: &[u8], by: By, group: Option<&str>) -> Res<Done> {
        let file = midi::parse(bytes)?;
        let mut i = self.inner();
        let before = i.song.clone();
        let done = i.song.import(file)?;
        self.push(&mut i, before, "import", by, group);
        i.news.add(who(group), done.text.clone());
        self.changed(&mut i, Some(by), None);
        Ok(done)
    }
    /// `to` is a folder or a file name; without it the file goes beside the songs.
    pub fn export(&self, what: &str, track: Option<&str>, to: Option<&Path>) -> Res<PathBuf> {
        let song = self.song();
        if song.clips.is_empty() { return Err("There is nothing to export yet.".into()); }
        let mut name = song.title.clone();
        let track = track.map(|t| song.tracks.iter().find(|x| x.id == t || x.name.eq_ignore_ascii_case(t)).ok_or("That track doesn't exist.")).transpose()?;
        if let Some(t) = track { name = format!("{name} - {}", t.name); }
        let name: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '-' } else { c }).collect();
        let name = name.trim().trim_end_matches('.');
        let (ext, data) = match what {
            "midi" => ("mid", midi::write(&song, track.map(|t| t.id.as_str()))),
            "wav" => ("wav", wav(&bounce(&match track { Some(t) => song.only(&t.id), None => song.clone() }, 3.0))),
            _ => return Err("Export either midi or wav.".into()),
        };
        let (dir, name) = match to {
            Some(p) if !p.is_absolute() => return Err("Give the full path to export to.".into()),
            Some(p) if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) && !p.is_dir() => (p.parent().unwrap_or(p).to_path_buf(), p.file_stem().unwrap_or_default().to_string_lossy().to_string()),
            Some(p) => (p.to_path_buf(), name.to_string()),
            None => (self.dir.join("exports"), name.to_string()),
        };
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // Never replace an earlier export.
        let path = (1..).map(|n| dir.join(if n == 1 { format!("{name}.{ext}") } else { format!("{name} ({n}).{ext}") })).find(|p| !p.exists()).unwrap();
        std::fs::write(&path, data).map_err(|e| format!("The file could not be written: {e}"))?;
        Ok(path)
    }
}
/// The author of a change: an agent's key, or "" for the user.
fn who(group: Option<&str>) -> &str { group.filter(|g| g.contains('#')).and_then(|g| g.split('#').next()).unwrap_or("") }
fn r3(x: f32) -> f64 { (x as f64 * 1000.0).round() / 1000.0 }
/// Writes next to the old file first, so a crash never leaves half a song.
fn write(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> { let tmp = path.with_extension("tmp"); std::fs::write(&tmp, data)?; std::fs::rename(tmp, path) }
