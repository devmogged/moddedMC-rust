//! The Crafting Grid menu as a managed view: its matrix slots hold real items,
//! as `CraftingGridContainerMenu` does, while the catalogue and buttons stay
//! controls. Each session has its own view, so a change is only accepted when
//! the saved matrix still matches what that view showed, and every view of the
//! Grid is refreshed on the next tick.

use super::{
    CRAFT_RECIPE, CRAFT_STACK, CYCLE_RECIPE, Digital, MENU_SLOTS, OPERATIONS, RUNTIME, Role,
    Runtime, SESSION_TTL, SESSIONS, Stack, current_block, decorated, graph, indicator,
    matching_recipes, matrix, network_insert, wireless_access, within_reach,
};
use moddedmc_api::{
    Player, Pos,
    content::World,
    inventory_menu::{Access, Control, ManagedChange, Validity},
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

pub const FIRST: usize = 36;
const RESULT_SLOT: usize = 49;
const CYCLE_SLOT: usize = 47;
const STACK_SLOT: usize = 48;

/// Grids whose views need the saved matrix and result, by dimension.
static REFRESH: Mutex<Vec<(String, Pos)>> = Mutex::new(Vec::new());
static HAS_REFRESH: AtomicBool = AtomicBool::new(false);

fn matrix_slot(slot: usize) -> bool {
    (FIRST..FIRST + matrix::SLOTS).contains(&slot)
}

pub fn access() -> Vec<Access> {
    (0..MENU_SLOTS)
        .map(|slot| Access {
            take: matrix_slot(slot),
            insert: matrix_slot(slot),
        })
        .collect()
}

pub fn context(id: u64) -> [u8; 8] {
    id.to_le_bytes()
}

fn session_id(context: &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(context.try_into().ok()?))
}

/// The result, the cycle arrow and the stack button, as the Grid shows them.
pub fn result_slots(
    api: Runtime,
    world: World<'_>,
    pattern: &super::craft::Pattern,
    slots: &mut [Option<Vec<u8>>],
) {
    slots[RESULT_SLOT] = None;
    slots[CYCLE_SLOT] = None;
    slots[STACK_SLOT] = None;
    let Some(choices) = matching_recipes(api.crafting, world, pattern) else {
        return;
    };
    if let Some(recipe) = pattern.selected_recipe(&choices) {
        slots[RESULT_SLOT] = Some(recipe.result.clone());
        slots[STACK_SLOT] = Stack::of("minecraft:chest")
            .and_then(|icon| decorated(&icon, Some("Craft a stack"), &[], false));
    }
    if choices.len() > 1 {
        slots[CYCLE_SLOT] = indicator("minecraft:arrow");
    }
}

/// Controls that work whether or not the matrix holds a recipe when the view opens.
pub fn controls() -> [Control; 3] {
    [
        Control {
            slot: RESULT_SLOT as u8,
            tag: CRAFT_RECIPE,
        },
        Control {
            slot: STACK_SLOT as u8,
            tag: CRAFT_STACK,
        },
        Control {
            slot: CYCLE_SLOT as u8,
            tag: CYCLE_RECIPE,
        },
    ]
}

pub fn valid(validity: Validity<'_>) -> bool {
    let Some(id) = session_id(validity.context) else {
        return false;
    };
    if id != validity.inventory {
        return false;
    }
    let Some(session) = SESSIONS
        .lock()
        .ok()
        .and_then(|sessions| sessions.get(&id).cloned())
    else {
        return super::grid_search::catalogue::valid(id, validity.world, &validity.player);
    };
    session.owner == validity.player.name()
        && moddedmc_api::tick_count().saturating_sub(session.created) <= SESSION_TTL
        && RUNTIME.get().copied().is_some_and(|api| {
            super::security_manager::can_open(
                api,
                validity.world,
                session.site,
                session.block,
                &validity.player,
            ) && (session.role != Role::Monitor
                || super::security_manager::allowed(
                    api,
                    validity.world,
                    session.site,
                    &validity.player,
                    super::security_manager::Permission::Autocrafting,
                ))
        })
        && if session.opened.wireless() {
            RUNTIME.get().copied().is_some_and(|api| {
                wireless_access(api, validity.world, &validity.player, session.site)
                    && (session
                        .opened
                        .remote()
                        .is_some_and(|(remote, _)| remote.is_opening())
                        || session.opened.valid_with_energy(
                            &validity.player,
                            &session.dimension,
                            session.site,
                            !session.opened.monitor() && crate::energy::required(),
                        ))
            })
        } else {
            within_reach(&validity.player, &session.dimension, session.site)
        }
}

