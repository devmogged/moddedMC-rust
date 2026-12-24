//! The placed-tank transfers of the three held tank modes.
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_output::CellEdit,
    content::World,
    entities::Entity,
    fluid_world,
    interaction::{BlockUseResult, PreUseRay, UseBlock, UseOnBlock, UseResult},
    multi_entity_cas,
    player_actions::{self, ACTION_PRESSED},
    player_transactions::{self, SlotEdit},
    services::{fluid_handlers, item_fluid},
};

use crate::{
    API, controller, filters,
    inventory::{Compound, decode_stack},
    links, storage_io,
};

use super::{
    BUCKET, FLUID, MAX_AMOUNT, Tank, UPGRADE_SLOTS, bucket_effects, columns, fluid_effects, is_id,
    is_state, partitions, plan_transfer_to_columns, queue, targets, tier,
};

mod cauldron;

const NEXT: &str = "next_mode";
const PREVIOUS: &str = "previous_mode";
const MODE: &str = "sophisticatedstorage:tank_item_mode";
const PORTABLE: &str = "pumpkin:portable_block_entity";

const MODES: &[(&str, &str)] = &[
    ("place_tank", "Place Tank"),
    ("collect_fluid", "Collect Fluid"),
    ("dispense_fluid", "Dispense Fluid"),
];

pub(crate) fn mode(item: &Compound) -> usize {
    let saved = filters::compound(item, "components")
        .and_then(|data| filters::compound(data, "minecraft:custom_data"))
        .map(|data| filters::string(data, MODE, MODES[0].0));
    MODES
        .iter()
        .position(|(id, _)| Some(*id) == saved)
        .unwrap_or(0)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let actions = player_actions::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for id in super::ids() {
        for (action, direction, title) in [
            (NEXT, "+", "Next Tank Mode"),
            (PREVIOUS, "-", "Previous Tank Mode"),
        ] {
            actions.add(
                registry,
                &format!("{id}_{action}"),
                title,
                &format!("moddedmc:shift_scroll/{id}/{direction}"),
                ACTION_PRESSED,
                crate::storage_tool::scroll,
            )?;
        }
    }
    API.get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .interaction
        .on_pre_use_ray(registry, |ctx| {
            crate::wash_paint::use_ray(ctx)
                || crate::group_packing::place(ctx)
                || transfer_ray(ctx)
        })
}

pub(crate) fn cycle(world: World<'_>, entity: Entity<'_>, action: &str) {
    let change = || {
        let slot = entity.player_selected_slot()?;
        let before = entity.player_inventory_stack(slot)?;
        let mut item = decode_stack(&before)?;
        let id = filters::item_id(&item)?;
        if !is_id(id)
            || !action
                .strip_prefix(id)
                .is_some_and(|suffix| suffix.starts_with('_'))
        {
            return None;
        }
        let step = if action.ends_with(NEXT) {
            1
        } else {
            MODES.len() - 1
        };
        let (mode, label) = MODES[(mode(&item) + step) % MODES.len()];
        links::tool_data(&mut item)?.insert(MODE.into(), Value::String(mode.into()));
        let next = fastnbt::to_bytes(&item).ok()?;
        if player_transactions::require().ok()?.compare(
            world,
            entity,
            &[SlotEdit {
                slot,
                expected: &before,
                replacement: &next,
            }],
            None,
        ) {
            entity
                .as_player()?
                .action_bar(&format!("Tank Mode: {label}"));
        }
        Some(())
    };
    let _ = change();
}

fn endpoint(state: u32) -> bool {
    is_state(state) || controller::is_controller(state) || storage_io::is_port(state)
}

fn allows_transfer(state: u32, dispense: bool) -> bool {
    match storage_io::kind(state) {
        Some(storage_io::OUTPUT) => !dispense,
        Some(storage_io::INPUT) => dispense,
        _ => true,
    }
}

pub(crate) fn placement_guard(event: &UseOnBlock<'_>) -> Option<UseResult> {
    if !is_id(event.item) {
        return None;
    }
    let mode = mode(&decode_stack(&event.stack.read()?)?);
    if mode == 0 {
        return None;
    }
    let target = event.world.entity_snapshot(event.position);
    // The item pre-use Fail stops the vanilla block-item fallback. A block
    // callback's Fail is non-consuming and cannot enforce a sided refusal.
    (!target.is_some_and(|saved| endpoint(saved.state) && allows_transfer(saved.state, mode == 2)))
        .then_some(UseResult::Fail)
}

