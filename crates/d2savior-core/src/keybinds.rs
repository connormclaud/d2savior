//! Parser and formatter for Diablo II: Resurrected `.key` binding files and `.d2s` skill hotkeys.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::d2s_struct::{D2SStruct, HeaderVariant, HotkeysAndAppearance};
use crate::enums::SkillId;
use crate::resolver::GameDataResolver;

/// Unbound virtual key sentinel used in `.key` files.
pub const UNBOUND_VK: u16 = 0xFFFF;

/// Unassigned skill slot sentinel used in `.d2s` `skill_keys`.
const UNASSIGNED_SKILL: u32 = 0xFFFF;

/// A single action entry parsed from a `.key` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBinding {
    pub action_id: u32,
    pub primary: u16,
    pub secondary: u16,
}

impl KeyBinding {
    #[must_use]
    pub fn has_binding(&self) -> bool {
        self.primary != UNBOUND_VK || self.secondary != UNBOUND_VK
    }
}

/// Parsed contents of a D2R `.key` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBindingsFile {
    pub header: u16,
    pub bindings: BTreeMap<u32, KeyBinding>,
}

impl KeyBindingsFile {
    /// Return the formatted key string for an action ID (e.g. `"Q"` or `"Tab / I"`), if bound.
    #[must_use]
    pub fn key_for(&self, action_id: u32) -> Option<String> {
        let entry = self.bindings.get(&action_id)?;
        match (entry.primary != UNBOUND_VK, entry.secondary != UNBOUND_VK) {
            (true, true) if entry.primary != entry.secondary => Some(format!(
                "{} / {}",
                format_vk(entry.primary),
                format_vk(entry.secondary)
            )),
            (true, _) => Some(format_vk(entry.primary)),
            (false, true) => Some(format_vk(entry.secondary)),
            (false, false) => None,
        }
    }
}

/// Parse a D2R `.key` binary file (`u16` header + 10-byte entries: `u32 action, u16 vk, u16 slot, u16 pad`).
pub fn parse_key_file(bytes: &[u8]) -> Result<KeyBindingsFile, String> {
    if bytes.len() < 2 {
        return Err(format!("key file too short ({} bytes)", bytes.len()));
    }
    let header = u16::from_le_bytes([bytes[0], bytes[1]]);
    let body = &bytes[2..];
    if !body.len().is_multiple_of(10) {
        return Err(format!(
            "unexpected key file body length ({} bytes, not a multiple of 10)",
            body.len()
        ));
    }

    let mut bindings: BTreeMap<u32, KeyBinding> = BTreeMap::new();
    for chunk in body.as_chunks::<10>().0 {
        let action_id = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let vk = u16::from_le_bytes([chunk[4], chunk[5]]);
        let slot = u16::from_le_bytes([chunk[6], chunk[7]]);
        let entry = bindings.entry(action_id).or_insert(KeyBinding {
            action_id,
            primary: UNBOUND_VK,
            secondary: UNBOUND_VK,
        });
        if slot == 1 {
            entry.primary = vk;
        } else {
            entry.secondary = vk;
        }
    }

    Ok(KeyBindingsFile { header, bindings })
}

/// Map a 0-based `.d2s` `skill_keys` index (`0..16`) to its `.key` action ID.
///
/// Verified against D2R `.key` files:
/// - Skill 1..=8  -> `0x0e..=0x15`
/// - Skill 9..=16 -> `0x2e..=0x35`
#[must_use]
pub const fn skill_action_id(slot_index: usize) -> Option<u32> {
    match slot_index {
        0 => Some(0x0e),
        1 => Some(0x0f),
        2 => Some(0x10),
        3 => Some(0x11),
        4 => Some(0x12),
        5 => Some(0x13),
        6 => Some(0x14),
        7 => Some(0x15),
        8 => Some(0x2e),
        9 => Some(0x2f),
        10 => Some(0x30),
        11 => Some(0x31),
        12 => Some(0x32),
        13 => Some(0x33),
        14 => Some(0x34),
        15 => Some(0x35),
        _ => None,
    }
}

