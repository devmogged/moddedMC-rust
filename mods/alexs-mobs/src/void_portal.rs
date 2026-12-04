//! Same-world Void Worm portal endpoints, backed by persistent native actors.
use moddedmc_api::{
    content::World,
    effects, entities,
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};

pub(super) const LIFESPAN: u16 = 10_000;

#[derive(Serialize, Deserialize)]
struct Portal {
    void_portal_destination: [f64; 3],
    axis: usize,
    age: u16,
}

fn spawn_both(
    first: impl FnOnce() -> Option<[u8; 16]>,
    second: impl FnOnce() -> bool,
    rollback: impl FnOnce([u8; 16]),
) -> bool {
    let Some(id) = first() else { return false };
    if second() {
        true
    } else {
        rollback(id);
        false
    }
}

pub(super) fn spawn_pair(
    world: World<'_>,
    from: [f64; 3],
    to: [f64; 3],
    direction: [f64; 3],
    exit_up: bool,
) -> bool {
    let axis = (0..3)
        .max_by(|&a, &b| direction[a].abs().total_cmp(&direction[b].abs()))
        .unwrap_or(2);
    let Ok(es) = entities::require() else {
        return false;
    };
    let spawn = |at, destination, axis| {
        let portal = Portal {
            void_portal_destination: destination,
            axis,
            age: 0,
        };
        let data = serde_json::to_vec(&portal).ok()?;
        super::gust::spawn_sized_actor_id(world, at, 0.5, 0.5, false, &data)
    };
    spawn_both(
        || spawn(from, to, axis),
        || spawn(to, from, if exit_up { 1 } else { axis }).is_some(),
        |id| {
            es.with_entity_uuid(world, id, |_, actor| actor.discard());
        },
    )
}

pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let Ok(mut portal) = serde_json::from_slice::<Portal>(data) else {
        return false;
    };
    let actor = event.actor.entity;
    let Some(v) = actor.view() else { return false };
    portal.age = portal.age.saturating_add(1);
    if let Ok(fx) = effects::require() {
        if portal.age == 1 || portal.age == LIFESPAN - 20 {
            fx.emit_game_event(
                event.world,
                "minecraft:entity_place",
                v.position,
                Some(actor.id()),
            );
            fx.play_sound(
                event.world,
                v.position,
                "minecraft:block.portal.trigger",
                5,
                1.,
                1.,
            );
        }
        if portal.age > 20 && portal.age < LIFESPAN - 20 && portal.age.is_multiple_of(2) {
            let mut spread = [0.85; 3];
            spread[portal.axis.min(2)] = 0.1;
            fx.particles(event.world, "minecraft:portal", v.position, spread, 0.04, 3);
        }
    }
    if portal.age >= LIFESPAN {
        actor.discard();
    } else if let Ok(data) = serde_json::to_vec(&portal) {
        event.actor.set_data(&data);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_second_endpoint_discards_only_the_first() {
        let id = [7; 16];
        let mut removed = None;
        assert!(!spawn_both(|| Some(id), || false, |id| removed = Some(id)));
        assert_eq!(removed, Some(id));
        assert!(!spawn_both(
            || None,
            || panic!("unexpected spawn"),
            |_| panic!("unexpected rollback")
        ));
        assert!(spawn_both(
            || Some(id),
            || true,
            |_| panic!("unexpected rollback")
        ));
    }
}
