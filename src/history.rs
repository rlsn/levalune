//! Saved versions of a song, and the undo history that outlives a closed window. Plain files beside the song.
use crate::song::{Res, Song};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
pub struct Version { #[serde(default, skip_serializing)] pub id: String, pub name: String,
    /// The agent that saved it, or empty for the user.
    pub by: String, pub when: u64, pub song: Song }

fn folder(dir: &Path, song: &str) -> PathBuf { dir.join("versions").join(song) }
fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }
/// Whether two songs sound and look the same. The title, the loop and the id counter are not part of a version.
pub fn same(a: &Song, b: &Song) -> bool {
    let plain = |s: &Song| { let mut s = s.clone(); s.next_id = 0; s.title.clear(); s.looping = Song::default().looping; serde_json::to_string(&s).unwrap_or_default() };
    plain(a) == plain(b)
}
/// Newest first.
pub fn versions(dir: &Path, song: &str) -> Vec<Version> {
    let mut v: Vec<Version> = std::fs::read_dir(folder(dir, song)).into_iter().flatten().flatten().filter_map(|e| {
        let id = e.file_name().to_str()?.strip_suffix(".json")?.to_string();
        let v: Version = serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?;
        Some(Version { id, ..v })
    }).collect();
    v.sort_by(|a, b| (b.when, &b.id).cmp(&(a.when, &a.id)));
    v
}
pub fn save_version(dir: &Path, song_id: &str, name: &str, by: &str, song: &Song) -> Res<Version> {
    let f = folder(dir, song_id);
    std::fs::create_dir_all(&f).map_err(|e| format!("The version could not be saved: {e}"))?;
    let when = now();
    let id = (when..).map(|n| format!("{n:x}")).find(|i| !f.join(format!("{i}.json")).exists()).unwrap();
    let v = Version { id, name: name.into(), by: by.into(), when, song: song.clone() };
    write(&f.join(format!("{}.json", v.id)), &serde_json::to_vec(&v).unwrap_or_default()).map_err(|e| format!("The version could not be saved: {e}"))?;
    Ok(v)
}
pub fn delete_version(dir: &Path, song_id: &str, id: &str) -> Res<()> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) { return Err("That version could not be found.".into()); }
    std::fs::remove_file(folder(dir, song_id).join(format!("{id}.json"))).map_err(|_| "That version could not be found.".into())
}

/// One step of the undo history: what the song was, and what the change was called.
pub type Past = (String, Arc<Song>);
#[derive(Serialize)] struct LineOut<'a> { redo: bool, label: &'a str, song: &'a Song }
#[derive(Deserialize)] struct LineIn { redo: bool, label: String, song: Song }
const MOST: usize = 8 << 20;
fn undo_file(dir: &Path, song: &str) -> PathBuf { dir.join(format!("{song}.undo.jsonl")) }

/// Keeps the newest steps, as many as fit in a few megabytes.
pub fn keep(dir: &Path, song: &str, undo: &[Past], redo: &[Past]) {
    let (mut lines, mut size) = (vec![], 0);
    for (r, (label, s)) in undo.iter().rev().take(50).map(|x| (false, x)).chain(redo.iter().rev().take(20).map(|x| (true, x))) {
        let Ok(l) = serde_json::to_vec(&LineOut { redo: r, label, song: s }) else { continue };
        size += l.len();
        if size > MOST { break; }
        lines.push(l);
    }
    let _ = write(&undo_file(dir, song), &lines.join(&b'\n'));
}
/// The undo and redo steps kept for a song, oldest first. A damaged line ends the list rather than the song.
pub fn recall(dir: &Path, song: &str) -> (Vec<Past>, Vec<Past>) {
    let (mut undo, mut redo) = (vec![], vec![]);
    let Ok(f) = std::fs::File::open(undo_file(dir, song)) else { return (undo, redo) };
    for l in std::io::BufReader::new(f).lines().map_while(Result::ok) {
        let Ok(l) = serde_json::from_str::<LineIn>(&l) else { break };
        if l.redo { redo.push((l.label, Arc::new(l.song))) } else { undo.push((l.label, Arc::new(l.song))) }
    }
    undo.reverse(); redo.reverse();
    (undo, redo)
}
/// What this module keeps for a song.
pub fn files(dir: &Path, song: &str) -> Vec<PathBuf> { [undo_file(dir, song), folder(dir, song)].into_iter().filter(|p| p.exists()).collect() }
/// Writes next to the old file first, so a crash never leaves half of it.
pub fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    { let mut f = std::fs::File::create(&tmp)?; f.write_all(data)?; }
    std::fs::rename(tmp, path)
}
