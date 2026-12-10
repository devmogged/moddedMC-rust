//! Create 6.0.10 table cloths: two logical states and four owned display items.
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, ShapeBox, State, World,
    },
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    stacks::ItemDisplay,
};

use crate::{
    CONTENT, EFFECTS, STACKS, StateIds,
    belt_inventory::{self, TransportedItemStack, count, with_count},
    belt_tunnel::{read, shift},
    display_model::ModelDisplay,
    filtering::{self, Compound},
    logistics_shop::{self, RequestData},
    processing_recipes::item_id,
    steam_engine::{compose, rotate_vector, spin},
};

const ENTITY: &str = "create:table_cloth";
const CLOTHS: [(&str, &str, &str); 19] = [
    (
        "create:white_table_cloth",
        "White Table Cloth",
        "minecraft:white_carpet",
    ),
    (
        "create:orange_table_cloth",
        "Orange Table Cloth",
        "minecraft:orange_carpet",
    ),
    (
        "create:magenta_table_cloth",
        "Magenta Table Cloth",
        "minecraft:magenta_carpet",
    ),
    (
        "create:light_blue_table_cloth",
        "Light Blue Table Cloth",
        "minecraft:light_blue_carpet",
    ),
    (
        "create:yellow_table_cloth",
        "Yellow Table Cloth",
        "minecraft:yellow_carpet",
    ),
    (
        "create:lime_table_cloth",
        "Lime Table Cloth",
        "minecraft:lime_carpet",
    ),
    (
        "create:pink_table_cloth",
        "Pink Table Cloth",
        "minecraft:pink_carpet",
    ),
    (
        "create:gray_table_cloth",
        "Gray Table Cloth",
        "minecraft:gray_carpet",
    ),
    (
        "create:light_gray_table_cloth",
        "Light Gray Table Cloth",
        "minecraft:light_gray_carpet",
    ),
    (
        "create:cyan_table_cloth",
        "Cyan Table Cloth",
        "minecraft:cyan_carpet",
    ),
    (
        "create:purple_table_cloth",
        "Purple Table Cloth",
        "minecraft:purple_carpet",
    ),
    (
        "create:blue_table_cloth",
        "Blue Table Cloth",
        "minecraft:blue_carpet",
    ),
    (
        "create:brown_table_cloth",
        "Brown Table Cloth",
        "minecraft:brown_carpet",
    ),
    (
        "create:green_table_cloth",
        "Green Table Cloth",
        "minecraft:green_carpet",
    ),
    (
        "create:red_table_cloth",
        "Red Table Cloth",
        "minecraft:red_carpet",
    ),
    (
        "create:black_table_cloth",
        "Black Table Cloth",
        "minecraft:black_carpet",
    ),
    (
        "create:andesite_table_cloth",
        "Andesite Table Cover",
        "minecraft:stone",
    ),
    (
        "create:brass_table_cloth",
        "Brass Table Cover",
        "minecraft:iron_block",
    ),
    (
        "create:copper_table_cloth",
        "Copper Table Cover",
        "minecraft:copper_block",
    ),
];
const SHAPE: [ShapeBox; 1] = [ShapeBox {
    min: [0, 0, 0],
    max: [16, 1, 16],
}];
const SLOTS: usize = 4;

