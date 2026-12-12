//! BottledCloudModule acquisition, placement, recollection and lifetime (Quark 4.1-490).
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::CollisionBox,
    block_entity_presentation::{self, Presentation},
    block_output::CellEdit,
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Block, BlockMaterial, Content, State, World, WorldExtension},
    effects::{self, SOUND_BLOCKS},
    entities::{self, EntitiesExtension},
    interaction::{
        self, BlockUseResult, InteractionExtension, ItemUse, ItemUseResult, ItemUseStagePhase,
        UseBlock,
    },
    multi_entity_cas, native_item_use,
    player_transactions::SlotEdit,
    resources,
    stacks::{self, StacksExtension},
};

const CONFIG: &str = "bottled-cloud.json";
const BOTTLE: &str = "minecraft:glass_bottle";
const CLOUD: &str = "quark:bottled_cloud";
pub(crate) const BLOCK: &str = "quark:cloud";
const LIFETIME: i32 = 200;
const ADVANCEMENT: &str = "quark:advancement/content/get_bottled_cloud.json";

#[derive(Clone, Copy)]
struct Levels {
    bottom: i32,
    top: i32,
}

impl Levels {
    fn from_config(config: Option<&serde_json::Value>) -> Self {
        let value = |key, default| {
            config
                .and_then(|config| config.get(key)?.as_i64())
                .and_then(|number| i32::try_from(number).ok())
                .unwrap_or(default)
        };
        Self {
            bottom: value("cloudLevelBottom", 191),
            top: value("cloudLevelTop", 196),
        }
    }

    fn admits(self, y: f64) -> bool {
        y > f64::from(self.bottom) && y < f64::from(self.top)
    }
}

static LEVELS: OnceLock<Levels> = OnceLock::new();
static STATES: OnceLock<(u32, u32)> = OnceLock::new();
static PRESENTATION: OnceLock<Presentation> = OnceLock::new();

pub(crate) fn require(content: Content, physics: BlockPhysics) -> Result<(), InterfaceUnavailable> {
    if crate::module_enabled(CONFIG) {
        native_item_use::require()?;
        let _ = PRESENTATION.set(block_entity_presentation::require()?);
        content.require_active_entity_tick_end()?;
        content.require_block_itemless()?;
        content.require_state_shapes()?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::ContentEntityReplacement)?;
        content.require_extension(WorldExtension::OutlineWithFluids)?;
        physics.require_state_predicates()?;
        entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
        entities::require()?.require_extension(EntitiesExtension::PlayerFlight)?;
        entities::require()?.require_extension(EntitiesExtension::MobGeometry)?;
        entities::require()?.require_extension(EntitiesExtension::CombatEffects)?;
        entities::require()?.require_extension(EntitiesExtension::MayBuild)?;
        interaction::require()?.require_extension(InteractionExtension::ItemUseStages)?;
        effects::require()?.require_game_events()?;
        stacks::require()?.require_extension(StacksExtension::Match)?;
        multi_entity_cas::require_player_cells()?;
        interaction::require_block_replacement_selection()?;
        let config = std::fs::read_to_string(moddedmc_api::data_dir().join(CONFIG))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        let _ = LEVELS.set(Levels::from_config(config.as_ref()));
    }
    Ok(())
}

pub(crate) fn active() -> bool {
    LEVELS.get().is_some()
}

pub(crate) fn is_item(item: &str) -> bool {
    active() && item == CLOUD
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if LEVELS.get().is_none() {
        return resources::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .disable_pack_resource(reg, ADVANCEMENT);
    }
    native_item_use::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_use(reg, &[BOTTLE], collect)?;
    content.add_block(
        reg,
        &Block {
            id: BLOCK,
            display_name: "Cloud",
            entity: BLOCK,
            item_model: "",
            states: &[State {
                properties: "",
                physical: "minecraft:light[level=0,waterlogged=false]",
                model: "quark:block/cloud_carrier",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: crate::IDENTITY,
                shape: &[],
            }],
        },
        None,
    )?;
    content.set_block_itemless(reg, BLOCK, Some(CLOUD))?;
    content.set_block_material(
        reg,
        BLOCK,
        &BlockMaterial {
            template: "minecraft:glass",
            hardness: Some(0.0),
            map_color: Some("clay"),
        },
    )?;
    physics.set(reg, BLOCK, 0.0, 0.0, false, "minecraft:powder_snow")?;
    content.set_state_shapes(
        reg,
        BLOCK,
        &[],
        &[CollisionBox {
            min: [0.0; 3],
            max: [1.0; 3],
        }],
        None,
    )?;
    physics.set_state_predicates(
        reg,
        BLOCK,
        StatePredicates {
            piston: Some(PistonReaction::Block),
            opacity: Some(0),
            solid: Some(false),
            conductor: Some(false),
            solid_render: Some(false),
            can_occlude: Some(false),
        },
    )
}