/// Human-readable label for a D2R `.key` action ID.
#[must_use]
pub fn action_name(action_id: u32) -> &'static str {
    match action_id {
        0x00 => "Character Screen",
        0x01 => "Inventory",
        0x02 => "Party Screen",
        0x03 => "Message Log",
        0x04 => "Quest Log",
        0x05 => "Chat",
        0x06 => "Help Screen",
        0x07 => "Automap",
        0x08 => "Center Automap",
        0x09 => "Fade Automap",
        0x0a => "Party on Automap",
        0x0b => "Names on Automap",
        0x0c => "Skill Tree",
        0x0d => "Skill Speed Bar",
        0x0e => "Skill 1",
        0x0f => "Skill 2",
        0x10 => "Skill 3",
        0x11 => "Skill 4",
        0x12 => "Skill 5",
        0x13 => "Skill 6",
        0x14 => "Skill 7",
        0x15 => "Skill 8",
        0x16 => "Show Belt",
        0x17 => "Use Belt 1",
        0x18 => "Use Belt 2",
        0x19 => "Use Belt 3",
        0x1a => "Use Belt 4",
        0x1b => "Say 0",
        0x1c => "Say 1",
        0x1d => "Say 2",
        0x1e => "Say 3",
        0x1f => "Say 4",
        0x20 => "Say 5",
        0x21 => "Say 6",
        0x22 => "Run/Walk Toggle",
        0x23 => "Run",
        0x24 => "Stand Still",
        0x25 => "Show Items",
        0x26 => "Clear Screen",
        0x27 => "Previous Skill",
        0x28 => "Next Skill",
        0x29 => "Clear Messages",
        0x2a => "Screenshot",
        0x2b => "Show Portrait",
        0x2c => "Swap Weapons",
        0x2d => "Toggle Mini-map",
        0x2e => "Skill 9",
        0x2f => "Skill 10",
        0x30 => "Skill 11",
        0x31 => "Skill 12",
        0x32 => "Skill 13",
        0x33 => "Skill 14",
        0x34 => "Skill 15",
        0x35 => "Skill 16",
        0x36 => "Mercenary",
        0x37 => "Say 7",
        0x38 => "Menu",
        0x39 => "Zoom",
        0x3a => "Legacy Toggle",
        0x3b => "Force Move",
        0x3c => "Horadric Cube",
        0x3d => "Previous Stash Tab",
        0x3e => "Next Stash Tab",
        0x43 => "Show Items (Unfiltered)",
        _ => "",
    }
}

/// Format a D2R `.key` virtual-key / mouse / modifier code.
#[must_use]
pub fn format_vk(code: u16) -> String {
    if code == UNBOUND_VK {
        return "-".to_owned();
    }

    const KNOWN_MODS: u16 = 0x1000 | 0x2000 | 0x4000;
    let mods = code & KNOWN_MODS;
    let rest = code & !KNOWN_MODS;

    // Preserve unknown high bits (outside the mouse-button range 0x0100..=0x0104).
    let base_is_mouse = matches!(rest, 0x0100..=0x0104);
    if !base_is_mouse && (rest & 0xFF00) != 0 {
        return format!("0x{code:04x}");
    }

    let key = match rest {
        0x0100 => "Mouse3".to_owned(),
        0x0101 => "Mouse4".to_owned(),
        0x0102 => "Mouse5".to_owned(),
        0x0103 => "WheelUp".to_owned(),
        0x0104 => "WheelDown".to_owned(),
        vk => format_base_vk(vk),
    };

    if mods == 0 {
        return key;
    }

    let mut parts = Vec::new();
    if mods & 0x1000 != 0 {
        parts.push("Shift");
    }
    if mods & 0x2000 != 0 {
        parts.push("Ctrl");
    }
    if mods & 0x4000 != 0 {
        parts.push("Alt");
    }
    format!("{}+{key}", parts.join("+"))
}

