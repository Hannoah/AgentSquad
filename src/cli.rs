//! CLI subcommand dispatch and handlers.

use anyhow::{bail, Context, Result};
use std::{
    env,
    io::{self, IsTerminal, Read},
};

use crate::app;
use crate::config::{
    build_project, check_superior, clean_path, create_missing_dir, display_order, load,
    persist_add, persist_remove, persist_under, shell, Kind,
};
use crate::ui::{cli_help, empty_list_hint, list_table};
use crate::updater::{install_update, is_newer, latest_tag_result};
use crate::{
    completion, config, envvault, knowledge, ledger, prompts, refs, secretsync, skills, tools,
    updater,
};

pub(crate) fn parse_update_args(args: &[String]) -> Result<bool> {
    match args {
        [] => Ok(false),
        [flag] if flag == "--check" => Ok(true),
        _ => bail!("Usage: squad update [--check]"),
    }
}

pub fn run(args: Vec<String>) -> Result<()> {
    if matches!(
        args.first().map(String::as_str),
        Some("--help" | "-h" | "help")
    ) {
        println!("{}", cli_help());
        return Ok(());
    }
    if matches!(
        args.first().map(String::as_str),
        Some("--version" | "-V" | "version")
    ) {
        println!("squad {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // Needs no config, so a broken config.toml must not block updating.
    if args.first().map(String::as_str) == Some("update") {
        let check_only = parse_update_args(&args[1..])?;
        if cfg!(debug_assertions) {
            bail!("Debug builds never self-update; install a release build first");
        }
        if !updater::SUPPORTED {
            bail!("Releases are built for Windows and macOS only; update from source here");
        }
        let current = env!("CARGO_PKG_VERSION");
        let tag = latest_tag_result()?;
        if !is_newer(current, &tag) {
            println!("squad v{current} is up to date (latest {tag})");
            return Ok(());
        }
        println!("squad {tag} is available (you have v{current})");
        if check_only {
            return Ok(());
        }
        println!("Downloading and verifying {tag}...");
        install_update(&tag)?;
        println!("Updated to {tag}. Restart squad to use it.");
        return Ok(());
    }
    // Claude Code's hooks (see ledger::hook_settings); need no config either.
    if args.first().map(String::as_str) == Some("hook") {
        let sub = args.get(1).map(String::as_str);
        if !matches!(
            sub,
            Some("start" | "stop" | "notify" | "permission" | "statusline")
        ) {
            bail!(
                "Usage: squad hook start|stop|notify|permission|statusline (run by Claude Code, not by hand)"
            );
        }
        let mut input = String::new();
        let _ = io::stdin().read_to_string(&mut input);
        if sub == Some("statusline") {
            let cwd = env::current_dir().unwrap_or_default();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            print!("{}", crate::usage::status_line_hook(&input, &cwd, now));
            return Ok(());
        }
        if sub == Some("start") {
            // Tells squad this session's hooks are live (and the transcript).
            ledger::write_state(ledger::STATE_START, &input);
            // The shared lessons' index, never their bodies, joins the context.
            // A project with a ledger also gets told to read it.
            let in_ledger = env::current_dir()
                .ok()
                .is_some_and(|d| d.ancestors().any(|a| a.join(ledger::DIR).is_dir()));
            let lead = if in_ledger { ledger::START_NOTE } else { "" };
            if let Ok(dir) = knowledge::ensure() {
                println!("{}", knowledge::session_start_json(&dir, lead));
            }
            return Ok(());
        }
        if sub == Some("permission") {
            ledger::write_state(ledger::STATE_ASKING, &input);
            return Ok(());
        }
        if sub == Some("notify") {
            if ledger::notification_asks(&input) {
                ledger::write_state(ledger::STATE_ASKING, &input);
            }
            return Ok(());
        }
        match env::current_dir()
            .ok()
            .and_then(|d| ledger::stop_hook(&input, &d, crate::knowledge::ensure().ok().as_deref()))
        {
            // Sent back to file a SITREP: the turn goes on.
            Some(out) => println!("{out}"),
            None => ledger::write_state(ledger::STATE_DONE, &input),
        }
        return Ok(());
    }
    // `squad prompt import <export.json>`: bring a prompt-vault library over.
    if args.first().map(String::as_str) == Some("prompt") {
        const USAGE: &str = "Usage: squad prompt <list | import <prompt-vault export.json>>";
        let dir = prompts::dir()?;
        match (args.get(1).map(String::as_str), args.get(2)) {
            (Some("list") | None, _) => {
                for p in prompts::load_all(&dir)? {
                    println!("{}", config::sanitize_chrome_line(&p.title));
                }
            }
            (Some("import"), Some(file)) => {
                let text =
                    std::fs::read_to_string(file).with_context(|| format!("Cannot read {file}"))?;
                let (added, updated) = prompts::import(&dir, &text)?;
                println!("Imported prompts: {added} new, {updated} updated");
            }
            _ => bail!("{USAGE}"),
        }
        return Ok(());
    }
    // Any agent, any time: the shared lessons' index, or those matching a word.
    if args.first().map(String::as_str) == Some("lessons") {
        let dir = knowledge::ensure()?;
        print!("{}", knowledge::index(&dir, &args[1..].join(" ")));
        return Ok(());
    }
    // Shell completion needs no config: `squad completion powershell|bash`.
    if args.first().map(String::as_str) == Some("completion") {
        let shell = args.get(1).map(String::as_str).unwrap_or("");
        match completion::script_for(shell) {
            Some(script) => {
                print!("{script}");
                return Ok(());
            }
            None => bail!("Usage: squad completion <powershell|bash>"),
        }
    }
    let c = load()?;
    match args.first().map(String::as_str) {
        None => app::run(c, None, Vec::new()),
        // Used by the update restart: start these sessions again, stay in the manager.
        Some("resume") => {
            let idx = args[1..]
                .iter()
                .filter_map(|n| {
                    c.projects
                        .iter()
                        .position(|p| p.name.eq_ignore_ascii_case(n))
                })
                .collect();
            app::run(c, None, idx)
        }
        Some("add") => {
            // The path may be omitted for services: `squad add --kind service -- cmd`.
            const USAGE: &str =
                "Usage: squad add [<path>] [--kind agent|service] [--autostart] [--restart-on-crash] [--ledger] [--create] [--under <commander>] [--env KEY[,KEY...]] [--skill NAME[,NAME...]] [--tool NAME[,NAME...]] [--ref NAME[,NAME...]] [-- command args...] (path optional for services)";
            let tail: &[String] = args.get(1..).unwrap_or(&[]);
            let (path_raw, tail) = match tail.first().map(String::as_str) {
                Some(flag) if flag.starts_with("--") => ("", tail),
                Some(_) => (tail[0].as_str(), &tail[1..]),
                None => ("", tail),
            };
            let mut kind = Kind::default();
            let mut autostart = false;
            let mut restart_on_crash = false;
            let mut ledger = false;
            let mut create = false;
            let mut under: Option<String> = None;
            let mut env_keys: Vec<String> = Vec::new();
            let mut skill_names: Vec<String> = Vec::new();
            let mut tool_names: Vec<String> = Vec::new();
            let mut ref_names: Vec<String> = Vec::new();
            let mut command: Option<Vec<String>> = None;
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--kind" => {
                        let v = tail.get(i + 1).context(USAGE)?;
                        kind = v.parse()?;
                        i += 2;
                    }
                    "--autostart" => {
                        autostart = true;
                        i += 1;
                    }
                    "--restart-on-crash" => {
                        restart_on_crash = true;
                        i += 1;
                    }
                    "--ledger" => {
                        ledger = true;
                        i += 1;
                    }
                    "--create" => {
                        create = true;
                        i += 1;
                    }
                    "--under" => {
                        under = Some(tail.get(i + 1).context(USAGE)?.clone());
                        i += 2;
                    }
                    "--env" => {
                        push_csv(&mut env_keys, tail.get(i + 1).context(USAGE)?);
                        i += 2;
                    }
                    "--skill" | "--skills" => {
                        push_csv(&mut skill_names, tail.get(i + 1).context(USAGE)?);
                        i += 2;
                    }
                    "--tool" | "--tools" => {
                        push_csv(&mut tool_names, tail.get(i + 1).context(USAGE)?);
                        i += 2;
                    }
                    "--ref" | "--refs" => {
                        push_csv(&mut ref_names, tail.get(i + 1).context(USAGE)?);
                        i += 2;
                    }
                    "--" => {
                        if i + 1 >= tail.len() {
                            bail!("Use -- before command: squad add [<path>] -- claude");
                        }
                        command = Some(tail[i + 1..].to_vec());
                        break;
                    }
                    other => {
                        bail!("Unknown option: {other}. Use --kind agent|service, --autostart, --restart-on-crash, --ledger, --create, --under <commander>, --env KEY, --skill NAME, --tool NAME, --ref NAME or -- command")
                    }
                }
            }
            if create {
                create_missing_dir(path_raw)?;
            } else if !clean_path(path_raw).is_empty()
                && !std::path::Path::new(clean_path(path_raw)).exists()
                && config::remote(std::path::Path::new(clean_path(path_raw))).is_none()
            {
                bail!(
                    "Folder {} does not exist. Add --create to make it.",
                    clean_path(path_raw)
                );
            }
            let vault = if env_keys.is_empty() {
                None
            } else {
                let v = envvault::load_env()?;
                for k in &env_keys {
                    if !v.vars.iter().any(|e| e.key == *k) {
                        bail!(
                            "Unknown secret: {k}. Register it with `squad secret set {k} <value>`."
                        );
                    }
                }
                Some(v)
            };
            let s_vault = if skill_names.is_empty() {
                None
            } else {
                let v = skills::load_skills()?;
                for name in &skill_names {
                    let norm = skills::validate_skill_name(name).map_err(anyhow::Error::msg)?;
                    if !v.skills.iter().any(|s| s.name == norm) {
                        bail!("Unknown shared skill: {name}. Register it with `squad skills add {name} ...`.");
                    }
                }
                Some(v)
            };
            let t_vault = if tool_names.is_empty() {
                None
            } else {
                let v = tools::load_tools()?;
                for name in &tool_names {
                    if !v.tools.iter().any(|t| t.name.eq_ignore_ascii_case(name)) {
                        bail!("Unknown shared tool: {name}. Register it with `squad tools add {name} ...`.");
                    }
                }
                Some(v)
            };
            let r_vault = if ref_names.is_empty() {
                None
            } else {
                let v = refs::load_refs()?;
                for name in &ref_names {
                    if !v
                        .references
                        .iter()
                        .any(|r| r.name.eq_ignore_ascii_case(name))
                    {
                        bail!("Unknown shared reference: {name}. Register it with `squad refs add {name} --url <URL>`.");
                    }
                }
                Some(v)
            };
            let mut p = build_project(&c.projects, path_raw, kind, command.unwrap_or_else(shell))
                .map_err(anyhow::Error::msg)?;
            p.autostart = autostart;
            p.restart_on_crash = restart_on_crash;
            p.ledger = ledger;
            if restart_on_crash && kind != Kind::Service {
                eprintln!("Note: --restart-on-crash only acts on services; it is stored but ignored for agents.");
            }
            if let Some(u) = under {
                p.reports_to =
                    Some(check_superior(&c.projects, kind, &u).map_err(anyhow::Error::msg)?);
            }
            // Re-reads the file so a running squad's own writes are not clobbered.
            persist_add(&p)?;
            ledger::ensure_agent(&p);
            if p.reports_to.is_some() {
                // Report in to the commander (it learns its head count).
                ledger::report_transfer(&load()?.projects, &p.name, None);
            }
            if let Some(v) = vault {
                let (added, updated) = envvault::apply_dotenv_keys(&p.path, &v, &env_keys)?;
                println!(
                    "Updated {}/.env (+{added} added, {updated} updated)",
                    p.name
                );
            }
            if let Some(v) = s_vault {
                let (added, updated, kept) =
                    skills::apply_skill_names(&p.path, &v, &skill_names, false)?;
                println!(
                    "Updated {} skills (+{added} added, {updated} updated)",
                    p.name
                );
                print_kept_skills(&p.name, &kept);
            }
            if let Some(v) = t_vault {
                let (added, updated) = tools::apply_tool_names(&p.path, &v, &tool_names)?;
                println!(
                    "Updated {} tools (+{added} added, {updated} updated)",
                    p.name
                );
            }
            if let Some(v) = r_vault {
                let (added, updated) = refs::apply_ref_names(&p.path, &v, &ref_names)?;
                println!(
                    "Updated {} refs (+{added} added, {updated} updated)",
                    p.name
                );
            }
            match &p.reports_to {
                Some(c) => println!("Registered {} ({}) under {c}", p.name, kind.as_str()),
                None => println!("Registered {} ({})", p.name, kind.as_str()),
            }
            Ok(())
        }
        // A new agent on its own branch, in a git worktree beside the repo.
        Some("worktree") => {
            const USAGE: &str = "Usage: squad worktree <project> <branch> (new or existing branch)";
            let (Some(name), Some(branch)) = (args.get(1), args.get(2)) else {
                bail!(USAGE);
            };
            let src = c
                .projects
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(name))
                .with_context(|| format!("No project named '{name}'"))?;
            if crate::config::remote(&src.path).is_some() {
                bail!("Worktrees are made for local projects only");
            }
            let work = crate::worktree::create(&src.path, branch).map_err(anyhow::Error::msg)?;
            crate::worktree::copy_env(&src.path, &work);
            let p = crate::worktree::project_for(src, branch.trim(), work, &c.projects);
            persist_add(&p)?;
            ledger::ensure_agent(&p);
            ledger::report_transfer(&load()?.projects, &p.name, None);
            ledger::write_rosters(&load()?.projects);
            println!(
                "Registered {} on branch {} at {}",
                p.name,
                branch.trim(),
                p.path.display()
            );
            Ok(())
        }
        Some("under") => {
            let name = args
                .get(1)
                .context("Usage: squad under <name> [<commander>] (no commander clears it)")?;
            let under = args.get(2).map(String::as_str);
            let old = c
                .projects
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(name))
                .and_then(|p| p.reports_to.clone());
            persist_under(name, under)?;
            ledger::report_transfer(&load()?.projects, name, old.as_deref());
            match under {
                Some(u) => println!("{name} now reports to {u}"),
                None => println!("{name} now reports to no one"),
            }
            Ok(())
        }
        Some("list") => {
            // Machine-readable names for completion scripts and shell loops.
            if args.get(1).map(String::as_str) == Some("--names") {
                for &i in &display_order(&c.projects) {
                    println!("{}", c.projects[i].name);
                }
                return Ok(());
            }
            if c.projects.is_empty() {
                eprintln!("{}", empty_list_hint());
                return Ok(());
            }
            // Colors only on a real terminal; pipes and NO_COLOR stay plain.
            let color = io::stdout().is_terminal() && env::var("NO_COLOR").is_err();
            for line in list_table(&c.projects, color) {
                println!("{line}");
            }
            Ok(())
        }
        Some("remove") => {
            let name = args.get(1).context("Usage: squad remove <name>")?;
            if !c.projects.iter().any(|p| p.name.eq_ignore_ascii_case(name)) {
                bail!("Unknown project: {name}");
            }
            persist_remove(name)?;
            println!("Unregistered {name}; project files unchanged");
            Ok(())
        }
        Some("start") => {
            let name = args.get(1).context("Usage: squad start <name>")?;
            let i = c
                .projects
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(name))
                .with_context(|| format!("Project not registered: {name}"))?;
            app::run(c, Some(i), Vec::new())
        }
        Some("env" | "secret") => run_env_cli(&c, args.get(1..).unwrap_or(&[])),
        Some("skills") => run_skills_cli(&c, args.get(1..).unwrap_or(&[])),
        Some("tools") => run_tools_cli(&c, args.get(1..).unwrap_or(&[])),
        Some("refs" | "references") => run_refs_cli(&c, args.get(1..).unwrap_or(&[])),
        Some(other) => bail!("Unknown command: {other}. Use squad --help"),
    }
}

