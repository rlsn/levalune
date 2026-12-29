use luna::{midi, song::*, theory::*};
use serde_json::{Value, json};

fn run(s: &Song, steps: &[(&str, Value)]) -> Song { let mut s = s.clone(); for (n, a) in steps { s.run(n, a, By::User).unwrap_or_else(|e| panic!("{n}: {e}")); } s }
fn err(s: &Song, name: &str, a: Value, by: By) -> String { let mut c = s.clone(); let e = c.run(name, &a, by).unwrap_err(); assert_eq!(serde_json::to_string(&c).unwrap(), serde_json::to_string(s).unwrap(), "a failed command changed the song"); e }
fn new() -> Song { Song::new("Tide") }
fn track(i: &str) -> (&'static str, Value) { ("add_track", json!({ "instrument": i })) }

#[test] fn pitches_and_keys() {
    for (t, p) in [("C4", Some(60)), ("Bb3", Some(58)), ("F#2", Some(42)), ("H4", None), ("C", None), ("G9", Some(127)), ("A9", None), ("60", Some(60))] { assert_eq!(parse_pitch(t), p, "{t}"); }
    for (k, root, minor) in [("A minor", 9, true), ("Am", 9, true), ("Eb major", 3, false), ("C", 0, false), ("F# min", 6, true), ("Bbm", 10, true), ("D maj", 2, false), ("b minor", 11, true), ("CM", 0, false)] {
        let x = parse_key(k).unwrap(); assert_eq!((x.root, x.minor), (root, minor), "{k}");
    }
    assert!(parse_key("blue").is_none());
    let n = parse_notes("0 1 A4; 1 1 B4; 2 1 C5; 3 1 D5; 4 1 E5; 5 1 C5; 6 2 A4; 8 1 E5; 9 1 A4").unwrap();
    assert_eq!(detect_key(n.iter().map(|n| (n.p, n.d))).unwrap().name, "A minor");
}
#[test] fn note_text() {
    let t = "0 2 C3,E3,G3 70; 2.5 0.5 A4 100";
    assert_eq!(notes_to_text(&parse_notes(t).unwrap(), false), t);
    assert_eq!(parse_notes("1/3 1/3 C4").unwrap()[0].s, 0.3333);
    for bad in ["0 2", "0 0 C4", "0 1 Q4", "x 1 C4", "0 1 C4 200", "1/0 1 C4", "-1 1 C4", "0 inf C4"] { assert!(parse_notes(bad).is_err(), "{bad}"); }
}
#[test] fn drums_repeat_and_stay_in_bounds() {
    let s = run(&new(), &[track("kit808"), ("write_clip", json!({ "track": "t1", "start_bar": 2, "bars": 1, "repeat": 4, "drums": { "kick": "X...|x...", "hat": "x." } }))]);
    let c = &s.clips[0];
    assert_eq!((c.notes.iter().filter(|n| n.p == 36).count(), c.notes.iter().filter(|n| n.p == 42).count()), (4, 8));
    assert_eq!((c.start, c.length, c.sounding().len()), (4.0, 16.0, 48));
    assert!(err(&s, "write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": "4 1 C4" }), By::User).contains("end of the 1-bar clip"));
    assert!(err(&s, "write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "drums": { "kik": "x" } }), By::User).contains("Unknown drum"));
    assert!(err(&s, "write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "drums": { "kick": "x" }, "colour": 1 }), By::User).contains("colour"));
}
#[test] fn locks_hold_for_the_ai_only() {
    let s = run(&new(), &[track("piano"), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": "0 1 C4" })), ("update_track", json!({ "track": "t1", "locked": true }))]);
    for (n, a) in [("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": "0 1 D4" })), ("delete_track", json!({ "track": "t1" })), ("update_clip", json!({ "clip": "c2", "transpose": 2 })), ("delete_clip", json!({ "clip": "c2" })), ("update_track", json!({ "track": "t1", "volume": 0 })), ("split_clip", json!({ "clip": "c2", "at": 1 })), ("duplicate_clip", json!({ "clip": "c2" }))] {
        assert!(err(&s, n, a, By::Ai).contains("locked"), "{n}");
    }
    assert_eq!(run(&s, &[("update_clip", json!({ "clip": "c2", "transpose": 2 }))]).clips[0].notes[0].p, 62);
}
#[test] fn splitting_a_looping_clip_keeps_what_you_hear() {
    let s = run(&new(), &[track("piano"), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "repeat": 4, "notes": "0 1 C4; 2 2 E4" }))]);
    let c = run(&s, &[("split_clip", json!({ "clip": "c2", "at": 6 }))]);
    assert_eq!(c.clips.len(), 2);
    assert_eq!(c.track_notes("t1"), s.track_notes("t1"));
}
#[test] fn takes_switch_without_losing_edits() {
    let n = |p: u8| json!([{ "p": p, "s": 0, "d": 1, "v": 90 }]);
    let s = run(&new(), &[track("piano"), ("add_recording", json!({ "track": "t1", "start": 0, "length": 16, "takes": [n(60), [], n(64)] }))]);
    assert_eq!((s.clips[0].takes.len(), s.clips[0].notes[0].p), (2, 64));
    let s = run(&s, &[("update_clip", json!({ "clip": "c2", "notes": n(65) })), ("update_clip", json!({ "clip": "c2", "take": 0 }))]);
    assert_eq!(s.clips[0].notes[0].p, 60);
    assert_eq!(run(&s, &[("update_clip", json!({ "clip": "c2", "take": 1 }))]).clips[0].notes[0].p, 65);
}
#[test] fn midi_round_trip() {
    let s = run(&new(), &[("set_song", json!({ "bpm": 92, "time_signature": "3/4" })), track("pad"), track("kitrock"),
        ("write_clip", json!({ "track": "t1", "start_bar": 2, "bars": 2, "repeat": 2, "notes": "0 3 C3,E3,G3 70; 3 3 F3 80" })),
        ("write_clip", json!({ "track": "t2", "start_bar": 1, "bars": 1, "repeat": 5, "drums": { "kick": "x", "snare": "....x" } }))]);
    let bytes = midi::write(&s, None);
    let f = midi::parse(&bytes).unwrap();
    assert_eq!((f.bpm, f.time_sig), (Some(92.0), Some((3, 4))));
    let mut back = new(); back.import(f).unwrap();
    assert_eq!(back.tracks.iter().map(|t| t.instrument.as_str()).collect::<Vec<_>>(), ["pad", "kitrock"]);
    for (a, b) in [("t1", 0), ("t2", 1)] { assert_eq!(back.track_notes(&back.tracks[b].id), s.track_notes(a)); }
    assert_eq!(back.clips[0].start, 3.0);
    assert!(midi::parse(&[1, 2, 3]).is_err());
    for cut in 0..bytes.len() { let _ = midi::parse(&bytes[..cut]); }
}
#[test] fn check_finds_clashes_and_passes_clean_parts() {
    let s = run(&new(), &[("set_song", json!({ "key": "C major" })), track("piano"), track("lead"), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "notes": "0 4 C4,E4,G4" }))]);
    let with = |n: &str| run(&s, &[("write_clip", json!({ "track": "t2", "start_bar": 1, "bars": 1, "notes": n }))]).check();
    assert!(with("0 2 F4").contains("semitone clash"));
    assert_eq!(with("0 2 G5"), "No problems found.");
    assert!(s.describe(None).unwrap().contains("0 4 C4,E4,G4 88"));
}
