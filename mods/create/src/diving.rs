//! Create 6.0.10 worn diving helmets using the native water/air state.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{self, ENTITY_ALIVE},
    carried_item_ticks::{self, CarriedItem, InventoryTick},
    effects, enchantments,
    entities::{self, EntitiesExtension},
    mobs, player_transactions, worn_armor,
};

const COPPER_HELMET: &str = "create:copper_diving_helmet";
const NETHERITE_HELMET: &str = "create:netherite_diving_helmet";
const HEAD: u32 = 39;
const LIVING_MAX_AIR: i32 = 300;
const TICKS_PER_SECOND: i64 = 20;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    carried_item_ticks::require()?;
    effects::require()?.require_effect_flags()?;
    enchantments::require()?.require_intrinsic_levels()?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::WaterContact)?;
    entities.require_extension(EntitiesExtension::PlayerInventory)?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ticks = carried_item_ticks::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let levels = enchantments::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for helmet in [COPPER_HELMET, NETHERITE_HELMET] {
        ticks.register::<DivingHelmet>(registry, helmet)?;
        levels.add_intrinsic_level(registry, "minecraft:aqua_affinity", helmet, 1)?;
    }
    if let Ok(protection) = worn_armor::require_fire_immunity() {
        protection.qualify(registry, NETHERITE_HELMET, netherite_suit_qualifies)?;
    }
    if let Ok(motion) = worn_armor::require_fluid_motion() {
        motion.adjust(registry, adjust_boots)?;
        if motion.require_swim_start().is_ok() {
            motion.block_swim_start(registry, blocks_new_swim)?;
        }
    }
    Ok(())
}

fn netherite_suit_qualifies(armor: worn_armor::ArmorSet<'_>) -> bool {
    crate::release_armor::fire_resistant(armor.head)
        && crate::backtank::charged_fire_resistant_source(armor.chest)
        && crate::release_armor::protective_fire_armor(armor.legs, "legs")
        && crate::release_armor::protective_fire_armor(armor.feet, "feet")
}

fn blocks_new_swim(feet: &str) -> bool {
    matches!(feet, "create:copper_diving_boots" | "create:netherite_diving_boots")
}

fn adjust_boots(feet: &str, frame: &mut abi::WornFluidFrame) -> bool {
    const COPPER_BOOTS: &str = "create:copper_diving_boots";
    const NETHERITE_BOOTS: &str = "create:netherite_diving_boots";
    let flags = frame.flags;
    let has = |flag| flags & flag != 0;
    let [mut x, mut y, mut z] = frame.velocity;
    match frame.phase {
        abi::WORN_FLUID_WATER_BEFORE_TRAVEL
            if matches!(feet, COPPER_BOOTS | NETHERITE_BOOTS)
                && !has(abi::WORN_FLUID_SWIMMING | abi::WORN_FLUID_FLYING) =>
        {
            let supported = has(abi::WORN_FLUID_GROUND | abi::WORN_FLUID_VERTICAL_COLLISION);
            if has(abi::WORN_FLUID_JUMP) && supported {
                y += 0.5;
                frame.flags &= !abi::WORN_FLUID_GROUND;
            } else {
                y -= f64::from(0.05_f32);
                if supported {
                    frame.flags |= abi::WORN_FLUID_GROUND;
                }
            }
            if (x * x + z * z).sqrt() < f64::from(0.145_f32)
                && (frame.forward > 0.0 || frame.strafe != 0.0)
                && !has(abi::WORN_FLUID_CROUCH)
            {
                x *= f64::from(1.3_f32);
                z *= f64::from(1.3_f32);
            }
        }
        abi::WORN_FLUID_LAVA_AFTER_MOVE if feet == NETHERITE_BOOTS => {
            let ground = has(abi::WORN_FLUID_GROUND);
            let base_scale = if y < 0.0 {
                (2.5 - 2.0 * y.abs()).max(0.0)
            } else {
                1.0
            };
            let vertical = if ground {
                base_scale
            } else if has(abi::WORN_FLUID_JUMP) && has(abi::WORN_FLUID_PREVIOUS_LAVA_FLOOR) {
                if y == 0.0 {
                    0.0
                } else if has(abi::WORN_FLUID_EYES_IN_LAVA) {
                    1.0 / y
                } else {
                    0.5 / y
                }
            } else if y > 0.0 {
                1.3
            } else {
                base_scale
            };
            let horizontal = if ground && has(abi::WORN_FLUID_SPRINT) {
                1.85
            } else {
                1.75
            };
            x *= horizontal;
            y *= vertical;
            z *= horizontal;
        }
        _ => return false,
    }
    frame.velocity = [x, y, z];
    true
}

struct DivingHelmet;

