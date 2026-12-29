//! Magical item property list data structures and bitstream codec.

use crate::enums::StatId;
use crate::ibitstream::{BitStreamError, IBitStream};
use crate::models::{PropertyField, VersionData};
use crate::obitstream::OBitStream;
use crate::versions::SaveVersion;

/// 9-bit sentinel marking the end of a property list in the bitstream.
pub const PROPERTY_LIST_END_FLAG: u16 = 0x1FF;

/// A single decoded raw magical property entry on an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawProperty {
    pub stat_id: StatId,
    pub layer: u32,
    pub value: i64,
}

/// A property decoded into its display value and unpacked parameter list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedProperty {
    pub stat_id: StatId,
    pub value: i64,
    pub params: Vec<i64>,
}

/// Return any follower stat IDs that are serialized immediately after `leader` without their own
/// 9-bit stat ID header in D2R (`ItemStatCost`) mode.
#[must_use]
pub const fn paired_followers(leader: StatId) -> &'static [StatId] {
    match leader {
        StatId::MAX_DAMAGE_PERCENT => &[StatId::MIN_DAMAGE_PERCENT],
        StatId::FIRE_MIN_DAM => &[StatId::FIRE_MAX_DAM],
        StatId::LIGHT_MIN_DAM => &[StatId::LIGHT_MAX_DAM],
        StatId::MAGIC_MIN_DAM => &[StatId::MAGIC_MAX_DAM],
        StatId::COLD_MIN_DAM => &[StatId::COLD_MAX_DAM, StatId::COLD_LENGTH],
        StatId::POISON_MIN_DAM => &[StatId::POISON_MAX_DAM, StatId::POISON_LENGTH],
        _ => &[],
    }
}

/// Return `true` if `stat_id` is a paired follower serialized implicitly after its leader stat.
#[must_use]
pub const fn is_paired_follower(stat_id: StatId) -> bool {
    matches!(
        stat_id,
        StatId::MIN_DAMAGE_PERCENT
            | StatId::FIRE_MAX_DAM
            | StatId::LIGHT_MAX_DAM
            | StatId::MAGIC_MAX_DAM
            | StatId::COLD_MAX_DAM
            | StatId::COLD_LENGTH
            | StatId::POISON_MAX_DAM
            | StatId::POISON_LENGTH
    )
}

fn shift_left_i64(value: i64, shift: u8) -> i64 {
    if shift >= 64 {
        0
    } else {
        value.wrapping_shl(u32::from(shift))
    }
}

fn shift_right_i64(value: i64, shift: u8) -> i64 {
    if shift >= 64 {
        if value < 0 { -1 } else { 0 }
    } else {
        value >> u32::from(shift)
    }
}

/// List of magical item properties decoded from an item bitstream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyList {
    pub properties: Vec<RawProperty>,
    version: SaveVersion,
}

impl PropertyList {
    /// Create an empty property list for `version`.
    #[must_use]
    pub const fn new(version: SaveVersion) -> Self {
        Self {
            properties: Vec::new(),
            version,
        }
    }

    /// Save version this property list was decoded with.
    #[must_use]
    pub const fn version(&self) -> SaveVersion {
        self.version
    }

    /// Deserialize a [`PropertyList`] from `bs` using `version` and `data`.
    pub fn read(
        bs: &mut IBitStream<'_>,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<Self, BitStreamError> {
        let mut properties = Vec::new();
        let use_stat_cost = version.is_d2r();

        loop {
            let raw_id = bs.read_bits_u16(9)?;
            if raw_id >= PROPERTY_LIST_END_FLAG {
                break;
            }
            let stat_id = StatId(raw_id);
            if use_stat_cost {
                read_d2r_property(bs, stat_id, data, &mut properties)?;
            } else if let Some(prop_meta) = data.get_property_meta_for(stat_id, version)
                && prop_meta.bits_sum > 0
            {
                let value = bs.read_bits(usize::from(prop_meta.bits_sum))?.cast_signed();
                properties.push(RawProperty {
                    stat_id,
                    layer: 0,
                    value,
                });
            }
        }

        Ok(Self {
            properties,
            version,
        })
    }