pub fn accepts(context: &[u8], slot: u8, bytes: &[u8]) -> bool {
    session_id(context).is_some_and(|id| {
        SESSIONS.lock().ok().is_some_and(|sessions| {
            sessions.get(&id).is_some_and(|session| {
                if session.manager.is_some() {
                    crate::manager::accepts(slot, bytes)
                } else if session.role == Role::Interface {
                    crate::interface::menu::accepts(slot, bytes)
                } else {
                    session.matrix.is_some()
                        && matrix_slot(usize::from(slot))
                        && Stack::parse(bytes).is_some()
                }
            })
        })
    })
}

pub fn route(context: &[u8], bytes: &[u8]) -> u64 {
    if session_id(context).is_some_and(|id| {
        SESSIONS
            .lock()
            .ok()
            .is_some_and(|sessions| sessions.get(&id).is_some_and(|s| s.role == Role::Interface))
    }) {
        return crate::interface::menu::route(bytes);
    }
    if session_id(context).is_some_and(|id| {
        SESSIONS.lock().ok().is_some_and(|sessions| {
            sessions
                .get(&id)
                .is_some_and(|session| session.manager.is_some())
        })
    }) {
        return crate::manager::route(bytes);
    }
    if accepts(context, FIRST as u8, bytes) {
        ((1u64 << matrix::SLOTS) - 1) << FIRST
    } else {
        0
    }
}

pub fn changed(mut event: ManagedChange<'_>) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    let Some(id) = session_id(event.context) else {
        return;
    };
    let Some(session) = SESSIONS
        .lock()
        .ok()
        .and_then(|sessions| sessions.get(&id).cloned())
    else {
        return;
    };
    if event.change.inventory != id || event.change.overflow().len() != 0 {
        return;
    }
    if session.role == Role::Interface {
        let _ = crate::interface::menu::changed(event, api, &session);
        return;
    }
    if let Some(page) = &session.manager {
        crate::manager::changed(event, id, api, &session, page);
        return;
    }
    let Some(shown) = session.matrix.as_ref() else {
        return;
    };
    let world = event.change.world;
    let Ok(_guard) = OPERATIONS.try_lock() else {
        return;
    };
    let uuid = format!("{:032x}", u128::from_be_bytes(event.change.player_uuid));
    if !super::security_manager::allowed_uuid(
        api,
        world,
        session.site,
        Some(&uuid),
        super::security_manager::Permission::Open,
    ) {
        return;
    }
    if graph(api, world, session.site).is_err() {
        return;
    }
    let Some(before) = world.entity_snapshot(session.site) else {
        return;
    };
    if before.incarnation != session.incarnation
        || before.state != session.state
        || !current_block(api, world, session.site, Role::CraftingGrid)
    {
        return;
    }
    // Another view changed the matrix first; this one is refreshed next tick.
    if !matrix::decode(&before.nbt).is_some_and(|(current, _)| current.same(shown)) {
        queue(&session.dimension, session.site);
        return;
    }
    let slots: Vec<_> = event.change.slots().collect();
    let mut proposed = matrix::Matrix::default();
    for (index, cell) in proposed.items.iter_mut().enumerate() {
        let Some(slot) = slots.get(FIRST + index) else {
            return;
        };
        if let Some(bytes) = slot {
            let Some(stack) = Stack::parse(bytes) else {
                return;
            };
            *cell = Some(stack);
        }
    }
    let Some(bytes) = matrix::replacement(&before, &proposed) else {
        return;
    };
    if event.commit_external(|| world.compare_entity(session.site, &before, &bytes)) {
        if let Ok(mut sessions) = SESSIONS.lock()
            && let Some(saved) = sessions.get_mut(&id)
        {
            saved.matrix = Some(proposed);
        }
        queue(&session.dimension, session.site);
    }
}