pub(super) fn transfer(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !event.with_item || !endpoint(event.state) {
        return None;
    }
    let before = event.stack.read()?;
    let held = decode_stack(&before)?;
    let id = filters::item_id(&held)?;
    tier(id)?;
    let mode = mode(&held);
    if mode == 0 {
        return None;
    }
    let attempted = transfer_endpoint(event, &before, &held, mode == 2);
    // A recognized transfer mode never becomes block placement just because
    // the endpoint was empty, full, unlinked or lost its exact preimage.
    Some(attempted.unwrap_or(BlockUseResult::Consume))
}

/// Collect/Dispense are distinct from native block placement, even on a marked
/// shell. Never offer an unrelated portable container to the Tank item codec.
pub(crate) fn transfer_mode(held: &Compound) -> bool {
    filters::item_id(held).is_some_and(is_id) && mode(held) != 0
}

/// TankBlockItem.transferFluid moves up to one bucket between two real
/// handlers, not necessarily an entire bucket. Plan both exact replacements;
/// the caller settles them together with the paid hand and archive preimage.
pub(crate) fn linked_transfer(data: &[u8], held: &Compound) -> Option<super::LinkedFluidTransfer> {
    let mut bank = Tank::read_bank(data)?;
    let (one, mut carried) = carried_stack(held)?;
    let dispense = mode(held) == 2;
    let bank_capacity = bank.capacity(1);
    let fluid = if dispense {
        super::move_fluid(&mut carried.tank, &mut bank, bank_capacity)?
    } else {
        super::move_fluid(&mut bank, &mut carried.tank, carried.capacity)?
    };
    Some(super::LinkedFluidTransfer {
        data: bank.encode()?,
        item: encode(one, carried)?,
        fluid,
        insert: dispense,
    })
}

fn transfer_endpoint(
    event: &UseBlock<'_>,
    before: &[u8],
    held: &Compound,
    dispense: bool,
) -> Option<BlockUseResult> {
    let player = event.player?;
    if !player.may_build() {
        return None;
    }
    if !allows_transfer(event.state, dispense) {
        return None;
    }
    let (one, mut carried) = carried_stack(held)?;
    let snapshot = event.world.entity_snapshot(event.position)?;
    if snapshot.state != event.state {
        return None;
    }
    let tanks = targets(event.world, event.position, snapshot);
    let (fluid, components) = if dispense || carried.amount != 0 {
        (carried.fluid.clone(), carried.components.clone())
    } else {
        // An empty carrier chooses the first usable resource in network order.
        // The same full variant must satisfy every debit in this gesture.
        tanks.iter().find_map(|column| {
            let (present, amount, _) = column.total()?;
            if amount == 0 {
                return None;
            }
            Some((present.to_owned(), column.components()?.clone()))
        })?
    };
    let requested = if dispense {
        carried.amount
    } else {
        carried.capacity.saturating_sub(carried.amount)
    }
    .min(BUCKET);
    if requested == 0 {
        return None;
    }
    let (moved, edits) =
        plan_transfer_to_columns(tanks, (&fluid, &components), requested, dispense);
    let capacity = carried.capacity;
    if moved == 0
        || carried
            .tank
            .exchange_resource(&fluid, &components, moved, !dispense, capacity)
            != moved
    {
        return None;
    }
    commit_transfer(
        event,
        before,
        held,
        (one, carried),
        (&fluid, dispense),
        &edits,
    )
}

fn commit_transfer(
    event: &UseBlock<'_>,
    before: &[u8],
    held: &Compound,
    (one, carried): (Compound, Carried),
    (fluid, dispense): (&str, bool),
    edits: &[columns::Change],
) -> Option<BlockUseResult> {
    let next = encode(one, carried)?;
    if !columns::exchange_hand(event, before, held, &next, edits, false)? {
        return None;
    }
    for (pos, ..) in edits {
        super::refresh_contents(event.world, *pos);
    }
    bucket_effects(event, fluid, dispense);
    Some(BlockUseResult::Success)
}

struct Carried {
    tank: Tank,
    capacity: u32,
    group: Option<Vec<Compound>>,
}

