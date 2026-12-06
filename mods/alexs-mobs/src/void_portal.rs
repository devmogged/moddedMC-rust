//! Linked Void Worm portal endpoints, backed by persistent native actors.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    chunks::ChunkTicket,
    content::{World, loaded_worlds},
    effects, entities,
    interaction::{ItemUse, ItemUseStagePhase},
    mobs,
    native_entity::{self, Event, Phase, Spawn},
    player_transactions::StackEdit,
    private_mesh::{self, Mesh, Quad},
    tags,
};
use serde::{Deserialize, Serialize};

pub(super) const LIFESPAN: u16 = 10_000;
pub(super) const SHATTERED_LIFESPAN: u16 = 2000;
const TRANSITION: u16 = 20;
const IGNORES: &str = "alexsmobs:void_portal_ignores";
const SISTER_LOAD_WINDOW: u16 = 60;
static SISTER_LOADS: LazyLock<Mutex<HashMap<[u8; 16], ChunkTicket>>> =
    LazyLock::new(Mutex::default);
const PORTAL_TEXTURE: &str = "minecraft:textures/block/nether_portal.png";
const DRAW_INTERVAL: u16 = 4;
const VIEW_DISTANCE: f64 = 48.0;

#[derive(Serialize, Deserialize)]
struct Portal {
    void_portal_destination: [f64; 3],
    axis: usize,
    age: u16,
    #[serde(default = "worm_lifespan")]
    lifespan: u16,
    #[serde(default)]
    link: Option<Link>,
    #[serde(default, skip_serializing_if = "is_zero")]
    sister_load_until: u16,
    #[serde(default)]
    shattered: bool,
    #[serde(default, alias = "cleared")]
    obstruction_cleared: bool,
}

fn is_zero(value: &u16) -> bool {
    *value == 0
}

#[derive(Serialize, Deserialize)]
struct Link {
    sister: [u8; 16],
    direction: [i8; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ticket_dimension: Option<String>,
}

const fn worm_lifespan() -> u16 {
    LIFESPAN
}

impl Portal {
    fn shattered(&self) -> bool {
        self.shattered
            || self.lifespan == SHATTERED_LIFESPAN
                && self
                    .link
                    .as_ref()
                    .is_some_and(|link| link.ticket_dimension.is_some())
    }

    fn open(&self) -> bool {
        self.age > TRANSITION && self.age < self.closing_age()
    }

    fn closing_age(&self) -> u16 {
        self.lifespan.saturating_sub(TRANSITION)
    }

    fn linked(destination: [f64; 3], lifespan: u16, link: Link) -> Option<Self> {
        let axis = link.direction.iter().position(|&offset| offset != 0)?;
        Some(Self {
            void_portal_destination: destination,
            axis,
            age: 0,
            lifespan,
            link: Some(link),
            sister_load_until: 0,
            shattered: false,
            obstruction_cleared: false,
        })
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
            // The worm sets the attachment toward its entry. Travel offsets
            // two blocks away from the attachment.
            if direction[i].is_sign_negative() {
                1
            } else {
                -1
            }
        } else {
            0
        }
    });
    let exit = if exit_up {
        [0, -1, 0]
    } else {
        enter.map(|v| -v)
    };
    let first = super::gust::new_actor_uuid();
    let second = super::gust::new_actor_uuid();
    let (Some(portal), Some(sister)) = (
        Portal::linked(
            to,
            LIFESPAN,
            Link {
                sister: second,
                direction: enter,
                ticket_dimension: None,
            },
        ),
        Portal::linked(
            from,
            LIFESPAN,
            Link {
                sister: first,
                direction: exit,
                ticket_dimension: None,
            },
        ),
    ) else {
        return false;
    };
    spawn_both(
        || spawn(world, first, from, &portal),
        || spawn(world, second, to, &sister),
        || {
            es.with_entity_uuid(world, first, |_, actor| actor.discard());
        },
    )
}

fn spawn(world: World<'_>, uuid: [u8; 16], position: [f64; 3], portal: &Portal) -> bool {
    let Ok(data) = serde_json::to_vec(portal) else {
        return false;
    };
    super::gust::spawn_configured_actor(world, &settings(uuid, position, &data))
}

fn settings(uuid: [u8; 16], position: [f64; 3], data: &[u8]) -> Spawn<'_> {
    Spawn {
        uuid,
        position,
        width: 0.5,
        height: 0.5,
        physics: false,
        data,
    }
}