#[derive(Clone, Copy)]
struct ClothState {
    block: &'static str,
    entity: bool,
}
impl ClothState {
    fn properties(self) -> &'static str {
        if self.entity {
            "entity=true"
        } else {
            "entity=false"
        }
    }
    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{}[{}]", self.block, self.properties()))
    }
}
static STATES: OnceLock<HashMap<u32, ClothState>> = OnceLock::new();
fn state(id: u32) -> Option<ClothState> {
    STATES.get()?.get(&id).copied()
}
pub(crate) fn is_cloth(id: &str) -> bool {
    CLOTHS.iter().any(|(block, _, _)| *block == id)
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (block, name, material) in CLOTHS {
        let path = block.trim_start_matches("create:");
        let model = format!("create:block/{path}");
        let item_model = format!("create:item/{path}");
        let states = [false, true].map(|entity| State {
            properties: ClothState { block, entity }.properties(),
            physical: "minecraft:white_carpet",
            model: "",
            rotating_model: &model,
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &SHAPE,
        });
        content.add_block(
            registry,
            &Block {
                id: block,
                display_name: name,
                entity: ENTITY,
                item_model: &item_model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        content.set_block_material(
            registry,
            block,
            &BlockMaterial {
                template: material,
                hardness: None,
                map_color: None,
            },
        )?;
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, ids: &mut StateIds) {
    let mut map = HashMap::new();
    for (block, _, _) in CLOTHS {
        for entity in [false, true] {
            let cloth = ClothState { block, entity };
            ids.add(content, block, cloth.properties(), None);
            if let Some(id) = cloth.id(content) {
                map.insert(id, cloth);
            }
        }
    }
    let _ = STATES.set(map);
}

pub(crate) fn place(args: &content::Placement<'_>) -> Option<u32> {
    let cloth = state(args.state)?;
    ClothState {
        entity: false,
        ..cloth
    }
    .id(*CONTENT.get()?)
}

fn valid_item(item: &Value) -> bool {
    count(item) == 1 && item_id(item).is_some_and(|id| id != "minecraft:air")
}
fn items(fields: &Compound) -> Option<Vec<Value>> {
    match fields.get("Items") {
        None => Some(Vec::new()),
        Some(Value::List(items)) if items.len() <= SLOTS && items.iter().all(valid_item) => {
            Some(items.clone())
        }
        _ => None,
    }
}
fn snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, ClothState, Compound)> {
    let before = world.entity_snapshot(pos)?;
    let cloth = state(before.state)?;
    let fields = fastnbt::from_bytes(&before.nbt).ok()?;
    Some((before, cloth, fields))
}
pub(crate) fn shop_fields(world: World<'_>, pos: Pos) -> Option<Compound> {
    shop_snapshot(world, pos).map(|(_, fields)| fields)
}
pub(crate) fn shop_snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Compound)> {
    let (before, cloth, fields) = snapshot(world, pos)?;
    cloth.entity.then_some((before, fields))
}
pub(crate) fn player_placed(
    world: World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    pos: Pos,
) {
    let Some((before, cloth, mut fields)) = snapshot(world, pos) else {
        return;
    };
    let Some(mut request) = RequestData::from_fields(&fields) else {
        return;
    };
    let (Some(dimension), Some(owner), Some(view)) = (
        world.dimension_id(),
        crate::logistics_network::player_uuid(player),
        player.view(),
    ) else {
        return;
    };
    request.place(pos, dimension);
    if !request.write_fields(&mut fields) {
        return;
    }
    fields.insert(
        "OwnerUUID".into(),
        Value::IntArray(fastnbt::IntArray::new(owner.to_vec())),
    );
    fields.insert("Facing".into(), Value::Int(facing(view.yaw)));
    if save(
        world,
        pos,
        &before,
        ClothState {
            entity: true,
            ..cloth
        },
        &fields,
    ) {
        dirty(world, pos);
    }
}
fn save(
    world: World<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    cloth: ClothState,
    fields: &Compound,
) -> bool {
    let Some(id) = CONTENT.get().and_then(|&content| cloth.id(content)) else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(fields) else {
        return false;
    };
    if bytes.len() > 60_000 {
        return false;
    }
    if id == before.state {
        world.compare_entity(pos, before, &bytes)
    } else {
        world.compare_replace_entity(pos, before, id, Some(&bytes))
    }
}

fn facing(yaw: f32) -> i32 {
    // Direction.get2DDataValue: south, west, north, east.
    let direction = crate::nearest_looking_direction(yaw, 0.) ^ 1;
    match direction {
        4 => 1,
        2 => 2,
        5 => 3,
        _ => 0,
    }
}
fn sound(world: World<'_>, pos: Pos, name: &str) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
            name,
            SOUND_BLOCKS,
            0.5,
            1.0,
        );
    }
}

#[derive(Default)]
struct Visible {
    items: [Option<TransportedItemStack>; SLOTS],
    price_tag: ModelDisplay,
    currency: Option<TransportedItemStack>,
    shop_pose: Option<(i32, bool)>,
}

/// Direction and placement are from TableClothRenderer and TableClothFilterSlot.
/// The host's sturdy-face predicate is the closest available equivalent to the
/// released full occlusion-face predicate.
fn price_tag_occluded(world: World<'_>, pos: Pos, facing: i32) -> bool {
    let facing = facing.rem_euclid(4);
    let side = [3, 4, 2, 5][facing as usize];
    let front = shift(pos, side);
    state(read(world, front)).is_some() || world.face_sturdy(shift(front, 0), side ^ 1)
}

fn price_tag_offset(facing: i32, top: bool) -> [f64; 3] {
    let local = if top {
        [0.5, 0.75 / 16., 15.25 / 16.]
    } else {
        [12. / 16., -2.75 / 16., 16.75 / 16.]
    };
    let angle = -f64::from(facing.rem_euclid(4)) * std::f64::consts::FRAC_PI_2;
    let x = local[0] - 0.5;
    let z = local[2] - 0.5;
    [
        0.5 + x * angle.cos() + z * angle.sin(),
        local[1],
        0.5 - x * angle.sin() + z * angle.cos(),
    ]
}