fn states() -> Option<(u32, u32)> {
    if let Some(states) = STATES.get() {
        return Some(*states);
    }
    let content = crate::CONTENT.get()?;
    let states = (content.state(BLOCK)?, content.state("minecraft:air")?);
    Some(*STATES.get_or_init(|| states))
}

pub(crate) fn is_cloud(state: u32) -> bool {
    active() && states().is_some_and(|(cloud, _)| cloud == state)
}

enum Next {
    Update(Vec<u8>, i32),
    Expire,
}

fn next(nbt: &[u8]) -> Option<Next> {
    let mut fields: HashMap<String, Value> = fastnbt::from_bytes(nbt).ok()?;
    let remaining = match fields.get("liveTime") {
        None => LIFETIME,
        Some(Value::Int(value)) => *value,
        _ => return None,
    };
    if remaining <= 0 {
        return Some(Next::Expire);
    }
    fields.insert("liveTime".into(), Value::Int(remaining - 1));
    Some(Next::Update(
        fastnbt::to_bytes(&fields).ok()?,
        remaining - 1,
    ))
}

fn present(world: World<'_>, pos: Pos, incarnation: u64, remaining: i32) {
    if let Some(presentation) = PRESENTATION.get() {
        let descriptor = serde_json::json!({"timed_model": {
            "model": "quark:moddedmc/parts/cloud", "incarnation": incarnation.to_string(),
            "remaining": remaining.clamp(0, LIFETIME), "lifetime": LIFETIME,
            "amplitude": 10, "frequency": 0.2, "cloud": true
        }});
        presentation.publish(world, pos, 64, &descriptor.to_string());
    }
}

pub(crate) fn tick(world: World<'_>, pos: Pos, state: u32, incarnation: u64) {
    let Some((cloud, air)) = states() else {
        return;
    };
    if state != cloud {
        return;
    }
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return;
    };
    if snapshot.state != state || snapshot.incarnation != incarnation {
        return;
    }
    match next(&snapshot.nbt) {
        Some(Next::Update(nbt, remaining)) => {
            if world.compare_entity(pos, &snapshot, &nbt) {
                present(world, pos, incarnation, remaining);
            }
        }
        Some(Next::Expire) => {
            world.compare_replace_entity(pos, &snapshot, air, None);
        }
        None => {}
    }
}

fn collect(action: &native_item_use::Use<'_>) -> bool {
    let Some((levels, player)) = LEVELS.get().zip(action.player.view()) else {
        return false;
    };
    if !levels.admits(player.position[1]) {
        return false;
    }
    let Ok(output) = fastnbt::to_bytes(&fastnbt::nbt!({"id": CLOUD, "count": 1i32})) else {
        return false;
    };
    // The release shrinks the physical bottle in both survival and creative,
    // then inserts one fresh bottled cloud (or drops it if the inventory is full).
    action.exchange(&output, true)
}

fn stack_fields(bytes: &[u8]) -> Option<HashMap<String, Value>> {
    fastnbt::from_bytes(bytes).ok()
}

fn stack_is(bytes: &[u8], id: &str) -> bool {
    stack_fields(bytes)
        .is_some_and(|fields| matches!(fields.get("id"), Some(Value::String(item)) if item == id))
}

fn change_count(bytes: &[u8], delta: i32) -> Option<Vec<u8>> {
    let mut fields = stack_fields(bytes)?;
    let Value::Int(count) = fields.get_mut("count")? else {
        return None;
    };
    *count = count.checked_add(delta)?;
    match *count {
        0 => Some(Vec::new()),
        1.. => fastnbt::to_bytes(&fields).ok(),
        _ => None,
    }
}

// CloudBlock.fillBottle starts its scan at the selected slot (or zero
// after replacement), rather than at the interacting hand.
fn debit_bottle(slots: &mut [Vec<u8>], start: usize) -> Option<bool> {
    if let Some(slot) = slots
        .get_mut(start..)?
        .iter_mut()
        .find(|s| stack_is(s, BOTTLE))
    {
        *slot = change_count(slot, -1)?;
        Some(true)
    } else {
        Some(false)
    }
}

