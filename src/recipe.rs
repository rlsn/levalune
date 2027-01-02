//! Layered instruments: a few sounds that play as one, with wobble, grit and hiss of their own.
//! A track carries its recipe inside the song, so it sounds the same wherever the song is opened.
use crate::fonts;
use crate::history::write;
use crate::instruments::{self, DRUMS, Instrument, drum_pitch};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, RwLock};

pub const LAYERS: usize = 4;
/// A drum kit may have more, since each of its layers can be a drum of its own.
pub const KIT_LAYERS: usize = 12;
/// The most steps an arpeggio or a word of vowels has.
pub const STEPS: usize = 8;
/// What a track with a recipe of its own has for an instrument id.
pub const CUSTOM: &str = "custom";
/// Starts the id of an instrument the user has saved.
pub const MINE: &str = "my:";

/// A synthesizer voice made from scratch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Synth {
    pub saws: u8, pub spread: f64, pub saw: f64, pub square: f64, pub sine: f64, pub sub: f64, pub decay: f64, pub sustain: f64,
    pub cutoff: f64, pub sweep: f64, pub fall: f64, pub resonance: f64, pub vibrato: f64, pub drift: f64, pub drive: f64,
    /// How much of each cycle the square spends high: 0.5 is hollow, less is thin and nasal.
    pub width: f64, pub noise: f64,
    /// A second wave bends the sine `fm_ratio` times for every cycle of it, which makes bells and growls. It wears off in `fm_fall` seconds, or never at 0.
    pub fm: f64, pub fm_ratio: f64, pub fm_fall: f64,
    /// Semitones above the note where the pitch starts, and the seconds it takes to get there.
    pub drop: f64, pub drop_time: f64,
    /// A movement that repeats: octaves of filter and share of loudness. Negative ones start closed. `lfo_beats` keeps time with the song and wins over `lfo_hz`.
    pub lfo_filter: f64, pub lfo_volume: f64, pub lfo_hz: f64, pub lfo_beats: f64,
    /// Vowels from a, e, i, o and u, one after the other in each turn of the repeating movement.
    pub vowel: String,
    /// Semitones one key runs through over and over, as old game machines did to fake chords.
    pub arp: Vec<i32>, pub arp_hz: f64,
}
impl Default for Synth { fn default() -> Self { Synth { saws: 1, spread: 10.0, saw: 1.0, square: 0.0, sine: 0.0, sub: 0.0, decay: 0.3, sustain: 0.8, cutoff: 4000.0, sweep: 0.0, fall: 0.2, resonance: 0.1, vibrato: 0.0, drift: 0.0, drive: 0.0,
    width: 0.5, noise: 0.0, fm: 0.0, fm_ratio: 2.0, fm_fall: 0.5, drop: 0.0, drop_time: 0.05, lfo_filter: 0.0, lfo_volume: 0.0, lfo_hz: 4.0, lfo_beats: 0.0, vowel: String::new(), arp: vec![], arp_hz: 30.0 } } }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layer {
    /// A built-in or recorded instrument; empty when `synth` makes the sound.
    pub sound: String, #[serde(skip_serializing_if = "Option::is_none")] pub synth: Option<Synth>,
    pub volume: f64, pub pan: f64,
    /// Semitones; fractions detune.
    pub transpose: f64,
    #[serde(skip_serializing_if = "Option::is_none")] pub attack: Option<f64>, #[serde(skip_serializing_if = "Option::is_none")] pub release: Option<f64>,
    pub low_cut: f64, pub high_cut: f64,
    /// In a drum kit: the only drums this layer plays, or the ones it leaves to others.
    #[serde(skip_serializing_if = "Vec::is_empty")] pub drums: Vec<String>, #[serde(skip_serializing_if = "Vec::is_empty")] pub skip_drums: Vec<String>,
}
impl Default for Layer { fn default() -> Self { Layer { sound: String::new(), synth: None, volume: 0.0, pan: 0.0, transpose: 0.0, attack: None, release: None, low_cut: 20.0, high_cut: 20000.0, drums: vec![], skip_drums: vec![] } } }
impl Layer {
    /// The drums it plays, one bit for each key of the drum map.
    pub fn keys(&self) -> u128 {
        let bits = |l: &[String]| l.iter().filter_map(|d| drum_pitch(d)).fold(0u128, |m, p| m | 1 << p);
        if !self.drums.is_empty() { bits(&self.drums) } else { !bits(&self.skip_drums) }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipe {
    pub name: String, pub drums: bool, pub layers: Vec<Layer>, pub volume: f64, pub wobble: f64, pub drive: f64,
    /// An electric guitar's amplifier and speaker.
    pub amp: f64, pub crush: f64, pub noise: f64, pub chorus: f64,
    pub low_cut: f64, pub high_cut: f64,
    /// One note at a time: a new note cuts off the one before.
    pub mono: bool,
}
impl Default for Recipe { fn default() -> Self { Recipe { name: String::new(), drums: false, layers: vec![], volume: 0.0, wobble: 0.0, drive: 0.0, amp: 0.0, crush: 0.0, noise: 0.0, chorus: 0.0, low_cut: 20.0, high_cut: 20000.0, mono: false } } }

/// Settings an agent may give. Anything else is a slip worth telling it about.
fn only(v: &Value, what: &str, known: Value) -> Result<(), String> {
    let (Some(v), Some(known)) = (v.as_object(), known.as_object()) else { return Err(format!("Each {what} is an object of settings.")) };
    match v.keys().find(|k| !known.contains_key(*k)) { Some(k) => Err(format!("A {what} has no setting \"{k}\". It has: {}.", known.keys().cloned().collect::<Vec<_>>().join(", "))), None => Ok(()) }
}
pub fn layer(v: &Value) -> Result<Layer, String> {
    only(v, "layer", json!(Layer { synth: Some(Synth::default()), attack: Some(0.0), release: Some(0.0), drums: vec![String::new()], skip_drums: vec![String::new()], ..Layer::default() }))?;
    if !v["synth"].is_null() { only(&v["synth"], "synth", json!(Synth::default()))?; }
    serde_json::from_value(v.clone()).map_err(|e| format!("That layer is not valid: {e}."))
}
/// Drops what is at its normal setting, so a recipe reads the way it would be written.
fn brief(v: Value, normal: &Value) -> Map<String, Value> { if let Value::Object(m) = v { m.into_iter().filter(|(k, x)| normal[k] != *x).collect() } else { Map::new() } }

/// A name that can also be a file's.
pub fn plain_name(s: &str) -> String { s.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '-' } else { c }).collect::<String>().trim().chars().take(40).collect::<String>().trim_end_matches([' ', '.']).into() }