fn price_tag_contains_hit(facing: i32, top: bool, hit: [f64; 3]) -> bool {
    let offset = price_tag_offset(facing, top);
    hit.iter()
        .zip(offset)
        .map(|(actual, expected)| (actual - expected).powi(2))
        .sum::<f64>()
        < 0.25_f64.powi(2)
}

pub(crate) fn targets_price_tag(
    world: World<'_>,
    pos: Pos,
    fields: &Compound,
    hit: [f32; 3],
) -> bool {
    let facing = match fields.get("Facing") {
        Some(Value::Int(n)) => n.rem_euclid(4),
        _ => 0,
    };
    price_tag_contains_hit(
        facing,
        price_tag_occluded(world, pos, facing),
        hit.map(f64::from),
    )
}

fn price_tag_pose(pos: Pos, facing: i32) -> ItemDisplay {
    ItemDisplay {
        position: [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
        rotation: spin(1, ((180 - facing * 90) as f32).to_radians()),
        scale: 1.,
        context: 0,
        interpolation: 0,
    }
}

fn currency_pose(mut shown: ItemDisplay, facing: i32, top: bool, block: bool) -> ItemDisplay {
    let local = if top {
        [0., -7.25, 7.25]
    } else {
        [4., -10.75, 8.75]
    };
    let offset = rotate_vector(
        spin(1, (-(facing.rem_euclid(4) * 90) as f32).to_radians()),
        local.map(|v| v / 16.),
    );
    shown.rotation = compose(
        shown.rotation,
        spin(0, if top { std::f32::consts::FRAC_PI_2 } else { 0. }),
    );
    shown.scale = 0.5 * (if block { 1. } else { 0.5 } + 1. / 64.);
    let item_offset = rotate_vector(
        shown.rotation,
        [0., 0., if block { 0. } else { -0.15 * shown.scale }],
    );
    for i in 0..3 {
        shown.position[i] += f64::from(offset[i] + item_offset[i]);
    }
    shown.context = 8; // FIXED
    shown
}
#[derive(Default)]
struct Active {
    displays: HashMap<Pos, Visible>,
    dirty: HashSet<Pos>,
}
static ACTIVE: LazyLock<Mutex<HashMap<usize, Active>>> = LazyLock::new(Mutex::default);
pub(crate) fn dirty(world: World<'_>, pos: Pos) {
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(world.id())
        .or_default()
        .dirty
        .insert(pos);
}

pub(crate) fn use_block(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    state(ctx.state)?;
    let player = ctx.player?;
    if !ctx.main_hand || ctx.face == 0 || !player.may_build() {
        return Some(BlockUseResult::Pass);
    }
    let held = ctx
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok())
        .filter(|v| count(v) > 0);
    if held.as_ref().and_then(item_id).is_some_and(is_cloth) {
        if ctx.sneaking {
            return Some(BlockUseResult::Pass);
        }
        // Horizontal placement assistance uses the nearest replaceable edge.
        let mut sides = [
            (2, ctx.hit[2]),
            (3, 1.0 - ctx.hit[2]),
            (4, ctx.hit[0]),
            (5, 1.0 - ctx.hit[0]),
        ];
        sides.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (side, _) in sides {
            let pos = crate::belt_tunnel::shift(ctx.position, side);
            if crate::states()
                .is_some_and(|states| states.replaceable.contains(&read(ctx.world, pos)))
                && ctx.place_held_block(ctx.position, side)
            {
                if !ctx.creative {
                    ctx.stack.shrink(1);
                }
                return Some(BlockUseResult::Success);
            }
        }
        return Some(BlockUseResult::Success);
    }
    let (before, cloth, mut fields) = snapshot(ctx.world, ctx.position)?;
    if held.as_ref().and_then(item_id) == Some(crate::WRENCH) {
        return Some(BlockUseResult::Pass);
    }
    if RequestData::from_fields(&fields).is_some() {
        return Some(logistics_shop::use_shop(ctx, &before, fields));
    }
    if ctx.sneaking || fields.contains_key("RequestData") {
        return Some(BlockUseResult::Pass);
    }
    let mut stored = items(&fields)?;
    if let Some(item) = held {
        if stored.len() == SLOTS {
            return Some(BlockUseResult::Success);
        }
        stored.push(with_count(&item, 1));
        fields.insert("Items".into(), Value::List(stored));
        fields.insert("Facing".into(), Value::Int(facing(player.view()?.yaw)));
        if !save(
            ctx.world,
            ctx.position,
            &before,
            ClothState {
                entity: true,
                ..cloth
            },
            &fields,
        ) {
            return Some(BlockUseResult::Fail);
        }
        ctx.stack.shrink(1);
        sound(
            ctx.world,
            ctx.position,
            "minecraft:entity.item_frame.add_item",
        );
    } else {
        let Some(item) = stored.pop() else {
            return Some(BlockUseResult::Pass);
        };
        let bytes = fastnbt::to_bytes(&item).ok()?;
        let entity = !stored.is_empty();
        fields.insert("Items".into(), Value::List(stored));
        if !save(
            ctx.world,
            ctx.position,
            &before,
            ClothState { entity, ..cloth },
            &fields,
        ) {
            return Some(BlockUseResult::Fail);
        }
        if !ctx.give(&bytes) {
            // Restore only the exact state we just published; do not overwrite a concurrent edit.
            if let Some((published, _, current)) = snapshot(ctx.world, ctx.position)
                && current == fields
                && let Ok(original) = fastnbt::from_bytes::<Compound>(&before.nbt)
            {
                let _ = save(ctx.world, ctx.position, &published, cloth, &original);
            }
            return Some(BlockUseResult::Fail);
        }
        sound(
            ctx.world,
            ctx.position,
            "minecraft:entity.item_frame.remove_item",
        );
    }
    dirty(ctx.world, ctx.position);
    Some(BlockUseResult::Success)
}

