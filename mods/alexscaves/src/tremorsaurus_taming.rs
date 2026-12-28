//! Ordinary Primitive Club and paid Serene Salad from the 2.0.2 release.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{EntityChange, SET_MOTION},
    content::World,
    effects::{self, EffectCategory, EffectInstance, EffectModifier, EffectModifierOperation},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    equipment,
    interaction::{
        self, InteractionExtension, PlayerMeleeAction, PlayerMeleeDecision, PlayerMeleeKind,
        UseMob, UseResult,
    },
    mob_ai, mobs,
};
use serde::Deserialize;

pub(crate) const ID: &str = "alexscaves:tremorsaurus";
pub(crate) const STUNNED: &str = "alexscaves:stunned";
pub(crate) const CLUB: &str = "alexscaves:primitive_club";
const SALAD: &str = "alexscaves:serene_salad";
const ATTEMPTS: &str = "alexscaves:tremorsaurus_tame_attempts";
const CLUB_MISS: &str = "alexscaves:primitive_club_miss";
const CLUB_HIT: &str = "alexscaves:primitive_club_hit";

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    interaction.require_extension(InteractionExtension::PlayerMeleeAdmission)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::CombatEffects)?;
    entities.require_extension(EntitiesExtension::CombatRandom)?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Carriers)?;
    entities.require_extension(EntitiesExtension::Players)?;
    entities.require_opaque_data()?;
    effects::require()?.require_custom_effects()?;
    let equipment = equipment::require()?;
    equipment.require_living_hands()?;
    equipment.require_successful_weapon_hit()?;
    mobs::require_attribute_modifiers()?;
    mob_ai::require()?;
    mobs::require()?.require_native_pet_state()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let unavailable = |_| RegistrationError::InvalidDefinition;
    effects::require()
        .map_err(unavailable)?
        .register_custom_effect(
            registry,
            STUNNED,
            EffectCategory::Harmful,
            16_776_133,
            &[EffectModifier {
                attribute: "minecraft:movement_speed",
                id: STUNNED,
                amount: -1.,
                operation: EffectModifierOperation::AddMultipliedBase,
            }],
            stunned_tick,
        )?;
    interaction::require()
        .map_err(unavailable)?
        .on_player_melee_action(registry, club_melee)?;
    let equipment = equipment::require().map_err(unavailable)?;
    if equipment.require_successful_weapon_wear().is_ok() {
        equipment.on_successful_weapon_wear(registry, CLUB, successful_club_wear)?;
    } else {
        // Older hosts retain the previous pre-wear behavior without losing the mod.
        equipment.on_successful_weapon_hit(registry, CLUB, successful_hit)?;
    }
    for id in [
        crate::totem_of_possession::ID,
        crate::frostmint_spear::ID,
        crate::extinction_spear::ITEM,
        crate::desolate_dagger::ID,
    ] {
        equipment.on_successful_weapon_hit(registry, id, successful_hit)?;
    }
    Ok(())
}

fn club_attack(strength: f32, swing: f32) -> PlayerMeleeDecision {
    // PrimitiveClubItem widens the sampled float before comparing to 0.95D.
    if f64::from(strength) < 0.95 || swing != 0.0 {
        PlayerMeleeDecision::Suppress
    } else {
        PlayerMeleeDecision::Vanilla
    }
}

fn club_swing(strength: f32, swing: f32) -> PlayerMeleeDecision {
    if strength < 1.0 && swing > 0.0 {
        PlayerMeleeDecision::Suppress
    } else {
        PlayerMeleeDecision::RestartSwing
    }
}

fn club_melee(action: PlayerMeleeAction<'_>) -> PlayerMeleeDecision {
    let strength = action.attack_strength as f32;
    let (main_hand, decision) = match action.kind {
        PlayerMeleeKind::Attack { .. } => (true, club_attack(strength, action.swing_progress)),
        PlayerMeleeKind::Swing { main_hand } => {
            (main_hand, club_swing(strength, action.swing_progress))
        }
    };
    if decision == PlayerMeleeDecision::Vanilla {
        return decision;
    }
    if equipment::require()
        .ok()
        .and_then(|equipment| equipment.living_held_item(action.player, main_hand))
        .as_deref()
        == Some(CLUB)
    {
        decision
    } else {
        PlayerMeleeDecision::Vanilla
    }
}

