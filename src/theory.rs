pub const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// C4 = 60. (Ableton calls the same key C3; files carry the number, so nothing shifts.)
pub fn pitch_name(p: u8) -> String { format!("{}{}", NAMES[p as usize % 12], p as i32 / 12 - 1) }

fn letter(c: char) -> Option<i32> { Some(match c.to_ascii_uppercase() { 'C' => 0, 'D' => 2, 'E' => 4, 'F' => 5, 'G' => 7, 'A' => 9, 'B' => 11, _ => return None }) }
fn accidental(c: char) -> Option<i32> { match c { '#' | '♯' => Some(1), 'b' | '♭' => Some(-1), _ => None } }

pub fn parse_pitch(text: &str) -> Option<u8> {
    let t = text.trim();
    if let Ok(n) = t.parse::<u8>() { return (n <= 127).then_some(n); }
    let mut it = t.chars().peekable();
    let mut p = letter(it.next()?)?;
    while let Some(a) = it.peek().copied().and_then(accidental) { p += a; it.next(); }
    let octave: i32 = it.collect::<String>().parse().ok()?;
    if !(-1..=9).contains(&octave) { return None; }
    u8::try_from(p + (octave + 1) * 12).ok().filter(|p| *p <= 127)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Key { pub root: u8, pub minor: bool, pub name: String }
impl Key {
    pub fn up(&self, semitones: i32) -> Key {
        if semitones % 12 == 0 { return self.clone(); }
        let root = (self.root as i32 + semitones).rem_euclid(12) as u8;
        // The spelling with fewer sharps or flats.
        let flat = if self.minor { ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "G#", "A", "Bb", "B"] } else { ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"] };
        Key { root, minor: self.minor, name: format!("{} {}", flat[root as usize], if self.minor { "minor" } else { "major" }) }
    }
    pub fn contains(&self, p: u8) -> bool {
        let s: &[u8] = if self.minor { &[0, 2, 3, 5, 7, 8, 10] } else { &[0, 2, 4, 5, 7, 9, 11] };
        s.contains(&((p + 12 - self.root) % 12))
    }
}

pub fn parse_key(text: &str) -> Option<Key> {
    let t = text.trim();
    let mut it = t.chars().peekable();
    let first = it.next()?;
    let mut root = letter(first)?;
    let mut name = first.to_ascii_uppercase().to_string();
    if let Some(a) = it.peek().copied().and_then(accidental) { root += a; name.push(it.next()?); }
    let mode = it.collect::<String>();
    let minor = match mode.trim() { "" | "M" => false, "m" => true, x => match x.to_ascii_lowercase().as_str() { "maj" | "major" => false, "min" | "minor" => true, _ => return None } };
    Some(Key { root: root.rem_euclid(12) as u8, minor, name: format!("{name} {}", if minor { "minor" } else { "major" }) })
}

/// What starting or ending on the home note is worth, next to a match of 1 for a perfect profile.
const HOME: f64 = 0.08;
/// Krumhansl key finding: compare how long each pitch class sounds with each key's profile. Tunes also tend to start
/// from home and come to rest there, so give the notes in order, with the lowest of a closing chord last.
pub fn detect_key(notes: impl Iterator<Item = (u8, f64)>) -> Option<Key> {
    const MAJ: [f64; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
    const MIN: [f64; 12] = [6.33, 2.68, 3.52, 5.38, 2.6, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];
    let (mut w, mut n, mut ends) = ([0f64; 12], 0, [0u8; 2]);
    for (p, d) in notes { w[p as usize % 12] += d.min(4.0); if n == 0 { ends[0] = p % 12; } ends[1] = p % 12; n += 1; }
    if n < 4 { return None; }
    let mut best: Option<(f64, u8, bool)> = None;
    for root in 0..12u8 { for minor in [false, true] {
        let prof = if minor { MIN } else { MAJ };
        let (ma, mb) = (w.iter().sum::<f64>() / 12.0, prof.iter().sum::<f64>() / 12.0);
        let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
        for i in 0..12 { let (x, y) = (w[(i + root as usize) % 12] - ma, prof[i] - mb); num += x * y; da += x * x; db += y * y; }
        let c = if da > 0.0 { num / (da * db).sqrt() } else { 0.0 } + ends.iter().filter(|e| **e == root).count() as f64 * HOME;
        if best.is_none_or(|b| c > b.0) { best = Some((c, root, minor)); }
    } }
    best.map(|(_, root, minor)| Key { root, minor, name: format!("{} {}", NAMES[root as usize], if minor { "minor" } else { "major" }) })
}
