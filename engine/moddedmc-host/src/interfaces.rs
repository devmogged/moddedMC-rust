//! Named versioned tables exposed to drop-in mods.

use std::{
    collections::HashSet,
    ffi::c_void,
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::abi::{self, ChunkCompletion, Reg, StopCallback, Str, code};
use pumpkin_core::{
    command::{
        argument_builder::{ArgumentBuilder, argument, command, literal},
        argument_types::{
            core::{
                float::FloatArgumentType, integer::IntegerArgumentType, string::StringArgumentType,
            },
            entity::EntityArgumentType,
            identifier::IdentifierArgumentType,
            uuid::UuidArgumentType,
        },
        context::{CommandContext, command_source::CommandSource},
        node::detached::DetachedNode,
    },
    entity::EntityBase,
    server::Server,
    world::{ChunkLoadTicket, World},
};
use pumpkin_util::{
    PermissionLvl,
    math::{boundingbox::BoundingBox, vector2::Vector2, vector3::Vector3},
    permission::{Permission, PermissionDefault},
    text::TextComponent,
};

use crate::{
    lock,
    native::{self, Forward, Native, SERVER, staging, text},
};

static WORLD: abi::WorldV1 = abi::WorldV1 {
    size: size_of::<abi::WorldV1>(),
    dimension: native::dimension,
    command_dimension,
    selection_bounds,
    has_online_players,
};
static CHUNKS: abi::ChunksV1 = abi::ChunksV1 {
    size: size_of::<abi::ChunksV1>(),
    is_generated,
    ensure_generated,
    saved_regions,
    region_status,
    generate_full,
    trim_saved,
    region_metadata,
};
static CHUNK_TICKETS: abi::ChunkTicketsV1 = abi::ChunkTicketsV1 {
    size: size_of::<abi::ChunkTicketsV1>(),
    acquire: acquire_ticket,
    release: release_ticket,
    count: ticket_count,
};
const DIMENSION_TRAVEL_V5: abi::DimensionTravelV5 = abi::DimensionTravelV5 {
    v4: abi::DimensionTravelV4 {
        v3: abi::DimensionTravelV3 {
            v2: abi::DimensionTravelV2 {
                v1: abi::DimensionTravelV1 {
                    size: size_of::<abi::DimensionTravelV10>(),
                    teleport: dimension_teleport,
                },
                guarded_local: guarded_local_travel,
            },
            guarded_local_hand: guarded_local_hand_travel,
        },
        guarded_dimension: guarded_dimension_teleport,
    },
    journaled_dimension: journaled_dimension_teleport,
};
static DIMENSION_TRAVEL: abi::DimensionTravelV10 = abi::DimensionTravelV10 {
    v9: abi::DimensionTravelV9 {
        v8: abi::DimensionTravelV8 {
            v7: abi::DimensionTravelV7 {
                v6: abi::DimensionTravelV6 {
                    v5: DIMENSION_TRAVEL_V5,
                    journaled_entity_tree,
                },
                journaled_dimension_slots: journaled_dimension_teleport_slots,
            },
            journaled_dimension_vitals: journaled_dimension_teleport_vitals,
        },
        journaled_dimension_archives: journaled_dimension_teleport_archives,
    },
    journaled_dimension_followers: journaled_dimension_teleport_followers,
};
static PORTAL_TRAVEL: abi::PortalTravelV1 = abi::PortalTravelV1 {
    size: size_of::<abi::PortalTravelV1>(),
    enter: portal_enter,
};

struct OwnedTicket {
    owner: String,
    id: u64,
    _chunks: Vec<ChunkLoadTicket>,
}

static TICKETS: Mutex<Vec<OwnedTicket>> = Mutex::new(Vec::new());
static NEXT_TICKET: AtomicU64 = AtomicU64::new(1);
static COMMANDS: abi::CommandsV1 = abi::CommandsV1 {
    size: size_of::<abi::CommandsV1>(),
    add: add_command,
    integer,
    feedback,
    string,
    select,
    online_player,
    failure,
    add_branches,
    float,
    add_tree,
    uuid,
    cached_player_uuid,
    origin: command_origin,
    cached_player_name,
};
static LIFECYCLE: abi::LifecycleV1 = abi::LifecycleV1 {
    size: size_of::<abi::LifecycleV1>(),
    on_stopping,
    on_player_join,
    send_component,
    on_config_reload,
    on_started,
};

#[allow(clippy::too_many_lines)] // One flat nameÃƒÂ¢Ã¢â‚¬Â Ã¢â‚¬â„¢table match; splitting hides the registry.
pub unsafe extern "C" fn get_interface(name: Str, version: u32) -> *const c_void {
    // SAFETY: the name is borrowed for this call.
    match (unsafe { name.str() }, version) {
        (abi::CONTENT, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::CONTENT).cast()
        }
        (abi::WEATHERING_COPPER, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::WEATHERING_COPPER).cast()
        }
        (abi::ITEMS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::ITEMS).cast()
        }
        (abi::MINING_OVERFLOW, 1) => ptr::from_ref(&crate::content::MINING_OVERFLOW).cast(),
        (abi::ITEM_DEFAULTS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::ITEM_DEFAULTS).cast()
        }
        (abi::COMPOSTABILITY, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::trade_compost::COMPOSTABILITY).cast()
        }
        (abi::VANILLA_ITEM_OVERRIDES, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::trade_compost::VANILLA_ITEM_OVERRIDES).cast()
        }
        (abi::ANVIL_RULES, 1) => ptr::from_ref(&crate::anvil::ANVIL_RULES).cast(),
        (abi::ANVIL_RECIPES, 1) => ptr::from_ref(&crate::anvil::ANVIL_RECIPES).cast(),
        (abi::STACK_INTERACTIONS, 1) => ptr::from_ref(&crate::stack_interactions::TABLE).cast(),
        (abi::STACK_INTERACTIONS, 2) => {
            ptr::from_ref(&crate::stack_interactions::archived::TABLE.v2).cast()
        }
        (abi::STACK_INTERACTIONS, 3) => {
            ptr::from_ref(&crate::stack_interactions::archived::TABLE).cast()
        }
        (abi::STACK_INTERACTIONS, 4) => {
            ptr::from_ref(&crate::stack_interactions::archived::BINDING_TABLE).cast()
        }
        (abi::STACK_INTERACTIONS, 5) => {
            ptr::from_ref(&crate::stack_interactions::archived::OBSERVER_TABLE).cast()
        }
        (abi::STACK_INTERACTIONS, 6) => {
            ptr::from_ref(&crate::stack_interactions::archived::SPLIT_TABLE).cast()
        }
        (abi::STACK_INTERACTIONS, 7) => {
            ptr::from_ref(&crate::stack_interactions::archived::WORLD_TABLE).cast()
        }
        (abi::STACK_INTERACTIONS, 8) => {
            ptr::from_ref(&crate::stack_interactions::archived::SPLIT_BINDING_TABLE).cast()
        }
        (abi::STACK_INTERACTIONS, 9) => {
            ptr::from_ref(&crate::stack_interactions::archived::FEEDBACK_TABLE).cast()
        }
        (abi::HOTBAR_PLACEMENT, 1) => ptr::from_ref(&crate::interaction::HOTBAR_PLACEMENT).cast(),
        (abi::STORED_ITEM_PLACEMENT, 1) => {
            ptr::from_ref(&crate::interaction::stored_placement::TABLE).cast()
        }
        (abi::HELD_FACE_PATTERN, 1) => {
            ptr::from_ref(&crate::interaction::face_pattern::TABLE).cast()
        }
        (abi::HELD_MAP_WAYPOINT, 1) => {
            ptr::from_ref(&crate::interaction::map_waypoint::TABLE).cast()
        }
        (abi::BLOCK_REPLACEMENT_SELECTION, 1) => {
            ptr::from_ref(&crate::interaction::BLOCK_REPLACEMENT_SELECTION).cast()
        }
        (abi::NATIVE_BLOCK_RULES, 1 | 2) => {
            native::request_pre_world();
            ptr::from_ref(&crate::native_block_rules::NATIVE_BLOCK_RULES).cast()
        }
        (abi::WANDERING_TRADES, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::trade_compost::WANDERING_TRADES).cast()
        }
        (abi::VILLAGER_TRADES, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::trade_compost::VILLAGER_TRADES).cast()
        }
        (abi::ARROW_AMMO, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::ARROW_AMMO).cast()
        }
        (abi::SEEDED_BLOCK_BIOME, 1) => ptr::from_ref(&crate::content::SEEDED_BLOCK_BIOME).cast(),
        (abi::BLOCK_WORLD, 1) => ptr::from_ref(&crate::content::WORLD).cast(),
        (abi::BLOCK_SELECTION_SHAPE, 1) => {
            ptr::from_ref(&crate::content::BLOCK_SELECTION_SHAPE).cast()
        }
        (abi::ARCHIVED_CELL_TRANSITION, 1) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::ARCHIVED_CELL_TRANSITION).cast()
        }
        (abi::ARCHIVED_CELL_TRANSITION, 2) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::ARCHIVED_CELL_TRANSITION_V2)
                .cast()
        }
        (abi::ARCHIVED_CELL_TRANSITION, 3) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::ARCHIVED_CELL_TRANSITION_V3)
                .cast()
        }
        (abi::ARCHIVED_CELL_TRANSITION, 4) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::ARCHIVED_CELL_TRANSITION_V4)
                .cast()
        }
        (abi::MULTI_ENTITY_CAS, 1) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS).cast()
        }
        (abi::MULTI_ENTITY_CAS, 2) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V2).cast()
        }
        (abi::MULTI_ENTITY_CAS, 3) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V3).cast()
        }
        (abi::MULTI_ENTITY_CAS, 4) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V4).cast()
        }
        (abi::MULTI_ENTITY_CAS, 5) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V5).cast()
        }
        (abi::MULTI_ENTITY_CAS, 6) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V6).cast()
        }
        (abi::MULTI_ENTITY_CAS, 13) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V13).cast()
        }
        (abi::MULTI_ENTITY_CAS, 12) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V12).cast()
        }
        (abi::MULTI_ENTITY_CAS, 11) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V11).cast()
        }
        (abi::MULTI_ENTITY_CAS, 10) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V10).cast()
        }
        (abi::MULTI_ENTITY_CAS, 9) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V9).cast()
        }
        (abi::MULTI_ENTITY_CAS, 8) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V8).cast()
        }
        (abi::MULTI_ENTITY_CAS, 7) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::MULTI_ENTITY_CAS_V7).cast()
        }
        (abi::ADMITTED_CELL_PLACEMENT, 1) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::ADMITTED_CELL_PLACEMENT).cast()
        }
        (abi::ADMITTED_CELL_PLACEMENT, 2) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::ADMITTED_CELL_PLACEMENT_V2)
                .cast()
        }
        (abi::ADMITTED_CELL_PLACEMENT, 3) => {
            ptr::from_ref(&crate::menu_checkpoint::transfer::block::ADMITTED_CELL_PLACEMENT_V3)
                .cast()
        }
        (abi::ACTOR_HOPPER, 2) => {
            native::request_pre_world();
            ptr::from_ref(&crate::containers::actor_hopper::ACTOR_HOPPER_V2).cast()
        }
        (abi::ACTOR_HOPPER, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::containers::actor_hopper::ACTOR_HOPPER).cast()
        }
        (abi::LINKED_ITEM_ACTIONS, 1) => {
            ptr::from_ref(&crate::containers::mixed::LINKED_ITEM_ACTIONS).cast()
        }
        (abi::LINKED_ITEM_ACTIONS, 2) => {
            ptr::from_ref(&crate::containers::mixed::LINKED_ITEM_ACTIONS_V2).cast()
        }

        (abi::LINKED_ITEM_TRANSFER, 1) => {
            ptr::from_ref(&crate::containers::mixed::LINKED_ITEM_TRANSFER).cast()
        }

        (abi::LINKED_MANAGED_SLOT_EDIT, 1) => {
            ptr::from_ref(&crate::player_transactions::linked_managed_slots::TABLE).cast()
        }
        (abi::LINKED_MANAGED_SLOT_EDIT, 2) => {
            ptr::from_ref(&crate::player_transactions::linked_managed_slots::TABLE_V2).cast()
        }
        (abi::LINKED_INVENTORY_TRANSFER, 1) => {
            ptr::from_ref(&crate::containers::LINKED_INVENTORY_TRANSFER).cast()
        }
        (abi::CONTENT_INVENTORY_TRANSFER, 1) => {
            ptr::from_ref(&crate::containers::CONTENT_INVENTORY_TRANSFER.base).cast()
        }
        (abi::CONTENT_INVENTORY_TRANSFER, 2) => {
            ptr::from_ref(&crate::containers::CONTENT_INVENTORY_TRANSFER).cast()
        }
        (abi::CAMPFIRE_INPUTS, 1) => ptr::from_ref(&crate::containers::campfire::INTERFACE).cast(),
        (abi::JUKEBOX_RECORDS, 1) => ptr::from_ref(&crate::containers::jukebox::INTERFACE).cast(),
        (abi::NATIVE_INVENTORY_TRANSFER, 1) => ptr::from_ref(
            &crate::containers::mixed::NATIVE_INVENTORY_TRANSFER
                .base
                .base
                .base,
        )
        .cast(),
        (abi::NATIVE_INVENTORY_TRANSFER, 2) => ptr::from_ref(
            &crate::containers::mixed::NATIVE_INVENTORY_TRANSFER
                .base
                .base,
        )
        .cast(),
        (abi::NATIVE_INVENTORY_TRANSFER, 3) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER.base).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 4) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 5) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V5).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 6) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V6).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 7) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V7).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 8) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V8).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 9) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V9).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 10) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V10).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 11) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V11).cast()
        }
        (abi::MACHINE_NATIVE_ITEM_PLACEMENT, 1) => {
            ptr::from_ref(&crate::containers::mixed::MACHINE_NATIVE_ITEM_PLACEMENT).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 23) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V23).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 22) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V22).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 21) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V21).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 20) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V20).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 19) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V19).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 18) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V18).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 17) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V17).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 16) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V16).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 15) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V15).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 14) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V14).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 13) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V13).cast()
        }
        (abi::NATIVE_INVENTORY_TRANSFER, 12) => {
            ptr::from_ref(&crate::containers::mixed::NATIVE_INVENTORY_TRANSFER_V12).cast()
        }
        (abi::NATIVE_CONTAINER_DEPOSIT, 1) => {
            ptr::from_ref(&crate::containers::NATIVE_CONTAINER_DEPOSIT).cast()
        }
        (abi::NATIVE_CONTAINER_WITHDRAW, 1) => {
            ptr::from_ref(&crate::containers::NATIVE_CONTAINER_WITHDRAW).cast()
        }
        (abi::NATIVE_CONTAINER_WITHDRAW, 2) => {
            ptr::from_ref(&crate::containers::NATIVE_CONTAINER_WITHDRAW_V2).cast()
        }
        (abi::NATIVE_CONTAINER_WITHDRAW, 3) => {
            ptr::from_ref(&crate::containers::NATIVE_CONTAINER_WITHDRAW_V3).cast()
        }
        (abi::NATIVE_CONTAINER_WITHDRAW, 4) => {
            ptr::from_ref(&crate::containers::NATIVE_CONTAINER_WITHDRAW_V4).cast()
        }
        (abi::GUARDED_ARCHIVE_TRANSFER, 2) => {
            ptr::from_ref(&crate::containers::mixed::GUARDED_ARCHIVE_TRANSFER_V2).cast()
        }
        (abi::GUARDED_ARCHIVE_TRANSFER, 1) => {
            ptr::from_ref(&crate::containers::mixed::GUARDED_ARCHIVE_TRANSFER).cast()
        }
        (abi::GUARDED_ITEM_DEBIT, 2) => {
            ptr::from_ref(&crate::containers::mixed::GUARDED_ARCHIVE_DEBIT).cast()
        }
        (abi::GUARDED_ITEM_DEBIT, 1) => {
            ptr::from_ref(&crate::containers::GUARDED_ITEM_DEBIT).cast()
        }
        (abi::ADJACENT_MIXED_ITEM_BATCH, 1) => {
            ptr::from_ref(&crate::containers::mixed::batch::ADJACENT_TABLE).cast()
        }
        (abi::MIXED_ITEM_BATCH, 1) => ptr::from_ref(&crate::containers::mixed::batch::TABLE).cast(),
        (abi::MIXED_ITEM_BATCH, 2) => {
            ptr::from_ref(&crate::containers::mixed::batch::TABLE_V2).cast()
        }
        (abi::MIXED_ITEM_TRANSFER, 1) => {
            ptr::from_ref(&crate::containers::MIXED_ITEM_TRANSFER).cast()
        }
        (abi::MIXED_ITEM_TRANSFER, 2) => {
            ptr::from_ref(&crate::containers::MIXED_ITEM_TRANSFER_V2).cast()
        }
        (abi::MIXED_ITEM_TRANSFER, 3) => {
            ptr::from_ref(&crate::containers::MIXED_ITEM_TRANSFER_V3).cast()
        }
        (abi::MIXED_ITEM_TRANSFER, 4) => {
            ptr::from_ref(&crate::containers::mixed::adjacent::TRANSFER).cast()
        }
        (abi::MIXED_ITEM_TRANSFER, 6) => {
            ptr::from_ref(&crate::containers::mixed::adjacent::ARCHIVE_DEBIT).cast()
        }
        (abi::MIXED_ITEM_TRANSFER, 5) => {
            ptr::from_ref(&crate::containers::mixed::adjacent::ARCHIVE_TRANSFER).cast()
        }
        (abi::ARCHIVE_BUCKET, 1 | 2) => {
            ptr::from_ref(&crate::fluid_world::archive_bucket::TABLE).cast()
        }
        (abi::LINKED_FLUID_TRANSFER, 3) => {
            ptr::from_ref(&crate::fluid_world::LINKED_FLUID_TRANSFER_V3).cast()
        }
        (abi::LINKED_FLUID_TRANSFER, 4) => {
            ptr::from_ref(&crate::fluid_world::LINKED_FLUID_TRANSFER_V4).cast()
        }
        (abi::LINKED_FLUID_TRANSFER, 6) => {
            ptr::from_ref(&crate::fluid_world::LINKED_FLUID_TRANSFER_V6).cast()
        }
        (abi::LINKED_FLUID_TRANSFER, 5) => {
            ptr::from_ref(&crate::fluid_world::LINKED_FLUID_TRANSFER_V5).cast()
        }
        (abi::LINKED_FLUID_TRANSFER, 1 | 2) => {
            ptr::from_ref(&crate::fluid_world::LINKED_FLUID_TRANSFER).cast()
        }
        (abi::FLUID_STOCK_VIEW, 1) => {
            ptr::from_ref(&crate::fluid_world::stock_view::TABLE.base).cast()
        }
        (abi::FLUID_STOCK_VIEW, 2) => ptr::from_ref(&crate::fluid_world::stock_view::TABLE).cast(),
        (abi::MIXED_FLUID_TRANSFER, 7) => {
            ptr::from_ref(&crate::fluid_world::live_provider::RETAINED).cast()
        }
        (abi::MIXED_FLUID_TRANSFER, 6) => {
            ptr::from_ref(&crate::fluid_world::LIVE_PROVIDER_TRANSFER).cast()
        }
        (abi::MIXED_FLUID_TRANSFER, 5) => {
            ptr::from_ref(&crate::fluid_world::MACHINE_SOURCE_PLACEMENT).cast()
        }
        (abi::MIXED_FLUID_TRANSFER, 4) => {
            ptr::from_ref(&crate::fluid_world::SOURCE_PLACEMENT).cast()
        }
        (abi::MIXED_FLUID_TRANSFER, 3) => {
            ptr::from_ref(&crate::fluid_world::PLAYER_FLUID_TRANSFER).cast()
        }
        (abi::MIXED_FLUID_TRANSFER, 2) => {
            ptr::from_ref(&crate::fluid_world::FLUID_PROVIDER_PLANS).cast()
        }
        (abi::MIXED_FLUID_TRANSFER, 1) => {
            ptr::from_ref(&crate::fluid_world::MIXED_FLUID_TRANSFER).cast()
        }
        (abi::BLOCK_PHYSICS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::BLOCK_PHYSICS).cast()
        }
        (abi::STATE_LANDING, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::STATE_LANDING).cast()
        }
        (abi::BLOCK_TICKS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::BLOCK_TICKS).cast()
        }
        (abi::BLOCK_LIGHT, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::BLOCK_LIGHT).cast()
        }
        (abi::BLOCK_PATH, 1) => ptr::from_ref(&crate::content::BLOCK_PATH).cast(),
        (abi::BLOCK_FIRE, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::BLOCK_FIRE).cast()
        }
        (abi::STRUCTURE_CELLS, 1) => ptr::from_ref(&crate::structure_cells::TABLE).cast(),
        (abi::BREWING, 1) => ptr::from_ref(&crate::brewing::BREWING).cast(),
        (abi::BREWING, 2) => ptr::from_ref(&crate::brewing::MATCHING).cast(),
        (abi::REGISTERED_BREWING, 1) => ptr::from_ref(&crate::brewing::REGISTERED).cast(),
        (abi::MOUNTED_NATIVE_DISPENSING, 1) => {
            ptr::from_ref(&crate::mounted_native_dispensing::TABLE).cast()
        }
        (abi::MOUNTED_NATIVE_DISPENSING, 2) => {
            ptr::from_ref(&crate::mounted_native_dispensing::WITH_EGGS).cast()
        }
        (abi::MACHINE_FIREWORKS, 1) => ptr::from_ref(&crate::machine_fireworks::TABLE).cast(),
        (abi::JOURNALED_PROJECTILE_LAUNCH, 1) => {
            ptr::from_ref(&crate::journaled_projectiles::JOURNALED_LAUNCH).cast()
        }
        (abi::JOURNALED_PROJECTILE_LAUNCH, 2) => {
            ptr::from_ref(&crate::journaled_projectiles::VANILLA_LAUNCH).cast()
        }
        (abi::JOURNALED_PROJECTILE_LAUNCH, 3) => {
            ptr::from_ref(&crate::journaled_projectiles::ITEM_LAUNCH).cast()
        }
        (abi::NATIVE_MOB_LIFECYCLE, 1) => ptr::from_ref(&crate::native_mobs::TABLE).cast(),
        (abi::PROJECTILE_STATE, 1) => ptr::from_ref(&crate::projectile_world::STATE).cast(),
        (abi::MOB_REPLACEMENT, 1) => {
            ptr::from_ref(&crate::player_transactions::mob_replacement::TABLE).cast()
        }
        (abi::ACTOR_RIDER_TRANSACTION, 1) => {
            ptr::from_ref(&crate::player_transactions::ACTOR_RIDER_TRANSACTION).cast()
        }
        (abi::MOB_CONTAINERS, 1) => ptr::from_ref(&crate::interaction::MOB_CONTAINERS).cast(),
        (abi::MOB_HAND_TRANSACTION, 1) => {
            ptr::from_ref(&crate::interaction::MOB_HAND_TRANSACTION).cast()
        }
        (abi::ARMOR_STAND_CHEST_SWAP, 1) => {
            ptr::from_ref(&crate::interaction::ARMOR_STAND_CHEST_SWAP).cast()
        }
        (abi::ARROW_RECOVERY, 1) => ptr::from_ref(&crate::entities::ARROW_RECOVERY).cast(),
        (abi::PLAYER_LOCALE, 1) => ptr::from_ref(&native::PLAYER_LOCALE).cast(),
        (abi::MENU_LAYOUT, 1) => ptr::from_ref(&native::MENU_LAYOUT).cast(),
        (abi::MERCHANT_SCREEN, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::merchant_screen::MERCHANT_SCREEN).cast()
        }
        (abi::DISPENSE_MOBS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::projectile_world::DISPENSE_MOBS).cast()
        }
        (abi::DISPENSE_TARGET, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::projectile_world::DISPENSE_TARGET).cast()
        }
        (abi::PROJECTILE_WORLD, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::projectile_world::PROJECTILE_WORLD).cast()
        }
        (abi::PROJECTILE_WORLD, 2) => {
            native::request_pre_world();
            ptr::from_ref(&crate::projectile_world::PROJECTILE_CONTEXT).cast()
        }
        (abi::PROJECTILE_WORLD, 3) => {
            native::request_pre_world();
            ptr::from_ref(&crate::projectile_world::NATIVE_ARROWS).cast()
        }
        (abi::PROJECTILE_WORLD, 4) => {
            native::request_pre_world();
            ptr::from_ref(&crate::projectile_world::NATIVE_SPLASH).cast()
        }
        (abi::PROJECTILE_WORLD, 5) => {
            native::request_pre_world();
            ptr::from_ref(&crate::projectile_world::PROJECTILE_CELLS).cast()
        }
        (abi::ACTOR_PROJECTILE_CONTACT, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::projectile_world::ACTOR_CONTACT).cast()
        }
        (abi::NAMED_ACTOR_PRESENTATION, 1) => {
            ptr::from_ref(&crate::mob_presentation::NAMED_ACTOR_TABLE).cast()
        }
        (abi::NAMED_PROJECTILES, 3) => {
            native::request_pre_world();
            ptr::from_ref(&crate::native_entity::NAMED_ACTORS).cast()
        }
        (abi::NAMED_PROJECTILES, 2) => {
            ptr::from_ref(&crate::native_entity::NAMED_PROJECTILE_COMMANDS).cast()
        }
        (abi::NAMED_PROJECTILES, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::native_entity::NAMED_PROJECTILES).cast()
        }
        (abi::BLOCK_PLACEMENT, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::BLOCK_PLACEMENT).cast()
        }
        (abi::ENERGY_WORLD, 1) => ptr::from_ref(&crate::energy_world::ENERGY_WORLD).cast(),
        (abi::FLUID_WORLD, 1) => ptr::from_ref(&crate::fluid_world::FLUID_WORLD).cast(),
        (abi::FLUID_REACTIONS, 1) => ptr::from_ref(&crate::content::FLUID_REACTIONS.base).cast(),
        (abi::FLUID_REACTIONS, 2) => ptr::from_ref(&crate::content::FLUID_REACTIONS).cast(),
        (abi::BOAT_PHYSICS, 1) => ptr::from_ref(&crate::boat_physics::BOAT_PHYSICS).cast(),
        (moddedmc_api::services::fluid_handlers::NAME, 1) => {
            ptr::from_ref(&crate::fluid_world::FLUID_HANDLERS).cast()
        }
        (abi::LOADED_VOLUME, 1) => ptr::from_ref(&crate::loaded_volume::LOADED_VOLUME).cast(),
        (abi::LOADED_VOLUME, 2) => ptr::from_ref(&crate::loaded_volume::ROTATED_VOLUME).cast(),
        (abi::LOADED_VOLUME, 3) => ptr::from_ref(&crate::loaded_volume::MOVEMENT_SHAPES).cast(),
        (abi::VOLUME_CONTACTS, 1) => ptr::from_ref(&crate::loaded_volume::CONTACTS).cast(),
        (abi::LOADED_CELL_REPLACE, 1) => ptr::from_ref(&crate::loaded_volume::CELL_REPLACE).cast(),
        (abi::ACTOR_LEASHES, 1) => ptr::from_ref(&crate::actor_leashes::LEASHES).cast(),
        (abi::ACTOR_CONTROLS, 1) => ptr::from_ref(&crate::actor_controls::CONTROLS).cast(),
        (abi::REMOTE_VIEW, 1) => ptr::from_ref(&crate::remote_view::REMOTE_VIEW).cast(),
        (abi::BORROWED_CAMERA, 1) => ptr::from_ref(&crate::remote_view::BORROWED_CAMERA).cast(),
        (abi::ENTITIES, 1) => ptr::from_ref(&crate::content::ENTITIES).cast(),
        (abi::DELAYED_ITEM_DROP, 1) => ptr::from_ref(&crate::stacks::DELAYED_ITEM_DROP).cast(),
        (abi::ITEM_STACKS, 1) => ptr::from_ref(&crate::stacks::ITEM_STACKS).cast(),
        (abi::GROUND_ENTITIES, 1) => ptr::from_ref(&crate::stacks::GROUND_ENTITIES).cast(),
        (abi::CARRIED_ITEM_TICKS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::CARRIED_ITEM_TICKS).cast()
        }
        (abi::NESTED_WEARER_OBSERVERS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::content::NESTED_WEARER_OBSERVERS).cast()
        }
        (abi::GROUND_CONTAINER_INSERT, 1) => {
            ptr::from_ref(&crate::containers::GROUND_INSERT).cast()
        }
        (abi::JOURNALED_GROUND_TAKE, 1) => ptr::from_ref(&crate::stacks::JOURNALED_TAKE).cast(),
        (abi::GROUND_ITEM_CELLS, 1..=3) => ptr::from_ref(&crate::stacks::GROUND_ITEM_CELLS).cast(),
        (abi::GROUND_ARCHIVE_SPAWN, 1) => ptr::from_ref(&crate::stacks::ARCHIVE_SPAWN).cast(),
        (abi::GROUND_ITEM_OUTPUTS, 1) => ptr::from_ref(&crate::stacks::GROUND_ITEM_OUTPUTS).cast(),
        (abi::PLAYER_SLOT_OUTPUTS, 1) => {
            ptr::from_ref(&crate::player_transactions::PLAYER_SLOT_OUTPUTS).cast()
        }
        (abi::PLAYER_PAIR_SLOTS, 1) => {
            ptr::from_ref(&crate::player_transactions::PAIR_SLOTS).cast()
        }
        (abi::CROSS_WORLD_PLAYER_PAIR_SLOTS, 1) => {
            ptr::from_ref(&crate::player_transactions::CROSS_WORLD_PAIR_SLOTS).cast()
        }
        (abi::ITEM_TRANSFER_HOOKS, 1) => {
            ptr::from_ref(&crate::player_transactions::TRANSFER_HOOKS).cast()
        }
        (abi::ITEM_CUSTODY_AUDIT, 1) => ptr::from_ref(&crate::item_custody::TABLE).cast(),
        (abi::ITEM_CUSTODY_AUDIT, 2) => ptr::from_ref(&crate::item_custody::TABLE_V2).cast(),
        (abi::ARCHIVE_ITEM_TRANSFER, 1) => {
            ptr::from_ref(&crate::player_transactions::ARCHIVE_TRANSFER).cast()
        }
        (abi::ARCHIVE_ITEM_TRANSFER, 2) => {
            ptr::from_ref(&crate::player_transactions::ARCHIVE_TRANSFER_V2).cast()
        }
        (abi::ARCHIVE_ITEM_TRANSFER, 3) => {
            ptr::from_ref(&crate::player_transactions::ARCHIVE_TRANSFER_V3).cast()
        }
        (abi::ARCHIVE_ITEM_TRANSFER, 4) => {
            ptr::from_ref(&crate::player_transactions::ARCHIVE_TRANSFER_V4).cast()
        }
        (abi::ARCHIVE_ITEM_TRANSFER, 5) => {
            ptr::from_ref(&crate::player_transactions::ARCHIVE_TRANSFER_V6.base).cast()
        }
        (abi::ARCHIVE_ITEM_TRANSFER, 6) => {
            ptr::from_ref(&crate::player_transactions::ARCHIVE_TRANSFER_V6).cast()
        }
        (abi::EQUIPPED_ARCHIVE_TRANSACTION, 1) => {
            ptr::from_ref(&crate::player_transactions::EQUIPPED_ARCHIVE_TRANSACTIONS).cast()
        }
        (abi::ITEM_INSPECTION, 1) => ptr::from_ref(&crate::stacks::ITEM_INSPECTION).cast(),
        (abi::CRAFTING, 1) => ptr::from_ref(&crate::crafting::CRAFTING).cast(),
        (abi::RECIPE_SELECTION, 1) => ptr::from_ref(&crate::crafting::RECIPE_SELECTION).cast(),
        (abi::CONNECTIONLESS_PLAYER, 1) => {
            ptr::from_ref(&crate::connectionless_player::TABLE).cast()
        }
        (abi::DISPLAYS, 1) => ptr::from_ref(&crate::stacks::DISPLAYS_TABLE).cast(),
        (abi::ITEM_DISPLAY_ALTERNATIVES, 1) => {
            ptr::from_ref(&crate::stacks::ITEM_DISPLAY_ALTERNATIVES_TABLE).cast()
        }
        (abi::BLOCK_BREAK_PROGRESS, 1) => {
            ptr::from_ref(&crate::effects::BLOCK_BREAK_PROGRESS).cast()
        }
        (abi::EFFECTS, 1) => ptr::from_ref(&crate::effects::EFFECTS).cast(),
        (abi::EFFECT_BREATHING, 1) => ptr::from_ref(&crate::custom_effects::BREATHING).cast(),
        (abi::WORLD_EXPLOSION, 1) => ptr::from_ref(&crate::effects::WORLD_EXPLOSION).cast(),
        (abi::PRIVATE_MESH, 1) => ptr::from_ref(&crate::private_mesh::TABLE).cast(),
        (abi::PLACEMENT_PRESENTATION, 1) => {
            ptr::from_ref(&crate::placement_presentation::TABLE).cast()
        }
        (abi::PRIVATE_MESH, 2) => ptr::from_ref(&crate::private_mesh::TABLE_V2).cast(),
        (abi::PRIVATE_MESH, 3) => ptr::from_ref(&crate::private_mesh::TABLE_V3).cast(),
        (abi::WORLD_MESH, 1) => ptr::from_ref(&crate::world_mesh::TABLE).cast(),
        (abi::WORLD_MESH, 2) => ptr::from_ref(&crate::world_mesh::TABLE_V2).cast(),
        (abi::VANILLA_LIGHTNING_VICTIM, 1) if crate::effects::victim_hook_available() => {
            ptr::from_ref(&crate::effects::VANILLA_LIGHTNING_VICTIM).cast()
        }
        (abi::LIGHTNING, 1) => ptr::from_ref(&crate::effects::LIGHTNING).cast(),
        (abi::NAMED_MOB_CONVERSIONS, 1) => {
            ptr::from_ref(&crate::mobs::NAMED_MOB_CONVERSIONS).cast()
        }
        (abi::MOBS, 1) => ptr::from_ref(&crate::mobs::MOBS).cast(),
        (abi::VANILLA_MOB_ADVANCEMENTS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::mobs::VANILLA_MOB_ADVANCEMENTS).cast()
        }
        (abi::FISH_GROUND_FLOP, 1) => ptr::from_ref(&crate::mobs::FISH_GROUND_FLOP).cast(),
        (abi::FISH_BUCKETS, 1) => ptr::from_ref(&crate::content::FISH_BUCKETS).cast(),
        (abi::FISH_BUCKETS, 2) => ptr::from_ref(&crate::content::NATIVE_FISH_BUCKETS).cast(),
        (abi::SPAWN_EGGS, 1) => ptr::from_ref(&crate::content::SPAWN_EGGS).cast(),
        (abi::JUVENILE_RETENTION, 1) => ptr::from_ref(&crate::mobs::JUVENILE_RETENTION).cast(),
        (abi::CUSTOM_BREEDING, 1) => ptr::from_ref(&crate::mob_ai::CUSTOM_BREEDING).cast(),
        (abi::PIG_LITTERS, 1) => ptr::from_ref(&crate::mob_ai::PIG_LITTERS).cast(),
        (abi::ARMOR_STANDS, 1) => ptr::from_ref(&crate::mob_ai::ARMOR_STANDS).cast(),
        (abi::EQUINE_SWIMMING, 1) => ptr::from_ref(&crate::mob_ai::EQUINE_SWIMMING).cast(),
        (abi::MOB_DEATH_RULES, 1) => ptr::from_ref(&crate::mob_ai::MOB_DEATH_RULES).cast(),
        (abi::SLIME_SPLITS, 1) => ptr::from_ref(&crate::mob_ai::SLIME_SPLITS).cast(),
        (abi::SLIME_SPLITS, 2) => ptr::from_ref(&crate::mob_ai::REGISTERED_SLIME_SPLITS).cast(),
        (abi::LIVING_FALLS, 1) => ptr::from_ref(&crate::mob_ai::LIVING_FALLS).cast(),
        (abi::DRAGON_FIGHT_DROPS, 1) => ptr::from_ref(&crate::dragon_fight_drops::TABLE).cast(),
        (abi::MOB_LOOT, 1) => ptr::from_ref(&crate::mobs::MOB_LOOT).cast(),
        (abi::NAMED_NATURAL_SPAWNS, 1) => ptr::from_ref(&crate::mobs::NAMED_NATURAL_SPAWNS).cast(),
        (abi::MOB_STORAGE, 1) => ptr::from_ref(&crate::mobs::MOB_STORAGE).cast(),
        (abi::MOB_STORAGE, 2) => ptr::from_ref(&crate::mobs::MOB_STORAGE_V2).cast(),
        (abi::MOB_STORAGE, 3) => ptr::from_ref(&crate::mobs::MOB_STORAGE_V3).cast(),
        (abi::STRUCTURE_MOBS, 1) => ptr::from_ref(&crate::mobs::STRUCTURE_MOBS).cast(),
        (abi::MOB_HEALTH, 1) => ptr::from_ref(&crate::mobs::MOB_HEALTH).cast(),
        (abi::ATTRIBUTE_MODIFIERS, 1) => ptr::from_ref(&crate::mobs::ATTRIBUTE_MODIFIERS).cast(),
        (abi::MOB_LIFECYCLE, 1) => ptr::from_ref(&crate::mobs::MOB_LIFECYCLE).cast(),

        (abi::MOB_PRESENTATION, 1) => ptr::from_ref(&crate::mob_presentation::TABLE).cast(),
        (abi::CLIENT_PRESENTATION, 1) => ptr::from_ref(&crate::client_presentation::TABLE).cast(),
        (abi::MANAGED_RECIPE_TRANSFER, 1) => {
            ptr::from_ref(&crate::inventory_menu::presentation::transfer::TABLE).cast()
        }
        (abi::NATIVE_SCREEN_SLOT_STYLE, 1) => {
            ptr::from_ref(&crate::inventory_menu::presentation::SLOT_STYLE_TABLE).cast()
        }
        (abi::NATIVE_SCREEN_SEARCH, 5) => {
            ptr::from_ref(&crate::inventory_menu::presentation::PHYSICAL_SEARCH_TABLE).cast()
        }
        (abi::NATIVE_SCREEN_SEARCH, 4) => {
            ptr::from_ref(&crate::inventory_menu::presentation::PREVIEW_TABLE).cast()
        }
        (abi::NATIVE_SCREEN_SEARCH, 3) => {
            ptr::from_ref(&crate::inventory_menu::presentation::INSERT_TABLE).cast()
        }
        (abi::NATIVE_SCREEN_SEARCH, 2) => {
            ptr::from_ref(&crate::inventory_menu::presentation::WHEEL_TABLE).cast()
        }
        (abi::NATIVE_SCREEN_SEARCH, 1) => {
            ptr::from_ref(&crate::inventory_menu::presentation::SEARCH_TABLE).cast()
        }
        (abi::NATIVE_SCREEN_TEXT, 2) => {
            ptr::from_ref(&crate::inventory_menu::NATIVE_SCREEN_TEXT_PREVIEW).cast()
        }
        (abi::NATIVE_SCREEN_TEXT, 1) => {
            ptr::from_ref(&crate::inventory_menu::NATIVE_SCREEN_TEXT).cast()
        }
        (abi::NATIVE_SCREEN, 3) => {
            ptr::from_ref(&crate::inventory_menu::presentation::TREE_TABLE).cast()
        }
        (abi::NATIVE_SCREEN, 2) => {
            ptr::from_ref(&crate::inventory_menu::presentation::TEXTURED_TABLE).cast()
        }
        (abi::NATIVE_SCREEN, 1) => {
            ptr::from_ref(&crate::inventory_menu::presentation::TABLE).cast()
        }
        (abi::BLOCK_ENTITY_PRESENTATION, 1) => {
            ptr::from_ref(&crate::block_entity_presentation::TABLE).cast()
        }
        (moddedmc_api::block_tooltips::NAME, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::block_tooltips::TABLE).cast()
        }
        (abi::STACK_TEXT, 1) => ptr::from_ref(&crate::text_localization::STACK_TABLE).cast(),
        (abi::TEXT_LOCALIZATION, 1) => ptr::from_ref(&crate::text_localization::TABLE).cast(),
        (abi::LIVING_FIRE_STATE, 1) => ptr::from_ref(&crate::entities::LIVING_FIRE_STATE).cast(),
        (abi::LIVING_AREA_EFFECTS, 1) => {
            ptr::from_ref(&crate::entities::LIVING_AREA_EFFECTS).cast()
        }
        (abi::MOB_AI, 1) => ptr::from_ref(&crate::mob_ai::MOB_AI).cast(),
        (abi::MOB_GOALS, 1) => ptr::from_ref(&crate::mob_ai::REGISTERED_GOALS).cast(),
        (abi::MOB_GOALS, 2) => ptr::from_ref(&crate::mob_ai::TIMED_GOALS).cast(),
        (abi::MOB_GOALS, 3) => ptr::from_ref(&crate::mob_ai::STATEFUL_GOALS).cast(),
        (abi::MOB_STEERING, 1) => ptr::from_ref(&crate::mob_ai::STEERING).cast(),
        (abi::MOB_STEERING, 2) => ptr::from_ref(&crate::mob_ai::AQUATIC_STEERING).cast(),
        (abi::MOB_STEERING, 3) => ptr::from_ref(&crate::mob_ai::GROUND_STEERING).cast(),
        (abi::MOB_TARGET_VETO, 1) => ptr::from_ref(&crate::mob_ai::TARGET_VETO).cast(),
        (abi::PACK_RECIPE_RELOAD, 1) => ptr::from_ref(&crate::resources::RECIPE_RELOAD).cast(),
        (abi::RESOURCES, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::resources::RESOURCES).cast()
        }
        (abi::SAVED_DATA, 1) => ptr::from_ref(&crate::saved_data::SAVED_DATA).cast(),
        (abi::CHECKED_SAVED_DATA, 1) => {
            ptr::from_ref(&crate::saved_data::CHECKED_SAVED_DATA).cast()
        }
        (abi::SECONDARY_BLOCK_USE, 1) => ptr::from_ref(&crate::interaction::SECONDARY_USE).cast(),
        (abi::PLAYER_HAND_WEAR, 1) => ptr::from_ref(&crate::equipment::HAND_WEAR).cast(),
        (abi::EQUIPMENT, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::equipment::EQUIPMENT).cast()
        }
        (abi::PLAYER_DEATH, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::player_death::PLAYER_DEATH).cast()
        }
        (abi::DEATH_INVENTORIES, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::player_death::DEATH_INVENTORIES).cast()
        }
        (abi::PLAYER_DEATH_WITH_KEPT_INVENTORY, 1) => {
            ptr::from_ref(&crate::player_death::PLAYER_DEATH_WITH_KEPT_INVENTORY).cast()
        }
        (abi::PLAYER_DAMAGE, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::player_damage::PLAYER_DAMAGE).cast()
        }
        (abi::WORN_FLUID_MOTION, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::worn_armor::FLUID_MOTION).cast()
        }
        (abi::ARMOR_SET_FIRE_IMMUNITY, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::worn_armor::TABLE).cast()
        }
        (abi::LIVING_KNOCKBACK, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::living_knockback::TABLE).cast()
        }
        (abi::INVENTORY_MENU_EXPERIENCE, 1) => {
            ptr::from_ref(&crate::saved_data::MENU_EXPERIENCE).cast()
        }
        (abi::INVENTORY_MENU_EXPERIENCE, 2) => {
            ptr::from_ref(&crate::saved_data::MENU_CONTENT_EXPERIENCE).cast()
        }
        (abi::INVENTORY_MENU, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::inventory_menu::INVENTORY_MENU).cast()
        }
        (abi::INVENTORY_MENU_HOTBAR_ACTIONS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::inventory_menu::HOTBAR_ACTIONS).cast()
        }
        (abi::INVENTORY_MENU_MANAGED_CATALOGUE, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::inventory_menu::MANAGED_CATALOGUE).cast()
        }
        (abi::CATALOGUE_PANEL, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::inventory_menu::presentation::panel::TABLE).cast()
        }
        (abi::INVENTORY_MENU_RETURN, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::inventory_menu::RETURN).cast()
        }
        (abi::INVENTORY_MENU_RETURN, 2) => {
            native::request_pre_world();
            ptr::from_ref(&crate::inventory_menu::RETURN_V2).cast()
        }
        (abi::INVENTORY_MENU_RETURN_SLOT, 1) => {
            ptr::from_ref(&crate::inventory_menu::RETURN_SLOT).cast()
        }
        (abi::MANAGED_COOKING_AWARDS, 1) => {
            ptr::from_ref(&crate::inventory_menu::cooking_awards::TABLE).cast()
        }
        (abi::INVENTORY_MENU_RECOVERY, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::inventory_menu::RECOVERY).cast()
        }
        (abi::MANAGED_RECIPE_BOOK, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::inventory_menu::recipe_book::TABLE).cast()
        }
        (abi::NATIVE_ENTITIES, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::native_entity::NATIVE_ENTITIES).cast()
        }
        (abi::NATIVE_ACTOR_IDENTITY, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::native_entity::ACTOR_IDENTITY).cast()
        }
        (abi::NATIVE_MINECARTS, 1) => ptr::from_ref(&crate::native_minecarts::TABLE).cast(),
        (abi::WORN_CARGO_MENU, 1) => {
            ptr::from_ref(&crate::inventory_menu::worn_cargo_session::TABLE).cast()
        }
        (abi::MANAGED_MOB_TRANSACTIONS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::player_transactions::managed_mob::TABLE.base).cast()
        }
        (abi::MANAGED_MOB_TRANSACTIONS, 2) => {
            native::request_pre_world();
            ptr::from_ref(&crate::player_transactions::managed_mob::TABLE).cast()
        }
        (abi::STAGED_ACTOR_SPAWN, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::player_transactions::STAGED_ACTOR_SPAWN).cast()
        }
        (abi::STAGED_ACTOR_SPAWN, 2) => {
            native::request_pre_world();
            ptr::from_ref(&crate::player_transactions::STAGED_ACTOR_PAIR).cast()
        }
        (abi::SERVICES, 1) => ptr::from_ref(&crate::services::SERVICES).cast(),
        (abi::PLAYER_BLOCK_PLACEMENTS, 1) => {
            ptr::from_ref(&crate::content::PLAYER_BLOCK_PLACEMENTS).cast()
        }
        (abi::PLAYER_BLOCK_MINING, 1) => ptr::from_ref(&crate::content::PLAYER_BLOCK_MINING).cast(),
        (abi::ACTOR_TOOL_MINING, 1) => ptr::from_ref(&crate::actor_tool_mining::TABLE).cast(),
        (abi::PLAYER_ACTIONS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::player_actions::PLAYER_ACTIONS).cast()
        }
        (abi::PLAYER_ACTIONS, 2) => {
            native::request_pre_world();
            ptr::from_ref(&crate::player_actions::PLAYER_ACTIONS_V2).cast()
        }
        (abi::CONTAINER_TRANSFER, 1) => ptr::from_ref(&crate::containers::TRANSFER).cast(),
        (abi::CONTAINER_TRANSFER, 2) => {
            ptr::from_ref(&crate::containers::JOURNALED_TRANSFER).cast()
        }
        (abi::CONTAINER_MOB_EXTRACT, 1) => {
            ptr::from_ref(&crate::mobs::CONTAINER_MOB_EXTRACT).cast()
        }
        (abi::ENTITY_CONTAINER_MOB_EXTRACT, 1) => {
            ptr::from_ref(&crate::mobs::ENTITY_CONTAINER_MOB_EXTRACT).cast()
        }
        (abi::VILLAGER_REPUTATION, 1) => ptr::from_ref(&crate::mobs::VILLAGER_REPUTATION).cast(),
        (abi::MERCHANT_OFFERS, 1) => ptr::from_ref(&crate::mobs::MERCHANT_OFFERS).cast(),
        (abi::CONTAINER_ARCHIVE_INSERT, 1) => {
            ptr::from_ref(&crate::containers::ARCHIVE_INSERT).cast()
        }
        (abi::CONTAINER_ARCHIVE_INSERT, 2) => {
            ptr::from_ref(&crate::containers::ARCHIVE_SLOT_TRANSFER).cast()
        }
        (abi::CONTAINER_ARCHIVE_INSERT, 3) => {
            ptr::from_ref(&crate::containers::ARCHIVE_SLOT_TRANSFER_V3).cast()
        }
        (abi::CONTAINER_ARCHIVE_STACKED_INSERT, 1) => {
            ptr::from_ref(&crate::containers::ARCHIVE_STACKED_INSERT).cast()
        }
        (abi::PLAYER_ITEM_TRANSACTION, 1) => {
            ptr::from_ref(&crate::player_transactions::TRANSACTIONS).cast()
        }
        (abi::ATOMIC_GIVE, 1) => ptr::from_ref(&crate::player_transactions::ATOMIC_GIVE).cast(),
        (abi::ATOMIC_GIVE, 2) => ptr::from_ref(&crate::player_transactions::ATOMIC_GIVE_V2).cast(),
        (abi::ATOMIC_GIVE, 3) => ptr::from_ref(&crate::player_transactions::ATOMIC_GIVE_V3).cast(),
        (abi::ATOMIC_GIVE, 4) => ptr::from_ref(&crate::player_transactions::ATOMIC_GIVE_V4).cast(),
        (abi::ATOMIC_GIVE, 5) => ptr::from_ref(&crate::player_transactions::ATOMIC_GIVE_V5).cast(),
        (abi::VERTICAL_CATALYST_HATCH, 1) => {
            ptr::from_ref(&crate::block_output::registered_cell_hatch::TABLE).cast()
        }
        (abi::ARCHIVE_DROPS, 1) => ptr::from_ref(&crate::block_output::ARCHIVE_DROPS).cast(),
        (abi::ARCHIVE_DROPS, 2) => ptr::from_ref(&crate::block_output::ARCHIVE_DROPS_V2).cast(),
        (abi::ARCHIVE_DROPS, 3) => ptr::from_ref(&crate::block_output::ARCHIVE_DROPS_V3).cast(),
        (abi::PLAYER_BREAK_SPLIT, 1) => {
            ptr::from_ref(&crate::block_output::player_split::TABLE).cast()
        }
        (abi::NON_PLAYER_BREAK_SPLIT, 1) => {
            ptr::from_ref(&crate::block_output::secondary::TABLE).cast()
        }
        (abi::BLOCK_BREAK_OUTPUT, 1) => ptr::from_ref(&crate::block_output::BREAK_OUTPUT).cast(),
        (abi::BLOCK_OUTPUT, 1) => ptr::from_ref(&crate::block_output::TABLE).cast(),
        (abi::ACTOR_ITEM_RETURN, 1) => {
            ptr::from_ref(&crate::player_transactions::ACTOR_ITEM_RETURN).cast()
        }
        (abi::ACTOR_TRANSACTION, 1) => {
            ptr::from_ref(&crate::player_transactions::ACTOR_TRANSACTIONS).cast()
        }
        (abi::ACTOR_TRANSACTION, 2) => {
            ptr::from_ref(&crate::player_transactions::ACTOR_TRANSACTIONS_V2).cast()
        }
        (abi::ACTOR_TRANSACTION, 3) => {
            ptr::from_ref(&crate::player_transactions::ACTOR_TRANSACTIONS_V3).cast()
        }
        (abi::CONTAINERS, 1) => ptr::from_ref(&crate::containers::CONTAINERS).cast(),
        (abi::CONTAINER_ITEM_PLANS, 1) => ptr::from_ref(&crate::containers::ITEM_PLANS).cast(),
        (abi::CONTAINER_ITEM_PLANS, 2) => ptr::from_ref(&crate::containers::ITEM_SNAPSHOTS).cast(),
        (abi::CONTAINER_ITEM_PLANS, 3) => ptr::from_ref(&crate::containers::ITEM_CAPACITY).cast(),
        (abi::LINKED_OVERFLOW_DEBIT, 1) => {
            ptr::from_ref(&crate::containers::mixed::LINKED_OVERFLOW_DEBIT).cast()
        }
        (abi::JOURNALED_CONTAINER_EXTRACT, 1) => {
            ptr::from_ref(&crate::containers::JOURNALED_EXTRACT).cast()
        }
        (abi::JOURNALED_CONTAINER_INSERT, 1) => {
            ptr::from_ref(&crate::containers::JOURNALED_INSERT).cast()
        }
        (abi::CONTAINER_CONVERSION, 1) => {
            ptr::from_ref(&crate::content::CONTAINER_CONVERSION).cast()
        }
        (abi::PRIVATE_CONTAINERS, 1) => ptr::from_ref(&crate::private_container::TABLE).cast(),
        (abi::PRIVATE_ITEM_FRAMES, 1) => ptr::from_ref(&crate::private_container::FRAMES).cast(),
        (abi::ENTITY_LOOT, 1) => ptr::from_ref(&crate::container_loot::ENTITY_LOOT).cast(),
        (abi::CONTAINER_LOOT, 1) => ptr::from_ref(&crate::container_loot::CONTAINER_LOOT).cast(),
        (abi::ITEM_INPUT, 1) => ptr::from_ref(&crate::content::ITEM_INPUT).cast(),
        (abi::TAGS, 1) => ptr::from_ref(&crate::tags::TAGS).cast(),
        (abi::ENCHANTMENTS, 1) => ptr::from_ref(&crate::enchantments::ENCHANTMENTS).cast(),
        (abi::BLOCK_DISPLAYS, 1) => ptr::from_ref(&crate::block_displays::BLOCK_DISPLAYS).cast(),
        (abi::VANILLA_TARGET_MELEE, 1) => crate::mobs::vanilla_target_melee_table(),
        (abi::TARGET_PRIMARY_MELEE, 1) => crate::mobs::target_primary_melee_table(),
        (abi::INTERACTION, 1) => ptr::from_ref(&crate::interaction::INTERACTION).cast(),
        (abi::TIMED_USE_ANIMATION, 1) => ptr::from_ref(&crate::content::TIMED_USE_ANIMATION).cast(),
        (abi::PLAYER_SWING, 1) => ptr::from_ref(&crate::interaction::PLAYER_SWING).cast(),
        (abi::STACK_DATA_CAPACITY, 1) => {
            static STACK_DATA_CAPACITY: abi::StackDataCapacityV1 = abi::StackDataCapacityV1 {
                size: size_of::<abi::StackDataCapacityV1>(),
                mod_bytes: abi::MAX_STACK_DATA,
                saved_stack_bytes: abi::MAX_STACK_BYTES,
            };
            ptr::from_ref(&STACK_DATA_CAPACITY).cast()
        }
        (abi::PLAYER_STACK_DATA, 1) => ptr::from_ref(&crate::interaction::PLAYER_STACK_DATA).cast(),
        (abi::PLAYER_FOOD, 1 | 3) => {
            ptr::from_ref(&crate::interaction::PLAYER_FOOD.base.base).cast()
        }
        (abi::PLAYER_FOOD, 4) => ptr::from_ref(&crate::interaction::PLAYER_FOOD.base).cast(),
        (abi::PLAYER_FOOD, 5) => ptr::from_ref(&crate::interaction::PLAYER_FOOD).cast(),
        (abi::PLACED_CONSUMABLE, 1) => ptr::from_ref(&crate::interaction::PLACED_CONSUMABLE).cast(),
        (abi::PLACED_CONSUMABLE, 2) => {
            ptr::from_ref(&crate::interaction::PLACED_CONSUMABLE_V2).cast()
        }
        (abi::PLACED_CONSUMABLE, 3) => {
            ptr::from_ref(&crate::interaction::PLACED_CONSUMABLE_V3).cast()
        }
        (abi::STUCK_MOVEMENT, 1) => ptr::from_ref(&crate::content::STUCK_MOVEMENT).cast(),
        (abi::PLAYER_EXPERIENCE, 1) => ptr::from_ref(&crate::interaction::PLAYER_EXPERIENCE).cast(),
        (abi::WORLD, 1) => ptr::from_ref(&WORLD).cast(),
        (abi::SCOREBOARD, 1) => ptr::from_ref(&crate::scoreboard::TABLE).cast(),
        (abi::LOADED_WORLDS, 1) => ptr::from_ref(&crate::loaded_worlds::LOADED_WORLDS).cast(),
        (abi::TEMPORARY_BEDS, 1) => ptr::from_ref(&crate::temporary_beds::API).cast(),
        (abi::WORLD_LIFECYCLE, 1) => ptr::from_ref(&crate::world_lifecycle::LIFECYCLE).cast(),
        (abi::BLOCK_STATE_PROPERTIES, 1) => {
            ptr::from_ref(&crate::block_state_properties::TABLE).cast()
        }
        (abi::BLOCK_STATE_PROPERTIES, 2) => {
            ptr::from_ref(&crate::block_state_properties::TABLE_V2).cast()
        }
        (abi::LIVING_DEATH, 1) => ptr::from_ref(&crate::living_death::TABLE).cast(),
        (abi::LIVING_DEATH, 2) => ptr::from_ref(&crate::living_death::TABLE_V2).cast(),
        (abi::NATIVE_ITEM_USE, 1) => ptr::from_ref(&crate::native_item_use::TABLE).cast(),
        (abi::WORLD_POINTS, 1) => ptr::from_ref(&crate::world_points::API).cast(),
        (abi::WORLDGEN_LOOKUP, 1) => ptr::from_ref(&crate::worldgen_lookup::LOOKUP).cast(),
        (abi::WORLDGEN_ENVIRONMENT, 1) => ptr::from_ref(&crate::worldgen_environment::TABLE).cast(),
        (abi::WORLDGEN_SAMPLING, 1) => ptr::from_ref(&crate::worldgen_sampling::TABLE).cast(),
        (abi::WORLDGEN_BIOMES, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::worldgen_biomes::TABLE).cast()
        }
        (abi::WORLDGEN_FEATURES, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::worldgen_features::TABLE).cast()
        }
        (abi::WORLDGEN_BLOCK_ENTITIES, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::worldgen_block_entities::TABLE).cast()
        }
        (abi::SPAWNER_TICKS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::spawner_ticks::TABLE).cast()
        }
        (abi::WORLDGEN_SPRING_FILTERS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::worldgen_configured_features::SPRINGS).cast()
        }
        (abi::WORLDGEN_CONFIGURED_FEATURES, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::worldgen_configured_features::TABLE).cast()
        }
        (abi::WORLDGEN_PROCEDURAL_STRUCTURES, 1 | 2) => {
            native::request_pre_world();
            ptr::from_ref(&crate::worldgen_procedural_structures::TABLE).cast()
        }
        (abi::WORLDGEN_PREPARED_FLOORS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::worldgen_procedural_structures::PREPARED).cast()
        }
        (abi::WORLDGEN_STRUCTURE_TERRAIN, 1) => {
            ptr::from_ref(&crate::worldgen_procedural_structures::TERRAIN).cast()
        }
        (abi::WORLDGEN_PIECE_CHESTS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::worldgen_piece_chests::TABLE).cast()
        }
        (abi::WORLDGEN_STRUCTURE_REPLACEMENTS, 1) => {
            native::request_pre_world();
            ptr::from_ref(&crate::worldgen_structure_replacements::TABLE).cast()
        }
        (abi::WORLDGEN_STRUCTURES, 1) => ptr::from_ref(&crate::worldgen_lookup::STRUCTURES).cast(),
        (abi::WORLDGEN_STRUCTURE_GROUPS, 1) => {
            ptr::from_ref(&crate::worldgen_groups::GROUPS).cast()
        }
        (abi::CHUNKS, 1) => ptr::from_ref(&CHUNKS).cast(),
        (abi::CHUNK_TICKETS, 1) => ptr::from_ref(&CHUNK_TICKETS).cast(),
        (abi::DIMENSION_TRAVEL, 1) => ptr::from_ref(&DIMENSION_TRAVEL).cast(),
        (abi::PORTAL_TRAVEL, 1) => ptr::from_ref(&PORTAL_TRAVEL).cast(),
        (abi::SAVED_CHUNK_SNAPSHOTS, 1) => {
            ptr::from_ref(&crate::saved_chunk_snapshots::TABLE).cast()
        }
        (abi::COMMANDS, 1) => ptr::from_ref(&COMMANDS).cast(),
        (abi::LIFECYCLE, 1) => ptr::from_ref(&LIFECYCLE).cast(),
        (abi::DIMENSION_DESTINATIONS, 1) => {
            ptr::from_ref(&crate::dimension_destinations::TABLE).cast()
        }
        (name, version) => crate::services::lookup(name, version),
    }
}

