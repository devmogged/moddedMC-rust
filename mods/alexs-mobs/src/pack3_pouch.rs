//! Kangaroo's nine-slot pouch, saved on the animal rather than its horse carrier.
use crate::{MobNbt, pack3};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::MENU_ROUTE_PLAYER_FALLBACK,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    inventory_menu::{self, Access, Action, ManagedChange, ManagedSlots, MenuKind, Validity},
    mobs, stacks,
};
use std::sync::{Mutex, OnceLock};

const KIND: &str = "alexsmobs:kangaroo";
const KEY: &str = "alexsmobs:kangaroo_pouch";
const SLOTS: usize = 9;
static MENU: OnceLock<MenuKind> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());

fn encode(slots: &[MobNbt]) -> Option<Vec<u8>> {
    if slots.len() != SLOTS {
        return None;
    }
    fastnbt::to_bytes(&MobNbt::from([(
        "Items".into(),
        Value::List(slots.iter().cloned().map(Value::Compound).collect()),
    )]))
    .ok()
}

fn decode(bytes: &[u8]) -> Option<Vec<MobNbt>> {
    let mut state: MobNbt = fastnbt::from_bytes(bytes).ok()?;
    let Value::List(slots) = state.remove("Items")? else {
        return None;
    };
    if slots.len() != SLOTS {
        return None;
    }
    slots
        .into_iter()
        .map(|slot| match slot {
            Value::Compound(stack) => Some(stack),
            _ => None,
        })
        .collect()
}

fn load(mob: Entity<'_>) -> Option<Vec<MobNbt>> {
    match mob.data(KEY) {
        Some(bytes) => decode(&bytes),
        None => Some(vec![MobNbt::new(); SLOTS]),
    }
}

fn menu_slots(slots: &[MobNbt]) -> Option<Vec<Option<Vec<u8>>>> {
    slots
        .iter()
        .map(|stack| {
            if stack.is_empty() {
                Some(None)
            } else {
                fastnbt::to_bytes(stack).ok().map(Some)
            }
        })
        .collect()
}

fn decode_slots<'a>(slots: impl ExactSizeIterator<Item = Option<&'a [u8]>>) -> Option<Vec<MobNbt>> {
    if slots.len() != SLOTS {
        return None;
    }
    slots
        .map(|slot| {
            slot.map_or_else(
                || Some(MobNbt::new()),
                |bytes| fastnbt::from_bytes(bytes).ok(),
            )
        })
        .collect()
}

fn inventory(mob: Entity<'_>) -> u64 {
    u64::from(mob.id() as u32)
}

fn accessible(mob: Entity<'_>, player: Entity<'_>, uuid: [u8; 16]) -> bool {
    let (Ok(mobs), Ok(lifecycle)) = (mobs::require(), mobs::require_lifecycle()) else {
        return false;
    };
    mobs.kind(mob) == Some(KIND)
        && mobs.uuid(mob) == Some(uuid)
        && mobs.health(mob).is_some_and(|(hp, _)| hp > 0.)
        && lifecycle.age(mob).is_some_and(|age| age >= 0)
        && pack3::owner(mob).is_some_and(|owner| mobs.uuid(player) == Some(owner))
        && player.view().zip(mob.view()).is_some_and(|(p, m)| {
            p.position
                .into_iter()
                .zip(m.position)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                < 64.
        })
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    inventory_menu::require_managed()?;
    inventory_menu::require_before_slots()?;
    entities::require()?.require_extension(EntitiesExtension::Player)?;
    entities::require()?.require_extension(EntitiesExtension::Carriers)?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let menus =
        inventory_menu::require_managed().map_err(|_| RegistrationError::InvalidDefinition)?;
    let menu = menus.register(reg, changed, action, valid, accepts, route)?;
    MENU.set(menu).map_err(|_| RegistrationError::DuplicateId)?;
    mobs::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_death(reg, KIND, drop_contents)
}

