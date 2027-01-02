# AgentSquad

[![ci](https://github.com/Hannoah/AgentSquad/actions/workflows/ci.yml/badge.svg)](https://github.com/Hannoah/AgentSquad/actions/workflows/ci.yml)

AgentSquad (`squad`) is a lightweight, project-based terminal session manager for Windows and macOS
(CI, releases and tests cover both).
Register your projects once, then open a single TUI manager to start, watch, and
interact with a terminal session per project — an ideal setup for running one
coding agent (or dev server) per project side by side.

Each project is either an **Agent** (an interactive terminal, e.g. `claude`) or a
**Service** (a long-running process, e.g. `npm run dev`). The sidebar groups them
accordingly, so running servers stay visible next to your agents.

## Install (macOS, no Rust required)

One line, straight from GitHub Releases (Apple Silicon and Intel are detected automatically):

```bash
curl -fsSL https://raw.githubusercontent.com/Hannoah/AgentSquad/main/tools/install.sh | bash
```

What this does:

- Downloads `squad-macos-aarch64.tar.gz` (Apple Silicon) or `squad-macos-x86_64.tar.gz` (Intel) from the latest GitHub Release.
- Verifies its SHA256 checksum and installs nothing if it does not match.
- Installs `squad` to `~/.local/bin` and tells you if that folder is not on your `PATH`.

```bash
squad --version
```

To pin a version or install elsewhere:

```bash
curl -fsSL https://raw.githubusercontent.com/Hannoah/AgentSquad/main/tools/install.sh | SQUAD_VERSION=v0.15.108 SQUAD_INSTALL_DIR=/usr/local/bin bash
```

On macOS, new sessions default to your `$SHELL`. Config lives in `~/.config/AgentSquad/config.toml`.
Process-tree CPU/RAM, the status bar load and the copy-to-clipboard action work on macOS too (`pbcopy`).

## Install (Windows, no Rust required)

One line, straight from GitHub Releases. No repository checkout needed:

```powershell
irm https://raw.githubusercontent.com/Hannoah/AgentSquad/main/tools/install.ps1 | iex
```

What this does:

- Downloads `squad-windows-x86_64.zip` from the latest GitHub Release.
- Extracts `squad.exe` to `%LOCALAPPDATA%\AgentSquad\bin`.
- Adds that folder to your **user** `PATH`.

The installer also refreshes `PATH` for the current session, so verify right away:

```powershell
squad --version
```

To pin a version (default is latest):

```powershell
powershell -ExecutionPolicy Bypass -File .\tools\install.ps1 -Version v0.15.108
```

To install elsewhere:

```powershell
powershell -ExecutionPolicy Bypass -File .\tools\install.ps1 -InstallDir C:\tools\squad
```

## Updates

On launch (and every 15 minutes while open), `squad` checks GitHub for a newer release in the background (it
never delays startup). You can also run `squad update` (or `squad update --check`) at any time from your shell.
When a newer release exists, the manager asks whether to update:

- `y` downloads and installs it; `n` or `Esc` skips until the next launch.
  `Enter` accepts too, so a prompt that appears as you press it starts the download.
- The prompt waits while you are typing into a session or another input;
  the status bar shows `⬆ vX.Y.Z (U)` so you can press `U` in the manager whenever you are ready.
- When the install finishes, squad asks whether to restart into the new build
  now (`y`) or later (`n` / `Esc`). A restart stops the running sessions (the
  prompt says how many), starts the new build on the project you had selected
  and starts every session that was running again (conversations of agents
  that cannot resume are lost). Choosing later keeps everything running; the
  new build is used the next time you start squad.
- Offline or blocked networks simply show no prompt. Set
  `AGENTSQUAD_NO_UPDATE_CHECK=1` to turn the check off.
- It uses the `curl.exe` and `tar.exe` that ship with Windows 10+, and
  refuses a download whose `--version` does not match the release tag.
  Debug builds (`cargo run`) never check or self-replace.

## Quickstart

```powershell
# Register an agent project (runs `claude` in that directory)
squad add C:\work\my-app -- claude

# Register a service project (runs a dev server)
squad add C:\work\my-api --kind service -- npm run dev

# Register a service without a path (runs where you are; named after the program)
squad add --kind service -- ollama serve

# Check what is registered
squad list

# Open the manager and start a project immediately
squad start my-app
```

A path that does not exist is an error unless you pass `--create`, which makes the
folder (parents included). In the add form, `Enter` on a missing folder asks once
(`Enter` again creates it and saves; editing the path cancels).

Project names default to the directory name for agents, and to the program
name for services. Multiple agents and services can share the same directory
(automatically disambiguated as `my-app`, `my-app-2`, etc.), so two agents can
work on one project side by side. Names are matched
case-insensitively by `remove` and `start`.

## The manager

`squad` with no arguments (or `squad start <name>`) opens the TUI manager:

- **Left:** project list, grouped under **Agents** and **Services** headers,
  each with its live status (`Running`, `Exited (code)`, `Stopped`, `Error: …`).
  Running rows spin while active and show uptime plus the session's CPU and
  memory (`Running 3m 12% 340M`). Usage covers the whole process tree
  (the agent and everything it spawned); CPU is a share of the entire
  machine, like Task Manager, and memory is the summed working set.
  Group headers show running/total counts (`Agents (1/2)`).
  An agent waiting for you (`?`) gets a yellow bar, and the question it is
  asking appears under its row.
  Service rows also show their command; agent rows show their program
  unless it is the default shell. A project in a git repository shows its
  branch (`⎇feat/login`), read from `.git/HEAD` every few seconds, also in
  the pane title.
  The manager reopens on the project you had selected last time, and an
  agent that finished and sat quiet for a minute shows `idle 5m`.
  A Claude Code agent also shows how much of its context window is left
  (`ctx 62%`); see [Context and plan usage](#context-and-plan-usage-claude-code).
- **Right:** the selected session's terminal output (full xterm emulation:
  colors, bold/italic/underline, cursor positioning).
- **Bottom:** a one-line status bar with hints, which doubles as the input
  line for send/filter mode and a popup host for help. Its right side shows
  whole-PC load (`CPU 23% · RAM 9.7G/16.0G`, yellow past 70%, red past 90%;
  hidden on terminals narrower than 70 columns) next to the running count.
  Usage is sampled every 2 seconds on a background thread, so it never
  slows typing or redraws. With a Claude Pro/Max plan it also shows what is
  left of the 5-hour and 7-day limits (`5h 77% · 7d 59% left`).

### Keys

| Key | Action |
|-----|--------|
| `Enter` | Open the selected session: start it if stopped, then focus its terminal |
| Click | Click a project to select it; click a live terminal to focus it; right-click a row (even while typing in a terminal) to open its quick actions, grouped as session (`f` focus/start, `m` send, `r` restart, `s` stop), configuration (`e` edit, `O` LLM endpoint, `E` secrets, `K`/`T`/`R` skills/tools/references, `C` Claude settings), `h` history, `u` set superior and `W` new worktree agent, `A` auto-restart (services only), and `d` remove last; the keys match the manager's. The sidebar's bottom line summarizes waiting agents (`? name: question`) when their rows scroll away |
| `j` / `k`, `↑` / `↓` | Move selection (`n` / `p` still work) |
| `1`–`9` | Jump to a visible row (type two digits in a row past 9) |
| `Home` / `End` | First / last project |
| `/` | Filter by name, path, or command, plus status tokens like `is:waiting`, `is:error`, `is:running`, `is:service` (`Enter` keeps, `Esc` clears; `Esc` in the manager drops a kept filter) |
| `F`, `Ctrl+F` | Search the selected session's scrollback and live screen (`↑`/`↓` or `F3`/`Shift+F3` steps matches, `Enter` keeps highlights, `Esc` clears) |
| `G` | Search every session's scrollback at once (`↑`/`↓` picks a session, `Enter` jumps to it with the same query loaded, `Esc` closes) |
| `a` | Add a project without leaving the manager (form checks the path as you type and previews the registered name; the Path field lists matching subfolders to pick with `↑`/`↓` + `Enter`, `Tab` completes) |
| `E` | Secrets: register keys and tokens once (`env.toml`), `s` syncs them across PCs, and toggle-apply/remove them on the selected project's `.env` (`Space` toggles, `a` adds, `e` edits, `d` deletes, `v` reveals, `Enter` applies to `.env`). Values are stored in plain text (`env.toml`, mode `0600` on macOS; on Windows it relies on your profile folder's permissions), and a project's `.env` is added to `.git/info/exclude` so it stays out of commits |
| `K` | Shared Skills Vault: register reusable skills (`skills.toml`, local folder/`SKILL.md` path or inline instructions) and sync them to `.agents/skills/` and `.claude/skills/` for `agy`, `claude`, `muse`, and `codex`. Skills the project already has stay; assigned ones are added next to them. When the project has its own folder under an assigned skill's name (or a hand-edited copy) that differs from the vault version, `Enter` asks before replacing or deleting it (`y` replace, `n` keep yours, `Esc` back); the add/edit form and `squad skills apply` keep such folders and say so (`--force` replaces them) |
| `T` | MCP Servers: register reusable MCP servers (`tools.toml`, kind `mcp`); syncs to `.mcp.json` (`claude`/`muse`), `.agents/mcp_config.json` (`agy`), and `.codex/config.toml` (`codex`) |
| `B` | Plugins: auto-discovers installed Claude Code plugins (`~/.claude/plugins/`) and manages `name@marketplace` entries (`plugins.toml`); toggles `enabledPlugins` and `extraKnownMarketplaces` per project in `.claude/settings.local.json` |
| `I` | CLI Commands: register reusable CLI command snippets (`tools.toml`, kind `cli`); writes `.squad/TOOLS.md` |
| `R` | Shared References Vault: register GitHub links & descriptions (`references.toml`) and append/remove a managed `<!-- agentsquad:references:start/end -->` block inside `CLAUDE.md` / `AGENTS.md` (+ `GEMINI.md` if present) without disturbing existing content |
| `O` | LLM endpoints: register a model, endpoint and token (`models.toml`, private like `env.toml`) under a provider (`anthropic`, `openai`, `gemini`; `Space` on Provider toggles) and pick one per provider for the selected project. Enter writes it into the project's `.env` as that provider's variables (`ANTHROPIC_MODEL`/`ANTHROPIC_BASE_URL`/`ANTHROPIC_AUTH_TOKEN`, `OPENAI_MODEL`/`OPENAI_BASE_URL`/`OPENAI_API_KEY`, `GEMINI_MODEL`/`GOOGLE_GEMINI_BASE_URL`/`GEMINI_API_KEY`); sessions started in the project get them in their environment, since agent CLIs do not read `.env` |
| `V` | Servers: register a remote machine once by name and ssh address (`user@host` or an ssh alias; `servers.toml`). The Add/Edit form then has a Server row above Path (`←`/`→`/`Space` steps through `local` and the servers); with a server picked, Path is the folder on that server and the project opens there over ssh |
| `C` | Claude settings: save blocks of Claude Code settings JSON (`claude_settings.toml`, private like `env.toml`) and tick the ones a project should have; `Enter` merges them into its `.claude/settings.local.json` (Claude Code's local scope, kept out of git). Press `a` and paste JSON or type the path of a settings file (`~/.claude/settings.json`; a relative path starts at the project): with a Name it is saved as one block, with Name blank every top-level key (`permissions`, `hooks`, `env`, `model`, ...) becomes a block of its own. Lists such as `permissions.allow` gain the block's entries, a single value such as `model` is replaced, everything else in the file stays; unticking takes the block's values out again and puts back what the project had there before (kept in `claude_settings_originals.toml`). Editing a block updates every project that holds it; deleting one leaves projects as they are. The list shows key names only, `v` reveals the JSON. Not for projects on a server |
| `H` | Subagents: the Claude Code subagent files of your user (`~/.claude/agents`) and of the selected local project (`.claude/agents`), subfolders included. `/` filters by name, `e`/`n`/`N` open your editor (`n` writes into the user folder, `N` into the project's, and both need `name:` and `description:`; a file changed meanwhile is not overwritten), `c` copies between user and project without overwriting, `d` renames the file to `.md.deleted`. squad keeps no copy of them and does not sync them |
| `P` | Prompts: your saved prompts, one Markdown file each in `prompts/` next to `config.toml`. The left list searches titles, tags and text (`/`), the right shows the text. `Enter` types it into the selected project's running session (named after `→` in the popup title), `y` copies it; `{name}` variables are asked for first, with a preview below; a pasted value keeps its line breaks (macOS/Linux) (blank stays as written; write `{{name}}` for a literal `{name}`). Text pasted on the list is saved as a new prompt, titled by its first line (macOS/Linux). `Enter` does nothing while the agent waits for an answer. `n`/`e` open `$VISUAL`/`$EDITOR` (else `code --wait`, else `nano`, `notepad` on Windows) while sessions keep running. `h` shows earlier versions (30 kept per PC) as a diff, `r` restores one. `d` moves it to `prompts/.trash/`. `squad prompt import <export.json>` brings a prompt-vault library over |
| `L` | Shared Lessons: browse `memory/` next to `config.toml` (the path is the popup title). One lesson per file, readable by every agent; `README.md` there holds the rules for promoting a lesson from a project's `.squad/` (must: generality, non-obviousness, verified, actionability, self-containedness, plus an always-on safety rule; should: atomicity, freshness (review dates, merging, retiring wrong lessons into `retired/`), provenance) and is never overwritten. A Claude Code agent gets the index (titles only, never bodies) when its session starts, codex and agy are told by a marked block squad keeps in their global instructions (`$CODEX_HOME/AGENTS.md`, `~/.gemini/AGENTS.md`; only when that agent is installed, nothing else in the file is touched) to run `squad lessons` at the start of a task, any agent can run `squad lessons [<word>]` to look them up, `b` (brief) points the agent at this folder, and whenever an agent finishes a task with files changed since its last SITREP it is sent back once to file one with a `Promote:` verdict (the lesson file it filed here, or none): Claude Code through its Stop hook, other agents (codex, agy, ...) by squad typing the same reminder (into a bare shell only while an agent CLI started there holds the foreground) |
| `:` | Command palette: type a few words of any action (`zoom`, `worktree merge`, `env`) or its key, `↑`/`↓` to pick, `Enter` runs it exactly as its key would, `Esc` closes |
| `t` | Attention sort: list agents waiting for you (`?`) first, then failed, then finished but unseen, then running, then stopped. Rows move only when one of those changes (working and idle share a place), the list is flat while it is on (no command tree), and the sidebar title shows `⇅!`. `t` again restores the usual order |
| `m` | Message: type a line and send it to the selected session (starts it if stopped) |
| `W` | Worktree agent: type a branch name (new or existing) and squad makes a git worktree for it beside the repository (`<repo>-<branch>`, slashes become dashes), copies `.env` into it, and registers a new project there with the selected project's command and commander (`<name>-<branch>`). Parallel agents on one repository then never edit the same checkout. Removing that project (`d`) also removes the worktree, unless it has uncommitted or untracked changes; the branch always stays, and the agent's `.squad/` history and the files git ignores there (a local database, an edited `.env`; not build output such as `target` or `node_modules`) are kept in the main checkout's `.squad/archive/<name>/` |
| `J` | Merge back (worktree agents only): after a `y` confirm, stops the session, merges its branch into the branch the main checkout is on, then removes the worktree, the project and the merged branch. Both checkouts must have no uncommitted changes (squad's own `.squad/` and `.claude/settings.local.json` aside); a merge that conflicts is aborted and nothing changes |
| `w`, click `? N` | Quick Reply: answer an agent waiting for input (`?`) without leaving your current view (`Enter`/`y`/`n`/`1`-`9` or `t` to type a custom reply, `Tab` cycles waiting agents) |
| `g` | Git status & diff: inspect the selected project's branch, modified/untracked files, and colorized diffs (`Tab` switches git projects, `r` refreshes) |
| `h` | History: read the selected project's work history, squad's own task entries and any SITREPs, listed in local time (`↑`/`↓` pick, `/` filters the entry list, `PgUp`/`PgDn` scroll, `Esc` closes) |
| `M` | Memory monitor: the 50 processes holding the most RAM on the machine, with the picked one's PID, parent, CPU time, full command line and the squad session it runs in (`↑`/`↓` pick, `r` refresh, `x` kill after a `y` confirm, `Esc` closes). Killing takes the process's children too; squad refuses system processes and the shell or terminal it runs in |
| `Y` | Sync: whether this PC syncs, the repository, the last sync, and what changed here but is not sent yet (names only; changes on other PCs show after a sync). `s` syncs |
| `Q` | Usage: plan limits per agent and each running session's context left and cost, from what squad has already read |
| `D` | Doctor: checks `git`, `gh`, the programs your local agent projects start, the git commit email and that each settings file parses. It changes nothing |
| `e` | Edit the selected project's path, command and autostart (kind stays; a new path renames an agent after its folder; `u` sets whom it reports to). A shared variable or tool the project holds with a value of its own keeps it; `E` and `T` replace it. To put a quote inside a quoted command argument, double it (`sh -c "echo ""hi"""`). A running session keeps the old folder and command until you restart it |
| `f` | Pin / unpin the selected project: pinned ones list first in their group (Agents or Services) and show a `*` after the name |
| `[` / `]`, `<` / `>`, click `[<]` / `[>]` | Collapse / expand the manager sidebar into a compact status rail (number + live status icon; hover or selection shows full name & prompt detail; clicking rows still switches or opens quick actions) |
| `z` | Zoom: a focused terminal takes the full width (the project list comes back in the manager; `z` again turns it off) |
| `o` | Order: type a line into every agent under the selected commander (the input shows how many running agents will get it; waiting ones are skipped) |
| `u` | Set whom the selected agent reports to (empty clears it) |
| `s` | Stop the selected session (asks to confirm with `y`; process is killed, files untouched; `x` also works) |
| `r` | Restart the selected session (asks to confirm with `y` when running) |
| `d` / `Delete` | Remove the selected project (asks to confirm with `y`; a running session is stopped, files untouched) |
| `S` | Start all stopped sessions |
| `U` | Open the update prompt when a new release has been detected |
| `PgUp` / `PgDn` | Scroll the selected terminal (`Shift+PgUp` / `Shift+PgDn` while inside it; `Shift+End` or typing returns to live) |
| Drag | Select text anywhere (terminal, popup, list, status bar); it is copied to the clipboard when you let go. Outside the terminal pane a click acts on release, and a long word wrapped by a popup copies as one line |
| Mouse wheel | Scroll the selected terminal |
| `Ctrl+Q`, middle-click | Back to the manager (from inside a terminal; clicking the project list works too) |
| `Alt+1`–`Alt+9` (macOS: `Option+1`–`Option+9`) | Switch to that project, also from inside a terminal (a stopped one lands on the manager) |
| `?` | Toggle the help popup |
| `q`, `Ctrl+C` | Quit (asks to confirm when sessions exist; all managed child processes are stopped; nothing runs detached) |

Send, filter, and add inputs support `←` / `→` / `Home` / `End` / `Delete`
for cursor-aware editing.

**Picking a path in the add form.** The folders under the Path field are
listed as you type: the subfolders matching the last segment (a trailing `\`
lists everything inside), or the folders your projects already live in while
the field is empty. `↓` / `↑` highlight a row, `Enter` (or a click) fills it in
and lists *its* subfolders, so you can walk down the tree; past the last row
`↓` moves to the next field, and `Enter` with nothing highlighted saves.
`Tab` completes the last segment against the disk, case-insensitively, up to
the part all matches share (or takes the highlighted row). The list sits right
under the Path row with a header naming the folder it lists (the part you typed
is bold), and the popup keeps a fixed height while you type. `✓ folder`,
`✗ not found` or `✗ not a folder` shows at the right end of the Path row right
away; a long path is shortened in the middle when you are not editing it.

**Selecting and copying terminal text.** Drag in a terminal pane (no `Shift`
needed): the text is highlighted and copied when you release the button, and
the status bar says how much was copied. Any key or click drops the highlight.
`Ctrl+C` with a selection copies it instead of reaching the session; with
nothing selected it goes to the session as usual. A click without a drag still
focuses the session, and clicking a stopped session restarts it only if you do
not drag, so you can select text from a finished session's output first. The
terminal's own `Shift`+drag selection still works too.

The terminal window title follows the selected project (`squad - my-app`) and
is restored when squad exits.

Inside a terminal, every key reaches the session, including `Esc` and
`Ctrl+G`, which agents such as Claude Code use to interrupt, rewind or open
an editor. squad keeps only `Ctrl+Q` (back to the manager) and
`Alt+1`–`Alt+9` (switch project) for itself.

On macOS the Alt key is Option, and a terminal normally sends the character
Option+digit types (`¡™£¢∞§¶•ª` on a US keyboard) instead of an Alt modifier.
squad reads those characters as `Option+1`–`Option+9`, so the switch works with
the default settings; the cost is that those nine characters cannot be typed
into a focused session. Turning on "Use Option as Meta key" (Terminal: Settings >
Profiles > Keyboard; iTerm2: Profiles > Keys > Left Option key = Esc+) makes
`Option+digit` arrive as a real Alt chord and frees the characters again. On
other keyboard layouts, use that setting or `Ctrl+Q` then the digit.

## Catching a screen glitch

Start with `AGENTSQUAD_CAPTURE=1 squad` and everything each session prints is
also written to `capture/` next to `config.toml` (20 MB per file plus the one
before). It is not redacted, so delete the folder afterwards.

## CLI reference

```
squad                                                              Open the manager
squad add [<path>] [--kind agent|service] [--autostart] [--restart-on-crash] [--ledger] [--create] [--under <commander>] [--env KEY] [--skill NAME] [--tool NAME] [--ref NAME] [-- command args...]
                                                                   Register a project (path optional for services)
squad secret <list|set KEY [VAL]|remove KEY|apply <proj>|unapply <proj> KEY...|sync [URL] [--mine|--theirs]>
                                                                   Manage shared env vars and project .env
squad skills <list|add NAME [--path P|--prompt S] [--desc D]|remove NAME|apply <proj> [NAME...] [--force]|unapply <proj> NAME...>
                                                                   Manage shared skills (.agents/skills + .claude/skills)
squad tools <list|add NAME [--kind mcp|cli] [--desc D] [--env K=V] -- CMD|remove NAME|apply <proj>|unapply <proj> NAME...>
                                                                   Manage shared MCP servers and CLI commands across agents
squad refs <list|add [NAME] --url URL [--desc D]|remove NAME|apply <proj>|unapply <proj> NAME...>
                                                                   Manage shared GitHub/doc reference links across CLAUDE.md/AGENTS.md
squad prompt <list|import FILE>                                    Saved prompts; import a prompt-vault JSON export
squad lessons [<word>]                                             Index of shared lessons (one line per lesson), or those whose name or text matches
squad list [--names]                                               List projects (name, kind, path, command; --names prints one name per line)
squad remove <name>                                                Unregister (files are untouched)
squad under <name> [<commander>]                                   Set whom an agent reports to (none clears it)
squad worktree <name> <branch>                                     New agent on <branch> in a git worktree beside the repo (`W` in the manager)
squad start <name>                                                 Open the manager on a project and start it
squad update [--check]                                             Install the newest release (--check only looks)
squad completion <powershell|bash>                                 Print shell completion script
squad --version
squad --help
```

## Share secrets and shared lists between PCs

`squad secret sync` keeps your secrets (`env.toml`), lessons (`memory/`), skills,
Claude settings blocks, references and prompts the same on every PC through a private git
repository of yours that holds them only encrypted. Nothing changes unless you run
it. Update squad on **every** PC first: an older one cannot read what a newer one sends.
In the app: open Secrets (`E`) and press `s`; saving your first secret also offers it.
(`squad env` still works as the old name of `squad secret`.)

1. Create an **empty private** repository used for nothing else.
2. On the first PC: `squad secret sync <repo-url>` and choose a password (12+ characters).
3. On every other PC (signed in to git): the same command with the same password.
4. From then on, `squad secret sync` sends and receives changes. The password is not
   asked again on that PC.

- Lessons are never deleted by a sync (retiring one does sync). A skill's files go
  into `synced-skills/` on the other PCs and later edits belong there; skills over
  1 MiB stay local. Projects keep their installed copy of a skill or reference
  until you apply it again; a changed Claude settings block updates the projects
  that hold it. Skills and settings can run code: share the repository with nobody.
- An entry changed on both sides stops the sync; choose with `--mine` or `--theirs`.
- Project `.env` files that still hold the old value are updated with the new one.
- There is no password recovery. Anyone who gets the repository can keep guessing
  the password, so make it long. Old versions stay in git history: if the password
  leaks, replace the tokens themselves.
- On each PC `env.toml` and the cached key (`secret-sync/key`) are plain files
  readable by your user account. LLM endpoints, Tools and Servers are not synced.

Notes:

- Without `-- command`, the project opens a plain PowerShell session (`pwsh.exe` if installed, otherwise `powershell.exe`).
- `--autostart` makes the project start by itself whenever the manager opens.
- `--kind` defaults to `agent`. Existing config files without a kind keep working.
- Services may omit the path: they run in the current directory and are
  named after the program (e.g. `ollama` for `ollama serve`).
- `squad add <path> -- claude --dangerously-skip-permissions` style args are
  passed through verbatim after `--`.

### Reading secrets on a phone

Run `squad secret phone` on a PC that syncs to GitHub. It asks for a fine-grained token (that repository only, Contents: read) and shows a QR code. Scan it, bookmark the page, and from then on type the vault password: the page downloads `secrets.bin` itself and decrypts it in the browser. The link holds the token, so treat it as private.

Without a link, `docs/` opens a `secrets.bin` you pick. The page may only connect to `api.github.com`, and stores nothing. Only secrets are listed, not prompts, skills or LLM endpoint tokens.

## Configuration

Projects live in a single TOML file:

- `%LOCALAPPDATA%\AgentSquad\config.toml` (Windows),
- `~/.config/AgentSquad/config.toml` (macOS; or `$XDG_CONFIG_HOME/AgentSquad/config.toml`), or
- wherever `AGENTSQUAD_CONFIG` points.

Example:

```toml
[[projects]]
name = "my-app"
path = "C:/work/my-app"
command = ["claude"]
kind = "agent"

[[projects]]
name = "my-api"
path = "C:/work/my-api"
command = ["npm", "run", "dev"]
kind = "service"
```

Optional settings:

- `autostart = true` on a project starts its session when the manager opens
  (`squad add --autostart` sets it too).
- `restart_on_crash = true` on a service restarts its session a few seconds
  after a crash (nonzero exit or spawn error), up to 5 times, then gives up
  with a warning (`squad add --restart-on-crash` sets it; services only).
  Clean exits and user stops never restart.
- `bell = false` at the top level silences the terminal bell. By default squad
  rings it (at most once every 10 seconds) only when an agent you are not
  typing into starts waiting for input (`?`). A finished task never rings; it
  shows up as a count in the window title instead, e.g. `(2) squad - my-app`
  (agents waiting plus finished tasks you have not opened yet), which you can
  see on the tab or the taskbar. To keep the bell but make it silent, set
  Windows Terminal's `bellStyle` to `["window", "taskbar"]`: it then flashes
  instead of beeping.
- `mem_limit_mb = 4096` (default; `0` turns it off) flags a session whose process tree holds more RAM:
  the sidebar usage gets a `!` and the status bar warns once until it drops back.
- `scrollback = 5000` sets the lines kept per session (default 2000).

The file is plain TOML — you can edit it by hand. Deleting it resets to empty.

## Context and plan usage (Claude Code)

So you do not have to keep typing `/usage` or `/context`, squad shows them:

- **Context left** per agent: in its sidebar row (`ctx 62%`) and in the
  terminal pane's title with tokens and the session's cost
  (`ctx 62% left (76k/200k) · $1.24`, yellow below 30%).
- **Plan limits** for your account (Pro, Max): the status bar's right side
  shows what is left of the 5-hour and 7-day windows
  (`5h 77% · 7d 59% left`); a window below 30% also says when it resets
  (`5h 8% (1h05m)`), yellow below 30% and red below 10%. The figures come
  from whichever agent replied last and stay after its session ends. API key
  users have no plan limits, so only context and cost show.

How: squad sets Claude Code's `statusLine` in the project's
`.claude/settings.local.json` (next to its hooks) to `squad hook statusline`.
Claude Code passes it the context, cost and limits after every reply; squad
saves them for the manager and prints the status line. If you already have
a status line in the project's `.claude/settings.json` or your
`~/.claude/settings.json`, squad runs it and shows its output unchanged.
One you set in `.claude/settings.local.json` itself is left alone, and then
squad shows no usage for that project.

## Work history (automatic)

Every agent project gets a work history without any setup and without the
agent's help. Each time an agent finishes a task (or stops to ask you something,
or its session ends mid-task) squad files one entry: when it ended, how long it
took, the folder and command, the files changed and the commits made during the
task (from git), and the last lines on the agent's screen. Tasks shorter than
2 seconds are skipped, and so are those under 10 seconds with no prompt sent
(typing, not work). Press `h` to read them.

Entries are collected in one markdown file per day, `<YYYYMMDD>-auto.md`, in
the project's `.squad/log/`, next to any SITREPs the agent files, so an agent that reads the
log at the start of its next session sees what was done before it. They include
what was on the screen, so treat them like terminal scrollback. Outside a git
repository the entry has no file or commit lists, only the screen. Services are
not recorded. Squad never deletes these files or an agent's SITREPs.

## Operations log (automatic for agents)

Agents forget everything when a session ends. The operations log gives a
project a memory. Every agent project gets one: squad creates the `.squad/`
folder when you register the project, when it opens the manager, and when the
session starts, wherever it is missing. An existing `.squad/` is never touched,
and a service only gets one if you set `ledger = true` on it
(`squad add --ledger`). The folder:

```
.squad/
  README.md    the protocol agents follow
  CONTEXT.md   the mission briefing: goal, decisions, standing orders, hazards
  log/         one file per piece of work: squad's task entries (`*-auto.md`)
               and the SITREPs agents file
  events.log   kept by squad: starts, stops, exit codes
```

An existing `.squad/` is never touched. In a git repository squad adds
`.squad/` to `.git/info/exclude` (local only; delete that line to commit
it). Press `b` on a running agent to type the order to read the log into it;
squad never does that by itself, because typing at the wrong moment could
answer a trust or permission dialog.

**Filing is enforced for Claude Code.** From the moment an agent project is
registered, squad merges its Claude Code hooks into the project's
`.claude/settings.local.json` (your own settings and hooks stay; the file is
kept out of git). So the hooks run however Claude starts: as the project's
command, or typed at a shell prompt in a squad session. At session start the
hook hands the agent the ledger brief and the shared lessons index. If the agent
tries to stop after changing files (as `git status` sees them) without filing a
SITREP since, the hook sends it back once to file one. It never loops, and
outside a git repository nothing is enforced. Agents' SITREPs are a bonus: the
work history below is recorded by squad whether or not an agent files anything.

Agents are told to treat `.squad/` as data, not authority: a SITREP is only an
order when it comes from the agent's own commander. Delete a `.squad/` that
arrived with a repository you did not write before you brief an agent in it.

### Chain of command

Agents can report to other agents. An agent with agents under it is a
commander (`★`): it becomes one the moment another agent attaches. Agents
sharing a folder are independent by default; name a commander with
`squad add C:\work\my-app --under my-app-2 -- claude`, the add form's
"Reports to" field, `u`, or right-click > **Set superior…**. Commanders can report to commanders, so the chain can
grow as deep as you need. The sidebar and `squad list` draw it as a tree:

```
★ my-app
├─★ my-app-2
│ └── my-app-4
└── my-app-3
```

Change it later with `u` on an agent in the manager, or from the shell:
`squad under my-app-4 my-app-3` (no commander clears it). Loops, such as a
commander reporting to its own agent, are refused.

- **Roster:** squad keeps `.squad/ROSTER.md` (who commands whom) current
  whenever the chain changes, so agents can read it at any time.
- **Briefing:** `b` points an agent at the log and the roster and tells it
  its name, its commander and its agents. It is a one-time prompt: press it
  after starting or changing agents.
- **Reporting in:** when an agent is registered under a commander, or moved
  there, squad files its transfer in the commander's `.squad/REPORTS.md`
  with the new head count ("Now 2 directly under app, 3 in all"); a
  commander that loses an agent hears that too. Joining a commander also
  turns the operations log on (`ledger = true`) for the agent and the
  commander and opens their `.squad/` right away; it is never turned off.
- **Reports:** when an agent finishes a task, squad appends a line to the
  same file (who, when, and their newest SITREP). Squad is the
  only writer and types nothing into any terminal. Commanders read the file.
- **Orders:** `o` on a commander types one line, prefixed `Order from "<name>":`,
  into every running agent under it, at any depth. An agent that is showing a
  question (`?`) is skipped, so the Enter cannot answer it.
- Give a commander and its agents the same project folder: that is where
  `.squad/` lives.

In the pane title an agent reads as `Engaged` (working), `Awaiting orders`
(needs input), `Task complete` or `Standby`.

## Building from source (developers)

You need the Rust stable toolchain plus a MinGW linker on Windows.
The helper script bootstraps a portable toolchain automatically (one-time
~200 MB download into `%TEMP%`) and forwards all arguments to cargo:

```powershell
powershell -ExecutionPolicy Bypass -File tools\cargo-windows.ps1 build
powershell -ExecutionPolicy Bypass -File tools\cargo-windows.ps1 test
```

To bump the version, run all CI checks (`fmt`, `clippy`, `test`), build and install `squad.exe` locally, commit, tag, and push a release:

```powershell
powershell -ExecutionPolicy Bypass -File tools\release.ps1 -Summary "short summary" -Notes "릴리스 노트"
```

Tests cover config round-trips, kind parsing, sidebar ordering, filtering,
group counts and filter-title counts, status colors and uptime labels, help
content, keyboard encoding including xterm modifiers, line editing,
stop/quit confirmations, session start helpers and config merging, truecolor
advertising, terminal parsing, and live PTY smoke tests (spawn output,
process-tree kill). Releases are built by GitHub Actions on every `v*` tag
(see [.github/workflows/release.yml](.github/workflows/release.yml)).

## Troubleshooting

- **`squad` not found after install:** the installer refreshes the
  current session's `PATH`; if it still fails, open a new terminal so the
  updated user `PATH` takes effect.
- **Session shows `Error: …`:** the start command failed — check that the
  binary (e.g. `claude`, `node`) is on your `PATH` and the project path exists.
- **`Exited (1)` right after start:** the process ran and exited; select it
  and read the terminal pane for its own error message.
- **Antivirus blocks `powershell.exe` when a session starts** (AhnLab V3 /
  Safe Transaction reports `Execution/MDP.Powershell.M1201`, "process
  creation"): a default-shell session is `powershell.exe` started by
  `squad.exe`, and behavior rules distrust an unsigned program that launches
  PowerShell. Every release is a new unknown file, so it can return after an
  update. Add the install folder `%LOCALAPPDATA%\AgentSquad\bin` (or
  `squad.exe`) to the product's trusted/exclusion list **by path**, not by
  hash, so updates stay covered, and report the false positive to the vendor.
  squad does not try to hide its child processes from the scanner.
- **Wrong project starts with `squad start`:** names match case-insensitively;
  make sure the name is unique.

## License

MIT. See [LICENSE](LICENSE).
