//! Layered instruments: a few sounds that play as one, with wobble, grit and hiss of their own.
//! A track carries its recipe inside the song, so it sounds the same wherever the song is opened.
use crate::fonts;
use crate::history::write;
use crate::instruments::{self, Instrument};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, RwLock};

pub const LAYERS: usize = 4;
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
}
impl Default for Synth { fn default() -> Self { Synth { saws: 1, spread: 10.0, saw: 1.0, square: 0.0, sine: 0.0, sub: 0.0, decay: 0.3, sustain: 0.8, cutoff: 4000.0, sweep: 0.0, fall: 0.2, resonance: 0.1, vibrato: 0.0, drift: 0.0, drive: 0.0 } } }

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
}
impl Default for Layer { fn default() -> Self { Layer { sound: String::new(), synth: None, volume: 0.0, pan: 0.0, transpose: 0.0, attack: None, release: None, low_cut: 20.0, high_cut: 20000.0 } } }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipe {
    pub name: String, pub drums: bool, pub layers: Vec<Layer>, pub volume: f64, pub wobble: f64, pub drive: f64, pub crush: f64, pub noise: f64, pub chorus: f64,
    pub low_cut: f64, pub high_cut: f64,
    /// One note at a time: a new note cuts off the one before.
    pub mono: bool,
}
impl Default for Recipe { fn default() -> Self { Recipe { name: String::new(), drums: false, layers: vec![], volume: 0.0, wobble: 0.0, drive: 0.0, crush: 0.0, noise: 0.0, chorus: 0.0, low_cut: 20.0, high_cut: 20000.0, mono: false } } }

/// Settings an agent may give. Anything else is a slip worth telling it about.
fn only(v: &Value, what: &str, known: Value) -> Result<(), String> {
    let (Some(v), Some(known)) = (v.as_object(), known.as_object()) else { return Err(format!("Each {what} is an object of settings.")) };
    match v.keys().find(|k| !known.contains_key(*k)) { Some(k) => Err(format!("A {what} has no setting \"{k}\". It has: {}.", known.keys().cloned().collect::<Vec<_>>().join(", "))), None => Ok(()) }
}
pub fn layer(v: &Value) -> Result<Layer, String> {
    only(v, "layer", json!(Layer { synth: Some(Synth::default()), attack: Some(0.0), release: Some(0.0), ..Layer::default() }))?;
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
        if self.layers.is_empty() || self.layers.len() > LAYERS { return Err(format!("An instrument has 1 to {LAYERS} layers.")); }
        let mut kinds = vec![];
        for l in &mut self.layers {
            if let Some(s) = &mut l.synth {
                if !l.sound.is_empty() { return Err("A layer plays either a sound or a synth, not both.".into()); }
                s.saws = s.saws.clamp(1, 7);
                for (x, hi) in [(&mut s.saw, 1.0), (&mut s.square, 1.0), (&mut s.sine, 1.0), (&mut s.sub, 1.0), (&mut s.sustain, 1.0), (&mut s.resonance, 1.0), (&mut s.drift, 1.0), (&mut s.drive, 1.0), (&mut s.vibrato, 100.0), (&mut s.spread, 60.0)] { fit(x, 0.0, hi); }
                fit(&mut s.decay, 0.01, 10.0); fit(&mut s.fall, 0.005, 10.0); fit(&mut s.cutoff, 40.0, 18000.0); fit(&mut s.sweep, -6.0, 6.0);
                if s.saw + s.square + s.sine + s.sub < 0.01 { return Err("That synth makes no sound: give it some saw, square, sine or sub.".into()); }
                kinds.push(false);
            } else {
                l.sound = instruments::find_instrument(&l.sound);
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
        for x in [&mut self.wobble, &mut self.drive, &mut self.crush, &mut self.noise, &mut self.chorus] { fit(x, 0.0, 1.0); }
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
