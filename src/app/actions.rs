//! Confirmations, the right-click menu, orders and briefings.

use super::*;

impl App {
    /// Open the one-line prompt for whom agent `pi` reports to (empty clears
    /// it), prefilled with the current commander. Shared by `u` and the menu.
    pub(super) fn begin_set_superior(&mut self, pi: usize) {
        let p = &self.cfg.projects[pi];
        if p.kind != Kind::Agent {
            self.message = (
                "Only agents report to a commander".to_string(),
                Notice::Info,
            );
            return;
        }
        self.send_buf.clear();
        for ch in p.reports_to.clone().unwrap_or_default().chars() {
            self.send_buf.insert(ch);
        }
        self.mode = Mode::Send;
        self.send_to = SendTo::Under;
    }

    /// Open the one-line prompt for the branch of a new worktree agent made
    /// from project `pi` (`W` and the menu).
    pub(super) fn begin_worktree(&mut self, pi: usize) {
        let p = &self.cfg.projects[pi];
        if remote(&p.path).is_some() {
            self.message = (
                "Worktrees are made for local projects only".to_string(),
                Notice::Info,
            );
            return;
        }
        if crate::worktree::head_branch(&p.path).is_none() {
            self.message = (
                format!("{} is not in a git repository", p.name),
                Notice::Info,
            );
            return;
        }
        self.send_buf.clear();
        self.mode = Mode::Send;
        self.send_to = SendTo::Worktree;
    }

    /// Make the worktree for `branch` on a worker; `finish_worktree` registers
    /// the new agent once git is done.
    pub(super) fn start_worktree(&mut self, pi: usize, branch: &str) -> (String, Notice) {
        let branch = match crate::worktree::check_branch(branch) {
            Ok(b) => b,
            Err(e) => return (e, Notice::Error),
        };
        let p = &self.cfg.projects[pi];
        let (source, path, tx) = (p.name.clone(), p.path.clone(), self.wt_tx.clone());
        let b = branch.clone();
        std::thread::spawn(move || {
            let result = crate::worktree::create(&path, &b)
                .inspect(|work| crate::worktree::copy_env(&path, work));
            let _ = tx.send(crate::worktree::Done::Created {
                source,
                branch: b,
                result,
            });
        });
        (
            format!("Creating worktree for branch {branch}..."),
            Notice::Info,
        )
    }

    /// Ask to merge worktree agent `pi`'s branch back (`J`).
    pub(super) fn begin_merge_back(&mut self, pi: usize) {
        if self.cfg.projects[pi].worktree {
            self.confirm_merge = Some(pi);
        } else {
            self.message = (
                "Only worktree agents (made with W) merge back".to_string(),
                Notice::Info,
            );
        }
    }