unsafe extern "C" fn command_dimension(source: *const c_void) -> Str {
    // SAFETY: source is the live context passed by Forward.
    unsafe { source.cast::<CommandContext<'_>>().as_ref() }
        .and_then(|context| context.source.world.as_ref())
        .map_or(Str::EMPTY, |world| {
            Str::from(world.dimension.minecraft_name)
        })
}

unsafe extern "C" fn selection_bounds(dimension: Str, out: *mut abi::DimensionBounds) -> bool {
    // SAFETY: the caller borrows the identifier and output for the synchronous call.
    let (name, Some(out)) = (unsafe { dimension.str() }, unsafe { out.as_mut() }) else {
        return false;
    };
    let Some(server) = SERVER.get() else {
        return false;
    };
    let worlds = server.worlds.load();
    let Some(world) = worlds
        .iter()
        .find(|world| world.dimension.minecraft_name == name)
    else {
        return false;
    };
    let (spawn, _, _) = world.get_spawn_location();
    let border = lock(&world.worldborder);
    *out = abi::DimensionBounds {
        spawn: abi::Pos {
            x: spawn.0.x,
            y: spawn.0.y,
            z: spawn.0.z,
        },
        border_center_x: border.center_x,
        border_center_z: border.center_z,
        border_diameter: border.new_diameter,
    };
    true
}

unsafe extern "C" fn has_online_players(count: usize) -> bool {
    SERVER
        .get()
        .is_some_and(|server| server.has_n_players(count))
}

unsafe extern "C" fn is_generated(
    dimension: Str,
    x: i32,
    z: i32,
    ctx: *mut c_void,
    completed: ChunkCompletion,
) -> bool {
    // SAFETY: the world name is borrowed for the call.
    submit(
        unsafe { dimension.str() },
        x,
        z,
        ctx,
        completed,
        ChunkAction::Check,
    )
}

unsafe extern "C" fn ensure_generated(
    dimension: Str,
    x: i32,
    z: i32,
    ctx: *mut c_void,
    completed: ChunkCompletion,
) -> bool {
    // SAFETY: the world name is borrowed for the call.
    submit(
        unsafe { dimension.str() },
        x,
        z,
        ctx,
        completed,
        ChunkAction::Ensure,
    )
}

unsafe extern "C" fn generate_full(
    dimension: Str,
    x: i32,
    z: i32,
    ctx: *mut c_void,
    completed: ChunkCompletion,
) -> bool {
    // SAFETY: the dimension is borrowed for this call.
    submit(
        unsafe { dimension.str() },
        x,
        z,
        ctx,
        completed,
        ChunkAction::GenerateFull,
    )
}

unsafe extern "C" fn trim_saved(
    dimension: Str,
    x: i32,
    z: i32,
    bounds: abi::ChunkTrim,
    ctx: *mut c_void,
    completed: ChunkCompletion,
) -> bool {
    const LIMIT: u32 = 30_000_000 / 16;
    if x.unsigned_abs() > LIMIT
        || z.unsigned_abs() > LIMIT
        || bounds.min_inhabited_ticks > bounds.max_inhabited_ticks
    {
        return false;
    }
    // SAFETY: the caller borrows the name for the synchronous admission check.
    let name = unsafe { dimension.str() };
    let Some(server) = SERVER.get() else {
        return false;
    };
    let worlds = server.worlds.load();
    let Some(world) = worlds
        .iter()
        .find(|world| world.dimension.minecraft_name == name)
    else {
        return false;
    };
    if !world.players.load().is_empty() {
        return false;
    }
    let world = world.clone();
    let gate = lock(&STOP);
    if gate.is_none() || server.stop_token.is_cancelled() {
        return false;
    }
    let mut completion = PendingCompletion {
        ctx,
        completed,
        generated: false,
    };
    server.spawn_task(async move {
        let pos = Vector2::new(x, z);
        completion.generated = trim_inactive_chunk(&world, pos, bounds).await;
        if completion.generated {
            crate::worldgen_lookup::invalidate_saved_starts(world.uuid, x, z);
        }
        drop(completion);
    });
    drop(gate);
    true
}

async fn trim_inactive_chunk(
    world: &pumpkin_core::world::World,
    pos: Vector2<i32>,
    bounds: abi::ChunkTrim,
) -> bool {
    let level = &world.level;
    if level.cancel_token.is_cancelled()
        || level.is_chunk_retained(&pos)
        || level.is_chunk_loaded(&pos)
    {
        return false;
    }
    if bounds.modified_at_or_before != 0
        && level
            .saved_chunk_timestamp(pos)
            .await
            .is_none_or(|time| time > bounds.modified_at_or_before)
    {
        return false;
    }
    if (bounds.min_inhabited_ticks != 0 || bounds.max_inhabited_ticks != u64::MAX)
        && !matches!(
            level
                .read_chunk_snapshot(pos, |chunk, live| {
                    !live
                        && (bounds.min_inhabited_ticks..=bounds.max_inhabited_ticks)
                            .contains(&chunk.inhabited_time.load(Ordering::Relaxed))
                })
                .await,
            Ok(Some(true))
        )
    {
        return false;
    }
    world.players.load().is_empty()
        && !level.is_chunk_retained(&pos)
        && !level.cancel_token.is_cancelled()
        && level.delete_chunk(pos).await
}

unsafe extern "C" fn saved_regions(dimension: Str, out: abi::Sink) -> bool {
    // SAFETY: the dimension and sink are live for the synchronous call.
    let name = unsafe { dimension.str() };
    let Some(server) = SERVER.get() else {
        return false;
    };
    let worlds = server.worlds.load();
    let Some(world) = worlds
        .iter()
        .find(|world| world.dimension.minecraft_name == name)
    else {
        return false;
    };
    let Ok(regions) = world.level.saved_regions() else {
        return false;
    };
    for (index, pos) in regions.into_iter().enumerate() {
        let mut data = [0; 8];
        data[..4].copy_from_slice(&pos.x.to_le_bytes());
        data[4..].copy_from_slice(&pos.y.to_le_bytes());
        // SAFETY: the sink consumes the borrowed bytes synchronously.
        unsafe { (out.put)(out.ctx, index as u64, Str::new(&data)) };
    }
    true
}

unsafe extern "C" fn region_status(
    dimension: Str,
    x: i32,
    z: i32,
    ctx: *mut c_void,
    completed: unsafe extern "C" fn(*mut c_void, Str),
) -> bool {
    // SAFETY: the host borrows the dimension only until this call returns.
    query_region(unsafe { dimension.str() }, x, z, ctx, completed, false)
}

unsafe extern "C" fn region_metadata(
    dimension: Str,
    x: i32,
    z: i32,
    ctx: *mut c_void,
    completed: unsafe extern "C" fn(*mut c_void, Str),
) -> bool {
    // SAFETY: the host borrows the dimension only until this call returns.
    query_region(unsafe { dimension.str() }, x, z, ctx, completed, true)
}

// The engine distinguishes an unreadable slot from a readable absent slot.
#[derive(Clone, Copy)]
enum RegionSlot<T> {
    Unknown,
    Empty,
    Present(T),
}

impl<T> RegionSlot<T> {
    fn from_known(slot: Option<T>) -> Self {
        slot.map_or(Self::Empty, Self::Present)
    }
}

const fn status_byte(status: RegionSlot<pumpkin_data::chunk::ChunkStatus>) -> u8 {
    use pumpkin_data::chunk::ChunkStatus;
    match status {
        RegionSlot::Present(ChunkStatus::Full) => abi::REGION_STATUS_FULL,
        RegionSlot::Empty | RegionSlot::Present(ChunkStatus::Empty) => abi::REGION_STATUS_EMPTY,
        RegionSlot::Present(_) => abi::REGION_STATUS_PARTIAL,
        RegionSlot::Unknown => abi::REGION_STATUS_UNKNOWN,
    }
}

const fn terrain_byte(slot: RegionSlot<pumpkin_world::chunk::format::TerrainInfo>) -> u8 {
    use pumpkin_data::chunk::ChunkStatus;
    use pumpkin_world::chunk::format::TerrainSource;
    let info = match slot {
        RegionSlot::Unknown => return abi::REGION_STATUS_UNKNOWN,
        RegionSlot::Empty => return abi::REGION_STATUS_EMPTY,
        RegionSlot::Present(info) => info,
    };
    let mut byte = match info.status {
        ChunkStatus::Full => abi::REGION_STATUS_FULL,
        _ => abi::REGION_STATUS_PARTIAL,
    };
    if info.current_version {
        byte |= abi::REGION_CURRENT_VERSION;
    }
    match info.source {
        TerrainSource::Memory => byte |= abi::REGION_IN_MEMORY,
        TerrainSource::Pump => byte |= abi::REGION_PUMP,
        TerrainSource::Nbt {
            has_light_tag,
            positive_last_update,
        } => {
            if has_light_tag {
                byte |= abi::REGION_LIGHT_TAG;
            }
            if positive_last_update {
                byte |= abi::REGION_POSITIVE_UPDATE;
            }
        }
    }
    byte
}

async fn region_bytes(
    level: &pumpkin_world::level::Level,
    region: Vector2<i32>,
    metadata: bool,
) -> [u8; 1024] {
    // A failed open can retain unloaded writes. Metadata observes those
    // writes. The legacy read still reports unknown until disk is readable.
    if metadata {
        level
            .region_chunk_info(region)
            .await
            .map(|slot| terrain_byte(slot.map_or(RegionSlot::Unknown, RegionSlot::from_known)))
    } else {
        level
            .region_chunk_statuses(region)
            .await
            .map(|slot| status_byte(slot.map_or(RegionSlot::Unknown, RegionSlot::from_known)))
    }
}

fn query_region(
    name: &str,
    x: i32,
    z: i32,
    ctx: *mut c_void,
    completed: unsafe extern "C" fn(*mut c_void, Str),
    metadata: bool,
) -> bool {
    const LIMIT: u32 = (i32::MAX as u32 >> 9) - 2;
    if x.unsigned_abs() > LIMIT || z.unsigned_abs() > LIMIT {
        return false;
    }
    let Some(server) = SERVER.get() else {
        return false;
    };
    let worlds = server.worlds.load();
    let Some(world) = worlds
        .iter()
        .find(|world| world.dimension.minecraft_name == name)
    else {
        return false;
    };
    let level = world.level.clone();
    let gate = lock(&STOP);
    if gate.is_none() || server.stop_token.is_cancelled() {
        return false;
    }
    let mut completion = PendingRegion {
        ctx,
        completed,
        status: None,
    };
    server.spawn_task(async move {
        let region = Vector2::new(x, z);
        completion.status = Some(region_bytes(&level, region, metadata).await);
        drop(completion);
    });
    drop(gate);
    true
}

struct PendingRegion {
    ctx: *mut c_void,
    completed: unsafe extern "C" fn(*mut c_void, Str),
    status: Option<[u8; 1024]>,
}

// SAFETY: the accepted request moves its callback context to the server task.
unsafe impl Send for PendingRegion {}

impl Drop for PendingRegion {
    fn drop(&mut self) {
        let bytes = self
            .status
            .as_ref()
            .map_or(Str::EMPTY, |status| Str::new(status));
        // SAFETY: acceptance keeps the context live for this single completion.
        unsafe { (self.completed)(self.ctx, bytes) };
    }
}

// Closing the admission gate and submitting a tracked task must be ordered at shutdown.
pub static STOP: Mutex<Option<Vec<StopCallback>>> = Mutex::new(Some(Vec::new()));

unsafe extern "C" fn guarded_local_travel(
    raw: abi::PlayerRef,
    abi::Vec3([x, y, z]): abi::Vec3,
    yaw: f32,
    pitch: f32,
    expected_points: i32,
    cost: i32,
    ctx: *mut c_void,
    validate: unsafe extern "C" fn(*mut c_void) -> bool,
) -> bool {
    // SAFETY: the caller supplies a borrowed player for this synchronous request.
    let Some(player) = (unsafe { native::player(raw) }) else {
        return false;
    };
    player.teleport_with_points(
        pumpkin_util::math::vector3::Vector3::new(x, y, z),
        yaw,
        pitch,
        expected_points,
        cost,
        || {
            // SAFETY: the validation callback and its context remain live until return.
            unsafe { validate(ctx) }
        },
    )
}

unsafe extern "C" fn guarded_local_hand_travel(
    raw: abi::PlayerRef,
    abi::Vec3([x, y, z]): abi::Vec3,
    yaw: f32,
    pitch: f32,
    expected_points: i32,
    cost: i32,
    edit: *const abi::TravelHandEdit,
    ctx: *mut c_void,
    validate: unsafe extern "C" fn(*mut c_void) -> bool,
) -> bool {
    // SAFETY: the player and descriptor remain live through the synchronous request.
    let (Some(player), Some(edit)) = (unsafe { (native::player(raw), edit.as_ref()) }) else {
        return false;
    };
    let Some(change) = crate::player_transactions::TravelHandChange::read(edit) else {
        return false;
    };
    let mut committed = None;
    let moved = player.teleport_with_points(
        pumpkin_util::math::vector3::Vector3::new(x, y, z),
        yaw,
        pitch,
        expected_points,
        cost,
        || {
            // SAFETY: the validation callback and its context remain live until return.
            if !unsafe { validate(ctx) } {
                return false;
            }
            committed = change.commit(player);
            committed.is_some()
        },
    );
    if let Some((slot, stack)) = committed {
        player.sync_hand_slot(slot, stack);
    }
    moved
}

unsafe extern "C" fn guarded_dimension_teleport(
    raw: abi::PlayerRef,
    dimension: Str,
    abi::Vec3([x, y, z]): abi::Vec3,
    yaw: f32,
    pitch: f32,
    expected_points: i32,
    cost: i32,
    edit: *const abi::TravelHandEdit,
    ctx: *mut c_void,
    validate: unsafe extern "C" fn(
        *mut c_void,
        abi::PlayerRef,
        abi::WorldRef,
        abi::WorldRef,
    ) -> bool,
    completed: ChunkCompletion,
) -> bool {
    // SAFETY: pass the ABI request through with its original borrow scope.
    unsafe {
        guarded_dimension_teleport_impl(
            raw,
            dimension,
            abi::Vec3([x, y, z]),
            yaw,
            pitch,
            expected_points,
            cost,
            edit,
            ctx,
            validate,
            completed,
            DimensionSettlement::Live,
        )
    }
}

unsafe extern "C" fn journaled_dimension_teleport(
    raw: abi::PlayerRef,
    dimension: Str,
    abi::Vec3([x, y, z]): abi::Vec3,
    yaw: f32,
    pitch: f32,
    expected_points: i32,
    cost: i32,
    edit: *const abi::TravelHandEdit,
    participants: *const abi::TravelArrivalParticipants,
    ctx: *mut c_void,
    validate: unsafe extern "C" fn(
        *mut c_void,
        abi::PlayerRef,
        abi::WorldRef,
        abi::WorldRef,
    ) -> bool,
    completed: ChunkCompletion,
) -> bool {
    // SAFETY: forward the borrowed request with an empty slot batch.
    unsafe {
        journaled_dimension_teleport_slots(
            raw,
            dimension,
            abi::Vec3([x, y, z]),
            yaw,
            pitch,
            expected_points,
            cost,
            edit,
            participants,
            ptr::null(),
            0,
            ctx,
            validate,
            completed,
        )
    }
}

unsafe extern "C" fn journaled_dimension_teleport_slots(
    raw: abi::PlayerRef,
    dimension: Str,
    position: abi::Vec3,
    yaw: f32,
    pitch: f32,
    expected_points: i32,
    cost: i32,
    edit: *const abi::TravelHandEdit,
    participants: *const abi::TravelArrivalParticipants,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    ctx: *mut c_void,
    validate: unsafe extern "C" fn(
        *mut c_void,
        abi::PlayerRef,
        abi::WorldRef,
        abi::WorldRef,
    ) -> bool,
    completed: ChunkCompletion,
) -> bool {
    // SAFETY: forward the borrowed descriptors and request no extra debit.
    unsafe {
        journaled_dimension_teleport_vitals(
            raw,
            dimension,
            position,
            yaw,
            pitch,
            expected_points,
            cost,
            edit,
            participants,
            slots,
            slot_count,
            abi::TravelVitalCosts::default(),
            ctx,
            validate,
            completed,
        )
    }
}

unsafe extern "C" fn journaled_dimension_teleport_vitals(
    raw: abi::PlayerRef,
    dimension: Str,
    position: abi::Vec3,
    yaw: f32,
    pitch: f32,
    expected_points: i32,
    cost: i32,
    edit: *const abi::TravelHandEdit,
    participants: *const abi::TravelArrivalParticipants,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    vitals: abi::TravelVitalCosts,
    ctx: *mut c_void,
    validate: unsafe extern "C" fn(
        *mut c_void,
        abi::PlayerRef,
        abi::WorldRef,
        abi::WorldRef,
    ) -> bool,
    completed: ChunkCompletion,
) -> bool {
    let update = abi::TravelArrivalUpdate {
        hand: edit,
        participants,
        slots,
        slot_count,
        vitals,
        extra_archive: ptr::null(),
    };
    // SAFETY: the compatibility wrapper borrows the original descriptors.
    unsafe {
        journaled_dimension_teleport_archives(
            raw,
            dimension,
            position,
            yaw,
            pitch,
            expected_points,
            cost,
            &raw const update,
            ctx,
            validate,
            completed,
        )
    }
}

unsafe extern "C" fn journaled_dimension_teleport_archives(
    raw: abi::PlayerRef,
    dimension: Str,
    position: abi::Vec3,
    yaw: f32,
    pitch: f32,
    expected_points: i32,
    cost: i32,
    update: *const abi::TravelArrivalUpdate,
    ctx: *mut c_void,
    validate: unsafe extern "C" fn(
        *mut c_void,
        abi::PlayerRef,
        abi::WorldRef,
        abi::WorldRef,
    ) -> bool,
    completed: ChunkCompletion,
) -> bool {
    // SAFETY: the compatibility wrapper borrows the original descriptors.
    unsafe {
        journaled_dimension_teleport_with(
            raw,
            dimension,
            position,
            yaw,
            pitch,
            expected_points,
            cost,
            update,
            Vec::new(),
            ctx,
            validate,
            completed,
        )
    }
}

unsafe extern "C" fn journaled_dimension_teleport_followers(
    raw: abi::PlayerRef,
    dimension: Str,
    position: abi::Vec3,
    yaw: f32,
    pitch: f32,
    expected_points: i32,
    cost: i32,
    update: *const abi::TravelArrivalUpdate,
    followers: *const abi::TravelFollower,
    follower_count: usize,
    ctx: *mut c_void,
    validate: unsafe extern "C" fn(
        *mut c_void,
        abi::PlayerRef,
        abi::WorldRef,
        abi::WorldRef,
    ) -> bool,
    completed: ChunkCompletion,
) -> bool {
    let followers = match follower_count {
        0 => Vec::new(),
        1..=abi::MAX_TRAVEL_FOLLOWERS if !followers.is_null() => {
            // SAFETY: the caller borrows this bounded descriptor array during submission.
            unsafe { std::slice::from_raw_parts(followers, follower_count) }
                .iter()
                .map(|follower| (follower.entity, uuid::Uuid::from_bytes(follower.uuid)))
                .collect()
        }
        _ => return false,
    };
    // SAFETY: pass the original borrowed request with the owned follower identities.
    unsafe {
        journaled_dimension_teleport_with(
            raw,
            dimension,
            position,
            yaw,
            pitch,
            expected_points,
            cost,
            update,
            followers,
            ctx,
            validate,
            completed,
        )
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn journaled_dimension_teleport_with(
    raw: abi::PlayerRef,
    dimension: Str,
    position: abi::Vec3,
    yaw: f32,
    pitch: f32,
    expected_points: i32,
    cost: i32,
    update: *const abi::TravelArrivalUpdate,
    followers: Vec<(i32, uuid::Uuid)>,
    ctx: *mut c_void,
    validate: unsafe extern "C" fn(
        *mut c_void,
        abi::PlayerRef,
        abi::WorldRef,
        abi::WorldRef,
    ) -> bool,
    completed: ChunkCompletion,
) -> bool {
    // SAFETY: submission borrows the descriptor and any nested descriptors.
    let Some(update) = (unsafe { update.as_ref() }) else {
        return false;
    };
    let abi::TravelArrivalUpdate {
        hand,
        participants,
        slots,
        slot_count,
        vitals,
        extra_archive,
    } = *update;
    if !vitals.health.is_finite() || vitals.health < 0.0 || vitals.food > 20 {
        return false;
    }
    let slots = match slot_count {
        0 => Vec::new(),
        1..=41 if !slots.is_null() => {
            // SAFETY: the caller borrows this bounded descriptor array during submission.
            let slots = unsafe { std::slice::from_raw_parts(slots, slot_count) };
            let Some(slots) = crate::player_transactions::read_arrival_slots(slots) else {
                return false;
            };
            slots
        }
        _ => return false,
    };
    // SAFETY: the submission borrows the descriptor and its optional participants.
    let Some(participants) = (unsafe { participants.as_ref() }) else {
        return false;
    };
    // SAFETY: the cell descriptor is borrowed through submission.
    let cell = match unsafe { participants.cell.as_ref() } {
        Some(cell) => {
            let Some(change) = crate::menu_checkpoint::transfer::block::decode_participant(cell)
            else {
                return false;
            };
            Some(change)
        }
        None => None,
    };
    let mut archives = Vec::new();
    for archive in [participants.archive, extra_archive] {
        // SAFETY: optional descriptors are borrowed during submission.
        if let Some(archive) = unsafe { archive.as_ref() } {
            let Some(edit) = crate::block_output::archive_edit(archive) else {
                return false;
            };
            if archives
                .iter()
                .any(|prior: &crate::menu_checkpoint::transfer::Edit| prior.target == edit.target)
            {
                return false;
            }
            archives.push(edit);
        }
    }
    // SAFETY: pass the ABI request through with its original borrow scope.
    unsafe {
        guarded_dimension_teleport_impl(
            raw,
            dimension,
            position,
            yaw,
            pitch,
            expected_points,
            cost,
            hand,
            ctx,
            validate,
            completed,
            DimensionSettlement::Journaled(Box::new(ArrivalEdits {
                cell,
                archives,
                slots,
                vitals,
                followers,
            })),
        )
    }
}

enum DimensionSettlement {
    Live,
    Journaled(Box<ArrivalEdits>),
}

struct ArrivalEdits {
    cell: Option<crate::menu_checkpoint::transfer::block::ContentEntitySettlement>,
    archives: Vec<crate::menu_checkpoint::transfer::Edit>,
    slots: Vec<crate::player_transactions::Edit>,
    vitals: abi::TravelVitalCosts,
    followers: Vec<(i32, uuid::Uuid)>,
}

#[allow(clippy::too_many_arguments)]
#[expect(
    clippy::too_many_lines,
    reason = "validate shared ABI inputs before either movement path submits"
)]
unsafe fn guarded_dimension_teleport_impl(
    raw: abi::PlayerRef,
    dimension: Str,
    abi::Vec3([x, y, z]): abi::Vec3,
    yaw: f32,
    pitch: f32,
    expected_points: i32,
    cost: i32,
    edit: *const abi::TravelHandEdit,
    ctx: *mut c_void,
    validate: unsafe extern "C" fn(
        *mut c_void,
        abi::PlayerRef,
        abi::WorldRef,
        abi::WorldRef,
    ) -> bool,
    completed: ChunkCompletion,
    settlement: DimensionSettlement,
) -> bool {
    // SAFETY: the player, dimension, and optional edit are borrowed during submission.
    let (Some(player), dimension) = (unsafe { native::player(raw) }, unsafe { dimension.str() })
    else {
        return false;
    };
    let arrival = crate::player_transactions::TravelArrival {
        position: [x, y, z],
        yaw,
        pitch,
        expected_points,
        cost,
        vitals: match &settlement {
            DimensionSettlement::Live => abi::TravelVitalCosts::default(),
            DimensionSettlement::Journaled(edits) => edits.vitals,
        },
    };
    if !arrival.valid() {
        return false;
    }
    // SAFETY: a non-null edit is borrowed from the caller for this submission.
    let change = if let Some(edit) = unsafe { edit.as_ref() } {
        let Some(change) = crate::player_transactions::TravelHandChange::read(edit) else {
            return false;
        };
        Some(change)
    } else {
        None
    };
    let Some(server) = SERVER.get() else {
        return false;
    };
    let gate = lock(&STOP);
    if gate.is_none() || server.stop_token.is_cancelled() {
        return false;
    }
    let source = player.world();
    let Some(live) = source
        .get_player_by_uuid(player.gameprofile.id)
        .filter(|current| std::ptr::eq(current.as_ref(), player))
    else {
        return false;
    };
    let worlds = server.worlds.load();
    let mut matches = worlds
        .iter()
        .filter(|world| world.dimension.minecraft_name == dimension);
    let Some(destination) = matches.next() else {
        return false;
    };
    if matches.next().is_some() {
        return false;
    }
    let same_world = Arc::ptr_eq(&source, destination);
    if same_world && matches!(settlement, DimensionSettlement::Live) {
        return false;
    }
    let request = pumpkin_core::server::GuardedDimensionTeleport {
        source: source.clone(),
        destination: destination.clone(),
        position: pumpkin_util::math::vector3::Vector3::new(x, y, z),
        yaw,
        pitch,
        expected_points,
        cost,
    };
    let address = ctx.expose_provenance();
    let completion = PendingCompletion {
        ctx,
        completed,
        generated: false,
    };
    let validate = move |player: &pumpkin_core::entity::player::Player,
                         source: &pumpkin_core::world::World,
                         destination: &pumpkin_core::world::World| {
        // SAFETY: validation borrows the callback context before the single completion.
        unsafe {
            validate(
                ptr::with_exposed_provenance_mut(address),
                abi::PlayerRef(ptr::from_ref(player).cast()),
                ptr::from_ref(source).cast(),
                ptr::from_ref(destination).cast(),
            )
        }
    };
    let complete = move |moved| {
        let mut pending = completion;
        pending.generated = moved;
    };
    if let DimensionSettlement::Journaled(edits) = settlement {
        let ArrivalEdits {
            cell,
            archives,
            slots,
            vitals: _,
            followers,
        } = *edits;
        if same_world {
            if !followers.is_empty() {
                return false;
            }
            drop(gate);
            let moved = live.teleport_local_with(
                request.position,
                yaw,
                pitch,
                |world| Arc::ptr_eq(&source, &live.world()) && validate(&live, world, world),
                |world, publish| {
                    arrival.settle(
                        &live,
                        world,
                        world,
                        change,
                        cell.as_ref(),
                        archives,
                        slots,
                        &[],
                        publish,
                    )
                },
            );
            complete(moved);
            return true;
        }
        server.request_guarded_dimension_teleport_with(
            live,
            request,
            validate,
            move |player, from, to, publish| {
                arrival.settle(
                    player,
                    from,
                    to,
                    change,
                    cell.as_ref(),
                    archives,
                    slots,
                    &followers,
                    publish,
                )
            },
            complete,
        );
    } else {
        server.request_guarded_dimension_teleport(
            live,
            request,
            validate,
            move |player| change.is_none_or(|change| change.commit(player).is_some()),
            complete,
        );
    }
    true
}

unsafe extern "C" fn dimension_teleport(
    raw: abi::EntityRef,
    dimension: Str,
    abi::Vec3([x, y, z]): abi::Vec3,
    yaw: f32,
    pitch: f32,
    ctx: *mut c_void,
    completed: ChunkCompletion,
) -> bool {
    // SAFETY: pass the original borrowed request to the shared admission path.
    unsafe {
        submit_entity_teleport(
            raw,
            dimension,
            [x, y, z],
            (yaw, pitch),
            ctx,
            completed,
            None,
        )
    }
}

unsafe extern "C" fn journaled_entity_tree(
    raw: abi::EntityRef,
    dimension: Str,
    abi::Vec3([x, y, z]): abi::Vec3,
    yaw: f32,
    pitch: f32,
    cell: *const abi::ContentEntityEdit,
    ctx: *mut c_void,
    validate: unsafe extern "C" fn(
        *mut c_void,
        abi::EntityRef,
        abi::WorldRef,
        abi::WorldRef,
    ) -> bool,
    completed: ChunkCompletion,
) -> bool {
    use crate::menu_checkpoint::transfer::{block::decode_participant, entity_tree};
    // SAFETY: callers borrow the optional cell descriptor during submission.
    let cell = if let Some(cell) = unsafe { cell.as_ref() } {
        let Some(cell) = decode_participant(cell) else {
            return false;
        };
        Some(cell)
    } else {
        None
    };
    let address = ctx.expose_provenance();
    let settle: pumpkin_core::world::EntityTreeSettlement = Box::new(move |root, arrival| {
        // SAFETY: the host owns the context until completion. Root and worlds are
        // borrowed only for validation while the engine holds the transfer fences.
        let valid = unsafe {
            validate(
                ptr::with_exposed_provenance_mut(address),
                ptr::from_ref(&root).cast(),
                ptr::from_ref(arrival.source.world).cast(),
                ptr::from_ref(arrival.destination.world).cast(),
            )
        };
        valid && entity_tree::settle(&arrival, cell.as_ref())
    });
    // SAFETY: pass the original borrowed request and the settlement owned on acceptance.
    unsafe {
        submit_entity_teleport(
            raw,
            dimension,
            [x, y, z],
            (yaw, pitch),
            ctx,
            completed,
            Some(settle),
        )
    }
}

unsafe fn submit_entity_teleport(
    raw: abi::EntityRef,
    dimension: Str,
    [x, y, z]: [f64; 3],
    (yaw, pitch): (f32, f32),
    ctx: *mut c_void,
    completed: ChunkCompletion,
    settle: Option<pumpkin_core::world::EntityTreeSettlement>,
) -> bool {
    // SAFETY: the entity and dimension ID are borrowed during submission.
    let (Some(entity), dimension) = (unsafe { crate::content::entity(raw) }, unsafe {
        dimension.str()
    }) else {
        return false;
    };
    submit_dimension_teleport(
        entity,
        dimension,
        abi::Vec3([x, y, z]),
        (yaw, pitch),
        (ctx, completed),
        None,
        settle,
    )
}

unsafe extern "C" fn portal_enter(
    raw: abi::EntityRef,
    contact: *const abi::PortalContact,
    ctx: *mut c_void,
    completed: ChunkCompletion,
) -> bool {
    // SAFETY: the caller borrows both handles and the descriptor for this call.
    let (Some(entity), Some(contact)) = (unsafe { crate::content::entity(raw) }, unsafe {
        contact.as_ref()
    }) else {
        return false;
    };
    // SAFETY: source world and dimension string are fields of the borrowed descriptor.
    let (Some(world), dimension) = (unsafe { crate::content::world(contact.world) }, unsafe {
        contact.dimension.str()
    }) else {
        return false;
    };
    let Some(bounds) = contact_bounds(contact.min.0, contact.max.0) else {
        return false;
    };
    let base = entity.get_entity();
    if !entity.can_interact_with_level() || !base.bounding_box.load().intersects(&bounds) {
        return false;
    }
    submit_dimension_teleport(
        entity,
        dimension,
        contact.position,
        (base.yaw.load(), base.pitch.load()),
        (ctx, completed),
        Some(world),
        None,
    )
}

fn contact_bounds(min: [f64; 3], max: [f64; 3]) -> Option<BoundingBox> {
    min.into_iter()
        .zip(max)
        .all(|(min, max)| min.is_finite() && max.is_finite() && min < max)
        .then(|| BoundingBox::new_array(min, max))
}

static PORTAL_TRANSFERS: std::sync::LazyLock<Mutex<HashSet<i32>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashSet::new()));

