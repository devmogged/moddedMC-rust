//! Mimicube from Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{self, Difficulty, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    equipment,
    mob_ai::{
        self, MobAiExtension, native_goal_kind as native, native_target_predicate as predicate,
    },
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:mimicube";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    main: Gear,
    off: Gear,
    helmet: Gear,
    eating: u32,
    jump_delay: u32,
    attack_tick: u8,
    cooldown: u8,
    ranged_charge: u8,
    airborne: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Gear {
    item: String,
    food: u32,
    modifiers: Vec<Modifier>,
}

#[derive(Serialize, Deserialize)]
struct Modifier {
    #[serde(rename = "type")]
    attribute: String,
    amount: f64,
    operation: String,
    #[serde(default)]
    slot: Option<String>,
}

#[derive(Deserialize)]
struct Modifiers {
    value: Vec<Modifier>,
}

impl Gear {
    fn copy(item: String, stack: Option<Vec<u8>>, slot: &str) -> Self {
        let mut gear = Self {
            item,
            ..Default::default()
        };
        if let (Some(stack), Ok(stacks)) = (stack, stacks::require()) {
            if stacks::require_inspection().is_ok_and(|i| i.food(&stack).is_some()) {
                gear.food = stacks.info(&stack).map_or(0, |i| i.count);
            }
            if let Some(modifiers) = stacks
                .component(&stack, "minecraft:attribute_modifiers")
                .and_then(|bytes| fastnbt::from_bytes::<Modifiers>(&bytes).ok())
            {
                gear.modifiers = modifiers
                    .value
                    .into_iter()
                    .filter(|m| {
                        m.amount.is_finite()
                            && match m.slot.as_deref() {
                                None | Some("any") => true,
                                Some("hand") => slot == "mainhand" || slot == "offhand",
                                Some("armor") => slot == "head",
                                Some(s) => s == slot,
                            }
                    })
                    .collect();
            }
        }
        gear
    }
}

impl State {
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, mob: Entity<'_>) {
        if let (Ok(m), Ok(bytes)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &bytes);
        }
    }

    fn attribute(&self, name: &str, base: f64) -> f64 {
        let (mut add, mut multiply_base, mut multiply_total) = (0., 0., 1.);
        for modifier in [&self.main, &self.off, &self.helmet]
            .into_iter()
            .flat_map(|g| &g.modifiers)
            .filter(|m| {
                m.attribute
                    .strip_prefix("minecraft:")
                    .unwrap_or(m.attribute.as_str())
                    == name.strip_prefix("minecraft:").unwrap_or(name)
            })
        {
            match modifier.operation.as_str() {
                "add_value" => add += modifier.amount,
                "add_multiplied_base" => multiply_base += modifier.amount,
                "add_multiplied_total" => multiply_total *= 1. + modifier.amount,
                _ => {}
            }
        }
        let result = (base + add) * (1. + multiply_base) * multiply_total;
        if result.is_finite() {
            result.max(0.)
        } else {
            base
        }
    }

    // Native equipment writes are unavailable, but effective stack attributes are readable.
    fn apply_stats(&self, mob: Entity<'_>) {
        if let Ok(health) = mobs::require_health() {
            for (name, base) in [
                ("minecraft:attack_damage", 2.),
                ("minecraft:armor", 0.),
                ("minecraft:armor_toughness", 0.),
                ("minecraft:knockback_resistance", 0.),
            ] {
                health.set_attribute(mob, name, self.attribute(name, base));
            }
        }
    }
}

// EntityMimicube.java:205-226: only nonempty slots replace the previous copies.
fn copy_hand(player: Entity<'_>, slot: u32, gear: &mut Gear, name: &str) {
    let Some(id) = player
        .player_inventory_item(slot)
        .filter(|id| !id.is_empty() && id != "minecraft:air")
    else {
        return;
    };
    *gear = Gear::copy(id, player.player_inventory_stack(slot), name);
}

