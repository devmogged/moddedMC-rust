//! Stock menu for a tank column. Only the root owns upgrades.
use moddedmc_api::{
    Player, Pos,
    content::World,
    entities::Entity,
    inventory_menu::{self, Access, Control, ManagedChange, ManagedSlots},
    mobs,
};

use super::{columns::Column, *};
use crate::{MENU, STORAGE_ACCESS, linked_storage::FluidView, pages};

const SLOTS: usize = 18;
const FLUID_SLOT: usize = 16;
const SETTINGS_SLOT: usize = 17;
pub(crate) const GAUGE_TAG: u64 = 1 << 63;

fn access(view: View) -> [Access; SLOTS] {
    let mut slots = queue_access();
    slots[view.upgrade_range()].fill(STORAGE_ACCESS);
    slots
}

fn queue_access() -> [Access; SLOTS] {
    let mut slots = READ_ONLY;
    for (lane, slot) in slots[queue::SLOTS].iter_mut().enumerate() {
        *slot = Access {
            take: true,
            insert: lane < 2,
        };
    }
    slots
}

fn stacks(column: &Column, view: View) -> Option<Vec<Option<Vec<u8>>>> {
    let (_, _, tank) = column.root();
    let plain = column.components().is_none_or(Compound::is_empty);
    display_slots(tank, view, column.total()?, Some(plain))
}

fn display_slots(
    tank: &Tank,
    view: View,
    fluid_total: (&str, u32, u32),
    ordinary_plain: Option<bool>,
) -> Option<Vec<Option<Vec<u8>>>> {
    let mut stacks = vec![None; SLOTS];
    stack_upgrades::menu_stacks(&tank.data, stacks.get_mut(view.upgrade_range())?)?;
    for (slot, item) in stacks[queue::SLOTS]
        .iter_mut()
        .zip(queue::read(&tank.data)?)
    {
        if let Some(item) = item {
            *slot = Some(fastnbt::to_bytes(&item).ok()?);
        }
    }
    let (fluid, amount, capacity) = fluid_total;
    let installed = stack_upgrades::has_installed(&tank.data);
    let presentation = ordinary_plain.and_then(|plain| {
        gauge_visual_state(fluid, amount, capacity, view.upgrade_slots, installed, plain)
    });
    stacks[FLUID_SLOT] = Some(gauge_stack(fluid, amount, capacity, presentation)?);
    if installed {
        stacks[SETTINGS_SLOT] = Some(pages::control_stack(
            "minecraft:comparator",
            "Upgrade Settings",
        )?);
    }
    Some(stacks)
}

fn gauge_stack(fluid: &str, amount: u32, capacity: u32, presentation: Option<Compound>) -> Option<Vec<u8>> {
    let icon = if amount == 0 {
        EMPTY_BUCKET.to_owned()
    } else {
        filled_bucket(fluid_world::require_registration().ok()?, fluid)
            .unwrap_or_else(|| "minecraft:glass_bottle".to_owned())
    };
    let original = pages::control_stack(&icon, &format!("{amount} / {capacity} mB {fluid}"))?;
    let Some(presentation) = presentation else {
        return Some(original);
    };
    let attach = || {
        let mut marker: Compound = fastnbt::from_bytes(&original).ok()?;
        let Value::Compound(components) = marker.get_mut("components")? else {
            return None;
        };
        let custom = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(Compound::new()));
        let Value::Compound(custom) = custom else {
            return None;
        };
        if custom.contains_key("moddedmc:screen_state") {
            return None;
        }
        custom.insert("moddedmc:screen_state".into(), Value::Compound(presentation));
        fastnbt::to_bytes(&marker).ok()
    };
    Some(attach().unwrap_or(original))
}

// The marker is the existing read-only gauge, never a real item or fluid
// account. Keep the actual amount even when an older tank is over capacity.
fn gauge_visual_state(
    fluid: &str,
    amount: u32,
    capacity: u32,
    upgrade_slots: u8,
    installed: bool,
    plain: bool,
) -> Option<Compound> {
    let amount = i32::try_from(amount).ok()?;
    let capacity = i32::try_from(capacity).ok().filter(|&count| count > 0)?;
    if upgrade_slots > 10 || (amount == 0) != fluid.is_empty() {
        return None;
    }
    let mut state = Compound::from([
        ("fluid_gauge_version".into(), Value::Int(1)),
        ("fluid_id".into(), Value::String(fluid.to_owned())),
        ("plain_fluid".into(), Value::Int(i32::from(plain))),
        ("amount".into(), Value::Int(amount)),
        ("capacity".into(), Value::Int(capacity)),
        ("settings_hidden".into(), Value::Int(i32::from(!installed))),
    ]);
    for index in 0..10 {
        state.insert(
            format!("upgrade_{index}_hidden"),
            Value::Int(i32::from(index >= upgrade_slots)),
        );
    }
    Some(state)
}

