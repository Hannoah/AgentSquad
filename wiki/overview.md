# 개요

AgentSquad(`squad`)는 프로젝트마다 터미널 세션 하나를 한 화면에서 시작하고 관찰하고 조작하는 Windows, macOS용 TUI 관리자다. 만든 이유: 여러 터미널을 띄워 두고 에이전트와 개발 서버를 오가는 작업이 불편해서. 그래서 **반응속도와 민첩한 사용감이 가장 중요한 요구사항**이다([monitoring-and-performance.md](monitoring-and-performance.md)).

## 구조

- 바이너리 `squad`의 진입점은 `src/main.rs`(CLI 명령 처리)이고, 나머지는 모듈로 나뉜다.
  - `app`: 이벤트 루프. `app.rs`(상태, 틱 처리, `run`), `app/draw/`(그리기), `app/keys.rs`(키 입력), `app/mouse.rs`(마우스, 붙여넣기, 크기 변경), `app/actions.rs`(확인창, 우클릭 메뉴, 명령 하달, 브리핑), `app/vault/`(공유 볼트 모달: Secrets, Skills, Tools, References, LLM endpoints, Servers, Claude settings).
  - `envvault`, `secretsync`: 공유 비밀값(`env.toml`)과 프로젝트 `.env` 반영, 비공개 Git 저장소를 통한 PC 간 암호화 동기화(`squad secret sync`). 교훈·스킬·Claude 설정·참조 목록·프롬프트·플러그인도 `syncassets`가 같은 암호화 파일에 `종류/이름` 항목으로 실어 보낸다.
  - `config`: 설정 파일과 프로젝트 모델(종류, 지휘 관계, 고정).
  - `session`: PTY 세션과 `SessionStatus`.
  - `prompts`, `editor`: 저장한 프롬프트(`prompts/<id>.md`, `.history/`, `.trash/`)와 외부 편집기 실행. 화면은 `app/prompts.rs`(`P`). 사이드바 메뉴는 Assets(Skills, MCP Servers, Plugins, Claude settings, Subagents), Knowledge(Prompts, Lessons, References, CLI Commands), Connections(Secrets, LLM endpoints, Servers), Management(Memory monitor, Sync, Usage, Doctor). Subagents(`H`)는 `app/agents.rs`, Sync·Usage·Doctor(`Y`/`Q`/`D`)는 `app/info.rs`.
  - `sys`: 프로세스 트리, CPU/메모리 측정, 프로세스 종료. 플랫폼별 코드는 `cfg`로 나눈다.
  - `ui`: ratatui 렌더링과 `Mode`.
  - `updater`: GitHub Release 자동 업데이트.
  - `ledger`, `history`: 프로젝트의 `.squad/`(보고서, 작업 이력) 기록과 읽기. 작업이 끝날 때마다 일별 `<YYYYMMDD>-auto.md`에 전체 대화(Claude Code JSONL 트랜스크립트 증분 또는 PTY 스크롤백·입력 차분, 중복 제거)를 누적 기록하며 `h`로 열람한다.
  - `input`(입력 줄), `pathpick`(추가 폼의 경로 선택과 Tab 완성), `select`(터미널 텍스트 선택).
  - `usage`(Claude Code 상태줄 입력으로 받는 컨텍스트·비용·플랜 한도), `worktree`(`W`, `squad worktree`의 git worktree 생성·삭제, `J` 머지백, `.git/HEAD`로 읽는 브랜치 표시). `app/palette.rs`는 명령 팔레트(`:`).
- 테스트는 `src/tests.rs`(공용 `use`와 헬퍼)와 `src/tests/`의 모듈별 파일로 나뉜다. 실제 `squad`를 pty에서 돌리는 e2e는 `tests/history_e2e.rs`(`cargo test --test history_e2e -- --ignored --nocapture`). 빌드 설정은 `Cargo.toml`. 모듈 분리 이력은 [log.md](log.md) 참고.
- 입력 모드는 `mode: Mode` 하나로 표현한다(Manager, Focus, Send, Filter, Search, Add, Help). 확인 팝업은 별도 `confirm_*` 상태. `App`의 메서드는 위 파일들에 `impl App` 블록으로 나뉘어 있고, 파일 사이에서 부르는 메서드는 `pub(super)`다.
- 주요 의존성: ratatui(화면), crossterm(입력), portable-pty(세션 PTY), vt100(터미널 에뮬레이션), serde + toml(설정), anyhow. 플랫폼별로 Windows는 windows-sys, Unix(macOS)는 libc(프로세스 트리, 측정, 종료 신호).
- `portable-pty`는 0.8에 고정했다. 0.9는 콘솔이 없는 환경에서 시작 시 멈춘다(`Cargo.toml` 주석 참고).
- 세션은 PTY로 띄우고 출력은 읽기 스레드가 채널로 보낸다(채널 크기 32, 가득 차면 읽기 스레드가 대기). 세션 시작(`Session::spawn`, 약 150ms)은 작업 스레드에서 하고 결과를 채널로 받는다(`App::begin_start`/`finish_start`). 시작 중에 친 키는 모아 두었다가 세션이 뜨면 보낸다.
- 종료 시 프로세스 트리 전체를 죽인다. Windows는 래퍼가 먼저 끝난 뒤 남은 손자 프로세스도 PID 스냅샷으로 찾아 종료한다. Unix는 프로세스 그룹 단위로도 종료하며, 이미 끝난 세션의 pid는 다른 프로세스가 쓸 수 있어 그룹 종료를 건너뛴다.

