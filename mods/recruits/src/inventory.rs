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

fn slots(state: &Recruit) -> Vec<Option<Vec<u8>>> {
    let mut result = Vec::from(state.equipment.clone());
    result.extend(
        state
            .food_reserve
            .iter()
            .chain(&state.spare_equipment)
            .cloned()
            .map(Some),
    );
    result.resize(GEAR + 9, None);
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
                access[..GEAR].fill(Access {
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
    slot < GEAR
        && stack.len() <= crate::model::MAX_EQUIPMENT_ITEM_BYTES
        && (slot != 0 || crate::units::mainhand_allowed(context.class, &id))
        && crate::units::recruit_equipment_slot(context.class, &id, stack) == Some(slot)
}

fn route(context: &[u8], stack: &[u8]) -> u64 {
    (0..GEAR as u8)
        .filter(|&slot| accepts(context, slot, stack))
        .fold(0, |mask, slot| mask | (1 << slot))
}

fn same_stack(expected: Option<&[u8]>, actual: Option<&[u8]>) -> bool {
    match (expected, actual) {
        (Some(expected), Some(actual)) => {
            expected == actual
                || fastnbt::from_bytes::<fastnbt::Value>(expected)
                    .ok()
                    .is_some_and(|expected| {
                        fastnbt::from_bytes::<fastnbt::Value>(actual).ok() == Some(expected)
                    })
        }
        _ => expected.is_none() && actual.is_none(),
    }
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
        for (slot, next) in event.change.slots().enumerate() {
            if slot >= GEAR {
                if !same_stack(next, visible[slot].as_deref()) {
                    return;
                }
            } else {
                if next.is_some_and(|stack| {
                    stack_count(stack) != Some(1) || !accepts(event.context, slot as u8, stack)
                }) {
                    return;
                }
                state.equipment[slot] = next.map(<[u8]>::to_vec);
            }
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
