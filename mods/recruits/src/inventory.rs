//! Native equipment editing with the recruit record as inventory authority.
use std::sync::OnceLock;

use moddedmc_api::{
    Command, InterfaceUnavailable, RegistrationError, Registry,
    commands::{Argument, Commands, Node},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    inventory_menu::{
        self, Access, Managed, ManagedChange, ManagedMobTransactions, ManagedSlots, MenuKind,
        MobStateEdit, Validity,
    },
};

use crate::{
    ENTITIES, MOBS, ai,
    model::{CLASSES, Class, Recruit, item_id, stack_count},
};

pub(crate) const COMMAND: u64 = 1350;
const SLOTS: usize = 18;
const GEAR: usize = 6;
static MENUS: OnceLock<Managed> = OnceLock::new();
static KIND: OnceLock<MenuKind> = OnceLock::new();
static TRANSACTIONS: OnceLock<ManagedMobTransactions> = OnceLock::new();

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let menus = inventory_menu::require_managed()?;
    menus.require_limits()?;
    let _ = MENUS.set(menus);
    let _ = TRANSACTIONS.set(inventory_menu::require_managed_mob_transactions()?);
    inventory_menu::require_before_slots()
}

pub(crate) fn register(
    registry: &mut Registry<'_>,
    nodes: &mut Vec<Node<'static>>,
) -> Result<(), RegistrationError> {
    let menus = MENUS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KIND.set(menus.register(registry, changed, |_| {}, valid, accepts, route)?);
    let parent = nodes.len() as u32;
    nodes.extend([
        Node {
            parent: None,
            name: "inventory",
            argument: Argument::Literal,
            tag: None,
        },
        Node {
            parent: Some(parent),
            name: "recruit",
            argument: Argument::Entity,
            tag: Some(COMMAND),
        },
    ]);
    Ok(())
}

#[derive(Clone, Copy)]
struct Context {
    uuid: [u8; 16],
    epoch: u64,
    class: Class,
}

impl Context {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; 25] = bytes.try_into().ok()?;
        Some(Self {
            uuid: bytes[..16].try_into().ok()?,
            epoch: u64::from_le_bytes(bytes[16..24].try_into().ok()?),
            class: *CLASSES.get(usize::from(bytes[24]))?,
        })
    }

    fn encode(self) -> [u8; 25] {
        let mut bytes = [0; 25];
        bytes[..16].copy_from_slice(&self.uuid);
        bytes[16..24].copy_from_slice(&self.epoch.to_le_bytes());
        bytes[24] = self.class as u8;
        bytes
    }
}

fn eligible(mob: Entity<'_>, state: &Recruit, owner: [u8; 16], epoch: u64, at: [f64; 3]) -> bool {
    mob.flags() & ENTITY_ALIVE != 0
        && mob.vehicle().is_none()
        && state.owner == Some(owner)
        && state.ownership_epoch == epoch
        && !crate::special::delivering(state)
        && mob
            .view()
            .is_some_and(|view| ai::distance_squared(view.position, at) < 64.0)
}

