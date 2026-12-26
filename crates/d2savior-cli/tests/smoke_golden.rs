//! End-to-end CLI smoke tests asserting exact parity against `tests/fixtures/golden/*.golden.txt`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn run_cli(args: &[&str]) -> String {
    let bin = env!("CARGO_BIN_EXE_d2savior");
    let output = Command::new(bin)
        .args(args)
        .current_dir(repo_root())
        .output()
        .expect("failed to execute d2savior binary");
    assert!(
        output.status.success(),
        "d2savior {:?} failed (status {:?})\nstderr:\n{}",
        args,
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("CLI stdout must be valid UTF-8")
}

fn normalize_eval_count(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    let marker = "(evaluated ";
    let suffix = " pruned sets)";
    while let Some(pos) = rest.find(marker) {
        let after_marker = &rest[pos + marker.len()..];
        let digits_len = after_marker.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len > 0 && after_marker[digits_len..].starts_with(suffix) {
            out.push_str(&rest[..pos + marker.len()]);
            out.push_str("<N>");
            out.push_str(suffix);
            rest = &after_marker[digits_len + suffix.len()..];
        } else {
            out.push_str(&rest[..pos + marker.len()]);
            rest = after_marker;
        }
    }
    out.push_str(rest);
    out
}

fn assert_matches_golden(actual: &str, golden_rel: &str, case: &str) {
    let golden_path = repo_root().join("tests/fixtures/golden").join(golden_rel);
    let expected = fs::read_to_string(&golden_path)
        .unwrap_or_else(|e| panic!("failed to read golden '{}': {e}", golden_path.display()));
    let actual_norm = normalize_eval_count(actual);
    let expected_norm = normalize_eval_count(&expected);
    if actual_norm != expected_norm {
        let exp_lines: Vec<&str> = expected_norm.lines().collect();
        let act_lines: Vec<&str> = actual_norm.lines().collect();
        let first_diff = exp_lines
            .iter()
            .zip(act_lines.iter())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| exp_lines.len().min(act_lines.len()));
        panic!(
            "Golden mismatch for {case} ({golden_rel}) at line {}:\n  expected: {:?}\n  actual  : {:?}\n  (expected {} lines / {} bytes, actual {} lines / {} bytes)",
            first_diff + 1,
            exp_lines.get(first_diff),
            act_lines.get(first_diff),
            exp_lines.len(),
            expected_norm.len(),
            act_lines.len(),
            actual_norm.len(),
        );
    }
}

fn fixture(rel: &str) -> String {
    Path::new("tests/fixtures")
        .join(rel)
        .to_string_lossy()
        .into_owned()
}

#[test]
fn cli_inspect_and_find_goldens() {
    let sork = fixture("sork.d2s");
    let stash = fixture("ModernSharedStashSoftCoreV2.d2i");
    let mule = fixture("mule_unique.d2s");
    let smite = fixture("paladin_snapshot/smite.d2s");

    assert_matches_golden(
        &run_cli(&["--summary", &sork]),
        "sork_summary.golden.txt",
        "sork_summary",
    );
    assert_matches_golden(&run_cli(&[&sork]), "sork_full.golden.txt", "sork_full");
    assert_matches_golden(
        &run_cli(&["--lang", "ruRU", &sork]),
        "sork_full_ruRU.golden.txt",
        "sork_full_ru",
    );
    assert_matches_golden(
        &run_cli(&["--summary", &stash]),
        "stash_summary.golden.txt",
        "stash_summary",
    );
    assert_matches_golden(&run_cli(&[&stash]), "stash_full.golden.txt", "stash_full");
    assert_matches_golden(
        &run_cli(&["--lang", "ruRU", &stash]),
        "stash_full_ruRU.golden.txt",
        "stash_full_ru",
    );
    for (pattern, golden) in [
        ("Charm", "stash_find_charm_summary.golden.txt"),
        ("Jewel", "stash_find_jewel_summary.golden.txt"),
        ("Titan", "stash_find_titan_summary.golden.txt"),
        ("Horazon", "stash_find_horazon_summary.golden.txt"),
    ] {
        assert_matches_golden(
            &run_cli(&["--summary", "--find", pattern, &stash]),
            golden,
            pattern,
        );
    }
    assert_matches_golden(
        &run_cli(&["--summary", "--find", "Grim's Burning Dead", &mule]),
        "mule_unique_find_grim_summary.golden.txt",
        "mule_unique_find_grim",
    );
    assert_matches_golden(
        &run_cli(&["--summary", &smite]),
        "smite_summary.golden.txt",
        "smite_summary",
    );

    let multi = run_cli(&["--summary", &sork, &stash]);
    assert!(multi.contains(&format!("=== File: {sork} ===")));
    assert!(multi.contains(&format!("=== File: {stash} ===")));
}

