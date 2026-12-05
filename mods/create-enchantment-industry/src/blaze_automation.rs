//! Machine-side proposals for the Fabric 2.5.4 mechanical arm interaction
//! points. Modern machines do not expose Fabric sided item storage or a
//! DirectBeltInputBehaviour; Classic also accepts direct belt input. The arm provider must commit against the exact
//! machine preimage before it changes its carried stack.
use crate::{blaze_enchanting, blaze_forger, blaze_fuel, classic_enchanting};
use fastnbt::Value;
use std::collections::HashMap;

type Tag = HashMap<String, Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Machine {
    Enchanter,
    Forger,
    Classic,
}

/// One accepted item, plus the complete replacement machine state.
pub struct ArmInsertion {
    pub state: u32,
    pub entity: Vec<u8>,
    pub returned: Option<Vec<u8>>,
}

pub(crate) fn arm_insert(
    state: u32,
    saved: &[u8],
    stack: &[u8],
) -> Option<moddedmc_api::services::create_arm_io::Insertion> {
    let result = propose_arm_insert(state, saved, stack)?;
    Some(moddedmc_api::services::create_arm_io::Insertion {
        state: result.state,
        entity: result.entity,
        returned: result.returned,
    })
}

/// The arm fuel path has priority over the processing inventory, including
/// when a recognized fuel does not fit.
pub fn propose_arm_insert(state: u32, saved: &[u8], stack: &[u8]) -> Option<ArmInsertion> {
    let (machine, face, heat) = blaze_fuel::kind(state)?;
    if machine == Machine::Classic && !classic_enchanting::enabled() {
        return None;
    }
    let mut data: Tag = fastnbt::from_bytes(saved).ok()?;
    let item: Tag = fastnbt::from_bytes(stack).ok()?;
    let Value::String(id) = item.get("id")? else {
        return None;
    };
    let Value::Int(count) = *item.get("count")? else {
        return None;
    };
    match blaze_fuel::arm_fuel(machine, &mut data, heat, id, count) {
        blaze_fuel::ArmFuel::Rejected => None,
        blaze_fuel::ArmFuel::NotFuel => Some(ArmInsertion {
            state,
            entity: propose_insert(machine, heat == 3, saved, stack)?,
            returned: None,
        }),
        blaze_fuel::ArmFuel::Accepted { heat, returned } => {
            let returned = match returned {
                Some(id) => Some(
                    fastnbt::to_bytes(&Tag::from([
                        ("id".into(), Value::String(id.into())),
                        ("count".into(), Value::Int(1)),
                    ]))
                    .ok()?,
                ),
                None => None,
            };
            Some(ArmInsertion {
                state: blaze_fuel::state(machine, face, heat)?,
                entity: fastnbt::to_bytes(&data).ok()?,
                returned,
            })
        }
    }
}

pub fn propose_arm_extract(state: u32, saved: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let (machine, _, heat) = blaze_fuel::kind(state)?;
    propose_extract(machine, heat == 3, saved)
}

/// Returns the replacement NBT when exactly one offered item is accepted.
/// Failed or speculative offers do not mutate either supplied snapshot.
/// The arm provider handles recognized fuels before invoking this function.
pub fn propose_insert(
    machine: Machine,
    special: bool,
    saved: &[u8],
    stack: &[u8],
) -> Option<Vec<u8>> {
    let mut data: Tag = fastnbt::from_bytes(saved).ok()?;
    let item: Tag = fastnbt::from_bytes(stack).ok()?;
    let accepted = match machine {
        Machine::Enchanter => blaze_enchanting::automation_insert(&mut data, item, special),
        Machine::Forger => blaze_forger::automation_insert(&mut data, item, special),
        Machine::Classic => classic_enchanting::automation_insert(&mut data, item, special),
    };
    if accepted {
        fastnbt::to_bytes(&data).ok()
    } else {
        None
    }
}