fn with_recruit<T>(
    world: World<'_>,
    context: Context,
    call: impl FnOnce(Entity<'_>) -> T,
) -> Option<T> {
    let id = MOBS.get()?.by_uuid(world, &context.uuid)?;
    ENTITIES
        .get()?
        .with_entity(world, id, |mob| {
            (MOBS.get()?.uuid(mob) == Some(context.uuid)).then(|| call(mob))
        })
        .flatten()
}

fn layout(state: &Recruit) -> [u8; 9] {
    let mut layout = state.reserve_layout.unwrap_or_default();
    let mut remaining = [0, state.food_reserve.len(), state.spare_equipment.len()];
    for slot in &mut layout {
        if remaining[usize::from(*slot)] == 0 {
            *slot = 0;
        } else {
            remaining[usize::from(*slot)] -= 1;
        }
    }
    let mut free = layout.iter_mut().filter(|slot| **slot == 0);
    for (kind, count) in [(1, remaining[1]), (2, remaining[2])] {
        for slot in free.by_ref().take(count) {
            *slot = kind;
        }
    }
    layout
}

pub(crate) fn spend_supply(state: &mut Recruit, matches: impl Fn(&[u8]) -> bool) -> Option<String> {
    let index = state
        .spare_equipment
        .iter()
        .position(|stack| matches(stack))?;
    let stack = state.spare_equipment.get(index)?;
    let id = crate::model::item_id(stack)?;
    let count = crate::model::stack_count(stack)?;
    if count > 1 {
        state.spare_equipment[index] = crate::model::with_stack_count(stack, count - 1)?;
    } else {
        let _ = take_supply_stack(state, index)?;
    }
    Some(id)
}

/// Only the category is encoded in the menu layout. Each dense vector is
/// ordered by physical slot within that category. Update both sides together:
/// blindly appending a bowl when slot 6 opens can move a potion out of slot 8.
#[derive(Clone, Copy)]
pub(crate) enum Reserve {
    Food = 1,
    Supply = 2,
}

impl Reserve {
    fn entries(self, state: &mut Recruit) -> &mut Vec<Vec<u8>> {
        match self {
            Self::Food => &mut state.food_reserve,
            Self::Supply => &mut state.spare_equipment,
        }
    }

    pub(crate) fn take(self, state: &mut Recruit, index: usize) -> Option<Vec<u8>> {
        self.entries(state).get(index)?;
        if state.reserve_layout.is_some() {
            let mut slots = layout(state);
            *slots
                .iter_mut()
                .filter(|slot| **slot == self as u8)
                .nth(index)? = 0;
            state.reserve_layout = Some(slots);
        }
        Some(self.entries(state).remove(index))
    }

    /// Stack limits and record budget are checked by the caller. Old compact
    /// records keep their implicit ordering until edited in a menu.
    pub(crate) fn insert(self, state: &mut Recruit, item: Vec<u8>) -> bool {
        if state.reserve_layout.is_none() {
            self.entries(state).push(item);
            return true;
        }
        let mut slots = layout(state);
        let Some(free) = slots.iter().position(|slot| *slot == 0) else {
            return false;
        };
        let index = slots[..free]
            .iter()
            .filter(|slot| **slot == self as u8)
            .count();
        slots[free] = self as u8;
        self.entries(state).insert(index, item);
        state.reserve_layout = Some(slots);
        true
    }
}

pub(crate) fn take_supply_stack(state: &mut Recruit, index: usize) -> Option<Vec<u8>> {
    Reserve::Supply.take(state, index)
}

fn slots(state: &Recruit) -> Vec<Option<Vec<u8>>> {
    let mut result = Vec::from(state.equipment.clone());
    let (mut food, mut other) = (state.food_reserve.iter(), state.spare_equipment.iter());
    result.extend(layout(state).map(|kind| match kind {
        1 => food.next().cloned(),
        2 => other.next().cloned(),
        _ => None,
    }));
    result.push(state.arrow_stack());
    result.resize(SLOTS, None);
    result
}

pub(crate) fn command(command: Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs), Some(menus), Some(&kind)) =
        (command.player, MOBS.get(), MENUS.get(), KIND.get())
    else {
        return 0;
    };
    let mut selected = None;
    if !commands.select(&command, "recruit", Argument::Entity, |_, target, _| {
        if let Some(state) = ai::state(target) {
            selected = mobs.uuid(target).map(|uuid| Context {
                uuid,
                epoch: state.ownership_epoch,
                class: state.class,
            });
        }
    }) {
        return 0;
    }
    let Some(context) = selected else {
        return 0;
    };
    let opened = player
        .with_entity_context(|world, viewer| {
            let (Some(owner), Some(view)) = (mobs.uuid(viewer), viewer.view()) else {
                return false;
            };
            with_recruit(world, context, |mob| {
                let Some(state) = ai::state(mob)
                    .filter(|state| eligible(mob, state, owner, context.epoch, view.position))
                else {
                    return false;
                };
                let mut access = [Access {
                    take: false,
                    insert: false,
                }; SLOTS];
                access[..GEAR + 9].fill(Access {
                    take: true,
                    insert: true,
                });
                let mut limits = [0; SLOTS];
                limits[..GEAR].fill(1);
                menus.open_limited(
                    &player,
                    kind,
                    mob.id() as u64,
                    "Recruit equipment",
                    ManagedSlots {
                        world,
                        access: &access,
                        controls: &[],
                        context: &context.encode(),
                    },
                    &limits,
                    || Some(slots(&state)),
                )
            })
            .unwrap_or(false)
        })
        .unwrap_or(false);
    if !opened {
        command.reply("Select a nearby recruit you own and dismount it first.");
    }
    i32::from(opened)
}

