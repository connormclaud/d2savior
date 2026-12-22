//! Diablo II semantic color palette backed by `anstyle`.

use std::fmt;

use anstyle::{Ansi256Color, Effects, Style};
use engine::ItemRarity;

const fn fg256(code: u8) -> Style {
    Style::new().fg_color(Some(anstyle::Color::Ansi256(Ansi256Color(code))))
}

const fn fg256_bold(code: u8) -> Style {
    fg256(code).effects(Effects::BOLD)
}

/// Reusable ANSI styling palette for optimizer reports.
///
/// Use [`Palette::plain`] to emit zero escape sequences (byte-for-byte plain text),
/// or [`Palette::d2`] for muted 256-color Diablo II semantic colors.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub enabled: bool,
    pub header: Style,
    pub option_header: Style,
    pub muted: Style,
    pub unique: Style,
    pub runeword: Style,
    pub set: Style,
    pub crafted: Style,
    pub rare: Style,
    pub magic: Style,
    pub normal: Style,
    pub low: Style,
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
            unique: s,
            runeword: s,
            set: s,
            crafted: s,
            rare: s,
            magic: s,
            normal: s,
            low: s,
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

    /// Muted 256-color Diablo II semantic palette designed for readability.
    #[must_use]
    pub const fn d2() -> Self {
        Self {
            enabled: true,
            header: fg256_bold(180),
            option_header: Style::new().effects(Effects::BOLD),
            muted: fg256(245),
            unique: fg256(180),
            runeword: fg256_bold(180),
            set: fg256(76),
            crafted: fg256(208),
            rare: fg256(227),
            magic: fg256(75),
            normal: Style::new(),
            low: fg256(245),
            res_fire: fg256(203),
            res_light: fg256(226),
            res_cold: fg256(81),
            res_poison: fg256(77),
            life: fg256(203),
            mana: fg256(75),
            good: fg256(76),
            warn: fg256(220),
            bad: fg256(203),
            skill: fg256(117),
        }
    }

    /// Return the palette for `use_color`.
    #[must_use]
    pub const fn for_color(use_color: bool) -> Self {
        if use_color { Self::d2() } else { Self::plain() }
    }

    /// Wrap `text` with `style` and its reset sequence.
    #[must_use]
    pub fn paint<'a>(&self, style: Style, text: &'a str) -> Painted<'a> {
        Painted { style, text }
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

    /// Format an item name with D2 rarity color, dimming any trailing `(Base)` and `(eth)` tags.
    #[must_use]
    pub fn item_name(
        &self,
        name: &str,
        rarity: ItemRarity,
        is_runeword: bool,
        is_ethereal: bool,
    ) -> String {
        let style = self.rarity_style(rarity, is_runeword);
        if !self.enabled {
            return name.to_owned();
        }
        let (core, eth_suffix) = if is_ethereal {
            name.strip_suffix(" (eth)")
                .map_or((name, ""), |rest| (rest, " (eth)"))
        } else {
            (name, "")
        };
        let (main, base_suffix) = split_trailing_paren(core);
        let mut out = format!("{style}{main}{style:#}");
        if !base_suffix.is_empty() {
            out.push_str(&format!("{}{base_suffix}{:#}", self.muted, self.muted));
        }
        if !eth_suffix.is_empty() {
            out.push_str(&format!("{}{eth_suffix}{:#}", self.muted, self.muted));
        }
        out
    }

    /// Format a resistance token like `F:75%(190)` with elemental color and dimmed raw value.
    #[must_use]
    pub fn res_token(&self, label: char, style: Style, pct: i32, raw: i32) -> String {
        if !self.enabled {
            return format!("{label}:{pct}%({raw})");
        }
        let val_style = if pct >= 75 {
            style
        } else if pct >= 0 {
            self.warn
        } else {
            self.bad
        };
        format!(
            "{style}{label}:{style:#}{val_style}{pct}%{val_style:#}{}({raw}){:#}",
            self.muted, self.muted
        )
    }

    /// Format a location tag like `(Stash Tab 3)` or `[Stash Tab 5]` in muted style.
    #[must_use]
    pub fn loc_parens(&self, loc: &str) -> String {
        if !self.enabled {
            return format!("({loc})");
        }
        format!("{}({loc}){:#}", self.muted, self.muted)
    }

    /// Format a bracketed location tag like `[Stash Tab 5]` in muted style.
    #[must_use]
    pub fn loc_brackets(&self, loc: &str) -> String {
        if !self.enabled {
            return format!("[{loc}]");
        }
        format!("{}[{loc}]{:#}", self.muted, self.muted)
    }

    /// Format a signed numeric delta (green if positive, red if negative, muted if zero).
    #[must_use]
    pub fn signed_delta(&self, text: &str, positive: bool, negative: bool) -> String {
        let style = if positive {
            self.good
        } else if negative {
            self.bad
        } else {
            self.muted
        };
        format!("{style}{text}{style:#}")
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
    fn plain_palette_emits_zero_escape_codes() {
        let p = Palette::plain();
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
            p.loc_parens("Stash Tab 3"),
            p.loc_brackets("Stash Tab 5"),
            p.signed_delta("+10", true, false),
            format!("{}", p.paint(p.header, "=== Test ===")),
        ];
        for s in samples {
            assert!(!s.contains('\x1b'), "unexpected ESC in plain output: {s:?}");
        }
    }

    #[test]
    fn d2_palette_colors_rarities_and_dims_base_and_eth() {
        let p = Palette::d2();
        let rw = p.item_name("Spirit (Monarch)", ItemRarity::Normal, true, false);
        assert!(rw.contains('\x1b'));
        assert!(rw.contains("Spirit"));
        assert!(rw.contains(" (Monarch)"));
        assert!(rw.contains(&format!("{} (Monarch){:#}", p.muted, p.muted)));

        let eth = p.item_name(
            "Andariel's Visage (Demonhead) (eth)",
            ItemRarity::Unique,
            false,
            true,
        );
        assert!(eth.contains(&format!("{}Andariel's Visage{:#}", p.unique, p.unique)));
        assert!(eth.contains(&format!("{} (Demonhead){:#}", p.muted, p.muted)));
        assert!(eth.contains(&format!("{} (eth){:#}", p.muted, p.muted)));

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

        let res_ok = p.res_token('F', p.res_fire, 75, 190);
        assert!(res_ok.contains(&format!("{}75%{:#}", p.res_fire, p.res_fire)));
        assert!(res_ok.contains(&format!("{}(190){:#}", p.muted, p.muted)));

        let res_low = p.res_token('P', p.res_poison, 19, 119);
        assert!(res_low.contains(&format!("{}19%{:#}", p.warn, p.warn)));
    }
}
