# Rust Full-Codebase Migration Plan

This plan outlines a **bottom-up, parallel migration** of `d2savior` from Python + PyO3 to pure Rust.

The Python implementation remains fully functional and untouched throughout the migration so we can:
1. Land **small, atomic commits** where every commit ports one module (or focused slice) with its unit tests and keeps `cargo test` green.
2. **Differential-test Rust against Python** at each major milestone—comparing binary round-trip bytes, CLI stdout, and optimizer outputs directly on the existing fixture corpus (`tests/fixtures/`).
3. Cut over cleanly only once full parity is verified.

---

## 1. Dependency Graph Basis

The migration order is derived directly from the runtime module dependency graph:

```bash
uv run ruff analyze graph --no-type-checking-imports d2savior
```

Running Tarjan SCC + topological sort on that output produces **19 layers (Layers 0–18)** with **only one runtime cycle** (7 files in `d2savior/core/` at Layer 3). Everything else is a strict DAG.

### Breaking the Single Runtime Cycle (Layer 3)

In Python, seven files form one strongly connected component:
`constants.py`, `loader.py`, `localized_data.py`, `property.py`, `resolver.py`, `item.py`, `stash.py`.

The cycle exists because:
- `constants.py` imports `GEM_CODES`, `MATERIAL_CODES`, `RUNE_CODES` from `stash.py`
- `item.py` also imports those codes from `stash.py`
- `loader.py` imports `constants.py`
- `resolver.py` imports `loader.py`, `localized_data.py`, `item.py`, and `property.py`
- `property.py` imports `resolver.py`

In Rust, we break this cleanly at design time into a strict DAG:
1. `constants.rs` — owns `GEM_CODES`, `MATERIAL_CODES`, `RUNE_CODES`, class/skill/slot tables (zero deps on `stash` or `loader`)
2. `loader.rs` + `localized_data.rs` — loads `.txt` / JSON game data from `d2savior/data/` (depends only on `models`, `enums`, `constants`)
3. `resolver.rs` (data lookup / `VersionData` resolution) — depends on `loader`, `localized_data`, `models`, `enums`
4. `property.rs` — stat formatting & property helpers (takes `&GameDataResolver`, no cycle back to `resolver`)
5. `item.rs` — item parsing/serialization (depends on `bit_io`, `ear`, `item_name`, `property_list`, `constants`, `resolver`)
6. `stash.rs` — shared stash parsing/serialization (depends on `item`, `bit_io`, `resolver`)

---

## 2. Workspace Layout (Parallel Coexistence)

Keep the existing PyO3 optimizer working (`make build-rust` / `make test-rust`) while building the new crates alongside it in a Cargo workspace under `rust/`:

```text
rust/
├── Cargo.toml                  # Cargo workspace root
├── crates/
│   ├── d2savior-engine/        # Existing optimizer search/eval/charms engine (with optional `python` PyO3 feature)
│   ├── d2savior-core/          # Pure Rust data loader, bitstream, parser/serializer, stats, formatters
│   ├── d2savior-opt/           # Optimizer extraction, skill tables, profiles, presets, sockets, reports (uses core + engine)
│   └── d2savior-cli/           # Native CLI binary (`d2savior-rs` during migration; `d2savior` at cutover)
```

### Architecture Decisions (Locked In)

1. **Uniform workspace layout now:** Move existing `rust/src/` (+ `build.rs`) into `rust/crates/d2savior-engine/` in Phase 0.1 and update `Makefile` / `.github/workflows/ci.yml` paths accordingly.
2. **Pure Rust end-state:** Target a pure Rust CLI (`d2savior`) + Rust library crates; drop Python and PyO3 completely at Phase 6 cutover.
3. **Game data behind Cargo `embed-data` feature:**
   - **Default (without `embed-data`):** 100% pure MIT binary that loads game data from `--data-dir` (or configured path / repo `d2savior/data/`). Safe for crates.io, distro packaging, or stripping Blizzard assets later.
   - **With `--features embed-data`:** Embeds `d2savior/data/` for a standalone single-binary build, still overridable via `--data-dir`.
   - `d2savior-core::loader` will abstract data access behind a clean `DataSource` trait so both modes share the exact same parsing code.

