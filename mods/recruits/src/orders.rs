//! Entity-targeted commands for the stock client.
use moddedmc_api::{
    Command,
    commands::{Argument, Commands, Node},
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_LIVING},
};

use crate::{
    ENTITIES, MOB_AI, MOBS, ai,
    model::{Class, Order, Recruit, item_id},
};

const FIRST: u64 = 1240;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TargetOrder {
    Protect([u8; 16]),
    Mount([u8; 16], u8),
    Fire([i32; 3]),
}

impl TargetOrder {
    pub(crate) const SIZE: usize = 18;

    pub(crate) fn order(self) -> Order {
        match self {
            Self::Protect(_) => Order::Protect,
            Self::Mount(..) | Self::Fire(_) => Order::Hold,
        }
    }

    pub(crate) fn encode(self, out: &mut Vec<u8>) {
        let (kind, target, seconds) = match self {
            Self::Protect(target) => (0, target, 0),
            Self::Mount(target, seconds) => (1, target, seconds),
            Self::Fire(pos) => {
                let mut target = [0; 16];
                for (bytes, coordinate) in target.chunks_mut(4).zip(pos) {
                    bytes.copy_from_slice(&coordinate.to_le_bytes());
                }
                (2, target, 0)
            }
        };
        out.push(kind);
        out.extend_from_slice(&target);
        out.push(seconds);
    }

    pub(crate) fn decode(raw: &[u8]) -> Option<Self> {
        let [kind, target @ .., seconds] = raw else {
            return None;
        };
        let target: [u8; 16] = target.try_into().ok()?;
        match (*kind, *seconds) {
            (0, 0) => Some(Self::Protect(target)),
            (1, 1..=10) => Some(Self::Mount(target, *seconds)),
            (2, 0) => {
                let (coordinates, rest) = target.as_chunks::<4>();
                if !rest.is_empty() || coordinates[3] != [0; 4] {
                    return None;
                }
                let pos = [
                    i32::from_le_bytes(coordinates[0]),
                    i32::from_le_bytes(coordinates[1]),
                    i32::from_le_bytes(coordinates[2]),
                ];
                pos.iter()
                    .all(|n| n.unsigned_abs() < 30_000_000)
                    .then_some(Self::Fire(pos))
            }
            _ => None,
        }
    }
}

pub(crate) fn register(nodes: &mut Vec<Node<'static>>, group_parent: u32) {
    for (index, (parent, name, args)) in [
        (None, "protect-entity", &["target"][..]),
        (Some(group_parent), "protect-entity", &["target"][..]),
        (None, "mount", &["recruit", "target"][..]),
        (None, "dismount", &[][..]),
        (Some(group_parent), "dismount", &[][..]),
        (None, "strategic-fire", &[][..]),
        (Some(group_parent), "strategic-fire", &[][..]),
        (None, "strategic-fire-off", &[][..]),
        (Some(group_parent), "strategic-fire-off", &[][..]),
        (None, "remount", &[][..]),
        (Some(group_parent), "remount", &[][..]),
    ]
    .into_iter()
    .enumerate()
    {
        let tag = FIRST + index as u64;
        let root = nodes.len() as u32;
        nodes.push(Node {
            parent,
            name,
            argument: Argument::Literal,
            tag: args.is_empty().then_some(tag),
        });
        let mut parent = root;
        for (i, name) in args.iter().enumerate() {
            let next = nodes.len() as u32;
            nodes.push(Node {
                parent: Some(parent),
                name,
                argument: Argument::Entity,
                tag: (i + 1 == args.len()).then_some(tag),
            });
            parent = next;
        }
    }
}

pub(crate) fn handles(tag: u64) -> bool {
    (FIRST..FIRST + 11).contains(&tag)
}

pub(crate) fn can_fire(state: &Recruit) -> bool {
    matches!(state.class, Class::Bowman | Class::Nomad)
        && state.equipment[0]
            .as_deref()
            .and_then(item_id)
            .is_some_and(|id| id == "minecraft:bow")
}

fn eligible_mount(kind: &str) -> bool {
    crate::config::mount_allowed(kind)
}

pub(crate) fn mount_position(
    world: World<'_>,
    target: [u8; 16],
    owner: [u8; 16],
    class: Class,
) -> Option<(i32, [f64; 3])> {
    let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
    let id = mobs.by_uuid(world, &target)?;
    entities
        .with_entity(world, id, |mount| {
            let allowed = if let Some(machine) = crate::siege::machine(mount) {
                class == Class::SiegeEngineer
                    && machine.owner == owner
                    && eligible_mount(match machine.kind {
                        moddedmc_api::services::siege_operator::CATAPULT => "siegeweapons:catapult",
                        _ => "siegeweapons:ballista",
                    })
            } else if let Some(ship) = crate::captain::vessel(mount) {
                ship.mount_id().is_some_and(eligible_mount)
                    && (class == Class::Captain || mount.seat_occupant(0).is_some())
            } else {
                eligible_mount(mount.type_id())
                    && mobs.pet_owner(mount).is_none_or(|uuid| uuid == owner)
            };
            if mount.flags() & ENTITY_ALIVE == 0 || !allowed {
                return None;
            }
            Some((id, mount.view()?.position))
        })
        .flatten()
}