pub fn hurt(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Ok(eq)) = (mob_ai::require(), entities::require(), equipment::require())
    else {
        return true;
    };
    if let Some((id, _)) = ai.damage_source() {
        es.with_entity(world, id, |attacker| {
            let mut s = State::load(mob);
            if let Some([head, ..]) = eq.living_armor(attacker)
                && !head.is_empty()
                && head != "minecraft:air"
            {
                let stack = attacker
                    .player_inventory_item(39)
                    .filter(|id| id == &head)
                    .and_then(|_| attacker.player_inventory_stack(39));
                s.helmet = Gear::copy(head, stack, "head");
            }
            if let Some(slot) = attacker.player_selected_slot() {
                let previous = s.main.item.clone();
                copy_hand(attacker, slot, &mut s.main, "mainhand");
                copy_hand(attacker, 40, &mut s.off, "offhand");
                if s.main.item != previous {
                    s.ranged_charge = 0;
                    s.cooldown = 0;
                }
            }
            s.apply_stats(mob);
            s.save(mob);
        });
    }
    true
}

fn sound(world: World<'_>, position: [f64; 3], id: &str) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(world, position, id, abi::SOUND_NEUTRAL, 1., 1.);
    }
}

fn ranged_ready(charge: &mut u8, crossbow: bool) -> bool {
    if crossbow || *charge >= 20 {
        *charge = 0;
        true
    } else {
        *charge += 1;
        false
    }
}

