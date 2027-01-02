//! One running Levalune: the open song with its undo history, the engine, and everyone watching.
use crate::agents::Agents;
use crate::audio::{self, Stream};
use crate::engine::{Engine, Msg, Played, Shared, Slots};
use crate::export;
use crate::song::{By, Done, Note, Res, Song};
use crate::history::{self, write};
use crate::hum::{self, Ear};
use crate::{MAX_TRACKS, fonts, midi, recipe, theory};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

#[derive(Clone)]
struct Step { song: Arc<Song>, label: String, group: Option<String> }

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub metronome: bool, pub count_in: u32,
    /// Recorded notes snap to this many beats; 0 keeps them exactly as played.
    pub grid: f64,
    /// Lets other apps make sound at the same time, at the cost of a longer delay.
    pub share_audio: bool, pub device: Option<String>,
    /// Whether the computer keyboard plays notes and the on-screen piano shows.
    pub keys: bool, pub last: Option<String>,
    pub mic: Option<String>,
    /// Plays the song while the user hums. Without headphones the microphone would hear it too.
    pub hum_song: bool,
}
impl Default for Settings { fn default() -> Self { Settings { metronome: true, count_in: 1, grid: 0.25, share_audio: false, device: None, keys: false, last: None, mic: None, hum_song: false } } }

struct Recording { track: String, start: f64, cycle: Option<f64>, events: Vec<Played>, hum: Option<Humming> }
/// A microphone listening to a hummed tune. Its sound is never written anywhere, only the notes found in it.
struct Humming { mic: Option<audio::Mic>, ear: Arc<Mutex<Ear>>, marks: Vec<(Instant, f64)>, last: Option<u8> }
impl Humming {
    fn notes(self, key: Option<theory::Key>, bpm: f64, wireless: Option<f64>) -> Vec<Played> {
        drop(self.mic);
        let ear = self.ear.lock().unwrap_or_else(|e| e.into_inner());
        let Some(began) = ear.began else { return vec![] };
        let at = |secs: f64| hum::beat(&self.marks, began + Duration::from_secs_f64(secs.max(0.0)));
        let mut out: Vec<Played> = hum::transcribe(&ear.sound, ear.rate, key.as_ref()).iter().filter_map(|n| Some([Played { on: true, p: n.p, v: n.v, beat: at(n.start)? }, Played { on: false, p: n.p, v: 0, beat: at(n.end)? }])).flatten().collect();
        // The whole tune moves together, so its own rhythm stays as it was sung.
        let late = hum::lag(&out.iter().filter(|e| e.on).map(|e| e.beat).collect::<Vec<_>>(), 60.0 / bpm, wireless);
        for e in &mut out { e.beat -= late; }
        out
    }
}
/// Sung notes run into each other more than they mean to: close small gaps, end on the grid, one note at a time.
fn settle(notes: &mut Vec<Note>, grid: f64) {
    if grid > 0.0 { for n in notes.iter_mut() { n.d = ((n.d / grid).round() * grid).max(grid); } }
    notes.dedup_by(|b, a| { let same = b.s - a.s < 0.02; if same && b.d > a.d { *a = *b; } same });
    for i in 1..notes.len() { let next = notes[i].s; let n = &mut notes[i - 1]; if next - (n.s + n.d) < 0.3 { n.d = next - n.s; } }
}

/// What the window has selected: a track, blocks, and maybe a stretch of bars across some tracks.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Selection { track: Option<String>, clip: Option<String>, clips: Vec<String>, range: Option<(f64, f64)>, tracks: Vec<String> }

