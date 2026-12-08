use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, content,
    entities::{self, EntitiesExtension},
    equipment::{self, HandDrop, LivingUseState, Slot},
    mobs,
    stacks::{self, StacksExtension},
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        entities::require()?.require_extension(EntitiesExtension::Movement)?;
        let equipment = equipment::require()?;
        equipment.require_living_armor()?;
        equipment.require_living_hands()?;
        equipment.require_living_actions()?;
        mobs::require()?;
        equipment.require_spawn_equipment()?;
        stacks::require()?.require_extension(StacksExtension::Component)?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        equipment::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_spawn_equipment(reg, "minecraft:zombie", on_spawn_equipment)?;
        reg.add_command("abi_living_armor", "Verify living armor reads", 0)?;
        reg.add_command("abi_living_equip", "Equip and use a non-player's items", 1)?;
        reg.add_command(
            "abi_living_block",
            "Check non-player shield delay and health",
            2,
        )?;
        reg.add_command(
            "abi_living_unblock",
            "Check damage behind a shield and clear a hand",
            3,
        )?;
        reg.add_command("abi_living_equipped", "Check saved non-player equipment", 4)?;
        reg.add_command(
            "abi_living_drop",
            "Check living hand transfer into item entities",
            5,
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag == 5 {
            let passed = drop_hands(&command) == Some(true);
            moddedmc_api::info(&format!("abi living hand drop passed={passed}"));
            return i32::from(passed);
        }
        let result = if tag == 0 {
            check(&command)
        } else {
            actions(&command, tag)
        }
        .unwrap_or(false);
        let probe = ["armor", "equip", "block", "unblock", "equipped"]
            .get(tag as usize)
            .copied()
            .unwrap_or("unknown");
        moddedmc_api::info(&format!("abi living {probe} passed={result}"));
        i32::from(result)
    }
}

fn drop_hands(command: &Command<'_>) -> Option<bool> {
    let world = content::require().ok()?.command_world(command)?;
    let entities = entities::require().ok()?;
    let equipment = equipment::require().ok()?;
    let stacks = stacks::require().ok()?;
    let hand_drop = equipment::require_living_hand_drop().ok()?;
    let mut successes = 0;
    for id in entities.entities_in(world, [3000., 298., 3000.], [3012., 307., 3012.], 0) {
        let result = entities.with_entity(world, id, |owner| {
            let x = match owner.type_id() {
                "minecraft:player" | "player" => 3010.5,
                "minecraft:zombie" | "zombie" => 3007.5,
                _ => return Some(0),
            };
            for (main_hand, z) in [(true, 3003.5), (false, 3007.5)] {
                let expected = equipment.living_held_stack(owner, main_hand)?;
                let count = stacks.info(&expected)?.count;
                let mut request = HandDrop {
                    main_hand,
                    expected: &expected,
                    count: 1,
                    position: [x, 300.5, z],
                    velocity: [0.03125, 0.0, 0.0],
                    pickup_delay: 40,
                    extended_lifetime: false,
                };
                if !hand_drop.drop(world, owner, &request) || hand_drop.drop(world, owner, &request)
                {
                    return None;
                }
                let remaining = equipment.living_held_stack(owner, main_hand)?;
                if stacks.info(&remaining)?.count != count.checked_sub(1)? {
                    return None;
                }
                request.expected = &remaining;
                request.velocity[0] = f64::NAN;
                if hand_drop.drop(world, owner, &request) {
                    return None;
                }
            }
            Some(1)
        })??;
        successes += result;
    }
    Some(successes == 2)
}

fn on_spawn_equipment(
    world: content::World<'_>,
    mob: moddedmc_api::entities::Entity<'_>,
    roll: f32,
) {
    let passed = (0.0..1.0).contains(&roll)
        && equipment::require().ok().is_some_and(|equipment| {
            equipment
                .roll_spawn_equipment(world, mob, "abi_living:equipment")
                .is_some_and(|stack| {
                    equipment.set_living_equipment(mob, Slot::MainHand, Some(&stack), false)
                })
                && equipment.living_held_item(mob, true).as_deref() == Some("minecraft:iron_sword")
        });
    moddedmc_api::info(&format!("abi living spawn passed={passed}"));
}

fn check(command: &Command<'_>) -> Option<bool> {
    let world = content::require().ok()?.command_world(command)?;
    let entities = entities::require().ok()?;
    let equipment = equipment::require().ok()?;
    let stacks = stacks::require().ok()?;
    let mut player = false;
    let mut zombie = false;
    let mut boat = false;
    for id in entities.entities_in(world, [3000., 299., 3000.], [3010., 307., 3010.], 0) {
        entities.with_entity(world, id, |entity| {
            let armor = equipment.living_armor(entity);
            let old = equipment.worn_armor(entity);
            let hand = |main_hand| {
                let item = equipment.living_held_item(entity, main_hand);
                let count = equipment
                    .living_held_stack(entity, main_hand)
                    .and_then(|bytes| stacks.info(&bytes))
                    .map(|info| info.count);
                (item, count)
            };
            let main = hand(true);
            let offhand = hand(false);
            moddedmc_api::info(&format!(
                "abi armor {} {armor:?} old={old:?}",
                entity.type_id()
            ));
            match entity.type_id() {
                "minecraft:player" | "player" => {
                    player = armor.as_ref().is_some_and(|ids| {
                        ids == &[
                            "minecraft:iron_helmet",
                            "minecraft:air",
                            "minecraft:air",
                            "minecraft:leather_boots",
                        ]
                    }) && old == armor
                        && main == (Some("minecraft:stick".to_owned()), Some(4))
                        && offhand == (None, None);
                }
                "minecraft:zombie" | "zombie" => {
                    zombie = armor.as_ref().is_some_and(|ids| {
                        ids == &[
                            "minecraft:golden_helmet",
                            "minecraft:iron_chestplate",
                            "minecraft:air",
                            "minecraft:air",
                        ]
                    }) && old.is_none()
                        && main == (Some("minecraft:apple".to_owned()), Some(3))
                        && offhand == (Some("minecraft:torch".to_owned()), Some(2));
                }
                "minecraft:oak_boat" | "oak_boat" => {
                    boat = armor.is_none()
                        && old.is_none()
                        && main == (None, None)
                        && offhand == (None, None);
                }
                _ => {}
            }
        });
    }
    Some(player && zombie && boat)
}