impl std::ops::Deref for Carried {
    type Target = Tank;
    fn deref(&self) -> &Tank {
        &self.tank
    }
}

impl Carried {
    fn exchange(&mut self, fluid: &str, amount: u32, insert: bool) -> u32 {
        self.tank
            .exchange_with_capacity(fluid, amount, insert, self.capacity)
    }
}

fn carried_stack(held: &Compound) -> Option<(Compound, Carried)> {
    let tier = tier(filters::item_id(held)?)?;
    let mut one = held.clone();
    one.insert("count".into(), Value::Int(1));
    if crate::group_packing::has_payload(&fastnbt::to_bytes(held).ok()?) {
        let cells = crate::group_packing::tank_cells(&one)?;
        let mut root = Tank::read(&fastnbt::to_bytes(cells.first()?).ok()?)?;
        root.amount = 0;
        root.fluid.clear();
        root.components.clear();
        for cell in &cells {
            let segment = Tank::read(&fastnbt::to_bytes(cell).ok()?)?;
            if root.amount != 0
                && segment.amount != 0
                && (root.fluid != segment.fluid || root.components != segment.components)
            {
                return None;
            }
            root.amount = root
                .amount
                .checked_add(segment.amount)
                .filter(|&sum| sum <= MAX_AMOUNT)?;
            if segment.amount != 0 {
                root.fluid = segment.fluid;
                root.components = segment.components;
            }
        }
        return Some((
            one,
            Carried {
                capacity: root.capacity(cells.len()),
                tank: root,
                group: Some(cells),
            },
        ));
    }
    let carried = match links::tool_data(&mut one)?.remove(PORTABLE) {
        Some(Value::Compound(saved)) => Tank::read(&fastnbt::to_bytes(&saved).ok()?)?,
        Some(_) => return None,
        None => Tank {
            bank_height: None,
            data: Compound::from([("id".into(), Value::String(tier.id.into()))]),
            fluid: String::new(),
            components: Compound::new(),
            amount: 0,
            tier,
        },
    };
    (carried.tier.id == tier.id).then_some((
        one,
        Carried {
            capacity: carried.capacity(1),
            tank: carried,
            group: None,
        },
    ))
}

fn source_hit(ctx: &PreUseRay<'_>) -> Option<(Pos, u8)> {
    let shift: [f64; 3] = std::array::from_fn(|axis| ctx.end[axis] - ctx.eye[axis]);
    let distance = shift.iter().map(|axis| axis * axis).sum::<f64>().sqrt();
    if !distance.is_finite() || distance <= 0.0 {
        return None;
    }
    let end = std::array::from_fn(|axis| ctx.eye[axis] + shift[axis] * ctx.reach / distance);
    let hit = fluid_world::require_contact()
        .ok()?
        .source_outline(ctx.world, ctx.eye, end)?;
    hit.hit.then_some((hit.block, hit.face))
}

fn transfer_ray(ctx: &PreUseRay<'_>) -> bool {
    let Some(held) = decode_stack(ctx.stack_nbt) else {
        return false;
    };
    if !ctx.may_build || !filters::item_id(&held).is_some_and(is_id) || mode(&held) == 0 {
        return false;
    }
    // Use only the original server-validated block hit for providers. In collect mode,
    // a source fluid in front of that block must still take precedence.
    if let Some(target) = ctx.block
        && (mode(&held) == 2 || source_hit(ctx) == Some(target))
        && (transfer_provider(ctx, &held, target).is_some()
            || cauldron::transfer(ctx, &held, target).is_some())
    {
        return true;
    }
    transfer_world(ctx).is_some()
}

