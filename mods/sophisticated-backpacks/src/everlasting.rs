//! Dropped everlasting backpacks use the vanilla bubble-column rise, then hover.
use crate::{HOST, everlasting, read_shared, single_bag};
use moddedmc_api::{abi, content::World, entities::Entity};
use std::hash::{BuildHasher, RandomState};

const PHASE_KEY: &str = "sophisticatedbackpacks:everlasting_phase";
// Named-root NBT compounds containing a single byte named p.
const RISING: &[u8] = &[10, 0, 0, 1, 0, 1, b'p', 1, 0];
const HOVERING: &[u8] = &[10, 0, 0, 1, 0, 1, b'p', 2, 0];

#[derive(Debug, PartialEq)]
enum Motion {
    Unchanged,
    Rise([f64; 3]),
    Hover,
}

fn motion(phase: Option<&[u8]>, wet: Option<bool>, velocity: [f64; 3]) -> Motion {
    if phase == Some(HOVERING) {
        Motion::Unchanged
    } else if wet == Some(true) {
        // Vanilla onInsideBubbleColumn(false): +0.06, capped at 0.7.
        Motion::Rise([velocity[0], (velocity[1] + 0.06).min(0.7), velocity[2]])
    } else if wet == Some(false) && phase == Some(RISING) {
        Motion::Hover
    } else {
        Motion::Unchanged
    }
}

fn below_world(min_y: Option<i32>, y: f64) -> bool {
    min_y.is_some_and(|floor| y < f64::from(floor) + 1.0)
}

fn set_motion(entity: Entity<'_>, velocity: [f64; 3]) -> bool {
    entity.change(&abi::EntityChange {
        mask: abi::SET_MOTION,
        motion: velocity,
        ..Default::default()
    })
}

pub(super) fn tick(world: World<'_>, now: u64, has_everlasting: bool) {
    let Some(host) = HOST.get() else { return };
    let check_mob_music = now.is_multiple_of(10);
    if !has_everlasting && !check_mob_music {
        return;
    }
    if check_mob_music {
        super::mob_backpacks::reconcile_playing(world, now);
    }
    let mut exclude = abi::ENTITY_HANGING | abi::ENTITY_PUSH_IGNORED | abi::ENTITY_IS_PLAYER;
    if !has_everlasting {
        exclude |= abi::ENTITY_NON_LIVING | abi::ENTITY_NO_MOD_EQUIPMENT;
    }
    let mut store = None;
    let rng = RandomState::new();
    // shortcut: needs host per-item tick callback to avoid scanning loaded entities.
    // The host's wide-box query visits existing index cells, not empty chunks.
    for id in
        host.entities
            .entities_matching(world, [-30_000_001.0; 3], [30_000_001.0; 3], -1, exclude)
    {
        host.entities.with_entity(world, id, |entity| {
            let Some(view) = entity.view() else {
                return;
            };
            if view.kind & abi::ENTITY_ITEM == 0 {
                if check_mob_music
                    && (view.kind & (abi::ENTITY_PLAYER | abi::ENTITY_LIVING)) == abi::ENTITY_LIVING
                {
                    super::mob_backpacks::music_tick(world, entity, now);
                }
                return;
            }
            if !has_everlasting {
                return;
            }
            let Some(raw) = host.stacks.entity_stack(entity) else {
                return;
            };
            if single_bag(&raw).is_none()
                || !store
                    .get_or_insert_with(|| read_shared(world))
                    .as_ref()
                    .is_some_and(|store| everlasting(store, &raw))
            {
                return;
            }
            let [x, y, z] = view.position;
            let phase = entity.data(PHASE_KEY);
            let wet = if below_world(world.min_y(), y) {
                Some(true)
            } else {
                entity.water_contact().map(|(water, _, lava)| water || lava)
            };
            match motion(phase.as_deref(), wet, view.motion) {
                Motion::Rise(velocity) => {
                    if set_motion(entity, velocity) && phase.as_deref() != Some(RISING) {
                        entity.set_data(PHASE_KEY, RISING);
                    }
                }
                Motion::Hover => {
                    if host.mobs.set_no_gravity(entity, true) && set_motion(entity, [0.0; 3]) {
                        entity.set_data(PHASE_KEY, HOVERING);
                    }
                }
                Motion::Unchanged => {}
            }
            host.mobs.set_on_fire(entity, 0);
            // Same one-in-twenty chance and offsets as the source entity.
            if rng.hash_one((now, id, 0u8)).is_multiple_of(20) {
                let fraction =
                    |axis| (rng.hash_one((now, id, axis)) >> 11) as f64 / (1u64 << 53) as f64;
                host.effects.particles(
                    world,
                    "minecraft:happy_villager",
                    [
                        x + 0.5 - fraction(1u8),
                        y + fraction(2u8) * 0.5,
                        z + 0.5 - fraction(3u8),
                    ],
                    [0.0, 0.1, 0.0],
                    1.0,
                    0,
                );
            }
        });
    }
    if now.is_multiple_of(20) {
        super::mob_backpacks::retire_music(world);
    }
    // Placed backpacks are removed from the explosion's destruction list.
    // Ray propagation still uses the static block resistance.
    // Dropped items use the host item explosion-immunity hook, which skips
    // both damage and knockback. Placed blocks still use static blast resistance.
}
