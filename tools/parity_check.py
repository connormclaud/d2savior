"""Differential parity checker comparing Python `d2savior` against Rust `d2savior-rs`."""

from __future__ import annotations

import argparse
import difflib
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
RUST_MANIFEST = REPO_ROOT / "rust" / "Cargo.toml"
RUST_BIN = REPO_ROOT / "rust" / "target" / "debug" / "d2savior-rs"

INSPECT_CASES: list[list[str]] = [
    ["tests/fixtures/Sorc.d2s"],
    ["tests/fixtures/Sorc.d2s", "--summary"],
    ["tests/fixtures/sork.d2s"],
    ["tests/fixtures/sork.d2s", "--summary"],
    ["--lang", "ruRU", "tests/fixtures/sork.d2s"],
    ["tests/fixtures/mule_unique.d2s"],
    ["--summary", "--find", "Grim's Burning Dead", "tests/fixtures/mule_unique.d2s"],
    ["tests/fixtures/ModernSharedStashSoftCoreV2.d2i"],
    ["tests/fixtures/ModernSharedStashSoftCoreV2.d2i", "--summary"],
    ["--lang", "ruRU", "tests/fixtures/ModernSharedStashSoftCoreV2.d2i"],
    ["--summary", "--find", "Charm", "tests/fixtures/ModernSharedStashSoftCoreV2.d2i"],
    ["--summary", "--find", "Jewel", "tests/fixtures/ModernSharedStashSoftCoreV2.d2i"],
    ["--summary", "--find", "Titan", "tests/fixtures/ModernSharedStashSoftCoreV2.d2i"],
    ["--summary", "--find", "Horazon", "tests/fixtures/ModernSharedStashSoftCoreV2.d2i"],
    ["--summary", "tests/fixtures/paladin_snapshot/smite.d2s"],
    ["--lang", "zhCN", "tests/fixtures/Sorc.d2s"],
    ["--find", "Shako", "tests/fixtures"],
    ["list", "--no-config", "tests/fixtures"],
    ["stash", "--no-config", "tests/fixtures"],
]

OPTIMIZE_CASES: list[list[str]] = [
    ["optimize", "--list-builds", "--no-config"],
    [
        "optimize",
        "--no-config",
        "tests/fixtures/sork.d2s",
        "tests/fixtures/mule_unique.d2s",
        "tests/fixtures/ModernSharedStashSoftCoreV2.d2i",
    ],
    ["optimize", "--no-config", "-b", "leveling", "smite", "tests/fixtures/paladin_snapshot"],
    [
        "optimize",
        "--no-config",
        "-b",
        "leveling",
        "--limit",
        "5",
        "smite",
        "tests/fixtures/paladin_snapshot",
    ],
    [
        "optimize",
        "--no-config",
        "--keep-gear",
        "--charm-slots",
        "26",
        "smite",
        "tests/fixtures/paladin_snapshot",
    ],
    ["optimize", "--no-config", "-b", "max-res", "smite", "tests/fixtures/paladin_snapshot"],
    [
        "optimize",
        "--no-config",
        "--cbf",
        "--min-frw",
        "30",
        "smite",
        "tests/fixtures/paladin_snapshot",
    ],
    [
        "optimize",
        "socket",
        "--no-config",
        "tests/fixtures/sork.d2s",
        "tests/fixtures/mule_unique.d2s",
        "tests/fixtures/ModernSharedStashSoftCoreV2.d2i",
    ],
    [
        "optimize",
        "socket",
        "--no-config",
        "--theoretical",
        "tests/fixtures/sork.d2s",
        "tests/fixtures/mule_unique.d2s",
        "tests/fixtures/ModernSharedStashSoftCoreV2.d2i",
    ],
    ["optimize", "socket", "--no-config", "smite", "tests/fixtures/paladin_snapshot"],
    [
        "optimize",
        "socket",
        "--no-config",
        "--theoretical",
        "smite",
        "tests/fixtures/paladin_snapshot",
    ],
    [
        "optimize",
        "socket",
        "--no-config",
        "--no-quest",
        "smite",
        "tests/fixtures/paladin_snapshot",
    ],
    [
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
        "tests/fixtures/paladin_snapshot",
    ],
]


def build_rust_cli() -> None:
    """Build the debug `d2savior-rs` binary before running parity checks."""
    cmd = ["cargo", "build", "--manifest-path", str(RUST_MANIFEST), "-p", "d2savior-cli"]
    subprocess.run(cmd, cwd=REPO_ROOT, check=True)


def run_cmd(cmd: list[str]) -> subprocess.CompletedProcess[str]:
    """Run a CLI invocation capturing stdout/stderr as UTF-8 text."""
    return subprocess.run(
        cmd,
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )


def compare_case(args: list[str]) -> bool:
    """Compare Python and Rust CLI output for a single argument list."""
    py_res = run_cmd(["uv", "run", "d2savior", *args])
    rs_res = run_cmd([str(RUST_BIN), *args])

    if py_res.returncode == rs_res.returncode and py_res.stdout == rs_res.stdout:
        print(f"PASS  {' '.join(args)}")
        return True

    print(f"FAIL  {' '.join(args)}")
    if py_res.returncode != rs_res.returncode:
        print(f"  exit code: python={py_res.returncode} rust={rs_res.returncode}")
    if py_res.stdout != rs_res.stdout:
        diff = difflib.unified_diff(
            py_res.stdout.splitlines(keepends=True),
            rs_res.stdout.splitlines(keepends=True),
            fromfile="python",
            tofile="rust",
        )
        for line in list(diff)[:80]:
            sys.stdout.write(f"  {line}")
        if not py_res.stdout.endswith("\n") or not rs_res.stdout.endswith("\n"):
            print()
    if rs_res.stderr:
        print(f"  rust stderr: {rs_res.stderr.strip()}")
    return False


def main(argv: list[str] | None = None) -> int:
    """CLI entry point for differential parity checking."""
    parser = argparse.ArgumentParser(description="Diff Python d2savior vs Rust d2savior-rs output.")
    parser.add_argument(
        "--suite",
        choices=["inspect", "optimize", "all"],
        help="Run a predefined fixture parity suite.",
    )
    parser.add_argument(
        "--no-build",
        action="store_true",
        help="Skip building d2savior-cli before running comparisons.",
    )
    parser.add_argument(
        "args",
        nargs=argparse.REMAINDER,
        help="Arguments to pass directly to both CLIs (prefix with `--`).",
    )
    parsed = parser.parse_args(argv)

    cases: list[list[str]] = []
    if parsed.suite in ("inspect", "all"):
        cases.extend(INSPECT_CASES)
    if parsed.suite in ("optimize", "all"):
        cases.extend(OPTIMIZE_CASES)
    cli_args = [a for a in parsed.args if a != "--"]
    if cli_args:
        cases.append(cli_args)

    if not cases:
        parser.error("Provide --suite inspect or pass CLI arguments after `--`.")

    if not parsed.no_build:
        build_rust_cli()

    all_ok = all(compare_case(case) for case in cases)
    return 0 if all_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