## 프로젝트 종류

| 종류 | 용도 | 경로 |
|---|---|---|
| Agent | 대화형 터미널(예: `claude`) | 필수 |
| Service | 장기 실행 프로세스(예: `npm run dev`) | 생략 가능. 생략하면 현재 디렉터리에서 실행하고 이름은 프로그램 이름 |

- 명령을 생략하면 기본 셸을 쓴다. Windows는 `pwsh.exe`(있으면) 또는 `powershell.exe`, macOS는 `$SHELL`.
- 에이전트는 `--under`/`u`로 보고 대상(지휘관)을 지정할 수 있다. `o`로 지휘관 밑 에이전트 전체에 명령을 하달한다.

## 설정

- 경로: `AGENTSQUAD_CONFIG`가 가리키는 파일이 우선이다. 없으면 Windows는 `%LOCALAPPDATA%\AgentSquad\config.toml`, macOS/Linux는 `$XDG_CONFIG_HOME` 또는 `~/.config` 아래 `AgentSquad/config.toml`.
- 같은 폴더의 `last-project` 파일이 종료 때 선택한 프로젝트를 기억한다.
- TUI(추가/삭제/편집)와 CLI(`add`/`remove`/`under`)가 같은 파일을 쓴다. 쓸 때 임시 파일에 쓴 뒤 rename한다.

## 저장소

- github.com/Hannoah/AgentSquad (공개). CI와 릴리스는 GitHub Actions. 설치는 [build-and-release.md](build-and-release.md) 참고.
- 지원 범위는 Windows(x86_64)와 macOS(Apple Silicon, Intel)다. CI는 `windows-latest`와 `macos-latest` 매트릭스로 돌고, 릴리스는 두 플랫폼 에셋을 올린다(macOS 지원 추가: c61110e).
- 현재 버전은 `Cargo.toml`과 [releases.md](releases.md)가 기준이다(여기에 적으면 낡는다).

## 에이전트 상태 판정

- 화면 하단 텍스트(진행 표시, `esc to interrupt`, `[y/n]` 같은 문구), 최근 출력·입력 시각, 프로세스 트리 CPU를 합쳐 `Working / NeedsInput / Done / Idle`을 정한다(`session.rs`). 벨, 창 제목 `(N)`, 작업 이력, `REPORTS.md`가 모두 이 판정을 쓴다.
- 에이전트 프로젝트는 등록 시점부터 `.claude/settings.local.json`에 squad 훅(SessionStart/Stop/Notification/`PermissionRequest`)이 병합되므로(사용자 설정·훅 유지, git 제외), `claude`를 프로젝트 명령으로 띄우든 squad 세션의 셸에서 직접 치든 같은 훅이 돈다(v0.15.54). SessionStart 훅은 `start`를 보고하고 ledger 안내와 공유 교훈 목차를 컨텍스트로 넣는다. 훅이 `AGENTSQUAD_STATE`가 가리키는 세션별 임시 파일에 `done`/`needs-input`과 나노초 UNIX 시각을 쓴다. `PermissionRequest`는 권한 창이 뜨자마자 즉시 `?`를 띄우고(`Notification`의 `permission_prompt`는 ~6초 지연), `Notification`은 `elicitation_dialog` 및 구버전 호환을 맡는다. squad는 100ms마다 그 파일을 보고, 훅의 보고가 마지막 키 입력보다 새롭고 화면에 작업 흔적이 없으면 그 값을 쓰며 `NeedsInput` 때는 사이드바 `prompt_hint`도 맞춘다. 사용자가 그 뒤에 입력하면(답변, 중단, 새 요청) 다시 화면 판정으로 돌아간다(v0.15.37, v0.15.39 보완).
- 훅은 턴 단위/권한 요청 이벤트만 쓰며 이미 허용된 일반 도구 호출에는 뜨지 않는다. 1분 유휴 알림(`idle_prompt`)은 질문이 아니라서 무시한다.
