//! Easy Villagers, native stock-client edition: capture/release, persistent
//! utility stations, manual trading and automated trading.
//!
//! The dedicated vanilla-villager interaction and mob-storage host hooks are
//! mandatory. Capture requires room for the capsule in the hand or inventory.

pub mod capsule;
mod config;
mod sound;
pub mod station;
pub mod trading;
pub mod utility;

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, Content, WorldExtension},
    entities::{self, ENTITY_ALIVE, Entities, EntitiesExtension},
    interaction::{self, Interaction, InteractionExtension, UseMob, UseOnBlock, UseResult},
    inventory_menu::{self, Managed},
    item_input::{self, HopperEntityOutput, HopperTransfer, ItemInput},
    items::{self, Item, ItemDefaults},
    mobs::{self, MobIdentity, MobLookup, Mobs, MobsExtension},
    player_actions::{self, ACTION_PRESSED, PlayerActions},
    player_transactions::{self, Transactions},
    projectile_world::{self, DispenseMob, DispenseMobs},
    stacks::{self, ItemStacks},
    worldgen_lookup::{self, WorldgenLookup},
};

const VILLAGER: &str = capsule::VILLAGER;
const ITEM: &str = capsule::ITEM;
const PICKUP: &str = "easy_villagers:pick_up";
const CYCLE_TRADES: &str = "easy_villagers:cycle_trades";

