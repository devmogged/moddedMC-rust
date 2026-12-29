//! Exact ordinary released food profiles; no class or namespace-only admission.
//! Keep the new path separate from Alchemy and existing annotated vanilla foods.
use super::*;
use moddedmc_api::stacks::{ItemInspection, ItemStacks};

#[derive(Clone, Copy)]
struct Meal {
    nutrition: u8,
    saturation_modifier: f32,
    ticks: u32,
    stew: bool,
}

// Alex's Caves 2.0.2 ACItemRegistry and ACFoods: these are the real
// vanilla Item constructors, plus the vanilla BowlFoodItem Vesper Stew.
// The current Caves static_materials registration preserves these complete
// food profiles. Custom food classes (Jelly Bean, Soda, etc.), probabilistic
// custom effects, and mismatched native defaults are deliberately excluded.
// This is a closed release-derived proof, not a food tag or namespace grant.
fn meal(id: &str) -> Option<Meal> {
    let (nutrition, saturation_modifier, ticks, stew) = match id {
        "alexscaves:trilocaris_tail" => (2, 0.3, 32, false),
        "alexscaves:cooked_trilocaris_tail" => (5, 0.5, 32, false),
        "alexscaves:pine_nuts" => (2, 0.175, 32, false),
        "alexscaves:dinosaur_nugget" => (3, 0.3, 16, false),
        "alexscaves:lanternfish" => (1, 0.175, 16, false),
        "alexscaves:cooked_lanternfish" => (2, 0.3, 16, false),
        "alexscaves:tripodfish" => (2, 0.2, 32, false),
        "alexscaves:cooked_tripodfish" => (5, 0.34, 32, false),
        "alexscaves:cooked_mussel" => (4, 0.3, 16, false),
        "alexscaves:deep_sea_sushi_roll" => (7, 0.4, 32, false),
        "alexscaves:vesper_stew" => (5, 0.3, 32, true),
        _ => return None,
    };
    Some(Meal {
        nutrition,
        saturation_modifier,
        ticks,
        stew,
    })
}

fn ordinary_patch(fields: &HashMap<String, Value>) -> bool {
    fields
        .keys()
        .all(|key| matches!(key.as_str(), "id" | "count" | "components"))
        && fields.get("components").is_none_or(|parts| {
            let Value::Compound(parts) = parts else {
                return false;
            };
            parts.iter().all(|(key, data)| match key.as_str() {
                "minecraft:custom_name" | "minecraft:item_name" | "minecraft:lore" => true,
                "minecraft:custom_data" => {
                    matches!(data, Value::Compound(markers) if markers.iter().all(|(name, value)| {
                        !name.is_empty() && !name.contains(':')
                            && matches!(value, Value::Byte(_) | Value::Short(_) | Value::Int(_)
                                | Value::Long(_) | Value::Float(_) | Value::Double(_) | Value::String(_))
                    }))
                }
                // Do not admit overridden or removed food/consumable/remainder,
                // arbitrary state components, or opaque native/mod carriers.
                _ => false,
            })
        })
}

fn offer(raw: &[u8]) -> Option<(String, u32, Meal)> {
    let fields = stack_fields(raw)?;
    if !ordinary_patch(&fields) {
        return None;
    }
    let Value::String(id) = fields.get("id")? else {
        return None;
    };
    let Value::Int(count) = *fields.get("count")? else {
        return None;
    };
    let profile = meal(id)?;
    let maximum = if profile.stew { 1 } else { 64 };
    let count = u32::try_from(count)
        .ok()
        .filter(|&count| (1..=maximum).contains(&count))?;
    Some((id.clone(), count, profile))
}

fn food_matches(food: FoodInfo, profile: Meal) -> bool {
    food.nutrition == i32::from(profile.nutrition)
        && food.saturation.to_bits()
            == (f32::from(profile.nutrition) * profile.saturation_modifier * 2.0).to_bits()
        && food.always_edible == profile.stew
}