fn stack(id: &str, count: i32) -> Vec<u8> {
    let mut bytes = vec![10, 0, 0, 8, 0, 2, b'i', b'd'];
    bytes.extend((id.len() as u16).to_be_bytes());
    bytes.extend(id.bytes());
    bytes.extend([3, 0, 5, b'c', b'o', b'u', b'n', b't']);
    bytes.extend(count.to_be_bytes());
    bytes.push(0);
    bytes
}

fn actions(command: &Command<'_>, tag: u64) -> Option<bool> {
    let world = content::require().ok()?.command_world(command)?;
    let entities = entities::require().ok()?;
    let equipment = equipment::require().ok()?;
    let mobs = mobs::require().ok()?;
    let stacks = stacks::require().ok()?;
    let mut zombie = false;
    let mut rejected = 0;
    for id in entities.entities_in(world, [3000., 299., 3000.], [3010., 307., 3010.], 0) {
        entities.with_entity(world, id, |entity| {
            let kind = entity.type_id().trim_start_matches("minecraft:");
            if kind != "zombie" {
                if tag == 1
                    && matches!(kind, "player" | "oak_boat")
                    && !equipment.set_living_equipment(entity, Slot::MainHand, None, false)
                    && !equipment.start_living_use(entity, true, 0)
                    && !equipment.stop_living_use(entity)
                    && !equipment.swing_living_arm(entity, true)
                    && equipment.living_use_state(entity).is_some() == (kind == "player")
                {
                    rejected += 1;
                }
                return;
            }
            let idle = LivingUseState {
                main_hand: None,
                blocking: false,
            };
            let blocking = LivingUseState {
                main_hand: Some(false),
                blocking: true,
            };
            zombie = match tag {
                1 => {
                    equipment.set_living_equipment(
                        entity,
                        Slot::MainHand,
                        Some(&stack("minecraft:bow", 1)),
                        false,
                    ) && !equipment.set_living_equipment(
                        entity,
                        Slot::MainHand,
                        Some(b"invalid"),
                        false,
                    ) && equipment.living_held_item(entity, true).as_deref()
                        == Some("minecraft:bow")
                        && equipment.set_living_equipment(
                            entity,
                            Slot::OffHand,
                            Some(&stack("minecraft:shield", 1)),
                            false,
                        )
                        && equipment.set_living_equipment(
                            entity,
                            Slot::Head,
                            Some(&stack("minecraft:diamond_helmet", 1)),
                            false,
                        )
                        && equipment.start_living_use(entity, true, 0)
                        && equipment.living_use_state(entity)
                            == Some(LivingUseState {
                                main_hand: Some(true),
                                blocking: false,
                            })
                        && !equipment.start_living_use(entity, false, 0)
                        && equipment.stop_living_use(entity)
                        && equipment.living_use_state(entity) == Some(idle)
                        && equipment.swing_living_arm(entity, true)
                        && equipment.swing_living_arm(entity, false)
                        && equipment.start_living_use(entity, false, 0)
                        && equipment.living_use_state(entity)
                            == Some(LivingUseState {
                                main_hand: Some(false),
                                blocking: false,
                            })
                }
                2 => {
                    equipment.start_living_use(entity, false, 0)
                        && equipment.living_use_state(entity) == Some(blocking)
                        && mobs.health(entity) == Some((20.0, 20.0))
                        && equipment
                            .living_held_stack(entity, false)
                            .is_some_and(|bytes| {
                                stacks.component(&bytes, "minecraft:damage")
                                    != stacks.component(
                                        &stack("minecraft:shield", 1),
                                        "minecraft:damage",
                                    )
                            })
                }
                3 => {
                    equipment.living_use_state(entity) == Some(blocking)
                        && mobs
                            .health(entity)
                            .is_some_and(|(health, max)| health < max)
                        && equipment.set_living_equipment(entity, Slot::OffHand, None, false)
                        && equipment.living_use_state(entity) == Some(idle)
                        && !equipment.start_living_use(entity, false, 0)
                        && equipment.living_held_item(entity, false).is_none()
                }
                4 => {
                    equipment.living_held_item(entity, true).as_deref() == Some("minecraft:bow")
                        && equipment.living_held_item(entity, false).is_none()
                        && equipment.living_use_state(entity) == Some(idle)
                        && equipment
                            .living_armor(entity)
                            .is_some_and(|armor| armor[0] == "minecraft:diamond_helmet")
                }
                _ => false,
            };
        });
    }
    Some(zombie && (tag != 1 || rejected == 2))
}

moddedmc_api::export_mod!(Fixture);