struct PortalTransfer(i32);

impl PortalTransfer {
    fn begin(id: i32, cooldown: &std::sync::atomic::AtomicU32) -> Option<Self> {
        let mut pending = lock(&PORTAL_TRANSFERS);
        if cooldown.load(Ordering::Relaxed) != 0 || !pending.insert(id) {
            return None;
        }
        Some(Self(id))
    }
}

impl Drop for PortalTransfer {
    fn drop(&mut self) {
        lock(&PORTAL_TRANSFERS).remove(&self.0);
    }
}

fn submit_dimension_teleport(
    entity: &dyn EntityBase,
    dimension: &str,
    abi::Vec3([x, y, z]): abi::Vec3,
    (yaw, pitch): (f32, f32),
    (ctx, completed): (*mut c_void, ChunkCompletion),
    portal_world: Option<&World>,
    settle: Option<pumpkin_core::world::EntityTreeSettlement>,
) -> bool {
    if ![x, y, z]
        .iter()
        .all(|coordinate| coordinate.is_finite() && coordinate.abs() < 30_000_000.0)
        || !yaw.is_finite()
        || !pitch.is_finite()
    {
        return false;
    }
    let Some(server) = SERVER.get() else {
        return false;
    };
    let gate = lock(&STOP);
    if gate.is_none() || server.stop_token.is_cancelled() {
        return false;
    }
    let worlds = server.worlds.load();
    let mut matches = worlds
        .iter()
        .filter(|world| world.dimension.minecraft_name == dimension);
    let Some(destination) = matches.next() else {
        return false;
    };
    if matches.next().is_some() || destination.level.cancel_token.is_cancelled() {
        return false;
    }
    let base = entity.get_entity();
    if base.is_removed() || base.get_vehicle().is_some() {
        return false;
    }
    let source = base.world.load_full();
    let portal = if let Some(world) = portal_world {
        if !ptr::eq(Arc::as_ptr(&source), world) {
            return false;
        }
        let Some(transfer) = PortalTransfer::begin(base.entity_id, &base.portal_cooldown) else {
            return false;
        };
        Some(transfer)
    } else {
        None
    };
    if settle.is_some() && (entity.get_player().is_some() || Arc::ptr_eq(&source, destination)) {
        return false;
    }
    let mut completion = PendingCompletion {
        ctx,
        completed,
        generated: false,
    };
    server.request_dimension_teleport_with(
        source,
        base.entity_id,
        destination.clone(),
        Vector3::new(x, y, z),
        (yaw, pitch),
        settle,
        move |transferred| {
            drop(portal);
            completion.generated = transferred;
            drop(completion);
        },
    );
    true
}

