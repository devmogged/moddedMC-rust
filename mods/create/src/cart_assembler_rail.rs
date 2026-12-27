//! Rail selection, reversible orientation and redstone state for the Create
//! Cart Assembler shell. Mounted assembly/rail physics are deliberately separate.
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::CollisionContext,
    block_output::{self, BreakDecision, CellEdit, NonPlayerBreak, PlayerBreak},
    content::{self, CollisionBox, Content, ContentEvent, World},
    effects::SOUND_PLAYERS,
    interaction::{BlockUseResult, PreUseRay, UseBlock, UseOnBlock},
    mobs, multi_entity_cas,
    player_transactions::SlotEdit,
    stacks,
};
use std::{collections::HashMap, sync::OnceLock};

pub(crate) const ID: &str = "create:cart_assembler";
const WRENCH: &str = "create:wrench";

const UNIT_CUBE: CollisionBox = CollisionBox {
    min: [0.0; 3],
    max: [1.0; 3],
};

const fn rail_box([x0, y0, z0]: [i16; 3], [x1, y1, z1]: [i16; 3], east_west: bool) -> CollisionBox {
    if east_west {
        CollisionBox {
            min: [z0 as f64 / 16.0, y0 as f64 / 16.0, x0 as f64 / 16.0],
            max: [z1 as f64 / 16.0, y1 as f64 / 16.0, x1 as f64 / 16.0],
        }
    } else {
        CollisionBox {
            min: [x0 as f64 / 16.0, y0 as f64 / 16.0, z0 as f64 / 16.0],
            max: [x1 as f64 / 16.0, y1 as f64 / 16.0, z1 as f64 / 16.0],
        }
    }
}

/// Create 6.0.10 AllShapes.CART_ASSEMBLER, authored along the north-south axis.
pub(super) fn register_shape(
    content: Content,
    registry: &mut Registry<'_>,
    properties: &str,
) -> Result<(), RegistrationError> {
    let east_west = properties.split(',').any(|part| part == "shape=east_west");
    let outline = [
        rail_box([0, 12, 0], [16, 16, 16], east_west),
        rail_box([-2, 0, 1], [18, 14, 15], east_west),
    ];
    let callback = if east_west {
        movement_shape::<true>
    } else {
        movement_shape::<false>
    };
    let selector = format!("{ID}[{properties}]");
    content.set_state_shapes(registry, &selector, &[UNIT_CUBE], &outline, Some(callback))?;
    // The logical client catalog has a separate player projection of the
    // exact native contextual shape. Leave the ordinary cube, outline and
    // every non-player movement callback unchanged.
    if content.client_player_collision_available() {
        content.set_client_player_collision(registry, &selector, &[player_collision(east_west)])?;
    }
    Ok(())
}

const fn player_collision(east_west: bool) -> CollisionBox {
    rail_box([0, 0, 1], [16, 16, 15], east_west)
}

unsafe extern "C" fn movement_shape<const EAST_WEST: bool>(
    context: *const CollisionContext,
    out: *mut CollisionBox,
    capacity: usize,
) -> usize {
    // SAFETY: the host lends a context and at most capacity writable boxes.
    let Some(context) = (unsafe { context.as_ref() }) else {
        return usize::MAX;
    };
    if context.is_player {
        if capacity != 0 && !out.is_null() {
            // SAFETY: this call has supplied at least one output box.
            unsafe { out.write(player_collision(EAST_WEST)) };
        }
        return 1;
    }
    // SAFETY: the borrowed entity is only used during this shape query.
    let live = unsafe { context.world_and_entity() };
    if live.is_some_and(|(_, entity)| {
        matches!(
            entity.registry_id(),
            "minecraft:minecart"
                | "minecraft:chest_minecart"
                | "minecraft:furnace_minecart"
                | "minecraft:hopper_minecart"
                | "minecraft:tnt_minecart"
                | "minecraft:spawner_minecart"
                | "minecraft:command_block_minecart"
        )
    }) {
        0
    } else {
        usize::MAX
    }
}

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

pub(crate) fn schematic_ingredient(state_id: u32) -> Option<&'static str> {
    Some(known(state_id)?.rail.item())
}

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

/// The casing supplies the geometry; its fitted rail supplies the action. In
/// particular, a Detector Rail reads the cart, not the casing's redstone flag.
#[derive(Clone, Copy)]
pub(super) struct PassageRail(State);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CartAction {
    Pass,
    Mount,
    MountAccelerate,
    MountDirected,
    Demount,
    DemountBrake,
}

pub(super) fn passage_rail(state_id: u32) -> Option<PassageRail> {
    known(state_id).map(PassageRail)
}

