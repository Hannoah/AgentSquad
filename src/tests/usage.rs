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

#[test]
fn reads_codex_copilot_and_muse_limits() {
    // Codex rollout `token_count` event.
    let codex = r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":20.0,"window_minutes":300,"resets_at":1000},"secondary":{"used_percent":38.0,"window_minutes":10080,"resets_at":2000}}}}"#;
    let w = parse_codex_line(codex).unwrap();
    assert_eq!(w[0].0, "5h");
    assert_eq!(w[0].1.used_pct, 20.0);
    assert_eq!(
        w[1],
        (
            "7d",
            Limit {
                used_pct: 38.0,
                resets_at: Some(2000)
            }
        )
    );
    let empty = r#"{"payload":{"rate_limits":{"primary":null,"secondary":null}}}"#;
    assert!(parse_codex_line(empty).is_none());

    // Copilot cache: comment header, an unlimited/zero-entitlement account
    // and two metered ones; the newest reset date wins.
    let copilot = r#"// Disposable cache
{"copilotUserCache":{
 "a":{"response":{"quota_reset_date_utc":"2026-12-01T00:00:00.000Z","quota_snapshots":{"premium_interactions":{"entitlement":3000,"percent_remaining":41.9,"unlimited":false,"timestamp_utc":"2026-11-20T05:45:22Z"}}}},
 "b":{"response":{"quota_reset_date_utc":"2027-01-01T00:00:00.000Z","quota_snapshots":{"premium_interactions":{"entitlement":3000,"percent_remaining":90,"unlimited":false,"timestamp_utc":"2026-12-01T23:58:48Z"}}}},
 "c":{"response":{"quota_reset_date_utc":"2027-02-01T00:00:00.000Z","quota_snapshots":{"premium_interactions":{"entitlement":0,"percent_remaining":0,"unlimited":false}}}}
}}"#;
    let w = parse_copilot_cache(copilot).unwrap();
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].0, "mo");
    assert!((w[0].1.left_pct() - 90.0).abs() < 1e-9);
    assert_eq!(w[0].1.resets_at, Some(1_798_761_600)); // 2027-01-01T00:00Z

    // Muse `usage --json`, after a launcher notice line.
    let muse = "update available\n{\"schemaVersion\":1,\"allowance\":{\"tier\":\"pro\",\"window\":{\"usedPercent\":12.5,\"windowDurationMins\":300,\"resetsAtMs\":5000000},\"weekly\":{\"usedPercent\":60,\"resetsAtMs\":9000000}}}";
    let w = parse_muse_usage(muse).unwrap();
    assert_eq!(
        w[0],
        (
            "5h",
            Limit {
                used_pct: 12.5,
                resets_at: Some(5000)
            }
        )
    );
    assert_eq!(
        w[1],
        (
            "7d",
            Limit {
                used_pct: 60.0,
                resets_at: Some(9000)
            }
        )
    );
    let none = r#"{"schemaVersion":1,"allowance":null,"reason":"server_sent_no_usage"}"#;
    assert!(parse_muse_usage(none).is_none());
    assert_eq!(
        windows_label(&w, 0).as_deref(),
        Some("5h 88% · 7d 40% left")
    );
}

#[test]
fn reads_agy_usage_table() {
    let out = "Gemini Models\tWeekly Limit Remaining\t80%\t2026-12-08T13:45:45Z\n\
Gemini Models\tFive Hour Limit Remaining\t100%\t2026-12-02T06:01:20Z\n\
Claude and GPT models\tWeekly Limit Remaining\t100%\t1970-01-01T00:00:00Z\n\
Claude and GPT models\tFive Hour Limit Remaining\t40%\t2026-12-02T05:00:00Z\n";
    let now = 1_796_169_600; // 2026-12-02T00:00:00Z
    let w = parse_agy_usage(out, "Gemini Helium (High)", now).unwrap();
    // Only the picked model's group.
    assert_eq!(
        w[0],
        (
            "5h",
            Limit {
                used_pct: 0.0,
                resets_at: Some(now + 6 * 3600 + 60 + 20)
            }
        )
    );
    assert_eq!(w[1].0, "7d");
    assert_eq!(w[1].1.used_pct, 20.0);
    assert_eq!(
        w[1].1.resets_at,
        Some(now + 6 * 86_400 + 13 * 3600 + 45 * 60 + 45)
    );
    // The other group: its 1970 row is dropped as stale.
    let third = parse_agy_usage(out, "Claude Sonnet", now).unwrap();
    assert_eq!(third.len(), 1);
    assert_eq!((third[0].0, third[0].1.used_pct), ("5h", 60.0));
    assert_eq!(agy_key("GPT-OSS 120B"), AGY_THIRD);
    assert!(parse_agy_usage("Fetching...\n", "Gemini", now).is_none());
}

#[test]
fn a_failing_status_line_runs_only_once() {
    let dir = std::env::temp_dir().join(format!("squad-once-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(
        crate::usage::run_own("echo x>>runs && exit 1", "", &dir),
        None
    );
    let runs = std::fs::read_to_string(dir.join("runs")).unwrap();
    assert_eq!(runs.lines().count(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
