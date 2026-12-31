//! Sleeping upgrade crafting and the temporary bed owned by a physical backpack.
use super::*;
use crate::release_factories::{BLOCK_SLEEPING_BAG, SLEEPING_UPGRADE};
#[cfg(test)]
use crate::release_scalar_components::SLEEPING_BAG_COLOR as COLOR;
use crate::release_scalar_components::{read_sleeping_bag_color, write_stack_sleeping_bag_color};

pub(super) const RECIPES: [&str; 2] = [
    "sophisticated-backpacks:sleeping_upgrade",
    "sophisticated-backpacks:dye_sleeping_upgrade",
];
const PREVIEW: (&str, &str) = (
    "sophisticatedbackpacks:sleeping_bag_preview",
    "Sleeping Bag Preview",
);
const DEPLOYMENT: &str = "sophisticatedbackpacks:sleeping_bag_deployment";

pub(super) fn finish(finish: &Finish<'_>) -> Option<Finished> {
    finish_with_dye_component(finish, |raw| {
        HOST.get()?.stacks.component(raw, "minecraft:dye")
    })
}

fn finish_with_dye_component(
    finish: &Finish<'_>,
    dye_component: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> Option<Finished> {
    if item_id(finish.result)?.as_str() != SLEEPING_UPGRADE.0 {
        return None;
    }
    let mut upgrade = None;
    let mut dyes = Vec::new();
    let mut wool = Vec::new();
    let dyeing = finish.recipe == RECIPES[1];
    for raw in finish.grid.iter().copied().filter(|slot| !slot.is_empty()) {
        let id = item_id(raw)?;
        if dyeing {
            if id == SLEEPING_UPGRADE.0 {
                if upgrade.replace(raw).is_some() {
                    return None;
                }
            } else {
                // Only known vanilla DyeItems are admitted; the stack's effective
                // dye component supplies the color and may explicitly be absent.
                dye::dye_rgb(&id)?;
                let component = stack_fields(&dye_component(raw)?)?;
                let Value::String(color) = component.get("value")? else {
                    return None;
                };
                dyes.push(dye::color_rgb(color)?);
            }
        } else if id != "sophisticatedbackpacks:upgrade_base" {
            wool.push(raw);
        }
    }
    let result = if dyeing {
        if dyes.is_empty() {
            return None;
        }
        let raw = upgrade?;
        let data = custom_data(raw).unwrap_or_default();
        if data.contains_key(DEPLOYMENT) {
            return None;
        }
        let base = read_sleeping_bag_color(&data)?.map_or(u32::MAX, |color| color as u32);
        colored(raw, dye::blend(base, u32::MAX, &dyes))?
    } else if let Some(rgb) = matching_color(&wool) {
        colored(finish.result, rgb)?
    } else {
        finish.result.to_vec()
    };
    Some(Finished {
        result,
        remainders: Vec::new(),
    })
}

fn matching_color(wool: &[&[u8]]) -> Option<u32> {
    if wool.len() != 3 {
        return None;
    }
    let host = HOST.get()?;
    let mut matched = None;
    for color in [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "gray",
        "light_gray",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
        "black",
    ] {
        let vanilla = format!("minecraft:{color}_wool");
        let tag = format!("c:dyed/{color}");
        if wool.iter().all(|raw| {
            item_id(raw).as_ref() == Some(&vanilla) || host.stacks.in_tag(raw, &tag) == Some(true)
        }) && matched.replace(dye::color_rgb(color)?).is_some()
        {
            return None;
        }
    }
    matched
}

fn colored(raw: &[u8], rgb: u32) -> Option<Vec<u8>> {
    let mut fields = stack_fields(raw)?;
    fields.insert("count".into(), Value::Int(1));
    write_stack_sleeping_bag_color(&mut fields, (rgb & 0xffffff) as i32)?;
    fastnbt::to_bytes(&fields).ok()
}

use moddedmc_api::{
    Pos,
    block_output::{self, ArchiveEdit, CellEdit},
    containers,
    content::EntitySnapshot,
    multi_entity_cas,
    world_lifecycle::{self, SleepingPlace},
};

pub(super) const TOGGLE: u64 = 7450;
pub(super) const KEY_INTERACTION: u64 = 7451;
const KEY_ENABLED: &str = "sophisticatedbackpacks:sleeping_key_interaction";
const DEFAULT_COLOR: i32 = 7_308_696;
const SHAPE: &[content::ShapeBox] = &[content::ShapeBox {
    min: [0; 3],
    max: [16, 2, 16],
}];
const DIRECTIONS: [HorizontalFacing; 4] = [
    HorizontalFacing::North,
    HorizontalFacing::East,
    HorizontalFacing::South,
    HorizontalFacing::West,
];

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = |_| RegistrationError::InvalidDefinition;
    let content = content::require().map_err(invalid)?;
    world_lifecycle::require_temporary_beds().map_err(invalid)?;
    multi_entity_cas::require_admitted_placement().map_err(invalid)?;
    multi_entity_cas::require_archived_pickup().map_err(invalid)?;
    multi_entity_cas::require_archived_states().map_err(invalid)?;
    block_output::require()
        .map_err(invalid)?
        .require_multi_cell_break()
        .map_err(invalid)?;
    let mut properties = Vec::new();
    for facing in DIRECTIONS {
        for part in ["foot", "head"] {
            for occupied in [false, true] {
                properties.push(format!(
                    "facing={},occupied={occupied},part={part}",
                    facing.property()
                ));
            }
        }
    }
    let states: Vec<_> = properties
        .iter()
        .map(|p| content::State {
            properties: p,
            physical: "minecraft:white_carpet",
            model: "minecraft:block/red_carpet",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: SHAPE,
        })
        .collect();
    content.add_block(
        reg,
        &content::Block {
            id: BLOCK_SLEEPING_BAG.0,
            display_name: BLOCK_SLEEPING_BAG.1,
            entity: BLOCK_SLEEPING_BAG.0,
            item_model: "minecraft:item/red_bed",
            states: &states,
        },
        None,
    )?;
    content.set_block_itemless(reg, BLOCK_SLEEPING_BAG.0, None)?;
    // Presentation-only item: no placed block, recipe, or inventory action uses it.
    // The authorized asset bundle supplies its tint-aware model; without it use
    // the stock white pillow end. 26.3's item/white_bed is an item definition,
    // not a standalone model; its real block/white_bed_head model works here.
    items::require().map_err(invalid)?.add_item(
        reg,
        &Item {
            id: PREVIEW.0,
            display_name: PREVIEW.1,
            carrier: "minecraft:paper",
            model: "minecraft:block/white_bed_head",
        },
    )
}

