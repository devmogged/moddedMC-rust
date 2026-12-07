//! Persistent managed inventories for kangaroos and elephants.
use crate::{MobNbt, pack3};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::MENU_ROUTE_PLAYER_FALLBACK,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    interaction::{UseMob, UseResult},
    inventory_menu::{self, Access, Action, ManagedChange, ManagedSlots, MenuKind, Validity},
    mobs, stacks, tags,
};
use std::sync::{Mutex, OnceLock};

const KIND: &str = "alexsmobs:kangaroo";
const KEY: &str = "alexsmobs:kangaroo_pouch";
const SLOTS: usize = 9;
const ELEPHANT: &str = "alexsmobs:elephant";
const CHEST: &str = "alexsmobs:elephant_chest";
const CARPET: &str = "alexsmobs:elephant_carpet";
const SWAG: &str = "alexsmobs:elephant_swag";
pub(super) const TAME_ELEPHANT: &str = "alexsmobs:tame_elephant";
const CHEST_SLOTS: usize = 54;
static MENU: OnceLock<MenuKind> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());

fn encode(slots: &[MobNbt], size: usize) -> Option<Vec<u8>> {
    if slots.len() != size {
        return None;
    }
    fastnbt::to_bytes(&MobNbt::from([(
        "Items".into(),
        Value::List(slots.iter().cloned().map(Value::Compound).collect()),
    )]))
    .ok()
}

