//! What an agent can do in Levalune. MCP and the `levalune` command offer exactly the same list.
use crate::app::App;
use crate::fonts;
use crate::instruments::{DRUMS, INSTRUMENTS};
use crate::recipe;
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
    let instruments = text("A built-in instrument's id, or the id or name of a recorded or saved one from the sounds tool, such as Violin.");
    let names = |d: &str| json!({ "type": "array", "items": { "type": "string" }, "description": d });
    let lanes: serde_json::Map<String, Value> = DRUMS.iter().map(|d| (d.0.to_string(), json!({ "type": "string" }))).collect();
    let tool = |name, about: &str, required: &[&str], properties: Value| Tool { name, about: about.into(), reads: matches!(name, "guide" | "get_song" | "check_song" | "measure_mix" | "wait_for_user" | "sounds"), schema: json!({ "type": "object", "additionalProperties": false, "required": required, "properties": properties }) };
    let mut synth = json!({ "type": "object", "description": "A synthesizer voice from scratch, instead of sound.", "additionalProperties": false, "properties": {
        "saws": { "type": "integer", "description": "Stacked saw waves, 1 to 7. Default 1." }, "spread": num("How far the saws are detuned, 0 to 60 cents. Default 10; 20 is wide."), "saw": num("Level, 0 to 1. Default 1."), "square": num("Level, 0 to 1. Hollow."), "sine": num("Level, 0 to 1. Pure and round."), "sub": num("A sine an octave below, 0 to 1."),
        "decay": num("Seconds from the attack to the sustain level. Default 0.3."), "sustain": num("0 to 1. Default 0.8; 0 for plucks."), "cutoff": num("Filter in Hz, 40 to 18000. Default 4000; low is dark."), "sweep": num("How many octaves above cutoff the filter starts, -6 to 6. Negative opens up instead, like brass."), "fall": num("Seconds the sweep takes. Default 0.2."), "resonance": num("0 to 1; 0.6 squelches."), "vibrato": num("Cents, 0 to 100."), "drift": num("Slow filter movement, 0 to 1."), "drive": num("Filter distortion, 0 to 1.") } });
    let more = json!({ "width": num("Of the square, 0.05 to 0.5. Default 0.5; 0.25 and 0.125 are thin old-console sounds."), "noise": num("White noise through the filter, 0 to 1: breath, wind, snares, hats, risers."),
        "fm": num("Bends the sine with a second wave, 0 to 1; needs sine. 0.2 is glassy, 0.5 metallic, 0.9 harsh."), "fm_ratio": num("How fast that wave is, as a multiple of the note, 0.25 to 16. Default 2. Whole numbers are in tune (1 warm, 2 hollow, 14 tinkling); 1.41 or 3.5 ring like metal and bells."), "fm_fall": num("Seconds until it wears off, as when something is struck. Default 0.5; 0 never, for growls."),
        "drop": num("Semitones above the note where the pitch starts, -48 to 60. 36 makes a kick, 12 a tom or zap; negative rises into the note."), "drop_time": num("Seconds the drop takes. Default 0.05; 0.02 for kicks."),
        "lfo_filter": num("Octaves the filter opens and closes again and again above cutoff, -6 to 6: 4 with a low cutoff is a dubstep wobble. Starts open; negative starts closed."), "lfo_volume": num("The same for loudness, -1 to 1. Negative starts quiet: -0.7 with lfo_beats 1 pumps with the kick."), "lfo_beats": num("Beats for one such turn, in time with the song: 1, 0.5, 0.333, 0.25."), "lfo_hz": num("Or turns a second, 0.02 to 30. Default 4."),
        "vowel": text("Makes it sing: 1 to 8 of the letters a, e, i, o, u. One letter holds that vowel, for choirs; more are spoken one after the other in every lfo turn, such as oa for a talking bass or aeou for a robot. Needs saw, square or noise and a cutoff above 3000."),
        "arp": { "type": "array", "items": { "type": "integer" }, "description": "Up to 8 semitone steps that every key runs through quickly, such as [0, 4, 7] for a chip-style major chord." }, "arp_hz": num("Steps a second, 1 to 100. Default 30.") });
    if let (Some(all), Value::Object(more)) = (synth["properties"].as_object_mut(), more) { all.extend(more); }
    let list = INSTRUMENTS.iter().map(|i| format!("{}: {}", i.id, i.about)).collect::<Vec<_>>().join("\n");
    vec![
        tool("guide", "How to work with the user in Levalune and write music that sounds good there. Read it once before writing music.", &[], json!({})),
        tool("get_song", "Reads the song that is open: tempo, key, sections, tracks, mix settings and every note, plus what the user has selected, what they recorded last and whether they are watching. Pass clip to read all notes of one long clip.", &[], json!({ "clip": text("Clip id.") })),
        tool("check_song", "Proof-reads the song for things that usually sound wrong: held semitone clashes, notes outside the key or the instrument's range, muddy low intervals. You cannot hear, so run it after writing pitched parts.", &[], json!({})),
        tool("measure_mix", "Listens to the mix for you and reports loudness, peak and the level of lows, mids and highs, for the whole mix and each track and group alone. Also warns about parts that may sound sharp and parts that are covered by others.", &[], json!({ "start_bar": num("Default 1."), "bars": num("Default and most: 32."), "by_section": flag("Report every section of the song in one go, to compare a verse with a chorus. Leave out start_bar and bars.") })),
        tool("sounds", "Finds the instruments the user has saved, and recorded ones: real violins, brass, saxophones, choirs, ethnic instruments, more pianos, guitars and drum kits. Returns ids to use as instrument in add_track or update_track. Without query it lists the main set. Recorded instruments suit acoustic parts; the built-in ones suit electronic parts.", &[], json!({ "query": text("Words such as violin, sax, brass or drum kit.") })),
        tool("add_sounds", "Adds the instruments of a SoundFont (.sf2) file on this computer to Levalune, for all songs.", &["path"], json!({ "path": text("The .sf2 file.") })),
        tool("make_instrument", "Designs any sound: up to 4 layers that play as one instrument on one track, plus wobble, guitar amp, grit and hiss. The synth in a layer can make basses, leads, pads, bells, voices, wobbles, chip sounds, noise and drums from scratch. Use it when the user describes a sound or asks for sounds stacked together, and to change one (\"warmer\", \"less wobble\"). With track it changes what that track plays, keeping every setting you leave out; without, it adds a new track and returns its id. It starts from the instrument named in from, or else from the track's present sound. layers replaces all the layers, so include the ones to keep. Answers with the whole recipe.\n\nExample, lo-fi electric piano on a soft pad: {\"name\": \"Dusty keys\", \"layers\": [{\"sound\": \"epiano\", \"high_cut\": 3500}, {\"sound\": \"pad\", \"volume\": -9, \"attack\": 0.6}], \"wobble\": 0.35, \"drive\": 0.3, \"crush\": 0.2, \"noise\": 0.25}.\n\nA drum kit with a new kick and everything else from a built-in kit: {\"name\": \"Hard kit\", \"layers\": [{\"sound\": \"kitrock\", \"skip_drums\": [\"kick\"]}, {\"drums\": [\"kick\"], \"synth\": {\"saw\": 0, \"sine\": 1, \"drop\": 36, \"drop_time\": 0.02, \"decay\": 0.4}, \"transpose\": -28, \"volume\": 3}]}.", &[], json!({
            "track": text("Track id or name. Leave out for a new track."), "from": text("Instrument to start from: built-in, recorded or saved."), "name": text("What to call the sound."),
            "layers": { "type": "array", "description": "1 to 4, all pitched; or up to 12 in a drum kit, where a synth layer can be a drum of its own.", "items": { "type": "object", "additionalProperties": false, "properties": {
                "sound": text("A built-in instrument that is not itself layered, or a recorded one. Leave out when synth is given."),
                "synth": synth,
                "drums": names("Only in a drum kit: the drums this layer plays, such as kick. Required for a synth. transpose tunes it from C4."), "skip_drums": names("Only in a drum kit: the drums this layer leaves to other layers."),
                "volume": num("dB, -60 to 12. Default 0."), "pan": num("-1 to 1."), "transpose": num("Semitones, -36 to 36: 12 for an octave up, 0.08 to detune slightly. Tunes drum kits."), "attack": num("Seconds to fade in, 0 to 10."), "release": num("Seconds to ring on after the key is let go, 0.01 to 10."), "low_cut": num("Hz."), "high_cut": num("Hz; lower is darker.") } } },
            "volume": num("Of the whole instrument, dB. Default 0."), "wobble": num("Unsteady tape pitch, 0 to 1. 0.3 is lo-fi, 0.7 seasick."), "drive": num("Warm saturation, 0 to 1."), "amp": num("Guitar amplifier and speaker, 0 to 1: 0.2 crunch, 0.6 heavy, 0.9 lead. Play roots and fifths through it; full chords turn to mud."), "crush": num("Old-sampler grit, 0 to 1."), "noise": num("Hiss and vinyl dust while it plays, 0 to 1."), "chorus": num("Width and shimmer, 0 to 1."),
            "low_cut": num("Hz, 20 (off) to 2000."), "high_cut": num("Hz, 200 to 20000 (off)."), "mono": flag("One note at a time, for basses and leads.") })),
        tool("save_instrument", "Keeps a track's sound in My instruments, so it can be used in every song. Do it when the user likes a sound and wants to keep it.", &["track"], json!({ "track": text("Track id or name."), "name": text("Default: the sound's own name."), "replace": flag("Replace a saved one of the same name. Default false, which adds a number to the name.") })),
        tool("versions", "Saved versions of the open song. save keeps the song as it is now under a name. open switches to another version, even while playing, so the user can compare two; whatever was open is kept. Save one before you rework something the user liked.", &["action"], json!({ "action": { "type": "string", "enum": ["list", "save", "open"] }, "name": text("For save: a name that says what is different, such as \"Slower, no drums\"."), "id": text("For open: the version's id or name.") })),
        tool("edit_notes", "Changes only the notes that fit a rule, and leaves every other note exactly as it is. Use it instead of rewriting a clip. First say which notes (all given conditions must hold; none means every note), then what to do. Examples: vibrato on long notes {\"track\": \"Lead\", \"min_length\": 1, \"vib\": 35}; softer off-beats {\"track\": \"Hat\", \"position\": \"off_beat\", \"velocity\": -20}; a snare accent every bar {\"track\": \"Drums\", \"drums\": [\"snare\"], \"velocity\": 15}.", &[], json!({
            "track": text("Track id or name."), "tracks": names("Several tracks. Without track, tracks or clip: every track."), "clip": text("Only this clip."), "from_bar": num("First bar of the stretch."), "bars": num("Its length."),
            "position": { "type": "string", "enum": ["bar_start", "on_beat", "and", "off_beat"], "description": "bar_start: the first beat of a bar. on_beat: on any beat. and: halfway between beats. off_beat: anywhere except on a beat." },
            "min_length": num("In beats."), "max_length": num("In beats."), "low": text("Lowest pitch, such as C4."), "high": text("Highest pitch."), "min_velocity": num(""), "max_velocity": num(""), "drums": names("Only these drums, by name."),
            "velocity": num("Add this much, such as -15."), "velocity_scale": num("Multiply, such as 0.8."), "transpose": { "type": "integer", "description": "Semitones." }, "length": num("New length in beats."), "length_scale": num("Multiply lengths: 0.5 for short and detached."), "shift": num("Move by this many beats; 0.02 is a little late."), "humanize": num("0 to 1."),
            "in": num("Slide up into the note from this many semitones away, such as -2. 0 removes it."), "out": num("Fall away at the end, such as -5."), "vib": num("Vibrato in cents, such as 35. 0 for none."), "plain": flag("Remove slides and vibrato."), "delete": flag("Delete these notes.") })),
        tool("clear_bars", "Empties a stretch of bars on some or all tracks. Clips that reach outside it keep the rest.", &["from_bar", "bars"], json!({ "from_bar": num(""), "bars": num("Length."), "tracks": names("Only these. Default: all tracks.") })),
        tool("balance", "Sets faders by loudness, so you can say how much louder one part should be than another. Parts are tracks or whole groups. levels gives each track's loudness relative to the reference track, in LU: {\"Lead\": 3, \"Pad\": -8} puts the lead 3 above the reference and the pad 8 below. The reference keeps its fader.", &["reference", "levels"], json!({ "reference": text("Track or group, by id or name."), "levels": { "type": "object", "description": "Track or group, by id or name, to LU.", "additionalProperties": { "type": "number" } }, "start_bar": num("Where to listen. Default 1; pick bars where all of them play."), "bars": num("Default and most: 32.") })),
        tool("batch", "Makes many changes in one call: all of them or, if one fails, none. Much faster than separate calls when you know what you want to write. Steps run in order, and a later step can use the name of a track or clip made by an earlier one. Example: [{\"tool\": \"add_track\", \"args\": {\"instrument\": \"bass\", \"name\": \"Bass\"}}, {\"tool\": \"write_clip\", \"args\": {\"track\": \"Bass\", \"start_bar\": 1, \"bars\": 1, \"notes\": \"0 1 A1 95\"}}].", &["steps"], json!({ "steps": { "type": "array", "items": { "type": "object", "additionalProperties": false, "required": ["tool", "args"], "properties": { "tool": { "type": "string", "enum": crate::song::EDITS }, "args": { "type": "object", "description": "That tool's own arguments." } } } } })),
        tool("copy_section", "Copies everything in a range of bars to another place: clips, volume and filter changes, and the section marker. transpose moves pitched parts up or down, for a key change. Drums stay as they are.", &["from_bar", "bars", "to_bar"], json!({ "from_bar": num(""), "bars": num("Length."), "to_bar": num(""), "times": { "type": "integer", "description": "Copies back to back. Default 1." }, "transpose": { "type": "integer", "description": "Semitones." }, "tracks": { "type": "array", "items": { "type": "string" }, "description": "Only these. Default: all tracks." }, "replace": flag("Replace what is already there. Default false, which refuses."), "name": text("Name for the new section.") })),
        tool("automate", "Makes a setting change gradually while the song plays: swells, fades, filter sweeps, moving pans. Between the first and last point it follows a straight line from point to point; outside them the track's normal setting applies. Volume is in dB on top of the fader, so 0 means the fader's own level. A new line replaces lines of the same setting that it overlaps.", &["track", "setting", "points"], json!({ "track": text("Track id or name; or a group, or master for the whole mix (those two: volume, pan, low_cut and high_cut only)."), "setting": { "type": "string", "enum": crate::change::Knob::ALL.iter().map(|k| k.1).collect::<Vec<_>>() }, "points": text("bar value; bar value. Bars can have fractions: 25.5 is halfway through bar 25. Example, a filter opening over 8 bars: \"25 400; 33 20000\". Empty removes every change of this setting.") })),
        tool("set_tempo", "Replaces the tempo changes. From each bar on, the song runs at that bpm; gradual gets there smoothly from the change before it (or the song's starting tempo). To slow down only at the end: [{\"bar\": 45, \"bpm\": 158}, {\"bar\": 49, \"bpm\": 120, \"gradual\": true}]. The starting tempo is set with set_song.", &["changes"], json!({ "changes": { "type": "array", "items": { "type": "object", "additionalProperties": false, "required": ["bar", "bpm"], "properties": { "bar": num(""), "bpm": num("30 to 260."), "gradual": flag("Default false.") } } } })),
        tool("songs", "Lists the user's projects, starts a new one or opens another. A project holds one song. The open one is always saved first.", &["action"], json!({ "action": { "type": "string", "enum": ["list", "new", "open"] }, "id": text("For open: the project's id from the list.") })),
        tool("import_midi", "Adds the tracks of a MIDI file, as the user's own parts. In an empty song it also takes the file's tempo and time signature. Use new_song when the file is not meant for the song that is open.", &["path"], json!({ "path": text("The .mid file."), "new_song": flag("Start a new song first. Default false.") })),
        tool("export", "Writes the song to files and returns their paths: midi for Ableton and other music programs, wav for finished sound. A wav can hold the whole song or a loop that repeats without a gap, be split into parts that line up exactly and together are the mix, and have the format and loudness some other program, site or game asks for. An earlier export is kept unless you say replace.\n\nExample, a game's loop with an intro, in two layers: {\"what\": \"wav\", \"range\": \"intro_and_loop\", \"parts\": [\"Main\", \"Battle\"], \"rate\": 44100, \"bits\": 16, \"loudness\": -16}.", &["what"], json!({ "what": { "type": "string", "enum": ["midi", "wav"] }, "track": text("One file with only this track or group."), "to": text("Folder or file name. Default: the exports folder beside the user's songs. With parts, each part's name is added to the file name."),
            "range": { "type": "string", "enum": ["song", "loop", "intro_and_loop"], "description": "For wav. song: from bar 1 until the last note has faded; the default. loop: only the bars marked with set_loop, and the whole file repeats without a gap. intro_and_loop: from bar 1 to the end of the marked bars, with the loop marked in the file, so that samplers and game engines play the intro once and then repeat." },
            "parts": names("For wav: a file for each. Either groups (every group, and every track outside one), or tracks (every track), or the names of certain tracks and groups. All files are equally long."),
            "rate": { "type": "integer", "enum": crate::export::RATES, "description": "For wav, samples a second. Default 48000; 44100 is usual for music, 48000 for video." }, "bits": { "type": "integer", "enum": [16, 24], "description": "For wav. Default 24; 16 for finished files." }, "mono": flag("For wav: one channel. Default false."),
            "loudness": num("For wav: LUFS to bring the whole mix to, -40 to -6, without clipping; parts keep their balance. About -14 for music online, -16 for phones and podcasts, -23 for TV. Left out, it stays as it is."), "replace": flag("Write over an earlier export of the same name. Only when the user wants that one updated. Default false.") })),
        tool("set_song", "Sets the title, tempo, key or time signature. Changing the time signature moves bar lines, not notes.", &[], json!({ "title": text(""), "bpm": num("30 to 260."), "key": text("Such as \"A minor\" or \"Eb major\"."), "time_signature": text("Such as 4/4, 3/4 or 6/8.") })),
        tool("add_track", &format!("Adds an instrument track and returns its id. Starts at -6 dB. Instruments:\n{list}"), &["instrument"], json!({ "instrument": instruments, "name": text("Short name a musician would use."), "volume": num("dB, -60 to 6."), "pan": num("-1 left to 1 right."), "reverb": num("Send, 0 to 1."), "delay": num("Send to tempo echoes, 0 to 1."), "eq": eq, "comp": comp, "group": text("Group to put it in, by id or name.") })),
        tool("update_track", "Changes a track's sound or mix settings.", &["track"], json!({ "track": text("Track id or name."), "name": text(""), "instrument": instruments, "volume": num("dB, -60 to 6."), "pan": num("-1 to 1."), "mute": flag(""), "solo": flag(""), "reverb": num("0 to 1."), "delay": num("0 to 1."), "eq": eq, "comp": comp, "group": text("Group to move it into, by id or name. Empty takes it out of its group.") })),
        tool("delete_track", "Deletes a track and its clips.", &["track"], json!({ "track": text("Track id or name.") })),
        tool("group_tracks", "Puts tracks in a group, such as all drums or all keys. They play into one channel with its own volume, EQ and compression, and can be muted or soloed together; each track keeps its own settings too. Returns the group's id. With group, adds to one that exists.", &["tracks"], json!({ "tracks": names("Track ids or names."), "name": text("Such as Drums."), "group": text("An existing group, by id or name.") })),
        tool("update_group", "Changes what a group does to all of its tracks together.", &["group"], json!({ "group": text("Group id or name."), "name": text(""), "volume": num("dB, -60 to 6. Default 0."), "pan": num("-1 left to 1 right. Moves everything in the group, which keeps its own spread."), "mute": flag(""), "solo": flag(""), "eq": eq, "comp": comp })),
        tool("ungroup", "Takes a group apart. Its tracks stay; the group's volume, EQ and compression go.", &["group"], json!({ "group": text("Group id or name.") })),
        tool("write_clip", "Writes a clip of notes or drums on a track. Pass clip to replace an existing clip's contents.\n\nnotes: entries separated by \";\", each \"start length pitches velocity\". Start and length are in beats from the start of the clip (first beat is 0; in 4/4 the second bar starts at 4). Pitches are names joined by commas, with C4 as middle C. Fractions such as 1/3 work. Example, two bars: \"0 4 A2,E3,C4 72; 4 3.5 F2,C4,A3 70; 7.5 0.5 G3 60\". After the velocity a note can have in-2 (slides up into the pitch from 2 semitones below), out-5 (falls 5 semitones as it ends) and vib40 (vibrato, 40 cents deep; vib0 for none). Example: \"0 3 A5 105 in-2 vib45\". Used on a few long or important notes these make a melody sing.\n\ndrums: one string per drum, one character per step (16ths by default): X accent, x hit, o soft, . rest. Spaces and | are ignored. A short pattern repeats to fill the clip. Example: {\"kick\": \"X... ..x. x... ....\", \"snare\": \".... X... .... X..o\", \"hat\": \"x.o.\"}.", &["track", "bars"], json!({
            "track": text("Track id or name."), "clip": text("Id of a clip to replace."), "name": text("Such as \"Verse chords\"."), "start_bar": num("First bar is 1. Required for a new clip."), "bars": num("Length of the written pattern."), "repeat": num("How many times it plays back to back. Default 1."),
            "notes": text("See above."), "drums": { "type": "object", "additionalProperties": false, "properties": lanes }, "steps_per_beat": num("Drum grid: 4 for 16ths (default), 3 for triplets, 8 for 32nds."),
            "swing": num("0 to 1; 1 is full triplet swing on 16ths."), "humanize": num("0 to 1; small random timing and velocity changes. 0.2 to 0.4 suits played parts.") })),
        tool("update_clip", "Moves, extends or transforms a clip without rewriting its notes.", &["clip"], json!({ "clip": text("Clip id."), "track": text("Move to this track."), "name": text(""), "start_bar": num(""), "total_bars": num("New overall length; the pattern repeats to fill it."), "transpose": { "type": "integer", "description": "Semitones." }, "velocity_scale": num("Such as 0.8 for softer."), "quantize": num("Snap starts to this many beats, such as 0.25."), "swing": num("0 to 1."), "humanize": num("0 to 1.") })),
        tool("duplicate_clip", "Copies a clip, by default right after itself.", &["clip"], json!({ "clip": text("Clip id."), "start_bar": num("Where the copy goes.") })),
        tool("delete_clip", "Deletes a clip.", &["clip"], json!({ "clip": text("Clip id.") })),
        tool("set_sections", "Replaces the section markers shown above the timeline. Give a section its own key when the song changes key there; check_song then judges its notes by that key.", &["sections"], json!({ "sections": { "type": "array", "items": { "type": "object", "additionalProperties": false, "required": ["name", "start_bar", "bars"], "properties": { "name": text("Such as Verse or Chorus."), "start_bar": num(""), "bars": num(""), "key": text("Only if it differs from the song's key.") } } } })),
        tool("set_loop", "Sets which bars repeat during playback and recording.", &[], json!({ "on": flag("Default true."), "start_bar": num(""), "bars": num("Length.") })),
        tool("set_master", "Adjusts the whole mix. A limiter after it already stops clipping.", &[], json!({ "volume": num("dB, -60 to 6."), "pan": num("-1 left to 1 right, for the whole song. Default 0; finished music stays there."), "eq": eq, "comp": comp })),
        tool("transport", "Plays, stops, or starts recording the user's playing. record counts in, then records what the user plays on the given track; if the loop is on, every pass becomes a take. play and record open Levalune's window if it is closed. Call it last, once everything they need to hear is written.", &["action"], json!({ "action": { "type": "string", "enum": ["play", "stop", "record"] }, "from_bar": num("For play. Defaults to the user's cursor. From before the loop, the song plays into it and then repeats it; to hear only the loop, give its first bar."), "track": text("For record: the track the user will play."), "count_in": { "type": "integer", "description": "For record: bars of clicks first, 0 to 4." } })),
        tool("wait_for_user", "Waits until the user finishes recording or changes something, then says what they did. Use it after starting a recording, or to take turns. Returns after the given time if nothing happens; call it again to keep waiting.", &[], json!({ "seconds": num("How long to wait, 1 to 50. Default 45.") })),
        tool("open_window", "Shows Levalune's window to the user. Everything except playing and recording works without it.", &[], json!({})),
        tool("undo", "Takes back your own last set of changes. It never undoes anything the user did.", &[], json!({})),
    ]
}

