use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::ExperienceOrbSnapshot,
    content::{self, World},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension},
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Carriers)?;
        entities.require_extension(EntitiesExtension::Player)?;
        effects::require()?.require_orb_debit()
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("orb_probe_partial", "Debit bounded XP from live orbs", 0)?;
        reg.add_command(
            "orb_probe_finish",
            "Verify and remove stacked remainders",
            1,
        )?;
        reg.add_command("orb_probe_empty", "Verify no experience orbs remain", 2)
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
    for id in entities.entities_matching(world, [-6., 145., -6.], [6., 156., 6.], -1, 0) {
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

moddedmc_api::export_mod!(Fixture, id = "orb_debit_probe");
