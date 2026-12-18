//! Horadric Cube gem and rune upgrade helpers shared by socket and craft optimizers.

use std::collections::HashMap;

use d2savior_core::resolver::GameDataResolver;

/// Gem quality tiers from lowest (Chipped) to highest (Perfect).
pub const GEM_TIER_COUNT: usize = 5;

/// Gem families supported by Horadric Cube 3:1 upgrades.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GemFamily {
    Amethyst,
    Topaz,
    Sapphire,
    Emerald,
    Ruby,
    Diamond,
    Skull,
}

impl GemFamily {
    /// Lowercase D2R item codes ordered `[chipped, flawed, normal, flawless, perfect]`.
    #[must_use]
    pub const fn tier_codes(self) -> [&'static str; GEM_TIER_COUNT] {
        match self {
            Self::Amethyst => ["gcv", "gfv", "gsv", "gzv", "gpv"],
            Self::Topaz => ["gcy", "gfy", "gsy", "gly", "gpy"],
            Self::Sapphire => ["gcb", "gfb", "gsb", "glb", "gpb"],
            Self::Emerald => ["gcg", "gfg", "gsg", "glg", "gpg"],
            Self::Ruby => ["gcr", "gfr", "gsr", "glr", "gpr"],
            Self::Diamond => ["gcw", "gfw", "gsw", "glw", "gpw"],
            Self::Skull => ["skc", "skf", "sku", "skl", "skz"],
        }
    }

    /// Resolve a lowercase gem code to `(family, tier_index)`.
    #[must_use]
    pub fn from_code(code: &str) -> Option<(Self, usize)> {
        let families = [
            Self::Amethyst,
            Self::Topaz,
            Self::Sapphire,
            Self::Emerald,
            Self::Ruby,
            Self::Diamond,
            Self::Skull,
        ];
        for family in families {
            let tiers = family.tier_codes();
            if let Some(idx) = tiers.iter().position(|&c| c.eq_ignore_ascii_case(code)) {
                return Some((family, idx));
            }
        }
        None
    }
}

/// Compute how many gems of `target_code` are obtainable by cubing lower tiers 3:1.
#[must_use]
pub fn cube_up_gem_count(gem_counts: &HashMap<String, usize>, target_code: &str) -> usize {
    let Some((family, target_tier)) = GemFamily::from_code(target_code) else {
        return gem_counts.get(target_code).copied().unwrap_or(0);
    };
    let tiers = family.tier_codes();
    let mut carry = 0usize;
    for tier in tiers.iter().take(target_tier) {
        let owned = gem_counts.get(*tier).copied().unwrap_or(0);
        carry = (carry + owned) / 3;
    }
    carry + gem_counts.get(tiers[target_tier]).copied().unwrap_or(0)
}

/// Consume one gem of `target_code` from `gem_counts`, cubing lower tiers 3:1 on demand.
///
/// Fast-paths direct decrement and snapshots only the 5 tiers of the matching [`GemFamily`].
/// Returns `true` if the gem was available (directly or via cubing), `false` otherwise.
/// On failure, `gem_counts` is left unchanged.
pub fn consume_gem(gem_counts: &mut HashMap<String, usize>, target_code: &str) -> bool {
    if let Some(cnt) = gem_counts.get_mut(target_code)
        && *cnt > 0
    {
        *cnt -= 1;
        return true;
    }
    let Some((family, target_tier)) = GemFamily::from_code(target_code) else {
        return false;
    };
    let tiers = family.tier_codes();
    let mut counts: [usize; GEM_TIER_COUNT] =
        std::array::from_fn(|i| gem_counts.get(tiers[i]).copied().unwrap_or(0));
    if consume_gem_tier(&mut counts, target_tier) {
        for (i, &code) in tiers.iter().enumerate() {
            if let Some(entry) = gem_counts.get_mut(code) {
                *entry = counts[i];
            }
        }
        true
    } else {
        false
    }
}

fn consume_gem_tier(counts: &mut [usize; GEM_TIER_COUNT], tier: usize) -> bool {
    if counts[tier] > 0 {
        counts[tier] -= 1;
        return true;
    }
    if tier == 0 {
        return false;
    }
    for _ in 0..3 {
        if !consume_gem_tier(counts, tier - 1) {
            return false;
        }
    }
    true
}