struct Inner { song: Song, file: String, undo: Vec<Step>, redo: Vec<Step>, slots: Slots, armed: Option<String>, settings: Settings, rec: Option<Recording>, cue: f64, dirty: bool, was_playing: bool,
    selected: Selection, take: Option<String>, news: News,
    /// The version last saved or opened, and whether the undo history has changed since it was last written.
    version: Option<String>, past: bool,
    /// Whether the window was last told that Levalune is playing, and recording.
    told: (bool, bool) }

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
    /// Opens the window, when this Levalune is able to have one.
    /// Takes the files of a deleted project to where the user can get them back. Without it they are gone for good.
    pub bin: OnceLock<fn(&[PathBuf]) -> Res<()>>,
    pub window: OnceLock<Box<dyn Fn() + Send + Sync>>, sound: AtomicBool, shown: AtomicBool,
    inner: Mutex<Inner>, opening: Mutex<()>, stream: Mutex<Option<Stream>>, audio_error: Mutex<String>, pub inputs: Mutex<Vec<String>>, dir: PathBuf,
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
        notes.push(Note { p: o.0, v: o.1, s, d: (at - from).max(0.05), x: None });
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
        fonts::scan(&dir.join("sounds"));
        recipe::scan(&dir.join("instruments"));
        let settings: Settings = std::fs::read(dir.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let app = Arc::new(App {
            shared: Arc::default(), tx: broadcast::channel(4096).0, clients: AtomicUsize::new(0), agents: Default::default(), window: OnceLock::new(), bin: OnceLock::new(), sound: AtomicBool::new(false), shown: AtomicBool::new(false), opening: Mutex::default(), stream: Mutex::new(None), audio_error: Mutex::default(), inputs: Mutex::default(),
            inner: Mutex::new(Inner { song: Song::default(), file: stamp(), undo: vec![], redo: vec![], slots: Slots::default(), armed: None, settings: settings.clone(), rec: None, cue: 0.0, dirty: false, was_playing: false, selected: Selection::default(), take: None, news: News::default(), version: None, past: false, told: (false, false) }), dir,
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
            let (mut saved, mut kept) = (Instant::now(), Instant::now());
            if sound || app.window.get().is_some() { let app = app.clone(); std::thread::spawn(move || app.follow_devices()); }
            loop {
                std::thread::sleep(Duration::from_millis(33));
                app.pump();
                app.agents.lock().unwrap().expire();
                if saved.elapsed() > Duration::from_secs(1) { saved = Instant::now(); app.save(); }
                if kept.elapsed() > Duration::from_secs(30) { kept = Instant::now(); app.keep_history(); }
            }
        });
    }
    /// Keeps the sound where the user expects it as headphones come and go, and the lists in Settings up to date.
    fn follow_devices(self: Arc<Self>) {
        let mut seen: Option<(Vec<audio::Device>, Vec<audio::Device>)> = None;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if self.clients.load(Relaxed) == 0 && !self.sound.load(Relaxed) { continue; }
            let now = (audio::devices(), audio::microphones());
            if seen.as_ref().is_some_and(|s| *s != now) { self.tell(json!({ "t": "devices" })); }
            if self.sound.load(Relaxed) {
                let chosen = self.settings().device;
                let want = now.0.iter().find(|d| Some(&d.id) == chosen.as_ref()).or(now.0.iter().find(|d| d.default)).map(|d| d.id.clone());
                let (gone, have) = { let s = self.stream.lock().unwrap(); (s.as_ref().is_none_or(|s| s.stats.lost.load(Relaxed)), s.as_ref().map(|s| s.info.id.clone())) };
                // A take in progress stays where it is; the sound moves once it is done.
                if gone || (want.is_some() && want != have && !self.recording()) { self.open_audio(); }
            }
            seen = Some(now);
        }
    }
    /// A Levalune working in the background has no sound until its window opens.
    pub fn wake(self: &Arc<Self>) { if !self.sound.swap(true, Relaxed) { self.open_audio(); } }
    pub fn opened(&self) { self.shown.store(true, Relaxed); }
    pub fn closed(&self) -> bool { !self.shown.load(Relaxed) }
    fn inner(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn tell(&self, v: Value) { let _ = self.tx.send(v.to_string()); }

    pub fn open_audio(self: &Arc<Self>) {
        let _one = self.opening.lock().unwrap_or_else(|e| e.into_inner());
        let (device, share) = { let i = self.inner(); (i.settings.device.clone(), i.settings.share_audio) };
        // Music that is playing carries on from the same place on the new device.
        let playing = (self.shared.playing.load(Relaxed) && !self.recording()).then(|| self.shared.position());
        *self.stream.lock().unwrap() = None; // an exclusive device must be let go before it can be reopened
        let shared = self.shared.clone();
        let opened = audio::open_best(device, share, || Engine::new(shared.clone()));
        let was = std::mem::take(&mut *self.audio_error.lock().unwrap());
        match opened {
            Ok(s) => { *self.stream.lock().unwrap() = Some(s); { let mut i = self.inner(); self.plan(&mut i); self.shared.send(Msg::Metronome(false)); if let Some(p) = playing { self.shared.send(Msg::Play(p)); } } self.tell(json!({ "t": "audio", "audio": self.audio() })); }
            Err(e) => { *self.audio_error.lock().unwrap() = e.clone(); if was != e { self.tell(json!({ "t": "audio", "audio": self.audio() })); } }
        }
    }
    pub fn audio(&self) -> Value {
        let s = self.stream.lock().unwrap();
        let Some(s) = s.as_ref() else { return json!({ "error": *self.audio_error.lock().unwrap() }) };
        json!({ "device": s.info.device, "bluetooth": s.info.bluetooth, "exclusive": s.info.mode == audio::Mode::Exclusive, "ms": s.stats.latency_frames.load(Relaxed) as f64 * 1000.0 / s.info.sample_rate as f64, "dropouts": s.stats.dropouts.load(Relaxed), "load": s.stats.peak_load.load(Relaxed) as f64 / 10.0 })
    }

    fn plan(&self, i: &mut Inner) {
        let p = i.slots.plan(&i.song);
        self.shared.send(Msg::Plan(Box::new(p)));
        if i.armed.as_ref().is_none_or(|a| i.slots.slot(a).is_none()) { i.armed = i.song.tracks.first().map(|t| t.id.clone()); }
        self.shared.send(Msg::Live(i.armed.as_ref().and_then(|a| i.slots.slot(a))));
    }
    fn song_message(&self, i: &Inner, by: Option<By>, id: Option<&str>) -> Value {
        json!({ "t": "song", "song": i.song, "undo": i.undo.last().map(|s| &s.label), "redo": i.redo.last().map(|s| &s.label), "armed": i.armed, "file": i.file, "by": by, "id": id })
    }
    fn changed(&self, i: &mut Inner, by: Option<By>, id: Option<&str>) { i.dirty = true; i.past = true; self.plan(i); self.tell(self.song_message(i, by, id)); }

    pub fn state(&self) -> Value {
        let i = self.inner();
        let mut v = self.song_message(&i, None, None);
        v["settings"] = json!(i.settings); v["audio"] = self.audio(); v["inputs"] = json!(*self.inputs.lock().unwrap());
        v["pos"] = json!(self.shared.position()); v["cli"] = json!(std::env::current_exe().map(|p| p.with_file_name(if cfg!(windows) { "levalune.exe" } else { "levalune" }).display().to_string()).unwrap_or_default());
        v["instruments"] = instruments();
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
        i.undo.push(Step { song: Arc::new(before), label, group: group.map(str::to_string) });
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
                let back = Step { song: Arc::new(std::mem::replace(&mut i.song, Arc::unwrap_or_clone(step.song))), label: step.label, group: None };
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
                // From before the loop, the song plays into it: an intro, then the part that repeats.
                if l.on && from >= l.end { from = l.start; }
                if !l.on && from >= i.song.end() { from = 0.0; }
                i.cue = from;
                self.shared.send(Msg::Metronome(false));
                self.shared.send(Msg::Quiet(false));
                self.shared.send(Msg::Play(from));
                ok("Playing.")
            }
            "stop" => { self.stop(); ok("Stopped.") }
            "seek" => { let mut i = self.inner(); i.cue = a["to"].as_f64().unwrap_or(0.0).max(0.0); if i.rec.is_none() { self.shared.send(Msg::Seek(i.cue)); } ok("Moved.") }
            "record" => self.record(a["track"].as_str(), a["count_in"].as_u64(), None),
            "hum" => {
                // Only the person at the window may open their microphone.
                if by != By::User { return Err("Only the user can start humming. Ask them to press Hum in Levalune's window.".into()); }
                if self.recording() { return ok("Already recording."); }
                let ear = Arc::<Mutex<Ear>>::default();
                let e = ear.clone();
                let all = audio::microphones();
                let chosen = self.settings().mic.filter(|m| all.iter().any(|d| d.id == *m)).or_else(|| audio::best_microphone(&all).map(|d| d.id.clone()));
                let mic = audio::listen(chosen, false, move |x, rate, at| e.lock().unwrap_or_else(|e| e.into_inner()).hear(x, rate, at))?;
                self.hum(a["track"].as_str(), ear, Some(mic))
            }
            "save_version" => { let v = self.save_version(a["name"].as_str(), who(group))?; Ok(Done { text: format!("Saved this as the version \"{}\".", v.1), id: Some(v.0) }) }
            "open_version" => self.open_version(a["id"].as_str().unwrap_or(""), by, group),
            "delete_version" => { if by != By::User { return Err("Only the user can delete a version.".into()); } let file = self.inner().file.clone(); history::delete_version(&self.dir, &file, a["id"].as_str().unwrap_or(""))?; ok("Deleted that version.") }
            "save_instrument" => {
                let r = {
                    let i = self.inner();
                    let want = a["track"].as_str().unwrap_or("");
                    let t = i.song.tracks.iter().find(|t| t.id == want).or_else(|| i.song.tracks.iter().find(|t| t.name.eq_ignore_ascii_case(want))).ok_or(format!("No track \"{want}\"."))?;
                    t.recipe.as_deref().cloned().or_else(|| recipe::Recipe::of(&t.instrument)).ok_or("That track's sound is missing, so it cannot be saved.")?
                };
                let r = match a["name"].as_str() { Some(n) => recipe::Recipe { name: n.into(), ..r }, None => r }.clean()?;
                let name = recipe::keep(&self.dir.join("instruments"), r, a["replace"] == true)?;
                self.tell(json!({ "t": "sounds", "instruments": instruments() }));
                Ok(Done { text: format!("Saved \"{name}\" in My instruments, for every project. Its id is {}{name}.", recipe::MINE), id: Some(format!("{}{name}", recipe::MINE)) })
            }
            "forget_instrument" => {
                if by != By::User { return Err("Only the user can remove a saved instrument.".into()); }
                recipe::forget(&self.dir.join("instruments"), a["name"].as_str().unwrap_or(""))?;
                self.tell(json!({ "t": "sounds", "instruments": instruments() }));
                ok("Removed. Projects that use it keep their own copy.")
            }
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
            "new_song" => { self.stop(); self.save(); self.keep_history(); self.load(Song::default(), stamp(), who(group)); ok("Started a new project.") }
            "open_song" => { self.stop(); self.save(); self.keep_history(); self.open(a["id"].as_str().unwrap_or(""), who(group))?; ok("Opened.") }
            "delete_song" => { if by != By::User { return Err("Only the user can delete a project.".into()); } self.delete(a["id"].as_str().unwrap_or("")) }
            "songs" => Err("Use the song list.".into()),
            _ => self.edit(name, a, by, group),
        }
    }

    /// Records a tune that `ear` hears.
    pub fn hum(&self, track: Option<&str>, ear: Arc<Mutex<Ear>>, mic: Option<audio::Mic>) -> Res<Done> { self.record(track, None, Some(Humming { mic, ear, marks: vec![], last: None })) }
    fn record(&self, track: Option<&str>, count_in: Option<u64>, hum: Option<Humming>) -> Res<Done> {
        let mut i = self.inner();
        if i.rec.is_some() { return Ok("Already recording.".to_string().into()); }
        if let Some(t) = track {
            let id = i.song.tracks.iter().find(|x| x.id == t || x.name.eq_ignore_ascii_case(t)).map(|x| x.id.clone()).ok_or("That track doesn't exist.")?;
            i.armed = Some(id);
        }
        let track = i.armed.clone().ok_or("Pick a track to record on first.")?;
        let humming = hum.is_some();
        if humming && i.song.tracks.iter().any(|t| t.id == track && t.drums()) { return Err("A drum track cannot sing. Pick or add an instrument for your tune first.".into()); }
        let (bar, l) = (i.song.bar(), i.song.looping);
        let start = if l.on { l.start } else { (i.cue / bar + 1e-6).floor() * bar };
        i.rec = Some(Recording { track: track.clone(), start, cycle: l.on.then_some(l.end - l.start), events: vec![], hum });
        i.cue = start;
        while self.shared.played.pop().is_some() {}
        while self.shared.marks.pop().is_some() {}
        self.shared.send(Msg::Live(i.slots.slot(&track)));
        // A hummer who cannot hear the song needs the click to keep time.
        let quiet = humming && !i.settings.hum_song;
        self.shared.send(Msg::Quiet(quiet));
        self.shared.send(Msg::Metronome(i.settings.metronome || quiet));
        self.shared.send(Msg::Record(start, count_in.map_or(i.settings.count_in, |c| c.min(4) as u32) as f64 * bar));
        self.shared.recording.store(true, Relaxed);
        self.tell(json!({ "t": "armed", "armed": i.armed }));
        Ok("Recording.".to_string().into())
    }

    pub fn stop(&self) {
        // Everything already played counts, including keys still in the queue.
        let recording = self.recording();
        self.shared.send(Msg::Metronome(false));
        self.shared.send(Msg::Stop);
        if recording { for _ in 0..40 { if !self.shared.recording.load(Relaxed) { break; } std::thread::sleep(Duration::from_millis(3)); } }
        let mut i = self.inner();
        self.shared.send(Msg::Seek(i.cue));
        i.was_playing = false;
        let Some(mut r) = i.rec.take() else { return };
        while let Some(p) = self.shared.played.pop() { r.events.push(p); }
        self.shared.send(Msg::Quiet(false));
        let hummed = r.hum.is_some();
        if let Some(mut h) = r.hum.take() {
            while let Some(m) = self.shared.marks.pop() { h.marks.push(m); }
            let (key, bpm, lost) = (theory::parse_key(&i.song.key), i.song.tempo().bpm(r.start), h.mic.as_ref().is_some_and(|m| m.lost.load(Relaxed)));
            // Finding the notes can take a moment, and the rest of Levalune should not wait for it.
            drop(i);
            let wireless = self.stream.lock().unwrap().as_ref().filter(|s| s.info.bluetooth).map(|s| s.stats.latency_frames.load(Relaxed) as f64 / s.info.sample_rate as f64);
            r.events = h.notes(key, bpm, wireless);
            i = self.inner();
            if lost { self.tell(json!({ "t": "note", "text": "The microphone was disconnected, so only what came before it was kept." })); }
        }
        let end = r.events.last().map_or(0.0, |e| e.beat + 0.5);
        let (mut t, length) = takes(&r.events, r.cycle, i.song.bar(), i.settings.grid, end);
        if hummed { for t in &mut t { settle(t, i.settings.grid); } }
        if t.is_empty() { self.tell(json!({ "t": "note", "text": if hummed { "No tune was heard. Hum a little louder, or closer to the microphone." } else { "Nothing was played, so nothing was recorded." } })); return; }
        let before = i.song.clone();
        if let Ok(d) = i.song.run("add_recording", &json!({ "track": r.track, "start": r.start, "length": length, "takes": t, "name": if hummed { "Humming" } else { "Recording" } }), By::User) {
            self.push(&mut i, before, if hummed { "humming" } else { "recording" }, By::User, None);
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
        let mut voice = Value::Null;
        if let Some(h) = i.rec.as_mut().and_then(|r| r.hum.as_mut()) {
            while let Some(m) = self.shared.marks.pop() { h.marks.push(m); }
            let (p, level) = h.ear.lock().unwrap_or_else(|e| e.into_inner()).now();
            voice = json!([p.map(theory::pitch_name), r3(level)]);
            // Show each new pitch where it was sung. The real notes are worked out at the end.
            if p != h.last { h.last = p; if let (Some(p), Some(b)) = (p, hum::beat(&h.marks, Instant::now() - Duration::from_millis(60))) { fresh.push(json!([true, p, 90, b])); } }
        }
        let playing = self.shared.playing.load(Relaxed);
        if i.was_playing && !playing && i.rec.is_none() { self.shared.send(Msg::Seek(i.cue)); } // reached the end by itself
        i.was_playing = playing;
        if self.clients.load(Relaxed) == 0 { return; }
        let levels: Vec<Value> = i.song.tracks.iter().filter_map(|t| { let s = i.slots.slot(&t.id)?; Some(json!([t.id, r3(self.shared.level(s)), r3(f32::from_bits(self.shared.squeeze[s].load(Relaxed)))])) })
            .chain(i.song.groups.iter().filter_map(|g| { let s = i.slots.meter(&g.id)?; Some(json!([g.id, r3(self.shared.level(s)), r3(f32::from_bits(self.shared.squeeze[s].load(Relaxed)))])) })).collect();
        let master = [r3(self.shared.level(MAX_TRACKS)), r3(f32::from_bits(self.shared.squeeze[MAX_TRACKS].load(Relaxed)))];
        // Silence needs no updates, except to say that something has just started or stopped.
        let now = (playing, i.rec.is_some());
        let news = std::mem::replace(&mut i.told, now) != now;
        if !news && !playing && master[0] == 0.0 && fresh.is_empty() && voice.is_null() && levels.iter().all(|l| l[1] == 0.0) { return; }
        self.tell(json!({ "t": "pos", "pos": self.shared.position(), "bpm": i.song.tempo().bpm(self.shared.position()), "playing": playing, "recording": i.rec.is_some(), "counting": self.shared.counting.load(Relaxed), "levels": levels, "master": master, "fresh": fresh, "voice": voice }));
    }

    // ---- Working with agents
    pub fn select(&self, what: &Value) { self.inner().selected = serde_json::from_value(what.clone()).unwrap_or_default(); }
    pub fn news_count(&self) -> u64 { self.inner().news.count }
    pub fn recording(&self) -> bool { self.inner().rec.is_some() }

    /// What a person would mean by "this", "here" and "what I just played".
    pub fn now(&self) -> String {
        let i = self.inner();
        let at = |b: f64| (b / i.song.bar() + 1e-6).floor() + 1.0;
        let mut o = match (i.rec.is_some(), self.shared.playing.load(Relaxed)) { (true, _) => "The user is recording".to_string(), (_, true) => format!("Playing, at bar {}", at(self.shared.position())), _ => format!("Stopped, cursor at bar {}", at(i.cue)) };
        if self.clients.load(Relaxed) == 0 { o += ". Levalune's window is closed, so the user is not watching"; }
        let sel = &i.selected;
        if let Some(t) = sel.track.as_ref().and_then(|s| i.song.tracks.iter().find(|t| t.id == *s)) { o += &format!(". Selected track: {} \"{}\"", t.id, t.name); }
        if let Some(g) = sel.track.as_ref().and_then(|s| i.song.groups.iter().find(|g| g.id == *s)) { o += &format!(". Selected group: {} \"{}\"", g.id, g.name); }
        let blocks: Vec<String> = i.song.clips.iter().filter(|c| sel.clips.contains(&c.id) || sel.clip.as_ref() == Some(&c.id)).map(|c| format!("{} \"{}\"", c.id, c.name)).collect();
        if let Some((a, b)) = sel.range {
            let names: Vec<String> = i.song.tracks.iter().filter(|t| sel.tracks.contains(&t.id)).map(|t| format!("{} \"{}\"", t.id, t.name)).collect();
            if !names.is_empty() { o += &format!(". SELECTED: bars {}-{} (from_bar {}, bars {}) on {}. \"This\" and \"here\" mean that stretch and nothing outside it", at(a), at(b) - 1.0, at(a), at(b) - at(a), if names.len() == i.song.tracks.len() { "every track".into() } else { names.join(", ") }); }
        } else if !blocks.is_empty() { o += &format!(". Selected clip{}: {}", if blocks.len() > 1 { "s" } else { "" }, blocks.join(", ")); }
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
        let back = Step { song: Arc::new(std::mem::replace(&mut i.song, Arc::unwrap_or_clone(step.song))), label: step.label, group: None };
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
            Err(e) => self.tell(json!({ "t": "note", "text": format!("The project could not be saved: {e}") })),
        }
    }
    /// Writes the undo history down, so it is still there after Levalune closes.
    pub fn keep_history(&self) {
        let (file, undo, redo) = {
            let mut i = self.inner();
            if !std::mem::take(&mut i.past) { return; }
            let plain = |v: &[Step]| v.iter().map(|s| (s.label.clone(), s.song.clone())).collect::<Vec<_>>();
            (i.file.clone(), plain(&i.undo), plain(&i.redo))
        };
        history::keep(&self.dir, &file, &undo, &redo);
    }
    /// Everything that has to be on disk before Levalune goes away.
    pub fn close(&self) { self.stop(); self.save(); self.keep_history(); }

    // ---- Versions
    pub fn versions(&self) -> Value {
        let (song, file) = { let i = self.inner(); (i.song.clone(), i.file.clone()) };
        history::versions(&self.dir, &file).iter().map(|v| json!({ "id": v.id, "name": v.name, "when": v.when / 1000, "by": if v.by.is_empty() { String::new() } else { self.agents.lock().unwrap().name(&v.by) }, "current": history::same(&v.song, &song), "bars": (v.song.end() / v.song.bar()).ceil() as u64, "tracks": v.song.tracks.len() })).collect()
    }
    fn save_version(&self, name: Option<&str>, by: &str) -> Res<(String, String)> {
        let mut i = self.inner();
        if i.song.tracks.is_empty() { return Err("There is nothing to save yet.".into()); }
        let name = name.map(|n| n.trim().chars().take(60).collect::<String>()).filter(|n| !n.is_empty());
        let name = name.unwrap_or_else(|| { let all = history::versions(&self.dir, &i.file); (all.len() + 1..).map(|n| format!("Version {n}")).find(|n| all.iter().all(|v| v.name != *n)).unwrap() });
        let v = history::save_version(&self.dir, &i.file, &name, by, &i.song)?;
        i.version = Some(name.clone());
        i.news.add(by, format!("Saved the version \"{name}\"."));
        Ok((v.id, name))
    }
    /// Switches to another version, in the middle of playing if need be. What was there before is kept as a version too.
    fn open_version(&self, id: &str, by: By, group: Option<&str>) -> Res<Done> {
        if self.recording() { return Err("Stop recording first.".into()); }
        let mut i = self.inner();
        let all = history::versions(&self.dir, &i.file);
        let v = all.iter().find(|v| v.id == id).or_else(|| all.iter().find(|v| v.name.eq_ignore_ascii_case(id))).ok_or("That version could not be found.")?;
        if history::same(&v.song, &i.song) { i.version = Some(v.name.clone()); return Ok(format!("\"{}\" is what is open now.", v.name).into()); }
        let mut kept = String::new();
        if !i.song.tracks.is_empty() && !all.iter().any(|v| history::same(&v.song, &i.song)) {
            let name = match &i.version { Some(n) => format!("{}, edited", n.trim_end_matches(", edited")), None => "Before switching".into() };
            history::save_version(&self.dir, &i.file, &name, who(group), &i.song)?;
            kept = format!(" What was open is kept as \"{name}\".");
        }
        let before = i.song.clone();
        // The loop stays put, so two versions can be compared over the same bars.
        i.song = Song { title: before.title.clone(), looping: before.looping, next_id: before.next_id.max(v.song.next_id), ..v.song.clone() };
        i.version = Some(v.name.clone());
        self.push(&mut i, before, "switching version", by, group);
        i.news.add(who(group), format!("Switched to the version \"{}\".", v.name));
        self.changed(&mut i, None, None);
        Ok(format!("Switched to \"{}\".{kept}", v.name).into())
    }

    // ---- Sound packs
    /// Copies a SoundFont next to the songs and makes its instruments available.
    pub fn add_sounds(&self, path: &Path) -> Res<String> {
        let list = fonts::look(path)?;
        let dir = self.dir.join("sounds");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let (stem, size) = (path.file_stem().unwrap_or_default().to_string_lossy().to_string(), std::fs::metadata(path).map_err(|e| e.to_string())?.len());
        // The same pack twice is one pack; a different one under the same name gets a number.
        let to = (1..).map(|n| dir.join(if n == 1 { format!("{stem}.sf2") } else { format!("{stem} {n}.sf2") })).find(|p| *p == path || std::fs::metadata(p).map_or(true, |m| m.len() == size)).unwrap();
        if to != path && !to.exists() { std::fs::copy(path, &to).map_err(|e| format!("The sounds could not be copied: {e}"))?; }
        let id = fonts::add(&to)?;
        { let mut i = self.inner(); self.plan(&mut i); } // a song may have been waiting for these sounds
        self.tell(json!({ "t": "sounds", "instruments": instruments() }));
        Ok(format!("Added {list} instrument(s) from \"{}\". Their ids start with {id}:", to.file_stem().unwrap_or_default().to_string_lossy()))
    }
    pub fn sounds_folder(&self) -> PathBuf { self.dir.join("sounds") }

    fn load(&self, song: Song, file: String, who: &str) {
        let mut i = self.inner();
        i.selected = Selection::default(); i.take = None; i.version = None;
        i.news.add(who, format!("Opened the project \"{}\".", song.title));
        i.armed = song.tracks.first().map(|t| t.id.clone());
        (i.song, i.file, i.cue) = (song, file, 0.0); i.dirty = false; i.past = false;
        let (undo, redo) = history::recall(&self.dir, &i.file);
        let steps = |v: Vec<history::Past>| v.into_iter().map(|(label, song)| Step { song, label, group: None }).collect();
        (i.undo, i.redo) = (steps(undo), steps(redo));
        i.settings.last = Some(i.file.clone());
        self.keep_settings(&i);
        self.shared.send(Msg::Seek(0.0));
        self.plan(&mut i);
        let mut m = self.song_message(&i, None, None); m["opened"] = json!(true);
        self.tell(m);
    }
    fn open(&self, id: &str, who: &str) -> Res<()> {
        if !valid(id) { return Err("That project could not be found.".into()); }
        let b = std::fs::read(self.dir.join(format!("{id}.json"))).map_err(|_| "That project could not be found.")?;
        let song = serde_json::from_slice(&b).map_err(|_| "That project file is damaged.")?;
        self.load(song, id.into(), who);
        Ok(())
    }
    /// Deletes a project with its versions and undo history. If it is the open one, an empty one takes its place.
    fn delete(&self, id: &str) -> Res<Done> {
        if self.recording() { return Err("Stop recording first.".into()); }
        let file = self.dir.join(format!("{id}.json"));
        if !valid(id) || id == "settings" || !file.exists() { return Err("That project could not be found.".into()); }
        let open = self.inner().file == id;
        if open {
            // What gets deleted is complete, so getting it back loses nothing.
            self.close();
            self.load(Song::default(), stamp(), "");
        }
        let all: Vec<PathBuf> = std::iter::once(file).chain(history::files(&self.dir, id)).collect();
        let gone = match self.bin.get() {
            Some(f) => f(&all),
            None => all.iter().try_for_each(|p| if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) }).map_err(|e| format!("The project could not be deleted: {e}")),
        };
        // Still there, so the user goes on where they were.
        if let Err(e) = gone { if open { let _ = self.open(id, ""); } return Err(e); }
        Ok(Done::from("Deleted.".to_string()))
    }
    /// Every saved project, newest first, with enough to draw it: where each track plays, and how long it is.
    pub fn list(&self) -> Value {
        let mut all: Vec<(u64, Value)> = std::fs::read_dir(&self.dir).into_iter().flatten().flatten().filter_map(|e| {
            let id = e.file_name().to_str()?.strip_suffix(".json")?.to_string();
            if id == "settings" || !valid(&id) { return None; }
            let when = e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
            let b = std::fs::read(e.path()).ok()?;
            // One that cannot be opened is still listed, so that nobody thinks it is gone.
            let Ok(s) = serde_json::from_slice::<Song>(&b) else {
                let v: Value = serde_json::from_slice(&b).ok()?;
                return Some((when, json!({ "id": id, "title": v["title"], "when": when, "tracks": v["tracks"].as_array().map_or(0, Vec::len) })));
            };
            let rows: Vec<Value> = s.tracks.iter().map(|t| json!([t.color, s.clips.iter().filter(|c| c.track == t.id).map(|c| (c.start, c.length)).collect::<Vec<_>>()])).collect();
            Some((when, json!({ "id": id, "title": s.title, "when": when, "tracks": s.tracks.len(), "bpm": s.bpm, "key": s.key, "end": s.end(), "secs": s.tempo().seconds(0.0, s.end()), "rows": rows })))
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
    /// Writes files and says which. `o` holds the settings of the export tool; without `to`, a folder or a file name, they go beside the songs.
    pub fn export(&self, o: &Value) -> Res<Exported> {
        let song = self.song();
        if song.clips.is_empty() { return Err("There is nothing to export yet.".into()); }
        // One track, or a whole group.
        let one = o["track"].as_str().map(|t| export::find(&song, t).ok_or("That track doesn't exist.")).transpose()?;
        let (ext, wav) = match o["what"].as_str().unwrap_or("") {
            "midi" => {
                if let Some(k) = ["range", "parts", "rate", "bits", "mono", "loudness"].iter().find(|k| !o[**k].is_null()) { return Err(format!("{k} is for wav. MIDI holds notes, and every track is separate in it anyway.")); }
                ("mid", None)
            }
            "wav" => ("wav", Some(export::Wav::read(o)?)),
            _ => return Err("Export either midi or wav.".into()),
        };
        let parts = match &wav { Some(w) if !w.parts.is_empty() => { if one.is_some() { return Err("Give either track, for one file with just that, or parts.".into()); } w.split(&song)? } _ => vec![] };
        let safe = |n: &str| n.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '-' } else { c }).collect::<String>().trim().trim_end_matches('.').to_string();
        let title = match &one { Some(t) => safe(&format!("{} - {}", song.title, t.1)), None => safe(&song.title) };
        let (dir, name) = match o["to"].as_str().filter(|t| !t.is_empty()).map(Path::new) {
            Some(p) if !p.is_absolute() => return Err("Give the full path to export to.".into()),
            Some(p) if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) && !p.is_dir() => (p.parent().unwrap_or(p).to_path_buf(), p.file_stem().unwrap_or_default().to_string_lossy().to_string()),
            Some(p) => (p.to_path_buf(), title),
            None => (self.dir.join("exports"), title),
        };
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // Two parts of the same name get a number each.
        let mut names: Vec<String> = vec![];
        for p in &parts { let base = safe(&format!("{name} - {}", p.1)); let free = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base} {n}") }).find(|n| !names.iter().any(|m| m.eq_ignore_ascii_case(n))).unwrap(); names.push(free); }
        if names.is_empty() { names.push(name); }
        // An earlier export stays, unless it is to be replaced. Files that belong together get the same number.
        let paths = |n: usize| names.iter().map(|m| dir.join(if n == 1 { format!("{m}.{ext}") } else { format!("{m} ({n}).{ext}") })).collect::<Vec<_>>();
        let files = if o["replace"] == true { paths(1) } else { (1..).map(paths).find(|all| all.iter().all(|p| !p.exists())).unwrap() };
        let save = |i: usize, data: Vec<u8>| crate::history::write(&files[i], &data).map_err(|e| format!("The file could not be written: {e}"));
        let made = match wav {
            None => { save(0, midi::write(&song, one.as_ref().map(|t| t.0.as_str())))?; None }
            Some(w) => { let plain = w == export::Wav::default(); let made = export::run(&match &one { Some(t) => song.only(&t.0), None => song }, &w, &parts, save)?; (!plain).then_some(made) }
        };
        Ok(Exported { files, made })
    }
}
pub struct Exported { pub files: Vec<PathBuf>, pub made: Option<export::Made> }
impl Exported {
    pub fn text(&self) -> String {
        let mut o = self.files.iter().map(|p| format!("Saved {}", p.display())).collect::<Vec<_>>().join("\n");
        if let Some(m) = self.made {
            o += &format!("\n{:.2} seconds{}, {:.1} LUFS, peak {:.1} dB{}.", m.secs, if self.files.len() > 1 { " each" } else { "" }, m.lufs, m.peak, if self.files.len() > 1 { " all together" } else { "" });
            if let Some((a, b)) = m.looping { o += &if a == 0.0 { " The whole file repeats without a gap.".into() } else { format!(" Plays once from the start, then repeats from {a:.3} to {b:.3} seconds; the loop is marked in the file. It starts some bars after the loop in the song, so that echoes carry over the join.") }; }
        }
        o
    }
}
/// The author of a change: an agent's key, or "" for the user.
fn who(group: Option<&str>) -> &str { group.filter(|g| g.contains('#')).and_then(|g| g.split('#').next()).unwrap_or("") }
fn r3(x: f32) -> f64 { (x as f64 * 1000.0).round() / 1000.0 }
/// Every instrument, the user's own and the built-in ones first, for the window's menu.
fn instruments() -> Value {
    let mut v: Vec<Value> = recipe::saved().iter().map(|r| json!({ "id": format!("{}{}", recipe::MINE, r.name), "label": r.name, "drums": r.drums, "about": "saved by you", "mine": true })).collect();
    v.extend(crate::instruments::INSTRUMENTS.iter().map(|x| json!({ "id": x.id, "label": x.label, "drums": x.drums, "about": x.about, "recipe": recipe::built_in(x.id) })));
    for (_, pack, list) in fonts::packs() { v.extend(list.iter().map(|x| json!({ "id": x.id, "label": x.label, "drums": x.drums, "pack": pack, "family": fonts::family(x) }))); }
    v.into()
}
