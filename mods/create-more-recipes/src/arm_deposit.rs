//! The release's CMRArmInteractionPointTypes.BlazeBurnerPoint.
use moddedmc_api::services::create_arm::{self, Deposit};

use super::*;

pub(super) fn register() -> Result<(), RegistrationError> {
    let arm = create_arm::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for facing in FACES {
        for heat in HEATS {
            if !arm.declare_state(
                &format!("{COOLER}[facing={facing},snowman={heat}]"),
                deposit,
            ) {
                return Err(RegistrationError::InvalidDefinition);
            }
        }
    }
    Ok(())
}

fn plan_fuel(mut cooler: Cooler, id: &str, tagged: impl Fn(&str, &str) -> bool) -> Option<Cooler> {
    // tryInsert returns success for the creative cake without shrinking the
    // copied input. The arm's simulation sees the original cake unchanged,
    // so it never schedules that deposit. Player use still cycles the cooler.
    if id == CREATIVE_BLAZE_CAKE {
        return None;
    }
    let fuel = if tagged("cmr:snowman_cooler_fuel/special", id) {
        Fuel::Special
    } else if tagged("cmr:snowman_cooler_fuel/regular", id) {
        Fuel::Normal
    } else {
        return None;
    };
    // The source passes forceOverflow=false, including for normal fuel.
    cooler.refuel(fuel, false, false).then_some(cooler)
}

fn deposit(world: World<'_>, pos: Pos, stack: &[u8], simulate: bool) -> Option<Deposit> {
    let Value::Compound(input) = fastnbt::from_bytes::<Value>(stack).ok()? else {
        return None;
    };
    let Value::String(id) = input.get("id")? else {
        return None;
    };
    let count = match input.get("count") {
        None => 1,
        Some(Value::Int(count)) => *count,
        Some(Value::Byte(count)) => i32::from(*count),
        Some(Value::Short(count)) => i32::from(*count),
        _ => return None,
    };
    if count <= 0 {
        return None;
    }
    let mut state = [UNLOADED_STATE];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    let &(facing, heat) = states().by_id.get(&state[0])?;
    let tags = TAGS.get()?;
    let mut locked = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    // Avoid even creating a cached entry during simulation.
    let before = locked
        .as_ref()
        .and_then(|worlds| worlds.get(&world.id()))
        .and_then(|entries| entries.coolers.get(&pos))
        .copied()
        .unwrap_or_else(|| CoolerEntry::load(world, pos, facing, heat));
    let mut next = before;
    next.cooler = plan_fuel(before.cooler, id, |tag, item| {
        tags.contains("item", tag, item)
    })?;
    // Use the native crafting remainder (including all components), with
    // the explicit upstream powder snow bucket fallback.
    let remainder = CRAFTING
        .get()?
        .remainder(stack)
        .filter(|bytes| !bytes.is_empty())
        .or_else(|| {
            (id == "minecraft:powder_snow_bucket")
                .then(|| item_nbt("minecraft:bucket"))
                .flatten()
        });
    if let Some(bytes) = &remainder
        && (bytes.len() > stacks::MAX_STACK_BYTES
            || STACKS.get()?.info(bytes).is_none_or(|info| info.count == 0))
    {
        return None;
    }
    if simulate {
        return Some(Deposit {
            consumed: 1,
            replacement: None,
        });
    }
    if !next.save(world, pos) {
        return None;
    }
    // If the arm still has fuel, the source drops the container at the
    // cooler rather than replacing that residual stack.
    if count > 1
        && let Some(bytes) = &remainder
        && STACKS
            .get()
            .and_then(|stacks| stacks.spawn(world, center(pos), [0.0; 3], bytes))
            .is_none()
    {
        let mut restored = before;
        restored.save(world, pos);
        return None;
    }
    next.update_state(world, pos);
    locked
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default()
        .coolers
        .insert(pos, next);
    if let Some(effects) = EFFECTS.get() {
        let _ = effects.play_sound(
            world,
            center(pos),
            "minecraft:entity.blaze.shoot",
            effects::SOUND_BLOCKS,
            0.2,
            0.85,
        );
        if before.cooler.heat() != next.cooler.heat() {
            let _ = effects.play_sound(
                world,
                center(pos),
                "minecraft:block.snow.fall",
                effects::SOUND_BLOCKS,
                0.2,
                1.0,
            );
        }
    }
    Some(Deposit {
        consumed: 1,
        replacement: remainder.filter(|_| count == 1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tagged(tag: &str, id: &str) -> bool {
        match tag {
            "cmr:snowman_cooler_fuel/special" => id == FROZEN_CAKE,
            "cmr:snowman_cooler_fuel/regular" => {
                matches!(id, "minecraft:snow_block" | "minecraft:powder_snow_bucket")
            }
            _ => false,
        }
    }

    #[test]
    fn arm_refuses_overflow_downgrades_and_creative_cake() {
        let idle = Cooler::default();
        let normal = plan_fuel(idle, "minecraft:snow_block", tagged).unwrap();
        assert_eq!(idle, Cooler::default());
        assert_eq!(normal.remaining, 1600);
        assert!(plan_fuel(normal, "minecraft:powder_snow_bucket", tagged).is_none());
        let threshold = Cooler::restore(Fuel::Normal as i32, 500, false, Heat::Cooling);
        assert_eq!(
            plan_fuel(threshold, "minecraft:powder_snow_bucket", tagged)
                .unwrap()
                .remaining,
            2100
        );
        let special = plan_fuel(normal, FROZEN_CAKE, tagged).unwrap();
        assert_eq!(special.remaining, 3200);
        assert!(plan_fuel(special, "minecraft:snow_block", tagged).is_none());
        assert!(plan_fuel(idle, CREATIVE_BLAZE_CAKE, tagged).is_none());
        assert!(plan_fuel(idle, "minecraft:coal", tagged).is_none());
        let mut creative = idle;
        creative.apply_creative_fuel();
        assert!(plan_fuel(creative, FROZEN_CAKE, tagged).is_none());
    }
}