/// A single Horadric Cube rune upgrade recipe (`input_code` × `input_count` [+ `gem_code`] → `output_code`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuneUpgradeRecipe {
    pub input_code: &'static str,
    pub output_code: &'static str,
    pub input_count: usize,
    pub gem_code: Option<&'static str>,
}

/// D2R Horadric Cube rune upgrade recipes from El (`r01`) through Zod (`r33`).
pub const RUNE_UPGRADE_RECIPES: [RuneUpgradeRecipe; 32] = [
    RuneUpgradeRecipe {
        input_code: "r01",
        output_code: "r02",
        input_count: 3,
        gem_code: None,
    },
    RuneUpgradeRecipe {
        input_code: "r02",
        output_code: "r03",
        input_count: 3,
        gem_code: None,
    },
    RuneUpgradeRecipe {
        input_code: "r03",
        output_code: "r04",
        input_count: 3,
        gem_code: None,
    },
    RuneUpgradeRecipe {
        input_code: "r04",
        output_code: "r05",
        input_count: 3,
        gem_code: None,
    },
    RuneUpgradeRecipe {
        input_code: "r05",
        output_code: "r06",
        input_count: 3,
        gem_code: None,
    },
    RuneUpgradeRecipe {
        input_code: "r06",
        output_code: "r07",
        input_count: 3,
        gem_code: None,
    },
    RuneUpgradeRecipe {
        input_code: "r07",
        output_code: "r08",
        input_count: 3,
        gem_code: None,
    },
    RuneUpgradeRecipe {
        input_code: "r08",
        output_code: "r09",
        input_count: 3,
        gem_code: None,
    },
    RuneUpgradeRecipe {
        input_code: "r09",
        output_code: "r10",
        input_count: 3,
        gem_code: None,
    },
    RuneUpgradeRecipe {
        input_code: "r10",
        output_code: "r11",
        input_count: 3,
        gem_code: Some("gcy"),
    },
    RuneUpgradeRecipe {
        input_code: "r11",
        output_code: "r12",
        input_count: 3,
        gem_code: Some("gcv"),
    },
    RuneUpgradeRecipe {
        input_code: "r12",
        output_code: "r13",
        input_count: 3,
        gem_code: Some("gcb"),
    },
    RuneUpgradeRecipe {
        input_code: "r13",
        output_code: "r14",
        input_count: 3,
        gem_code: Some("gcr"),
    },
    RuneUpgradeRecipe {
        input_code: "r14",
        output_code: "r15",
        input_count: 3,
        gem_code: Some("gcg"),
    },
    RuneUpgradeRecipe {
        input_code: "r15",
        output_code: "r16",
        input_count: 3,
        gem_code: Some("gcw"),
    },
    RuneUpgradeRecipe {
        input_code: "r16",
        output_code: "r17",
        input_count: 3,
        gem_code: Some("gfy"),
    },
    RuneUpgradeRecipe {
        input_code: "r17",
        output_code: "r18",
        input_count: 3,
        gem_code: Some("gfv"),
    },
    RuneUpgradeRecipe {
        input_code: "r18",
        output_code: "r19",
        input_count: 3,
        gem_code: Some("gfb"),
    },
    RuneUpgradeRecipe {
        input_code: "r19",
        output_code: "r20",
        input_count: 3,
        gem_code: Some("gfr"),
    },
    RuneUpgradeRecipe {
        input_code: "r20",
        output_code: "r21",
        input_count: 3,
        gem_code: Some("gfg"),
    },
    RuneUpgradeRecipe {
        input_code: "r21",
        output_code: "r22",
        input_count: 2,
        gem_code: Some("gfw"),
    },
    RuneUpgradeRecipe {
        input_code: "r22",
        output_code: "r23",
        input_count: 2,
        gem_code: Some("gsy"),
    },
    RuneUpgradeRecipe {
        input_code: "r23",
        output_code: "r24",
        input_count: 2,
        gem_code: Some("gsv"),
    },
    RuneUpgradeRecipe {
        input_code: "r24",
        output_code: "r25",
        input_count: 2,
        gem_code: Some("gsb"),
    },
    RuneUpgradeRecipe {
        input_code: "r25",
        output_code: "r26",
        input_count: 2,
        gem_code: Some("gsr"),
    },
    RuneUpgradeRecipe {
        input_code: "r26",
        output_code: "r27",
        input_count: 2,
        gem_code: Some("gsg"),
    },
    RuneUpgradeRecipe {
        input_code: "r27",
        output_code: "r28",
        input_count: 2,
        gem_code: Some("gsw"),
    },
    RuneUpgradeRecipe {
        input_code: "r28",
        output_code: "r29",
        input_count: 2,
        gem_code: Some("gly"),
    },
    RuneUpgradeRecipe {
        input_code: "r29",
        output_code: "r30",
        input_count: 2,
        gem_code: Some("gzv"),
    },
    RuneUpgradeRecipe {
        input_code: "r30",
        output_code: "r31",
        input_count: 2,
        gem_code: Some("glb"),
    },
    RuneUpgradeRecipe {
        input_code: "r31",
        output_code: "r32",
        input_count: 2,
        gem_code: Some("glr"),
    },
    RuneUpgradeRecipe {
        input_code: "r32",
        output_code: "r33",
        input_count: 2,
        gem_code: Some("glg"),
    },
];

