//! The other 0.9.88 dragon entities and their baseline movement.

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    commands::{Argument, Node},
    content::World,
    entities::{Entity, EntityView},
    interaction::{UseOnBlock, UseResult},
    items::Item,
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::Mob,
};

use crate::{
    COMMANDS, ENTITIES, INTERACTION, ITEMS, MOB_AI, MOBS, ai, flight, swarm, taming, visuals,
};

pub const AMBIENT: u64 = 9;
const SPAWN_TAG: u64 = 100;

fn ordinary_idle_goals(name: &str, is_swarm: bool) -> impl Iterator<Item = (u64, u32, u32)> {
    // NulljawBrain uses only air movement. Its idle look must yield to the
    // float wander and pack follow goals, which also own LOOK.
    [(
        ai::IDLE_LOOK,
        if is_swarm {
            8
        } else if name == "nulljaw" {
            6
        } else if name == crate::ivy::SPECIES {
            7
        } else {
            3
        },
        goal_control::LOOK,
    )]
    .into_iter()
    .chain((name != "nulljaw").then_some((
        if is_swarm {
            swarm::WANDER
        } else {
            ai::GROUND_WANDER
        },
        if is_swarm {
            7
        } else if name == crate::ivy::SPECIES {
            6
        } else {
            4
        },
        goal_control::MOVE,
    )))
}

struct Species {
    name: &'static str,
    display: &'static str,
    carrier: &'static str,
    health: f64,
    speed: f64,
    walk: &'static str,
    flight: Option<(&'static str, &'static str)>,
    swim: Option<&'static str>,
    aquatic: bool,
}

// Adult health and ground movement speed come from the release's stat profiles.
const SPECIES: [Species; 13] = [
    Species {
        name: "raevyx",
        display: "Raevyx",
        carrier: "ravager",
        health: 180.0,
        speed: 0.30,
        walk: "walk",
        flight: Some(("flap", "fly_glide")),
        swim: None,
        aquatic: false,
    },
    Species {
        name: "stegonaut",
        display: "Stegonaut",
        carrier: "ravager",
        health: 100.0,
        speed: 0.28,
        walk: "walk",
        flight: None,
        swim: None,
        aquatic: false,
    },
    Species {
        name: "varasuchus",
        display: "Varasuchus",
        carrier: "ravager",
        health: 200.0,
        speed: 0.33,
        walk: "walk",
        flight: None,
        swim: Some("swim_move"),
        aquatic: false,
    },
    Species {
        name: "ignivorus",
        display: "Ignivorus",
        carrier: "ravager",
        health: 450.0,
        speed: 0.30,
        walk: "walk",
        flight: Some(("flap", "glide")),
        swim: None,
        aquatic: false,
    },
    Species {
        name: "volitans",
        display: "Volitans",
        carrier: "ravager",
        health: 160.0,
        speed: 0.30,
        walk: "walk",
        flight: Some(("flap", "fly_glide")),
        swim: Some("swim"),
        aquatic: false,
    },
    Species {
        name: "nulljaw",
        display: "Nulljaw",
        carrier: "spider",
        health: 70.0,
        speed: 0.20,
        walk: "hover",
        flight: Some(("hover", "hover")),
        swim: None,
        aquatic: false,
    },
    Species {
        name: "atroxiia",
        display: "Atroxiia",
        carrier: "ravager",
        health: 200.0,
        speed: 0.33,
        walk: "walk",
        flight: None,
        swim: Some("swim"),
        aquatic: false,
    },
    Species {
        name: "moop",
        display: "Moop",
        carrier: "cod",
        health: 3.0,
        speed: 0.8,
        walk: "on_land",
        flight: None,
        swim: Some("swim"),
        aquatic: true,
    },
    Species {
        name: "mossback",
        display: "Mossback",
        carrier: "wolf",
        health: 10.0,
        speed: 0.15,
        walk: "walk",
        flight: None,
        swim: None,
        aquatic: false,
    },
    Species {
        name: "latcher",
        display: "Latcher",
        carrier: "spider",
        health: 12.0,
        speed: 0.25,
        walk: "move",
        flight: None,
        swim: None,
        aquatic: false,
    },
    Species {
        name: "winged",
        display: "Winged",
        carrier: "ravager",
        health: 6.0,
        speed: 0.50,
        walk: "move",
        flight: None,
        swim: None,
        aquatic: false,
    },
    Species {
        name: "whettled",
        display: "Whettled",
        carrier: "ravager",
        health: 16.0,
        speed: 0.30,
        walk: "idleandslowmove",
        flight: None,
        swim: None,
        aquatic: false,
    },
    Species {
        name: crate::ivy::SPECIES,
        display: crate::ivy::NAME,
        carrier: "villager",
        health: 20.0,
        speed: 0.35,
        walk: "walk",
        flight: None,
        swim: None,
        aquatic: false,
    },
];

pub const SWARM_EGG: &str = "draconian_swarm";

/// The current carrier melee bases (ravager 12, spider 2), with released
/// attributes for Varasuchus and Ignivorus's age-dependent growth profile.
pub fn melee_base(name: &str, juvenile: bool) -> Option<f64> {
    match name {
        "ignivorus" => Some(if juvenile { 0.0 } else { 50.0 }),
        "varasuchus" => Some(10.0),
        "raevyx" | "volitans" => Some(12.0),
        "stegonaut" => Some(2.0),
        "atroxiia" => Some(10.0),
        "nulljaw" => Some(2.0),
        _ => None,
    }
}

impl Species {
    /// DragonHappinessComponent.updateSpeedModifiers uses a permanent
    /// MULTIPLY_TOTAL modifier, removing it for wild or happy dragons.
    fn flight_happiness_modifier(&self, happiness: Option<u8>) -> Option<f64> {
        self.flight?;
        crate::hunger::DRAGONS
            .contains(&self.name)
            .then(|| crate::hunger::speed_multiplier(happiness.unwrap_or(100)) - 1.0)
    }

    fn apply_flight_happiness(&self, mob: Entity<'_>) {
        if let Some(modifiers) = crate::ATTRIBUTE_MODIFIERS.get()
            && let Some(amount) = self.flight_happiness_modifier(taming::happiness(mob))
        {
            const ATTRIBUTE: &str = "minecraft:flying_speed";
            const ID: &str = "saintsdragons:happiness_slow_fly";
            if amount == 0.0 {
                modifiers.remove(mob, ATTRIBUTE, ID);
            } else {
                modifiers.set(
                    mob,
                    ATTRIBUTE,
                    ID,
                    amount,
                    moddedmc_api::mobs::AttributeOperation::AddMultipliedTotal,
                    true,
                );
            }
        }
    }

