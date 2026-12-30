//! CLI flag validation, error-path, and subcommand edge-case integration tests.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn run_raw(args: &[&str]) -> Output {
    let bin = env!("CARGO_BIN_EXE_d2savior");
    Command::new(bin)
        .args(args)
        .current_dir(repo_root())
        .output()
        .expect("failed to execute d2savior binary")
}

fn temp_test_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("d2savior_cli_test_{tag}_{nanos}"));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn optimize_flag_validation_rejects_out_of_range_and_invalid_values() {
    let cases: &[(&[&str], &str)] = &[
        (
            &["optimize", "--no-config", "--targets", "0"],
            "--targets must be >= 1",
        ),
        (
            &["optimize", "--no-config", "--min-block", "76"],
            "--min-block must be between 0 and 75",
        ),
        (
            &["optimize", "--no-config", "--min-ow=-1"],
            "--min-ow must be between 0 and 100",
        ),
        (
            &["optimize", "--no-config", "--min-ow", "101"],
            "--min-ow must be between 0 and 100",
        ),
        (
            &["optimize", "respec", "--no-config", "--level", "0"],
            "--level must be between 1 and 99",
        ),
        (
            &["optimize", "respec", "--no-config", "--level", "100"],
            "--level must be between 1 and 99",
        ),
        (
            &[
                "optimize",
                "--no-config",
                "--keep-gear=bogus+slot",
                "tests/fixtures/Sorc.d2s",
            ],
            "Invalid --keep-gear",
        ),
        (
            &[
                "optimize",
                "--no-config",
                "--left-skill",
                "not-a-real-skill",
                "tests/fixtures/Sorc.d2s",
            ],
            "Unknown skill",
        ),
    ];

    for &(args, expected_err) in cases {
        let out = run_raw(args);
        assert!(
            !out.status.success(),
            "expected failure for args {args:?}, got success"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(expected_err),
            "expected stderr for {args:?} to contain '{expected_err}', got:\n{stderr}"
        );
    }
}

#[test]
fn optimize_reports_ambiguous_missing_and_unsupported_characters() {
    // Multiple Sorceress saves in tests/fixtures (Sorc.d2s + sork.d2s) without char name.
    let ambig = run_raw(&["optimize", "--no-config", "tests/fixtures"]);
    assert!(!ambig.status.success());
    let ambig_err = String::from_utf8_lossy(&ambig.stderr);
    assert!(
        ambig_err.contains("Multiple") && ambig_err.contains("specify a character name"),
        "unexpected ambiguity stderr:\n{ambig_err}"
    );

    // Nonexistent character name in target saves.
    let missing = run_raw(&["optimize", "--no-config", "NoSuchHero", "tests/fixtures"]);
    assert!(!missing.status.success());
    let missing_err = String::from_utf8_lossy(&missing.stderr);
    assert!(
        missing_err.contains("Character 'NoSuchHero' not found"),
        "unexpected missing-char stderr:\n{missing_err}"
    );

    // Unknown preset name.
    let bad_preset = run_raw(&[
        "optimize",
        "--no-config",
        "-b",
        "nonexistent-preset",
        "tests/fixtures/Sorc.d2s",
    ]);
    assert!(!bad_preset.status.success());
    let bad_preset_err = String::from_utf8_lossy(&bad_preset.stderr);
    assert!(
        bad_preset_err.contains("Unknown build preset"),
        "unexpected preset stderr:\n{bad_preset_err}"
    );
}