fn decode(bytes: &[u8], size: usize) -> Option<Vec<MobNbt>> {
    let mut state: MobNbt = fastnbt::from_bytes(bytes).ok()?;
    let Value::List(slots) = state.remove("Items")? else {
        return None;
    };
    if slots.len() != size {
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

fn load(mob: Entity<'_>, chest: bool) -> Option<Vec<MobNbt>> {
    if chest {
        decode(&mob.data(CHEST)?, CHEST_SLOTS)
    } else {
        match mob.data(KEY) {
            Some(bytes) => decode(&bytes, SLOTS),
            None => Some(vec![MobNbt::new(); SLOTS]),
        }
    }
}

pub(super) fn eat_food(mob: Entity<'_>) -> Option<i32> {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut slots = load(mob, false)?;
    let (slot, nutrition) = slots.iter_mut().rev().find_map(|slot| {
        if !matches!(slot.get("count"), Some(Value::Int(count)) if *count > 0) {
            return None;
        }
        let nutrition = pack3::kangaroo_food(&fastnbt::to_bytes(slot).ok()?)?;
        Some((slot, nutrition))
    })?;
    let Value::Int(count) = slot.get_mut("count")? else {
        return None;
    };
    *count -= 1;
    if *count == 0 {
        slot.clear();
    }
    mob.set_data(KEY, &encode(&slots, SLOTS)?)
        .then_some(nutrition)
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

fn decode_slots<'a>(
    slots: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    size: usize,
) -> Option<Vec<MobNbt>> {
    if slots.len() != size {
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

fn accessible(mob: Entity<'_>, player: Entity<'_>, uuid: [u8; 16], chest: bool) -> bool {
    let (Ok(mobs), Ok(lifecycle)) = (mobs::require(), mobs::require_lifecycle()) else {
        return false;
    };
    mobs.kind(mob) == Some(if chest { ELEPHANT } else { KIND })
        && mobs.uuid(mob) == Some(uuid)
        && mobs.health(mob).is_some_and(|(hp, _)| hp > 0.)
        && (if chest {
            mob.data(CHEST).is_some_and(|b| !b.is_empty())
                && !mobs.passengers(mob).contains(&player.id())
        } else {
            lifecycle.age(mob).is_some_and(|age| age >= 0)
                && pack3::owner(mob).is_some_and(|owner| mobs.uuid(player) == Some(owner))
        })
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
    moddedmc_api::native_screen::require()?;
    entities::require()?.require_extension(EntitiesExtension::Player)?;
    entities::require()?.require_extension(EntitiesExtension::Carriers)?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let menus =
        inventory_menu::require_managed().map_err(|_| RegistrationError::InvalidDefinition)?;
    let menu = menus.register(reg, changed, action, valid, accepts, route)?;
    MENU.set(menu).map_err(|_| RegistrationError::DuplicateId)?;
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    mobs.register_criterion_trigger(reg, SWAG)?;
    mobs.register_criterion_trigger(reg, TAME_ELEPHANT)?;
    mobs.on_death(reg, KIND, drop_contents)?;
    mobs.on_death(reg, ELEPHANT, drop_chest)
}

fn action(_: Action<'_>) {}

fn context_kind(context: &[u8]) -> Option<([u8; 16], bool, usize)> {
    match context {
        [uuid @ .., 1] if uuid.len() == 16 => Some((uuid.try_into().ok()?, true, CHEST_SLOTS)),
        uuid if uuid.len() == 16 => Some((uuid.try_into().ok()?, false, SLOTS)),
        _ => None,
    }
}

fn accepts(context: &[u8], slot: u8, _: &[u8]) -> bool {
    context_kind(context).is_some_and(|(_, _, size)| usize::from(slot) < size)
}

fn route(context: &[u8], _: &[u8]) -> u64 {
    if let Some((_, _, size)) = context_kind(context) {
        ((1 << size) - 1) | MENU_ROUTE_PLAYER_FALLBACK
    } else {
        MENU_ROUTE_PLAYER_FALLBACK
    }
}

fn valid(view: Validity<'_>) -> bool {
    let (Ok(entities), Some((uuid, chest, _))) = (entities::require(), context_kind(view.context))
    else {
        return false;
    };
    view.player
        .with_entity_context(|world, player| {
            world.id() == view.world.id()
                && entities.with_entity(world, view.inventory as i32, |mob| {
                    inventory(mob) == view.inventory && accessible(mob, player, uuid, chest)
                }) == Some(true)
        })
        .unwrap_or(false)
}

fn changed(mut event: ManagedChange<'_>) {
    let Some((uuid, chest, size)) = context_kind(event.context) else {
        return;
    };
    let (Ok(entities), Ok(mobs), Some(before), Some(proposed)) = (
        entities::require(),
        mobs::require(),
        event
            .change
            .before_slots()
            .and_then(|slots| decode_slots(slots, size)),
        decode_slots(event.change.slots(), size),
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
    let Some(bytes) = encode(&proposed, size) else {
        return;
    };
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    entities.with_entity(world, event.change.inventory as i32, |mob| {
        if inventory(mob) != event.change.inventory
            || entities.with_entity(world, player_id, |player| {
                accessible(mob, player, uuid, chest)
            }) != Some(true)
            || load(mob, chest).as_ref() != Some(&before)
        {
            return;
        }
        event.commit_external(|| mob.set_data(if chest { CHEST } else { KEY }, &bytes));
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
    let chest = mobs.kind(mob) == Some(ELEPHANT);
    let size = if chest { CHEST_SLOTS } else { SLOTS };
    if !accessible(mob, player, uuid, chest) {
        return false;
    }
    let mut context = uuid.to_vec();
    if chest {
        context.push(1);
    }
    let opened = menus.open(
        &player_ref,
        *menu,
        inventory(mob),
        if chest {
            "Elephant Chest"
        } else {
            "Kangaroo Pouch"
        },
        ManagedSlots {
            world,
            access: &vec![
                Access {
                    take: true,
                    insert: true,
                };
                size
            ],
            controls: &[],
            context: &context,
        },
        || menu_slots(&load(mob, chest)?),
    );
    if opened && let Ok(screens) = moddedmc_api::native_screen::require() {
        use moddedmc_api::native_screen::{Layout, Role, Slot, State, Texture, TextureRegion};

        let slots: Vec<_> = (0..size)
            .map(|index| Slot {
                index: index as u8,
                role: Role::Storage,
                x: 8 + (index % 9) as u16 * 18,
                y: 18 + (index / 9) as u16 * 18,
            })
            .collect();
        // The release elephant opens ChestMenu.sixRows; the pouch likewise
        // uses ordinary inventory slots. Use the client's vanilla chest art.
        let seam = 17 + size.div_ceil(9) as u16 * 18;
        let inventory_y = seam + 14;
        screens.show_textured(
            &player_ref,
            *menu,
            inventory(mob),
            Layout {
                width: 176,
                height: seam + 96,
                inventory: [8, inventory_y, inventory_y + 58],
                slots: &slots,
            },
            State::default(),
            Texture {
                resource: "minecraft:textures/gui/container/generic_54.png",
                width: 256,
                height: 256,
                status_y: 17,
                regions: &[
                    TextureRegion {
                        x: 0,
                        y: 0,
                        u: 0,
                        v: 0,
                        width: 176,
                        height: seam,
                    },
                    TextureRegion {
                        x: 0,
                        y: seam,
                        u: 0,
                        v: 126,
                        width: 176,
                        height: 96,
                    },
                ],
            },
        );
    }
    if opened && !chest {
        for passenger in mobs.passengers(mob) {
            entities.with_entity(world, passenger, |rider| rider.stop_riding());
        }
    }
    opened
}

fn drop_contents(world: World<'_>, mob: Entity<'_>) {
    drop_inventory(world, mob, false);
}

fn drop_chest(world: World<'_>, mob: Entity<'_>) {
    drop_inventory(world, mob, true);
    change_carpet(world, mob, "");
}

fn change_carpet(world: World<'_>, mob: Entity<'_>, item: &str) -> bool {
    change_animal_carpet(world, mob, CARPET, item)
}

pub(super) fn change_animal_carpet(
    world: World<'_>,
    mob: Entity<'_>,
    key: &str,
    item: &str,
) -> bool {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let previous = mob.opaque_data(key).unwrap_or_default();
    if previous == item.as_bytes() {
        return false;
    }
    let old_drop = if previous.is_empty() {
        None
    } else {
        let (Ok(stacks), Some(view), Ok(id)) = (
            stacks::require(),
            mob.view(),
            std::str::from_utf8(&previous),
        ) else {
            return false;
        };
        let Ok(stack) = fastnbt::to_bytes(&MobNbt::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(1)),
        ])) else {
            return false;
        };
        Some((stacks, view.position, stack))
    };
    if !mob.set_opaque_data(key, item.as_bytes()) {
        return false;
    }
    if let Some((stacks, position, stack)) = old_drop
        && stacks
            .spawn(world, position, [0., 0.1, 0.], &stack)
            .is_none()
    {
        mob.set_opaque_data(key, &previous);
        return false;
    }
    true
}

fn drop_inventory(world: World<'_>, mob: Entity<'_>, chest: bool) -> bool {
    let (Ok(stacks), Some(view)) = (stacks::require(), mob.view()) else {
        return false;
    };
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut slots) = load(mob, chest).and_then(|slots| menu_slots(&slots)) else {
        return false;
    };
    if chest {
        let stack = MobNbt::from([
            ("id".into(), Value::String("minecraft:chest".into())),
            ("count".into(), Value::Int(1)),
        ]);
        let Ok(bytes) = fastnbt::to_bytes(&stack) else {
            return false;
        };
        slots.push(Some(bytes));
    }
    if mob.set_data(if chest { CHEST } else { KEY }, &[]) {
        for stack in slots.into_iter().flatten() {
            stacks.spawn(world, view.position, [0., 0.1, 0.], &stack);
        }
        true
    } else {
        false
    }
}

pub(super) fn elephant_use(click: &mut UseMob<'_>, item: &str) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs), Ok(tags)) =
        (click.mob, click.player, mobs::require(), tags::require())
    else {
        return UseResult::Pass;
    };
    let chested = mob.data(CHEST).is_some_and(|b| !b.is_empty());
    if chested && click.sneaking {
        return if open(click.world, mob, player) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    if pack3::owner(mob).is_none_or(|uuid| mobs.uuid(player) != Some(uuid)) {
        return UseResult::Pass;
    }
    let carpet =
        item.starts_with("minecraft:") && tags.contains("item", "minecraft:wool_carpets", item);
    let worn_carpet = mob.opaque_data(CARPET).is_some_and(|b| !b.is_empty());
    let remove_carpet =
        worn_carpet && (item == "minecraft:shears" || tags.contains("item", "c:tools/shear", item));
    if carpet || remove_carpet {
        if carpet && click.stack.count() == 0 {
            return UseResult::Fail;
        }
        if !change_carpet(click.world, mob, if carpet { item } else { "" }) {
            return UseResult::Fail;
        }
        if let Some(view) = mob.view() {
            click
                .world
                .emit_game_event("minecraft:entity_interact", view.position, Some(mob.id()));
        }
        let sound = if carpet {
            click.stack.shrink(1);
            mobs.fire_criterion_trigger(player, SWAG, "{}");
            "minecraft:entity.llama.swag"
        } else {
            "minecraft:entity.sheep.shear"
        };
        super::desert::mob_sound(click.world, mob, sound, 1.);
        return UseResult::Success;
    }
    if !chested && (item == "minecraft:chest" || tags.contains("item", "c:chests/wooden", item)) {
        if click.stack.count() == 0 {
            return UseResult::Fail;
        }
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if mob.data(CHEST).is_some_and(|b| !b.is_empty()) {
            return UseResult::Fail;
        }
        let Some(bytes) = encode(&vec![MobNbt::new(); CHEST_SLOTS], CHEST_SLOTS) else {
            return UseResult::Fail;
        };
        if !mob.set_data(CHEST, &bytes) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        return UseResult::Success;
    }
    if chested && item == "minecraft:shears" {
        return if drop_inventory(click.world, mob, true) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    UseResult::Pass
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
        assert_eq!(
            decode(&encode(&slots, SLOTS).unwrap(), SLOTS),
            Some(slots.clone())
        );
        let menu = menu_slots(&slots).unwrap();
        assert_eq!(
            decode_slots(menu.iter().map(|s| s.as_deref()), SLOTS),
            Some(slots)
        );
        assert!(encode(&[MobNbt::new()], SLOTS).is_none());
        assert!(decode_slots(menu[..8].iter().map(|s| s.as_deref()), SLOTS).is_none());
        assert!(accepts(&[0; 16], 8, &[]));
        assert!(!accepts(&[0; 16], 9, &[]));
    }

    #[test]
    fn elephant_chest_preserves_all_fifty_four_slots_and_routes_last_slot() {
        let mut slots = vec![MobNbt::new(); CHEST_SLOTS];
        slots[53].insert("id".into(), Value::String("minecraft:diamond".into()));
        let bytes = encode(&slots, CHEST_SLOTS).unwrap();
        assert_eq!(decode(&bytes, CHEST_SLOTS), Some(slots));
        assert!(decode(&bytes, SLOTS).is_none());
        let mut context = vec![0; 16];
        context.push(1);
        assert!(accepts(&context, 53, &[]));
        assert!(!accepts(&context, 54, &[]));
        assert_eq!(
            route(&context, &[]),
            ((1u64 << 54) - 1) | MENU_ROUTE_PLAYER_FALLBACK
        );
    }
}
