//! Rail selection, reversible orientation and redstone state for the Create
//! Cart Assembler shell. Mounted assembly/rail physics are deliberately separate.
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    block_output::{self, BreakDecision, CellEdit, NonPlayerBreak, PlayerBreak},
    content::{self, ContentEvent, World},
    effects::SOUND_PLAYERS,
    interaction::PreUseRay,
    mobs, multi_entity_cas,
    player_transactions::SlotEdit,
    stacks,
};
use std::{collections::HashMap, sync::OnceLock};

pub(crate) const ID: &str = "create:cart_assembler";
const WRENCH: &str = "create:wrench";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rail {
    Regular,
    Powered,
    Detector,
    Activator,
    Controller,
}

impl Rail {
    const ALL: [Self; 5] = [
        Self::Regular,
        Self::Powered,
        Self::Detector,
        Self::Activator,
        Self::Controller,
    ];

    fn property(self) -> &'static str {
        match self {
            Self::Regular => "regular",
            Self::Powered => "powered_rail",
            Self::Detector => "detector_rail",
            Self::Activator => "activator_rail",
            Self::Controller => "controller_rail",
        }
    }

    fn item(self) -> &'static str {
        match self {
            Self::Regular => "minecraft:rail",
            Self::Powered => "minecraft:powered_rail",
            Self::Detector => "minecraft:detector_rail",
            Self::Activator => "minecraft:activator_rail",
            Self::Controller => "create:controller_rail",
        }
    }

    fn from_item(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|rail| rail.item() == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct State {
    rail: Rail,
    east_west: bool,
    backwards: bool,
    powered: bool,
    wet: bool,
}

impl State {
    fn selector(self) -> String {
        let Self {
            rail,
            east_west,
            backwards,
            powered,
            wet,
        } = self;
        let shape = if east_west {
            "east_west"
        } else {
            "north_south"
        };
        let rail = rail.property();
        format!(
            "{ID}[backwards={backwards},powered={powered},rail_type={rail},shape={shape},waterlogged={wet}]"
        )
    }

    fn rotated(mut self) -> Self {
        self.east_west = !self.east_west;
        if self.east_west {
            self.backwards = !self.backwards;
        }
        self
    }
}

static STATES: OnceLock<HashMap<u32, State>> = OnceLock::new();

fn known(state_id: u32) -> Option<State> {
    let content = crate::CONTENT.get()?;
    STATES
        .get_or_init(|| {
            let mut table = HashMap::new();
            for rail in Rail::ALL {
                for bits in 0..16 {
                    let state = State {
                        rail,
                        east_west: (bits & 1) != 0,
                        backwards: (bits & 2) != 0,
                        powered: (bits & 4) != 0,
                        wet: (bits & 8) != 0,
                    };
                    if let Some(id) = content.state(&state.selector()) {
                        table.insert(id, state);
                    }
                }
            }
            table
        })
        .get(&state_id)
        .copied()
}

fn physical_slot(ctx: &PreUseRay<'_>) -> Option<u32> {
    if ctx.main_hand {
        ctx.player.player_selected_slot().filter(|slot| *slot < 9)
    } else {
        Some(40)
    }
}

fn return_slot(ctx: &PreUseRay<'_>, held: u32, item: &Value) -> Option<(u32, Vec<u8>, Vec<u8>)> {
    let item = fastnbt::to_bytes(item).ok()?;
    let stacks = stacks::require().ok()?;
    (0..36)
        .filter(|other| *other != held)
        .find_map(|other| {
            let before = ctx.player.player_inventory_stack(other)?;
            let info = stacks.info(&before)?;
            if info.count >= info.max_count
                || stacks.matches_components(&before, &item, true, true) != Some(true)
            {
                return None;
            }
            let saved = fastnbt::from_bytes::<Value>(&before).ok()?;
            let next = fastnbt::to_bytes(&crate::belt_inventory::with_count(
                &saved,
                i32::try_from(info.count + 1).ok()?,
            ))
            .ok()?;
            Some((other, before, next))
        })
        .or_else(|| {
            let slot = (0..36)
                .find(|slot| *slot != held && ctx.player.player_inventory_stack(*slot).is_none())?;
            Some((slot, Vec::new(), item))
        })
}

fn placed_entity(pos: Pos, id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": id, "x": pos.x, "y": pos.y, "z": pos.z
    }))
    .ok()
}

