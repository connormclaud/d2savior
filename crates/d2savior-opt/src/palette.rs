//! Diablo II semantic color palette backed by `anstyle`.
//!
//! The default [`Palette::d2`] palette targets dark terminal backgrounds using
//! 256-color SGR codes. Use [`Palette::plain`] to emit zero escape sequences.

use std::fmt::{self, Write as _};

use anstyle::{Ansi256Color, Effects, Style};
use engine::ItemRarity;

const fn fg256(code: u8) -> Style {
    Style::new().fg_color(Some(anstyle::Color::Ansi256(Ansi256Color(code))))
}

const fn fg256_bold(code: u8) -> Style {
    fg256(code).effects(Effects::BOLD)
}

/// Direction of a numeric stat change for delta coloring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeltaSign {
    Positive,
    Negative,
    Neutral,
}

/// Reusable ANSI styling palette for optimizer reports.
///
/// Use [`Palette::plain`] to emit zero escape sequences (byte-for-byte plain text),
/// or [`Palette::d2`] for muted 256-color Diablo II semantic colors (dark-bg default).
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub enabled: bool,
    pub header: Style,
    pub option_header: Style,
    pub muted: Style,
    pub location: Style,
    pub unique: Style,
    pub runeword: Style,
    pub set: Style,
    pub crafted: Style,
    pub rare: Style,
    pub magic: Style,
    pub normal: Style,
    pub low: Style,
    pub rune: Style,
    pub ethereal: Style,
    pub res_fire: Style,
    pub res_light: Style,
    pub res_cold: Style,
    pub res_poison: Style,
    pub life: Style,
    pub mana: Style,
    pub good: Style,
    pub warn: Style,
    pub bad: Style,
    pub skill: Style,
}

impl Default for Palette {
    fn default() -> Self {
        Self::plain()
    }
}

impl Palette {
    /// Disabled palette where every style renders as empty strings.
    #[must_use]
    pub const fn plain() -> Self {
        let s = Style::new();
        Self {
            enabled: false,
            header: s,
            option_header: s,
            muted: s,
            location: s,
            unique: s,
            runeword: s,
            set: s,
            crafted: s,
            rare: s,
            magic: s,
            normal: s,
            low: s,
            rune: s,
            ethereal: s,
            res_fire: s,
            res_light: s,
            res_cold: s,
            res_poison: s,
            life: s,
            mana: s,
            good: s,
            warn: s,
            bad: s,
            skill: s,
        }
    }

    /// Muted 256-color Diablo II semantic palette designed for dark terminals.
    #[must_use]
    pub const fn d2() -> Self {
        Self {
            enabled: true,
            header: fg256_bold(223),
            option_header: Style::new().effects(Effects::BOLD),
            muted: fg256(245),
            location: fg256(103),
            unique: fg256(180),
            runeword: fg256_bold(180),
            set: fg256(76),
            crafted: fg256(208),
            rare: fg256(227),
            magic: fg256(75),
            normal: Style::new(),
            low: fg256(245),
            rune: fg256(208),
            ethereal: fg256(109),
            res_fire: fg256(203),
            res_light: fg256(220),
            res_cold: fg256(81),
            res_poison: fg256(71),
            life: fg256(203),
            mana: fg256(75),
            good: fg256(76),
            warn: fg256(214),
            bad: fg256_bold(196),
            skill: fg256(117),
        }
    }

    /// Return the palette for `use_color`.
    #[must_use]
    pub const fn for_color(use_color: bool) -> Self {
        if use_color { Self::d2() } else { Self::plain() }
    }