fn action(_: Action<'_>) {}

fn accepts(context: &[u8], slot: u8, _: &[u8]) -> bool {
    context.len() == 16 && usize::from(slot) < SLOTS
}

fn route(context: &[u8], _: &[u8]) -> u64 {
    if context.len() == 16 {
        ((1 << SLOTS) - 1) | MENU_ROUTE_PLAYER_FALLBACK
    } else {
        MENU_ROUTE_PLAYER_FALLBACK
    }
}

fn valid(view: Validity<'_>) -> bool {
    let (Ok(entities), Ok(uuid)) = (entities::require(), <[u8; 16]>::try_from(view.context)) else {
        return false;
    };
    view.player
        .with_entity_context(|world, player| {
            world.id() == view.world.id()
                && entities.with_entity(world, view.inventory as i32, |mob| {
                    inventory(mob) == view.inventory && accessible(mob, player, uuid)
                }) == Some(true)
        })
        .unwrap_or(false)
}

fn changed(mut event: ManagedChange<'_>) {
    let (Ok(entities), Ok(mobs), Ok(uuid), Some(before), Some(proposed)) = (
        entities::require(),
        mobs::require(),
        <[u8; 16]>::try_from(event.context),
        event.change.before_slots().and_then(decode_slots),
        decode_slots(event.change.slots()),
    ) else {
        return;
    };
    if event.change.overflow().len() != 0 {
        return;
    }
    let world = event.change.world;
    let Some(player_id) = mobs.by_uuid(world, &event.change.player_uuid) else {
        return;
    };
    let Some(bytes) = encode(&proposed) else {
        return;
    };
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    entities.with_entity(world, event.change.inventory as i32, |mob| {
        if inventory(mob) != event.change.inventory
            || entities.with_entity(world, player_id, |player| accessible(mob, player, uuid))
                != Some(true)
            || load(mob).as_ref() != Some(&before)
        {
            return;
        }
        event.commit_external(|| mob.set_data(KEY, &bytes));
    });
}

pub(super) fn open(world: World<'_>, mob: Entity<'_>, player: Entity<'_>) -> bool {
    let (Ok(menus), Ok(mobs), Ok(entities), Some(menu), Some(player_ref)) = (
        inventory_menu::require_managed(),
        mobs::require(),
        entities::require(),
        MENU.get(),
        player.as_player(),
    ) else {
        return false;
    };
    let Some(uuid) = mobs.uuid(mob) else {
        return false;
    };
    if !accessible(mob, player, uuid) {
        return false;
    }
    let opened = menus.open(
        &player_ref,
        *menu,
        inventory(mob),
        "Kangaroo Pouch",
        ManagedSlots {
            world,
            access: &[Access {
                take: true,
                insert: true,
            }; SLOTS],
            controls: &[],
            context: &uuid,
        },
        || menu_slots(&load(mob)?),
    );
    if opened {
        for passenger in mobs.passengers(mob) {
            entities.with_entity(world, passenger, |rider| rider.stop_riding());
        }
    }
    opened
}

fn drop_contents(world: World<'_>, mob: Entity<'_>) {
    let (Ok(stacks), Some(view)) = (stacks::require(), mob.view()) else {
        return;
    };
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(slots) = load(mob).and_then(|slots| menu_slots(&slots)) else {
        return;
    };
    if mob.set_data(KEY, &[]) {
        for stack in slots.into_iter().flatten() {
            stacks.spawn(world, view.position, [0., 0.1, 0.], &stack);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pouch_preserves_slot_order_and_components_and_rejects_wrong_size() {
        let mut slots = vec![MobNbt::new(); SLOTS];
        slots[8] = MobNbt::from([
            ("id".into(), Value::String("minecraft:carrot".into())),
            ("count".into(), Value::Int(12)),
            (
                "components".into(),
                Value::Compound(MobNbt::from([("minecraft:damage".into(), Value::Int(1))])),
            ),
        ]);
        assert_eq!(decode(&encode(&slots).unwrap()), Some(slots.clone()));
        let menu = menu_slots(&slots).unwrap();
        assert_eq!(decode_slots(menu.iter().map(|s| s.as_deref())), Some(slots));
        assert!(encode(&[MobNbt::new()]).is_none());
        assert!(decode_slots(menu[..8].iter().map(|s| s.as_deref())).is_none());
        assert!(accepts(&[0; 16], 8, &[]));
        assert!(!accepts(&[0; 16], 9, &[]));
    }
}
