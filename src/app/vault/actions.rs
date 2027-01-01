use super::draw::step_modal_sel;
use super::*;

impl App {
    pub(crate) fn open_env_modal(&mut self, target: VaultTarget) {
        if let Ok(fresh) = envvault::load_env() {
            self.env_vault = fresh;
        }
        let project_dotenv = self
            .target_dir(target)
            .map(|dir| envvault::read_dotenv(&dir))
            .unwrap_or_default();
        let picked = match target {
            VaultTarget::AddForm => self.add.env.clone(),
            VaultTarget::Project(_) => self
                .env_vault
                .vars
                .iter()
                .filter(|e| project_dotenv.contains_key(&e.key))
                .map(|e| e.key.clone())
                .collect(),
            VaultTarget::VaultOnly => BTreeSet::new(),
        };
        let editor = self.env_vault.vars.is_empty().then(EnvEditor::blank);
        self.vault_modal = Some(VaultModal::new(
            target,
            picked,
            VaultKindState::Env {
                project_dotenv,
                reveal: false,
                editor,
            },
        ));
    }

    pub(crate) fn open_skill_modal(&mut self, target: VaultTarget) {
        if let Ok(fresh) = skills::load_skills() {
            self.skills_vault = fresh;
        }
        let project_state = self
            .target_dir(target)
            .map(|dir| skills::read_project_skills(&dir, &self.skills_vault))
            .unwrap_or_default();
        let picked = match target {
            VaultTarget::AddForm => self.add.skills.clone(),
            VaultTarget::Project(_) => project_state.vault_state.keys().cloned().collect(),
            VaultTarget::VaultOnly => BTreeSet::new(),
        };
        let editor = self.skills_vault.skills.is_empty().then(SkillEditor::blank);
        self.vault_modal = Some(VaultModal::new(
            target,
            picked,
            VaultKindState::Skill {
                project_state,
                confirm_overwrite: None,
                editor,
            },
        ));
    }

    pub(crate) fn open_tool_modal(&mut self, target: VaultTarget, only: Option<ToolKind>) {
        if let Ok(fresh) = tools::load_tools() {
            self.tools_vault = fresh;
        }
        let project_state = self
            .target_dir(target)
            .map(|dir| tools::read_project_tools(&dir, &self.tools_vault))
            .unwrap_or_default();
        let allowed = |name: &str| {
            only.is_none_or(|k| {
                self.tools_vault
                    .tools
                    .iter()
                    .any(|t| t.name == name && t.kind == k)
            })
        };
        let picked = match target {
            VaultTarget::AddForm => self.add.tools.clone(),
            VaultTarget::Project(_) => project_state
                .vault_state
                .keys()
                .filter(|k| allowed(k))
                .cloned()
                .collect(),
            VaultTarget::VaultOnly => BTreeSet::new(),
        };
        let has_any = self
            .tools_vault
            .tools
            .iter()
            .any(|t| only.is_none_or(|k| t.kind == k));
        let editor = (!has_any).then(|| {
            let mut ed = ToolEditor::blank();
            if let Some(k) = only {
                ed.kind = k;
                ed.field = 1;
            }
            ed
        });
        self.vault_modal = Some(VaultModal::new(
            target,
            picked,
            VaultKindState::Tool {
                only,
                project_state,
                editor,
            },
        ));
    }

    pub(crate) fn open_ref_modal(&mut self, target: VaultTarget) {
        if let Ok(fresh) = refs::load_refs() {
            self.refs_vault = fresh;
        }
        let project_state = self
            .target_dir(target)
            .map(|dir| refs::read_project_refs(&dir, &self.refs_vault))
            .unwrap_or_default();
        let picked = match target {
            VaultTarget::AddForm => self.add.refs.clone(),
            VaultTarget::Project(_) => project_state.vault_state.keys().cloned().collect(),
            VaultTarget::VaultOnly => BTreeSet::new(),
        };
        let editor = self.refs_vault.references.is_empty().then(RefEditor::blank);
        self.vault_modal = Some(VaultModal::new(
            target,
            picked,
            VaultKindState::Ref {
                project_state,
                editor,
            },
        ));
    }

    pub(crate) fn open_model_modal(&mut self, target: VaultTarget) {
        if let Ok(fresh) = models::load_models() {
            self.models_vault = fresh;
        }
        let project_dotenv = match target {
            VaultTarget::Project(_) => self
                .target_dir(target)
                .map(|dir| envvault::read_dotenv(&dir))
                .unwrap_or_default(),
            _ => BTreeMap::new(),
        };
        let picked = models::applied_names(&self.models_vault, &project_dotenv);
        // The add form has no model field: models are picked per project.
        let target = if target == VaultTarget::AddForm {
            VaultTarget::VaultOnly
        } else {
            target
        };
        let editor = self.models_vault.models.is_empty().then(ModelEditor::blank);
        self.vault_modal = Some(VaultModal::new(
            target,
            picked,
            VaultKindState::Model {
                project_dotenv,
                reveal: false,
                editor,
            },
        ));
    }