### Rust Crate Selection (Added Only When First Used)

To keep `cargo::unused_dependencies` at zero warnings, each crate is added in the commit that first uses it:

| Crate | Target crate & phase | Purpose |
| --- | --- | --- |
| `thiserror` | `d2savior-core`, `d2savior-opt` (Phase 2) | Typed `BitStreamError`, `DataError`, `ParseError`, `SaveError` |
| `serde` + `serde_json` | `d2savior-core` (Phase 2), `d2savior-opt` (Phase 4) | `d2savior/data/d2r/local/*.json` localization & parity JSON dumps |
| `bitflags` | `d2savior-core` (Phase 2) | Item flags (`ethereal`, `socketed`, `runeword`, …) & character status flags |
| `include_dir` (optional) | `d2savior-core` (Phase 2/6, behind `embed-data`) | Standalone single-binary embedding of `d2savior/data/` |
| `jiff` | `d2savior-core` / `d2savior-cli` (Phase 3) | Formatting Unix timestamps as `YYYY-MM-DD HH:MM:SS UTC` |
| `clap` (derive) | `d2savior-cli` (Phase 3) | Subcommands (`list`, `stash`, `optimize`), flags, and `--help` |
| `anyhow` | `d2savior-cli` (Phase 3) | Top-level CLI error reporting with `.with_context(...)` |
| `directories` + `toml_edit` | `d2savior-cli` (Phase 3) | Replacements for `platformdirs` and `tomlkit` |