fn format_base_vk(vk: u16) -> String {
    match vk {
        0x08 => "Backspace".to_owned(),
        0x09 => "Tab".to_owned(),
        0x0D => "Enter".to_owned(),
        0x10 => "Shift".to_owned(),
        0x11 => "Ctrl".to_owned(),
        0x12 => "Alt".to_owned(),
        0x13 => "Pause".to_owned(),
        0x14 => "CapsLock".to_owned(),
        0x1B => "Esc".to_owned(),
        0x20 => "Space".to_owned(),
        0x21 => "PgUp".to_owned(),
        0x22 => "PgDn".to_owned(),
        0x23 => "End".to_owned(),
        0x24 => "Home".to_owned(),
        0x25 => "Left".to_owned(),
        0x26 => "Up".to_owned(),
        0x27 => "Right".to_owned(),
        0x28 => "Down".to_owned(),
        0x2C => "PrtSc".to_owned(),
        0x2D => "Ins".to_owned(),
        0x2E => "Del".to_owned(),
        0x30..=0x39 | 0x41..=0x5A => u8::try_from(vk)
            .map(|b| (b as char).to_string())
            .unwrap_or_else(|_| format!("0x{vk:02x}")),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x6A => "Num*".to_owned(),
        0x6B => "Num+".to_owned(),
        0x6C => "NumSep".to_owned(),
        0x6D => "Num-".to_owned(),
        0x6E => "Num.".to_owned(),
        0x6F => "Num/".to_owned(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x90 => "NumLock".to_owned(),
        0x91 => "ScrollLock".to_owned(),
        0xBA => ";".to_owned(),
        0xBB => "=".to_owned(),
        0xBC => ",".to_owned(),
        0xBD => "-".to_owned(),
        0xBE => ".".to_owned(),
        0xBF => "/".to_owned(),
        0xC0 => "`".to_owned(),
        0xDB => "[".to_owned(),
        0xDC => "\\".to_owned(),
        0xDD => "]".to_owned(),
        0xDE => "'".to_owned(),
        _ => format!("0x{vk:02x}"),
    }
}

/// Find the companion `.key` file next to a `.d2s` save (`<stem>.key`, or `Custom.key` fallback).
/// Falls back to case-insensitive matching for Linux/Wine filesystems.
#[must_use]
pub fn resolve_key_file_path(d2s_path: &Path) -> Option<PathBuf> {
    let dir = match d2s_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let stem = d2s_path.file_stem();
    if let Some(stem) = stem {
        let mut file_name = stem.to_os_string();
        file_name.push(".key");
        let candidate = dir.join(file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let custom = dir.join("Custom.key");
    if custom.is_file() {
        return Some(custom);
    }

    // Case-insensitive fallback (e.g. `sorc.key` or `custom.key` next to `Sorc.d2s`).
    let target_stem = stem.map(|s| s.to_string_lossy().to_ascii_lowercase());
    let mut custom_match = None;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name() else {
                continue;
            };
            let lower = name.to_string_lossy().to_ascii_lowercase();
            if let Some(ref ts) = target_stem
                && lower == format!("{ts}.key")
            {
                return Some(path);
            }
            if lower == "custom.key" && custom_match.is_none() {
                custom_match = Some(path);
            }
        }
    }
    custom_match
}

fn char_hotkeys(char_data: &D2SStruct) -> &HotkeysAndAppearance {
    match &char_data.header {
        HeaderVariant::V69(h) => &h.hotkeys,
        HeaderVariant::Common(h) => &h.hotkeys,
    }
}

fn format_skill_name(raw_id: u32, resolver: &GameDataResolver) -> String {
    if (raw_id & 0xFFFF) == UNASSIGNED_SKILL {
        return "-".to_owned();
    }
    let skill_id = (raw_id & 0x7FFF) as u16;
    let is_item_granted = (raw_id >> 16) != 0;
    let resolved = resolver.get_skill_name(SkillId(skill_id));
    let base = if resolved.is_empty() {
        format!("Unknown({skill_id})")
    } else {
        resolved.to_owned()
    };
    if is_item_granted {
        format!("{base} [item]")
    } else {
        base
    }
}

/// Format character skill hotkeys and optional `.key` bindings.
///
/// When `summary` is `true`, emits a compact view (assigned skill slots, active I/II skills,
/// and core combat/utility keys). When `summary` is `false`, also lists every bound action in
/// the `.key` file.
#[must_use]
pub fn format_keybindings(
    char_data: &D2SStruct,
    resolver: &GameDataResolver,
    key_file: Option<&KeyBindingsFile>,
    key_source: Option<&str>,
    summary: bool,
) -> String {
    let mut out = String::new();
    let name = char_data.char_name();
    let class_name = resolver.get_localized_class_name(char_data.char_class());
    let level = char_data.char_level();
    let source_label = key_source.unwrap_or("no .key file");

    let _ = writeln!(
        out,
        "=== Keybindings: {name} ({class_name}, Lv {level}) [{source_label}] ==="
    );

    let hotkeys = char_hotkeys(char_data);
    let mut any_skill = false;
    for (idx, &raw) in hotkeys.skill_keys.iter().enumerate() {
        if (raw & 0xFFFF) == UNASSIGNED_SKILL {
            continue;
        }
        any_skill = true;
        let side = if (raw & 0x8000) != 0 { "L" } else { "R" };
        let skill_name = format_skill_name(raw, resolver);
        let key_str = key_file.map_or_else(
            || "?".to_owned(),
            |kf| {
                skill_action_id(idx)
                    .and_then(|id| kf.key_for(id))
                    .unwrap_or_else(|| "unbound".to_owned())
            },
        );
        let _ = writeln!(
            out,
            "  Skill {:2} | {:<11} | ({side}) {skill_name}",
            idx + 1,
            key_str
        );
    }
    if !any_skill {
        let _ = writeln!(out, "  (no skill hotkeys assigned)");
    }

    let _ = writeln!(
        out,
        "  Active I : L={} | R={}",
        format_skill_name(hotkeys.left_skill_1, resolver),
        format_skill_name(hotkeys.right_skill_1, resolver)
    );
    let _ = writeln!(
        out,
        "  Active II: L={} | R={}",
        format_skill_name(hotkeys.left_skill_2, resolver),
        format_skill_name(hotkeys.right_skill_2, resolver)
    );

    let Some(kf) = key_file else {
        return out.trim_end().to_owned();
    };

    if summary {
        const CORE_ACTIONS: &[u32] = &[0x2c, 0x24, 0x25, 0x3b, 0x17, 0x18, 0x19, 0x1a];
        let mut parts = Vec::new();
        for &id in CORE_ACTIONS {
            if let Some(k) = kf.key_for(id) {
                parts.push(format!("{}={k}", action_name(id)));
            }
        }
        if !parts.is_empty() {
            let _ = writeln!(out, "  Core     : {}", parts.join(", "));
        }
    } else {
        let _ = writeln!(out, "\n--- All Bound Actions ---");
        for &action_id in kf.bindings.keys() {
            let Some(key_str) = kf.key_for(action_id) else {
                continue;
            };
            let label = action_name(action_id);
            if label.is_empty() {
                let _ = writeln!(out, "  0x{action_id:02x} ({action_id:2})      : {key_str}");
            } else {
                let _ = writeln!(out, "  {label:<18} (0x{action_id:02x}): {key_str}");
            }
        }
    }

    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_key_bytes(entries: &[(u32, u16, u16)]) -> Vec<u8> {
        let mut out = Vec::with_capacity(2 + entries.len() * 10);
        out.extend_from_slice(&37u16.to_le_bytes());
        for &(action_id, vk, slot) in entries {
            out.extend_from_slice(&action_id.to_le_bytes());
            out.extend_from_slice(&vk.to_le_bytes());
            out.extend_from_slice(&slot.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
        }
        out
    }

    #[test]
    fn parse_key_file_pairs_primary_and_secondary() {
        let bytes = build_key_bytes(&[
            (0x01, 0x09, 1), // Tab
            (0x01, 0x49, 0), // I
            (0x2e, 0x54, 1), // T (Skill 9)
            (0x2e, UNBOUND_VK, 0),
        ]);
        let kf = parse_key_file(&bytes).expect("parse should succeed");
        assert_eq!(kf.header, 37);
        assert_eq!(kf.key_for(0x01).as_deref(), Some("Tab / I"));
        assert_eq!(kf.key_for(0x2e).as_deref(), Some("T"));
        assert_eq!(kf.key_for(0x2f), None);
    }

    #[test]
    fn parse_key_file_rejects_bad_length() {
        assert!(parse_key_file(&[0x25]).is_err());
        assert!(parse_key_file(&[0x25, 0x00, 0x01]).is_err());
    }

    #[test]
    fn format_vk_handles_mouse_and_modifiers() {
        assert_eq!(format_vk(UNBOUND_VK), "-");
        assert_eq!(format_vk(0x54), "T");
        assert_eq!(format_vk(0xBB), "=");
        assert_eq!(format_vk(0x78), "F9");
        assert_eq!(format_vk(0x0100), "Mouse3");
        assert_eq!(format_vk(0x0101), "Mouse4");
        assert_eq!(format_vk(0x0102), "Mouse5");
        assert_eq!(format_vk(0x0103), "WheelUp");
        assert_eq!(format_vk(0x0104), "WheelDown");
        assert_eq!(format_vk(0x2052), "Ctrl+R");
        assert_eq!(format_vk(0x7054), "Shift+Ctrl+Alt+T");
        assert_eq!(format_vk(0x1100), "Shift+Mouse3");
        assert_eq!(format_vk(0x2103), "Ctrl+WheelUp");
        assert_eq!(format_vk(0x8054), "0x8054");
        assert_eq!(format_vk(0x9054), "0x9054");
    }

    #[test]
    fn key_for_deduplicates_identical_primary_and_secondary() {
        let bytes = build_key_bytes(&[(0x0e, 0x51, 1), (0x0e, 0x51, 0)]);
        let kf = parse_key_file(&bytes).expect("parse should succeed");
        assert_eq!(kf.key_for(0x0e).as_deref(), Some("Q"));
    }

    #[test]
    fn format_skill_name_handles_unassigned_sentinels() {
        let data_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let source = crate::loader::FsDataSource::new(&data_dir);
        let ctx = crate::resolver::GameDataContext::load(&source, "enUS").expect("d2r data loads");
        let resolver = ctx.resolver(crate::versions::SaveVersion::D2R_1X);
        assert_eq!(format_skill_name(0xFFFF, &resolver), "-");
        assert_eq!(format_skill_name(u32::MAX, &resolver), "-");
        assert_eq!(format_skill_name(0x0001_0036, &resolver), "Teleport [item]");
        assert_eq!(format_skill_name(0x7FFE, &resolver), "Unknown(32766)");
    }

    #[test]
    fn skill_action_id_maps_all_16_slots() {
        assert_eq!(skill_action_id(0), Some(0x0e));
        assert_eq!(skill_action_id(7), Some(0x15));
        assert_eq!(skill_action_id(8), Some(0x2e));
        assert_eq!(skill_action_id(15), Some(0x35));
        assert_eq!(skill_action_id(16), None);
    }
}
