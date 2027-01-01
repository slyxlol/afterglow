//! Where the log is.

use std::io::Read;
use std::path::PathBuf;
use std::sync::OnceLock;

pub fn log_file() -> PathBuf {
    static FILE: OnceLock<PathBuf> = OnceLock::new();
    FILE.get_or_init(|| {
        let file = crate::app_folder().join("log.txt");
        let mut start = Vec::new();
        let _ = std::fs::File::open(&file).and_then(|f| f.take(21).read_to_end(&mut start));
        // Another program in this folder may have one too, and long ones get cut.
        if is_own(&start) { file } else { crate::app_folder().join("afterglow-log.txt") }
    })
    .clone()
}

/// Every line starts with a time and two spaces.
fn is_own(start: &[u8]) -> bool {
    start.is_empty() || start.len() == 21 && start[4] == b'-' && start[13] == b':' && start.ends_with(b"  ")
}
