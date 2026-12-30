# D2Savior

![Rust](https://img.shields.io/badge/Rust-2024-orange?logo=rust)
![D2R Saves](https://img.shields.io/badge/D2R-0x63%20%26%200x69%20(RotW)-8B0000)
![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)

**Turn your offline *Diablo II: Resurrected* saves and shared stashes into an instant build, charm, merc, socket, and crafting optimizer.**

`d2savior` is a fast, pure-Rust CLI for inspecting `.d2s` characters and `.d2i` shared stashes—and solving real gear decisions across every mule you own. Full support for both **v1.x (`0x63`)** and **v3.x / *Reign of the Warlock* (`0x69`)** save files, with multi-language item and skill lookups (`enUS`, `zhCN`, `ruRU`, and more).

---

## See It in Action

Scan all your characters and shared stash tabs to find the best breakpoint-legal loadout—with Diablo II rarity colors, exact stash locations, and charm swaps:

![d2savior optimize colored output](docs/assets/optimize-demo.svg)

Or ask where to spend your Perfect Gems on Horadric Cube crafts:

![d2savior optimize craft colored output](docs/assets/craft-demo.svg)

---

## What It Does

| Workflow | Command | Highlights |
| :--- | :--- | :--- |
| **Gear & Charm Optimizer** | `d2savior optimize` | Solves Sorceress & Paladin loadouts across all characters and shared stashes—breakpoints, resists, set bonuses, charm budgets, and `--keep-gear` locks. |
| **Act 2 Merc Optimizer** | `d2savior optimize merc` | Optimizes Desert Mercenary gear for survival, bosses (`andariel`, `mephisto`, `diablo`, `baal`), DPS, or required auras (`--require-aura insight`, `infinity`, `cure`), including Treachery/Fortitude procs. |
| **Larzuk & Runeword Advisor** | `d2savior optimize socket` | Ranks Larzuk Socket Quest targets and open sockets (`--no-quest`) using owned runes/gems/jewels, or explores theoretical Lv 99 BiS setups (`--theoretical`, `--theoretical-bases`, `--theoretical-unique`). |
| **Cube Crafting Planner** | `d2savior optimize craft` | Evaluates Blood, Caster, Hit Power, and Safety recipes within your roll budget and confidence target (`--recommend`). |
| **Respec Stat Planner** | `d2savior optimize respec` | Jointly optimizes gear, charms, and Str/Dex/Vit allocation (including `--max-block` and target `--level`). |
| **Save, Stash & Key Search** | `list`, `stash`, `keybindings` | Regex item search across every mule and stash tab (`--find`), currency tab stack inspection, skill hotkey dumps, and multi-language output (`--lang`). |

---

## Quick Start

Install a standalone binary (with game tables embedded so it works from any directory):

```bash
cargo install --path crates/d2savior-cli --features embed-data
# or with just:
just install
```

Point `d2savior` at your save folder once—it remembers the path in your platform config directory (e.g. `~/.config/d2savior/config.toml` on Linux, `%APPDATA%\d2savior\config.toml` on Windows) so future commands only need a character name:

```bash
# 1. List characters (and save your D2R folder to config)
d2savior list "/path/to/Saved Games/Diablo II Resurrected"

# 2. Search for an item across all characters and shared stashes
d2savior --find "Shako|Spirit" --summary

# 3. Optimize your character's gear & charms across every mule and stash tab
d2savior optimize sork -b tz

# 4. Check mercenary upgrades, Larzuk candidates, or Cube crafts
d2savior optimize merc sork --require-aura insight
d2savior optimize socket sork -b tz
d2savior optimize craft sork -b tz --recommend
```

---

## Command Reference

### Build, Merc, Socket, Craft & Respec Optimization

```bash
# List all built-in and custom presets
d2savior optimize --list-builds

# Sorceress & Paladin gear + charm loadouts
d2savior optimize sork -b mf-speed --charm-slots 23 --limit 5
d2savior optimize smite -b leveling
d2savior optimize smite --keep-gear=weapon+helm+boots

# Act 2 Mercenary (presets: all, survival, boss, dps, aura, infinity, leveling)
d2savior optimize merc sork -b survival --target mephisto --require-aura insight

# Larzuk Socket Quest & open-socket upgrades
d2savior optimize socket sork -b tz
d2savior optimize socket smite --no-quest
d2savior optimize socket sork --theoretical --theoretical-bases --theoretical-unique

# Horadric Cube crafting recommendations
d2savior optimize craft sork -b tz --recommend
d2savior optimize craft smite -b uber --family blood --slot gloves,ring --rolls 40

# Joint gear, charm, and Str/Dex/Vit respec planning
d2savior optimize respec smite -b uber --left-skill smite --right-skill Fanaticism --max-block --level 79
```

<details>
<summary>Built-in presets &amp; advanced flags</summary>

- **Sorceress presets**: `base`, `mf`, `mf-speed`, `mf-pure`, `tz`, `power`, `lk`, `trav`, `max-res`, `glass`, `all` (default)
- **Paladin presets**: `leveling`, `mf-speed`, `tz`, `power`, `max-res`, `glass`, `uber`, `uber-lilith`, `uber-mephisto`, `dclone`, `all` (default)
- **Mercenary presets**: `survival`, `boss`, `dps`, `aura`, `infinity`, `leveling`, `all` (default)
- `--keep-gear[=SLOTS]`: lock all currently equipped gear, or specific slots/groups (`weapon`, `jewelry`, `armor`, `helm`, `chest`, `belt`, `gloves`, `boots`, `amulet`, `ring`, `shield`, combined with `+`)
- `--no-config <FILES...>`: evaluate explicit `.d2s` / `.d2i` files without reading or writing config
- `--merc`: available on `optimize socket` and `optimize craft` to plan mercenary sockets and crafts directly

</details>

### Inspecting Saves, Stashes & Keybindings

```bash
# Character save (full dump, compact summary, or localized names)
d2savior sork
d2savior --summary sork
d2savior --lang zhCN sork

# Search across all characters and shared stashes
d2savior --find "Shako|Spirit" --summary

# List characters sorted by last played
d2savior list

# Shared stash (full, summary, single 1-based tab, or stash-only regex search)
d2savior stash --summary
d2savior stash --tab 5 --summary
d2savior stash --find "Runes" --summary

# Character skill hotkeys and .key bindings
d2savior keybindings --summary sork
```

<details>
<summary>Config lookup &amp; reverse-engineering flags</summary>

**Automatic Save Directory Lookup**
When `save_dir` is not yet set in your platform config directory (`config.toml`), `d2savior` remembers the directory of the first valid save file or folder you pass (and prints a confirmation to `stderr`). Pass `--no-config` for one-off runs.

**Debugging & Binary Search**
```bash
d2savior --debug path/to/character.d2s
d2savior --search "10110011" path/to/character.d2s
d2savior --search-bytes "4a4d" path/to/character.d2s
```

</details>

---

## Building & Development

Requires a stable Rust toolchain (Edition 2024) and optionally [`just`](https://github.com/casey/just).

```bash
# Build release binary (loads game tables from --data-dir, $D2SAVIOR_DATA_DIR, or ./data)
just build

# Build self-contained binary with game tables embedded
just build-embed

# Format check, clippy (-D warnings), workspace tests, and embed-data build check
just check
```

<details>
<summary>Workspace architecture &amp; game data discovery</summary>

`d2savior` is organized as a 4-crate pure-Rust workspace:
- `crates/d2savior-core` — `.d2s`/`.d2i` parsers (`0x63` & `0x69`), game data tables, localization, and formatters
- `crates/d2savior-engine` — Combinatorial build search, DPS/stat evaluation, charm knapsack, and scoring engine
- `crates/d2savior-opt` — High-level gear, charm, mercenary, socket quest, crafting, and respec optimizers + presets
- `crates/d2savior-cli` — CLI entrypoint, config management, and terminal reporting

When built without `--features embed-data` (the default, pure-MIT build), `d2savior` searches for game data in order:
1. `--data-dir <DIR>`
2. `$D2SAVIOR_DATA_DIR`
3. `./data` in the current working directory or an ancestor of the binary

</details>

---

## License & Credits

Originally inspired by [simshi/d2savior](https://github.com/simshi/d2savior).

The `d2savior` source code is licensed under the [MIT License](LICENSE).

The bundled game data tables and localized strings in [`data/`](data/README.md) are **© Blizzard Entertainment, Inc.** (*Diablo II: Resurrected*), are **not** covered by the MIT License, and are included solely for interoperability with *Diablo II: Resurrected* save and stash files.
