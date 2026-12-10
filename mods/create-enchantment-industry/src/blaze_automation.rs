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