// Inventory.add prefers a matching selected/offhand stack, then matching
// main inventory stacks, then the first empty main inventory slot.
fn insert_item(
    slots: &mut [Vec<u8>],
    selected: usize,
    id: &str,
    output: &[u8],
    can_merge: impl Fn(&[u8], &[u8]) -> bool,
) -> Option<bool> {
    for slot in [selected, 40].into_iter().chain(0..36) {
        let existing = slots.get_mut(slot)?;
        if stack_is(existing, id) && can_merge(existing, output) {
            *existing = change_count(existing, 1)?;
            return Some(true);
        }
    }
    if let Some(empty) = slots.get_mut(..36)?.iter_mut().find(|s| s.is_empty()) {
        *empty = output.to_vec();
        return Some(true);
    }
    Some(false)
}

fn cell_state(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut state = [0];
    world.read(&[pos], &mut state).then_some(state[0])
}

fn is_air(state: u32) -> bool {
    crate::CONTENT.get().is_some_and(|content| {
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
            .iter()
            .any(|id| content.state(id) == Some(state))
    })
}

fn adjacent(pos: Pos, face: u8) -> Option<Pos> {
    let [dx, dy, dz] = *[
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(face))?;
    Some(Pos {
        x: pos.x.checked_add(dx)?,
        y: pos.y.checked_add(dy)?,
        z: pos.z.checked_add(dz)?,
    })
}

fn placement_inventory(
    slots: &mut [Vec<u8>],
    selected: usize,
    hand: usize,
    creative: bool,
    bottle: &[u8],
    can_merge: impl Fn(&[u8], &[u8]) -> bool,
) -> Option<bool> {
    if creative {
        return Some(false);
    }
    let held = slots.get_mut(hand)?;
    *held = change_count(held, -1)?;
    if held.is_empty() {
        *held = bottle.to_vec();
        return Some(false);
    }
    insert_item(slots, selected, BOTTLE, bottle, can_merge).map(|inserted| !inserted)
}

pub(crate) fn place(event: &mut ItemUse<'_, ItemUseStagePhase>) -> ItemUseResult {
    if event.phase != ItemUseStagePhase::Start || !is_item(event.item) {
        return ItemUseResult::Pass;
    }
    if try_place(event).unwrap_or(false) {
        ItemUseResult::Handled
    } else {
        ItemUseResult::Pass
    }
}

