//! The built-in sounds. The engine, the AI and MIDI export all read this list.

pub struct Instrument { pub id: &'static str, pub label: &'static str, pub drums: bool, pub range: (u8, u8), pub gm: u8, pub about: &'static str }
const fn i(id: &'static str, label: &'static str, range: (u8, u8), gm: u8, about: &'static str) -> Instrument { Instrument { id, label, drums: false, range, gm, about } }

pub const INSTRUMENTS: &[Instrument] = &[
    i("piano", "Piano", (28, 100), 0, "acoustic piano; chords, melodies, anything"),
    i("epiano", "Electric piano", (33, 96), 4, "warm Rhodes-like keys; soul, lo-fi, neo-soul chords"),
    i("organ", "Organ", (36, 96), 16, "drawbar organ; sustained chords, gospel, rock"),
    i("pad", "Pad", (36, 90), 89, "soft slow-attack synth; long sustained chords"),
    i("strings", "Strings", (36, 96), 48, "string ensemble; sustained lines and chords"),
    i("lead", "Synth lead", (48, 96), 81, "bright lead; melodies and hooks"),
    i("trumpet", "Trumpet", (52, 94), 56, "bright brass with vibrato; bold melodies, fanfares, video-game leads"),
    i("pluck", "Pluck", (40, 96), 45, "short synth pluck; arpeggios and riffs"),
    i("guitar", "Guitar", (40, 84), 25, "plucked acoustic guitar; picking and strums"),
    i("bass", "Bass guitar", (28, 60), 33, "round finger bass; most styles"),
    i("synbass", "Synth bass", (24, 60), 38, "punchy filtered synth bass; electronic, funk"),
    i("sub808", "808 bass", (24, 55), 39, "long booming tuned 808; trap, hip-hop. One note at a time"),
    Instrument { id: "kit808", label: "808 drums", drums: true, range: (0, 127), gm: 25, about: "electronic TR-808 style drum machine" },
    Instrument { id: "kitrock", label: "Rock drums", drums: true, range: (0, 127), gm: 16, about: "big acoustic-style kit" },
];

pub const DRUMS: &[(&str, u8)] = &[
    ("kick", 36), ("rim", 37), ("snare", 38), ("clap", 39), ("lowtom", 41), ("hat", 42), ("midtom", 45), ("openhat", 46),
    ("hightom", 48), ("crash", 49), ("ride", 51), ("tambourine", 54), ("cowbell", 56), ("shaker", 70),
];

/// Finds a built-in instrument, or one from a sound pack.
pub fn instrument(id: &str) -> Option<&'static Instrument> { INSTRUMENTS.iter().find(|x| x.id == id).or_else(|| crate::fonts::instrument(id)) }
/// Turns what somebody wrote into an instrument's id: the id itself, or a recorded instrument's name such as "Violin".
pub fn find_instrument(name: &str) -> String {
    let t = name.trim();
    if instrument(t).is_some() { return t.into(); }
    crate::fonts::packs().into_iter().flat_map(|p| p.2).find(|i| i.label.eq_ignore_ascii_case(t)).map_or(t.into(), |i| i.id.into())
}
/// The same for a saved song, whose sound pack may not be on this computer.
pub fn instrument_or_missing(id: &str) -> &'static Instrument { instrument(id).or_else(|| crate::fonts::missing(id)).unwrap_or(&INSTRUMENTS[0]) }
pub fn is_drums(id: &str) -> bool { instrument(id).map_or(id.contains(":128:"), |x| x.drums) }
pub fn drum_pitch(name: &str) -> Option<u8> { DRUMS.iter().find(|d| d.0 == name).map(|d| d.1) }
pub fn drum_name(p: u8) -> Option<&'static str> { DRUMS.iter().find(|d| d.1 == p).map(|d| d.0) }

pub fn for_program(program: u8) -> &'static str {
    match program {
        0..=3 => "piano", 4..=7 => "epiano", 8..=15 => "pluck", 16..=23 => "organ", 24..=31 => "guitar", 32..=37 => "bass",
        38..=39 => "synbass", 40..=55 => "strings", 56..=63 => "trumpet", 64..=87 => "lead", 88..=95 => "pad", _ => "pluck",
    }
}