    /// `V`: the registered servers, picked per project in the Add form.
    pub(crate) fn open_server_modal(&mut self) {
        self.servers_vault = load_servers();
        let editor = self.servers_vault.vars.is_empty().then(EnvEditor::blank);
        self.vault_modal = Some(VaultModal::new(
            VaultTarget::VaultOnly,
            BTreeSet::new(),
            VaultKindState::Server { editor },
        ));
    }

    /// `C`: Claude Code setting blocks, picked per project into its
    /// `.claude/settings.local.json`.
    pub(crate) fn open_setting_modal(&mut self, target: VaultTarget) {
        if let Ok(fresh) = claude_settings::load_settings() {
            self.settings_vault = fresh;
        }
        // Like models, blocks are picked per project, not in the add form.
        let target = if target == VaultTarget::AddForm {
            VaultTarget::VaultOnly
        } else {
            target
        };
        let picked = self
            .target_dir(target)
            .map(|dir| claude_settings::applied_names(&self.settings_vault, &dir))
            .unwrap_or_default();
        let mut modal = VaultModal::new(
            target,
            picked,
            VaultKindState::Setting {
                reveal: false,
                editor: None,
            },
        );
        if self.settings_vault.settings.is_empty() {
            modal.open_blank_editor();
        }
        self.vault_modal = Some(modal);
    }

    /// `B`: Claude Code plugins (`name@marketplace`), auto-discovering installed
    /// plugins and toggling per-project `enabledPlugins` in `.claude/settings.local.json`.
    pub(crate) fn open_plugin_modal(&mut self, target: VaultTarget) {
        if let Ok(fresh) = plugins::load_plugins() {
            self.plugins_vault = fresh;
        }
        let target = if target == VaultTarget::AddForm {
            VaultTarget::VaultOnly
        } else {
            target
        };
        let installed = plugins::discover_installed();
        let entries = plugins::merged_view(&self.plugins_vault, &installed);
        let project_plugins = self
            .target_dir(target)
            .map(|dir| plugins::read_project_plugins(&dir))
            .unwrap_or_default();
        let picked = project_plugins
            .iter()
            .filter(|(_, on)| **on)
            .map(|(id, _)| id.clone())
            .collect();
        let mut modal = VaultModal::new(
            target,
            picked,
            VaultKindState::Plugin {
                entries,
                project_plugins,
                editor: None,
            },
        );
        if matches!(
            &modal.kind,
            VaultKindState::Plugin { entries, .. } if entries.is_empty()
        ) {
            modal.open_blank_editor();
        }
        self.vault_modal = Some(modal);
    }

    /// Space/click on a row. A model replaces any other picked model of its
    /// provider: a project's `.env` holds one per provider.
    pub(super) fn toggle_pick(&self, modal: &mut VaultModal, name: String) {
        if modal.picked.remove(&name) {
            return;
        }
        if modal.is_model() {
            let provider = |n: &str| {
                self.models_vault
                    .models
                    .iter()
                    .find(|m| m.name == n)
                    .map(|m| m.provider)
            };
            let mine = provider(&name);
            modal.picked.retain(|n| provider(n) != mine);
        }
        modal.picked.insert(name);
    }

    pub(crate) fn vault_len(&self, kind: &VaultKindState) -> usize {
        match kind {
            VaultKindState::Env { .. } => self.env_vault.vars.len(),
            VaultKindState::Skill { .. } => self.skills_vault.skills.len(),
            VaultKindState::Tool { .. } => self.tools_vault.tools.len(),
            VaultKindState::Ref { .. } => self.refs_vault.references.len(),
            VaultKindState::Model { .. } => self.models_vault.models.len(),
            VaultKindState::Server { .. } => self.servers_vault.vars.len(),
            VaultKindState::Setting { .. } => self.settings_vault.settings.len(),
            VaultKindState::Plugin { entries, .. } => entries.len(),
        }
    }

    pub(crate) fn vault_entry_name(&self, kind: &VaultKindState, idx: usize) -> Option<String> {
        match kind {
            VaultKindState::Env { .. } => self.env_vault.vars.get(idx).map(|e| e.key.clone()),
            VaultKindState::Skill { .. } => {
                self.skills_vault.skills.get(idx).map(|e| e.name.clone())
            }
            VaultKindState::Tool { .. } => self.tools_vault.tools.get(idx).map(|e| e.name.clone()),
            VaultKindState::Ref { .. } => {
                self.refs_vault.references.get(idx).map(|e| e.name.clone())
            }
            VaultKindState::Model { .. } => {
                self.models_vault.models.get(idx).map(|e| e.name.clone())
            }
            VaultKindState::Server { .. } => {
                self.servers_vault.vars.get(idx).map(|e| e.key.clone())
            }
            VaultKindState::Setting { .. } => self
                .settings_vault
                .settings
                .get(idx)
                .map(|e| e.name.clone()),
            VaultKindState::Plugin { entries, .. } => entries.get(idx).map(|e| e.id.clone()),
        }
    }