unsafe extern "C" fn acquire_ticket(
    owner: Str,
    dimension: Str,
    x: i32,
    z: i32,
    radius: u8,
    ticking: bool,
) -> u64 {
    const LIMIT: u32 = (i32::MAX as u32 >> 4) - 32;
    // SAFETY: the IDs are borrowed only during this call.
    let (owner, dimension) = unsafe { (owner.str(), dimension.str()) };
    if !crate::valid_mod_id(owner)
        || radius > 8
        || x.unsigned_abs() > LIMIT
        || z.unsigned_abs() > LIMIT
    {
        return 0;
    }
    let Some(server) = SERVER.get() else {
        return 0;
    };
    let gate = lock(&STOP);
    if gate.is_none() || server.stop_token.is_cancelled() {
        return 0;
    }
    let worlds = server.worlds.load();
    let mut matches = worlds
        .iter()
        .filter(|world| world.dimension.minecraft_name == dimension);
    let Some(world) = matches.next() else {
        return 0;
    };
    if matches.next().is_some() || world.level.cancel_token.is_cancelled() {
        return 0;
    }
    let mut tickets = lock(&TICKETS);
    let radius = i32::from(radius);
    let mut chunks = Vec::new();
    for dx in -radius..=radius {
        for dz in -radius..=radius {
            chunks.push(world.chunk_load_ticket(Vector2::new(x + dx, z + dz), ticking));
        }
    }
    let id = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
    tickets.push(OwnedTicket {
        owner: owner.to_owned(),
        id,
        _chunks: chunks,
    });
    id
}