struct Runtime {
    interaction: Interaction,
    defaults: ItemDefaults,
    content: Content,
    block_output: moddedmc_api::block_output::BlockOutputs,
    mob_lookup: MobLookup,
    input: ItemInput,
    mixed: moddedmc_api::containers::MixedItemTransfer,
    stacks: Option<ItemStacks>,
    mobs: Option<Mobs>,
    merchant: mobs::MerchantScreen,
    entities: Entities,
    menus: Managed,
    screens: moddedmc_api::native_screen::Screens,
    equipment: moddedmc_api::equipment::Equipment,
    transactions: Transactions,
    tags: moddedmc_api::tags::Tags,
    loot: moddedmc_api::container_loot::ContainerLoot,
    worldgen: Option<WorldgenLookup>,
    effects: moddedmc_api::effects::Effects,
    presentation: moddedmc_api::block_entity_presentation::Presentation,
    lifecycle: moddedmc_api::lifecycle::Lifecycle,
    dispenser: DispenseMobs,
    actions: PlayerActions,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
// Serialize retirement and restore across the villager transfer paths.
static VILLAGER_TRANSFER: Mutex<()> = Mutex::new(());

/// NBT UUID int arrays and the mobs API's UUID bytes use the same big-endian
/// four-word representation.
fn uuid_bytes(identity: [i32; 4]) -> [u8; 16] {
    let mut bytes = [0; 16];
    for (chunk, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(identity) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    bytes
}

struct EasyVillagers;

impl Mod for EasyVillagers {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_extension(WorldExtension::CollisionShape)?;
        content.require_extension(WorldExtension::Dimension)?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::BlockEntities)?;
        content.require_extension(WorldExtension::GameTime)?;
        content.require_block_material()?;
        content.require_replaced()?;
        content.require_content_block_loot()?;
        content.require_active_entity_tick_end()?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::MobUse)?;
        interaction.require_extension(InteractionExtension::CaptureMob)?;
        interaction.require_extension(InteractionExtension::CaptureTargetMob)?;
        interaction.require_extension(InteractionExtension::RestoreHeldMob)?;
        let actions = player_actions::require()?;
        actions.require_target()?;
        interaction.require_extension(InteractionExtension::PlayerPlaced)?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Carriers)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::Players)?;
        entities.require_extension(EntitiesExtension::GlobalLookup)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        entities.require_extension(EntitiesExtension::PlayerFlight)?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::Taming)?;
        mobs.require_extension(MobsExtension::BedSleep)?;
        mobs.require_extension(MobsExtension::VillagerSavedMerchant)?;
        mobs.require_extension(MobsExtension::WorkstationProfession)?;
        mobs.require_extension(MobsExtension::CurrentVillagerOffers)?;
        let input = item_input::require()?;
        input.require_output()?;
        input.require_hopper_transfer()?;
        let menus = inventory_menu::require_managed()?;
        menus.require_limits()?;
        inventory_menu::require_before_slots()?;
        let equipment = moddedmc_api::equipment::require()?;
        equipment.require_stack_slot()?;
        equipment.require_armor_change()?;
        let stacks = stacks::require()?;
        stacks.require_extension(moddedmc_api::stacks::StacksExtension::Component)?;
        stacks.require_portable_block_entity()?;
        let loot = moddedmc_api::container_loot::require()?;
        loot.require_explicit_rolls()?;
        let effects = moddedmc_api::effects::require()?;
        effects.require_player_sound()?;
        let runtime = Runtime {
            interaction,
            defaults: items::require_defaults()?,
            content,
            block_output: moddedmc_api::block_output::require()?,
            mob_lookup: mobs::require_lookup()?,
            input,
            mixed: moddedmc_api::containers::require_mixed_item_transfer()?,
            stacks: Some(stacks),
            mobs: Some(mobs),
            merchant: mobs::require_merchant_screen()?,
            entities,
            menus,
            screens: moddedmc_api::native_screen::require()?,
            equipment,
            transactions: player_transactions::require()?,
            tags: moddedmc_api::tags::require()?,
            loot,
            worldgen: worldgen_lookup::require().ok(),
            effects,
            presentation: moddedmc_api::block_entity_presentation::require()?,
            lifecycle: moddedmc_api::lifecycle::require()?.require_config_reload()?,
            dispenser: projectile_world::require_dispense_mobs()?,
            actions,
        };
        let _ = RUNTIME.set(runtime);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        config::load(moddedmc_api::data_dir()).map_err(|error| {
            moddedmc_api::warn(&error);
            RegistrationError::InvalidDefinition
        })?;
        let runtime = RUNTIME.get().ok_or(RegistrationError::InvalidDefinition)?;
        runtime
            .lifecycle
            .on_config_reload(registry, config::reload)?;
        // This carrier can render on a stock client without redistributing
        // Easy Villagers' copyrighted item textures or requiring a client mod.
        let defaults = fastnbt::to_bytes(&HashMap::<String, Value>::from([
            ("id".into(), Value::String("minecraft:paper".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:max_stack_size".into(),
                    Value::Int(1),
                )])),
            ),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        runtime.defaults.add_item(
            registry,
            &Item {
                id: ITEM,
                display_name: "Villager",
                carrier: "minecraft:paper",
                model: "easy_villagers:item/villager",
            },
            &defaults,
        )?;
        runtime
            .interaction
            .on_use_mob(registry, VILLAGER, pick_up)?;
        runtime.actions.add_target(
            registry,
            PICKUP,
            "key.easy_villagers.pick_up",
            "key.keyboard.v",
            ACTION_PRESSED,
            pick_up_target,
        )?;
        runtime.actions.add(
            registry,
            CYCLE_TRADES,
            "key.easy_villagers.cycle_trades",
            "moddedmc:merchant/key.keyboard.c",
            ACTION_PRESSED,
            cycle_trades,
        )?;
        runtime.interaction.on_use_on_block(registry, release)?;
        runtime
            .dispenser
            .register::<VillagerDispense>(registry, ITEM)?;
        station::register(runtime.content, registry)?;
        utility::register(runtime.content, registry)?;
        utility::register_station_menus(runtime.menus, registry)?;
        runtime.interaction.on_use_block(registry, used_station)?;
        runtime
            .interaction
            .on_player_placed(registry, placed_station)?;
        runtime.content.on_tick(registry, tick_stations)?;
        runtime.content.on_active_entity_tick_end(
            registry,
            &[
                station::BLOCK,
                utility::BREEDER,
                utility::INCUBATOR,
                utility::CONVERTER,
            ],
            tick_active_station,
        )?;
        runtime.content.on_replaced(registry, replaced_station)?;
        runtime
            .content
            .on_content_block_loot(registry, station_loot)?;
        runtime.input.register(
            registry,
            &[
                station::BLOCK,
                utility::BLOCKS[0],
                utility::BLOCKS[1],
                utility::BLOCKS[2],
                utility::BLOCKS[3],
                utility::BLOCKS[4],
                utility::BLOCKS[5],
                utility::BLOCKS[6],
            ],
            receive_station,
        )?;
        runtime.input.register_hopper_transfer(
            registry,
            &[
                station::BLOCK,
                utility::BLOCKS[0],
                utility::BLOCKS[1],
                utility::BLOCKS[2],
                utility::BLOCKS[3],
                utility::BLOCKS[4],
                utility::BLOCKS[5],
                utility::BLOCKS[6],
            ],
            transfer_hopper,
        )?;
        runtime.input.register_hopper_entity_output(
            registry,
            &[
                station::BLOCK,
                utility::BLOCKS[1],
                utility::BLOCKS[2],
                utility::BLOCKS[3],
                utility::BLOCKS[4],
                utility::BLOCKS[5],
                utility::BLOCKS[6],
            ],
            plan_hopper_entity_output,
        )?;
        runtime.input.register_outputs(
            registry,
            [
                (station::BLOCK, 4),
                (utility::BLOCKS[1], 4),
                (utility::BLOCKS[2], 4),
                (utility::BLOCKS[3], 4),
                (utility::BLOCKS[4], 4),
                (utility::BLOCKS[5], 4),
                (utility::BLOCKS[6], 8),
            ],
            extract_station,
        )?;
        Ok(())
    }
}