pub(crate) fn wrench_pickup(ctx: &UseOnBlock<'_>) -> Option<UseResult> {
    if ctx.item != crate::WRENCH
        || !ctx.sneaking
        || !ctx.player.is_some_and(|player| player.may_build())
    {
        return None;
    }
    let (_, cloth, fields) = snapshot(ctx.world, ctx.position)?;
    let mut request = RequestData::from_fields(&fields)?;
    let mut item = fastnbt::nbt!({"id":cloth.block,"count":1i32});
    if !request.unplace(ctx.position) || !request.write_item(&mut item) {
        return Some(UseResult::Fail);
    }
    let bytes = fastnbt::to_bytes(&item).ok()?;
    if !ctx.world.destroy(ctx.position, false) {
        return Some(UseResult::Fail);
    }
    if !ctx.creative {
        ctx.give(&bytes);
    }
    Some(UseResult::Success)
}

fn remove(world: World<'_>, mut visible: Visible) {
    for item in visible.items.into_iter().flatten().chain(visible.currency) {
        belt_inventory::remove_display(world, &item);
    }
    visible.price_tag.clear(world);
}
pub(crate) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    let mut all = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let active = if let Some(existing) = all.get_mut(&world.id()) {
        existing
    } else if events.is_empty() {
        return;
    } else {
        all.entry(world.id()).or_default()
    };
    for event in events {
        let pos = event.position;
        if event.reason != content::UNLOADED
            && state(event.state).is_some_and(|s| s.entity)
            && state(read(world, pos)).is_some_and(|s| s.entity)
        {
            active.dirty.insert(pos);
        } else if let Some(visible) = active.displays.remove(&pos) {
            remove(world, visible);
            active.dirty.remove(&pos);
        }
    }
    if active.displays.is_empty() && active.dirty.is_empty() {
        return;
    }
    // Release lazyTick samples neighbor occlusion every ten ticks, including
    // ordinary vanilla neighbor changes which do not emit content events.
    if time.is_multiple_of(10) {
        active
            .dirty
            .extend(active.displays.iter().filter_map(|(&pos, visible)| {
                let (facing, top) = visible.shop_pose?;
                (price_tag_occluded(world, pos, facing) != top).then_some(pos)
            }));
    }
    for pos in active.dirty.drain() {
        let Some((_, cloth, fields)) = snapshot(world, pos) else {
            if let Some(visible) = active.displays.remove(&pos) {
                remove(world, visible);
            }
            continue;
        };
        if !cloth.entity {
            if let Some(visible) = active.displays.remove(&pos) {
                remove(world, visible);
            }
            continue;
        }
        let request = RequestData::from_fields(&fields);
        let is_shop = request.is_some();
        let Some(items) = request
            .map(|request| {
                request
                    .encoded_request
                    .ordered_stacks
                    .entries
                    .into_iter()
                    .take(SLOTS)
                    .map(|entry| with_count(&entry.item_stack, 1))
                    .collect()
            })
            .or_else(|| items(&fields))
        else {
            continue;
        };
        let visible = active.displays.entry(pos).or_default();
        let facing = match fields.get("Facing") {
            Some(Value::Int(n)) => n.rem_euclid(4),
            _ => 0,
        };
        let yaw = 180 - facing * 90;
        if is_shop {
            let top = price_tag_occluded(world, pos, facing);
            let shown = price_tag_pose(pos, facing);
            visible.shop_pose = Some((facing, top));
            visible.price_tag.show(
                world,
                if top {
                    "create:moddedmc/parts/logistics/table_cloth/price_top"
                } else {
                    "create:moddedmc/parts/logistics/table_cloth/price_side"
                },
                &shown,
            );
            let currency = fields.get("Filter").filter(|item| count(item) > 0);
            let block = currency
                .and_then(|item| fastnbt::to_bytes(item).ok())
                .and_then(|bytes| STACKS.get()?.info(&bytes))
                .is_some_and(|info| info.block);
            filtering::render(
                world,
                currency,
                &mut visible.currency,
                currency_pose(shown, facing, top, block),
            );
        } else {
            visible.shop_pose = None;
            visible.price_tag.clear(world);
            if let Some(currency) = visible.currency.take() {
                belt_inventory::remove_display(world, &currency);
            }
        }
        for (index, display) in visible.items.iter_mut().enumerate() {
            let item = items.get(index);
            let mut center = [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 3.0 / 16.0,
                f64::from(pos.z) + 0.5,
            ];
            if items.len() > 1 {
                let angle = (f64::from(yaw) + index as f64 * 360.0 / items.len() as f64 + 45.0)
                    .to_radians();
                center[0] += angle.sin() * 5.0 / 16.0;
                center[2] += angle.cos() * 5.0 / 16.0;
                if index % 2 == 0 {
                    center[1] -= 0.005;
                }
            }
            let block = item
                .and_then(|v| fastnbt::to_bytes(v).ok())
                .and_then(|b| STACKS.get()?.info(&b))
                .is_some_and(|info| info.block);
            let shown = belt_inventory::item_display(center, if block { yaw } else { 180 }, block);
            filtering::render(world, item, display, shown);
        }
    }
}