fn push_csv(dst: &mut Vec<String>, raw: &str) {
    for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        dst.push(item.to_string());
    }
}

fn find_project<'a>(c: &'a config::Config, name: &str) -> Result<&'a config::Project> {
    c.projects
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
        .with_context(|| format!("Unknown project: {name}"))
}

/// Carry a vault change of `key` into every project `.env` holding it.
fn report_env_propagation(
    c: &config::Config,
    key: &str,
    new: Option<&envvault::EnvEntry>,
) -> Result<()> {
    let dirs = c.projects.iter().map(|p| p.path.as_path());
    let (changed, errors) = envvault::propagate_env(dirs, key, new);
    if changed > 0 {
        println!("Updated {key} in {changed} project .env file(s)");
    }
    if !errors.is_empty() {
        bail!(".env update failed: {}", errors.join("; "));
    }
    Ok(())
}

fn run_env_cli(c: &config::Config, args: &[String]) -> Result<()> {
    const USAGE: &str =
        "Usage: squad secret <list | set KEY [VALUE] | remove KEY | apply <project> [KEY...] | unapply <project> KEY... | sync [<private-repo-url>] [--mine | --theirs] | phone>";
    match args.first().map(String::as_str) {
        Some("list") | None => {
            let vault = envvault::load_env()?;
            if vault.vars.is_empty() {
                println!("No secrets registered.");
                println!("Add one with: squad secret set KEY");
                return Ok(());
            }
            for e in &vault.vars {
                println!("{}={}", e.key, envvault::mask_value(&e.value));
            }
            Ok(())
        }
        Some("set") => {
            let key = args.get(1).context(USAGE)?;
            // Typed at a hidden prompt, a value stays out of shell history and `ps`.
            let value = match args.get(2) {
                Some(v) => v.clone(),
                None => {
                    let key = envvault::validate_env_key(key).map_err(anyhow::Error::msg)?;
                    let v = secretsync::read_password(&format!("Value for {key}"))?;
                    if v.is_empty() {
                        bail!("No value typed; nothing was saved");
                    }
                    v
                }
            };
            let mut vault = envvault::load_env()?;
            let inserted =
                envvault::upsert_env(&mut vault, key, &value).map_err(anyhow::Error::msg)?;
            envvault::save_env(&vault)?;
            let action = if inserted { "Registered" } else { "Updated" };
            println!("{action} secret {}", key.trim());
            let path = envvault::env_path()?;
            if inserted && secretsync::should_offer(&path) {
                println!("Saved on this PC only. To share across PCs: squad secret sync <private-repo-url>");
            }
            if !inserted {
                let entry = vault.vars.iter().find(|e| e.key == key.trim());
                report_env_propagation(c, key.trim(), entry)?;
            }
            Ok(())
        }
        Some("remove" | "rm") => {
            let key = args.get(1).context(USAGE)?;
            let mut vault = envvault::load_env()?;
            if !envvault::remove_env(&mut vault, key.trim()) {
                bail!("Unknown secret: {key}");
            }
            envvault::save_env(&vault)?;
            println!("Removed secret {}", key.trim());
            report_env_propagation(c, key.trim(), None)
        }
        Some("apply") => {
            let name = args.get(1).context(USAGE)?;
            let p = find_project(c, name)?;
            let vault = envvault::load_env()?;
            let keys: Vec<String> = if args.len() > 2 {
                args[2..].to_vec()
            } else {
                vault.vars.iter().map(|v| v.key.clone()).collect()
            };
            if keys.is_empty() {
                bail!("No secrets to apply. Register one with `squad secret set KEY VALUE`.");
            }
            let (added, updated) = envvault::apply_dotenv_keys(&p.path, &vault, &keys)?;
            println!(
                "Updated {}/.env (+{added} added, {updated} updated)",
                p.name
            );
            Ok(())
        }
        Some("unapply") => {
            let name = args.get(1).context(USAGE)?;
            if args.len() < 3 {
                bail!("{USAGE}");
            }
            let p = find_project(c, name)?;
            let removed = envvault::remove_dotenv(&p.path, &args[2..])?;
            println!("Updated {}/.env (-{removed} removed)", p.name);
            Ok(())
        }
        Some("phone") => {
            let path = envvault::env_path()?;
            let remote = secretsync::remote_url(&path)
                .context("Connect sync first: squad secret sync <private-repo-url>")?;
            println!("Make a token (once): https://github.com/settings/personal-access-tokens/new?name=squad-phone&contents=read&expires_in=366");
            println!("There choose: Repository access > Only select repositories > your sync repository.");
            let token = secretsync::read_password("Paste the token")?;
            let token = token.trim();
            let link = secretsync::phone_link(&remote, token)?;
            secretsync::check_phone_token(&remote, token)?;
            let code = secretsync::qr(&link)?;
            println!("\nOr send yourself this link:\n{link}");
            println!("\nThe code and link hold the token: do not share or screenshot them.");
            println!(
                "Scan with the phone camera, bookmark the page, then type the vault password."
            );
            // The code goes last and needs the whole window.
            let need = code.lines().count() + 1;
            let small = crossterm::terminal::size().is_ok_and(|(_, h)| usize::from(h) < need);
            if small && std::io::stdin().is_terminal() {
                println!("Make the window at least {need} rows tall, then press Enter.");
                std::io::stdin().read_line(&mut String::new())?;
            }
            println!("{code}");
            Ok(())
        }
        Some("sync") => {
            let (mut url, mut prefer) = (None, None);
            for arg in &args[1..] {
                match arg.as_str() {
                    "--mine" => prefer = Some(secretsync::Prefer::Mine),
                    "--theirs" => prefer = Some(secretsync::Prefer::Theirs),
                    a if url.is_none() && !a.starts_with('-') => url = Some(a),
                    _ => bail!("{USAGE}"),
                }
            }
            let mut ask = |new: bool| {
                if !new {
                    return secretsync::read_password("Vault password");
                }
                let first = secretsync::read_password(&format!(
                    "New vault password ({}+ characters, cannot be recovered)",
                    secretsync::MIN_PASSWORD
                ))?;
                if first != secretsync::read_password("Repeat it")? {
                    bail!("The passwords differ");
                }
                Ok(first)
            };
            let changes = secretsync::sync(&envvault::env_path()?, url, prefer, &mut ask)?;
            println!("Synced ({} local change(s))", changes.len());
            for key in &changes.skipped {
                println!("  ! {key} could not be read here and was not sent");
            }
            for (key, old, new) in &changes.changes {
                let mark = match (old, new) {
                    (None, _) => "+",
                    (_, None) => "-",
                    _ => "~",
                };
                let value = new.as_deref().or(old.as_deref());
                println!("  {mark} {}", secretsync::label(key, value));
            }
            let dirs = c.projects.iter().map(|p| p.path.as_path());
            let errors = secretsync::propagate(&changes, dirs);
            if !errors.is_empty() {
                bail!("Project update failed: {}", errors.join("; "));
            }
            Ok(())
        }
        Some(_) => bail!("{USAGE}"),
    }
}

