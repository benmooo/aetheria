//! Tests for deterministic field-level TOML hot-reload diffing and atomic commits.

use std::collections::BTreeMap;

use aetheria_spec::{SpecDiffKind, SpecHotReloader, compute_spec_hash};

fn file_map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

#[test]
fn diff_reports_added_removed_and_modified_fields_sorted_deterministically() {
    let base = file_map(&[
        (
            "game.toml",
            r#"
[project]
name = "alpha"
version = 1

[budgets]
max_entities = 512
"#,
        ),
        (
            "tables/old.toml",
            r#"
[entry]
damage = 10
"#,
        ),
    ]);
    let candidate = file_map(&[
        (
            "game.toml",
            r#"
[project]
name = "beta"
version = 1

[simulation]
tick_hz = 60
"#,
        ),
        (
            "tables/new.toml",
            r#"
[[items]]
id = "sword"
power = 12
"#,
        ),
    ]);

    let reloader = SpecHotReloader::new(base.clone());
    let report = reloader.diff_candidate(&candidate);

    assert!(report.valid);
    assert!(report.diagnostics.is_empty());
    assert_eq!(report.before_hash, compute_spec_hash(&base).to_hex());
    assert_eq!(report.after_hash, compute_spec_hash(&candidate).to_hex());
    assert_ne!(report.before_hash, report.after_hash);
    assert_eq!(
        report.changed_files,
        vec!["game.toml", "tables/new.toml", "tables/old.toml"]
    );
    assert_eq!(report.total_changes, report.entries.len());

    // Entries must be strictly sorted by (file, path).
    let keys: Vec<(&str, &str)> = report
        .entries
        .iter()
        .map(|e| (e.file.as_str(), e.path.as_str()))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);

    let find = |file: &str, path: &str| {
        report
            .entries
            .iter()
            .find(|e| e.file == file && e.path == path)
            .expect("expected diff entry")
    };

    let removed_budget = find("game.toml", "budgets.max_entities");
    assert_eq!(removed_budget.kind, SpecDiffKind::Removed);
    assert_eq!(removed_budget.before.as_deref(), Some("512"));
    assert_eq!(removed_budget.after, None);

    let mod_name = find("game.toml", "project.name");
    assert_eq!(mod_name.kind, SpecDiffKind::Modified);
    assert_eq!(mod_name.before.as_deref(), Some("\"alpha\""));
    assert_eq!(mod_name.after.as_deref(), Some("\"beta\""));

    let added_hz = find("game.toml", "simulation.tick_hz");
    assert_eq!(added_hz.kind, SpecDiffKind::Added);
    assert_eq!(added_hz.before, None);
    assert_eq!(added_hz.after.as_deref(), Some("60"));

    let added_item = find("tables/new.toml", "items[0].id");
    assert_eq!(added_item.kind, SpecDiffKind::Added);
    assert_eq!(added_item.after.as_deref(), Some("\"sword\""));

    let removed_old = find("tables/old.toml", "entry.damage");
    assert_eq!(removed_old.kind, SpecDiffKind::Removed);
    assert_eq!(removed_old.before.as_deref(), Some("10"));

    // Calling diff_candidate must never mutate committed state.
    assert_eq!(reloader.current_files(), &base);
}

#[test]
fn apply_if_valid_commits_only_when_validator_and_toml_succeed() {
    let base = file_map(&[("game.toml", "[stats]\nhp = 100\n")]);
    let mut reloader = SpecHotReloader::new(base.clone());
    let base_hash = reloader.current_hash().to_string();

    // 1. Validator failure blocks commit atomically.
    let bad_val = file_map(&[("game.toml", "[stats]\nhp = -5\n")]);
    let rep_val = reloader.apply_if_valid(bad_val, |_| Err(vec!["hp must be positive".into()]));
    assert!(!rep_val.valid);
    assert_eq!(rep_val.diagnostics, vec!["hp must be positive"]);
    assert_eq!(reloader.current_hash(), base_hash);
    assert_eq!(reloader.current_files(), &base);

    // 2. TOML syntax error blocks commit atomically.
    let bad_toml = file_map(&[("game.toml", "[stats\nhp = 100\n")]);
    let rep_toml = reloader.apply_if_valid(bad_toml, |_| Ok(()));
    assert!(!rep_toml.valid);
    assert!(!rep_toml.diagnostics.is_empty());
    assert_eq!(reloader.current_hash(), base_hash);
    assert_eq!(reloader.current_files(), &base);

    // 3. Valid candidate commits atomically and updates hash + files.
    let good = file_map(&[("game.toml", "[stats]\nhp = 150\n")]);
    let rep_ok = reloader.apply_if_valid(good.clone(), |_| Ok(()));
    assert!(rep_ok.valid);
    assert!(rep_ok.diagnostics.is_empty());
    assert_eq!(rep_ok.total_changes, 1);
    assert_eq!(reloader.current_files(), &good);
    assert_eq!(reloader.current_hash(), rep_ok.after_hash);
    assert_ne!(reloader.current_hash(), base_hash);
}

#[test]
fn array_element_diffing_tracks_modifications_additions_and_removals() {
    let base = file_map(&[("wave.toml", "enemies = [\"slime\", \"bat\"]\n")]);
    let longer = file_map(&[("wave.toml", "enemies = [\"slime\", \"goblin\", \"orc\"]\n")]);
    let shorter = file_map(&[("wave.toml", "enemies = [\"slime\"]\n")]);

    let reloader = SpecHotReloader::new(base);

    let rep_longer = reloader.diff_candidate(&longer);
    assert_eq!(rep_longer.total_changes, 2);
    assert_eq!(rep_longer.entries[0].path, "enemies[1]");
    assert_eq!(rep_longer.entries[0].kind, SpecDiffKind::Modified);
    assert_eq!(rep_longer.entries[1].path, "enemies[2]");
    assert_eq!(rep_longer.entries[1].kind, SpecDiffKind::Added);

    let rep_shorter = reloader.diff_candidate(&shorter);
    assert_eq!(rep_shorter.total_changes, 1);
    assert_eq!(rep_shorter.entries[0].path, "enemies[1]");
    assert_eq!(rep_shorter.entries[0].kind, SpecDiffKind::Removed);
    assert_eq!(rep_shorter.entries[0].before.as_deref(), Some("\"bat\""));
}

#[test]
fn identical_or_comment_only_change_produces_zero_entries() {
    let base = file_map(&[("a.toml", "speed = 4\n")]);
    let commented = file_map(&[("a.toml", "# tuned\nspeed = 4\n")]);

    let reloader = SpecHotReloader::new(base);
    let rep = reloader.diff_candidate(&commented);
    assert!(rep.valid);
    assert_eq!(rep.total_changes, 0);
    assert!(rep.entries.is_empty());
    assert!(rep.changed_files.is_empty());
}
