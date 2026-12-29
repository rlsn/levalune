//! Recorded instruments: the General MIDI set that comes with Windows, and any SoundFont (.sf2) the user adds.
//! Packs stay loaded until Levalune closes, so the audio thread can use them without locks or counting.
use crate::instruments::Instrument;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};

pub const WINDOWS: &str = "windows";
const RECORDED: &str = "recorded instrument";
/// Envelope times in seconds; `sustain` is a level from 0 to 1.
#[derive(Clone, Copy, Debug)]
pub struct Env { pub delay: f32, pub attack: f32, pub hold: f32, pub decay: f32, pub sustain: f32, pub release: f32 }
impl Env {
    /// Level at a time after the note starts, before it is let go. `log` falls evenly in dB, as loudness does.
    pub fn at(&self, t: f32, log: bool) -> f32 {
        let t = t - self.delay;
        if t < 0.0 { return 0.0; }
        if t < self.attack { return t / self.attack; }
        let t = t - self.attack - self.hold;
        if t <= 0.0 { return 1.0; }
        if log { 10f32.powf(-5.0 * t / self.decay.max(0.001)).max(self.sustain) } else { (1.0 - t / self.decay.max(0.001)).max(self.sustain) }
    }
}
#[derive(Clone, Debug)]
pub struct Zone {
    pub keys: (u8, u8), pub vels: (u8, u8), pub start: usize, pub end: usize,
    /// Loop points, and whether the loop stops when the key is let go.
    pub looping: Option<(usize, usize, bool)>,
    /// Playback speed for the root key, and the root itself with fine tuning.
    pub rate: f32, pub root: f32, pub track: f32,
    pub gain: f32, pub pan: f32, pub amp: Env, pub modulation: Env, pub to_pitch: f32, pub to_filter: f32,
    pub cutoff: f32, pub q: f32, pub vib: (f32, f32, f32), pub group: u16,
}
pub struct Preset { pub zones: Vec<Zone>, pub data: &'static [i16], pub drums: bool }
#[derive(Clone)]
struct Listed { bank: u16, program: u16, name: String }
struct Pack { stem: String, label: String, path: PathBuf, list: Vec<Listed> }

#[derive(Default)]
struct Library { packs: Vec<Pack>, known: HashMap<String, &'static Instrument>, presets: HashMap<String, Option<&'static Preset>>, files: HashMap<PathBuf, Option<&'static File>> }
static LIBRARY: LazyLock<RwLock<Library>> = LazyLock::new(|| {
    let mut l = Library::default();
    let dls = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32/drivers/gm.dls"));
    if let Some(p) = dls && let Some(list) = list_dls(&p) { l.add(Pack { stem: WINDOWS.into(), label: "Windows instruments".into(), path: p, list }); }
    RwLock::new(l)
});
impl Library {
    fn add(&mut self, p: Pack) {
        for x in &p.list {
            let id = format!("{}:{}:{}", p.stem, x.bank, x.program);
            if self.known.get(&id).is_some_and(|k| k.about == RECORDED) { continue; }
            self.known.insert(id.clone(), Box::leak(Box::new(Instrument { id: id.leak(), label: x.name.clone().leak(), drums: x.bank == 128, range: if x.bank == 128 { (0, 127) } else { reach(x.program.min(127) as u8) }, gm: x.program.min(127) as u8, about: RECORDED })));
        }
        self.packs.retain(|o| o.stem != p.stem);
        self.packs.push(p);
    }
}

/// Reads the names in every SoundFont of a folder. The sounds themselves load when a track first uses them.
pub fn scan(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() { let _ = add(&e.path()); }
}
pub fn add(path: &Path) -> Result<String, String> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sf2")) { return Err("Sound packs are SoundFont files, ending in .sf2.".into()); }
    // Ids are split at colons and typed on command lines, so keep the name plain.
    let stem: String = path.file_stem().unwrap_or_default().to_string_lossy().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    if stem == WINDOWS { return Err("Give that file another name first: \"windows\" is taken by the set that comes with Windows.".into()); }
    let list = list_sf2(path).filter(|l| !l.is_empty()).ok_or("That file is not a SoundFont Levalune can read.")?;
    let label = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
    LIBRARY.write().unwrap().add(Pack { stem: stem.clone(), label, path: path.into(), list });
    Ok(stem)
}
/// How many instruments a SoundFont holds, without adding it.
pub fn look(path: &Path) -> Result<usize, String> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sf2")) { return Err("Sound packs are SoundFont files, ending in .sf2.".into()); }
    list_sf2(path).map(|l| l.len()).filter(|n| *n > 0).ok_or("That file is not a SoundFont Levalune can read.".into())
}
pub fn family(i: &Instrument) -> &'static str { if i.drums { "Drum kits" } else { FAMILIES[(i.gm / 8) as usize & 15] } }
/// The notes a real player of a General MIDI instrument could reach. Synths and oddities can do anything.
fn reach(program: u8) -> (u8, u8) {
    match program {
        0..=7 => (21, 108), 8 | 10 => (60, 108), 9 => (79, 108), 11 => (53, 89), 12 => (45, 96), 13 => (65, 108), 14 => (60, 77), 16..=20 => (36, 96), 21..=23 => (53, 93), 24..=31 => (40, 88), 32..=39 => (28, 67),
        40 | 110 => (55, 103), 41 => (48, 91), 42 => (36, 76), 43 => (28, 67), 44 | 45 | 48..=51 => (28, 103), 46 => (23, 103), 47 => (36, 57), 52..=54 => (41, 84),
        56 => (52, 86), 57 => (40, 74), 58 => (28, 60), 59 => (52, 84), 60 => (34, 77), 61..=63 => (34, 90), 64 => (56, 88), 65 => (49, 81), 66 => (44, 76), 67 => (36, 69), 68 => (58, 91), 69 => (52, 81), 70 => (34, 75), 71 => (50, 94),
        72 => (74, 108), 73 => (59, 98), 74 => (65, 98), 75..=79 => (55, 100), _ => (0, 127),
    }
}
/// Every pack with its instruments: id, name, drums, program.
pub fn packs() -> Vec<(String, String, Vec<&'static Instrument>)> {
    let l = LIBRARY.read().unwrap();
    l.packs.iter().map(|p| (p.stem.clone(), p.label.clone(), p.list.iter().filter_map(|x| l.known.get(&format!("{}:{}:{}", p.stem, x.bank, x.program)).copied()).collect())).collect()
}
pub fn is_pack_id(id: &str) -> bool { id.split(':').count() == 3 }
pub fn instrument(id: &str) -> Option<&'static Instrument> { LIBRARY.read().unwrap().known.get(id).copied() }
/// A song may use a pack this computer does not have. It still opens, with the closest built-in sound.
pub fn missing(id: &str) -> Option<&'static Instrument> {
    let mut w = id.split(':');
    let (stem, bank, program) = (w.next()?, w.next()?.parse::<u16>().ok()?, w.next()?.parse::<u8>().ok()?);
    let mut l = LIBRARY.write().unwrap();
    Some(l.known.entry(id.into()).or_insert_with(|| Box::leak(Box::new(Instrument { id: id.to_string().leak(), label: format!("Missing sound from {stem}").leak(), drums: bank == 128, range: (0, 127), gm: program.min(127), about: "its sound pack is not installed" }))))
}
/// Loads the sounds of one instrument. Slow the first time a pack is used, so never call it from the audio thread.
pub fn preset(id: &str) -> Option<&'static Preset> {
    if !is_pack_id(id) { return None; }
    if let Some(p) = LIBRARY.read().unwrap().presets.get(id) { return *p; }
    let mut w = id.split(':');
    let (stem, bank, program) = (w.next()?, w.next()?.parse::<u16>().ok()?, w.next()?.parse::<u16>().ok()?);
    let path = LIBRARY.read().unwrap().packs.iter().find(|p| p.stem == stem)?.path.clone();
    let have = LIBRARY.read().unwrap().files.get(&path).copied();
    let file = match have { Some(f) => f, None => { let f = File::open(&path).map(|f| &*Box::leak(Box::new(f))); LIBRARY.write().unwrap().files.insert(path, f); f } };
    let p = file.and_then(|f| f.zones(bank, program).filter(|z| !z.is_empty()).map(|zones| &*Box::leak(Box::new(Preset { zones, data: &f.data, drums: bank == 128 }))));
    LIBRARY.write().unwrap().presets.insert(id.into(), p);
    p
}