    /// Release createAttributes and dragon_attribute config defaults. A carrier can have
    /// attributes the Java creature lacks; explicitly neutralize those instead of inheriting
    /// the ravager/spider's combat statistics.
    fn attributes(&self) -> Vec<(&'static str, f64)> {
        let (armor, range, knockback, attack, flying) = match self.name {
            "raevyx" => (8.0, 64.0, 1.0, 0.0, Some(0.5)),
            "stegonaut" => (15.0, 32.0, 1.0, 2.0, None),
            "varasuchus" => (8.0, 32.0, 1.0, 10.0, None),
            "ignivorus" => (4.0, 128.0, 2.0, 50.0, Some(0.35)),
            "volitans" => (6.0, 64.0, 0.0, 0.0, Some(0.38)),
            "nulljaw" => (4.0, 48.0, 0.0, 0.0, Some(0.42)),
            "atroxiia" => (10.0, 32.0, 1.0, 10.0, None),
            "latcher" | "winged" | "whettled" => (
                0.0,
                64.0,
                0.0,
                swarm::damage(self.name).unwrap_or(0.0),
                None,
            ),
            crate::ivy::SPECIES => (0.0, 32.0, 0.0, 4.0, None),
            _ => (0.0, 16.0, 0.0, 0.0, None),
        };
        let mut attributes = vec![
            ("minecraft:max_health", self.health),
            ("minecraft:movement_speed", self.speed),
            ("minecraft:armor", armor),
            ("minecraft:follow_range", range),
            ("minecraft:knockback_resistance", knockback),
            ("minecraft:attack_damage", attack),
        ];
        if let Some(speed) = flying {
            attributes.push(("minecraft:flying_speed", speed));
        }
        if matches!(
            self.name,
            "varasuchus" | "stegonaut" | "raevyx" | "atroxiia"
        ) {
            attributes.push(("minecraft:step_height", 1.25));
        }
        // DragonEntity and AbstractDraconianSwarmEntity.causeFallDamage return false.
        // Keep direct fall-tagged damage (e.g. /damage) on the normal hurt path.
        if matches!(
            self.name,
            "raevyx"
                | "ignivorus"
                | "volitans"
                | "nulljaw"
                | "stegonaut"
                | "varasuchus"
                | "atroxiia"
                | "latcher"
                | "winged"
                | "whettled"
        ) {
            attributes.push(("minecraft:fall_damage_multiplier", 0.0));
        }
        attributes
    }