const READ_ONLY: [Access; SLOTS] = [Access {
    take: false,
    insert: false,
}; SLOTS];

fn linked_display(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, FluidView, Tank, View)> {
    let cell = world.entity_snapshot(pos)?;
    let bank = FluidView::load(world, pos, &cell.nbt)?;
    let tank = Tank::read_bank(bank.data())?;
    let view = view(pos, &cell, &tank);
    Some((cell, bank, tank, view))
}

/// A linked filter editor must never write its upgrade into the physical shell.
pub(crate) fn linked_upgrades(
    world: World<'_>,
    pos: Pos,
) -> Option<(View, EntitySnapshot, FluidView, Compound)> {
    let (cell, bank, tank, view) = linked_display(world, pos)?;
    Some((view, cell, bank, tank.data))
}

pub(crate) fn visible_view(world: World<'_>, pos: Pos) -> Option<View> {
    upgrade_view(world, pos)
        .map(|(v, ..)| v)
        .or_else(|| linked_display(world, pos).map(|(.., v)| v))
}

fn linked_slots(tank: &Tank, view: View) -> Option<Vec<Option<Vec<u8>>>> {
    display_slots(tank, view, (&tank.fluid, tank.amount, tank.capacity(1)), None)
}

pub(crate) fn open_linked(world: World<'_>, player: &Player<'_>, pos: Pos) -> Option<()> {
    let (_, _, tank, v) = linked_display(world, pos)?;
    if !v.reachable(player) {
        return None;
    }
    let api = API.get()?;
    let menu = *MENU.get()?;
    api.menus
        .open_limited(
            player,
            menu,
            v.menu_id(),
            tank.tier.name,
            ManagedSlots {
                world,
                access: &access(v),
                controls: &[
                    Control {
                        slot: SETTINGS_SLOT as u8,
                        tag: pages::pack_position(pos),
                    },
                    Control {
                        slot: FLUID_SLOT as u8,
                        tag: pages::pack_position(pos) ^ GAUGE_TAG,
                    },
                ],
                context: &v.encode(),
            },
            &limits(),
            || linked_slots(&tank, v),
        )
        .then_some(())?;
    inventory_menu::require_result_actions().ok()?.allow(
        player,
        menu,
        v.menu_id(),
        1 << FLUID_SLOT,
    );
    Some(())
}

fn limits() -> [u8; SLOTS] {
    let mut caps = [1; SLOTS];
    caps[queue::SLOTS].fill(0);
    caps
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
    let title = inventory_menu::layout_title("sophisticatedstorage:tank", tank.tier.name);
    api.menus
        .open_limited(
            player,
            menu,
            view.menu_id(),
            &title,
            ManagedSlots {
                world,
                access: &access(view),
                controls: &[
                    Control {
                        slot: SETTINGS_SLOT as u8,
                        tag: pages::pack_position(*position),
                    },
                    Control {
                        slot: FLUID_SLOT as u8,
                        tag: pages::pack_position(*position) ^ GAUGE_TAG,
                    },
                ],
                context: &view.encode(),
            },
            &limits(),
            || stacks(&column, view),
        )
        .then_some(())?;
    if let Ok(actions) = inventory_menu::require_result_actions() {
        actions.allow(player, menu, view.menu_id(), 1 << FLUID_SLOT);
    }
    (view.upgrade_slots < 2 || api.routes.enable(player, menu, view.menu_id())).then_some(())
}