#[test]
fn list_stash_and_parse_handle_missing_corrupt_and_empty_dirs() {
    let dir = temp_test_dir("corrupt");

    // Empty directory: list and stash exit non-zero cleanly.
    let empty_list = run_raw(&["list", "--no-config", dir.to_str().unwrap()]);
    assert!(!empty_list.status.success());
    let empty_stash = run_raw(&["stash", "--no-config", dir.to_str().unwrap()]);
    assert!(!empty_stash.status.success());

    // Corrupt .d2s and .d2i files report errors without panicking.
    let bad_d2s = dir.join("corrupt.d2s");
    let bad_d2i = dir.join("corrupt.d2i");
    fs::write(&bad_d2s, b"NOT_A_VALID_D2S_FILE").unwrap();
    fs::write(&bad_d2i, b"\x00\x01\x02\x03").unwrap();

    let parse_bad = run_raw(&["--no-config", bad_d2s.to_str().unwrap()]);
    assert!(!parse_bad.status.success());
    let list_bad = run_raw(&["list", "--no-config", dir.to_str().unwrap()]);
    assert!(!list_bad.status.success());
    let stash_bad = run_raw(&["stash", "--no-config", bad_d2i.to_str().unwrap()]);
    assert!(!stash_bad.status.success());

    // --find with no matches succeeds and prints a clear message.
    let no_match = run_raw(&[
        "--no-config",
        "--find",
        "DefinitelyNotAnItemName12345",
        "tests/fixtures/Sorc.d2s",
    ]);
    assert!(no_match.status.success());
    let no_match_out = String::from_utf8_lossy(&no_match.stdout);
    assert!(
        no_match_out.contains("No matching items found"),
        "unexpected no-match stdout:\n{no_match_out}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn find_supports_rg_regex_syntax_and_rejects_invalid_regex() {
    // Alternation matches multiple distinct items in the shared stash.
    let alt = run_raw(&[
        "--no-config",
        "--summary",
        "-f",
        "titan|horazon",
        "tests/fixtures/ModernSharedStashSoftCoreV2.d2i",
    ]);
    assert!(alt.status.success());
    let alt_out = String::from_utf8_lossy(&alt.stdout);
    assert!(
        alt_out.contains("Titan") && alt_out.contains("Horazon"),
        "expected alternation to match both Titan and Horazon, got:\n{alt_out}"
    );

    // Inline case-sensitive override (?-i) works as in rg/regex.
    let case_miss = run_raw(&[
        "--no-config",
        "--summary",
        "-f",
        "(?-i)large charm",
        "tests/fixtures/ModernSharedStashSoftCoreV2.d2i",
    ]);
    assert!(case_miss.status.success());
    assert!(
        String::from_utf8_lossy(&case_miss.stdout).contains("No matching items found"),
        "expected (?-i) lowercase pattern not to match Title Case item"
    );

    let case_hit = run_raw(&[
        "--no-config",
        "--summary",
        "-f",
        "(?-i)^Large Charm",
        "tests/fixtures/ModernSharedStashSoftCoreV2.d2i",
    ]);
    assert!(case_hit.status.success());
    let case_hit_out = String::from_utf8_lossy(&case_hit.stdout);
    assert!(
        case_hit_out.contains("Large Charm of Balance")
            && !case_hit_out.contains("Iron Large Charm"),
        "expected anchored (?-i)^Large Charm to match only items starting with 'Large Charm', got:\n{case_hit_out}"
    );

    // Invalid regex fails cleanly on both default parse and `stash` subcommand.
    for args in [
        &["--no-config", "-f", "[unclosed", "tests/fixtures/Sorc.d2s"][..],
        &[
            "stash",
            "--no-config",
            "-f",
            "(jade",
            "tests/fixtures/ModernSharedStashSoftCoreV2.d2i",
        ][..],
    ] {
        let bad = run_raw(args);
        assert!(
            !bad.status.success(),
            "expected failure for invalid regex {args:?}"
        );
        let stderr = String::from_utf8_lossy(&bad.stderr);
        assert!(
            stderr.contains("invalid --find regex pattern"),
            "unexpected stderr for {args:?}:\n{stderr}"
        );
    }
}

#[test]
fn optimize_merc_and_socket_merc_cli_workflows_and_validation() {
    let list = run_raw(&["optimize", "merc", "--list-builds"]);
    assert!(list.status.success());
    let list_out = String::from_utf8_lossy(&list.stdout);
    assert!(list_out.contains("survival"));
    assert!(list_out.contains("dps"));
    assert!(list_out.contains("aura"));
    assert!(list_out.contains("leveling"));

    // Invalid aura returns exit code 2.
    let bad_aura = run_raw(&[
        "optimize",
        "merc",
        "--no-config",
        "--require-aura",
        "not-an-aura",
        "tests/fixtures/sork.d2s",
    ]);
    assert_eq!(bad_aura.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad_aura.stderr).contains("Unknown mercenary aura"));

    // Act 1 merc returns a clear unsupported-act error without --merc-type.
    let act1 = run_raw(&["optimize", "merc", "--no-config", "tests/fixtures/Sorc.d2s"]);
    assert!(!act1.status.success());
    assert!(
        String::from_utf8_lossy(&act1.stderr).contains("only Act 2 and Act 5 mercenaries")
            || String::from_utf8_lossy(&act1.stderr)
                .contains("No character with a supported Act 2 or Act 5 mercenary")
    );

    // Passing --merc-type act5-frenzy synthesizes an Act 5 Frenzy merc even on an Act 1 merc save.
    let act5_override = run_raw(&[
        "optimize",
        "merc",
        "--no-config",
        "--merc-type",
        "act5-frenzy",
        "--theoretical",
        "-b",
        "survival",
        "--limit",
        "1",
        "tests/fixtures/Sorc.d2s",
    ]);
    assert!(
        act5_override.status.success(),
        "act5-frenzy override failed: {}",
        String::from_utf8_lossy(&act5_override.stderr)
    );
    let act5_out = String::from_utf8_lossy(&act5_override.stdout);
    assert!(act5_out.contains("Act 5 Barbarian Mercenary (Hell, Frenzy / Dual 1H)"));
    assert!(act5_out.contains("Frenzy DPS"));

    // Act 2 merc optimization with --require-aura insight succeeds and keeps Insight.
    let merc_ok = run_raw(&[
        "optimize",
        "merc",
        "--no-config",
        "-b",
        "survival",
        "--require-aura",
        "insight",
        "tests/fixtures/sork.d2s",
        "tests/fixtures/ModernSharedStashSoftCoreV2.d2i",
    ]);
    assert!(
        merc_ok.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&merc_ok.stderr)
    );
    let merc_out = String::from_utf8_lossy(&merc_ok.stdout);
    assert!(merc_out.contains("Mercenary: Waheed"));
    assert!(merc_out.contains("Item Auras: Meditation"));
    assert!(merc_out.contains("Insight (Bill)"));

    // `optimize socket --merc` evaluates socket upgrades for the Act 2 merc.
    let sock_merc = run_raw(&[
        "optimize",
        "socket",
        "--merc",
        "--no-config",
        "-b",
        "survival",
        "tests/fixtures/sork.d2s",
        "tests/fixtures/ModernSharedStashSoftCoreV2.d2i",
    ]);
    assert!(
        sock_merc.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&sock_merc.stderr)
    );
    let sock_out = String::from_utf8_lossy(&sock_merc.stdout);
    assert!(sock_out.contains("Act 2 Mercenary (Waheed)"));
    assert!(sock_out.contains("Merc Survival / Tank"));

    // `--no-procs` without `--merc` on `optimize socket` exits with code 2.
    let bad_sock = run_raw(&[
        "optimize",
        "socket",
        "--no-procs",
        "--no-config",
        "tests/fixtures/sork.d2s",
    ]);
    assert_eq!(bad_sock.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad_sock.stderr).contains("require --merc"));

    // `--with-fade-proc` with `optimize merc` exits with code 2.
    let bad_merc_fade = run_raw(&[
        "optimize",
        "merc",
        "--with-fade-proc",
        "--no-config",
        "tests/fixtures/sork.d2s",
    ]);
    assert_eq!(bad_merc_fade.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad_merc_fade.stderr).contains("--with-fade-proc"));

    // `--with-fade-proc` warns on stderr when no CtC Fade item (e.g. Treachery) is in the pool.
    let warn_fade = run_raw(&[
        "optimize",
        "--with-fade-proc",
        "--no-config",
        "-b",
        "glass",
        "tests/fixtures/sork.d2s",
    ]);
    assert!(
        warn_fade.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&warn_fade.stderr)
    );
    assert!(
        String::from_utf8_lossy(&warn_fade.stderr).contains("no equippable CtC Fade item"),
        "expected missing Treachery warning on stderr, got: {}",
        String::from_utf8_lossy(&warn_fade.stderr)
    );
    assert!(
        String::from_utf8_lossy(&warn_fade.stdout).contains("Fade Lv15"),
        "expected Fade Lv15 in report output"
    );

    // `--right-skill salvation` warns when the Paladin has 0 hard points in Salvation.
    let warn_salv = run_raw(&[
        "optimize",
        "--no-config",
        "-b",
        "max-res",
        "--left-skill",
        "smite",
        "--right-skill",
        "salvation",
        "smite",
        "tests/fixtures/uber_snapshot/smite.d2s",
    ]);
    assert!(
        warn_salv.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&warn_salv.stderr)
    );
    assert!(
        String::from_utf8_lossy(&warn_salv.stderr).contains("0 hard points in Salvation"),
        "expected 0-point Salvation warning on stderr, got: {}",
        String::from_utf8_lossy(&warn_salv.stderr)
    );

    // `optimize respec --left-skill smite --right-skill salvation` allocates Salvation 1 with no warning.
    let respec_salv = run_raw(&[
        "optimize",
        "respec",
        "--no-config",
        "-b",
        "uber-mephisto",
        "--limit",
        "1",
        "--left-skill",
        "smite",
        "--right-skill",
        "salvation",
        "smite",
        "tests/fixtures/uber_snapshot/smite.d2s",
        "tests/fixtures/uber_snapshot/ModernSharedStashSoftCoreV2.d2i",
    ]);
    assert!(
        respec_salv.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&respec_salv.stderr)
    );
    assert!(
        respec_salv.stderr.is_empty(),
        "unexpected stderr on respec with Salvation: {}",
        String::from_utf8_lossy(&respec_salv.stderr)
    );
    let respec_out = String::from_utf8_lossy(&respec_salv.stdout);
    assert!(respec_out.contains("Salvation 1"));
    assert!(respec_out.contains("Hell (Conviction Lv20, Salvation)"));
}