    fn clip(&self, view: EntityView, wet: bool) -> &'static str {
        match self.name {
            "nulljaw" => return nulljaw_movement_clip(view.motion),
            "latcher" | "winged" => {
                return if flight::length_squared(view.motion) > 0.003 {
                    self.walk
                } else {
                    "idle"
                };
            }
            "whettled" => return self.walk,
            _ => {}
        }
        if self.aquatic {
            if !wet {
                return self.walk;
            }
            let speed_squared = view.motion[0].powi(2) + view.motion[2].powi(2);
            return if speed_squared > 0.01 {
                "swim_fast"
            } else if speed_squared > 0.0004 {
                "swim"
            } else {
                "idle"
            };
        }
        if wet && self.name == "volitans" && view.motion[0].hypot(view.motion[2]) <= 0.05 {
            return "swim_idle";
        }
        if wet && let Some(swim) = self.swim {
            return swim;
        }
        let moving = view.motion[0].hypot(view.motion[2]) > 0.035;
        if !view.on_ground
            && let Some((flap, cruise)) = self.flight
        {
            return if view.motion[1] > 0.1 { flap } else { cruise };
        }
        if moving { self.walk } else { "idle" }
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let (mobs, items, ai, commands) = (
        MOBS.get().ok_or(missing)?,
        ITEMS.get().ok_or(missing)?,
        MOB_AI.get().ok_or(missing)?,
        COMMANDS.get().ok_or(missing)?,
    );
    for species in &SPECIES {
        let kind = format!("saintsdragons:{}", species.name);
        let swarm_damage = swarm::damage(species.name);
        let mut attributes = species.attributes();
        crate::dragon_config::attributes(species.name, &mut attributes);
        if species.name == crate::ivy::SPECIES {
            attributes.push(("minecraft:armor_toughness", 0.0));
        }
        if species.name == "mossback" {
            items.add_item(
                registry,
                &Item {
                    id: "saintsdragons:baby_mossback_display",
                    display_name: "Mossback",
                    carrier: "minecraft:paper",
                    model: "minecraft:item/pufferfish",
                },
            )?;
        }
        mobs.add_mob(
            registry,
            &Mob {
                id: &kind,
                carrier: &format!("minecraft:{}", species.carrier),
                attributes: &attributes,
            },
        )?;
        if matches!(species.name, "raevyx" | "ignivorus") {
            moddedmc_api::mobs::require_physics()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .configure(registry, &kind, crate::rider_flight::travel)?;
        }
        mobs.on_death(registry, &kind, taming::death)?;
        if cfg!(feature = "original-assets") && species.name == "nulljaw" {
            // Replace the spider's sounds without muting Nulljaw's teleport.
            crate::EFFECTS
                .get()
                .ok_or(missing)?
                .mob_sounds(registry, &kind, "", "", "", "")?;
        }
        if matches!(species.name, "raevyx" | "mossback") {
            mobs.on_spawned(registry, &kind, crate::family::spawned)?;
        }
        if species.name == crate::ivy::SPECIES {
            mobs.on_merchant_close(registry, &kind, crate::ivy::merchant_close)?;
        }
        let stun = crate::stun::uses_stun(species.name);
        if swarm_damage.is_some()
            || stun
            || species.name == "stegonaut"
            || species.name == "volitans"
            || species.name == "nulljaw"
            || species.name == "varasuchus"
            || species.name == crate::ivy::SPECIES
            || species.name == "mossback"
            || cfg!(feature = "original-assets")
        {
            ai.on_hurt(registry, &kind, crate::combat::hurt)?;
            crate::ENTITIES.get().ok_or(missing)?.on_damage_accepted(
                registry,
                &kind,
                crate::combat::damage_accepted,
            )?;
            crate::ENTITIES.get().ok_or(missing)?.on_damage_observed(
                registry,
                &kind,
                crate::combat::damage_observed,
            )?;
        }
        if matches!(
            species.name,
            crate::ivy::SPECIES | "varasuchus" | "stegonaut"
        ) {
            ai.on_hurt_final(registry, &kind, crate::combat::hurt_final)?;
        }
        if species.name == crate::ivy::SPECIES {
            ai.on_heal(registry, &kind, crate::ivy::heal)?;
            crate::ENTITIES.get().ok_or(missing)?.on_damage_rejected(
                registry,
                &kind,
                crate::ivy::damage_rejected,
            )?;
            ai.on_armor_wear(registry, &kind, crate::ivy::wear_armor)?;
        }
        if stun {
            ai.add_goal(
                registry,
                &Goal {
                    kind: &kind,
                    key: crate::stun::GOAL,
                    priority: 0,
                    controls: goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
                },
            )?;
        }
        if species.name == "atroxiia" {
            crate::combat_atroxiia::register(registry)?;
        }
        if swarm_damage.is_none() && !matches!(species.name, "moop" | "mossback") {
            INTERACTION
                .get()
                .ok_or(missing)?
                .on_use_mob(registry, &kind, taming::interact)?;
            for (key, priority, controls) in [
                (
                    taming::RIDE_OR_SIT,
                    0,
                    goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
                ),
                (
                    taming::FOLLOW,
                    if species.name == "nulljaw" { 1 } else { 2 },
                    goal_control::MOVE,
                ),
            ]
            .into_iter()
            .filter(|_| species.name != crate::ivy::SPECIES)
            .chain(crate::breed::breeds(species.name).then_some((
                crate::breed::GOAL,
                if species.name == "nulljaw" { 3 } else { 1 },
                goal_control::MOVE | goal_control::LOOK,
            )))
            .chain(
                (crate::swim_route::escape_supported(species.name) || species.name == "volitans")
                    .then_some((
                        crate::swim_route::ESCAPE,
                        0,
                        goal_control::MOVE | goal_control::LOOK,
                    )),
            )
            .chain(
                matches!(species.name, "volitans" | "varasuchus").then_some((
                    crate::swim_route::ENTER_WATER,
                    0,
                    goal_control::MOVE | goal_control::LOOK,
                )),
            )
            .chain(
                matches!(species.name, "varasuchus" | "volitans").then_some((
                    crate::swim_route::SWIM_IDLE,
                    2,
                    goal_control::MOVE | goal_control::LOOK,
                )),
            )
            .chain((species.name == "nulljaw").then_some((
                crate::nulljaw_pack::TEMPT,
                2,
                goal_control::MOVE | goal_control::LOOK,
            )))
            .chain((species.name == "nulljaw").then_some((
                crate::nulljaw_pack::GOAL,
                4,
                goal_control::MOVE | goal_control::LOOK,
            )))
            .chain((species.name == "nulljaw").then_some((
                crate::nulljaw_pack::WANDER,
                5,
                goal_control::MOVE | goal_control::LOOK,
            )))
            .chain(crate::landing::recovery_supported(species.name).then_some((
                crate::landing::RECOVERY,
                0,
                goal_control::MOVE | goal_control::LOOK,
            )))
            .chain(crate::family::speed(species.name).is_some().then_some((
                crate::family::GOAL,
                if species.name == "nulljaw" { 0 } else { 2 },
                goal_control::MOVE | goal_control::LOOK,
            )))
            .chain(crate::hunt::supported(species.name).then_some((
                crate::hunt::GOAL,
                1,
                goal_control::MOVE | goal_control::LOOK,
            )))
            .chain(crate::senses::rescue_supported(species.name).then_some((
                crate::senses::RESCUE,
                0,
                goal_control::MOVE | goal_control::LOOK,
            )))
            .chain((species.name == "volitans").then_some((
                crate::roost::DEPTH,
                1,
                goal_control::MOVE | goal_control::LOOK,
            )))
            .chain(crate::hunger::DRAGONS.contains(&species.name).then_some((
                crate::senses::INVESTIGATE,
                2,
                goal_control::MOVE | goal_control::LOOK,
            )))
            .chain((species.name == "varasuchus").then_some((
                crate::wild::GOAL,
                0,
                goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
            ))) {
                ai.add_goal(
                    registry,
                    &Goal {
                        kind: &kind,
                        key,
                        priority,
                        controls,
                    },
                )?;
            }
        }
        items.add_item(
            registry,
            &Item {
                id: &format!("{kind}_display"),
                display_name: species.display,
                carrier: "minecraft:paper",
                model: if species.aquatic {
                    "minecraft:item/cod"
                } else if species.name == crate::ivy::SPECIES {
                    "minecraft:item/villager_spawn_egg"
                } else {
                    "minecraft:item/dragon_head"
                },
            },
        )?;
        if species.name == "moop" {
            crate::moop::register(registry)?;
        } else if !species.aquatic {
            ai.replace_goals(registry, &kind)?;
            if species.name == "mossback" {
                INTERACTION
                    .get()
                    .ok_or(missing)?
                    .on_use_mob(registry, &kind, taming::interact)?;
                mobs.add_breeding_goal(registry, &kind, 2, 1.0)?;
                mobs.on_bred(registry, &kind, crate::mossback::bred)?;
                crate::mossback::register_navigation(*ai, registry)?;
                for (key, priority, controls) in [
                    (crate::mossback::FLOAT, 0, goal_control::JUMP),
                    (ai::IDLE_LOOK, 5, goal_control::LOOK),
                ] {
                    ai.add_goal(
                        registry,
                        &Goal {
                            kind: &kind,
                            key,
                            priority,
                            controls,
                        },
                    )?;
                }
            } else {
                if swarm_damage.is_some() {
                    for (key, priority, controls) in [
                        (swarm::TARGETING, 1, goal_control::TARGET),
                        (swarm::COMBAT, 3, goal_control::MOVE | goal_control::LOOK),
                    ]
                    .into_iter()
                    .chain((species.name != "latcher").then_some((
                        swarm::SWOOP,
                        1,
                        goal_control::MOVE | goal_control::LOOK,
                    )))
                    .chain([(swarm::MELEE, 2, 0)])
                    {
                        ai.add_goal(
                            registry,
                            &Goal {
                                kind: &kind,
                                key,
                                priority,
                                controls,
                            },
                        )?;
                    }
                }
                for (key, priority, controls) in
                    ordinary_idle_goals(species.name, swarm_damage.is_some())
                {
                    ai.add_goal(
                        registry,
                        &Goal {
                            kind: &kind,
                            key,
                            priority,
                            controls,
                        },
                    )?;
                }
            }
        }
        if cfg!(feature = "original-assets") && matches!(species.name, "ignivorus" | "varasuchus") {
            ai.add_goal(
                registry,
                &Goal {
                    kind: &kind,
                    key: crate::roost::GOAL,
                    priority: 1,
                    controls: goal_control::MOVE | goal_control::LOOK,
                },
            )?;
        }
        if species.name == "ignivorus" {
            for (key, priority, controls) in [
                (crate::combat_ignivorus::TARGETING, 0, goal_control::TARGET),
                (
                    crate::combat_ignivorus::COMBAT,
                    1,
                    goal_control::MOVE | goal_control::LOOK,
                ),
                (
                    crate::cindervane_wild::DRINK,
                    2,
                    goal_control::MOVE | goal_control::LOOK,
                ),
            ] {
                ai.add_goal(
                    registry,
                    &Goal {
                        kind: &kind,
                        key,
                        priority,
                        controls,
                    },
                )?;
            }
        }
        if species.name == "stegonaut" {
            crate::combat_stegonaut::register(registry)?;
        }
        if species.flight.is_some() {
            ai.add_goal(
                registry,
                &Goal {
                    kind: &kind,
                    key: flight::GOAL,
                    priority: 2,
                    controls: goal_control::MOVE | goal_control::LOOK,
                },
            )?;
        }
        if species.name == "volitans" {
            for (key, controls) in [
                (crate::combat_volitans::TARGET, goal_control::TARGET),
                (
                    crate::combat_volitans::COMBAT,
                    goal_control::MOVE | goal_control::LOOK,
                ),
            ] {
                ai.add_goal(
                    registry,
                    &Goal {
                        kind: &kind,
                        key,
                        priority: 1,
                        controls,
                    },
                )?;
            }
        }
        if species.name == "nulljaw" {
            for (key, controls) in [
                (crate::combat_nulljaw::TARGETING, 0),
                (
                    crate::combat_nulljaw::COMBAT,
                    goal_control::MOVE | goal_control::LOOK,
                ),
            ] {
                ai.add_goal(
                    registry,
                    &Goal {
                        kind: &kind,
                        key,
                        priority: 1,
                        controls,
                    },
                )?;
            }
        }
        if species.name == "varasuchus" {
            for (key, priority, controls) in [
                (crate::combat_varasuchus::TARGET, 0, 0),
                (
                    crate::combat_varasuchus::COMBAT,
                    1,
                    goal_control::MOVE | goal_control::LOOK,
                ),
            ] {
                ai.add_goal(
                    registry,
                    &Goal {
                        kind: &kind,
                        key,
                        priority,
                        controls,
                    },
                )?;
            }
        }
        if species.name == "raevyx" {
            for (key, priority, controls) in [
                (crate::combat_raevyx::TARGETING, 0, 0),
                (
                    crate::combat_raevyx::COMBAT,
                    1,
                    goal_control::MOVE | goal_control::LOOK,
                ),
                (
                    crate::cindervane_wild::DRINK,
                    2,
                    goal_control::MOVE | goal_control::LOOK,
                ),
            ] {
                ai.add_goal(
                    registry,
                    &Goal {
                        kind: &kind,
                        key,
                        priority,
                        controls,
                    },
                )?;
            }
        }
        if species.name == crate::ivy::SPECIES {
            for (native, priority, speed) in [
                (moddedmc_api::mob_ai::native_goal_kind::OPEN_DOOR, 2, 1.0),
                (
                    moddedmc_api::mob_ai::native_goal_kind::MOVE_TOWARDS_RESTRICTION,
                    6,
                    0.8,
                ),
            ] {
                ai.add_navigation_goal(registry, &kind, native, priority, speed)?;
            }
            ai.add_goal(
                registry,
                &Goal {
                    kind: &kind,
                    key: crate::ivy::TRADE_STILL,
                    priority: 1,
                    controls: goal_control::MOVE,
                },
            )?;
            for (key, priority) in [
                (crate::ivy::SWIM_BREATHE, 1),
                (crate::ivy::BOARD_OWNER, 2),
                (crate::ivy::SWIM_TARGET, 3),
                (crate::ivy::SWIM_FOLLOW, 4),
                (crate::ivy::LADDER, 4),
                (crate::ivy::FOLLOW, 5),
            ] {
                ai.add_goal(
                    registry,
                    &Goal {
                        kind: &kind,
                        key,
                        priority,
                        controls: goal_control::MOVE | goal_control::LOOK,
                    },
                )?;
            }
            ai.add_goal(
                registry,
                &Goal {
                    kind: &kind,
                    key: crate::ivy::STAY,
                    priority: 3,
                    controls: goal_control::MOVE,
                },
            )?;
            ai.add_goal(
                registry,
                &Goal {
                    kind: &kind,
                    key: crate::ivy::TALK,
                    priority: 0,
                    controls: goal_control::MOVE | goal_control::LOOK,
                },
            )?;
            ai.add_goal(
                registry,
                &Goal {
                    kind: &kind,
                    key: crate::ivy::COMBAT,
                    priority: 2,
                    controls: goal_control::MOVE | goal_control::LOOK,
                },
            )?;
        }
        ai.add_goal(
            registry,
            &Goal {
                kind: &kind,
                key: AMBIENT,
                priority: 0,
                controls: 0,
            },
        )?;
    }
    INTERACTION
        .get()
        .ok_or(missing)?
        .on_use_on_block(registry, use_egg)?;
    let mut nodes = vec![
        crate::literal("spawn"),
        Node {
            tag: Some(crate::catalog::OPEN),
            ..crate::literal("items")
        },
    ];
    for (index, (name, _)) in names().enumerate() {
        let base = nodes.len() as u32;
        nodes.push(Node {
            parent: Some(0),
            name,
            argument: Argument::Literal,
            tag: None,
        });
        nodes.extend([
            crate::number(Some(base), "x", None),
            crate::number(Some(base + 1), "y", None),
            crate::number(Some(base + 2), "z", Some(SPAWN_TAG + index as u64)),
        ]);
    }
    crate::combat_raevyx::storm_nodes(&mut nodes);
    commands.add(
        registry,
        "saintsdragons",
        "Browse Saint's Dragons items or spawn creatures",
        2,
        &nodes,
    )
}

