//! Self-contained, reversible villager snapshots carried in a registered item.
//! The original mod stores *additional* villager NBT in its custom component;
//! this port stores full native named-root NBT, including the UUID. The host's
//! vanilla restore path rejects a second live entity with that UUID.
//!
//! Do not use Stack::set_data: its compatibility field is limited to 1 KiB,
//! far smaller than a villager with offers, gossip and inventory.

use std::{borrow::Cow, collections::HashMap};

use fastnbt::{ByteArray, Value};

pub const ITEM: &str = "easy_villagers:villager";
pub const VILLAGER: &str = "minecraft:villager";
const COMPONENT: &str = "minecraft:custom_data";
const KEY: &str = "easy_villagers";
const VERSION: i32 = 2;
const LEGACY_VERSION: i32 = 1;
const ENTITY_NAME: &str = "CustomName";
const ITEM_NAME: &str = "minecraft:custom_name";
pub const MAX_NBT: usize = 64 * 1024;

type Compound = HashMap<String, Value>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Missing,
    WrongType,
    InvalidUuid,
    Unsaveable,
    Corrupt,
    TooLarge,
}

fn compound(value: &Value) -> Result<&Compound, Error> {
    match value {
        Value::Compound(value) => Ok(value),
        _ => Err(Error::Corrupt),
    }
}

fn parse(data: &[u8]) -> Result<Compound, Error> {
    if data.is_empty() || data.len() > MAX_NBT {
        return Err(Error::TooLarge);
    }
    fastnbt::from_bytes(data).map_err(|_| Error::Corrupt)
}

fn uuid(fields: &Compound) -> Result<[i32; 4], Error> {
    match fields.get("UUID") {
        Some(Value::IntArray(array)) if array.len() == 4 => {
            let id: [i32; 4] = array
                .iter()
                .copied()
                .collect::<Vec<_>>()
                .try_into()
                .map_err(|_| Error::InvalidUuid)?;
            if id == [0; 4] {
                return Err(Error::InvalidUuid);
            }
            Ok(id)
        }
        _ => Err(Error::InvalidUuid),
    }
}

/// Confirm the capture is a *single* vanilla villager and preserve every
/// unknown saved field (including Offers, VillagerData, Xp, Gossips, Age).
pub fn validate_mob(bytes: &[u8]) -> Result<[i32; 4], Error> {
    let fields = parse(bytes)?;
    if fields.get("id") != Some(&Value::String(VILLAGER.into())) {
        return Err(Error::WrongType);
    }
    if fields.contains_key("Passengers") {
        // The host deliberately excludes passengers in its mob snapshot.
        // Reject an externally supplied payload that would silently lose them.
        return Err(Error::Unsaveable);
    }
    uuid(&fields)
}

