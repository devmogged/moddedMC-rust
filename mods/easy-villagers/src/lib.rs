//! Easy Villagers, native stock-client edition: capture/release, persistent
//! utility stations, manual trading and automated trading.
//!
//! The dedicated vanilla-villager interaction and mob-storage host hooks are
//! mandatory. Capture only uses an empty main hand, so it never silently drops
//! a full villager capsule when the player's inventory is full.

pub mod capsule;
mod config;
mod sound;
pub mod station;
pub mod trading;
pub mod utility;

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
    time::{Duration, Instant},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, Content, WorldExtension},
    entities::{self, ENTITY_ALIVE, Entities, EntitiesExtension},
    interaction::{self, Interaction, InteractionExtension, UseMob, UseOnBlock, UseResult},
    inventory_menu::{self, Managed},
    item_input::{self, ItemInput},
    items::{self, Item, ItemDefaults},
    mobs::{self, MobStorage, Mobs, MobsExtension},
    player_transactions::{self, Transactions},
    projectile_world::{self, DispenseBehaviour, ProjectileWorld},
    stacks::{self, ItemStacks},
    worldgen_lookup::{self, WorldgenLookup},
};

const VILLAGER: &str = capsule::VILLAGER;
const ITEM: &str = capsule::ITEM;

struct Runtime {
    interaction: Interaction,
    defaults: ItemDefaults,
    content: Content,
    storage: MobStorage,
    input: ItemInput,
    stacks: Option<ItemStacks>,
    mobs: Option<Mobs>,
    entities: Entities,
    menus: Managed,
    equipment: moddedmc_api::equipment::Equipment,
    transactions: Transactions,
    tags: moddedmc_api::tags::Tags,
    loot: moddedmc_api::container_loot::ContainerLoot,
    worldgen: Option<WorldgenLookup>,
    effects: moddedmc_api::effects::Effects,
    presentation: moddedmc_api::block_entity_presentation::Presentation,
    lifecycle: moddedmc_api::lifecycle::Lifecycle,
    projectile_world: ProjectileWorld,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
/// Serialize live-villager capture across concurrent player callbacks. A
/// short-lived UUID claim rejects a callback that borrowed the same entity
/// before the first discard, then expires to keep memory bounded.
const CAPTURE_CLAIM_TTL: Duration = Duration::from_secs(30);
static CAPTURED: LazyLock<Mutex<HashMap<[i32; 4], Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn prune_capture_claims(claims: &mut HashMap<[i32; 4], Instant>, now: Instant) {
    claims.retain(|_, captured_at| now.saturating_duration_since(*captured_at) < CAPTURE_CLAIM_TTL);
}

/// MobStorage deliberately strips the Passengers NBT field. A villager must
/// therefore be a root entity with no direct passengers before its snapshot
/// is allowed to enter an item or machine. `vehicle` separately detects a
/// villager that is itself riding another entity.
fn safe_capture_relationships(vehicle: Option<i32>, passengers: &[i32]) -> bool {
    vehicle.is_none() && passengers.is_empty()
}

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
        content.require_active_entity_tick_end()?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::MobUse)?;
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
        mobs.require_extension(MobsExtension::VillagerSavedMerchant)?;
        let input = item_input::require()?;
        input.require_output()?;
        let menus = inventory_menu::require_managed()?;
        menus.require_limits()?;
        inventory_menu::require_before_slots()?;
        let equipment = moddedmc_api::equipment::require()?;
        equipment.require_stack_slot()?;
        equipment.require_armor_change()?;
        let stacks = stacks::require()?;
        stacks.require_extension(moddedmc_api::stacks::StacksExtension::Component)?;
        let loot = moddedmc_api::container_loot::require()?;
        loot.require_explicit_rolls()?;
        let effects = moddedmc_api::effects::require()?;
        effects.require_player_sound()?;
        let runtime = Runtime {
            interaction,
            defaults: items::require_defaults()?,
            content,
            storage: mobs::require_storage()?,
            input,
            stacks: Some(stacks),
            mobs: Some(mobs),
            entities,
            menus,
            equipment,
            transactions: player_transactions::require()?,
            tags: moddedmc_api::tags::require()?,
            loot,
            worldgen: worldgen_lookup::require().ok(),
            effects,
            presentation: moddedmc_api::block_entity_presentation::require()?,
            lifecycle: moddedmc_api::lifecycle::require()?.require_config_reload()?,
            projectile_world: projectile_world::require()?,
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
        runtime.interaction.on_use_on_block(registry, release)?;
        runtime
            .projectile_world
            .register_dispense::<VillagerDispense>(registry, ITEM)?;
        station::register(runtime.content, registry)?;
        utility::register(runtime.content, registry)?;
        utility::register_viewer_menu(runtime.menus, registry)?;
        runtime.interaction.on_use_block(registry, used_station)?;
        runtime
            .interaction
            .on_player_placed(registry, placed_station)?;
        runtime.content.on_tick(registry, tick_stations)?;
        runtime.content.on_active_entity_tick_end(
            registry,
            &[station::BLOCK, utility::BREEDER],
            tick_active_station,
        )?;
        runtime.content.on_replaced(registry, replaced_station)?;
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

fn publish_station(world: content::World<'_>, pos: Pos, state: u32) {
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let auto = runtime.content.state(station::BLOCK) == Some(state);
    if !auto && !utility::has_presentation(state) {
        return;
    }
    let Some(snapshot) = world
        .entity_snapshot(pos)
        .filter(|snapshot| snapshot.state == state)
    else {
        return;
    };
    let data = if auto {
        station::Station::read(&snapshot.nbt).map(|station| {
            presentation_json(
                station.workstation.as_deref(),
                !station.machine.villager.is_empty(),
                None,
            )
        })
    } else {
        utility::presentation(state, &snapshot.nbt)
    };
    if let Some(data) = data {
        let _ = runtime.presentation.publish(world, pos, 32, &data);
    }
}

fn presentation_json(model: Option<&str>, occupied: bool, crop_age: Option<i32>) -> String {
    serde_json::json!({
        "item_model": model,
        "occupied": occupied,
        "crop_age": crop_age,
    })
    .to_string()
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
    } else if runtime.content.state(utility::BREEDER) == Some(state) {
        utility::tick_breeder(world, now, pos, &snapshot);
    }
}

