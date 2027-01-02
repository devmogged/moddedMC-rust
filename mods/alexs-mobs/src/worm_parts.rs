//! Persistent linked living parts for the Void Worm, Bone Serpent and Anaconda.
pub(super) mod serpent_rigs;
use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::{self, Entity, EntityChange},
    mob_ai,
    mobs::{self, Mob},
};
use serde::{Deserialize, Serialize};

pub const VOID: &str = "alexsmobs:void_worm_part";
pub const BONE: &str = "alexsmobs:bone_serpent_part";
pub const ANACONDA: &str = "alexsmobs:anaconda_part";
const ANACONDA_PARTS: usize = 7;
const ANACONDA_WIDTH: f64 = 0.8;
const ANACONDA_CHAIN: &str = "alexsmobs:anaconda_parts";

pub(super) fn ensure_anaconda(world: World<'_>, head: Entity<'_>) {
    let mut chain: Chain = head
        .opaque_data(ANACONDA_CHAIN)
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default();
    if !chain.complete {
        chain.ensure(world, head, ANACONDA);
        if let Ok(data) = serde_json::to_vec(&chain) {
            head.set_opaque_data(ANACONDA_CHAIN, &data);
        }
    }
    position_anaconda(world, head, &chain);
}

fn anaconda_scale(m: mobs::Mobs, head: Entity<'_>) -> f64 {
    // LivingEntity.getScale on EntityAnacondaPart, distinct from the head's 0.75.
    if m.age(head).is_some_and(|age| age < 0) {
        0.5
    } else {
        1.
    }
}

fn anaconda_offsets(index: usize, scale: f64) -> [f64; 2] {
    // EntityAnacondaPart.tickMultipartPosition places the centre halfway from
    // the parent's rear joint to our rear joint, using the scaled body width.
    let parent = if index == 0 { 0. } else { 0.5 };
    let own = if index == ANACONDA_PARTS - 1 {
        0.4
    } else {
        0.5
    };
    let width = ANACONDA_WIDTH * scale;
    [parent * scale, (own + 0.5 * width) * scale * 0.5]
}

fn position_anaconda(world: World<'_>, head: Entity<'_>, chain: &Chain) {
    let (Ok(m), Ok(es), Some(view)) = (mobs::require(), entities::require(), head.view()) else {
        return;
    };
    let Some(uuid) = m.uuid(head) else { return };
    let scale = anaconda_scale(m, head);
    let mut parent = uuid;
    let mut position = view.position;
    let mut parent_yaw = view.yaw;
    let mut yaw = view.yaw;
    // As in EntityAnaconda.tick, walk the chain in order from this tick's head.
    // Keep heading history separate from displacement. Each link inherits
    // its predecessor's heading but starts at the newly computed joint.
    // shortcut: full release yaw history, slither and terrain pitch remain separate work.
    for (index, &child) in chain.parts.iter().take(ANACONDA_PARTS).enumerate() {
        let Some(id) = m.by_uuid(world, &child) else {
            break;
        };
        let Some(old_yaw) = es
            .with_entity(world, id, |mob| {
                if m.kind(mob) != Some(ANACONDA) || mob.flags() & entities::ENTITY_ALIVE == 0 {
                    return None;
                }
                let part = read_part(mob)?;
                if part.head != uuid || part.parent != parent || part.index != index {
                    return None;
                }
                let pose = mob.view()?;
                let [back, centre] = anaconda_offsets(index, scale);
                let joint = behind(position, parent_yaw, back, 0.);
                position = behind(joint, yaw, centre, 0.);
                let width = ANACONDA_WIDTH * scale;
                if mob
                    .body()
                    .is_some_and(|b| (b.max[0] - b.min[0] - width).abs() > 1e-5)
                {
                    let width = width as f32;
                    mob.set_mob_dimensions([width, width, width * 0.5]);
                }
                mob.set_position(position);
                mob.change(&EntityChange {
                    mask: entities::SET_MOTION
                        | entities::SET_YAW
                        | entities::SET_BODY_YAW
                        | entities::SET_HEAD_YAW,
                    motion: [0.; 3],
                    yaw,
                    body_yaw: yaw,
                    head_yaw: yaw,
                    ..Default::default()
                });
                serpent_rigs::snake_part(world, mob, head, index, scale as f32, pose.pitch);
                Some(pose.yaw)
            })
            .flatten()
        else {
            break;
        };
        parent = child;
        parent_yaw = yaw;
        yaw = old_yaw;
    }
}