/// The exact stack bytes accepted by ItemStack::read_item_stack on the server.
/// Restrict max stack size and retain the native NBT verbatim as a byte array,
/// rather than deserializing and rewriting its unrecognized fields.
pub fn encode_item(mob: &[u8]) -> Result<Vec<u8>, Error> {
    validate_mob(mob)?;
    let custom = Value::Compound(Compound::from([(
        KEY.into(),
        Value::Compound(Compound::from([
            ("version".into(), Value::Int(VERSION)),
            (
                "mob".into(),
                Value::ByteArray(ByteArray::new(mob.iter().map(|byte| *byte as i8).collect())),
            ),
        ])),
    )]));
    let mut components = Compound::from([
        (COMPONENT.into(), custom),
        ("minecraft:max_stack_size".into(), Value::Int(1)),
    ]);
    let mut appearance = parse(mob)?;
    if let Some(name) = appearance.remove(ENTITY_NAME) {
        components.insert(ITEM_NAME.into(), name);
    }
    let data = appearance
        .get("VillagerData")
        .and_then(|value| compound(value).ok());
    let appearance_id = |key, fallback| match data.and_then(|data| data.get(key)) {
        Some(Value::String(id)) if id.len() <= 128 => Value::String(id.clone()),
        _ => Value::String(String::from(fallback)),
    };
    let level = match data.and_then(|data| data.get("level")) {
        Some(Value::Int(level)) => (*level).clamp(1, 5),
        _ => 1,
    };
    let baby = matches!(appearance.get("Age"), Some(Value::Int(age)) if *age < 0);
    components.insert(
        "minecraft:custom_model_data".into(),
        Value::Compound(Compound::from([
            (
                "flags".into(),
                Value::List(vec![Value::Byte(i8::from(baby))]),
            ),
            (
                "floats".into(),
                Value::List(vec![Value::Float(level as f32)]),
            ),
            (
                "strings".into(),
                Value::List(vec![
                    appearance_id("type", "minecraft:plains"),
                    appearance_id("profession", "minecraft:none"),
                ]),
            ),
        ])),
    );
    let item = Compound::from([
        ("id".into(), Value::String(ITEM.into())),
        ("count".into(), Value::Int(1)),
        ("components".into(), Value::Compound(components)),
    ]);
    let bytes = fastnbt::to_bytes(&item).map_err(|_| Error::Corrupt)?;
    if bytes.len() > MAX_NBT {
        return Err(Error::TooLarge);
    }
    Ok(bytes)
}

pub fn decode_item(item: &[u8]) -> Result<Vec<u8>, Error> {
    let fields = parse(item)?;
    if fields.get("id") != Some(&Value::String(ITEM.into())) {
        return Err(Error::WrongType);
    }
    if !matches!(
        fields.get("count"),
        Some(Value::Int(1)) | Some(Value::Byte(1))
    ) {
        return Err(Error::Corrupt);
    }
    let components = compound(fields.get("components").ok_or(Error::Missing)?)?;
    if components
        .get("minecraft:max_stack_size")
        .is_some_and(|maximum| maximum != &Value::Int(1))
    {
        return Err(Error::Corrupt);
    }
    let custom = compound(components.get(COMPONENT).ok_or(Error::Missing)?)?;
    let ours = compound(custom.get(KEY).ok_or(Error::Missing)?)?;
    let legacy = match ours.get("version") {
        Some(Value::Int(VERSION)) => false,
        Some(Value::Int(LEGACY_VERSION)) => true,
        _ => return Err(Error::Corrupt),
    };
    let Some(Value::ByteArray(mob)) = ours.get("mob") else {
        return Err(Error::Corrupt);
    };
    let mob: Vec<u8> = mob.iter().map(|byte| *byte as u8).collect();
    validate_mob(&mob)?;
    // Java VillagerData.loadInto applies the item custom name, including its
    // absence. Legacy capsules did not expose their captured names as components.
    let mut saved = parse(&mob)?;
    let name = match components.get(ITEM_NAME) {
        Some(Value::String(text)) if text.starts_with('{') => {
            // Pumpkin's entity loader treats a leading brace as legacy JSON.
            Some(Value::Compound(Compound::from([(
                "text".into(),
                Value::String(text.clone()),
            )])))
        }
        Some(name @ (Value::String(_) | Value::Compound(_) | Value::List(_))) => Some(name.clone()),
        Some(_) => return Err(Error::Corrupt),
        None if legacy => return Ok(mob),
        None => None,
    };
    if saved.get(ENTITY_NAME) == name.as_ref() {
        return Ok(mob);
    }
    if let Some(name) = name {
        saved.insert(ENTITY_NAME.into(), name);
    } else {
        saved.remove(ENTITY_NAME);
    }
    let updated = fastnbt::to_bytes(&saved).map_err(|_| Error::Corrupt)?;
    validate_mob(&updated)?;
    Ok(updated)
}