pub fn names() -> impl Iterator<Item = (&'static str, &'static str)> {
    std::iter::once(("cindervane", "Cindervane")).chain(
        SPECIES
            .iter()
            .map(|species| (species.name, species.display)),
    )
}

pub fn display(species: &str) -> &'static str {
    names()
        .find(|(name, _)| *name == species)
        .map_or("Dragon", |(_, display)| display)
}

pub fn egg_names() -> impl Iterator<Item = (&'static str, &'static str)> {
    names()
        .map(|(species, label)| {
            (
                if species == crate::ivy::SPECIES {
                    crate::ivy::EGG
                } else {
                    species
                },
                label,
            )
        })
        .chain([(SWARM_EGG, "Draconian Swarm")])
}

/// The swarm is a group of three entities and cannot use a single native egg target.
pub(crate) fn native_egg(name: &str) -> Option<(&'static str, &'static str)> {
    if name == "cindervane" {
        return Some(("cindervane", "ravager"));
    }
    let name = if name == crate::ivy::EGG {
        crate::ivy::SPECIES
    } else {
        name
    };
    SPECIES
        .iter()
        .find(|species| species.name == name)
        .map(|species| (species.name, species.carrier))
}

pub(crate) fn register_native_eggs(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let eggs = moddedmc_api::mobs::require_spawn_eggs()
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    for (name, _) in egg_names() {
        if let Some((kind, _)) = native_egg(name) {
            eggs.bind(
                registry,
                &format!("saintsdragons:{name}_spawn_egg"),
                &format!("saintsdragons:{kind}"),
            )?;
        }
    }
    Ok(())
}

pub fn spawn_kind(tag: u64) -> Option<String> {
    let index = usize::try_from(tag.checked_sub(SPAWN_TAG)?).ok()?;
    if index == 0 {
        return Some(crate::CINDERVANE.to_owned());
    }
    Some(format!("saintsdragons:{}", SPECIES.get(index - 1)?.name))
}