fn run_skills_cli(c: &config::Config, args: &[String]) -> Result<()> {
    const USAGE: &str = "Usage: squad skills <list | add <name> [--path <dir|file> | --prompt <text>] [--desc <text>] | remove <name> | apply <project> [NAME...] [--force] | unapply <project> NAME...>";
    match args.first().map(String::as_str) {
        Some("list") | None => {
            let vault = skills::load_skills()?;
            if vault.skills.is_empty() {
                println!("No shared skills registered.");
                println!("Add one with: squad skills add <name> --path <dir|SKILL.md>");
                return Ok(());
            }
            for s in &vault.skills {
                let src = s
                    .source_path
                    .as_deref()
                    .map(|p| format!("path:{p}"))
                    .unwrap_or_else(|| "inline".to_string());
                if s.description.is_empty() {
                    println!("{}  [{src}]", s.name);
                } else {
                    println!("{}  [{src}]  {}", s.name, s.description);
                }
            }
            Ok(())
        }
        Some("add" | "set") => {
            let name = args.get(1).context(USAGE)?;
            let tail = args.get(2..).unwrap_or(&[]);
            let mut path_arg: Option<String> = None;
            let mut prompt_arg: Option<String> = None;
            let mut desc = String::new();
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--path" => {
                        path_arg = Some(tail.get(i + 1).context(USAGE)?.clone());
                        i += 2;
                    }
                    "--prompt" | "--instructions" => {
                        prompt_arg = Some(tail.get(i + 1).context(USAGE)?.clone());
                        i += 2;
                    }
                    "--desc" | "--description" => {
                        desc = tail.get(i + 1).context(USAGE)?.clone();
                        i += 2;
                    }
                    other => bail!("Unknown option: {other}. {USAGE}"),
                }
            }
            let (source_path, instructions) = match (path_arg, prompt_arg) {
                (Some(_), Some(_)) => bail!("Specify either --path or --prompt, not both."),
                (Some(p), None) => {
                    let (src, body) =
                        skills::classify_source_or_body(&p).map_err(anyhow::Error::msg)?;
                    if src.is_none() {
                        bail!("Source path does not exist: {p}");
                    }
                    (src, body)
                }
                (None, Some(text)) => {
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        bail!("Prompt cannot be empty.");
                    }
                    (None, trimmed.to_string())
                }
                (None, None) => bail!("{USAGE}"),
            };
            let mut vault = skills::load_skills()?;
            let entry = skills::SkillEntry {
                name: name.to_string(),
                description: desc,
                source_path,
                instructions,
            };
            let norm = skills::validate_skill_name(&entry.name).map_err(anyhow::Error::msg)?;
            let inserted = skills::upsert_skill(&mut vault, entry).map_err(anyhow::Error::msg)?;
            skills::save_skills(&vault)?;
            let action = if inserted { "Registered" } else { "Updated" };
            println!("{action} shared skill {norm}");
            Ok(())
        }
        Some("remove" | "rm") => {
            let name = args.get(1).context(USAGE)?;
            let mut vault = skills::load_skills()?;
            if !skills::remove_skill(&mut vault, name) {
                bail!("Unknown shared skill: {name}");
            }
            skills::save_skills(&vault)?;
            println!("Removed shared skill {}", name.trim().to_ascii_lowercase());
            Ok(())
        }
        Some("apply") => {
            let proj_name = args.get(1).context(USAGE)?;
            let p = find_project(c, proj_name)?;
            let vault = skills::load_skills()?;
            let tail = args.get(2..).unwrap_or(&[]);
            let force = tail.iter().any(|a| a == "--force");
            let named: Vec<String> = tail.iter().filter(|a| *a != "--force").cloned().collect();
            let names: Vec<String> = if named.is_empty() {
                vault.skills.iter().map(|s| s.name.clone()).collect()
            } else {
                named
            };
            if names.is_empty() {
                bail!(
                    "No shared skills to apply. Register one with `squad skills add <name> ...`."
                );
            }
            let (added, updated, kept) = skills::apply_skill_names(&p.path, &vault, &names, force)?;
            println!(
                "Updated {} skills (+{added} added, {updated} updated)",
                p.name
            );
            print_kept_skills(&p.name, &kept);
            Ok(())
        }
        Some("unapply") => {
            let proj_name = args.get(1).context(USAGE)?;
            if args.len() < 3 {
                bail!("{USAGE}");
            }
            let p = find_project(c, proj_name)?;
            let removed = skills::remove_skills(&p.path, &args[2..])?;
            println!("Updated {} skills (-{removed} removed)", p.name);
            Ok(())
        }
        Some(_) => bail!("{USAGE}"),
    }
}