    /// Handle paste into the active vault editor, if one is open.
    pub(crate) fn paste_vault_modal(&mut self, data: &str) -> bool {
        let Some(m) = self.vault_modal.as_mut() else {
            return false;
        };
        if m.filtering {
            for ch in data.chars().filter(|&c| c != '\r' && c != '\n') {
                m.filter.insert(ch);
            }
            m.sel = 0;
            m.top.set(0);
            return true;
        }
        m.paste_into_editor(data)
    }

    pub(crate) fn vault_filtered_indices(&self, modal: &VaultModal) -> Vec<usize> {
        let len = self.vault_len(&modal.kind);
        let q = modal.filter.as_str().trim().to_lowercase();
        let only_tool = modal.tool_only();
        (0..len)
            .filter(|&i| {
                if let Some(k) = only_tool {
                    if self.tools_vault.tools.get(i).is_none_or(|t| t.kind != k) {
                        return false;
                    }
                }
                q.is_empty()
                    || self
                        .vault_entry_name(&modal.kind, i)
                        .is_some_and(|n| n.to_lowercase().contains(&q))
            })
            .collect()
    }

    fn switch_vault_tab_to(&mut self, modal: VaultModal, dest: usize) -> bool {
        if matches!(modal.target, VaultTarget::Project(_)) && modal.picked != modal.initial_picked {
            self.set_message("Unsaved picks — Enter applies, Esc cancels", Notice::Warn);
            self.vault_modal = Some(modal);
            return false;
        }
        if modal.target == VaultTarget::AddForm {
            match &modal.kind {
                VaultKindState::Env { .. } => self.add.env = modal.picked,
                VaultKindState::Skill { .. } => self.add.skills = modal.picked,
                VaultKindState::Tool { .. } => self.add.tools = modal.picked,
                VaultKindState::Ref { .. } => self.add.refs = modal.picked,
                _ => {}
            }
            match dest % 4 {
                0 => self.open_env_modal(VaultTarget::AddForm),
                1 => self.open_skill_modal(VaultTarget::AddForm),
                2 => self.open_tool_modal(VaultTarget::AddForm, None),
                _ => self.open_ref_modal(VaultTarget::AddForm),
            }
            return true;
        }
        let target = if matches!(modal.kind, VaultKindState::Server { .. }) {
            self.selected_vault_target()
        } else {
            modal.target
        };
        match dest % 9 {
            0 => self.open_env_modal(target),
            1 => self.open_skill_modal(target),
            2 => self.open_tool_modal(target, Some(ToolKind::Mcp)),
            3 => self.open_tool_modal(target, Some(ToolKind::Cli)),
            4 => self.open_plugin_modal(target),
            5 => self.open_ref_modal(target),
            6 => self.open_model_modal(target),
            7 => self.open_server_modal(),
            _ => self.open_setting_modal(target),
        }
        true
    }

    fn switch_vault_tab(&mut self, modal: VaultModal, forward: bool) {
        let count = if modal.target == VaultTarget::AddForm {
            4
        } else {
            9
        };
        let cur = match &modal.kind {
            VaultKindState::Env { .. } => 0,
            VaultKindState::Skill { .. } => 1,
            VaultKindState::Tool {
                only: Some(ToolKind::Cli),
                ..
            } => 3,
            VaultKindState::Tool { .. } => 2,
            VaultKindState::Plugin { .. } => 4,
            VaultKindState::Ref { .. } => 5,
            VaultKindState::Model { .. } => 6,
            VaultKindState::Server { .. } => 7,
            VaultKindState::Setting { .. } => 8,
        };
        let next = if forward {
            (cur + 1) % count
        } else {
            (cur + count - 1) % count
        };
        self.switch_vault_tab_to(modal, next);
    }

    /// Move selection up/down on mouse wheel when the vault modal is open.
    pub(crate) fn wheel_vault_modal(&mut self, up: bool) {
        let Some(mut modal) = self.vault_modal.take() else {
            return;
        };
        if modal.has_editor() {
            self.vault_modal = Some(modal);
            return;
        }
        let len = self.vault_filtered_indices(&modal).len();
        modal.confirm_delete = None;
        modal.sel = step_modal_sel(modal.sel, len, up);
        self.vault_modal = Some(modal);
    }