pub fn spawn(world: World<'_>, kind: &str, at: [f64; 3]) -> Option<i32> {
    let mobs = MOBS.get()?;
    let id = mobs.spawn(world, kind, at)?;
    if let Some(entities) = ENTITIES.get() {
        entities.with_entity(world, id, |mob| {
            mobs.set_state(mob, b"wild");
            if kind == "saintsdragons:raevyx" {
                mob.set_air_supply(RAEVYX_MAX_AIR);
            }
            if kind
                .strip_prefix("saintsdragons:")
                .and_then(swarm::damage)
                .is_some()
            {
                mobs.set_no_gravity(mob, true);
            }
        });
    }
    Some(id)
}

fn egg_origin(
    clicked: Pos,
    adjacent: Pos,
    clicked_empty: bool,
    swarm: bool,
    adjacent_empty: impl FnOnce() -> bool,
) -> Option<Pos> {
    if clicked_empty {
        Some(clicked)
    } else if swarm || adjacent_empty() {
        // DraconianSwarmSpawnEggSpawner.java:25-31 attempts the three positions
        // even when the central origin has a collision shape.
        Some(adjacent)
    } else {
        None
    }
}

fn spawn_swarm(at: [f64; 3], mut spawn: impl FnMut(&str, [f64; 3]) -> bool) -> bool {
    let mut spawned = false;
    for ((member, _), offset) in swarm::MEMBERS.into_iter().zip([-2.0, 0.0, 2.0]) {
        spawned |= spawn(member, [at[0] + offset, at[1], at[2]]);
    }
    spawned
}

fn use_egg(context: &mut UseOnBlock<'_>) -> UseResult {
    if let Some(result) = crate::nucleus::use_on_block(context) {
        return result;
    }
    if let Some(result) = crate::binders::use_on_block(context) {
        return result;
    }
    let Some(kind) = context.item.strip_suffix("_spawn_egg") else {
        return UseResult::Pass;
    };
    let Some(name) = kind.strip_prefix("saintsdragons:") else {
        return UseResult::Pass;
    };
    if !egg_names().any(|(known, _)| name == known) || context.stack.count() == 0 {
        return UseResult::Pass;
    }
    // Keep the End-specific Varasuchus appearance until native egg initialization
    // exposes its spawn reason. Spawner interactions still belong to vanilla.
    if name != SWARM_EGG {
        if name != "varasuchus" || context.world.dimension_id() != Some("minecraft:the_end") {
            return UseResult::Pass;
        }
        let mut state = [0];
        if !context.world.read(&[context.position], &mut state) {
            return UseResult::Pass;
        }
        let Some(selector) = crate::CONTENT
            .get()
            .and_then(|content| content.describe_state(state[0]))
        else {
            return UseResult::Pass;
        };
        if matches!(
            selector.split('[').next(),
            Some("minecraft:spawner" | "minecraft:trial_spawner")
        ) {
            return UseResult::Pass;
        }
    }
    let Some(&[dx, dy, dz]) = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(context.face)) else {
        return UseResult::Fail;
    };
    let world = context.world;
    let clicked = context.position;
    let adjacent = Pos {
        x: clicked.x + dx,
        y: clicked.y + dy,
        z: clicked.z + dz,
    };
    let empty = |pos| {
        world
            .collision_shape(pos)
            .is_some_and(|shape| shape.is_empty())
    };
    let Some(clicked_shape) = world.collision_shape(clicked) else {
        return UseResult::Fail;
    };
    let Some(pos) = egg_origin(
        clicked,
        adjacent,
        clicked_shape.is_empty(),
        name == SWARM_EGG,
        || empty(adjacent),
    ) else {
        return UseResult::Fail;
    };
    let at = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    let spawned = if name == SWARM_EGG {
        // The group egg attempts all three members even if one spawn fails.
        spawn_swarm(at, |member, position| {
            spawn(world, &format!("saintsdragons:{member}"), position).is_some()
        })
    } else {
        let kind = if name == crate::ivy::EGG {
            crate::ivy::KIND
        } else {
            kind
        };
        let Some(id) = spawn(world, kind, at) else {
            return UseResult::Fail;
        };
        if let Some(entities) = ENTITIES.get() {
            entities.with_entity(world, id, |mob| {
                crate::appearance::spawned_from_egg(world, mob, name);
            });
        }
        true
    };
    if !spawned {
        return UseResult::Fail;
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    if name == SWARM_EGG {
        UseResult::Consume
    } else {
        UseResult::Success
    }
}

/// Runs when a dragon's AI starts. `DragonEntity.finalizeSpawn` for an adult that joined without
/// an appearance.
pub fn finalize_spawn(world: World<'_>, mob: Entity<'_>) {
    let kind = MOBS.get().and_then(|mobs| mobs.kind(mob));
    if let Some(name) = kind.and_then(|kind| kind.strip_prefix("saintsdragons:")) {
        crate::roost::on_load(world, mob, name);
    }
    if kind == Some("saintsdragons:raevyx") {
        crate::combat_raevyx::on_load(mob);
    }
    if kind == Some(crate::CINDERVANE) {
        crate::flight::cinder_on_load(mob);
        crate::cindervane_wild::forget(mob.id());
        crate::cindervane_wild::clear_ineligible_link(mob);
    }
    if kind
        .and_then(|kind| kind.strip_prefix("saintsdragons:"))
        .and_then(swarm::damage)
        .is_some()
    {
        swarm::attach_idle_goals(mob);
    }
    // Dragons are `TamableAnimal`s, which never despawn far from players; their ravager and
    // spider carriers would.
    if let (Some(mobs), Some(kind)) = (MOBS.get(), kind)
        && crate::spawns::DRAGONS.contains(&kind)
    {
        mobs.make_persistent(mob);
        if cfg!(feature = "original-assets")
            && kind != "saintsdragons:nulljaw"
            && let Some(effects) = crate::EFFECTS.get()
        {
            effects.set_entity_silent(world, mob.id(), true);
        }
    }
    // `Volitans.canBreatheUnderwater`: its ravager carrier would drown.
    if matches!(
        kind,
        Some("saintsdragons:volitans" | "saintsdragons:atroxiia")
    ) {
        mob.add_effect("minecraft:water_breathing", -1, 0, true, false);
    }
    if let Some(name) = kind.and_then(|kind| kind.strip_prefix("saintsdragons:"))
        && !crate::eggs::is_juvenile(mob)
    {
        crate::appearance::ensure(world, mob, name);
    }
}

pub(crate) const RAEVYX_MAX_AIR: i32 = 20 * 60 * 3;

fn raevyx_refill_air(air: i32) -> i32 {
    // shortcut: the carrier can also refill below its native maximum, until the host exposes per-mob breath profiles.
    air.saturating_add(50).min(RAEVYX_MAX_AIR)
}