/// Name the skills left alone because the project already has a different
/// folder under that name, and how to replace them anyway.
fn print_kept_skills(project: &str, kept: &[String]) {
    if !kept.is_empty() {
        let names = kept.join(" ");
        println!(
            "Kept {names}: {project} already has a different skill with that name. Overwrite with: squad skills apply {project} {names} --force"
        );
    }
}

fn run_tools_cli(c: &config::Config, args: &[String]) -> Result<()> {
    const USAGE: &str = "Usage: squad tools <list | add <name> [--kind mcp|cli] [--desc <text>] [--env KEY=VAL]... [--] <command|url...> | remove <name> | apply <project> [NAME...] | unapply <project> NAME...>";
    match args.first().map(String::as_str) {
        Some("list") | None => {
            let vault = tools::load_tools()?;
            if vault.tools.is_empty() {
                println!("No shared tools registered.");
                println!("Add one with: squad tools add <name> -- npx -y <mcp-package>");
                return Ok(());
            }
            for t in &vault.tools {
                if t.description.is_empty() {
                    println!("[{}] {}  {}", t.kind.as_str(), t.name, t.command);
                } else {
                    println!(
                        "[{}] {}  {}  ({})",
                        t.kind.as_str(),
                        t.name,
                        t.command,
                        t.description
                    );
                }
            }
            Ok(())
        }
        Some("add" | "set") => {
            let name = args.get(1).context(USAGE)?;
            let tail = args.get(2..).unwrap_or(&[]);
            let mut kind = tools::ToolKind::Mcp;
            let mut desc = String::new();
            let mut env_map = std::collections::BTreeMap::new();
            let mut cmd_parts: Vec<String> = Vec::new();
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--kind" => {
                        kind = tail.get(i + 1).context(USAGE)?.parse()?;
                        i += 2;
                    }
                    "--desc" | "--description" => {
                        desc = tail.get(i + 1).context(USAGE)?.clone();
                        i += 2;
                    }
                    "--url" => {
                        cmd_parts.push(tail.get(i + 1).context(USAGE)?.clone());
                        i += 2;
                    }
                    "--env" | "-e" => {
                        let pair = tail.get(i + 1).context(USAGE)?;
                        let (k, v) = pair.split_once('=').with_context(|| {
                            format!("Expected KEY=VALUE for --env, got: {pair}")
                        })?;
                        let valid_k = envvault::validate_env_key(k).map_err(anyhow::Error::msg)?;
                        env_map.insert(valid_k, v.to_string());
                        i += 2;
                    }
                    "--" => {
                        cmd_parts.extend(tail[i + 1..].iter().cloned());
                        break;
                    }
                    other if other.starts_with("--") => bail!("Unknown option: {other}. {USAGE}"),
                    _ => {
                        cmd_parts.extend(tail[i..].iter().cloned());
                        break;
                    }
                }
            }
            let command = config::join_command(&cmd_parts);
            let mut vault = tools::load_tools()?;
            let entry = tools::ToolEntry {
                name: name.to_string(),
                kind,
                command,
                description: desc,
                env: env_map,
            };
            let valid_name = tools::validate_tool_name(&entry.name).map_err(anyhow::Error::msg)?;
            let inserted = tools::upsert_tool(&mut vault, entry).map_err(anyhow::Error::msg)?;
            tools::save_tools(&vault)?;
            let action = if inserted { "Registered" } else { "Updated" };
            println!("{action} shared {} tool {valid_name}", kind.as_str());
            Ok(())
        }
        Some("remove" | "rm") => {
            let name = args.get(1).context(USAGE)?;
            let mut vault = tools::load_tools()?;
            if !tools::remove_tool(&mut vault, name) {
                bail!("Unknown shared tool: {name}");
            }
            tools::save_tools(&vault)?;
            println!("Removed shared tool {}", name.trim());
            Ok(())
        }
        Some("apply") => {
            let proj_name = args.get(1).context(USAGE)?;
            let p = find_project(c, proj_name)?;
            let vault = tools::load_tools()?;
            let names: Vec<String> = if args.len() > 2 {
                args[2..].to_vec()
            } else {
                vault.tools.iter().map(|t| t.name.clone()).collect()
            };
            if names.is_empty() {
                bail!("No shared tools to apply. Register one with `squad tools add <name> ...`.");
            }
            let (added, updated) = tools::apply_tool_names(&p.path, &vault, &names)?;
            println!(
                "Updated {} tools (+{added} added, {updated} updated)",
                p.name
            );
            Ok(())
        }
        Some("unapply") => {
            let proj_name = args.get(1).context(USAGE)?;
            if args.len() < 3 {
                bail!("{USAGE}");
            }
            let p = find_project(c, proj_name)?;
            let removed = tools::remove_tools(&p.path, &args[2..])?;
            println!("Updated {} tools (-{removed} removed)", p.name);
            Ok(())
        }
        Some(_) => bail!("{USAGE}"),
    }
}