fn consumable_matches(raw: &[u8], profile: Meal) -> Option<()> {
    let Value::Compound(fields) = stack_fields(raw)?.remove("value")? else {
        return None;
    };
    let seconds: f32 = if profile.ticks == 16 { 0.8 } else { 1.6 };
    if fields.len() != 5
        || !matches!(fields.get("consume_seconds"), Some(Value::Float(value)) if value.to_bits() == seconds.to_bits())
        || !matches!(fields.get("animation"), Some(Value::String(animation)) if animation == "eat")
        || !matches!(fields.get("sound"), Some(Value::String(sound)) if sound == "minecraft:entity.generic.eat")
        || fields.get("has_consume_particles") != Some(&Value::Byte(1))
    {
        return None;
    }
    let Value::List(effects) = fields.get("on_consume_effects")? else {
        return None;
    };
    if !profile.stew {
        return effects.is_empty().then_some(());
    }
    let expected = fastnbt::nbt!({
        "type": "apply_effects",
        "probability": 1.0f32,
        "effects": [{
            "id": "minecraft:night_vision",
            "amplifier": 0i32,
            "duration": 2400i32,
            "ambient": 0i8,
            "show_particles": 1i8,
            "show_icon": 1i8,
        }],
    });
    (effects.as_slice() == std::slice::from_ref(&expected)).then_some(())
}

fn remainder_matches(raw: &[u8], profile: Meal) -> bool {
    if !profile.stew {
        return raw.is_empty();
    }
    stack_fields(raw).is_some_and(|fields| {
        matches!(fields.get("id"), Some(Value::String(id)) if id == "minecraft:bowl")
            && fields.get("count") == Some(&Value::Int(1))
            && fields
                .keys()
                .all(|key| matches!(key.as_str(), "id" | "count" | "components"))
            && fields
                .get("components")
                .is_none_or(|parts| matches!(parts, Value::Compound(parts) if parts.is_empty()))
    })
}