fn valid(event: Validity<'_>) -> bool {
    let (Some(context), Some(mobs)) = (Context::decode(event.context), MOBS.get()) else {
        return false;
    };
    event
        .player
        .with_entity_context(|world, viewer| {
            let (Some(owner), Some(view)) = (mobs.uuid(viewer), viewer.view()) else {
                return false;
            };
            world.id() == event.world.id()
                && with_recruit(world, context, |mob| {
                    mob.id() as u64 == event.inventory
                        && ai::state(mob).is_some_and(|state| {
                            state.class == context.class
                                && eligible(mob, &state, owner, context.epoch, view.position)
                        })
                })
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

fn accepts(context: &[u8], slot: u8, stack: &[u8]) -> bool {
    let (Some(context), Some(id)) = (Context::decode(context), item_id(stack)) else {
        return false;
    };
    let slot = usize::from(slot);
    if stack.len() > crate::model::MAX_EQUIPMENT_ITEM_BYTES {
        return false;
    }
    if (GEAR..GEAR + 9).contains(&slot) {
        return true;
    }
    slot < GEAR
        && (slot != 0 || crate::units::mainhand_allowed(context.class, &id))
        && crate::units::recruit_equipment_slot(context.class, &id, stack) == Some(slot)
}

fn route(context: &[u8], stack: &[u8]) -> u64 {
    (0..(GEAR + 9) as u8)
        .filter(|&slot| accepts(context, slot, stack))
        .fold(0, |mask, slot| mask | (1 << slot))
}

pub(crate) fn same_stack(expected: Option<&[u8]>, actual: Option<&[u8]>) -> bool {
    match (expected, actual) {
        (Some(expected), Some(actual)) => {
            expected == actual
                // The host re-encodes menu snapshots, adding an empty
                // component patch to old two-field kits. Compare that
                // representation without dropping any real component.
                || crate::units::canonical_stack_image(actual)
                    .and_then(|bytes| fastnbt::from_bytes::<fastnbt::Value>(&bytes).ok())
                    .is_some_and(|current| {
                        fastnbt::from_bytes::<fastnbt::Value>(expected).ok() == Some(current)
                    })
        }
        _ => expected.is_none() && actual.is_none(),
    }
}

fn apply_gear(context: &[u8], state: &mut Recruit, after: &[Option<&[u8]>]) -> bool {
    for (slot, current) in state.equipment.iter_mut().enumerate() {
        let next = after[slot];
        // ICompanion.applyRecruitValues copies equipment directly. Only new
        // placements go through RecruitInventoryMenu's class restrictions.
        if same_stack(next, current.as_deref()) {
            continue;
        }
        if next.is_some_and(|stack| {
            stack_count(stack) != Some(1) || !accepts(context, slot as u8, stack)
        }) {
            return false;
        }
        *current = next.map(<[u8]>::to_vec);
    }
    true
}

fn changed(mut event: ManagedChange<'_>) {
    let (Some(context), Some(mobs), Some(entities), Some(tx)) = (
        Context::decode(event.context),
        MOBS.get(),
        ENTITIES.get(),
        TRANSACTIONS.get(),
    ) else {
        return;
    };
    let world = event.change.world;
    let owner = event.change.player_uuid;
    let Some(viewer) = mobs.by_uuid(world, &owner).and_then(|id| {
        entities
            .with_entity(world, id, |player| player.view())
            .flatten()
    }) else {
        return;
    };
    let _ = with_recruit(world, context, |mob| {
        let (Some(expected), Some(view)) = (mobs.state(mob), mob.view()) else {
            return;
        };
        let Some(mut state) = Recruit::decode(&expected) else {
            return;
        };
        if mob.id() as u64 != event.change.inventory
            || state.class != context.class
            || !eligible(mob, &state, owner, context.epoch, viewer.position)
            || event.change.overflow().len() != 0
            || event.change.slots().len() != SLOTS
        {
            return;
        }
        let visible = slots(&state);
        let Some(before) = event.change.before_slots() else {
            return;
        };
        if before.len() != SLOTS
            || !before
                .zip(&visible)
                .all(|(snapshot, current)| same_stack(snapshot, current.as_deref()))
        {
            return;
        }
        let after: Vec<_> = event.change.slots().collect();
        if !apply_gear(event.context, &mut state, &after) {
            return;
        }
        for (slot, next) in after.iter().copied().enumerate().skip(GEAR) {
            if slot >= GEAR + 9 {
                if !same_stack(next, visible[slot].as_deref()) {
                    return;
                }
            } else if next.is_some_and(|stack| {
                !accepts(event.context, slot as u8, stack) || stack_count(stack).is_none()
            }) {
                return;
            }
        }
        let old_reserve = &visible[GEAR..GEAR + 9];
        let new_reserve = &after[GEAR..GEAR + 9];
        if !new_reserve
            .iter()
            .zip(old_reserve)
            .all(|(next, before)| same_stack(*next, before.as_deref()))
        {
            let old_layout = layout(&state);
            state.food_reserve.clear();
            state.spare_equipment.clear();
            let mut next_layout = [0; 9];
            let inspection = moddedmc_api::stacks::require_inspection().ok();
            for (slot, next) in new_reserve.iter().copied().enumerate() {
                let Some(stack) = next else { continue };
                let unchanged = same_stack(next, old_reserve[slot].as_deref());
                let food = state.food_reserve.len() < 8
                    && if unchanged {
                        old_layout[slot] == 1
                    } else {
                        item_id(stack).is_some_and(|id| !crate::config::food_blacklisted(&id))
                            && inspection.is_some_and(|inspection| inspection.food(stack).is_some())
                    };
                if food {
                    state.food_reserve.push(stack.to_vec());
                    next_layout[slot] = 1;
                } else {
                    state.spare_equipment.push(stack.to_vec());
                    next_layout[slot] = 2;
                }
            }
            state.reserve_layout = Some(next_layout);
        }
        if state.encode().len() > moddedmc_api::mobs::MAX_STATE {
            return;
        }
        let _ = tx.commit(
            &mut event,
            mob,
            MobStateEdit {
                uuid: context.uuid,
                position: view.position,
                expected: &expected,
                replacement: &state.encode(),
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::Value;
    use std::collections::HashMap;

    #[test]
    fn reserve_insertions_and_withdrawals_follow_physical_slots() {
        use crate::model::stack;
        let mut recruit = Recruit::new(Class::Shieldman, [0.; 3]);
        let food = stack("minecraft:golden_apple").unwrap();
        let potion = stack("minecraft:potion").unwrap();
        let bowl = stack("minecraft:bowl").unwrap();
        let apple = stack("minecraft:apple").unwrap();
        recruit.food_reserve.push(food.clone());
        recruit.spare_equipment.push(potion.clone());
        recruit.reserve_layout = Some([0, 1, 2, 0, 0, 0, 0, 0, 0]);

        assert!(recruit.stock_remainder(bowl.clone(), 64));
        let mut recruit = Recruit::decode(&recruit.encode()).unwrap();
        assert_eq!(
            &slots(&recruit)[6..9],
            &[Some(bowl.clone()), Some(food.clone()), Some(potion.clone())],
        );
        assert_eq!(take_supply_stack(&mut recruit, 0), Some(bowl));
        assert!(Reserve::Food.insert(&mut recruit, apple.clone()));
        assert_eq!(Reserve::Food.take(&mut recruit, 0), Some(apple));
        let mut recruit = Recruit::decode(&recruit.encode()).unwrap();
        assert_eq!(&slots(&recruit)[6..9], &[None, Some(food), Some(potion)]);
        let before = recruit.clone();
        assert_eq!(Reserve::Food.take(&mut recruit, 1), None);
        assert_eq!(take_supply_stack(&mut recruit, 1), None);
        assert_eq!(recruit, before);
    }

    #[test]
    fn inherited_crossbow_allows_armor_edits_but_cannot_be_replaced_or_reinserted() {
        let crossbow = crate::model::stack("minecraft:crossbow").unwrap();
        let projected = crate::units::canonical_stack_image(&crossbow).unwrap();
        let chest = crate::model::stack("minecraft:iron_chestplate").unwrap();
        let mut fields: HashMap<String, Value> = fastnbt::from_bytes(&projected).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([("minecraft:damage".into(), Value::Int(7))])),
        );
        let damaged = fastnbt::to_bytes(&fields).unwrap();
        for class in [Class::Scout, Class::Messenger] {
            let mut state = Recruit::new(class, [0.; 3]);
            state.level = 3;
            state.owner = Some([1; 16]);
            state.group = Some([2; 16]);
            state.equipment[0] = Some(crossbow.clone());
            let context = Context {
                uuid: [3; 16],
                epoch: state.ownership_epoch,
                class,
            }
            .encode();
            let mut gear: [Option<&[u8]>; GEAR] = [None; GEAR];
            gear[0] = Some(&projected);
            gear[4] = Some(&chest);
            assert!(apply_gear(&context, &mut state, &gear));
            let mut saved = Recruit::decode(&state.encode()).unwrap();
            assert_eq!(saved.equipment[0].as_deref(), Some(crossbow.as_slice()));
            assert_eq!(saved.equipment[4].as_deref(), Some(chest.as_slice()));
            gear[0] = Some(&damaged);
            assert!(!apply_gear(&context, &mut saved, &gear));
            assert_eq!(saved, state);
            gear[0] = None;
            assert!(apply_gear(&context, &mut saved, &gear));
            gear[0] = Some(&projected);
            assert!(!apply_gear(&context, &mut saved, &gear));
            assert!(saved.equipment[0].is_none());
        }
    }

    #[test]
    fn menu_snapshot_allows_only_implicit_empty_kit_components() {
        let saved = crate::model::stack("minecraft:iron_chestplate").unwrap();
        let projected = crate::units::canonical_stack_image(&saved).unwrap();
        assert!(same_stack(Some(&projected), Some(&saved)));
        let mut changed: HashMap<String, Value> = fastnbt::from_bytes(&projected).unwrap();
        changed.insert(
            "components".into(),
            Value::Compound(HashMap::from([("minecraft:damage".into(), Value::Int(1))])),
        );
        let damaged = fastnbt::to_bytes(&changed).unwrap();
        assert!(!same_stack(Some(&projected), Some(&damaged)));
        assert!(!same_stack(Some(&damaged), Some(&saved)));
        changed.remove("components");
        changed.insert("count".into(), Value::Int(2));
        assert!(!same_stack(
            Some(&projected),
            Some(&fastnbt::to_bytes(&changed).unwrap())
        ));
        assert!(!same_stack(Some(&projected), None));
    }
}