impl Recipe {
    /// The sound of any instrument, as something to build on. An unknown one gives nothing.
    pub fn of(id: &str) -> Option<Recipe> {
        if let Some(r) = built_in(id).cloned().or_else(|| mine(id)) { return Some(r); }
        let i = instruments::instrument(id)?;
        Some(Recipe { name: i.label.into(), drums: i.drums, layers: vec![Layer { sound: i.id.into(), ..Layer::default() }], ..Recipe::default() })
    }
    /// Puts everything within reach, and says what makes no sense.
    pub fn clean(mut self) -> Result<Recipe, String> {
        let fit = |x: &mut f64, lo: f64, hi: f64| *x = (x.clamp(lo, hi) * 1e4).round() / 1e4;
        self.name = plain_name(&self.name);
        if self.name.is_empty() { self.name = "Custom sound".into(); }
        for l in &mut self.layers { if l.synth.is_none() { l.sound = instruments::find_instrument(&l.sound); } }
        // Synths can be drums too, which shows by what they stand beside or by the drums they are given.
        let kit = self.layers.iter().any(|l| !l.drums.is_empty() || !l.skip_drums.is_empty() || (l.synth.is_none() && instruments::is_drums(&l.sound)));
        let most = if kit { KIT_LAYERS } else { LAYERS };
        if self.layers.is_empty() || self.layers.len() > most { return Err(format!("{} has 1 to {most} layers.", if kit { "A drum kit" } else { "An instrument" })); }
        let mut kinds = vec![];
        for l in &mut self.layers {
            if !l.drums.is_empty() && !l.skip_drums.is_empty() { return Err("Give a layer either drums or skip_drums, not both.".into()); }
            for d in l.drums.iter_mut().chain(&mut l.skip_drums) {
                *d = d.trim().to_lowercase();
                if drum_pitch(d).is_none() { return Err(format!("There is no drum \"{d}\". Use {}.", DRUMS.iter().map(|d| d.0).collect::<Vec<_>>().join(", "))); }
            }
            if let Some(s) = &mut l.synth {
                if !l.sound.is_empty() { return Err("A layer plays either a sound or a synth, not both.".into()); }
                s.saws = s.saws.clamp(1, 7);
                for (x, hi) in [(&mut s.saw, 1.0), (&mut s.square, 1.0), (&mut s.sine, 1.0), (&mut s.sub, 1.0), (&mut s.sustain, 1.0), (&mut s.resonance, 1.0), (&mut s.drift, 1.0), (&mut s.drive, 1.0), (&mut s.vibrato, 100.0), (&mut s.spread, 60.0)] { fit(x, 0.0, hi); }
                fit(&mut s.decay, 0.01, 10.0); fit(&mut s.fall, 0.005, 10.0); fit(&mut s.cutoff, 40.0, 18000.0); fit(&mut s.sweep, -6.0, 6.0);
                for (x, lo, hi) in [(&mut s.width, 0.05, 0.5), (&mut s.noise, 0.0, 1.0), (&mut s.fm, 0.0, 1.0), (&mut s.fm_ratio, 0.25, 16.0), (&mut s.fm_fall, 0.0, 10.0), (&mut s.drop, -48.0, 60.0), (&mut s.drop_time, 0.003, 10.0), (&mut s.lfo_filter, -6.0, 6.0), (&mut s.lfo_volume, -1.0, 1.0), (&mut s.lfo_hz, 0.02, 30.0), (&mut s.lfo_beats, 0.0, 32.0), (&mut s.arp_hz, 1.0, 100.0)] { fit(x, lo, hi); }
                if s.saw + s.square + s.sine + s.sub + s.noise < 0.01 { return Err("That synth makes no sound: give it some saw, square, sine, sub or noise.".into()); }
                if s.fm > 0.0 && s.sine < 0.01 { return Err("fm bends the sine, so give the synth some sine as well.".into()); }
                s.vowel = s.vowel.trim().to_lowercase();
                if s.vowel.len() > STEPS || s.vowel.chars().any(|c| !"aeiou".contains(c)) { return Err(format!("vowel is 1 to {STEPS} of the letters a, e, i, o and u, such as \"a\" or \"oa\".")); }
                if s.arp.len() > STEPS { return Err(format!("An arp has at most {STEPS} steps.")); }
                for x in &mut s.arp { *x = (*x).clamp(-36, 36); }
                if kit {
                    if l.drums.is_empty() { return Err("In a drum kit, say which drums each synth layer plays, such as \"drums\": [\"kick\"].".into()); }
                    // A drum is struck and dies away; there is no key to hold.
                    s.sustain = 0.0;
                }
                kinds.push(kit);
            } else {
                if built_in(&l.sound).is_some() || l.sound.starts_with(MINE) { return Err(format!("\"{}\" has layers of its own, so it cannot be one. Start from it with \"from\", or use the sounds it is made of.", l.sound)); }
                let drums = match instruments::instrument(&l.sound) { Some(i) => i.drums, None if fonts::is_pack_id(&l.sound) => instruments::is_drums(&l.sound), None => return Err(instruments::unknown(&l.sound)) };
                kinds.push(drums);
            }
            fit(&mut l.volume, -60.0, 12.0); fit(&mut l.pan, -1.0, 1.0); fit(&mut l.transpose, -36.0, 36.0); fit(&mut l.low_cut, 20.0, 5000.0); fit(&mut l.high_cut, 100.0, 20000.0);
            if let Some(a) = &mut l.attack { fit(a, 0.0, 10.0); }
            if let Some(r) = &mut l.release { fit(r, 0.01, 10.0); }
        }
        if kinds.iter().any(|k| *k != kinds[0]) { return Err("Drum kits and pitched sounds cannot share one instrument. Put them on two tracks.".into()); }
        self.drums = kinds[0];
        for x in [&mut self.wobble, &mut self.drive, &mut self.amp, &mut self.crush, &mut self.noise, &mut self.chorus] { fit(x, 0.0, 1.0); }
        fit(&mut self.volume, -24.0, 24.0); fit(&mut self.low_cut, 20.0, 2000.0); fit(&mut self.high_cut, 200.0, 20000.0);
        Ok(self)
    }
    /// The recipe as an agent would write it.
    pub fn text(&self) -> String {
        let mut o = brief(json!(self), &json!(Recipe::default()));
        o.remove("drums"); // follows from the layers
        let layers: Vec<Value> = self.layers.iter().map(|l| {
            let mut m = brief(json!(l), &json!(Layer::default()));
            if let Some(s) = &l.synth { m.insert("synth".into(), brief(json!(s), &json!(Synth::default())).into()); }
            m.into()
        }).collect();
        o.insert("layers".into(), layers.into());
        Value::Object(o).to_string()
    }
    /// The instrument that stands for the whole stack: what it can reach, and what other programs should play instead.
    pub fn lead(&self) -> Option<&'static Instrument> { self.layers.first().filter(|l| l.synth.is_none()).map(|l| instruments::instrument_or_missing(&l.sound)) }
    pub fn range(&self) -> (u8, u8) {
        if self.drums { return (0, 127); }
        let (lo, hi) = self.lead().map_or((24, 108), |i| i.range);
        let by = self.layers.first().map_or(0, |l| l.transpose.round() as i32);
        ((lo as i32 - by).clamp(0, 127) as u8, (hi as i32 - by).clamp(0, 127) as u8)
    }
    pub fn gm(&self) -> u8 {
        if let Some(i) = self.lead() { return i.gm; }
        if self.drums { return 24; }
        if self.mono { 38 } else if self.layers.first().and_then(|l| l.attack).unwrap_or(0.0) >= 0.15 { 89 } else { 81 }
    }
}

