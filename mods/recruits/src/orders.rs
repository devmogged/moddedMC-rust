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
    (FIRST..FIRST + 9).contains(&tag)
}

pub(crate) fn can_fire(state: &Recruit) -> bool {
    matches!(state.class, Class::Bowman | Class::Nomad)
        && state.equipment[0]
            .as_deref()
            .and_then(item_id)
            .is_some_and(|id| id == "minecraft:bow")
}

fn eligible_mount(kind: &str) -> bool {
    let kind = kind.strip_prefix("minecraft:").unwrap_or(kind);
    matches!(
        kind,
        "horse"
            | "donkey"
            | "mule"
            | "skeleton_horse"
            | "zombie_horse"
            | "camel"
            | "llama"
            | "pig"
            | "minecart"
            | "boat"
    ) || [
        "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
        "bamboo",
    ]
    .into_iter()
    .any(|wood| {
        kind.strip_prefix(wood)
            .is_some_and(|suffix| matches!(suffix, "_boat" | "_raft"))
    })
}

pub(crate) fn mount_position(
    world: World<'_>,
    target: [u8; 16],
    owner: [u8; 16],
) -> Option<(i32, [f64; 3])> {
    let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
    let id = mobs.by_uuid(world, &target)?;
    entities
        .with_entity(world, id, |mount| {
            if mount.flags() & ENTITY_ALIVE == 0
                || !eligible_mount(mount.type_id())
                || mobs.pet_owner(mount).is_some_and(|uuid| uuid != owner)
            {
                return None;
            }
            Some((id, mount.view()?.position))
        })
        .flatten()
}

fn apply(state: &mut Recruit, target: TargetOrder, at: [f64; 3]) {
    state.order = target.order();
    state.anchor = at;
    state.route = None;
    state.formation = None;
    state.move_target = None;
    state.target_order = Some(target);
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
    let group_name = if matches!(index, 1 | 4 | 6 | 8) {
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
                if index == 2 && mount_position(world, target?, owner).is_none() {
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
            for id in nearby {
                updated += usize::from(
                    entities
                        .with_entity(world, id, |mob| {
                            let Some(mut state) = ai::state(mob) else {
                                return false;
                            };
                            if mob.flags() & ENTITY_ALIVE == 0
                                || state.owner != Some(owner)
                                || crate::special::delivering(&state)
                                || group
                                    .as_ref()
                                    .is_some_and(|selection| !selection.matches(&state, owner))
                                || (index == 2 && mobs.uuid(mob) != selected)
                            {
                                return false;
                            }
                            if matches!(index, 3 | 4) {
                                if matches!(state.target_order, Some(TargetOrder::Mount(..))) {
                                    state.target_order = None;
                                    if !mobs.set_state(mob, &state.encode()) {
                                        return false;
                                    }
                                    ai_api.stop(mob);
                                    let _ = mob.stop_riding();
                                    return true;
                                }
                                ai_api.stop(mob);
                                return mob.stop_riding();
                            }
                            if index >= 5 {
                                if let Some(pos) = fire_pos {
                                    if !can_fire(&state) {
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
                            let (Some(target), Some(view)) = (target, mob.view()) else {
                                return false;
                            };
                            if mobs.uuid(mob) == Some(target) {
                                return false;
                            }
                            let directive = if index == 2 {
                                if mob.vehicle().is_some() {
                                    return false;
                                }
                                let Some((_, position)) = mount_position(world, target, owner)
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
                            let _ = ai_api.set_target(world, mob, None);
                            ai_api.stop(mob);
                            true
                        })
                        .unwrap_or(false),
                );
            }
            Some(updated)
        })
        .flatten()
        .unwrap_or(0);
    command.reply(&format!("Updated {updated} owned recruits"));
    i32::from(updated != 0)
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
        assert!(eligible_mount("minecraft:horse"));
        assert!(!eligible_mount("minecraft:player"));
    }
}