fn used_station(ctx: &mut interaction::UseBlock<'_>) -> interaction::BlockUseResult {
    let result = if RUNTIME
        .get()
        .is_some_and(|runtime| runtime.content.state(station::BLOCK) == Some(ctx.state))
    {
        station::used(ctx)
    } else {
        utility::used(ctx)
    };
    if matches!(
        result,
        interaction::BlockUseResult::Success | interaction::BlockUseResult::Consume
    ) {
        publish_station(ctx.world, ctx.position, ctx.state);
    }
    result
}

fn placed_station(
    world: content::World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    pos: Pos,
    state: u32,
) {
    utility::placed(world, player, pos, state);
    publish_station(world, pos, state);
}

fn station_state_id(runtime: &Runtime) -> Option<u32> {
    static STATE: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *STATE.get_or_init(|| runtime.content.state(station::BLOCK))
}

fn publish_station(world: content::World<'_>, pos: Pos, state: u32) {
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let auto = station_state_id(runtime) == Some(state);
    if !auto && !utility::has_presentation(state) {
        return;
    }
    let Some(snapshot) = world
        .entity_snapshot(pos)
        .filter(|snapshot| snapshot.state == state)
    else {
        return;
    };
    utility::banks::refresh(world, pos, state, snapshot.incarnation);
    let data = if auto {
        station::Station::read(&snapshot.nbt).map(|station| {
            presentation_json(
                station.workstation.as_deref(),
                (!station.machine.villager.is_empty())
                    .then_some(station.machine.villager.as_slice()),
                None,
                false,
            )
            .to_string()
        })
    } else {
        utility::presentation(state, &snapshot.nbt)
    };
    if let Some(data) = data {
        let _ = runtime.presentation.publish(world, pos, 32, &data);
    }
}

fn presentation_json<'a>(
    model: Option<&str>,
    villagers: impl IntoIterator<Item = &'a [u8]>,
    crop_age: Option<i32>,
    zombified: bool,
) -> serde_json::Value {
    let residents: Vec<_> = villagers
        .into_iter()
        .filter_map(|saved| {
            let nbt: HashMap<String, Value> = fastnbt::from_bytes(saved).ok()?;
            let data = match nbt.get("VillagerData") {
                Some(Value::Compound(data)) => Some(data),
                _ => None,
            };
            let appearance_id = |key, default| {
                data.and_then(|data| match data.get(key) {
                    Some(Value::String(id)) if id.len() <= 128 => Some(id.as_str()),
                    _ => None,
                })
                .unwrap_or(default)
            };
            Some(serde_json::json!({
                "type": appearance_id("type", "minecraft:plains"),
                "profession": appearance_id("profession", "minecraft:none"),
                "baby": matches!(nbt.get("Age"), Some(Value::Int(age)) if *age < 0),
                "zombified": zombified,
            }))
        })
        .collect();
    serde_json::json!({
        "item_model": model,
        "occupied": !residents.is_empty(),
        "crop_age": crop_age,
        "residents": residents,
    })
}