#[test]
fn stash_tab_filters_single_tab_with_properties_and_validates_range() {
    let stash = "tests/fixtures/ModernSharedStashSoftCoreV2.d2i";

    // --tab 5 --summary shows only Tab 5 with item properties (like char inventory summary).
    let tab5_sum = run_raw(&["stash", "--no-config", "--tab", "5", "--summary", stash]);
    assert!(
        tab5_sum.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&tab5_sum.stderr)
    );
    let sum_out = String::from_utf8_lossy(&tab5_sum.stdout);
    assert!(sum_out.contains("=== Tab 5 (Normal) ==="));
    assert!(!sum_out.contains("=== Tab 1"));
    assert!(!sum_out.contains("=== Tab 6"));
    assert!(
        sum_out.contains(
            "Iron Grand Charm of Greed (+77 to Attack Rating, 40% Extra Gold from Monsters)"
        ),
        "expected item properties in single-tab summary, got:\n{sum_out}"
    );

    // -t 5 (full mode) shows full details for Tab 5 only.
    let tab5_full = run_raw(&["stash", "--no-config", "-t", "5", stash]);
    assert!(tab5_full.status.success());
    let full_out = String::from_utf8_lossy(&tab5_full.stdout);
    assert!(full_out.contains("=== Tab 5 (Normal) ==="));
    assert!(full_out.contains("--- Item 0 ---"));
    assert!(!full_out.contains("=== Tab 1"));

    // -t 6 --summary shows the Advanced (Currency) tab summary.
    let tab6_sum = run_raw(&["stash", "--no-config", "-t", "6", "--summary", stash]);
    assert!(tab6_sum.status.success());
    let tab6_out = String::from_utf8_lossy(&tab6_sum.stdout);
    assert!(tab6_out.contains("=== Tab 6 (Advanced (Currency)) ==="));
    assert!(tab6_out.contains("Runes:"));
    assert!(!tab6_out.contains("=== Tab 5"));

    // -t combined with --find scopes search to the selected tab.
    let tab5_find = run_raw(&[
        "stash",
        "--no-config",
        "-t",
        "5",
        "--summary",
        "-f",
        "Large Charm",
        stash,
    ]);
    assert!(tab5_find.status.success());
    assert!(String::from_utf8_lossy(&tab5_find.stdout).contains("Large Charm of Balance"));

    let tab1_find = run_raw(&[
        "stash",
        "--no-config",
        "-t",
        "1",
        "--summary",
        "-f",
        "Large Charm",
        stash,
    ]);
    assert!(tab1_find.status.success());
    assert!(String::from_utf8_lossy(&tab1_find.stdout).contains("No matching items found"));

    // Out-of-range tab numbers fail cleanly.
    let zero = run_raw(&["stash", "--no-config", "--tab", "0", stash]);
    assert!(!zero.status.success());
    assert!(String::from_utf8_lossy(&zero.stderr).contains("--tab must be >= 1"));

    let oob = run_raw(&["stash", "--no-config", "--tab", "99", stash]);
    assert!(!oob.status.success());
    assert!(String::from_utf8_lossy(&oob.stderr).contains("Tab 99 out of range"));
}