fn settle(
    ctx: &PreUseRay<'_>,
    pos: Pos,
    prior: u32,
    replacement_state: u32,
    held_after: &[u8],
    extra: Option<&Value>,
) -> Option<()> {
    let held = physical_slot(ctx)?;
    let before = ctx.world.entity_snapshot(pos);
    if before.as_ref().is_some_and(|snap| snap.state != prior) {
        return None;
    }
    let prior_shell = known(prior);
    let was_shell = prior_shell.is_some();
    let becomes_shell = known(replacement_state).is_some();
    if was_shell && before.is_none() {
        return None;
    }
    // Even a stationary Cart Assembler has an engine-owned block entity.
    // Preserve the exact live image when replacing just its rail state.
    let placed = if becomes_shell && !was_shell {
        Some(placed_entity(pos, ID)?)
    } else if !becomes_shell && prior_shell.is_some_and(|shell| shell.rail == Rail::Controller) {
        // Reclaiming a Controller Rail installs its own registered block entity.
        Some(placed_entity(pos, Rail::Controller.item())?)
    } else {
        None
    };
    let replacement = if was_shell && becomes_shell {
        Some(before.as_ref()?.nbt.as_slice())
    } else {
        placed.as_deref()
    };
    let spare = extra.and_then(|item| return_slot(ctx, held, item));
    let mut slots = vec![SlotEdit {
        slot: held,
        expected: ctx.stack_nbt,
        replacement: held_after,
    }];
    if let Some((slot, before, next)) = &spare {
        slots.push(SlotEdit {
            slot: *slot,
            expected: before,
            replacement: next,
        });
    }
    let mut drop = Vec::new();
    if let Some(item) = extra.filter(|_| spare.is_none()) {
        drop.push(fastnbt::to_bytes(item).ok()?);
    }
    let output = drop.iter().map(Vec::as_slice).collect::<Vec<_>>();
    multi_entity_cas::require_player_cells()
        .ok()?
        .compare(
            ctx.world,
            ctx.player,
            &slots,
            &[CellEdit {
                position: pos,
                state: prior,
                incarnation: before.as_ref().map_or(0, |snap| snap.incarnation),
                expected: before.as_ref().map(|snap| snap.nbt.as_slice()),
                replacement_state,
                replacement,
            }],
            &output,
        )
        .then_some(())
}

fn swap(
    ctx: &PreUseRay<'_>,
    pos: Pos,
    prior: u32,
    current: State,
    rail: Rail,
    item: &Value,
) -> Option<()> {
    let content = crate::CONTENT.get()?;
    let id = content.state(&State { rail, ..current }.selector())?;
    let count = crate::belt_inventory::count(item);
    if count <= 0 {
        return None;
    }
    let creative = mobs::require().ok()?.game_mode(ctx.player)? == 1;
    let returned = fastnbt::nbt!({"id":current.rail.item(),"count":1i32});
    if creative {
        settle(ctx, pos, prior, id, ctx.stack_nbt, None)
    } else if count == 1 {
        settle(
            ctx,
            pos,
            prior,
            id,
            &fastnbt::to_bytes(&returned).ok()?,
            None,
        )
    } else {
        let held = fastnbt::to_bytes(&crate::belt_inventory::with_count(item, count - 1)).ok()?;
        settle(ctx, pos, prior, id, &held, Some(&returned))
    }
}

fn installed_rail(state: State) -> String {
    let shape = if state.east_west {
        "east_west"
    } else {
        "north_south"
    };
    let id = state.rail.item();
    match state.rail {
        Rail::Regular => format!("{id}[shape={shape},waterlogged=false]"),
        Rail::Controller => format!(
            "{id}[backwards={},shape={shape},waterlogged=false]",
            state.backwards
        ),
        _ => format!("{id}[powered=false,shape={shape},waterlogged=false]"),
    }
}

fn reclaim(ctx: &PreUseRay<'_>, pos: Pos, prior: u32, current: State) -> Option<()> {
    let next = crate::CONTENT.get()?.state(&installed_rail(current))?;
    let creative = mobs::require().ok()?.game_mode(ctx.player)? == 1;
    let body = fastnbt::nbt!({"id":ID,"count":1i32});
    settle(
        ctx,
        pos,
        prior,
        next,
        ctx.stack_nbt,
        (!creative).then_some(&body),
    )
}