/// Makes sure somebody can see and hear Levalune.
fn show(app: &Arc<App>) -> Res<()> {
    if app.clients.load(Relaxed) > 0 { if let Some(w) = app.window.get() { w(); } return Ok(()); }
    app.window.get().ok_or("Levalune's window is not open, so nobody is there to see or play.")?();
    for _ in 0..150 { if app.clients.load(Relaxed) > 0 { return Ok(()); } std::thread::sleep(Duration::from_millis(100)); }
    Err("Levalune's window did not open. Ask the user to open Levalune.".into())
}

/// The bars to listen to, and the tracks that can be heard in them.
fn range<'a>(song: &'a Song, a: &Value) -> Res<(f64, f64, Vec<&'a Track>)> {
    let bar = song.bar();
    let from = (a["start_bar"].as_f64().unwrap_or(1.0) - 1.0).max(0.0) * bar;
    let to = (from + a["bars"].as_f64().unwrap_or(32.0).clamp(0.25, 32.0) * bar).min(song.end());
    if to <= from { return Err("There is nothing to measure there.".into()); }
    Ok((from, to, song.tracks.iter().filter(|t| !song.muted(t) && song.clips.iter().any(|c| c.track == t.id && c.start < to && c.start + c.length > from)).collect()))
}
fn mix(song: &Song, a: &Value) -> Res<String> {
    if a["by_section"] == true { return sections(song); }
    let (bar, (from, to, tracks)) = (song.bar(), range(song, a)?);
    let line = |name: String, m: &engine::Measure| if m.lufs < -69.0 { format!("{name}: silent here") } else { format!("{name}: {:.1} LUFS, peak {:.1} dB, low {:.0}, mid {:.0}, high {:.0} dB", m.lufs, m.peak, m.bands[0], m.bands[1], m.bands[2]) };
    let (whole, heard) = std::thread::scope(|s| { let w = s.spawn(|| engine::measure(&engine::bounce_part(song, from, to, 0.5))); (w.join().unwrap(), listen::tracks(song, &tracks, from, to)) });
    let mut o = vec![format!("Bars {}-{}", from / bar + 1.0, (to / bar).ceil()), line("Whole mix".into(), &whole)];
    o.extend(heard.iter().map(|h| line(format!("{} \"{}\"", h.id, h.name), &h.measure)));
    let groups: Vec<_> = song.groups.iter().filter(|g| tracks.iter().any(|t| t.group.as_ref() == Some(&g.id))).collect();
    o.extend(listen::groups(song, &groups, from, to).iter().map(|h| line(format!("Group {} \"{}\"", h.id, h.name), &h.measure)));
    let tempo = song.tempo();
    // Seconds into the listening back to bars, near enough to point at.
    let bar_at = |secs: f64| { let mut b = from; while b < to && tempo.seconds(from, b + 0.5) <= secs { b += 0.5; } b / bar + 1.0 };
    o.extend(listen::warnings(&heard, bar_at).iter().map(|w| format!("- {w}")));
    Ok(o.join("\n"))
}
/// Every section side by side: one line each for how loud it is and how loud its parts are.
fn sections(song: &Song) -> Res<String> {
    let (bar, end) = (song.bar(), song.end());
    let mut list: Vec<(String, f64, f64)> = song.sections.iter().filter(|s| s.start < end).map(|s| (s.name.clone(), s.start, (s.start + s.length).min(end))).collect();
    // Without markers, eight bars at a time.
    if list.is_empty() { let step = bar * 8.0; list = (0..(end / step).ceil() as usize).map(|i| ("Part".into(), i as f64 * step, ((i + 1) as f64 * step).min(end))).collect(); }
    if list.is_empty() { return Err("There is nothing to measure yet.".into()); }
    if list.iter().map(|s| s.2).fold(0.0, f64::max) > 400.0 * bar { return Err("This song is too long to measure in one go. Use start_bar and bars.".into()); }
    let spans: Vec<(f64, f64)> = list.iter().map(|s| (s.1, s.2)).collect();
    let (from, to) = spans.iter().fold((f64::MAX, 0f64), |a, s| (a.0.min(s.0), a.1.max(s.1)));
    let tracks: Vec<&Track> = song.tracks.iter().filter(|t| !song.muted(t) && song.clips.iter().any(|c| c.track == t.id)).collect();
    let (whole, heard) = std::thread::scope(|s| {
        let w = s.spawn(|| { let audio = engine::bounce_part(song, from, to, 0.5); listen::cut(song, &audio, from, &spans).into_iter().map(engine::measure).collect::<Vec<_>>() });
        let h = listen::parts(song, &tracks, &spans);
        (w.join().unwrap(), h)
    });
    let tempo = song.tempo();
    let mut o = vec!["Loudness in LUFS, section by section. Tracks are measured alone.".to_string()];
    for (((name, a, b), w), mut h) in list.iter().zip(&whole).zip(heard) {
        // A part that only rings on from the section before does not count as playing here.
        h.retain(|h| song.track_notes(&h.id).iter().any(|n| n.s < b - 0.01 && n.s + n.d > a + 0.01));
        let part = |h: &listen::Heard| if h.measure.lufs < -69.0 { None } else { Some(format!("{} {:.1}", h.name, h.measure.lufs)) };
        let playing: Vec<String> = h.iter().filter_map(part).collect();
        o.push(format!("{name}, bars {}-{}: whole mix {}. {}", a / bar + 1.0, (b / bar).ceil(), if w.lufs < -69.0 { "silent".into() } else { format!("{:.1}, peak {:.1} dB, low {:.0}, mid {:.0}, high {:.0} dB", w.lufs, w.peak, w.bands[0], w.bands[1], w.bands[2]) }, if playing.is_empty() { "Nothing plays.".into() } else { playing.join(", ") }));
        let bar_at = |secs: f64| { let mut x = *a; while x < *b && tempo.seconds(*a, x + 0.5) <= secs { x += 0.5; } x / bar + 1.0 };
        o.extend(listen::warnings(&h, bar_at).iter().map(|w| format!("  - {w}")));
    }
    Ok(o.join("\n"))
}
/// Saved and recorded instruments that fit some words, or the main set.
fn sounds(query: &str) -> String {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(|w| w.trim_end_matches('s').to_string()).collect();
    let (mut out, mut more) = (vec![], 0);
    let mine: Vec<String> = recipe::saved().iter().filter(|r| { let t = format!("{} saved my instrument", r.name).to_lowercase(); words.iter().all(|w| t.contains(w.as_str())) }).map(|r| format!("{}{}", recipe::MINE, r.name)).collect();
    if !mine.is_empty() { out.push(format!("My instruments, saved by the user\n  {}", mine.join("; "))); }
    for (stem, label, list) in fonts::packs() {
        let mut groups: Vec<(&str, Vec<String>)> = vec![];
        for i in list {
            let family = fonts::family(i);
            let text = format!("{} {family} {label} {}", i.label, i.id).to_lowercase();
            // Alternative takes of the same instruments only show when asked for.
            if words.is_empty() && !i.drums && i.id.split(':').nth(1) != Some("0") { more += 1; continue; }
            if !words.iter().all(|w| text.contains(w.as_str())) { continue; }
            if out.len() + groups.iter().map(|g| g.1.len()).sum::<usize>() >= 400 { more += 1; continue; }
            let line = format!("{} {}", i.id, i.label);
            match groups.iter_mut().find(|g| g.0 == family) { Some(g) => g.1.push(line), None => groups.push((family, vec![line])) }
        }
        if !groups.is_empty() { out.push(format!("{label} ({stem})\n{}", groups.iter().map(|g| format!("  {}: {}", g.0, g.1.join("; "))).collect::<Vec<_>>().join("\n"))); }
    }
    if out.is_empty() { return if words.is_empty() { "No recorded instruments are installed. The user can add a SoundFont (.sf2) file, or you can with add_sounds.".into() } else { format!("Nothing matches \"{query}\". Try one simpler word, or no query to see the main set.") }; }
    if more > 0 { out.push(format!("{more} more not shown. Search by name to see them.")); }
    out.join("\n")
}
fn balance(app: &Arc<App>, a: &Value, group: &str) -> Res<String> {
    let song = app.song();
    let (from, to, tracks) = range(&song, a)?;
    // Anything with a fader: a track, or a group.
    struct Fader<'a> { id: &'a str, name: &'a str, volume: f64, group: bool }
    let all: Vec<Fader> = song.tracks.iter().map(|t| Fader { id: &t.id, name: &t.name, volume: t.volume, group: false }).chain(song.groups.iter().map(|g| Fader { id: &g.id, name: &g.name, volume: g.bus.volume, group: true })).collect();
    let find = |r: &str| all.iter().find(|t| t.id == r).or_else(|| all.iter().find(|t| t.name.eq_ignore_ascii_case(r))).ok_or(format!("No track or group \"{r}\"."));
    let base = find(a["reference"].as_str().ok_or("balance needs reference.")?)?;
    let want = a["levels"].as_object().filter(|l| !l.is_empty()).ok_or("balance needs levels, such as {\"Lead\": 3}.")?;
    let mut goals = vec![];
    for (k, v) in want { let t = find(k)?; if t.id == base.id { return Err("The reference is what the others are compared to, so leave it out of levels.".into()); } if [(t, base), (base, t)].iter().any(|(t, g)| song.tracks.iter().any(|x| x.id == t.id && x.group.as_deref() == Some(g.id))) { return Err(format!("\"{}\" and \"{}\" are a group and a track inside it, so one cannot be balanced against the other.", t.name, base.name)); } goals.push((t, v.as_f64().ok_or("Levels are numbers, in LU.")?)); }
    let wanted = |id: &str| id == base.id || goals.iter().any(|g| g.0.id == id);
    let groups: Vec<_> = song.groups.iter().filter(|g| wanted(&g.id) && tracks.iter().any(|t| t.group.as_ref() == Some(&g.id))).collect();
    let mut heard = listen::groups(&song, &groups, from, to);
    heard.extend(listen::tracks(&song, &tracks.into_iter().filter(|t| wanted(&t.id)).collect::<Vec<_>>(), from, to));
    let level = |t: &Fader| heard.iter().find(|h| h.id == t.id).map(|h| h.measure.lufs).filter(|l| *l > -69.0).ok_or(format!("\"{}\" is silent in those bars. Listen where it plays (start_bar, bars).", t.name));
    let zero = level(base)?;
    let (mut steps, mut said) = (vec![], vec![]);
    for (t, lu) in goals {
        let to = t.volume + zero + lu - level(t)?;
        let set = ((to * 10.0).round() / 10.0).clamp(-60.0, 6.0);
        steps.push(if t.group { json!({ "tool": "update_group", "args": { "group": t.id, "volume": set } }) } else { json!({ "tool": "update_track", "args": { "track": t.id, "volume": set } }) });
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
        "sounds" => Ok(sounds(a["query"].as_str().unwrap_or(""))),
        "save_instrument" => done(app.command(name, a, By::Ai, Some(group))),
        "add_sounds" => app.add_sounds(std::path::Path::new(need("path")?)),
        "versions" => match a["action"].as_str().unwrap_or("") {
            "list" => Ok(app.versions().as_array().into_iter().flatten().map(|v| format!("{} \"{}\"{}, {} bars, {} tracks{}", v["id"].as_str().unwrap_or(""), v["name"].as_str().unwrap_or(""), v["by"].as_str().filter(|b| !b.is_empty()).map_or(String::new(), |b| format!(" by {b}")), v["bars"], v["tracks"], if v["current"] == true { " (what is open now)" } else { "" })).collect::<Vec<_>>().join("\n")).map(|t| if t.is_empty() { "This song has no saved versions yet.".into() } else { format!("Newest first:\n{t}") }),
            "save" => done(app.command("save_version", &json!({ "name": a["name"] }), By::Ai, Some(group))),
            "open" => done(app.command("open_version", &json!({ "id": need("id")? }), By::Ai, Some(group))),
            _ => Err("action must be list, save or open.".into()),
        },
        "undo" => app.undo_own(key),
        "open_window" => show(app).map(|_| "Levalune is on screen.".into()),
        "wait_for_user" => Ok(match app.wait(known, Duration::from_secs_f64(a["seconds"].as_f64().unwrap_or(45.0).clamp(1.0, 50.0))) {
            Some(t) => { *heard = true; format!("The user is done. {t}") }
            None if app.recording() => "They are still recording. Call this again.".into(),
            None => "Nothing yet. Call this again to keep waiting.".into(),
        }),
        "songs" => match a["action"].as_str().unwrap_or("") {
            "list" => Ok(app.list().as_array().into_iter().flatten().map(|s| format!("{} \"{}\", {} tracks", s["id"].as_str().unwrap_or(""), s["title"].as_str().unwrap_or(""), s["tracks"])).collect::<Vec<_>>().join("\n")).map(|t| if t.is_empty() { "No saved projects yet.".into() } else { format!("Newest first:\n{t}") }),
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
        "export" => app.export(a).map(|e| e.text()),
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
