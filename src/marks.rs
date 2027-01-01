//! Bookmarks: moments that were marked while playing, and where they are in the clips that were saved.

use crate::buffer::SECOND;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The marked moments of this session, on the clock of the recording. A replay and a recording can both have the same one.
static NEW: Mutex<Vec<i64>> = Mutex::new(Vec::new());
/// Clips with bookmarks that are remembered.
const MOST: usize = 2000;

pub fn add(time: i64) {
    NEW.lock().unwrap().push(time);
}

fn file() -> PathBuf {
    crate::app_folder().join("bookmarks.txt")
}

fn name(clip: &Path) -> String {
    clip.file_name().unwrap_or_default().to_string_lossy().into()
}

/// Every line is the name of a clip, and the places in it in units of 100 ns. No file name can have a `|`.
fn read(text: &str) -> HashMap<String, Vec<i64>> {
    let lines = text.lines().filter_map(|l| l.split_once('|'));
    lines.map(|(name, times)| (name.into(), times.split(',').filter_map(|t| t.parse().ok()).collect())).collect()
}

/// The bookmarks of all clips, by the name of their file.
pub fn all() -> HashMap<String, Vec<i64>> {
    std::fs::read_to_string(file()).map(|t| read(&t)).unwrap_or_default()
}

pub fn of(clip: &Path) -> Vec<i64> {
    all().remove(&name(clip)).unwrap_or_default()
}

/// The moments between two times, counted from the first one. One right after the end belongs to the end.
fn inside(moments: &[i64], from: i64, to: i64) -> Vec<i64> {
    let mut found: Vec<_> = moments.iter().filter(|m| (from..to + SECOND).contains(m)).map(|m| m.min(&to) - from).collect();
    found.sort();
    found.dedup();
    found
}

fn write(clip: &Path, places: &[i64]) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    if places.is_empty() {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().unwrap();
    let text = std::fs::read_to_string(file()).unwrap_or_default();
    let skip = (text.lines().count() + 1).saturating_sub(MOST);
    let mut lines: Vec<String> = text.lines().skip(skip).map(Into::into).collect();
    lines.push(format!("{}|{}", name(clip), places.iter().map(i64::to_string).collect::<Vec<_>>().join(",")));
    if let Err(e) = std::fs::write(file(), lines.join("\n") + "\n") {
        crate::log(&format!("Bookmarks: {e}"));
    }
}

/// A clip was saved that starts and ends at these times.
pub fn keep(clip: &Path, from: i64, to: i64) {
    let places = inside(&NEW.lock().unwrap(), from, to);
    write(clip, &places);
}

/// A part of a clip became a clip of its own.
pub fn cut(clip: &Path, part: &Path, from: i64, to: i64) {
    write(part, &inside(&of(clip), from, to));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_gets_only_its_own_moments() {
        let moments = [50 * SECOND, 5 * SECOND, 20 * SECOND, 20 * SECOND, 30 * SECOND + 1];
        assert_eq!(inside(&moments, 10 * SECOND, 30 * SECOND), [10 * SECOND, 20 * SECOND]);
        assert!(inside(&moments, 60 * SECOND, 70 * SECOND).is_empty());
    }

    #[test]
    fn reads_what_it_writes() {
        let all = read("VALORANT 2027-01-01 10-00-00.mp4|5,70\nbroken\nb.mp4|1\n");
        assert_eq!(all["VALORANT 2027-01-01 10-00-00.mp4"], [5, 70]);
        assert_eq!((all.len(), &all["b.mp4"][..]), (2, &[1][..]));
    }
}