fn replaced_station(world: content::World<'_>, event: &content::ContentEvent) {
    if event.previous != event.state
        && let Some(runtime) = RUNTIME.get()
        && (runtime.content.state(station::BLOCK) == Some(event.previous)
            || utility::has_presentation(event.previous))
    {
        // The host also clears snapshots when the original entity disappears.
        let _ = runtime.presentation.publish(world, event.position, 32, "");
    }
    station::replaced(world, event);
    utility::replaced(world, event);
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

fn pick_up(ctx: &mut UseMob<'_>) -> UseResult {
    if !ctx.sneaking || !ctx.main_hand {
        return UseResult::Pass;
    }
    // The original allows adding the item to inventory if the hand is held.
    // We currently require an empty hand to avoid overflow and uncertain
    // hand/inventory rollback during cross-entity transfers.
    if ctx.stack.count() != 0 {
        return UseResult::Pass;
    }
    let Ok(mut captured) = CAPTURED.lock() else {
        return UseResult::Fail;
    };
    let Some(runtime) = RUNTIME.get() else {
        return UseResult::Fail;
    };
    let Some(mob) = ctx.mob else {
        return UseResult::Fail;
    };
    if !matches!(mob.type_id(), "villager" | VILLAGER) || mob.flags() & ENTITY_ALIVE == 0 {
        return UseResult::Pass;
    }
    let Some(mobs) = runtime.mobs else {
        return UseResult::Fail;
    };
    let passengers = mobs.passengers(mob);
    if !safe_capture_relationships(mob.vehicle(), &passengers) {
        // The generic snapshot intentionally excludes passenger NBT. Reject
        // before saving or writing the held item; never silently split a
        // mounted entity tree into a villager-only capsule.
        return UseResult::Fail;
    }
    let Some(saved) = runtime.storage.save(mob) else {
        return UseResult::Fail;
    };
    let Ok(identity) = capsule::validate_mob(&saved) else {
        return UseResult::Fail;
    };
    let now = Instant::now();
    prune_capture_claims(&mut captured, now);
    if captured.contains_key(&identity) {
        return UseResult::Fail;
    }
    let Ok(item) = capsule::encode_item(&saved) else {
        return UseResult::Fail;
    };
    // Save first, validate the prospective stack and write to the borrowed
    // held slot; if discard rejects the mob the item is immediately reverted.
    // The engine's UUID-aware restore rejects duplicate villagers, and an
    // atomic durable entity/inventory transaction is still an upstream need.
    if !ctx.stack.write(&item) {
        return UseResult::Fail;
    }
    if !mob.discard() {
        let restored = ctx.stack.write(&[]);
        if !restored {
            moddedmc_api::error("easy_villagers: capture rollback failed");
        }
        return UseResult::Fail;
    }
    captured.insert(identity, now);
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

impl DispenseBehaviour for VillagerDispense {
    fn dispense(world: content::World<'_>, position: Pos, facing: u8, stack: &[u8]) -> u8 {
        u8::from(dispense_villager(world, position, facing, stack).is_some())
    }
}

fn dispense_villager(
    world: content::World<'_>,
    position: Pos,
    facing: u8,
    stack: &[u8],
) -> Option<()> {
    // The callback owns neither the dispenser inventory nor a mutable stack.
    // Returning one is the only debit, and only after native restore succeeds.
    let at = feet(adjacent(position, facing)?);
    let runtime = RUNTIME.get()?;
    let mut captured = CAPTURED.try_lock().ok()?;
    let mob = capsule::decode_item(stack).ok()?;
    let identity = capsule::validate_mob(&mob).ok()?;
    let payload = capsule::dispenser_payload(&mob, facing).ok()?;
    if runtime
        .mobs
        .is_some_and(|mobs| mobs.by_uuid(world, &uuid_bytes(identity)).is_some())
    {
        return None;
    }
    runtime.storage.restore(world, VILLAGER, &payload, at)?;
    captured.remove(&identity);
    Some(())
}

fn release(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if ctx.item != ITEM {
        return UseResult::Pass;
    }
    let Ok(mut captured) = CAPTURED.lock() else {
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
    if runtime
        .mobs
        .is_some_and(|mobs| mobs.by_uuid(ctx.world, &uuid_bytes(identity)).is_some())
    {
        ctx.action_bar("A villager with this UUID is already loaded");
        return UseResult::Fail;
    }
    let Some(at) = target_position(ctx) else {
        return UseResult::Fail;
    };
    // Reject unloaded areas, occupied spaces and a duplicate live UUID
    // without touching the capsule or world; the vanilla mob loader does all
    // actual entity initialization including profession, offers, XP and age.
    if runtime
        .storage
        .restore(ctx.world, VILLAGER, &payload, at)
        .is_none()
    {
        ctx.action_bar("Cannot release villager at this position");
        return UseResult::Fail;
    }
    ctx.stack.shrink(1);
    captured.remove(&identity);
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
            serde_json::from_str::<serde_json::Value>(&presentation_json(
                Some("minecraft:wheat_seeds"),
                true,
                Some(3)
            ))
            .ok(),
            Some(
                serde_json::json!({"crop_age":3,"item_model":"minecraft:wheat_seeds","occupied":true})
            )
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&presentation_json(None, false, None)).ok(),
            Some(serde_json::json!({"crop_age":null,"item_model":null,"occupied":false}))
        );
    }

    #[test]
    fn capture_rejects_a_rider_or_any_direct_passenger() {
        assert!(safe_capture_relationships(None, &[]));
        assert!(!safe_capture_relationships(Some(17), &[]));
        assert!(!safe_capture_relationships(None, &[23]));
        assert!(!safe_capture_relationships(Some(17), &[23, 29]));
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
    fn capture_claims_block_same_tick_duplicates_but_expire_without_leaking() {
        let now = Instant::now();
        let stale = [1, 2, 3, 4];
        let current = [5, 6, 7, 8];
        let mut claims = HashMap::from([
            (stale, now - CAPTURE_CLAIM_TTL - Duration::from_secs(1)),
            (current, now),
        ]);
        prune_capture_claims(&mut claims, now);
        assert!(!claims.contains_key(&stale));
        assert!(claims.contains_key(&current));
        claims.insert(stale, now);
        assert!(claims.contains_key(&stale));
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
