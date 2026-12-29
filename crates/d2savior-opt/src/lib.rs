//! Build optimizer orchestration, item extraction, presets, socket evaluation, and reporting.

pub use engine::gear_flag;

pub mod common;
pub mod craft_affixes;
pub mod craft_eval;
pub mod craft_recipes;
pub mod craft_report;
pub mod cube;
pub mod extract;
pub mod extract_props;
pub mod leveling_probe;
pub mod merc;
pub mod monsters;
pub mod paladin;
pub mod palette;
pub mod pool;
pub mod presets;
pub mod profiles;
pub mod report;
pub mod respec;
pub(crate) mod search_strategy;
pub mod skill_tables;
pub mod socket_candidates;
pub mod socket_eval;
pub mod socket_report;
pub mod socket_variants;
pub mod sorc;
pub mod uber_mc;