fn tick_stations(world: content::World<'_>, tick: u64, events: &[content::ContentEvent]) {
    for event in events {
        if event.reason != content::UNLOADED && event.reason != content::MOVED_STATE_CHANGED {
            publish_station(world, event.position, event.state);
        }
    }
    utility::on_tick(world, tick, events);
    sound::inventory(world);
}

fn tick_active_station(
    world: content::World<'_>,
    now: i64,
    pos: Pos,
    state: u32,
    incarnation: u64,
) {
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let Some(snapshot) = world
        .entity_snapshot(pos)
        .filter(|snapshot| snapshot.state == state && snapshot.incarnation == incarnation)
    else {
        return;
    };
    if runtime.content.state(station::BLOCK) == Some(state) {
        station::tick_active(world, now, pos, &snapshot);
    } else {
        utility::tick_active(world, now, pos, &snapshot);
    }
}

fn replaced_station(world: content::World<'_>, event: &content::ContentEvent) {
    if event.previous != event.state
        && let Some(runtime) = RUNTIME.get()
        && (station_state_id(runtime) == Some(event.previous)
            || utility::has_presentation(event.previous))
    {
        // The host also clears snapshots when the original entity disappears.
        let _ = runtime.presentation.publish(world, event.position, 32, "");
    }
}

fn station_loot(drop: content::NativeBlockDrop<'_>) -> Option<Vec<Vec<u8>>> {
    let runtime = RUNTIME.get()?;
    let stacks = runtime.stacks?;
    let saved = drop.block_entity?;
    if runtime.content.state(station::BLOCK) == Some(drop.state) {
        let station = station::Station::read(saved)?;
        portable_station_drop(stacks, &drop, station.has_saved_data(), || station.drops())
    } else {
        utility::station_loot(stacks, &drop)
    }
}

fn portable_station_drop(
    stacks: ItemStacks,
    drop: &content::NativeBlockDrop<'_>,
    portable: bool,
    loose: impl FnOnce() -> Vec<Vec<u8>>,
) -> Option<Vec<Vec<u8>>> {
    if portable && let Some(item) = stacks.portable_block_entity(drop.stack, drop.block_entity?) {
        return Some(vec![item]);
    }
    let mut contents = loose();
    if contents.is_empty() {
        return None;
    }
    contents.insert(0, drop.stack.to_vec());
    Some(contents)
}

fn receive_station(offer: item_input::Offer<'_>) -> u32 {
    if RUNTIME
        .get()
        .is_some_and(|runtime| runtime.content.state(station::BLOCK) == Some(offer.state))
    {
        station::receive(offer)
    } else {
        utility::receive(offer)
    }
}

fn transfer_hopper(transfer: HopperTransfer<'_>) -> bool {
    let Some(runtime) = RUNTIME.get() else {
        return false;
    };
    let Some(snapshot) = transfer
        .world
        .entity_snapshot(transfer.position)
        .filter(|snapshot| snapshot.state == transfer.state)
    else {
        return false;
    };
    let replacement = if runtime.content.state(station::BLOCK) == Some(transfer.state) {
        station::plan_hopper(
            transfer.position,
            &snapshot.nbt,
            transfer.item,
            transfer.output_slot,
        )
    } else {
        utility::plan_hopper(
            transfer.position,
            snapshot.state,
            &snapshot.nbt,
            transfer.item,
            transfer.output_slot,
        )
    };
    let Some(replacement) = replacement else {
        return false;
    };
    let committed = runtime.mixed.compare_at(
        transfer.world,
        transfer.hopper,
        moddedmc_api::containers::NO_FACE,
        transfer.hopper_slot,
        transfer.hopper_state,
        transfer.expected,
        transfer.item,
        transfer.output_slot.is_some(),
        &[moddedmc_api::multi_entity_cas::Participant {
            position: transfer.position,
            expected: &snapshot,
            replacement: &replacement,
        }],
    );
    if committed {
        utility::banks::refresh(
            transfer.world,
            transfer.position,
            transfer.state,
            snapshot.incarnation,
        );
    }
    committed
}