pub(super) fn is_bed(state: u32) -> bool {
    content::require()
        .ok()
        .and_then(|c| c.describe_state(state))
        .is_some_and(|s| s.split('[').next() == Some(BLOCK_SLEEPING_BAG.0))
}

pub(super) fn upgrade(slot: &Stack) -> bool {
    slot.as_deref().and_then(item_id).as_deref() == Some(SLEEPING_UPGRADE.0)
}

// The released Sleeping attachment itself cannot be disabled. Its distinct
// Inventory Interaction opt-in is false when absent and accepts only a byte
// boolean in the actual installed upgrade's lossless custom-data carrier.
pub(super) fn key_interaction(raw: &[u8]) -> Option<bool> {
    if single_item_id(raw).as_deref() != Some(SLEEPING_UPGRADE.0) {
        return None;
    }
    match tank::field(raw, KEY_ENABLED)? {
        None | Some(Value::Byte(0)) => Some(false),
        Some(Value::Byte(1)) => Some(true),
        Some(_) => None,
    }
}

fn key_upgrade(bag: &Bag) -> Option<(usize, &[u8])> {
    let mut matches = bag
        .upgrades
        .iter()
        .enumerate()
        .filter(|(_, raw)| upgrade(raw));
    let (index, raw) = matches.next()?;
    matches.next().is_none().then_some((index, raw.as_deref()?))
}

fn key_enabled(bag: &Bag) -> bool {
    key_upgrade(bag).and_then(|(_, raw)| key_interaction(raw)) == Some(true)
}

pub(super) fn key_icon(enabled: bool) -> Stack {
    linked::control_icon(
        if enabled {
            "minecraft:lime_dye"
        } else {
            "minecraft:gray_dye"
        },
        if enabled {
            "Sleeping Bag key interaction: enabled"
        } else {
            "Sleeping Bag key interaction: disabled"
        },
    )
}

pub(super) fn unchanged(before: &[Stack], after: &[Stack]) -> bool {
    before
        .iter()
        .zip(after)
        .all(|(old, new)| !upgrade(old) || same_stack(old, new))
}