fn try_place(event: &ItemUse<'_, ItemUseStagePhase>) -> Option<bool> {
    let player = event.player?;
    if !player.may_build() {
        return None;
    }
    let view = player.view()?;
    let mut eye = view.position;
    eye[1] += player.eye_height()?;
    let range = player.attribute_value("minecraft:entity_interaction_range")?;
    if !range.is_finite() || range <= 0.0 {
        return None;
    }
    // The host's start hit is on the packet's look ray. Recover the direction
    // from that point, then trace again with Zeta's entity range and Fluid.ANY.
    let delta: [f64; 3] = std::array::from_fn(|i| event.hit[i] - eye[i]);
    let length = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
    let direction = if length.is_finite() && length > 1e-9 {
        delta.map(|d| d / length)
    } else {
        let yaw = f64::from(view.yaw).to_radians();
        let pitch = f64::from(view.pitch).to_radians();
        [
            -yaw.sin() * pitch.cos(),
            -pitch.sin(),
            yaw.cos() * pitch.cos(),
        ]
    };
    let end = std::array::from_fn(|i| eye[i] + direction[i] * range);
    let hit = event.world.outline_with_fluids(eye, end)?;
    let mut pos = hit.block;
    let mut before_state = cell_state(event.world, pos)?;
    if !is_air(before_state) {
        pos = adjacent(pos, hit.face)?;
        before_state = cell_state(event.world, pos)?;
    }
    if !is_air(before_state) {
        return None;
    }
    let selected = usize::try_from(player.player_selected_slot()?).ok()?;
    if selected >= 9 {
        return None;
    }
    let hand = if event.main_hand { selected } else { 40 };
    let other = if event.main_hand { 40 } else { selected };
    let mut before: Vec<Vec<u8>> = (0..41)
        .map(|slot| player.player_inventory_stack(slot).unwrap_or_default())
        .collect();
    before[hand] = event.stack.read()?;
    before[other] = event.other_hand.read().unwrap_or_default();
    if !stack_is(&before[hand], CLOUD) {
        return None;
    }
    let mut after = before.clone();
    let bottle = fastnbt::to_bytes(&fastnbt::nbt!({"id": BOTTLE, "count": 1i32})).ok()?;
    let stacks = stacks::require().ok()?;
    let overflow = placement_inventory(
        &mut after,
        selected,
        hand,
        event.creative,
        &bottle,
        |a, b| {
            stacks
                .info(a)
                .is_some_and(|info| info.count < info.max_count)
                && stacks.matches_components(a, b, true, true) == Some(true)
        },
    )?;
    let edits: Vec<_> = before
        .iter()
        .zip(&after)
        .enumerate()
        .filter(|(slot, (old, new))| *slot == hand || old != new)
        .map(|(slot, (expected, replacement))| SlotEdit {
            slot: slot as u32,
            expected,
            replacement,
        })
        .collect();
    let nbt = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": BLOCK, "x": pos.x, "y": pos.y, "z": pos.z, "liveTime": LIFETIME
    }))
    .ok()?;
    let cell = CellEdit {
        position: pos,
        state: before_state,
        incarnation: 0,
        expected: None,
        replacement_state: states()?.0,
        replacement: Some(&nbt),
    };
    let drops = [bottle.as_slice()];
    let committed = multi_entity_cas::require_player_cells().ok()?.compare(
        event.world,
        player,
        &edits,
        &[cell],
        if overflow { &drops } else { &[] },
    );
    if committed {
        if let Some(snapshot) = event.world.entity_snapshot(pos) {
            present(event.world, pos, snapshot.incarnation, LIFETIME);
        }
        let center = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ];
        event
            .world
            .emit_game_event("minecraft:block_place", center, Some(player.id()));
        if let Ok(effects) = effects::require() {
            effects.play_sound(
                event.world,
                center,
                "minecraft:entity.wind_charge.wind_burst",
                SOUND_BLOCKS,
                0.3,
                1.4,
            );
        }
        if let Ok(interaction) = interaction::require() {
            interaction.refresh_cooldown(player, CLOUD, 10);
        }
    }
    Some(committed)
}

