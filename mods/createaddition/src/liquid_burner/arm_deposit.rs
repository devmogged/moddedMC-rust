//! CAArmInteractions.LiquidBlazeBurnerPoint: deposit only, without forceOverflow.
use super::*;
use moddedmc_api::{
    crafting,
    services::create_arm::{self, ArmDeposits, Deposit},
};

static ARM: OnceLock<ArmDeposits> = OnceLock::new();
static CRAFTING: OnceLock<crafting::Crafting> = OnceLock::new();

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = ARM.set(create_arm::require()?);
    let _ = CRAFTING.set(crafting::require()?);
    Ok(())
}

pub(super) fn declare(selector: &str) -> bool {
    ARM.get()
        .is_some_and(|arm| arm.declare_state(selector, deposit))
}

fn bucket_fluid(id: &str) -> Option<&'static str> {
    match id {
        "minecraft:lava_bucket" => Some("minecraft:lava"),
        "createaddition:seed_oil_bucket" => Some("createaddition:seed_oil"),
        "createaddition:bioethanol_bucket" => Some("createaddition:bioethanol"),
        _ => None,
    }
}

fn solid_recipe(id: &str, stack: &[u8]) -> Option<Recipe> {
    let tags = TAGS.get()?;
    if tags.contains("item", "create:blaze_burner_fuel/special", id) {
        Some(Recipe {
            burn_time: 3200,
            fuel: Fuel::Special,
        })
    } else if let Some((duration, _)) = STACKS.get()?.fuel(stack) {
        Some(Recipe {
            burn_time: duration.min(i32::MAX as u32) as i32,
            fuel: Fuel::Normal,
        })
    } else if tags.contains("item", "create:blaze_burner_fuel/regular", id) {
        Some(Recipe {
            burn_time: 1600,
            fuel: Fuel::Normal,
        })
    } else {
        None
    }
}

fn bucket() -> Option<Vec<u8>> {
    fastnbt::to_bytes(&Tag::from([
        ("id".into(), Value::String("minecraft:bucket".into())),
        ("count".into(), Value::Int(1)),
    ]))
    .ok()
}

fn deposit(world: World<'_>, pos: Pos, stack: &[u8], simulate: bool) -> Option<Deposit> {
    let input = fastnbt::from_bytes::<Tag>(stack).ok()?;
    let Value::String(id) = input.get("id")? else {
        return None;
    };
    let stacks = *STACKS.get()?;
    let count = stacks.info(stack)?.count;
    // Creative cake succeeds in tryInsert but does not shrink the copied input.
    // The release's arm therefore sees no accepted items in simulation.
    if count == 0 || id == "create:creative_blaze_cake" {
        return None;
    }
    let (old, mut spec, data, mut burner) = snapshot(world, pos)?;
    let previous_heat = spec.heat;
    let filled =
        bucket_fluid(id).is_some_and(|fluid| recipe(fluid).is_some() && burner.fill_bucket(fluid));
    let remainder = if filled {
        Some(bucket()?)
    } else {
        // In contrast to player use, the source arm passes forceOverflow=false.
        if !burner.insert_fuel(solid_recipe(id, stack)?, false) {
            return None;
        }
        spec.heat = burner.heat();
        CRAFTING.get()?.remainder(stack).filter(|b| !b.is_empty())
    };
    if let Some(bytes) = &remainder
        && (bytes.len() > stacks::MAX_STACK_BYTES
            || stacks.info(bytes).is_none_or(|info| info.count == 0))
    {
        return None;
    }
    if simulate {
        return Some(Deposit {
            consumed: 1,
            replacement: None,
        });
    }
    let mut expected = data.clone();
    burner.save(&mut expected);
    if !commit(world, pos, &old, data, &burner, spec) {
        return None;
    }
    // A single consumed input leaves its container in the claw. With residual
    // input, the released point drops the returned container at the burner.
    if count > 1
        && let Some(bytes) = &remainder
        && stacks
            .spawn(
                world,
                [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
                [0.0; 3],
                bytes,
            )
            .is_none()
    {
        if let Some(current) = world.entity_snapshot(pos)
            && current.incarnation == old.incarnation
            && Some(current.state) == spec.state()
            && fastnbt::from_bytes::<Tag>(&current.nbt).ok().as_ref() == Some(&expected)
            && world.compare_entity(pos, &current, &old.nbt)
        {
            world.compare_state(pos, current.state, old.state);
        }
        return None;
    }
    if filled {
        fuel_sound(world, pos, "minecraft:item.bucket.empty", 0.75);
    } else {
        refuel_sound(world, pos, previous_heat != spec.heat);
        particles::burst(world, pos, burner.fuel == Fuel::Special);
    }
    Some(Deposit {
        consumed: 1,
        replacement: remainder.filter(|_| count == 1),
    })
}