type Uuid = [u8; 16];
static BONE_TRANSFERS: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Mutex::default);

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Chain {
    pub count: usize,
    pub parts: Vec<Uuid>,
    tail_count: usize,
    complete: bool,
    summoned: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Part {
    head: Uuid,
    parent: Uuid,
    index: usize,
    tail: bool,
    scale: f64,
    offset_y: f64,
    missing_ticks: u8,
    #[serde(default)]
    portal: Option<PartPortal>,
    #[serde(default)]
    #[serde(alias = "emerge_ticks")]
    emergence_ticks: u16,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
struct PartPortal {
    entry: [f64; 3],
    exit: [f64; 3],
    ticks: u16,
}

fn portal_ticks(index: usize) -> u16 {
    10_u16.saturating_add((index as u16).saturating_mul(5))
}

fn layout(index: usize, count: usize, tail_count: usize, void: bool) -> (bool, f64, f64) {
    let tail = index >= count.saturating_sub(tail_count);
    if !void {
        return (tail, 1., 0.);
    }
    let scale = (1. + index as f64 / count.max(1) as f64 * 0.5) * if tail { 0.85 } else { 1. };
    let offset = if index > 0 && index == count.saturating_sub(tail_count) {
        -0.3
    } else {
        0.
    };
    (tail, scale, offset)
}

fn radius(part: &Part, kind: &str) -> f64 {
    if kind == VOID {
        1. + part.scale * if part.tail { 0.65 } else { 0.3 }
            + if part.index == 0 { 0.8 } else { 0. }
    } else {
        0.9
    }
}

fn behind(position: [f64; 3], yaw: f32, radius: f64, offset: f64) -> [f64; 3] {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    [
        position[0] + sin * radius,
        position[1] + offset,
        position[2] - cos * radius,
    ]
}

fn read_part(mob: Entity<'_>) -> Option<Part> {
    crate::load_mob_state_cached_custom(mob, |mob| {
        let data = mobs::require().ok()?.state(mob)?;
        serde_json::from_slice(&data).ok()
    })
}

fn write_part(mob: Entity<'_>, part: &Part) -> bool {
    let wrapped = Some(part.clone());
    crate::save_mob_state_cached_custom(mob, &wrapped, |mob, state| {
        let Some(part) = state.as_ref() else {
            return false;
        };
        match (mobs::require(), serde_json::to_vec(part)) {
            (Ok(m), Ok(data)) => m.set_state(mob, &data),
            _ => false,
        }
    })
}

fn bone_transfer_pending(uuid: &Uuid) -> bool {
    BONE_TRANSFERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(uuid)
}

fn follow_bone_parent(
    world: World<'_>,
    mob: Entity<'_>,
    parent: Uuid,
    m: mobs::Mobs,
    entities: entities::Entities,
) -> bool {
    let (Some(here), Some(uuid), Ok(travel)) = (
        world.dimension_id(),
        m.uuid(mob),
        entities::require_dimension_travel(),
    ) else {
        return false;
    };
    let Some((dimension, view)) = entities
        .with_entity_uuid(world, parent, |other, parent| {
            let dimension = other.dimension_id()?;
            (dimension != here && parent.flags() & entities::ENTITY_ALIVE != 0)
                .then(|| parent.view().map(|view| (dimension, view)))
                .flatten()
        })
        .flatten()
    else {
        return false;
    };
    let clear = move |_| {
        BONE_TRANSFERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&uuid);
    };
    let admitted = BONE_TRANSFERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(uuid);
    if admitted
        && !travel.teleport(
            mob,
            dimension,
            behind(view.position, view.yaw, 0.9, 0.),
            view.yaw,
            view.pitch,
            clear,
        )
    {
        clear(false);
    }
    true
}

fn linked_parent_pose(
    current: [f64; 3],
    yaw: f32,
    previous: [f64; 3],
    previous_yaw: f32,
) -> ([f64; 3], f32) {
    // Before the parent's first tick after load or transfer its old pose can be in another chunk.
    if (0..3).any(|axis| (current[axis] - previous[axis]).abs() > 16.) {
        (current, yaw)
    } else {
        (previous, previous_yaw)
    }
}

fn refresh_void_dimensions(mob: Entity<'_>, part: &Part) {
    let size = if part.tail {
        [1.6, 2., 1.7]
    } else {
        [1.2, 1.35, 1.]
    };
    mob.set_mob_dimensions(size);
    if let Ok(health) = mobs::require_health() {
        health.set_attribute(mob, "minecraft:scale", part.scale + 0.5);
    }
}

fn configure_part(mob: Entity<'_>, part: &Part, void: bool) -> bool {
    if !write_part(mob, part) {
        return false;
    }
    if let Ok(m) = mobs::require() {
        m.set_no_gravity(mob, true);
        m.make_persistent(mob);
    }
    if void {
        refresh_void_dimensions(mob, part);
    }
    true
}

impl Chain {
    pub(super) fn summoned() -> Self {
        Self {
            summoned: true,
            ..Self::default()
        }
    }

    pub(super) fn ensure(&mut self, world: World<'_>, head: Entity<'_>, kind: &str) {
        if self.complete {
            return;
        }
        let (Ok(m), Ok(es), Some(view)) = (mobs::require(), entities::require(), head.view())
        else {
            return;
        };
        let Some(head_uuid) = m.uuid(head) else {
            return;
        };
        let void = kind == VOID;
        if self.count == 0 {
            self.count = if void {
                25 + super::random(15) as usize
            } else if kind == ANACONDA {
                ANACONDA_PARTS
            } else {
                7 + super::random(8) as usize
            };
            self.tail_count = if void {
                3 + super::random(2) as usize
            } else {
                1
            };
        }
        let mut parent = self.parts.last().copied().unwrap_or(head_uuid);
        let mut position = if parent == head_uuid {
            view.position
        } else {
            let Some(at) = m.by_uuid(world, &parent).and_then(|id| {
                es.with_entity(world, id, |e| e.view().map(|v| v.position))
                    .flatten()
            }) else {
                return;
            };
            at
        };
        let snake_scale = (kind == ANACONDA).then(|| anaconda_scale(m, head));
        while self.parts.len() < self.count {
            let index = self.parts.len();
            let (tail, scale, offset_y) = layout(index, self.count, self.tail_count, void);
            let part = Part {
                head: head_uuid,
                parent,
                index,
                tail,
                scale,
                offset_y,
                missing_ticks: 0,
                portal: None,
                emergence_ticks: if self.summoned { index as u16 * 2 } else { 0 },
            };
            let origin = if self.summoned {
                view.position
            } else {
                position
            };
            let distance = if let Some(scale) = snake_scale {
                let [back, centre] = anaconda_offsets(index, scale);
                back + centre
            } else {
                radius(&part, kind)
            };
            position = behind(origin, view.yaw, distance, offset_y);
            let Some(id) = m.spawn(world, kind, position) else {
                break;
            };
            let Some(uuid) = es
                .with_entity(world, id, |entity| {
                    if !configure_part(entity, &part, void) {
                        entity.discard();
                        return None;
                    }
                    entity.change(&EntityChange {
                        mask: entities::SET_YAW | entities::SET_BODY_YAW | entities::SET_HEAD_YAW,
                        yaw: view.yaw,
                        body_yaw: view.yaw,
                        head_yaw: view.yaw,
                        ..Default::default()
                    });
                    m.uuid(entity)
                })
                .flatten()
            else {
                break;
            };
            self.parts.push(uuid);
            parent = uuid;
        }
        self.complete = self.parts.len() == self.count;
        if self.complete {
            self.summoned = false;
        }
    }

    // The original and splitter both retain their existing surviving parts.
    pub(super) fn split(&mut self, dead: Uuid) -> Option<Self> {
        let index = self.parts.iter().position(|part| *part == dead)?;
        let count = (self.count / 2).saturating_sub(1).max(1);
        let tail = self.parts.split_off(index + 1);
        self.parts.pop();
        self.count = count;
        self.complete = !self.parts.is_empty();
        if tail.is_empty() {
            return None;
        }
        Some(Self {
            count,
            parts: tail,
            tail_count: self.tail_count,
            complete: true,
            summoned: false,
        })
    }

    pub(super) fn relink(&self, world: World<'_>, head: Uuid) {
        let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
            return;
        };
        let mut parent = head;
        for (index, uuid) in self.parts.iter().copied().enumerate() {
            if let Some(id) = m.by_uuid(world, &uuid) {
                es.with_entity(world, id, |entity| {
                    let (tail, scale, offset_y) =
                        layout(index, self.parts.len(), self.tail_count, true);
                    configure_part(
                        entity,
                        &Part {
                            head,
                            parent,
                            index,
                            tail,
                            scale,
                            offset_y,
                            missing_ticks: 0,
                            portal: None,
                            emergence_ticks: 0,
                        },
                        true,
                    );
                });
            }
            parent = uuid;
        }
    }

    pub(super) fn begin_portal(&self, world: World<'_>, entry: [f64; 3], exit: [f64; 3]) {
        let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
            return;
        };
        for (index, uuid) in self.parts.iter().enumerate() {
            if let Some(id) = m.by_uuid(world, uuid) {
                es.with_entity(world, id, |entity| {
                    if let Some(mut part) = read_part(entity) {
                        part.portal = Some(PartPortal {
                            entry,
                            exit,
                            ticks: portal_ticks(index),
                        });
                        write_part(entity, &part);
                    }
                });
            }
        }
    }
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Some(view)) = (mobs::require(), entities::require(), mob.view()) else {
        return;
    };
    if mob.flags() & entities::ENTITY_ALIVE == 0 {
        return;
    }
    let Some(mut part) = read_part(mob) else {
        if mob.age().is_some_and(|age| age > 20) {
            mob.discard();
        }
        return;
    };
    let kind = m.kind(mob).unwrap_or(BONE);
    let void = kind == VOID;
    let bone = kind == BONE;
    // The silverfish carrier can otherwise drown and forward that damage to the head.
    if kind == ANACONDA && mob.water_contact().is_some_and(|wet| wet.0) {
        mob.set_air_supply(300);
    }
    serpent_rigs::publish_part(world, mob, kind, &part);
    m.set_no_gravity(mob, true);
    if part.emergence_ticks > 0 {
        part.emergence_ticks -= 1;
        write_part(mob, &part);
        if part.emergence_ticks > 1 {
            return;
        }
    }
    if let Some(mut portal) = part.portal {
        portal.ticks = portal.ticks.saturating_sub(1);
        part.portal = (portal.ticks > 0).then_some(portal);
        write_part(mob, &part);
        if portal.ticks <= 10 {
            if portal.ticks > 5 {
                mob.set_position(portal.entry);
            } else if portal.ticks == 5 {
                mob.set_position(portal.exit);
            }
            if portal.ticks > 0 {
                return;
            }
        }
    }
    let parent = m.by_uuid(world, &part.parent).and_then(|id| {
        es.with_entity(world, id, |parent| {
            if parent.flags() & entities::ENTITY_ALIVE == 0 {
                return None;
            }
            let view = parent.view()?;
            let previous = parent.previous_position().unwrap_or(view.position);
            let (position, yaw) = if bone {
                linked_parent_pose(
                    view.position,
                    view.yaw,
                    previous,
                    parent.previous_yaw().unwrap_or(view.yaw),
                )
            } else {
                (previous, view.yaw)
            };
            Some((view, position, yaw))
        })
        .flatten()
    });
    let Some((parent, previous, previous_yaw)) = parent else {
        if bone
            && (bone_transfer_pending(&part.parent)
                || follow_bone_parent(world, mob, part.parent, m, es))
        {
            return;
        }
        part.missing_ticks = part.missing_ticks.saturating_add(1);
        if part.missing_ticks > 20 {
            mob.discard();
        } else {
            write_part(mob, &part);
        }
        return;
    };
    if part.missing_ticks != 0 {
        part.missing_ticks = 0;
        write_part(mob, &part);
    }
    if kind == ANACONDA {
        // The head owns placement. Keep the normal orphan checks above.
        return;
    }
    if part.emergence_ticks > 0 {
        part.emergence_ticks -= 1;
        write_part(mob, &part);
        if part.emergence_ticks > 0 {
            return;
        }
    }
    let r = radius(&part, kind);
    let distance = if void {
        let motion_sq: f64 = parent
            .position
            .iter()
            .zip(previous)
            .map(|(&coordinate, before)| (coordinate - before).powi(2))
            .sum();
        (r - motion_sq * 0.25).clamp(r * 0.5, r)
            * if part.index == 0 {
                if part.tail { 0.8 } else { 0.4 }
            } else {
                1.
            }
    } else {
        r
    };
    let at = if void {
        let mut at = parent.position;
        let width = mob.body().map_or(1.2, |body| body.max[0] - body.min[0]);
        if (at[1] - previous[1]).abs() <= width {
            at[1] = previous[1];
        }
        behind(at, parent.yaw, distance, part.offset_y * part.scale)
    } else {
        behind(previous, previous_yaw, distance, part.offset_y)
    };
    let delta: [f64; 3] = if void {
        std::array::from_fn(|i| previous[i] - view.position[i])
    } else {
        std::array::from_fn(|i| parent.position[i] - at[i])
    };
    let yaw = if void {
        if delta[0].hypot(delta[2]) > 1e-6 {
            delta[2].atan2(delta[0]).to_degrees() as f32 - 90.
        } else {
            parent.yaw
        }
    } else {
        previous_yaw
    };
    let body_yaw = if bone {
        mob.previous_yaw().unwrap_or(view.yaw)
    } else {
        yaw
    };
    let pitch = -delta[1].atan2(delta[0].hypot(delta[2])).to_degrees() as f32;
    mob.set_position(at);
    mob.change(&EntityChange {
        mask: entities::SET_MOTION
            | entities::SET_YAW
            | entities::SET_BODY_YAW
            | entities::SET_HEAD_YAW,
        motion: [0.; 3],
        yaw,
        body_yaw,
        head_yaw: yaw,
        ..Default::default()
    });
    mob.set_pitch(view.pitch + (pitch - view.pitch).clamp(-5., 5.));
    if void && mob.age().is_some_and(|age| age > 0 && age % 400 == 0) {
        m.heal(mob, 1.);
    }
}