pub fn queue(dimension: &str, site: Pos) {
    if let Ok(mut pending) = REFRESH.lock()
        && !pending
            .iter()
            .any(|(dim, at)| dim == dimension && *at == site)
    {
        pending.push((dimension.to_owned(), site));
        HAS_REFRESH.store(true, Ordering::Release);
    }
}

#[inline]
pub(crate) fn has_pending() -> bool {
    HAS_REFRESH.load(Ordering::Acquire)
}

/// Refreshes the queued Grids of this dimension.
pub fn tick(api: Runtime, world: World<'_>, dimension: &str) {
    if !HAS_REFRESH.load(Ordering::Acquire) {
        return;
    }
    let due: Vec<Pos> = {
        let Ok(mut pending) = REFRESH.lock() else {
            return;
        };
        let mut due = Vec::new();
        pending.retain(|(dim, site)| {
            if dim == dimension {
                due.push(*site);
                false
            } else {
                true
            }
        });
        HAS_REFRESH.store(!pending.is_empty(), Ordering::Release);
        due
    };
    for site in due {
        if current_block(api, world, site, Role::Interface) {
            crate::interface::menu::refresh(api, world, dimension, site);
        } else {
            refresh(api, world, dimension, site);
        }
    }
}

/// Shows the saved matrix and its result in every open view of the Grid.
pub fn refresh(api: Runtime, world: World<'_>, dimension: &str, site: Pos) {
    let Some((saved, pattern)) = matrix::load(world, site) else {
        return;
    };
    let views: Vec<(u64, Vec<Option<Vec<u8>>>)> = {
        let Ok(sessions) = SESSIONS.lock() else {
            return;
        };
        sessions
            .iter()
            .filter(|(_, session)| {
                session.matrix.is_some() && session.site == site && session.dimension == dimension
            })
            .map(|(id, session)| (*id, session.shown.clone()))
            .collect()
    };
    let access = access();
    for (id, mut shown) in views {
        for (index, item) in saved.items.iter().enumerate() {
            shown[FIRST + index] = item.as_ref().map(|item| item.raw.clone());
        }
        result_slots(api, world, &pattern, &mut shown);
        let persisted = api
            .managed
            .mutate(world, api.matrix_kind, id, &access, &shown, || {
                matrix::load(world, site).is_some_and(|(current, _)| current.same(&saved))
            });
        if persisted
            && let Ok(mut sessions) = SESSIONS.lock()
            && let Some(session) = sessions.get_mut(&id)
        {
            session.matrix = Some(saved.clone());
            session.shown = shown;
        }
    }
}

fn give(api: Runtime, player: &Player<'_>, stack: &[u8]) {
    let given = player
        .with_entity_context(|_, entity| api.interaction.give(entity, stack))
        .unwrap_or(false);
    if !given {
        moddedmc_api::error("refinedstorage: Crafting Grid result could not be given");
    }
}