// ---- Files. Everything is bounds-checked: a broken file must give an error or silence, never a crash.
fn u16_(d: &[u8], o: usize) -> Option<u16> { Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?)) }
fn u32_(d: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?)) }
fn text(d: &[u8]) -> String { String::from_utf8_lossy(d.split(|c| *c == 0).next().unwrap_or(d)).trim().to_string() }
/// The chunks directly inside a stretch of a RIFF file: name and contents. For a list the name is the list's kind.
fn chunks(mut d: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = vec![];
    while d.len() >= 8 {
        let n = u32::from_le_bytes([d[4], d[5], d[6], d[7]]) as usize;
        let Some(body) = d.get(8..8 + n.min(d.len() - 8)) else { break };
        let tag = [d[0], d[1], d[2], d[3]];
        if (&tag == b"LIST" || &tag == b"RIFF") && body.len() >= 4 { out.push(([body[0], body[1], body[2], body[3]], &body[4..])); } else { out.push((tag, body)); }
        d = d.get(8 + n + (n & 1)..).unwrap_or(&[]);
    }
    out
}
fn find<'a>(c: &[([u8; 4], &'a [u8])], name: &[u8; 4]) -> Option<&'a [u8]> { c.iter().find(|x| &x.0 == name).map(|x| x.1) }