fn ranged_cooldown(crossbow: bool, hard: bool) -> u8 {
    if crossbow {
        20
    } else if hard {
        10
    } else {
        30
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Ok(ai), Ok(goals), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob_ai::require_goal_control(),
        mob.view(),
    ) else {
        return;
    };
    let mut s = State::load(mob);
    if mob.age() == Some(1) {
        s.apply_stats(mob);
        for (kind, priority, speed, target) in [
            (native::REVENGE, 1, 1., ""),
            (native::ACTIVE_TARGET, 2, 1., "minecraft:player"),
            (native::ACTIVE_TARGET, 3, 1., "minecraft:villager"),
            (native::ACTIVE_TARGET, 3, 1., "minecraft:wandering_trader"),
            (native::LOOK_AT_ENTITY, 2, 8., "minecraft:player"),
            (native::LOOK_AROUND, 2, 1., ""),
        ] {
            goals.add(mob, kind, priority, speed, target);
        }
    }
    let target = ai.target(mob).and_then(|id| {
        es.with_entity(world, id, |e| e.view().map(|t| (id, t.position)))
            .flatten()
    });
    if let Some((id, p)) = target {
        ai.look_at(mob, p);
        let d = super::pack2_items::distance(v.position, p);
        let visible = goals.target_predicates(mob, id) & predicate::LINE_OF_SIGHT != 0;
        let ranged = matches!(
            s.main.item.as_str(),
            "minecraft:bow" | "minecraft:crossbow" | "minecraft:trident"
        );
        let crossbow = s.main.item == "minecraft:crossbow";
        if !ranged {
            s.ranged_charge = 0;
        }
        if s.attack_tick == 2 && d < 2.3 {
            ai.attack(
                world,
                mob,
                id,
                mob.attribute_value("minecraft:attack_damage").unwrap_or(2.) as f32,
            );
        }
        if s.cooldown == 0 && s.attack_tick == 0 && visible {
            if ranged && d <= 15. && d > 0. && ranged_ready(&mut s.ranged_charge, crossbow) {
                let origin = [v.position[0], v.position[1] + 0.7, v.position[2]];
                let delta = [p[0] - origin[0], p[1] + 0.5 - origin[1], p[2] - origin[2]];
                let horizontal = delta[0].hypot(delta[2]);
                let aim = [delta[0], delta[1] + horizontal * 0.2, delta[2]];
                let length = aim[0].hypot(aim[1]).hypot(aim[2]);
                if length > 0. {
                    let (projectile, shot) = if s.main.item == "minecraft:trident" {
                        ("minecraft:trident", "minecraft:entity.drowned.shoot")
                    } else {
                        ("minecraft:arrow", "minecraft:entity.skeleton.shoot")
                    };
                    if es
                        .spawn_projectile(
                            world,
                            projectile,
                            mob.id(),
                            None,
                            origin,
                            aim.map(|x| x / length * 1.6),
                        )
                        .is_some()
                    {
                        sound(world, v.position, shot);
                        s.cooldown =
                            ranged_cooldown(crossbow, world.difficulty() == Some(Difficulty::Hard));
                    }
                }
            } else if !ranged && d < 2.3 {
                s.attack_tick = 5;
                s.cooldown = 20;
            }
        }
    } else {
        s.attack_tick = 0;
        s.ranged_charge = 0;
    }
    s.attack_tick = s.attack_tick.saturating_sub(1);
    s.cooldown = s.cooldown.saturating_sub(1);
    if v.on_ground && s.airborne {
        sound(world, v.position, "alexsmobs:mimicube_jump");
    }
    s.airborne = !v.on_ground;
    if v.on_ground {
        s.jump_delay = s.jump_delay.saturating_sub(1);
        if s.jump_delay == 0 {
            let (dx, dz) = if let Some((_, p)) = target {
                (p[0] - v.position[0], p[2] - v.position[2])
            } else {
                let angle = super::random(360) as f64 * std::f64::consts::PI / 180.;
                (angle.cos(), angle.sin())
            };
            let distance = dx.hypot(dz);
            let speed = if target.is_some() { 0.45 } else { 0.3 };
            let horizontal = if distance > 0. { speed / distance } else { 0. };
            mob.change(&EntityChange {
                mask: entities::SET_MOTION | entities::SET_ON_GROUND,
                motion: [dx * horizontal, 0.42, dz * horizontal],
                on_ground: false,
                ..Default::default()
            });
            s.airborne = true;
            s.jump_delay = (10 + super::random(20) as u32) / if target.is_some() { 3 } else { 1 };
            sound(world, v.position, "alexsmobs:mimicube_jump");
        }
    } else if mob.flags() & abi::ENTITY_IN_WATER != 0 {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: [v.motion[0], v.motion[1] + 0.05, v.motion[2]],
            ..Default::default()
        });
    }
    // EntityMimicube.java:264-309: copied food heals five health after 100 ticks.
    if m.health(mob).is_some_and(|(hp, max)| hp < max) && (s.off.food > 0 || s.main.food > 0) {
        s.eating += 1;
        if s.eating.is_multiple_of(6) {
            sound(world, v.position, "minecraft:entity.generic.eat");
        }
        if s.eating >= 100 {
            let gear = if s.off.food > 0 {
                &mut s.off
            } else {
                &mut s.main
            };
            gear.food -= 1;
            if gear.food == 0 {
                *gear = Gear::default();
                s.apply_stats(mob);
            }
            m.heal(mob, 5.);
            s.eating = 0;
            sound(world, v.position, "minecraft:entity.player.burp");
        }
    } else {
        s.eating = 0;
    }
    s.save(mob);
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    // AMWorldRegistry.java:28-29; AMConfig.java:204.
    !super::config::mimicube_spawn_in_end_city()
        || world.has_named_structure_piece_at(check.position, "minecraft:end_city") == Some(true)
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/mimicube");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::NamedStructurePieces)?;
    equipment::require()?.require_living_armor()?;
    entities::require()?.require_extension(entities::EntitiesExtension::Projectiles)?;
    mob_ai::require()?.require_extension(MobAiExtension::Combat)?;
    mob_ai::require()?.require_extension(MobAiExtension::DamageSource)?;
    mob_ai::require_goal_control()?;
    stacks::require_inspection()?;
    stacks::require()?.require_extension(stacks::StacksExtension::Component)?;
    mobs::require_health()?.require_attributes()?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:husk",
            attributes: &[
                ("minecraft:max_health", 30.),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", 0.45),
                ("minecraft:follow_range", 32.),
                ("minecraft:armor", 0.),
                ("minecraft:armor_toughness", 0.),
                ("minecraft:knockback_resistance", 0.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.9, 0.9, 0.765], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "#minecraft:is_end",
            category: SpawnCategory::Monster,
            weight: 40,
            min_count: 1,
            max_count: 3,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:mimicube_hurt",
        "alexsmobs:mimicube_hurt",
        "",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranged_weapons_charge_and_use_release_cooldowns() {
        let mut charge = 0;
        for _ in 0..20 {
            assert!(!ranged_ready(&mut charge, false));
        }
        assert!(ranged_ready(&mut charge, false));
        assert_eq!(charge, 0);
        assert!(ranged_ready(&mut charge, true));
        assert_eq!(ranged_cooldown(true, true), 20);
        assert_eq!(ranged_cooldown(true, false), 20);
        assert_eq!(ranged_cooldown(false, true), 10);
        assert_eq!(ranged_cooldown(false, false), 30);
    }
}