pub(crate) fn exchange_cursor(
    world: World<'_>,
    player: &Player<'_>,
    actor: Entity<'_>,
    position: Pos,
    inventory: u64,
) -> Option<()> {
    // This path deliberately makes no creative copies or Adventure edits.
    if mobs::require().ok()?.game_mode(actor)? != 0 {
        return None;
    }
    if let Some((cell, mut bank, tank, v)) = linked_display(world, position) {
        if v.menu_id() != inventory || !actor.may_build() || !v.reachable(player) {
            return None;
        }
        let menu = *MENU.get()?;
        let cursor = inventory_menu::require_cursor()
            .ok()?
            .get(player, menu, inventory)?;
        let physical = player_transactions::require_archive_transfers()
            .ok()?
            .snapshot(actor)?;
        if physical.cursor != cursor {
            return None;
        }
        let input = decode_stack(&cursor)?;
        let quote = queue::linked_cursor(tank, &input)?;
        let after = bank.stage(quote.data)?;
        let selected = physical.slots.get(usize::from(physical.selected))?;
        let ok = multi_entity_cas::require_menu().ok()?.compare(
            world,
            actor,
            multi_entity_cas::MenuEdit {
                menu: (menu, inventory),
                selected: physical.selected,
                cursor: player_transactions::StackEdit {
                    expected: &cursor,
                    replacement: &quote.item,
                },
                slots: &[SlotEdit {
                    slot: u32::from(physical.selected),
                    expected: selected,
                    replacement: selected,
                }],
                cells: &[multi_entity_cas::Participant {
                    position,
                    expected: &cell,
                    replacement: &cell.nbt,
                }],
                archive: Some(bank.edit(&after)),
                drops: &[],
            },
        );
        if !ok {
            return None;
        }
        bank.refresh(world);
        fluid_effects(
            world,
            position,
            Some(actor.id()),
            &quote.fluid,
            quote.insert,
        );
        return Some(());
    }
    let column = Column::load(world, position).filter(Column::fully_loaded)?;
    let (root, saved, tank) = column.root();
    let view = view(*root, saved, tank);
    if *root != position || view.menu_id() != inventory || !view.reachable(player) {
        return None;
    }
    let menu = *MENU.get()?;
    let cursor = inventory_menu::require_cursor()
        .ok()?
        .get(player, menu, inventory)?;
    let physical = player_transactions::require_archive_transfers()
        .ok()?
        .snapshot(actor)?;
    if physical.cursor != cursor {
        return None;
    }
    let item = decode_stack(&cursor)?;
    let (fluid, insert, result, edits) = queue::plan_cursor(column, &item)?;
    let selected = physical.slots.get(usize::from(physical.selected))?;
    let participants = columns::changes(&edits);
    if !multi_entity_cas::require_menu().ok()?.compare(
        world,
        actor,
        multi_entity_cas::MenuEdit {
            menu: (menu, inventory),
            selected: physical.selected,
            cursor: player_transactions::StackEdit {
                expected: &cursor,
                replacement: &result,
            },
            slots: &[SlotEdit {
                slot: u32::from(physical.selected),
                expected: selected,
                replacement: selected,
            }],
            cells: &participants,
            archive: None,
            drops: &[],
        },
    ) {
        return None;
    }
    for (pos, ..) in edits {
        refresh_contents(world, pos);
    }
    fluid_effects(world, position, Some(actor.id()), &fluid, insert);
    Some(())
}

pub(crate) fn refresh(world: World<'_>, position: Pos) {
    if let Some((cell, bank, tank, v)) = linked_display(world, position) {
        let (Some(api), Some(&menu)) = (API.get(), MENU.get()) else {
            return;
        };
        let id = v.menu_id();
        if !api.menus.is_open(world, menu, id) {
            return;
        }
        let Some(stacks) = linked_slots(&tank, v) else {
            return;
        };
        if !api.menus.mutate(world, menu, id, &access(v), &stacks, || {
            world.entity_snapshot(position).is_some_and(|now| {
                now.state == cell.state
                    && now.incarnation == cell.incarnation
                    && now.nbt == cell.nbt
            }) && bank.current(world)
        }) {
            pages::schedule_refresh(world, position);
        }
        return;
    }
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

fn queue_change<'a>(
    queued: &mut queue::Queue,
    contents: queue::Contents<'_>,
    edits: impl Iterator<Item = (Option<&'a [u8]>, Option<&'a [u8]>)>,
) -> Option<()> {
    let stack = |raw: Option<&[u8]>| match raw {
        None => Some(None),
        Some(raw) => decode_stack(raw).map(Some),
    };
    for (lane, (old, new)) in edits.enumerate() {
        let old = stack(old)?;
        let new = stack(new)?;
        if queued.get(lane)? != &old
            || !queue::valid_change(contents, lane, old.as_ref(), new.as_ref())
        {
            return None;
        }
        queued[lane] = new;
    }
    Some(())
}