    /// Serialize this [`PropertyList`] to `bs` using `version` and `data`.
    pub fn write(
        &self,
        bs: &mut OBitStream,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<(), BitStreamError> {
        let use_stat_cost = version.is_d2r();
        for (idx, prop) in self.properties.iter().enumerate() {
            if use_stat_cost && is_paired_follower(prop.stat_id) {
                continue;
            }
            bs.write_bits(9, u64::from(prop.stat_id.raw()))?;
            if use_stat_cost {
                write_d2r_property(bs, *prop, idx, &self.properties, data)?;
            } else if let Some(prop_meta) = data.get_property_meta_for(prop.stat_id, version)
                && prop_meta.bits_sum > 0
            {
                bs.write_bits(usize::from(prop_meta.bits_sum), prop.value.cast_unsigned())?;
            }
        }
        bs.write_bits(9, u64::from(PROPERTY_LIST_END_FLAG))
    }

    /// Total bonus sockets granted by `StatId::NUM_SOCKETS` properties.
    #[must_use]
    pub fn ext_sockets(&self) -> i64 {
        self.properties
            .iter()
            .filter(|p| p.stat_id == StatId::NUM_SOCKETS)
            .map(|p| p.value)
            .sum()
    }

    /// Return `true` if the item carries a non-zero `StatId::INDESTRUCTIBLE` property.
    #[must_use]
    pub fn is_indestructible(&self) -> bool {
        self.properties
            .iter()
            .any(|p| p.stat_id == StatId::INDESTRUCTIBLE && p.value != 0)
    }

    /// Expand all raw properties into their display values and unpacked parameter lists using
    /// this list's decoded [`SaveVersion`].
    #[must_use]
    pub fn parsed_properties(&self, data: &VersionData) -> Vec<ParsedProperty> {
        self.parsed_properties_for(self.version, data)
    }

    /// Expand all raw properties into their display values and unpacked parameter lists for an
    /// explicit `version`.
    #[must_use]
    pub fn parsed_properties_for(
        &self,
        version: SaveVersion,
        data: &VersionData,
    ) -> Vec<ParsedProperty> {
        let use_stat_cost = version.is_d2r();
        self.properties
            .iter()
            .map(|prop| {
                let params = if use_stat_cost {
                    isc_to_params(prop.stat_id, prop.layer, prop.value, version, data)
                } else if let Some(prop_meta) = data.get_property_meta_for(prop.stat_id, version) {
                    prop_meta.decode(prop.value.cast_unsigned())
                } else {
                    Vec::new()
                };
                ParsedProperty {
                    stat_id: prop.stat_id,
                    value: prop.value,
                    params,
                }
            })
            .collect()
    }
}

fn read_d2r_property(
    bs: &mut IBitStream<'_>,
    stat_id: StatId,
    data: &VersionData,
    out: &mut Vec<RawProperty>,
) -> Result<(), BitStreamError> {
    let Some(stat_cost) = data.get_stat(stat_id) else {
        return Ok(());
    };
    if stat_cost.save_bits == 0 {
        return Ok(());
    }

    let layer = if stat_cost.save_param_bits > 0 {
        bs.read_bits_u32(usize::from(stat_cost.save_param_bits))?
    } else {
        0
    };
    let raw_value = bs
        .read_bits(usize::from(stat_cost.save_bits))?
        .cast_signed();
    let value = shift_left_i64(
        raw_value.wrapping_sub(i64::from(stat_cost.save_add)),
        stat_cost.val_shift,
    );
    out.push(RawProperty {
        stat_id,
        layer,
        value,
    });

    for &paired_id in paired_followers(stat_id) {
        if let Some(paired_cost) = data.get_stat(paired_id)
            && paired_cost.save_bits > 0
        {
            let paired_raw = bs
                .read_bits(usize::from(paired_cost.save_bits))?
                .cast_signed();
            let paired_value = shift_left_i64(
                paired_raw.wrapping_sub(i64::from(paired_cost.save_add)),
                paired_cost.val_shift,
            );
            out.push(RawProperty {
                stat_id: paired_id,
                layer: 0,
                value: paired_value,
            });
        }
    }
    Ok(())
}

fn write_d2r_property(
    bs: &mut OBitStream,
    prop: RawProperty,
    leader_idx: usize,
    all_props: &[RawProperty],
    data: &VersionData,
) -> Result<(), BitStreamError> {
    let Some(stat_cost) = data.get_stat(prop.stat_id) else {
        return Ok(());
    };
    if stat_cost.save_bits == 0 {
        return Ok(());
    }

    if stat_cost.save_param_bits > 0 {
        bs.write_bits(
            usize::from(stat_cost.save_param_bits),
            u64::from(prop.layer),
        )?;
    }
    let raw_value = shift_right_i64(prop.value, stat_cost.val_shift)
        .wrapping_add(i64::from(stat_cost.save_add));
    bs.write_bits(usize::from(stat_cost.save_bits), raw_value.cast_unsigned())?;

    for (offset, &paired_id) in paired_followers(prop.stat_id).iter().enumerate() {
        if let Some(paired_cost) = data.get_stat(paired_id)
            && paired_cost.save_bits > 0
        {
            // Prefer the immediately following follower slot if present; otherwise search list.
            let paired_val = all_props
                .get(leader_idx + 1 + offset)
                .filter(|p| p.stat_id == paired_id)
                .or_else(|| all_props.iter().find(|p| p.stat_id == paired_id))
                .map(|p| p.value);
            let paired_raw = paired_val.map_or(0, |v| {
                shift_right_i64(v, paired_cost.val_shift)
                    .wrapping_add(i64::from(paired_cost.save_add))
            });
            bs.write_bits(
                usize::from(paired_cost.save_bits),
                paired_raw.cast_unsigned(),
            )?;
        }
    }
    Ok(())
}

fn isc_to_params(
    stat_id: StatId,
    layer: u32,
    value: i64,
    version: SaveVersion,
    data: &VersionData,
) -> Vec<i64> {
    let prop_meta = data.get_property_meta_for(stat_id, version);
    let stat_cost = data.get_stat(stat_id);
    let display_value = match stat_cost {
        Some(sc) if sc.val_shift > 0 => shift_right_i64(value, sc.val_shift),
        _ => value,
    };

    let Some(meta) = prop_meta.filter(|m| m.bits_sum > 0) else {
        if stat_cost.is_some_and(|sc| sc.save_param_bits > 0) {
            return isc_layer_to_params(stat_id, layer, display_value, data);
        }
        return vec![display_value, 0, 0, 0];
    };

    let active_count = meta.fields.iter().filter(|f| f.bits > 0).count();
    let isc_bits = stat_cost.map_or(0u16, |sc| {
        u16::from(sc.save_bits) + u16::from(sc.save_param_bits)
    });

    if active_count <= 1
        && stat_cost.is_some_and(|sc| sc.save_param_bits > 0)
        && isc_bits > meta.bits_sum
    {
        return isc_layer_to_params(stat_id, layer, display_value, data);
    }

    if active_count <= 1 {
        return vec![display_value, 0, 0, 0];
    }

    if meta.bits_sum > isc_bits && isc_bits > 0 {
        return vec![display_value, 0, 0, 0];
    }

    let param_bits = stat_cost.map_or(0, |sc| sc.save_param_bits);
    unpack_fields(&meta.fields, active_count, layer, display_value, param_bits)
}

fn unpack_fields(
    fields: &[PropertyField],
    active_count: usize,
    layer: u32,
    display_value: i64,
    param_bits: u8,
) -> Vec<i64> {
    let mut params = vec![0i64; active_count.max(4)];
    let mut remaining_layer = u64::from(layer);
    let mut remaining_value = display_value.cast_unsigned();
    let mut bits_acc: u8 = 0;

    for (i, field) in fields.iter().filter(|f| f.bits > 0).enumerate() {
        let mask = if field.bits >= 64 {
            u64::MAX
        } else {
            (1u64 << field.bits) - 1
        };
        if bits_acc < param_bits {
            params[i] = (remaining_layer & mask)
                .cast_signed()
                .wrapping_add(field.base);
            remaining_layer = if field.bits >= 64 {
                0
            } else {
                remaining_layer >> field.bits
            };
            bits_acc = bits_acc.saturating_add(field.bits);
        } else {
            params[i] = (remaining_value & mask)
                .cast_signed()
                .wrapping_add(field.base);
            remaining_value = if field.bits >= 64 {
                0
            } else {
                remaining_value >> field.bits
            };
        }
    }
    params
}

fn isc_layer_to_params(
    stat_id: StatId,
    layer: u32,
    display_value: i64,
    data: &VersionData,
) -> Vec<i64> {
    // Layer packing follows the base (0x63) multi-field layout, not D2R's single-field rows.
    if let Some(base_meta) = data.get_property_meta_for(stat_id, SaveVersion::D2R_1X) {
        let active_count = base_meta.fields.iter().filter(|f| f.bits > 0).count();
        if active_count > 1 {
            let param_bits = data.get_stat(stat_id).map_or(0, |sc| sc.save_param_bits);
            return unpack_fields(
                &base_meta.fields,
                active_count,
                layer,
                display_value,
                param_bits,
            );
        }
    }
    vec![i64::from(layer), display_value, 0, 0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{PropertyMetaData, PropertyMetaDataItem, StatInfo};

    fn sample_d2r_data() -> VersionData {
        let mut vd = VersionData {
            version: SaveVersion::D2R_1X,
            ..VersionData::default()
        };
        vd.stats.insert(
            StatId(17),
            StatInfo {
                stat_id: 17,
                save_bits: 9,
                save_add: 0,
                ..StatInfo::default()
            },
        );
        vd.stats.insert(
            StatId(18),
            StatInfo {
                stat_id: 18,
                save_bits: 9,
                save_add: 0,
                ..StatInfo::default()
            },
        );
        vd.stats.insert(
            StatId::NUM_SOCKETS,
            StatInfo {
                stat_id: StatId::NUM_SOCKETS.raw(),
                save_bits: 4,
                save_add: 0,
                ..StatInfo::default()
            },
        );
        vd.stats.insert(
            StatId::INDESTRUCTIBLE,
            StatInfo {
                stat_id: StatId::INDESTRUCTIBLE.raw(),
                save_bits: 1,
                save_add: 0,
                ..StatInfo::default()
            },
        );
        vd.stats.insert(
            StatId::SINGLE_SKILL,
            StatInfo {
                stat_id: StatId::SINGLE_SKILL.raw(),
                save_bits: 3,
                save_param_bits: 9,
                save_add: 0,
                ..StatInfo::default()
            },
        );
        vd
    }

    #[test]
    fn d2r_property_list_roundtrip_with_paired_stats() {
        let vd = sample_d2r_data();
        let list = PropertyList {
            properties: vec![
                RawProperty {
                    stat_id: StatId(17),
                    layer: 0,
                    value: 150,
                },
                RawProperty {
                    stat_id: StatId(18),
                    layer: 0,
                    value: 150,
                },
                RawProperty {
                    stat_id: StatId::SINGLE_SKILL,
                    layer: 59,
                    value: 3,
                },
                RawProperty {
                    stat_id: StatId::NUM_SOCKETS,
                    layer: 0,
                    value: 4,
                },
                RawProperty {
                    stat_id: StatId::INDESTRUCTIBLE,
                    layer: 0,
                    value: 1,
                },
            ],
            version: SaveVersion::D2R_1X,
        };

        assert_eq!(list.ext_sockets(), 4);
        assert!(list.is_indestructible());

        let mut out = OBitStream::new();
        list.write(&mut out, SaveVersion::D2R_1X, &vd).unwrap();
        let bytes = out.into_bytes();

        let mut inp = IBitStream::new(&bytes);
        let decoded = PropertyList::read(&mut inp, SaveVersion::D2R_1X, &vd).unwrap();
        assert_eq!(decoded, list);

        let parsed = decoded.parsed_properties(&vd);
        assert_eq!(parsed[2].stat_id, StatId::SINGLE_SKILL);
        assert_eq!(parsed[2].params, vec![59, 3, 0, 0]);
    }

    #[test]
    fn legacy_property_list_preserves_paired_follower_ids() {
        let mut vd = VersionData {
            version: SaveVersion::LOD,
            ..VersionData::default()
        };
        for id in [StatId(17), StatId(18)] {
            let mut meta = PropertyMetaData::default();
            meta.add_item(PropertyMetaDataItem {
                ver_min: SaveVersion::LOD,
                fields: vec![PropertyField {
                    bits: 9,
                    base: 0,
                    min_val: 0,
                    max_val: 511,
                }],
                default_value: 0,
                bits_sum: 9,
            });
            vd.prop_meta.insert(id, meta);
        }

        let list = PropertyList {
            properties: vec![
                RawProperty {
                    stat_id: StatId(17),
                    layer: 0,
                    value: 120,
                },
                RawProperty {
                    stat_id: StatId(18),
                    layer: 0,
                    value: 120,
                },
            ],
            version: SaveVersion::LOD,
        };

        let mut out = OBitStream::new();
        list.write(&mut out, SaveVersion::LOD, &vd).unwrap();
        let bytes = out.into_bytes();

        let mut inp = IBitStream::new(&bytes);
        let decoded = PropertyList::read(&mut inp, SaveVersion::LOD, &vd).unwrap();
        assert_eq!(decoded, list);
    }
}