    pub(super) fn key_confirm_merge(&mut self, k: KeyEvent) {
        match confirm_destructive_key(k.code) {
            Some(true) => {
                let Some(pi) = self.confirm_merge.take() else {
                    return;
                };
                let Some(p) = self.cfg.projects.get(pi) else {
                    return;
                };
                let (name, path, tx) = (p.name.clone(), p.path.clone(), self.wt_tx.clone());
                // Its files must be free before git touches them.
                self.stop_slot(pi, "merging back");
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(500));
                    let result = crate::worktree::merge_back_and_remove(&path, &name);
                    let _ = tx.send(crate::worktree::Done::MergedBack { name, result });
                });
                self.message = ("Merging back...".to_string(), Notice::Info);
            }
            Some(false) => self.confirm_merge = None,
            None => {}
        }
    }

    /// Remove project slot `pi`, clear dangling `reports_to` links, stop its
    /// session in the background, and remap/clear every `pi`-indexed state.
    pub(crate) fn remove_slot_and_remap(&mut self, pi: usize) -> Option<Project> {
        let remap = |i: usize| -> Option<usize> {
            if i == pi {
                None
            } else if i > pi {
                Some(i - 1)
            } else {
                Some(i)
            }
        };
        // Focus and Send both act on the selected project.
        let target_pi = matches!(self.mode, Mode::Focus | Mode::Send)
            .then(|| self.order.get(self.selected).copied())
            .flatten();
        let prev_sel_pi = self.order.get(self.selected).copied();
        let (gone, slot) = remove_project_slot(&mut self.cfg.projects, &mut self.sessions, pi)?;
        if let Some(sess) = slot {
            stop_in_background(sess);
        }
        for q in &mut self.cfg.projects {
            if q.reports_to
                .as_deref()
                .is_some_and(|r| r.eq_ignore_ascii_case(&gone.name))
            {
                q.reports_to = None;
            }
        }
        self.confirm_stop = self.confirm_stop.and_then(remap);
        self.confirm_remove = self.confirm_remove.and_then(remap);
        self.confirm_restart = self.confirm_restart.and_then(remap);
        self.confirm_merge = self.confirm_merge.and_then(remap);
        self.context_menu = self.context_menu.and_then(remap);
        if let Some(sel) = &mut self.sel {
            match remap(sel.pi) {
                Some(npi) => sel.pi = npi,
                None => self.sel = None,
            }
        }
        if let Some(qr) = &mut self.quick_reply {
            match remap(qr.pi) {
                Some(npi) => qr.pi = npi,
                None => self.quick_reply = None,
            }
        }
        if let Some(gv) = &mut self.git_view {
            match remap(gv.pi) {
                Some(npi) => gv.pi = npi,
                None => self.git_view = None,
            }
        }
        if let Some(vm) = &mut self.vault_modal {
            if let crate::app::vault::VaultTarget::Project(i) = vm.target {
                match remap(i) {
                    Some(npi) => vm.target = crate::app::vault::VaultTarget::Project(npi),
                    None => self.vault_modal = None,
                }
            }
        }
        if let Some(gs) = &mut self.gsearch {
            gs.hits.retain_mut(|h| {
                if let Some(npi) = remap(h.pi) {
                    h.pi = npi;
                    true
                } else {
                    false
                }
            });
            gs.sel = gs.sel.min(gs.hits.len().saturating_sub(1));
        }
        self.order = self.order.iter().filter_map(|&i| remap(i)).collect();
        self.selected = prev_sel_pi
            .and_then(remap)
            .and_then(|target| self.order.iter().position(|&x| x == target))
            .unwrap_or_else(|| self.selected.min(self.order.len().saturating_sub(1)));
        if target_pi == Some(pi) {
            self.mode = Mode::Manager;
            self.send_buf.clear();
        }
        Some(gone)
    }

    /// A merge back finished: drop the project when its worktree is gone.
    fn finish_merge_back(&mut self, name: &str, result: Result<(String, bool), String>) {
        let (note, removed) = match result {
            Ok(r) => r,
            Err(e) => {
                self.message = (e, Notice::Error);
                return;
            }
        };
        let pi = self
            .cfg
            .projects
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name));
        if let (true, Some(pi)) = (removed, pi) {
            match persist_remove(name) {
                Ok(()) => {
                    self.remove_slot_and_remap(pi);
                    self.refresh_prefixes();
                    self.refresh_filter();
                    ledger::write_rosters(&self.cfg.projects);
                }
                Err(e) => {
                    self.message = (
                        format!("{note}; unregistering failed: {e:#}"),
                        Notice::Error,
                    );
                    return;
                }
            }
        }
        self.branches_at = None;
        self.message = (note, if removed { Notice::Info } else { Notice::Warn });
    }

    /// A worker finished: register the new worktree agent, or say why not.
    pub(crate) fn finish_worktree(&mut self, done: crate::worktree::Done) {
        let (source, branch, work) = match done {
            crate::worktree::Done::MergedBack { name, result } => {
                self.finish_merge_back(&name, result);
                return;
            }
            crate::worktree::Done::Removed { name, result } => {
                self.message = match result {
                    Ok(dir) => (
                        format!("Removed {name} and its worktree {}", dir.display()),
                        Notice::Warn,
                    ),
                    Err(e) => (
                        format!("Removed {name}; its worktree stays ({e})"),
                        Notice::Warn,
                    ),
                };
                return;
            }
            crate::worktree::Done::Created {
                source,
                branch,
                result,
            } => match result {
                Ok(work) => (source, branch, work),
                Err(e) => {
                    self.message = (format!("Worktree failed: {e}"), Notice::Error);
                    return;
                }
            },
        };
        let Some(src) = self
            .cfg
            .projects
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(&source))
            .cloned()
        else {
            self.message = (
                format!("Worktree made at {}, but {source} is gone", work.display()),
                Notice::Warn,
            );
            return;
        };
        let p = crate::worktree::project_for(&src, &branch, work, &self.cfg.projects);
        let name = p.name.clone();
        if let Err(e) = persist_add(&p) {
            self.message = (
                format!(
                    "Worktree made at {}, but saving failed: {e:#}",
                    p.path.display()
                ),
                Notice::Error,
            );
            return;
        }
        ledger::ensure_agent(&p);
        self.cfg.projects.push(p);
        self.sessions.push(None);
        let last = self.cfg.projects.len() - 1;
        enable_chain_ledger(&mut self.cfg.projects, last);
        ledger::report_transfer(&self.cfg.projects, &name, None);
        ledger::write_rosters(&self.cfg.projects);
        if self.mode == Mode::Focus {
            self.refresh_prefixes();
            self.refresh_filter();
        } else {
            // The new agent must be visible, so drop any filter and select it.
            self.filter_buf.clear();
            self.refresh_prefixes();
            self.refresh_filter();
            self.selected = self.order.iter().position(|&x| x == last).unwrap_or(0);
        }
        self.message = (
            format!("Registered {name} on branch {branch}: Enter starts it"),
            Notice::Info,
        );
    }

    /// Point agent `pi` at a new commander (empty clears it), saving to the
    /// config file first so a failed save changes nothing.
    pub(super) fn set_superior(&mut self, pi: usize, under: &str) -> (String, Notice) {
        let name = self.cfg.projects[pi].name.clone();
        let stored = if under.is_empty() {
            None
        } else {
            match check_reassign(&self.cfg.projects, &name, under) {
                Ok(c) => Some(c),
                Err(e) => return (e, Notice::Error),
            }
        };
        if let Err(e) = persist_under(&name, stored.as_deref()) {
            return (format!("Save failed: {e:#}"), Notice::Error);
        }
        let old = std::mem::replace(&mut self.cfg.projects[pi].reports_to, stored.clone());
        enable_chain_ledger(&mut self.cfg.projects, pi);
        ledger::report_transfer(&self.cfg.projects, &name, old.as_deref());
        ledger::write_rosters(&self.cfg.projects);
        // The new tree must be visible, so drop any filter and follow the agent.
        self.filter_buf.clear();
        self.refresh_prefixes();
        self.refresh_filter();
        self.selected = self.order.iter().position(|&x| x == pi).unwrap_or(0);
        let msg = match stored {
            Some(c) => format!("{name} now reports to {c}"),
            None => format!("{name} now reports to no one"),
        };
        (msg, Notice::Info)
    }

    /// Type `line` as an order into every running agent below commander `ci`.
    /// An agent showing a question (`?`) is skipped: the Enter that ends the
    /// order could answer it.
    pub(super) fn issue_order(&mut self, ci: usize, line: &str) -> (String, Notice) {
        let from = self.cfg.projects[ci].name.clone();
        let mut bytes = format!("Order from \"{from}\": {line}").into_bytes();
        bytes.push(b'\r');
        let (mut sent, mut held) = (0, 0);
        for j in all_subordinates(&self.cfg.projects, ci) {
            let delivered = match self.sessions[j].as_mut().filter(|s| s.status.is_running()) {
                Some(s) if s.phase() != AgentPhase::NeedsInput => {
                    let ok = s.input(&bytes).is_ok();
                    if ok {
                        s.log_event(&format!("order from {from}"));
                    }
                    ok
                }
                _ => false,
            };
            if delivered {
                sent += 1;
            } else {
                held += 1;
            }
        }
        let note = if held > 0 {
            format!("Order sent to {sent}; {held} not running or waiting on a question")
        } else {
            format!("Order sent to {sent}")
        };
        (note, if sent > 0 { Notice::Info } else { Notice::Warn })
    }

    pub(super) fn key_confirm_update(&mut self, k: KeyEvent) {
        match confirm_key(k.code) {
            Some(true) => {
                self.confirm_update = false;
                if let Some(tag) = self.update_offer.take() {
                    self.updating = true;
                    self.message = (format!("Updating to {tag}..."), Notice::Info);
                    let tx = self.upd_tx.clone();
                    thread::spawn(move || {
                        let m = match install_update(&tag) {
                            Ok(()) => UpdateMsg::Installed(tag),
                            Err(e) => UpdateMsg::Failed(format!("{e:#}")),
                        };
                        let _ = tx.send(m);
                    });
                }
            }
            Some(false) => self.dismiss_update(),
            None => {}
        }
    }

    pub(super) fn dismiss_update(&mut self) {
        self.confirm_update = false;
        self.update_offer = None;
        self.message = (
            "Update skipped; squad asks again next launch.".to_string(),
            Notice::Info,
        );
    }

    /// Enter in the edit form: save the new path, command and autostart. A
    /// new folder renames an agent after it (see `relocate`).
    pub(crate) fn save_edit(&mut self) {
        let Some(mut name) = self.add.edit.clone() else {
            return;
        };
        let Some(pi) = self
            .cfg
            .projects
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(&name))
        else {
            return;
        };
        // A missing folder is made on the spot (the field says so).
        if self.add.state == PathState::Missing {
            if let Err(e) = create_missing_dir(&self.add_full_path()) {
                self.add.err = format!("{e:#}");
                return;
            }
        }
        let new_path = match resolve_dir(clean_path(&self.add_full_path())) {
            Ok((path, _)) => path,
            Err(e) => {
                self.add.err = e;
                return;
            }
        };
        let moved = !same_path(&new_path, &self.cfg.projects[pi].path);
        // An agent whose name drifted from its folder (older registrations,
        // shared-folder suffixes that no longer clash) takes the folder's name
        // on save even when the path is unchanged, as the form previews.
        let renames = self.cfg.projects[pi].kind == Kind::Agent && {
            let mut probe = self.cfg.projects.clone();
            relocate(&mut probe, pi, new_path.clone()) != name
        };
        let was_running = slot_running(&self.sessions, pi);
        if moved || renames {
            if self.is_starting(pi) {
                self.add.err = format!("{name} is still starting; wait a moment before moving it.");
                return;
            }
            let new_name = match persist_move(&name, &new_path) {
                Ok(n) => n,
                Err(e) => {
                    self.add.err = format!("Save failed: {e:#}");
                    return;
                }
            };
            // Follow the authoritative name returned by disk so subordinates in
            // memory stay aligned even if another process claimed the base name.
            apply_relocate(&mut self.cfg.projects, pi, new_path, &new_name);
            name = new_name;
            ledger::ensure_agent(&self.cfg.projects[pi]);
            ledger::write_rosters(&self.cfg.projects);
            // The new name must be visible, so drop any filter and follow it.
            self.filter_buf.clear();
            self.refresh_prefixes();
            self.order = display_order(&self.cfg.projects);
            self.selected = self.order.iter().position(|&x| x == pi).unwrap_or(0);
        }
        let cmd = split_command(&self.add.cmd.as_str());
        if let Err(e) = persist_edit(&name, cmd.clone(), self.add.autostart) {
            self.add.err = format!("Save failed: {e:#}");
            return;
        }
        let autostart = self.add.autostart;
        let restart_on_crash =
            self.cfg.projects[pi].kind == Kind::Service && self.add.restart_on_crash;
        if self.cfg.projects[pi].kind == Kind::Service
            && self.cfg.projects[pi].restart_on_crash != restart_on_crash
        {
            if let Err(e) = persist_restart_on_crash(&name, restart_on_crash) {
                self.add.err = format!("Save failed: {e:#}");
                return;
            }
        }
        let path = {
            let p = &mut self.cfg.projects[pi];
            p.command = if cmd.is_empty() { shell() } else { cmd };
            p.autostart = autostart;
            if p.kind == Kind::Service {
                p.restart_on_crash = restart_on_crash;
            }
            p.path.clone()
        };
        let current_dotenv = envvault::read_dotenv(&path);
        // The form only knows which keys and tools are ticked: one the project
        // holds with a value of its own keeps it (`E` and `T` replace it).
        let kept_env: Vec<String> = self
            .env_vault
            .vars
            .iter()
            .filter(|e| {
                self.add.env.contains(&e.key)
                    && current_dotenv.get(&e.key).is_some_and(|v| *v != e.value)
            })
            .map(|e| e.key.clone())
            .collect();
        let mut env = self.add.env.clone();
        env.retain(|k| !kept_env.contains(k));
        let mut current_env = current_dotenv;
        current_env.retain(|k, _| !kept_env.contains(k));
        let env_note = match self.sync_project_dotenv(&path, &env, &current_env) {
            Ok((0, 0, 0)) => kept_note(&kept_env, "E replaces"),
            Ok((added, updated, removed)) => format!(
                "; .env (+{added}, ~{updated}, -{removed}){}",
                kept_note(&kept_env, "E replaces")
            ),
            Err(e) => {
                self.add.err = e;
                return;
            }
        };
        let current_skills = skills::read_project_skills(&path, &self.skills_vault);
        let skills_note = match skills::sync_project_skills(
            &path,
            &self.skills_vault,
            &self.add.skills,
            &current_skills,
            false,
        ) {
            Ok((0, 0, 0, kept)) if kept.is_empty() => String::new(),
            Ok((added, updated, removed, kept)) => {
                format!(
                    "; skills (+{added}, ~{updated}, -{removed}){}",
                    kept_note(&kept, "K overwrites after asking")
                )
            }
            Err(e) => {
                self.add.err = format!("skills failed: {e:#}");
                return;
            }
        };
        let mut current_tools = tools::read_project_tools(&path, &self.tools_vault);
        let kept_tools: Vec<String> = current_tools
            .vault_state
            .iter()
            .filter(|(n, s)| **s == SyncState::Differs && self.add.tools.contains(*n))
            .map(|(n, _)| n.clone())
            .collect();
        let mut picked_tools = self.add.tools.clone();
        picked_tools.retain(|n| !kept_tools.contains(n));
        current_tools
            .vault_state
            .retain(|n, _| !kept_tools.contains(n));
        let tools_note = match tools::sync_project_tools(
            &path,
            &self.tools_vault,
            &picked_tools,
            &current_tools,
        ) {
            Ok((0, 0, 0)) => kept_note(&kept_tools, "T replaces"),
            Ok((added, updated, removed)) => format!(
                "; tools (+{added}, ~{updated}, -{removed}){}",
                kept_note(&kept_tools, "T replaces")
            ),
            Err(e) => {
                self.add.err = format!("tools failed: {e:#}");
                return;
            }
        };
        let current_refs = refs::read_project_refs(&path, &self.refs_vault);
        let refs_note =
            match refs::sync_project_refs(&path, &self.refs_vault, &self.add.refs, &current_refs) {
                Ok((0, 0, 0)) => String::new(),
                Ok((added, updated, removed)) => {
                    format!("; refs (+{added}, ~{updated}, -{removed})")
                }
                Err(e) => {
                    self.add.err = format!("refs failed: {e:#}");
                    return;
                }
            };
        self.add.edit = None;
        self.add.env.clear();
        self.add.skills.clear();
        self.add.tools.clear();
        self.add.refs.clear();
        self.mode = Mode::Manager;
        let note = match (was_running, moved) {
            (true, true) => "; restart it to use the new folder and command",
            (true, false) => "; restart it to use the new command",
            _ => "",
        };
        self.message = (
            format!("Saved {name}{note}{env_note}{skills_note}{tools_note}{refs_note}"),
            Notice::Info,
        );
    }

    pub(crate) fn apply_add_env(
        &self,
        dir: &std::path::Path,
    ) -> Result<Option<(usize, usize)>, String> {
        if self.add.env.is_empty() {
            return Ok(None);
        }
        let keys: Vec<String> = self.add.env.iter().cloned().collect();
        envvault::apply_dotenv_keys(dir, &self.env_vault, &keys)
            .map(Some)
            .map_err(|e| format!(".env failed: {e:#}"))
    }

    /// (added, updated, skills kept because the folder already holds a
    /// different skill of that name; `K` can overwrite them after asking).
    pub(crate) fn apply_add_skills(
        &self,
        dir: &std::path::Path,
    ) -> Result<Option<(usize, usize, Vec<String>)>, String> {
        if self.add.skills.is_empty() {
            return Ok(None);
        }
        let names: Vec<String> = self.add.skills.iter().cloned().collect();
        skills::apply_skill_names(dir, &self.skills_vault, &names, false)
            .map(Some)
            .map_err(|e| format!("skills failed: {e:#}"))
    }

    pub(crate) fn apply_add_tools(
        &self,
        dir: &std::path::Path,
    ) -> Result<Option<(usize, usize)>, String> {
        if self.add.tools.is_empty() {
            return Ok(None);
        }
        let names: Vec<String> = self.add.tools.iter().cloned().collect();
        tools::apply_tool_names(dir, &self.tools_vault, &names)
            .map(Some)
            .map_err(|e| format!("tools failed: {e:#}"))
    }

    pub(crate) fn apply_add_refs(
        &self,
        dir: &std::path::Path,
    ) -> Result<Option<(usize, usize)>, String> {
        if self.add.refs.is_empty() {
            return Ok(None);
        }
        let names: Vec<String> = self.add.refs.iter().cloned().collect();
        refs::apply_ref_names(dir, &self.refs_vault, &names)
            .map(Some)
            .map_err(|e| format!("refs failed: {e:#}"))
    }

    /// Write checked vault keys whose value is missing/changed and remove
    /// unchecked vault keys from `<dir>/.env`, leaving non-vault keys untouched.
    pub(crate) fn sync_project_dotenv(
        &self,
        dir: &std::path::Path,
        picked: &BTreeSet<String>,
        current: &BTreeMap<String, String>,
    ) -> Result<(usize, usize, usize), String> {
        let write: Vec<String> = picked
            .iter()
            .filter(|k| {
                let want = self.env_vault.vars.iter().find(|e| &e.key == *k);
                want.map(|e| &e.value) != current.get(*k)
            })
            .cloned()
            .collect();
        let remove: Vec<String> = self
            .env_vault
            .vars
            .iter()
            .filter(|e| current.contains_key(&e.key) && !picked.contains(&e.key))
            .map(|e| e.key.clone())
            .collect();
        if write.is_empty() && remove.is_empty() {
            return Ok((0, 0, 0));
        }
        envvault::apply_dotenv_keys(dir, &self.env_vault, &write)
            .and_then(|(a, u)| envvault::remove_dotenv(dir, &remove).map(|r| (a, u, r)))
            .map_err(|e| format!(".env failed: {e:#}"))
    }

    /// `f`: pin or unpin the selected project. Pinned ones list first in
    /// their group; the selection stays on the same project.
    pub(super) fn toggle_pin(&mut self) {
        let Some(&pi) = self.order.get(self.selected) else {
            return;
        };
        let (name, pinned) = {
            let p = &self.cfg.projects[pi];
            (p.name.clone(), !p.pinned)
        };
        if let Err(e) = persist_pin(&name, pinned) {
            self.message = (format!("Save failed: {e:#}"), Notice::Error);
            return;
        }
        self.cfg.projects[pi].pinned = pinned;
        self.refresh_prefixes();
        self.refresh_filter();
        self.selected = self.order.iter().position(|&x| x == pi).unwrap_or(0);
        let what = if pinned { "Pinned" } else { "Unpinned" };
        self.message = (format!("{what} {name}"), Notice::Info);
    }

    /// `G`: search every session's scrollback without leaving the manager.
    /// Typing narrows the hit list live; `Enter` jumps to the picked
    /// session with the same query loaded into its own find (`F`).
    pub(super) fn open_gsearch(&mut self) {
        self.gsearch = Some(GSearch {
            query: LineInput::new(),
            hits: Vec::new(),
            sel: 0,
            top: 0,
            vis_rows: std::cell::Cell::new(10),
        });
        self.dirty = true;
    }

    /// Recompute the global hit list for the current query, in sidebar order.
    /// Sessions keep their scroll position: `search_scrollback` restores it.
    pub(super) fn refresh_gsearch(&mut self) {
        let query = self
            .gsearch
            .as_ref()
            .map(|g| g.query.as_str())
            .unwrap_or_default();
        let order = self.order.clone();
        let mut hits = Vec::new();
        if !query.is_empty() {
            for &pi in &order {
                let n = self
                    .sessions
                    .get_mut(pi)
                    .and_then(|o| o.as_mut())
                    .map(|s| s.count_scrollback_matches(&query))
                    .unwrap_or(0);
                if n > 0 {
                    hits.push(GHit { pi, count: n });
                }
            }
        }
        if let Some(g) = self.gsearch.as_mut() {
            g.hits = hits;
            g.sel = g.sel.min(g.hits.len().saturating_sub(1));
            g.top = keep_visible(g.top, g.sel, g.vis_rows.get());
        }
        self.dirty = true;
    }

    /// Jump to the picked global hit: select its project and load the same
    /// query into that session's own find, scrolled to the newest match.
    /// A project filtered out of the sidebar clears the filter first.
    pub(super) fn jump_gsearch(&mut self) {
        let (pi, query, total) = match self.gsearch.as_ref() {
            Some(g) if !g.query.is_empty() => match g.hits.get(g.sel) {
                Some(hit) => (
                    hit.pi,
                    g.query.as_str(),
                    g.hits.iter().map(|h| h.count).sum::<usize>(),
                ),
                None => return,
            },
            _ => return,
        };
        self.gsearch = None;
        if !self.order.contains(&pi) {
            self.filter_buf.clear();
            self.refresh_filter();
        }
        if let Some(pos) = self.order.iter().position(|&x| x == pi) {
            self.selected = pos;
        }
        self.search.buf.set(&query);
        self.search.pi = Some(pi);
        self.sync_search(true);
        let name = self
            .cfg
            .projects
            .get(pi)
            .map(|p| p.name.as_str())
            .unwrap_or("?");
        self.message = (
            format!("{total} matches for \"{query}\" ({name} selected)"),
            Notice::Info,
        );
        self.dirty = true;
    }

    pub(super) fn key_gsearch(&mut self, k: KeyEvent) {
        let Some(g) = self.gsearch.as_mut() else {
            return;
        };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let vis = g.vis_rows.get().max(1);
        match k.code {
            KeyCode::Esc => self.gsearch = None,
            KeyCode::Enter => self.jump_gsearch(),
            KeyCode::Down | KeyCode::Char('n') if k.code == KeyCode::Down || ctrl => {
                g.sel = (g.sel + 1).min(g.hits.len().saturating_sub(1));
                g.top = keep_visible(g.top, g.sel, vis);
            }
            KeyCode::Up | KeyCode::Char('p') if k.code == KeyCode::Up || ctrl => {
                g.sel = g.sel.saturating_sub(1);
                g.top = keep_visible(g.top, g.sel, vis);
            }
            KeyCode::PageDown => {
                g.sel = (g.sel + vis).min(g.hits.len().saturating_sub(1));
                g.top = keep_visible(g.top, g.sel, vis);
            }
            KeyCode::PageUp => {
                g.sel = g.sel.saturating_sub(vis);
                g.top = keep_visible(g.top, g.sel, vis);
            }
            _ => {
                if g.query.edit_key(k) == Some(true) {
                    self.refresh_gsearch();
                }
            }
        }
        self.dirty = true;
    }

    /// `h`: read the selected project's SITREPs without leaving squad.
    pub(super) fn open_history(&mut self) {
        let Some(p) = self
            .order
            .get(self.selected)
            .and_then(|&pi| self.cfg.projects.get(pi))
        else {
            return;
        };
        // Agent-written SITREPs and squad's own entries, newest first.
        let items = ledger::sitreps(&p.path);
        if items.is_empty() {
            self.message = (format!("No history in {} yet", p.name), Notice::Warn);
        } else {
            self.history = Some(History::open("History", &p.name, items));
        }
    }

    pub(super) fn key_history(&mut self, k: KeyEvent) {
        let Some(h) = self.history.as_mut() else {
            return;
        };
        // While filtering, printable keys narrow the entry list.
        if h.typing {
            match k.code {
                KeyCode::Esc => {
                    h.query.clear();
                    h.typing = false;
                    h.refilter();
                }
                KeyCode::Enter => h.typing = false,
                _ => {
                    if h.query.edit_key(k) == Some(true) {
                        h.refilter();
                    }
                }
            }
            self.dirty = true;
            return;
        }
        match k.code {
            KeyCode::Esc | KeyCode::Char('q') => self.history = None,
            KeyCode::Char('h') if h.kind == "History" => self.history = None,
            KeyCode::Char('L') if h.kind == "Lessons" => self.history = None,
            KeyCode::Char('/') => {
                h.typing = true;
            }
            KeyCode::Down | KeyCode::Char('j') => h.select(h.sel + 1),
            KeyCode::Up | KeyCode::Char('k') => h.select(h.sel.saturating_sub(1)),
            KeyCode::Char('J') | KeyCode::Char(']') => h.scroll_by(1),
            KeyCode::Char('K') | KeyCode::Char('[') => h.scroll_by(-1),
            KeyCode::PageDown | KeyCode::Char(' ') => h.scroll_by(10),
            KeyCode::PageUp => h.scroll_by(-10),
            KeyCode::Home => h.select(0),
            KeyCode::End => h.select(usize::MAX),
            _ => {}
        }
        self.dirty = true;
    }

    pub(crate) fn selected_vault_target(&self) -> VaultTarget {
        self.order
            .get(self.selected)
            .copied()
            .map_or(VaultTarget::VaultOnly, VaultTarget::Project)
    }

    /// Open Management row `m`: `0` Memory monitor, `1` Secrets, `2` Skills,
    /// `3` MCP Servers, `4` References, `5` Lessons, `6` LLM endpoints, `7` Servers,
    /// `8` Claude settings, `9` Prompts, `10` CLI Commands, `11` Plugins,
    /// `12` Sync, `13` Usage, `14` Doctor,
    /// `15` Subagents.
    pub(super) fn open_mgmt(&mut self, m: usize) {
        self.mode = Mode::Manager;
        let target = self.selected_vault_target();
        match m {
            0 => self.open_procs(),
            1 => self.open_env_modal(target),
            2 => self.open_skill_modal(target),
            3 => self.open_tool_modal(target, Some(ToolKind::Mcp)),
            4 => self.open_ref_modal(target),
            5 => self.open_lessons(),
            6 => self.open_model_modal(target),
            7 => self.open_server_modal(),
            8 => self.open_setting_modal(target),
            9 => self.open_prompts(),
            10 => self.open_tool_modal(target, Some(ToolKind::Cli)),
            11 => self.open_plugin_modal(target),
            12 => self.open_info(super::info::InfoKind::Sync),
            13 => self.open_info(super::info::InfoKind::Usage),
            14 => self.open_info(super::info::InfoKind::Doctor),
            15 => self.open_agents(),
            _ => {}
        }
    }

    /// `L`: browse the shared lessons folder; its path is the popup title.
    pub(super) fn open_lessons(&mut self) {
        match crate::knowledge::ensure() {
            Ok(dir) => {
                let items = ledger::list_entries(&dir);
                self.history = Some(History::open("Lessons", &dir.display().to_string(), items));
            }
            Err(e) => self.message = (format!("Shared lessons: {e}"), Notice::Error),
        }
    }

    pub(super) fn open_procs(&mut self) {
        self.procs = Some(ProcList::open());
    }

    pub(super) fn key_procs(&mut self, k: KeyEvent) {
        let Some(p) = self.procs.as_mut() else {
            return;
        };
        self.dirty = true;
        // A pending kill takes only the answer; anything but `y` cancels.
        if let Some(t) = p.confirm.take() {
            if confirm_destructive_key(k.code) == Some(true) {
                // Re-resolve the PID on the worker: the row may be stale and PIDs
                // get recycled, so a stale row must not kill an unrelated tree.
                let recorded = p
                    .cmd
                    .as_ref()
                    .and_then(|(cpid, cmd)| (*cpid == t.pid).then_some(cmd.as_deref()).flatten())
                    .map(str::to_string);
                p.kill(t.pid, t.name, recorded);
                self.message = ("Checking and stopping process…".to_string(), Notice::Info);
            }
            return;
        }
        let last = p.items.len().saturating_sub(1);
        match k.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('M') => self.procs = None,
            KeyCode::Down | KeyCode::Char('j') => p.sel = (p.sel + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => p.sel = p.sel.saturating_sub(1),
            KeyCode::PageDown => p.sel = (p.sel + 10).min(last),
            KeyCode::PageUp => p.sel = p.sel.saturating_sub(10),
            KeyCode::Home => p.sel = 0,
            KeyCode::End => p.sel = last,
            KeyCode::Char('r') => {
                p.refresh();
                self.message = ("Refreshing process list…".to_string(), Notice::Info);
            }
            KeyCode::Char('x') | KeyCode::Char('d') | KeyCode::Delete => {
                if let Some(t) = p.items.get(p.sel) {
                    match kill_refusal(t.pid) {
                        Some(why) => {
                            self.message = (format!("Not killing {}: {why}", t.name), Notice::Warn)
                        }
                        None => p.confirm = Some(t.clone()),
                    }
                }
            }
            _ => {}
        }
        if let Some(p) = self.procs.as_mut() {
            p.load_cmd();
        }
    }

    /// The update is installed: `y` restarts squad into it (stopping the
    /// sessions), `n` keeps the old build running until the next launch.
    pub(super) fn key_confirm_apply(&mut self, k: KeyEvent) {
        match confirm_key(k.code) {
            Some(true) => {
                self.confirm_apply = false;
                self.relaunch = true;
                self.quit = true;
            }
            Some(false) => self.dismiss_apply(),
            None => {}
        }
    }

    pub(super) fn dismiss_apply(&mut self) {
        self.confirm_apply = false;
        if let Some(tag) = self.applied.take() {
            self.message = (
                format!("{tag} is installed; it runs the next time you start squad."),
                Notice::Info,
            );
        }
    }

    pub(super) fn key_confirm_quit(&mut self, k: KeyEvent) {
        match confirm_destructive_key(k.code) {
            Some(true) => {
                self.quit = true;
            }
            Some(false) => self.confirm_quit = false,
            None => {}
        }
    }

    pub(super) fn key_confirm_start_all(&mut self, k: KeyEvent, rows: u16, cols: u16) {
        match confirm_key(k.code) {
            Some(true) => {
                // Each starts on its own worker: one slow start stalls
                // neither the others nor the keyboard.
                let todo: Vec<usize> = self
                    .order
                    .iter()
                    .copied()
                    .filter(|&pi| !slot_running(&self.sessions, pi))
                    .collect();
                for &pi in &todo {
                    self.begin_start(pi, rows, cols, Vec::new());
                }
                self.message = if todo.is_empty() {
                    ("All sessions already running.".to_string(), Notice::Info)
                } else {
                    (
                        format!("Starting {}.", plural_sessions(todo.len())),
                        Notice::Info,
                    )
                };
                self.confirm_start_all = false;
            }
            Some(false) => {
                self.confirm_start_all = false;
                self.message = ("Cancelled.".to_string(), Notice::Info);
            }
            None => {}
        }
    }

    pub(super) fn key_confirm_stop(&mut self, k: KeyEvent) {
        match confirm_destructive_key(k.code) {
            Some(true) => {
                if let Some(pi) = self.confirm_stop.take() {
                    self.stop_slot(pi, "stopped by user");
                    self.message = (
                        "Session stopped. Enter restarts it.".to_string(),
                        Notice::Warn,
                    );
                }
            }
            Some(false) => {
                self.confirm_stop = None;
            }
            None => {}
        }
    }

    pub(super) fn key_confirm_restart(&mut self, k: KeyEvent, rows: u16, cols: u16) {
        match confirm_destructive_key(k.code) {
            Some(true) => {
                if let Some(pi) = self.confirm_restart.take() {
                    self.restart(pi, rows, cols);
                }
            }
            Some(false) => self.confirm_restart = None,
            None => {}
        }
    }

    pub(super) fn key_confirm_remove(&mut self, k: KeyEvent) {
        match confirm_destructive_key(k.code) {
            Some(true) => {
                if let Some(pi) = self.confirm_remove.take() {
                    let Some(p) = self.cfg.projects.get(pi) else {
                        return;
                    };
                    // Save first: a failed save leaves the project and
                    // its running session untouched.
                    let name = p.name.clone();
                    match persist_remove(&name) {
                        Ok(()) => {
                            self.stop_slot(pi, "project removed");
                            let gone = self.remove_slot_and_remap(pi);
                            // A worktree squad made goes too, unless it holds
                            // changes (git refuses) or another project uses it.
                            if let Some(path) =
                                gone.filter(|p| p.worktree).map(|p| p.path).filter(|path| {
                                    !self.cfg.projects.iter().any(|q| same_path(&q.path, path))
                                })
                            {
                                let (tx, name) = (self.wt_tx.clone(), name.clone());
                                std::thread::spawn(move || {
                                    // The session's processes may still hold files a moment.
                                    std::thread::sleep(Duration::from_millis(500));
                                    let result = crate::worktree::remove(&path, &name);
                                    let _ =
                                        tx.send(crate::worktree::Done::Removed { name, result });
                                });
                            }
                            self.refresh_prefixes();
                            // Keep an active filter across the removal.
                            self.refresh_filter();
                            // Whoever shared its folder or reported to it reads a current roster.
                            ledger::write_rosters(&self.cfg.projects);
                            self.message = (format!("Removed {name}."), Notice::Warn);
                        }
                        Err(e) => {
                            self.message = (format!("Remove failed: {e:#}"), Notice::Error);
                        }
                    }
                }
            }
            Some(false) => {
                self.confirm_remove = None;
            }
            None => {}
        }
    }

    /// Flip crash auto-restart for a service, effective on the next crash.
    pub(super) fn toggle_restart_on_crash(&mut self, pi: usize) {
        let Some(p) = self.cfg.projects.get(pi) else {
            return;
        };
        if p.kind != Kind::Service {
            return;
        }
        let name = p.name.clone();
        let next = !p.restart_on_crash;
        match persist_restart_on_crash(&name, next) {
            Ok(()) => {
                if let Some(q) = self.cfg.projects.iter_mut().find(|q| q.name == name) {
                    q.restart_on_crash = next;
                }
                self.message = (
                    format!("{name} auto-restart {}", if next { "on" } else { "off" }),
                    Notice::Info,
                );
            }
            Err(e) => {
                self.message = (format!("Save failed: {e:#}"), Notice::Error);
            }
        }
        self.dirty = true;
    }

    /// Run the right-click quick-action menu item keyed `key` (see
    /// `context_menu_items_for`).
    pub(super) fn run_context_action(&mut self, pi: usize, key: char, rows: u16, cols: u16) {
        if self.cfg.projects.get(pi).is_none() {
            return;
        }
        // Select the project the menu was opened for, so the action and
        // the sidebar agree even if the selection moved meanwhile.
        if let Some(pos) = self.order.iter().position(|&x| x == pi) {
            self.selected = pos;
        }
        let running = slot_running(&self.sessions, pi);
        let target = VaultTarget::Project(pi);
        match key {
            'o' if running => self.mode = Mode::Focus,
            'o' => self.open_session(pi, rows, cols),
            'm' if running => {
                self.mode = Mode::Send;
                self.send_to = SendTo::One;
                self.send_buf.clear();
            }
            'r' if running => self.confirm_restart = Some(pi),
            's' if running => self.confirm_stop = Some(pi),
            'e' => self.open_edit(),
            'O' => self.open_model_modal(target),
            'C' => self.open_setting_modal(target),
            'E' => self.open_env_modal(target),
            'K' => self.open_skill_modal(target),
            'T' => self.open_tool_modal(target, Some(ToolKind::Mcp)),
            'B' => self.open_plugin_modal(target),
            'I' => self.open_tool_modal(target, Some(ToolKind::Cli)),
            'R' => self.open_ref_modal(target),
            'h' => self.open_history(),
            'u' => self.begin_set_superior(pi),
            'W' => self.begin_worktree(pi),
            'A' if self.cfg.projects[pi].kind == Kind::Service => self.toggle_restart_on_crash(pi),
            'd' => self.confirm_remove = Some(pi),
            _ => {}
        }
    }

    /// Keys while the quick-action menu is open: arrows/`j`/`k` move highlight,
    /// `Enter` runs the highlighted row, shortcut keys run directly, `Esc` closes.
    pub(super) fn key_context_menu(&mut self, k: KeyEvent, rows: u16, cols: u16) {
        let Some(pi) = self.context_menu else {
            return;
        };
        let (kind, restart_on_crash) = self
            .cfg
            .projects
            .get(pi)
            .map(|p| (p.kind, p.restart_on_crash))
            .unwrap_or((Kind::Agent, false));
        let items =
            context_menu_items_for(slot_running(&self.sessions, pi), kind, restart_on_crash);
        let count = items.len();
        match k.code {
            KeyCode::Esc => self.context_menu = None,
            KeyCode::Down | KeyCode::Char('j') if count > 0 => {
                self.context_sel = (self.context_sel + 1) % count;
            }
            KeyCode::Up | KeyCode::Char('k') if count > 0 => {
                self.context_sel = (self.context_sel + count - 1) % count;
            }
            KeyCode::Enter => {
                let action = self.context_sel.min(count.saturating_sub(1));
                self.context_menu = None;
                if let Some(&(key, _)) = items.get(action) {
                    self.run_context_action(pi, key, rows, cols);
                }
            }
            KeyCode::Char(c) if items.iter().any(|(key, _)| *key == c) => {
                self.context_menu = None;
                self.run_context_action(pi, c, rows, cols);
            }
            _ => {}
        }
    }

    /// `b`: type the ledger brief into the selected agent. A person presses
    /// it when the agent is at its prompt; squad never types it on its own,
    /// where it could answer a trust or permission dialog by accident.
    pub(super) fn brief_selected(&mut self) {
        let Some(&pi) = self.order.get(self.selected) else {
            return;
        };
        ledger::write_rosters(&self.cfg.projects);
        let Some(p) = self.cfg.projects.get(pi) else {
            return;
        };
        self.message = if !p.has_ledger() {
            (
                format!(
                    "Operations log is off for {}: set ledger = true in its config entry",
                    p.name
                ),
                Notice::Info,
            )
        } else {
            match self
                .sessions
                .get_mut(pi)
                .and_then(|o| o.as_mut())
                .filter(|s| s.status.is_running())
            {
                None => (
                    format!("Start {} first, then press b to brief it", p.name),
                    Notice::Info,
                ),
                Some(s) => {
                    let projects = &self.cfg.projects;
                    let commander = superior(projects, pi).map(|c| projects[c].name.as_str());
                    let subs: Vec<&str> = subordinates(projects, pi)
                        .into_iter()
                        .map(|j| projects[j].name.as_str())
                        .collect();
                    let mut line = ledger::brief_line(&p.name, commander, &subs);
                    if p.path.join(ledger::DIR).join("TOOLS.md").is_file() {
                        line.push_str(
                            " Available project tools are listed in .squad/TOOLS.md: read it before running commands.",
                        );
                    }
                    if let Ok(dir) = crate::knowledge::ensure() {
                        line.push_str(&crate::knowledge::brief_note(&dir));
                    }
                    let mut bytes = line.into_bytes();
                    bytes.push(b'\r');
                    match s.input(&bytes) {
                        Ok(()) => {
                            s.log_event("brief");
                            (format!("{} briefed.", p.name), Notice::Info)
                        }
                        Err(e) => (e.to_string(), Notice::Error),
                    }
                }
            }
        };
    }

    /// Copy the selected pane text to the clipboard and say so in the status bar.
    pub(super) fn copy_selection(&mut self) {
        let Some(sel) = self.sel else { return };
        let ((r1, c1), (r2, c2)) = sel.span();
        let Some(Some(s)) = self.sessions.get(sel.pi) else {
            return;
        };
        let text = s.parser.screen().contents_between(r1, c1, r2, c2 + 1);
        self.copy_text(&text);
    }

    pub(super) fn copy_text(&mut self, text: &str) {
        let text = text.trim_end();
        self.message = if text.is_empty() {
            ("Nothing to copy".to_string(), Notice::Warn)
        } else {
            match set_clipboard(text) {
                Ok(()) => (
                    format!("Copied {} characters", text.chars().count()),
                    Notice::Info,
                ),
                Err(e) => (format!("Copy failed: {e}"), Notice::Error),
            }
        };
        self.dirty = true;
    }

    pub(crate) fn waiting_projects(&self) -> Vec<usize> {
        self.order
            .iter()
            .copied()
            .filter(|&pi| {
                self.cfg
                    .projects
                    .get(pi)
                    .is_some_and(|p| p.kind == Kind::Agent)
                    && self
                        .sessions
                        .get(pi)
                        .and_then(|o| o.as_ref())
                        .is_some_and(|s| {
                            s.status.is_running() && s.phase() == AgentPhase::NeedsInput
                        })
            })
            .collect()
    }

    /// Zero-allocation summary of agents waiting on input for the sidebar strip.
    pub(crate) fn waiting_summary_text(&self, w: usize) -> Option<String> {
        if w < 14 {
            return None;
        }
        let mut first: Option<(&str, &str)> = None;
        let mut count = 0usize;
        for &pi in &self.order {
            let Some(p) = self.cfg.projects.get(pi) else {
                continue;
            };
            if p.kind != Kind::Agent {
                continue;
            }
            let Some(s) = self.sessions.get(pi).and_then(|o| o.as_ref()) else {
                continue;
            };
            if s.status.is_running() && s.phase() == AgentPhase::NeedsInput {
                if first.is_none() {
                    let q = s.prompt_hint.as_deref().unwrap_or("Awaiting orders");
                    first = Some((&p.name, q));
                }
                count += 1;
            }
        }
        let (name, q) = first?;
        let mut out = sanitize_chrome_line(&format!("? {name}: {q}"));
        if count > 1 {
            out.push_str(&format!(" +{} more", count - 1));
        }
        Some(format!(" {} ", fit(&out, w.saturating_sub(4))))
    }

    pub(crate) fn open_quick_reply(&mut self) {
        let waiting = self.waiting_projects();
        if waiting.is_empty() {
            self.message = ("No agent is waiting for input.".to_string(), Notice::Info);
            return;
        }
        let sel_pi = self.order.get(self.selected).copied();
        let pi = sel_pi.filter(|p| waiting.contains(p)).unwrap_or(waiting[0]);
        if let Some(pos) = self.order.iter().position(|&x| x == pi) {
            self.selected = pos;
        }
        let tail = self
            .sessions
            .get_mut(pi)
            .and_then(|o| o.as_mut())
            .map_or_else(Vec::new, |s| s.tail_lines_snapshot(10));
        self.mode = Mode::Manager;
        self.quick_reply = Some(QuickReply {
            pi,
            tail,
            typing: false,
            input: LineInput::new(),
        });
        self.dirty = true;
    }

    pub(crate) fn send_quick_reply(&mut self, pi: usize, bytes: &[u8]) {
        let name = self
            .cfg
            .projects
            .get(pi)
            .map_or("?", |p| p.name.as_str())
            .to_string();
        let sent = if let Some(Some(s)) = self.sessions.get_mut(pi) {
            s.scroll_live();
            match s.input(bytes) {
                Ok(()) => {
                    s.refresh_screen_flags();
                    self.message = (format!("Replied to {name}"), Notice::Info);
                    true
                }
                Err(e) => {
                    self.message = (e.to_string(), Notice::Error);
                    false
                }
            }
        } else {
            false
        };
        if sent {
            if let Some(next_pi) = self.waiting_projects().into_iter().find(|&w| w != pi) {
                if let Some(pos) = self.order.iter().position(|&x| x == next_pi) {
                    self.selected = pos;
                }
                let tail = self.sessions[next_pi]
                    .as_mut()
                    .map_or_else(Vec::new, |s| s.tail_lines_snapshot(10));
                self.quick_reply = Some(QuickReply {
                    pi: next_pi,
                    tail,
                    typing: false,
                    input: LineInput::new(),
                });
            } else {
                self.quick_reply = None;
            }
        } else {
            self.quick_reply = None;
        }
        self.dirty = true;
    }

    pub(super) fn key_quick_reply(&mut self, k: KeyEvent) {
        let Some(qr) = self.quick_reply.as_mut() else {
            return;
        };
        self.dirty = true;
        if qr.typing {
            match k.code {
                KeyCode::Esc => {
                    qr.typing = false;
                }
                KeyCode::Enter => {
                    let pi = qr.pi;
                    let text = qr.input.take();
                    let mut bytes = text.into_bytes();
                    bytes.push(b'\r');
                    self.send_quick_reply(pi, &bytes);
                }
                _ => {
                    qr.input.edit_key(k);
                }
            }
            return;
        }
        let pi = qr.pi;
        let kh = hotkey_event(k);
        match kh.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('w') => {
                self.quick_reply = None;
            }
            KeyCode::Tab => {
                let waiting = self.waiting_projects();
                if let Some(cur) = waiting.iter().position(|&w| w == pi) {
                    let next_pi = waiting[(cur + 1) % waiting.len()];
                    if let Some(pos) = self.order.iter().position(|&x| x == next_pi) {
                        self.selected = pos;
                    }
                    let tail = self.sessions[next_pi]
                        .as_mut()
                        .map_or_else(Vec::new, |s| s.tail_lines_snapshot(10));
                    if let Some(q) = self.quick_reply.as_mut() {
                        q.pi = next_pi;
                        q.tail = tail;
                        q.input.clear();
                    }
                }
            }
            KeyCode::Char('t' | 'i' | '/') => {
                qr.typing = true;
            }
            KeyCode::Char('o' | 'f') => {
                self.quick_reply = None;
                if let Some(pos) = self.order.iter().position(|&x| x == pi) {
                    self.selected = pos;
                }
                self.mode = Mode::Focus;
            }
            KeyCode::Enter => {
                self.send_quick_reply(pi, b"\r");
            }
            KeyCode::Char('c') => {
                self.send_quick_reply(pi, b"\x1b");
            }
            KeyCode::Char(c @ ('y' | 'Y' | 'n' | 'N' | '1'..='9')) => {
                let b = [c.to_ascii_lowercase() as u8, b'\r'];
                self.send_quick_reply(pi, &b);
            }
            _ => {}
        }
    }

    pub(super) fn open_git_view(&mut self) {
        let Some(&pi) = self.order.get(self.selected) else {
            return;
        };
        let Some(p) = self.cfg.projects.get(pi) else {
            return;
        };
        if !p.path.is_dir() {
            self.message = (format!("Folder of {} is missing", p.name), Notice::Warn);
            return;
        }
        let Some(branch) = self
            .branch_of(pi)
            .map(str::to_string)
            .or_else(|| crate::worktree::head_branch(&p.path))
        else {
            self.message = (format!("{} is not a git repository", p.name), Notice::Info);
            return;
        };
        self.git_view = Some(GitView::open(pi, &p.name, &p.path, branch));
        self.dirty = true;
    }

    pub(super) fn key_git_view(&mut self, k: KeyEvent) {
        let Some(cur_pi) = self.git_view.as_ref().map(|g| g.pi) else {
            return;
        };
        if k.code == KeyCode::Tab && !self.order.is_empty() {
            let n = self.order.len();
            let start = self
                .order
                .iter()
                .position(|&x| x == cur_pi)
                .unwrap_or(self.selected);
            for off in 1..=n {
                let pos = (start + off) % n;
                let pi = self.order[pos];
                if let Some(p) = self.cfg.projects.get(pi) {
                    if p.path.is_dir() {
                        if let Some(branch) = self
                            .branch_of(pi)
                            .map(str::to_string)
                            .or_else(|| crate::worktree::head_branch(&p.path))
                        {
                            self.selected = pos;
                            self.git_view = Some(GitView::open(pi, &p.name, &p.path, branch));
                            self.dirty = true;
                            return;
                        }
                    }
                }
            }
            return;
        }
        let Some(g) = self.git_view.as_mut() else {
            return;
        };
        match hotkey_event(k).code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('g') => self.git_view = None,
            KeyCode::Down | KeyCode::Char('j') => g.select(g.sel + 1),
            KeyCode::Up | KeyCode::Char('k') => g.select(g.sel.saturating_sub(1)),
            KeyCode::Char('J') | KeyCode::Char(']') => g.scroll_by(1),
            KeyCode::Char('K') | KeyCode::Char('[') => g.scroll_by(-1),
            KeyCode::PageDown | KeyCode::Char(' ') => g.scroll_by(10),
            KeyCode::PageUp => g.scroll_by(-10),
            KeyCode::Home => g.select(0),
            KeyCode::End => g.select(usize::MAX),
            KeyCode::Char('r') => {
                g.refresh();
                self.message = ("Refreshing git status…".to_string(), Notice::Info);
            }
            _ => {}
        }
        self.dirty = true;
    }

    pub(super) fn open_search(&mut self) {
        let Some(&pi) = self.order.get(self.selected) else {
            return;
        };
        if !self.sessions.get(pi).is_some_and(|o| o.is_some()) {
            self.message = ("No session output to search yet.".to_string(), Notice::Info);
            return;
        }
        if self.search.pi != Some(pi) {
            self.search.buf.clear();
            self.search.pi = Some(pi);
        }
        self.mode = Mode::Search;
        self.sync_search(true);
    }

    pub(super) fn sync_search(&mut self, jump_newest: bool) {
        let Some(&pi) = self.order.get(self.selected) else {
            self.clear_search();
            return;
        };
        let query = self.search.buf.as_str();
        if query.is_empty() {
            self.search.matches.clear();
            self.search.idx = 0;
            self.search.active = false;
            return;
        }
        let Some(Some(s)) = self.sessions.get_mut(pi) else {
            self.clear_search();
            return;
        };
        self.search.pi = Some(pi);
        self.search.matches = s.search_scrollback(&query);
        self.search.active = true;
        if self.search.matches.is_empty() {
            self.search.idx = 0;
        } else {
            self.search.idx = if jump_newest {
                self.search.matches.len() - 1
            } else {
                self.search.idx.min(self.search.matches.len() - 1)
            };
            let line = self.search.matches[self.search.idx].line;
            s.scroll_to_logical_line(line);
        }
    }

    pub(super) fn step_search(&mut self, older: bool) {
        let Some(&pi) = self.order.get(self.selected) else {
            return;
        };
        let query = self.search.buf.as_str();
        if query.is_empty() {
            return;
        }
        let Some(Some(s)) = self.sessions.get_mut(pi) else {
            return;
        };
        self.search.pi = Some(pi);
        self.search.matches = s.search_scrollback(&query);
        self.search.active = true;
        let len = self.search.matches.len();
        if len == 0 {
            self.search.idx = 0;
            return;
        }
        self.search.idx = if older {
            if self.search.idx == 0 || self.search.idx >= len {
                len - 1
            } else {
                self.search.idx - 1
            }
        } else {
            (self.search.idx + 1) % len
        };
        let line = self.search.matches[self.search.idx].line;
        s.scroll_to_logical_line(line);
    }

    pub(super) fn clear_search(&mut self) {
        self.search.buf.clear();
        self.search.matches.clear();
        self.search.idx = 0;
        self.search.active = false;
        self.search.pi = None;
    }
}

/// Status-bar tail naming the skills a sync left alone because the project
/// has a different folder under that name; empty when none were.
pub(crate) fn kept_note(kept: &[String], how: &str) -> String {
    if kept.is_empty() {
        String::new()
    } else {
        format!("; kept own {} ({how})", kept.join(", "))
    }
}
