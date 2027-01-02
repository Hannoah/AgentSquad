use super::*;

fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("squad-test-prompts-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    d
}

fn prompt(id: &str, body: &str) -> Prompt {
    Prompt {
        id: id.into(),
        title: "t".into(),
        tags: vec!["a".into()],
        body: body.into(),
    }
}

#[test]
fn saving_keeps_earlier_versions_up_to_the_cap() {
    let d = temp("history");
    assert!(save(&d, &prompt("x", "v0")).unwrap());
    assert!(!save(&d, &prompt("x", "v0")).unwrap());
    for i in 1..=35 {
        save(&d, &prompt("x", &format!("v{i}"))).unwrap();
    }
    let old = history(&d, "x");
    assert_eq!(old.len(), HISTORY_CAP);
    assert_eq!(old[0].1.body, "v34");
    delete(&d, "x").unwrap();
    assert!(deleted(&d, "x") && load(&d, "x").is_none());
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn windows_line_ends_and_a_bom_are_the_same_text() {
    let p = prompt("x", "one\ntwo");
    let odd = format!("\u{feff}{}", render(&p).replace('\n', "\r\n"));
    assert_eq!(parse("x", &odd), p);
    // A broken header keeps every line.
    assert_eq!(parse("x", "---\nnot a header").body, "---\nnot a header");
}

#[test]
fn variables_fill_once_and_leave_other_braces() {
    let body = "{대상} {x} {대상} {\"a\": 1} {} {{x}}";
    assert_eq!(variables(body), ["대상", "x"]);
    let values = BTreeMap::from([("대상".to_string(), "{x}".to_string())]);
    assert_eq!(fill(body, &values), "{x} {x} {x} {\"a\": 1} {} {x}");
}

#[test]
fn an_export_imports_once_with_its_history() {
    let d = temp("import");
    let json = r#"{"prompts":[{"id":"seed-a","title":"A","category":"Coding","tags":["x"],
        "body":"new","history":[{"title":"A","body":"old"}]}]}"#;
    assert_eq!(import(&d, json).unwrap(), (1, 0));
    assert_eq!(import(&d, json).unwrap(), (0, 0));
    let p = &load_all(&d).unwrap()[0];
    assert_eq!(p.tags, ["Coding", "x"]);
    assert_eq!(history(&d, &p.id)[0].1.body, "old");
    delete(&d, &p.id).unwrap();
    assert_eq!(import(&d, json).unwrap(), (0, 0));
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_diff_marks_changed_lines() {
    let marks: Vec<char> = diff("a\nb\nc", "a\nx\nc").iter().map(|l| l.0).collect();
    assert_eq!(marks, [' ', '-', '+', ' ']);
}

#[test]
fn tags_cannot_inject_header_lines_and_bad_ids_are_refused() {
    let p = Prompt {
        id: "x".into(),
        title: "t".into(),
        tags: vec!["a\n---\nbody".into()],
        body: "real".into(),
    };
    let parsed = parse("x", &render(&p));
    assert_eq!(parsed.body, "real");
    assert!(!parsed.tags[0].contains('\n'));

    let d = temp("bad-id");
    assert!(load(&d, "../outside").is_none());
    assert!(!deleted(&d, "../outside"));
    assert!(history(&d, "../outside").is_empty());
    assert!(delete(&d, "../outside").is_err());
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn doubled_braces_are_literal_except_after_a_dollar() {
    let none = Default::default();
    assert_eq!(
        fill("{{e}} ${{x}} ${{ y }} {{z}", &none),
        "{e} ${{x}} ${{ y }} {{z}"
    );
    assert!(variables("{{e}} ${{x}}").is_empty());
    assert_eq!(variables("{{e}} {f}"), ["f"]);
}
