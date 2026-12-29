//! Things that change while the song plays: tempo, and settings that follow a line between points.
use serde::{Deserialize, Serialize};

/// A setting that follows a line from its first point to its last. Outside those it rests at its normal value.
/// Volume is in dB on top of the fader, so moving the fader keeps every swell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Curve { pub set: Knob, pub points: Vec<(f64, f64)> }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Knob { Volume, Pan, Reverb, Delay, LowCut, HighCut }
impl Knob {
    pub const ALL: [(Knob, &'static str); 6] = [(Knob::Volume, "volume"), (Knob::Pan, "pan"), (Knob::Reverb, "reverb"), (Knob::Delay, "delay"), (Knob::LowCut, "low_cut"), (Knob::HighCut, "high_cut")];
    pub fn name(self) -> &'static str { Knob::ALL.iter().find(|k| k.0 == self).unwrap().1 }
    pub fn range(self) -> (f64, f64) { match self { Knob::Volume => (-60.0, 12.0), Knob::Pan => (-1.0, 1.0), Knob::Reverb | Knob::Delay => (0.0, 1.0), Knob::LowCut => (20.0, 2000.0), Knob::HighCut => (200.0, 20000.0) } }
}
impl Curve {
    pub fn span(&self) -> (f64, f64) { (self.points[0].0, self.points[self.points.len() - 1].0) }
    pub fn at(&self, beat: f64) -> Option<f64> {
        let (a, b) = self.span();
        if !(a..=b).contains(&beat) { return None; }
        let i = self.points.partition_point(|p| p.0 <= beat);
        let (p, Some(q)) = (self.points[i - 1], self.points.get(i)) else { return Some(self.points[i - 1].1) };
        let t = (beat - p.0) / (q.0 - p.0);
        // Ears hear frequency in octaves, so filters sweep in octaves too.
        Some(if matches!(self.set, Knob::LowCut | Knob::HighCut) { p.1 * (q.1 / p.1).powf(t) } else { p.1 + (q.1 - p.1) * t })
    }
    /// The part between two beats, moved to start at `to`.
    pub fn part(&self, from: f64, end: f64, to: f64) -> Option<Curve> {
        let (a, b) = (self.span().0.max(from), self.span().1.min(end));
        if b <= a { return None; }
        let mut points = vec![(a, self.at(a)?)];
        points.extend(self.points.iter().filter(|p| p.0 > a && p.0 < b));
        points.push((b, self.at(b)?));
        Some(Curve { set: self.set, points: points.into_iter().map(|p| (p.0 - from + to, p.1)).collect() })
    }
}
pub fn value(curves: &[Curve], set: Knob, beat: f64) -> Option<f64> { curves.iter().filter(|c| c.set == set).find_map(|c| c.at(beat)) }

/// From this beat on the song runs at `bpm`. A gradual change gets there step by step from the one before.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempoChange { pub at: f64, pub bpm: f64, #[serde(default)] pub gradual: bool }

#[derive(Clone, Debug)]
pub struct Tempo { pub base: f64, pub changes: Vec<TempoChange> }
impl Tempo {
    /// Stretches of steady or evenly changing tempo: start, end, tempo at each.
    fn legs(&self) -> impl Iterator<Item = (f64, f64, f64, f64)> + '_ {
        (0..=self.changes.len()).map(|i| {
            let (a, x) = if i == 0 { (0.0, self.base) } else { (self.changes[i - 1].at, self.changes[i - 1].bpm) };
            match self.changes.get(i) { Some(c) => (a, c.at, x, if c.gradual { c.bpm } else { x }), None => (a, f64::INFINITY, x, x) }
        })
    }
    pub fn bpm(&self, beat: f64) -> f64 {
        self.legs().find(|l| beat < l.1).map_or(self.base, |(a, b, x, y)| if x == y { x } else { x + (y - x) * ((beat - a) / (b - a)).clamp(0.0, 1.0) })
    }
    pub fn seconds(&self, from: f64, to: f64) -> f64 {
        self.legs().map(|(a, b, x, y)| {
            let (s, e) = (from.max(a), to.min(b));
            if e <= s { return 0.0; }
            if (x - y).abs() < 1e-9 { return (e - s) * 60.0 / x; }
            let k = (y - x) / (b - a);
            60.0 / k * ((x + k * (e - a)) / (x + k * (s - a))).ln()
        }).sum()
    }
}
