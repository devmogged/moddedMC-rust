//! Stock menu for a tank column. Only the root owns upgrades.
use moddedmc_api::{
    Player, Pos,
    content::World,
    inventory_menu::{Access, Control, ManagedChange, ManagedSlots},
};

use super::{columns::Column, *};
use crate::{MENU, STORAGE_ACCESS, pages};

const SLOTS: usize = 18;
const FLUID_SLOT: usize = 16;
const SETTINGS_SLOT: usize = 17;

fn access(view: View) -> [Access; SLOTS] {
    let mut slots = [Access {
        take: false,
        insert: false,
    }; SLOTS];
    slots[view.upgrade_range()].fill(STORAGE_ACCESS);
    slots
}

fn stacks(column: &Column, view: View) -> Option<Vec<Option<Vec<u8>>>> {
    let mut stacks = vec![None; SLOTS];
    let (_, _, tank) = column.root();
    stack_upgrades::menu_stacks(&tank.data, stacks.get_mut(view.upgrade_range())?)?;
    let (fluid, amount, capacity) = column.total()?;
    let icon = if amount == 0 {
        EMPTY_BUCKET.to_owned()
    } else {
        filled_bucket(fluid_world::require_registration().ok()?, fluid)
            .unwrap_or_else(|| "minecraft:glass_bottle".to_owned())
    };
    stacks[FLUID_SLOT] = Some(pages::control_stack(
        &icon,
        &format!("{amount} / {capacity} mB {fluid}"),
    )?);
    if stack_upgrades::has_installed(&tank.data) {
        stacks[SETTINGS_SLOT] = Some(pages::control_stack(
            "minecraft:comparator",
            "Upgrade Settings",
        )?);
    }
    Some(stacks)
}

pub(crate) fn open(world: World<'_>, player: &Player<'_>, pos: Pos) -> Option<()> {
    let column = Column::load(world, pos)?;
    let (position, saved, tank) = column.root();
    let view = view(*position, saved, tank);
    if !view.reachable(player) {
        return None;
    }
    let api = API.get()?;
    let menu = *MENU.get()?;
    api.menus
        .open_limited(
            player,
            menu,
            view.menu_id(),
            tank.tier.name,
            ManagedSlots {
                world,
                access: &access(view),
                controls: &[Control {
                    slot: SETTINGS_SLOT as u8,
                    tag: pages::pack_position(*position),
                }],
                context: &view.encode(),
            },
            &[1; SLOTS],
            || stacks(&column, view),
        )
        .then_some(())?;
    (view.upgrade_slots < 2 || api.routes.enable(player, menu, view.menu_id())).then_some(())
}

pub(crate) fn refresh(world: World<'_>, position: Pos) {
    let (Some(api), Some(&menu), Some(column)) =
        (API.get(), MENU.get(), Column::load(world, position))
    else {
        return;
    };
    let (root, saved, tank) = column.root();
    let view = view(*root, saved, tank);
    if !api.menus.is_open(world, menu, view.menu_id()) {
        return;
    }
    let Some(stacks) = stacks(&column, view) else {
        return;
    };
    if !api
        .menus
        .mutate(world, menu, view.menu_id(), &access(view), &stacks, || {
            world.entity_snapshot(*root).is_some_and(|current| {
                current.incarnation == saved.incarnation
                    && current.state == saved.state
                    && current.nbt == saved.nbt
            })
        })
    {
        pages::schedule_refresh(world, *root);
    }
}

pub(crate) fn change(mut event: ManagedChange<'_>, view: View) {
    let world = event.change.world;
    if event.change.inventory != view.menu_id() || event.change.slots().len() != SLOTS {
        return;
    }
    let Some((current, saved, mut data)) = upgrade_view(world, view.position) else {
        return;
    };
    if current != view {
        return;
    }
    let count = usize::from(view.upgrade_slots);
    let Some(installed) = stack_upgrades::read_slots(&data, count) else {
        return;
    };
    let Some(before) = event.change.before_slots() else {
        return;
    };
    let Some(after) = stack_upgrades::checked_slots(
        "tank",
        &installed,
        before.take(count),
        event.change.slots().take(count),
        accepts_upgrade,
    ) else {
        return;
    };
    stack_upgrades::write_slots(&mut data, after);
    if let Ok(bytes) = fastnbt::to_bytes(&data)
        && event.commit_block_entity(view.position, &saved, &bytes)
    {
        magnets::changed(world, view.position);
        crate::xp_pump::changed(world, view.position);
        super::pump::changed(world, view.position);
        crate::upgrade_visual::refresh(world, view.position);
        pages::schedule_refresh(world, view.position);
    }
}