enum Shape { Dls { instruments: Vec<(u16, u16, Vec<Zone>)> }, Sf2 { pdta: Vec<u8> } }
struct File { data: Vec<i16>, shape: Shape }
impl File {
    fn open(path: &Path) -> Option<File> {
        if std::fs::metadata(path).ok()?.len() > 2 << 30 { return None; }
        let raw = std::fs::read(path).ok()?;
        let kind = raw.get(8..12)?;
        let c = chunks(raw.get(12..)?);
        if kind == b"DLS " { return dls(&c); }
        if kind != b"sfbk" { return None; }
        let sdta = chunks(find(&c, b"sdta")?);
        let data = find(&sdta, b"smpl")?.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        Some(File { data, shape: Shape::Sf2 { pdta: find(&c, b"pdta")?.to_vec() } })
    }
    fn zones(&self, bank: u16, program: u16) -> Option<Vec<Zone>> {
        let z = match &self.shape {
            Shape::Dls { instruments } => instruments.iter().find(|i| (i.0, i.1) == (bank, program))?.2.clone(),
            Shape::Sf2 { pdta } => sf2_zones(&chunks(pdta), bank, program)?,
        };
        // Anything pointing outside the recordings is dropped here, so playback never has to check.
        Some(z.into_iter().filter(|z| z.start + 4 < z.end && z.end <= self.data.len() && z.rate > 0.0 && z.rate.is_finite()).map(|mut z| { if z.looping.is_some_and(|l| l.0 < z.start || l.1 > z.end || l.1 < l.0 + 4) { z.looping = None; } z }).collect())
    }
}