fn may_move_upgrade(world: World<'_>, uuid: [u8; 16], view: View) -> bool {
    moddedmc_api::entities::require()
        .ok()
        .and_then(|api| {
            api.with_entity_uuid(world, uuid, |here, actor| {
                here.id() == world.id()
                    && actor.may_build()
                    && actor.as_player().is_some_and(|p| view.reachable(&p))
                    && mobs::require().ok().and_then(|m| m.game_mode(actor)) == Some(0)
            })
        })
        .unwrap_or(false)
}

fn boost_shelf_changed(before: &[Option<Compound>], after: &[Option<Compound>]) -> bool {
    before.iter().zip(after).any(|(old, new)| {
        old != new
            && old
                .iter()
                .chain(new)
                .any(|item| super::stack_boost(item).is_some())
    })
}

fn change_linked(
    event: &mut ManagedChange<'_>,
    view: View,
    cell: &EntitySnapshot,
    mut bank: FluidView,
    mut tank: Tank,
) -> Option<()> {
    let world = event.change.world;
    if !may_move_upgrade(world, event.change.player_uuid, view) {
        return None;
    }
    // Validate the real installed array before applying either a player slot or cursor change.
    let count = usize::from(view.upgrade_slots);
    let installed = stack_upgrades::read_slots(&tank.data, count)?;
    let upgrades = stack_upgrades::checked_slots(
        "tank",
        &installed,
        event.change.before_slots()?.take(count),
        event.change.slots().take(count),
        linked_upgrade,
    )?;
    // Removing an old paid wrapper stays possible even on a Host that cannot
    // settle its resource; only newly installed/replaced wrappers need the capability.
    if installed.iter().zip(&upgrades).any(|(old, new)| {
        old != new
            && new
                .as_ref()
                .is_some_and(|item| !super::linked_supported_now(item))
    }) {
        return None;
    }
    if event
        .change
        .before_slots()?
        .zip(event.change.slots())
        .enumerate()
        .any(|(slot, (a, b))| slot >= count && !queue::SLOTS.contains(&slot) && a != b)
    {
        return None;
    }
    let mut queued = queue::read(&tank.data)?;
    let edits = event
        .change
        .before_slots()?
        .zip(event.change.slots())
        .skip(queue::SLOTS.start)
        .take(queue::SLOTS.len());
    queue_change(&mut queued, queue::Contents::bank(&tank), edits)?;
    queue::write(&mut tank.data, queued);
    if upgrades != installed {
        let changed = boost_shelf_changed(&installed, &upgrades);
        stack_upgrades::write_slots(&mut tank.data, upgrades);
        if changed && tank.amount > tank.capacity(1) {
            return None;
        }
    }
    let after = bank.stage(tank.encode()?)?;
    if !event.commit_external(|| bank.compare_shell(world, view.position, cell, &after)) {
        return None;
    }
    bank.refresh(world);
    Some(())
}

