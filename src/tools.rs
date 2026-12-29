//! What an agent can do in Luna. MCP and the `luna` command offer exactly the same list.
use crate::app::App;
use crate::instruments::{DRUMS, INSTRUMENTS};
use crate::{engine, listen};
use crate::song::{By, Res, Song, Track};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

pub const GUIDE: &str = include_str!("guide.md");
pub struct Tool { pub name: &'static str, pub about: String, pub schema: Value, pub reads: bool }

pub fn all() -> Vec<Tool> {
    let num = |d: &str| json!({ "type": "number", "description": d });
    let text = |d: &str| json!({ "type": "string", "description": d });
    let flag = |d: &str| json!({ "type": "boolean", "description": d });
    let eq = json!({ "type": "object", "description": "Gains in dB, -18 to 18, and cut filters in Hz.", "additionalProperties": false, "properties": { "low": num("Shelf at 120 Hz."), "mid": num("Bell."), "mid_freq": num("Centre of the bell in Hz."), "high": num("Shelf at 7 kHz."), "low_cut": num("Removes everything below this many Hz, 20 (off) to 2000."), "high_cut": num("Removes everything above this many Hz, 200 to 20000 (off).") , "on": flag("false bypasses the EQ.") } });
    let comp = json!({ "type": "object", "description": "Compressor. Setting it turns it on; on=false bypasses it.", "additionalProperties": false, "properties": { "on": flag(""), "threshold": num("dB, -60 to 0."), "ratio": num("1 to 20."), "attack": num("Seconds."), "release": num("Seconds."), "makeup": num("dB, 0 to 18.") } });
    let instruments = json!({ "type": "string", "enum": INSTRUMENTS.iter().map(|i| i.id).collect::<Vec<_>>() });
    let lanes: serde_json::Map<String, Value> = DRUMS.iter().map(|d| (d.0.to_string(), json!({ "type": "string" }))).collect();
    let tool = |name, about: &str, required: &[&str], properties: Value| Tool { name, about: about.into(), reads: matches!(name, "guide" | "get_song" | "check_song" | "measure_mix" | "wait_for_user"), schema: json!({ "type": "object", "additionalProperties": false, "required": required, "properties": properties }) };
    let list = INSTRUMENTS.iter().map(|i| format!("{}: {}", i.id, i.about)).collect::<Vec<_>>().join("\n");
    vec![
        tool("guide", "How to work with the user in Luna and write music that sounds good there. Read it once before writing music.", &[], json!({})),
        tool("get_song", "Reads the song that is open: tempo, key, sections, tracks, mix settings and every note, plus what the user has selected, what they recorded last and whether they are watching. Pass clip to read all notes of one long clip.", &[], json!({ "clip": text("Clip id.") })),
        tool("check_song", "Proof-reads the song for things that usually sound wrong: held semitone clashes, notes outside the key or the instrument's range, muddy low intervals. You cannot hear, so run it after writing pitched parts.", &[], json!({})),
        tool("measure_mix", "Listens to the mix for you and reports loudness, peak and the level of lows, mids and highs, for the whole mix and each track alone. Also warns about parts that may sound sharp and parts that are covered by others.", &[], json!({ "start_bar": num("Default 1."), "bars": num("Default and most: 32.") })),
        tool("balance", "Sets faders by loudness, so you can say how much louder one part should be than another. levels gives each track's loudness relative to the reference track, in LU: {\"Lead\": 3, \"Pad\": -8} puts the lead 3 above the reference and the pad 8 below. The reference keeps its fader.", &["reference", "levels"], json!({ "reference": text("Track id or name."), "levels": { "type": "object", "description": "Track id or name to LU.", "additionalProperties": { "type": "number" } }, "start_bar": num("Where to listen. Default 1; pick bars where all of them play."), "bars": num("Default and most: 32.") })),
        tool("batch", "Makes many changes in one call: all of them or, if one fails, none. Much faster than separate calls when you know what you want to write. Steps run in order, and a later step can use the name of a track or clip made by an earlier one. Example: [{\"tool\": \"add_track\", \"args\": {\"instrument\": \"bass\", \"name\": \"Bass\"}}, {\"tool\": \"write_clip\", \"args\": {\"track\": \"Bass\", \"start_bar\": 1, \"bars\": 1, \"notes\": \"0 1 A1 95\"}}].", &["steps"], json!({ "steps": { "type": "array", "items": { "type": "object", "additionalProperties": false, "required": ["tool", "args"], "properties": { "tool": { "type": "string", "enum": crate::song::EDITS }, "args": { "type": "object", "description": "That tool's own arguments." } } } } })),
        tool("copy_section", "Copies everything in a range of bars to another place: clips, volume and filter changes, and the section marker. transpose moves pitched parts up or down, for a key change. Drums stay as they are.", &["from_bar", "bars", "to_bar"], json!({ "from_bar": num(""), "bars": num("Length."), "to_bar": num(""), "times": { "type": "integer", "description": "Copies back to back. Default 1." }, "transpose": { "type": "integer", "description": "Semitones." }, "tracks": { "type": "array", "items": { "type": "string" }, "description": "Only these. Default: all tracks." }, "replace": flag("Replace what is already there. Default false, which refuses."), "name": text("Name for the new section.") })),
        tool("automate", "Makes a setting change gradually while the song plays: swells, fades, filter sweeps, moving pans. Between the first and last point it follows a straight line from point to point; outside them the track's normal setting applies. Volume is in dB on top of the fader, so 0 means the fader's own level. A new line replaces lines of the same setting that it overlaps.", &["track", "setting", "points"], json!({ "track": text("Track id or name, or master for the whole mix (volume, low_cut and high_cut only)."), "setting": { "type": "string", "enum": crate::change::Knob::ALL.iter().map(|k| k.1).collect::<Vec<_>>() }, "points": text("bar value; bar value. Bars can have fractions: 25.5 is halfway through bar 25. Example, a filter opening over 8 bars: \"25 400; 33 20000\". Empty removes every change of this setting.") })),
        tool("set_tempo", "Replaces the tempo changes. From each bar on, the song runs at that bpm; gradual gets there smoothly from the change before it (or the song's starting tempo). To slow down only at the end: [{\"bar\": 45, \"bpm\": 158}, {\"bar\": 49, \"bpm\": 120, \"gradual\": true}]. The starting tempo is set with set_song.", &["changes"], json!({ "changes": { "type": "array", "items": { "type": "object", "additionalProperties": false, "required": ["bar", "bpm"], "properties": { "bar": num(""), "bpm": num("30 to 260."), "gradual": flag("Default false.") } } } })),
        tool("songs", "Lists the user's songs, starts a new one or opens another. The open song is always saved first.", &["action"], json!({ "action": { "type": "string", "enum": ["list", "new", "open"] }, "id": text("For open: the song's id from the list.") })),
        tool("import_midi", "Adds the tracks of a MIDI file, as the user's own parts. In an empty song it also takes the file's tempo and time signature. Use new_song when the file is not meant for the song that is open.", &["path"], json!({ "path": text("The .mid file."), "new_song": flag("Start a new song first. Default false.") })),
        tool("export", "Writes the song to a file and returns its path: midi for Ableton and other music programs, wav for a finished 24-bit mix. Never replaces an existing file.", &["what"], json!({ "what": { "type": "string", "enum": ["midi", "wav"] }, "track": text("Only this track."), "to": text("Folder or file name. Default: the exports folder beside the user's songs.") })),
        tool("set_song", "Sets the title, tempo, key or time signature. Changing the time signature moves bar lines, not notes.", &[], json!({ "title": text(""), "bpm": num("30 to 260."), "key": text("Such as \"A minor\" or \"Eb major\"."), "time_signature": text("Such as 4/4, 3/4 or 6/8.") })),
        tool("add_track", &format!("Adds an instrument track and returns its id. Starts at -6 dB. Instruments:\n{list}"), &["instrument"], json!({ "instrument": instruments, "name": text("Short name a musician would use."), "volume": num("dB, -60 to 6."), "pan": num("-1 left to 1 right."), "reverb": num("Send, 0 to 1."), "delay": num("Send to tempo echoes, 0 to 1."), "eq": eq, "comp": comp })),
        tool("update_track", "Changes a track's sound or mix settings.", &["track"], json!({ "track": text("Track id or name."), "name": text(""), "instrument": instruments, "volume": num("dB, -60 to 6."), "pan": num("-1 to 1."), "mute": flag(""), "solo": flag(""), "reverb": num("0 to 1."), "delay": num("0 to 1."), "eq": eq, "comp": comp })),
        tool("delete_track", "Deletes a track and its clips.", &["track"], json!({ "track": text("Track id or name.") })),
        tool("write_clip", "Writes a clip of notes or drums on a track. Pass clip to replace an existing clip's contents.\n\nnotes: entries separated by \";\", each \"start length pitches velocity\". Start and length are in beats from the start of the clip (first beat is 0; in 4/4 the second bar starts at 4). Pitches are names joined by commas, with C4 as middle C. Fractions such as 1/3 work. Example, two bars: \"0 4 A2,E3,C4 72; 4 3.5 F2,C4,A3 70; 7.5 0.5 G3 60\". After the velocity a note can have in-2 (slides up into the pitch from 2 semitones below), out-5 (falls 5 semitones as it ends) and vib40 (vibrato, 40 cents deep; vib0 for none). Example: \"0 3 A5 105 in-2 vib45\". Used on a few long or important notes these make a melody sing.\n\ndrums: one string per drum, one character per step (16ths by default): X accent, x hit, o soft, . rest. Spaces and | are ignored. A short pattern repeats to fill the clip. Example: {\"kick\": \"X... ..x. x... ....\", \"snare\": \".... X... .... X..o\", \"hat\": \"x.o.\"}.", &["track", "bars"], json!({
            "track": text("Track id or name."), "clip": text("Id of a clip to replace."), "name": text("Such as \"Verse chords\"."), "start_bar": num("First bar is 1. Required for a new clip."), "bars": num("Length of the written pattern."), "repeat": num("How many times it plays back to back. Default 1."),
            "notes": text("See above."), "drums": { "type": "object", "additionalProperties": false, "properties": lanes }, "steps_per_beat": num("Drum grid: 4 for 16ths (default), 3 for triplets, 8 for 32nds."),
            "swing": num("0 to 1; 1 is full triplet swing on 16ths."), "humanize": num("0 to 1; small random timing and velocity changes. 0.2 to 0.4 suits played parts.") })),
        tool("update_clip", "Moves, extends or transforms a clip without rewriting its notes.", &["clip"], json!({ "clip": text("Clip id."), "track": text("Move to this track."), "name": text(""), "start_bar": num(""), "total_bars": num("New overall length; the pattern repeats to fill it."), "transpose": { "type": "integer", "description": "Semitones." }, "velocity_scale": num("Such as 0.8 for softer."), "quantize": num("Snap starts to this many beats, such as 0.25."), "swing": num("0 to 1."), "humanize": num("0 to 1.") })),
        tool("duplicate_clip", "Copies a clip, by default right after itself.", &["clip"], json!({ "clip": text("Clip id."), "start_bar": num("Where the copy goes.") })),
        tool("delete_clip", "Deletes a clip.", &["clip"], json!({ "clip": text("Clip id.") })),
        tool("set_sections", "Replaces the section markers shown above the timeline. Give a section its own key when the song changes key there; check_song then judges its notes by that key.", &["sections"], json!({ "sections": { "type": "array", "items": { "type": "object", "additionalProperties": false, "required": ["name", "start_bar", "bars"], "properties": { "name": text("Such as Verse or Chorus."), "start_bar": num(""), "bars": num(""), "key": text("Only if it differs from the song's key.") } } } })),
        tool("set_loop", "Sets which bars repeat during playback and recording.", &[], json!({ "on": flag("Default true."), "start_bar": num(""), "bars": num("Length.") })),
        tool("set_master", "Adjusts the whole mix. A limiter after it already stops clipping.", &[], json!({ "volume": num("dB, -60 to 6."), "eq": eq, "comp": comp })),
        tool("transport", "Plays, stops, or starts recording the user's playing. record counts in, then records what the user plays on the given track; if the loop is on, every pass becomes a take. play and record open Luna's window if it is closed. Call it last, once everything they need to hear is written.", &["action"], json!({ "action": { "type": "string", "enum": ["play", "stop", "record"] }, "from_bar": num("For play. Defaults to the loop start or the user's cursor."), "track": text("For record: the track the user will play."), "count_in": { "type": "integer", "description": "For record: bars of clicks first, 0 to 4." } })),
        tool("wait_for_user", "Waits until the user finishes recording or changes something, then says what they did. Use it after starting a recording, or to take turns. Returns after the given time if nothing happens; call it again to keep waiting.", &[], json!({ "seconds": num("How long to wait, 1 to 50. Default 45.") })),
        tool("open_window", "Shows Luna's window to the user. Everything except playing and recording works without it.", &[], json!({})),
        tool("undo", "Takes back your own last set of changes. It never undoes anything the user did.", &[], json!({})),
    ]
}

/// Makes sure somebody can see and hear Luna.
fn show(app: &Arc<App>) -> Res<()> {
    if app.clients.load(Relaxed) > 0 { if let Some(w) = app.window.get() { w(); } return Ok(()); }
    app.window.get().ok_or("Luna's window is not open, so nobody is there to see or play.")?();
    for _ in 0..150 { if app.clients.load(Relaxed) > 0 { return Ok(()); } std::thread::sleep(Duration::from_millis(100)); }
    Err("Luna's window did not open. Ask the user to open Luna.".into())
}

/// The bars to listen to, and the tracks that can be heard in them.
fn range<'a>(song: &'a Song, a: &Value) -> Res<(f64, f64, Vec<&'a Track>)> {
    let bar = song.bar();
    let from = (a["start_bar"].as_f64().unwrap_or(1.0) - 1.0).max(0.0) * bar;
    let to = (from + a["bars"].as_f64().unwrap_or(32.0).clamp(0.25, 32.0) * bar).min(song.end());
    if to <= from { return Err("There is nothing to measure there.".into()); }
    Ok((from, to, song.tracks.iter().filter(|t| !t.mute && song.clips.iter().any(|c| c.track == t.id && c.start < to && c.start + c.length > from)).collect()))
}
fn mix(song: &Song, a: &Value) -> Res<String> {
    let (bar, (from, to, tracks)) = (song.bar(), range(song, a)?);
    let line = |name: String, m: &engine::Measure| if m.lufs < -69.0 { format!("{name}: silent here") } else { format!("{name}: {:.1} LUFS, peak {:.1} dB, low {:.0}, mid {:.0}, high {:.0} dB", m.lufs, m.peak, m.bands[0], m.bands[1], m.bands[2]) };
    let (whole, heard) = std::thread::scope(|s| { let w = s.spawn(|| engine::measure(&engine::bounce_part(song, from, to, 0.5))); (w.join().unwrap(), listen::tracks(song, &tracks, from, to)) });
    let mut o = vec![format!("Bars {}-{}", from / bar + 1.0, (to / bar).ceil()), line("Whole mix".into(), &whole)];
    o.extend(heard.iter().map(|h| line(format!("{} \"{}\"", h.id, h.name), &h.measure)));
    let tempo = song.tempo();
    // Seconds into the listening back to bars, near enough to point at.
    let bar_at = |secs: f64| { let mut b = from; while b < to && tempo.seconds(from, b + 0.5) <= secs { b += 0.5; } b / bar + 1.0 };
    o.extend(listen::warnings(&heard, bar_at).iter().map(|w| format!("- {w}")));
    Ok(o.join("\n"))
}
fn balance(app: &Arc<App>, a: &Value, group: &str) -> Res<String> {
    let song = app.song();
    let (from, to, tracks) = range(&song, a)?;
    let find = |r: &str| song.tracks.iter().find(|t| t.id == r).or_else(|| song.tracks.iter().find(|t| t.name.eq_ignore_ascii_case(r))).ok_or(format!("No track \"{r}\"."));
    let base = find(a["reference"].as_str().ok_or("balance needs reference.")?)?;
    let want = a["levels"].as_object().filter(|l| !l.is_empty()).ok_or("balance needs levels, such as {\"Lead\": 3}.")?;
    let mut goals = vec![];
    for (k, v) in want { let t = find(k)?; if t.id == base.id { return Err("The reference is what the others are compared to, so leave it out of levels.".into()); } goals.push((t, v.as_f64().ok_or("Levels are numbers, in LU.")?)); }
    let heard = listen::tracks(&song, &tracks.into_iter().filter(|t| t.id == base.id || goals.iter().any(|g| g.0.id == t.id)).collect::<Vec<_>>(), from, to);
    let level = |t: &Track| heard.iter().find(|h| h.id == t.id).map(|h| h.measure.lufs).filter(|l| *l > -69.0).ok_or(format!("\"{}\" is silent in those bars. Listen where it plays (start_bar, bars).", t.name));
    let zero = level(base)?;
    let (mut steps, mut said) = (vec![], vec![]);
    for (t, lu) in goals {
        let to = t.volume + zero + lu - level(t)?;
        let set = ((to * 10.0).round() / 10.0).clamp(-60.0, 6.0);
        steps.push(json!({ "tool": "update_track", "args": { "track": t.id, "volume": set } }));
        said.push(format!("\"{}\" fader {} to {set} dB{}", t.name, t.volume, if to > 6.05 { format!(" (needs {to:.1}, but faders stop at 6: turn \"{}\" down instead)", base.name) } else { String::new() }));
    }
    app.command("batch", &json!({ "steps": steps }), By::Ai, Some(group))?;
    Ok(format!("\"{}\" measures {zero:.1} LUFS. {}.", base.name, said.join("; ")))
}

