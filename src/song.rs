//! The song and every way to change it. The window and every agent go through
//! [`Song::run`], so anything one of them does the others can see and undo.
//! Times are in beats (quarter notes); a note's start counts from the start of its clip.
use crate::change::{Curve, Knob, Tempo, TempoChange};
use crate::instruments::{DRUMS, drum_name, drum_pitch, find_instrument, instrument, is_drums, unknown};
use crate::recipe::{self, Recipe};
use crate::theory::{detect_key, parse_key, parse_pitch, pitch_name};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write;

pub type Res<T> = Result<T, String>;
const EPS: f64 = 1e-6;
pub const COLORS: [&str; 8] = ["#5b6ee1", "#d9623f", "#2f9e83", "#c2478f", "#c08a1e", "#7a55c7", "#3388b8", "#8a9a2b"];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note { pub p: u8, pub s: f64, pub d: f64, pub v: u8, #[serde(default, skip_serializing_if = "Option::is_none")] pub x: Option<Bend> }
/// How a note moves in pitch: slides in from and out to this many semitones away, and vibrato in cents (none = the instrument's own).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bend { #[serde(rename = "in")] pub from: f32, #[serde(rename = "out")] pub to: f32, #[serde(skip_serializing_if = "Option::is_none")] pub vib: Option<f32> }
impl Bend { fn clean(self) -> Option<Bend> {
    let c = |x: f32, m: f32| if x.is_finite() { (x.clamp(-m, m) * 100.0).round() / 100.0 } else { 0.0 };
    let b = Bend { from: c(self.from, 24.0), to: c(self.to, 24.0), vib: self.vib.map(|v| c(v, 200.0).max(0.0)) };
    (b != Bend::default()).then_some(b)
} }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Eq { pub on: bool, pub low: f64, pub mid: f64, pub mid_freq: f64, pub high: f64, pub low_cut: f64, pub high_cut: f64 }
impl Default for Eq { fn default() -> Self { Eq { on: true, low: 0.0, mid: 0.0, mid_freq: 1000.0, high: 0.0, low_cut: 20.0, high_cut: 20000.0 } } }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Comp { pub on: bool, pub threshold: f64, pub ratio: f64, pub attack: f64, pub release: f64, pub makeup: f64 }
impl Default for Comp { fn default() -> Self { Comp { on: false, threshold: -20.0, ratio: 3.0, attack: 0.01, release: 0.15, makeup: 0.0 } } }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub id: String, pub name: String, pub instrument: String, pub volume: f64, pub pan: f64,
    #[serde(default)] pub mute: bool, #[serde(default)] pub solo: bool, #[serde(default)] pub locked: bool,
    pub color: String, #[serde(default)] pub eq: Eq, #[serde(default)] pub comp: Comp, pub reverb: f64, pub delay: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub curves: Vec<Curve>,
    /// A layered sound made for this track, in place of `instrument`.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub recipe: Option<Box<Recipe>>,
    /// The group it plays through, by id.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub group: Option<String>,
}
impl Track {
    pub fn drums(&self) -> bool { self.recipe.as_ref().map_or_else(|| is_drums(&self.instrument), |r| r.drums) }
    /// What the instrument is called. Nothing when its sound pack is missing.
    pub fn sound_name(&self) -> Option<String> { self.recipe.as_ref().map(|r| r.name.clone()).or_else(|| instrument(&self.instrument).map(|i| i.label.into())) }
    pub fn range(&self) -> (u8, u8) { self.recipe.as_ref().map_or_else(|| instrument(&self.instrument).map_or((0, 127), |i| i.range), |r| r.range()) }
    pub fn gm(&self) -> u8 { self.recipe.as_ref().map_or_else(|| instrument(&self.instrument).map_or(0, |i| i.gm), |r| r.gm()) }
    /// Gives the track another sound. A track still called after its old sound is renamed with it.
    fn sound(&mut self, kind: String, recipe: Option<Recipe>) {
        let named = self.sound_name().is_some_and(|n| n == self.name);
        (self.instrument, self.recipe) = (kind, recipe.map(Box::new));
        if named && let Some(n) = self.sound_name() { self.name = n; }
    }
}
/// The sound somebody asked for by id or name. One the user saved comes along as a copy.
fn pick(name: &str) -> Res<(String, Option<Recipe>)> {
    let id = find_instrument(name);
    if let Some(r) = recipe::mine(&id) { return Ok((recipe::CUSTOM.into(), Some(r))); }
    if instrument(&id).is_none() { return Err(unknown(&id)); }
    Ok((id, None))
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum By { User, Ai }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub id: String, pub track: String, pub name: String, pub start: f64, pub length: f64,
    /// The notes repeat every `loop_len` beats until `length` runs out.
    pub loop_len: f64,
    pub notes: Vec<Note>, pub by: By,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub takes: Vec<Vec<Note>>,
    #[serde(default)] pub take: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Section { pub name: String, pub start: f64, pub length: f64,
    /// Empty when the section is in the song's own key.
    #[serde(default, skip_serializing_if = "String::is_empty")] pub key: String }
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Loop { pub on: bool, pub start: f64, pub end: f64 }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Master { pub volume: f64, #[serde(default)] pub pan: f64, #[serde(default)] pub eq: Eq, #[serde(default)] pub comp: Comp, #[serde(default, skip_serializing_if = "Vec::is_empty")] pub curves: Vec<Curve> }

/// Tracks that are mixed together first, then shaped as one. They always sit next to each other, and a group without tracks goes away.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group { pub id: String, pub name: String, pub color: String, #[serde(default)] pub mute: bool, #[serde(default)] pub solo: bool, #[serde(flatten)] pub bus: Master }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Song {
    pub version: u32, pub title: String, pub bpm: f64, pub time_sig: (u8, u8), pub key: String, pub next_id: u32,
    #[serde(rename = "loop")] pub looping: Loop, pub sections: Vec<Section>, pub tracks: Vec<Track>, pub clips: Vec<Clip>, pub master: Master,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub tempo: Vec<TempoChange>,
    #[serde(default)] pub groups: Vec<Group>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Imported { pub name: String, pub instrument: String, pub notes: Vec<Note> }

/// What a command did, in words for the AI, plus the id of anything it created.
#[derive(Debug, Serialize, Default)]
pub struct Done { pub text: String, #[serde(skip_serializing_if = "Option::is_none")] pub id: Option<String> }
impl From<String> for Done { fn from(text: String) -> Self { Done { text, id: None } } }

fn round(x: f64) -> f64 { (x * 1e4).round() / 1e4 }

impl Clip {
    /// What sounds between two beats, as a clip of its own.
    fn part(&self, from: f64, to: f64, id: String) -> Clip {
        Clip {
            id, start: round(from), length: round(to - from), loop_len: round(to - from), takes: vec![], take: 0,
            notes: self.sounding().into_iter().filter(|n| n.s >= from - EPS && n.s < to - EPS).map(|n| Note { s: round(n.s - from), d: round(n.d.min(to - n.s)), ..n }).collect(), ..self.clone()
        }
    }
    /// Writes the repeats out as notes of their own, so one of them can change without the others.
    fn unroll(&mut self) {
        let flat = |c: &Clip, notes: &[Note]| Clip { start: 0.0, notes: notes.to_vec(), takes: vec![], ..c.clone() }.sounding().into_iter().map(|n| Note { s: round(n.s), d: round(n.d), ..n }).collect::<Vec<_>>();
        self.takes = self.takes.iter().map(|t| flat(self, t)).collect();
        self.notes = flat(self, &self.notes);
        self.loop_len = self.length;
    }
    /// Every sounding note at its place in the song, with repeats unrolled.
    pub fn sounding(&self) -> Vec<Note> {
        let (mut out, mut k) = (vec![], 0.0);
        if self.loop_len <= EPS { return out; }
        while k * self.loop_len < self.length - EPS {
            for n in &self.notes {
                let s = k * self.loop_len + n.s;
                if n.s >= self.loop_len || s >= self.length - EPS { continue; }
                let mut room = self.length - s;
                if self.length > self.loop_len { room = room.min(self.loop_len - n.s); }
                out.push(Note { s: self.start + s, d: n.d.min(room), ..*n });
            }
            k += 1.0;
        }
        out
    }
}

// ---- Note text: "start length pitches velocity; ...", for example "0 2 C3,E3,G3 70; 2 1.5 A4"
fn number(t: &str) -> Option<f64> {
    let (a, b) = t.split_once('/').unwrap_or((t, "1"));
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.');
    if !ok(a) || !ok(b) { return None; }
    let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
    (b > 0.0).then(|| a / b)
}
pub fn parse_notes(text: &str) -> Res<Vec<Note>> {
    let mut out = vec![];
    for line in text.split([';', '\n']).map(str::trim).filter(|l| !l.is_empty()) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let read = || {
            let (mut vel, mut bend) = (88, Bend::default());
            for (i, w) in parts.iter().enumerate().skip(3) {
                let n = |t: &str| t.parse::<f32>().ok().filter(|x| x.is_finite());
                if let Some(t) = w.strip_prefix("in") { bend.from = n(t)?; } else if let Some(t) = w.strip_prefix("out") { bend.to = n(t)?; } else if let Some(t) = w.strip_prefix("vib") { bend.vib = Some(n(t)?); }
                else if i == 3 { vel = w.parse::<f64>().ok().filter(|v| (1.0..=127.0).contains(v))?.round() as u8; } else { return None; }
            }
            Some((number(parts.first()?)?, number(parts.get(1)?).filter(|d| *d > 0.0)?, vel, parts.get(2)?, bend.clean()))
        };
        let Some((s, d, v, pitches, x)) = read() else { return Err(format!("Can't read the note \"{line}\". Write: start length pitch(,pitch) velocity, for example \"0 2 C3,E3,G3 80\". After the velocity a note may have in-2 (slides up into it from 2 semitones below), out-5 (falls 5 at the end) and vib40 (vibrato in cents).")) };
        for name in pitches.split(',') {
            let p = parse_pitch(name).or_else(|| drum_pitch(&name.to_lowercase())).ok_or_else(|| format!("Unknown pitch \"{name}\" in \"{line}\". Use names like C4, F#3 or Bb2."))?;
            out.push(Note { p, s: round(s), d: round(d).max(0.02), v, x });
        }
    }
    Ok(out)
}
pub fn notes_to_text(notes: &[Note], drums: bool) -> String {
    let short = |x: f64| ((x * 1000.0).round() / 1000.0).to_string();
    let mut sorted = notes.to_vec();
    sort(&mut sorted);
    let mut groups: Vec<(String, String, Vec<String>)> = vec![];
    let mut at: HashMap<(String, String), usize> = HashMap::new();
    for n in sorted {
        let time = format!("{} {}", short(n.s), short(n.d));
        let mut how = n.v.to_string();
        if let Some(b) = n.x {
            for (k, v) in [("in", b.from), ("out", b.to)] { if v != 0.0 { let _ = write!(how, " {k}{v:+}"); } }
            if let Some(v) = b.vib { let _ = write!(how, " vib{v}"); }
        }
        let i = *at.entry((time.clone(), how.clone())).or_insert_with(|| { groups.push((time, how, vec![])); groups.len() - 1 });
        groups[i].2.push(if drums { drum_name(n.p).map(str::to_string) } else { None }.unwrap_or_else(|| pitch_name(n.p)));
    }
    groups.iter().map(|(t, v, ps)| format!("{t} {} {v}", ps.join(","))).collect::<Vec<_>>().join("; ")
}
fn sort(n: &mut [Note]) { n.sort_by(|a, b| a.s.total_cmp(&b.s).then(a.p.cmp(&b.p))); }

fn parse_drums(lanes: &HashMap<String, String>, loop_len: f64, per_beat: f64) -> Res<Vec<Note>> {
    if !(1.0..=16.0).contains(&per_beat) { return Err("steps_per_beat must be between 1 and 16.".into()); }
    let (mut notes, step) = (vec![], 1.0 / per_beat);
    for (name, pattern) in lanes {
        let p = drum_pitch(name).ok_or_else(|| format!("Unknown drum \"{name}\". Use: {}.", DRUMS.iter().map(|d| d.0).collect::<Vec<_>>().join(", ")))?;
        let steps: Vec<char> = pattern.chars().filter(|c| !c.is_whitespace() && *c != '|').collect();
        if steps.is_empty() || steps.iter().any(|c| !"Xxo.-".contains(*c)) { return Err(format!("The drum pattern for {name} may only use X (accent), x (hit), o (soft) and . (rest).")); }
        for i in 0..(loop_len * per_beat).round() as usize {
            let v = match steps[i % steps.len()] { 'X' => 118, 'x' => 96, 'o' => 50, _ => continue };
            notes.push(Note { p, s: round(i as f64 * step), d: round(step), v, x: None });
        }
    }
    sort(&mut notes);
    Ok(notes)
}
fn swing(notes: &mut [Note], amount: f64) {
    for n in notes {
        let i = (n.s / 0.25).round();
        if i % 2.0 == 1.0 && (n.s - i * 0.25).abs() < 0.02 { n.s = round(n.s + amount.clamp(0.0, 1.0) * 0.25 / 3.0); }
    }
}
fn random() -> f64 {
    use std::hash::{BuildHasher, Hasher, RandomState};
    RandomState::new().build_hasher().finish() as f64 / u64::MAX as f64
}
fn humanize(notes: &mut [Note], amount: f64) {
    // Notes struck together drift together, so chords stay tight.
    let a = amount.clamp(0.0, 1.0);
    let mut shift: HashMap<u64, f64> = HashMap::new();
    for n in notes {
        let d = *shift.entry(n.s.to_bits()).or_insert_with(|| (random() - 0.5) * 0.06 * a);
        n.s = round((n.s + d).max(0.0));
        n.v = (n.v as f64 + (random() - 0.5) * 24.0 * a).round().clamp(1.0, 127.0) as u8;
    }
}
fn clean(notes: &[Note]) -> Res<Vec<Note>> {
    notes.iter().map(|n| {
        if n.p > 127 || !n.s.is_finite() || !n.d.is_finite() || n.d <= 0.0 { return Err("Those notes are not valid.".to_string()); }
        Ok(Note { p: n.p, s: round(n.s.max(0.0)), d: round(n.d.max(0.02)), v: n.v.clamp(1, 127), x: n.x.and_then(Bend::clean) })
    }).collect()
}

// ---- Commands
#[derive(Deserialize)] #[serde(untagged)]
enum Notes { Text(String), List(Vec<Note>) }
#[derive(Deserialize, Default)] #[serde(deny_unknown_fields, rename_all = "camelCase")]
struct EqArgs { on: Option<bool>, low: Option<f64>, mid: Option<f64>, #[serde(alias = "mid_freq")] mid_freq: Option<f64>, high: Option<f64>, #[serde(alias = "low_cut")] low_cut: Option<f64>, #[serde(alias = "high_cut")] high_cut: Option<f64> }
#[derive(Deserialize, Default)] #[serde(deny_unknown_fields)]
struct CompArgs { on: Option<bool>, threshold: Option<f64>, ratio: Option<f64>, attack: Option<f64>, release: Option<f64>, makeup: Option<f64> }
#[derive(Deserialize, Default)] #[serde(deny_unknown_fields)]
struct TrackArgs {
    track: Option<String>, name: Option<String>, instrument: Option<String>, volume: Option<f64>, pan: Option<f64>, mute: Option<bool>, solo: Option<bool>,
    locked: Option<bool>, color: Option<String>, reverb: Option<f64>, delay: Option<f64>, eq: Option<EqArgs>, comp: Option<CompArgs>, index: Option<usize>, group: Option<String>,
}
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct JoinArgs { tracks: Vec<String>, group: Option<String>, name: Option<String> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct GroupArgs { group: String, name: Option<String>, volume: Option<f64>, pan: Option<f64>, mute: Option<bool>, solo: Option<bool>, color: Option<String>, eq: Option<EqArgs>, comp: Option<CompArgs> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct UngroupArgs { group: String }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct MakeArgs {
    track: Option<String>, from: Option<String>, name: Option<String>, layers: Option<Vec<Value>>, volume: Option<f64>, wobble: Option<f64>, drive: Option<f64>, amp: Option<f64>, crush: Option<f64>, noise: Option<f64>, chorus: Option<f64>,
    low_cut: Option<f64>, high_cut: Option<f64>, mono: Option<bool>,
}
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct SongArgs { title: Option<String>, bpm: Option<f64>, key: Option<String>, time_signature: Option<String> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct WriteArgs {
    clip: Option<String>, track: Option<String>, name: Option<String>, start_bar: Option<f64>, start: Option<f64>, bars: Option<f64>, repeat: Option<f64>,
    notes: Option<Notes>, drums: Option<HashMap<String, String>>, steps_per_beat: Option<f64>, swing: Option<f64>, humanize: Option<f64>,
}
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct ClipArgs {
    clip: String, track: Option<String>, name: Option<String>, start_bar: Option<f64>, start: Option<f64>, total_bars: Option<f64>, length: Option<f64>, notes: Option<Vec<Note>>,
    transpose: Option<i32>, velocity_scale: Option<f64>, quantize: Option<f64>, swing: Option<f64>, humanize: Option<f64>, take: Option<usize>,
}
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct PlaceArgs { clip: String, start_bar: Option<f64>, start: Option<f64> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct SplitArgs { clip: String, at: f64 }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct RecordArgs { track: String, start: f64, length: f64, takes: Vec<Vec<Note>>, name: Option<String> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct SectionArg { name: String, start_bar: f64, bars: f64, key: Option<String> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct SectionsArgs { sections: Vec<SectionArg> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct CopyArgs { from_bar: f64, bars: f64, to_bar: f64, times: Option<u32>, transpose: Option<i32>, tracks: Option<Vec<String>>, replace: Option<bool>, name: Option<String> }
/// Which notes to change, and how. Every filter that is given has to match.
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct EditArgs {
    track: Option<String>, tracks: Option<Vec<String>>, clip: Option<String>, from_bar: Option<f64>, bars: Option<f64>, position: Option<Place>, min_length: Option<f64>, max_length: Option<f64>,
    low: Option<String>, high: Option<String>, min_velocity: Option<f64>, max_velocity: Option<f64>, drums: Option<Vec<String>>,
    velocity: Option<f64>, velocity_scale: Option<f64>, transpose: Option<i32>, length: Option<f64>, length_scale: Option<f64>, shift: Option<f64>, humanize: Option<f64>,
    #[serde(rename = "in")] slide_in: Option<f32>, #[serde(rename = "out")] slide_out: Option<f32>, vib: Option<f32>, plain: Option<bool>, delete: Option<bool>,
}
#[derive(Clone, Copy, Deserialize)] #[serde(rename_all = "snake_case")]
enum Place { BarStart, OnBeat, And, OffBeat }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct ClearArgs { from_bar: f64, bars: f64, tracks: Option<Vec<String>> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct ManyArgs { clips: Vec<String>, #[serde(default)] by: f64, #[serde(default)] rows: i32, #[serde(default)] copy: bool }
/// Clips cut out of the song, with starts counted from where the cut began.
#[derive(Serialize, Deserialize)] #[serde(rename_all = "camelCase")]
pub struct Cutting { pub clips: Vec<Clip>, #[serde(default)] pub curves: Vec<(String, Curve)> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct PasteArgs { cutting: Cutting, at: f64, clear: Option<f64> }
#[derive(Deserialize)] #[serde(untagged)]
enum Points { Text(String), List(Vec<(f64, f64)>) }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct AutomateArgs { track: String, setting: Knob, points: Points }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct TempoArg { bar: f64, bpm: f64, #[serde(default)] gradual: bool }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct TempoArgs { changes: Vec<TempoArg> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct Step { tool: String, #[serde(default)] args: Value }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct BatchArgs { steps: Vec<Step> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct LoopArgs { on: Option<bool>, start_bar: Option<f64>, bars: Option<f64>, start: Option<f64>, end: Option<f64> }
#[derive(Deserialize)] #[serde(deny_unknown_fields)]
struct MasterArgs { volume: Option<f64>, pan: Option<f64>, eq: Option<EqArgs>, comp: Option<CompArgs> }

fn args<T: DeserializeOwned>(v: &Value) -> Res<T> { serde_json::from_value(v.clone()).map_err(|e| format!("Those settings are not valid: {e}.")) }
fn set(slot: &mut f64, v: Option<f64>, lo: f64, hi: f64) { if let Some(v) = v.filter(|v| v.is_finite()) { *slot = v.clamp(lo, hi); } }
fn set_eq(eq: &mut Eq, a: Option<EqArgs>) {
    let Some(a) = a else { return };
    set(&mut eq.low, a.low, -18.0, 18.0); set(&mut eq.mid, a.mid, -18.0, 18.0); set(&mut eq.mid_freq, a.mid_freq, 100.0, 10000.0); set(&mut eq.high, a.high, -18.0, 18.0);
    set(&mut eq.low_cut, a.low_cut, 20.0, 2000.0); set(&mut eq.high_cut, a.high_cut, 200.0, 20000.0);
    eq.on = a.on.unwrap_or(eq.on);
}
fn set_comp(c: &mut Comp, a: Option<CompArgs>) {
    let Some(a) = a else { return };
    set(&mut c.threshold, a.threshold, -60.0, 0.0); set(&mut c.ratio, a.ratio, 1.0, 20.0); set(&mut c.attack, a.attack, 0.001, 0.5);
    set(&mut c.release, a.release, 0.02, 1.0); set(&mut c.makeup, a.makeup, 0.0, 18.0);
    c.on = a.on.unwrap_or(true);
}
fn cut(s: &str, n: usize) -> String { s.trim().chars().take(n).collect() }

/// The commands an agent may combine in one batch.
pub const EDITS: [&str; 20] = ["set_song", "set_tempo", "add_track", "update_track", "make_instrument", "delete_track", "group_tracks", "update_group", "ungroup", "write_clip", "update_clip", "duplicate_clip", "delete_clip", "edit_notes", "clear_bars", "copy_section", "automate", "set_sections", "set_loop", "set_master"];
/// A new line takes the place of any it overlaps.
fn add_curve(curves: &mut Vec<Curve>, new: Curve) {
    let (a, b) = new.span();
    curves.retain(|c| c.set != new.set || c.span().1 <= a + EPS || c.span().0 >= b - EPS);
    curves.push(new);
    curves.sort_by(|x, y| x.span().0.total_cmp(&y.span().0));
}

impl Default for Song { fn default() -> Self { Song::new("Untitled") } }

impl Song {
    pub fn new(title: &str) -> Song {
        Song {
            version: 1, title: title.into(), bpm: 100.0, time_sig: (4, 4), key: String::new(), next_id: 1, looping: Loop { on: false, start: 0.0, end: 16.0 },
            sections: vec![], tracks: vec![], clips: vec![],
            master: Master { volume: 0.0, pan: 0.0, eq: Eq::default(), comp: Comp { on: true, threshold: -14.0, ratio: 2.0, attack: 0.02, release: 0.2, makeup: 0.0 }, curves: vec![] },
            tempo: vec![], groups: vec![],
        }
    }
    /// The same song with nothing but one track or one group sounding.
    pub fn only(&self, id: &str) -> Song {
        let mut s = self.clone();
        // Inside a group, its own mutes still count.
        for t in &mut s.tracks { t.solo = false; t.mute = t.id != id && (t.group.as_deref() != Some(id) || t.mute); }
        for g in &mut s.groups { (g.mute, g.solo) = (false, false); }
        s
    }
    pub fn group(&self, t: &Track) -> Option<&Group> { let id = t.group.as_ref()?; self.groups.iter().find(|g| g.id == *id) }
    pub fn muted(&self, t: &Track) -> bool { t.mute || self.group(t).is_some_and(|g| g.mute) }
    /// Whether a track sounds in the mix, given everything that is muted or soloed.
    pub fn heard(&self, t: &Track) -> bool {
        let solo = self.tracks.iter().any(|t| t.solo) || self.groups.iter().any(|g| g.solo);
        !self.muted(t) && (!solo || t.solo || self.group(t).is_some_and(|g| g.solo))
    }
    /// What one track or group adds to the mix as it sounds now. A part that is silent in the mix stays silent.
    pub fn share(&self, id: &str) -> Song {
        let mut s = self.clone();
        for (t, o) in s.tracks.iter_mut().zip(&self.tracks) { (t.solo, t.mute) = (false, !self.heard(o) || (o.id != id && o.group.as_deref() != Some(id))); }
        for g in &mut s.groups { (g.mute, g.solo) = (false, false); }
        s
    }
    fn group_at(&self, r: &str) -> Res<usize> {
        self.groups.iter().position(|g| g.id == r).or_else(|| self.groups.iter().position(|g| g.name.eq_ignore_ascii_case(r))).ok_or_else(|| {
            let all: Vec<_> = self.groups.iter().map(|g| format!("{} ({})", g.id, g.name)).collect();
            format!("No group \"{r}\". Groups: {}.", if all.is_empty() { "none yet, make one with group_tracks".into() } else { all.join(", ") })
        })
    }
    /// Changing a group changes how all of its tracks sound, the locked ones too.
    fn guard_group(&self, group: usize, by: By) -> Res<()> { let id = Some(&self.groups[group].id); (0..self.tracks.len()).filter(|i| self.tracks[*i].group.as_ref() == id).try_for_each(|i| self.guard(i, by)) }
    /// Puts a track behind the last one of a group.
    fn join(&mut self, track: usize, group: String) {
        if self.tracks[track].group.as_ref() == Some(&group) { return; }
        let mut t = self.tracks.remove(track);
        let to = self.tracks.iter().rposition(|x| x.group.as_ref() == Some(&group)).map_or(track, |i| i + 1);
        t.group = Some(group);
        self.tracks.insert(to, t);
    }
    /// Keeps the tracks of a group together, where its first one is, and drops groups without any.
    fn tidy(&mut self) {
        for t in &mut self.tracks { if t.group.as_ref().is_some_and(|g| !self.groups.iter().any(|x| x.id == *g)) { t.group = None; } }
        let first = |t: &Track, i: usize, all: &[Option<String>]| t.group.as_ref().and_then(|_| all.iter().position(|g| *g == t.group)).unwrap_or(i);
        let all: Vec<Option<String>> = self.tracks.iter().map(|t| t.group.clone()).collect();
        let mut order: Vec<(usize, Track)> = std::mem::take(&mut self.tracks).into_iter().enumerate().map(|(i, t)| (first(&t, i, &all), t)).collect();
        order.sort_by_key(|x| x.0);
        self.tracks = order.into_iter().map(|x| x.1).collect();
        self.groups.retain(|g| all.iter().flatten().any(|x| *x == g.id));
    }
    pub fn bar(&self) -> f64 { self.time_sig.0 as f64 * 4.0 / self.time_sig.1 as f64 }
    pub fn end(&self) -> f64 { self.clips.iter().map(|c| c.start + c.length).fold(0.0, f64::max) }
    pub fn tempo(&self) -> Tempo { Tempo { base: self.bpm, changes: self.tempo.clone() } }
    /// The key at a beat: the section's own, or else the song's.
    fn key_at(&self, beat: f64) -> &str { self.sections.iter().rfind(|s| !s.key.is_empty() && beat >= s.start - EPS && beat < s.start + s.length - EPS).map_or(&self.key, |s| &s.key) }
    fn at(&self, beat: f64) -> f64 { round(beat / self.bar() + 1.0) }
    pub fn track_notes(&self, id: &str) -> Vec<Note> {
        let mut n: Vec<Note> = self.clips.iter().filter(|c| c.track == id).flat_map(Clip::sounding).collect();
        sort(&mut n);
        n
    }
    fn track_at(&self, r: &str) -> Res<usize> {
        self.tracks.iter().position(|t| t.id == r).or_else(|| self.tracks.iter().position(|t| t.name.eq_ignore_ascii_case(r))).ok_or_else(|| {
            let all: Vec<_> = self.tracks.iter().map(|t| format!("{} ({})", t.id, t.name)).collect();
            format!("No track \"{r}\". Tracks: {}.", if all.is_empty() { "none yet".into() } else { all.join(", ") })
        })
    }
    fn clip_at(&self, id: &str) -> Res<usize> {
        // A name will do when only one clip has it.
        let named = || { let mut v = self.clips.iter().enumerate().filter(|(_, c)| c.name.eq_ignore_ascii_case(id)); v.next().filter(|_| v.next().is_none()).map(|x| x.0) };
        self.clips.iter().position(|c| c.id == id).or_else(named).ok_or_else(|| {
            let all: Vec<_> = self.clips.iter().map(|c| format!("{} ({})", c.id, c.name)).collect();
            format!("No clip \"{id}\". Clips: {}.", if all.is_empty() { "none yet".into() } else { all.join(", ") })
        })
    }
    fn id(&mut self, prefix: &str) -> String { let id = format!("{prefix}{}", self.next_id); self.next_id += 1; id }
    fn guard(&self, track: usize, by: By) -> Res<()> {
        let t = &self.tracks[track];
        if by == By::Ai && t.locked { Err(format!("\"{}\" is locked by the user. Leave it as it is.", t.name)) } else { Ok(()) }
    }
    fn place(&self, current: f64, start_bar: Option<f64>, start: Option<f64>) -> Res<f64> {
        let s = start.or(start_bar.map(|b| (b - 1.0) * self.bar())).unwrap_or(current);
        if s.is_finite() && (0.0..1e5).contains(&s) { Ok(round(s)) } else { Err("A clip cannot start before bar 1.".into()) }
    }

    fn new_track(&mut self, kind: String, recipe: Option<Recipe>) -> String {
        let id = self.id("t");
        let mut t = Track {
            id: id.clone(), name: String::new(), instrument: kind, volume: -6.0, pan: 0.0, mute: false, solo: false, locked: false, color: COLORS[self.tracks.len() % COLORS.len()].into(),
            eq: Eq::default(), comp: Comp::default(), reverb: 0.12, delay: 0.0, curves: vec![], recipe: recipe.map(Box::new), group: None,
        };
        t.name = t.sound_name().unwrap_or_default();
        // Drums and basses stay clear of the room.
        t.reverb = match t.instrument.as_str() {
            "kitrock" | "dustkit" | "synthkit" => 0.08, "kit808" | "bass" | "synbass" | "sub808" | "reese" | "acid" | "wobblebass" | "growlbass" => 0.02,
            recipe::CUSTOM if t.drums() => 0.08, recipe::CUSTOM if (32..40).contains(&t.gm()) => 0.02, _ => 0.12,
        };
        self.tracks.push(t);
        id
    }
    /// A track's clips are written for drums or for pitches, and its sound has to match.
    fn may_play(&self, track: usize, drums: bool) -> Res<()> {
        let t = &self.tracks[track];
        if drums != t.drums() && self.clips.iter().any(|c| c.track == t.id) { return Err("A track with clips cannot switch between drums and a pitched instrument. Add a new track instead.".into()); }
        Ok(())
    }

    /// Runs one command. A command that fails leaves the song exactly as it was.
    pub fn run(&mut self, name: &str, a: &Value, by: By) -> Res<Done> {
        let mut next = self.clone();
        let done = next.apply(name, a, by)?;
        next.tidy();
        *self = next;
        Ok(done)
    }

    fn apply(&mut self, name: &str, v: &Value, by: By) -> Res<Done> {
        let bar = self.bar();
        match name {
            "set_song" => {
                let a: SongArgs = args(v)?;
                if let Some(t) = a.title { let t = cut(&t, 80); self.title = if t.is_empty() { "Untitled".into() } else { t }; }
                set(&mut self.bpm, a.bpm.map(|b| (b * 100.0).round() / 100.0), 30.0, 260.0);
                if let Some(k) = a.key { self.key = if k.trim().is_empty() { String::new() } else { parse_key(&k).ok_or_else(|| format!("Can't read the key \"{k}\". Write it like \"A minor\" or \"Eb major\"."))?.name }; }
                if let Some(t) = a.time_signature {
                    let ok = t.split_once('/').and_then(|(n, d)| Some((n.parse::<u8>().ok()?, d.parse::<u8>().ok()?))).filter(|(n, d)| (1..=16).contains(n) && [2, 4, 8, 16].contains(d));
                    self.time_sig = ok.ok_or("Time signature must look like 4/4, 3/4 or 6/8.")?;
                }
                Ok(format!("Song: {} BPM, {}/{}, key {}.", self.bpm, self.time_sig.0, self.time_sig.1, if self.key.is_empty() { "not set" } else { &self.key }).into())
            }
            "add_track" => {
                let a: TrackArgs = args(v)?;
                let (kind, recipe) = pick(a.instrument.as_deref().unwrap_or_default())?;
                let group = a.group.as_deref().filter(|g| !g.is_empty()).map(|g| self.group_at(g)).transpose()?.map(|g| self.groups[g].id.clone());
                if self.tracks.len() >= crate::MAX_TRACKS { return Err(format!("This song already has {} tracks.", crate::MAX_TRACKS)); }
                let id = self.new_track(kind, recipe);
                let t = self.tracks.last_mut().unwrap();
                settings(t, a);
                let text = format!("Added track {id} \"{}\" ({}).", t.name, if t.recipe.is_some() { t.sound_name().unwrap_or_default() } else { t.instrument.clone() });
                if let Some(g) = group { self.join(self.tracks.len() - 1, g); }
                Ok(Done { text, id: Some(id) })
            }
            "make_instrument" => {
                let a: MakeArgs = args(v)?;
                let at = a.track.as_deref().map(|t| self.track_at(t)).transpose()?;
                if let Some(i) = at { self.guard(i, by)?; }
                // It starts from what was asked for, or else from what the track plays now.
                let from = match (&a.from, at) {
                    (Some(f), _) => { let id = find_instrument(f); Some(Recipe::of(&id).ok_or_else(|| unknown(&id))?) }
                    (None, Some(i)) => self.tracks[i].recipe.as_deref().cloned().or_else(|| Recipe::of(&self.tracks[i].instrument)),
                    _ => None,
                };
                let mut r = from.unwrap_or_default();
                if let Some(l) = a.layers { r.layers = l.iter().map(recipe::layer).collect::<Res<_>>()?; }
                if r.layers.is_empty() { return Err("Give layers, or an instrument to start from.".into()); }
                if let Some(n) = a.name { r.name = n; }
                for (slot, x) in [(&mut r.volume, a.volume), (&mut r.wobble, a.wobble), (&mut r.drive, a.drive), (&mut r.amp, a.amp), (&mut r.crush, a.crush), (&mut r.noise, a.noise), (&mut r.chorus, a.chorus), (&mut r.low_cut, a.low_cut), (&mut r.high_cut, a.high_cut)] { if let Some(x) = x { *slot = x; } }
                r.mono = a.mono.unwrap_or(r.mono);
                let r = r.clean()?;
                let said = r.text();
                let id = match at {
                    Some(i) => {
                        self.may_play(i, r.drums)?;
                        self.tracks[i].sound(recipe::CUSTOM.into(), Some(r));
                        self.tracks[i].id.clone()
                    }
                    None if self.tracks.len() >= crate::MAX_TRACKS => return Err(format!("This song already has {} tracks.", crate::MAX_TRACKS)),
                    None => self.new_track(recipe::CUSTOM.into(), Some(r)),
                };
                Ok(Done { text: format!("{} {id} \"{}\" plays {said}", if at.is_some() { "Track" } else { "New track" }, self.tracks[self.track_at(&id)?].name), id: Some(id) })
            }
            "update_track" => {
                let a: TrackArgs = args(v)?;
                let i = self.track_at(a.track.as_deref().unwrap_or(""))?;
                self.guard(i, by)?;
                let id = self.tracks[i].id.clone();
                if let Some(name) = a.instrument.as_deref() {
                    let (kind, recipe) = pick(name)?;
                    self.may_play(i, recipe.as_ref().map_or_else(|| is_drums(&kind), |r| r.drums))?;
                    self.tracks[i].sound(kind, recipe);
                }
                let t = &mut self.tracks[i];
                if let (Some(l), By::User) = (a.locked, by) { t.locked = l; }
                let (index, group, text) = (a.index, a.group.clone(), format!("Updated {id} \"{}\".", t.name));
                settings(t, a);
                match group.as_deref() { Some("") => self.tracks[i].group = None, Some(g) => { let g = self.groups[self.group_at(g)?].id.clone(); self.join(i, g); } None => {} }
                let i = self.track_at(&id)?;
                if let Some(to) = index { let t = self.tracks.remove(i); self.tracks.insert(to.min(self.tracks.len()), t); }
                Ok(text.into())
            }
            "delete_track" => {
                let a: TrackArgs = args(v)?;
                let i = self.track_at(a.track.as_deref().unwrap_or(""))?;
                self.guard(i, by)?;
                let t = self.tracks.remove(i);
                self.clips.retain(|c| c.track != t.id);
                Ok(format!("Deleted track \"{}\".", t.name).into())
            }
            "group_tracks" => {
                let a: JoinArgs = args(v)?;
                let mut ids: Vec<String> = vec![];
                for t in &a.tracks { let i = self.track_at(t)?; self.guard(i, by)?; if !ids.contains(&self.tracks[i].id) { ids.push(self.tracks[i].id.clone()); } }
                if ids.is_empty() { return Err("Say which tracks to group.".into()); }
                let name = a.name.map(|n| cut(&n, 60)).filter(|n| !n.is_empty());
                let g = match &a.group {
                    Some(g) => { let g = self.group_at(g)?; self.guard_group(g, by)?; if let Some(n) = name { self.groups[g].name = n; } g }
                    None => {
                        let id = self.id("g");
                        let drums = ids.iter().all(|t| self.tracks.iter().any(|x| x.id == *t && x.drums()));
                        let name = name.unwrap_or_else(|| (1..).map(|n| match (drums, n) { (true, 1) => "All drums".into(), (true, n) => format!("All drums {n}"), (_, n) => format!("Group {n}") }).find(|n| self.groups.iter().all(|g| g.name != *n)).unwrap());
                        self.groups.push(Group { color: COLORS[(self.groups.len() * 3 + 5) % COLORS.len()].into(), id, name, mute: false, solo: false, bus: Master { volume: 0.0, pan: 0.0, eq: Eq::default(), comp: Comp::default(), curves: vec![] } });
                        self.groups.len() - 1
                    }
                };
                let (id, name) = (self.groups[g].id.clone(), self.groups[g].name.clone());
                for t in &ids { let i = self.track_at(t)?; self.join(i, id.clone()); }
                Ok(Done { text: format!("Group {id} \"{name}\" holds {}.", self.tracks.iter().filter(|t| t.group.as_ref() == Some(&id)).map(|t| format!("{} \"{}\"", t.id, t.name)).collect::<Vec<_>>().join(", ")), id: Some(id) })
            }
            "update_group" => {
                let a: GroupArgs = args(v)?;
                let i = self.group_at(&a.group)?;
                self.guard_group(i, by)?;
                let g = &mut self.groups[i];
                if let Some(n) = a.name.map(|n| cut(&n, 60)).filter(|n| !n.is_empty()) { g.name = n; }
                set(&mut g.bus.volume, a.volume, -60.0, 6.0); set(&mut g.bus.pan, a.pan, -1.0, 1.0);
                (g.mute, g.solo) = (a.mute.unwrap_or(g.mute), a.solo.unwrap_or(g.solo));
                if let Some(c) = a.color.filter(|c| is_color(c)) { g.color = c; }
                set_eq(&mut g.bus.eq, a.eq); set_comp(&mut g.bus.comp, a.comp);
                Ok(format!("Updated group {} \"{}\".", g.id, g.name).into())
            }
            "ungroup" => {
                let a: UngroupArgs = args(v)?;
                let i = self.group_at(&a.group)?;
                self.guard_group(i, by)?;
                let g = self.groups.remove(i);
                for t in &mut self.tracks { if t.group.as_ref() == Some(&g.id) { t.group = None; } }
                Ok(format!("Took the group \"{}\" apart. Its tracks stay, without the group's volume, EQ and compression.", g.name).into())
            }
            "write_clip" => {
                let a: WriteArgs = args(v)?;
                let old = a.clip.as_deref().map(|c| self.clip_at(c)).transpose()?;
                if let Some(c) = old { self.guard(self.track_at(&self.clips[c].track)?, by)?; }
                let track = match (&a.track, old) { (Some(t), _) => t.clone(), (None, Some(c)) => self.clips[c].track.clone(), _ => return Err("Say which track the clip goes on (track).".into()) };
                let ti = self.track_at(&track)?;
                self.guard(ti, by)?;
                let (tid, tname, drums) = (self.tracks[ti].id.clone(), self.tracks[ti].name.clone(), self.tracks[ti].drums());
                let prev = old.map(|c| self.clips[c].clone());
                let loop_len = round(a.bars.map(|b| b * bar).or(prev.as_ref().map(|c| c.loop_len)).ok_or("Say how many bars the clip is (bars).")?);
                if !(loop_len > 0.0 && loop_len <= 256.0 * bar) { return Err("bars must be more than 0 and at most 256.".into()); }
                let repeat = a.repeat.or(prev.as_ref().map(|c| c.length / c.loop_len)).unwrap_or(1.0);
                if !(repeat > 0.0 && repeat <= 256.0) { return Err("repeat must be between 1 and 256.".into()); }
                if a.notes.is_none() && a.drums.is_none() { return Err("Give either notes or drums.".into()); }
                let mut notes = vec![];
                if let Some(d) = &a.drums {
                    if !drums { return Err(format!("\"{tname}\" is not a drum track. Use notes instead.")); }
                    notes = parse_drums(d, loop_len, a.steps_per_beat.unwrap_or(4.0))?;
                }
                match a.notes { Some(Notes::Text(t)) => notes.extend(parse_notes(&t)?), Some(Notes::List(l)) => notes.extend(clean(&l)?), None => {} }
                let late = notes.iter().filter(|n| n.s >= loop_len - EPS).count();
                if late > 0 { return Err(format!("{late} note(s) start at or after beat {loop_len}, the end of the {}-bar clip. Times count in beats from the clip's own start ({bar} beats per bar).", round(loop_len / bar))); }
                if let Some(s) = a.swing { swing(&mut notes, s); }
                if let Some(h) = a.humanize { humanize(&mut notes, h); }
                if old.is_none() && a.start_bar.is_none() && a.start.is_none() { return Err("Say where the clip starts (start_bar).".into()); }
                let start = self.place(prev.as_ref().map_or(0.0, |c| c.start), a.start_bar, a.start)?;
                let id = match &prev { Some(c) => c.id.clone(), None => self.id("c") };
                let clip = Clip {
                    id: id.clone(), track: tid.clone(), name: a.name.map(|n| cut(&n, 60)).or(prev.map(|c| c.name)).unwrap_or(tname),
                    start, length: round(loop_len * repeat), loop_len, notes, by, takes: vec![], take: 0,
                };
                let text = format!("Wrote clip {id} \"{}\" on {tid}: {} notes, bars {}-{}.", clip.name, clip.notes.len(), self.at(start), self.at(start + clip.length) - 1.0);
                match old { Some(c) => self.clips[c] = clip, None => self.clips.push(clip) }
                Ok(Done { text, id: Some(id) })
            }
            "update_clip" => {
                let a: ClipArgs = args(v)?;
                let i = self.clip_at(&a.clip)?;
                let from = self.track_at(&self.clips[i].track)?;
                self.guard(from, by)?;
                let drums = self.tracks[from].drums();
                if let Some(t) = &a.track {
                    let to = self.track_at(t)?;
                    self.guard(to, by)?;
                    if self.tracks[to].drums() != drums { return Err("Clips cannot move between drum tracks and pitched tracks.".into()); }
                    self.clips[i].track = self.tracks[to].id.clone();
                }
                let start = self.place(self.clips[i].start, a.start_bar, a.start)?;
                let c = &mut self.clips[i];
                c.start = start;
                if let Some(len) = a.length.or(a.total_bars.map(|b| b * bar)) {
                    if !(len > 0.0 && len <= 1e5) { return Err("A clip needs some length.".into()); }
                    c.length = round(len);
                }
                if let Some(n) = a.name { c.name = cut(&n, 60); }
                if let Some(n) = a.notes { c.notes = clean(&n)?; }
                if let Some(t) = a.transpose.filter(|t| *t != 0) {
                    if drums { return Err("Drum clips cannot be transposed.".into()); }
                    for n in &mut c.notes { n.p = u8::try_from(n.p as i32 + t).ok().filter(|p| *p < 128).ok_or("That transposes some notes off the keyboard.")?; }
                }
                if let Some(s) = a.velocity_scale.filter(|s| s.is_finite()) { for n in &mut c.notes { n.v = (n.v as f64 * s).round().clamp(1.0, 127.0) as u8; } }
                if let Some(g) = a.quantize.filter(|g| *g > 0.0) { for n in &mut c.notes {
                    n.s = round((n.s / g).round() * g);
                    if n.s >= c.loop_len - EPS { n.s = if c.length > c.loop_len { 0.0 } else { round((c.loop_len - g).max(0.0)) }; }
                } }
                if let Some(s) = a.swing { swing(&mut c.notes, s); }
                if let Some(h) = a.humanize { humanize(&mut c.notes, h); }
                if let Some(t) = a.take {
                    if t >= c.takes.len() { return Err("No such take.".into()); }
                    c.takes[c.take] = std::mem::take(&mut c.notes); // keep edits made to the take being left
                    c.take = t; c.notes = c.takes[t].clone();
                }
                Ok(format!("Updated clip {} \"{}\".", c.id, c.name).into())
            }
            "duplicate_clip" => {
                let a: PlaceArgs = args(v)?;
                let mut c = self.clips[self.clip_at(&a.clip)?].clone();
                self.guard(self.track_at(&c.track)?, by)?;
                c.start = self.place(c.start + c.length, a.start_bar, a.start)?;
                c.id = self.id("c");
                let done = Done { text: format!("Copied {} to {} at bar {}.", a.clip, c.id, self.at(c.start)), id: Some(c.id.clone()) };
                self.clips.push(c);
                Ok(done)
            }
            "split_clip" => {
                let a: SplitArgs = args(v)?;
                let i = self.clip_at(&a.clip)?;
                self.guard(self.track_at(&self.clips[i].track)?, by)?;
                let c = self.clips[i].clone();
                if !(a.at > c.start + EPS && a.at < c.start + c.length - EPS) { return Err("Split inside the clip.".into()); }
                let id = self.id("c");
                self.clips[i] = c.part(c.start, a.at, c.id.clone());
                self.clips.push(c.part(a.at, c.start + c.length, id.clone()));
                Ok(Done { text: format!("Split into {} and {id}.", c.id), id: Some(id) })
            }
            "delete_clip" => {
                let a: PlaceArgs = args(v)?;
                let i = self.clip_at(&a.clip)?;
                self.guard(self.track_at(&self.clips[i].track)?, by)?;
                Ok(format!("Deleted clip \"{}\".", self.clips.remove(i).name).into())
            }
            "add_recording" => {
                let a: RecordArgs = args(v)?;
                let track = self.tracks[self.track_at(&a.track)?].id.clone();
                let mut takes = a.takes.iter().map(|t| clean(t)).collect::<Res<Vec<_>>>()?;
                takes.retain(|t| !t.is_empty());
                let notes = takes.last().cloned().ok_or("Nothing was played.")?;
                if !(a.length > 0.0) { return Err("The recording is empty.".into()); }
                let start = self.place(0.0, None, Some(a.start))?;
                let (id, take) = (self.id("c"), takes.len() - 1);
                if take == 0 { takes.clear(); }
                let text = format!("Recorded {} notes.", notes.len());
                self.clips.push(Clip { id: id.clone(), track, name: a.name.unwrap_or("Recording".into()), start, length: round(a.length), loop_len: round(a.length), notes, by: By::User, takes, take });
                Ok(Done { text, id: Some(id) })
            }
            "set_sections" => {
                let a: SectionsArgs = args(v)?;
                self.sections = a.sections.into_iter().map(|s| {
                    if !(s.start_bar >= 1.0 && s.bars > 0.0) { return Err("Each section needs start_bar (from 1) and bars.".to_string()); }
                    let key = match s.key.filter(|k| !k.trim().is_empty()) { Some(k) => parse_key(&k).ok_or_else(|| format!("Can't read the key \"{k}\". Write it like \"A minor\" or \"Eb major\"."))?.name, None => String::new() };
                    Ok(Section { name: cut(&s.name, 30), start: round((s.start_bar - 1.0) * bar), length: round(s.bars * bar), key })
                }).collect::<Res<_>>()?;
                self.sections.sort_by(|a, b| a.start.total_cmp(&b.start));
                Ok(format!("Set {} sections.", self.sections.len()).into())
            }
            "set_loop" => {
                let a: LoopArgs = args(v)?;
                let start = a.start.or(a.start_bar.map(|b| (b - 1.0) * bar)).unwrap_or(self.looping.start);
                let end = a.end.or(a.bars.map(|b| start + b * bar)).unwrap_or(self.looping.end);
                if !(start >= 0.0 && end >= start + 0.25 && end < 1e5) { return Err("The loop must end after it starts.".into()); }
                self.looping = Loop { on: a.on.unwrap_or(true), start: round(start), end: round(end) };
                Ok(format!("Loop {}, bars {}-{}.", if self.looping.on { "on" } else { "off" }, self.at(start), self.at(end) - 1.0).into())
            }
            "set_master" => {
                let a: MasterArgs = args(v)?;
                set(&mut self.master.volume, a.volume, -60.0, 6.0); set(&mut self.master.pan, a.pan, -1.0, 1.0);
                set_eq(&mut self.master.eq, a.eq);
                set_comp(&mut self.master.comp, a.comp);
                Ok("Updated the master.".to_string().into())
            }
            "copy_section" => self.copy_section(args(v)?, by),
            "edit_notes" => self.edit_notes(args(v)?, by),
            "clear_bars" => {
                let a: ClearArgs = args(v)?;
                if !(a.from_bar >= 1.0 && a.bars > 0.0 && a.bars < 1e4) { return Err("Give from_bar (from 1) and bars.".into()); }
                let (from, to) = (round((a.from_bar - 1.0) * bar), round((a.from_bar - 1.0 + a.bars) * bar));
                let (list, skipped) = self.these(a.tracks.as_deref(), by)?;
                let n: usize = list.into_iter().map(|i| { let id = self.tracks[i].id.clone(); self.clear(&id, from, to) }).sum();
                if n == 0 { return Err(format!("There is nothing in bars {}-{}.", a.from_bar, a.from_bar + a.bars - 1.0)); }
                Ok(format!("Cleared bars {}-{}, {n} clip(s) changed.{skipped}", a.from_bar, a.from_bar + a.bars - 1.0).into())
            }
            "delete_clips" => {
                let a: ManyArgs = args(v)?;
                for c in &a.clips { let i = self.clip_at(c)?; self.guard(self.track_at(&self.clips[i].track)?, by)?; self.clips.remove(i); }
                Ok(format!("Deleted {} clips.", a.clips.len()).into())
            }
            "move_clips" => {
                let a: ManyArgs = args(v)?;
                let list = a.clips.iter().map(|c| self.clip_at(c)).collect::<Res<Vec<_>>>()?;
                let first = list.iter().map(|i| self.clips[*i].start).fold(f64::MAX, f64::min);
                if list.is_empty() || !a.by.is_finite() || first + a.by > 1e5 { return Err("Those blocks cannot move there.".into()); }
                let (by_beats, mut new) = (a.by.max(-first), vec![]);
                for i in list {
                    let from = self.track_at(&self.clips[i].track)?;
                    let to = usize::try_from(from as i64 + a.rows as i64).ok().filter(|t| *t < self.tracks.len()).ok_or("There is no track there.")?;
                    self.guard(from, by)?; self.guard(to, by)?;
                    if self.tracks[from].drums() != self.tracks[to].drums() { return Err("Drum blocks and pitched blocks cannot trade places.".into()); }
                    let mut c = self.clips[i].clone();
                    c.start = round(c.start + by_beats); c.track = self.tracks[to].id.clone();
                    if a.copy { c.id = self.id("c"); new.push(c.id.clone()); self.clips.push(c); } else { self.clips[i] = c; }
                }
                Ok(Done { text: format!("{} {} clip(s).", if a.copy { "Copied" } else { "Moved" }, a.clips.len()), id: if new.len() == 1 { new.pop() } else { None } })
            }
            "paste_clips" => {
                let a: PasteArgs = args(v)?;
                let at = self.place(0.0, None, Some(a.at))?;
                if a.cutting.clips.is_empty() || a.cutting.clips.iter().any(|c| !(c.length > 0.0 && c.loop_len > 0.0 && c.start >= 0.0)) { return Err("There is nothing to paste.".into()); }
                let mut tracks: Vec<&str> = a.cutting.clips.iter().map(|c| c.track.as_str()).collect();
                tracks.sort(); tracks.dedup();
                for t in &tracks { self.track_at(t).map_err(|_| "The track these came from is gone.")?; if let Some(len) = a.clear { self.clear(t, at, round(at + len)); } }
                let count = a.cutting.clips.len();
                for c in &a.cutting.clips { let id = self.id("c"); self.clips.push(Clip { id, start: round(at + c.start), notes: clean(&c.notes)?, takes: vec![], take: 0, by, ..c.clone() }); }
                for (t, c) in a.cutting.curves { let i = self.track_at(&t)?; if c.points.len() > 1 { add_curve(&mut self.tracks[i].curves, Curve { set: c.set, points: c.points.iter().map(|p| (round(p.0 + at), p.1)).collect() }); } }
                Ok(format!("Pasted {count} clip(s) at bar {}.", self.at(at)).into())
            }
            "automate" => {
                let a: AutomateArgs = args(v)?;
                let points = match a.points {
                    Points::List(l) => l,
                    Points::Text(t) => t.split([';', '\n']).map(str::trim).filter(|x| !x.is_empty()).map(|x| {
                        let mut w = x.split_whitespace().map(|n| n.parse::<f64>().ok());
                        match (w.next().flatten(), w.next().flatten(), w.next()) { (Some(b), Some(v), None) => Ok((b, v)), _ => Err(format!("Can't read the point \"{x}\". Write: bar value; bar value, for example \"25 -12; 33 0\".")) }
                    }).collect::<Res<_>>()?,
                };
                let master = a.track.eq_ignore_ascii_case("master");
                let group = if master || self.track_at(&a.track).is_ok() { None } else { self.group_at(&a.track).ok() };
                if (master || group.is_some()) && matches!(a.setting, Knob::Reverb | Knob::Delay) { return Err("The master and groups can change volume, pan, low_cut and high_cut.".into()); }
                let (name, curves) = if master { ("the whole mix".to_string(), &mut self.master.curves) } else if let Some(g) = group { self.guard_group(g, by)?; let g = &mut self.groups[g]; (format!("the group \"{}\"", g.name), &mut g.bus.curves) } else { let i = self.track_at(&a.track)?; self.guard(i, by)?; let t = &mut self.tracks[i]; (format!("\"{}\"", t.name), &mut t.curves) };
                let set = a.setting.name();
                if points.is_empty() { curves.retain(|c| c.set != a.setting); return Ok(format!("Removed the {set} changes on {name}.").into()); }
                let (lo, hi) = a.setting.range();
                if points.len() < 2 || points.len() > 500 || points.iter().any(|p| !(p.0 >= 1.0 && p.0 < 1e4 && p.1.is_finite())) { return Err("Give at least two points, each a bar (from 1) and a value.".into()); }
                if let Some(p) = points.iter().find(|p| !(lo..=hi).contains(&p.1)) { return Err(format!("{} is out of range: {set} goes from {lo} to {hi}.", p.1)); }
                if points.windows(2).any(|w| w[1].0 < w[0].0) { return Err("Put the points in order of time.".into()); }
                let text = format!("{set} on {name} now goes {} from bar {} to {}.", points.iter().map(|p| p.1.to_string()).collect::<Vec<_>>().join(" to "), points[0].0, points[points.len() - 1].0);
                let mut points: Vec<(f64, f64)> = points.iter().map(|p| (round((p.0 - 1.0) * bar), p.1)).collect();
                // Two points in one place are a jump; keep them a hair apart so there is always a line to follow.
                for i in 1..points.len() { if points[i].0 <= points[i - 1].0 { points[i].0 = round(points[i - 1].0 + 0.001); } }
                add_curve(curves, Curve { set: a.setting, points });
                Ok(text.into())
            }
            "set_tempo" => {
                let a: TempoArgs = args(v)?;
                let mut t = a.changes.into_iter().map(|c| {
                    if !(c.bar >= 1.0 && c.bar < 1e4 && (30.0..=260.0).contains(&c.bpm)) { return Err("Each change needs a bar (from 1) and a bpm from 30 to 260.".to_string()); }
                    Ok(TempoChange { at: round((c.bar - 1.0) * bar), bpm: c.bpm, gradual: c.gradual })
                }).collect::<Res<Vec<_>>>()?;
                t.sort_by(|a, b| a.at.total_cmp(&b.at));
                if t.windows(2).any(|w| w[1].at - w[0].at < 0.01) { return Err("Two tempo changes are in the same place.".into()); }
                self.tempo = t;
                Ok(if self.tempo.is_empty() { format!("Steady tempo, {} BPM.", self.bpm) } else { format!("Set {} tempo change(s).", self.tempo.len()) }.into())
            }
            "batch" => {
                let a: BatchArgs = args(v)?;
                if a.steps.is_empty() { return Err("Give at least one step.".into()); }
                let mut out = vec![];
                for (i, s) in a.steps.iter().enumerate() {
                    if !EDITS.contains(&s.tool.as_str()) { return Err(format!("Step {}: \"{}\" cannot be part of a batch. Nothing was changed. Use: {}.", i + 1, s.tool, EDITS.join(", "))); }
                    let empty = serde_json::json!({});
                    let d = self.apply(&s.tool, if s.args.is_null() { &empty } else { &s.args }, by).map_err(|e| format!("Step {} ({}): {e} Nothing was changed.", i + 1, s.tool))?;
                    out.push(d.text);
                }
                Ok(out.join("\n").into())
            }
            _ => Err(format!("Unknown command \"{name}\".")),
        }
    }

    /// Empties a stretch of one track, keeping whatever sticks out on either side.
    fn clear(&mut self, track: &str, from: f64, to: f64) -> usize {
        let inside = |c: &Clip| c.track == track && c.start < to - EPS && c.start + c.length > from + EPS;
        let busy: Vec<Clip> = self.clips.iter().filter(|c| inside(c)).cloned().collect();
        self.clips.retain(|c| !inside(c));
        for c in &busy {
            if c.start < from - EPS { self.clips.push(c.part(c.start, from, c.id.clone())); }
            if c.start + c.length > to + EPS { let id = if c.start < from - EPS { self.id("c") } else { c.id.clone() }; self.clips.push(c.part(to, c.start + c.length, id)); }
        }
        busy.len()
    }
    /// The named tracks, or else every track this author may change, with a note about any left out.
    fn these(&self, tracks: Option<&[String]>, by: By) -> Res<(Vec<usize>, String)> {
        if let Some(t) = tracks { return Ok((t.iter().map(|t| { let i = self.track_at(t)?; self.guard(i, by)?; Ok(i) }).collect::<Res<_>>()?, String::new())); }
        let (free, locked): (Vec<usize>, Vec<usize>) = (0..self.tracks.len()).partition(|i| self.guard(*i, by).is_ok());
        Ok((free, if locked.is_empty() { String::new() } else { format!(" Left out, locked by the user: {}.", locked.iter().map(|i| self.tracks[*i].name.as_str()).collect::<Vec<_>>().join(", ")) }))
    }
    /// What lies between two beats on some tracks, ready to paste elsewhere.
    pub fn cutting(&self, tracks: &[String], from: f64, to: f64) -> Cutting {
        let on = |t: &str| tracks.iter().any(|x| x == t);
        let clips = self.clips.iter().filter(|c| on(&c.track) && c.start < to - EPS && c.start + c.length > from + EPS).map(|c| {
            let whole = c.start >= from - EPS && c.start + c.length <= to + EPS;
            let mut n = if whole { Clip { takes: vec![], take: 0, ..c.clone() } } else { c.part(c.start.max(from), (c.start + c.length).min(to), c.id.clone()) };
            n.start = round(n.start - from);
            n
        }).collect();
        let curves = self.tracks.iter().filter(|t| on(&t.id)).flat_map(|t| t.curves.iter().filter_map(|c| Some((t.id.clone(), c.part(from, to, 0.0)?)))).collect();
        Cutting { clips, curves }
    }

    fn edit_notes(&mut self, a: EditArgs, by: By) -> Res<Done> {
        let (bar, beat) = (self.bar(), 4.0 / self.time_sig.1 as f64);
        let pitch = |t: &Option<String>| t.as_ref().map(|t| parse_pitch(t).ok_or_else(|| format!("Unknown pitch \"{t}\". Use names like C4 or F#3."))).transpose();
        let (low, high) = (pitch(&a.low)?.unwrap_or(0), pitch(&a.high)?.unwrap_or(127));
        let hits = a.drums.as_ref().map(|d| d.iter().map(|n| drum_pitch(&n.to_lowercase()).ok_or_else(|| format!("Unknown drum \"{n}\". Use: {}.", DRUMS.iter().map(|d| d.0).collect::<Vec<_>>().join(", ")))).collect::<Res<Vec<_>>>()).transpose()?;
        if [a.velocity, a.velocity_scale, a.length, a.length_scale, a.shift, a.humanize].iter().all(Option::is_none) && a.transpose.is_none() && [a.slide_in, a.slide_out, a.vib].iter().all(Option::is_none) && a.plain != Some(true) && a.delete != Some(true) {
            return Err("Say what to change: velocity, velocity_scale, transpose, length, length_scale, shift, humanize, in, out, vib, plain or delete.".into());
        }
        if a.length.is_some_and(|l| !(l > 0.0 && l < 1e4)) || a.length_scale.is_some_and(|l| !(l > 0.0 && l < 1e3)) { return Err("Lengths must be more than 0.".into()); }
        let (from, to) = match (a.from_bar, a.bars) { (None, None) => (f64::MIN, f64::MAX), (f, n) => { let f = f.unwrap_or(1.0); if !(f >= 1.0 && n.is_none_or(|n| n > 0.0)) { return Err("Bars count from 1.".into()); } ((f - 1.0) * bar, n.map_or(f64::MAX, |n| (f - 1.0 + n) * bar)) } };
        let only = a.clip.as_deref().map(|c| self.clip_at(c)).transpose()?;
        let named: Option<Vec<String>> = match (a.tracks, a.track) { (Some(mut t), one) => { t.extend(one); Some(t) } (None, Some(t)) => Some(vec![t]), _ => only.map(|c| vec![self.clips[c].track.clone()]) };
        let (list, skipped) = self.these(named.as_deref(), by)?;
        let near = |x: f64, step: f64| { let r = x.rem_euclid(step); r.min(step - r) < 0.08 }; // played notes sit a hair early or late
        let fits = |n: &Note| {
            let at = n.s;
            at >= from - 0.02 && at < to - 0.02 && (low..=high).contains(&n.p) && hits.as_ref().is_none_or(|h| h.contains(&n.p))
                && a.min_length.is_none_or(|l| n.d >= l - 0.001) && a.max_length.is_none_or(|l| n.d <= l + 0.001) && a.min_velocity.is_none_or(|v| n.v as f64 >= v) && a.max_velocity.is_none_or(|v| n.v as f64 <= v)
                && match a.position { None => true, Some(Place::BarStart) => near(at, bar), Some(Place::OnBeat) => near(at, beat), Some(Place::And) => near(at - beat / 2.0, beat), Some(Place::OffBeat) => !near(at, beat) }
        };
        let (mut said, mut total, mut left) = (vec![], 0, 0);
        for i in list {
            let (id, name, drums) = (self.tracks[i].id.clone(), self.tracks[i].name.clone(), self.tracks[i].drums());
            if drums && a.transpose.is_some() { if named.is_some() { return Err(format!("\"{name}\" is a drum track, which cannot be transposed.")); } continue; }
            let mut count = 0;
            for (_, c) in self.clips.iter_mut().enumerate().filter(|(k, c)| c.track == id && only.is_none_or(|o| o == *k)) {
                // What each written note sounds like, every time it comes round.
                let heard = |c: &Clip, n: &Note| -> Vec<bool> { Clip { notes: vec![*n], takes: vec![], ..c.clone() }.sounding().iter().map(|s| fits(&Note { d: n.d.max(s.d), ..*s })).collect() };
                let mut hit: Vec<Vec<bool>> = c.notes.iter().map(|n| heard(c, n)).collect();
                if hit.iter().any(|h| h.contains(&true) && h.contains(&false)) { c.unroll(); hit = c.notes.iter().map(|n| heard(c, n)).collect(); }
                let hit: Vec<bool> = hit.iter().map(|h| h.contains(&true)).collect();
                let n = hit.iter().filter(|h| **h).count();
                left += hit.len() - n;
                if n == 0 { continue; }
                count += n;
                if a.delete == Some(true) { let mut h = hit.iter(); c.notes.retain(|_| !h.next().unwrap()); continue; }
                let room = c.loop_len;
                let mut picked: Vec<Note> = c.notes.iter().zip(&hit).filter(|x| *x.1).map(|x| *x.0).collect();
                for n in &mut picked {
                    if let Some(t) = a.transpose { n.p = u8::try_from(n.p as i32 + t).ok().filter(|p| *p < 128).ok_or("That moves some notes off the keyboard.")?; }
                    n.v = (n.v as f64 * a.velocity_scale.unwrap_or(1.0) + a.velocity.unwrap_or(0.0)).round().clamp(1.0, 127.0) as u8;
                    n.d = round((a.length.unwrap_or(n.d) * a.length_scale.unwrap_or(1.0)).clamp(0.02, (room - n.s).max(0.02)));
                    if a.plain == Some(true) { n.x = None; }
                    let mut x = n.x.unwrap_or_default();
                    if let Some(v) = a.slide_in { x.from = v; } if let Some(v) = a.slide_out { x.to = v; } if let Some(v) = a.vib { x.vib = Some(v); }
                    n.x = x.clean();
                }
                if let Some(h) = a.humanize { humanize(&mut picked, h); }
                for n in &mut picked { n.s = round((n.s + a.shift.unwrap_or(0.0)).clamp(0.0, (room - 0.02).max(0.0))); }
                let mut p = picked.into_iter();
                for (n, _) in c.notes.iter_mut().zip(&hit).filter(|x| *x.1) { *n = p.next().unwrap(); }
            }
            if count > 0 { total += count; said.push(format!("{count} on \"{name}\"")); }
        }
        if total == 0 { return Err(format!("No notes match that, so nothing changed.{skipped}")); }
        Ok(format!("{} {total} note(s): {}. {left} other(s) in the same place were left alone.{skipped}", if a.delete == Some(true) { "Deleted" } else { "Changed" }, said.join(", ")).into())
    }

    fn copy_section(&mut self, a: CopyArgs, by: By) -> Res<Done> {
        let bar = self.bar();
        let (times, up) = (a.times.unwrap_or(1), a.transpose.unwrap_or(0));
        if !(a.from_bar >= 1.0 && a.to_bar >= 1.0 && a.bars > 0.0 && a.bars <= 1000.0 && (1..=64).contains(&times)) { return Err("Give from_bar and to_bar (from 1), and bars.".into()); }
        let (from, len, to) = (round((a.from_bar - 1.0) * bar), round(a.bars * bar), round((a.to_bar - 1.0) * bar));
        let (end, last) = (round(from + len), round(to + len * times as f64));
        if to < end - EPS && last > from + EPS { return Err("The copy would land on the bars it is copied from.".into()); }
        let named = a.tracks.is_some();
        let list = match a.tracks { Some(t) => t.iter().map(|t| self.track_at(t)).collect::<Res<Vec<_>>>()?, None => (0..self.tracks.len()).collect() };
        let (mut copied, mut skipped) = (0, vec![]);
        for i in list {
            let (id, name, drums) = (self.tracks[i].id.clone(), self.tracks[i].name.clone(), self.tracks[i].drums());
            let source: Vec<Clip> = self.clips.iter().filter(|c| c.track == id && c.start < end - EPS && c.start + c.length > from + EPS).cloned().collect();
            let curves: Vec<Curve> = self.tracks[i].curves.iter().filter_map(|c| c.part(from, end, 0.0)).collect();
            if source.is_empty() && curves.is_empty() { continue; }
            if let Err(e) = self.guard(i, by) { if named { return Err(e); } skipped.push(name); continue; }
            let busy: Vec<Clip> = self.clips.iter().filter(|c| c.track == id && c.start < last - EPS && c.start + c.length > to + EPS).cloned().collect();
            if !busy.is_empty() {
                if a.replace != Some(true) { return Err(format!("\"{name}\" already has clips in bars {}-{} ({}). Pass replace=true to replace what is there, or copy somewhere else.", self.at(to), self.at(last) - 1.0, busy.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(", "))); }
                self.clear(&id, to, last);
            }
            for k in 0..times {
                let shift = to + len * k as f64 - from;
                for c in &source {
                    let whole = c.start >= from - EPS && c.start + c.length <= end + EPS;
                    let nid = self.id("c");
                    let mut n = if whole { Clip { id: nid, takes: vec![], take: 0, ..c.clone() } } else { c.part(c.start.max(from), (c.start + c.length).min(end), nid) };
                    n.start = round(n.start + shift); n.by = by;
                    if !drums && up != 0 { for x in &mut n.notes { x.p = u8::try_from(x.p as i32 + up).ok().filter(|p| *p < 128).ok_or(format!("Moving \"{name}\" by {up} takes some notes off the keyboard."))?; } }
                    self.clips.push(n); copied += 1;
                }
                for c in &curves { let c = Curve { set: c.set, points: c.points.iter().map(|p| (round(p.0 + from + shift), p.1)).collect() }; add_curve(&mut self.tracks[i].curves, c); }
            }
        }
        if copied == 0 { return Err(format!("There is nothing to copy in bars {}-{}.", a.from_bar, a.from_bar + a.bars - 1.0)); }
        let said: Done = format!("Copied {copied} clip(s) to bars {}-{}{}.{}", self.at(to), self.at(last) - 1.0, if up != 0 { format!(", {up:+} semitones") } else { String::new() }, if skipped.is_empty() { String::new() } else { format!(" Left out, locked by the user: {}.", skipped.join(", ")) }).into();
        // Name the new part, in its new key, unless it already has a marker.
        if !self.sections.iter().any(|s| s.start < last - EPS && s.start + s.length > to + EPS) {
            let inside: Vec<Section> = self.sections.iter().filter(|s| s.start > from - EPS && s.start + s.length < end + EPS).cloned().collect();
            if inside.len() > 1 && a.name.is_none() {
                // Several parts were copied, so each copy gets its own marker.
                for k in 0..times { for s in &inside {
                    let key = parse_key(self.key_at(s.start)).map(|k| k.up(up).name).filter(|k| *k != self.key).unwrap_or_default();
                    self.sections.push(Section { name: s.name.clone(), start: round(s.start - from + to + len * k as f64), length: s.length, key });
                } }
                self.sections.sort_by(|a, b| a.start.total_cmp(&b.start));
                return Ok(said);
            }
            let old = self.sections.iter().find(|s| (s.start - from).abs() < EPS).map(|s| s.name.clone());
            let key = parse_key(self.key_at(from)).map(|k| k.up(up).name).filter(|k| *k != self.key).unwrap_or_default();
            if let Some(name) = a.name.map(|n| cut(&n, 30)).or(old) { self.sections.push(Section { name, start: to, length: round(last - to), key }); self.sections.sort_by(|a, b| a.start.total_cmp(&b.start)); }
        }
        Ok(said)
    }

    pub fn import(&mut self, file: crate::midi::File) -> Res<Done> {
        let mut s = self.clone();
        if s.clips.is_empty() {
            set(&mut s.bpm, file.bpm, 30.0, 260.0);
            s.tempo = file.tempo.iter().map(|t| TempoChange { at: round(t.0), bpm: t.1.clamp(30.0, 260.0), gradual: false }).collect();
            if let Some(t) = file.time_sig.filter(|t| (1..=16).contains(&t.0) && [2, 4, 8, 16].contains(&t.1)) { s.time_sig = t; }
        }
        let (bar, count) = (s.bar(), file.tracks.len());
        for t in file.tracks {
            let id = s.run("add_track", &serde_json::json!({ "instrument": t.instrument, "name": t.name }), By::User)?.id.unwrap();
            let notes = clean(&t.notes)?;
            let first = (notes.iter().map(|n| n.s).fold(f64::MAX, f64::min) / bar).floor() * bar;
            let last = notes.iter().map(|n| n.s + n.d).fold(0.0, f64::max);
            let len = (((last - first - 0.02) / bar).ceil() * bar).max(bar);
            let cid = s.id("c");
            s.clips.push(Clip { id: cid, track: id, name: t.name, start: round(first), length: round(len), loop_len: round(len), notes: notes.into_iter().map(|n| Note { s: round(n.s - first), ..n }).collect(), by: By::User, takes: vec![], take: 0 });
        }
        *self = s;
        Ok(format!("Imported {count} track(s).").into())
    }

    /// The song as the AI reads it.
    pub fn describe(&self, only: Option<&str>) -> Res<String> {
        if let Some(id) = only {
            let c = &self.clips[self.clip_at(id)?];
            return Ok(format!("{} notes: {}", c.id, notes_to_text(&c.notes, self.tracks[self.track_at(&c.track)?].drums())));
        }
        let (bar, mut o) = (self.bar(), String::new());
        let _ = writeln!(o, "\"{}\" | {} BPM | {}/{} ({bar} beats per bar) | key: {} | {} bars long", self.title, self.bpm, self.time_sig.0, self.time_sig.1, if self.key.is_empty() { "not set" } else { &self.key }, round(self.end() / bar));
        let _ = writeln!(o, "Loop: {}, bars {}-{}", if self.looping.on { "on" } else { "off" }, self.at(self.looping.start), self.at(self.looping.end) - 1.0);
        if !self.sections.is_empty() { let _ = writeln!(o, "Sections: {}", self.sections.iter().map(|s| format!("{} (bar {}, {} bars)", s.name, self.at(s.start), round(s.length / bar)) + &if s.key.is_empty() { String::new() } else { format!(" in {}", s.key) }).collect::<Vec<_>>().join(", ")); }
        if !self.tempo.is_empty() { let _ = writeln!(o, "Tempo changes: {}", self.tempo.iter().map(|t| format!("{} BPM {} bar {}", t.bpm, if t.gradual { "reached gradually by" } else { "from" }, self.at(t.at))).collect::<Vec<_>>().join(", ")); }
        let lines = |curves: &[Curve]| curves.iter().map(|c| format!("  {} changes over time (bar value): {}\n", c.set.name(), c.points.iter().map(|p| format!("{} {}", self.at(p.0), round(p.1))).collect::<Vec<_>>().join("; "))).collect::<String>();
        let side = |pan: f64| if pan == 0.0 { String::new() } else { format!("pan {pan}, ") };
        if !self.master.curves.is_empty() || self.master.pan != 0.0 || self.master.volume != 0.0 { let _ = write!(o, "Master: {}{} dB\n{}", side(self.master.pan), self.master.volume, lines(&self.master.curves)); }
        if self.tracks.is_empty() { o.push_str("No tracks yet.\n"); }
        let shape = |eq: &Eq, comp: &Comp| {
            let mut o = format!("EQ low {}/mid {}@{}Hz/high {}", eq.low, eq.mid, eq.mid_freq, eq.high);
            if eq.low_cut > 20.0 { let _ = write!(o, ", low cut {}Hz", eq.low_cut); }
            if eq.high_cut < 20000.0 { let _ = write!(o, ", high cut {}Hz", eq.high_cut); }
            if !eq.on { o.push_str(" (EQ off)"); }
            if comp.on { let _ = write!(o, ", comp {}dB {}:1", comp.threshold, comp.ratio); }
            o
        };
        let mut inside = None;
        for t in &self.tracks {
            if t.group != inside && let Some(g) = self.group(t) {
                let _ = writeln!(o, "\nGroup {} \"{}\" of {}: {} dB, {}{}{}{}", g.id, g.name, self.tracks.iter().filter(|x| x.group == t.group).map(|x| x.id.as_str()).collect::<Vec<_>>().join(", "), g.bus.volume, side(g.bus.pan), shape(&g.bus.eq, &g.bus.comp), if g.mute { ", MUTED" } else { "" }, if g.solo { ", SOLO" } else { "" });
                o.push_str(&lines(&g.bus.curves));
            }
            inside = t.group.clone();
            let drums = t.drums();
            let _ = write!(o, "\nTrack {} \"{}\" {}, {} dB, pan {}, reverb {}, delay {}, {}", t.id, t.name, t.instrument, t.volume, t.pan, t.reverb, t.delay, shape(&t.eq, &t.comp));
            if let Some(g) = &t.group { let _ = write!(o, ", in group {g}"); }
            for (on, label) in [(t.mute, "MUTED"), (t.solo, "SOLO"), (t.locked, "LOCKED by the user")] { if on { let _ = write!(o, ", {label}"); } }
            o.push('\n');
            if let Some(r) = &t.recipe { let _ = writeln!(o, "  Its sound: {}", r.text()); }
            o.push_str(&lines(&t.curves));
            let mut clips: Vec<&Clip> = self.clips.iter().filter(|c| c.track == t.id).collect();
            clips.sort_by(|a, b| a.start.total_cmp(&b.start));
            for c in clips {
                let reps = round(c.length / c.loop_len);
                let key = (!drums && c.by == By::User).then(|| { let mut o: Vec<_> = c.notes.iter().collect(); o.sort_by(|a, b| a.s.total_cmp(&b.s).then(b.p.cmp(&a.p))); detect_key(o.iter().map(|n| (n.p, n.d))) }).flatten();
                let _ = writeln!(o, "  Clip {} \"{}\" bar {}, {} bars{}, by {}{}", c.id, c.name, self.at(c.start), round(c.loop_len / bar), if reps != 1.0 { format!(" x{reps}") } else { String::new() },
                    if c.by == By::Ai { "an agent" } else { "the user" }, key.map_or(String::new(), |k| format!(", sounds like {}", k.name)));
                let text = notes_to_text(&c.notes, drums);
                let end = if text.len() > 6000 { text[..6000].rfind(';').unwrap_or(6000) } else { text.len() };
                let _ = writeln!(o, "    {}{}", &text[..end], if end < text.len() { format!(" ... ({} notes in all; read the rest with get_song clip={})", c.notes.len(), c.id) } else { String::new() });
            }
        }
        Ok(o)
    }

    /// A proof-read for an AI that cannot hear: things that usually sound wrong.
    pub fn check(&self) -> String {
        let bar = self.bar();
        // Played notes sit a hair early or late; name the beat they belong to.
        let place = |b: f64| { let b = if (b * 4.0 - (b * 4.0).round()).abs() < 0.2 { (b * 4.0).round() / 4.0 } else { b }; format!("bar {} beat {}", ((b + EPS) / bar).floor() + 1.0, ((b % bar + 1.0) * 100.0).round() / 100.0) };
        let tracks: Vec<(&Track, Vec<Note>)> = self.tracks.iter().filter(|t| !self.muted(t) && !t.drums()).map(|t| (t, self.track_notes(&t.id))).collect();
        let mut issues = vec![];
        for (t, notes) in &tracks {
            if notes.is_empty() { issues.push(format!("\"{}\" has no notes.", t.name)); continue; }
            let (lo, hi) = t.range();
            let outside: Vec<_> = notes.iter().filter(|n| n.p < lo || n.p > hi).collect();
            if let Some(f) = outside.first() { issues.push(format!("\"{}\": {} note(s) outside the instrument's natural range {}-{}, first at {}.", t.name, outside.len(), pitch_name(lo), pitch_name(hi), place(f.s))); }
            // Each section is judged by its own key.
            let mut keys: Vec<(&str, Vec<&Note>)> = vec![];
            for n in notes { let k = self.key_at(n.s); match keys.iter_mut().find(|x| x.0 == k) { Some(x) => x.1.push(n), None => keys.push((k, vec![n])) } }
            for (k, notes) in keys {
                let Some(k) = parse_key(k) else { continue };
                let off: Vec<_> = notes.iter().filter(|n| !k.contains(n.p) && !(k.minor && (n.p + 13 - k.root) % 12 == 0)).collect(); // minor keys borrow the raised seventh all the time
                let Some(f) = off.first() else { continue };
                let mut names: Vec<_> = off.iter().map(|n| pitch_name(n.p)).collect(); names.sort(); names.dedup(); names.truncate(6);
                issues.push(format!("\"{}\": {} of {} notes outside {} ({}), first at {}. Fine if intended.", t.name, off.len(), notes.len(), k.name, names.join(", "), place(f.s)));
            }
            let muddy: Vec<_> = notes.windows(2).filter(|w| w[0].p < 48 && (w[1].s - w[0].s).abs() < 0.01 && w[1].p > w[0].p && w[1].p - w[0].p < 5).collect();
            if let Some(f) = muddy.first() { issues.push(format!("\"{}\": {} tight interval(s) in the low register, which sound muddy, first at {}.", t.name, muddy.len(), place(f[0].s))); }
        }
        let mut clashes = vec![];
        for i in 0..tracks.len() { for j in i + 1..tracks.len() {
            let (a, b) = (&tracks[i], &tracks[j]);
            let longest = b.1.iter().map(|n| n.d).fold(0.0, f64::max);
            for x in &a.1 {
                let from = b.1.partition_point(|n| n.s < x.s - longest);
                for y in b.1[from..].iter().take_while(|n| n.s < x.s + x.d) {
                    let together = (x.s + x.d).min(y.s + y.d) - x.s.max(y.s);
                    if together >= 0.5 && [1, 13].contains(&x.p.abs_diff(y.p)) { clashes.push((x.s.max(y.s), format!("{} ({}) against {} ({})", pitch_name(x.p), a.0.name, pitch_name(y.p), b.0.name))); }
                }
            }
        } }
        clashes.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !clashes.is_empty() { issues.push(format!("{} semitone clash(es) held half a beat or longer: {}.", clashes.len(), clashes.iter().take(6).map(|c| format!("{} {}", place(c.0), c.1)).collect::<Vec<_>>().join("; "))); }
        if issues.is_empty() { "No problems found.".into() } else { issues.iter().map(|x| format!("- {x}")).collect::<Vec<_>>().join("\n") }
    }
}

fn is_color(c: &str) -> bool { c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit()) }
fn settings(t: &mut Track, a: TrackArgs) {
    if let Some(n) = a.name.map(|n| cut(&n, 60)).filter(|n| !n.is_empty()) { t.name = n; }
    set(&mut t.volume, a.volume, -60.0, 6.0); set(&mut t.pan, a.pan, -1.0, 1.0); set(&mut t.reverb, a.reverb, 0.0, 1.0); set(&mut t.delay, a.delay, 0.0, 1.0);
    t.mute = a.mute.unwrap_or(t.mute); t.solo = a.solo.unwrap_or(t.solo);
    if let Some(c) = a.color.filter(|c| is_color(c)) { t.color = c; }
    set_eq(&mut t.eq, a.eq); set_comp(&mut t.comp, a.comp);
}
