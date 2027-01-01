//! Running the user's editor on a private temp file while squad stays alive.

use crate::config::{atomic_write_bytes, split_command};
use anyhow::{anyhow, bail, Context, Result};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Child, Command},
};

/// `$VISUAL`, `$EDITOR`, then VS Code, then the system's plain editor.
pub fn command() -> Vec<String> {
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(v) = env::var(var) {
            let parts = split_command(&v);
            if !parts.is_empty() {
                let mut parts = parts;
                // Windows runs `code` only when named `code.cmd`.
                if cfg!(windows) && !parts[0].contains('.') && on_path(&parts[0]) {
                    parts[0].push_str(".cmd");
                }
                return prepared(parts);
            }
        }
    }
    if on_path("code") {
        let code = if cfg!(windows) { "code.cmd" } else { "code" };
        return vec![code.into(), "--wait".into()];
    }
    prepared(vec![if cfg!(windows) { "notepad" } else { "nano" }.into()])
}

/// Flags an editor needs here: nano (pico on macOS) must not wrap long lines,
/// and a window editor must stay until the file is closed.
fn prepared(mut cmd: Vec<String>) -> Vec<String> {
    let name = Path::new(&cmd[0])
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let flag = match name.as_str() {
        "nano" | "pico" => "-w",
        "code" | "code-insiders" | "codium" | "cursor" | "windsurf" | "zed" | "subl" => "--wait",
        _ => return cmd,
    };
    if !cmd.iter().any(|a| a == "-w" || a == "--wait") {
        cmd.insert(1, flag.into());
    }
    cmd
}

fn on_path(program: &str) -> bool {
    let name = if cfg!(windows) {
        format!("{program}.cmd")
    } else {
        program.into()
    };
    env::var_os("PATH").is_some_and(|p| env::split_paths(&p).any(|d| d.join(&name).is_file()))
}

/// An editor at work on `path`.
pub struct Editing {
    pub child: Child,
    path: PathBuf,
}

impl Editing {
    pub fn start(dir: &Path, name: &str, text: &str) -> Result<Self> {
        // Unique, so the text kept after a failed edit is not overwritten.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let path = dir.join(format!(".edit-{name}-{stamp:x}.md"));
        atomic_write_bytes(&path, text.as_bytes(), true)?;
        let cmd = command();
        let (program, args) = cmd.split_first().ok_or_else(|| anyhow!("No editor"))?;
        let child = Command::new(program)
            .args(args)
            .arg(&path)
            .spawn()
            .with_context(|| format!("Cannot run the editor {program} (set $EDITOR)"))?;
        Ok(Editing { child, path })
    }

    /// The edited text and its temp file once the editor is done. The caller
    /// removes the file when the text is stored; until then nothing is lost.
    pub fn finish(self, ok: bool) -> Result<(String, PathBuf)> {
        if !ok {
            bail!("The editor failed; your text is in {}", self.path.display());
        }
        let text = fs::read_to_string(&self.path)
            .with_context(|| format!("Cannot read {}", self.path.display()))?;
        Ok((text, self.path))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn editors_get_the_flags_they_need() {
        let of = |c: &[&str]| super::prepared(c.iter().map(|s| s.to_string()).collect());
        assert_eq!(of(&["/usr/bin/nano"]), ["/usr/bin/nano", "-w"]);
        assert_eq!(of(&["code"]), ["code", "--wait"]);
        assert_eq!(of(&["code", "-w"]), ["code", "-w"]);
        assert_eq!(of(&["vim"]), ["vim"]);
    }
}