/// Returns the one extracted stack and replacement machine NBT. A provider
/// may inspect the proposal without committing either value.
pub fn propose_extract(
    machine: Machine,
    special: bool,
    saved: &[u8],
) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut data: Tag = fastnbt::from_bytes(saved).ok()?;
    let item = match machine {
        Machine::Enchanter => blaze_enchanting::automation_extract(&mut data),
        Machine::Forger => blaze_forger::automation_extract(&mut data, special),
        Machine::Classic => classic_enchanting::automation_extract(&mut data, special),
    }?;
    Some((
        fastnbt::to_bytes(&item).ok()?,
        fastnbt::to_bytes(&data).ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(tag: &Tag) -> Vec<u8> {
        fastnbt::to_bytes(tag).unwrap()
    }
    fn stack(id: &str, count: i32) -> Tag {
        Tag::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ])
    }
    fn enchanted(id: &str, stored: bool) -> Tag {
        let mut stack = stack(id, 1);
        stack.insert(
            "components".into(),
            Value::Compound(Tag::from([(
                if stored {
                    "minecraft:stored_enchantments"
                } else {
                    "minecraft:enchantments"
                }
                .into(),
                Value::Compound(Tag::from([("minecraft:efficiency".into(), Value::Int(4))])),
            )])),
        );
        stack
    }
    fn read(bytes: &[u8]) -> Tag {
        fastnbt::from_bytes(bytes).unwrap()
    }
    const NORMAL: &str = "create_enchantment_industry:enchanting_template";
    const SUPER: &str = "create_enchantment_industry:super_enchanting_template";

    #[test]
    fn enchanter_proposal_survives_reload_and_protects_active_item() {
        let mut data = Tag::from([
            ("EnchantingLevel".into(), Value::Int(30)),
            ("Seed".into(), Value::Long(0)),
        ]);
        let original = bytes(&data);
        let mut book = stack("minecraft:book", 4);
        book.insert(
            "components".into(),
            fastnbt::nbt!({"minecraft:custom_data":{"Marker":7}}),
        );
        let offered = bytes(&book);
        let next = propose_insert(Machine::Enchanter, false, &original, &offered).unwrap();
        assert_eq!(read(&original), data);
        assert_eq!(read(&offered), book);
        assert!(propose_insert(Machine::Enchanter, false, &next, &offered).is_none());
        let (item, cleared) = propose_extract(Machine::Enchanter, false, &next).unwrap();
        book.insert("count".into(), Value::Int(1));
        assert_eq!(read(&item), book);
        assert!(propose_extract(Machine::Enchanter, false, &cleared).is_none());
        data = read(&next);
        let mut amounts = [400, 0];
        assert!(blaze_enchanting::tick(&mut data, &mut amounts, 1, false, false).changed());
        assert!(propose_extract(Machine::Enchanter, false, &bytes(&data)).is_none());
        for _ in 0..201 {
            assert!(blaze_enchanting::tick(&mut data, &mut amounts, 1, false, false).changed());
        }
        let (output, cleared) = propose_extract(Machine::Enchanter, false, &bytes(&data)).unwrap();
        assert_eq!(
            read(&output)["id"],
            Value::String("minecraft:enchanted_book".into())
        );
        assert_eq!(amounts, [79, 0]);
        assert!(propose_extract(Machine::Enchanter, false, &cleared).is_none());
    }

    #[test]
    fn forger_apply_routes_addition_first_and_keeps_valid_pair_until_processed() {
        let data = bytes(&Tag::from([("ForgingMode".into(), Value::Int(1))]));
        let addition = bytes(&enchanted(NORMAL, true));
        let wrong = bytes(&enchanted(SUPER, true));
        assert!(propose_insert(Machine::Forger, false, &data, &wrong).is_none());
        let data = propose_insert(Machine::Forger, false, &data, &addition).unwrap();
        assert!(read(&data).contains_key("Input1"));
        assert!(!read(&data).contains_key("Input0"));
        assert!(propose_extract(Machine::Forger, false, &data).is_none());
        assert!(propose_insert(Machine::Forger, false, &data, &addition).is_none());
        let target = bytes(&enchanted("minecraft:diamond_pickaxe", false));
        let data = propose_insert(Machine::Forger, false, &data, &target).unwrap();
        assert!(propose_extract(Machine::Forger, false, &data).is_none());
        let mut data = read(&data);
        let mut amounts = [55, 0];
        assert!(blaze_forger::tick(&mut data, &mut amounts, 1, false, false).changed());
        assert!(propose_extract(Machine::Forger, false, &bytes(&data)).is_none());
        for _ in 0..200 {
            assert_eq!(
                blaze_forger::tick(&mut data, &mut amounts, 1, false, false),
                crate::blaze_cues::TickOutcome::Changed
            );
        }
        assert_eq!(
            blaze_forger::tick(&mut data, &mut amounts, 1, false, false),
            crate::blaze_cues::TickOutcome::Completed
        );
        assert_eq!(
            blaze_forger::tick(&mut data, &mut amounts, 1, false, false),
            crate::blaze_cues::TickOutcome::Idle
        );
        let saved = bytes(&data);
        assert!(propose_insert(Machine::Forger, false, &saved, &addition).is_none());
        let (output, cleared) = propose_extract(Machine::Forger, false, &saved).unwrap();
        let actual = read(&output);
        let expected = fastnbt::nbt!({"minecraft:enchantments":{"minecraft:efficiency":5}});
        assert_eq!(actual["components"], expected);
        assert_eq!(amounts, [0, 0]);
        assert!(propose_extract(Machine::Forger, false, &cleared).is_none());
    }

    #[test]
    fn forger_recovers_invalid_pair_and_prioritizes_secondary_output() {
        let data = bytes(&Tag::new());
        let blank = bytes(&stack(NORMAL, 4));
        let data = propose_insert(Machine::Forger, false, &data, &blank).unwrap();
        assert!(propose_insert(Machine::Forger, false, &data, &blank).is_none());
        let (item, cleared) = propose_extract(Machine::Forger, false, &data).unwrap();
        assert_eq!(read(&item), stack(NORMAL, 1));
        let data = propose_insert(
            Machine::Forger,
            false,
            &cleared,
            &bytes(&stack("minecraft:stick", 1)),
        )
        .unwrap();
        let data = propose_insert(
            Machine::Forger,
            false,
            &data,
            &bytes(&stack("minecraft:stone", 1)),
        )
        .unwrap();
        let (item, next) = propose_extract(Machine::Forger, false, &data).unwrap();
        assert_eq!(read(&item), stack("minecraft:stone", 1));
        assert!(propose_extract(Machine::Forger, false, &next).is_none());

        let data = Tag::from([
            (
                "Output0".into(),
                Value::Compound(stack("minecraft:diamond_pickaxe", 1)),
            ),
            ("Output1".into(), Value::Compound(enchanted(NORMAL, true))),
        ]);
        let (item, next) = propose_extract(Machine::Forger, false, &bytes(&data)).unwrap();
        assert_eq!(read(&item), enchanted(NORMAL, true));
        let (item, cleared) = propose_extract(Machine::Forger, false, &next).unwrap();
        assert_eq!(read(&item), stack("minecraft:diamond_pickaxe", 1));
        assert!(propose_extract(Machine::Forger, false, &cleared).is_none());
    }

    #[test]
    fn extract_mode_accepts_matching_blank_template_first() {
        let data = bytes(&Tag::from([("ForgingMode".into(), Value::Int(2))]));
        let template = bytes(&stack(SUPER, 2));
        assert!(propose_insert(Machine::Forger, false, &data, &template).is_none());
        let data = propose_insert(Machine::Forger, true, &data, &template).unwrap();
        assert_eq!(read(&data)["Input1"], Value::Compound(stack(SUPER, 1)));
        assert!(propose_extract(Machine::Forger, true, &data).is_none());
        assert!(
            propose_insert(
                Machine::Forger,
                true,
                &data,
                &bytes(&stack("minecraft:stick", 1))
            )
            .is_none()
        );
        let source = bytes(&enchanted("minecraft:diamond_pickaxe", false));
        let data = propose_insert(Machine::Forger, true, &data, &source).unwrap();
        assert!(read(&data).contains_key("Input0"));
        assert!(propose_extract(Machine::Forger, true, &data).is_none());
    }
}