// ---- DLS, the format of the Windows set
fn list_dls(path: &Path) -> Option<Vec<Listed>> {
    let raw = std::fs::read(path).ok()?;
    let c = chunks(raw.get(12..)?);
    let mut v: Vec<Listed> = chunks(find(&c, b"lins")?).iter().filter(|i| &i.0 == b"ins ").filter_map(|i| {
        let k = chunks(i.1); let (bank, program) = dls_place(find(&k, b"insh")?)?;
        let given = find(&k, b"INFO").and_then(|f| find(&chunks(f), b"INAM").map(text)).filter(|n| !n.is_empty());
        let base = if bank == 128 { format!("Drum kit {}", program + 1) } else { GM.get(program as usize)?.to_string() };
        Some(Listed { bank, program, name: given.unwrap_or(if bank == 0 || bank == 128 { base } else { format!("{base}, variation {bank}") }) })
    }).collect();
    v.sort_by_key(|x| (x.bank == 128, x.program, x.bank));
    Some(v)
}
fn dls_place(insh: &[u8]) -> Option<(u16, u16)> { let (b, p) = (u32_(insh, 4)?, u32_(insh, 8)?); Some((if b >> 31 == 1 { 128 } else { (b >> 8 & 127) as u16 }, (p & 127) as u16)) }

fn dls(c: &[([u8; 4], &[u8])]) -> Option<File> {
    // Recordings, by their place in the file.
    let pool = find(c, b"wvpl")?;
    let table = find(c, b"ptbl")?;
    let (head, n) = (u32_(table, 0)? as usize, u32_(table, 4)? as usize);
    let mut data: Vec<i16> = vec![];
    struct Wave { start: usize, len: usize, rate: f32, wsmp: Option<Wsmp> }
    let mut waves = vec![];
    for i in 0..n.min(65536) {
        let wave = (|| {
            let k = chunks(pool.get(u32_(table, head + i * 4)? as usize..)?.get(..)?).into_iter().next()?;
            let k = chunks(k.1);
            let (fmt, raw) = (find(&k, b"fmt ")?, find(&k, b"data")?);
            if u16_(fmt, 0)? != 1 || u16_(fmt, 2)? != 1 { return None; }
            let start = data.len();
            match u16_(fmt, 14)? { 16 => data.extend(raw.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]))), 8 => data.extend(raw.iter().map(|b| (*b as i16 - 128) << 8)), _ => return None }
            Some(Wave { start, len: data.len() - start, rate: u32_(fmt, 4)? as f32, wsmp: find(&k, b"wsmp").and_then(wsmp) })
        })();
        waves.push(wave);
    }
    let instruments = chunks(find(c, b"lins")?).iter().filter(|i| &i.0 == b"ins ").filter_map(|i| {
        let k = chunks(i.1);
        let (bank, program) = dls_place(find(&k, b"insh")?)?;
        let shared = find(&k, b"lart");
        let zones = chunks(find(&k, b"lrgn")?).iter().filter(|r| matches!(&r.0, b"rgn " | b"rgn2")).filter_map(|r| {
            let r = chunks(r.1);
            let (h, link) = (find(&r, b"rgnh")?, find(&r, b"wlnk")?);
            let w = waves.get(u32_(link, 8)? as usize)?.as_ref()?;
            let s = find(&r, b"wsmp").and_then(wsmp).or_else(|| w.wsmp.clone()).unwrap_or(Wsmp { root: 60.0, gain: 1.0, looping: None });
            let art = art1(find(&r, b"lart").or(shared));
            Some(Zone {
                keys: (u16_(h, 0)?.min(127) as u8, u16_(h, 2)?.min(127) as u8), vels: (u16_(h, 4)?.min(127) as u8, u16_(h, 6)?.min(127) as u8), start: w.start, end: w.start + w.len,
                looping: s.looping.map(|(a, n, r)| (w.start + a, w.start + a + n, r)), rate: w.rate, root: s.root, track: 1.0, gain: s.gain, pan: art.pan,
                amp: art.amp, modulation: Env { delay: 0.0, attack: 0.0, hold: 0.0, decay: 0.0, sustain: 0.0, release: 0.1 }, to_pitch: 0.0, to_filter: 0.0, cutoff: 20000.0, q: 0.707, vib: art.vib, group: u16_(h, 10).unwrap_or(0),
            })
        }).collect();
        Some((bank, program, zones))
    }).collect();
    Some(File { data, shape: Shape::Dls { instruments } })
}
#[derive(Clone)]
struct Wsmp { root: f32, gain: f32, looping: Option<(usize, usize, bool)> }
fn wsmp(d: &[u8]) -> Option<Wsmp> {
    let head = u32_(d, 0)? as usize;
    let looping = if u32_(d, 16)? > 0 { Some((u32_(d, head + 8)? as usize, u32_(d, head + 12)? as usize, u32_(d, head + 4)? == 1)) } else { None };
    // The note's fine tuning says how far to bend the recording up, so the recording itself sits that much lower.
    Some(Wsmp { root: u16_(d, 4)? as f32 - u16_(d, 6)? as i16 as f32 / 100.0, gain: 10f32.powf(u32_(d, 8)? as i32 as f32 / 655360.0 / 20.0), looping })
}
struct Art { amp: Env, pan: f32, vib: (f32, f32, f32) }
fn art1(lart: Option<&[u8]>) -> Art {
    let mut a = Art { amp: Env { delay: 0.0, attack: 0.0, hold: 0.0, decay: 40.0, sustain: 1.0, release: 0.05 }, pan: 0.0, vib: (0.0, 5.0, 0.0) };
    let Some(d) = lart.and_then(|l| find(&chunks(l), b"art1").or(find(&chunks(l), b"art2"))) else { return a };
    let (Some(head), Some(n)) = (u32_(d, 0), u32_(d, 4)) else { return a };
    let time = |v: i32| if v == i32::MIN { 0.0 } else { 2f32.powf(v as f32 / 65536.0 / 1200.0).min(60.0) };
    for i in 0..n as usize {
        let o = head as usize + i * 12;
        let (Some(src), Some(ctl), Some(dst), Some(v)) = (u16_(d, o), u16_(d, o + 2), u16_(d, o + 4), u32_(d, o + 8)) else { break };
        let v = v as i32;
        match (src, ctl, dst) {
            (0, 0, 0x206) => a.amp.attack = time(v), (0, 0, 0x207) => a.amp.decay = time(v), (0, 0, 0x209) => a.amp.release = time(v).max(0.01),
            (0, 0, 0x20a) => a.amp.sustain = (v as f32 / 65536.0 / 1000.0).clamp(0.0, 1.0), (0, 0, 4) => a.pan = (v as f32 / 65536.0 / 500.0).clamp(-1.0, 1.0),
            (0, 0, 0x104) => a.vib.1 = 8.176 * 2f32.powf(v as f32 / 65536.0 / 1200.0), (0, 0, 0x105) => a.vib.0 = time(v), (1, 0, 3) => a.vib.2 = v as f32 / 65536.0,
            _ => {}
        }
    }
    // The sustain level is a share of the 96 dB range.
    a.amp.sustain = 10f32.powf(-96.0 * (1.0 - a.amp.sustain) / 20.0);
    a
}

