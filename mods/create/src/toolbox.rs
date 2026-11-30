//! Toolbox block states and compartment layout from Create 6.0.10.
use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, Content, Placement, ShapeBox, State},
    interaction::{BlockUseResult, UseBlock},
    inventory_menu::{Access, ManagedChange, ManagedSlots, Validity},
};

use crate::{CONTENT, DIRECTIONS, StateIds};

const MENU_SLOTS: usize = 36;
const ACCESS: [Access; MENU_SLOTS] = {
    let mut slots = [Access {
        take: false,
        insert: false,
    }; MENU_SLOTS];
    let mut i = 0;
    while i < SLOTS {
        slots[i] = Access {
            take: true,
            insert: true,
        };
        i += 1;
    }
    slots
};

pub(crate) fn menu_context(ctx: &[u8]) -> bool {
    ctx.len() == 13 && ctx[0] == 71
}

fn menu_pos(ctx: &[u8]) -> Option<moddedmc_api::Pos> {
    if !menu_context(ctx) {
        return None;
    }
    Some(moddedmc_api::Pos {
        x: i32::from_le_bytes(ctx[1..5].try_into().ok()?),
        y: i32::from_le_bytes(ctx[5..9].try_into().ok()?),
        z: i32::from_le_bytes(ctx[9..13].try_into().ok()?),
    })
}

pub(crate) fn menu_valid(v: Validity<'_>) -> bool {
    menu_pos(v.context).is_some_and(|pos| {
        let p = v.player.position();
        let distance = (p.x - f64::from(pos.x) - 0.5).powi(2)
            + (p.y - f64::from(pos.y) - 0.5).powi(2)
            + (p.z - f64::from(pos.z) - 0.5).powi(2);
        let dimension = v.world.dimension_id() == Some(v.player.dimension());
        let identity = v
            .world
            .entity_snapshot(pos)
            .is_some_and(|s| is_toolbox(s.state) && s.incarnation == v.inventory);
        distance <= 64. && dimension && identity
    })
}

pub(crate) fn menu_accepts(ctx: &[u8], slot: u8, bytes: &[u8]) -> bool {
    menu_context(ctx)
        && usize::from(slot) < SLOTS
        && fastnbt::from_bytes::<Stack>(bytes)
            .ok()
            .is_some_and(|item| {
                crate::processing_recipes::item_id(&item)
                    .is_some_and(|id| id != "minecraft:air" && !blocks().any(|b| b == id))
            })
}

pub(crate) fn menu_changed(mut event: ManagedChange<'_>) {
    let Some(pos) = menu_pos(event.context) else {
        return;
    };
    let world = event.change.world;
    let Some(before) = world.entity_snapshot(pos) else {
        return;
    };
    if !is_toolbox(before.state)
        || before.incarnation != event.change.inventory
        || event.change.overflow().len() != 0
    {
        return;
    }
    let Ok(mut tag) = fastnbt::from_bytes(&before.nbt) else {
        return;
    };
    let Some(mut inv) = Inventory::load(&tag) else {
        return;
    };
    let Some(slots) = event
        .change
        .slots()
        .map(|s| {
            s.map_or(Some(None), |b| {
                Some(Some(fastnbt::from_bytes::<Stack>(b).ok()?))
            })
        })
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    if slots.len() != MENU_SLOTS || slots[SLOTS..].iter().any(Option::is_some) {
        return;
    }
    for (i, item) in slots[..SLOTS].iter().enumerate() {
        if let Some(item) = item {
            if !inv.accepts(i, item) {
                return;
            }
            inv.filters[i / STACKS_PER_COMPARTMENT]
                .get_or_insert_with(|| crate::belt_inventory::with_count(item, 1));
        }
    }
    inv.items.clone_from_slice(&slots[..SLOTS]);
    inv.save(&mut tag);
    let Ok(bytes) = fastnbt::to_bytes(&tag) else {
        return;
    };
    event.commit_external(|| world.compare_entity(pos, &before, &bytes));
}