// ---- Instruments that come as recipes
static BUILT_IN: LazyLock<HashMap<String, Recipe>> = LazyLock::new(|| {
    let all: HashMap<String, Recipe> = serde_json::from_str(include_str!("recipes.json")).expect("recipes.json is valid");
    all.into_iter().map(|(id, mut r)| { if let Some(i) = instruments::INSTRUMENTS.iter().find(|i| i.id == id) { (r.name, r.drums) = (i.label.into(), i.drums); } (id, r) }).collect()
});
pub fn built_in(id: &str) -> Option<&'static Recipe> { BUILT_IN.get(id) }

// ---- Instruments the user has saved. One file each, in a folder beside the songs.
static SAVED: RwLock<Vec<Recipe>> = RwLock::new(vec![]);
pub fn saved() -> Vec<Recipe> { SAVED.read().unwrap().clone() }
pub fn mine(id: &str) -> Option<Recipe> { let n = id.strip_prefix(MINE)?; SAVED.read().unwrap().iter().find(|r| r.name.eq_ignore_ascii_case(n)).cloned() }
fn shelve(r: Recipe) { let mut s = SAVED.write().unwrap(); s.retain(|o| !o.name.eq_ignore_ascii_case(&r.name)); s.push(r); s.sort_by_key(|r| r.name.to_lowercase()); }
pub fn scan(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")) {
        // The name follows the file, so a copied file is an instrument of its own.
        let name = e.path().file_stem().unwrap_or_default().to_string_lossy().to_string();
        let r = std::fs::read(e.path()).ok().and_then(|b| serde_json::from_slice::<Recipe>(&b).ok()).and_then(|r| Recipe { name, ..r }.clean().ok());
        if let Some(r) = r { shelve(r); }
    }
}
/// Saves an instrument and returns its name. A different one already called that stays, unless it is to be replaced.
pub fn keep(dir: &Path, mut r: Recipe, replace: bool) -> Result<String, String> {
    let all = saved();
    let base = r.name.clone();
    for n in 1.. {
        r.name = if n == 1 { base.clone() } else { format!("{base} {n}") };
        match all.iter().find(|o| o.name.eq_ignore_ascii_case(&r.name)) { Some(o) if *o == r => return Ok(r.name), Some(_) if !replace => continue, _ => break }
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    write(&dir.join(format!("{}.json", r.name)), &serde_json::to_vec_pretty(&r).unwrap_or_default()).map_err(|e| format!("The instrument could not be saved: {e}"))?;
    shelve(r.clone());
    Ok(r.name)
}
pub fn forget(dir: &Path, name: &str) -> Result<(), String> {
    let r = mine(&format!("{MINE}{name}")).ok_or("That instrument is not in your list.")?;
    std::fs::remove_file(dir.join(format!("{}.json", r.name))).map_err(|e| format!("The instrument could not be removed: {e}"))?;
    SAVED.write().unwrap().retain(|o| o.name != r.name);
    Ok(())
}
