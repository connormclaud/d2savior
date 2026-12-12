# D2Savior

A fast, pure-Rust Diablo II: Resurrected save parser, shared stash inspector, and build/socket/respec optimizer, originally inspired by [simshi/d2savior](https://github.com/simshi/d2savior).

Supports both version `0x63` (v1.x) and `0x69` (v3.x / Reign of the Warlock) save files.

## Features

- Parse character save files (`.d2s`): attributes, progression, skills (with names), waypoints, quests, items, and mercenary gear
- Parse shared stash files (`.d2i`): all normal tabs and the currency tab with stack sizes
- Parse standalone item files (`.d2i`)
- Search for items across characters and shared stashes (`-f` / `--find`)
- Multi-language item and skill name lookup support (`--lang enUS`, `--lang zhCN`, `--lang ruRU`, etc.)
- Sorceress & Paladin build, charm, Larzuk socket quest, and respec optimizer across character saves and shared stashes (`d2savior optimize`, `d2savior optimize socket`, `d2savior optimize respec`)
- Bit/byte search capabilities for reverse engineering and debugging (`--search`, `--search-bytes`)

## Requirements

- Rust toolchain (stable, Cargo)
- [`just`](https://github.com/casey/just) (optional task runner)

## Build & Install

```bash
# Build release binary (loads game tables from ./data, --data-dir, or $D2SAVIOR_DATA_DIR)
just build
# Binary is at: target/release/d2savior

# Or build a self-contained binary with game tables embedded at compile time
just build-embed

# Install locally with Cargo (with embedded game data for standalone use anywhere)
just install
# Or directly via Cargo:
cargo install --path crates/d2savior-cli --features embed-data
```

When built without `--features embed-data` (the default, pure MIT build), `d2savior` discovers game data in order:
1. `--data-dir <DIR>`
2. `$D2SAVIOR_DATA_DIR`
3. `./data` in the current working directory or an ancestor of the binary

## Usage

### Inspect Saves & Stashes

```bash
# Parse a character save
d2savior path/to/character.d2s

# Parse a shared stash
d2savior path/to/ModernSharedStashSoftCoreV2.d2i

# Compact summary mode
d2savior --summary path/to/character.d2s

# With language option
d2savior --lang zhCN path/to/character.d2s

# Search for items across saves and stashes
d2savior --find "Shako" path/to/saves/
d2savior stash --find "Runes" --summary

# With debug information
d2savior --debug path/to/character.d2s
```

### List Characters

List all characters in your save directory sorted by last played (most recently played on top):

```bash
# List characters in the configured save folder
d2savior list

# Or specify a directory (also remembers the directory in config)
d2savior list "/path/to/Saved Games/Diablo II Resurrected"

# Run without reading or writing config
d2savior list --no-config /path/to/saves
```

Output:

```text
NAME       CLASS      LEVEL  MODE      LAST PLAYED
sork       Sorceress     74  Softcore  2026-11-06 17:31:34 UTC
hammerdin  Paladin       99  Hardcore  2026-11-05 10:15:00 UTC
```

### Shared Stash

Display shared stash contents or summary from your save directory:

```bash
# Show full stash contents in the configured save folder
d2savior stash

# Show compact stash summary
d2savior stash --summary

# Show a single 1-based stash tab (with item properties in --summary mode)
d2savior stash --tab 5 --summary

# Or specify a directory or stash file
d2savior stash "/path/to/Saved Games/Diablo II Resurrected"
d2savior stash --summary /path/to/SharedStashSoftCoreV2.d2i

# Run without reading or writing config
d2savior stash --no-config
```

### Build Optimizer

`d2savior optimize` evaluates Blizzard Sorceress and Paladin leveling gear, charm, socket quest, and respec loadouts across your characters and shared stash:

```bash
# List all available built-in and user presets
d2savior optimize --list-builds

# Optimize a character in the configured save folder across all saves & stashes
d2savior optimize

# Optimize a specific Sorceress build preset
# Sorceress presets: base, mf, mf-speed, mf-pure, tz, power, max-res, glass, all (default)
d2savior optimize sork -b tz

# Optimize a leveling Paladin (auto-detects highest damage skill, evaluates set bonuses)
# Paladin presets: leveling, max-res, glass, uber, uber-mephisto, all (default)
d2savior optimize smite -b leveling

# Keep currently equipped active gear and optimize inventory charms only
d2savior optimize smite --keep-gear

# Keep only specific equipped gear groups/slots (all, weapon, jewelry, armor, helm, chest, belt, gloves, boots, amulet, ring, shield, or '+' combinations)
d2savior optimize smite --keep-gear weapon+helm+boots

# Customize charm inventory budget and number of options shown
d2savior optimize sork -b mf --charm-slots 23 --limit 5

# Pass explicit save/stash files without modifying config
d2savior optimize --no-config /path/to/sork.d2s /path/to/mule.d2s /path/to/ModernSharedStashSoftCoreV2.d2i

# Find the best item for Larzuk's Socket Quest (owned gems/runes/jewels & craftable runewords)
d2savior optimize socket sork -b tz

# Evaluate only existing open sockets without using Larzuk's Socket Quest
d2savior optimize socket smite --no-quest

# Include theoretical/ideal runes, perfect gems, and runewords for a lvl 99 respec (unbound level & Str/Dex reqs)
d2savior optimize socket sork --theoretical

# Jointly optimize gear, charms, and Str/Dex/Vit stat allocation for a respec
d2savior optimize respec smite -b uber --left-skill smite --right-skill Fanaticism --max-block --level 79
```

### Save Directory & Automatic Lookup

When pointing `d2savior` to a character file or save folder, it automatically saves that folder to your user configuration (`~/.config/d2savior/config.toml` on Linux):

```bash
# 1. Run once with full path (remembers the save directory)
d2savior "/path/to/Saved Games/Diablo II Resurrected/sork.d2s"

# 2. Later, simply pass character name or filename
d2savior sork.d2s
d2savior sork

# 3. Or summarize all characters and stashes in the folder
d2savior --summary

# 4. Skip reading/writing config for one-offs
d2savior --no-config /path/to/other.d2s
```

When `save_dir` is not yet set in your configuration, `d2savior` saves the directory of the first valid file or folder provided and prints a confirmation to `stderr` (existing `save_dir` values are preserved).

## Development & Testing

```bash
# Format, clippy (-D warnings), all workspace unit & golden smoke tests, and embed-data check
just check

# Run only tests
just test

# Run only format + clippy checks
just lint
```

## License

The `d2savior` source code is licensed under the [MIT License](LICENSE).

The bundled game data tables and localized strings in [`data/`](data/README.md) are **© Blizzard Entertainment, Inc.** (*Diablo II: Resurrected*), are **not** covered by the MIT License, and are included solely for interoperability with *Diablo II: Resurrected* save and stash files.
