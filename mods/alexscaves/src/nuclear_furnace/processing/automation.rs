//! Route the original sided inventory on every active part to the same furnace.
use std::sync::OnceLock;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    containers::{self, MixedItemTransfer},
    content::{EntitySnapshot, World},
    inventory_menu,
    item_input::{self, HopperTransfer, Offer, OutputQuery, Take},
    multi_entity_cas::Participant,
    stacks,
};

use crate::release_layouts::{FURNACE_OUTPUT, FURNACE_PORT};

use super::{
    ACCESS, COMPONENT, CORE, Furnace, MENU, consume, core_at, count, output_stack, read_slot,
    recipe_input, recipes, same_preimage, schedule, states,
};

static HOPPERS: OnceLock<MixedItemTransfer> = OnceLock::new();
const BLOCKS: [&str; 2] = [CORE, COMPONENT];

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let io = item_input::require()?;
    io.require_hopper_transfer()?;
    io.require_output()?;
    io.require_output_candidates()?;
    let _ = HOPPERS.set(containers::require_ticking_mixed_item_transfer()?);
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let io = item_input::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    io.register(registry, &BLOCKS, |offer| receive(offer, None))?;
    io.register_outputs(
        registry,
        BLOCKS.map(|block| (block, FURNACE_OUTPUT.advertised())),
        |take| extract(take, None),
    )?;
    io.register_output_candidates(registry, &BLOCKS, candidates)?;
    io.register_hopper_transfer(registry, &BLOCKS, |request| {
        request.dispatch(receive, extract)
    })
}

fn endpoint(world: World<'_>, position: Pos, state: u32) -> Option<(Pos, EntitySnapshot, usize)> {
    if super::super::read(world, &[position])[0] != state {
        return None;
    }
    let pos = core_at(world, position, state)?;
    let snapshot = world.entity_snapshot(pos)?;
    let facing = states()?
        .cores
        .iter()
        .position(|&id| id == snapshot.state)?;
    Some((pos, snapshot, facing))
}

fn candidates(query: OutputQuery<'_>, visitor: &mut dyn FnMut(u32)) {
    if let Some((_, _, facing)) = endpoint(query.world, query.position, query.state) {
        for &slot in FURNACE_PORT.slots(facing, query.face) {
            visitor(slot as u32);
        }
    }
}

fn receive(offer: Offer<'_>, hopper: Option<&HopperTransfer<'_>>) -> u32 {
    (|| {
        let (pos, snapshot, facing) = endpoint(offer.world, offer.position, offer.state)?;
        let slot = FURNACE_PORT.input(facing, offer.face)?;
        let offered = read_slot(Some(offer.stack))??;
        if count(&offered) != 1 {
            return None;
        }
        if FURNACE_PORT.requires_recipe(slot) {
            let Value::String(id) = offered.get("id")? else {
                return None;
            };
            recipes::mode().find(offer.world, id, offer.stack)?;
        }
        // The release's sided intake does not run the GUI's material filters.
        // Incorrect stacks on the barrel or rod side remain physically unpaid.
        let mut furnace = Furnace::load(&snapshot.nbt)?;
        let combined = output_stack(stacks::require().ok()?, &furnace.slots[slot], offered)?;
        if !offer.simulate {
            if FURNACE_PORT.requires_recipe(slot)
                && recipe_input(furnace.slots[slot].as_ref()) != recipe_input(Some(&combined))
            {
                super::SavedFields::set_cook_time(&mut furnace.nbt, 0);
            }
            furnace.slots[slot] = Some(combined);
            if !settle(offer.world, pos, &snapshot, &furnace, hopper)? {
                return None;
            }
        }
        Some(1)
    })()
    .unwrap_or(0)
}

fn extract(take: Take<'_>, hopper: Option<&HopperTransfer<'_>>) -> Option<Vec<u8>> {
    let (pos, snapshot, facing) = endpoint(take.world, take.position, take.state)?;
    let slot = usize::try_from(take.slot).ok()?;
    if !FURNACE_PORT.slots(facing, take.face).contains(&slot) {
        return None;
    }
    let mut furnace = Furnace::load(&snapshot.nbt)?;
    let mut item = furnace.slots[slot].clone()?;
    item.insert("count".into(), Value::Int(1));
    let item = Some(item);
    if let Some(expected) = take.expected {
        if !same_preimage(&item, Some(expected))? {
            return None;
        }
        consume(&mut furnace.slots[slot]);
        if !settle(take.world, pos, &snapshot, &furnace, hopper)? {
            return None;
        }
    }
    fastnbt::to_bytes(item.as_ref()?).ok()
}

fn settle(
    world: World<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    furnace: &Furnace,
    hopper: Option<&HopperTransfer<'_>>,
) -> Option<bool> {
    let after = furnace.bytes()?;
    let saved = inventory_menu::require_managed().ok()?.mutate(
        world,
        *MENU.get()?,
        before.incarnation,
        &ACCESS,
        &furnace.menu()?,
        || {
            let Some(hopper) = hopper else {
                return world.compare_entity(pos, before, &after);
            };
            HOPPERS.get().is_some_and(|cas| {
                cas.compare_at(
                    world,
                    hopper.hopper,
                    containers::NO_FACE,
                    hopper.hopper_slot,
                    hopper.hopper_state,
                    hopper.expected,
                    hopper.item,
                    hopper.output_slot.is_some(),
                    &[Participant {
                        position: pos,
                        expected: before,
                        replacement: &after,
                    }],
                )
            })
        },
    );
    if saved {
        schedule(world, pos);
    }
    Some(saved)
}

#[cfg(test)]
mod tests {
    use super::{
        super::{BARREL, INPUT, OUTPUT, ROD, WASTE},
        FURNACE_PORT,
    };

    const HORIZONTAL: [u8; 4] = [2, 5, 3, 4];

    #[test]
    fn sided_slots_rotate_and_down_keeps_the_two_outputs_ordered() {
        for (facing, direction) in HORIZONTAL.into_iter().enumerate() {
            assert_eq!(FURNACE_PORT.slots(facing, 0), [OUTPUT, WASTE]);
            assert_eq!(FURNACE_PORT.slots(facing, 1), [INPUT]);
            assert_eq!(FURNACE_PORT.slots(facing, direction), [INPUT]);
            assert_eq!(
                FURNACE_PORT.slots(facing, HORIZONTAL[(facing + 2) % 4]),
                [INPUT]
            );
            assert_eq!(
                FURNACE_PORT.slots(facing, HORIZONTAL[(facing + 1) % 4]),
                [BARREL]
            );
            assert_eq!(
                FURNACE_PORT.slots(facing, HORIZONTAL[(facing + 3) % 4]),
                [ROD]
            );
            assert!(FURNACE_PORT.slots(facing, u8::MAX).is_empty());
        }
    }
}