/// Older viewers wrote positional armor, which the 26.3 entity loader ignores.
/// Convert it at the release boundary, including capsules recovered by breaking
/// a viewer. Existing named equipment is authoritative if both are present.
pub fn restore_payload(mob: &[u8]) -> Result<Cow<'_, [u8]>, Error> {
    validate_mob(mob)?;
    let mut fields = parse(mob)?;
    if let Some(equipment) = fields.get("equipment") {
        // The native loader can silently ignore malformed equipment. Refuse
        // release before spending the capsule instead of losing those items.
        for value in compound(equipment)?.values() {
            let stack = compound(value)?;
            if stack.is_empty() {
                continue;
            }
            if !matches!(stack.get("id"), Some(Value::String(id)) if id.contains(':') && id != "minecraft:air")
                || !matches!(
                    stack.get("count"),
                    Some(Value::Int(1..=99) | Value::Byte(1..=99))
                )
                || stack
                    .get("components")
                    .is_some_and(|value| !matches!(value, Value::Compound(_)))
            {
                return Err(Error::Corrupt);
            }
        }
        return Ok(Cow::Borrowed(mob));
    }
    if !fields.contains_key("ArmorItems") {
        return Ok(Cow::Borrowed(mob));
    }
    let Some(Value::List(armor)) = fields.remove("ArmorItems") else {
        return Err(Error::Corrupt);
    };
    if armor.len() != 4 {
        return Err(Error::Corrupt);
    }
    let mut equipment = Compound::new();
    for (name, value) in ["feet", "legs", "chest", "head"].into_iter().zip(armor) {
        let stack = compound(&value)?;
        if stack.is_empty() {
            continue;
        }
        if !matches!(stack.get("id"), Some(Value::String(id)) if id.contains(':') && id != "minecraft:air")
            || !matches!(stack.get("count"), Some(Value::Int(1) | Value::Byte(1)))
        {
            return Err(Error::Corrupt);
        }
        equipment.insert(name.into(), value);
    }
    fields.insert("equipment".into(), Value::Compound(equipment));
    let updated = fastnbt::to_bytes(&fields).map_err(|_| Error::Corrupt)?;
    validate_mob(&updated)?;
    Ok(Cow::Owned(updated))
}