pub(crate) fn use_block(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    if !is_toolbox(ctx.state) || ctx.sneaking || !ctx.main_hand {
        return None;
    }
    let Some(player) = ctx.player.and_then(|e| e.as_player()) else {
        return Some(BlockUseResult::Fail);
    };
    let dye = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Stack>(&bytes).ok())
        .and_then(|stack| {
            let color = crate::processing_recipes::item_id(&stack)?
                .strip_prefix("minecraft:")?
                .strip_suffix("_dye")?;
            COLORS.iter().copied().find(|candidate| *candidate == color)
        });
    if let Some(color) = dye {
        let content = *CONTENT.get()?;
        let description = content.describe_state(ctx.state)?;
        let (block, properties) = description.split_once('[')?;
        if block != id(color) {
            let target = content.state(&format!("{}[{properties}", id(color)))?;
            let Some(before) = ctx.world.entity_snapshot(ctx.position) else {
                return Some(BlockUseResult::Fail);
            };
            let Ok(mut saved) =
                fastnbt::from_bytes::<std::collections::HashMap<String, Stack>>(&before.nbt)
            else {
                return Some(BlockUseResult::Fail);
            };
            saved.insert("id".into(), Stack::String(id(color).into()));
            let Ok(replacement) = fastnbt::to_bytes(&saved) else {
                return Some(BlockUseResult::Fail);
            };
            // The release changes color without consuming the dye or clearing the inventory.
            return Some(
                if before.state == ctx.state
                    && ctx.world.compare_replace_entity(
                        ctx.position,
                        &before,
                        target,
                        Some(&replacement),
                    )
                {
                    BlockUseResult::Success
                } else {
                    BlockUseResult::Fail
                },
            );
        }
    }
    let Some((menus, kind)) = crate::logistics_port::managed_menu() else {
        return Some(BlockUseResult::Fail);
    };
    let world = ctx.world;
    let pos = ctx.position;
    let Some(before) = world.entity_snapshot(pos) else {
        return Some(BlockUseResult::Fail);
    };
    let mut context = vec![71];
    for v in [pos.x, pos.y, pos.z] {
        context.extend(v.to_le_bytes());
    }
    let opened = menus.open(
        &player,
        kind,
        before.incarnation,
        "Toolbox",
        ManagedSlots {
            world,
            access: &ACCESS,
            controls: &[],
            context: &context,
        },
        || {
            let latest = world.entity_snapshot(pos)?;
            // NBT compounds have no defined field order. Compare identity and load
            // the latest inventory under the managed view's initialization lock.
            if latest.incarnation != before.incarnation || !is_toolbox(latest.state) {
                return None;
            }
            let tag = fastnbt::from_bytes(&latest.nbt).ok()?;
            let inv = Inventory::load(&tag)?;
            inv.menu_bytes()
        },
    );
    Some(if opened {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) fn blocks() -> impl Iterator<Item = &'static str> {
    COLORS.into_iter().map(id)
}

pub(crate) fn is_toolbox(state: u32) -> bool {
    crate::states()
        .and_then(|states| states.by_id.get(&state))
        .is_some_and(|entry| blocks().any(|block| block == entry.block))
}

fn mutate(
    world: moddedmc_api::content::World<'_>,
    pos: moddedmc_api::Pos,
    before: &moddedmc_api::content::EntitySnapshot,
    inv: &Inventory,
    tag: &std::collections::HashMap<String, Stack>,
) -> bool {
    let Some((menus, kind)) = crate::logistics_port::managed_menu() else {
        return false;
    };
    let Some(slots) = inv.menu_bytes() else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(tag) else {
        return false;
    };
    menus.mutate(world, kind, before.incarnation, &ACCESS, &slots, || {
        world.compare_entity(pos, before, &bytes)
    })
}