fn plan_hopper_entity_output(output: HopperEntityOutput<'_>) -> Option<Vec<u8>> {
    if output.committed {
        utility::banks::refresh(
            output.world,
            output.position,
            output.state,
            output.incarnation,
        );
        return None;
    }
    let runtime = RUNTIME.get()?;
    if runtime.content.state(station::BLOCK) == Some(output.state) {
        station::plan_hopper(
            output.position,
            output.saved,
            output.item,
            Some(output.slot),
        )
    } else {
        utility::plan_hopper(
            output.position,
            output.state,
            output.saved,
            output.item,
            Some(output.slot),
        )
    }
}

fn extract_station(take: item_input::Take<'_>) -> Option<Vec<u8>> {
    if RUNTIME
        .get()
        .is_some_and(|runtime| runtime.content.state(station::BLOCK) == Some(take.state))
    {
        station::take(take)
    } else {
        utility::take(take)
    }
}

fn cycle_trades(
    _world: content::World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    id: &str,
    phase: u8,
) {
    if id == CYCLE_TRADES
        && phase == ACTION_PRESSED
        && config::get().trade_cycling
        && let Some(mobs) = RUNTIME.get().and_then(|runtime| runtime.mobs)
    {
        let _ = mobs.cycle_current_villager_offers(player);
    }
}

fn pick_up_target(
    _world: content::World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    target: moddedmc_api::entities::Entity<'_>,
    id: &str,
    phase: u8,
) {
    if id != PICKUP || phase != ACTION_PRESSED || !matches!(target.type_id(), "villager" | VILLAGER)
    {
        return;
    }
    let (Some(runtime), Ok(_transfer)) = (RUNTIME.get(), VILLAGER_TRANSFER.try_lock()) else {
        return;
    };
    let _ = runtime
        .interaction
        .capture_target_mob(player, target, encode_capture);
}

fn encode_capture(saved: &[u8]) -> Option<Vec<u8>> {
    capsule::encode_item(saved).ok()
}

fn pick_up(ctx: &mut UseMob<'_>) -> UseResult {
    if !ctx.sneaking || !ctx.main_hand {
        return UseResult::Pass;
    }
    let Some(mob) = ctx.mob else {
        return UseResult::Fail;
    };
    if !matches!(mob.type_id(), "villager" | VILLAGER) || mob.flags() & ENTITY_ALIVE == 0 {
        return UseResult::Pass;
    }
    let Ok(_transfer) = VILLAGER_TRANSFER.try_lock() else {
        return UseResult::Fail;
    };
    if !ctx.capture_to_inventory(encode_capture) {
        return UseResult::Fail;
    }
    ctx.cooldown(ITEM, 5);
    UseResult::Success
}

fn face_offset(face: u8) -> Option<[i32; 3]> {
    match face {
        0 => Some([0, -1, 0]),
        1 => Some([0, 1, 0]),
        2 => Some([0, 0, -1]),
        3 => Some([0, 0, 1]),
        4 => Some([-1, 0, 0]),
        5 => Some([1, 0, 0]),
        _ => None,
    }
}

fn adjacent(mut pos: Pos, face: u8) -> Option<Pos> {
    let delta = face_offset(face)?;
    pos.x = pos.x.checked_add(delta[0])?;
    pos.y = pos.y.checked_add(delta[1])?;
    pos.z = pos.z.checked_add(delta[2])?;
    Some(pos)
}

fn feet(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ]
}

fn target_position(ctx: &UseOnBlock<'_>) -> Option<[f64; 3]> {
    let pos = if ctx.world.collision_shape(ctx.position)?.is_empty() {
        ctx.position
    } else {
        adjacent(ctx.position, ctx.face)?
    };
    Some(feet(pos))
}

struct VillagerDispense;