#[test]
fn optimize_socket_respec_applies_skill_plan_and_theoretical_level() {
    let smite = "tests/fixtures/paladin_snapshot/smite.d2s";

    let cur = run_raw(&[
        "optimize",
        "socket",
        "--no-config",
        "--respec",
        "--left-skill",
        "smite",
        "--no-quest",
        "--keep-gear",
        "-b",
        "leveling",
        "--limit",
        "1",
        smite,
    ]);
    assert!(
        cur.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&cur.stderr)
    );
    let cur_out = String::from_utf8_lossy(&cur.stdout);
    assert!(
        cur_out.contains("=== Respec Skill Plan — Smite (33 pts) ==="),
        "expected respec skill plan header in output:\n{cur_out}"
    );
    assert!(
        cur_out.contains("Smite 20, Fanaticism 1"),
        "expected Smite + Fanaticism skill plan allocations in output:\n{cur_out}"
    );
    assert!(
        cur_out.contains("=== Socket Filler Optimizer: smite"),
        "expected socket report after skill plan:\n{cur_out}"
    );

    // --theoretical without --level aligns respec skill & stat budgets to lvl 99.
    let theo = run_raw(&[
        "optimize",
        "socket",
        "--no-config",
        "--respec",
        "--theoretical",
        "--left-skill",
        "smite",
        "--no-quest",
        "--keep-gear",
        "-b",
        "leveling",
        "--limit",
        "1",
        smite,
    ]);
    assert!(
        theo.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&theo.stderr)
    );
    let theo_out = String::from_utf8_lossy(&theo.stdout);
    assert!(
        theo_out.contains("=== Respec Skill Plan — Smite (102 pts) ==="),
        "expected lvl 99 theoretical respec skill point budget (102 pts), got:\n{theo_out}"
    );
    assert!(
        theo_out.contains("Smite 20, Fanaticism 20, Holy Shield 20"),
        "expected lvl 99 maxed Smite/Fanaticism/Holy Shield, got:\n{theo_out}"
    );
}