#[test]
fn cli_sork_optimize_and_socket_goldens() {
    let sork = fixture("sork.d2s");
    let mule = fixture("mule_unique.d2s");
    let stash = fixture("ModernSharedStashSoftCoreV2.d2i");

    assert_matches_golden(
        &run_cli(&["optimize", "--no-config", &sork, &mule, &stash]),
        "sork_optimize.golden.txt",
        "sork_optimize",
    );
    assert_matches_golden(
        &run_cli(&["optimize", "socket", "--no-config", &sork, &mule, &stash]),
        "sork_optimize_socket.golden.txt",
        "sork_optimize_socket",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "socket",
            "--no-config",
            "--theoretical",
            &sork,
            &mule,
            &stash,
        ]),
        "sork_optimize_socket_theoretical.golden.txt",
        "sork_optimize_socket_theoretical",
    );
    let pal_stash = fixture("paladin_snapshot/ModernSharedStashSoftCoreV2.d2i");
    let pal_charms = fixture("paladin_snapshot/mule_charms.d2s");
    let pal_unique = fixture("paladin_snapshot/mule_unique.d2s");
    let pal_sets = fixture("paladin_snapshot/mule_sets.d2s");
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "-b",
            "lk",
            "--min-fcr",
            "105",
            "--min-fhr",
            "60",
            "--min-frw",
            "0",
            &sork,
            &pal_stash,
            &pal_charms,
            &pal_unique,
            &pal_sets,
        ]),
        "sork_optimize_lk.golden.txt",
        "sork_optimize_lk",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "-b",
            "mf-speed",
            &sork,
            &pal_stash,
            &pal_charms,
            &pal_unique,
            &pal_sets,
        ]),
        "sork_optimize_mf_speed.golden.txt",
        "sork_optimize_mf_speed",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "-b",
            "power",
            "--min-life",
            "1100",
            "--limit",
            "3",
            &sork,
            &pal_stash,
            &pal_charms,
            &pal_unique,
            &pal_sets,
        ]),
        "sork_optimize_power_min_life.golden.txt",
        "sork_optimize_power_min_life",
    );
}