/// None means there is no accessible sided provider. Some(()) consumes the
/// action even if its quote or transaction fails, rather than placing fluid
/// next to a recognized handler. The pure plan and exact slot/cell settlement
/// keep the provider and carried tank in the same durable transaction.
fn transfer_provider(ctx: &PreUseRay<'_>, held: &Compound, (pos, face): (Pos, u8)) -> Option<()> {
    let expected = ctx.world.entity_snapshot(pos)?;
    if endpoint(expected.state) {
        return None;
    }
    let provider = Provider::read(ctx.world, pos, face)?;
    if crate::linked_storage::queue_carried_provider(ctx, (pos, face), &expected, held) {
        return Some(());
    }
    let apply = || -> Option<()> {
        let (one, mut carried) = carried_stack(held)?;
        let dispense = mode(held) == 2;
        let capacity = carried.capacity;
        let (fluid, replacement) = provider.quote(
            ctx.world,
            (pos, face, &expected),
            &mut carried.tank,
            capacity,
            dispense,
        )?;
        let next = encode(one, carried)?;
        let hand = if ctx.main_hand {
            ctx.player.player_selected_slot()?
        } else {
            40
        };
        if columns::exchange_hand_at(
            (ctx.world, ctx.player, hand),
            ctx.stack_nbt,
            held,
            &next,
            &[(pos, expected, replacement)],
            false,
        )? {
            ctx.world.update_comparator_output(pos);
            fluid_effects(ctx.world, pos, Some(ctx.player.id()), &fluid, dispense);
        }
        Some(())
    };
    let _ = apply();
    Some(())
}

struct Provider {
    handlers: fluid_handlers::FluidHandlers,
    tanks: Vec<item_fluid::Tank>,
    typed: bool,
}

impl Provider {
    fn read(world: World<'_>, pos: Pos, face: u8) -> Option<Self> {
        let handlers = fluid_handlers::require().ok()?;
        let (tanks, typed) = if let Some(tanks) = handlers.resources(world, pos, face) {
            (tanks, true)
        } else {
            let tanks = handlers
                .tanks(world, pos, face)?
                .into_iter()
                .map(|t| item_fluid::Tank {
                    fluid: (!t.fluid.is_empty()).then_some(item_fluid::Fluid {
                        id: t.fluid,
                        components: Vec::new(),
                    }),
                    amount: t.amount,
                    capacity: t.capacity,
                })
                .collect();
            (tanks, false)
        };
        Some(Self {
            handlers,
            tanks,
            typed,
        })
    }

    fn typed_limit(&self, id: &str, components: &Compound, insert: bool) -> u32 {
        if !self.typed {
            return 0;
        }
        self.tanks
            .iter()
            .map(|tank| {
                let matches = tank.fluid.as_ref().is_some_and(|fluid| {
                    fluid.id == id && queue::component_image(fluid).as_ref() == Some(components)
                });
                if insert && (matches || tank.fluid.is_none()) {
                    tank.capacity.saturating_sub(tank.amount)
                } else if !insert && matches {
                    tank.amount
                } else {
                    0
                }
            })
            .fold(0, u32::saturating_add)
    }

    // The old callback quotes ID-only fluids. A typed handler instead exposes
    // exact matching slots and must approve the resulting pure owned edit.
    // The caller settles this provider and its real hand/archive together.
    fn quote(
        self,
        world: World<'_>,
        target: (Pos, u8, &moddedmc_api::content::EntitySnapshot),
        tank: &mut Tank,
        capacity: u32,
        dispense: bool,
    ) -> Option<(String, Vec<u8>)> {
        let (pos, face, _) = target;
        let candidates = if dispense {
            vec![(queue::Contents::bank(tank).item_fluid()?, tank.amount)]
        } else {
            self.tanks
                .iter()
                .filter_map(|t| Some((t.fluid.clone()?, t.amount)))
                .collect()
        };
        let plans = fluid_world::require_provider_plans().ok()?;
        for (fluid, available) in candidates {
            let Some(components) = queue::component_image(&fluid) else {
                continue;
            };
            if !super::valid_fluid(&fluid.id)
                || (!dispense
                    && tank.amount != 0
                    && (tank.fluid != fluid.id || tank.components != components))
            {
                continue;
            }
            let carrier_room = if dispense {
                tank.amount
            } else {
                capacity.saturating_sub(tank.amount)
            };
            let visible = if components.is_empty() {
                available
            } else {
                self.typed_limit(&fluid.id, &components, dispense)
            };
            let limit = BUCKET.min(carrier_room).min(visible);
            if limit == 0 {
                continue;
            }
            let quote = if !components.is_empty() {
                limit
            } else if dispense {
                self.handlers
                    .insert(world, pos, face, &fluid.id, limit, true)
            } else {
                self.handlers
                    .extract(world, pos, face, &fluid.id, limit, true)
            };
            if quote == 0 || quote > limit {
                continue;
            }
            let Some(replacement) = plans.plan(world, target, &fluid, quote, dispense) else {
                continue;
            };
            return (tank.exchange_resource(&fluid.id, &components, quote, !dispense, capacity)
                == quote)
                .then_some((fluid.id, replacement));
        }
        None
    }
}