impl CarriedItem for DivingHelmet {
    fn inventory_tick(event: InventoryTick<'_>) {
        let InventoryTick {
            world,
            player,
            slot,
            ..
        } = event;
        // Native eyes, not just a wet body. In water, the release gives priority
        // to living entities that can already breathe. Lava is a different branch.
        if slot != HEAD || player.flags() & ENTITY_ALIVE == 0 {
            return;
        }
        let Some((_, submerged, lava)) = player.water_contact() else {
            return;
        };
        if !submerged && !lava {
            return;
        }
        let (Ok(mobs), Ok(effects), Some(time), Some(air)) = (
            mobs::require(),
            effects::require(),
            world.game_time(),
            player.air_supply(),
        ) else {
            return;
        };
        if !matches!(mobs.game_mode(player), Some(0 | 2)) {
            return;
        }
        let source = if lava {
            if !player
                .player_inventory_stack(HEAD)
                .is_some_and(|stack| crate::release_armor::fire_resistant(&stack))
            {
                return;
            }
            let Some((source, resistant)) = crate::backtank::lava_air_source(player) else {
                return;
            };
            // The original awards the first attempted lava dive with any
            // pressure, before checking that a fire-resistant source can fund it.
            mobs.award_advancement(player, "create:diving_suit_lava", "0");
            if !resistant {
                return;
            }
            source
        } else {
            if effects.has_effect(player, "minecraft:water_breathing") != Some(false)
                || effects.has_effect(player, "minecraft:conduit_power") != Some(false)
            {
                return;
            }
            let Some(source) = crate::backtank::first_air_source(player) else {
                return;
            };
            source
        };
        let paid = time.rem_euclid(TICKS_PER_SECOND) == 0;
        if paid {
            let (Some(debit), Ok(transactions)) = (source.spend(1), player_transactions::require())
            else {
                return;
            };
            if !transactions.compare_equipped(world, player, &[debit.edit()], None) {
                return;
            }
            crate::backtank::PaidAir::play(world, player, debit.warnings());
        }
        if lava {
            return;
        }
        // The last unit funds this tick; with an empty source on the next
        // tick physical vanilla drowning starts normally, without a timed potion.
        if air != LIVING_MAX_AIR && !player.set_air_supply(LIVING_MAX_AIR) {
            return;
        }
        if paid || air != LIVING_MAX_AIR {
            mobs.award_advancement(player, "create:diving_suit", "0");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::adjust_boots;
    use moddedmc_api::abi::*;

    fn frame(phase: u32, flags: u32) -> WornFluidFrame {
        WornFluidFrame {
            phase,
            flags,
            velocity: [0.1, 0.25, 0.0],
            strafe: 0.0,
            forward: 1.0,
        }
    }

    #[test]
    fn water_boots_prefer_floor_jump_and_do_not_override_swimming_or_flight() {
        let mut motion = frame(
            WORN_FLUID_WATER_BEFORE_TRAVEL,
            WORN_FLUID_VERTICAL_COLLISION | WORN_FLUID_JUMP,
        );
        assert!(adjust_boots("create:copper_diving_boots", &mut motion));
        assert_eq!(motion.velocity, [0.1 * f64::from(1.3_f32), 0.75, 0.0]);
        assert_eq!(motion.flags & WORN_FLUID_GROUND, 0);
        let mut crouching = frame(WORN_FLUID_WATER_BEFORE_TRAVEL, WORN_FLUID_CROUCH);
        assert!(adjust_boots(
            "create:netherite_diving_boots",
            &mut crouching
        ));
        assert_eq!(crouching.velocity, [0.1, 0.25 - f64::from(0.05_f32), 0.0]);
        for excluded in [WORN_FLUID_SWIMMING, WORN_FLUID_FLYING] {
            let mut ordinary = frame(WORN_FLUID_WATER_BEFORE_TRAVEL, excluded);
            assert!(!adjust_boots("create:copper_diving_boots", &mut ordinary));
            assert_eq!(ordinary.velocity, [0.1, 0.25, 0.0]);
        }
    }

    #[test]
    fn only_heavy_boots_refuse_new_water_swim() {
        assert!(blocks_new_swim("create:copper_diving_boots"));
        assert!(blocks_new_swim("create:netherite_diving_boots"));
        assert!(!blocks_new_swim("minecraft:leather_boots"));
        assert!(!blocks_new_swim("minecraft:air"));
    }

    #[test]
    fn netherite_lava_boots_distinguish_surface_jump_rising_and_grounded_sprint() {
        let mut sprint = frame(
            WORN_FLUID_LAVA_AFTER_MOVE,
            WORN_FLUID_GROUND | WORN_FLUID_SPRINT,
        );
        assert!(adjust_boots("create:netherite_diving_boots", &mut sprint));
        assert_eq!(sprint.velocity, [0.1 * 1.85, 0.25, 0.0]);
        for (flag, ascent) in [(0, 0.5), (WORN_FLUID_EYES_IN_LAVA, 1.0)] {
            let mut jump = frame(
                WORN_FLUID_LAVA_AFTER_MOVE,
                WORN_FLUID_PREVIOUS_LAVA_FLOOR | WORN_FLUID_JUMP | flag,
            );
            assert!(adjust_boots("create:netherite_diving_boots", &mut jump));
            assert_eq!(jump.velocity, [0.1 * 1.75, ascent, 0.0]);
        }
        let mut rising = frame(WORN_FLUID_LAVA_AFTER_MOVE, 0);
        assert!(!adjust_boots("create:copper_diving_boots", &mut rising));
        assert!(adjust_boots("create:netherite_diving_boots", &mut rising));
        assert_eq!(rising.velocity, [0.1 * 1.75, 0.25 * 1.3, 0.0]);
    }
}