impl PassageRail {
    pub(super) fn axis(self) -> u8 {
        u8::from(!self.0.east_west)
    }

    pub(super) fn heading(self) -> u8 {
        // Counterclockwise quarter turns from north in the horizontal plane.
        match (self.0.east_west, self.0.backwards) {
            (false, false) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (true, true) => 3,
        }
    }

    pub(super) fn action(self, occupied: bool) -> CartAction {
        use CartAction::{Demount, DemountBrake, Mount, MountAccelerate, MountDirected, Pass};
        match (self.0.rail, self.0.powered, occupied) {
            (Rail::Activator, false, _) => Pass,
            (Rail::Activator, true, _) | (Rail::Detector, _, true) | (Rail::Regular, false, _) => {
                Demount
            }
            (Rail::Controller | Rail::Powered, false, _) => DemountBrake,
            (Rail::Controller, true, _) => MountDirected,
            (Rail::Detector, _, false) | (Rail::Powered, true, _) => MountAccelerate,
            (Rail::Regular, true, _) => Mount,
        }
    }

    /// Acceleration is a one-time native passage action, not a continuously
    /// running motor. The braking vector aims at the rail centre on X and Z.
    pub(super) fn apply_motion(
        self,
        world: World<'_>,
        pos: Pos,
        cart: moddedmc_api::entities::Entity<'_>,
        action: CartAction,
    ) {
        use moddedmc_api::entities::{EntityChange, SET_MOTION};
        if matches!(
            action,
            CartAction::Pass | CartAction::Mount | CartAction::Demount
        ) {
            return;
        }
        let Some(view) = cart.view() else { return };
        let max_speed = f64::from(if cart.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0 {
            0.2_f32
        } else {
            0.4_f32
        }); // NeoForge IBaseRailBlockExtension#getRailMaxSpeed, ordinary cart.
        let axis = if self.0.east_west { 0 } else { 2 };
        let motion = match action {
            CartAction::DemountBrake => [
                (f64::from(pos.x) + 0.5 - view.position[0]) / 16.0,
                0.0,
                (f64::from(pos.z) + 0.5 - view.position[2]) / 16.0,
            ],
            CartAction::MountDirected => {
                let mut next = [0.0; 3];
                next[axis] = if self.0.backwards {
                    max_speed
                } else {
                    -max_speed
                };
                next
            }
            CartAction::MountAccelerate => {
                if view.motion[0].hypot(view.motion[1]).hypot(view.motion[2]) <= 1.0 / 128.0 {
                    return;
                }
                let mut sign = view.motion[axis].signum();
                if view.motion[axis] == 0.0 {
                    sign = 0.0;
                }
                // Iterate.directionsInAxis checks east then west, or south then north.
                // Each conductor points the free-running kick away from its own face.
                for offset in [1_i32, -1] {
                    let mut side = pos;
                    if self.0.east_west {
                        side.x += offset;
                    } else {
                        side.z += offset;
                    }
                    match world.redstone_conductor(side) {
                        Some(true) => sign = -f64::from(offset),
                        Some(false) => {}
                        None => return,
                    }
                }
                if sign == 0.0 {
                    return;
                }
                let mut next = [0.0; 3];
                next[axis] = sign * max_speed;
                next
            }
            _ => return,
        };
        cart.change(&EntityChange {
            mask: SET_MOTION,
            motion,
            ..EntityChange::default()
        });
    }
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

/// An ordinary singleton Cart Assembler may only install through the
/// validated rail ray above. If that callback was not admitted, refuse the
/// ordinary item-use fallback before it can place a default catalog shell.
/// The exact staged and selected main-hand images and empty offhand bound
/// this path; other hands/modes retain their existing routing.
pub(crate) fn refuse_unmatched_install(ctx: &UseOnBlock<'_>) -> bool {
    if ctx.item != ID || ctx.creative || ctx.sneaking || ctx.stack.count() != 1 {
        return false;
    }
    let Some(player) = ctx.player else {
        return false;
    };
    if mobs::require().ok().and_then(|mobs| mobs.game_mode(player)) != Some(0)
        || player.player_inventory_item(40).is_some()
    {
        return false;
    }
    let Some(selected) = player.player_selected_slot().filter(|slot| *slot < 9) else {
        return false;
    };
    let (Some(staged), Some(held)) =
        (ctx.stack.read(), player.player_inventory_stack(selected))
    else {
        return false;
    };
    staged == held
}

/// A rail exchange only commits at the server-validated hit above the physical hand.
/// When a client predicts a different carrier face, do not let vanilla place its
/// paid rail next to this shell. No slot, world cell or drop belongs to this path.
pub(crate) fn refuse_unmatched_exchange(ctx: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !ctx.with_item || known(ctx.state).is_none() {
        return None;
    }
    let stack = fastnbt::from_bytes::<Value>(&ctx.stack.read()?).ok()?;
    Rail::from_item(crate::processing_recipes::item_id(&stack)?)?;
    Some(BlockUseResult::Consume)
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

/// Vanilla SupportType.RIGID requires the outer two-sixteenths of the top
/// face, not the entire face or the central contact patch.
fn rigid_support(world: World<'_>, pos: Pos) -> Option<bool> {
    let y = pos.y.checked_sub(1)?;
    let face = world.support_face_shape(Pos { y, ..pos }, 1)?;
    Some(covers_rim(&face))
}

fn covers_rim(face: &[CollisionBox]) -> bool {
    [
        [0.0, 0.125, 0.0, 1.0],
        [0.875, 1.0, 0.0, 1.0],
        [0.125, 0.875, 0.0, 0.125],
        [0.125, 0.875, 0.875, 1.0],
    ]
    .into_iter()
    .all(|region| covers_region(face, region))
}

/// Break the rectangle into strips at the actual voxel boundaries. A strip
/// is supported only when its Z intervals join across the entire required rim.
fn covers_region(face: &[CollisionBox], [xmin, xmax, zmin, zmax]: [f64; 4]) -> bool {
    let mut edges = vec![xmin, xmax];
    for bounds in face {
        if bounds.max[2] > zmin && bounds.min[2] < zmax {
            edges.extend([
                bounds.min[0].clamp(xmin, xmax),
                bounds.max[0].clamp(xmin, xmax),
            ]);
        }
    }
    edges.sort_unstable_by(f64::total_cmp);
    edges.dedup();
    edges.windows(2).all(|strip| {
        let mut reached = zmin;
        while reached < zmax {
            let next = face
                .iter()
                .filter(|bounds| {
                    bounds.min[0] <= strip[0]
                        && bounds.max[0] >= strip[1]
                        && bounds.min[2] <= reached
                })
                .fold(reached, |next, bounds| next.max(bounds.max[2]));
            if next <= reached {
                return false;
            }
            reached = next;
        }
        true
    })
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
        && rigid_support(world, event.position) == Some(false)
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
    fn fitted_rail_selects_the_release_action_whenever_a_cart_passes() {
        use CartAction::{Demount, DemountBrake, Mount, MountAccelerate, MountDirected, Pass};
        for (rail, unpowered, powered) in [
            (Rail::Regular, [Demount; 2], [Mount; 2]),
            (Rail::Powered, [DemountBrake; 2], [MountAccelerate; 2]),
            (Rail::Controller, [DemountBrake; 2], [MountDirected; 2]),
            (Rail::Activator, [Pass; 2], [Demount; 2]),
            (
                Rail::Detector,
                [MountAccelerate, Demount],
                [MountAccelerate, Demount],
            ),
        ] {
            for (power, expected) in [(false, unpowered), (true, powered)] {
                let shell = PassageRail(State {
                    rail,
                    powered: power,
                    east_west: true,
                    backwards: false,
                    wet: false,
                });
                assert_eq!([shell.action(false), shell.action(true)], expected);
            }
        }
    }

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
    fn both_rail_axes_keep_the_released_player_only_end_gaps() {
        let north_south = player_collision(false);
        assert_eq!(north_south.min, [0., 0., 1. / 16.]);
        assert_eq!(north_south.max, [1., 1., 15. / 16.]);
        let east_west = player_collision(true);
        assert_eq!(east_west.min, [1. / 16., 0., 0.]);
        assert_eq!(east_west.max, [15. / 16., 1., 1.]);
        assert_eq!(UNIT_CUBE.min, [0.; 3]);
        assert_eq!(UNIT_CUBE.max, [1.; 3]);
    }

    #[test]
    fn a_joined_outer_rim_supports_a_cart_assembler_without_a_center() {
        let rim = [
            rail_box([0, 0, 0], [2, 16, 16], false),
            rail_box([14, 0, 0], [16, 16, 16], false),
            rail_box([2, 0, 0], [14, 16, 2], false),
            rail_box([2, 0, 14], [14, 16, 16], false),
        ];
        assert!(covers_rim(&rim));
        assert!(covers_rim(&[UNIT_CUBE]));
        assert!(!covers_rim(&rim[..3]));
        assert!(!covers_rim(&[rail_box([2, 0, 2], [14, 16, 14], false)]));
        assert!(!covers_rim(&[]));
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