/// The source dispenser faces the released villager along its output direction.
/// Keep all other saved state and run the same equipment checks as hand release.
pub fn dispenser_payload(mob: &[u8], facing: u8) -> Result<Vec<u8>, Error> {
    let yaw = match facing {
        0 | 1 => 270.0,
        2 => 180.0,
        3 => 0.0,
        4 => 90.0,
        5 => 270.0,
        _ => return Err(Error::Corrupt),
    };
    let restored = restore_payload(mob)?;
    let mut fields = parse(&restored)?;
    fields.insert(
        "Rotation".into(),
        Value::List(vec![Value::Float(yaw), Value::Float(0.0)]),
    );
    let payload = fastnbt::to_bytes(&fields).map_err(|_| Error::Corrupt)?;
    validate_mob(&payload)?;
    Ok(payload)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fastnbt::IntArray;

    #[test]
    fn dispenser_changes_only_rotation_and_preserves_identity() {
        let original = sample();
        let mut expected = parse(&original).unwrap();
        expected.insert(
            "Rotation".into(),
            Value::List(vec![Value::Float(90.0), Value::Float(0.0)]),
        );
        let payload = dispenser_payload(&original, 4).unwrap();
        assert_eq!(parse(&payload).unwrap(), expected);
        assert_eq!(validate_mob(&payload), validate_mob(&original));
        assert_eq!(dispenser_payload(&original, 6), Err(Error::Corrupt));
    }

    pub fn sample() -> Vec<u8> {
        let offer = Value::Compound(Compound::from([
            ("uses".into(), Value::Int(3)),
            ("maxUses".into(), Value::Int(12)),
            ("xp".into(), Value::Int(5)),
        ]));
        fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String(VILLAGER.into())),
            (
                "UUID".into(),
                Value::IntArray(IntArray::new(vec![1, 2, 3, 4])),
            ),
            ("Age".into(), Value::Int(-2400)),
            ("Xp".into(), Value::Int(144)),
            (
                "VillagerData".into(),
                Value::Compound(Compound::from([
                    (
                        "profession".into(),
                        Value::String("minecraft:librarian".into()),
                    ),
                    ("level".into(), Value::Int(4)),
                ])),
            ),
            (
                "Offers".into(),
                Value::Compound(Compound::from([(
                    "Recipes".into(),
                    Value::List(vec![offer]),
                )])),
            ),
            ("Gossips".into(), Value::List(vec![])),
        ]))
        .unwrap()
    }

    #[test]
    fn preserves_complete_villager_data_through_item_and_cold_reload() {
        let original = sample();
        let first = encode_item(&original).unwrap();
        let reloaded = fastnbt::to_bytes(&parse(&first).unwrap()).unwrap();
        assert_eq!(decode_item(&first).unwrap(), original);
        assert_eq!(decode_item(&reloaded).unwrap(), original);
        assert_eq!(validate_mob(&original).unwrap(), [1, 2, 3, 4]);
    }

    #[test]
    fn capsule_name_follows_item_renames_and_removal_without_losing_legacy_names() {
        let mut resident = parse(&sample()).unwrap();
        let original_name = Value::Compound(Compound::from([
            ("text".into(), Value::String("Ada".into())),
            ("color".into(), Value::String("gold".into())),
        ]));
        resident.insert(ENTITY_NAME.into(), original_name.clone());
        let original = fastnbt::to_bytes(&resident).unwrap();
        let mut item = parse(&encode_item(&original).unwrap()).unwrap();
        let Some(Value::Compound(components)) = item.get_mut("components") else {
            panic!("missing item components");
        };
        assert_eq!(components.get(ITEM_NAME), Some(&original_name));
        components.insert(ITEM_NAME.into(), Value::String("Grace".into()));
        let renamed = decode_item(&fastnbt::to_bytes(&item).unwrap()).unwrap();
        resident.insert(ENTITY_NAME.into(), Value::String("Grace".into()));
        assert_eq!(parse(&renamed).unwrap(), resident);
        let reencoded = parse(&encode_item(&renamed).unwrap()).unwrap();
        assert_eq!(
            compound(&reencoded["components"]).unwrap().get(ITEM_NAME),
            resident.get(ENTITY_NAME)
        );

        let Some(Value::Compound(components)) = item.get_mut("components") else {
            panic!("missing item components");
        };
        components.remove(ITEM_NAME);
        let cleared = decode_item(&fastnbt::to_bytes(&item).unwrap()).unwrap();
        resident.remove(ENTITY_NAME);
        assert_eq!(parse(&cleared).unwrap(), resident);

        let Some(Value::Compound(components)) = item.get_mut("components") else {
            panic!("missing item components");
        };
        let Some(Value::Compound(custom)) = components.get_mut(COMPONENT) else {
            panic!("missing custom data");
        };
        let Some(Value::Compound(payload)) = custom.get_mut(KEY) else {
            panic!("missing capsule data");
        };
        payload.insert("version".into(), Value::Int(LEGACY_VERSION));
        assert_eq!(
            decode_item(&fastnbt::to_bytes(&item).unwrap()).unwrap(),
            original
        );
    }

    #[test]
    fn release_migrates_old_viewer_armor_without_changing_identity_or_other_fields() {
        let mut fields = parse(&sample()).unwrap();
        let helmet = Value::Compound(Compound::from([
            ("id".into(), Value::String("minecraft:iron_helmet".into())),
            ("count".into(), Value::Int(1)),
        ]));
        let mut armor = vec![Value::Compound(Compound::new()); 4];
        armor[3] = helmet.clone();
        fields.insert("ArmorItems".into(), Value::List(armor));
        let legacy = fastnbt::to_bytes(&fields).unwrap();
        let restored = restore_payload(&legacy).unwrap();
        fields.remove("ArmorItems");
        fields.insert(
            "equipment".into(),
            Value::Compound(Compound::from([("head".into(), helmet)])),
        );
        assert_eq!(parse(&restored).unwrap(), fields);
        assert_eq!(validate_mob(&restored), validate_mob(&legacy));

        // Canonical empty equipment must not resurrect stale legacy armor.
        let mut conflict = parse(&legacy).unwrap();
        conflict.insert("equipment".into(), Value::Compound(Compound::new()));
        let conflict = fastnbt::to_bytes(&conflict).unwrap();
        assert_eq!(restore_payload(&conflict).unwrap().as_ref(), conflict);

        let mut broken = parse(&legacy).unwrap();
        broken.insert("ArmorItems".into(), Value::List(vec![]));
        assert_eq!(
            restore_payload(&fastnbt::to_bytes(&broken).unwrap()),
            Err(Error::Corrupt)
        );
    }

    #[test]
    fn rejects_corrupt_or_foreign_capsules_before_any_spend() {
        let original = sample();
        let mut fields = parse(&original).unwrap();
        fields.insert("id".into(), Value::String("minecraft:zombie".into()));
        assert_eq!(
            encode_item(&fastnbt::to_bytes(&fields).unwrap()),
            Err(Error::WrongType)
        );
        fields.insert("id".into(), Value::String(VILLAGER.into()));
        fields.remove("UUID");
        assert_eq!(
            encode_item(&fastnbt::to_bytes(&fields).unwrap()),
            Err(Error::InvalidUuid)
        );
        assert_eq!(decode_item(&[0, 1, 2]), Err(Error::Corrupt));
        assert_eq!(encode_item(&vec![0; MAX_NBT + 1]), Err(Error::TooLarge));
    }

    #[test]
    fn release_refuses_malformed_canonical_equipment_without_falling_back() {
        let mut fields = parse(&sample()).unwrap();
        fields.insert("equipment".into(), Value::String("broken".into()));
        assert_eq!(
            restore_payload(&fastnbt::to_bytes(&fields).unwrap()),
            Err(Error::Corrupt)
        );
        fields.insert(
            "equipment".into(),
            Value::Compound(Compound::from([(
                "head".into(),
                Value::Compound(Compound::from([
                    ("id".into(), Value::String("minecraft:iron_helmet".into())),
                    ("count".into(), Value::Int(0)),
                ])),
            )])),
        );
        assert_eq!(
            restore_payload(&fastnbt::to_bytes(&fields).unwrap()),
            Err(Error::Corrupt)
        );
        fields.insert(
            "equipment".into(),
            Value::Compound(Compound::from([(
                "mainhand".into(),
                Value::Compound(Compound::from([
                    ("id".into(), Value::String("minecraft:bread".into())),
                    ("count".into(), Value::Int(3)),
                ])),
            )])),
        );
        let valid = fastnbt::to_bytes(&fields).unwrap();
        assert_eq!(restore_payload(&valid).unwrap().as_ref(), valid);
    }

    #[test]
    fn rejects_passengers_to_prevent_silent_loss() {
        let mut fields = parse(&sample()).unwrap();
        fields.insert("Passengers".into(), Value::List(vec![]));
        assert_eq!(
            encode_item(&fastnbt::to_bytes(&fields).unwrap()),
            Err(Error::Unsaveable)
        );
    }

    #[test]
    fn rejects_capsule_stacks_without_a_single_item_limit() {
        let mut fields: Compound = fastnbt::from_bytes(&encode_item(&sample()).unwrap()).unwrap();
        if let Some(Value::Compound(components)) = fields.get_mut("components") {
            components.remove("minecraft:max_stack_size");
        }
        assert!(decode_item(&fastnbt::to_bytes(&fields).unwrap()).is_ok());
        if let Some(Value::Compound(components)) = fields.get_mut("components") {
            components.insert("minecraft:max_stack_size".into(), Value::Int(64));
        }
        assert_eq!(
            decode_item(&fastnbt::to_bytes(&fields).unwrap()),
            Err(Error::Corrupt)
        );
    }
}
