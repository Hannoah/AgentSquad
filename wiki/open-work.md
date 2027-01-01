# 남은 과제와 결정 사항

우선순위는 "반응속도와 사용감"([monitoring-and-performance.md](monitoring-and-performance.md))을 기준으로 정했다.

## 반응속도 관련 (먼저)

- [x] 세션 정지/삭제 때의 프로세스 트리 종료를 백그라운드로 옮기기 (v0.5.5)
- [x] 화면 그리기 최적화: 인접한 같은 스타일 셀을 하나의 `Span`으로 묶기 (v0.5.5)
- [x] 터미널 커서 깜빡임/요동(Jitter & Flicker) 완전 제거: 터미널 포커스 시 200ms 강제 리드로우 억제, 단일 버퍼 동기화(Synchronized Update) 및 불필요한 `cursor::Hide` 제거
- [x] 세션 시작(`Session::spawn`)에 걸리는 시간 측정: 약 150ms라서 작업 스레드로 옮김(2026-11-16).
- [ ] 직접 써 보며 입력 지연, 끊김을 확인(아직 사람이 체감을 확인하지 못함).
- [ ] 자동 업데이트의 확인창과 전체 흐름을 새 버전이 나온 상태에서 직접 확인(다음 릴리스 때).
- [ ] `Ctrl+Q`가 실제 Windows 터미널에서 포커스를 빠져나오게 하는지 확인(코드와 단위 테스트로만 검증).
- [ ] 훅 기반 상태 판정(v0.15.37, v0.15.39 보완)을 실제 Claude Code 세션에서 확인: 권한 질문 때 `PermissionRequest`로 `?`와 사이드바 `prompt_hint`가 지연 없이 바로 뜨는지, 턴이 끝나면 `✔`가 바로 뜨는지. `squad hook notify/stop/permission`이 나노초 타임스탬프와 함께 상태 파일에 쓰는 것과 판정 로직은 단위 테스트로 검증했다. 확인할 것: Claude Code가 훅에 squad가 준 환경변수(`AGENTSQUAD_STATE`)를 넘기는지, 실제 응답 지연 여부.
- [ ] 대화 기록(v0.15.40, v0.15.41)을 실제 Claude Code 세션에서 확인: 작업이 끝나면 `.squad/log/<YYYYMMDD>-auto.md`에 그 대화가 중복 없이 붙는지. 트랜스크립트 경로는 훅 stdin의 `transcript_path`를 상태 파일 둘째 줄로 받는다(위 훅 항목과 한 세션에서 같이 확인됨). 첫 훅 보고 전에는 화면 캡처로 기록한다.
- [ ] 셸 세션에서 화면에 안 보이는 입력(`sudo`, `git` 자격 증명)이 로그 `### User`에 남지 않는지 확인(v0.15.41, 단위 테스트로만 검증).
- [ ] 사용량 표시(컨텍스트 남은 양, 비용, 5시간·7일 플랜 한도)를 실제 Claude Code 세션에서 확인: `.claude/settings.local.json`의 `statusLine`(`squad hook statusline`)이 실행되는지, Windows에서 Claude Code가 고르는 셸(Git Bash/PowerShell)에서 명령이 그대로 해석되는지(경로에 공백이 있으면 큰따옴표로 감쌈), Pro/Max 계정에서 `rate_limits`가 들어오는지. 파싱·표시·체이닝은 단위 테스트와 tmux에서 가짜 스냅샷으로 확인했다.
- [ ] 워크트리 에이전트(`W`)를 Windows에서 확인: git이 `C:/...` 경로를 돌려줄 때 폴더 계산과 삭제가 맞는지. Linux에서 단위 테스트와 tmux로 생성·등록·삭제(보관 포함)를 확인했다.
- [ ] 브랜치 표시의 `⎇` 글리프가 Windows 기본 글꼴에서 깨지지 않는지 확인.
- [ ] 옛 태그 릴리스를 다시 돌릴 때 publish 로그에 `latest=false`가 찍히고 Latest가 유지되는지 확인(v0.15.43). 새 태그의 `latest=true`는 v0.15.43 CI에서 확인했다.

## 기능