pub(crate) fn bank_provider_quote(
    world: World<'_>,
    target: (Pos, u8, &moddedmc_api::content::EntitySnapshot),
    saved: &[u8],
    dispense: bool,
) -> Option<super::TankExchange> {
    let mut bank = Tank::read_bank(saved)?;
    let capacity = bank.capacity(1);
    let (fluid, target) = Provider::read(world, target.0, target.1)?
        .quote(world, target, &mut bank, capacity, dispense)?;
    Some(super::TankExchange {
        carried: bank.encode()?,
        target,
        fluid,
    })
}

/// Build one payout with the exact physical hand. Never merge or drop the
/// filled result independently of the fluid transaction.
fn settle_ray(
    ctx: &PreUseRay<'_>,
    held: &Compound,
    next: &[u8],
    commit: impl FnOnce(&[SlotEdit<'_>], &[&[u8]]) -> Option<bool>,
) -> Option<bool> {
    let hand = if ctx.main_hand {
        ctx.player.player_selected_slot()?
    } else {
        40
    };
    columns::settle_hand(
        ctx.player,
        hand,
        ctx.stack_nbt,
        held,
        next,
        false,
        |slots, spill| {
            commit(
                slots,
                if spill {
                    std::slice::from_ref(&next)
                } else {
                    &[]
                },
            )
        },
    )
}

/// The player-cell journal checks the current state, build permission and
/// protection for the exact block. Only use it for known entityless states.
fn settle_cell(
    ctx: &PreUseRay<'_>,
    position: Pos,
    state: u32,
    replacement_state: u32,
    slots: &[SlotEdit<'_>],
    drops: &[&[u8]],
) -> Option<bool> {
    let edit = CellEdit {
        position,
        state,
        replacement_state,
        incarnation: 0,
        expected: None,
        replacement: None,
    };
    Some(multi_entity_cas::require_player_cells().ok()?.compare(
        ctx.world,
        ctx.player,
        slots,
        &[edit],
        drops,
    ))
}

fn vanilla_source(selector: &str, fluid: &str) -> bool {
    matches!(
        (selector, fluid),
        ("minecraft:water[level=0]", "minecraft:water")
            | ("minecraft:lava[level=0]", "minecraft:lava")
    )
}

fn transfer_world(ctx: &PreUseRay<'_>) -> Option<()> {
    if !ctx.may_build {
        return None;
    }
    let held = decode_stack(ctx.stack_nbt)?;
    let (one, mut carried) = carried_stack(&held)?;
    let mode = mode(&held);
    if mode == 0 {
        return None;
    }
    let fluids = fluid_world::require().ok()?;
    let dispense = mode == 2;
    let (pos, cell, fluid, face) = if dispense {
        let (clicked, face) = ctx.block?;
        let cell = fluids.inspect(ctx.world, clicked)?;
        if endpoint(cell.state) || carried.amount < BUCKET {
            return None;
        }
        let pos = if carried.fluid == "minecraft:water"
            && cell.has_waterlogged_property
            && !cell.waterlogged
        {
            clicked
        } else {
            adjacent(clicked, face)?
        };
        (
            pos,
            fluids.inspect(ctx.world, pos)?,
            carried.fluid.clone(),
            face,
        )
    } else {
        let (hit, face) = source_hit(ctx)?;
        let cell = fluids.inspect(ctx.world, hit)?;
        if !cell.source || endpoint(cell.state) {
            return None;
        }
        let fluid = cell.fluid.clone()?;
        (hit, cell, fluid, face)
    };
    if carried.exchange(&fluid, BUCKET, !dispense) != BUCKET {
        return None;
    }
    let transfer = fluid_world::require_player_transfer().ok()?;
    let result = encode(one, carried)?;
    let applied = settle_ray(ctx, &held, &result, |slots, drops| {
        if drops.is_empty() {
            return Some(transfer.compare(
                ctx.world,
                ctx.player,
                (pos, cell.state),
                &fluid,
                dispense,
                slots,
            ));
        }
        // The world-fluid transaction cannot publish a drop. A full inventory
        // can still drain a plain, server-traced vanilla source to air in one
        // player-cell decision. Never reduce a waterlogged block, placed
        // container, flowing cell or custom fluid to air.
        let content = API.get()?.content;
        if dispense
            || !cell.source
            || !cell.liquid_block
            || cell.waterlogged
            || !vanilla_source(&content.describe_state(cell.state)?, &fluid)
            || ctx.world.block_entity(pos).is_some()
            || fluid_handlers::require()
                .ok()?
                .extract(ctx.world, pos, face, &fluid, BUCKET, true)
                != BUCKET
        {
            return None;
        }
        settle_cell(
            ctx,
            pos,
            cell.state,
            content.state("minecraft:air")?,
            slots,
            drops,
        )
    })?;
    if !applied {
        return None;
    }
    if dispense && fluid == "minecraft:water" && fluids.water_evaporates(ctx.world, pos) {
        let center = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ];
        if let Ok(effects) = moddedmc_api::effects::require() {
            effects.play_sound(
                ctx.world,
                center,
                "minecraft:block.fire.extinguish",
                moddedmc_api::abi::SOUND_BLOCKS,
                0.5,
                2.6,
            );
        }
    } else {
        fluid_effects(ctx.world, pos, Some(ctx.player.id()), &fluid, dispense);
    }
    Some(())
}

fn adjacent(pos: Pos, face: u8) -> Option<Pos> {
    let [x, y, z] = *[
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(face))?;
    Some(Pos {
        x: pos.x.checked_add(x)?,
        y: pos.y.checked_add(y)?,
        z: pos.z.checked_add(z)?,
    })
}

fn encode(mut one: Compound, carried: Carried) -> Option<Vec<u8>> {
    if let Some(mut cells) = carried.group {
        let root = carried.tank;
        let per_cell = root.capacity(1);
        cells[0] = root.data;
        let amount = root.amount;
        let fluid = root.fluid;
        let components = root.components;
        let height = cells.len();
        let mut order: Vec<_> = (0..height).collect();
        if columns::rises(&fluid) {
            order.reverse();
        }
        let previous = order
            .iter()
            .map(|&index| {
                Tank::read(&fastnbt::to_bytes(&cells[index]).ok()?).map(|tank| tank.amount)
            })
            .collect::<Option<Vec<_>>>()?;
        for (index, portion) in order
            .into_iter()
            .zip(partitions(amount, per_cell, &previous)?)
        {
            let segment = Tank {
                bank_height: None,
                data: std::mem::take(&mut cells[index]),
                fluid: fluid.clone(),
                components: components.clone(),
                amount: portion,
                tier: root.tier,
            };
            cells[index] = fastnbt::from_bytes(&segment.encode()?).ok()?;
        }
        crate::group_packing::replace_cells(&mut one, cells)?;
        let result = fastnbt::to_bytes(&one).ok()?;
        return (result.len() <= moddedmc_api::stacks::MAX_STACK_BYTES).then_some(result);
    }
    let carried = carried.tank;
    if carried.amount == 0
        && carried.tier.slots(&carried.data) <= carried.tier.config().upgrade_slots
        && carried
            .data
            .keys()
            .all(|key| key == "id" || key == FLUID || key == UPGRADE_SLOTS)
    {
        filters::make_compound(&mut one, "components")?.remove("minecraft:max_stack_size");
        fastnbt::to_bytes(&one).ok()
    } else {
        let one = fastnbt::to_bytes(&one).ok()?;
        API.get()?
            .stacks
            .portable_block_entity(&one, &carried.encode()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_exact_vanilla_source_may_be_replaced_by_air() {
        assert!(vanilla_source(
            "minecraft:water[level=0]",
            "minecraft:water"
        ));
        assert!(vanilla_source("minecraft:lava[level=0]", "minecraft:lava"));
        for selector in [
            "minecraft:lava[level=0]",
            "minecraft:water[level=1]",
            "minecraft:water_cauldron[level=3]",
            "minecraft:oak_slab[type=bottom,waterlogged=true]",
            "other:water[level=0]",
        ] {
            assert!(!vanilla_source(selector, "minecraft:water"));
        }
        assert!(!vanilla_source("minecraft:water[level=0]", "other:water"));
    }
}