pub(crate) fn use_block(event: &UseBlock<'_>) -> BlockUseResult {
    if !is_cloud(event.state) {
        return BlockUseResult::Pass;
    }
    if !event.with_item {
        return BlockUseResult::Fail;
    }
    let Some(held) = event.stack.read() else {
        return BlockUseResult::Fail;
    };
    let replacement = if stack_is(&held, BOTTLE) {
        None
    } else {
        // CloudBlock's placement context forces replaceClicked and preserves the actual hit.
        let pos = event.position;
        let hit = [pos.x, pos.y, pos.z];
        let absolute = std::array::from_fn(|i| f64::from(hit[i]) + f64::from(event.hit[i]));
        let Some(selection) = interaction::require_block_replacement_selection()
            .ok()
            .and_then(|selector| selector.select(event, pos, absolute))
        else {
            return BlockUseResult::Pass;
        };
        Some(selection)
    };
    if exchange_cloud(event, held, replacement).unwrap_or(false) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

fn exchange_cloud(
    event: &UseBlock<'_>,
    held: Vec<u8>,
    replacement: Option<interaction::SelectedBlockReplacement>,
) -> Option<bool> {
    let player = event.player?;
    let selected = usize::try_from(player.player_selected_slot()?).ok()?;
    if selected >= 9 {
        return None;
    }
    let hand = if event.main_hand { selected } else { 40 };
    let snapshot = event.world.entity_snapshot(event.position)?;
    let (cloud, air) = states()?;
    if snapshot.state != cloud || event.state != cloud {
        return None;
    }
    let mut before: Vec<Vec<u8>> = (0..41)
        .map(|slot| player.player_inventory_stack(slot).unwrap_or_default())
        .collect();
    // Guard the callback's exact held stack as well as every changed slot.
    before[hand] = held;
    let mut after = before.clone();
    let output = fastnbt::to_bytes(&fastnbt::nbt!({"id": CLOUD, "count": 1i32})).ok()?;
    let stacks = stacks::require().ok()?;
    let overflow = exchange_inventory(
        &mut after,
        selected,
        hand,
        replacement.is_some(),
        event.creative,
        &output,
        |existing, output| {
            stacks
                .info(existing)
                .is_some_and(|info| info.count < info.max_count)
                && stacks.matches_components(existing, output, true, true) == Some(true)
        },
    )?;
    let edits: Vec<_> = before
        .iter()
        .zip(&after)
        .enumerate()
        .filter(|(slot, (old, new))| *slot == hand || old != new)
        .map(|(slot, (expected, replacement))| SlotEdit {
            slot: slot as u32,
            expected,
            replacement,
        })
        .collect();
    let cell = CellEdit {
        position: event.position,
        state: cloud,
        incarnation: snapshot.incarnation,
        expected: Some(&snapshot.nbt),
        replacement_state: replacement.as_ref().map_or(air, |selected| selected.state),
        replacement: replacement
            .as_ref()
            .and_then(|selected| selected.entity.as_deref()),
    };
    let drops = [output.as_slice()];
    let committed = multi_entity_cas::require_player_cells().ok()?.compare(
        event.world,
        player,
        &edits,
        &[cell],
        if overflow { &drops } else { &[] },
    );
    if committed
        && let Some(replacement) = replacement
        && let Ok(effects) = effects::require()
    {
        let pos = event.position;
        effects.play_sound(
            event.world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ],
            &format!("minecraft:{}", replacement.place_sound),
            SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
    Some(committed)
}

fn exchange_inventory(
    slots: &mut [Vec<u8>],
    selected: usize,
    hand: usize,
    replacing: bool,
    creative: bool,
    cloud: &[u8],
    can_merge: impl Fn(&[u8], &[u8]) -> bool,
) -> Option<bool> {
    if replacing {
        if creative {
            return Some(false);
        }
        let held = slots.get_mut(hand)?;
        *held = change_count(held, -1)?;
    }
    let start = if replacing { 0 } else { selected };
    if !debit_bottle(slots, start)? {
        return Some(false);
    }
    insert_item(slots, selected, CLOUD, cloud, can_merge).map(|inserted| !inserted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifetime_counts_down_to_zero_then_expires_on_the_next_tick() {
        let mut nbt = fastnbt::to_bytes(&fastnbt::nbt!({"unrelated": 7i32})).unwrap();
        for remaining in (0..LIFETIME).rev() {
            let Some(Next::Update(updated, actual)) = next(&nbt) else {
                panic!("cloud expired before reaching zero");
            };
            assert_eq!(actual, remaining);
            let fields: HashMap<String, Value> = fastnbt::from_bytes(&updated).unwrap();
            assert_eq!(fields.get("liveTime"), Some(&Value::Int(remaining)));
            assert_eq!(fields.get("unrelated"), Some(&Value::Int(7)));
            nbt = updated;
        }
        assert!(matches!(next(&nbt), Some(Next::Expire)));
    }

    #[test]
    fn saved_lifetime_resumes_without_resetting() {
        let nbt = fastnbt::to_bytes(&fastnbt::nbt!({"liveTime": 3i32})).unwrap();
        let Some(Next::Update(updated, remaining)) = next(&nbt) else {
            panic!("saved cloud should still be alive");
        };
        assert_eq!(remaining, 2);
        let fields: HashMap<String, Value> = fastnbt::from_bytes(&updated).unwrap();
        assert_eq!(fields.get("liveTime"), Some(&Value::Int(2)));
        let negative = fastnbt::to_bytes(&fastnbt::nbt!({"liveTime": -1i32})).unwrap();
        assert!(matches!(next(&negative), Some(Next::Expire)));
    }

    #[test]
    fn cloud_band_uses_strict_fractional_player_height_and_release_defaults() {
        let levels = Levels::from_config(None);
        for y in [190.9, 191.0, 196.0, 196.1, f64::NAN] {
            assert!(!levels.admits(y));
        }
        for y in [191.0001, 193.0, 195.9999] {
            assert!(levels.admits(y));
        }
    }

    #[test]
    fn config_changes_the_band_without_reordering_the_bounds() {
        let config = serde_json::json!({"cloudLevelBottom": 80, "cloudLevelTop": 83});
        let levels = Levels::from_config(Some(&config));
        assert!(levels.admits(81.5));
        assert!(!levels.admits(193.0));
        let config = serde_json::json!({"cloudLevelBottom": 83, "cloudLevelTop": 80});
        assert!(!Levels::from_config(Some(&config)).admits(81.5));
    }

    fn item(id: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": count})).unwrap()
    }

    #[test]
    fn recollection_debits_first_bottle_at_or_after_selected_slot() {
        let mut slots = vec![Vec::new(); 41];
        slots[0] = item(BOTTLE, 8);
        slots[5] = item(BOTTLE, 2);
        slots[40] = item(BOTTLE, 3);
        assert_eq!(debit_bottle(&mut slots, 4), Some(true));
        assert_eq!(stack_fields(&slots[5]).unwrap()["count"], Value::Int(1));
        assert_eq!(stack_fields(&slots[0]).unwrap()["count"], Value::Int(8));
        assert_eq!(debit_bottle(&mut slots, 6), Some(true));
        assert_eq!(stack_fields(&slots[40]).unwrap()["count"], Value::Int(2));
        assert_eq!(debit_bottle(&mut slots, 5), Some(true));
        assert!(slots[5].is_empty());
    }

    #[test]
    fn cloud_output_uses_existing_stack_or_main_empty_slot_and_reports_overflow() {
        let mut slots = vec![item("minecraft:stone", 64); 41];
        let cloud = item(CLOUD, 1);
        assert_eq!(
            insert_item(&mut slots, 3, CLOUD, &cloud, |_, _| true),
            Some(false)
        );
        slots[40] = item(CLOUD, 2);
        slots[3] = item(CLOUD, 5);
        assert_eq!(
            insert_item(&mut slots, 3, CLOUD, &cloud, |_, _| true),
            Some(true)
        );
        assert_eq!(stack_fields(&slots[3]).unwrap()["count"], Value::Int(6));
        slots[7].clear();
        assert_eq!(
            insert_item(&mut slots, 3, CLOUD, &cloud, |_, _| false),
            Some(true)
        );
        assert_eq!(slots[7], cloud);
    }

    #[test]
    fn placement_returns_bottle_to_empty_hand_or_inventory_and_preserves_creative() {
        let bottle = item(BOTTLE, 1);
        let mut slots = vec![item("minecraft:stone", 64); 41];
        slots[40] = item(CLOUD, 1);
        assert_eq!(
            placement_inventory(&mut slots, 4, 40, false, &bottle, |_, _| false),
            Some(false)
        );
        assert_eq!(slots[40], bottle);
        slots[4] = item(CLOUD, 3);
        assert_eq!(
            placement_inventory(&mut slots, 4, 4, true, &bottle, |_, _| false),
            Some(false)
        );
        assert_eq!(stack_fields(&slots[4]).unwrap()["count"], Value::Int(3));
        slots[40] = item("minecraft:stone", 64);
        assert_eq!(
            placement_inventory(&mut slots, 4, 4, false, &bottle, |_, _| false),
            Some(true)
        );
        assert_eq!(stack_fields(&slots[4]).unwrap()["count"], Value::Int(2));
        slots[7].clear();
        assert_eq!(
            placement_inventory(&mut slots, 4, 4, false, &bottle, |_, _| false),
            Some(false)
        );
        assert_eq!(slots[7], bottle);
        assert_eq!(stack_fields(&slots[4]).unwrap()["count"], Value::Int(1));
    }

    #[test]
    fn replacing_cloud_debits_block_and_first_bottle_except_in_creative() {
        let cloud = item(CLOUD, 1);
        let mut slots = vec![Vec::new(); 41];
        slots[0] = item(BOTTLE, 2);
        slots[5] = item(BOTTLE, 3);
        slots[6] = item("minecraft:oak_log", 2);
        let before = slots.clone();
        assert_eq!(
            exchange_inventory(&mut slots, 6, 6, true, true, &cloud, |_, _| false),
            Some(false)
        );
        assert_eq!(slots, before);
        assert_eq!(
            exchange_inventory(&mut slots, 6, 6, true, false, &cloud, |_, _| false),
            Some(false)
        );
        assert_eq!(stack_fields(&slots[0]).unwrap()["count"], Value::Int(1));
        assert_eq!(stack_fields(&slots[5]).unwrap()["count"], Value::Int(3));
        assert_eq!(stack_fields(&slots[6]).unwrap()["count"], Value::Int(1));
        assert_eq!(slots[1], cloud);
        let mut no_bottle = vec![Vec::new(); 41];
        no_bottle[40] = item("minecraft:stone", 2);
        assert_eq!(
            exchange_inventory(&mut no_bottle, 6, 40, true, false, &cloud, |_, _| false),
            Some(false)
        );
        assert_eq!(
            stack_fields(&no_bottle[40]).unwrap()["count"],
            Value::Int(1)
        );
        assert!(no_bottle[..40].iter().all(Vec::is_empty));
    }
}