    /// Handle a left mouse click when the vault modal is open.
    pub(crate) fn click_vault_modal(&mut self, area: Size, m: MouseEvent) {
        let Some(mut modal) = self.vault_modal.take() else {
            return;
        };
        // A click while the skill overwrite question waits only dismisses it.
        if let VaultKindState::Skill {
            confirm_overwrite, ..
        } = &mut modal.kind
        {
            if confirm_overwrite.take().is_some() {
                self.vault_modal = Some(modal);
                return;
            }
        }
        let indices = self.vault_filtered_indices(&modal);
        let len = indices.len();
        let editor_h = if modal.has_editor() {
            modal.editor_rows()
        } else {
            0
        };
        let popup = vault_popup(area.into());
        let at = ratatui::layout::Position::new(m.column, m.row);
        if !popup.contains(at) {
            if modal.has_editor() {
                // Do not discard unsaved editor input on an accidental outside click.
                self.vault_modal = Some(modal);
            }
            return;
        }
        let inner = popup.inner(ratatui::layout::Margin::new(1, 1));
        if !modal.has_editor() && inner.height >= 5 && m.row == inner.y {
            let mut x = inner.x + 1;
            for &(lbl, idx) in vault_tabs(modal.target) {
                let w = lbl.len() as u16;
                if m.column >= x && m.column < x + w {
                    self.switch_vault_tab_to(modal, idx);
                    return;
                }
                x = x.saturating_add(w + 1);
            }
        }
        let list = vault_list_rect(popup, editor_h);
        if list.contains(at) && !modal.has_editor() {
            let i = modal.top.get() + usize::from(m.row - list.y);
            if i == len && len > 0 {
                modal.confirm_delete = None;
                modal.sel = i;
                modal.open_blank_editor();
            } else if i < len {
                modal.confirm_delete = None;
                modal.sel = i;
                // Only toggle the checkbox when clicking the `[x]`/`[ ]` columns;
                // clicking the row body selects it for editing/deleting/testing.
                if modal.target != VaultTarget::VaultOnly && m.column < list.x + 4 {
                    if let Some(real_i) = indices.get(i).copied() {
                        if let Some(name) = self.vault_entry_name(&modal.kind, real_i) {
                            self.toggle_pick(&mut modal, name);
                        }
                    }
                }
            }
        }
        self.vault_modal = Some(modal);
    }

    /// Route keyboard input to the open vault modal.
    pub(crate) fn key_vault_modal(&mut self, k: KeyEvent) {
        let Some(mut modal) = self.vault_modal.take() else {
            return;
        };
        if self.handle_vault_key(&mut modal, k) {
            self.vault_modal = Some(modal);
        }
    }

