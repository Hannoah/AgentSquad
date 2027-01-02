//! Secrets sync dialog: the offer after the first secret, the connect form,
//! and the background run.

use super::*;
use crate::app::info::InfoKind;
use crate::secretsync::{self, Conflict, Prefer, Synced};
use std::sync::mpsc;

pub(crate) type SyncResult = Result<Synced, SyncError>;

pub(crate) struct SyncError {
    message: String,
    /// Keys to choose a side for; empty for any other failure.
    conflicts: Vec<String>,
}

/// The dialog over the secrets popup.
pub(crate) struct SyncForm {
    /// Still asking whether to sync at all.
    pub(crate) offer: bool,
    /// This PC already synced once: only the password may be needed.
    pub(crate) connected: bool,
    pub(crate) url: LineInput,
    pub(crate) password: LineInput,
    pub(crate) repeat: LineInput,
    /// `0` = repository URL, `1` = password, `2` = repeat.
    pub(crate) field: usize,
    pub(crate) busy: bool,
    pub(crate) err: String,
    /// Non-empty while asking which PC's values win.
    pub(crate) conflicts: Vec<String>,
}

impl SyncForm {
    pub(crate) fn new(offer: bool, connected: bool) -> Self {
        Self {
            offer,
            connected,
            url: LineInput::new(),
            password: LineInput::new(),
            repeat: LineInput::new(),
            field: usize::from(connected),
            busy: false,
            err: String::new(),
            conflicts: Vec::new(),
        }
    }
}

fn connected() -> bool {
    envvault::env_path().is_ok_and(|p| secretsync::connected(&p))
}

/// Shown in the secrets popup's title.
pub(super) fn sync_state() -> &'static str {
    if connected() {
        "Git connected (s: sync now)"
    } else {
        "Local only (s: sync)"
    }
}

impl App {
    /// Saving never sends anything by itself.
    pub(crate) fn remind_unsent(&mut self) {
        if connected() && !matches!(self.message.1, Notice::Error) {
            self.set_message("Saved on this PC. Press s to send it.", Notice::Info);
        }
    }

    /// After the very first item is saved on a PC that does not sync.
    pub(crate) fn offer_sync(&mut self) {
        if envvault::env_path().is_ok_and(|p| secretsync::should_offer(&p)) {
            self.sync_form = Some(SyncForm::new(true, false));
        }
    }

    pub(crate) fn start_sync_from_vault(&mut self) {
        if connected() {
            self.run_sync(None, String::new(), String::new(), None);
        } else {
            self.open_connect_form();
        }
    }

    /// The connect form, saying up front when git is missing.
    fn open_connect_form(&mut self) {
        let mut form = SyncForm::new(false, false);
        if !secretsync::git_installed() {
            form.err = "git is not installed. Get it from https://git-scm.com first.".into();
        } else if secretsync::gh_installed() {
            // Default repo name + cursor on Password: just type a password and press Enter.
            form.url.set(secretsync::DEFAULT_REPO);
            form.field = 1;
        }
        self.sync_form = Some(form);
    }

    /// Run the sync the form describes; `prefer` settles conflicts.
    fn submit_sync(&mut self, prefer: Option<Prefer>) {
        let Some(form) = self.sync_form.as_mut() else {
            return;
        };
        form.busy = true;
        form.err.clear();
        form.conflicts.clear();
        let url = (!form.connected).then(|| form.url.as_str().trim().to_string());
        let password = form.password.as_str().to_string();
        let repeat = form.repeat.as_str().to_string();
        self.run_sync(url, password, repeat, prefer);
    }