pub(crate) fn receive(offer: moddedmc_api::item_input::Offer<'_>) -> u32 {
    let Some(snapshot) = offer.world.entity_snapshot(offer.position) else {
        return 0;
    };
    if !is_toolbox(snapshot.state) {
        return 0;
    }
    let Ok(mut tag) = fastnbt::from_bytes(&snapshot.nbt) else {
        return 0;
    };
    let Some(mut inventory) = Inventory::load(&tag) else {
        return 0;
    };
    let Ok(item) = fastnbt::from_bytes::<Stack>(offer.stack) else {
        return 0;
    };
    let Some(max) = crate::STACKS
        .get()
        .and_then(|s| s.info(offer.stack))
        .map(|i| i.max_count as i32)
    else {
        return 0;
    };
    for slot in 0..SLOTS {
        if inventory.insert(slot, &crate::belt_inventory::with_count(&item, 1), max) == 1 {
            if offer.simulate {
                return 1;
            }
            inventory.save(&mut tag);
            return u32::from(mutate(
                offer.world,
                offer.position,
                &snapshot,
                &inventory,
                &tag,
            ));
        }
    }
    0
}

pub(crate) fn extract(take: moddedmc_api::item_input::Take<'_>) -> Option<Vec<u8>> {
    let snapshot = take.world.entity_snapshot(take.position)?;
    if !is_toolbox(snapshot.state) {
        return None;
    }
    let mut tag = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let mut inventory = Inventory::load(&tag)?;
    let item = inventory.extract(usize::try_from(take.slot).ok()?, 1)?;
    let bytes = fastnbt::to_bytes(&item).ok()?;
    if let Some(expected) = take.expected {
        let expected = fastnbt::from_bytes::<Stack>(expected).ok()?;
        if !crate::filtering::same_item(&item, &expected, true) {
            return None;
        }
        let max = crate::STACKS.get()?.info(&bytes)?.max_count as i32;
        if max <= 0 {
            return None;
        }
        inventory.settle(take.slot as usize / STACKS_PER_COMPARTMENT, max);
        inventory.save(&mut tag);
        if !mutate(take.world, take.position, &snapshot, &inventory, &tag) {
            return None;
        }
    }
    Some(bytes)
}

const COLORS: [&str; 16] = [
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
];

const COMPARTMENTS: usize = 8;
const STACKS_PER_COMPARTMENT: usize = 4;
pub(crate) const SLOTS: usize = COMPARTMENTS * STACKS_PER_COMPARTMENT;

type Stack = fastnbt::Value;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Inventory {
    items: Vec<Option<Stack>>,
    filters: Vec<Option<Stack>>,
}

impl Default for Inventory {
    fn default() -> Self {
        Self {
            items: vec![None; SLOTS],
            filters: vec![None; COMPARTMENTS],
        }
    }
}

impl Inventory {
    fn menu_bytes(&self) -> Option<Vec<Option<Vec<u8>>>> {
        let mut slots = self
            .items
            .iter()
            .map(|s| {
                s.as_ref()
                    .map_or(Some(None), |v| Some(Some(fastnbt::to_bytes(v).ok()?)))
            })
            .collect::<Option<Vec<_>>>()?;
        slots.resize(MENU_SLOTS, None);
        Some(slots)
    }
    fn load(tag: &std::collections::HashMap<String, Stack>) -> Option<Self> {
        let mut result = Self::default();
        for (key, entries) in [
            ("Items", &mut result.items),
            ("Compartments", &mut result.filters),
        ] {
            let Some(raw) = tag.get(key) else { continue };
            let Stack::List(list) = raw else { return None };
            for value in list {
                let Stack::Compound(mut fields) = value.clone() else {
                    return None;
                };
                let Some(Stack::Int(index)) = fields.remove("Slot") else {
                    return None;
                };
                let slot = entries.get_mut(usize::try_from(index).ok()?)?;
                let item = Stack::Compound(fields);
                if slot.is_some()
                    || crate::belt_inventory::count(&item) <= 0
                    || crate::processing_recipes::item_id(&item)
                        .is_none_or(|id| id == "minecraft:air")
                {
                    return None;
                }
                *slot = Some(item);
            }
        }
        Some(result)
    }