unsafe extern "C" fn release_ticket(owner: Str, id: u64) -> bool {
    // SAFETY: the owner is borrowed during this call.
    let owner = unsafe { owner.str() };
    let mut tickets = lock(&TICKETS);
    let Some(index) = tickets
        .iter()
        .position(|ticket| ticket.id == id && ticket.owner == owner)
    else {
        return false;
    };
    drop(tickets.swap_remove(index));
    true
}

unsafe extern "C" fn ticket_count(owner: Str) -> usize {
    // SAFETY: the owner is borrowed during this call.
    let owner = unsafe { owner.str() };
    lock(&TICKETS)
        .iter()
        .filter(|ticket| ticket.owner == owner)
        .count()
}

enum ChunkAction {
    Check,
    Ensure,
    GenerateFull,
}

fn submit(
    dimension: &str,
    x: i32,
    z: i32,
    ctx: *mut c_void,
    completed: ChunkCompletion,
    action: ChunkAction,
) -> bool {
    // Leave room for neighboring chunk coordinates to be converted to blocks.
    const LIMIT: u32 = (i32::MAX as u32 >> 4) - 32;
    let Some(server) = SERVER.get() else {
        return false;
    };
    if x.unsigned_abs() > LIMIT || z.unsigned_abs() > LIMIT {
        return false;
    }
    let worlds = server.worlds.load();
    let Some(world) = worlds
        .iter()
        .find(|world| world.dimension.minecraft_name == dimension)
    else {
        return false;
    };
    let level = world.level.clone();
    let gate = lock(&STOP);
    if gate.is_none() || server.stop_token.is_cancelled() {
        return false;
    }
    let mut completion = PendingCompletion {
        ctx,
        completed,
        generated: false,
    };
    let pos = Vector2::new(x, z);
    server.spawn_task(async move {
        completion.generated = match action {
            ChunkAction::Check => level.is_chunk_generated(pos).await,
            ChunkAction::Ensure if level.is_chunk_generated(pos).await => true,
            ChunkAction::Ensure | ChunkAction::GenerateFull => {
                level
                    .get_or_fetch_chunk(pos, |chunk| {
                        chunk.status == pumpkin_data::chunk::ChunkStatus::Full
                    })
                    .await
            }
        };
        drop(completion);
    });
    drop(gate);
    true
}

