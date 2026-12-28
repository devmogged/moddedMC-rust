//! Released water-cauldron paint removal for the ordinary carried Storage
//! families and painted simple holders. No fluid-Tank or archive mutation.
use crate::{
    barrel_material,
    barrel_material_brush::{self, SIMPLE},
    blocks::{Family, STORAGE, Storage},
    decoration::{self, TINTS},
    filters,
    inventory::{Compound, decode_stack},
    linked_storage, shulkers,
    water_wash::{self, Wash},
};
use fastnbt::Value;
use moddedmc_api::interaction::PreUseRay;

const PORTABLE: &str = "pumpkin:portable_block_entity";
const ITEM_MODEL: &str = "minecraft:item_model";

pub(crate) fn use_ray(ray: &PreUseRay<'_>) -> bool {
    water_wash::use_water(ray, quote)
}

fn quote(raw: &[u8]) -> Wash {
    let Some(item) = decode_stack(raw) else {
        return Wash::Pass;
    };
    let Some(id) = filters::item_id(&item) else {
        return Wash::Pass;
    };
    if let Some(profile) = STORAGE.iter().find(|storage| storage.id == id) {
        // StorageCauldronInteraction admits every registered tintable holder,
        // even a bare item. Unknown/malformed or grouped/linked bodies remain
        // closed rather than spend water on a partial representation.
        return clean_storage(item, profile, raw).map_or(Wash::Refuse, Wash::Lower);
    }
    if barrel_material_brush::simple_holder_item(id) {
        return paint_holder(item).unwrap_or(Wash::Refuse);
    }
    Wash::Pass
}

fn count(item: &Compound) -> Option<i32> {
    let Value::Int(count @ 1..=64) = item.get("count")? else {
        return None;
    };
    Some(*count)
}

fn clean_paint(data: &mut Compound, profile: &Storage) -> Option<()> {
    decoration::colors(data, TINTS)?;
    data.remove(TINTS);
    if profile.family == Family::Barrel {
        if let Some(materials) = data.get(barrel_material::MATERIALS) {
            let Value::Compound(materials) = materials else {
                return None;
            };
            barrel_material::inflate(materials)?;
        }
        data.remove(barrel_material::MATERIALS);
    }
    Some(())
}

fn patch_consistent(parts: &Compound, present: &str, removed: &str) -> bool {
    match parts.get(removed) {
        None => true,
        Some(Value::Compound(empty)) => empty.is_empty() && !parts.contains_key(present),
        _ => false,
    }
}

fn legacy_shulker_model(model: &Value) -> bool {
    let Value::String(model) = model else {
        return false;
    };
    model
        .strip_prefix("sophisticatedstorage:")
        .and_then(|name| name.strip_suffix("_shulker_box"))
        .is_some_and(|color| shulkers::COLORS.contains(&color))
}

fn clean_storage(mut item: Compound, profile: &Storage, raw: &[u8]) -> Option<Vec<u8>> {
    let units = count(&item)?;
    let before = item.clone();
    if let Some(parts) = item.get_mut("components") {
        let Value::Compound(parts) = parts else {
            return None;
        };
        if !patch_consistent(parts, decoration::CUSTOM, "!minecraft:custom_data")
            || !patch_consistent(parts, ITEM_MODEL, "!minecraft:item_model")
        {
            return None;
        }
        if profile.family == Family::Shulker {
            shulkers::clear_legacy_visual(parts)?;
        }
        if let Some(custom) = parts.get_mut(decoration::CUSTOM) {
            let Value::Compound(custom) = custom else {
                return None;
            };
            if crate::group_packing::has_group(custom) {
                return None;
            }
            clean_paint(custom, profile)?;
            if let Some(portable) = custom.get_mut(PORTABLE) {
                let Value::Compound(portable) = portable else {
                    return None;
                };
                if units != 1
                    || filters::item_id(portable)? != profile.id
                    || linked_storage::is_marked(portable)
                    || linked_storage::is_pair_primary(portable)
                    || linked_storage::belongs_to_pair(portable)
                {
                    return None;
                }
                // The native packed copy may carry the same visual metadata.
                // Clear it there too or the next paid placement restores paint.
                // No slot, upgrade, name, lock or physical carrier data changes.
                clean_paint(portable, profile)?;
                if profile.family == Family::Shulker {
                    match portable.get("color") {
                        None => {}
                        Some(Value::String(color))
                            if color == "none" || shulkers::COLORS.contains(&color.as_str()) => {}
                        _ => return None,
                    }
                    portable.remove("color");
                }
            }
            if custom.is_empty() {
                parts.remove(decoration::CUSTOM);
            }
        }
        // The known sixteen legacy aliases are owned color projections.
        // A creative ordinary shell may carry just that alias, whereas a
        // paid vanilla conversion also carries the color in its portable body.
        // Clear both without dropping any unrelated authored model override.
        if profile.family == Family::Shulker
            && parts.get(ITEM_MODEL).is_some_and(legacy_shulker_model)
        {
            parts.remove(ITEM_MODEL);
        }
    }
    if matches!(profile.family, Family::Barrel | Family::Chest) {
        crate::wood::restore_washed_wood(&mut item, profile.family)?;
    }
    if item == before {
        return Some(raw.to_vec());
    }
    fastnbt::to_bytes(&item).ok()
}