    fn save(&self, tag: &mut std::collections::HashMap<String, Stack>) {
        for (key, entries) in [("Items", &self.items), ("Compartments", &self.filters)] {
            let list = entries
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| {
                    let Stack::Compound(mut fields) = entry.as_ref()?.clone() else {
                        return None;
                    };
                    fields.insert("Slot".into(), Stack::Int(index as i32));
                    Some(Stack::Compound(fields))
                })
                .collect();
            tag.insert(key.into(), Stack::List(list));
        }
    }

    fn accepts(&self, slot: usize, item: &Stack) -> bool {
        slot < SLOTS
            && self.filters[slot / STACKS_PER_COMPARTMENT]
                .as_ref()
                .is_none_or(|filter| crate::filtering::same_item(filter, item, true))
    }

    fn insert(&mut self, slot: usize, item: &Stack, max: i32) -> i32 {
        use crate::belt_inventory::{count, with_count};
        if !self.accepts(slot, item) || max <= 0 || count(item) <= 0 {
            return 0;
        }
        let existing = self.items[slot].as_ref();
        if existing.is_some_and(|stack| !crate::filtering::same_item(stack, item, true)) {
            return 0;
        }
        let before = existing.map_or(0, count);
        let accepted = count(item).min((max - before).max(0));
        if accepted > 0 {
            self.items[slot] = Some(with_count(item, before + accepted));
            self.filters[slot / STACKS_PER_COMPARTMENT].get_or_insert_with(|| with_count(item, 1));
            self.settle(slot / STACKS_PER_COMPARTMENT, max);
        }
        accepted
    }

    fn extract(&mut self, slot: usize, amount: i32) -> Option<Stack> {
        use crate::belt_inventory::{count, with_count};
        let entry = self.items.get_mut(slot)?;
        let stack = entry.as_ref()?;
        let taken = amount.min(count(stack));
        if taken <= 0 {
            return None;
        }
        let result = with_count(stack, taken);
        let remaining = count(stack) - taken;
        *entry = (remaining > 0).then(|| with_count(stack, remaining));
        Some(result)
    }

    // Preserve individual component-bearing stacks; only combine identical stacks.
    fn settle(&mut self, compartment: usize, max: i32) {
        use crate::belt_inventory::{count, with_count};
        let start = compartment * STACKS_PER_COMPARTMENT;
        let slots = &mut self.items[start..start + STACKS_PER_COMPARTMENT];
        let mut packed: Vec<Stack> = Vec::new();
        for stack in slots.iter_mut().filter_map(Option::take) {
            let mut remaining = count(&stack);
            if max > 1 {
                for prior in &mut packed {
                    if crate::filtering::same_item(prior, &stack, true) {
                        let moved = remaining.min((max - count(prior)).max(0));
                        *prior = with_count(prior, count(prior) + moved);
                        remaining -= moved;
                    }
                }
            }
            if remaining > 0 {
                packed.push(with_count(&stack, remaining));
            }
        }
        for (slot, stack) in slots.iter_mut().zip(packed) {
            *slot = Some(stack);
        }
    }
}