/// Runs one tool for the agent `key`, called `agent`.
pub fn run(app: &Arc<App>, key: &str, agent: &str, name: &str, a: &Value) -> Res<String> {
    let before = app.news_count();
    let (group, known) = { let mut l = app.agents.lock().unwrap(); (l.begin(key, agent, before), l.known(key)) };
    let mut heard = false;
    let r = act(app, key, &group, known, name, a, &mut heard);
    let now = if name == "get_song" { before } else { app.news_count() };
    let missed = if matches!(name, "get_song" | "wait_for_user" | "guide") { None } else { app.others(known, key) };
    {
        let mut l = app.agents.lock().unwrap();
        l.learn(key, now);
        l.end(key, heard);
    }
    let add = |t: String| match &missed { Some(m) => format!("{t}\n\nSince you last read the song: {m} Read it again before building on it."), None => t };
    r.map(add).map_err(add)
}

fn act(app: &Arc<App>, key: &str, group: &str, known: u64, name: &str, a: &Value, heard: &mut bool) -> Res<String> {
    let need = |k: &str| a[k].as_str().filter(|s| !s.trim().is_empty()).ok_or(format!("{name} needs {k}."));
    let done = |r: Res<crate::song::Done>| r.map(|d| d.text);
    match name {
        "guide" => Ok(GUIDE.into()),
        "get_song" => { let t = app.song().describe(a["clip"].as_str())?; Ok(if a["clip"].is_string() { t } else { format!("{}\n{t}", app.now()) }) }
        "check_song" => Ok(app.song().check()),
        "measure_mix" => mix(&app.song(), a),
        "balance" => balance(app, a, group),
        "undo" => app.undo_own(key),
        "open_window" => show(app).map(|_| "Luna is on screen.".into()),
        "wait_for_user" => Ok(match app.wait(known, Duration::from_secs_f64(a["seconds"].as_f64().unwrap_or(45.0).clamp(1.0, 50.0))) {
            Some(t) => { *heard = true; format!("The user is done. {t}") }
            None if app.recording() => "They are still recording. Call this again.".into(),
            None => "Nothing yet. Call this again to keep waiting.".into(),
        }),
        "songs" => match a["action"].as_str().unwrap_or("") {
            "list" => Ok(app.list().as_array().into_iter().flatten().map(|s| format!("{} \"{}\", {} tracks", s["id"].as_str().unwrap_or(""), s["title"].as_str().unwrap_or(""), s["tracks"])).collect::<Vec<_>>().join("\n")).map(|t| if t.is_empty() { "No saved songs yet.".into() } else { format!("Newest first:\n{t}") }),
            _ if app.recording() => Err("The user is recording. Wait until they are done.".into()),
            "new" => done(app.command("new_song", &json!({}), By::Ai, Some(group))),
            "open" => done(app.command("open_song", &json!({ "id": need("id")? }), By::Ai, Some(group))),
            _ => Err("action must be list, new or open.".into()),
        },
        "import_midi" => {
            let path = need("path")?;
            let size = std::fs::metadata(path).map_err(|e| format!("{path} could not be read: {e}"))?.len();
            if size > 20 << 20 { return Err("That file is too large to be a MIDI file.".into()); }
            let b = std::fs::read(path).map_err(|e| format!("{path} could not be read: {e}"))?;
            crate::midi::parse(&b)?; // never leave the open song for a file that cannot be used
            if a["new_song"] == true {
                if app.recording() { return Err("The user is recording. Wait until they are done.".into()); }
                app.command("new_song", &json!({}), By::Ai, Some(group))?;
                if let Some(t) = std::path::Path::new(path).file_stem() { app.command("set_song", &json!({ "title": t.to_string_lossy() }), By::Ai, Some(group))?; }
            }
            let d = app.import(&b, By::Ai, Some(group))?;
            Ok(format!("{}\n{}", d.text, app.song().describe(None)?))
        }
        "export" => app.export(need("what")?, a["track"].as_str(), a["to"].as_str().filter(|t| !t.is_empty()).map(std::path::Path::new)).map(|p| format!("Saved {}", p.display())),
        "transport" => {
            let action = a["action"].as_str().unwrap_or("");
            let args = match action {
                "play" => { if app.window.get().is_some() { show(app)?; } json!({ "from": a["from_bar"].as_f64().map(|b| (b - 1.0).max(0.0) * app.song().bar()) }) }
                "record" => { show(app)?; json!({ "track": a["track"], "count_in": a["count_in"] }) }
                "stop" => json!({}),
                _ => return Err("action must be play, stop or record.".into()),
            };
            done(app.command(action, &args, By::Ai, None))
        }
        n if all().iter().any(|t| t.name == n) => done(app.command(n, a, By::Ai, Some(group))),
        n => Err(format!("There is no tool \"{n}\".")),
    }
}