fn raevyx_can_refill_air(world: World<'_>, mob: Entity<'_>, position: [f64; 3]) -> bool {
    let eyes = || flight::add(position, [0.0, mob.eye_height().unwrap_or(0.0), 0.0]);
    let submerged = mob.water_contact().map_or_else(
        || crate::combat::air::water(world, eyes()),
        |(_, submerged, _)| submerged,
    );
    if !submerged {
        return true;
    }
    let mut state = [moddedmc_api::content::UNLOADED_STATE];
    (world.read(&[flight::cell(eyes())], &mut state)
        && crate::CONTENT
            .get()
            .and_then(|content| content.describe_state(state[0]))
            .is_some_and(|selector| selector.split('[').next() == Some("minecraft:bubble_column")))
        || crate::EFFECTS
            .get()
            .and_then(|effects| effects.has_effect(mob, "minecraft:water_breathing"))
            == Some(true)
}

#[test]
fn raevyx_refills_fifty_air_per_tick_to_three_minutes() {
    assert_eq!(raevyx_refill_air(300), 350);
    assert_eq!(raevyx_refill_air(3590), 3600);
    assert_eq!(raevyx_refill_air(3600), 3600);
}

pub fn ambient(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Some(kind), Some(view)) = (MOBS.get().and_then(|mobs| mobs.kind(mob)), mob.view()) else {
        return false;
    };
    let Some(name) = kind.strip_prefix("saintsdragons:") else {
        return false;
    };
    if name == "nulljaw" {
        crate::nulljaw_pack::hover(world, mob);
        crate::combat_nulljaw::ability_tick(world, mob);
    }
    if name == "varasuchus" {
        crate::combat_varasuchus::ability_tick(world, mob);
    }
    let Some(species) = SPECIES.iter().find(|species| species.name == name) else {
        return false;
    };
    if name == "volitans" && crate::combat::air::water(world, view.position) {
        mob.set_air_supply(300);
    } else if name == "raevyx"
        && let Some(air) = mob.air_supply().filter(|&air| air < RAEVYX_MAX_AIR)
        && raevyx_can_refill_air(world, mob, view.position)
    {
        mob.set_air_supply(raevyx_refill_air(air));
    }
    crate::family::spawn_pending(world, mob, name);
    if name == "mossback" {
        crate::mossback::ambient(world, mob, view);
        return false;
    }
    if name == crate::ivy::SPECIES {
        crate::ivy::restock(world, mob);
        crate::ivy::downed_tick(world, mob);
        crate::ivy::target_tick(world, mob);
        crate::ivy::experience_tick(world, mob);
    }
    let volitans_animation =
        (name == "volitans").then(|| crate::combat_volitans::ambient(world, mob));
    if swarm::damage(name).is_some() {
        crate::dragon_config::apply(mob, name, &species.attributes());
    }
    if crate::hunger::DRAGONS.contains(&name) {
        crate::dragon_config::apply(mob, name, &species.attributes());
        if name == "raevyx" {
            crate::baby::tick_raevyx_feeding(mob);
        }
        if crate::breed::breeds(name) {
            crate::breed::tick_age(mob);
        }
        if crate::stun::uses_stun(name) {
            crate::stun::update(world, mob);
        }
        if name == "varasuchus" {
            crate::wild::tick_state(world, mob);
        }
        crate::hunger::tick(world, mob, name);
        species.apply_flight_happiness(mob);
    }
    if crate::hunger::DRAGONS.contains(&name) {
        taming::regrow(mob);
    }
    if crate::eggs::grow(world, mob, name) {
        if name == "stegonaut" {
            crate::roost::owner_tick(world, mob, name);
            let sit = crate::combat_stegonaut::sit_tick(mob);
            let rest = crate::roost::sleep_clip(mob.id()).or(sit);
            let wet = crate::combat_stegonaut::wet(world, mob);
            let dancing = !wet && rest.is_none() && crate::dance::tick(world, mob, name);
            let movement = crate::combat_stegonaut::ground_clip(
                mob,
                view.motion[0].hypot(view.motion[2]) > 0.035,
            );
            visuals::tick_species(
                world,
                mob,
                "baby_stegonaut",
                view,
                stegonaut_baby_clip(wet, rest, dancing, movement),
            );
            return false;
        }
        let dancing = crate::dance::tick(world, mob, name);
        let moving = view.motion[0].hypot(view.motion[2]) > 0.035;
        visuals::tick_species(
            world,
            mob,
            &format!("baby_{name}"),
            view,
            if dancing {
                "dance"
            } else if name == "nulljaw" {
                nulljaw_movement_clip(view.motion)
            } else if matches!(
                name,
                "varasuchus" | "volitans" | "ignivorus" | "atroxiia" | "raevyx"
            ) {
                crate::baby::eating_clip(mob.id()).unwrap_or(if moving { "walk" } else { "idle" })
            } else if moving {
                "walk"
            } else {
                "idle"
            },
        );
        return false;
    }
    crate::hunt::tick(world, mob, name);
    crate::senses::tick(world, mob, name);
    crate::roost::owner_tick(world, mob, name);
    let stegonaut_sit = (name == "stegonaut")
        .then(|| crate::combat_stegonaut::sit_tick(mob))
        .flatten();
    let wet = if name == "varasuchus" {
        crate::combat_varasuchus::wet(world, mob, view.position)
    } else if name == "stegonaut" {
        crate::combat_stegonaut::wet(world, mob)
    } else {
        species.swim.is_some()
            && matches!(
                world.fluid_id(flight::cell(view.position)).as_deref(),
                Some("minecraft:water" | "minecraft:flowing_water")
            )
    };
    if swarm::damage(name).is_some() {
        if crate::nucleus::clean_up(world, mob) {
            swarm::forget(mob.id());
            return false;
        }
        swarm::hover(world, mob, view);
    }
    let clip = if cfg!(feature = "original-assets") {
        (!(name == "stegonaut" && wet))
            .then(|| crate::roost::sleep_clip(mob.id()))
            .flatten()
            .map(|clip| crate::roost::water_sleep_clip(clip, name == "volitans" && wet))
            .or_else(|| crate::senses::assessment_clip(mob, name))
    } else {
        None
    };
    let movement_override = clip;
    let vara_movement = (name == "varasuchus").then(|| {
        if crate::wild::active(mob) {
            crate::wild::ride_clip(wet)
        } else if let Some(clip) = crate::combat_varasuchus::sit_clip(mob) {
            clip
        } else if wet {
            crate::combat_varasuchus::swimming_clip(mob, view)
        } else {
            crate::combat_varasuchus::ground_clip(mob, view)
        }
    });
    let clip = clip.or_else(|| {
        if name == "nulljaw" {
            let mounted = MOBS
                .get()
                .is_some_and(|mobs| !mobs.passengers(mob).is_empty());
            return Some(nulljaw_adult_clip(
                crate::combat_nulljaw::clip(mob),
                mounted,
                view.motion,
            ));
        }
        if name == "stegonaut" {
            return crate::combat_stegonaut::clip(mob)
                .or(wet.then_some("swim"))
                .or(stegonaut_sit)
                .or_else(|| {
                    Some(crate::combat_stegonaut::ground_clip(
                        mob,
                        view.motion[0].hypot(view.motion[2]) > 0.035,
                    ))
                });
        }
        if name == "varasuchus" {
            crate::combat_varasuchus::clip(mob).or_else(|| crate::baby::eating_clip(mob.id()))
        } else if name == crate::ivy::SPECIES {
            crate::ivy::downed_clip(mob)
                .or_else(|| {
                    crate::ivy::combat_clip(mob.id(), view.motion[0].hypot(view.motion[2]) > 0.035)
                })
                .or_else(|| crate::ivy::ladder_clip(mob.id(), view.motion))
        } else {
            None
        }
    });
    let clip = if name == "raevyx" {
        let combat = crate::combat_raevyx::ambient(world, mob, view);
        let sit = crate::combat::raevyx_sit_tick(mob);
        crate::baby::eating_clip(mob.id())
            .or_else(|| crate::stun::raevyx_stunned(mob).then_some("stunned"))
            .or(combat)
            .or_else(|| crate::cindervane_wild::drinking(mob.id()).then_some("drinking"))
            .or(clip)
            .or(sit)
    } else {
        clip
    };
    let clip = if name == "ignivorus" {
        crate::tree_destruction::tick(world, mob, view.motion);
        crate::combat_ignivorus::ambient(world, mob);
        crate::combat_ignivorus::clip(mob)
            .or_else(|| crate::baby::eating_clip(mob.id()))
            .or_else(|| crate::stun::ignivorus_stunned(mob).then_some("stunned"))
            .or_else(|| crate::cindervane_wild::drinking(mob.id()).then_some("drinking"))
            .or(clip)
            .or_else(|| crate::combat_ignivorus::sit_clip(mob))
    } else {
        clip
    };
    let volitans_stun = (name == "volitans" && crate::stun::volitans_stunned(mob))
        .then_some(if wet { "underwater_stunned" } else { "stunned" });
    let volitans_eat = (name == "volitans")
        .then(|| crate::baby::eating_clip(mob.id()))
        .flatten();
    let clip = volitans_eat.or(volitans_stun).or(clip);
    let clip = if name == "atroxiia" {
        let wet = crate::combat_atroxiia::wet(world, mob);
        let sit = crate::combat_atroxiia::sit_tick(mob, wet);
        let rider = crate::combat_atroxiia::rider_clip(mob);
        let jump = rider.filter(|c| matches!(*c, "jump" | "jump_landed"));
        crate::baby::eating_clip(mob.id())
            .or(jump)
            .or_else(|| crate::stun::atroxiia_stunned(mob).then_some("stunned"))
            .or_else(|| crate::senses::assessment_clip(mob, name))
            .or(rider)
            .or_else(|| crate::combat_atroxiia::clip(mob))
            .or_else(|| (!wet).then(|| crate::roost::sleep_clip(mob.id())).flatten())
            .or(sit)
            .or_else(|| Some(crate::combat_atroxiia::movement_clip(mob, view, wet)))
    } else {
        clip
    };
    let clip = clip
        .or(volitans_animation.and_then(|animation| animation.clip))
        .or_else(|| swarm::clip(mob.id(), moddedmc_api::tick_count()))
        .or_else(|| crate::rider_flight::visual_clip(mob.id(), moddedmc_api::tick_count()))
        .or(vara_movement)
        .unwrap_or_else(|| species.clip(view, wet));
    let clip = if name == crate::ivy::SPECIES && crate::dance::tick(world, mob, name) {
        "dance"
    } else {
        clip
    };
    let layers = vara_movement
        .map(|movement| {
            let mut layers = crate::combat_varasuchus::animation_layers(
                mob,
                movement_override.or(Some(movement)),
            );
            layers.interaction = crate::baby::eating_clip(mob.id());
            layers
        })
        .or_else(|| {
            volitans_animation.map(|animation| {
                let mut layers =
                    animation.layers(volitans_stun.or(movement_override), species.clip(view, wet));
                layers.interaction = volitans_eat;
                layers
            })
        });
    visuals::tick_species_layered(world, mob, name, view, clip, layers);
    false
}