pub(crate) fn replaced(world: World<'_>, event: &ContentEvent) {
    if event.reason != content::STATE_CHANGED
        || state(event.previous).is_none()
        || state(event.state).is_some()
    {
        return;
    }
    let Some(fields) = world
        .entity(event.position)
        .and_then(|b| fastnbt::from_bytes::<Compound>(&b).ok())
    else {
        return;
    };
    let Some(stored) = items(&fields) else { return };
    let Some(stacks) = STACKS.get() else { return };
    let pos = [event.position.x, event.position.y, event.position.z].map(|v| f64::from(v) + 0.5);
    for item in stored {
        if let Ok(bytes) = fastnbt::to_bytes(&item) {
            let _ = stacks.spawn(world, pos, [0., 0.125, 0.], &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn price_tag_hit_tracks_facing_and_occlusion() {
        let exposed = [
            [0.75, 0., 1.],
            [0., 0., 0.75],
            [0.25, 0., 0.],
            [1., 0., 0.25],
        ];
        let covered = [
            [0.5, 0.0625, 0.95],
            [0.05, 0.0625, 0.5],
            [0.5, 0.0625, 0.05],
            [0.95, 0.0625, 0.5],
        ];
        for facing in 0..4 {
            assert!(price_tag_contains_hit(
                facing,
                false,
                exposed[facing as usize]
            ));
            assert!(price_tag_contains_hit(
                facing,
                true,
                covered[facing as usize]
            ));
            assert!(!price_tag_contains_hit(facing, false, [0.5, 0.0625, 0.5]));
            assert!(!price_tag_contains_hit(facing, true, [0.5, 0.0625, 0.5]));
        }
    }
    #[test]
    fn released_variants_and_owned_stack_limits() {
        assert_eq!(CLOTHS.len(), 19);
        assert_eq!(
            CLOTHS
                .iter()
                .map(|(id, _, _)| id)
                .collect::<HashSet<_>>()
                .len(),
            19
        );
        let item = fastnbt::nbt!({"id":"minecraft:diamond","count":1i32});
        let mut fields = Compound::new();
        fields.insert("Items".into(), Value::List(vec![item.clone(); 4]));
        assert_eq!(items(&fields).unwrap().len(), 4);
        fields.insert("Items".into(), Value::List(vec![item; 5]));
        assert!(items(&fields).is_none());
    }
}
