use levalune::{midi, song::*, theory::*};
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

#[test] fn a_batch_is_all_or_nothing() {
    let steps = json!([{ "tool": "add_track", "args": { "instrument": "bass", "name": "Bass" } }, { "tool": "write_clip", "args": { "track": "Bass", "name": "Line", "start_bar": 1, "bars": 1, "notes": "0 1 A1 95" } }, { "tool": "update_clip", "args": { "clip": "line", "total_bars": 4 } }]);
    let s = run(&new(), &[("batch", json!({ "steps": steps }))]);
    assert_eq!((s.tracks.len(), s.clips[0].length), (1, 16.0));
    let e = err(&s, "batch", json!({ "steps": [{ "tool": "set_song", "args": { "bpm": 70 } }, { "tool": "delete_clip", "args": { "clip": "c99" } }] }), By::Ai);
    assert!(e.contains("Step 2 (delete_clip)") && e.contains("Nothing was changed"), "{e}");
    assert!(err(&s, "batch", json!({ "steps": [{ "tool": "batch", "args": {} }] }), By::Ai).contains("cannot be part"));
}
#[test] fn copying_a_section_moves_everything_and_changes_key() {
    let s = run(&new(), &[("set_song", json!({ "key": "A minor" })), track("lead"), track("kitrock"), track("pad"),
        ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 2, "notes": "0 4 A4; 4 4 C5" })), ("write_clip", json!({ "track": "t2", "start_bar": 1, "bars": 1, "repeat": 4, "drums": { "kick": "x" } })),
        ("write_clip", json!({ "track": "t3", "start_bar": 1, "bars": 8, "notes": "0 16 A3; 16 16 E4" })), ("automate", json!({ "track": "t1", "setting": "volume", "points": "1 -12; 3 0" })),
        ("set_sections", json!({ "sections": [{ "name": "Chorus", "start_bar": 1, "bars": 2 }] }))]);
    // The pad fills the target, so nothing is overwritten without being asked.
    assert!(err(&s, "copy_section", json!({ "from_bar": 1, "bars": 2, "to_bar": 7, "transpose": 3 }), By::Ai).contains("replace=true"));
    let c = run(&s, &[("copy_section", json!({ "from_bar": 1, "bars": 2, "to_bar": 7, "transpose": 3, "replace": true }))]);
    let at = |id: &str, from: f64| c.track_notes(id).into_iter().filter(|n| n.s >= from).map(|n| (n.p, n.s, n.d)).collect::<Vec<_>>();
    assert_eq!(at("t1", 1.0), [(72, 4.0, 4.0), (72, 24.0, 4.0), (75, 28.0, 4.0)]);
    assert!(at("t2", 24.0).iter().all(|n| n.0 == 36) && at("t2", 24.0).len() == 32);
    // What was there before bar 7 is kept, cut where the copy begins.
    assert_eq!(at("t3", 0.0), [(57, 0.0, 16.0), (64, 16.0, 8.0), (60, 24.0, 8.0)]);
    assert_eq!(c.tracks[0].curves[1].points, [(24.0, -12.0), (32.0, 0.0)]);
    assert_eq!((c.sections[1].name.as_str(), c.sections[1].start, c.sections[1].key.as_str()), ("Chorus", 24.0, "C minor"));
    // Each section is judged by its own key: D# is right in C minor and wrong in A minor.
    assert!(!c.check().contains("outside"), "{}", c.check());
    assert!(run(&c, &[("set_sections", json!({ "sections": [] }))]).check().contains("outside A minor"));
    assert!(err(&s, "copy_section", json!({ "from_bar": 1, "bars": 4, "to_bar": 2 }), By::Ai).contains("land on"));
    let twice = run(&s, &[("copy_section", json!({ "from_bar": 1, "bars": 2, "to_bar": 9, "times": 2, "tracks": ["t1"] }))]);
    assert_eq!(twice.track_notes("t1").len(), 6);
}
#[test] fn bends_and_lines_are_written_as_text() {
    let n = parse_notes("0 2 A4 100 in-2 out-5 vib40; 2 1 C5 vib0; 3 1 D5 90").unwrap();
    assert_eq!(n[0].x, Some(Bend { from: -2.0, to: -5.0, vib: Some(40.0) }));
    assert_eq!((n[1].v, n[1].x.unwrap().vib, n[2].x), (88, Some(0.0), None));
    assert_eq!(parse_notes(&notes_to_text(&n, false)).unwrap(), n);
    assert!(parse_notes("0 1 A4 90 up3").is_err());
    let s = run(&new(), &[track("pad"), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 4, "notes": "0 16 A3" }))]);
    let line = |p: &str| json!({ "track": "t1", "setting": "high_cut", "points": p });
    let a = run(&s, &[("automate", line("1 400; 3 6400")), ("automate", line("3 6400; 5 400"))]);
    assert_eq!(a.tracks[0].curves.len(), 2, "lines that only touch both stay");
    assert!((a.tracks[0].curves[0].at(4.0).unwrap() - 1600.0).abs() < 1.0, "filters move in octaves");
    assert_eq!(run(&a, &[("automate", line("2 500; 4 600"))]).tracks[0].curves.len(), 1);
    assert!(run(&a, &[("automate", line(""))]).tracks[0].curves.is_empty());
    assert!(err(&s, "automate", line("1 5"), By::Ai).contains("two points") && err(&s, "automate", line("1 5; 2 900"), By::Ai).contains("range"));
    assert!(a.describe(None).unwrap().contains("high_cut changes over time (bar value): 1 400; 3 6400"));
    // Songs saved before any of this existed still open.
    let mut old = serde_json::to_value(&s).unwrap(); old.as_object_mut().unwrap().remove("tempo");
    assert!(serde_json::from_value::<Song>(old).is_ok());
}
#[test] fn tempo_changes_survive_midi() {
    let s = run(&new(), &[("set_song", json!({ "bpm": 120 })), track("trumpet"), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 4, "notes": "0 4 A4 90 in-2; 12 2 C5" })),
        ("set_tempo", json!({ "changes": [{ "bar": 2, "bpm": 60 }, { "bar": 3, "bpm": 120, "gradual": true }] }))]);
    let t = s.tempo();
    assert_eq!((t.bpm(0.0), t.bpm(3.9), t.bpm(4.0), t.bpm(6.0), t.bpm(9.0)), (120.0, 120.0, 60.0, 90.0, 120.0));
    assert!((t.seconds(0.0, 4.0) - 2.0).abs() < 1e-9 && (t.seconds(4.0, 8.0) - 4.0 * 2f64.ln()).abs() < 1e-9);
    let mut back = new(); back.import(midi::parse(&midi::write(&s, None)).unwrap()).unwrap();
    assert!((back.tempo().seconds(0.0, 16.0) - t.seconds(0.0, 16.0)).abs() < 0.1, "{:?}", back.tempo);
    assert_eq!(back.tracks[0].instrument, "trumpet");
}
#[test] fn notes_change_by_rule_and_the_rest_stay_put() {
    let s = run(&new(), &[track("lead"), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 2, "notes": "0 2 A4 100; 2 0.5 B4 100 in-1; 2.5 0.5 C5 100; 3 1 D5 100; 4 3 E5 100; 7.25 0.5 F5 100" })),
        track("kitrock"), ("write_clip", json!({ "track": "t3", "start_bar": 1, "bars": 1, "repeat": 4, "drums": { "hat": "xxxx", "kick": "x..." } }))]);
    let lead = |s: &Song| s.clips.iter().find(|c| c.track == "t1").unwrap().notes.clone();
    // Vibrato on every note longer than a beat.
    let a = run(&s, &[("edit_notes", json!({ "track": "t1", "min_length": 1.01, "vib": 35 }))]);
    assert_eq!(lead(&a).iter().map(|n| n.x.and_then(|x| x.vib)).collect::<Vec<_>>(), [Some(35.0), None, None, None, Some(35.0), None]);
    assert_eq!(lead(&a)[1].x, lead(&s)[1].x);
    // Softer off-beats, on one drum only, everywhere it repeats.
    let b = run(&s, &[("edit_notes", json!({ "track": "t3", "drums": ["hat"], "position": "off_beat", "velocity": -30 }))]);
    let kit = &b.clips[1];
    assert_eq!((kit.loop_len, kit.notes.iter().filter(|n| n.v == 66).count(), kit.notes.iter().filter(|n| n.v == 96).count()), (4.0, 12, 8));
    // Only bars 2 and 3 of a pattern that repeats four times: the other rounds keep theirs.
    let c = run(&s, &[("edit_notes", json!({ "track": "t3", "from_bar": 2, "bars": 2, "velocity_scale": 0.5 }))]);
    let kit = &c.clips[1];
    assert_eq!((kit.loop_len, kit.sounding().len(), s.clips[1].sounding().len()), (16.0, 80, 80));
    assert!(kit.sounding().iter().all(|n| (n.v == 48) == (4.0..12.0).contains(&n.s)));
    for (what, want) in [(json!({ "low": "C5", "high": "D5", "transpose": 12 }), vec![69, 71, 84, 86, 76, 77]), (json!({ "position": "and", "transpose": 1 }), vec![69, 71, 73, 74, 76, 77]), (json!({ "position": "bar_start", "transpose": -1 }), vec![68, 71, 72, 74, 75, 77]), (json!({ "max_length": 0.5, "delete": true }), vec![69, 74, 76])] {
        let mut w = what.clone(); w["track"] = json!("t1");
        assert_eq!(lead(&run(&s, &[("edit_notes", w)])).iter().map(|n| n.p).collect::<Vec<_>>(), want, "{what}");
    }
    let d = run(&s, &[("edit_notes", json!({ "clip": "c2", "length_scale": 0.5, "shift": -0.5, "plain": true }))]);
    assert_eq!((lead(&d)[0].s, lead(&d)[0].d, lead(&d)[1].x, lead(&d)[4].s), (0.0, 1.0, None, 3.5));
    assert!(err(&s, "edit_notes", json!({ "track": "t1", "min_length": 9, "vib": 1 }), By::Ai).contains("No notes match"));
    assert!(err(&s, "edit_notes", json!({ "track": "t1" }), By::Ai).contains("Say what to change"));
    assert!(err(&s, "edit_notes", json!({ "track": "t3", "transpose": 1 }), By::Ai).contains("drum track"));
    // Across all tracks, the locked one is left alone and named.
    let mut l = run(&s, &[("update_track", json!({ "track": "t3", "locked": true, "name": "Kit" }))]);
    assert!(l.run("edit_notes", &json!({ "velocity": -10 }), By::Ai).unwrap().text.contains("locked by the user: Kit"));
    assert_eq!(l.clips[1].notes, s.clips[1].notes);
}
#[test] fn stretches_and_groups_of_blocks() {
    let s = run(&new(), &[track("piano"), track("bass"), track("kitrock"), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 1, "repeat": 4, "notes": "0 1 C4; 2 1 E4" })), ("write_clip", json!({ "track": "t2", "start_bar": 2, "bars": 2, "notes": "0 4 C2; 4 4 G2" })),
        ("automate", json!({ "track": "t1", "setting": "volume", "points": "1 -10; 5 0" }))]);
    let on = |s: &Song, t: &str| { let mut v: Vec<(f64, f64)> = s.clips.iter().filter(|c| c.track == t).map(|c| (c.start, c.length)).collect(); v.sort_by(|a, b| a.0.total_cmp(&b.0)); v };
    let a = run(&s, &[("clear_bars", json!({ "from_bar": 2, "bars": 2 }))]);
    assert_eq!((on(&a, "t1"), on(&a, "t2")), (vec![(0.0, 4.0), (12.0, 4.0)], vec![]));
    let a = run(&s, &[("clear_bars", json!({ "from_bar": 2, "bars": 1, "tracks": ["t2"] }))]);
    assert_eq!((on(&a, "t1"), on(&a, "t2")), (vec![(0.0, 16.0)], vec![(8.0, 4.0)]));
    // Copy bars 2-3 of both, then paste over bar 5 onwards.
    let cut = s.cutting(&["t1".into(), "t2".into()], 4.0, 12.0);
    let b = run(&s, &[("paste_clips", json!({ "cutting": cut, "at": 16, "clear": 8 }))]);
    assert_eq!((on(&b, "t1"), on(&b, "t2")), (vec![(0.0, 16.0), (16.0, 8.0)], vec![(4.0, 8.0), (16.0, 8.0)]));
    assert_eq!((b.track_notes("t2").iter().map(|n| (n.s, n.p)).collect::<Vec<_>>(), b.tracks[0].curves.len()), (vec![(4.0, 36), (8.0, 43), (16.0, 36), (20.0, 43)], 2));
    let ids: Vec<&str> = s.clips.iter().map(|c| c.id.as_str()).collect();
    // Two blocks move together and stop together at bar 1.
    assert_eq!({ let m = run(&s, &[("move_clips", json!({ "clips": ids, "by": -8 }))]); (on(&m, "t1"), on(&m, "t2")) }, (vec![(0.0, 16.0)], vec![(4.0, 8.0)]));
    let m = run(&s, &[("move_clips", json!({ "clips": ids, "by": 16, "copy": true }))]);
    assert_eq!((m.clips.len(), on(&m, "t2")), (4, vec![(4.0, 8.0), (20.0, 8.0)]));
    assert!(err(&s, "move_clips", json!({ "clips": ids, "rows": 1 }), By::User).contains("Drum blocks"));
    assert!(err(&s, "move_clips", json!({ "clips": ids, "rows": -1 }), By::User).contains("no track there"));
    assert!(run(&s, &[("delete_clips", json!({ "clips": ids }))]).clips.is_empty());
}
#[test] fn copying_several_sections_keeps_their_names() {
    let s = run(&new(), &[("set_song", json!({ "key": "A minor" })), track("piano"), ("write_clip", json!({ "track": "t1", "start_bar": 1, "bars": 4, "notes": "0 1 A4" })), ("set_sections", json!({ "sections": [{ "name": "Verse", "start_bar": 1, "bars": 2 }, { "name": "Chorus", "start_bar": 3, "bars": 2 }] })),
        ("copy_section", json!({ "from_bar": 1, "bars": 4, "to_bar": 5, "transpose": 2 }))]);
    assert_eq!(s.sections.iter().map(|x| (x.name.as_str(), x.start, x.length, x.key.as_str())).collect::<Vec<_>>(), [("Verse", 0.0, 8.0, ""), ("Chorus", 8.0, 8.0, ""), ("Verse", 16.0, 8.0, "B minor"), ("Chorus", 24.0, 8.0, "B minor")]);
}
/// Tunes whose key nobody argues about, in every transposition.
#[test] fn well_known_tunes_are_heard_in_their_key() {
    let tunes: [(&str, &str, &[(u8, f64)]); 9] = [
        ("five fingers, up and down", "C major", &[(60, 1.0), (62, 1.0), (64, 1.0), (65, 1.0), (67, 1.0), (65, 1.0), (64, 1.0), (62, 1.0), (60, 1.0), (62, 1.0), (64, 1.0), (65, 1.0), (67, 1.0), (65, 1.0), (64, 1.0), (62, 1.0), (60, 1.0)]),
        ("the same in minor", "C minor", &[(60, 1.0), (62, 1.0), (63, 1.0), (65, 1.0), (67, 1.0), (65, 1.0), (63, 1.0), (62, 1.0), (60, 1.0), (62, 1.0), (63, 1.0), (65, 1.0), (67, 1.0), (65, 1.0), (63, 1.0), (62, 1.0), (60, 1.0)]),
        ("Twinkle Twinkle", "C major", &[(60, 1.0), (60, 1.0), (67, 1.0), (67, 1.0), (69, 1.0), (69, 1.0), (67, 2.0), (65, 1.0), (65, 1.0), (64, 1.0), (64, 1.0), (62, 1.0), (62, 1.0), (60, 2.0)]),
        ("Ode to Joy", "C major", &[(64, 1.0), (64, 1.0), (65, 1.0), (67, 1.0), (67, 1.0), (65, 1.0), (64, 1.0), (62, 1.0), (60, 1.0), (60, 1.0), (62, 1.0), (64, 1.0), (62, 1.5), (60, 0.5), (60, 2.0)]),
        ("Frere Jacques", "C major", &[(60, 1.0), (62, 1.0), (64, 1.0), (60, 1.0), (60, 1.0), (62, 1.0), (64, 1.0), (60, 1.0), (64, 1.0), (65, 1.0), (67, 2.0), (64, 1.0), (65, 1.0), (67, 2.0)]),
        ("Greensleeves", "A minor", &[(57, 1.0), (60, 2.0), (62, 1.0), (64, 1.5), (65, 0.5), (64, 1.0), (62, 2.0), (59, 1.0), (55, 1.5), (57, 0.5), (59, 1.0), (60, 2.0), (57, 1.0), (57, 1.5), (56, 0.5), (57, 1.0), (59, 2.0), (56, 1.0), (52, 2.0)]),
        ("C G Am F", "C major", &[(67, 4.0), (64, 4.0), (60, 4.0), (62, 4.0), (59, 4.0), (55, 4.0), (64, 4.0), (60, 4.0), (57, 4.0), (60, 4.0), (57, 4.0), (53, 4.0)]),
        ("Am Dm E Am", "A minor", &[(64, 4.0), (60, 4.0), (57, 4.0), (65, 4.0), (62, 4.0), (50, 4.0), (59, 4.0), (56, 4.0), (52, 4.0), (64, 4.0), (60, 4.0), (57, 4.0)]),
        ("Dm Gm A Dm", "D minor", &[(65, 4.0), (57, 4.0), (62, 4.0), (62, 4.0), (58, 4.0), (55, 4.0), (64, 4.0), (61, 4.0), (57, 4.0), (65, 4.0), (57, 4.0), (62, 4.0)]),
    ];
    let mut wrong = vec![];
    for (name, key, notes) in tunes { for up in 0..12u8 {
        let k = detect_key(notes.iter().map(|n| (n.0 + up, n.1))).unwrap(); let want = parse_key(key).unwrap();
        if (k.root, k.minor) != ((want.root + up) % 12, want.minor) { wrong.push(format!("{name} up {up}: {}", k.name)); }
    } }
    // A real beginner's take: up and down from C over and over, turning minor near the end. The notes in the middle sound most.
    let take = |third: u8| [60, 62, third, 65, 67, 65, third, 62].map(|p| (p, 0.3));
    let notes: Vec<(u8, f64)> = (0..6).flat_map(|_| take(64)).chain(take(63)).chain([(60, 0.3), (62, 0.3), (63, 0.4), (62, 0.2), (60, 0.3)]).collect();
    let k = detect_key(notes.iter().copied()).unwrap();
    if k.name != "C major" { wrong.push(format!("the take: {}", k.name)); }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