// ---- SoundFont 2
fn list_sf2(path: &Path) -> Option<Vec<Listed>> {
    // Skip over the recordings, which can be hundreds of megabytes.
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = [0u8; 12];
    f.read_exact(&mut h).ok()?;
    if &h[..4] != b"RIFF" || &h[8..] != b"sfbk" { return None; }
    loop {
        f.read_exact(&mut h).ok()?;
        let n = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
        if &h[8..] == b"pdta" {
            if n > 256 << 20 { return None; }
            let mut d = vec![0; n.checked_sub(4)? as usize];
            f.read_exact(&mut d).ok()?;
            let c = chunks(&d);
            let p = find(&c, b"phdr")?;
            let mut v: Vec<Listed> = p.chunks_exact(38).take((p.len() / 38).saturating_sub(1)).filter_map(|x| Some(Listed { name: text(&x[..20]), program: u16_(x, 20)?, bank: u16_(x, 22)? })).collect();
            v.sort_by_key(|x| (x.bank == 128, x.program, x.bank));
            return Some(v);
        }
        f.seek(SeekFrom::Current(n as i64 - 4 + (n & 1) as i64)).ok()?;
    }
}
type Gens = [Option<i16>; 61];
/// Zones of one preset or instrument: its own settings on top of the shared ones, and what it points to.
fn bags(bag: &[u8], gen_: &[u8], from: usize, to: usize, target: usize) -> Vec<(Gens, usize)> {
    let (mut shared, mut out): (Gens, _) = ([None; 61], vec![]);
    for b in from..to.min(from + 4096) {
        let (Some(a), Some(z)) = (u16_(bag, b * 4), u16_(bag, b * 4 + 4)) else { break };
        let mut g = shared;
        for k in a..z.max(a) { let (Some(op), Some(v)) = (u16_(gen_, k as usize * 4), u16_(gen_, k as usize * 4 + 2)) else { break }; if (op as usize) < 61 { g[op as usize] = Some(v as i16); } }
        match g[target] { Some(t) => out.push((g, t as u16 as usize)), None if b == from => shared = g, None => {} }
    }
    out
}
fn sf2_zones(c: &[([u8; 4], &[u8])], bank: u16, program: u16) -> Option<Vec<Zone>> {
    let (phdr, pbag, pgen, inst, ibag, igen, shdr) = (find(c, b"phdr")?, find(c, b"pbag")?, find(c, b"pgen")?, find(c, b"inst")?, find(c, b"ibag")?, find(c, b"igen")?, find(c, b"shdr")?);
    let i = phdr.chunks_exact(38).position(|x| (u16_(x, 22), u16_(x, 20)) == (Some(bank), Some(program)))?;
    let span = |d: &[u8], i: usize, size: usize, at: usize| Some((u16_(d, i * size + at)? as usize, u16_(d, (i + 1) * size + at)? as usize));
    let (a, b) = span(phdr, i, 38, 24)?;
    let mut out = vec![];
    for (p, instrument) in bags(pbag, pgen, a, b, 41) {
        let Some((a, b)) = span(inst, instrument, 22, 20) else { continue };
        for (g, sample) in bags(ibag, igen, a, b, 53) {
            let Some(s) = shdr.get(sample * 46..sample * 46 + 46) else { continue };
            let n = |k: usize, default: f32| g[k].map_or(default, |v| v as f32) + p[k].map_or(0.0, |v| v as f32);
            let time = |k: usize| 2f32.powf(n(k, -12000.0).clamp(-12000.0, 8000.0) / 1200.0) * if n(k, -12000.0) <= -11999.0 { 0.0 } else { 1.0 };
            let range = |k: usize| { let r = |x: Option<i16>| x.map_or((0u8, 127u8), |v| { let b = v.to_le_bytes(); (b[0].min(127), b[1].min(127)) }); let (x, y) = (r(g[k]), r(p[k])); (x.0.max(y.0), x.1.min(y.1)) };
            let (keys, vels) = (range(43), range(44));
            if keys.0 > keys.1 || vels.0 > vels.1 { continue; }
            let at = |o: usize| u32_(s, o).unwrap_or(0) as i64;
            let raw = |k: usize| g[k].unwrap_or(0) as i64;
            let (start, end) = ((at(20) + raw(0) + raw(4) * 32768).max(0) as usize, (at(24) + raw(1) + raw(12) * 32768).max(0) as usize);
            let (ls, le) = ((at(28) + raw(2) + raw(45) * 32768).max(0) as usize, (at(32) + raw(3) + raw(50) * 32768).max(0) as usize);
            let mode = g[54].unwrap_or(0) & 3;
            let root = g[58].filter(|r| (0..=127).contains(r)).map_or(if s[40] < 128 { s[40] } else { 60 } as f32, |r| r as f32);
            let env = |o: usize, sustain: f32| Env { delay: time(o), attack: time(o + 1), hold: time(o + 2), decay: time(o + 3), sustain, release: time(o + 5).max(0.01) };
            out.push(Zone {
                keys, vels, start, end, looping: (mode == 1 || mode == 3).then_some((ls, le, mode == 3)), rate: u32_(s, 36)? as f32,
                root: root - n(51, 0.0) - n(52, 0.0) / 100.0 - s[41] as i8 as f32 / 100.0, track: n(56, 100.0) / 100.0,
                // Makers set levels by ear on hardware that applied four tenths of the written value.
                gain: 10f32.powf(-n(48, 0.0).max(0.0) * 0.4 / 200.0), pan: (n(17, 0.0) / 500.0).clamp(-1.0, 1.0),
                amp: env(33, 10f32.powf(-n(37, 0.0).clamp(0.0, 1440.0) / 200.0)), modulation: env(25, 1.0 - n(29, 0.0).clamp(0.0, 1000.0) / 1000.0), to_pitch: n(7, 0.0) / 100.0, to_filter: n(11, 0.0) / 1200.0,
                cutoff: 8.176 * 2f32.powf(n(8, 13500.0).clamp(1500.0, 13500.0) / 1200.0), q: 10f32.powf(n(9, 0.0).clamp(0.0, 960.0) / 200.0) * 0.707,
                vib: (time(23), 8.176 * 2f32.powf(n(24, 0.0) / 1200.0), n(6, 0.0)), group: g[57].unwrap_or(0) as u16,
            });
        }
    }
    Some(out)
}