*(Skipped: `csv` — D2R `.txt` tables contain literal/unbalanced quotes in comment columns and Python's `loader.py` uses plain `split('\t')`, so `str::split('\t')` is both simpler and exact.)*

---

## 3. Atomic Commit Roadmap (Bottom-Up)

Each bullet below is designed to be **1 small, self-contained commit** (or split into 2–3 commits for files >600 LOC) with unit tests passing under `cargo test`.

### Phase 0 — Workspace & Harness Setup

- [x] **0.1** Convert `rust/Cargo.toml` into a Cargo workspace, move existing `rust/src/` + `build.rs` into `rust/crates/d2savior-engine/`, and update `Makefile` and `.github/workflows/ci.yml` paths (keeping `make build-rust` and `make test-rust` passing).
- [x] **0.2** Scaffold empty `d2savior-core`, `d2savior-opt`, and `d2savior-cli` crates + `make test-rust-all` target.
- [x] **0.3** Add a small differential test script (`tools/parity_check.py` + `make parity`) that runs Python `d2savior` and Rust `d2savior-rs` on the same fixture args and diffs stdout/exit codes.

---

### Phase 1 — Core Leaves & Bitstream Primitives (Layers 0–2)

All files here have zero or minimal internal dependencies—ideal for warming up `d2savior-core`.

- [x] **1.1 (L0)** `d2savior/core/versions.py` (54 LOC) → `core::versions` (`test_version_compatibility.py` basics)
- [x] **1.2 (L0)** `d2savior/core/enums.py` (201 LOC) → `core::enums`
- [x] **1.3 (L0)** `d2savior/core/models.py` (621 LOC) → `core::models` (split into 2 commits if preferred: item/stat models + version/localized models)
- [x] **1.4 (L0)** `d2savior/core/ibitstream.py` (137 LOC) → `core::ibitstream` + port `tests/test_ibitstream.py`
- [x] **1.5 (L0)** `d2savior/core/obitstream.py` (90 LOC) → `core::obitstream` + port `tests/test_obitstream.py`
- [x] **1.6 (L0)** `d2savior/core/huffman.py` (227 LOC) → `core::huffman` + port `tests/test_huffman.py`
- [x] **1.7 (L0)** `d2savior/core/bitstream_debug.py` (99 LOC) → `core::bitstream_debug` + port `tests/test_bits_stream.py`
- [x] **1.8 (L1)** `d2savior/core/bit_io.py` (241 LOC) → `core::bit_io`
- [x] **1.9 (L2)** `d2savior/core/ear.py` (51 LOC) → `core::ear`
- [x] **1.10 (L2)** `d2savior/core/item_name.py` (61 LOC) → `core::item_name` + port `tests/test_name.py`
- [x] **1.11 (L2)** `d2savior/core/property_list.py` (248 LOC) → `core::property_list`
- [x] **1.12 (Review Gate)** Clean subagent idiomatic-Rust review of Phase 1 modules; address findings before Phase 2.

---

### Phase 2 — Game Data, Item, Stash & Save Parsing (Layers 3–5)

Untangles the Layer 3 cycle in dependency order and reaches full `.d2s` / `.d2i` parse + serialize capability.

- [x] **2.1 (L3a)** `d2savior/core/constants.py` (386 LOC) + `GEM_CODES`/`MATERIAL_CODES`/`RUNE_CODES` from `stash.py` → `core::constants`
- [x] **2.2 (L3b)** `d2savior/core/loader.py` (1,108 LOC) → `core::loader` (split by table group: base items/armor/weapons/misc, stats/properties, affixes/uniques/sets/runes/skills/monstats) + port `tests/test_d2data_manager.py` & `tests/test_data_guard.py`
- [x] **2.3 (L3c)** `d2savior/core/localized_data.py` (300 LOC) → `core::localized_data` + port `tests/test_localized_data.py`
- [x] **2.4 (L3d)** `d2savior/core/resolver.py` (690 LOC) → `core::resolver` + port `tests/test_game_data_resolver.py`
- [x] **2.5 (L3e)** `d2savior/core/property.py` (460 LOC) → `core::property` + port `tests/test_property.py`
- [x] **2.6 (L3f)** `d2savior/core/item.py` (1,117 LOC) → `core::item` (split into 2–3 commits: basic/simple item, extended/quality/affix/runeword fields, serialization + `ItemList`) + port `tests/test_item.py` & `tests/items/test_item_serialization.py`
- [x] **2.7 (L3g)** `d2savior/core/stash.py` (370 LOC) → `core::stash` + port `tests/test_stash.py`
- [x] **2.8 (L4)** `d2savior/core/d2s_struct.py` (760 LOC) → `core::d2s_struct` (split into 2 commits: header/quests/waypoints/stats/skills + merc/golem/items/checksum/serialize) + port `tests/test_d2s_struct.py`, `tests/test_d2s_0x69.py`, `tests/test_char_serialization.py`
- [x] **2.9 (L5)** `d2savior/core/io.py` (54 LOC) → `core::io`
- [x] **2.10 (L5)** `d2savior/core/stats.py` (938 LOC) → `core::stats` + port `tests/test_stats.py`
- [x] **2.11 (Review Gate)** Clean subagent idiomatic-Rust review of Phase 2 modules; address findings before Phase 3.

> **Parity Checkpoint 1 (Binary Round-Trip):**
> Parse and re-serialize every `.d2s` and `.d2i` fixture in `tests/fixtures/` (`Sorc.d2s`, `sork.d2s`, `mule_unique.d2s`, `ModernSharedStashSoftCoreV2.d2i`, `paladin_snapshot/*`) in Rust and assert byte-for-byte identity with input files.

---

### Phase 3 — Formatters, Config & Non-Optimize CLI (Layers 0, 6–7, 18 partial)

Brings up a usable `d2savior-rs` binary for all save/stash inspection commands so we can diff output directly against Python.

- [x] **3.1 (L0)** `d2savior/config.py` (77 LOC) → `cli::config` + port `tests/test_config.py`
- [x] **3.2 (L6)** `d2savior/cli_common.py` (130 LOC) → `cli::common`
- [x] **3.3 (L6)** `d2savior/core/item_formatter.py` (640 LOC) → `core::item_formatter`
- [x] **3.4 (L7)** `d2savior/core/stash_formatter.py` (246 LOC) → `core::stash_formatter`
- [x] **3.5 (L7)** `d2savior/core/char_formatter.py` (929 LOC) → `core::char_formatter` (split into summary + detailed sections)
- [x] **3.6 (L18a)** `d2savior/cli.py` (401 LOC, excluding `optimize` subcommand) → `d2savior-cli` (`parse`, `list`, `stash`, `--find`, `--summary`, `--lang`, `--debug`, `--no-config`)
- [x] **3.7 (Review Gate)** Clean subagent idiomatic-Rust review of Phase 3 modules; address findings before Phase 4.

> **Parity Checkpoint 2 (CLI Inspection Diff):**
> Run `make parity` (`tools/parity_check.py`) comparing `uv run d2savior ...` vs `d2savior-rs ...` across:
> - `Sorc.d2s`, `sork.d2s`, `mule_unique.d2s`, `ModernSharedStashSoftCoreV2.d2i`
> - `--summary`, `--lang enUS`, `--lang zhCN`, `--find`, `list`, `stash`, `--debug`
> - Assert **0-line diff** on stdout and identical exit codes.

---

### Phase 4 — Optimizer Orchestration & Domain Logic (Layers 5–11)

Moves the Python optimizer layer into `d2savior-opt`, calling `d2savior-engine`'s `*_core` functions directly (no PyO3 marshaling).

- [x] **4.1 (L5)** `d2savior/optimizer/respec.py` (408 LOC) → `opt::respec` + port `tests/test_optimize_respec.py` (unit parts)
- [x] **4.2 (L6)** `d2savior/optimizer/common.py` (467 LOC) → `opt::common`
- [x] **4.3 (L7)** `d2savior/optimizer/presets/__init__.py` (560 LOC) → `opt::presets` + port `tests/test_presets.py`
- [x] **4.4 (L7)** `d2savior/optimizer/skill_tables.py` (705 LOC) → `opt::skill_tables` + port `tests/test_skill_tables.py`
- [x] **4.5 (L8)** `d2savior/optimizer/leveling_probe.py` (373 LOC) → `opt::leveling_probe`
- [x] **4.6 (L8)** `d2savior/optimizer/sorc.py` (198 LOC) → `opt::sorc`
- [x] **4.7 (L9)** `d2savior/optimizer/paladin.py` (741 LOC) → `opt::paladin`
- [x] **4.8 (L10)** `d2savior/optimizer/extract_props.py` (743 LOC) → `opt::extract_props`
- [x] **4.9 (L10)** `d2savior/optimizer/report.py` (451 LOC) → `opt::report`
- [x] **4.10 (L11)** `d2savior/optimizer/extract.py` (800 LOC) → `opt::extract` (split into item extraction + charm/pool extraction)
- [x] **4.11 (L11)** `d2savior/optimizer/profiles.py` (394 LOC) → `opt::profiles`
- [x] **4.12 (Review Gate)** Clean subagent idiomatic-Rust review of Phase 4 modules; address findings before Phase 5.

> **Parity Checkpoint 3 (Core Optimizer Diff):**
> Compare `extract_pool` specs (JSON dump) and `optimize` results/reports between Python and Rust on `Sorc.d2s`, `sork.d2s`, and `tests/fixtures/paladin_snapshot/` across all search modes (`power`, `mf`, `max-res`, `leveling`, `leveling-res`) and presets.

---

### Phase 5 — Socket Pipeline & Optimize CLI (Layers 12–18)

Strictly linear dependency chain—port one stage per commit.

- [ ] **5.1 (L12)** `d2savior/optimizer/socket_candidates.py` (475 LOC) → `opt::socket_candidates`
- [ ] **5.2 (L13)** `d2savior/optimizer/socket_variants.py` (706 LOC) → `opt::socket_variants`
- [ ] **5.3 (L14)** `d2savior/optimizer/socket_report.py` (252 LOC) → `opt::socket_report`
- [ ] **5.4 (L15)** `d2savior/optimizer/socket_eval.py` (309 LOC) → `opt::socket_eval` + port `tests/test_optimize_socket.py`
- [ ] **5.5 (L16–18)** `d2savior/optimizer/__init__.py` (164 LOC) + `d2savior/cli_optimize.py` (643 LOC) → wire `optimize` subcommand into `d2savior-cli`
- [ ] **5.6 (Review Gate)** Clean subagent idiomatic-Rust review of Phase 5 modules; address findings before Phase 6.

> **Parity Checkpoint 4 (Full End-to-End Smoke Parity):**
> Run every scenario from `tests/test_smoke.py` and `tests/fixtures/golden/` against both Python `d2savior` and Rust `d2savior-rs`, asserting identical reports, evaluated-set counts, and exit codes.

---

### Phase 6 — Cutover & Cleanup

Only after all 4 parity checkpoints pass:

- [ ] **6.1** Wire optional `embed-data` Cargo feature (default off, `--data-dir` override always supported) and rename binary to `d2savior`.
- [ ] **6.2** Port remaining integration/smoke tests to Rust integration tests (`tests/` in `d2savior-cli`).
- [ ] **6.3** Update `.github/workflows/ci.yml` and `Makefile` to pure Cargo (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test`).
- [ ] **6.4** Remove PyO3 feature/dependency, `d2savior/*.py`, `pyproject.toml`, `uv.lock`, and Python test suite.
- [ ] **6.5** Update `README.md` with Rust build/install instructions.

---

## 4. Idiomatic Rust Standards (Not a Literal Port)

Line-by-line Python-to-Rust ports tend to produce "Python with semicolons"—unnecessary `Option`s, `HashMap<String, ...>`, global mutable state, and `Clone` everywhere. **Match Python's observable behavior (bytes, CLI stdout, optimizer results), not its internal structure.**

Apply these standards from the first commit of every module:

- **Make invalid states unrepresentable:** Replace Python's loosely typed dicts, sentinel values, and "optional-everything" bags with proper `enum`s, tagged variants (e.g. `SaveVersion::V0x63 | SaveVersion::V0x69`, `ItemKind`, `ItemQuality`, `StoredIn`), and small newtypes where bit widths or IDs matter.
- **Explicit data flow over global singletons:** Avoid Python-style module-level mutable caches/singletons. Pass `&GameData` / `&GameDataResolver` explicitly (or initialize once at the CLI boundary).
- **Borrowing over cloning:** Prefer `&[u8]`, `&str`, and `Cow<'_, str>` in bitstream readers, table lookups, and formatters instead of allocating `String` / `Vec` on every call.
- **Typed errors, no `.unwrap()` on save data:** Use `thiserror` with structured error enums in `d2savior-core` and `d2savior-opt`; reserve `anyhow` for `d2savior-cli`. Untrusted/corrupt `.d2s`/`.d2i` input must return `Result`, never panic.
- **Standard Rust traits & idioms:**
  - `TryFrom` / `From` for binary/enum conversions
  - `std::fmt::Display` / `fmt::Write` for formatters instead of building `Vec<String>` and `.join("\n")`
  - Iterator combinators over manual index-mutating loops where clearer
  - Small, focused modules/structs rather than giant god-classes (e.g. split `item.py` / `d2s_struct.py` responsibilities cleanly)
- **Enforce quality from Commit 1:** Every commit must pass `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings`.
- **End-of-phase clean subagent review gate:** At the end of each phase (Phases 1–5), launch a fresh, read-only subagent session (with no prior implementation context) to audit all Rust code added/changed in that phase against these standards—flagging Pythonisms, unnecessary clones/allocations, stringly-typed APIs, panics on untrusted input, or non-idiomatic patterns—and resolve any findings before starting the next phase.

---

## 5. Commit Hygiene Rules

- **One module (or sub-slice) per commit:** e.g., `core: implement ibitstream with unit tests`.
- **Keep `main` / Python CI green:** Never break `make check` or `make test-rust` on any commit during Phases 0–5.
- **Idiomatic first, parity-verified:** Write clean, idiomatic Rust upfront rather than deferring cleanup "for later"—rely on unit tests and the 4 Parity Checkpoints to guarantee behavioral equivalence.