pub(crate) fn change(mut event: ManagedChange<'_>, view: View) {
    let world = event.change.world;
    if event.change.inventory != view.menu_id() || event.change.slots().len() != SLOTS {
        return;
    }
    if let Some((cell, bank, tank, current)) = linked_display(world, view.position) {
        if current == view {
            let _ = change_linked(&mut event, view, &cell, bank, tank);
        }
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
    let Some(mut before) = event.change.before_slots() else {
        return;
    };
    let Some(after) = stack_upgrades::checked_slots(
        "tank",
        &installed,
        before.by_ref().take(count),
        event.change.slots().take(count),
        accepts_upgrade,
    ) else {
        return;
    };
    let Some(column) = Column::load(world, view.position).filter(Column::fully_loaded) else {
        return;
    };
    let (root, snapshot, _) = column.root();
    if *root != view.position
        || snapshot.incarnation != saved.incarnation
        || snapshot.state != saved.state
        || snapshot.nbt != saved.nbt
    {
        return;
    }
    let Some(mut queued) = queue::read(&data) else {
        return;
    };
    let edits = before
        .skip(queue::SLOTS.start - count)
        .zip(event.change.slots().skip(queue::SLOTS.start))
        .take(4);
    let Some(contents) = queue::Contents::column(&column) else {
        return;
    };
    if queue_change(&mut queued, contents, edits).is_none() {
        return;
    }
    queue::write(&mut data, queued);
    let changed = boost_shelf_changed(&installed, &after);
    stack_upgrades::write_slots(&mut data, after);
    let committed = if changed {
        if !may_move_upgrade(world, event.change.player_uuid, view) {
            return;
        }
        column.resized(data).is_some_and(|edits| {
            let committed = event.commit_external(|| columns::commit(world, &edits));
            if committed {
                for (pos, ..) in edits {
                    super::refresh_contents(world, pos);
                }
            }
            committed
        })
    } else {
        fastnbt::to_bytes(&data)
            .is_ok_and(|bytes| event.commit_block_entity(view.position, &saved, &bytes))
    };
    if committed {
        magnets::changed(world, view.position);
        queue::changed(world, view.position);
        crate::xp_pump::changed(world, view.position);
        crate::upgrade_visual::refresh(world, view.position);
        pages::schedule_refresh(world, view.position);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gauge_visual_state_keeps_legacy_amount_and_exact_layout_slots() -> Result<(), &'static str> {
        let state = gauge_visual_state("minecraft:water", 9250, 6000, 3, true, true)
            .ok_or("ordinary visual marker")?;
        assert_eq!(state.get("plain_fluid"), Some(&Value::Int(1)));
        let typed = gauge_visual_state("minecraft:water", 1000, 8000, 1, false, false)
            .ok_or("typed fallback marker")?;
        assert_eq!(typed.get("plain_fluid"), Some(&Value::Int(0)));
        assert_eq!(state.get("amount"), Some(&Value::Int(9250)));
        assert_eq!(state.get("capacity"), Some(&Value::Int(6000)));
        assert_eq!(state.get("upgrade_2_hidden"), Some(&Value::Int(0)));
        assert_eq!(state.get("upgrade_3_hidden"), Some(&Value::Int(1)));
        assert_eq!(state.get("settings_hidden"), Some(&Value::Int(0)));
        let empty = gauge_visual_state("", 0, 8000, 1, false, true).ok_or("empty visual marker")?;
        assert_eq!(empty.get("settings_hidden"), Some(&Value::Int(1)));
        let original: Compound = fastnbt::from_bytes(
            &gauge_stack("", 0, 8000, None).ok_or("original gauge")?,
        )
        .map_err(|_| "original gauge NBT")?;
        let mut shown: Compound = fastnbt::from_bytes(
            &gauge_stack("", 0, 8000, Some(empty)).ok_or("shown gauge")?,
        )
        .map_err(|_| "shown gauge NBT")?;
        let Some(Value::Compound(components)) = shown.get_mut("components") else {
            return Err("shown components");
        };
        let Some(Value::Compound(custom)) = components.remove("minecraft:custom_data") else {
            return Err("shown custom data");
        };
        assert!(matches!(custom.get("moddedmc:screen_state"), Some(Value::Compound(_))));
        assert_eq!(shown, original);
        assert!(gauge_visual_state("minecraft:water", 0, 8000, 1, false, true).is_none());
        assert!(gauge_visual_state("", 0, 0, 1, false, true).is_none());
        Ok(())
    }

    #[test]
    fn gauge_refuses_stacked_or_component_bearing_buckets() {
        let mut item = decode_stack(&stack("minecraft:water_bucket").unwrap()).unwrap();
        assert!(queue::unmodified_single_stack(&item));
        item.insert("count".into(), Value::Int(2));
        assert!(!queue::unmodified_single_stack(&item));
        item.insert("count".into(), Value::Int(1));
        item.insert("components".into(), Value::Compound(Compound::new()));
        assert!(queue::unmodified_single_stack(&item));
        item.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::new()),
            )])),
        );
        assert!(!queue::unmodified_single_stack(&item));
        let mut empty = decode_stack(&stack(EMPTY_BUCKET).unwrap()).unwrap();
        assert!(queue::unmodified_single_stack(&empty));
        empty.insert("count".into(), Value::Int(2));
        assert!(!queue::unmodified_single_stack(&empty));
    }
}