fn paint_holder(mut item: Compound) -> Option<Wash> {
    count(&item)?;
    let Some(parts) = item.get_mut("components") else {
        return Some(Wash::Pass);
    };
    let Value::Compound(parts) = parts else {
        return None;
    };
    if !patch_consistent(parts, decoration::CUSTOM, "!minecraft:custom_data") {
        return None;
    }
    let Some(custom) = parts.get_mut(decoration::CUSTOM) else {
        return Some(Wash::Pass);
    };
    let Value::Compound(custom) = custom else {
        return None;
    };
    if custom.contains_key(PORTABLE) || crate::group_packing::has_group(custom) {
        return None;
    }
    let Some(material) = custom.get(SIMPLE) else {
        return Some(Wash::Pass);
    };
    let Value::String(material) = material else {
        return None;
    };
    if !barrel_material::approved(material) {
        return None;
    }
    custom.remove(SIMPLE);
    if custom.is_empty() {
        parts.remove(decoration::CUSTOM);
    }
    Some(Wash::Lower(fastnbt::to_bytes(&item).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_wood_restores_acacia_and_packed_body_paint_does_not_reappear() {
        let Value::Compound(mut original) = fastnbt::nbt!({
            "id":"sophisticatedstorage:barrel", "count":1,
            "components":{"minecraft:item_model":"sophisticatedstorage:packed_storage",
                "minecraft:custom_data":{"WashMark":7,
                    "sophisticatedstorage:barrel_materials":{"all":"minecraft:stone"},
                    "pumpkin:portable_block_entity":{"id":"sophisticatedstorage:barrel","Items":[{"Slot":0i8,"id":"minecraft:diamond","count":7}],
                        "sophisticatedstorage:barrel_materials":{"all":"minecraft:stone"}}}}
        }) else {
            panic!("compound")
        };
        let parts = decoration::compound_at_mut(&mut original, "components").unwrap();
        let custom = decoration::compound_at_mut(parts, decoration::CUSTOM).unwrap();
        decoration::set_array(custom, TINTS, [1, 2]);
        decoration::set_array(
            decoration::compound_at_mut(custom, PORTABLE).unwrap(),
            TINTS,
            [1, 2],
        );
        let raw = fastnbt::to_bytes(&original).unwrap();
        let Wash::Lower(after) = quote(&raw) else {
            panic!("painted barrel")
        };
        let item = decode_stack(&after).unwrap();
        let parts = filters::compound(&item, "components").unwrap();
        let custom = filters::compound(parts, decoration::CUSTOM).unwrap();
        let body = filters::compound(custom, PORTABLE).unwrap();
        assert_eq!(custom.get("WashMark"), Some(&Value::Int(7)));
        assert_eq!(
            custom.get("sophisticatedstorage:wood"),
            Some(&Value::String("acacia".into()))
        );
        for field in [TINTS, barrel_material::MATERIALS] {
            assert!(!custom.contains_key(field));
            assert!(!body.contains_key(field));
        }
        let before = filters::compound(
            filters::compound(
                filters::compound(&original, "components").unwrap(),
                decoration::CUSTOM,
            )
            .unwrap(),
            PORTABLE,
        )
        .unwrap();
        assert_eq!(body.get("Items"), before.get("Items"));
        assert_eq!(
            parts.get(ITEM_MODEL),
            Some(&Value::String(crate::packing::PACKED_MODEL.into()))
        );
        assert!(matches!(quote(&after), Wash::Lower(same) if same == after));
    }

    #[test]
    fn legacy_shulker_color_leaves_portable_cargo_and_unrelated_model_data() {
        let Value::Compound(mut original) = fastnbt::nbt!({
            "id":"sophisticatedstorage:shulker_box", "count":1,
            "components":{"minecraft:item_model":"sophisticatedstorage:red_shulker_box",
                "minecraft:custom_model_data":{"strings":["still here"]},
                "minecraft:custom_data":{"WashMark":8,
                    "pumpkin:portable_block_entity":{"id":"sophisticatedstorage:shulker_box",
                        "color":"red","Items":[{"Slot":0i8,"id":"minecraft:gold_ingot","count":4}]}}}
        }) else {
            panic!("compound")
        };
        let raw = fastnbt::to_bytes(&original).unwrap();
        let Wash::Lower(after) = quote(&raw) else {
            panic!("colored shell")
        };
        let item = decode_stack(&after).unwrap();
        let parts = filters::compound(&item, "components").unwrap();
        let custom = filters::compound(parts, decoration::CUSTOM).unwrap();
        let body = filters::compound(custom, PORTABLE).unwrap();
        assert!(!parts.contains_key(ITEM_MODEL));
        assert!(!body.contains_key("color"));
        assert_eq!(custom.get("WashMark"), Some(&Value::Int(8)));
        let old_parts = decoration::compound_at_mut(&mut original, "components").unwrap();
        let old_model = old_parts.get("minecraft:custom_model_data").cloned();
        let old_custom = decoration::compound_at_mut(old_parts, decoration::CUSTOM).unwrap();
        let old_body = decoration::compound_at_mut(old_custom, PORTABLE).unwrap();
        assert_eq!(body.get("Items"), old_body.get("Items"));
        assert_eq!(parts.get("minecraft:custom_model_data"), old_model.as_ref());

        // An ordinary color projection without a portable body is still
        // owned paint; an unrelated model is never reinterpreted as paint.
        let shell = |model: &str| {
            fastnbt::to_bytes(&fastnbt::nbt!({
                "id":"sophisticatedstorage:shulker_box", "count":1,
                "components":{"minecraft:item_model":model}
            }))
            .unwrap()
        };
        let Wash::Lower(alias) = quote(&shell("sophisticatedstorage:blue_shulker_box")) else {
            panic!("known alias")
        };
        let decoded = decode_stack(&alias).unwrap();
        assert_eq!(
            filters::item_id(&decoded),
            Some("sophisticatedstorage:shulker_box")
        );
        assert_eq!(count(&decoded), Some(1));
        assert!(!decoded.contains_key("components"));
        let unrelated = shell("minecraft:diamond");
        assert!(matches!(quote(&unrelated), Wash::Lower(same) if same == unrelated));
    }

    #[test]
    fn absent_visual_components_are_replaced_without_conflicting_removal_markers() {
        let raw = fastnbt::to_bytes(&fastnbt::nbt!({
            "id":"sophisticatedstorage:chest", "count":2,
            "components":{"!minecraft:custom_data":{},"!minecraft:item_model":{}}
        }))
        .unwrap();
        let Wash::Lower(after) = quote(&raw) else {
            panic!("plain wood item")
        };
        let item = decode_stack(&after).unwrap();
        assert_eq!(count(&item), Some(2));
        let parts = filters::compound(&item, "components").unwrap();
        assert!(!parts.contains_key("!minecraft:custom_data"));
        assert!(!parts.contains_key("!minecraft:item_model"));
        assert_eq!(
            parts.get(ITEM_MODEL),
            Some(&Value::String("sophisticatedstorage:acacia_chest".into()))
        );
        let bad = fastnbt::to_bytes(&fastnbt::nbt!({
            "id":"sophisticatedstorage:chest","count":1,
            "components":{"minecraft:custom_data":{},"!minecraft:custom_data":{}}
        }))
        .unwrap();
        assert!(matches!(quote(&bad), Wash::Refuse));
    }

    #[test]
    fn simple_holder_wash_spends_only_if_its_actual_material_exists() {
        let stack = |painted| {
            let mut custom = Compound::from([("WashMark".into(), Value::Int(9))]);
            if painted {
                custom.insert(SIMPLE.into(), Value::String("minecraft:bricks".into()));
            }
            let parts = Compound::from([(decoration::CUSTOM.into(), Value::Compound(custom))]);
            fastnbt::to_bytes(&Compound::from([
                (
                    "id".into(),
                    Value::String("sophisticatedstorage:storage_io".into()),
                ),
                ("count".into(), Value::Int(1)),
                ("components".into(), Value::Compound(parts)),
            ]))
            .unwrap()
        };
        let Wash::Lower(after) = quote(&stack(true)) else {
            panic!("painted holder")
        };
        assert_eq!(
            decode_stack(&after).unwrap(),
            decode_stack(&stack(false)).unwrap()
        );
        assert!(matches!(quote(&after), Wash::Pass));
    }
}