fn nulljaw_movement_clip(motion: [f64; 3]) -> &'static str {
    if flight::length_squared(motion) > 0.003 {
        "hover"
    } else {
        "idle"
    }
}

// shortcut: the rig selects one clip, so the mounted overlay takes precedence
// over movement until independent animation controllers are supported.
fn nulljaw_adult_clip(
    action: Option<&'static str>,
    mounted: bool,
    motion: [f64; 3],
) -> &'static str {
    action.unwrap_or_else(|| {
        if mounted {
            "hand_holding"
        } else {
            nulljaw_movement_clip(motion)
        }
    })
}

fn stegonaut_baby_clip(
    wet: bool,
    rest: Option<&'static str>,
    dancing: bool,
    movement: &'static str,
) -> &'static str {
    if wet {
        "swim"
    } else if let Some(rest) = rest {
        rest
    } else if dancing {
        "dance"
    } else {
        movement
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_group_egg_lacks_a_native_target() {
        let native: Vec<_> = egg_names()
            .filter_map(|(name, _)| native_egg(name).map(|target| (name, target)))
            .collect();
        assert_eq!(native.len(), 14);
        assert_eq!(
            native_egg(crate::ivy::EGG),
            Some((crate::ivy::SPECIES, "villager"))
        );
        assert_eq!(native_egg("moop"), Some(("moop", "cod")));
        assert_eq!(native_egg("cindervane"), Some(("cindervane", "ravager")));
        assert_eq!(native_egg(SWARM_EGG), None);
    }

    #[test]
    fn swarm_egg_attempts_both_side_members_even_if_center_is_obstructed() {
        let clicked = Pos { x: 0, y: 64, z: 0 };
        let adjacent = Pos { y: 65, ..clicked };
        assert!(egg_origin(clicked, adjacent, false, false, || false).is_none());
        assert_eq!(
            egg_origin(clicked, adjacent, false, true, || false),
            Some(adjacent)
        );
        let mut attempts = Vec::new();
        assert!(spawn_swarm([0.5, 65.0, 0.5], |member, at| {
            attempts.push((member.to_owned(), at[0].floor() as i32));
            member == "latcher"
        }));
        assert_eq!(
            attempts,
            [
                ("latcher".to_owned(), -2),
                ("winged".to_owned(), 0),
                ("whettled".to_owned(), 2)
            ]
        );
        assert!(!spawn_swarm([0.5, 65.0, 0.5], |_, _| false));
    }

    #[test]
    fn happiness_modifies_every_roster_dragon_flying_attribute() {
        for species in SPECIES {
            let flying = matches!(
                species.name,
                "raevyx" | "ignivorus" | "volitans" | "nulljaw"
            );
            for (happiness, amount) in [
                (None, 0.0),
                (Some(100), 0.0),
                (Some(60), 0.0),
                (Some(45), -0.25),
                (Some(30), -0.5),
                (Some(0), -0.5),
            ] {
                assert_eq!(
                    species.flight_happiness_modifier(happiness),
                    flying.then_some(amount),
                    "{}: {happiness:?}",
                    species.name
                );
            }
        }
    }

    #[test]
    fn nulljaw_movement_uses_three_axis_threshold_and_mounted_pose() {
        assert_eq!(nulljaw_movement_clip([0.0; 3]), "idle");
        assert_eq!(nulljaw_movement_clip([0.05, 0.0, 0.0]), "idle");
        assert_eq!(nulljaw_movement_clip([0.0, 0.055, 0.0]), "hover");
        assert_eq!(nulljaw_movement_clip([0.04, 0.04, 0.0]), "hover");
        assert_eq!(nulljaw_adult_clip(None, true, [0.0; 3]), "hand_holding");
        assert_eq!(nulljaw_adult_clip(Some("bite"), true, [0.0; 3]), "bite");
    }

    #[test]
    fn stegonaut_baby_movement_prioritizes_water_rest_and_dance() {
        assert_eq!(stegonaut_baby_clip(true, Some("sit"), true, "walk"), "swim");
        assert_eq!(stegonaut_baby_clip(false, Some("sit"), true, "walk"), "sit");
        assert_eq!(stegonaut_baby_clip(false, None, true, "walk"), "dance");
        assert_eq!(stegonaut_baby_clip(false, None, false, "run"), "run");
    }

    #[test]
    fn nulljaw_idle_look_yields_to_flight_and_has_no_ground_wander() {
        assert_eq!(
            ordinary_idle_goals("nulljaw", false).collect::<Vec<_>>(),
            [(ai::IDLE_LOOK, 6, goal_control::LOOK)]
        );
        assert_eq!(
            ordinary_idle_goals("raevyx", false).collect::<Vec<_>>(),
            [
                (ai::IDLE_LOOK, 3, goal_control::LOOK),
                (ai::GROUND_WANDER, 4, goal_control::MOVE),
            ]
        );
        assert_eq!(
            ordinary_idle_goals("winged", true).collect::<Vec<_>>(),
            [
                (ai::IDLE_LOOK, 8, goal_control::LOOK),
                (swarm::WANDER, 7, goal_control::MOVE),
            ]
        );
    }

    #[test]
    fn melee_bases_preserve_carriers_and_ignivorus_growth() {
        assert_eq!(melee_base("raevyx", false), Some(12.0));
        assert_eq!(melee_base("varasuchus", false), Some(10.0));
        assert_eq!(melee_base("varasuchus", true), Some(10.0));
        assert_eq!(melee_base("nulljaw", false), Some(2.0));
        assert_eq!(melee_base("ignivorus", false), Some(50.0));
        assert_eq!(melee_base("ignivorus", true), Some(0.0));
        assert_eq!(melee_base("cindervane", false), None);
        assert_eq!(melee_base("mossback", false), None);
    }

    #[test]
    fn atroxiia_step_height_matches_constructor() {
        let height = SPECIES
            .iter()
            .find(|s| s.name == "atroxiia")
            .unwrap()
            .attributes()
            .into_iter()
            .find(|(key, _)| *key == "minecraft:step_height")
            .unwrap()
            .1;
        assert!((height - 1.25).abs() < 1e-6);
    }

    #[test]
    fn varasuchus_step_height_matches_constructor() {
        let attributes = SPECIES
            .iter()
            .find(|s| s.name == "varasuchus")
            .unwrap()
            .attributes();
        let step = attributes
            .iter()
            .find(|(key, _)| *key == "minecraft:step_height")
            .unwrap()
            .1;
        assert!((step - 1.25).abs() < 1e-9);
    }

    #[test]
    fn released_adult_attributes_replace_carrier_defaults() {
        for (name, armor, range, knockback, attack) in [
            ("raevyx", 8.0, 64.0, 1.0, 0.0),
            ("ignivorus", 4.0, 128.0, 2.0, 50.0),
            ("stegonaut", 15.0, 32.0, 1.0, 2.0),
            ("varasuchus", 8.0, 32.0, 1.0, 10.0),
            ("volitans", 6.0, 64.0, 0.0, 0.0),
            ("atroxiia", 10.0, 32.0, 1.0, 10.0),
            ("nulljaw", 4.0, 48.0, 0.0, 0.0),
            ("moop", 0.0, 16.0, 0.0, 0.0),
            ("mossback", 0.0, 16.0, 0.0, 0.0),
            ("latcher", 0.0, 64.0, 0.0, 4.0),
            ("winged", 0.0, 64.0, 0.0, 1.5),
            ("whettled", 0.0, 64.0, 0.0, 4.0),
            (crate::ivy::SPECIES, 0.0, 32.0, 0.0, 4.0),
        ] {
            let attributes = SPECIES
                .iter()
                .find(|s| s.name == name)
                .unwrap()
                .attributes();
            for (key, value) in [
                ("minecraft:armor", armor),
                ("minecraft:follow_range", range),
                ("minecraft:knockback_resistance", knockback),
                ("minecraft:attack_damage", attack),
            ] {
                assert!(attributes.contains(&(key, value)), "{name}: {key}");
            }
        }
    }

    #[test]
    fn raevyx_step_height_matches_constructor() {
        let attributes = SPECIES
            .iter()
            .find(|s| s.name == "raevyx")
            .unwrap()
            .attributes();
        let height = attributes
            .iter()
            .find(|(key, _)| *key == "minecraft:step_height")
            .unwrap()
            .1;
        assert!((height - 1.25).abs() < 1e-9);
    }

    #[test]
    fn stegonaut_steps_up_one_and_a_quarter_blocks() {
        let attributes = SPECIES
            .iter()
            .find(|s| s.name == "stegonaut")
            .unwrap()
            .attributes();
        let height = attributes
            .iter()
            .find(|(key, _)| *key == "minecraft:step_height")
            .unwrap()
            .1;
        assert!((height - 1.25).abs() < 1e-6);
    }

    #[test]
    fn dragons_do_not_take_landing_damage_from_their_carriers() {
        for species in SPECIES {
            let dragon = matches!(
                species.name,
                "raevyx"
                    | "ignivorus"
                    | "volitans"
                    | "nulljaw"
                    | "stegonaut"
                    | "varasuchus"
                    | "atroxiia"
                    | "latcher"
                    | "winged"
                    | "whettled"
            );
            assert_eq!(
                species
                    .attributes()
                    .contains(&("minecraft:fall_damage_multiplier", 0.0)),
                dragon,
                "{}",
                species.name
            );
        }
    }

    #[test]
    fn moop_uses_the_released_swim_speeds_and_land_clip() {
        let moop = SPECIES
            .iter()
            .find(|species| species.name == "moop")
            .unwrap();
        for (motion, wet, clip) in [
            ([0.2, 0.0, 0.0], false, "on_land"),
            ([0.0, 0.2, 0.0], true, "idle"),
            ([0.03, 0.0, 0.0], true, "swim"),
            ([0.08, 0.0, 0.08], true, "swim_fast"),
        ] {
            assert_eq!(
                moop.clip(
                    EntityView {
                        motion,
                        ..EntityView::default()
                    },
                    wet
                ),
                clip
            );
        }
    }
}