fn rune_index(code: &str) -> Option<usize> {
    let bytes = code.as_bytes();
    if bytes.len() == 3
        && bytes[0].eq_ignore_ascii_case(&b'r')
        && bytes[1].is_ascii_digit()
        && bytes[2].is_ascii_digit()
    {
        let num = code[1..].parse::<usize>().ok()?;
        if (1..=33).contains(&num) {
            return Some(num - 1);
        }
    }
    None
}

/// Aggregated cube step for display (`crafts * input_code -> crafts * output_code`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuneCubeStep {
    pub input_code: &'static str,
    pub output_code: &'static str,
    pub input_total: usize,
    pub crafts: usize,
}

/// Result of attempting to satisfy a runeword's rune requirements via Horadric Cube upgrades.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuneCubePlan {
    pub steps: Vec<RuneCubeStep>,
}

impl RuneCubePlan {
    /// Format the cube plan concisely in ascending rune order (e.g. `"6 Um->3 Mal, ..., 2 Ber->1 Jah"`).
    #[must_use]
    pub fn format(&self, resolver: &GameDataResolver<'_>) -> String {
        self.steps
            .iter()
            .map(|s| {
                let in_name = resolver.get_localized_rune_short_name(s.input_code);
                let out_name = resolver.get_localized_rune_short_name(s.output_code);
                format!("{} {in_name}->{} {out_name}", s.input_total, s.crafts)
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Plan Horadric Cube rune upgrades to satisfy `required_runes` (as `(code, needed)` pairs).
///
/// Directly owned required runes are reserved first; remaining deficits are synthesized
/// highest-to-lowest by cubing lower runes (and required gems, cubing lower gem tiers 3:1
/// if needed). Returns `Some` with empty `steps` when all required runes are already directly
/// owned, or `None` if the runeword cannot be satisfied.
#[must_use]
pub fn plan_runeword_cube_up(
    required_runes: &[(&str, usize)],
    rune_counts: &HashMap<String, usize>,
    gem_counts: &HashMap<String, usize>,
) -> Option<RuneCubePlan> {
    let mut runes = rune_counts.clone();
    let mut gems = gem_counts.clone();
    let mut deficits: Vec<(usize, usize)> = Vec::new();

    // Reserve directly-owned copies first so lower requirements are never consumed prematurely.
    for &(code, needed) in required_runes {
        let have = runes.get(code).copied().unwrap_or(0);
        let used = have.min(needed);
        if used > 0 {
            *runes.get_mut(code)? -= used;
        }
        if needed > used {
            let idx = rune_index(code)?;
            deficits.push((idx, needed - used));
        }
    }

    if deficits.is_empty() {
        return Some(RuneCubePlan { steps: Vec::new() });
    }

    // Satisfy highest-tier deficits first.
    deficits.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut craft_counts = [0usize; 32];

    for (idx, count) in deficits {
        for _ in 0..count {
            if !synthesize_rune(idx, &mut runes, &mut gems, &mut craft_counts) {
                return None;
            }
        }
    }

    let steps = craft_counts
        .iter()
        .enumerate()
        .filter(|&(_, &c)| c > 0)
        .map(|(recipe_idx, &crafts)| {
            let recipe = RUNE_UPGRADE_RECIPES[recipe_idx];
            RuneCubeStep {
                input_code: recipe.input_code,
                output_code: recipe.output_code,
                input_total: crafts * recipe.input_count,
                crafts,
            }
        })
        .collect();

    Some(RuneCubePlan { steps })
}

/// Recursively synthesize one rune at `target_idx`.
///
/// Invariant: not transactional — may leave partial mutations in `runes`, `gems`, and
/// `craft_counts` when returning `false`. Callers must work on cloned scratch state and
/// abort on the first `false`.
fn synthesize_rune(
    target_idx: usize,
    runes: &mut HashMap<String, usize>,
    gems: &mut HashMap<String, usize>,
    craft_counts: &mut [usize; 32],
) -> bool {
    if target_idx == 0 {
        return false;
    }
    let recipe_idx = target_idx - 1;
    let recipe = RUNE_UPGRADE_RECIPES[recipe_idx];

    for _ in 0..recipe.input_count {
        if let Some(cnt) = runes.get_mut(recipe.input_code)
            && *cnt > 0
        {
            *cnt -= 1;
        } else if !synthesize_rune(recipe_idx, runes, gems, craft_counts) {
            return false;
        }
    }

    if let Some(gem_code) = recipe.gem_code
        && !consume_gem(gems, gem_code)
    {
        return false;
    }

    craft_counts[recipe_idx] += 1;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cube_up_gem_count_rolls_lower_tiers_3_to_1() {
        let mut gems = HashMap::new();
        gems.insert("gcv".to_owned(), 9); // 9 chipped -> 3 flawed
        gems.insert("gfv".to_owned(), 3); // +3 = 6 flawed -> 2 normal
        gems.insert("gsv".to_owned(), 1); // +1 = 3 normal -> 1 flawless
        gems.insert("gzv".to_owned(), 2); // +2 = 3 flawless -> 1 perfect
        gems.insert("gpv".to_owned(), 1); // +1 = 2 perfect

        assert_eq!(cube_up_gem_count(&gems, "gpv"), 2);
        assert_eq!(cube_up_gem_count(&gems, "gzv"), 3);
        assert_eq!(cube_up_gem_count(&gems, "gpb"), 0);
    }

    #[test]
    fn plan_enigma_cubes_from_mid_runes_and_gems() {
        let mut runes = HashMap::new();
        runes.insert("r30".to_owned(), 1); // Ber
        runes.insert("r29".to_owned(), 3); // Sur
        runes.insert("r28".to_owned(), 1); // Lo
        runes.insert("r27".to_owned(), 1); // Ohm
        runes.insert("r25".to_owned(), 3); // Gul
        runes.insert("r23".to_owned(), 3); // Mal
        runes.insert("r22".to_owned(), 6); // Um
        runes.insert("r21".to_owned(), 4); // Pul
        runes.insert("r06".to_owned(), 31); // Ith

        let mut gems = HashMap::new();
        gems.insert("gsy".to_owned(), 3); // Topaz
        gems.insert("gsv".to_owned(), 3); // Amethyst
        gems.insert("gsb".to_owned(), 1); // Sapphire
        gems.insert("gsr".to_owned(), 2); // Ruby
        gems.insert("gsg".to_owned(), 1); // Emerald
        gems.insert("gsw".to_owned(), 1); // Diamond
        gems.insert("gly".to_owned(), 1); // Flawless Topaz
        gems.insert("gzv".to_owned(), 2); // Flawless Amethyst
        gems.insert("glb".to_owned(), 1); // Flawless Sapphire

        let plan = plan_runeword_cube_up(&[("r31", 1), ("r06", 1), ("r30", 1)], &runes, &gems)
            .expect("should cube Enigma");
        assert_eq!(plan.steps.len(), 9);
        assert_eq!(plan.steps[0].input_code, "r22"); // 2 Um -> 1 Mal (minimal, leaves 4 Um)
        assert_eq!(plan.steps[0].input_total, 2);
        assert_eq!(plan.steps[0].crafts, 1);
        assert_eq!(plan.steps.last().unwrap().output_code, "r31");
        assert_eq!(plan.steps.last().unwrap().crafts, 1);
    }

    #[test]
    fn plan_enigma_fails_when_required_gem_missing() {
        let mut runes = HashMap::new();
        runes.insert("r30".to_owned(), 3); // 3 Ber -> 1 Jah + 1 Ber
        runes.insert("r06".to_owned(), 1); // Ith

        let gems = HashMap::new(); // missing Flawless Sapphire (glb)
        assert!(
            plan_runeword_cube_up(&[("r31", 1), ("r06", 1), ("r30", 1)], &runes, &gems).is_none()
        );
    }

    #[test]
    fn plan_reserves_direct_runes_regardless_of_order() {
        let mut runes = HashMap::new();
        runes.insert("r21".to_owned(), 2); // 2 Pul
        runes.insert("r20".to_owned(), 3); // 3 Lem
        let mut gems = HashMap::new();
        gems.insert("gfg".to_owned(), 1); // Flawed Emerald (3 Lem -> 1 Pul)
        gems.insert("gfw".to_owned(), 1); // Flawed Diamond (2 Pul -> 1 Um)

        // Need Pul + Um: direct Pul must be reserved so Lem->Pul->Um uses the remaining 1 Pul.
        let p1 = plan_runeword_cube_up(&[("r21", 1), ("r22", 1)], &runes, &gems)
            .expect("Pul then Um should succeed");
        let p2 = plan_runeword_cube_up(&[("r22", 1), ("r21", 1)], &runes, &gems)
            .expect("Um then Pul should succeed");
        assert_eq!(p1, p2);
        assert_eq!(p1.steps.len(), 2);
    }

    #[test]
    fn consume_gem_cubes_multi_tier_and_rolls_back_on_failure() {
        let mut gems = HashMap::new();
        gems.insert("gsb".to_owned(), 2);
        gems.insert("gfb".to_owned(), 2);
        assert!(!consume_gem(&mut gems, "glb"));
        assert_eq!(gems.get("gsb").copied(), Some(2));
        assert_eq!(gems.get("gfb").copied(), Some(2));

        gems.insert("gfb".to_owned(), 3); // 3 flawed -> 1 normal, +2 = 3 normal -> 1 flawless
        assert!(consume_gem(&mut gems, "glb"));
        assert_eq!(gems.get("gsb").copied(), Some(0));
        assert_eq!(gems.get("gfb").copied(), Some(0));
    }

    #[test]
    fn edge_cases_r01_r09_r10_and_rune_index() {
        let empty_gems = HashMap::new();
        assert!(plan_runeword_cube_up(&[("r01", 1)], &HashMap::new(), &empty_gems).is_none());

        let mut runes = HashMap::new();
        runes.insert("r09".to_owned(), 3); // 3 Ort -> 1 Thul (no gem)
        let ort_plan = plan_runeword_cube_up(&[("r10", 1)], &runes, &empty_gems)
            .expect("r09 -> r10 needs no gem");
        assert_eq!(ort_plan.steps.len(), 1);

        let mut thul = HashMap::new();
        thul.insert("r10".to_owned(), 3); // 3 Thul -> 1 Amn (needs Chipped Topaz gcy)
        assert!(plan_runeword_cube_up(&[("r11", 1)], &thul, &empty_gems).is_none());
        let mut gcy = HashMap::new();
        gcy.insert("gcy".to_owned(), 1);
        assert!(plan_runeword_cube_up(&[("r11", 1)], &thul, &gcy).is_some());

        assert_eq!(rune_index("r+1"), None);
        assert_eq!(rune_index("r01"), Some(0));
        assert_eq!(rune_index("r33"), Some(32));
        assert_eq!(cube_up_gem_count(&empty_gems, "unknown"), 0);
        assert_eq!(
            plan_runeword_cube_up(&[("r10", 1)], &thul, &empty_gems)
                .expect("already owned")
                .steps,
            Vec::new()
        );
    }
}