fn color(bag: &Bag) -> Option<i32> {
    let raw = bag.upgrades.iter().find(|s| upgrade(s))?.as_deref()?;
    match read_sleeping_bag_color(&custom_data(raw).unwrap_or_default())? {
        Some(rgb) => Some(rgb & 0xffffff),
        None => Some(DEFAULT_COLOR),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Deployment {
    serial: u64,
    adjacent: HorizontalFacing,
    outward: HorizontalFacing,
}

fn offset(pos: Pos, direction: HorizontalFacing) -> Pos {
    match direction {
        HorizontalFacing::North => Pos {
            z: pos.z - 1,
            ..pos
        },
        HorizontalFacing::East => Pos {
            x: pos.x + 1,
            ..pos
        },
        HorizontalFacing::South => Pos {
            z: pos.z + 1,
            ..pos
        },
        HorizontalFacing::West => Pos {
            x: pos.x - 1,
            ..pos
        },
    }
}

fn opposite(direction: HorizontalFacing) -> HorizontalFacing {
    match direction {
        HorizontalFacing::North => HorizontalFacing::South,
        HorizontalFacing::East => HorizontalFacing::West,
        HorizontalFacing::South => HorizontalFacing::North,
        HorizontalFacing::West => HorizontalFacing::East,
    }
}

pub(super) fn valid(store: &Store) -> bool {
    store.sleeping.iter().all(|(&id, bed)| {
        bed.serial != 0
            && bed.serial <= store.transfer_revision
            && bed.adjacent != opposite(bed.outward)
            && store.canonical(id) == id
            && store
                .placed
                .get(&id)
                .is_some_and(|p| p.position.iter().all(|v| v.unsigned_abs() <= 30_000_000))
            && store.bags.get(&id).and_then(color).is_some()
    })
}

impl Deployment {
    fn positions(self, origin: Pos) -> [Pos; 2] {
        let head = offset(origin, self.adjacent);
        [head, offset(head, self.outward)]
    }

    fn state(self, part: usize, occupied: bool) -> Option<u32> {
        let facing = opposite(self.outward).property();
        let part = ["head", "foot"][part];
        content::require().ok()?.state(&format!(
            "{}[facing={facing},occupied={occupied},part={part}]",
            BLOCK_SLEEPING_BAG.0
        ))
    }

    fn fields(self, id: u64, pos: Pos, color: i32) -> HashMap<String, Value> {
        HashMap::from([
            ("id".into(), Value::String(BLOCK_SLEEPING_BAG.0.into())),
            ("x".into(), Value::Int(pos.x)),
            ("y".into(), Value::Int(pos.y)),
            ("z".into(), Value::Int(pos.z)),
            ("backpack".into(), Value::Long(id as i64)),
            ("deployment".into(), Value::Long(self.serial as i64)),
            ("color".into(), Value::Int(color)),
        ])
    }
}

fn origin(world: World<'_>, store: &Store, id: u64) -> Option<Pos> {
    let placed = store.placed.get(&id)?;
    let [x, y, z] = placed.position;
    (world.dimension_id()? == placed.dimension).then_some(Pos { x, y, z })
}

fn layouts(origin: Pos, preferred: HorizontalFacing, serial: u64) -> Vec<Deployment> {
    let mut directions = DIRECTIONS;
    directions.sort_by_key(|&d| d != preferred);
    let mut result = Vec::new();
    for adjacent in directions {
        for outward in directions {
            let bed = Deployment {
                adjacent,
                outward,
                serial,
            };
            if bed.positions(origin)[1] != origin {
                result.push(bed);
            }
        }
    }
    result
}

fn supported(world: World<'_>, p: Pos) -> bool {
    world.face_sturdy(Pos { y: p.y - 1, ..p }, 1)
}

fn accessible(world: World<'_>, player: Entity<'_>, at: Pos) -> bool {
    containers::require().is_ok_and(|c| c.player_may_access(world, player, at))
}

fn target(world: World<'_>, player: Entity<'_>, pos: Pos) -> Option<u32> {
    let state = world.block_state(pos)?;
    (placed_transfer::replaceable_cell(world, pos)
        && supported(world, pos)
        && world.fluid_id(pos).as_deref() == Some("minecraft:empty")
        && accessible(world, player, pos))
    .then_some(state)
}

struct Carried {
    id: u64,
    state: u32,
    origins: Vec<Pos>,
    inventory: Vec<Vec<u8>>,
}

struct InventorySource {
    slot: usize,
    tier: u8,
    hit: Option<moddedmc_api::abi::OutlineHit>,
}

enum Site {
    Carried(InventorySource),
    Placed(Pos),
}

struct Camp {
    id: u64,
    site: Site,
    menu: Option<Context>,
}

fn plan_carried(
    world: World<'_>,
    actor: Entity<'_>,
    camp: &Camp,
    source: &InventorySource,
    store: &mut Store,
    snapshot: &player_transactions::InventorySnapshot,
    facing: HorizontalFacing,
) -> Option<Carried> {
    let creative = HOST.get()?.mobs.game_mode(actor)? == 1;
    let id = camp.id;
    let InventorySource { slot, tier, hit } = *source;
    if single_bag(snapshot.slots.get(slot)?)? != (id, tier)
        || (creative && store.group_view(id, tier).is_some())
    {
        return None;
    }
    let Some(hit) = hit.or_else(|| {
        let range = actor.attribute_value("minecraft:block_interaction_range")?;
        placed_transfer::aimed_block(world, actor, range).map(|(_, hit)| hit)
    }) else {
        actor
            .as_player()?
            .action_bar("Look at the ground to deploy the sleeping bag.");
        return None;
    };
    let first = if placed_transfer::replaceable_cell(world, hit.block) {
        hit.block
    } else {
        placed_transfer::adjacent(hit.block, hit.face)?
    };
    let state = content::require()
        .ok()?
        .state(&placed_transfer::state_selector(tier, facing, false)?)?;
    let origins: Vec<_> = std::iter::once(first)
        .chain(DIRECTIONS.map(|d| offset(first, d)))
        .filter(|&pos| {
            target(world, actor, pos).is_some()
                && world.can_survive(pos, state) == Some(true)
                && placed_transfer::clear_placement(actor, pos)
        })
        .collect();
    let Some(&pos) = origins.first() else {
        actor
            .as_player()?
            .action_bar("No space to deploy the sleeping bag.");
        return None;
    };
    let placed = PlacedCarrier {
        dimension: world.dimension_id()?.into(),
        position: [pos.x, pos.y, pos.z],
        facing,
        waterlogged: false,
        stack: snapshot.slots[slot].clone(),
        pickup_return: if creative {
            None
        } else {
            Some(PickupReturn {
                owner: Owner::capture(actor)?.uuid,
                slot: u8::try_from(slot).ok()?,
            })
        },
    };
    let (id, inventory) =
        store.plan_placement_mode(placed, &snapshot.slots, slot, &snapshot.cursor, creative)?;
    Some(Carried {
        id,
        state,
        origins,
        inventory,
    })
}

fn clear_above(world: World<'_>, pos: Pos, air: u32) -> bool {
    [1, 2].into_iter().all(|h| {
        world.block_state(Pos {
            y: pos.y + h,
            ..pos
        }) == Some(air)
    })
}

// A carried bag is debited in the placement decision. When the bed itself
// lacks headroom, require a loaded standing site outside all three cells.
fn has_exit(world: World<'_>, origin: Pos, head: Pos, foot: Pos, air: u32) -> bool {
    if clear_above(world, head, air) || clear_above(world, foot, air) {
        return true;
    }
    [head, foot].into_iter().any(|part| {
        DIRECTIONS.into_iter().any(|dir| {
            let pos = offset(part, dir);
            ![origin, head, foot].contains(&pos)
                && matches!(world.safe_landing_near_loaded(pos.x, pos.z, pos.y),
                content::SafeLanding::StandingAt(y) if y == pos.y)
        })
    })
}

pub(super) fn toggle(world: World<'_>, actor: Entity<'_>, ctx: Context) -> Option<bool> {
    let player = actor.as_player()?;
    let host = HOST.get()?;
    if ctx.page != UPGRADES
        || ctx.parent.is_some()
        || !ctx.owner.matches(actor)
        || !controls_active(ctx)
        || !authorized_context(world, actor, ctx)
        || !actor.may_build()
        || ctx
            .placed
            .is_some_and(|cell| !accessible(world, actor, cell.pos()))
        || !host.cursor.get(&player, *KIND.get()?, ctx.menu)?.is_empty()
    {
        return None;
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    if !store.live_context(world, ctx)
        || !controls_active(ctx)
        || store.canonical(ctx.bag) != ctx.bag
    {
        return None;
    }
    if store.sleeping.contains_key(&ctx.bag) {
        ctx.placed?;
        pack(world, &mut store, &before, ctx.bag, Some(actor))?;
        return Some(true);
    }
    let snapshot = host.transfers.snapshot(actor)?;
    let site = if let Some(cell) = ctx.placed {
        Site::Placed(cell.pos())
    } else {
        let tier = ctx.carrier_tier();
        let slot = snapshot
            .slots
            .iter()
            .position(|raw| single_bag(raw) == Some((ctx.bag, tier)))?;
        Site::Carried(InventorySource {
            slot,
            tier,
            hit: None,
        })
    };
    deploy(
        world,
        actor,
        Camp {
            id: ctx.bag,
            site,
            menu: Some(ctx),
        },
        before,
        store,
        &snapshot,
    )
}

// The separate key preference edits only the installed wrapper. Keep this
// fixed-layout Upgrades view and its actual cursor, rather than closing or
// remapping the screen. This runs on the deferred action tick, outside the
// original native click callback.
pub(super) fn toggle_key_menu(world: World<'_>, actor: Entity<'_>, ctx: Context) -> Option<bool> {
    let player = actor.as_player()?;
    let host = HOST.get()?;
    let kind = *KIND.get()?;
    let key = *KEY.get()?;
    if ctx.page != UPGRADES
        || ctx.parent.is_some()
        || ctx.guest_holder.is_some()
        || ctx.infinity != 0
        || !ctx.owner.matches(actor)
        || !actor.may_build()
        || !authorized_context(world, actor, ctx)
        || ctx
            .placed
            .is_some_and(|cell| !accessible(world, actor, cell.pos()))
    {
        return None;
    }
    host.cursor.get(&player, kind, ctx.menu)?;
    let (store, saved_before, old_projection, projection, snapshot, enabled) = {
        let _lock = STORE_LOCK.try_lock().ok()?;
        let saved_before = host.saved.read(&world, key)?;
        let mut store = Store::decode(&saved_before)?;
        if !store.live_context(world, ctx) || store.canonical(ctx.bag) != ctx.bag {
            return None;
        }
        let bag = store.bags.get(&ctx.bag)?;
        if bag.infinity() != 0 || bag.upgrades.len() != ctx.slots {
            return None;
        }
        let (slot, raw) = key_upgrade(bag)?;
        let was_enabled = key_interaction(raw)?;
        let enabled = !was_enabled;
        let after = tank::set_field(raw, KEY_ENABLED, Value::Byte(i8::from(enabled)))?;
        let control = usize::from(MAX_UPGRADES) * 3 + slot;
        let views = ACTIVE.lock().ok()?;
        let view = views
            .get(&ctx.root().0)
            .filter(|view| view.context == ctx && !view.pending_upgrade_redraw)?;
        let old_projection = view.projection.clone();
        if old_projection.len() != SLOTS
            || !old_projection[..ctx.slots]
                .iter()
                .zip(&bag.upgrades)
                .all(|(a, b)| same_stack(a, b))
            || !same_stack(old_projection.get(control)?, &Some(key_icon(was_enabled)?))
        {
            return None;
        }
        let mut projection = old_projection.clone();
        projection[slot] = Some(after.clone());
        projection[control] = Some(key_icon(enabled)?);
        let bag = store.bags.get_mut(&ctx.bag)?;
        bag.upgrades[slot] = Some(after);
        let snapshot = bag.clone();
        (
            store,
            saved_before,
            old_projection,
            projection,
            snapshot,
            enabled,
        )
    };
    let mut access = vec![
        Access {
            take: false,
            insert: false,
        };
        SLOTS
    ];
    access[..ctx.slots].fill(Access {
        take: true,
        insert: true,
    });
    let mut limits = vec![0; SLOTS];
    limits[..ctx.slots].fill(1);
    let applied = host.menus.mutate_wide_recovery(
        world,
        kind,
        ctx.menu,
        &access,
        &old_projection,
        &projection,
        &limits,
        || {
            let Ok(_lock) = STORE_LOCK.try_lock() else {
                return false;
            };
            if host.saved.read(&world, key).as_deref() != Some(saved_before.as_slice())
                || !store.live_context(world, ctx)
            {
                return false;
            }
            let Ok(mut views) = ACTIVE.lock() else {
                return false;
            };
            let Some(view) = views
                .get_mut(&ctx.root().0)
                .filter(|view| view.context == ctx && !view.pending_upgrade_redraw)
            else {
                return false;
            };
            if view.projection.len() != old_projection.len()
                || !view
                    .projection
                    .iter()
                    .zip(&old_projection)
                    .all(|(a, b)| same_stack(a, b))
                || !write(world, &store)
            {
                return false;
            }
            view.bag = Some(snapshot);
            view.projection.clone_from(&projection);
            true
        },
    );
    if applied {
        player.action_bar(if enabled {
            "Sleeping Bag key interaction enabled"
        } else {
            "Sleeping Bag key interaction disabled"
        });
    }
    Some(applied)
}

// The upgrade UI and the in-world Inventory Interaction key must pay the same
// carrier and publish the same three cells, not simulate a menu click.
fn deploy(
    world: World<'_>,
    actor: Entity<'_>,
    camp: Camp,
    mut before: Vec<u8>,
    mut store: Store,
    snapshot: &player_transactions::InventorySnapshot,
) -> Option<bool> {
    if !snapshot.cursor.is_empty() {
        return None;
    }
    let player = actor.as_player()?;
    let key = *KEY.get()?;
    let rgb = color(store.bags.get(&camp.id)?)?;
    let facing = placed_transfer::placement_facing(actor.view()?.yaw);
    let carried = match &camp.site {
        Site::Carried(source) => Some(plan_carried(
            world, actor, &camp, source, &mut store, snapshot, facing,
        )?),
        Site::Placed(_) => None,
    };
    let id = carried.as_ref().map_or(camp.id, |plan| plan.id);
    let slots = if let Some(plan) = &carried {
        placed_transfer::inventory_edits(snapshot, &plan.inventory)
    } else {
        let held = snapshot.slots.get(usize::from(snapshot.selected))?;
        vec![SlotEdit {
            slot: u32::from(snapshot.selected),
            expected: held,
            replacement: held,
        }]
    };
    let preferred = opposite(facing);
    let air = content::require().ok()?.state("minecraft:air")?;
    store.transfer_revision = store.transfer_revision.checked_add(1)?;
    let origins = match (&camp.site, &carried) {
        (_, Some(plan)) => plan.origins.as_slice(),
        (Site::Placed(pos), None) => std::slice::from_ref(pos),
        (Site::Carried(_), None) => return None,
    };
    let mut candidates: Vec<_> = origins
        .iter()
        .flat_map(|&pos| {
            layouts(pos, preferred, store.transfer_revision)
                .into_iter()
                .map(move |bed| (pos, bed))
        })
        .collect();
    // Preserve position and direction order within each headroom pass.
    candidates.sort_by_cached_key(|(pos, bed)| {
        !bed.positions(*pos)
            .into_iter()
            .all(|p| clear_above(world, p, air))
    });
    for (pos, bed) in candidates {
        let [head, foot] = bed.positions(pos);
        let (Some(head_old), Some(foot_old)) =
            (target(world, actor, head), target(world, actor, foot))
        else {
            continue;
        };
        let head_state = bed.state(0, false)?;
        let foot_state = bed.state(1, false)?;
        let head_data = fastnbt::to_bytes(&bed.fields(id, head, rgb)).ok()?;
        let foot_data = fastnbt::to_bytes(&bed.fields(id, foot, rgb)).ok()?;
        let mut cells = vec![
            CellEdit {
                position: head,
                state: head_old,
                incarnation: 0,
                expected: None,
                replacement_state: head_state,
                replacement: Some(&head_data),
            },
            CellEdit {
                position: foot,
                state: foot_old,
                incarnation: 0,
                expected: None,
                replacement_state: foot_state,
                replacement: Some(&foot_data),
            },
        ];
        let carrier_data;
        if let Some(plan) = &carried {
            let Some(old) = target(world, actor, pos) else {
                continue;
            };
            if !has_exit(world, pos, head, foot, air) {
                continue;
            }
            let placed = store.placed.get_mut(&id)?;
            placed.position = [pos.x, pos.y, pos.z];
            carrier_data = fastnbt::to_bytes(&placed_transfer::entity_fields(placed)).ok()?;
            if !store.placements_valid() {
                continue;
            }
            cells.push(CellEdit {
                position: pos,
                state: old,
                incarnation: 0,
                expected: None,
                replacement_state: plan.state,
                replacement: Some(&carrier_data),
            });
        }
        store.sleeping.insert(id, bed);
        let after = store.encode()?;
        let archive = ArchiveEdit {
            key,
            expected: Some(&before),
            replacement: &after,
        };
        if !multi_entity_cas::require_admitted_placement().ok()?.place(
            world,
            actor,
            &slots,
            &cells,
            Some(archive),
            (1 << cells.len()) - 1,
        ) {
            continue;
        }
        let place = SleepingPlace {
            head,
            foot,
            head_state,
            foot_state,
        };
        let safe = world_lifecycle::require_temporary_beds()
            .ok()?
            .safe(&player, place);
        if carried.is_some() {
            if !safe {
                // Sleep checks require real bed states. Reverse the complete
                // decision before trying another layout, including creative copies.
                let mut parts = halves(world, &store, id)?;
                let placed = store.placed.get(&id)?;
                let (_, tier) = single_bag(&placed.stack)?;
                let carrier = placed_transfer::live_carrier_snapshot(
                    world,
                    &store,
                    id,
                    tier,
                    placed.position,
                )?;
                parts.push((pos, carrier));
                let reverse = slots
                    .iter()
                    .map(|edit| SlotEdit {
                        slot: edit.slot,
                        expected: edit.replacement,
                        replacement: edit.expected,
                    })
                    .collect::<Vec<_>>();
                if parts.len() == 3
                    && unoccupied(world, &store, id)?
                    && multi_entity_cas::require_archived_pickup().ok()?.remove(
                        world,
                        actor,
                        &reverse,
                        &removals(&parts)?,
                        ArchiveEdit {
                            key,
                            expected: Some(&after),
                            replacement: &before,
                        },
                    )
                {
                    continue;
                }
                // A conflicting change leaves the carrier in the world.
                // Never replay its inventory debit against another candidate.
                player.action_bar("Sleeping area changed. Pick up the backpack and try again.");
            }
            if let Some(ctx) = camp.menu
                && let Ok(mut views) = ACTIVE.lock()
                && views.get(&ctx.bag).is_some_and(|view| view.context == ctx)
            {
                views.remove(&ctx.bag);
            }
            return Some(safe);
        }
        if safe {
            return Some(true);
        }
        pack(world, &mut store, &after, id, None)?;
        before = store.encode()?;
    }
    player.action_bar("No space to deploy the sleeping bag.");
    Some(false)
}

pub(super) type Half = (Pos, EntitySnapshot);

// Unloaded cells defer teardown. Replacements, even same-state ones belonging to
// another deployment, must never be removed with the old sleeping bag.
fn halves(world: World<'_>, store: &Store, id: u64) -> Option<Vec<Half>> {
    let bed = *store.sleeping.get(&id)?;
    let rgb = color(store.bags.get(&id)?)?;
    let mut result = Vec::new();
    for (index, p) in bed
        .positions(origin(world, store, id)?)
        .into_iter()
        .enumerate()
    {
        let state = world.block_state(p)?;
        if state != bed.state(index, false)? && state != bed.state(index, true)? {
            continue;
        }
        let current = world.entity_snapshot(p)?;
        if current.state == state
            && current.incarnation != 0
            && fastnbt::from_bytes::<HashMap<String, Value>>(&current.nbt).ok()?
                == bed.fields(id, p, rgb)
        {
            result.push((p, current));
        }
    }
    Some(result)
}

fn owner(world: World<'_>, store: &Store, pos: Pos) -> Option<u64> {
    store.sleeping.iter().find_map(|(&id, bed)| {
        bed.positions(origin(world, store, id)?)
            .contains(&pos)
            .then_some(id)
    })
}

fn live(world: World<'_>, store: &Store, id: u64, parts: &[Half]) -> Option<SleepingPlace> {
    let [(head, h), (foot, f)] = parts else {
        return None;
    };
    let placed = store.placed.get(&id)?;
    let (_, tier) = single_bag(&placed.stack)?;
    placed_transfer::live_carrier_snapshot(world, store, id, tier, placed.position)?;
    (supported(world, *head) && supported(world, *foot)).then_some(SleepingPlace {
        head: *head,
        foot: *foot,
        head_state: h.state,
        foot_state: f.state,
    })
}

// Sleep remains authoritative. A contended claim is retried by reconciliation,
// never by publishing one half at a time.
fn mark_occupied(
    world: World<'_>,
    id: u64,
    bed: Deployment,
    parts: &[Half],
    occupied: bool,
) -> Option<()> {
    let mut cells = Vec::new();
    for (index, (pos, part)) in parts.iter().enumerate() {
        let state = bed.state(index, occupied)?;
        if state != part.state {
            cells.push(CellEdit {
                position: *pos,
                state: part.state,
                incarnation: part.incarnation,
                expected: Some(&part.nbt),
                replacement_state: state,
                replacement: None,
            });
        }
    }
    if cells.is_empty() {
        return Some(());
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    let key = *KEY.get()?;
    let before = HOST.get()?.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    if store.sleeping.get(&id) != Some(&bed) {
        return None;
    }
    store.transfer_revision = store.transfer_revision.checked_add(1)?;
    let after = store.encode()?;
    multi_entity_cas::require_archived_states()
        .ok()?
        .compare(
            world,
            &cells,
            ArchiveEdit {
                key,
                expected: Some(&before),
                replacement: &after,
            },
        )
        .then_some(())
}

pub(super) fn use_bed(
    event: &interaction::UseBlock<'_>,
    actor: Entity<'_>,
) -> interaction::BlockUseResult {
    use interaction::BlockUseResult;
    if event.with_item && event.stack.count() != 0 {
        return BlockUseResult::Pass;
    }
    let check = || {
        let world = event.world;
        let player = actor.as_player()?;
        let store = read_shared(world)?;
        let id = owner(world, &store, event.position)?;
        let parts = halves(world, &store, id)?;
        let place = live(world, &store, id, &parts)?;
        if !parts
            .iter()
            .any(|(p, part)| *p == event.position && part.state == event.state)
            || !accessible(world, actor, event.position)
        {
            return None;
        }
        let beds = world_lifecycle::require_temporary_beds().ok()?;
        if beds.occupied(world, place.head) {
            player.action_bar("This sleeping bag is occupied.");
        } else if beds.start(&player, place) {
            let _ = mark_occupied(world, id, store.sleeping[&id], &parts, true);
        }
        Some(())
    };
    if check().is_some() {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

pub(super) fn removals(parts: &[Half]) -> Option<Vec<CellEdit<'_>>> {
    let air = content::require().ok()?.state("minecraft:air")?;
    Some(
        parts
            .iter()
            .map(|(p, part)| CellEdit {
                position: *p,
                state: part.state,
                incarnation: part.incarnation,
                expected: Some(&part.nbt),
                replacement_state: air,
                replacement: None,
            })
            .collect(),
    )
}

fn unoccupied(world: World<'_>, store: &Store, id: u64) -> Option<bool> {
    let [head, _] = store
        .sleeping
        .get(&id)?
        .positions(origin(world, store, id)?);
    Some(
        !world_lifecycle::require_temporary_beds()
            .ok()?
            .occupied(world, head),
    )
}

pub(super) fn remove_with_carrier(
    world: World<'_>,
    store: &mut Store,
    pos: Pos,
) -> Option<Vec<Half>> {
    let Some(id) = store
        .sleeping
        .keys()
        .copied()
        .find(|&id| origin(world, store, id) == Some(pos))
    else {
        return Some(Vec::new());
    };
    if !unoccupied(world, store, id)? {
        return None;
    }
    let parts = halves(world, store, id)?;
    store.sleeping.remove(&id);
    Some(parts)
}

/// Roll a deployed sleeping bag from the inventory-interaction key without
/// picking up its backpack or opening a menu.
pub(super) fn key_roll(world: World<'_>, actor: Entity<'_>) -> Option<()> {
    actor.as_player()?;
    if !actor.may_build() {
        return None;
    }
    let range = actor.attribute_value("minecraft:block_interaction_range")?;
    let (_, hit) = placed_transfer::aimed_block(world, actor, range)?;
    let _lock = STORE_LOCK.try_lock().ok()?;
    let before = HOST.get()?.transfers.read(world, *KEY.get()?)??;
    let mut store = Store::decode(&before)?;
    // The released key also accepts the matching physical backpack cell.
    let id = owner(world, &store, hit.block).or_else(|| {
        store
            .sleeping
            .keys()
            .copied()
            .find(|&id| origin(world, &store, id) == Some(hit.block))
    })?;
    if !store.bags.get(&id).is_some_and(key_enabled) {
        return None;
    }
    let carrier = origin(world, &store, id)?;
    let parts = halves(world, &store, id)?;
    live(world, &store, id, &parts)?;
    if !placed_transfer::within_reach(actor, carrier)
        || !accessible(world, actor, carrier)
        || (hit.block != carrier && !parts.iter().any(|(pos, _)| *pos == hit.block))
    {
        return None;
    }
    pack(world, &mut store, &before, id, Some(actor))
}

// Released base Block and GrassBlock registrations come from constructors,
// not resource names or geometry. Keep the explicit terrain override,
// while importing passive classes from the exact supported mod releases.
fn simple_terrain(world: World<'_>, actor: Entity<'_>, pos: Pos) -> Option<()> {
    let id = storage_config::interaction_block(world.block_state(pos)?)?;
    let containers = containers::require().ok()?;
    let tags = HOST.get()?.tags;
    let passive = tags.contains("block", "sophisticatedbackpacks:sleeping_terrain", &id)
        || tags.contains("block", "sophisticatedbackpacks:released_camp_terrain", &id);
    (passive
        && accessible(world, actor, pos)
        && world.entity_snapshot(pos).is_none()
        && !(0..=containers::NO_FACE).any(|face| containers.has_handler(world, pos, face)))
    .then_some(())
}

pub(super) fn key_deploy(world: World<'_>, actor: Entity<'_>) -> Option<()> {
    actor.as_player()?;
    if !actor.may_build() {
        return None;
    }
    let range = actor.attribute_value("minecraft:block_interaction_range")?;
    let (from, hit) = placed_transfer::aimed_block(world, actor, range)?;
    if world
        .raycast(from, hit.location.0, Some(actor.id()))?
        .1
        .is_some()
    {
        return None;
    }
    simple_terrain(world, actor, hit.block)?;
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let snapshot = host.transfers.snapshot(actor)?;
    if !snapshot.cursor.is_empty() {
        return None;
    }
    let has_camp = |store: &Store, id, tier| {
        store.canonical(id) == id
            && store.root_lockout(id, tier).is_none()
            && !store.sleeping.contains_key(&id)
            && store
                .bags
                .get(&id)
                .is_some_and(|bag| key_enabled(bag) && color(bag).is_some())
    };
    let view = read_shared(world)?;
    let bag = worn::find(
        world,
        actor,
        |slot| {
            snapshot
                .slots
                .get(slot as usize)
                .cloned()
                .filter(|raw| !raw.is_empty())
        },
        |_| true,
    )?;
    let (worn::Location::Inventory(slot), Identity::Existing(id)) = (bag.location, bag.identity)
    else {
        // The placement decision pays one ordinary inventory slot. An
        // accessory must not be replaced or ignored as if it were that slot.
        return None;
    };
    // The released Inventory Interaction payload chooses the first physical
    // carried backpack, not the first later bag that happens to opt in.
    if !has_camp(&view, id, bag.tier)
        || !closed_root(host, world, actor, id)?
        || !has_unique_loaded_carrier(world, actor, id, bag.tier)
    {
        return None;
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    let before = host.transfers.read(world, key)??;
    let store = Store::decode(&before)?;
    if !has_camp(&store, id, bag.tier) {
        return None;
    }
    simple_terrain(world, actor, hit.block)?;
    deploy(
        world,
        actor,
        Camp {
            id,
            site: Site::Carried(InventorySource {
                slot: slot as usize,
                tier: bag.tier,
                hit: Some(hit),
            }),
            menu: None,
        },
        before,
        store,
        &snapshot,
    )?
    .then_some(())
}

pub(super) fn pack(
    world: World<'_>,
    store: &mut Store,
    before: &[u8],
    id: u64,
    actor: Option<Entity<'_>>,
) -> Option<()> {
    let parts = halves(world, store, id)?;
    if !unoccupied(world, store, id)? {
        if let Some(player) = actor.and_then(|a| a.as_player()) {
            player.action_bar("This sleeping bag is occupied.");
        }
        return None;
    }
    if let Some(actor) = actor
        && parts.iter().any(|(pos, _)| !accessible(world, actor, *pos))
    {
        return None;
    }
    store.sleeping.remove(&id)?;
    if parts.is_empty() {
        return write(world, store).then_some(());
    }
    let after = store.encode()?;
    let archive = ArchiveEdit {
        key: *KEY.get()?,
        expected: Some(before),
        replacement: &after,
    };
    block_output::require()
        .ok()?
        .break_cells(world, &removals(&parts)?, 0, &[], Some(archive))
        .then_some(())
}

pub(super) fn break_bed(
    world: World<'_>,
    store: &mut Store,
    before: &[u8],
    pos: Pos,
    state: u32,
    observed: &EntitySnapshot,
) -> Option<bool> {
    let id = owner(world, store, pos)?;
    if state != observed.state
        || !halves(world, store, id)?
            .iter()
            .any(|(p, h)| *p == pos && h.incarnation == observed.incarnation && h.state == state)
    {
        return None;
    }
    pack(world, store, before, id, None)?;
    Some(true)
}

pub(super) fn reconcile(world: World<'_>) {
    let (Some(store), Ok(beds)) = (
        read_shared(world),
        world_lifecycle::require_temporary_beds(),
    ) else {
        return;
    };
    for (&id, &bed) in &store.sleeping {
        let Some(pos) = origin(world, &store, id) else {
            continue;
        };
        let Some(parts) = halves(world, &store, id) else {
            continue;
        };
        let [head, _] = bed.positions(pos);
        let occupied = beds.occupied(world, head);
        if world.block_state(pos).is_none() {
            continue;
        }
        if live(world, &store, id, &parts).is_some() {
            let _ = mark_occupied(world, id, bed, &parts, occupied);
            continue;
        }
        if occupied {
            beds.wake(world, head);
        }
        // Waking can run listeners. Revalidate identity after acquiring the archive.
        let Ok(_lock) = STORE_LOCK.try_lock() else {
            continue;
        };
        if let (Some(host), Some(&key)) = (HOST.get(), KEY.get())
            && let Some(Some(before)) = host.transfers.read(world, key)
            && let Some(mut fresh) = Store::decode(&before)
            && fresh.sleeping.get(&id) == Some(&bed)
        {
            let _ = pack(world, &mut fresh, &before, id, None);
        }
    }
}

#[cfg(test)]
#[test]
fn stock_sleeping_preview_assets_use_vanilla_tint_without_release_art() {
    let descriptor: serde_json::Value = serde_json::from_str(include_str!(concat!(
        "../resources/assets/sophisticatedbackpacks/",
        "moddedmc/item_definitions/sleeping_bag_preview.json",
    )))
    .unwrap();
    assert_eq!(
        descriptor,
        serde_json::json!({
            "model": {
                "type": "minecraft:model",
                "model": "sophisticatedbackpacks:item/sleeping_bag_stock_preview",
                "tints": [{
                    "type": "minecraft:custom_model_data",
                    "index": 0,
                    "default": 0xff6f8598u32 as i32,
                }],
            },
        })
    );
    let geometry: serde_json::Value = serde_json::from_str(include_str!(concat!(
        "../resources/assets/sophisticatedbackpacks/",
        "models/item/sleeping_bag_stock_preview.json",
    )))
    .unwrap();
    assert_eq!(
        geometry["textures"],
        serde_json::json!({
            "cloth": "minecraft:block/white_wool",
            "strap": "minecraft:block/brown_wool",
            "lining": "minecraft:block/light_gray_wool",
            "particle": "#cloth",
        })
    );
    let mut seen = std::collections::HashSet::new();
    for element in geometry["elements"].as_array().unwrap() {
        for face in element["faces"].as_object().unwrap().values() {
            let texture = face["texture"].as_str().unwrap();
            seen.insert(texture);
            match texture {
                "#cloth" => assert_eq!(face["tintindex"].as_u64(), Some(0)),
                "#strap" | "#lining" => assert!(face.get("tintindex").is_none()),
                _ => panic!("unexpected stock sleeping bag face texture: {texture}"),
            }
        }
    }
    assert_eq!(
        seen,
        std::collections::HashSet::from(["#cloth", "#strap", "#lining"])
    );
}

#[cfg(test)]
mod dye_component_tests {
    use super::*;

    fn saved(id: &str, count: i32, components: HashMap<String, Value>) -> Vec<u8> {
        let mut data = HashMap::from([
            ("id".to_string(), Value::String(id.to_owned())),
            ("count".to_string(), Value::Int(count)),
        ]);
        if !components.is_empty() {
            data.insert("components".to_string(), Value::Compound(components));
        }
        fastnbt::to_bytes(&data).unwrap()
    }

    #[test]
    fn sleeping_key_preference_defaults_off_and_keeps_the_exact_upgrade() {
        let raw = saved(
            SLEEPING_UPGRADE.0,
            1,
            HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([("kept_marker".into(), Value::Int(17))])),
            )]),
        );
        assert_eq!(key_interaction(&raw), Some(false));
        let enabled = tank::set_field(&raw, KEY_ENABLED, Value::Byte(1)).unwrap();
        assert_eq!(key_interaction(&enabled), Some(true));
        let disabled = tank::set_field(&enabled, KEY_ENABLED, Value::Byte(0)).unwrap();
        assert_eq!(key_interaction(&disabled), Some(false));
        assert_eq!(
            single_item_id(&disabled).as_deref(),
            Some(SLEEPING_UPGRADE.0)
        );
        assert_eq!(
            custom_data(&disabled).unwrap().get("kept_marker"),
            Some(&Value::Int(17))
        );
        for malformed in [Value::Byte(2), Value::Int(1), Value::String("true".into())] {
            let invalid = tank::set_field(&raw, KEY_ENABLED, malformed).unwrap();
            assert_eq!(key_interaction(&invalid), None);
        }
        assert_eq!(
            key_interaction(&saved(SLEEPING_UPGRADE.0, 2, HashMap::new())),
            None
        );
        assert_eq!(
            key_interaction(&saved("minecraft:stick", 1, HashMap::new())),
            None
        );
    }

    fn dye_result(id: &str, patch: Option<(&str, Value)>) -> Option<Finished> {
        let dye = saved(
            id,
            1,
            patch
                .into_iter()
                .map(|(key, component)| (key.to_string(), component))
                .collect(),
        );
        let upgrade = saved(
            SLEEPING_UPGRADE.0,
            2,
            HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([("kept_marker".into(), Value::Int(17))])),
            )]),
        );
        let plain = saved(SLEEPING_UPGRADE.0, 1, HashMap::new());
        let finish = Finish {
            recipe: RECIPES[1],
            grid: vec![&upgrade, &dye],
            result: &plain,
        };
        let result = finish_with_dye_component(&finish, fixture_effective_dye);
        assert_eq!(stack_count(&upgrade), Some(2));
        assert!(!custom_data(&upgrade).unwrap().contains_key(COLOR));
        result
    }

    fn fixture_effective_dye(raw: &[u8]) -> Option<Vec<u8>> {
        let fields = stack_fields(raw)?;
        let patch = match fields.get("components") {
            Some(Value::Compound(patch)) => Some(patch),
            None => None,
            _ => return None,
        };
        if patch.is_some_and(|patch| patch.contains_key("!minecraft:dye")) {
            return None;
        }
        // The test models the pinned red-dye prototype only. Production
        // always asks the host for the effective value, including defaults.
        let value = patch
            .and_then(|patch| patch.get("minecraft:dye").cloned())
            .or_else(|| {
                (item_id(raw).as_deref() == Some("minecraft:red_dye"))
                    .then(|| Value::String("red".into()))
            })?;
        fastnbt::to_bytes(&HashMap::from([("value".to_string(), value)])).ok()
    }

    fn assert_color(result: Finished, rgb: u32) {
        assert_eq!(stack_count(&result.result), Some(1));
        assert!(result.remainders.is_empty());
        let data = custom_data(&result.result).unwrap();
        assert_eq!(data.get(COLOR), Some(&Value::Int(rgb as i32)));
        assert_eq!(data.get("kept_marker"), Some(&Value::Int(17)));
    }

    #[test]
    fn generated_native_sleeping_color_preserves_whole_stack_and_revive_policy() {
        fn legacy_write(fields: &mut HashMap<String, Value>, rgb: u32) -> Option<()> {
            let Value::Compound(parts) = fields
                .entry("components".into())
                .or_insert_with(|| Value::Compound(HashMap::new()))
            else {
                return None;
            };
            parts.remove("!minecraft:custom_data");
            let Value::Compound(data) = parts
                .entry("minecraft:custom_data".into())
                .or_insert_with(|| Value::Compound(HashMap::new()))
            else {
                return None;
            };
            data.insert(COLOR.into(), Value::Int((rgb & 0xffffff) as i32));
            Some(())
        }

        let Value::Compound(base) = fastnbt::nbt!({
            "id": "sophisticatedbackpacks:sleeping_upgrade", "count": 2i32, "future_root": 19i32,
            "components": {
                "minecraft:damage": 3i32, "!minecraft:custom_data": {},
                "minecraft:custom_data": {
                    "sophisticatedbackpacks:sleeping_bag_color": 5i32,
                    "unrelated": {"marker": 83i32}
                }
            }
        }) else {
            unreachable!()
        };
        let mut cases = vec![base.clone()];
        for value in [None, Some(Value::Byte(1))] {
            let mut root = base.clone();
            let Some(Value::Compound(parts)) = root.get_mut("components") else {
                unreachable!()
            };
            if let Some(value) = value {
                parts.insert("minecraft:custom_data".into(), value);
            } else {
                parts.remove("minecraft:custom_data");
            }
            cases.push(root);
        }
        for value in [None, Some(Value::Int(1))] {
            let mut root = base.clone();
            if let Some(value) = value {
                root.insert("components".into(), value);
            } else {
                root.remove("components");
            }
            cases.push(root);
        }
        let mut malformed_color = base;
        let Some(Value::Compound(parts)) = malformed_color.get_mut("components") else {
            unreachable!()
        };
        let Some(Value::Compound(data)) = parts.get_mut("minecraft:custom_data") else {
            unreachable!()
        };
        data.insert(COLOR.into(), Value::Long(5));
        cases.push(malformed_color);
        for fields in cases {
            for rgb in [0, 0x0023_4567, 0xff12_3456] {
                let bytes = fastnbt::to_bytes(&fields).unwrap();
                let mut expected = fields.clone();
                expected.insert("count".into(), Value::Int(1));
                let mut raw_generated = expected.clone();
                let old = legacy_write(&mut expected, rgb);
                let new =
                    write_stack_sleeping_bag_color(&mut raw_generated, (rgb & 0xffffff) as i32)
                        .map(|_| ());
                assert_eq!(new, old);
                // Also compare transient rejection state: the old removed marker
                // was cleared before inspecting a malformed existing inner compound.
                assert_eq!(raw_generated, expected);
                let actual = colored(&bytes, rgb).map(|raw| stack_fields(&raw).unwrap());
                assert_eq!(actual, old.map(|_| expected));
                assert_eq!(stack_fields(&bytes), Some(fields.clone()));
            }
        }
        assert!(colored(b"not NBT", 7).is_none());
    }

    #[test]
    fn sleeping_recipe_uses_effective_color_instead_of_vanilla_dye_id() {
        let result = dye_result(
            "minecraft:red_dye",
            Some(("minecraft:dye", Value::String("blue".into()))),
        )
        .unwrap();
        assert_color(result, dye::color_rgb("blue").unwrap());
    }

    #[test]
    fn removed_dye_component_refuses_sleeping_recipe() {
        assert!(
            dye_result(
                "minecraft:red_dye",
                Some(("!minecraft:dye", Value::Compound(HashMap::new()))),
            )
            .is_none()
        );
    }

    #[test]
    fn invalid_effective_dye_color_refuses_sleeping_recipe() {
        assert!(
            dye_result(
                "minecraft:red_dye",
                Some(("minecraft:dye", Value::String("invalid".into()))),
            )
            .is_none()
        );
    }

    #[test]
    fn ordinary_dye_keeps_default_color_and_one_marked_output() {
        let result = dye_result("minecraft:red_dye", None).unwrap();
        assert_color(result, dye::color_rgb("red").unwrap());
    }

    #[test]
    fn unrelated_item_with_dye_data_is_not_a_vanilla_dye_item() {
        assert!(
            dye_result(
                "minecraft:paper",
                Some(("minecraft:dye", Value::String("blue".into()))),
            )
            .is_none()
        );
    }
}