pub(super) fn hurt(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    let (Ok(m), Ok(es), Some(part)) = (mobs::require(), entities::require(), read_part(mob)) else {
        return false;
    };
    if m.kind(mob) == Some(VOID) {
        return super::void_worm::hurt_allowed(damage);
    }
    // Anaconda and Bone Serpent parts forward damage to the living head.
    if let Some(id) = m.by_uuid(world, &part.head) {
        let source = mob_ai::require().ok().and_then(|ai| ai.damage_source());
        es.with_entity(world, id, |head| {
            if let Some((causing, direct)) = source {
                if causing >= 0
                    && direct >= 0
                    && es
                        .with_entity(world, causing, |c| {
                            es.with_entity(world, direct, |d| {
                                m.hurt_from(head, d, c, damage, amount)
                            })
                            .flatten()
                        })
                        .flatten()
                        .is_some()
                {
                    return;
                }
                if causing >= 0 {
                    head.hurt_by(causing, damage, amount);
                    return;
                }
            }
            head.hurt(damage, amount);
        });
    }
    false
}

fn death(world: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.suppress(mob);
    }
    let (Ok(m), Some(part), Some(at)) = (mobs::require(), read_part(mob), mob.view()) else {
        return;
    };
    if m.kind(mob) == Some(VOID)
        && let Some(uuid) = m.uuid(mob)
    {
        let causing = m.death_source(mob).and_then(|source| source.causing);
        super::void_worm::split(world, part.head, uuid, at.position, causing);
    }
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    let es = entities::require().map_err(missing)?;
    entities::require_dimension_travel().map_err(missing)?;
    let ai = mob_ai::require().map_err(missing)?;
    let lifecycle = mobs::require_lifecycle().map_err(missing)?;
    for (kind, carrier, geometry, health) in [
        (VOID, "minecraft:phantom", [1.2, 1.35, 1.], 30.),
        (BONE, "minecraft:husk", [1., 1., 0.8], 10.),
        (ANACONDA, "minecraft:silverfish", [0.8, 0.8, 0.4], 10.),
    ] {
        m.add_mob(
            reg,
            &Mob {
                id: kind,
                carrier,
                attributes: &[
                    ("minecraft:max_health", health),
                    ("minecraft:movement_speed", 0.15),
                    ("minecraft:knockback_resistance", 1.),
                ],
            },
        )?;
        es.mob_geometry(reg, kind, geometry, false, "")?;
        ai.replace_goals(reg, kind)?;
        ai.on_hurt(reg, kind, super::hurt_veto)?;
        m.on_death(reg, kind, death)?;
        lifecycle.configure(
            reg,
            kind,
            0,
            Some(super::pack5::lifecycle_tick),
            Some(super::pack5::lifecycle_travel),
        )?;
    }
    // EntityAnaconda and EntityAnacondaPart both filter their own segments in pushEntities.
    let push = mobs::require_push().map_err(missing)?;
    push.exclude_pair(reg, super::pack5::ANACONDA, ANACONDA)?;
    push.exclude_pair(reg, ANACONDA, ANACONDA)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::anaconda_offsets;

    #[test]
    fn anaconda_centres_follow_scaled_joints() {
        for (scale, neck, middle, tail) in [(1., 0.45, 0.95, 0.9), (0.5, 0.175, 0.425, 0.4)] {
            for (i, expected) in [neck, middle, middle, middle, middle, middle, tail]
                .into_iter()
                .enumerate()
            {
                let [back, centre] = anaconda_offsets(i, scale);
                assert!((back + centre - expected).abs() < 1e-6);
            }
        }
    }
}
