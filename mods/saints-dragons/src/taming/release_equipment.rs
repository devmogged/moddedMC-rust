//! 1.0.0c DragonSaddleInteractionHelper and DragonArmorInventory.
use super::{SOUND_NEUTRAL, UseMob, UseResult, is_owner, with_attachment_lock};
use crate::{ATTRIBUTE_MODIFIERS, EFFECTS, MOBS, STACKS, TAGS};
use fastnbt::Value;
use moddedmc_api::{content::World, entities::Entity, mobs::AttributeOperation};
use std::collections::HashMap;

const ARMOR: &str = "saintsdragons:dragon_armor";
const BANNER: &str = "saintsdragons:dragon_banner";
const ATTRIBUTE: &str = "minecraft:armor";

pub(super) fn armor_for(kind: &str) -> Option<&'static str> {
    match kind {
        "saintsdragons:raevyx" => Some("saintsdragons:raevyx_armor_set"),
        "saintsdragons:varasuchus" => Some("saintsdragons:varasuchus_armor_set"),
        "saintsdragons:volitans" => Some("saintsdragons:volitans_armor_set"),
        _ => None,
    }
}

pub(super) fn cargo_carrier(kind: &str) -> bool {
    matches!(
        kind,
        "saintsdragons:cindervane"
            | "saintsdragons:stegonaut"
            | "saintsdragons:atroxiia"
            | "saintsdragons:sylvestria"
            | "saintsdragons:hakuguma"
    )
}

fn one(bytes: &[u8], item: &str) -> Option<Vec<u8>> {
    let mut stack: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == item) {
        return None;
    }
    stack.insert("count".into(), Value::Int(1));
    fastnbt::to_bytes(&stack).ok()
}

fn apply_armor(mob: Entity<'_>) -> bool {
    ATTRIBUTE_MODIFIERS.get().is_some_and(|api| {
        api.set(
            mob,
            ATTRIBUTE,
            ARMOR,
            20.0,
            AttributeOperation::AddValue,
            false,
        )
    })
}

pub(crate) fn restore(mob: Entity<'_>) {
    let Some(item) = MOBS.get().and_then(|m| m.kind(mob)).and_then(armor_for) else {
        return;
    };
    if mob
        .data(ARMOR)
        .and_then(|bytes| one(&bytes, item))
        .is_some()
    {
        apply_armor(mob);
    }
}

pub(super) fn attach(click: &mut UseMob<'_>, item: &str) -> Option<UseResult> {
    if !click.main_hand || click.stack.count() == 0 {
        return None;
    }
    let (mob, player) = (click.mob?, click.player?);
    let kind = MOBS.get()?.kind(mob)?;
    let armor = armor_for(kind);
    let (key, sound) = if armor == Some(item) {
        (ARMOR, "minecraft:item.armor.equip_iron")
    } else if (cargo_carrier(kind) || armor.is_some())
        && TAGS.get()?.contains("item", "minecraft:banners", item)
    {
        (BANNER, "minecraft:ui.loom.take_result")
    } else {
        return None;
    };
    if crate::eggs::is_juvenile(mob) || !is_owner(mob, player) {
        return None;
    }
    let Some(bytes) = click.stack.read().and_then(|b| one(&b, item)) else {
        return Some(UseResult::Fail);
    };
    let result = with_attachment_lock(|| {
        if !is_owner(mob, player) || crate::eggs::is_juvenile(mob) {
            return Err(UseResult::Fail);
        }
        if mob.data(key).is_some() {
            return Err(UseResult::Success);
        }
        if !mob.set_data(key, &bytes) {
            return Err(UseResult::Fail);
        }
        if key == ARMOR && !apply_armor(mob) {
            if mob.set_data(key, &[]) {
                return Err(UseResult::Fail);
            }
            // Custody was already transferred. Never retain a second copy.
            moddedmc_api::warn("Saint's Dragons: armor modifier and rollback failed");
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        Ok(())
    });
    if let Err(result) = result {
        return Some(result);
    }
    if key == ARMOR {
        crate::advancements::award(player, "barding_up", "barding_up");
    }
    if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
        effects.play_sound(click.world, view.position, sound, SOUND_NEUTRAL, 1.0, 1.0);
    }
    Some(UseResult::Success)
}

pub(super) fn death(world: World<'_>, mob: Entity<'_>) {
    let (Some(stacks), Some(view)) = (STACKS.get(), mob.view()) else {
        return;
    };
    for key in [ARMOR, BANNER] {
        let Some(bytes) = with_attachment_lock(|| {
            let bytes = mob.data(key)?;
            mob.set_data(key, &[]).then_some(bytes)
        }) else {
            continue;
        };
        if stacks
            .spawn(world, view.position, [0.0; 3], &bytes)
            .is_none()
        {
            with_attachment_lock(|| {
                if mob.data(key).is_none() {
                    mob.set_data(key, &bytes);
                }
            });
            moddedmc_api::warn("Saint's Dragons: equipment death drop failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn armor_is_species_specific_and_sylvestria_is_cargo_only() {
        for name in ["raevyx", "varasuchus", "volitans"] {
            let kind = format!("saintsdragons:{name}");
            assert_eq!(armor_for(&kind).unwrap(), format!("{kind}_armor_set"));
            assert!(!cargo_carrier(&kind));
        }
        assert_eq!(armor_for("saintsdragons:sylvestria"), None);
        assert!(cargo_carrier("saintsdragons:sylvestria"));
        assert!(!cargo_carrier("minecraft:ravager"));
    }

    #[test]
    fn banner_copy_preserves_components_and_takes_one() {
        let item = "minecraft:red_banner";
        let stack = HashMap::from([
            ("id", Value::String(item.into())),
            ("count", Value::Int(7)),
            (
                "components",
                Value::Compound(HashMap::from([(
                    "minecraft:custom_name".into(),
                    Value::String("Standard".into()),
                )])),
            ),
        ]);
        let bytes = fastnbt::to_bytes(&stack).unwrap();
        let saved: HashMap<String, Value> =
            fastnbt::from_bytes(&one(&bytes, item).unwrap()).unwrap();
        assert_eq!(saved["count"], Value::Int(1));
        assert_eq!(saved["components"], stack["components"]);
        assert!(one(&bytes, "minecraft:blue_banner").is_none());
    }
}
