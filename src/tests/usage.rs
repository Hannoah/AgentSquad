use crate::usage::*;

/// The status line input Claude Code documents, trimmed to what squad reads.
const SNAPSHOT: &str = r#"{
  "model": {"id": "claude-opus-5-5", "display_name": "Opus"},
  "cost": {"total_cost_usd": 1.2345},
  "context_window": {
    "context_window_size": 200000,
    "used_percentage": 38,
    "remaining_percentage": 62,
    "current_usage": {"input_tokens": 1000, "output_tokens": 500,
      "cache_creation_input_tokens": 5000, "cache_read_input_tokens": 70000}
  },
  "rate_limits": {
    "five_hour": {"used_percentage": 23.5, "resets_at": 1000000},
    "seven_day": {"used_percentage": 41.2, "resets_at": 2000000}
  }
}"#;

#[test]
fn parses_context_cost_and_plan_limits() {
    let u = parse(SNAPSHOT).unwrap();
    assert_eq!(u.model.as_deref(), Some("Opus"));
    assert_eq!(u.ctx_used_pct, Some(38.0));
    assert_eq!(u.ctx_left_pct(), Some(62.0));
    // Input side only: output tokens do not fill the window.
    assert_eq!(u.ctx_tokens, Some(76_000));
    assert_eq!(u.ctx_size, Some(200_000));
    assert_eq!(u.cost_usd, Some(1.2345));
    let five = u.five_hour.unwrap();
    assert_eq!((five.used_pct, five.resets_at), (23.5, Some(1_000_000)));
    assert_eq!(five.left_pct(), 76.5);
    assert!(u.has_limits());
    assert_eq!(
        pane_note(&u).as_deref(),
        Some("ctx 62% left (76k/200k) · $1.23")
    );
    assert_eq!(sidebar_note(&u).as_deref(), Some("ctx 62%"));
}

#[test]
fn early_and_api_key_snapshots_degrade_gracefully() {
    // Early in a session the percentages are null: worked out from tokens.
    let early = r#"{"context_window":{"context_window_size":200000,"used_percentage":null,
        "current_usage":{"input_tokens":50000}}}"#;
    let u = parse(early).unwrap();
    assert_eq!(u.ctx_used_pct, Some(25.0));
    // API key users get no rate_limits; a fresh session no usage at all.
    let bare = r#"{"model":{"id":"x"},"context_window":{"current_usage":null}}"#;
    let u = parse(bare).unwrap();
    assert_eq!(u.model.as_deref(), Some("x"));
    assert!(u.ctx_used_pct.is_none() && !u.has_limits());
    assert!(pane_note(&u).is_none() && sidebar_note(&u).is_none());
    assert!(parse("not json").is_none());
    assert!(parse("[1]").is_none());
}

#[test]
fn limits_label_names_what_is_left_and_when_low_resets() {
    let now = 1_000;
    let five = Some(Limit {
        used_pct: 23.0,
        resets_at: Some(now + 3_600),
    });
    let seven = Some(Limit {
        used_pct: 41.0,
        resets_at: Some(now + 86_400 * 3),
    });
    assert_eq!(
        limits_label(five, seven, now).as_deref(),
        Some("5h 77% · 7d 59% left")
    );
    // Running low: the reset time joins in.
    let low = Some(Limit {
        used_pct: 92.0,
        resets_at: Some(now + 65 * 60),
    });
    assert_eq!(
        limits_label(low, None, now).as_deref(),
        Some("5h 8% (1h05m) left")
    );
    assert_eq!(tightest_left(low, seven), Some(8.0));
    assert!(limits_label(None, None, now).is_none());
    // A window whose reset time passed is stale and dropped.
    assert!(live(five, now + 3_600).is_none());
    assert_eq!(live(five, now), five);
}

#[test]
fn small_labels() {
    assert_eq!(tokens_label(950), "950");
    assert_eq!(tokens_label(1_500), "1.5k");
    assert_eq!(tokens_label(200_000), "200k");
    assert_eq!(tokens_label(1_000_000), "1.0M");
    assert_eq!(cost_label(0.5), "$0.50");
    assert_eq!(cost_label(12.4), "$12");
    assert_eq!(reset_in(100, 100 + 1), None);
    assert_eq!(reset_in(100 + 30, 100).as_deref(), Some("1m"));
    assert_eq!(
        reset_in(100 + 3 * 3600 + 12 * 60, 100).as_deref(),
        Some("3h12m")
    );
    assert_eq!(
        reset_in(100 + 2 * 86_400 + 4 * 3600, 100).as_deref(),
        Some("2d4h")
    );
}

#[test]
fn default_line_summarizes_for_claude_code() {
    let u = parse(SNAPSHOT).unwrap();
    assert_eq!(
        default_line(&u, 1_000_000 - 3_600),
        "Opus · ctx 62% left · $1.23 · 5h 76% left (resets 1h00m) · 7d 59% left (resets 11d14h)"
    );
}

#[test]
fn squad_status_line_is_recognized_and_skipped_when_chaining() {
    use crate::json::parse as json;
    let ours = json(&crate::ledger::status_line_setting("/opt/bin/squad")).unwrap();
    assert!(is_squad_status_line(&ours));
    let theirs = json(r#"{"type":"command","command":"~/.claude/statusline.sh"}"#).unwrap();
    assert!(!is_squad_status_line(&theirs));
    // The person's own status line comes from the project's shared settings.
    let dir = super::scratch_dir("statusline");
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    std::fs::write(
        dir.join(".claude/settings.json"),
        r#"{"statusLine":{"type":"command","command":"echo mine"}}"#,
    )
    .unwrap();
    assert_eq!(own_status_command(&dir).as_deref(), Some("echo mine"));
    #[cfg(unix)]
    assert_eq!(run_own("cat", "piped", &dir).as_deref(), Some("piped"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn snapshot_sits_beside_the_state_file() {
    let p = snapshot_path(std::path::Path::new("/tmp/agentsquad-1-0.state"));
    assert_eq!(
        p,
        std::path::Path::new("/tmp/agentsquad-1-0.state.status.json")
    );
}

#[test]
fn plan_limits_follow_the_newest_snapshot() {
    use crate::app::newest_plan_limits;
    use std::time::{Duration, UNIX_EPOCH};
    let mut a = parse(SNAPSHOT).unwrap();
    let older = (a.clone(), UNIX_EPOCH + Duration::from_secs(10));
    a.five_hour = Some(Limit {
        used_pct: 50.0,
        resets_at: None,
    });
    let newer = (a, UNIX_EPOCH + Duration::from_secs(20));
    let none = (AgentUsage::default(), UNIX_EPOCH + Duration::from_secs(30));
    let got = newest_plan_limits(None, [&older, &newer, &none].into_iter()).unwrap();
    assert_eq!(got.five_hour.unwrap().used_pct, 50.0);
    // Kept after the sessions are gone.
    assert_eq!(newest_plan_limits(Some(got), std::iter::empty()), Some(got));
}