/// Authorize only an actual registered canonical default and the real
/// ordinary source's singleton. The existing food archive/placed CAS still
/// owns the debit, effect, and exact native remainder.
pub(super) fn inspect(
    raw: &[u8],
    single: &[u8],
    stacks: ItemStacks,
    inspection: ItemInspection,
) -> Option<FoodInfo> {
    let (id, count, profile) = offer(raw)?;
    let (single_id, single_count, _) = offer(single)?;
    if single_id != id || single_count != 1 {
        return None;
    }
    let registry = stacks.registry_id(&id)?;
    if stacks.registry_name(registry).as_deref() != Some(id.as_str()) {
        return None;
    }
    let prototype = fastnbt::to_bytes(&fastnbt::nbt!({"id": &id, "count": 1i32})).ok()?;
    let original = stacks.info(&prototype)?;
    let payer = stacks.info(raw)?;
    let maximum = if profile.stew { 1 } else { 64 };
    if original.block
        || original.count != 1
        || original.max_count != maximum
        || payer.block
        || payer.count != count
        || payer.max_count != maximum
    {
        return None;
    }
    // These released ordinary classes have no private default/storage state
    // and no second effect source. A changed registered prototype cannot
    // obtain authority merely by retaining the old food fields.
    for component in [
        "minecraft:custom_data",
        "minecraft:container",
        "minecraft:bundle_contents",
        "minecraft:block_entity_data",
        "minecraft:entity_data",
        "minecraft:bucket_entity_data",
        "minecraft:charged_projectiles",
        "minecraft:potion_contents",
        "minecraft:ominous_bottle_amplifier",
        "minecraft:suspicious_stew_effects",
    ] {
        if stacks.component(&prototype, component).is_some() {
            return None;
        }
    }
    let food = inspection.food(&prototype)?;
    let offered = inspection.food(single)?;
    if !food_matches(food, profile) || !food_matches(offered, profile) {
        return None;
    }
    for component in ["minecraft:food", "minecraft:consumable"] {
        let canonical = stacks.component(&prototype, component)?;
        if stacks.component(single, component).as_deref() != Some(canonical.as_slice()) {
            return None;
        }
        if component == "minecraft:consumable" {
            consumable_matches(&canonical, profile)?;
        }
    }
    if stacks.component(single, "minecraft:use_remainder")
        != stacks.component(&prototype, "minecraft:use_remainder")
    {
        return None;
    }
    let native = interaction::require_durable_consumable().ok()?;
    let canonical = native.describe(&prototype)?;
    let payment = native.describe(single)?;
    (canonical.ticks == profile.ticks
        && payment.ticks == canonical.ticks
        && payment.remainder == canonical.remainder
        && remainder_matches(&canonical.remainder, profile))
    .then_some(offered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_food_authority_does_not_admit_custom_classes_or_opaque_overrides()
    -> Result<(), Box<dyn std::error::Error>> {
        let marked = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "alexscaves:cooked_trilocaris_tail", "count": 2i32,
            "components": {"minecraft:custom_data": {"MealMark": 42i32}},
        }))?;
        assert!(offer(&marked).is_some());
        for id in [
            "alexscaves:jelly_bean",
            "alexscaves:sundae",
            "alexscaves:purple_soda_bottle",
            "alexscaves:vesper_wing",
            "unknown:cooked_trilocaris_tail",
        ] {
            assert!(meal(id).is_none());
        }
        for parts in [
            fastnbt::nbt!({"minecraft:custom_data": {"moddedmc:data": 1i32}}),
            fastnbt::nbt!({"minecraft:custom_data": {"nested": {"contents": 1i32}}}),
            fastnbt::nbt!({"minecraft:food": {"nutrition": 20i32}}),
            fastnbt::nbt!({"!minecraft:consumable": {}}),
            fastnbt::nbt!({"minecraft:use_remainder": {"id": "minecraft:diamond"}}),
        ] {
            let raw = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "alexscaves:cooked_trilocaris_tail", "count": 1i32,
                "components": parts,
            }))?;
            assert!(offer(&raw).is_none());
        }
        let oversized = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "alexscaves:vesper_stew", "count": 2i32,
        }))?;
        assert!(offer(&oversized).is_none());
        Ok(())
    }

    #[test]
    fn canonical_food_effect_and_duration_checks_fail_closed()
    -> Result<(), Box<dyn std::error::Error>> {
        let plain = meal("alexscaves:cooked_mussel").ok_or("missing plain meal")?;
        let stew = meal("alexscaves:vesper_stew").ok_or("missing stew")?;
        let empty_effects = fastnbt::to_bytes(&fastnbt::nbt!({"value": {
            "consume_seconds": 0.8f32, "animation": "eat",
            "sound": "minecraft:entity.generic.eat",
            "has_consume_particles": 1i8, "on_consume_effects": [],
        }}))?;
        assert!(consumable_matches(&empty_effects, plain).is_some());
        assert!(consumable_matches(&empty_effects, stew).is_none());
        let changed_sound = fastnbt::to_bytes(&fastnbt::nbt!({"value": {
            "consume_seconds": 0.8f32, "animation": "eat",
            "sound": "minecraft:block.stone.break",
            "has_consume_particles": 1i8, "on_consume_effects": [],
        }}))?;
        assert!(consumable_matches(&changed_sound, plain).is_none());
        let effect = |duration: i32| {
            fastnbt::to_bytes(&fastnbt::nbt!({"value": {
                "consume_seconds": 1.6f32, "animation": "eat",
                "sound": "minecraft:entity.generic.eat",
                "has_consume_particles": 1i8,
                "on_consume_effects": [{"type": "apply_effects", "probability": 1.0f32,
                    "effects": [{"id": "minecraft:night_vision", "duration": duration,
                        "amplifier": 0i32, "ambient": 0i8,
                        "show_particles": 1i8, "show_icon": 1i8}]}],
            }}))
        };
        assert!(consumable_matches(&effect(2400)?, stew).is_some());
        assert!(consumable_matches(&effect(1200)?, stew).is_none());
        assert!(consumable_matches(&effect(2400)?, plain).is_none());
        Ok(())
    }

    #[test]
    fn exact_food_profile_and_bowl_remainder_are_distinct() -> Result<(), Box<dyn std::error::Error>>
    {
        let plain = meal("alexscaves:cooked_trilocaris_tail").ok_or("missing plain meal")?;
        let stew = meal("alexscaves:vesper_stew").ok_or("missing stew")?;
        assert!(food_matches(
            FoodInfo {
                nutrition: 5,
                saturation: 5.0,
                always_edible: false,
            },
            plain
        ));
        assert!(!food_matches(
            FoodInfo {
                nutrition: 5,
                saturation: 5.0,
                always_edible: false,
            },
            stew
        ));
        let bowl = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:bowl", "count": 1i32, "components": {},
        }))?;
        assert!(remainder_matches(&bowl, stew));
        assert!(!remainder_matches(&bowl, plain));
        assert!(!remainder_matches(&[], stew));
        assert!(remainder_matches(&[], plain));
        Ok(())
    }
}
