use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::ExperienceOrbSnapshot,
    content::{self, World},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension},
    stacks,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Carriers)?;
        entities.require_extension(EntitiesExtension::Player)?;
        stacks::require_ground_entities()?;
        stacks::require()?;
        effects::require()?.require_orb_debit()
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        stacks::require_ground_entities()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_void(reg, void_probe)?;
        reg.add_command("orb_probe_partial", "Debit bounded XP from live orbs", 0)?;
        reg.add_command(
            "orb_probe_finish",
            "Verify and remove stacked remainders",
            1,
        )?;
        reg.add_command("orb_probe_empty", "Verify no experience orbs remain", 2)?;
        reg.add_command("ground_probe_items", "Verify guarded ground item extraction", 3)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = command
            .player
            .as_ref()
            .and_then(|player| player.with_entity_context(|world, _| check(world, tag)))
            .flatten()
            .unwrap_or(false);
        moddedmc_api::info(&format!("orb debit tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

fn void_probe(_world: World<'_>, item: moddedmc_api::entities::Entity<'_>) -> bool {
    if let Some(view) = item.view()
        && view.position[1] < -128.0
        && item.has_scoreboard_tag("ground_void_probe")
    {
        moddedmc_api::info("ground void callback reached live tagged item");
    }
    false
}

const fn state(value: u32, count: u32) -> ExperienceOrbSnapshot {
    ExperienceOrbSnapshot {
        value,
        count,
        total: value as u64 * count as u64,
    }
}

fn orbs(
    world: World<'_>,
    entities: Entities,
    effects: Effects,
) -> Vec<(i32, ExperienceOrbSnapshot)> {
    let mut found = Vec::new();
    let Ok(ground) = stacks::require_ground_entities() else {
        return found;
    };
    for id in ground.query(world, [-6., 145., -6.], [6., 156., 6.], true) {
        if let Some(Some(snapshot)) =
            entities.with_entity(world, id, |entity| effects.experience_orb_snapshot(entity))
        {
            found.push((id, snapshot));
        }
    }
    found.sort_by_key(|(_, snapshot)| (snapshot.value, snapshot.count));
    found
}

fn check(world: World<'_>, tag: u64) -> Option<bool> {
    let entities = entities::require().ok()?;
    if tag == 3 {
        return check_items(world, entities);
    }
    let effects = effects::require().ok()?;
    let before = orbs(world, entities, effects);
    let states = |orbs: &[(i32, ExperienceOrbSnapshot)]| {
        orbs.iter()
            .map(|(_, snapshot)| *snapshot)
            .collect::<Vec<_>>()
    };
    match tag {
        0 => {
            if states(&before) != [state(7, 1), state(7, 4)] {
                return Some(false);
            }
            let (single, single_old) = before[0];
            let (stack, stack_old) = before[1];
            let single_ok = entities.with_entity(world, single, |orb| {
                !effects.debit_experience_orb(orb, single_old, 0)
                    && !effects.debit_experience_orb(orb, single_old, 8)
                    && !effects.debit_experience_orb(orb, state(1, 7), 3)
                    && effects.debit_experience_orb(orb, single_old, 3)
                    && !effects.debit_experience_orb(orb, single_old, 1)
                    && effects.experience_orb_snapshot(orb) == Some(state(4, 1))
            })?;
            let stack_ok = entities.with_entity(world, stack, |orb| {
                !effects.debit_experience_orb(orb, state(14, 2), 9)
                    && effects.debit_experience_orb(orb, stack_old, 9)
                    && !effects.debit_experience_orb(orb, stack_old, 1)
                    && effects.experience_orb_snapshot(orb) == Some(state(7, 2))
            })?;
            let after = orbs(world, entities, effects);
            Some(
                single_ok
                    && stack_ok
                    && states(&after) == [state(4, 1), state(5, 1), state(7, 2)]
                    && after
                        .iter()
                        .map(|(_, snapshot)| snapshot.total)
                        .sum::<u64>()
                        == 23,
            )
        }
        1 => {
            if states(&before) != [state(4, 1), state(5, 1), state(7, 2)] {
                return Some(false);
            }
            // Leave the partially debited single orb for ordinary player pickup.
            for (id, expected) in before.into_iter().skip(1) {
                let removed = entities.with_entity(world, id, |orb| {
                    effects.debit_experience_orb(orb, expected, expected.total)
                        && effects.experience_orb_snapshot(orb).is_none()
                        && !effects.debit_experience_orb(orb, expected, 1)
                })?;
                if !removed || entities.with_entity(world, id, |_| ()).is_some() {
                    return Some(false);
                }
            }
            Some(states(&orbs(world, entities, effects)) == [state(4, 1)])
        }
        2 => Some(before.is_empty()),
        _ => Some(false),
    }
}

fn check_items(world: World<'_>, entities: Entities) -> Option<bool> {
    let ground = stacks::require_ground_entities().ok()?;
    let stacks = stacks::require().ok()?;
    let min = [-6., 145., -6.];
    let max = [6., 156., 6.];
    let items = ground.query(world, min, max, false);
    if items.len() != 2 || !ground.query(world, min, max, true).is_empty() {
        return Some(false);
    }
    let mut finite = 0;
    let mut infinite = 0;
    for id in items {
        let (delay, ok) = entities.with_entity(world, id, |item| {
            let delay = ground.pickup_delay(item)?;
            let old = stacks.entity_stack(item)?;
            if delay == 32767 {
                return Some((delay, !ground.take_items(item, &old, 1, true)
                    && stacks.entity_stack(item).as_deref() == Some(old.as_slice())));
            }
            let ok = delay > 255
                && stacks.info(&old)?.count == 5
                && !ground.take_items(item, &old, 0, true)
                && !ground.take_items(item, &old, 6, true)
                && !ground.take_items(item, &old, 1, false)
                && ground.take_items(item, &old, 2, true)
                && !ground.take_items(item, &old, 1, true);
            let remaining = stacks.entity_stack(item)?;
            Some((delay, ok && stacks.info(&remaining)?.count == 3
                && ground.take_items(item, &remaining, 3, true)
                && ground.pickup_delay(item).is_none()))
        })??;
        if !ok {
            return Some(false);
        }
        if delay == 32767 {
            infinite += 1;
        } else {
            finite += 1;
        }
    }
    Some(finite == 1 && infinite == 1 && ground.query(world, min, max, false).len() == 1)
}

moddedmc_api::export_mod!(Fixture, id = "orb_debit_probe");