impl DispenseMob for VillagerDispense {
    fn plan(
        _world: content::World<'_>,
        position: Pos,
        facing: u8,
        stack: &[u8],
    ) -> Option<(&'static str, Vec<u8>, [f64; 3])> {
        let at = feet(adjacent(position, facing)?);
        let mob = capsule::decode_item(stack).ok()?;
        let payload = capsule::dispenser_payload(&mob, facing).ok()?;
        Some((VILLAGER, payload, at))
    }
}

fn release(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if ctx.item != ITEM {
        return UseResult::Pass;
    }
    let Ok(_transfer) = VILLAGER_TRANSFER.lock() else {
        return UseResult::Fail;
    };
    let Some(runtime) = RUNTIME.get() else {
        return UseResult::Fail;
    };
    let Some(saved_item) = ctx.stack.read() else {
        ctx.action_bar("Cannot read villager item");
        return UseResult::Fail;
    };
    let Ok(mob) = capsule::decode_item(&saved_item) else {
        ctx.action_bar("Villager item data is damaged");
        return UseResult::Fail;
    };
    let Ok(identity) = capsule::validate_mob(&mob) else {
        return UseResult::Fail;
    };
    let Ok(payload) = capsule::restore_payload(&mob) else {
        ctx.action_bar("Villager equipment data is damaged");
        return UseResult::Fail;
    };
    let Some(at) = target_position(ctx) else {
        return UseResult::Fail;
    };
    if !ctx.restore_held_mob(VILLAGER, &payload, at) {
        let message = match runtime.mob_lookup.lookup(ctx.world, uuid_bytes(identity)) {
            MobIdentity::Live(_) => "A villager with this UUID is already loaded",
            MobIdentity::Dormant(_) => "A villager with this UUID is saved in an unloaded chunk",
            MobIdentity::Unknown => "Cannot verify whether this villager already exists",
            MobIdentity::Absent => "Cannot release villager at this position",
        };
        ctx.action_bar(message);
        return UseResult::Fail;
    }
    ctx.cooldown(5);
    UseResult::Consume
}

moddedmc_api::export_mod!(EasyVillagers);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn station_presentation_contains_only_public_visual_fields() {
        assert_eq!(
            presentation_json(
                Some("minecraft:wheat_seeds"),
                [capsule::tests::sample().as_slice()],
                Some(3),
                true
            ),
            serde_json::json!({
                "crop_age": 3,
                "item_model": "minecraft:wheat_seeds",
                "occupied": true,
                "residents": [{
                    "type": "minecraft:plains",
                    "profession": "minecraft:librarian",
                    "baby": true,
                    "zombified": true,
                }],
            })
        );
        assert_eq!(
            presentation_json(None, [], None, false),
            serde_json::json!({"crop_age":null,"item_model":null,"occupied":false,"residents":[]})
        );
    }

    #[test]
    fn nbt_uuid_words_match_the_mob_api_big_endian_byte_order() {
        assert_eq!(
            uuid_bytes([0x0102_0304, -1, i32::MIN, i32::MAX]),
            [
                1, 2, 3, 4, 255, 255, 255, 255, 128, 0, 0, 0, 127, 255, 255, 255,
            ]
        );
    }

    #[test]
    fn placement_faces_and_adjacency_are_vanilla_order() {
        assert_eq!(face_offset(0), Some([0, -1, 0]));
        assert_eq!(face_offset(1), Some([0, 1, 0]));
        assert_eq!(face_offset(2), Some([0, 0, -1]));
        assert_eq!(face_offset(3), Some([0, 0, 1]));
        assert_eq!(face_offset(4), Some([-1, 0, 0]));
        assert_eq!(face_offset(5), Some([1, 0, 0]));
        assert_eq!(face_offset(6), None);
        let pos = Pos { x: 4, y: 64, z: -3 };
        assert_eq!(feet(adjacent(pos, 0).unwrap()), [4.5, 63.0, -2.5]);
        assert_eq!(feet(adjacent(pos, 5).unwrap()), [5.5, 64.0, -2.5]);
        assert!(adjacent(Pos { x: i32::MAX, ..pos }, 5).is_none());
    }
}