pub(super) struct CarverExit {
    pub dimension: String,
    pub position: [f64; 3],
    pub direction: [i8; 3],
    pub lifespan: u16,
    pub shattered: bool,
}

/// Settle both endpoint publications and the held stack together.
pub(super) fn spawn_carver(
    ctx: &mut ItemUse<'_, ItemUseStagePhase>,
    player: entities::Entity<'_>,
    entrance: [f64; 3],
    exit: &CarverExit,
    edit: StackEdit<'_>,
) -> Option<[u8; 16]> {
    let worlds = loaded_worlds::require().ok()?;
    let stages = native_entity::require_staged_actor_pair().ok()?;
    let kind = super::gust::actor_kind()?;
    let first = super::gust::new_actor_uuid();
    let second = super::gust::new_actor_uuid();
    let mut portal = Portal::linked(
        exit.position,
        exit.lifespan,
        Link {
            sister: second,
            direction: exit.direction,
            ticket_dimension: Some(exit.dimension.clone()),
        },
    )?;
    let source_dimension = ctx.world.dimension_id()?;
    let return_direction = if source_dimension == exit.dimension {
        exit.direction.map(|offset| -offset)
    } else {
        [0, 1, 0]
    };
    let mut sister = Portal::linked(
        entrance,
        exit.lifespan,
        Link {
            sister: first,
            direction: return_direction,
            ticket_dimension: Some(source_dimension.to_owned()),
        },
    )?;
    portal.shattered = exit.shattered;
    sister.shattered = exit.shattered;
    let entrance_data = serde_json::to_vec(&portal).ok()?;
    let sister_data = serde_json::to_vec(&sister).ok()?;
    let source = settings(first, entrance, &entrance_data);
    let destination = settings(second, exit.position, &sister_data);
    worlds
        .with_world(&exit.dimension, |world| {
            stages.compare_spawn_pair(
                player,
                &mut ctx.stack,
                kind,
                [(ctx.world, &source), (world, &destination)],
                edit,
            )
        })?
        .then_some(first.min(second))
}

pub(super) fn obstruction_cell(destination: [f64; 3]) -> Pos {
    let [x, y, z] = destination.map(|coordinate| (coordinate.floor() as i32).saturating_sub(1));
    Pos { x, y, z }
}

fn clear_obstruction(world: World<'_>, portal: &mut Portal) {
    if portal.age < 2 || portal.obstruction_cleared || !portal.shattered() {
        return;
    }
    let position = obstruction_cell(portal.void_portal_destination);
    if world.block_solid(position).is_some() {
        world.destroy(position, true);
        portal.obstruction_cleared = true;
    }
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

fn release_sister_load(portal: &mut Portal, uuid: [u8; 16]) {
    if portal.sister_load_until != 0 {
        portal.sister_load_until = 0;
        SISTER_LOADS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&uuid);
    }
}

fn load_sister(event: &Event<'_>, portal: &mut Portal) {
    if portal.sister_load_until != 0 {
        return;
    }
    let (Some(dimension), Ok(tickets)) = (
        event.world.dimension_id(),
        moddedmc_api::chunks::require_tickets("alexs-mobs"),
    ) else {
        return;
    };
    let [x, _, z] = portal.void_portal_destination;
    if let Some(ticket) = tickets.acquire(
        dimension,
        (x.floor() as i32).div_euclid(16),
        (z.floor() as i32).div_euclid(16),
        0,
        true,
    ) {
        SISTER_LOADS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(event.actor.uuid, ticket);
        portal.sister_load_until = portal.age.saturating_add(SISTER_LOAD_WINDOW);
    }
}

