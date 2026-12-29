//! What an AI can do in Luna. The in-app composer and Claude Code get exactly the same list.
use crate::app::App;
use crate::instruments::{DRUMS, INSTRUMENTS};
use crate::song::{By, Res};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

pub struct Tool { pub name: &'static str, pub about: String, pub schema: Value }

pub fn all() -> Vec<Tool> {
    let num = |d: &str| json!({ "type": "number", "description": d });
    let text = |d: &str| json!({ "type": "string", "description": d });
    let flag = |d: &str| json!({ "type": "boolean", "description": d });
    let eq = json!({ "type": "object", "description": "Gains in dB, -18 to 18.", "additionalProperties": false, "properties": { "low": num("Shelf at 120 Hz."), "mid": num("Bell."), "mid_freq": num("Centre of the bell in Hz."), "high": num("Shelf at 7 kHz.") } });
    let comp = json!({ "type": "object", "description": "Compressor. Setting it turns it on; on=false bypasses it.", "additionalProperties": false, "properties": { "on": flag(""), "threshold": num("dB, -60 to 0."), "ratio": num("1 to 20."), "attack": num("Seconds."), "release": num("Seconds."), "makeup": num("dB, 0 to 18.") } });
    let instruments = json!({ "type": "string", "enum": INSTRUMENTS.iter().map(|i| i.id).collect::<Vec<_>>() });
    let lanes: serde_json::Map<String, Value> = DRUMS.iter().map(|d| (d.0.to_string(), json!({ "type": "string" }))).collect();
    let tool = |name, about: &str, required: &[&str], properties: Value| Tool { name, about: about.into(), schema: json!({ "type": "object", "additionalProperties": false, "required": required, "properties": properties }) };
    let list = INSTRUMENTS.iter().map(|i| format!("{}: {}", i.id, i.about)).collect::<Vec<_>>().join("\n");
    vec![
        tool("get_song", "Reads the song: tempo, key, sections, tracks, mix settings and every note. Pass clip to read all notes of one long clip.", &[], json!({ "clip": text("Clip id.") })),
        tool("check_song", "Proof-reads the song for things that usually sound wrong: held semitone clashes, notes outside the key or the instrument's range, muddy low intervals. You cannot hear, so run it after writing pitched parts.", &[], json!({})),
        tool("set_song", "Sets the title, tempo, key or time signature. Changing the time signature moves bar lines, not notes.", &[], json!({ "title": text(""), "bpm": num("30 to 260."), "key": text("Such as \"A minor\" or \"Eb major\"."), "time_signature": text("Such as 4/4, 3/4 or 6/8.") })),
        tool("add_track", &format!("Adds an instrument track and returns its id. Starts at -6 dB. Instruments:\n{list}"), &["instrument"], json!({ "instrument": instruments, "name": text("Short name a musician would use."), "volume": num("dB, -60 to 6."), "pan": num("-1 left to 1 right."), "reverb": num("Send, 0 to 1."), "delay": num("Send to tempo echoes, 0 to 1."), "eq": eq, "comp": comp })),
        tool("update_track", "Changes a track's sound or mix settings.", &["track"], json!({ "track": text("Track id or name."), "name": text(""), "instrument": instruments, "volume": num("dB, -60 to 6."), "pan": num("-1 to 1."), "mute": flag(""), "solo": flag(""), "reverb": num("0 to 1."), "delay": num("0 to 1."), "eq": eq, "comp": comp })),
        tool("delete_track", "Deletes a track and its clips.", &["track"], json!({ "track": text("Track id or name.") })),
        tool("write_clip", "Writes a clip of notes or drums on a track. Pass clip to replace an existing clip's contents.\n\nnotes: entries separated by \";\", each \"start length pitches velocity\". Start and length are in beats from the start of the clip (first beat is 0; in 4/4 the second bar starts at 4). Pitches are names joined by commas, with C4 as middle C. Fractions such as 1/3 work. Example, two bars: \"0 4 A2,E3,C4 72; 4 3.5 F2,C4,A3 70; 7.5 0.5 G3 60\".\n\ndrums: one string per drum, one character per step (16ths by default): X accent, x hit, o soft, . rest. Spaces and | are ignored. A short pattern repeats to fill the clip. Example: {\"kick\": \"X... ..x. x... ....\", \"snare\": \".... X... .... X..o\", \"hat\": \"x.o.\"}.", &["track", "bars"], json!({
            "track": text("Track id or name."), "clip": text("Id of a clip to replace."), "name": text("Such as \"Verse chords\"."), "start_bar": num("First bar is 1. Required for a new clip."), "bars": num("Length of the written pattern."), "repeat": num("How many times it plays back to back. Default 1."),
            "notes": text("See above."), "drums": { "type": "object", "additionalProperties": false, "properties": lanes }, "steps_per_beat": num("Drum grid: 4 for 16ths (default), 3 for triplets, 8 for 32nds."),
            "swing": num("0 to 1; 1 is full triplet swing on 16ths."), "humanize": num("0 to 1; small random timing and velocity changes. 0.2 to 0.4 suits played parts.") })),
        tool("update_clip", "Moves, extends or transforms a clip without rewriting its notes.", &["clip"], json!({ "clip": text("Clip id."), "track": text("Move to this track."), "name": text(""), "start_bar": num(""), "total_bars": num("New overall length; the pattern repeats to fill it."), "transpose": { "type": "integer", "description": "Semitones." }, "velocity_scale": num("Such as 0.8 for softer."), "quantize": num("Snap starts to this many beats, such as 0.25."), "swing": num("0 to 1."), "humanize": num("0 to 1.") })),
        tool("duplicate_clip", "Copies a clip, by default right after itself.", &["clip"], json!({ "clip": text("Clip id."), "start_bar": num("Where the copy goes.") })),
        tool("delete_clip", "Deletes a clip.", &["clip"], json!({ "clip": text("Clip id.") })),
        tool("set_sections", "Replaces the section markers shown above the timeline.", &["sections"], json!({ "sections": { "type": "array", "items": { "type": "object", "additionalProperties": false, "required": ["name", "start_bar", "bars"], "properties": { "name": text("Such as Verse or Chorus."), "start_bar": num(""), "bars": num("") } } } })),
        tool("set_loop", "Sets which bars repeat during playback and recording.", &[], json!({ "on": flag("Default true."), "start_bar": num(""), "bars": num("Length.") })),
        tool("set_master", "Adjusts the whole mix. A limiter after it already stops clipping.", &[], json!({ "volume": num("dB, -60 to 6."), "eq": eq, "comp": comp })),
        tool("transport", "Plays, stops, or starts recording the user's playing. record counts in, then records what the user plays on the given track; if the loop is on, every pass becomes a take. Call it last, once everything they need to hear is written.", &["action"], json!({ "action": { "type": "string", "enum": ["play", "stop", "record"] }, "from_bar": num("For play. Defaults to the loop start or the user's cursor."), "track": text("For record: the track the user will play."), "count_in": { "type": "integer", "description": "For record: bars of clicks first, 0 to 4." } })),
    ]
}

pub fn run(app: &Arc<App>, name: &str, a: &Value, group: &str) -> Res<String> {
    match name {
        "get_song" => app.song().describe(a["clip"].as_str()),
        "check_song" => Ok(app.song().check()),
        "transport" => {
            let action = a["action"].as_str().unwrap_or("");
            let args = match action {
                "play" => json!({ "from": a["from_bar"].as_f64().map(|b| (b - 1.0).max(0.0) * app.song().bar()) }),
                "record" => {
                    if app.clients.load(Relaxed) == 0 { return Err("Luna's window is not open, so nobody is there to play.".into()); }
                    json!({ "track": a["track"], "count_in": a["count_in"] })
                }
                "stop" => json!({}),
                _ => return Err("action must be play, stop or record.".into()),
            };
            app.command(action, &args, By::Ai, None).map(|d| d.text)
        }
        n if all().iter().any(|t| t.name == n) => app.command(n, a, By::Ai, Some(group)).map(|d| d.text),
        n => Err(format!("Unknown tool \"{n}\".")),
    }
}