    fn run_sync(
        &mut self,
        url: Option<String>,
        password: String,
        repeat: String,
        prefer: Option<Prefer>,
    ) {
        if self.sync_rx.is_some() {
            self.set_message("A sync is already running.", Notice::Info);
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.sync_rx = Some(rx);
        self.set_message("Syncing...", Notice::Info);
        std::thread::spawn(move || {
            // The TUI owns the terminal: git must fail rather than prompt.
            secretsync::never_prompt();
            let mut ask = |new: bool| {
                if password.is_empty() {
                    anyhow::bail!(secretsync::NEED_PASSWORD);
                }
                if new && password != repeat {
                    anyhow::bail!("This is a new repository: type the same password in Repeat");
                }
                Ok(password.clone())
            };
            let result = envvault::env_path()
                .and_then(|p| secretsync::sync(&p, url.as_deref(), prefer, &mut ask))
                .map_err(|e| SyncError {
                    conflicts: e
                        .downcast_ref::<Conflict>()
                        .map(|c| c.0.clone())
                        .unwrap_or_default(),
                    message: format!("{e:#}"),
                });
            let _ = tx.send(result);
        });
    }

    pub(crate) fn poll_sync(&mut self) {
        let Some(result) = self.sync_rx.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.sync_rx = None;
        self.dirty = true;
        let changes = match result {
            Ok(changes) => changes,
            Err(e) => {
                self.sync_failed(e);
                return;
            }
        };
        self.sync_form = None;
        let dirs = self.cfg.projects.iter().map(|p| p.path.as_path());
        let errors = secretsync::propagate(&changes, dirs);
        self.reload_vaults();
        if let Some(v) = self.prompts.as_mut() {
            v.reload(None);
        }
        if self.info.as_ref().is_some_and(|v| v.kind == InfoKind::Sync) {
            self.open_info(InfoKind::Sync);
        }
        let known: BTreeSet<String> = self.env_vault.vars.iter().map(|v| v.key.clone()).collect();
        self.add.env.retain(|k| known.contains(k));
        if let Some(mut modal) = self.vault_modal.take() {
            let dir = self.target_dir(modal.target);
            let names: Option<BTreeSet<String>> = match &mut modal.kind {
                VaultKindState::Env { project_dotenv, .. } => {
                    *project_dotenv = dir.map(|d| envvault::read_dotenv(&d)).unwrap_or_default();
                    Some(known.clone())
                }
                VaultKindState::Skill { .. } => Some(
                    self.skills_vault
                        .skills
                        .iter()
                        .map(|s| s.name.clone())
                        .collect(),
                ),
                VaultKindState::Ref { .. } => Some(
                    self.refs_vault
                        .references
                        .iter()
                        .map(|r| r.name.clone())
                        .collect(),
                ),
                VaultKindState::Setting { .. } => Some(
                    self.settings_vault
                        .settings
                        .iter()
                        .map(|s| s.name.clone())
                        .collect(),
                ),
                VaultKindState::Plugin {
                    entries,
                    project_plugins,
                    ..
                } => {
                    *entries =
                        plugins::merged_view(&self.plugins_vault, &plugins::discover_installed());
                    *project_plugins = dir
                        .map(|d| plugins::read_project_plugins(&d))
                        .unwrap_or_default();
                    Some(entries.iter().map(|e| e.id.clone()).collect())
                }
                _ => None,
            };
            if let Some(names) = names {
                modal.picked.retain(|k| names.contains(k));
                modal.initial_picked.retain(|k| names.contains(k));
                modal.sel = modal.sel.min(names.len());
            }
            self.vault_modal = Some(modal);
        }
        if !errors.is_empty() {
            let all = errors.join("; ");
            self.set_message(format!("Project update failed: {all}"), Notice::Error);
        } else if !changes.skipped.is_empty() {
            let all = changes.skipped.join(", ");
            self.set_message(format!("Synced, but could not read: {all}"), Notice::Warn);
        } else {
            let n = changes.len();
            self.set_message(format!("Synced ({n} change(s) here)"), Notice::Info);
        }
    }

    fn sync_failed(&mut self, e: SyncError) {
        let need = e.message == secretsync::NEED_PASSWORD;
        // `s` on a connected PC has no form yet; these two need one.
        if (need || !e.conflicts.is_empty()) && self.sync_form.is_none() {
            self.sync_form = Some(SyncForm::new(false, true));
        }
        if !e.conflicts.is_empty() {
            if let Some(form) = self.sync_form.as_mut() {
                form.busy = false;
                form.conflicts = e.conflicts;
            }
            self.set_message("Sync needs a choice; nothing changed yet.", Notice::Warn);
            return;
        }
        if let Some(form) = self.sync_form.as_mut() {
            form.busy = false;
            form.err = if need {
                String::new()
            } else {
                e.message.clone()
            };
        }
        if !need {
            self.set_message(format!("Sync failed: {}", e.message), Notice::Error);
        }
    }

    pub(crate) fn key_sync_form(&mut self, k: KeyEvent) {
        self.dirty = true;
        let Some(form) = self.sync_form.as_mut() else {
            return;
        };
        if form.offer {
            match hotkey_event(k).code {
                KeyCode::Char('y') | KeyCode::Enter => form.offer = false,
                KeyCode::Char('n') => {
                    self.sync_form = None;
                    if let Ok(Err(e)) = envvault::env_path().map(|p| secretsync::keep_local(&p)) {
                        self.set_message(format!("Could not remember that: {e:#}"), Notice::Warn);
                    }
                }
                // Not decided: ask again with the next new secret.
                KeyCode::Esc => self.sync_form = None,
                _ => {}
            }
            return;
        }
        // Closing does not stop a running sync; its result goes to the status bar.
        if k.code == KeyCode::Esc {
            self.sync_form = None;
            return;
        }
        if form.busy {
            return;
        }
        if !form.conflicts.is_empty() {
            let prefer = match hotkey_event(k).code {
                KeyCode::Char('m') => Prefer::Mine,
                KeyCode::Char('t') => Prefer::Theirs,
                _ => return,
            };
            self.submit_sync(Some(prefer));
            return;
        }
        let first = usize::from(form.connected);
        let last = if form.connected { 1 } else { 2 };
        match k.code {
            KeyCode::Tab | KeyCode::Down => {
                form.field = if form.field >= last {
                    first
                } else {
                    form.field + 1
                };
            }
            KeyCode::BackTab | KeyCode::Up => {
                form.field = if form.field <= first {
                    last
                } else {
                    form.field - 1
                };
            }
            KeyCode::Enter => {
                let url = form.url.as_str().trim().to_string();
                if !form.connected && url.is_empty() {
                    form.err = "Paste the repository URL.".into();
                    form.field = 0;
                    return;
                }
                if form.password.is_empty() {
                    form.err = "Type the password.".into();
                    form.field = 1;
                    return;
                }
                self.submit_sync(None);
            }
            _ => {
                let input = match form.field {
                    0 => &mut form.url,
                    1 => &mut form.password,
                    _ => &mut form.repeat,
                };
                if input.edit_key(k) == Some(true) {
                    form.err.clear();
                }
            }
        }
    }

    pub(crate) fn paste_sync_form(&mut self, data: &str) -> bool {
        let Some(form) = self.sync_form.as_mut() else {
            return false;
        };
        if !form.offer && !form.busy {
            let input = match form.field {
                0 => &mut form.url,
                1 => &mut form.password,
                _ => &mut form.repeat,
            };
            let mut changed = false;
            for ch in data.chars().filter(|c| !c.is_control()) {
                input.insert(ch);
                changed = true;
            }
            if changed {
                form.err.clear();
            }
            self.dirty = true;
        }
        true
    }
}
