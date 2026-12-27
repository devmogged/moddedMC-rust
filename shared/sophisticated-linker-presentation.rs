//! Core Linker text and paid inventory cues shared by the native storage owners.
//! These effects never choose a bank or spend a participant.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{stacks::MAX_STACK_BYTES, text_localization};

type Compound = HashMap<String, Value>;
const PENDING: &str = "moddedmc:linker_craft_preview";
const TARGET: &str = "moddedmc:linker_target_name";

fn custom_data(stack: &mut Compound) -> Option<&mut Compound> {
    let Value::Compound(parts) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    parts.remove("!minecraft:custom_data");
    let Value::Compound(custom) = parts
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    Some(custom)
}

fn decorate(raw: Vec<u8>, render: impl FnOnce(&mut Compound)) -> Vec<u8> {
    let Ok(mut stack) = fastnbt::from_bytes::<Compound>(&raw) else {
        return raw;
    };
    let Some(custom) = custom_data(&mut stack) else {
        return raw;
    };
    render(custom);
    fastnbt::to_bytes(&stack)
        .ok()
        .filter(|bytes| bytes.len() <= MAX_STACK_BYTES)
        .unwrap_or(raw)
}

pub(crate) fn pending(raw: Vec<u8>) -> Vec<u8> {
    decorate(raw, |custom| {
        custom.remove(TARGET);
        custom.insert(PENDING.into(), Value::Byte(1));
    })
}

pub(crate) fn clear_target(custom: &mut Compound) {
    custom.remove(PENDING);
    custom.remove(TARGET);
}

/// A text value is presentation only, never bank identity.
pub(crate) fn valid_name(name: &str) -> bool {
    name.chars().count() <= 256
}

pub(crate) fn resolve_name(value: &Value) -> Option<String> {
    let json = serde_json::to_string(value).ok()?;
    let name = text_localization::require().ok()?.resolve(&json)?;
    valid_name(&name).then_some(name)
}

/// Preserve the existing physical-carrier craft hint for the BP owner.
pub(crate) fn carrier_custom_name(carrier: &Compound) -> Option<String> {
    let Value::Compound(parts) = carrier.get("components")? else {
        return None;
    };
    resolve_name(parts.get("minecraft:custom_name")?).filter(|name| !name.is_empty())
}

/// Only a successful blank-key bind supplies a display name. It cannot
/// affect the already-selected group payload or another physical participant.
pub(crate) fn named_target(raw: Vec<u8>, name: Option<&str>) -> Vec<u8> {
    decorate(raw, |custom| {
        clear_target(custom);
        if let Some(name) = name.filter(|name| !name.is_empty() && valid_name(name)) {
            custom.insert(TARGET.into(), Value::String(name.to_owned()));
        }
    })
}

pub(crate) enum InventoryFeedback {
    Paid,
    AlreadyLinked,
    Incompatible,
    HasContents,
}

pub(crate) fn inventory(
    event: &moddedmc_api::stack_interactions::ArchiveFeedback<'_>,
    feedback: InventoryFeedback,
) {
    let Some(player) = event.player.as_player() else {
        return;
    };
    let (sound, volume, pitch, refusal) = match feedback {
        InventoryFeedback::Paid => ("minecraft:entity.enderman.teleport", 0.5, 1.15, None),
        InventoryFeedback::AlreadyLinked => (
            "minecraft:block.note_block.bass",
            1.0,
            0.7,
            Some(("already_linked", "Storage is already linked")),
        ),
        InventoryFeedback::Incompatible => (
            "minecraft:block.note_block.bass",
            1.0,
            0.7,
            Some((
                "incompatible_endpoint",
                "Storage is incompatible with this linked storage group",
            )),
        ),
        InventoryFeedback::HasContents => (
            "minecraft:block.note_block.bass",
            1.0,
            0.7,
            Some(("endpoint_has_contents", "Storage has contents")),
        ),
    };
    if let Ok(effects) = moddedmc_api::effects::require() {
        let p = player.position();
        effects.play_sound(
            event.world,
            [p.x, p.y, p.z],
            sound,
            moddedmc_api::effects::SOUND_PLAYERS,
            volume,
            pitch,
        );
    }
    if let Some((reason, fallback)) = refusal {
        let text = serde_json::json!({
            "translate": format!("gui.sophisticatedcore.status.ender_linker.{reason}"),
            "fallback": fallback,
        });
        if !moddedmc_api::lifecycle::require()
            .is_ok_and(|lifecycle| lifecycle.send_component(player, &text.to_string(), true))
        {
            player.action_bar(fallback);
        }
    }
}