fn stunned_tick(_: World<'_>, living: Entity<'_>, _: EffectInstance) -> bool {
    if let Some(view) = living.view()
        && view.motion[1] > 0.
    {
        living.change(&EntityChange {
            mask: SET_MOTION,
            motion: [view.motion[0], view.motion[1] * 0.1, view.motion[2]],
            ..Default::default()
        });
    }
    if let Ok(ai) = mob_ai::require() {
        ai.stop(living);
    }
    true
}

fn successful_hit(world: World<'_>, item: &str, attacker: Entity<'_>, quarry: Entity<'_>, _: f32) {
    if item == crate::totem_of_possession::ID {
        crate::totem_of_possession::bind_hit(world, attacker, quarry);
        return;
    }
    if item == crate::desolate_dagger::ID {
        crate::desolate_dagger::melee(world, attacker, quarry);
        return;
    }
    if item == crate::extinction_spear::ITEM {
        crate::extinction_spear::melee(world, attacker, quarry);
        return;
    }
    if item == crate::frostmint_spear::ID {
        crate::frostmint_spear::freeze(quarry);
        return;
    }
    if item == CLUB {
        club_hit(world, attacker, quarry, || {
            crate::primitive_club::held_dazing(attacker)
        });
    }
}

fn successful_club_wear(
    world: World<'_>,
    item: &str,
    attacker: Entity<'_>,
    quarry: Entity<'_>,
    _: f32,
    outcome: equipment::PostMeleeWear<'_>,
) {
    if item == CLUB {
        club_hit(world, attacker, quarry, || match outcome {
            equipment::PostMeleeWear::Surviving(stack) => {
                crate::primitive_club::surviving_dazing(stack)
            }
            equipment::PostMeleeWear::Broken | equipment::PostMeleeWear::Unavailable => 0,
            equipment::PostMeleeWear::LegacyRegion => crate::primitive_club::held_dazing(attacker),
        });
    }
}

fn club_hit(
    world: World<'_>,
    attacker: Entity<'_>,
    quarry: Entity<'_>,
    dazing: impl FnOnce() -> i32,
) {
    let stunned = quarry.combat_random_float().is_some_and(|roll| roll < 0.8)
        && quarry
            .combat_random_int(150)
            .is_some_and(|ticks| try_primary_stun(quarry, 150 + ticks));
    if stunned {
        crate::primitive_club::sweep(world, attacker, quarry, dazing());
    }
    if let (Ok(fx), Some(at)) = (effects::require(), attacker.view()) {
        fx.play_sound(
            world,
            at.position,
            if stunned { CLUB_HIT } else { CLUB_MISS },
            effects::SOUND_PLAYERS,
            1.,
            1.,
        );
    }
}

fn try_primary_stun(quarry: Entity<'_>, ticks: i32) -> bool {
    let Ok(effects) = effects::require() else {
        return false;
    };
    let before = effects.effect_instance(quarry, STUNNED);
    if !quarry.add_effect(STUNNED, ticks, 0, false, false) {
        return false;
    }
    // The host reports submission, not whether the live effect changed.
    effects
        .effect_instance(quarry, STUNNED)
        .is_some_and(|after| {
            before.is_none_or(|before| {
                after.duration > before.duration
                    || after.amplifier > before.amplifier
                    || after.ambient != before.ambient
                    || after.show_particles != before.show_particles
                    || after.show_icon != before.show_icon
            })
        })
}

#[derive(Deserialize)]
struct Held {
    id: String,
    count: i32,
}

fn may_feed(stunned: bool, targeting_feeder_or_ally: bool) -> bool {
    stunned || !targeting_feeder_or_ally
}

fn tame_roll(attempts: i32, half_roll: impl FnOnce() -> bool) -> bool {
    // Preserve the release's ordering: attempt nine still draws nextInt(2).
    (attempts > 3 && half_roll()) || attempts > 8
}

