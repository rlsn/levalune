//! Exported files: plain ones, loops without a gap, parts that add up to the mix, and formats.
use levalune::{app::App, engine::*, export, song::*, tools};
use serde_json::{Value, json};
use std::path::PathBuf;

struct File { rate: u32, bits: u16, channels: usize, looping: Option<(usize, usize)>, x: Vec<[f32; 2]> }
fn read(p: &std::path::Path) -> File {
    let b = std::fs::read(p).unwrap();
    let (n32, n16) = (|i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()), |i: usize| u16::from_le_bytes(b[i..i + 2].try_into().unwrap()));
    assert_eq!((&b[..4], &b[8..12], n32(4) as usize), (&b"RIFF"[..], &b"WAVE"[..], b.len() - 8));
    let (mut at, mut f) = (12, File { rate: 0, bits: 0, channels: 0, looping: None, x: vec![] });
    while at < b.len() {
        let (len, d) = (n32(at + 4) as usize, at + 8);
        match &b[at..at + 4] {
            b"fmt " => { (f.channels, f.rate, f.bits) = (n16(d + 2) as usize, n32(d + 4), n16(d + 14)); assert_eq!(n16(d + 12) as usize, f.channels * f.bits as usize / 8); }
            b"data" => { let v: Vec<f32> = if f.bits == 16 { b[d..d + len].chunks(2).map(|s| i16::from_le_bytes([s[0], s[1]]) as f32 / 32767.0).collect() } else { b[d..d + len].chunks(3).map(|s| (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8388607.0).collect() }; f.x = v.chunks(f.channels).map(|c| [c[0], c[c.len() - 1]]).collect(); }
            b"smpl" => { assert_eq!((len, n32(d + 28)), (60, 1)); f.looping = Some((n32(d + 44) as usize, n32(d + 48) as usize + 1)); }
            _ => panic!("unknown chunk"),
        }
        at = d + len + len % 2;
    }
    assert_eq!(at, b.len());
    f
}
struct Desk { app: std::sync::Arc<App>, dir: PathBuf }
impl Desk {
    fn new(name: &str) -> Desk { let dir = std::env::temp_dir().join(format!("levalune-test-export-{name}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&dir); Desk { app: App::new(dir.clone()), dir } }
    fn run(&self, n: &str, a: Value) -> Res<String> { tools::run(&self.app, "k", "Tester", n, &a) }
    fn t(&self, n: &str, a: Value) -> String { self.run(n, a.clone()).unwrap_or_else(|e| panic!("{n} {a}: {e}")) }
    /// Exports and reads back what was written.
    fn wav(&self, mut a: Value) -> Vec<(String, File)> {
        a["what"] = json!("wav");
        self.t("export", a).lines().filter_map(|l| l.strip_prefix("Saved ")).map(|p| { let p = PathBuf::from(p); (p.file_stem().unwrap().to_string_lossy().to_string(), read(&p)) }).collect()
    }
}
impl Drop for Desk { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }
/// Two bars of intro and four to loop, with echoes, reverb, held notes, a group, compression everywhere and a muted track.
fn piece(name: &str) -> Desk {
    let d = Desk::new(name);
    d.t("set_song", json!({ "title": "Piece", "bpm": 133 }));
    for (i, n, notes, extra) in [
        ("kitrock", "Drums", "", json!({ "reverb": 0.1 })), ("synbass", "Bass", "0 2 A1 110; 2 2 A1 100; 4 4 F1 110", json!({})),
        ("pluck", "Pluck", "0 0.5 A4; 1.5 0.5 C5; 3 0.5 E5; 5 0.5 F5; 7.5 0.5 A5 120", json!({ "delay": 0.6, "reverb": 0.4 })), ("organ", "Keys", "0 8 A3,E4", json!({ "reverb": 0.3 })), ("lead", "Ghost", "0 8 C6 120", json!({ "mute": true })),
    ] {
        d.t("add_track", json!({ "instrument": i, "name": n }));
        let mut a = json!({ "track": n, "start_bar": 1, "bars": 2, "repeat": 3 });
        if notes.is_empty() { a["steps_per_beat"] = json!(2); a["drums"] = json!({ "kick": "X...X...X...X...", "hat": ".x.x.x.x.x.x.x.x", "snare": "..X...X...X...X." }); } else { a["notes"] = json!(notes); }
        d.t("write_clip", a);
        let mut e = extra; if e.as_object().unwrap().is_empty() { continue; } e["track"] = json!(n); d.t("update_track", e);
    }
    d.t("group_tracks", json!({ "tracks": ["Drums", "Bass"], "name": "Rhythm" }));
    d.t("update_group", json!({ "group": "Rhythm", "volume": 5, "comp": { "threshold": -30, "ratio": 6 } }));
    d.t("update_group", json!({ "group": "Rhythm", "pan": -0.4 })); d.t("set_master", json!({ "pan": 0.25 }));
    d.t("set_loop", json!({ "start_bar": 3, "bars": 4, "on": false }));
    d
}
fn rms(x: &[[f32; 2]]) -> f32 { (x.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum::<f32>() / (2 * x.len().max(1)) as f32).sqrt() }
/// The sharpest corner near a place: a click is one.
fn corner(x: &[[f32; 2]]) -> f32 { x.windows(3).map(|w| (w[0][0] - 2.0 * w[1][0] + w[2][0]).abs()).fold(0.0, f32::max) }
const BAR: f64 = 240.0 / 133.0;

#[test] fn a_plain_export_is_just_the_mix() {
    let d = piece("plain");
    let (name, f) = d.wav(json!({})).remove(0);
    assert_eq!((name.as_str(), f.rate, f.bits, f.channels, f.looping), ("Piece", 48000, 24, 2, None));
    let same: Vec<[f32; 2]> = bounce(&d.app.song(), 3.0).chunks(2).map(|c| [c[0], c[1]]).collect();
    assert_eq!(f.x.len(), same.len());
    assert!(f.x.iter().zip(&same).all(|(a, b)| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6));
}
#[test] fn a_loop_is_as_long_as_its_bars_and_has_no_seam() {
    let d = piece("loop");
    for rate in [48000, 44100, 32000] {
        let f = d.wav(json!({ "range": "loop", "rate": rate })).remove(0).1;
        let n = (BAR * 4.0 * rate as f64).round() as usize;
        assert_eq!((f.x.len(), f.looping), (n, Some((0, n))));
        // The organ holds its notes right up to the end and starts them again, and there is nothing sharper there than elsewhere.
        let twice: Vec<[f32; 2]> = f.x.iter().chain(&f.x).copied().collect();
        // A kick lands on the join, as on every beat, so compare with the same place one bar on.
        let (join, bar) = (corner(&twice[n - 400..n + 100]), (BAR * rate as f64) as usize);
        let beats = (1..4).map(|k| corner(&twice[k * bar - 400..k * bar + 100])).fold(0.0, f32::max);
        assert!(join < beats * 1.5, "{rate}: {join} against {beats}");
    }
}
#[test] fn echoes_of_the_end_are_heard_at_the_start() {
    let d = Desk::new("echo");
    d.t("add_track", json!({ "instrument": "pluck", "name": "P", "delay": 0.8, "reverb": 0.6 }));
    d.t("write_clip", json!({ "track": "P", "start_bar": 1, "bars": 2, "notes": "2 0.5 A3; 7.5 0.4 A4 120" }));
    d.t("set_loop", json!({ "start_bar": 1, "bars": 2 }));
    let (looped, song) = (d.wav(json!({ "range": "loop" })).remove(0).1, d.wav(json!({})).remove(0).1);
    assert!(rms(&song.x[..24000]) < 1e-5 && rms(&looped.x[..24000]) > 1e-3, "{}", rms(&looped.x[..24000]));
    // The join lies in the middle of the echo; it goes on from one side to the other.
    let n = looped.x.len(); let (before, after) = (rms(&looped.x[n - 2400..]), rms(&looped.x[..2400]));
    assert!((before / after).ln().abs() < 1.2, "{before} {after}");
    // A tiny loop has to go round many times before it has settled.
    d.t("set_loop", json!({ "start": 7, "end": 8 }));
    let f = d.wav(json!({ "range": "loop" })).remove(0).1;
    assert_eq!(f.x.len(), 28800);
}
#[test] fn an_intro_plays_once_and_its_loop_is_marked() {
    let d = piece("intro");
    d.t("add_track", json!({ "instrument": "organ", "name": "Long" }));
    // This note begins in the intro and reaches far into the loop, which it may do only once.
    d.t("write_clip", json!({ "track": "Long", "start_bar": 2, "bars": 4, "notes": "0 14 D5 110" }));
    let said = d.t("export", json!({ "what": "wav", "range": "intro_and_loop", "rate": 32000, "bits": 16 }));
    assert!(said.contains("Plays once"), "{said}");
    let f = read(&PathBuf::from(said.lines().next().unwrap().strip_prefix("Saved ").unwrap()));
    let (a, b) = f.looping.unwrap();
    assert_eq!((b - a, f.x.len()), ((BAR * 4.0 * 32000.0).round() as usize, b + 64));
    // Not to the last bit, as 16 bits come with a trace of noise.
    let near = |p: &[[f32; 2]], q: &[[f32; 2]]| p.iter().zip(q).all(|(p, q)| (p[0] - q[0]).abs() < 1e-4 && (p[1] - q[1]).abs() < 1e-4);
    assert!(near(&f.x[a..a + 64], &f.x[b..b + 64]));
    // The intro is the song's own start.
    let song = d.wav(json!({ "rate": 32000, "bits": 16 })).remove(0).1;
    assert!(f.x[..32000].iter().zip(&song.x).all(|(p, q)| (p[0] - q[0]).abs() < 2e-3));
    // It goes round on a bar line, after the long note has gone.
    let bars = a as f64 / 32000.0 / BAR;
    assert!((bars - bars.round()).abs() < 1e-3 && bars * BAR > 4.5 * BAR + 7.9, "{bars}");
    // What comes after the join is what would have come anyway.
    let next = (BAR * 32000.0) as usize;
    let went: Vec<[f32; 2]> = f.x[b - 800..b].iter().chain(&f.x[a..a + next]).copied().collect();
    assert!(corner(&went[400..900]) < 1.5 * corner(&f.x[a + next - 400..a + next + 100]).max(corner(&f.x[a + 2 * next - 400..a + 2 * next + 100])));
}
#[test] fn parts_line_up_and_add_up_to_the_mix() {
    let d = piece("parts");
    for (range, loudness) in [("song", Value::Null), ("intro_and_loop", json!(-9)), ("loop", json!(-20))] {
        let whole = d.wav(json!({ "range": range, "loudness": loudness })).remove(0).1;
        for (parts, names) in [(json!(["groups"]), vec!["Piece - Rhythm", "Piece - Pluck", "Piece - Keys"]), (json!("tracks"), vec!["Piece - Drums", "Piece - Bass", "Piece - Pluck", "Piece - Keys"])] {
            let files = d.wav(json!({ "range": range, "loudness": loudness, "parts": parts, "replace": true }));
            assert_eq!(files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), names);
            assert!(files.iter().all(|f| f.1.x.len() == whole.x.len() && f.1.looping == whole.looping && rms(&f.1.x) > 1e-3));
            let sum = |i: usize, c: usize| files.iter().map(|f| f.1.x[i][c]).sum::<f32>();
            let worst = (0..whole.x.len()).map(|i| (sum(i, 0) - whole.x[i][0]).abs()).fold(0.0, f32::max);
            // Giving way never adds anything, and leaves nearly all of the song untouched.
            assert!((0..whole.x.len()).all(|i| (0..2).all(|c| sum(i, c).abs() < whole.x[i][c].abs() + 2e-4)));
            assert!((0..whole.x.len()).filter(|i| (sum(*i, 0) - whole.x[*i][0]).abs() > 2e-3).count() < whole.x.len() / 10);
            // Pushed hard, a part alone can be louder than the mix. It must not clip, and then all of them give way a little.
            let top = files.iter().flat_map(|f| &f.1.x).flatten().fold(0f32, |m, v| m.max(v.abs()));
            assert!(top < 0.999 && worst < if loudness == json!(-9) { 0.12 } else { 2e-4 }, "{range} {parts}: off by {worst}, top {top}");
        }
    }
    // Solo counts, as it does for the ears.
    d.t("update_track", json!({ "track": "Keys", "solo": true }));
    assert_eq!(d.wav(json!({ "parts": ["groups"], "to": d.dir.join("solo").display().to_string() })).len(), 1);
}
#[test] fn loudness_is_reached_without_clipping() {
    let d = piece("loud");
    for (goal, mono) in [(-9.0, false), (-14.0, false), (-16.0, true), (-30.0, false)] {
        let f = d.wav(json!({ "loudness": goal, "mono": mono, "bits": 16 })).remove(0).1;
        assert_eq!(f.channels, if mono { 1 } else { 2 });
        let m = measure(&f.x.iter().flatten().copied().collect::<Vec<_>>());
        let lufs = m.lufs - if mono { 3.01 } else { 0.0 };
        assert!((lufs - goal).abs() < 0.3 && m.peak < -0.95, "{goal}: {lufs} LUFS, peak {}", m.peak);
    }
}
#[test] fn other_rates_keep_what_they_can_and_drop_the_rest() {
    let sine = |hz: f64, rate: f64, n: usize| -> Vec<f32> { (0..n).flat_map(|i| [(std::f64::consts::TAU * hz * i as f64 / rate).sin() as f32 * 0.5; 2]).collect() };
    for rate in export::RATES {
        let y = export::convert(&sine(1000.0, 48000.0, 24000), rate);
        let want = sine(1000.0, rate as f64, y.len() / 2);
        assert!((y.len() as i64 / 2 - rate as i64 / 2).abs() < 2);
        let off = y[2000..y.len() - 2000].iter().zip(&want[2000..]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(off < 1e-3, "{rate}: {off}");
        // Too high for the new rate, it would come back as a false low note.
        let top = rate as f64 * 0.56;
        if top < 23000.0 { let y = export::convert(&sine(top, 48000.0, 24000), rate); let left = y[2000..y.len() - 2000].iter().fold(0f32, |m, v| m.max(v.abs())); assert!(left < 5e-4, "{rate}: {left}"); }
    }
}
#[test] fn names_and_mistakes() {
    let d = piece("names");
    let out = d.dir.join("out"); let to = |n: &str| json!(out.join(n).display().to_string());
    d.t("add_track", json!({ "instrument": "pluck", "name": "Pluck" })); d.t("write_clip", json!({ "track": "t12", "start_bar": 1, "bars": 1, "notes": "0 1 C4" })); 
    let names = |f: Vec<(String, File)>| f.into_iter().map(|f| f.0).collect::<Vec<_>>();
    assert_eq!(names(d.wav(json!({ "to": to("level.wav"), "parts": ["Keys", "Rhythm"] }))), ["level - Keys", "level - Rhythm"]);
    assert_eq!(names(d.wav(json!({ "to": to("level.wav"), "parts": ["Rhythm", "Pluck"] }))), ["level - Rhythm (2)", "level - Pluck (2)"]);
    assert_eq!(names(d.wav(json!({ "to": to("level.wav"), "parts": ["Keys", "Rhythm"], "replace": true }))), ["level - Keys", "level - Rhythm"]);
    assert!(names(d.wav(json!({ "to": to(""), "parts": ["tracks"] }))).windows(1).count() >= 5);
    let no = |a: Value, word: &str| { let e = d.run("export", a).unwrap_err(); assert!(e.contains(word), "{e}"); };
    no(json!({ "what": "midi", "loudness": -14 }), "for wav");
    no(json!({ "what": "wav", "rate": 12345 }), "44100");
    no(json!({ "what": "wav", "bits": 8 }), "16 or 24");
    no(json!({ "what": "wav", "loudness": 3 }), "LUFS");
    no(json!({ "what": "wav", "range": "verse" }), "intro_and_loop");
    no(json!({ "what": "wav", "parts": ["Flute"] }), "Flute");
    no(json!({ "what": "wav", "parts": ["Ghost"] }), "muted");
    no(json!({ "what": "wav", "parts": ["Keys"], "track": "Keys" }), "either");
    d.t("set_loop", json!({ "start_bar": 30, "bars": 2 }));
    no(json!({ "what": "wav", "range": "loop" }), "nothing in the marked bars");
}