pub(crate) fn apply(state: &mut Recruit, target: TargetOrder, at: [f64; 3]) {
    if let TargetOrder::Mount(mount, _) = target {
        state.remembered_mount = Some(mount);
    }
    state.order = target.order();
    state.anchor = at;
    state.route = None;
    state.clear_formation();
    state.move_target = None;
    state.target_order = Some(target);
}

pub(crate) fn remembered_mount(state: &Recruit) -> Option<[u8; 16]> {
    state.remembered_mount.or(match state.target_order {
        Some(TargetOrder::Mount(target, _)) => Some(target),
        _ => None,
    })
}

pub(crate) fn command(tag: u64, command: Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs), Some(entities), Some(ai_api)) =
        (command.player, MOBS.get(), ENTITIES.get(), MOB_AI.get())
    else {
        return 0;
    };
    let index = tag - FIRST;
    let mut selected = None;
    if index == 2
        && !commands.select(&command, "recruit", Argument::Entity, |_, entity, _| {
            selected = mobs.uuid(entity);
        })
    {
        return 0;
    }
    let mut target = None;
    if index <= 2
        && !commands.select(&command, "target", Argument::Entity, |_, entity, _| {
            if entity.flags() & ENTITY_ALIVE != 0
                && (index == 2
                    || entity
                        .view()
                        .is_some_and(|view| view.kind & ENTITY_LIVING != 0))
            {
                target = mobs.uuid(entity);
            }
        })
    {
        return 0;
    }
    let group_name = if matches!(index, 1 | 4 | 6 | 8 | 10) {
        let Some(name) = commands.string(&command, "color") else {
            return 0;
        };
        Some(name)
    } else {
        None
    };
    let updated = player
        .with_entity_context(|world, sender| {
            let owner = mobs.uuid(sender)?;
            let view = sender.view()?;
            let at = view.position;
            let group = match group_name.as_deref() {
                Some(name) => Some(crate::groups::resolve(world, owner, name)?),
                None => None,
            };
            let nearby = entities.entities_matching(
                world,
                at.map(|v| v - 100.),
                at.map(|v| v + 100.),
                -1,
                0,
            );
            if index <= 2 {
                let target_id = mobs.by_uuid(world, &target?)?;
                if !nearby.contains(&target_id) {
                    return None;
                }
            }
            let fire_pos = if matches!(index, 5 | 6) {
                let eye = [at[0], at[1] + sender.eye_height()?, at[2]];
                let yaw = f64::from(view.yaw).to_radians();
                let pitch = f64::from(view.pitch).to_radians();
                let end = [
                    eye[0] - yaw.sin() * pitch.cos() * 200.,
                    eye[1] - pitch.sin() * 200.,
                    eye[2] + yaw.cos() * pitch.cos() * 200.,
                ];
                let (Some(block), _) = world.raycast(eye, end, Some(sender.id()))? else {
                    return None;
                };
                Some([block.x, block.y, block.z])
            } else {
                None
            };
            let mut updated = 0;
            let mut seen = Vec::new();
            for id in nearby {
                updated += usize::from(
                    entities
                        .with_entity(world, id, |mob| {
                            crate::groups::reconcile(world, mob);
                            let Some(mut state) = ai::state(mob) else {
                                return false;
                            };
                            if mob.flags() & ENTITY_ALIVE == 0
                                || state.owner != Some(owner)
                                || crate::special::delivering(&state)
                                || state.army_leader.is_some()
                                || group
                                    .as_ref()
                                    .is_some_and(|selection| !selection.matches(&state, owner))
                                || (index == 2 && mobs.uuid(mob) != selected)
                            {
                                return false;
                            }
                            if let Some(id) = mobs.uuid(mob) {
                                seen.push(id);
                            }
                            if matches!(index, 3 | 4) {
                                let riding = mob.vehicle().is_some();
                                let mut changed = false;
                                if !riding {
                                    changed = state.remembered_mount.take().is_some();
                                }
                                if matches!(state.target_order, Some(TargetOrder::Mount(..))) {
                                    state.target_order = None;
                                    changed = true;
                                }
                                if changed && !mobs.set_state(mob, &state.encode()) {
                                    return false;
                                }
                                ai_api.stop(mob);
                                let dismounted = mob.stop_riding();
                                if dismounted && riding {
                                    crate::ai::begin_dismount(mob.id(), &state);
                                }
                                return dismounted || changed;
                            }
                            if (5..=8).contains(&index) {
                                if let Some(pos) = fire_pos {
                                    if !(can_fire(&state)
                                        || crate::captain::mounted(world, mob, &state)
                                        || crate::siege::mounted(world, mob, &state))
                                    {
                                        return false;
                                    }
                                    let Some(view) = mob.view() else {
                                        return false;
                                    };
                                    apply(&mut state, TargetOrder::Fire(pos), view.position);
                                } else if matches!(state.target_order, Some(TargetOrder::Fire(_))) {
                                    state.target_order = None;
                                } else {
                                    return false;
                                }
                                if !mobs.set_state(mob, &state.encode()) {
                                    return false;
                                }
                                ai_api.stop(mob);
                                return true;
                            }
                            let target = if index >= 9 {
                                remembered_mount(&state)
                            } else {
                                target
                            };
                            let (Some(target), Some(view)) = (target, mob.view()) else {
                                return false;
                            };
                            if mobs.uuid(mob) == Some(target) {
                                return false;
                            }
                            let directive = if index == 2 || index >= 9 {
                                if mob.vehicle().is_some() {
                                    return false;
                                }
                                let Some((_, position)) =
                                    mount_position(world, target, owner, state.class)
                                else {
                                    return false;
                                };
                                if view
                                    .position
                                    .iter()
                                    .zip(position)
                                    .map(|(a, b)| (a - b).powi(2))
                                    .sum::<f64>()
                                    > 32.0_f64.powi(2)
                                {
                                    return false;
                                }
                                TargetOrder::Mount(target, 10)
                            } else {
                                TargetOrder::Protect(target)
                            };
                            apply(&mut state, directive, view.position);
                            if !mobs.set_state(mob, &state.encode()) {
                                return false;
                            }
                            if matches!(directive, TargetOrder::Mount(..)) {
                                crate::ai::cancel_dismount(mob.id());
                            }
                            crate::units::clear_movement_target(world, mob);
                            ai_api.stop(mob);
                            true
                        })
                        .unwrap_or(false),
                );
            }
            let queued = if let Some(group) = group {
                let directive = match index {
                    1 => target.map(crate::groups::ArmyOrder::Protect),
                    4 => Some(crate::groups::ArmyOrder::Dismount),
                    6 | 8 => Some(crate::groups::ArmyOrder::StrategicFire(fire_pos)),
                    10 => Some(crate::groups::ArmyOrder::Remount),
                    _ => None,
                };
                if let Some(directive) = directive {
                    crate::groups::queue_order(world, owner, &group, directive, &seen)?
                } else {
                    0
                }
            } else {
                0
            };
            Some((updated, queued))
        })
        .flatten()
        .unwrap_or_default();
    let (updated, queued) = updated;
    if queued != 0 {
        command.reply(&format!("Queued for {queued} additional group members"));
    }
    command.reply(&format!("Updated {updated} owned recruits"));
    i32::from(updated != 0 || queued != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Class;

    #[test]
    fn targeted_orders_roundtrip_and_cancel_on_movement() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(recruit.hire([1; 16], [0.; 3]));
        for directive in [
            TargetOrder::Protect([2; 16]),
            TargetOrder::Mount([3; 16], 10),
            TargetOrder::Fire([-12, 64, 88]),
        ] {
            apply(&mut recruit, directive, [0.; 3]);
            assert_eq!(
                Recruit::decode(&recruit.encode()).and_then(|state| state.target_order),
                Some(directive)
            );
        }
        recruit.move_to([1, 2, 3]);
        assert!(recruit.target_order.is_none());
        assert_eq!(recruit.remembered_mount, Some([3; 16]));
        assert!(eligible_mount("minecraft:horse"));
        assert!(!eligible_mount("minecraft:player"));
    }

    #[test]
    fn remembered_mount_survives_reload_and_movement_but_not_transfer() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(recruit.hire([1; 16], [0.; 3]));
        apply(&mut recruit, TargetOrder::Mount([3; 16], 10), [0.; 3]);
        recruit.target_order = None;
        recruit.formation_index = Some(4);
        let encoded = recruit.encode();
        assert_eq!(encoded[2], 25);
        let mut restored = Recruit::decode(&encoded).unwrap();
        assert_eq!(restored.remembered_mount, Some([3; 16]));
        assert_eq!(restored.formation_index, Some(4));
        assert_eq!(restored.target_order, None);
        restored.move_to([1, 2, 3]);
        assert_eq!(
            Recruit::decode(&restored.encode())
                .unwrap()
                .remembered_mount,
            Some([3; 16])
        );
        assert!(restored.transfer([1; 16], [2; 16]));
        assert_eq!(restored.remembered_mount, None);
    }
}