pub const FAMILIES: [&str; 16] = ["Piano", "Bells and mallets", "Organ", "Guitar", "Bass", "Strings", "Ensemble and choir", "Brass", "Reed", "Pipe", "Synth lead", "Synth pad", "Synth effects", "World", "Percussion", "Sound effects"];
pub const GM: [&str; 128] = [
    "Grand Piano", "Bright Piano", "Electric Grand", "Honky-tonk Piano", "Electric Piano 1", "Electric Piano 2", "Harpsichord", "Clavinet", "Celesta", "Glockenspiel", "Music Box", "Vibraphone", "Marimba", "Xylophone", "Tubular Bells", "Dulcimer",
    "Drawbar Organ", "Percussive Organ", "Rock Organ", "Church Organ", "Reed Organ", "Accordion", "Harmonica", "Bandoneon", "Nylon Guitar", "Steel Guitar", "Jazz Guitar", "Clean Guitar", "Muted Guitar", "Overdriven Guitar", "Distortion Guitar", "Guitar Harmonics",
    "Acoustic Bass", "Fingered Bass", "Picked Bass", "Fretless Bass", "Slap Bass 1", "Slap Bass 2", "Synth Bass 1", "Synth Bass 2", "Violin", "Viola", "Cello", "Contrabass", "Tremolo Strings", "Pizzicato Strings", "Harp", "Timpani",
    "String Ensemble", "Slow Strings", "Synth Strings 1", "Synth Strings 2", "Choir Aahs", "Voice Oohs", "Synth Voice", "Orchestra Hit", "Trumpet", "Trombone", "Tuba", "Muted Trumpet", "French Horn", "Brass Section", "Synth Brass 1", "Synth Brass 2",
    "Soprano Sax", "Alto Sax", "Tenor Sax", "Baritone Sax", "Oboe", "English Horn", "Bassoon", "Clarinet", "Piccolo", "Flute", "Recorder", "Pan Flute", "Bottle Blow", "Shakuhachi", "Whistle", "Ocarina",
    "Square Lead", "Saw Lead", "Calliope Lead", "Chiff Lead", "Charang Lead", "Voice Lead", "Fifths Lead", "Bass and Lead", "New Age Pad", "Warm Pad", "Polysynth Pad", "Choir Pad", "Bowed Pad", "Metallic Pad", "Halo Pad", "Sweep Pad",
    "Rain", "Soundtrack", "Crystal", "Atmosphere", "Brightness", "Goblins", "Echoes", "Sci-fi", "Sitar", "Banjo", "Shamisen", "Koto", "Kalimba", "Bagpipe", "Fiddle", "Shanai",
    "Tinkle Bell", "Agogo", "Steel Drums", "Woodblock", "Taiko Drum", "Melodic Tom", "Synth Drum", "Reverse Cymbal", "Fret Noise", "Breath Noise", "Seashore", "Bird Tweet", "Telephone", "Helicopter", "Applause", "Gunshot",
];