fn run_refs_cli(c: &config::Config, args: &[String]) -> Result<()> {
    const USAGE: &str = "Usage: squad refs <list | add [<name>] --url <URL> [--desc <text>] | remove <name> | apply <project> [NAME...] | unapply <project> NAME...>";
    match args.first().map(String::as_str) {
        Some("list") | None => {
            let vault = refs::load_refs()?;
            if vault.references.is_empty() {
                println!("No shared references registered.");
                println!("Add one with: squad refs add <name> --url https://github.com/<owner>/<repo> --desc \"...\"");
                return Ok(());
            }
            for r in &vault.references {
                if r.description.is_empty() {
                    println!("{}  {}", r.name, r.url);
                } else {
                    println!("{}  {}  ({})", r.name, r.url, r.description);
                }
            }
            Ok(())
        }
        Some("add" | "set") => {
            let tail = args.get(1..).unwrap_or(&[]);
            let mut name_arg: Option<String> = None;
            let mut url: Option<String> = None;
            let mut desc = String::new();
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--url" | "-u" => {
                        url = Some(tail.get(i + 1).context(USAGE)?.clone());
                        i += 2;
                    }
                    "--desc" | "--description" | "-d" => {
                        desc = tail.get(i + 1).context(USAGE)?.clone();
                        i += 2;
                    }
                    "--name" | "-n" => {
                        name_arg = Some(tail.get(i + 1).context(USAGE)?.clone());
                        i += 2;
                    }
                    other if other.starts_with("--") => bail!("Unknown option: {other}. {USAGE}"),
                    pos => {
                        let looks_like_url = pos.starts_with("http://")
                            || pos.starts_with("https://")
                            || pos.to_ascii_lowercase().starts_with("github.com/");
                        if url.is_none() && looks_like_url {
                            url = Some(pos.to_string());
                        } else if name_arg.is_none() {
                            name_arg = Some(pos.to_string());
                        } else if url.is_none() {
                            url = Some(pos.to_string());
                        } else {
                            bail!("{USAGE}");
                        }
                        i += 1;
                    }
                }
            }
            let raw_url = url.context(USAGE)?;
            let saved_url = refs::normalize_url(&raw_url).map_err(anyhow::Error::msg)?;
            let raw_name = match name_arg.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(n) => n.to_string(),
                None => refs::infer_name_from_url(&saved_url),
            };
            let saved_name = refs::validate_ref_name(&raw_name).map_err(anyhow::Error::msg)?;
            let mut vault = refs::load_refs()?;
            let inserted = refs::upsert_ref(
                &mut vault,
                refs::ReferenceEntry {
                    name: saved_name.clone(),
                    url: saved_url.clone(),
                    description: desc,
                },
            )
            .map_err(anyhow::Error::msg)?;
            refs::save_refs(&vault)?;
            let action = if inserted { "Registered" } else { "Updated" };
            println!("{action} shared reference {saved_name} -> {saved_url}");
            Ok(())
        }
        Some("remove" | "rm") => {
            let name = args.get(1).context(USAGE)?;
            let mut vault = refs::load_refs()?;
            if !refs::remove_ref(&mut vault, name) {
                bail!("Unknown shared reference: {name}");
            }
            refs::save_refs(&vault)?;
            println!("Removed shared reference {}", name.trim());
            Ok(())
        }
        Some("apply") => {
            let proj_name = args.get(1).context(USAGE)?;
            let p = find_project(c, proj_name)?;
            let vault = refs::load_refs()?;
            let names: Vec<String> = if args.len() > 2 {
                args[2..].to_vec()
            } else {
                vault.references.iter().map(|r| r.name.clone()).collect()
            };
            if names.is_empty() {
                bail!(
                    "No shared references to apply. Register one with `squad refs add <name> --url <URL>`."
                );
            }
            let (added, updated) = refs::apply_ref_names(&p.path, &vault, &names)?;
            println!(
                "Updated {} refs (+{added} added, {updated} updated)",
                p.name
            );
            Ok(())
        }
        Some("unapply") => {
            let proj_name = args.get(1).context(USAGE)?;
            if args.len() < 3 {
                bail!("{USAGE}");
            }
            let p = find_project(c, proj_name)?;
            let vault = refs::load_refs()?;
            let removed = refs::remove_refs(&p.path, &vault, &args[2..])?;
            println!("Updated {} refs (-{removed} removed)", p.name);
            Ok(())
        }
        Some(_) => bail!("{USAGE}"),
    }
}