pub(crate) fn meal(ctx: &mut UseMob<'_>) -> Option<UseResult> {
    let original = ctx.stack.read()?;
    let held = fastnbt::from_bytes::<Held>(&original).ok()?;
    if held.id != SALAD {
        return None;
    }
    // The released Salad is a single-serving item. Don't destroy arbitrary
    // counts in a mis-authored command stack or replace any other hand.
    if held.count != 1 {
        return Some(UseResult::Fail);
    }

    let result = (|| {
        let (player, mob) = (ctx.player?, ctx.mob?);
        if mob.flags() & ENTITY_ALIVE == 0 {
            return None;
        }
        let entities = entities::require().ok()?;
        let mobs = mobs::require().ok()?;
        let uuid = mobs.uuid(player)?;
        let stunned = effects::require()
            .ok()?
            .effect_instance(mob, STUNNED)
            .is_some();
        let hostile = mob_ai::require().ok()?.target(mob).is_some_and(|target| {
            entities.with_entity(ctx.world, target, |target| {
                target.id() == player.id() || mobs.allied(target, player)
            }) == Some(true)
        });
        if !may_feed(stunned, hostile) {
            // Let the ordinary item path handle its own use, including hunger.
            return Some(UseResult::Pass);
        }

        let previous = if stunned {
            Some(match mob.opaque_data(ATTEMPTS) {
                Some(raw) => i32::from_le_bytes(raw.as_slice().try_into().ok()?).max(0),
                None => 0,
            })
        } else {
            None
        };
        if !ctx.creative {
            let bowl = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:bowl", "count": 1_i32,
            }))
            .ok()?;
            if !ctx.stack.write(&bowl) {
                return None;
            }
        }

        if let Some(attempts) = previous {
            if mob.remove_effect(STUNNED) != Some(true) {
                // Do not count or pay another attempt if this effect could not end.
                if !ctx.creative {
                    ctx.stack.write(&original);
                }
                return None;
            }
            let next = attempts.saturating_add(1);
            if !mob.set_opaque_data(ATTEMPTS, &next.to_le_bytes()) {
                if !ctx.creative {
                    ctx.stack.write(&original);
                }
                return None;
            }
            // PrehistoricMixtureItem heals by the food nutrition value.
            mobs.heal(mob, 5.0);
            let tamed = tame_roll(next, || mob.combat_random_int(2) == Some(0))
                && mobs.update_native_pet(mob, uuid, false);
            mobs.tame_effect(ctx.world, mob, tamed);
        } else {
            mobs.heal(mob, 5.0);
        }
        Some(UseResult::Success)
    })();
    Some(result.unwrap_or(UseResult::Fail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_distinguishes_charge_from_an_already_moving_arm() {
        use PlayerMeleeDecision::{RestartSwing, Suppress, Vanilla};
        let below = 0.95_f32;
        let above = f32::from_bits(below.to_bits() + 1);
        assert_eq!(club_attack(below, 0.0), Suppress);
        assert_eq!(club_attack(above, 0.0), Vanilla);
        assert_eq!(club_attack(1.0, 0.01), Suppress);
        assert_eq!(club_swing(0.0, 0.0), RestartSwing);
        assert_eq!(club_swing(above, 0.01), Suppress);
        assert_eq!(club_swing(1.0, 0.01), RestartSwing);
    }

    #[test]
    fn actual_stun_opens_hostile_feeding_without_requiring_it_for_healing() {
        assert!(!may_feed(false, true));
        assert!(may_feed(false, false));
        assert!(may_feed(true, true));
        assert!(may_feed(true, false));
    }

    #[test]
    fn first_three_attempts_do_not_roll_and_ninth_is_guaranteed() {
        for attempt in 1..=3 {
            assert!(!tame_roll(attempt, || panic!("early random draw")));
        }
        for attempt in 4..=8 {
            assert!(tame_roll(attempt, || true));
            assert!(!tame_roll(attempt, || false));
        }
        let called = std::cell::Cell::new(false);
        assert!(tame_roll(9, || {
            called.set(true);
            false
        }));
        assert!(called.get());
    }
}