#[test]
fn cli_smite_optimize_socket_and_respec_goldens() {
    let pal_dir = fixture("paladin_snapshot");

    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "-b",
            "leveling",
            "smite",
            &pal_dir,
        ]),
        "smite_optimize_leveling.golden.txt",
        "smite_optimize_leveling",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "-b",
            "leveling",
            "--limit",
            "5",
            "smite",
            &pal_dir,
        ]),
        "smite_optimize_leveling_limit5.golden.txt",
        "smite_optimize_leveling_limit5",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "--keep-gear",
            "--charm-slots",
            "26",
            "smite",
            &pal_dir,
        ]),
        "smite_optimize_keep_gear.golden.txt",
        "smite_optimize_keep_gear",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "-b",
            "max-res",
            "smite",
            &pal_dir,
        ]),
        "smite_optimize_max_res.golden.txt",
        "smite_optimize_max_res",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "--cbf",
            "--min-frw",
            "30",
            "smite",
            &pal_dir,
        ]),
        "smite_optimize_cbf_frw30.golden.txt",
        "smite_optimize_cbf_frw30",
    );
    assert_matches_golden(
        &run_cli(&["optimize", "socket", "--no-config", "smite", &pal_dir]),
        "smite_optimize_socket.golden.txt",
        "smite_optimize_socket",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "socket",
            "--no-config",
            "--theoretical",
            "smite",
            &pal_dir,
        ]),
        "smite_optimize_socket_theoretical.golden.txt",
        "smite_optimize_socket_theoretical",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "respec",
            "--no-config",
            "-b",
            "uber",
            "--left-skill",
            "smite",
            "--right-skill",
            "Fanaticism",
            "--max-block",
            "--level",
            "79",
            "smite",
            &pal_dir,
        ]),
        "smite_optimize_respec_uber.golden.txt",
        "smite_optimize_respec_uber",
    );

    let uber_dir = fixture("uber_snapshot");
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "-b",
            "mf-speed",
            "smite",
            &uber_dir,
        ]),
        "smite_optimize_mf_speed.golden.txt",
        "smite_optimize_mf_speed",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "-b",
            "mf-speed",
            "--target-type",
            "trash",
            "smite",
            &uber_dir,
        ]),
        "smite_optimize_mf_speed_trash.golden.txt",
        "smite_optimize_mf_speed_trash",
    );
    let fade_out = Command::new(env!("CARGO_BIN_EXE_d2savior"))
        .args([
            "optimize",
            "--no-config",
            "-b",
            "uber-mephisto",
            "--with-fade-proc",
            "smite",
            &uber_dir,
        ])
        .current_dir(repo_root())
        .output()
        .expect("failed to execute d2savior binary");
    assert!(
        fade_out.status.success(),
        "stderr:\n{}",
        String::from_utf8_lossy(&fade_out.stderr)
    );
    // Treachery is equipped on smite's mercenary in uber_snapshot, so no missing-Fade warning.
    assert!(
        fade_out.stderr.is_empty(),
        "unexpected stderr when Treachery is present: {}",
        String::from_utf8_lossy(&fade_out.stderr)
    );
    let fade_stdout = String::from_utf8(fade_out.stdout).expect("UTF-8 stdout");
    assert_matches_golden(
        &fade_stdout,
        "smite_uber_mephisto_fade.golden.txt",
        "smite_uber_mephisto_fade",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "-b",
            "uber-mephisto",
            "--left-skill",
            "smite",
            "--right-skill",
            "concentration",
            "--max-block",
            "--with-fade-proc",
            "--monte-carlo=2000",
            "--limit",
            "2",
            "smite",
            &uber_dir,
        ]),
        "smite_uber_mephisto_mc.golden.txt",
        "smite_uber_mephisto_mc",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "socket",
            "--no-config",
            "--no-quest",
            "--theoretical",
            "--theoretical-bases",
            "-b",
            "uber-mephisto",
            "--left-skill",
            "smite",
            "--right-skill",
            "concentration",
            "--max-block",
            "--with-fade-proc",
            "smite",
            &uber_dir,
        ]),
        "smite_uber_socket_theoretical_bases.golden.txt",
        "smite_uber_socket_theoretical_bases",
    );
    assert_matches_golden(
        &run_cli(&[
            "optimize",
            "--no-config",
            "-b",
            "uber-mephisto",
            "--with-fade-proc",
            "--show-id",
            "--ignore-ids",
            "0xE3614EE4",
            "--limit",
            "1",
            "smite",
            &uber_dir,
        ]),
        "smite_uber_show_ignore_ids.golden.txt",
        "smite_uber_show_ignore_ids",
    );
}

#[test]
fn cli_list_builds_shows_builtin_presets() {
    let out = run_cli(&["optimize", "--list-builds", "--no-config"]);
    for name in [
        "base", "tz", "mf", "mf-speed", "mf-pure", "max-res", "leveling", "glass",
    ] {
        assert!(
            out.contains(name),
            "preset '{name}' missing from --list-builds"
        );
    }
}

#[test]
fn normalize_eval_count_edge_cases() {
    assert_eq!(normalize_eval_count(""), "");
    assert_eq!(
        normalize_eval_count("Option #1 (evaluated 123 pruned sets):"),
        "Option #1 (evaluated <N> pruned sets):"
    );
    assert_eq!(
        normalize_eval_count("(evaluated 1 pruned sets) and (evaluated 99999 pruned sets)"),
        "(evaluated <N> pruned sets) and (evaluated <N> pruned sets)"
    );
    assert_eq!(
        normalize_eval_count("(evaluated  pruned sets) (evaluated 42)"),
        "(evaluated  pruned sets) (evaluated 42)"
    );
    assert_eq!(
        normalize_eval_count("(evaluated (evaluated 42 pruned sets)"),
        "(evaluated (evaluated <N> pruned sets)"
    );
}
