//! Linked Void Worm portal endpoints, backed by persistent native actors.
use moddedmc_api::{
    content::World,
    effects, entities, mobs,
    native_entity::{self, Event, Phase, Spawn},
    tags,
};
use serde::{Deserialize, Serialize};

pub(super) const LIFESPAN: u16 = 10_000;
const TRANSITION: u16 = 20;
const IGNORES: &str = "alexsmobs:void_portal_ignores";

#[derive(Serialize, Deserialize)]
struct Portal {
    void_portal_destination: [f64; 3],
    axis: usize,
    age: u16,
    #[serde(default)]
    link: Option<Link>,
}

#[derive(Serialize, Deserialize)]
struct Link {
    sister: [u8; 16],
    direction: [i8; 3],
}

impl Portal {
    fn open(&self) -> bool {
        self.age > TRANSITION && self.age < LIFESPAN - TRANSITION
    }
}

fn spawn_both(
    first: impl FnOnce() -> bool,
    second: impl FnOnce() -> bool,
    rollback: impl FnOnce(),
) -> bool {
    if !first() {
        return false;
    }
    if second() {
        true
    } else {
        rollback();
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
    let enter = std::array::from_fn(|i| {
        if i == axis {
            if direction[i].is_sign_negative() {
                -1
            } else {
                1
            }
        } else {
            0
        }
    });
    let exit = if exit_up {
        [0, 1, 0]
    } else {
        enter.map(|v| -v)
    };
    let first = super::gust::new_actor_uuid();
    let second = super::gust::new_actor_uuid();
    spawn_both(
        || spawn(world, first, from, to, second, enter),
        || spawn(world, second, to, from, first, exit),
        || {
            es.with_entity_uuid(world, first, |_, actor| actor.discard());
        },
    )
}

fn spawn(
    world: World<'_>,
    uuid: [u8; 16],
    position: [f64; 3],
    destination: [f64; 3],
    sister: [u8; 16],
    direction: [i8; 3],
) -> bool {
    let Some(axis) = direction.iter().position(|&offset| offset != 0) else {
        return false;
    };
    let portal = Portal {
        void_portal_destination: destination,
        axis,
        age: 0,
        link: Some(Link { sister, direction }),
    };
    let Ok(data) = serde_json::to_vec(&portal) else {
        return false;
    };
    super::gust::spawn_configured_actor(
        world,
        &Spawn {
            uuid,
            position,
            width: 0.5,
            height: 0.5,
            physics: false,
            data: &data,
        },
    )
}

fn contact_box(center: [f64; 3], axis: usize) -> [[f64; 3]; 2] {
    // EntityVoidPortal.java uses a 3 by 3 face and a thin axis, contracted
    // by 0.2 on every side for ordinary entity admission.
    let mut extent = [1.3; 3];
    extent[axis.min(2)] = 0.05;
    [
        std::array::from_fn(|i| center[i] - extent[i]),
        std::array::from_fn(|i| center[i] + extent[i]),
    ]
}

fn read_portal(actors: native_entity::Actors, entity: entities::Entity<'_>) -> Option<Portal> {
    serde_json::from_slice(&actors.data(entity)?).ok()
}

fn transport(event: &Event<'_>, portal: &Portal, position: [f64; 3]) {
    let (Some(link), Ok(es), Ok(actors), Ok(travel), Ok(mobs), Ok(tags)) = (
        portal.link.as_ref(),
        entities::require(),
        native_entity::require(),
        entities::require_portal_travel(),
        mobs::require(),
        tags::require(),
    ) else {
        return;
    };
    let bounds = contact_box(position, portal.axis);
    let nearby = es.entities_matching(
        event.world,
        bounds[0],
        bounds[1],
        event.actor.entity.id(),
        entities::ENTITY_SNEAKING | moddedmc_api::abi::ENTITY_PASSENGER,
    );
    if nearby.is_empty() {
        return;
    }
    // Old saved endpoints have no sister ID. A missing or unloaded sister
    // never grants travel to coordinates that once held a portal.
    let Some(Some((dimension, exit))) =
        es.with_entity_uuid(event.world, link.sister, |world, sister| {
            let peer = read_portal(actors, sister)?;
            if !peer.open() || peer.link?.sister != event.actor.uuid {
                return None;
            }
            let at = sister.view()?.position;
            let destination = std::array::from_fn(|i| at[i] + 2.0 * f64::from(link.direction[i]));
            Some((world.dimension_id()?, destination))
        })
    else {
        return;
    };
    for id in nearby {
        es.with_entity(event.world, id, |entity| {
            let carrier = entity.type_id();
            let kind = mobs.kind(entity).unwrap_or(carrier);
            if matches!(kind, super::void_worm::KIND | super::worm_parts::VOID)
                || tags.contains("entity_type", IGNORES, kind)
                || (carrier == "interaction" && read_portal(actors, entity).is_some())
            {
                return;
            }
            travel.enter(entity, event.world, bounds, dimension, exit, |_| {});
        });
    }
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
        if portal.age == 1 || portal.age == LIFESPAN - TRANSITION {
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
        if portal.open() && portal.age.is_multiple_of(2) {
            let mut spread = [0.85; 3];
            spread[portal.axis.min(2)] = 0.1;
            fx.particles(event.world, "minecraft:portal", v.position, spread, 0.04, 3);
        }
    }
    if portal.open() {
        transport(&event, &portal, v.position);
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
        let mut removed = false;
        assert!(!spawn_both(|| true, || false, || removed = true));
        assert!(removed);
        assert!(!spawn_both(
            || false,
            || panic!("unexpected spawn"),
            || panic!("unexpected rollback")
        ));
        assert!(spawn_both(
            || true,
            || true,
            || panic!("unexpected rollback")
        ));
    }

    #[test]
    fn older_portals_load_without_a_sister() {
        let old = br#"{"void_portal_destination":[4,5,6],"axis":1,"age":25}"#;
        let portal: Portal = serde_json::from_slice(old).unwrap();
        assert!(portal.open());
        assert!(portal.link.is_none());
    }

    #[test]
    fn contact_box_has_a_thin_axis_and_wide_face() {
        let [min, max] = contact_box([5.0, 10.0, 15.0], 1);
        assert!((max[0] - min[0] - 2.6).abs() < 1e-10);
        assert!((max[1] - min[1] - 0.1).abs() < 1e-10);
        assert!((max[2] - min[2] - 2.6).abs() < 1e-10);
    }
}