fn id(color: &str) -> &'static str {
    match color {
        "white" => "create:white_toolbox",
        "orange" => "create:orange_toolbox",
        "magenta" => "create:magenta_toolbox",
        "light_blue" => "create:light_blue_toolbox",
        "yellow" => "create:yellow_toolbox",
        "lime" => "create:lime_toolbox",
        "pink" => "create:pink_toolbox",
        "gray" => "create:gray_toolbox",
        "light_gray" => "create:light_gray_toolbox",
        "cyan" => "create:cyan_toolbox",
        "purple" => "create:purple_toolbox",
        "blue" => "create:blue_toolbox",
        "brown" => "create:brown_toolbox",
        "green" => "create:green_toolbox",
        "red" => "create:red_toolbox",
        "black" => "create:black_toolbox",
        _ => unreachable!("unknown toolbox color"),
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for color in COLORS {
        let block_id = id(color);
        let model = format!("create:block/{color}_toolbox");
        let item_model = format!("create:item/{color}_toolbox");
        let name = color.replace('_', " ") + " toolbox";
        let rows: Vec<_> = [2usize, 3, 4, 5]
            .into_iter()
            .flat_map(|face| {
                [false, true].map(move |wet| {
                    (
                        format!("facing={},waterlogged={wet}", DIRECTIONS[face]),
                        format!("minecraft:iron_chain[axis=y,waterlogged={wet}]"),
                        [0, 180, 270, 90][face - 2],
                        if face < 4 {
                            ShapeBox {
                                min: [1, 0, 4],
                                max: [15, 9, 12],
                            }
                        } else {
                            ShapeBox {
                                min: [4, 0, 1],
                                max: [12, 9, 15],
                            }
                        },
                    )
                })
            })
            .collect();
        let states: Vec<_> = rows
            .iter()
            .map(|(properties, physical, y, shape)| State {
                properties,
                physical,
                model: "",
                rotating_model: &model,
                x: 0,
                y: 0,
                orientation: crate::directed_detector::orientation(0, *y),
                shape: std::slice::from_ref(shape),
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: block_id,
                display_name: &name,
                entity: block_id,
                item_model: &item_model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for color in COLORS {
        for face in &DIRECTIONS[2..] {
            for wet in [false, true] {
                states.add(
                    content,
                    id(color),
                    &format!("facing={face},waterlogged={wet}"),
                    None,
                );
            }
        }
    }
}

pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    let content = *CONTENT.get()?;
    let description = content.describe_state(args.state)?;
    let (block, _) = description.split_once('[')?;
    let color = block.strip_prefix("create:")?.strip_suffix("_toolbox")?;
    if !COLORS.contains(&color) {
        return None;
    }
    let face = crate::nearest_looking_direction(args.yaw, 0.0) ^ 1;
    let wet = args.world.fluid_id(args.position).as_deref() == Some("minecraft:water");
    content.state(&format!(
        "{block}[facing={},waterlogged={wet}]",
        DIRECTIONS[usize::from(face)]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::belt_inventory::count;

    fn stack(id: &str, amount: i32) -> Stack {
        Stack::Compound(std::collections::HashMap::from([
            ("id".into(), Stack::String(id.into())),
            ("count".into(), Stack::Int(amount)),
        ]))
    }

    #[test]
    fn compartment_filters_and_capacity() {
        let mut inv = Inventory::default();
        assert_eq!(inv.items.len(), 32);
        assert_eq!(inv.filters.len(), 8);
        let iron = stack("minecraft:iron_ingot", 80);
        let gold = stack("minecraft:gold_ingot", 1);
        assert_eq!(inv.insert(2, &iron, 64), 64);
        assert_eq!(inv.insert(1, &iron, 64), 64);
        assert_eq!(inv.insert(3, &gold, 64), 0);
        assert_eq!(inv.insert(4, &gold, 64), 1);
        assert_eq!(count(inv.filters[0].as_ref().unwrap()), 1);
        assert_eq!(count(&inv.extract(0, 64).unwrap()), 64);
        assert_eq!(count(&inv.extract(1, 64).unwrap()), 64);
        assert_eq!(inv.insert(0, &gold, 64), 0);
        assert_eq!(inv.insert(32, &iron, 64), 0);
    }

    #[test]
    fn settling_and_persistence() {
        let mut inv = Inventory::default();
        let iron = stack("minecraft:iron_ingot", 40);
        assert_eq!(inv.insert(3, &iron, 64), 40);
        assert_eq!(inv.insert(2, &iron, 64), 40);
        assert_eq!(count(inv.items[0].as_ref().unwrap()), 64);
        assert_eq!(count(inv.items[1].as_ref().unwrap()), 16);
        assert!(inv.items[2].is_none());
        assert_eq!(count(&inv.extract(0, 10).unwrap()), 10);
        inv.settle(0, 64);
        assert_eq!(count(inv.items[0].as_ref().unwrap()), 64);
        assert_eq!(count(inv.items[1].as_ref().unwrap()), 6);
        let mut tag = std::collections::HashMap::new();
        inv.save(&mut tag);
        let loaded = Inventory::load(&tag).unwrap();
        assert_eq!(loaded.items, inv.items);
        assert_eq!(loaded.filters, inv.filters);
        let Stack::List(items) = tag.get_mut("Items").unwrap() else {
            unreachable!()
        };
        items.push(items[0].clone());
        assert!(Inventory::load(&tag).is_none());
    }
}