fn cardinal_positive(ctx: &PreUseRay<'_>) -> Option<bool> {
    let x = ctx.end[0] - ctx.eye[0];
    let z = ctx.end[2] - ctx.eye[2];
    if !x.is_finite() || !z.is_finite() || (x == 0.0 && z == 0.0) {
        return None;
    }
    let yaw = (-x).atan2(z).to_degrees();
    let horizontal = ((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4);
    Some(matches!(horizontal, 0 | 3)) // south or east
}

fn rail_base(selector: &str) -> Option<(Rail, bool, Option<bool>)> {
    let rail = crate::contraption::PaletteEntry::parse(selector);
    let kind = Rail::from_item(&rail.name)?;
    let east_west = match rail.properties.get("shape")?.as_str() {
        "east_west" => true,
        "north_south" => false,
        _ => return None, // slopes and curves do not admit an assembler
    };
    let controller_backwards = if kind == Rail::Controller {
        match rail.properties.get("backwards")?.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => return None,
        }
    } else {
        None
    };
    Some((kind, east_west, controller_backwards))
}

fn install(
    ctx: &PreUseRay<'_>,
    pos: Pos,
    prior: u32,
    item: &Value,
    (rail, east_west, backwards): (Rail, bool, Option<bool>),
) -> Option<()> {
    let content = crate::CONTENT.get()?;
    let backwards = backwards.or_else(|| cardinal_positive(ctx))?;
    // Java starts at the assembler default state, then sets rail type, shape
    // and backwards. Neighbor events determine power, not the old rail.
    let next = content.state(
        &State {
            rail,
            east_west,
            backwards,
            powered: false,
            wet: false,
        }
        .selector(),
    )?;
    let amount = crate::belt_inventory::count(item);
    if amount <= 0 {
        return None;
    }
    let creative = mobs::require().ok()?.game_mode(ctx.player)? == 1;
    let after = if creative {
        ctx.stack_nbt.to_vec()
    } else if amount == 1 {
        Vec::new()
    } else {
        fastnbt::to_bytes(&crate::belt_inventory::with_count(item, amount - 1)).ok()?
    };
    settle(ctx, pos, prior, next, &after, None)
}

pub(crate) fn pre_use(ctx: &PreUseRay<'_>) -> bool {
    let Some((pos, _)) = ctx.block else {
        return false;
    };
    let Some(prior) = ctx.world.block_state(pos) else {
        return false;
    };
    let current = known(prior);
    // Avoid decoding full stack components on world interactions unrelated to
    // this mechanic. The byte test is only a prefilter: the exact root item id
    // is still decoded below before selecting any operation.
    if current.is_none()
        && !ctx
            .stack_nbt
            .windows(ID.len())
            .any(|bytes| bytes == ID.as_bytes())
    {
        return false;
    }
    let Ok(stack) = fastnbt::from_bytes::<Value>(ctx.stack_nbt) else {
        return false;
    };
    let Some(item) = crate::processing_recipes::item_id(&stack) else {
        return false;
    };
    if item == ID {
        if !ctx.may_build {
            return true;
        }
        let Some(rail) = crate::CONTENT
            .get()
            .and_then(|content| content.describe_state(prior))
            .and_then(|selector| rail_base(&selector))
        else {
            if let Some(player) = ctx.player.as_player() {
                player.action_bar("Place your Cart Assembler on a rail block");
            }
            return true;
        };
        if install(ctx, pos, prior, &stack, rail).is_some() {
            if let Some(&effects) = crate::EFFECTS.get() {
                effects.play_sound(
                    ctx.world,
                    [
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 0.5,
                        f64::from(pos.z) + 0.5,
                    ],
                    "minecraft:block.stone.place",
                    moddedmc_api::effects::SOUND_BLOCKS,
                    1.0,
                    1.0,
                );
            }
        } else if let Some(player) = ctx.player.as_player() {
            player.action_bar("The Cart Assembler could not be installed here");
        }
        // Never let the generic catalog block-item path place a shell without
        // an installed rail, including when protection denies the transaction.
        return true;
    }
    let Some(current) = current else {
        return false;
    };
    if item == WRENCH && ctx.sneaking {
        if ctx.may_build {
            reclaim(ctx, pos, prior, current);
        }
        return true;
    }
    if item == WRENCH {
        if ctx.may_build
            && let Some(next) = crate::CONTENT
                .get()
                .and_then(|content| content.state(&current.rotated().selector()))
            && ctx.world.compare_state(pos, prior, next)
            && let Some(y) = pos.y.checked_sub(1)
        {
            ctx.world.update_neighbors(Pos { y, ..pos });
        }
        return true;
    }
    let Some(rail) = Rail::from_item(item) else {
        return false;
    };
    if !ctx.may_build || rail == current.rail {
        return true;
    }
    if swap(ctx, pos, prior, current, rail, &stack).is_some()
        && let Some(&effects) = crate::EFFECTS.get()
    {
        effects.play_sound(
            ctx.world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ],
            "minecraft:entity.item.pickup",
            SOUND_PLAYERS,
            1.0,
            1.0,
        );
    }
    true
}

