//! Reading and writing .mid files.
use crate::change::{Knob, value};
use crate::instruments::{self, is_drums};
use crate::song::{Imported, Note, Song};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, Track, TrackEvent, TrackEventKind, num::*};

const PPQ: u16 = 480;

pub fn write(song: &Song, only: Option<&str>) -> Vec<u8> {
    fn finish(mut ev: Vec<(u32, u8, TrackEventKind)>) -> Track {
        ev.sort_by_key(|e| (e.0, e.1));
        let mut last = 0;
        let mut t: Track = ev.into_iter().map(|(at, _, kind)| { let delta = u28::new(at - last); last = at; TrackEvent { delta, kind } }).collect();
        t.push(TrackEvent { delta: 0.into(), kind: TrackEventKind::Meta(MetaMessage::EndOfTrack) });
        t
    }
    let tick = |b: f64| (b * PPQ as f64).round().max(0.0) as u32;
    let meta = |m| TrackEventKind::Meta(m);
    let mut head = vec![
        (0, 0, meta(MetaMessage::TrackName(song.title.as_bytes()))),
        (0, 0, meta(MetaMessage::TimeSignature(song.time_sig.0, song.time_sig.1.trailing_zeros() as u8, 24, 8))),
    ];
    // MIDI knows only sudden tempo changes, so a gradual one becomes a staircase of 16ths.
    let tempo = song.tempo();
    let mut said = 0;
    let mut say = |b: f64| { let us = (6e7 / tempo.bpm(b)).round() as u32; if us != said { said = us; head.push((tick(b), 0, meta(MetaMessage::Tempo(u24::new(us))))); } };
    say(0.0);
    for (i, c) in song.tempo.iter().enumerate() {
        if c.gradual { let mut b = i.checked_sub(1).map_or(0.0, |p| song.tempo[p].at); while b < c.at { say(b); b += 0.25; } }
        say(c.at);
    }
    head.extend(song.sections.iter().map(|s| (tick(s.start), 1, meta(MetaMessage::Marker(s.name.as_bytes())))));
    let mut smf = Smf::new(Header { format: Format::Parallel, timing: Timing::Metrical(u15::new(PPQ)) });
    smf.tracks.push(finish(head));
    let mut melodic = 0;
    for t in song.tracks.iter().filter(|t| only.is_none_or(|id| t.id == id)) {
        let ch = if is_drums(&t.instrument) { 9 } else { let c = [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15][melodic % 15]; melodic += 1; c };
        let msg = |message| TrackEventKind::Midi { channel: u4::new(ch), message };
        let cc = |c: u8, v: f64| msg(MidiMessage::Controller { controller: u7::new(c), value: u7::new(v.round().clamp(0.0, 127.0) as u8) });
        let mut ev = vec![
            (0, 0, meta(MetaMessage::TrackName(t.name.as_bytes()))),
            (0, 1, msg(MidiMessage::ProgramChange { program: u7::new(instruments::instrument(&t.instrument).map_or(0, |i| i.gm)) })),
            (0, 1, cc(7, 100.0 * 10f64.powf((t.volume + 6.0) / 40.0))),
            (0, 1, cc(10, (t.pan + 1.0) * 63.5)),
        ];
        // Volume lines become expression and pan lines pan; other settings have no common MIDI name.
        for (set, c, rest) in [(Knob::Volume, 11, 0.0), (Knob::Pan, 10, t.pan)] {
            let as_cc = |v: f64| if set == Knob::Volume { 127.0 * 10f64.powf(v.min(0.0) / 40.0) } else { (v + 1.0) * 63.5 };
            for l in t.curves.iter().filter(|l| l.set == set) {
                let ((mut b, end), mut said) = (l.span(), -1.0);
                while b <= end { let v = as_cc(value(&t.curves, set, b).unwrap_or(rest)).round(); if v != said { said = v; ev.push((tick(b), 1, cc(c, v))); } b += 0.125; }
                ev.push((tick(end) + 1, 1, cc(c, as_cc(rest))));
            }
        }
        let notes = song.track_notes(&t.id);
        if notes.iter().any(|n| n.x.is_some_and(|x| x.from != 0.0 || x.to != 0.0)) { for (c, v) in [(101, 0.0), (100, 0.0), (6, 24.0), (38, 0.0)] { ev.push((0, 1, cc(c, v))); } }
        for n in notes {
            let on = tick(n.s);
            let mut level = None;
            if let Some(x) = n.x {
                let wheel = |s: f32| msg(MidiMessage::PitchBend { bend: midly::PitchBend(u14::new((8192.0 + s as f64 / 24.0 * 8191.0).round() as u16)) });
                let secs = tempo.seconds(n.s, n.s + n.d) as f32;
                if x.from != 0.0 || x.to != 0.0 {
                    let steps = (n.d * 32.0).ceil().clamp(4.0, 512.0) as usize;
                    for i in 0..steps { let f = i as f32 / steps as f32; ev.push((tick(n.s + n.d * f as f64), 2, wheel(crate::synth::slide(&x, secs * f, secs * (1.0 - f))))); }
                    level = Some((tick(n.s + n.d).max(on + 1), 2, wheel(0.0))); // after the note has ended
                }
            }
            ev.push((on, 3, msg(MidiMessage::NoteOn { key: u7::new(n.p), vel: u7::new(n.v) })));
            ev.push((tick(n.s + n.d).max(on + 1), 2, msg(MidiMessage::NoteOff { key: u7::new(n.p), vel: u7::new(0) })));
            ev.extend(level);
        }
        smf.tracks.push(finish(ev));
    }
    let mut out = Vec::new();
    smf.write_std(&mut out).expect("writing to memory");
    out
}