/// A known foreign charged Linker, not an arbitrary or malformed mod payload.
pub(crate) fn other_owner(stack: &Compound, local: &[u8; 4]) -> bool {
    fn child<'a>(map: &'a Compound, key: &str) -> Option<&'a Compound> {
        let Value::Compound(child) = map.get(key)? else {
            return None;
        };
        Some(child)
    }
    let Some(custom) = child(stack, "components").and_then(|p| child(p, "minecraft:custom_data"))
    else {
        return false;
    };
    let Some(Value::ByteArray(data)) = custom.get("moddedmc:data") else {
        return false;
    };
    let Some(bytes) = data.get(..12).filter(|_| data.len() == 12) else {
        return false;
    };
    [*b"BKB1", *b"SSB1", *b"SST1"].into_iter().any(|domain| {
        &domain != local
            && bytes[..4]
                .iter()
                .zip(domain)
                .all(|(&signed, unsigned)| signed.to_ne_bytes()[0] == unsigned)
            && bytes[4..].iter().any(|&byte| byte != 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_is_only_a_preview_and_preserves_the_existing_component_bytes() {
        let key = fastnbt::to_bytes(&Compound::from([(
            "components".to_owned(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".to_owned(),
                Value::Compound(Compound::from([("paid".to_owned(), Value::Int(7))])),
            )])),
        )]))
        .expect("serialize plain key");
        let mut scratch: Compound =
            fastnbt::from_bytes(&pending(key.clone())).expect("decode projected key");
        let tags = custom_data(&mut scratch).expect("custom data");
        assert_eq!(tags.get(PENDING), Some(&Value::Byte(1)));
        assert!(!tags.contains_key("moddedmc:data"));
        clear_target(tags);
        assert!(fastnbt::from_bytes::<Compound>(&key).is_ok_and(|paid| paid == scratch));
    }

    #[test]
    fn bound_target_presentation_never_keeps_the_previous_name() -> Result<(), &'static str> {
        let key = fastnbt::to_bytes(&Compound::from([(
            "components".to_owned(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".to_owned(),
                Value::Compound(Compound::from([
                    ("paid".to_owned(), Value::Int(7)),
                    (PENDING.to_owned(), Value::Byte(1)),
                    (TARGET.to_owned(), Value::String("Old alias".into())),
                ])),
            )])),
        )]))
        .map_err(|_| "encode")?;
        let named = named_target(key, Some("Actual primary"));
        let mut fields = fastnbt::from_bytes::<Compound>(&named).map_err(|_| "decode")?;
        let tags = custom_data(&mut fields).ok_or("custom")?;
        assert_eq!(
            tags.get(TARGET),
            Some(&Value::String("Actual primary".into()))
        );
        assert!(!tags.contains_key(PENDING));
        assert_eq!(tags.get("paid"), Some(&Value::Int(7)));
        let mut legacy =
            fastnbt::from_bytes::<Compound>(&named_target(named, None)).map_err(|_| "legacy")?;
        let tags = custom_data(&mut legacy).ok_or("custom")?;
        assert!(!tags.contains_key(TARGET));
        assert_eq!(tags.get("paid"), Some(&Value::Int(7)));
        assert!(!valid_name(&"x".repeat(257)));
        Ok(())
    }
}