    /// Returns `true` to keep `modal` open, `false` to close it.
    pub(crate) fn handle_vault_key(&mut self, modal: &mut VaultModal, k: KeyEvent) -> bool {
        if let Some(target_name) = modal.confirm_delete.clone() {
            match confirm_destructive_key(k.code) {
                Some(true) => {
                    modal.confirm_delete = None;
                    self.delete_vault_entry(modal, &target_name);
                }
                Some(false) => modal.confirm_delete = None,
                None => {}
            }
            return true;
        }
        if let VaultKindState::Skill {
            confirm_overwrite: over,
            ..
        } = &mut modal.kind
        {
            if over.is_some() {
                match confirm_destructive_key(k.code) {
                    Some(true) => {
                        *over = None;
                        return self.sync_skill_modal(modal, true);
                    }
                    // Esc goes back to the list; n syncs everything else.
                    Some(false) if k.code == KeyCode::Esc => *over = None,
                    Some(false) => {
                        *over = None;
                        return self.sync_skill_modal(modal, false);
                    }
                    None => {}
                }
                return true;
            }
        }
        if modal.has_editor() {
            self.handle_vault_editor_key(modal, k);
            return true;
        }

        if modal.filtering {
            match k.code {
                KeyCode::Esc => {
                    modal.filter.clear();
                    modal.filtering = false;
                    modal.sel = 0;
                    modal.top.set(0);
                }
                KeyCode::Enter => {
                    modal.filtering = false;
                }
                _ => {
                    if modal.filter.edit_key(k) == Some(true) {
                        modal.sel = 0;
                        modal.top.set(0);
                    }
                }
            }
            return true;
        }

        let kh = hotkey_event(k);
        let indices = self.vault_filtered_indices(modal);
        let len = indices.len();
        let real_sel = indices.get(modal.sel).copied();
        let can_pick = modal.target != VaultTarget::VaultOnly;
        match kh.code {
            KeyCode::Esc if !modal.filter.is_empty() => {
                modal.filter.clear();
                modal.sel = 0;
                modal.top.set(0);
            }
            KeyCode::Esc => return false,
            KeyCode::Char(c) if c == modal.close_hotkey() => return false,
            KeyCode::Char(c @ ('E' | 'K' | 'T' | 'I' | 'B' | 'R' | 'O' | 'V' | 'C'))
                if !(modal.target == VaultTarget::AddForm
                    && matches!(c, 'I' | 'B' | 'O' | 'V' | 'C')) =>
            {
                let dest = match c {
                    'E' => 0,
                    'K' => 1,
                    'T' => 2,
                    'I' => 3,
                    'B' => 4,
                    'R' => 5,
                    'O' => 6,
                    'V' => 7,
                    _ => 8,
                };
                let owned = std::mem::replace(
                    modal,
                    VaultModal::new(
                        VaultTarget::VaultOnly,
                        BTreeSet::new(),
                        VaultKindState::Server { editor: None },
                    ),
                );
                self.switch_vault_tab_to(owned, dest);
                return false;
            }
            KeyCode::Tab => {
                let owned = std::mem::replace(
                    modal,
                    VaultModal::new(
                        VaultTarget::VaultOnly,
                        BTreeSet::new(),
                        VaultKindState::Server { editor: None },
                    ),
                );
                self.switch_vault_tab(owned, true);
                return false;
            }
            KeyCode::BackTab => {
                let owned = std::mem::replace(
                    modal,
                    VaultModal::new(
                        VaultTarget::VaultOnly,
                        BTreeSet::new(),
                        VaultKindState::Server { editor: None },
                    ),
                );
                self.switch_vault_tab(owned, false);
                return false;
            }
            KeyCode::Char('/') => {
                modal.filtering = true;
            }
            // Rows are the vault items followed by "+ New <noun>..." at index `len`.
            KeyCode::Up | KeyCode::Char('k') => modal.sel = (modal.sel + len) % (len + 1),
            KeyCode::Down | KeyCode::Char('j') => modal.sel = (modal.sel + 1) % (len + 1),
            KeyCode::PageDown => modal.sel = (modal.sel + 8).min(len),
            KeyCode::PageUp => modal.sel = modal.sel.saturating_sub(8),
            KeyCode::Home => modal.sel = 0,
            KeyCode::End => modal.sel = len,
            KeyCode::Enter | KeyCode::Char(' ') if modal.sel >= len => {
                modal.open_blank_editor();
            }
            KeyCode::Char(' ') if can_pick && len > 0 => {
                if let Some(ri) = real_sel {
                    if let Some(name) = self.vault_entry_name(&modal.kind, ri) {
                        self.toggle_pick(modal, name);
                    }
                }
            }
            KeyCode::Char('A') if can_pick && len > 0 && !modal.is_model() => {
                let visible_names: Vec<String> = indices
                    .iter()
                    .filter_map(|&ri| self.vault_entry_name(&modal.kind, ri))
                    .collect();
                if visible_names.iter().all(|n| modal.picked.contains(n)) {
                    for n in &visible_names {
                        modal.picked.remove(n);
                    }
                } else {
                    for n in visible_names {
                        modal.picked.insert(n);
                    }
                }
            }
            KeyCode::Char('v') => {
                if let VaultKindState::Env { reveal, .. }
                | VaultKindState::Model { reveal, .. }
                | VaultKindState::Setting { reveal, .. } = &mut modal.kind
                {
                    *reveal = !*reveal;
                }
            }
            KeyCode::Char('t') if modal.is_model() && len > 0 => {
                if let Some(m) = real_sel
                    .and_then(|ri| self.models_vault.models.get(ri))
                    .cloned()
                {
                    self.message = (format!("Testing endpoint {}...", m.name), Notice::Info);
                    let tx = self.model_tx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send((m.name.clone(), models::test_model(&m)));
                    });
                }
            }
            KeyCode::Char('s') if modal.is_synced_vault() => self.start_sync_from_vault(),
            KeyCode::Char('a' | 'n') => modal.open_blank_editor(),
            KeyCode::Char('e') if len > 0 => {
                if let Some(ri) = real_sel {
                    self.open_edit_in_vault(modal, ri);
                }
            }
            KeyCode::Char('d') | KeyCode::Delete if len > 0 => {
                if let Some(ri) = real_sel {
                    if let Some(name) = self.vault_entry_name(&modal.kind, ri) {
                        modal.confirm_delete = Some(name);
                    }
                }
            }
            KeyCode::Enter => return self.commit_vault_modal(modal),
            _ => {}
        }
        true
    }

    fn delete_vault_entry(&mut self, modal: &mut VaultModal, target_name: &str) {
        self.reload_vaults();
        match &mut modal.kind {
            VaultKindState::Env { .. } => {
                let mut next_vault = self.env_vault.clone();
                envvault::remove_env(&mut next_vault, target_name);
                match envvault::save_env(&next_vault) {
                    Ok(()) => {
                        self.env_vault = next_vault;
                        modal.picked.remove(target_name);
                        modal.initial_picked.remove(target_name);
                        self.add.env.remove(target_name);
                        modal.sel = modal.sel.min(self.env_vault.vars.len().saturating_sub(1));
                        self.propagate_env_change(modal, target_name, None);
                        self.remind_unsent();
                    }
                    Err(e) => self.message = (format!("Save failed: {e:#}"), Notice::Error),
                }
            }
            VaultKindState::Skill { .. } => {
                let mut next_vault = self.skills_vault.clone();
                skills::remove_skill(&mut next_vault, target_name);
                match skills::save_skills(&next_vault) {
                    Ok(()) => {
                        self.skills_vault = next_vault;
                        modal.picked.remove(target_name);
                        modal.initial_picked.remove(target_name);
                        self.add.skills.remove(target_name);
                        modal.sel = modal
                            .sel
                            .min(self.skills_vault.skills.len().saturating_sub(1));
                    }
                    Err(e) => self.message = (format!("Save failed: {e:#}"), Notice::Error),
                }
            }
            VaultKindState::Tool { only, .. } => {
                let mut next_vault = self.tools_vault.clone();
                tools::remove_tool(&mut next_vault, target_name);
                match tools::save_tools(&next_vault) {
                    Ok(()) => {
                        self.tools_vault = next_vault;
                        modal.picked.remove(target_name);
                        modal.initial_picked.remove(target_name);
                        self.add.tools.remove(target_name);
                        let count = self
                            .tools_vault
                            .tools
                            .iter()
                            .filter(|t| only.is_none_or(|k| t.kind == k))
                            .count();
                        modal.sel = modal.sel.min(count.saturating_sub(1));
                    }
                    Err(e) => self.message = (format!("Save failed: {e:#}"), Notice::Error),
                }
            }
            VaultKindState::Ref { .. } => {
                let mut next_vault = self.refs_vault.clone();
                refs::remove_ref(&mut next_vault, target_name);
                match refs::save_refs(&next_vault) {
                    Ok(()) => {
                        self.refs_vault = next_vault;
                        modal.picked.remove(target_name);
                        modal.initial_picked.remove(target_name);
                        self.add.refs.remove(target_name);
                        modal.sel = modal
                            .sel
                            .min(self.refs_vault.references.len().saturating_sub(1));
                    }
                    Err(e) => self.message = (format!("Save failed: {e:#}"), Notice::Error),
                }
            }
            // ponytail: projects keep the deleted model's variables in .env
            // until synced; deleting never rewrites other projects.
            VaultKindState::Model { .. } => {
                let mut next_vault = self.models_vault.clone();
                next_vault.models.retain(|m| m.name != target_name);
                match models::save_models(&next_vault) {
                    Ok(()) => {
                        self.models_vault = next_vault;
                        modal.picked.remove(target_name);
                        modal.initial_picked.remove(target_name);
                        modal.sel = modal
                            .sel
                            .min(self.models_vault.models.len().saturating_sub(1));
                    }
                    Err(e) => self.message = (format!("Save failed: {e:#}"), Notice::Error),
                }
            }
            // ponytail: projects on a deleted server keep their user@host:dir
            // path and still open over ssh; nothing is rewritten.
            VaultKindState::Server { .. } => {
                let mut next = self.servers_vault.clone();
                next.vars.retain(|s| s.key != target_name);
                match servers_path().and_then(|p| envvault::save_env_to(&next, &p)) {
                    Ok(()) => {
                        self.servers_vault = next;
                    }
                    Err(e) => self.message = (format!("Save failed: {e:#}"), Notice::Error),
                }
            }
            // ponytail: projects keep the deleted block's settings, like models;
            // untick it there first to take them out.
            VaultKindState::Setting { .. } => {
                let mut next = self.settings_vault.clone();
                next.settings.retain(|s| s.name != target_name);
                match claude_settings::save_settings(&next) {
                    Ok(()) => {
                        self.settings_vault = next;
                        modal.picked.remove(target_name);
                        modal.initial_picked.remove(target_name);
                    }
                    Err(e) => self.message = (format!("Save failed: {e:#}"), Notice::Error),
                }
            }
            VaultKindState::Plugin { entries, .. } => {
                let mut next = self.plugins_vault.clone();
                if plugins::remove_plugin(&mut next, target_name) {
                    match plugins::save_plugins(&next) {
                        Ok(()) => {
                            self.plugins_vault = next;
                            *entries = plugins::merged_view(
                                &self.plugins_vault,
                                &plugins::discover_installed(),
                            );
                            modal.picked.remove(target_name);
                            modal.initial_picked.remove(target_name);
                        }
                        Err(e) => self.message = (format!("Save failed: {e:#}"), Notice::Error),
                    }
                } else {
                    self.set_message(
                        "Installed plugin comes from ~/.claude/plugins; untick to disable in project",
                        Notice::Info,
                    );
                }
            }
        }
        let vis_len = self.vault_filtered_indices(modal).len();
        modal.sel = modal.sel.min(vis_len.saturating_sub(1));
    }

    fn open_edit_in_vault(&self, modal: &mut VaultModal, sel_idx: usize) {
        match &mut modal.kind {
            VaultKindState::Env { editor, .. } => {
                if let Some(entry) = self.env_vault.vars.get(sel_idx) {
                    let mut key_in = LineInput::new();
                    key_in.set(&entry.key);
                    let mut val_in = LineInput::new();
                    val_in.set(&entry.value);
                    *editor = Some(EnvEditor {
                        key: key_in,
                        value: val_in,
                        field: 1,
                        editing_key: Some(entry.key.clone()),
                        err: String::new(),
                    });
                }
            }
            VaultKindState::Skill { editor, .. } => {
                if let Some(entry) = self.skills_vault.skills.get(sel_idx) {
                    let mut name_in = LineInput::new();
                    name_in.set(&entry.name);
                    let mut desc_in = LineInput::new();
                    desc_in.set(&entry.description);
                    let mut body_in = LineInput::new();
                    let (preview, preserved) = if let Some(src) = &entry.source_path {
                        (src.clone(), None)
                    } else if entry.instructions.contains('\n') || entry.instructions.contains('\r')
                    {
                        let single = entry
                            .instructions
                            .lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ");
                        (single, Some(entry.instructions.clone()))
                    } else {
                        (entry.instructions.clone(), None)
                    };
                    body_in.set(&preview);
                    *editor = Some(SkillEditor {
                        name: name_in,
                        desc: desc_in,
                        body: body_in,
                        field: 1,
                        editing_name: Some(entry.name.clone()),
                        initial_body_preview: preview,
                        preserved_multiline: preserved,
                        err: String::new(),
                    });
                }
            }
            VaultKindState::Tool { editor, .. } => {
                if let Some(entry) = self.tools_vault.tools.get(sel_idx) {
                    let mut name_in = LineInput::new();
                    name_in.set(&entry.name);
                    let mut cmd_in = LineInput::new();
                    cmd_in.set(&entry.command);
                    let mut desc_in = LineInput::new();
                    desc_in.set(&entry.description);
                    *editor = Some(ToolEditor {
                        kind: entry.kind,
                        name: name_in,
                        command: cmd_in,
                        desc: desc_in,
                        field: 2,
                        editing_name: Some(entry.name.clone()),
                        preserved_env: entry.env.clone(),
                        err: String::new(),
                    });
                }
            }
            VaultKindState::Ref { editor, .. } => {
                if let Some(entry) = self.refs_vault.references.get(sel_idx) {
                    let mut name_in = LineInput::new();
                    name_in.set(&entry.name);
                    let mut url_in = LineInput::new();
                    url_in.set(&entry.url);
                    let mut desc_in = LineInput::new();
                    desc_in.set(&entry.description);
                    *editor = Some(RefEditor {
                        name: name_in,
                        url: url_in,
                        desc: desc_in,
                        field: 1,
                        editing_name: Some(entry.name.clone()),
                        err: String::new(),
                    });
                }
            }
            VaultKindState::Model { editor, .. } => {
                if let Some(entry) = self.models_vault.models.get(sel_idx) {
                    let mut ed = ModelEditor::blank();
                    ed.provider = entry.provider;
                    ed.name.set(&entry.name);
                    ed.model.set(&entry.model);
                    ed.endpoint.set(&entry.endpoint);
                    ed.token.set(&entry.token);
                    ed.field = 2;
                    ed.editing_name = Some(entry.name.clone());
                    *editor = Some(ed);
                }
            }
            VaultKindState::Server { editor } => {
                if let Some(entry) = self.servers_vault.vars.get(sel_idx) {
                    let mut ed = EnvEditor::blank();
                    ed.key.set(&entry.key);
                    ed.value.set(&entry.value);
                    ed.field = 1;
                    ed.editing_key = Some(entry.key.clone());
                    *editor = Some(ed);
                }
            }
            VaultKindState::Setting { editor, .. } => {
                if let Some(entry) = self.settings_vault.settings.get(sel_idx) {
                    let mut ed = EnvEditor::blank();
                    ed.key.set(&entry.name);
                    // The file may have been edited by hand over several lines.
                    let json = entry.block().map(|b| claude_settings::one_line(&b));
                    ed.value.set(json.as_ref().unwrap_or(&entry.json));
                    ed.field = 1;
                    ed.editing_key = Some(entry.name.clone());
                    *editor = Some(ed);
                }
            }
            VaultKindState::Plugin {
                entries, editor, ..
            } => {
                if let Some(entry) = entries.get(sel_idx) {
                    let mut name_in = LineInput::new();
                    name_in.set(&entry.id);
                    let mut url_in = LineInput::new();
                    url_in.set(&entry.repo);
                    let mut desc_in = LineInput::new();
                    desc_in.set(&entry.description);
                    *editor = Some(RefEditor {
                        name: name_in,
                        url: url_in,
                        desc: desc_in,
                        field: 1,
                        editing_name: Some(entry.id.clone()),
                        err: String::new(),
                    });
                }
            }
        }
    }

    pub(crate) fn handle_vault_editor_key(&mut self, modal: &mut VaultModal, k: KeyEvent) {
        if k.code == KeyCode::Esc {
            modal.close_editor();
            return;
        }
        if k.code == KeyCode::Enter {
            match &mut modal.kind {
                VaultKindState::Env { .. } => self.save_env_editor(modal),
                VaultKindState::Skill { .. } => self.save_skill_editor(modal),
                VaultKindState::Tool { .. } => self.save_tool_editor(modal),
                VaultKindState::Ref { .. } => self.save_ref_editor(modal),
                VaultKindState::Model { .. } => self.save_model_editor(modal),
                VaultKindState::Server { .. } => self.save_server_editor(modal),
                VaultKindState::Setting { .. } => self.save_setting_editor(modal),
                VaultKindState::Plugin { .. } => self.save_plugin_editor(modal),
            }
            return;
        }
        match &mut modal.kind {
            VaultKindState::Env {
                editor: Some(ed), ..
            }
            | VaultKindState::Server { editor: Some(ed) }
            | VaultKindState::Setting {
                editor: Some(ed), ..
            } => match k.code {
                KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => {
                    ed.field = 1 - ed.field;
                }
                _ => {
                    let input = if ed.field == 0 {
                        &mut ed.key
                    } else {
                        &mut ed.value
                    };
                    if input.edit_key(k) == Some(true) {
                        ed.err.clear();
                    }
                }
            },
            VaultKindState::Skill {
                editor: Some(ed), ..
            } => match k.code {
                KeyCode::Tab | KeyCode::Down => ed.field = (ed.field + 1) % 3,
                KeyCode::BackTab | KeyCode::Up => ed.field = (ed.field + 2) % 3,
                _ => {
                    let input = match ed.field {
                        0 => &mut ed.name,
                        1 => &mut ed.desc,
                        _ => &mut ed.body,
                    };
                    if input.edit_key(k) == Some(true) {
                        ed.err.clear();
                    }
                }
            },
            VaultKindState::Tool {
                only,
                editor: Some(ed),
                ..
            } => match k.code {
                KeyCode::Tab | KeyCode::Down => {
                    ed.field = if only.is_some() {
                        if ed.field >= 3 || ed.field == 0 {
                            1
                        } else {
                            ed.field + 1
                        }
                    } else {
                        (ed.field + 1) % 4
                    };
                }
                KeyCode::BackTab | KeyCode::Up => {
                    ed.field = if only.is_some() {
                        if ed.field <= 1 {
                            3
                        } else {
                            ed.field - 1
                        }
                    } else {
                        (ed.field + 3) % 4
                    };
                }
                KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                    if ed.field == 0 && only.is_none() =>
                {
                    ed.kind = ed.kind.toggled();
                    ed.err.clear();
                }
                _ if ed.field != 0 => {
                    let input = match ed.field {
                        1 => &mut ed.name,
                        2 => &mut ed.command,
                        _ => &mut ed.desc,
                    };
                    if input.edit_key(k) == Some(true) {
                        ed.err.clear();
                    }
                }
                _ => {}
            },
            VaultKindState::Ref {
                editor: Some(ed), ..
            }
            | VaultKindState::Plugin {
                editor: Some(ed), ..
            } => match k.code {
                KeyCode::Tab | KeyCode::Down => ed.field = (ed.field + 1) % 3,
                KeyCode::BackTab | KeyCode::Up => ed.field = (ed.field + 2) % 3,
                _ => {
                    let input = match ed.field {
                        0 => &mut ed.name,
                        1 => &mut ed.url,
                        _ => &mut ed.desc,
                    };
                    if input.edit_key(k) == Some(true) {
                        ed.err.clear();
                    }
                }
            },
            VaultKindState::Model {
                editor: Some(ed), ..
            } => match k.code {
                KeyCode::Tab | KeyCode::Down => ed.field = (ed.field + 1) % 5,
                KeyCode::BackTab | KeyCode::Up => ed.field = (ed.field + 4) % 5,
                KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') if ed.field == 0 => {
                    ed.provider = ed.provider.next();
                    ed.err.clear();
                }
                _ => {
                    if let Some(input) = ed.input() {
                        if input.edit_key(k) == Some(true) {
                            ed.err.clear();
                        }
                    }
                }
            },
            _ => {}
        }
    }
}