    /// Wrap `text` with `style` and its reset sequence (no-op when disabled).
    #[must_use]
    pub fn paint<'a>(&self, style: Style, text: &'a str) -> Painted<'a> {
        let eff = if self.enabled { style } else { Style::new() };
        Painted { style: eff, text }
    }

    /// Return the style for an item given its rarity and runeword flag.
    #[must_use]
    pub const fn rarity_style(&self, rarity: ItemRarity, is_runeword: bool) -> Style {
        if is_runeword {
            return self.runeword;
        }
        match rarity {
            ItemRarity::Unique => self.unique,
            ItemRarity::Set => self.set,
            ItemRarity::Crafted => self.crafted,
            ItemRarity::Rare => self.rare,
            ItemRarity::Magic => self.magic,
            ItemRarity::Low => self.low,
            ItemRarity::Normal | ItemRarity::High => self.normal,
        }
    }

    /// Format an item name with D2 rarity color, dimming `(Base)` and tinting `(eth)` distinctly.
    #[must_use]
    pub fn item_name(
        &self,
        name: &str,
        rarity: ItemRarity,
        is_runeword: bool,
        is_ethereal: bool,
    ) -> String {
        if !self.enabled {
            return name.to_owned();
        }
        let style = self.rarity_style(rarity, is_runeword);
        let (core, eth_suffix) = if is_ethereal {
            name.strip_suffix(" (eth)")
                .map_or((name, ""), |rest| (rest, " (eth)"))
        } else {
            (name, "")
        };
        let (main, base_suffix) = split_trailing_paren(core);
        let mut out = String::with_capacity(name.len() + 32);
        if !main.is_empty() {
            let _ = write!(out, "{style}{main}{style:#}");
        }
        if !base_suffix.is_empty() {
            let _ = write!(out, "{}{base_suffix}{:#}", self.muted, self.muted);
        }
        if !eth_suffix.is_empty() {
            let _ = write!(out, "{}{eth_suffix}{:#}", self.ethereal, self.ethereal);
        }
        out
    }

    fn res_value_style(&self, base_style: Style, pct: i32) -> Style {
        if pct >= 75 {
            base_style
        } else if pct >= 0 {
            self.warn
        } else {
            self.bad
        }
    }

    /// Format a resistance token like `F:75%(190)` with elemental color and dimmed raw value.
    #[must_use]
    pub fn res_token(&self, label: char, style: Style, pct: i32, raw: i32) -> String {
        if !self.enabled {
            return format!("{label}:{pct}%({raw})");
        }
        let val_style = self.res_value_style(style, pct);
        format!(
            "{style}{label}:{style:#}{val_style}{pct}%{val_style:#}{}({raw}){:#}",
            self.muted, self.muted
        )
    }

    /// Format a compact resistance token like `F:75` with elemental label and threshold coloring.
    #[must_use]
    pub fn res_token_short(&self, label: char, style: Style, pct: i32) -> String {
        if !self.enabled {
            return format!("{label}:{pct}");
        }
        let val_style = self.res_value_style(style, pct);
        format!("{style}{label}:{style:#}{val_style}{pct}{val_style:#}")
    }

    /// Format a location tag like `(Stash Tab 3)` in location style.
    #[must_use]
    pub fn loc_parens(&self, loc: &str) -> String {
        if !self.enabled {
            return format!("({loc})");
        }
        format!("{}({loc}){:#}", self.location, self.location)
    }

    /// Format a bracketed location tag like `[Stash Tab 5]` in location style.
    #[must_use]
    pub fn loc_brackets(&self, loc: &str) -> String {
        if !self.enabled {
            return format!("[{loc}]");
        }
        format!("{}[{loc}]{:#}", self.location, self.location)
    }

    /// Format a delta segment according to [`DeltaSign`].
    #[must_use]
    pub fn signed_delta<'a>(&self, text: &'a str, sign: DeltaSign) -> Painted<'a> {
        let style = match sign {
            DeltaSign::Positive => self.good,
            DeltaSign::Negative => self.bad,
            DeltaSign::Neutral => self.muted,
        };
        self.paint(style, text)
    }
}

/// A borrowed string paired with an [`anstyle::Style`] for allocation-free `Display` rendering.
pub struct Painted<'a> {
    style: Style,
    text: &'a str,
}

impl fmt::Display for Painted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}{:#}", self.style, self.text, self.style)
    }
}