fn transport(event: &Event<'_>, portal: &mut Portal, position: [f64; 3]) {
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
    let worms_nearby = es.entities_matching(
        event.world,
        bounds[0].map(|value| value - 1.7),
        bounds[1].map(|value| value + 1.7),
        event.actor.entity.id(),
        entities::ENTITY_SNEAKING | moddedmc_api::abi::ENTITY_PASSENGER,
    );
    if nearby.is_empty() && worms_nearby.is_empty() {
        return;
    }
    // Require the reciprocal actor after loading so stale links cannot teleport anyone.
    let reciprocal = es.with_entity_uuid(event.world, link.sister, |world, sister| {
        let peer = read_portal(actors, sister)?;
        if !peer.open() || peer.link?.sister != event.actor.uuid {
            return None;
        }
        let at = sister
            .view()?
            .position
            .map(|coordinate| coordinate.floor() + 0.5);
        let destination = std::array::from_fn(|i| at[i] + 2.0 * f64::from(link.direction[i]));
        Some((world.dimension_id()?, destination, at))
    });
    let Some(result) = reciprocal else {
        if link.ticket_dimension.is_none() {
            load_sister(event, portal);
        }
        return;
    };
    let Some((dimension, exit, peer_center)) = result else {
        return;
    };
    for id in worms_nearby {
        es.with_entity(event.world, id, |entity| {
            if mobs.kind(entity) == Some(super::void_worm::KIND) {
                super::void_worm::enter_portal(event.world, entity, peer_center);
            }
        });
    }
    for id in nearby {
        es.with_entity(event.world, id, |entity| {
            let carrier = entity.registry_id();
            let kind = mobs.kind(entity).unwrap_or(carrier);
            if kind == super::worm_parts::VOID {
                if portal.lifespan.saturating_sub(portal.age) < 22 {
                    portal.lifespan = portal.lifespan.saturating_add(1);
                }
                return;
            }
            if kind == super::void_worm::KIND
                || (kind == super::worm_parts::BONE
                    && event.world.dimension_id() != Some(dimension))
                || tags.contains("entity_type", IGNORES, kind)
                || (carrier == "minecraft:interaction" && read_portal(actors, entity).is_some())
            {
                return;
            }
            travel.enter(entity, event.world, bounds, dimension, exit, |_| {});
        });
    }
}

fn portal_quad(axis: usize, age: u16, scale: f32, offset: f32) -> Quad {
    let axis = axis.min(2);
    let frame = f32::from(age % 32);
    let uv = [
        [0.0, frame],
        [0.0, frame + 1.0],
        [1.0, frame + 1.0],
        [1.0, frame],
    ];
    let corners = [[-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0], [1.0, -1.0]];
    Quad {
        vertices: std::array::from_fn(|i| {
            let mut vertex = [0.0; 5];
            vertex[axis] = offset;
            vertex[(axis + 1) % 3] = corners[i][0] * scale;
            vertex[(axis + 2) % 3] = corners[i][1] * scale;
            vertex[3] = uv[i][0];
            vertex[4] = uv[i][1] / 32.0;
            vertex
        }),
    }
}

fn draw_portal(event: &Event<'_>, portal: &Portal, position: [f64; 3]) {
    if !portal.age.is_multiple_of(DRAW_INTERVAL) || portal.age >= portal.lifespan {
        return;
    }
    let (Ok(meshes), Ok(entities)) = (private_mesh::require(), entities::require()) else {
        return;
    };
    let remaining = portal.lifespan - portal.age;
    let scale = f32::from(portal.age.min(remaining).min(TRANSITION)) / f32::from(TRANSITION);
    let quads = [
        portal_quad(portal.axis, portal.age, scale * 1.5, 0.0),
        portal_quad(portal.axis, portal.age, scale * 1.5, 0.015),
        portal_quad(portal.axis, portal.age, scale * 1.5, -0.015),
    ];
    let shattered = portal.shattered();
    let mesh = Mesh {
        texture: PORTAL_TEXTURE,
        origin: position,
        color: if shattered { 0x80dfbaff } else { 0xcddfd3ff },
        ttl: 6,
        first_person_only: false,
        quads: &quads[..if shattered { 3 } else { 1 }],
    };
    let key = format!("alexsmobs:portal_{}", event.actor.entity.id());
    for id in entities.players(event.world) {
        entities.with_entity(event.world, id, |player| {
            if player.view().is_some_and(|view| {
                view.position
                    .into_iter()
                    .zip(position)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    <= VIEW_DISTANCE * VIEW_DISTANCE
            }) {
                meshes.show(event.world, id, &key, &mesh);
            }
        });
    }
}

pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    let Ok(mut portal) = serde_json::from_slice::<Portal>(data) else {
        return false;
    };
    match event.phase {
        Phase::Loaded => {
            if portal.sister_load_until != 0 {
                release_sister_load(&mut portal, event.actor.uuid);
                if let Ok(data) = serde_json::to_vec(&portal) {
                    event.actor.set_data(&data);
                }
            }
            if let Some(link) = portal.link.as_ref()
                && let Some(dimension) = link.ticket_dimension.as_deref()
                && let (Some(here), Some(view)) =
                    (event.world.dimension_id(), event.actor.entity.view())
            {
                super::carver::retain_pair(
                    event.actor.uuid.min(link.sister),
                    (here, view.position),
                    (dimension, portal.void_portal_destination),
                );
            }
            return false;
        }
        Phase::Unloaded | Phase::Removed => {
            release_sister_load(&mut portal, event.actor.uuid);
            if let Some(link) = portal.link
                && link.ticket_dimension.is_some()
            {
                super::carver::release_pair(event.actor.uuid.min(link.sister));
            }
            return false;
        }
        Phase::Used => return false,
        Phase::Tick => {}
    }
    let actor = event.actor.entity;
    let Some(v) = actor.view() else { return false };
    portal.age = portal.age.saturating_add(1);
    clear_obstruction(event.world, &mut portal);
    if portal.age >= portal.sister_load_until {
        release_sister_load(&mut portal, event.actor.uuid);
    }
    draw_portal(&event, &portal, v.position);
    if let Ok(fx) = effects::require() {
        let sound = if portal.age == 1 {
            fx.emit_game_event(
                event.world,
                "minecraft:entity_place",
                v.position,
                Some(actor.id()),
            );
            Some("alexsmobs:void_portal_open")
        } else if portal.age == portal.closing_age() {
            Some("alexsmobs:void_portal_close")
        } else {
            None
        };
        if let Some(sound) = sound {
            fx.play_sound(
                event.world,
                v.position,
                sound,
                effects::SOUND_NEUTRAL,
                1.,
                1. + super::random(200) as f32 / 1000.,
            );
        }
        if portal.age >= TRANSITION && portal.age <= portal.closing_age() && super::random(2) == 0 {
            let mut half_extents = [1.5; 3];
            half_extents[portal.axis.min(2)] = 0.15;
            let position = std::array::from_fn(|axis| {
                v.position[axis] + half_extents[axis] * (2. * super::void_worm::unit_random() - 1.)
            });
            let direction = std::array::from_fn(|_| super::void_worm::gaussian());
            fx.custom_particles(
                event.world,
                "alexsmobs:worm_portal",
                position,
                direction,
                0.1,
                0,
                32.,
            );
        }
    }
    if portal.open() {
        transport(&event, &mut portal, v.position);
    }
    if portal.age >= portal.lifespan {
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
        assert_eq!(portal.sister_load_until, 0);
    }

    #[test]
    fn shattered_clears_exactly_one_destination_cell_and_persists_attempt() {
        assert_eq!(
            obstruction_cell([16.5, 63.5, -0.01]),
            Pos {
                x: 15,
                y: 62,
                z: -2
            }
        );
        let mut portal = Portal::linked(
            [16.5, 63.5, -0.01],
            SHATTERED_LIFESPAN,
            Link {
                sister: [1; 16],
                direction: [0, 1, 0],
                ticket_dimension: Some("minecraft:overworld".to_owned()),
            },
        )
        .unwrap();
        assert!(portal.shattered());
        portal.obstruction_cleared = true;
        let saved = serde_json::to_vec(&portal).unwrap();
        let restored: Portal = serde_json::from_slice(&saved).unwrap();
        assert!(restored.shattered() && restored.obstruction_cleared);
    }

    #[test]
    fn portal_quad_matches_each_attachment_axis_and_wraps_the_atlas() {
        for axis in 0..3 {
            let quad = portal_quad(axis, 63, 1.5, 0.015);
            assert!(quad.vertices.iter().all(|v| v[axis] == 0.015));
            assert_eq!(quad.vertices[0][(axis + 1) % 3], -1.5);
            assert_eq!(quad.vertices[2][(axis + 2) % 3], 1.5);
            assert_eq!(quad.vertices[0][4], 31.0 / 32.0);
            assert_eq!(quad.vertices[2][4], 1.0);
        }
        assert_eq!(portal_quad(1, 64, 1.5, 0.0).vertices[0][4], 0.0);
    }

    #[test]
    fn contact_box_has_a_thin_axis_and_wide_face() {
        let [min, max] = contact_box([5.0, 10.0, 15.0], 1);
        assert!((max[0] - min[0] - 2.6).abs() < 1e-10);
        assert!((max[1] - min[1] - 0.1).abs() < 1e-10);
        assert!((max[2] - min[2] - 2.6).abs() < 1e-10);
    }

    #[test]
    fn shattered_portal_clears_the_single_released_offset() {
        assert_eq!(
            obstruction_cell([-6.5, 91.5, 10.5]),
            Pos { x: -8, y: 90, z: 9 }
        );
    }
}