- [x] 이미 저장된 `\\?\` 접두사 경로 항목 정리. 로드할 때 `plain_path` 적용 (v0.5.5)
- [x] 세션 종료 키를 마우스로도(우클릭 메뉴 `Stop session…`) 쓸 수 있게 하기. 종료 배너에는 `Enter/r restart · Esc dismiss` 안내 유지.
- [-] 마우스 이벤트를 세션으로 전달: 하지 않기로 결정(2026-11-09). 아래 결정 기록 참고.
- [x] Shift+Enter 전달 (v0.5.6)
- [-] `S`(전체 시작)를 Caps Lock 사고가 없는 키로 옮길지 결정: 안 함. 전체 시작은 확인창(`y`)이 있어 사고로 이어지지 않는다(아래 UI/UX 후보 참고).
- [x] 비Windows에서 모니터링: macOS 구현됨. Linux는 릴리스 대상이 아니라 그대로 둠.

## 구조

- [x] `main.rs` 모듈화: 5,300줄 단일 파일을 `app`, `cli`, `config`, `input`, `session`, `sys`, `ui`, `updater`, `tests` 등으로 분리 완료. `main.rs`를 36줄 진입점으로 축소.
- [x] `SessionStatus` enum 도입(`Running`, `Exited(u32)`, `Error(String)`; 정지 상태는 `App::sessions`의 `None`) 및 상태 모델 타입화.
- [x] `Mode` enum 하나로 모드 통합: `focus`/`sending`/`filtering`/`adding`/`show_help` 불리언들을 `mode: Mode`로 교체(`Manager`, `Focus`, `Send`, `Filter`, `Search`, `Add`, `Help`). 확인 팝업(`confirm_*`)은 데이터를 들고 있어 별도 유지. `app::run()`은 `App` 구조체와 `draw_*`, `on_*`, `key_*` 메서드로 분할 완료.
- [x] 볼트 모달 통합: `VaultModal` + `VaultKindState`로 `src/app/vault/`에 통합 (v0.15.39 이후 분할).

## 배포

- [x] 릴리스에 SHA256 체크섬(`.sha256`) 배포 및 `install.ps1`, 자동 업데이트(`updater.rs`) 무결성 검증 구현.

## 결정 기록

| 결정 | 이유 |
|---|---|
| 새 크레이트 대신 `windows-sys`로 CPU/메모리 측정 | 이미 쓰는 의존성이라 바이너리가 커지지 않고, 프로세스 트리 코드를 재사용한다. 대신 unsafe 코드가 늘었다 |
| 측정은 UI 스레드가 아닌 전용 스레드 | `measure()`가 약 20ms 걸려 타이핑이 끊길 수 있음 |
| `x`, `n`, `p`는 문서에서 빼고 동작은 유지 | 기존 손버릇을 깨지 않으면서 새 키를 안내하기 위해 |
| 큰 리팩터링은 기능 배포와 분리 | diff가 커서 위험하고, 반응속도 요구사항과 직접 관련이 없다 |
| 버전 표시는 TUI 사이드바 제목에 이미 있어서 추가 안 함 | 사이드바가 숨겨지는 60칸 미만과 `list`/`add` 명령 출력에는 없다. 필요해지면 추가 |
| 볼트 모달 통합 (2026-11-24 보류 → 2026-11-25 완료) | v0.15.38 시점에는 기능 배포와 분리 원칙으로 보류했다가, v0.15.39에서 `VaultModal` + `VaultKindState`로 `src/app/vault/`에 단일화 완료 |
| `.squad/log/` 자동 이력은 삭제 없이 전량 영구 보관 (2026-11-25) | 일별 `<YYYYMMDD>-auto.md`에 전체 대화를 중복 없이 누적해 프로젝트 전체 작업 히스토리 아카이브로 사용. 추후 용량이 커지면 LLMWiki 방식으로 일괄 압축하는 전환 경로를 열어 둔다 |
| 터미널 마우스 전달은 만들지 않음 | 얻는 것(vim, lazygit 같은 마우스 앱)보다 잃는 것이 큼: 마우스 모드 앱에서 `Shift` 없는 드래그 복사 상실, 비정상 종료 시 마우스 모드가 남아 복사가 안 되는 사고, 클릭(포커스)·가운데 버튼(매니저 복귀)·휠과의 규칙 충돌, 입력 경로 회귀 위험. 휠은 이미 전체 화면 앱에서 PageUp/PageDown으로 전달됨. 에이전트 위주 사용이라 필요가 낮음 |

## UI/UX 후보 (2026-11-09 정리)

- [x] 알림음을 줄임: 벨은 입력 대기(`?`)에서만, 10초에 한 번. 작업 완료는 소리 없이 창 제목의 `(N)` 카운트(대기 중 + 아직 열어 보지 않은 완료)로 알림. Windows Terminal `bellStyle`을 `["window","taskbar"]`로 하면 벨이 깜빡임으로 바뀜(README에 안내).
- [x] 업데이트 재시작 때 실행 중이던 세션을 모두 다시 시작(`squad resume <이름...>`, 내부용). 선택은 기존 `save_last_project`가 기억.
- [x] 히스토리 보기 `h`: 선택한 프로젝트의 `.squad/log/` SITREP 목록과 본문을 팝업으로 읽음.
- [x] 종료 배너 안내: 이미 `Enter/r restart · Esc dismiss`가 있어서 할 일 없음(위 항목은 낡은 메모였음).
- [x] 프로젝트 편집 `e`: 추가 폼을 재사용하되 명령과 autostart만 수정(경로·종류·이름은 고정, 보고 대상은 `u`). 저장은 `persist_edit`(디스크를 다시 읽고 반영). 실행 중인 세션은 재시작해야 새 명령을 씀.
- [x] 프로젝트 고정 `f`: `pinned = true`인 프로젝트가 자기 그룹(에이전트/서비스) 맨 위에 오고 이름 뒤에 `*` 표시. 지휘관 트리는 유지(고정은 최상위 지휘관 기준). 활동순 정렬은 안 함: 출력이 날 때마다 행이 움직여 선택이 흔들리기 때문.
- 안 함: `S` 키 변경. 전체 시작은 이미 확인창(`y`)이 있어 Caps Lock 사고가 실행으로 이어지지 않음.
- [x] 작업 이력 자동 기록: 에이전트 협조와 무관하게 squad가 작업 하나가 끝날 때마다(완료, 입력 대기, 작업 중 세션 종료) 프로젝트의 `.squad/log/<시각>-auto.md`에 항목을 씀(종료 시각·소요 시간·git 변경 파일·커밋·화면 마지막 줄). 에이전트 프로젝트는 `.squad/`가 없으면 등록·시작·세션 시작 때 자동 생성(`ledger::ensure_agent`; 기존 폴더는 건드리지 않음, 서비스는 제외). 훅과 SITREP은 보너스로 유지. 실제 `squad`를 pty에서 돌리는 e2e 테스트: `cargo test --test history_e2e -- --ignored --nocapture`.