fn split_trailing_paren(name: &str) -> (&str, &str) {
    if name.ends_with(')')
        && let Some(idx) = name.rfind(" (")
    {
        (&name[..idx], &name[idx..])
    } else {
        (name, "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_and_disabled_palette_emit_zero_escape_codes() {
        for p in [
            Palette::plain(),
            Palette {
                enabled: false,
                ..Palette::d2()
            },
        ] {
            assert!(!p.enabled);
            let samples = [
                p.item_name(
                    "Suicide Branch (Burnt Wand)",
                    ItemRarity::Unique,
                    false,
                    false,
                ),
                p.item_name("Spirit (Monarch)", ItemRarity::Normal, true, false),
                p.item_name(
                    "Andariel's Visage (Demonhead) (eth)",
                    ItemRarity::Unique,
                    false,
                    true,
                ),
                p.res_token('F', p.res_fire, 75, 190),
                p.res_token('F', p.res_fire, -10, 90),
                p.res_token_short('P', p.res_poison, 63),
                p.loc_parens("Stash Tab 3"),
                p.loc_brackets("Stash Tab 5"),
                format!("{}", p.signed_delta("+10", DeltaSign::Positive)),
                format!("{}", p.signed_delta("-10", DeltaSign::Negative)),
                format!("{}", p.paint(p.header, "=== Test ===")),
            ];
            for s in samples {
                assert!(!s.contains('\x1b'), "unexpected ESC in plain output: {s:?}");
            }
        }
    }

    #[test]
    fn for_color_toggles_enabled() {
        assert!(!Palette::for_color(false).enabled);
        assert!(Palette::for_color(true).enabled);
    }

    #[test]
    fn d2_palette_colors_are_distinct_where_semantics_differ() {
        let p = Palette::d2();
        assert_ne!(p.res_fire, p.bad);
        assert_ne!(p.res_light, p.rare);
        assert_ne!(p.res_light, p.warn);
        assert_ne!(p.res_poison, p.set);
        assert_ne!(p.header, p.runeword);
        assert_ne!(p.ethereal, p.low);
        assert_ne!(p.ethereal, p.muted);
        assert_ne!(p.location, p.muted);
        assert_ne!(p.location, p.ethereal);
        assert_ne!(p.location, p.magic);
    }

    #[test]
    fn d2_palette_colors_rarities_and_handles_edge_cases() {
        let p = Palette::d2();
        assert_eq!(p.item_name("", ItemRarity::Unique, false, false), "");
        assert_eq!(
            p.item_name(" (eth)", ItemRarity::Unique, false, true),
            format!("{} (eth){:#}", p.ethereal, p.ethereal)
        );
        assert_eq!(
            p.item_name(" (Foo)", ItemRarity::Unique, false, false),
            format!("{} (Foo){:#}", p.muted, p.muted)
        );
        assert!(
            !p.item_name("Crystal Sword", ItemRarity::Normal, false, false)
                .contains('\x1b')
        );
        assert!(
            !p.item_name("Superior Monarch", ItemRarity::High, false, false)
                .contains('\x1b')
        );

        let rw = p.item_name("Spirit (Monarch)", ItemRarity::Rare, true, false);
        assert!(rw.contains(&format!("{}Spirit{:#}", p.runeword, p.runeword)));
        assert!(rw.contains(&format!("{} (Monarch){:#}", p.muted, p.muted)));

        let eth = p.item_name(
            "Andariel's Visage (Demonhead) (eth)",
            ItemRarity::Unique,
            false,
            true,
        );
        assert!(eth.contains(&format!("{}Andariel's Visage{:#}", p.unique, p.unique)));
        assert!(eth.contains(&format!("{} (Demonhead){:#}", p.muted, p.muted)));
        assert!(eth.contains(&format!("{} (eth){:#}", p.ethereal, p.ethereal)));

        let crafted = p.item_name(
            "Bitter Necklace (Crafted Amulet)",
            ItemRarity::Crafted,
            false,
            false,
        );
        assert!(crafted.contains(&format!("{}Bitter Necklace{:#}", p.crafted, p.crafted)));

        let set_item = p.item_name(
            "Aldur's Advance (Battle Boots)",
            ItemRarity::Set,
            false,
            false,
        );
        assert!(set_item.contains(&format!("{}Aldur's Advance{:#}", p.set, p.set)));

        let rare = p.item_name("Beast Gyre (Rare Ring)", ItemRarity::Rare, false, false);
        assert!(rare.contains(&format!("{}Beast Gyre{:#}", p.rare, p.rare)));

        let low = p.item_name("Cracked Sash", ItemRarity::Low, false, false);
        assert!(low.contains(&format!("{}Cracked Sash{:#}", p.low, p.low)));

        let charm = p.item_name(
            "Shimmering Small Charm of Inertia",
            ItemRarity::Magic,
            false,
            false,
        );
        assert!(charm.contains(&format!(
            "{}Shimmering Small Charm of Inertia{:#}",
            p.magic, p.magic
        )));
    }

    #[test]
    fn res_token_thresholds_match_hell_cap() {
        let p = Palette::d2();
        let neg = p.res_token('F', p.res_fire, -10, 90);
        assert!(neg.contains(&format!("{}-10%{:#}", p.bad, p.bad)));

        let zero = p.res_token('L', p.res_light, 0, 100);
        assert!(zero.contains(&format!("{}0%{:#}", p.warn, p.warn)));

        let sub = p.res_token('C', p.res_cold, 74, 174);
        assert!(sub.contains(&format!("{}74%{:#}", p.warn, p.warn)));

        let cap = p.res_token('F', p.res_fire, 75, 190);
        assert!(cap.contains(&format!("{}75%{:#}", p.res_fire, p.res_fire)));

        let over = p.res_token('L', p.res_light, 90, 220);
        assert!(over.contains(&format!("{}90%{:#}", p.res_light, p.res_light)));

        let short_low = p.res_token_short('P', p.res_poison, 63);
        assert!(short_low.contains(&format!("{}63{:#}", p.warn, p.warn)));
        let short_neg = p.res_token_short('F', p.res_fire, -5);
        assert!(short_neg.contains(&format!("{}-5{:#}", p.bad, p.bad)));
        let short_cap = p.res_token_short('F', p.res_fire, 75);
        assert!(short_cap.contains(&format!("{}75{:#}", p.res_fire, p.res_fire)));
    }
}