struct PendingCompletion {
    ctx: *mut c_void,
    completed: ChunkCompletion,
    generated: bool,
}

// SAFETY: accepting the request transfers its callback context to a server task.
unsafe impl Send for PendingCompletion {}

impl Drop for PendingCompletion {
    fn drop(&mut self) {
        // SAFETY: the mod keeps the context alive until this one completion.
        unsafe { (self.completed)(self.ctx, self.generated) };
    }
}

unsafe extern "C" fn on_stopping(reg: Reg, callback: StopCallback) -> i32 {
    // SAFETY: live staging for this registration.
    let slot = &mut unsafe { staging(reg) }.on_stopping;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

static START_CALLBACKS: Mutex<Vec<StopCallback>> = Mutex::new(Vec::new());

unsafe extern "C" fn on_started(reg: Reg, callback: StopCallback) -> i32 {
    // SAFETY: live staging for this registration.
    let slot = &mut unsafe { staging(reg) }.on_started;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn register_started(callback: StopCallback) {
    lock(&START_CALLBACKS).push(callback);
}

pub fn server_started() {
    let callbacks = std::mem::take(&mut *lock(&START_CALLBACKS));
    for callback in callbacks {
        // SAFETY: successfully registered modules remain loaded.
        unsafe { callback() };
    }
}

static CONFIG_RELOAD_CALLBACKS: Mutex<Vec<(&'static str, abi::ConfigReloadCallback)>> =
    Mutex::new(Vec::new());

unsafe extern "C" fn on_config_reload(reg: Reg, callback: abi::ConfigReloadCallback) -> i32 {
    // SAFETY: live staging for this registration.
    let slot = &mut unsafe { staging(reg) }.on_config_reload;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn register_config_reload(id: &'static str, callback: abi::ConfigReloadCallback) {
    lock(&CONFIG_RELOAD_CALLBACKS).push((id, callback));
}

pub fn reload_configs() {
    let callbacks = lock(&CONFIG_RELOAD_CALLBACKS).clone();
    for (id, callback) in callbacks {
        // SAFETY: successfully registered mods stay loaded for the server lifetime.
        if unsafe { callback() } {
            tracing::info!("moddedmc: {id} configuration reloaded");
        } else {
            tracing::warn!("moddedmc: {id} configuration reload rejected");
        }
    }
}

static JOIN_CALLBACKS: Mutex<Vec<abi::PlayerJoinCallback>> = Mutex::new(Vec::new());

unsafe extern "C" fn on_player_join(reg: Reg, callback: abi::PlayerJoinCallback) -> i32 {
    // SAFETY: live staging for this registration.
    let slot = &mut unsafe { staging(reg) }.on_player_join;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn register_join(callback: abi::PlayerJoinCallback) {
    lock(&JOIN_CALLBACKS).push(callback);
}

pub fn player_join(player: &Arc<pumpkin_core::entity::player::Player>) {
    let callbacks = lock(&JOIN_CALLBACKS).clone();
    let world = player.world();
    for callback in callbacks {
        // SAFETY: both Arc handles and the profile UUID live throughout the call.
        unsafe {
            callback(
                Arc::as_ptr(&world).cast(),
                native::player_ref(player),
                ptr::from_ref(player.gameprofile.id.as_bytes()),
            );
        }
    }
}

unsafe extern "C" fn send_component(
    player: abi::PlayerRef,
    component: Str,
    action_bar: bool,
) -> bool {
    // SAFETY: the player and component string are borrowed for this call.
    let (Some(player), component) = (unsafe { native::player(player) }, unsafe {
        component.str()
    }) else {
        return false;
    };
    if component.len() > 64 * 1024 {
        return false;
    }
    let Ok(component) = serde_json::from_str::<TextComponent>(component) else {
        return false;
    };
    player.send_system_message_raw(&component, action_bar);
    true
}

pub fn register_stopping(callback: StopCallback) {
    if let Some(callbacks) = lock(&STOP).as_mut() {
        callbacks.push(callback);
    }
}

pub fn watch_shutdown(server: &Arc<Server>) {
    let stop = server.stop_token.clone();
    server.spawn_task(async move {
        stop.cancelled().await;
        let callbacks = lock(&STOP).take().unwrap_or_default();
        if !callbacks.is_empty()
            && let Err(error) = tokio::task::spawn_blocking(move || {
                for callback in callbacks {
                    // SAFETY: successfully registered callbacks live until the process exits.
                    unsafe { callback() };
                }
            })
            .await
        {
            tracing::error!("moddedmc: stopping callbacks failed: {error}");
        }
        lock(&TICKETS).clear();
        crate::saved_data::flush_all();
        crate::content_pack::flush_snapshot();
    });
}

pub struct CommandTree {
    name: String,
    description: String,
    level: PermissionLvl,
    root_tag: Option<u64>,
    nodes: Vec<TreeNode>,
}

struct TreeNode {
    name: String,
    parent: Option<usize>,
    kind: u32,
    bounds: (i32, i32),
    tag: Option<u64>,
    level: PermissionLvl,
}

// Bound registration and packet construction while allowing larger mod
// command trees (e.g. Recruits orders, formations, routes and administration).
const MAX_COMMAND_NODES: usize = 320;

const fn valid_command_node_count(count: usize, root_executable: bool) -> bool {
    count <= MAX_COMMAND_NODES && (count != 0 || root_executable)
}

fn valid_word(name: &str) -> bool {
    !name.is_empty() && !name.contains(char::is_whitespace)
}

const fn permission_level(level: u8) -> Option<PermissionLvl> {
    match level {
        0 => Some(PermissionLvl::Zero),
        1 => Some(PermissionLvl::One),
        2 => Some(PermissionLvl::Two),
        3 => Some(PermissionLvl::Three),
        4 => Some(PermissionLvl::Four),
        _ => None,
    }
}

fn float_bounds(min: i32, max: i32) -> Option<(f32, f32)> {
    let (min, max) = (f32::from_bits(min as u32), f32::from_bits(max as u32));
    (min.is_finite() && max.is_finite() && min <= max).then_some((min, max))
}

unsafe extern "C" fn add_command(
    reg: Reg,
    name: Str,
    description: Str,
    op_level: u8,
    nodes: *const abi::CommandNode,
    count: usize,
) -> i32 {
    // Bound packet construction and the recursive command-tree walk.
    if !valid_command_node_count(count, false) || nodes.is_null() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: all definitions are borrowed for the call.
    let (name, description, nodes) = unsafe {
        (
            text(name),
            text(description),
            std::slice::from_raw_parts(nodes, count),
        )
    };
    if nodes.iter().any(|node| {
        matches!(
            node.kind,
            abi::COMMAND_FLOAT
                | abi::COMMAND_WORD
                | abi::COMMAND_UUID
                | abi::COMMAND_IDENTIFIER
                | abi::COMMAND_GREEDY
        )
    }) {
        return code::INVALID_DEFINITION;
    }
    let tree = match command_tree(
        name,
        description,
        op_level,
        None,
        nodes.iter().map(|node| (node, 0)),
    ) {
        Ok(tree) => tree,
        Err(error) => return error,
    };
    // SAFETY: live staging for this registration.
    unsafe { staging(reg) }.command_trees.push(tree);
    code::OK
}

unsafe extern "C" fn add_branches(
    reg: Reg,
    name: Str,
    description: Str,
    op_level: u8,
    nodes: *const abi::CommandBranch,
    count: usize,
) -> i32 {
    if !valid_command_node_count(count, false) || nodes.is_null() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: definitions are borrowed for the call, with validated count and non-null pointer.
    if unsafe { std::slice::from_raw_parts(nodes, count) }
        .iter()
        .any(|branch| {
            matches!(
                branch.node.kind,
                abi::COMMAND_WORD
                    | abi::COMMAND_UUID
                    | abi::COMMAND_IDENTIFIER
                    | abi::COMMAND_GREEDY
            )
        })
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: preserves the borrowed definitions and count validated above.
    unsafe { add_tree(reg, name, description, op_level, false, 0, nodes, count) }
}

unsafe extern "C" fn add_tree(
    reg: Reg,
    name: Str,
    description: Str,
    op_level: u8,
    root_executable: bool,
    root_tag: u64,
    nodes: *const abi::CommandBranch,
    count: usize,
) -> i32 {
    if !valid_command_node_count(count, root_executable) || (count != 0 && nodes.is_null()) {
        return code::INVALID_DEFINITION;
    }
    let branches: &[abi::CommandBranch] = if count == 0 {
        &[]
    } else {
        // SAFETY: the definitions are borrowed for this call and pointer/count are valid.
        unsafe { std::slice::from_raw_parts(nodes, count) }
    };
    // SAFETY: name and description are borrowed for this call.
    let (name, description) = unsafe { (text(name), text(description)) };
    let tree = match command_tree(
        name,
        description,
        op_level,
        root_executable.then_some(root_tag),
        branches
            .iter()
            .map(|branch| (&branch.node, branch.op_level)),
    ) {
        Ok(tree) => tree,
        Err(error) => return error,
    };
    // SAFETY: live staging for this registration.
    unsafe { staging(reg) }.command_trees.push(tree);
    code::OK
}

fn command_tree<'a>(
    name: String,
    description: String,
    op_level: u8,
    root_tag: Option<u64>,
    nodes: impl ExactSizeIterator<Item = (&'a abi::CommandNode, u8)>,
) -> Result<CommandTree, i32> {
    let level = permission_level(op_level).ok_or(code::INVALID_DEFINITION)?;
    if !valid_word(&name) {
        return Err(code::INVALID_DEFINITION);
    }
    let mut tree: Vec<TreeNode> = Vec::with_capacity(nodes.len());
    for (index, (node, op_level)) in nodes.enumerate() {
        let node_level = permission_level(op_level).ok_or(code::INVALID_DEFINITION)?;
        let parent = if node.parent == abi::COMMAND_ROOT {
            None
        } else if (node.parent as usize) < index {
            Some(node.parent as usize)
        } else {
            return Err(code::INVALID_DEFINITION);
        };
        match node.kind {
            abi::COMMAND_LITERAL
            | abi::COMMAND_STRING
            | abi::COMMAND_WORD
            | abi::COMMAND_UUID
            | abi::COMMAND_IDENTIFIER
            | abi::COMMAND_GREEDY
            | abi::COMMAND_ENTITY
            | abi::COMMAND_ENTITIES
            | abi::COMMAND_PLAYER
            | abi::COMMAND_PLAYERS => (),
            abi::COMMAND_INTEGER if node.min <= node.max => (),
            abi::COMMAND_FLOAT if float_bounds(node.min, node.max).is_some() => (),
            _ => return Err(code::INVALID_DEFINITION),
        }
        // SAFETY: node names are borrowed for the call.
        let name = unsafe { text(node.name) };
        if !valid_word(&name) {
            return Err(code::INVALID_DEFINITION);
        }
        if tree
            .iter()
            .any(|node| node.parent == parent && node.name == name)
        {
            return Err(code::DUPLICATE_ID);
        }
        tree.push(TreeNode {
            name,
            parent,
            kind: node.kind,
            bounds: (node.min, node.max),
            tag: node.executable.then_some(node.tag),
            level: node_level,
        });
    }
    Ok(CommandTree {
        name,
        description,
        level,
        root_tag,
        nodes: tree,
    })
}

pub fn build_tree(
    server: &Server,
    module: Native,
    tree: CommandTree,
) -> Option<pumpkin_core::command::node::detached::CommandDetachedNode> {
    let permission = format!("{}:command.{}", module.id, tree.name);
    if let Err(error) = server
        .permission_manager
        .register_permission(Permission::new(
            &permission,
            &tree.description,
            PermissionDefault::Op(tree.level),
        ))
    {
        tracing::error!(
            "moddedmc: cannot register /{} ({}): {error}",
            tree.name,
            module.id
        );
        return None;
    }
    let mut root = command(tree.name.clone(), tree.description).requires(permission);
    if let Some(tag) = tree.root_tag {
        root = root.executes(Forward { module, tag });
    }
    let mut children = vec![Vec::new(); tree.nodes.len()];
    for (index, node) in tree.nodes.into_iter().enumerate().rev() {
        let descendants = std::mem::take(&mut children[index]);
        let exec = node.tag.map(|tag| Forward { module, tag });
        let level = node.level;
        macro_rules! build {
            ($builder:expr) => {{
                let mut arg = $builder;
                if level != PermissionLvl::Zero {
                    // A root permission grant must not bypass a branch's operator level.
                    arg = arg.requires(move |source: &CommandSource| {
                        source.output.has_permission_lvl(level)
                    });
                }
                if let Some(exec) = exec {
                    arg = arg.executes(exec);
                }
                descendants
                    .into_iter()
                    .fold(arg, ArgumentBuilder::then)
                    .into()
            }};
        }
        let built: DetachedNode = match node.kind {
            abi::COMMAND_INTEGER => build!(argument(
                node.name,
                IntegerArgumentType::new(node.bounds.0, node.bounds.1)
            )),
            abi::COMMAND_FLOAT => {
                let (min, max) = float_bounds(node.bounds.0, node.bounds.1)?;
                build!(argument(node.name, FloatArgumentType::new(min, max)))
            }
            abi::COMMAND_STRING => build!(argument(node.name, StringArgumentType::QuotablePhrase)),
            abi::COMMAND_WORD => build!(argument(node.name, StringArgumentType::SingleWord)),
            abi::COMMAND_IDENTIFIER => build!(argument(node.name, IdentifierArgumentType)),
            abi::COMMAND_GREEDY => build!(argument(node.name, StringArgumentType::GreedyPhrase)),
            abi::COMMAND_UUID => build!(argument(node.name, UuidArgumentType)),
            abi::COMMAND_ENTITY => build!(argument(node.name, EntityArgumentType::Entity)),
            abi::COMMAND_ENTITIES => build!(argument(node.name, EntityArgumentType::Entities)),
            abi::COMMAND_PLAYER => build!(argument(node.name, EntityArgumentType::Player)),
            abi::COMMAND_PLAYERS => build!(argument(node.name, EntityArgumentType::Players)),
            _ => build!(literal(node.name)),
        };
        if let Some(parent) = node.parent {
            children[parent].push(built);
        } else {
            root = root.then(built);
        }
    }
    tracing::info!(
        "moddedmc: registered command /{} ({})",
        tree.name,
        module.id
    );
    Some(root.into())
}

unsafe extern "C" fn integer(source: *const c_void, name: Str, out: *mut i32) -> bool {
    // SAFETY: source and name live throughout the call, out may be null or room for one i32.
    unsafe {
        if let Some(context) = source.cast::<CommandContext<'_>>().as_ref()
            && let Ok(value) = IntegerArgumentType::get(context, name.str())
            && let Some(out) = out.as_mut()
        {
            *out = value;
            return true;
        }
    }
    false
}

unsafe extern "C" fn uuid(source: *const c_void, name: Str, out: *mut [u8; 16]) -> bool {
    // SAFETY: source and name live throughout the call; out is null or writable for 16 bytes.
    unsafe {
        if let Some(context) = source.cast::<CommandContext<'_>>().as_ref()
            && let Ok(value) = UuidArgumentType::get(context, name.str())
            && let Some(out) = out.as_mut()
        {
            *out = value.into_bytes();
            return true;
        }
    }
    false
}

unsafe extern "C" fn float(source: *const c_void, name: Str, out: *mut f32) -> bool {
    // SAFETY: source and name live throughout the call, out may be null or room for one f32.
    unsafe {
        if let Some(context) = source.cast::<CommandContext<'_>>().as_ref()
            && let Ok(value) = FloatArgumentType::get(context, name.str())
            && let Some(out) = out.as_mut()
        {
            *out = value;
            return true;
        }
    }
    false
}

unsafe extern "C" fn feedback(source: *const c_void, message: Str) {
    // SAFETY: both the context and message are live for the call.
    unsafe {
        if let Some(context) = source.cast::<CommandContext<'_>>().as_ref() {
            context
                .source
                .send_feedback(TextComponent::text(text(message)), false);
        }
    }
}

unsafe extern "C" fn string(source: *const c_void, name: Str, out: abi::Sink) -> bool {
    // SAFETY: context, name and sink are borrowed throughout the call.
    unsafe {
        let Some(context) = source.cast::<CommandContext<'_>>().as_ref() else {
            return false;
        };
        let name = name.str();
        if let Ok(value) = StringArgumentType::get(context, name) {
            (out.put)(out.ctx, 0, Str::from(value));
            return true;
        }
        if let Ok(value) = IdentifierArgumentType::get(context, name) {
            let text = value.to_string();
            (out.put)(out.ctx, 0, Str::from(text.as_str()));
            return true;
        }
    }
    false
}

fn visit_entity(base: &dyn EntityBase, ctx: *mut c_void, visit: abi::CommandEntityVisit) {
    let world = base.get_entity().world.load_full();
    let name = base.get_name().get_text();
    // SAFETY: the world, entity reference and name outlive the synchronous callback.
    unsafe {
        visit(
            ctx,
            Arc::as_ptr(&world).cast(),
            (&raw const base).cast(),
            Str::from(name.as_str()),
        );
    };
}

unsafe extern "C" fn select(
    source: *const c_void,
    name: Str,
    kind: u32,
    ctx: *mut c_void,
    visit: abi::CommandEntityVisit,
) -> bool {
    // SAFETY: live command context and borrowed argument name.
    let (Some(context), name) = (
        unsafe { source.cast::<CommandContext<'_>>().as_ref() },
        unsafe { name.str() },
    ) else {
        return false;
    };
    let selected = match kind {
        abi::COMMAND_ENTITY => EntityArgumentType::get_entity(context, name).map(|e| vec![e]),
        abi::COMMAND_ENTITIES => EntityArgumentType::get_entities(context, name),
        abi::COMMAND_PLAYER => {
            EntityArgumentType::get_player(context, name).map(|p| vec![p as Arc<dyn EntityBase>])
        }
        abi::COMMAND_PLAYERS => EntityArgumentType::get_players(context, name).map(|players| {
            players
                .into_iter()
                .map(|p| p as Arc<dyn EntityBase>)
                .collect()
        }),
        _ => return false,
    };
    match selected {
        Ok(entities) => {
            for entity in entities {
                visit_entity(entity.as_ref(), ctx, visit);
            }
            true
        }
        Err(err) => {
            context.source.send_error(err.message);
            false
        }
    }
}

unsafe extern "C" fn online_player(
    source: *const c_void,
    name: Str,
    ctx: *mut c_void,
    visit: abi::CommandEntityVisit,
) -> bool {
    // SAFETY: live command context and borrowed name.
    let (Some(context), name) = (
        unsafe { source.cast::<CommandContext<'_>>().as_ref() },
        unsafe { name.str() },
    ) else {
        return false;
    };
    let server = context.source.server();
    let player = uuid::Uuid::parse_str(name).map_or_else(
        |_| server.get_player_by_name(name),
        |uuid| server.get_player_by_uuid(uuid),
    );
    player.is_some_and(|player| {
        visit_entity(player.as_ref(), ctx, visit);
        true
    })
}

unsafe extern "C" fn cached_player_uuid(
    source: *const c_void,
    name: Str,
    out: *mut [u8; 16],
) -> bool {
    // SAFETY: the command context, name and output slot are borrowed for this call.
    let (Some(context), name, Some(out)) = (unsafe {
        (
            source.cast::<CommandContext<'_>>().as_ref(),
            name.str(),
            out.as_mut(),
        )
    }) else {
        return false;
    };
    let server = context.source.server();
    let Some(profile) = server
        .data
        .user_cache
        .write()
        .ok()
        .and_then(|mut cache| cache.get_by_name(name))
    else {
        return false;
    };
    *out = *profile.uuid.as_bytes();
    true
}

unsafe extern "C" fn command_origin(
    source: *const c_void,
    pos: *mut abi::Vec3,
    angles: *mut [f32; 2],
) -> bool {
    // SAFETY: command context and both outputs are borrowed for the duration of the call.
    let (Some(context), Some(pos), Some(angles)) = (unsafe {
        (
            source.cast::<CommandContext<'_>>().as_ref(),
            pos.as_mut(),
            angles.as_mut(),
        )
    }) else {
        return false;
    };
    let position = context.source.position;
    let rotation = context.source.rotation;
    *pos = abi::Vec3([position.x, position.y, position.z]);
    *angles = [rotation.x, rotation.y];
    true
}

unsafe extern "C" fn cached_player_name(
    source: *const c_void,
    uuid: *const [u8; 16],
    sink: abi::Sink,
) -> bool {
    // SAFETY: command context, UUID and sink are borrowed for this call.
    let (Some(context), Some(uuid)) =
        (unsafe { (source.cast::<CommandContext<'_>>().as_ref(), uuid.as_ref()) })
    else {
        return false;
    };
    let server = context.source.server();
    let Some(profile) = server
        .data
        .user_cache
        .write()
        .ok()
        .and_then(|mut cache| cache.get_by_uuid(uuid::Uuid::from_bytes(*uuid)))
    else {
        return false;
    };
    // SAFETY: the profile name is live until the synchronous sink returns.
    unsafe { (sink.put)(sink.ctx, 0, Str::from(profile.name.as_str())) };
    true
}

unsafe extern "C" fn failure(source: *const c_void, message: Str) {
    // SAFETY: the command context and message are borrowed for the call.
    unsafe {
        if let Some(context) = source.cast::<CommandContext<'_>>().as_ref() {
            context
                .source
                .send_error(TextComponent::text(text(message)));
        }
    }
}

#[cfg(test)]
mod region_tests {
    use super::{RegionSlot, Vector2, abi, region_bytes, status_byte, terrain_byte};
    use pumpkin_data::chunk::ChunkStatus;
    use pumpkin_world::chunk::format::{TerrainInfo, TerrainSource};

    #[test]
    fn failed_region_open_retains_unloaded_terrain_until_retry() -> std::io::Result<()> {
        use pumpkin_config::{chunk::ChunkConfig, world::LevelConfig};
        use pumpkin_data::dimension::Dimension;
        use pumpkin_world::{
            chunk::{
                ChunkData,
                io::{FileIO, converter::RegionFormat, region_chunk_index},
            },
            level::Level,
        };
        use std::sync::atomic::Ordering;

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let dir = tempfile::tempdir()?;
        let config = LevelConfig {
            chunk: ChunkConfig::Pump,
            ..LevelConfig::default()
        };
        let open =
            || Level::from_root_folder(&config, dir.path().to_owned(), 7526, Dimension::OVERWORLD);
        runtime.block_on(async {
            let level = open()?;
            let region = Vector2::new(-1, 1);
            let pos = Vector2::new(-2, 35);
            let index = region_chunk_index(pos);
            let path = level
                .level_folder
                .region_folder
                .join(RegionFormat::Pump.file_name(region));

            // Block the real region file without depending on file permissions.
            std::fs::create_dir_all(&path)?;
            let chunk = ChunkData::empty_sync(pos.x, pos.y);
            chunk.dirty.store(true, Ordering::Relaxed);
            assert!(
                level
                    .chunk_saver
                    .save_chunks(&level.level_folder, vec![(pos, chunk)])
                    .await
                    .is_err()
            );
            let mut expected = [abi::REGION_STATUS_UNKNOWN; 1024];
            assert_eq!(region_bytes(&level, region, false).await, expected);
            expected[index] = abi::REGION_STATUS_FULL | abi::REGION_IN_MEMORY;
            assert_eq!(region_bytes(&level, region, true).await, expected);
            assert_eq!(level.loaded_chunk_count(), 0);

            std::fs::remove_dir(&path)?;
            level
                .chunk_saver
                .flush_all()
                .await
                .map_err(std::io::Error::other)?;
            drop(level);
            assert!(path.is_file());
            let reopened = open()?;
            expected.fill(abi::REGION_STATUS_EMPTY);
            expected[index] =
                abi::REGION_STATUS_FULL | abi::REGION_PUMP | abi::REGION_CURRENT_VERSION;
            assert_eq!(region_bytes(&reopened, region, true).await, expected);
            expected[index] = abi::REGION_STATUS_FULL;
            assert_eq!(region_bytes(&reopened, region, false).await, expected);
            assert_eq!(reopened.loaded_chunk_count(), 0);
            Ok(())
        })
    }

    #[test]
    fn metadata_does_not_change_legacy_status_bytes() {
        assert_eq!(status_byte(RegionSlot::Unknown), abi::REGION_STATUS_UNKNOWN);
        assert_eq!(
            terrain_byte(RegionSlot::Unknown),
            abi::REGION_STATUS_UNKNOWN
        );
        assert_eq!(
            status_byte(RegionSlot::from_known(None)),
            abi::REGION_STATUS_EMPTY
        );
        assert_eq!(
            terrain_byte(RegionSlot::from_known(None)),
            abi::REGION_STATUS_EMPTY
        );
        for (source, flags) in [
            (TerrainSource::Memory, abi::REGION_IN_MEMORY),
            (TerrainSource::Pump, abi::REGION_PUMP),
            (
                TerrainSource::Nbt {
                    has_light_tag: true,
                    positive_last_update: false,
                },
                abi::REGION_LIGHT_TAG,
            ),
            (
                TerrainSource::Nbt {
                    has_light_tag: false,
                    positive_last_update: true,
                },
                abi::REGION_POSITIVE_UPDATE,
            ),
        ] {
            let record = |status, current_version| {
                RegionSlot::from_known(Some(TerrainInfo {
                    status,
                    current_version,
                    source,
                }))
            };
            let full = record(ChunkStatus::Full, true);
            assert_eq!(
                status_byte(RegionSlot::from_known(Some(ChunkStatus::Full))),
                abi::REGION_STATUS_FULL
            );
            assert_eq!(
                terrain_byte(full),
                abi::REGION_STATUS_FULL | flags | abi::REGION_CURRENT_VERSION
            );
            let partial = record(ChunkStatus::Spawn, false);
            assert_eq!(
                status_byte(RegionSlot::from_known(Some(ChunkStatus::Spawn))),
                abi::REGION_STATUS_PARTIAL
            );
            assert_eq!(terrain_byte(partial), abi::REGION_STATUS_PARTIAL | flags);
            let empty = record(ChunkStatus::Empty, false);
            assert_eq!(
                status_byte(RegionSlot::from_known(Some(ChunkStatus::Empty))),
                abi::REGION_STATUS_EMPTY
            );
            assert_eq!(terrain_byte(empty), abi::REGION_STATUS_PARTIAL | flags);
        }
    }
}