fn settle_break(
    world: World<'_>,
    pos: Pos,
    current: u32,
    state: State,
    drops: &[Vec<u8>],
) -> BreakDecision {
    let replacement = if state.wet {
        "minecraft:water"
    } else {
        "minecraft:air"
    };
    let Some(replacement_state) = crate::CONTENT
        .get()
        .and_then(|content| content.state(replacement))
    else {
        return BreakDecision::Denied;
    };
    let Some(before) = world
        .entity_snapshot(pos)
        .filter(|snap| snap.state == current)
    else {
        return BreakDecision::Denied;
    };
    let stacks = drops.iter().map(Vec::as_slice).collect::<Vec<_>>();
    if block_output::require().is_ok_and(|output| {
        output.break_cells(
            world,
            &[CellEdit {
                position: pos,
                state: current,
                incarnation: before.incarnation,
                expected: Some(&before.nbt),
                replacement_state,
                replacement: None,
            }],
            0,
            &stacks,
            None,
        )
    }) {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}

pub(crate) fn player_break(event: &PlayerBreak<'_>) -> Option<BreakDecision> {
    let state = known(event.state)?;
    if !event.allowed || event.world.block_state(event.position) != Some(event.state) {
        return Some(BreakDecision::Denied);
    }
    let Some(game_mode) = mobs::require()
        .ok()
        .and_then(|mobs| mobs.game_mode(event.player))
    else {
        return Some(BreakDecision::Denied);
    };
    let drops = if event.drop_block && game_mode != 1 {
        let Some(slot) = event.player.player_selected_slot().filter(|slot| *slot < 9) else {
            return Some(BreakDecision::Denied);
        };
        let tool = event.player.player_inventory_stack(slot);
        let Some(drops) = event.world.block_drops(event.position, tool.as_deref()) else {
            return Some(BreakDecision::Denied);
        };
        drops
    } else {
        Vec::new()
    };
    Some(settle_break(
        event.world,
        event.position,
        event.state,
        state,
        &drops,
    ))
}

pub(crate) fn non_player_break(event: &NonPlayerBreak<'_>) -> Option<BreakDecision> {
    let state = known(event.state)?;
    let drops = if event.drop_items {
        // Preserve the actual native cause, including explosion radius and
        // any pending loot policy; do not re-roll this output after success.
        let Some(drops) = event.drops_at(event.position, event.state) else {
            return Some(BreakDecision::Denied);
        };
        drops
    } else {
        Vec::new()
    };
    Some(settle_break(
        event.world,
        event.position,
        event.state,
        state,
        &drops,
    ))
}

/// Vanilla BaseRailBlock checks RIGID support. The host face predicate is
/// FULL, so only admit the exact known unsupported case, not arbitrary
/// non-full collision shapes. A missing chunk is not empty support.
fn has_known_empty_support(world: World<'_>, pos: Pos) -> bool {
    let Some(y) = pos.y.checked_sub(1) else {
        return false;
    };
    world
        .block_state(Pos { y, ..pos })
        .and_then(|id| crate::CONTENT.get()?.describe_state(id))
        .is_some_and(|state| is_empty_support(&state))
}

fn is_empty_support(selector: &str) -> bool {
    let name = selector.split_once('[').map_or(selector, |(name, _)| name);
    matches!(
        name,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:water"
            | "minecraft:lava"
    )
}

pub(crate) fn event(world: World<'_>, event: &ContentEvent) {
    if !matches!(
        event.reason,
        content::LOADED | content::STATE_CHANGED | content::NEIGHBOR_CHANGED
    ) {
        return;
    }
    let Some(mut state) = known(event.state) else {
        return;
    };
    if matches!(event.reason, content::NEIGHBOR_CHANGED | content::LOADED)
        && world.block_state(event.position) == Some(event.state)
        && has_known_empty_support(world, event.position)
    {
        // Keep the native no-player drop policy and the already registered
        // Cart Assembler atomic removal/restitution callback.
        world.destroy(event.position, true);
        return;
    }
    let powered = world.has_neighbor_signal(event.position);
    if powered == state.powered {
        return;
    }
    state.powered = powered;
    if let Some(next) = crate::CONTENT
        .get()
        .and_then(|content| content.state(&state.selector()))
    {
        world.compare_state(event.position, event.state, next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paid_placement_has_the_registered_cart_block_entity_at_its_cell() {
        let pos = Pos { x: 3, y: 91, z: -7 };
        let nbt: Value = fastnbt::from_bytes(&placed_entity(pos, ID).unwrap()).unwrap();
        assert_eq!(
            nbt,
            fastnbt::nbt!({"id": "create:cart_assembler", "x": 3, "y": 91, "z": -7})
        );
    }

    #[test]
    fn only_known_empty_loaded_support_can_trigger_rail_loss() {
        for empty in [
            "minecraft:air",
            "minecraft:cave_air",
            "minecraft:void_air",
            "minecraft:water[level=4]",
            "minecraft:lava[level=0]",
        ] {
            assert!(is_empty_support(empty), "{empty}");
        }
        for not_proven_empty in [
            "",
            "minecraft:stone",
            "minecraft:glass",
            "minecraft:stone_slab[type=top,waterlogged=false]",
            "minecraft:stone_slab[type=bottom,waterlogged=false]",
            "another_mod:air",
        ] {
            assert!(!is_empty_support(not_proven_empty), "{not_proven_empty}");
        }
    }

    #[test]
    fn only_release_straight_rails_are_admitted_and_controller_keeps_direction() {
        assert_eq!(
            rail_base("minecraft:rail[shape=north_south,waterlogged=false]"),
            Some((Rail::Regular, false, None))
        );
        assert_eq!(
            rail_base("minecraft:detector_rail[powered=true,shape=east_west,waterlogged=false]"),
            Some((Rail::Detector, true, None))
        );
        assert_eq!(
            rail_base("create:controller_rail[backwards=true,shape=east_west,waterlogged=false]"),
            Some((Rail::Controller, true, Some(true)))
        );
        for invalid in [
            "minecraft:rail[shape=ascending_east,waterlogged=false]",
            "minecraft:rail[shape=south_east,waterlogged=false]",
            "minecraft:stone",
            "create:controller_rail[shape=east_west]",
        ] {
            assert!(rail_base(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn release_rotation_keeps_rail_and_water_and_cycles_signed_axis() {
        let start = State {
            rail: Rail::Activator,
            east_west: false,
            backwards: false,
            powered: true,
            wet: true,
        };
        let east = start.rotated();
        assert!(east.east_west && east.backwards);
        assert_eq!(
            east.selector(),
            "create:cart_assembler[backwards=true,powered=true,rail_type=activator_rail,shape=east_west,waterlogged=true]"
        );
        assert_eq!(east.rotated().rotated().rotated(), start);
        assert_eq!(
            installed_rail(east),
            "minecraft:activator_rail[powered=false,shape=east_west,waterlogged=false]"
        );
        assert_eq!(
            installed_rail(State {
                rail: Rail::Controller,
                ..east
            }),
            "create:controller_rail[backwards=true,shape=east_west,waterlogged=false]"
        );
        for rail in Rail::ALL {
            assert_eq!(Rail::from_item(rail.item()), Some(rail));
        }
        assert_eq!(Rail::from_item("minecraft:minecart"), None);
    }
}