/// `tempo` lists the changes after the first: beat and BPM.
pub struct File { pub bpm: Option<f64>, pub tempo: Vec<(f64, f64)>, pub time_sig: Option<(u8, u8)>, pub tracks: Vec<Imported> }

pub fn parse(bytes: &[u8]) -> Result<File, String> {
    let smf = Smf::parse(bytes).map_err(|_| "This doesn't look like a MIDI file, or it is damaged.".to_string())?;
    let Timing::Metrical(ppq) = smf.header.timing else { return Err("This MIDI file uses SMPTE timing, which is not supported.".into()) };
    let ppq = ppq.as_int().max(1) as f64;
    let mut file = File { bpm: None, tempo: vec![], time_sig: None, tracks: vec![] };
    for track in &smf.tracks {
        let (mut t, mut name) = (0u64, String::new());
        let mut chans: [(u8, Vec<Note>); 16] = Default::default();
        let mut open: Vec<(usize, u8, usize)> = vec![];
        for e in track {
            t += e.delta.as_int() as u64;
            let now = t as f64 / ppq;
            match e.kind {
                TrackEventKind::Meta(MetaMessage::TrackName(n)) if name.is_empty() => name = String::from_utf8_lossy(n).replace('\0', "").trim().to_string(),
                TrackEventKind::Meta(MetaMessage::Tempo(us)) if us.as_int() > 0 => {
                    let bpm = (6e9 / us.as_int() as f64).round() / 100.0;
                    if file.bpm.is_none() { file.bpm = Some(bpm); } else if file.tempo.last().map_or(file.bpm != Some(bpm), |l| l.1 != bpm && now - l.0 >= 0.01) { file.tempo.push((now, bpm)); }
                }
                TrackEventKind::Meta(MetaMessage::TimeSignature(n, d, ..)) if file.time_sig.is_none() && d < 5 => file.time_sig = Some((n, 1 << d)),
                TrackEventKind::Midi { channel, message } => {
                    let c = channel.as_int() as usize;
                    let mut close = |key: u8, chans: &mut [(u8, Vec<Note>); 16]| if let Some(i) = open.iter().position(|o| o.0 == c && o.1 == key) {
                        let (_, _, at) = open.remove(i);
                        let n = &mut chans[c].1[at];
                        n.d = (now - n.s).max(0.02);
                    };
                    match message {
                        MidiMessage::NoteOn { key, vel } if vel > 0 => {
                            chans[c].1.push(Note { p: key.as_int(), s: now, d: 0.0, v: vel.as_int(), x: None });
                            open.push((c, key.as_int(), chans[c].1.len() - 1));
                        }
                        MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => close(key.as_int(), &mut chans),
                        MidiMessage::ProgramChange { program } => chans[c].0 = program.as_int(),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        for (c, _, at) in open { let n = &mut chans[c].1[at]; n.d = (t as f64 / ppq - n.s).max(0.02); }
        let used = chans.iter().filter(|c| !c.1.is_empty()).count();
        for (c, (program, notes)) in chans.into_iter().enumerate().filter(|(_, c)| !c.1.is_empty()) {
            let instrument = if c == 9 { "kitrock" } else { instruments::for_program(program) };
            let label = instruments::instrument(instrument).unwrap().label;
            file.tracks.push(Imported { name: if used > 1 || name.is_empty() { label.into() } else { name.clone() }, instrument: instrument.into(), notes });
        }
    }
    if file.tracks.is_empty() { return Err("This MIDI file has no notes in it.".into()); }
    Ok(file)
}