/// `CraftingGridResultSlot.onTake`, or `onQuickCraft` with `stack`: crafts
/// from the matrix, refilling a cell's last item from the network.
pub fn craft(api: Runtime, world: World<'_>, site: Pos, player: &Player<'_>, stack: bool) -> u32 {
    let net = graph(api, world, site).ok().filter(|_| {
        super::security_manager::allowed(
            api,
            world,
            site,
            player,
            super::security_manager::Permission::Extract,
        )
    });
    let mut crafted = 0u32;
    let mut first: Option<Stack> = None;
    while let Some(before) = world.entity_snapshot(site) {
        let Some((current, pattern)) = matrix::decode(&before.nbt) else {
            break;
        };
        let Some(choices) = matching_recipes(api.crafting, world, &pattern) else {
            break;
        };
        let Some(selected) = pattern.selected_recipe(&choices) else {
            break;
        };
        let Some(result) = Stack::parse(&selected.result) else {
            break;
        };
        // `onQuickCraft` stops at one stack of the result or when it changes.
        match &first {
            None => first = Some(result.clone()),
            Some(first) if first.same_item(&result) => {}
            Some(_) => break,
        }
        let limit = if stack {
            api.stacks
                .info(&result.raw)
                .map_or(64, |info| info.max_count)
                .max(1)
        } else {
            result.count
        };
        if crafted >= limit {
            break;
        }
        let Some(placement) = pattern.placement(api.crafting, world, selected) else {
            break;
        };
        let Some(remainders) = super::craft::Pattern::placement_remainders(&placement) else {
            break;
        };
        let mut refilled = Vec::new();
        let mut leftover = Vec::new();
        let mut next = current.clone();
        let taken = next.take(
            &remainders,
            |item| {
                let Some(net) = &net else {
                    return false;
                };
                let Some(one) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
                    return false;
                };
                let digital = Digital { api, world, net };
                let got = digital.change(&one, 1, false) == 1;
                if got {
                    refilled.push(one);
                }
                got
            },
            &mut leftover,
        );
        let committed = taken.is_some()
            && matrix::replacement(&before, &next)
                .is_some_and(|bytes| world.compare_entity(site, &before, &bytes));
        if !committed {
            if let Some(net) = &net {
                for item in &refilled {
                    if network_insert(api, world, net, item) != item.count {
                        moddedmc_api::error(
                            "refinedstorage: Crafting Grid refill could not be returned",
                        );
                    }
                }
            }
            break;
        }
        give(api, player, &result.raw);
        for item in &leftover {
            give(api, player, &item.raw);
        }
        crafted += result.count;
    }
    crafted
}

/// The clear button: the matrix goes into the network, and what it cannot take
/// goes to the player.
pub fn clear(api: Runtime, world: World<'_>, site: Pos, player: &Player<'_>) -> bool {
    let Some(before) = world.entity_snapshot(site) else {
        return false;
    };
    let Some((current, _)) = matrix::decode(&before.nbt) else {
        return false;
    };
    if current.is_empty() {
        return false;
    }
    let Some(bytes) = matrix::replacement(&before, &matrix::Matrix::default()) else {
        return false;
    };
    if !world.compare_entity(site, &before, &bytes) {
        return false;
    }
    let net = graph(api, world, site).ok().filter(|_| {
        super::security_manager::allowed(
            api,
            world,
            site,
            player,
            super::security_manager::Permission::Insert,
        )
    });
    for item in current.items.iter().flatten() {
        let stored = net
            .as_ref()
            .map_or(0, |net| network_insert(api, world, net, item));
        if stored < item.count
            && let Some(rest) = item.with_count(item.count - stored)
        {
            give(api, player, &rest);
        }
    }
    true
}

/// RecipeMatrixContainer.clearToPlayerInventory. Move each cell into the
/// available player slots, leaving any remainder in that cell. No detached
/// inventory write or dropping a stack on refusal.
pub fn clear_to_inventory(api: Runtime, world: World<'_>, site: Pos, player: &Player<'_>) -> bool {
    let mut changed = false;
    for index in 0..matrix::SLOTS {
        let Some(before) = world.entity_snapshot(site) else {
            break;
        };
        let Some((current, _)) = matrix::decode(&before.nbt) else {
            break;
        };
        let Some(item) = current.items[index].clone() else {
            continue;
        };
        let moved = super::player_storage::receive_up_to(
            api,
            player,
            world,
            site,
            &before,
            &item,
            |moved| {
                let mut next = current;
                next.items[index] = if moved == item.count {
                    None
                } else {
                    Some(Stack::parse(&item.with_count(item.count - moved)?)?)
                };
                matrix::replacement(&before, &next)
            },
        );
        changed |= moved != 0;
    }
    changed
}
