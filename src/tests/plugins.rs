use super::*;

fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("squad-test-plugins-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn validates_plugin_ids_and_repos() {
    assert_eq!(
        validate_plugin_id("caveman@caveman").unwrap(),
        "caveman@caveman"
    );
    assert_eq!(
        validate_plugin_id("rust-analyzer-lsp@claude-plugins-official").unwrap(),
        "rust-analyzer-lsp@claude-plugins-official"
    );
    assert!(validate_plugin_id("no-marketplace").is_err());
    assert!(validate_plugin_id("a@b@c").is_err());
    assert!(validate_plugin_id("@mp").is_err());
    assert!(validate_plugin_id("name@").is_err());
    assert!(validate_plugin_id("a/b@mp").is_err());

    assert_eq!(validate_repo("").unwrap(), "");
    assert_eq!(validate_repo("owner/repo").unwrap(), "owner/repo");
    assert!(validate_repo("only-one").is_err());
    assert!(validate_repo("a/b/c").is_err());
}

#[test]
fn discovers_installed_plugins_and_marketplaces() {
    let claude = temp("discover");
    let pdir = claude.join("plugins");
    fs::create_dir_all(&pdir).unwrap();
    fs::write(
        pdir.join("known_marketplaces.json"),
        r#"{"caveman":{"source":{"source":"github","repo":"JuliusBrussee/caveman"}}}"#,
    )
    .unwrap();
    fs::write(
        pdir.join("installed_plugins.json"),
        r#"{"version":2,"plugins":{"caveman@caveman":[{"version":"4.0.1"}]}}"#,
    )
    .unwrap();
    let found = discover_installed_from(&claude);
    assert_eq!(
        found.get("caveman@caveman").unwrap(),
        &("4.0.1".to_string(), "JuliusBrussee/caveman".to_string())
    );
    let _ = fs::remove_dir_all(&claude);
}

#[test]
fn sync_enables_and_removes_plugins_preserving_other_settings() {
    let proj = temp("sync");
    let cdir = proj.join(".claude");
    fs::create_dir_all(&cdir).unwrap();
    fs::write(
        cdir.join("settings.local.json"),
        r#"{"model":"opus","enabledPlugins":{"other@mp":true}}"#,
    )
    .unwrap();
    let entries = vec![
        PluginEntry {
            id: "caveman@caveman".into(),
            repo: "JuliusBrussee/caveman".into(),
            description: "compact".into(),
        },
        PluginEntry {
            id: "rust-analyzer-lsp@claude-plugins-official".into(),
            repo: "anthropics/claude-plugins-official".into(),
            description: "lsp".into(),
        },
    ];
    let picked = BTreeSet::from([
        "caveman@caveman".to_string(),
        "rust-analyzer-lsp@claude-plugins-official".to_string(),
    ]);
    let (added, removed) =
        sync_project_plugins(&proj, &entries, &picked, &BTreeSet::new()).unwrap();
    assert_eq!((added, removed), (2, 0));

    let cur = read_project_plugins(&proj);
    assert_eq!(cur.get("caveman@caveman"), Some(&true));
    assert_eq!(
        cur.get("rust-analyzer-lsp@claude-plugins-official"),
        Some(&true)
    );
    assert_eq!(cur.get("other@mp"), Some(&true));
    let raw = fs::read_to_string(cdir.join("settings.local.json")).unwrap();
    assert!(raw.contains("\"model\": \"opus\""), "{raw}");
    assert!(raw.contains("\"JuliusBrussee/caveman\""), "{raw}");
    assert!(!raw.contains("anthropics/claude-plugins-official"), "{raw}");

    let keep = BTreeSet::from(["rust-analyzer-lsp@claude-plugins-official".to_string()]);
    let (added, removed) = sync_project_plugins(&proj, &entries, &keep, &picked).unwrap();
    assert_eq!((added, removed), (0, 1));
    let raw2 = fs::read_to_string(cdir.join("settings.local.json")).unwrap();
    assert!(!raw2.contains("caveman@caveman"), "{raw2}");
    assert!(!raw2.contains("JuliusBrussee/caveman"), "{raw2}");
    assert!(raw2.contains("other@mp"), "{raw2}");
    let _ = fs::remove_dir_all(&proj);
}

#[test]
fn merged_view_dedupes_case_and_keeps_custom_marketplace() {
    let installed = BTreeMap::from([(
        "Caveman@caveman".to_string(),
        ("4.0.1".to_string(), "JuliusBrussee/caveman".to_string()),
    )]);
    let vault = PluginVault {
        plugins: vec![PluginEntry {
            id: "caveman@caveman".into(),
            repo: "custom/caveman".into(),
            description: "override".into(),
        }],
    };
    let merged = merged_view(&vault, &installed);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].description, "override");

    let proj = temp("custom-mp");
    let cdir = proj.join(".claude");
    fs::create_dir_all(&cdir).unwrap();
    fs::write(
        cdir.join("settings.local.json"),
        r#"{"enabledPlugins":{"caveman@caveman":true},"extraKnownMarketplaces":{"caveman":{"source":{"source":"directory","path":"/tmp/caveman"}}}}"#,
    )
    .unwrap();
    let before = BTreeSet::from(["caveman@caveman".to_string()]);
    let (_, removed) =
        sync_project_plugins(&proj, &vault.plugins, &BTreeSet::new(), &before).unwrap();
    assert_eq!(removed, 1);
    let raw = fs::read_to_string(cdir.join("settings.local.json")).unwrap();
    assert!(raw.contains("/tmp/caveman"), "{raw}");
    let _ = fs::remove_dir_all(&proj);
}
