//! Off unless `AGENTSQUAD_CAPTURE=1`: every byte a session prints is also
//! written to `capture/` next to the config, to replay a screen glitch.
//! The file holds whatever was on screen, unredacted.

use crate::config::config_path;
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// One file's limit; the one before it is kept too.
const CAP: u64 = 20 * 1024 * 1024;

pub struct Capture {
    path: PathBuf,
    file: Option<File>,
    written: u64,
    cap: u64,
}

impl Capture {
    pub fn from_env(session: &str, rows: u16, cols: u16) -> Option<Self> {
        if std::env::var("AGENTSQUAD_CAPTURE").as_deref() != Ok("1") {
            return None;
        }
        let dir = config_path().ok()?.with_file_name("capture");
        Self::start(&dir, session, rows, cols)
    }

    fn start(dir: &Path, session: &str, rows: u16, cols: u16) -> Option<Self> {
        let name: String = session
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .collect();
        let secs = now();
        fs::create_dir_all(dir).ok()?;
        let path = dir.join(format!("{name}-{secs}-{}.bin", std::process::id()));
        let mut c = Self {
            file: Some(open(&path)?),
            path,
            written: 0,
            cap: CAP,
        };
        c.size(rows, cols);
        Some(c)
    }

    /// Sizes and times go in as APC strings, which a terminal ignores.
    pub fn size(&mut self, rows: u16, cols: u16) {
        self.put(format!("\x1b_squad;{};size;{rows};{cols}\x1b\\", now()).as_bytes());
    }

    pub fn output(&mut self, bytes: &[u8]) {
        if self.written > self.cap {
            self.rotate();
        }
        self.put(bytes);
    }

    fn rotate(&mut self) {
        // Drop the open handle first so Windows allows renaming the file.
        self.file = None;
        let _ = fs::rename(&self.path, self.path.with_extension("old"));
        self.written = 0;
        self.file = open(&self.path);
    }

    // A failed write loses a diagnostic, never the session.
    fn put(&mut self, bytes: &[u8]) {
        if let Some(f) = self.file.as_mut() {
            if f.write_all(bytes).is_ok() {
                self.written += bytes.len() as u64;
            }
        }
    }
}

fn open(path: &Path) -> Option<File> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path).ok()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_and_sizes_are_recorded() {
        let dir = std::env::temp_dir().join(format!("squad-capture-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut c = Capture::start(&dir, "a/b", 24, 80).unwrap();
        c.output(b"hello");
        c.size(30, 90);
        let text = fs::read_to_string(&c.path).unwrap();
        assert!(c.path.starts_with(&dir) && text.contains(";size;24;80"));
        assert!(text.contains("hello") && text.contains(";size;30;90"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn output_rotates_past_cap_without_holding_old_handle() {
        let dir = std::env::temp_dir().join(format!("squad-capture-rot-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut c = Capture::start(&dir, "rot", 24, 80).unwrap();
        c.cap = c.written + 10;
        c.output(b"0123456789abcdef");
        c.output(b"after");
        let old = fs::read_to_string(c.path.with_extension("old")).unwrap();
        let cur = fs::read_to_string(&c.path).unwrap();
        assert!(old.contains("0123456789abcdef"));
        assert_eq!(cur, "after");
        let _ = fs::remove_dir_all(&dir);
    }
}
